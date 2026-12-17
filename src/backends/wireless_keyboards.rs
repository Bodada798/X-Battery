//! Exact receiver battery queries for EVO80 and experimental 1A2C:7FFF keyboards.
//! Protocol sources and hardware validation limits are recorded in docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;
use std::{collections::BTreeMap, sync::{Mutex, OnceLock}, time::{Duration, Instant}};

pub struct Evo80;
pub struct SemicoKeyboard;

const QUERY_MS: u32 = 600;
const SUCCESS_INTERVAL: Duration = Duration::from_secs(60);
const FAILURE_BACKOFF: Duration = Duration::from_secs(300);
const UNAVAILABLE: &str = "键盘未返回有效电量，请唤醒设备或稍后重试";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind { Evo80, Semico }

impl Kind {
    fn backend(self) -> BackendId {
        match self { Self::Evo80 => BackendId::Evo80, Self::Semico => BackendId::SemicoKeyboard }
    }

    fn length(self) -> u16 {
        match self { Self::Evo80 => 33, Self::Semico => 65 }
    }
}

fn management(i: &HidInterface, kind: Kind) -> bool {
    match kind {
        Kind::Evo80 => i.vendor_id == 0x36b0 && i.product_id == 0x3002
            && i.usage_page == 0xff60 && i.usage == 0x61,
        Kind::Semico => i.vendor_id == 0x1a2c && i.product_id == 0x7fff
            && i.usage_page == 0xff01 && i.usage == 1,
    }
}

/// 识别 `36B0:3002` 共享接收器上已确认支持 VIA/PMO 电量协议的精确产品名，并返回显示名与优先探测协议。
fn evo_dongle_model(product: &str) -> Option<(&'static str, EvoProtocol)> {
    let trimmed = product.trim();
    if trimmed.eq_ignore_ascii_case("EVO80 2.4G") || trimmed.eq_ignore_ascii_case("EVO80") {
        Some(("EVO80", EvoProtocol::Via))
    } else if trimmed.eq_ignore_ascii_case("EVO75 2.4G")
        || trimmed.eq_ignore_ascii_case("EVO75-2.4G")
        || trimmed.eq_ignore_ascii_case("EVO75")
    {
        Some(("EVO75", EvoProtocol::Via))
    } else if trimmed.eq_ignore_ascii_case("VTER 2.4G")
        || trimmed.eq_ignore_ascii_case("VTER-2.4G")
        || trimmed.eq_ignore_ascii_case("VTER")
    {
        Some(("VTER 2.4G", EvoProtocol::Via))
    } else if trimmed
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .eq_ignore_ascii_case("URX Core75 Wireless")
    {
        Some(("URX Core75", EvoProtocol::Via))
    } else if trimmed.eq_ignore_ascii_case("Aurora80 RGB") {
        Some(("PMO Aurora80", EvoProtocol::Pmo))
    } else if trimmed.eq_ignore_ascii_case("WAVE75-2.4G")
        || trimmed.eq_ignore_ascii_case("WAVE75 2.4G")
        || trimmed.eq_ignore_ascii_case("WAVE 75 2.4G")
        || trimmed.eq_ignore_ascii_case("WAVE 75-2.4G")
        || trimmed.eq_ignore_ascii_case("WAVE75")
        || trimmed.eq_ignore_ascii_case("WAVE 75")
    {
        Some(("WAVE 75", EvoProtocol::Pmo))
    } else {
        None
    }
}

fn control(i: &HidInterface, kind: Kind) -> bool {
    management(i, kind) && i.input_len == kind.length() && i.output_len == kind.length()
        && i.feature_len == 0 && (kind != Kind::Evo80 ||
            (evo_dongle_model(&i.product).is_some()
                && i.path.to_ascii_lowercase().split('#').nth(1)
                    .is_some_and(|part| part.split('&').any(|field| field == "mi_01"))))
}

