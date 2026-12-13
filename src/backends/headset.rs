//! Shared FF90 / 55:65 headset battery protocol, read-only.
//! ATK and MCHOSE transport/capture evidence: Voltide, pinned in docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

pub struct Headset;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Model {
    AtkUltimate,
    AtkUltra,
    MchoseV9,
    MchoseV9Turbo,
    MchoseV9Pro,
    MchoseX9,
}

impl Model {
    fn name(self) -> &'static str {
        match self {
            Self::AtkUltimate => "ATK N9 V2 Ultimate",
            Self::AtkUltra => "ATK N9 V2 ULTRA",
            Self::MchoseV9 => "MCHOSE V9 Turbo+",
            Self::MchoseV9Turbo => "MCHOSE V9 Turbo",
            Self::MchoseV9Pro => "MCHOSE V9 PRO",
            Self::MchoseX9 => "MCHOSE X9",
        }
    }
}

fn model(i: &HidInterface) -> Option<Model> {
    if i.usage_page != 0xff90 || i.usage != 1 || i.output_len != 64 {
        return None;
    }
    match (i.vendor_id, i.product_id) {
        (0x373b, 0x1262) if (22..=64).contains(&i.input_len) => {
            Some(Model::AtkUltimate)
        }
        (0x373b, 0x12d6) if (22..=64).contains(&i.input_len) => {
            Some(Model::AtkUltra)
        }
        (0x3837, 0x600a) if i.input_len == 64 => Some(Model::MchoseV9),
        (0x3837, 0x600d) if i.input_len == 64 && i.feature_len == 0 => Some(Model::MchoseV9Turbo),
        (0x291d, 0x385d) if i.input_len == 64 => Some(Model::MchoseV9Pro),
        (0x3837, 0x6045) if i.input_len == 64
            && i.product.trim().eq_ignore_ascii_case("MCHOSE X9")
            && x9_group(i).is_some() => Some(Model::MchoseX9),
        _ => None,
    }
}

fn x9_group(i: &HidInterface) -> Option<String> {
    if i.vendor_id != 0x3837 || i.product_id != 0x6045 { return None; }
    // HeadsetControl's X9 capture identifies MI_00. Keep its Windows instance
    // intact while joining sibling collections with either TLC index base.
    let path = i.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4 || parts[0] != r"\\?\hid" || parts[2].is_empty()
        || parts[3].is_empty() || path.contains('\0') { return None; }
    let fields: Vec<_> = parts[1].split('&').collect();
    for required in ["vid_3837", "pid_6045", "mi_00"] {
        if fields.iter().filter(|field| **field == required).count() != 1 { return None; }
    }
    if fields.iter().filter(|field| field.starts_with("mi_")).count() != 1 { return None; }
    let collections: Vec<_> = fields.iter().filter_map(|field| field.strip_prefix("col")).collect();
    let instance = match collections.as_slice() {
        [] => parts[2],
        [collection] => {
            if collection.len() != 2 || !collection.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
            let (instance, index) = parts[2].rsplit_once('&')?;
            if instance.split('&').count() < 2 || index.len() != 4
                || !index.starts_with("00") || !index.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
            instance
        }
        _ => return None,
    };
    let hardware = fields.into_iter().filter(|field| !field.starts_with("col"))
        .collect::<Vec<_>>().join("&");
    Some(format!("{}#{hardware}#{instance}#{}", parts[0], parts[3]))
}

fn x9_unique(i: &HidInterface, interfaces: &[HidInterface]) -> bool {
    let Some(group) = x9_group(i) else { return false; };
    interfaces.iter().filter(|other| other.usage_page == 0xff90 && other.usage == 1
        && x9_group(other).as_ref() == Some(&group)).count() == 1
}

#[derive(Default)]
struct ProCache {
    firmware: BTreeMap<String, HidInterface>,
    versions: BTreeMap<String, Arc<ProVersion>>,
}

#[derive(Default)]
struct ProVersion {
    value: Mutex<Option<Option<u16>>>,
}

fn pro_cache() -> &'static Mutex<ProCache> {
    static CACHE: OnceLock<Mutex<ProCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ProCache::default()))
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    model(i).is_some()
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|caps| caps.only_reports(i, 0x55, i.input_len, 0x55, 64)
                || model(i) == Some(Model::MchoseV9Pro)
                    && (caps.input_output_byte_reports(i, 0x55, 64, 64)
                        || caps.initialized_input_output_report(i, 0x55, 64)))
}

