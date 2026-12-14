//! NuPhyIO battery read, independently implemented from BatteryHub's protocol notes.
//! Pinned source and hardware-validation limits: docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct Nuphy;
const LENGTH: u16 = 65;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn model(i: &HidInterface) -> Option<&'static str> {
    if i.vendor_id != 0x19f5 { return None; }
    match i.product_id {
        0x1037 => Some("NuPhy Node 100 LP"),
        0xa011 | 0x8f01 => Some("NuPhy WH80"),
        0x2620 => Some("NuPhy Kick75 IO"),
        0x8f0b => Some("RK T98 2.4G"),
        _ => None,
    }
}

fn management(i: &HidInterface) -> bool {
    model(i).is_some() && i.usage_page == 1 && i.usage == 0
}

fn control(i: &HidInterface) -> bool {
    management(i) && i.input_len == LENGTH && i.output_len == LENGTH && i.feature_len == 0
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces.iter().filter(|i| control(i) && interfaces.iter().filter(|other|
        management(other) && channel::collection_group(i) == channel::collection_group(other)
    ).count() == 1).collect()
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i) && descriptor::Descriptor::open(api, i)
        .is_some_and(|d| d.only_reports(i, 0, LENGTH, 0, LENGTH))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::Nuphy, i, 0);
    t.name = model(i).unwrap_or("NuPhy Keyboard").into();
    t.family = DeviceFamily::Keyboard;
    t
}

fn request() -> [u8; LENGTH as usize] {
    let mut frame = [0; LENGTH as usize];
    frame[..9].copy_from_slice(&[0, 0x55, 5, 0, 0x21, 1, 0x20, 0, 0]);
    frame
}

fn battery(frame: &[u8]) -> Option<Battery> {
    // The descriptor-proven zero Report ID is removed by the transport.
    if frame.len() != 64 || frame[..2] != [0xaa, 5]
        || frame[4..8] != [1, 0x20, 0, 0]
        || frame[4..].iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != frame[3] { return None; }
    let raw = frame[8] ^ frame[2];
    if raw & 0x7f > 100 { return None; }
    // NuPhyIO reports coarse ten-point levels; do not advertise 1% accuracy.
    Some(Battery { percent: Some(raw & 0x7f), charging: Some(raw & 0x80 != 0),
        estimated_percent: None, voltage_mv: None, approximate: true, level: None })
}

fn read_with(t: &Target, exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::Nuphy || t.address != 0 || !control(i) || t.key != target(i).key {
        return Err(UNAVAILABLE.into());
    }
    let frame = exchange(&request()).ok_or(UNAVAILABLE)?;
    let battery = battery(&frame).ok_or(UNAVAILABLE)?;
    let mut target = target(i); target.verified_identity = true;
    Ok(Snapshot { target, battery: Some(battery), battery_at: Some(Instant::now()),
        connected: true, battery_unavailable: false, dpi: Dpi::default(),
        polling_rate: Default::default(), sensor_mode: Default::default() })
}