fn candidates(interfaces: &[HidInterface], kind: Kind) -> Vec<&HidInterface> {
    interfaces.iter().filter(|i| control(i, kind) && interfaces.iter().filter(|other|
        management(other, kind) && channel::collection_group(i) == channel::collection_group(other)
    ).count() == 1).collect()
}

fn proven(api: &HidApi, i: &HidInterface, kind: Kind) -> bool {
    control(i, kind) && descriptor::Descriptor::open(api, i)
        .is_some_and(|d| d.only_reports(i, 0, kind.length(), 0, kind.length()))
}

fn target(i: &HidInterface, kind: Kind) -> Target {
    let mut t = Target::new(kind.backend(), i, 0);
    t.name = match kind {
        Kind::Evo80 => evo_dongle_model(&i.product)
            .map(|(name, _)| name)
            .unwrap_or("EVO80")
            .into(),
        Kind::Semico => "Semico 2.4G Keyboard".into(),
    };
    t.family = DeviceFamily::Keyboard;
    t
}

fn frame(kind: Kind, bytes: &[u8]) -> Vec<u8> {
    let mut packet = vec![0; usize::from(kind.length())];
    packet[1..1 + bytes.len()].copy_from_slice(bytes);
    packet
}

fn reading(percent: u8) -> Battery {
    Battery { percent: Some(percent), charging: None, estimated_percent: None,
        voltage_mv: None, approximate: false, level: None }
}

fn via_percent(payload: &[u8]) -> Option<u8> {
    if !(4..=32).contains(&payload.len()) || payload[..3] != [8, 0, 7] { return None; }
    let percent = payload[3];
    (1..=100).contains(&percent).then_some(percent)
}

fn pmo_ok(payload: &[u8], command: u8) -> bool {
    (8..=32).contains(&payload.len()) && payload[..4] == [0xaa, command, 0, 0]
        && payload[7] == 0x55
}

fn pmo_percent(payload: &[u8]) -> Option<u8> {
    if !pmo_ok(payload, 0x30) { return None; }
    let percent = *payload.get(8)?;
    (1..=100).contains(&percent).then_some(percent)
}

