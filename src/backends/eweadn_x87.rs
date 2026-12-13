//! The X87 and M75 can expose the same generic receiver. Discover it once;
//! select one protocol and require downstream identity before naming the keyboard.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct EweadnX87;

const PRODUCT: &str = "2.4G Dongle";
const M75_RELEASE: u16 = 0x0138;
const TIMEOUT_MS: u32 = 600;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x0c45 && i.product_id == 0xfefe
        && i.usage_page == 0xff60 && i.usage == 0x0061
}

fn control(i: &HidInterface) -> bool {
    if !management(i) || i.product != PRODUCT || !matches!(i.input_len, 33 | 65)
        || i.output_len != i.input_len { return false; }
    let path = i.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    parts.len() == 4 && parts[0] == r"\\?\hid" && !parts[2].is_empty()
        && ["vid_0c45", "pid_fefe", "mi_03"].iter().all(|expected|
            parts[1].split('&').any(|field| field == *expected))
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces.iter().filter(|i| control(i) && interfaces.iter().filter(|other|
        management(other) && channel::collection_group(i) == channel::collection_group(other)
    ).count() == 1).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Protocol { Hfd, Sonix }

fn protocol(api: &HidApi, i: &HidInterface) -> Option<Protocol> {
    if !control(i) { return None; }
    let d = descriptor::Descriptor::open(api, i)?;
    if !d.only_reports(i, 0, i.input_len, 0, i.output_len) { return None; }
    route_with(i, || d.device_version(i), || d.single_input_output_byte_report_ids(i, 33, 33))
}

fn route_with(i: &HidInterface, release: impl FnOnce() -> Option<u16>,
    reports: impl FnOnce() -> Option<(u8, u8)>) -> Option<Protocol> {
    // The tested SONiX radio exposes MI_03 as a single collection with no ColXX.
    if i.input_len != 33 || i.feature_len != 0 || i.path.split('#').nth(1)
        .is_none_or(|hardware| !hardware.eq_ignore_ascii_case("vid_0c45&pid_fefe&mi_03"))
        || release()? != M75_RELEASE {
        return Some(Protocol::Hfd);
    }
    (reports() == Some((0, 0))).then_some(Protocol::Sonix)
}

fn target(i: &HidInterface) -> Target {
    // Neither model can be inferred from the receiver's generic product string.
    let mut t = Target::new(BackendId::EweadnX87, i, 0);
    t.family = DeviceFamily::Keyboard;
    t
}

fn request(report_bytes: u16) -> Vec<u8> {
    let mut r = vec![0; usize::from(report_bytes)];
    // Report ID 0, GET_INFO, 24 bytes at address zero, final packet marker.
    r[..9].copy_from_slice(&[0, 0xaa, 0x10, 0x18, 0, 0, 0, 1, 0]);
    r
}

fn percent(r: &[u8], report_bytes: u16) -> Option<u8> {
    if !matches!(report_bytes, 33 | 65) || r.len() != usize::from(report_bytes - 1)
        || r[..2] != [0x55, 0x10] || r[3..5] != [0, 0]
        || r[20..25] != [2, 0, 5, 0, 2] || !(1..=100).contains(&r[25]) { return None; }
    // Byte 2 may describe a type rather than a length. Model IDs are little
    // endian at payload offsets 12/14; mode 2 is wireless. Zero is a placeholder.
    Some(r[25])
}

fn sample(i: &HidInterface, name: &str, value: u8, measured: Instant) -> Snapshot {
    let mut target = target(i);
    target.name = name.into();
    target.verified_identity = true;
    Snapshot {
        target,
        battery: Some(Battery { percent: Some(value), estimated_percent: None,
            charging: None, voltage_mv: None, approximate: false, level: None }),
        battery_at: Some(measured),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    }
}

fn read_with(t: &Target, exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::EweadnX87 || !control(i) { return Err(UNAVAILABLE.into()); }
    let response = exchange(&request(i.output_len)).ok_or(UNAVAILABLE)?;
    let value = percent(&response, i.input_len).ok_or(UNAVAILABLE)?;
    Ok(sample(i, "EWEADN X87", value, Instant::now()))
}

// DeviceDriver.exe 0x435EB0 reads battery; 0x450360 checks the radio link.
// Only these two fixed, read-only requests are permitted on the M75 channel.
const fn sonix_request(command: u8, operation: u8) -> [u8; 33] {
    let mut frame = [0; 33];
    frame[1] = command;
    frame[2] = operation;
    frame[32] = command.wrapping_add(operation);
    frame
}

const M75_BATTERY: [u8; 33] = sonix_request(0x20, 1);
const M75_IDENTITY: [u8; 33] = sonix_request(2, 0);

fn m75_reply(frame: &[u8], request: &[u8; 33]) -> bool {
    if frame.len() != 32 || frame[..3] != request[1..4] || frame == &request[1..]
        || frame[31] != frame[..31].iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) { return false; }
    match *request {
        M75_BATTERY => (1..=100).contains(&frame[3]),
        M75_IDENTITY => frame[7..11] == [0x45, 0x0c, 0x06, 0x80],
        _ => false,
    }
}