// The alternate collection is a transport for the existing FF90 target, never
// a second device. A shared VID/PID or serial alone cannot join two receivers.
fn pro_fallback_with(primary: &HidInterface, interfaces: &[HidInterface],
    mut prove: impl FnMut(&HidInterface) -> bool) -> Option<HidInterface> {
    if model(primary) != Some(Model::MchoseV9Pro) { return None; }
    let group = channel::collection_group(primary);
    let siblings: Vec<_> = interfaces.iter().filter(|i| i.vendor_id == 0x291d
        && i.product_id == 0x385d && i.usage == 1
        && channel::collection_group(i) == group).collect();
    let anchors: Vec<_> = siblings.iter().copied().filter(|i| i.usage_page == 0xff90).collect();
    if anchors.len() != 1 || !anchors[0].path.eq_ignore_ascii_case(&primary.path)
        || model(anchors[0]) != Some(Model::MchoseV9Pro) { return None; }
    let alternatives: Vec<_> = siblings.into_iter().filter(|i| i.usage_page == 0xff82).collect();
    let [alternate] = alternatives.as_slice() else { return None; };
    (alternate.input_len == 64 && alternate.output_len == 64 && alternate.feature_len == 0
        && !alternate.path.eq_ignore_ascii_case(&primary.path) && prove(alternate))
        .then(|| (*alternate).clone())
}

fn read_pro_with(primary: &HidInterface, _version: Option<u16>,
    fallback: impl FnOnce() -> Option<HidInterface>,
    mut exchange: impl FnMut(&HidInterface, &[u8], u32) -> Option<Vec<u8>>,
) -> Result<Reading, String> {
    // 固件版本查询仅用于诊断记录，不再因 `< 8` 硬阻断只读电量查询（上游 BatteryHub /
    // HeadsetControl / VigilWatt 均直接尝试 55 65 01，避免版本编码差异误杀真机）。
    for _ in 0..2 {
        if let Some(parsed) = exchange(primary, &query(), 1200)
            .as_deref().and_then(|r| reading(Model::MchoseV9Pro, r)) { return Ok(parsed); }
    }
    if let Some(alternate) = fallback() {
        if let Some(parsed) = exchange(&alternate, &query(), 1200)
            .as_deref().and_then(|r| reading(Model::MchoseV9Pro, r)) { return Ok(parsed); }
    }
    Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into())
}

fn exchange_battery(interface: &HidInterface, selected: Model, request: &[u8], timeout: u32)
    -> Result<Option<Vec<u8>>, String> {
    let mut device = HidDevice::open(interface)?;
    let started = Instant::now();
    let mut response = device.transact(request, timeout, |r| reading(selected, r).is_some());
    // 部分 C-Media V9 PRO 接收器在 Windows 上仅响应控制端点 SET_REPORT，中断 OUT 无回包时补充一次只读回退。
    if response.is_none() && selected == Model::MchoseV9Pro {
        response = device.transact_control_output(request, timeout, |r| reading(selected, r).is_some());
    }
    trace::record(interface, BackendId::Headset, "query-battery", 0x55, 0x65, request.len(),
        response.as_ref().map_or(0, Vec::len), started,
        if response.is_some() { trace::Outcome::Ok } else { trace::Outcome::NoReply });
    Ok(response)
}