fn semico_percent(payload: &[u8]) -> Option<u8> {
    if !(7..=64).contains(&payload.len()) || payload[..5] != [0xaa, 0x55, 0xcc, 0x33, 0x0e]
        || !(1..=3).contains(&payload[6]) { return None; }
    let percent = payload[5];
    (1..=100).contains(&percent).then_some(percent)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EvoProtocol { Via, Pmo }

// `wait=false` is a best-effort PMO session exit. A successful send is represented
// by an empty vector; it never substitutes for a validated exit acknowledgement.
fn query_via(transfer: &mut impl FnMut(&[u8], u8, bool) -> Option<Vec<u8>>) -> Option<u8> {
    let request = frame(Kind::Evo80, &[8, 0, 7]);
    for _ in 0..2 {
        if let Some(reply) = transfer(&request, 8, true) {
            if let Some(percent) = via_percent(&reply) { return Some(percent); }
            if reply.first() == Some(&0xff) { break; }
        }
    }
    None
}

fn query_pmo(transfer: &mut impl FnMut(&[u8], u8, bool) -> Option<Vec<u8>>) -> Option<u8> {
    let start = frame(Kind::Evo80, &[0xaa, 0x10, 0, 0, 0x18]);
    let stop = frame(Kind::Evo80, &[0xaa, 0x11, 0, 0, 0x18]);
    let mut started = false;
    for _ in 0..2 {
        if transfer(&start, 0x10, true).is_some_and(|reply| pmo_ok(&reply, 0x10)) {
            started = true;
            break;
        }
    }
    let percent = if started {
        transfer(&frame(Kind::Evo80, &[0xaa, 0x30, 0, 0, 0x18]), 0x30, true)
            .as_deref().and_then(pmo_percent)
    } else { None };
    // Even an unanswered START may have opened a session on the device.
    if !transfer(&stop, 0x11, true).is_some_and(|reply| pmo_ok(&reply, 0x11)) {
        let _ = transfer(&stop, 0x11, false);
        return None;
    }
    percent
}

fn query_evo(preferred: Option<EvoProtocol>, default_first: EvoProtocol,
    transfer: &mut impl FnMut(&[u8], u8, bool) -> Option<Vec<u8>>)
    -> Option<(u8, EvoProtocol)> {
    match preferred {
        Some(EvoProtocol::Via) => query_via(transfer).map(|p| (p, EvoProtocol::Via)),
        Some(EvoProtocol::Pmo) => query_pmo(transfer).map(|p| (p, EvoProtocol::Pmo)),
        None => match default_first {
            EvoProtocol::Via => query_via(transfer).map(|p| (p, EvoProtocol::Via))
                .or_else(|| query_pmo(transfer).map(|p| (p, EvoProtocol::Pmo))),
            EvoProtocol::Pmo => query_pmo(transfer).map(|p| (p, EvoProtocol::Pmo))
                .or_else(|| query_via(transfer).map(|p| (p, EvoProtocol::Via))),
        },
    }
}

fn read_with(t: &Target, kind: Kind, preferred: Option<EvoProtocol>,
    mut transfer: impl FnMut(&[u8], u8, bool) -> Option<Vec<u8>>)
    -> Result<(Snapshot, Option<EvoProtocol>), String> {
    let i = t.hid()?;
    if t.backend != kind.backend() || t.address != 0 || !control(i, kind)
        || t.key != target(i, kind).key { return Err(UNAVAILABLE.into()); }
    let default_first = evo_dongle_model(&i.product).map(|(_, proto)| proto).unwrap_or(EvoProtocol::Via);
    let (percent, protocol) = match kind {
        Kind::Evo80 => query_evo(preferred, default_first, &mut transfer).map(|(p, proto)| (p, Some(proto))),
        Kind::Semico => transfer(&frame(kind, &[0xaa, 0x55, 0xcc, 0x33, 0x0e]), 0x0e, true)
            .as_deref().and_then(semico_percent).map(|p| (p, None)),
    }.ok_or(UNAVAILABLE)?;
    let mut target = target(i, kind);
    target.verified_identity = true;
    Ok((Snapshot { target, battery: Some(reading(percent)), battery_at: Some(Instant::now()),
        battery_unavailable: false, connected: true, dpi: Dpi::default(),
        polling_rate: Default::default(), sensor_mode: Default::default() }, protocol))
}

type CacheKey = (Kind, String, String);

fn cache_key(i: &HidInterface, kind: Kind) -> CacheKey {
    (kind, i.path.to_ascii_lowercase(), i.serial.clone())
}

struct Retry { next: Instant, protocol: Option<EvoProtocol> }

#[derive(Default)]
struct QueryCache { entries: BTreeMap<CacheKey, Retry> }

impl QueryCache {
    fn preferred(&self, key: &CacheKey, now: Instant) -> Result<Option<EvoProtocol>, String> {
        match self.entries.get(key) {
            Some(entry) if now < entry.next => Err(UNAVAILABLE.into()),
            entry => Ok(entry.and_then(|entry| entry.protocol)),
        }
    }

    fn finish(&mut self, key: CacheKey, now: Instant, result: Option<Option<EvoProtocol>>) {
        self.entries.insert(key, Retry { next: now + if result.is_some() {
            SUCCESS_INTERVAL
        } else { FAILURE_BACKOFF }, protocol: result.flatten() });
    }

    fn prune(&mut self, interfaces: &[HidInterface], kind: Kind) {
        let present: std::collections::BTreeSet<_> = interfaces.iter().filter(|i| control(i, kind))
            .map(|i| cache_key(i, kind)).collect();
        self.entries.retain(|key, _| key.0 != kind || present.contains(key));
    }
}

fn cache() -> &'static Mutex<QueryCache> {
    static CACHE: OnceLock<Mutex<QueryCache>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn discover(api: &HidApi, interfaces: &[HidInterface], kind: Kind) -> Vec<Target> {
    cache().lock().unwrap_or_else(|p| p.into_inner()).prune(interfaces, kind);
    candidates(interfaces, kind).into_iter().filter(|i| proven(api, i, kind)).map(|i| target(i, kind)).collect()
}

fn reply_matches(kind: Kind, command: u8, reply: &[u8]) -> bool {
    match kind {
        Kind::Semico => reply.len() >= 5 && reply[..5] == [0xaa, 0x55, 0xcc, 0x33, 0x0e],
        Kind::Evo80 if command == 8 => reply.starts_with(&[8, 0, 7]) || reply.first() == Some(&0xff),
        Kind::Evo80 => reply.starts_with(&[0xaa, command, 0, 0]),
    }
}

fn read(api: &HidApi, t: &Target, kind: Kind) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != kind.backend() || t.address != 0 || !control(i, kind)
        || t.key != target(i, kind).key { return Err(UNAVAILABLE.into()); }
    let lock = channel::lock(&channel::collection_group(i));
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    let interfaces = enumeration::scan(api)?.interfaces;
    let current = candidates(&interfaces, kind).into_iter().find(|current|
        current.path.eq_ignore_ascii_case(&i.path) && current.serial == i.serial
            && current.product == i.product && proven(api, current, kind)).ok_or(UNAVAILABLE)?;
    let key = cache_key(current, kind);
    let preferred = cache().lock().unwrap_or_else(|p| p.into_inner()).preferred(&key, Instant::now())?;
    let mut device = HidDevice::open(current)?;
    let result = read_with(t, kind, preferred, |packet, command, wait| {
        let started = Instant::now();
        let reply = if wait {
            let mut remaining = 16u8;
            device.transact_with_input_report(packet, 0, QUERY_MS, |reply| {
                remaining = remaining.saturating_sub(1);
                // Do not mistake the transmitted query's zero padding for a reply.
                (reply_matches(kind, command, reply) && reply != &packet[1..]) || remaining == 0
            })
        } else { device.write_output(packet, QUERY_MS).then(Vec::new) };
        let valid = reply.as_deref().is_some_and(|reply| match (kind, command) {
            (Kind::Semico, _) => semico_percent(reply).is_some(),
            (Kind::Evo80, 8) => via_percent(reply).is_some(),
            (Kind::Evo80, 0x30) => pmo_percent(reply).is_some(),
            (Kind::Evo80, _) => pmo_ok(reply, command),
        });
        trace::record(current, kind.backend(), if wait { "query-battery" } else { "session-exit" },
            0, command, packet.len(), reply.as_ref().map_or(0, Vec::len), started,
            if valid || (!wait && reply.is_some()) { trace::Outcome::Ok }
            else if reply.is_some() { trace::Outcome::InvalidData } else { trace::Outcome::NoReply });
        reply
    });
    cache().lock().unwrap_or_else(|p| p.into_inner()).finish(key, Instant::now(),
        result.as_ref().ok().map(|(_, protocol)| *protocol));
    result.map(|(snapshot, _)| snapshot)
}