impl DeviceBackend for Nuphy {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces).into_iter().filter(|i| proven(api, i)).map(target).collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::Nuphy || !control(i) { return Err(UNAVAILABLE.into()); }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let interfaces = enumeration::scan(api)?.interfaces;
        let current = candidates(&interfaces).into_iter().find(|current|
            current.path.eq_ignore_ascii_case(&i.path) && current.serial == i.serial && proven(api, current))
            .ok_or(UNAVAILABLE)?;
        let mut device = HidDevice::open(current)?;
        read_with(t, |packet| {
            let started = Instant::now();
            let mut remaining = 32u8;
            let response = device.transact_with_input_report(packet, 0, 600, |frame| {
                remaining = remaining.saturating_sub(1);
                battery(frame).is_some() || remaining == 0
            });
            trace::record(current, BackendId::Nuphy, "query-battery", 0, 5, packet.len(),
                response.as_ref().map_or(0, Vec::len), started, match response.as_deref() {
                    Some(frame) if battery(frame).is_some() => trace::Outcome::Ok,
                    Some(_) => trace::Outcome::InvalidData, None => trace::Outcome::NoReply,
                });
            response
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface(pid: u16, instance: &str) -> HidInterface {
        HidInterface { path: format!(r"\\?\hid#vid_19f5&pid_{pid:04x}&mi_01&col01#8&{instance}&0001#{{hid}}"),
            vendor_id: 0x19f5, product_id: pid, usage_page: 1, usage: 0,
            input_len: LENGTH, output_len: LENGTH, feature_len: 0, product: String::new(), serial: "same".into() }
    }

    fn reply(value: u8) -> Vec<u8> {
        let mut r = vec![0; 64]; r[..9].copy_from_slice(&[0xaa, 5, 0, 0, 1, 0x20, 0, 0, value]);
        r[3] = r[4..].iter().fold(0u8, |a, b| a.wrapping_add(*b)); r
    }

    #[test]
    fn complete_checksum_validated_reply_keeps_coarse_zero_and_charge() {
        for value in [0, 50, 100, 0x80, 0x80 | 50, 0x80 | 100] {
            let r = reply(value); let b = battery(&r).unwrap();
            assert_eq!(b.percent, Some(value & 0x7f)); assert!(b.approximate);
            assert_eq!(b.charging, Some(value & 0x80 != 0));
            for len in 0..64 { assert!(battery(&r[..len]).is_none()); }
            let mut long = r; long.push(0); assert!(battery(&long).is_none());
        }
        assert!(battery(&request()).is_none()); assert!(battery(&request()[1..]).is_none());
        assert!(battery(&reply(101)).is_none()); assert!(battery(&reply(255)).is_none());
        for index in [0, 1, 3, 4, 5, 6, 7, 63] {
            let mut r = reply(80); r[index] ^= 1; assert!(battery(&r).is_none());
        }
        // NuPhyIO 2.2.7 XOR 混淆帧：frame[2] 为密钥，校验和基于传输字节计算。
        let mut xor_frame = reply((0x80 | 70) ^ 0x5a);
        xor_frame[2] = 0x5a;
        let b = battery(&xor_frame).unwrap();
        assert_eq!(b.percent, Some(70));
        assert_eq!(b.charging, Some(true));
        assert_eq!(model(&interface(0x1037, "n100")), Some("NuPhy Node 100 LP"));
        assert_eq!(model(&interface(0x8f0b, "rkt98")), Some("RK T98 2.4G"));
    }

    #[test]
    fn separate_units_and_transports_are_not_merged_by_model_or_serial() {
        let interfaces = [interface(0xa011, "one"), interface(0x8f01, "one"),
            interface(0x8f01, "two"), interface(0x2620, "three")];
        assert_eq!(candidates(&interfaces).len(), 4);
        let keys: std::collections::BTreeSet<_> = interfaces.iter().map(|i| target(i).key).collect();
        assert_eq!(keys.len(), 4);
        let t = target(&interfaces[0]);
        for value in [80, 70] {
            let s = read_with(&t, |packet| {
                assert_eq!(packet.len(), 65);
                assert_eq!(&packet[..9], &[0, 0x55, 5, 0, 0x21, 1, 0x20, 0, 0]);
                assert!(packet[9..].iter().all(|b| *b == 0)); Some(reply(value))
            }).unwrap();
            assert_eq!(s.battery.unwrap().percent, Some(value));
            assert!(s.battery_at.is_some() && s.target.verified_identity);
            assert!(!s.dpi.writable && !s.polling_rate.writable);
        }
        assert!(read_with(&t, |_| None).is_err());
    }

    #[test]
    fn non_management_ambiguous_and_forged_targets_cannot_query() {
        let i = interface(0x8f01, "one");
        let mut sibling = i.clone(); sibling.input_len = 0;
        assert!(candidates(&[i.clone(), sibling]).is_empty());
        for change in [|i: &mut HidInterface| i.product_id = 0x1234,
            |i: &mut HidInterface| i.vendor_id = 0x3837,
            |i: &mut HidInterface| i.usage = 6,
            |i: &mut HidInterface| i.usage_page = 0xff01,
            |i: &mut HidInterface| i.input_len = 64,
            |i: &mut HidInterface| i.output_len = 64,
            |i: &mut HidInterface| i.feature_len = 65] {
            let mut wrong = i.clone(); change(&mut wrong);
            assert!(candidates(std::slice::from_ref(&wrong)).is_empty());
            assert!(read_with(&target(&wrong), |_| panic!("out of scope")).is_err());
        }
        for change in [|t: &mut Target| t.backend = BackendId::MchoseK99,
            |t: &mut Target| t.address = 1, |t: &mut Target| t.key.push('x')] {
            let mut wrong = target(&i); change(&mut wrong);
            assert!(read_with(&wrong, |_| panic!("forged target")).is_err());
        }
    }
}