fn m75_read(i: &HidInterface, mut exchange: impl FnMut(&[u8; 33]) -> Option<Vec<u8>>)
    -> Result<Snapshot, String> {
    let frame = exchange(&M75_BATTERY).ok_or(UNAVAILABLE)?;
    let measured = Instant::now();
    if !m75_reply(&frame, &M75_BATTERY) { return Err(UNAVAILABLE.into()); }
    let id = exchange(&M75_IDENTITY).ok_or(UNAVAILABLE)?;
    // 20 01 is used by several keyboards. Only this radio's device-info
    // response contains the paired M75's wired VID/PID (little endian).
    if !m75_reply(&id, &M75_IDENTITY) { return Err(UNAVAILABLE.into()); }
    let mut result = sample(i, "XINMENG M75", frame[3], measured);
    result.target.key = crate::device::stable_key(&format!("{}:m75", result.target.key));
    Ok(result)
}

impl DeviceBackend for EweadnX87 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces).into_iter().filter(|i| protocol(api, i).is_some()).map(target).collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::EweadnX87 || t.address != 0 || !control(i) || t.key != target(i).key {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let interfaces = enumeration::scan(api)?.interfaces;
        let i = candidates(&interfaces).into_iter().find(|current|
            current.path.eq_ignore_ascii_case(&i.path) && current.serial == i.serial
                && current.input_len == i.input_len && current.feature_len == i.feature_len)
            .ok_or(UNAVAILABLE)?;
        let route = protocol(api, i).ok_or(UNAVAILABLE)?;
        let mut device = HidDevice::open(i)?;
        if route == Protocol::Sonix {
            return m75_read(i, |packet| {
                let started = Instant::now();
                let mut remaining = 32;
                let reply = device.transact_with_input_report(packet, 0, TIMEOUT_MS, |r| {
                    remaining -= 1;
                    r.starts_with(&packet[1..4]) || remaining == 0
                });
                let operation = if packet[1] == 2 { "query-identity" } else { "query-battery" };
                trace::record(i, t.backend, operation, 0, packet[1], packet.len(),
                    reply.as_ref().map_or(0, Vec::len), started, match reply.as_deref() {
                        Some(r) if m75_reply(r, packet) => trace::Outcome::Ok,
                        Some(_) => trace::Outcome::InvalidData,
                        None => trace::Outcome::NoReply,
                    });
                reply
            });
        }
        read_with(t, |request| {
            let started = Instant::now();
            let mut remaining = 32;
            let response = device.transact_with_input_report(request, 0, TIMEOUT_MS, |r| {
                remaining -= 1;
                percent(r, i.input_len).is_some() || remaining == 0
            });
            trace::record(i, BackendId::EweadnX87, "query-battery", 0, 0x10, request.len(),
                response.as_ref().map_or(0, Vec::len), started, match response.as_deref() {
                    Some(r) if percent(r, i.input_len).is_some() => trace::Outcome::Ok,
                    Some(_) => trace::Outcome::InvalidData,
                    None => trace::Outcome::NoReply,
                });
            response
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn interface(instance: &str, report_bytes: u16) -> HidInterface {
        HidInterface {
            path: format!(r"\\?\hid#vid_0c45&pid_fefe&mi_03&col01#8&{instance}&0001#{{hid}}"),
            vendor_id: 0x0c45, product_id: 0xfefe, usage_page: 0xff60, usage: 0x0061,
            input_len: report_bytes, output_len: report_bytes, feature_len: 0,
            product: PRODUCT.into(), serial: "shared".into(),
        }
    }

    fn response(report_bytes: u16, level: u8) -> Vec<u8> {
        // Synthetic fixture from the public byte layout; no hardware claim.
        let mut r = vec![0; usize::from(report_bytes - 1)];
        r[..8].copy_from_slice(&[0x55, 0x10, 0x18, 0, 0, 0, 1, 0]);
        r[20..26].copy_from_slice(&[2, 0, 5, 0, 2, level]);
        r
    }

    fn m75_interface() -> HidInterface {
        let mut i = interface("m75", 33);
        i.path = r"\\?\hid#VID_0C45&PID_FEFE&MI_03#8&m75&0000#{hid}".into();
        i
    }

    #[test]
    fn m75_requires_its_radio_revision_and_exact_byte_reports() {
        let i = m75_interface();
        assert!(control(&i));
        assert_eq!(route_with(&i, || Some(0x138), || Some((0, 0))), Some(Protocol::Sonix));
        assert_eq!(route_with(&i, || Some(0x139), || panic!()), Some(Protocol::Hfd));
        assert_eq!(route_with(&i, || None, || panic!()), None);
        for reports in [None, Some((0, 1)), Some((1, 0))] {
            assert_eq!(route_with(&i, || Some(0x138), || reports), None);
        }
        for i in [interface("x87", 33), interface("x87", 65)] {
            assert_eq!(route_with(&i, || panic!(), || panic!()), Some(Protocol::Hfd));
        }
        let mut other = i.clone();
        other.path = other.path.replace("mi_03", "mi_04").replace("MI_03", "MI_04");
        other.usage_page = 0xff59;
        assert!(!control(&other));
        assert_eq!(candidates(&[i.clone(), other]).len(), 1);
    }

    // Complete 99% payload observed on the M75 receiver (2026-12-13). The
    // identity fixture preserves only its observed prefix; tail and sum are synthetic.
    const M75_99: [u8; 32] = [0x20, 1, 0, 0x63, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x84];

    fn synthetic_identity(pid: u16) -> Vec<u8> {
        let mut id = vec![0u8; 32];
        id[..12].copy_from_slice(&[2, 0, 0, 0x40, 0, 0x30, 0, 0x45, 0x0c, 6, 0x80, 0x13]);
        id[9..11].copy_from_slice(&pid.to_le_bytes());
        id[31] = id[..31].iter().fold(0u8, |sum, b| sum.wrapping_add(*b));
        id
    }

    #[test]
    fn m75_validates_the_paired_keyboard_each_time_before_publishing() {
        let i = m75_interface();
        let mut sent = Vec::new();
        let sample = m75_read(&i, |p| {
            sent.push(*p);
            Some(if sent.len() == 1 { M75_99.to_vec() } else { synthetic_identity(0x8006) })
        }).unwrap();
        assert_eq!(sent.len(), 2);
        for (p, header, sum) in [(&sent[0], [0, 0x20, 1], 0x21), (&sent[1], [0, 2, 0], 2)] {
            assert_eq!(p[..3], header);
            assert!(p[3..32].iter().all(|&b| b == 0));
            assert_eq!(p[32], sum);
        }
        assert_eq!(sample.target.name, "XINMENG M75");
        assert!(sample.target.verified_identity && sample.connected && sample.battery_at.is_some());
        assert_eq!(sample.target.family, DeviceFamily::Keyboard);
        let battery = sample.battery.unwrap();
        assert_eq!((battery.percent, battery.charging), (Some(99), None));
        for id in [None, Some(synthetic_identity(0x800a)), Some(M75_IDENTITY[1..].to_vec()),
            Some(synthetic_identity(0x8006)[..31].to_vec())] {
            let mut replies = [Some(M75_99.to_vec()), id].into_iter();
            assert!(m75_read(&i, |_| replies.next().unwrap()).is_err());
        }
    }

    #[test]
    fn m75_does_not_query_identity_after_invalid_status_or_a_timeout() {
        let i = m75_interface();
        for level in [0u8, 1, 99, 100, 101, 255] {
            let mut r = M75_99;
            r[3] = level;
            r[31] = level.wrapping_add(0x21);
            assert_eq!(m75_reply(&r, &M75_BATTERY), (1..=100).contains(&level));
        }
        let mut bad = M75_99;
        bad[31] ^= 1;
        for reply in [None, Some(M75_BATTERY[1..].to_vec()), Some(bad.to_vec()),
            Some(response(33, 85)), Some(M75_99[..31].to_vec()), Some(synthetic_identity(0x8006))] {
            assert!(m75_read(&i, |p| {
                assert_eq!(p, &M75_BATTERY);
                reply.clone()
            }).is_err());
        }
    }

    #[test]
    fn proven_report_sizes_share_one_readonly_info_page_and_firmware_identity() {
        for size in [33, 65] {
            let t = target(&interface("one", size));
            assert_eq!(t.name, PRODUCT);
            assert!(!t.verified_identity);
            for level in [1, 37, 100] {
                let sample = read_with(&t, |p| {
                    assert_eq!(p.len(), usize::from(size));
                    assert_eq!(&p[..9], &[0, 0xaa, 0x10, 0x18, 0, 0, 0, 1, 0]);
                    assert!(p[9..].iter().all(|b| *b == 0));
                    Some(response(size, level))
                }).unwrap();
                assert!(sample.connected && sample.battery_at.is_some());
                assert!(sample.target.verified_identity);
                assert_eq!(sample.target.name, "EWEADN X87");
                assert_eq!(sample.target.family, DeviceFamily::Keyboard);
                let battery = sample.battery.unwrap();
                assert_eq!((battery.percent, battery.charging), (Some(level), None));
                assert!(!battery.approximate);
                assert!(!sample.dpi.writable && !sample.polling_rate.writable);
            }
            for value in [0, 1, 0x18, 0xff] {
                let mut r = response(size, 37); r[2] = value; r[26] = value;
                assert_eq!(read_with(&t, |_| Some(r)).unwrap().battery.unwrap().charging, None);
            }
        }
    }

    #[test]
    fn shared_id_does_not_admit_other_models_interfaces_or_conflicting_paths() {
        let i = interface("one", 33);
        assert!(control(&i));
        for product in ["AULA F87ProV2D Dongle", "X87", "X87S", "X87 V2", "2.4G Dongle ", ""] {
            let mut wrong = i.clone(); wrong.product = product.into(); assert!(!control(&wrong));
        }
        for (vid, pid, page, usage, input, output) in [
            (0x0c45, 0xfef9, 0xff60, 0x61, 33, 33), (0x0c45, 0x8006, 0xff60, 0x61, 33, 33),
            (0x3151, 0x506e, 0xff60, 0x61, 33, 33), (0x0c45, 0xfefe, 0xff59, 0x61, 33, 33),
            (0x0c45, 0xfefe, 0xff60, 0x62, 33, 33), (0x0c45, 0xfefe, 1, 6, 33, 33),
            (0x0c45, 0xfefe, 0xff60, 0x61, 32, 33), (0x0c45, 0xfefe, 0xff60, 0x61, 33, 65),
            (0x0c45, 0xfefe, 0xff60, 0x61, 64, 64), (0x0c45, 0xfefe, 0xff60, 0x61, 34, 34),
        ] {
            let mut wrong = i.clone(); wrong.vendor_id = vid; wrong.product_id = pid;
            wrong.usage_page = page; wrong.usage = usage; wrong.input_len = input;
            wrong.output_len = output; assert!(!control(&wrong));
        }
        for path in [i.path.replace("mi_03", "mi_01"), i.path.replace("mi_03", "mi_030"),
            i.path.replace("pid_fefe", "pid_fef9"), i.path.replace("vid_0c45", "vid_3151"),
            i.path.replace("8&one&0001", ""), "invalid".into(), String::new()] {
            let mut wrong = i.clone(); wrong.path = path; assert!(!control(&wrong));
        }
        let mut upper = i.clone(); upper.path.make_ascii_uppercase(); assert!(control(&upper));
    }

    #[test]
    fn duplicate_collections_block_query_and_receiver_instances_stay_separate() {
        let first = interface("one", 33);
        let second = interface("two", 65);
        assert_eq!(candidates(&[first.clone(), second.clone()]).len(), 2);
        assert_ne!(target(&first).key, target(&second).key);
        assert!(!target(&first).same_channel(&target(&second)));
        let mut sibling = first.clone();
        sibling.path = sibling.path.replace("col01", "col02").replace("&0001#", "&0002#");
        sibling.product = "AULA F87ProV2D Dongle".into();
        assert!(candidates(&[first, sibling]).is_empty());
    }

    #[test]
    fn foreign_model_wrong_mode_placeholder_and_unrelated_reply_are_not_samples() {
        for size in [33, 65] {
            let valid = response(size, 37);
            assert!(percent(&request(size), size).is_none());
            assert!(percent(&request(size)[1..], size).is_none());
            for length in 0..valid.len() { assert!(percent(&valid[..length], size).is_none()); }
            let mut long = valid.clone(); long.push(0); assert!(percent(&long, size).is_none());
            for (offset, value) in [(0, 0xaa), (1, 0x20), (3, 0x18), (4, 1),
                (20, 3), (21, 1), (22, 6), (23, 1), (24, 0), (24, 1), (24, 3), (25, 0), (25, 101)] {
                let mut wrong = valid.clone(); wrong[offset] = value;
                assert!(percent(&wrong, size).is_none());
                let t = target(&interface("one", size));
                assert!(read_with(&t, |_| Some(wrong)).is_err());
            }
        }
        assert!(percent(&response(33, 37), 0).is_none());
        let mut wrong = target(&interface("one", 33)); wrong.backend = BackendId::Aula;
        assert!(read_with(&wrong, |_| panic!("wrong backend must not query")).is_err());
        wrong = target(&interface("one", 33)); wrong.hid_mut().product = "X87S".into();
        assert!(read_with(&wrong, |_| panic!("wrong model must not query")).is_err());
    }

    #[test]
    fn timeout_keeps_original_sample_time_until_a_fresh_valid_page_recovers() {
        let t = target(&interface("one", 33));
        let initial = read_with(&t, |_| Some(response(33, 37))).unwrap();
        let now = initial.battery_at.unwrap();
        let lifetime = Duration::from_secs(120);
        let mut status = status::Status::default();
        status.observe_sample(Some(true), initial.battery.as_ref(), initial.battery_at, now, lifetime);
        assert_eq!(status.quality, crate::device::ReadingQuality::Live);
        for seconds in [10, 119, 120] {
            let mut calls = 0;
            assert!(read_with(&t, |_| { calls += 1; None }).is_err());
            assert_eq!(calls, 1);
            status.observe_sample(None, None, None, now + Duration::from_secs(seconds), lifetime);
            assert_eq!(status.measured_at, Some(now));
        }
        assert_eq!(status.quality, crate::device::ReadingQuality::Stale);
        let recovered = read_with(&t, |_| Some(response(33, 36))).unwrap();
        let later = now + Duration::from_secs(130);
        status.observe_sample(Some(true), recovered.battery.as_ref(), Some(later), later, lifetime);
        assert_eq!(status.quality, crate::device::ReadingQuality::Live);
        assert_eq!(status.battery.unwrap().percent, Some(36));
    }
}