impl DeviceBackend for Evo80 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover(api, interfaces, Kind::Evo80))
    }
    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        read(api, target, Kind::Evo80)
    }
}

impl DeviceBackend for SemicoKeyboard {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover(api, interfaces, Kind::Semico))
    }
    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        read(api, target, Kind::Semico)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface(kind: Kind, instance: &str) -> HidInterface {
        let (vendor_id, product_id, usage_page, usage, product) = match kind {
            Kind::Evo80 => (0x36b0, 0x3002, 0xff60, 0x61, "EVO80 2.4G"),
            Kind::Semico => (0x1a2c, 0x7fff, 0xff01, 1, "2.4G Wireless Device"),
        };
        HidInterface { path: format!(r"\\?\hid#vid_{vendor_id:04x}&pid_{product_id:04x}&mi_01&col01#8&{instance}&0&0000#{{hid}}"),
            vendor_id, product_id, usage_page, usage, input_len: kind.length(), output_len: kind.length(),
            feature_len: 0, product: product.into(), serial: String::new() }
    }

    fn via_reply(percent: u8) -> Vec<u8> {
        let mut r = vec![0; 32]; r[..4].copy_from_slice(&[8, 0, 7, percent]); r
    }

    fn pmo_reply(command: u8, percent: u8) -> Vec<u8> {
        let mut r = vec![0; 32]; r[..4].copy_from_slice(&[0xaa, command, 0, 0]);
        r[7] = 0x55; r[8] = percent; r
    }

    fn semico_reply(percent: u8, status: u8) -> Vec<u8> {
        let mut r = vec![0; 64]; r[..7].copy_from_slice(&[0xaa, 0x55, 0xcc, 0x33, 0x0e, percent, status]); r
    }

    #[test]
    fn exact_receivers_and_unique_collections_keep_two_devices_separate() {
        for kind in [Kind::Evo80, Kind::Semico] {
            let one = interface(kind, "one"); let two = interface(kind, "two");
            assert_eq!(candidates(&[one.clone(), two.clone()], kind).len(), 2);
            assert_ne!(target(&one, kind).key, target(&two, kind).key);
            let mut duplicate = one.clone(); duplicate.path = duplicate.path.replace("col01", "col02")
                .replace("&0000", "&0001"); duplicate.output_len = 0;
            assert!(candidates(&[one.clone(), duplicate], kind).is_empty());
            for change in [|i: &mut HidInterface| i.vendor_id ^= 1,
                |i: &mut HidInterface| i.product_id ^= 1, |i: &mut HidInterface| i.usage_page = 1,
                |i: &mut HidInterface| i.usage = 2, |i: &mut HidInterface| i.input_len -= 1,
                |i: &mut HidInterface| i.output_len -= 1, |i: &mut HidInterface| i.feature_len = 1] {
                let mut wrong = one.clone(); change(&mut wrong); assert!(!control(&wrong, kind));
                assert!(read_with(&target(&wrong, kind), kind, None, |_, _, _| panic!("wrong endpoint")).is_err());
            }
        }
        let evo = interface(Kind::Evo80, "one");
        for name in ["PMO Aurora80", "Wireless 2.4G Dongle", "EVO80 PRO", ""] {
            let mut wrong = evo.clone(); wrong.product = name.into(); assert!(!control(&wrong, Kind::Evo80));
        }
        let mut wrong = evo.clone(); wrong.path = wrong.path.replace("mi_01", "mi_02");
        assert!(!control(&wrong, Kind::Evo80));
        let mut wrong = interface(Kind::Semico, "one"); wrong.product_id = 0x8fff;
        assert!(!control(&wrong, Kind::Semico));
    }

    #[test]
    fn parsers_reject_short_echo_wrong_command_and_invalid_percentages() {
        let via = via_reply(64); let pmo = pmo_reply(0x30, 64); let semico = semico_reply(64, 1);
        for len in 0..4 { assert_eq!(via_percent(&via[..len]), None); }
        for len in 0..9 { assert_eq!(pmo_percent(&pmo[..len]), None); }
        for len in 0..7 { assert_eq!(semico_percent(&semico[..len]), None); }
        assert_eq!(pmo_percent(&pmo[..8]), None);
        for percent in [0, 101, 255] {
            assert_eq!(via_percent(&via_reply(percent)), None);
            assert_eq!(pmo_percent(&pmo_reply(0x30, percent)), None);
            assert_eq!(semico_percent(&semico_reply(percent, 1)), None);
        }
        for percent in [1, 50, 100] {
            assert_eq!(via_percent(&via_reply(percent)), Some(percent));
            assert_eq!(pmo_percent(&pmo_reply(0x30, percent)), Some(percent));
            assert_eq!(semico_percent(&semico_reply(percent, 1)), Some(percent));
        }
        let mut wrong = pmo.clone(); wrong[7] = 0; assert_eq!(pmo_percent(&wrong), None);
        assert_eq!(pmo_percent(&pmo_reply(0x10, 64)), None);
        for (index, value) in [(0, 0), (1, 0), (2, 0), (3, 0), (4, 0x30), (6, 0), (6, 4)] {
            let mut wrong = semico.clone(); wrong[index] = value; assert_eq!(semico_percent(&wrong), None);
        }
        assert_eq!(via_percent(&frame(Kind::Evo80, &[8, 0, 7])[1..]), None);
        assert_eq!(semico_percent(&frame(Kind::Semico, &[0xaa, 0x55, 0xcc, 0x33, 0x0e])[1..]), None);
        assert_eq!(via_percent(&[vec![0], via].concat()), None);
        assert_eq!(pmo_percent(&[pmo, vec![0]].concat()), None);
        assert_eq!(semico_percent(&[semico, vec![0]].concat()), None);
    }

    #[test]
    fn evo_via_success_sends_only_the_battery_query_and_preserves_unknown_charging() {
        let t = target(&interface(Kind::Evo80, "one"), Kind::Evo80);
        let mut calls = 0;
        let (snapshot, protocol) = read_with(&t, Kind::Evo80, None, |packet, command, wait| {
            calls += 1; assert!(wait); assert_eq!(command, 8);
            assert_eq!(packet, frame(Kind::Evo80, &[8, 0, 7])); Some(via_reply(64))
        }).unwrap();
        assert_eq!(calls, 1); assert_eq!(protocol, Some(EvoProtocol::Via));
        assert_eq!(snapshot.target.name, "EVO80"); assert!(snapshot.connected);
        assert_eq!(snapshot.battery.unwrap().percent, Some(64)); assert!(snapshot.battery_at.is_some());
        assert!(!snapshot.dpi.writable && !snapshot.polling_rate.writable);
        assert_eq!(reading(100).charging, None);
    }

    #[test]
    fn evo_falls_back_to_pmo_with_start_retry_and_a_confirmed_exit() {
        let mut commands = Vec::new(); let mut starts = 0;
        let result = query_evo(None, EvoProtocol::Via, &mut |packet: &[u8], command, wait| {
            commands.push(command); assert!(wait);
            if command == 8 { return Some(vec![0xff]); }
            assert_eq!(packet, frame(Kind::Evo80, &[0xaa, command, 0, 0, 0x18]));
            if command == 0x10 { starts += 1; if starts == 1 { return None; } }
            Some(pmo_reply(command, 78))
        });
        assert_eq!(result, Some((78, EvoProtocol::Pmo)));
        assert_eq!(commands, [8, 0x10, 0x10, 0x30, 0x11]);
    }

    #[test]
    fn pmo_failure_always_exits_and_does_not_publish_an_unconfirmed_session() {
        for failure in [0x10, 0x30, 0x11] {
            let mut calls = Vec::new();
            let result = query_evo(Some(EvoProtocol::Pmo), EvoProtocol::Via, &mut |_: &[u8], command, wait| {
                calls.push((command, wait));
                if command == failure { None } else { Some(pmo_reply(command, 42)) }
            });
            assert_eq!(result, None);
            assert!(calls.contains(&(0x11, true)));
            if failure == 0x10 { assert!(!calls.iter().any(|(command, _)| *command == 0x30)); }
            if failure == 0x11 { assert_eq!(calls.last(), Some(&(0x11, false))); }
        }
        let mut exits = 0;
        assert_eq!(query_pmo(&mut |_: &[u8], command, _| {
            if command == 0x11 { exits += 1; }
            Some(pmo_reply(command, 255))
        }), None);
        assert_eq!(exits, 1);
    }

    #[test]
    fn wave75_36b0_3002_prefers_pmo_protocol_and_falls_back_to_via() {
        let mut wave = interface(Kind::Evo80, "wave");
        wave.product = "WAVE75-2.4G".into();
        assert!(control(&wave, Kind::Evo80));
        let t = target(&wave, Kind::Evo80);
        assert_eq!(t.name, "WAVE 75");

        let mut commands = Vec::new();
        let (snapshot, protocol) = read_with(&t, Kind::Evo80, None, |packet, command, wait| {
            commands.push(command);
            assert!(wait);
            assert_eq!(packet, frame(Kind::Evo80, &[0xaa, command, 0, 0, 0x18]));
            Some(pmo_reply(command, 82))
        }).unwrap();
        assert_eq!(commands, [0x10, 0x30, 0x11]);
        assert_eq!(protocol, Some(EvoProtocol::Pmo));
        assert_eq!(snapshot.target.name, "WAVE 75");
        assert_eq!(snapshot.battery.unwrap().percent, Some(82));

        // 若 PMO 不响应，仍安全退回 VIA 查询。
        let mut fallback_cmds = Vec::new();
        let (via_snap, via_proto) = read_with(&t, Kind::Evo80, None, |_, command, wait| {
            if wait { fallback_cmds.push(command); }
            if command == 8 { Some(via_reply(67)) } else { None }
        }).unwrap();
        assert_eq!(fallback_cmds, [0x10, 0x10, 0x11, 8]);
        assert_eq!(via_proto, Some(EvoProtocol::Via));
        assert_eq!(via_snap.battery.unwrap().percent, Some(67));
    }

    #[test]
    fn evo75_36b0_3002_supports_via_and_falls_back_to_pmo() {
        let mut evo75 = interface(Kind::Evo80, "evo75");
        evo75.product = "EVO75 2.4G".into();
        assert!(control(&evo75, Kind::Evo80));
        let t = target(&evo75, Kind::Evo80);
        assert_eq!(t.name, "EVO75");

        let (via_snap, via_proto) = read_with(&t, Kind::Evo80, None, |_, command, _| {
            (command == 8).then(|| via_reply(74))
        }).unwrap();
        assert_eq!(via_proto, Some(EvoProtocol::Via));
        assert_eq!(via_snap.target.name, "EVO75");
        assert_eq!(via_snap.battery.unwrap().percent, Some(74));

        // 若 VIA 不响应，自动回退 PMO 协议。
        let (pmo_snap, pmo_proto) = read_with(&t, Kind::Evo80, None, |_, command, _| {
            if command == 8 { None } else { Some(pmo_reply(command, 63)) }
        }).unwrap();
        assert_eq!(pmo_proto, Some(EvoProtocol::Pmo));
        assert_eq!(pmo_snap.battery.unwrap().percent, Some(63));

        // #116 FEKER JEET65（VTER 2.4G 共享 36B0:3002 接收器）
        let mut vter = interface(Kind::Evo80, "vter");
        vter.product = "VTER 2.4G".into();
        assert!(control(&vter, Kind::Evo80));
        let vt = target(&vter, Kind::Evo80);
        assert_eq!(vt.name, "VTER 2.4G");
        let (vter_snap, vter_proto) = read_with(&vt, Kind::Evo80, None, |_, command, _| {
            if command == 8 { None } else { Some(pmo_reply(command, 88)) }
        }).unwrap();
        assert_eq!(vter_proto, Some(EvoProtocol::Pmo));
        assert_eq!(vter_snap.battery.unwrap().percent, Some(88));
    }

    #[test]
    fn semico_queries_only_the_experimental_status_command_without_inventing_charge() {
        let t = target(&interface(Kind::Semico, "one"), Kind::Semico);
        for state in 1..=3 {
            let (snapshot, protocol) = read_with(&t, Kind::Semico, None, |packet, command, wait| {
                assert_eq!(command, 0x0e); assert!(wait);
                assert_eq!(packet, frame(Kind::Semico, &[0xaa, 0x55, 0xcc, 0x33, 0x0e]));
                Some(semico_reply(48, state))
            }).unwrap();
            assert_eq!(protocol, None); let battery = snapshot.battery.unwrap();
            assert_eq!(battery.percent, Some(48)); assert_eq!(battery.charging, None);
            assert!(!snapshot.dpi.writable && !snapshot.polling_rate.writable);
        }
        assert!(read_with(&t, Kind::Semico, None, |_, _, _| None).is_err());
        assert!(read_with(&t, Kind::Semico, None, |_, _, _| Some(semico_reply(48, 0))).is_err());
    }

    #[test]
    fn stale_targets_are_rejected_before_any_query() {
        for kind in [Kind::Evo80, Kind::Semico] {
            let original = target(&interface(kind, "one"), kind);
            let mut wrong = original.clone(); wrong.backend = BackendId::ViaKeyboard;
            assert!(read_with(&wrong, kind, None, |_, _, _| panic!("wrong backend")).is_err());
            let mut wrong = original.clone(); wrong.address = 1;
            assert!(read_with(&wrong, kind, None, |_, _, _| panic!("wrong address")).is_err());
            let mut wrong = original; wrong.key = target(&interface(kind, "two"), kind).key;
            assert!(read_with(&wrong, kind, None, |_, _, _| panic!("wrong instance")).is_err());
        }
    }

    #[test]
    fn retry_cache_is_per_receiver_has_no_cached_readings_and_resets_after_unplug() {
        let now = Instant::now(); let one = interface(Kind::Evo80, "one");
        let two = interface(Kind::Evo80, "two"); let semico = interface(Kind::Semico, "one");
        let key = cache_key(&one, Kind::Evo80); let mut cache = QueryCache::default();
        cache.finish(key.clone(), now, Some(Some(EvoProtocol::Via)));
        assert!(cache.preferred(&key, now + Duration::from_secs(59)).is_err());
        assert_eq!(cache.preferred(&key, now + SUCCESS_INTERVAL).unwrap(), Some(EvoProtocol::Via));
        assert_eq!(cache.preferred(&cache_key(&two, Kind::Evo80), now).unwrap(), None);
        cache.finish(key.clone(), now, None);
        assert!(cache.preferred(&key, now + Duration::from_secs(299)).is_err());
        assert_eq!(cache.preferred(&key, now + FAILURE_BACKOFF).unwrap(), None);
        cache.finish(cache_key(&semico, Kind::Semico), now, None);
        cache.prune(&[two, semico.clone()], Kind::Evo80);
        assert_eq!(cache.preferred(&key, now).unwrap(), None);
        assert!(cache.preferred(&cache_key(&semico, Kind::Semico), now).is_err());
        let mut replacement = semico.clone(); replacement.serial = "replacement".into();
        cache.prune(&[replacement.clone()], Kind::Semico);
        assert_eq!(cache.preferred(&cache_key(&replacement, Kind::Semico), now).unwrap(), None);
    }

    #[test]
    fn urx_core75_and_pmo_aurora80_dongle_names_match_expected_protocols() {
        assert_eq!(
            evo_dongle_model("URX Core75 Wireless"),
            Some(("URX Core75", EvoProtocol::Via))
        );
        assert_eq!(
            evo_dongle_model("  urx   core75   wireless "),
            Some(("URX Core75", EvoProtocol::Via))
        );
        assert_eq!(
            evo_dongle_model("Aurora80 RGB"),
            Some(("PMO Aurora80", EvoProtocol::Pmo))
        );
        assert_eq!(evo_dongle_model("Unknown 36B0 Keyboard"), None);
    }
}