fn candidates<'a>(api: &HidApi, interfaces: &'a [HidInterface]) -> Vec<&'a HidInterface> {
    // Descriptor checks open Windows handles. Prove each collection once per scan.
    let proven: Vec<_> = interfaces.iter().filter(|i|
        (model(i) != Some(Model::MchoseX9) || x9_unique(i, interfaces)) && proven(api, i)).collect();
    let mut groups = BTreeMap::new();
    for interface in &proven {
        *groups.entry(channel::collection_group(interface)).or_insert(0usize) += 1;
    }
    proven.into_iter().filter(|i| groups[&channel::collection_group(i)] == 1).collect()
}
fn query() -> [u8; 64] {
    let mut p = [0; 64];
    p[..3].copy_from_slice(&[0x55, 0x65, 1]);
    p
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reading {
    Level { percent: u8, charging: bool },
    ExternalPower,
    Offline,
}

fn reading(model: Model, r: &[u8]) -> Option<Reading> {
    if model == Model::MchoseV9Pro && r.len() == 64 && r.starts_with(&[0x55, 0x0a]) {
        return Some(Reading::Offline);
    }
    if !(22..=64).contains(&r.len()) || !r.starts_with(&[0x55, 0x65]) || r == query() {
        return None;
    }
    match model {
        Model::AtkUltimate | Model::AtkUltra => {
            if !(22..=64).contains(&r.len()) || r[2] > 100 {
                return None;
            }
            match r[3] {
                2 | 4 => Some(Reading::Level {
                    percent: r[2],
                    charging: false,
                }),
                3 => Some(Reading::Level {
                    percent: r[2],
                    charging: true,
                }),
                _ => None,
            }
        }
        Model::MchoseV9Pro => {
            if r.len() != 64 { return None; }
            match r[3] {
                // HaloBattery #248 measured the level rising while status 00
                // charged. Unlike the Turbo family this is not a frozen level.
                0 | 2 | 3 | 4 if r[2] <= 100 => Some(Reading::Level {
                    percent: r[2], charging: matches!(r[3], 0 | 3),
                }),
                0x1a => Some(Reading::Offline),
                _ => None,
            }
        }
        Model::MchoseV9 => {
            if r.len() != 64 {
                return None;
            }
            match r[3] {
                2 if r[2] <= 100 => Some(Reading::Level {
                    percent: r[2],
                    charging: false,
                }),
                0 | 3 => Some(Reading::ExternalPower),
                0x1a => Some(Reading::Offline),
                _ => None,
            }
        }
        Model::MchoseX9 | Model::MchoseV9Turbo => {
            if r.len() != 64 { return None; }
            // X9's captured battery field is 02. The official BLK codec marks
            // 03 as charging and 1A as asleep. A plugged-in percentage may be
            // frozen, so 03 carries charging only. Full/unknown fields are not
            // converted into 100% or borrowed from the older V9 variants.
            match r[3] {
                2 if r[2] <= 100 => Some(Reading::Level { percent: r[2], charging: false }),
                3 => Some(Reading::ExternalPower),
                0x1a => Some(Reading::Offline),
                _ => None,
            }
        }
    }
}

fn battery(reading: Reading) -> (Option<Battery>, bool) {
    match reading {
        Reading::Level { percent, charging } => (
            Some(Battery {
                estimated_percent: None,
                percent: Some(percent),
                charging: Some(charging),
                voltage_mv: None,
                approximate: false,
                level: None,
            }),
            true,
        ),
        Reading::ExternalPower => (
            Some(Battery {
                estimated_percent: None,
                percent: None,
                charging: Some(true),
                voltage_mv: None,
                approximate: false,
                level: None,
            }),
            true,
        ),
        Reading::Offline => (None, false),
    }
}

fn snapshot(target: &Target, selected: Model, parsed: Reading) -> Snapshot {
    let (battery, connected) = battery(parsed);
    Snapshot {
        target: target.clone(), battery,
        battery_unavailable: matches!(selected, Model::MchoseX9 | Model::MchoseV9Pro)
            && parsed == Reading::Offline,
        // Charge-only samples carry their own time and no old percentage.
        battery_at: connected.then(Instant::now),
        dpi: Dpi::default(), polling_rate: Default::default(),
 sensor_mode: Default::default(), connected,
    }
}

fn firmware_request() -> [u8; 64] {
    let mut request = [0; 64];
    request[..3].copy_from_slice(&[0xaa, 1, 1]);
    request
}

fn receiver_version(reply: &[u8]) -> Option<u16> {
    if reply.len() != 64
        || reply[..2] != [0xaa, 1]
        || reply == firmware_request()
        || !reply[2..6].iter().all(|b| *b <= 9)
    {
        return None;
    }
    let decimal = reply[2..6]
        .iter()
        .map(u8::to_string)
        .collect::<String>();
    // 全零占位（0000）不是有效固件版本号，避免被永久缓存为 `< 8` 阻断电量读取。
    decimal.parse::<u16>().ok().filter(|&v| v > 0)
}

fn firmware_candidate(
    api: &HidApi,
    interfaces: &[HidInterface],
    group: &str,
) -> Option<HidInterface> {
    let candidates = interfaces
        .iter()
        .filter(|i| {
            i.vendor_id == 0x291d
                && i.product_id == 0x385d
                && i.usage_page == 0xff22
                && i.usage == 1
                && channel::collection_group(i) == group
                && descriptor::Descriptor::open(api, i)
                    .is_some_and(|caps| caps.feature_byte_report(i, 0xaa, 64))
        })
        .collect::<Vec<_>>();
    (candidates.len() == 1).then(|| candidates[0].clone())
}

fn cache_firmware_candidates(
    api: &HidApi,
    interfaces: &[HidInterface],
    controls: &[&HidInterface],
) {
    let groups = controls
        .iter()
        .filter(|i| model(i) == Some(Model::MchoseV9Pro))
        .map(|i| channel::collection_group(i))
        .collect::<BTreeSet<_>>();
    let firmware = groups.iter().filter_map(|group|
        firmware_candidate(api, interfaces, group).map(|interface| (group.clone(), interface)))
        .collect();
    cache_firmware_with(pro_cache(), &groups, firmware);
}

fn cache_firmware_with(cache: &Mutex<ProCache>, groups: &BTreeSet<String>,
    firmware: BTreeMap<String, HidInterface>) {
    let mut cache = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.firmware = firmware;
    cache.versions.retain(|group, _| groups.contains(group));
    for group in groups { cache.versions.entry(group.clone()).or_default(); }
}

fn pro_version(interface: &HidInterface) -> Result<Option<u16>, String> {
    pro_version_with(pro_cache(), interface, |firmware, request| {
        let mut channel = feature::FeatureChannel::open_with_length(firmware, 64)?;
        channel.send(request, 600)?;
        std::thread::sleep(Duration::from_millis(300));
        channel.receive(0xaa, 600)
    })
}

fn pro_version_with(cache: &Mutex<ProCache>, interface: &HidInterface,
    query: impl FnOnce(&HidInterface, &[u8]) -> Result<Vec<u8>, String>) -> Result<Option<u16>, String> {
    let group = channel::collection_group(interface);
    let entry = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
        .versions.get(&group).cloned().ok_or("接收器连接状态发生变化，请刷新后重试")?;
    let mut cached = entry.value.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let firmware = {
        let cache = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !cache.versions.get(&group).is_some_and(|current| Arc::ptr_eq(current, &entry)) {
            return Err("接收器连接状态发生变化，请刷新后重试".into());
        }
        if let Some(version) = *cached {
            return Ok(version);
        }
        cache.firmware.get(&group).cloned()
    };
    let Some(firmware) = firmware else {
        *cached = Some(None);
        return Ok(None);
    };
    let started = Instant::now();
    let result = query(&firmware, &firmware_request());
    let version = result
        .as_ref()
        .ok()
        .and_then(|reply| receiver_version(reply));
    trace::record(
        &firmware,
        BackendId::Headset,
        "query-receiver-version",
        0xaa,
        1,
        64,
        result.as_ref().map_or(0, Vec::len),
        started,
        if result.is_ok() && version.is_some() {
            trace::Outcome::Ok
        } else {
            trace::Outcome::InvalidData
        },
    );
    let cache = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !cache.versions.get(&group).is_some_and(|current| Arc::ptr_eq(current, &entry)) {
        return Err("接收器连接状态发生变化，请刷新后重试".into());
    }
    *cached = Some(version);
    Ok(version)
}

impl DeviceBackend for Headset {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let controls = candidates(api, interfaces);
        cache_firmware_candidates(api, interfaces, &controls);
        Ok(controls
            .into_iter()
            .map(|i| {
                let selected = model(i).expect("proven headset model");
                let mut target = Target::new(BackendId::Headset, i, 1);
                target.name = selected.name().into();
                target.family = DeviceFamily::Headset;
                target
            })
            .collect())
    }
    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let selected = model(target.hid()?)
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
        if target.backend != BackendId::Headset || !proven(api, target.hid()?) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let lock = channel::lock(&channel::collection_group(target.hid()?));
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if selected == Model::MchoseV9Pro {
            let primary = target.hid()?;
            let parsed = read_pro_with(primary, pro_version(primary)?, || {
                let report = enumeration::scan(api).ok()?;
                pro_fallback_with(primary, &report.interfaces, |i| {
                    descriptor::Descriptor::open(api, i).is_some_and(|caps| {
                        caps.input_output_byte_reports(i, 0x55, 64, 64)
                            || caps.initialized_input_output_report(i, 0x55, 64)
                    })
                })
            }, |i, request, timeout| exchange_battery(i, selected, request, timeout).ok().flatten())?;
            return Ok(snapshot(target, selected, parsed));
        }
        let response = exchange_battery(target.hid()?, selected, &query(), 1200)?;
        let parsed = response
            .as_deref()
            .and_then(|r| reading(selected, r))
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
        Ok(snapshot(target, selected, parsed))
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn interface(vid: u16, pid: u16, input_len: u16) -> HidInterface {
        HidInterface {
            path: "headset".into(),
            vendor_id: vid,
            product_id: pid,
            usage_page: 0xff90,
            usage: 1,
            input_len,
            output_len: 64,
            feature_len: 0,
            product: String::new(),
            serial: String::new(),
        }
    }

    fn reply(model: Model, level: u8, state: u8) -> Vec<u8> {
        let mut r = query().to_vec();
        r[2] = level;
        r[3] = state;
        if model == Model::AtkUltimate || model == Model::AtkUltra {
            r.truncate(32);
        }
        r
    }

    #[test]
    fn v9_turbo_600d_has_its_own_identity_and_conservative_charge_states() {
        let mut i = interface(0x3837, 0x600d, 64);
        assert_eq!(model(&i), Some(Model::MchoseV9Turbo));
        assert_eq!(Model::MchoseV9Turbo.name(), "MCHOSE V9 Turbo");
        i.input_len = 63; assert!(model(&i).is_none()); i.input_len = 64;
        i.feature_len = 8; assert!(model(&i).is_none()); i.feature_len = 0;
        i.usage_page = 1; assert!(model(&i).is_none()); i.usage_page = 0xff90;
        let selected = Model::MchoseV9Turbo;
        assert_eq!(reading(selected, &reply(selected, 60, 2)),
            Some(Reading::Level { percent: 60, charging: false }));
        assert_eq!(reading(selected, &reply(selected, 60, 3)), Some(Reading::ExternalPower));
        assert_eq!(reading(selected, &reply(selected, 0, 0x1a)), Some(Reading::Offline));
        for (level, state) in [(101, 2), (60, 0), (100, 4), (60, 5)] {
            assert!(reading(selected, &reply(selected, level, state)).is_none());
        }
        let frame = reply(selected, 60, 2);
        for len in 0..64 { assert!(reading(selected, &frame[..len]).is_none()); }
        assert!(reading(selected, &query()).is_none());
        i.path = r"\\?\hid#vid_3837&pid_600d&mi_00#8&one#{hid}".into();
        let mut other = i.clone(); other.path = other.path.replace("&one#", "&two#");
        assert_ne!(Target::new(BackendId::Headset, &i, 1).key,
            Target::new(BackendId::Headset, &other, 1).key);
    }

    #[test]
    fn same_protocol_accepts_only_confirmed_audio_control_collections() {
        let mut i = interface(0x373b, 0x1262, 64);
        assert_eq!(model(&i), Some(Model::AtkUltimate));
        i.product_id = 0x12d6;
        assert_eq!(model(&i), Some(Model::AtkUltra));
        i.vendor_id = 0x3837;
        i.product_id = 0x600a;
        assert_eq!(model(&i), Some(Model::MchoseV9));
        i.vendor_id = 0x291d;
        i.product_id = 0x385d;
        assert_eq!(model(&i), Some(Model::MchoseV9Pro));
        i.vendor_id = 0x3837;
        i.product_id = 0x600a;
        i.product_id = 0x6008;
        assert!(model(&i).is_none());
        i.product_id = 0x600a;
        i.usage_page = 0xff82;
        assert!(model(&i).is_none());
        i.usage_page = 0xff90;
        i.input_len = 63;
        assert!(model(&i).is_none());
        i = interface(0x373b, 0x1262, 22);
        assert!(model(&i).is_some());
        i.input_len = 21;
        assert!(model(&i).is_none());
    }

    #[test]
    fn atk_accepts_descriptor_range_and_three_known_states() {
        for model in [Model::AtkUltimate, Model::AtkUltra] {
            for size in 22..=64 {
                let mut r = reply(model, 50, 2);
                r.resize(size, 0);
                assert_eq!(
                    reading(model, &r),
                    Some(Reading::Level {
                        percent: 50,
                        charging: false
                    })
                );
            }
            assert_eq!(
                reading(model, &reply(model, 45, 3)),
                Some(Reading::Level {
                    percent: 45,
                    charging: true
                })
            );
            assert_eq!(
                reading(model, &reply(model, 99, 4)),
                Some(Reading::Level {
                    percent: 99,
                    charging: false
                })
            );
            for state in [0, 1, 5, 0x1a, 0xff] {
                assert!(reading(model, &reply(model, 50, state)).is_none());
            }
            assert!(reading(model, &reply(model, 101, 2)).is_none());
            assert!(reading(model, &reply(model, 50, 2)[..21]).is_none());
        }
    }

    #[test]
    fn mchose_preserves_external_power_offline_and_invalid_states() {
        assert_eq!(
            reading(Model::MchoseV9, &reply(Model::MchoseV9, 0, 2)),
            Some(Reading::Level {
                percent: 0,
                charging: false
            })
        );
        assert_eq!(
            reading(Model::MchoseV9, &reply(Model::MchoseV9, 80, 2)),
            Some(Reading::Level {
                percent: 80,
                charging: false
            })
        );
        for state in [0, 3] {
            assert_eq!(
                reading(Model::MchoseV9, &reply(Model::MchoseV9, 50, state)),
                Some(Reading::ExternalPower)
            );
        }
        assert_eq!(
            reading(Model::MchoseV9, &reply(Model::MchoseV9, 50, 0x1a)),
            Some(Reading::Offline)
        );
        for state in [1, 4, 0xff] {
            assert!(reading(Model::MchoseV9, &reply(Model::MchoseV9, 50, state)).is_none());
        }
        assert!(reading(Model::MchoseV9, &reply(Model::MchoseV9, 101, 2)).is_none());
        assert!(reading(Model::MchoseV9, &reply(Model::MchoseV9, 50, 2)[..63]).is_none());
    }

    #[test]
    fn echo_headers_and_conversion_remain_strict() {
        let mut r = query();
        r[2] = 50;
        r[3] = 2;
        assert!(reading(Model::MchoseV9, &r).is_some());
        r[1] = 0x0a;
        assert!(reading(Model::MchoseV9, &r).is_none());
        let (parsed_battery, connected) = battery(Reading::ExternalPower);
        assert!(connected);
        assert_eq!(parsed_battery.unwrap().charging, Some(true));
        assert!(!battery(Reading::Offline).1);
    }

    #[test]
    fn short_battery_reports_are_rejected_before_reading_fields() {
        for model in [Model::AtkUltimate, Model::AtkUltra, Model::MchoseV9, Model::MchoseV9Pro, Model::MchoseX9] {
            let frame = reply(model, 45, 2);
            let minimum = if matches!(model, Model::AtkUltimate | Model::AtkUltra) { 22 } else { 64 };
            for length in 0..minimum {
                assert_eq!(reading(model, &frame[..length]), None, "{model:?}, length {length}");
            }
            let mut oversized = frame;
            oversized.resize(65, 0);
            assert_eq!(reading(model, &oversized), None);
        }
    }

    fn x9_interface(instance: &str) -> HidInterface {
        let mut i = interface(0x3837, 0x6045, 64);
        i.path = format!(r"\\?\hid#vid_3837&pid_6045&mi_00&col06#8&{instance}&0&0005#{{hid}}");
        i.product = "MCHOSE X9".into();
        i.serial = "shared".into();
        i
    }

    #[test]
    fn x9_requires_exact_name_interface_and_one_management_collection() {
        let one = x9_interface("one"); let two = x9_interface("two");
        assert_eq!(model(&one), Some(Model::MchoseX9));
        assert!(x9_unique(&one, &[one.clone(), two.clone()]));
        assert_ne!(Target::new(BackendId::Headset, &one, 1).key,
            Target::new(BackendId::Headset, &two, 1).key);
        let mut variant = one.clone(); variant.product = "  mchose x9  ".into();
        assert_eq!(model(&variant), Some(Model::MchoseX9));
        for name in ["MCHOSE V9 PRO", "MCHOSE X9 Pro", "USB Receiver", ""] {
            variant = one.clone(); variant.product = name.into(); assert!(model(&variant).is_none());
        }
        for (page, usage, input, output) in [(0xff22, 1, 64, 64), (0xff90, 2, 64, 64),
            (0xff90, 1, 63, 64), (0xff90, 1, 64, 65)] {
            variant = one.clone(); variant.usage_page = page; variant.usage = usage;
            variant.input_len = input; variant.output_len = output; assert!(model(&variant).is_none());
        }
        variant = one.clone(); variant.path = variant.path.replace("mi_00", "mi_01");
        assert!(model(&variant).is_none());
        variant = one.clone(); variant.path = variant.path.replace("col06", "col07").replace("0005", "0006");
        variant.input_len = 0; variant.product = "USB Receiver".into();
        assert!(!x9_unique(&one, &[one.clone(), variant]));
    }

    #[test]
    fn x9_battery_field_charging_only_and_sleep_have_separate_meanings() {
        let t = Target::new(BackendId::Headset, &x9_interface("one"), 1);
        for percent in 0..=100 {
            let parsed = reading(Model::MchoseX9, &reply(Model::MchoseX9, percent, 2)).unwrap();
            let sample = snapshot(&t, Model::MchoseX9, parsed);
            assert_eq!(sample.battery.unwrap().percent, Some(percent));
            assert!(sample.connected && sample.battery_at.is_some());
        }
        let parsed = reading(Model::MchoseX9, &reply(Model::MchoseX9, 50, 3)).unwrap();
        let charging = snapshot(&t, Model::MchoseX9, parsed);
        assert!(charging.connected && charging.battery_at.is_some());
        let battery = charging.battery.unwrap();
        assert_eq!((battery.percent, battery.charging), (None, Some(true)));
        let sleeping = snapshot(&t, Model::MchoseX9, Reading::Offline);
        assert!(!sleeping.connected && sleeping.battery_unavailable);
        assert!(sleeping.battery.is_none() && sleeping.battery_at.is_none());
        assert!(reading(Model::MchoseX9, &query()).is_none());
        for state in [0, 1, 4, 5, 0xff] {
            assert!(reading(Model::MchoseX9, &reply(Model::MchoseX9, 50, state)).is_none());
        }
        assert!(reading(Model::MchoseX9, &reply(Model::MchoseX9, 101, 2)).is_none());
        assert_ne!(model(&x9_interface("one")), Some(Model::MchoseV9Pro));
    }

    #[test]
    fn battery_request_echo_cannot_become_external_power() {
        for model in [Model::AtkUltimate, Model::AtkUltra, Model::MchoseV9, Model::MchoseV9Pro] {
            assert_eq!(reading(model, &query()), None, "{model:?}");
            assert_eq!(reading(model, &reply(model, 1, 2)),
                Some(Reading::Level { percent: 1, charging: false }));
        }
        assert_eq!(reading(Model::MchoseV9, &reply(Model::MchoseV9, 0, 0)), Some(Reading::ExternalPower));
        assert_eq!(reading(Model::MchoseV9, &reply(Model::MchoseV9, 1, 3)), Some(Reading::ExternalPower));
        assert_eq!(reading(Model::MchoseV9Pro, &reply(Model::MchoseV9Pro, 0, 0)),
            Some(Reading::Level { percent: 0, charging: true }));
        assert_eq!(reading(Model::MchoseV9Pro, &reply(Model::MchoseV9Pro, 1, 3)),
            Some(Reading::Level { percent: 1, charging: true }));
    }

    #[test]
    fn receiver_version_uses_decimal_concatenation_and_rejects_echoes() {
        let mut reply = firmware_request();
        reply[2..6].copy_from_slice(&[0, 0, 0, 8]);
        assert_eq!(receiver_version(&reply), Some(8));
        reply[2..6].copy_from_slice(&[0, 1, 2, 3]);
        assert_eq!(receiver_version(&reply), Some(123));
        // 全零版本与非法非十进制数字位均拒绝，避免误判为低于 0008。
        reply[2..6].copy_from_slice(&[0, 0, 0, 0]);
        assert!(receiver_version(&reply).is_none());
        reply[2..6].copy_from_slice(&[0, 0, 10, 8]);
        assert!(receiver_version(&reply).is_none());
        let mut echo = firmware_request();
        echo[2] = 0xff;
        assert!(receiver_version(&echo).is_none());
        assert!(receiver_version(&firmware_request()).is_none());
        let mut short = firmware_request().to_vec();
        short.truncate(63);
        assert!(receiver_version(&short).is_none());
        reply[1] = 2;
        assert!(receiver_version(&reply).is_none());
    }

    fn firmware_reply(version: u8) -> Vec<u8> {
        let mut reply = vec![0; 64];
        reply[..6].copy_from_slice(&[0xaa, 1, 0, 0, 0, version]);
        reply
    }

    fn firmware_fixture(path: &str) -> (HidInterface, BTreeSet<String>, BTreeMap<String, HidInterface>) {
        let mut control = interface(0x291d, 0x385d, 64);
        control.path = path.into();
        let group = channel::collection_group(&control);
        let mut firmware = control.clone();
        firmware.usage_page = 0xff22;
        firmware.feature_len = 64;
        (control, [group.clone()].into(), [(group, firmware)].into())
    }

    #[test]
    fn stale_firmware_reply_cannot_authorize_a_rediscovered_receiver() {
        let cache = Mutex::new(ProCache::default());
        let (control, groups, firmware) = firmware_fixture("pro-receiver-one");
        cache_firmware_with(&cache, &groups, firmware.clone());
        let stale = pro_version_with(&cache, &control, |_, request| {
            assert_eq!(request.len(), 64);
            assert_eq!(&request[..3], &[0xaa, 1, 1]);
            assert!(request[3..].iter().all(|byte| *byte == 0));
            cache_firmware_with(&cache, &BTreeSet::new(), BTreeMap::new());
            cache_firmware_with(&cache, &groups, firmware);
            Ok(firmware_reply(8))
        });
        assert!(stale.is_err());
        assert_eq!(pro_version_with(&cache, &control, |_, _| Ok(firmware_reply(7))), Ok(Some(7)));
    }

    #[test]
    fn unchanged_firmware_epoch_queries_once_and_keeps_unknown_results_cached() {
        for version in [None, Some(7), Some(8)] {
            let cache = Mutex::new(ProCache::default());
            let (control, groups, firmware) = firmware_fixture("pro-receiver-one");
            cache_firmware_with(&cache, &groups, firmware.clone());
            assert_eq!(pro_version_with(&cache, &control, |_, _| match version {
                Some(version) => Ok(firmware_reply(version)),
                None => Err("scripted timeout".into()),
            }), Ok(version.map(u16::from)));
            cache_firmware_with(&cache, &groups, firmware);
            assert_eq!(pro_version_with(&cache, &control, |_, _| panic!("repeated firmware query")),
                Ok(version.map(u16::from)));
        }
    }

    #[test]
    fn missing_firmware_collection_keeps_the_documented_no_retry_policy() {
        let cache = Mutex::new(ProCache::default());
        let (control, groups, firmware) = firmware_fixture("pro-receiver-one");
        cache_firmware_with(&cache, &groups, BTreeMap::new());
        assert_eq!(pro_version_with(&cache, &control, |_, _| panic!("no proven firmware collection")), Ok(None));
        cache_firmware_with(&cache, &groups, firmware.clone());
        assert_eq!(pro_version_with(&cache, &control, |_, _| panic!("unexpected retry")), Ok(None));
        cache_firmware_with(&cache, &BTreeSet::new(), BTreeMap::new());
        cache_firmware_with(&cache, &groups, firmware);
        assert_eq!(pro_version_with(&cache, &control, |_, _| Ok(firmware_reply(8))), Ok(Some(8)));
    }

    #[test]
    fn removal_of_another_receiver_does_not_invalidate_an_in_flight_version() {
        let cache = Mutex::new(ProCache::default());
        let (first, groups, firmware) = firmware_fixture("pro-receiver-one");
        let (second, second_groups, second_firmware) = firmware_fixture("pro-receiver-two");
        let all_groups = groups.union(&second_groups).cloned().collect();
        let mut all_firmware = firmware.clone();
        all_firmware.extend(second_firmware);
        cache_firmware_with(&cache, &all_groups, all_firmware);
        assert_eq!(pro_version_with(&cache, &first, |_, _| {
            assert_eq!(pro_version_with(&cache, &second, |_, _| Ok(firmware_reply(7))), Ok(Some(7)));
            cache_firmware_with(&cache, &groups, firmware);
            Ok(firmware_reply(8))
        }), Ok(Some(8)));
        assert!(pro_version_with(&cache, &second, |_, _| panic!("removed receiver queried")).is_err());
    }

    #[test]
    fn concurrent_first_reads_share_one_firmware_query() {
        let cache = Mutex::new(ProCache::default());
        let (control, groups, firmware) = firmware_fixture("pro-receiver-one");
        cache_firmware_with(&cache, &groups, firmware);
        let (entered_send, entered_receive) = std::sync::mpsc::channel();
        let (release_send, release_receive) = std::sync::mpsc::channel();
        let (second_send, second_receive) = std::sync::mpsc::channel();
        let queries = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let cache = &cache;
            let control = &control;
            let queries = &queries;
            let first = scope.spawn(move || pro_version_with(cache, control, |_, _| {
                queries.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                entered_send.send(()).unwrap();
                release_receive.recv_timeout(Duration::from_secs(2)).unwrap();
                Ok(firmware_reply(8))
            }));
            entered_receive.recv_timeout(Duration::from_secs(2)).unwrap();
            let second = scope.spawn(move || {
                second_send.send(()).unwrap();
                pro_version_with(cache, control, |_, _| {
                    queries.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok(firmware_reply(7))
                })
            });
            second_receive.recv_timeout(Duration::from_secs(2)).unwrap();
            release_send.send(()).unwrap();
            assert_eq!(first.join().unwrap(), Ok(Some(8)));
            assert_eq!(second.join().unwrap(), Ok(Some(8)));
        });
        assert_eq!(queries.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}

#[cfg(test)]
#[path = "headset/v9pro_tests.rs"]
mod v9pro_tests;
