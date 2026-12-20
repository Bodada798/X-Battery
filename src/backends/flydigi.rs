//! Read-only Flydigi APEX5, APEX 6 and Vader 5 Pro GET_INFO battery queries.
//!
//! Only the exact controller collection and Report IDs are queried. The backend
//! has no IMU, rumble, trigger, lighting, mode or configuration operations.

use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct Flydigi;

const READ_TIMEOUT_MS: u32 = 1_000;
const VADER_5_PRO: &str = "Flydigi Vader 5 Pro";

/// Only suppress a redundant, empty display row. Never merge slot-based
/// history or settings with HID identities: Windows can reassign the slot.
pub(crate) fn redundant_slot<'a>(
    snapshots: impl IntoIterator<Item = &'a Snapshot>,
    now: Instant,
) -> Option<&'a str> {
    let mut slot = None;
    let mut controller = None;
    for s in snapshots.into_iter().filter(|s| s.connected) {
        match &s.target.endpoint {
            Endpoint::XInput {
                usb_id: Some((0x37d7, 0x2401)),
                ..
            } if s.target.backend == BackendId::XInput => {
                if slot.is_some() || s.battery.is_some() || !s.battery_unavailable {
                    return None;
                }
                slot = Some(s.target.key.as_str());
            }
            Endpoint::Hid(i)
                if s.target.backend == BackendId::Flydigi
                    && (i.vendor_id, i.product_id) == (0x37d7, 0x2401) =>
            {
                if controller.is_some() {
                    return None;
                }
                controller = Some(s);
            }
            _ => {}
        }
    }
    let sample = controller?;
    if !sample.target.verified_identity
        || sample.battery.as_ref()?.display_percent().is_none()
        || now.saturating_duration_since(sample.battery_at?) >= sample.target.sample_lifetime()
    {
        return None;
    }
    slot
}

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x37d7
        && matches!(interface.product_id, 0x2501 | 0x2502 | 0x2401)
        && interface.usage_page == 0xffa0
        && interface.usage == 1
}

fn control(interface: &HidInterface) -> bool {
    if !management(interface) {
        return false;
    }
    match interface.product_id {
        0x2501 => interface.input_len == 32 && interface.output_len == 32,
        0x2502 => {
            interface.product.trim().eq_ignore_ascii_case("Flydigi APEX 6")
                && (interface.input_len, interface.output_len, interface.feature_len) == (33, 33, 0)
        }
        0x2401 => {
            interface.product == VADER_5_PRO
                && (
                    interface.input_len,
                    interface.output_len,
                    interface.feature_len,
                ) == (33, 33, 0)
                && crate::hid::path_ids(&interface.path) == (Some(0x37d7), Some(0x2401))
                && interface
                    .path
                    .to_ascii_lowercase()
                    .split('#')
                    .nth(1)
                    .is_some_and(|hardware| {
                        let mut fields =
                            hardware.split('&').filter(|field| field.starts_with("mi_"));
                        fields.next() == Some("mi_02") && fields.next().is_none()
                    })
        }
        _ => false,
    }
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|interface| {
            control(interface)
                && interfaces
                    .iter()
                    .filter(|other| {
                        management(other)
                            && channel::collection_group(interface)
                                == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    control(interface)
        && descriptor::Descriptor::open(api, interface).is_some_and(|caps| {
            if matches!(interface.product_id, 0x2401 | 0x2502) {
                caps.single_input_output_byte_report_ids(interface, 33, 33) == Some((0, 0))
            } else {
                caps.only_reports(interface, 4, 32, 3, 32)
            }
        })
}

fn request(interface: &HidInterface) -> Vec<u8> {
    let mut frame = vec![0; usize::from(interface.output_len)];
    if interface.product_id == 0x2502 {
        frame[..5].copy_from_slice(&[0, 0x5a, 0xa5, 1, 2]);
        frame[32] = frame[3..32]
            .iter()
            .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
        return frame;
    }
    let id = if interface.product_id == 0x2401 { 0 } else { 3 };
    frame[..6].copy_from_slice(&[id, 0x5a, 0xa5, 1, 2, 3]);
    frame
}

fn battery(interface: &HidInterface, reply: &[u8]) -> Option<Battery> {
    match interface.product_id {
        0x2401 => vader_battery(reply),
        0x2501 => apex_battery(reply),
        0x2502 => apex6_battery(reply),
        _ => None,
    }
}

fn apex6_battery(reply: &[u8]) -> Option<Battery> {
    if reply.len() != 33
        || reply[..6] != [0, 0x5a, 0xa5, 1, 1, 0]
        || !matches!(reply[6], 149..=152)
        || !matches!(reply[7], 1..=3)
    {
        return None;
    }
    let raw = reply[12] & 0x0f;
    let charging = reply[12] >> 4;
    if raw > 10 || charging > 1 {
        return None;
    }
    Some(Battery {
        percent: None,
        estimated_percent: Some(if raw <= 5 { raw * 20 } else { raw * 10 }),
        charging: Some(charging == 1),
        voltage_mv: None,
        approximate: true,
        level: None,
    })
}

fn vader_battery(reply: &[u8]) -> Option<Battery> {
    // Windows includes the unnumbered report's zero slot. The GPA6 response
    // has one packet (index 0), device 0x82 and observed connection mode 1.
    if reply.len() != 33
        || reply[..8] != [0, 0x5a, 0xa5, 1, 1, 0, 0x82, 1]
        || reply[3..32].iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != reply[32]
    {
        return None;
    }
    let tier = reply[12] & 0x0f;
    let charging = reply[12] >> 4;
    if tier > 10 || charging > 1 {
        return None;
    }
    Some(Battery {
        percent: None,
        estimated_percent: Some(tier * 10),
        charging: Some(charging == 1),
        voltage_mv: None,
        approximate: true,
        level: None,
    })
}

fn apex_battery(reply: &[u8]) -> Option<Battery> {
    if reply.len() != 32
        || reply[..7] != [4, 0x5a, 0xa5, 1, 1, 0, 0x80]
        || !matches!(reply[7], 1 | 2)
    {
        return None;
    }
    let tier = reply[12] & 0x0f;
    let charging = reply[12] >> 4;
    if charging > 1 {
        return None;
    }
    if charging == 1 {
        // The vendor uses charging as a sentinel; it is not a sixth tier and
        // must not become a fabricated 120% or zero reading.
        return Some(Battery {
            percent: None,
            estimated_percent: None,
            charging: Some(true),
            voltage_mv: None,
            approximate: true,
            level: None,
        });
    }
    if tier > 5 {
        return None;
    }
    Some(Battery {
        percent: None,
        estimated_percent: Some(tier * 20),
        charging: Some(false),
        voltage_mv: None,
        approximate: true,
        level: None,
    })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::Flydigi, interface, 0);
    target.name = match interface.product_id {
        0x2401 => VADER_5_PRO,
        0x2502 => "Flydigi APEX 6",
        _ => "Flydigi APEX5",
    }
    .into();
    target.family = DeviceFamily::Gamepad;
    target.verified_identity = interface.product_id == 0x2501;
    target
}

fn read_with(
    target: &Target,
    mut exchange: impl FnMut(&[u8], u32) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let interface = target.hid()?;
    if target.backend != BackendId::Flydigi || target.address != 0 || !control(interface) {
        return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
    }
    let reply = exchange(&request(interface), READ_TIMEOUT_MS).ok_or_else(|| {
        crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string()
    })?;
    let battery = battery(interface, &reply).ok_or_else(|| {
        crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string()
    })?;
    let mut confirmed = target.clone();
    confirmed.verified_identity = true;
    Ok(Snapshot {
        target: confirmed,
        battery: Some(battery),
        battery_at: Some(Instant::now()),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for Flydigi {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|interface| proven(api, interface))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        if target.backend != BackendId::Flydigi || target.address != 0 || !control(interface) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let scan = enumeration::scan(api)?;
        let interface = candidates(&scan.interfaces)
            .into_iter()
            .find(|current| {
                current.path.eq_ignore_ascii_case(&interface.path)
                    && current.product_id == interface.product_id
                    && current.product == interface.product
                    && current.serial == interface.serial
                    && proven(api, current)
            })
            .ok_or_else(|| {
                crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string()
            })?;
        let mut device = HidDevice::open(interface)?;
        read_with(target, |request, timeout| {
            let started = Instant::now();
            // transact keeps the Windows ID slot for both protocols.
            let response = device.transact(request, timeout, |reply| {
                battery(interface, reply).is_some()
            });
            trace::record(
                interface,
                BackendId::Flydigi,
                "query-battery",
                if matches!(interface.product_id, 0x2401 | 0x2502) { 0 } else { 4 },
                request[0],
                request.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                if response.is_some() {
                    trace::Outcome::Ok
                } else {
                    trace::Outcome::NoReply
                },
            );
            response
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface() -> HidInterface {
        HidInterface {
            path: r"\\?\hid#vid_37d7&pid_2501&mi_01&col03#8&unit-a&0003#{hid}".into(),
            vendor_id: 0x37d7,
            product_id: 0x2501,
            usage_page: 0xffa0,
            usage: 1,
            input_len: 32,
            output_len: 32,
            feature_len: 0,
            serial: "shared".into(),
            product: "Flydigi APEX5".into(),
        }
    }

    fn reply(tier: u8, charging: u8) -> Vec<u8> {
        let mut frame = vec![4, 0x5a, 0xa5, 1, 1, 0, 0x80, 1];
        frame.resize(32, 0);
        frame[12] = tier | (charging << 4);
        frame
    }

    #[test]
    fn exact_get_info_request_and_five_estimated_levels() {
        assert_eq!(&request(&interface())[..8], &[3, 0x5a, 0xa5, 1, 2, 3, 0, 0]);
        assert!(request(&interface())[6..].iter().all(|byte| *byte == 0));
        for tier in 0..=5 {
            let battery = apex_battery(&reply(tier, 0)).unwrap();
            assert_eq!(battery.percent, None);
            assert_eq!(battery.estimated_percent, Some(tier * 20));
            assert_eq!(battery.charging, Some(false));
            assert!(battery.approximate);
        }
    }

    #[test]
    fn charging_sentinel_never_becomes_a_sixth_percentage() {
        let battery = apex_battery(&reply(6, 1)).unwrap();
        assert_eq!(battery.percent, None);
        assert_eq!(battery.estimated_percent, None);
        assert_eq!(battery.charging, Some(true));
    }

    fn apex6() -> HidInterface {
        HidInterface {
            path: r"\\?\hid#vid_37d7&pid_2502&mi_02#8&unit-a&0000#{hid}".into(),
            product: "Flydigi APEX 6".into(),
            product_id: 0x2502,
            input_len: 33,
            output_len: 33,
            ..interface()
        }
    }

    fn apex6_reply(level: u8, charging: u8) -> Vec<u8> {
        let mut frame = vec![0; 33];
        frame[..9].copy_from_slice(&[0, 0x5a, 0xa5, 1, 1, 0, 150, 2, 1]);
        frame[12] = level | (charging << 4);
        frame
    }

    #[test]
    fn apex6_uses_exact_gpa6_query_and_validates_levels() {
        let interface = apex6();
        assert!(control(&interface));
        let packet = request(&interface);
        assert_eq!(&packet[..5], &[0, 0x5a, 0xa5, 1, 2]);
        assert!(packet[5..32].iter().all(|byte| *byte == 0));
        assert_eq!(packet[32], packet[3..32].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
        for level in 0..=10 {
            let battery = apex6_battery(&apex6_reply(level, 0)).unwrap();
            assert_eq!(battery.estimated_percent, Some(if level <= 5 { level * 20 } else { level * 10 }));
            assert!(battery.approximate);
        }
        assert_eq!(apex6_battery(&apex6_reply(4, 1)).unwrap().charging, Some(true));
        for frame in [
            apex6_reply(11, 0),
            apex6_reply(1, 2),
            { let mut frame = apex6_reply(1, 0); frame[6] = 148; frame },
            { let mut frame = apex6_reply(1, 0); frame[7] = 4; frame },
            apex6_reply(1, 0)[..32].to_vec(),
            reply(3, 0),
        ] {
            assert!(apex6_battery(&frame).is_none(), "{frame:?}");
        }
        let reading = target(&interface);
        assert_eq!(reading.name, "Flydigi APEX 6");
        assert_eq!(reading.family, DeviceFamily::Gamepad);
        assert!(!reading.verified_identity);
    }

    #[test]
    fn malformed_headers_modes_flags_and_tiers_are_rejected() {
        let valid = reply(3, 0);
        for (offset, values) in [
            (0, vec![0, 3, 5, 0xff]),
            (1, vec![0, 0x59, 0xff]),
            (2, vec![0, 0xa4, 0xff]),
            (3, vec![0, 2, 0xff]),
            (4, vec![0, 2, 0xff]),
            (5, vec![1, 0xff]),
            (6, vec![0, 0x81, 0xff]),
            (7, vec![0, 3, 0xff]),
            (12, vec![0x06, 0x20, 0x25, 0xff]),
        ] {
            for value in values {
                let mut frame = valid.clone();
                frame[offset] = value;
                assert!(apex_battery(&frame).is_none(), "{frame:?}");
            }
        }
        for frame in [
            vec![],
            valid[..31].to_vec(),
            [valid, vec![0]].concat(),
            request(&interface()),
        ] {
            assert!(apex_battery(&frame).is_none());
        }
    }

    #[test]
    fn exact_identity_collection_capacities_and_report_ids_are_required() {
        let valid = interface();
        assert!(control(&valid));
        for (vid, pid, page, usage, input, output) in [
            (0x37d7, 0x2502, 0xffa0, 1, 32, 32),
            (0x37d7, 0x2501, 0xffa1, 1, 32, 32),
            (0x37d7, 0x2501, 0xffa0, 2, 32, 32),
            (0x37d7, 0x2501, 0xffa0, 1, 31, 32),
            (0x37d7, 0x2501, 0xffa0, 1, 32, 31),
        ] {
            let mut wrong = valid.clone();
            wrong.vendor_id = vid;
            wrong.product_id = pid;
            wrong.usage_page = page;
            wrong.usage = usage;
            wrong.input_len = input;
            wrong.output_len = output;
            assert!(!control(&wrong));
        }
        assert_eq!(target(&valid).name, "Flydigi APEX5");
        assert_eq!(target(&valid).family, DeviceFamily::Gamepad);
    }

    #[test]
    fn one_request_returns_level_or_charging_without_extra_commands() {
        let target = target(&interface());
        let mut calls = 0;
        let reading = read_with(&target, |frame, timeout| {
            calls += 1;
            assert_eq!(frame, &request(&interface()));
            assert_eq!(timeout, READ_TIMEOUT_MS);
            Some(reply(4, 0))
        })
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(
            reading
                .battery
                .as_ref()
                .and_then(|battery| battery.display_percent())
                .map(|percent| (percent.value, percent.approximate)),
            Some((80, true))
        );
        assert!(read_with(&target, |_, _| Some(vec![0; 32])).is_err());
        assert!(read_with(&target, |_, _| None).is_err());
    }

    fn vader() -> HidInterface {
        HidInterface {
            path: r"\\?\hid#vid_37d7&pid_2401&mi_02#8&unit-a&0&0000#{hid}".into(),
            product: VADER_5_PRO.into(),
            product_id: 0x2401,
            input_len: 33,
            output_len: 33,
            ..interface()
        }
    }

    #[test]
    fn only_a_unique_empty_matching_xinput_slot_can_be_hidden() {
        let hid = read_with(&target(&vader()), |_, _| Some(vader_reply(8, |_| {}))).unwrap();
        let now = hid.battery_at.unwrap();
        let mut slot = hid.clone();
        slot.target = xinput::target(2);
        slot.battery = None;
        slot.battery_at = None;
        slot.battery_unavailable = true;
        assert_eq!(redundant_slot([&hid, &slot], now), None);
        slot.target.endpoint = Endpoint::XInput {
            slot: 2,
            usb_id: Some((0x37d7, 0x2401)),
        };
        assert_eq!(
            redundant_slot([&slot, &hid], now),
            Some(slot.target.key.as_str())
        );
        assert_eq!(
            redundant_slot([&slot, &hid], now + hid.target.sample_lifetime()),
            None
        );
        assert_eq!(redundant_slot([&slot, &hid, &hid], now), None);
        assert_eq!(redundant_slot([&slot, &hid, &slot], now), None);
        let mut other = slot.clone();
        other.target.endpoint = Endpoint::XInput {
            slot: 1,
            usb_id: Some((0x37d7, 0x2501)),
        };
        assert_eq!(redundant_slot([&other, &hid], now), None);
        assert_eq!(
            redundant_slot([&other, &hid, &slot], now),
            Some(slot.target.key.as_str())
        );
        slot.battery = hid.battery.clone();
        assert_eq!(redundant_slot([&slot, &hid], now), None);
    }

    // Synthetic: retain the observed header and level, omit the device address
    // and firmware information, and recalculate the checksum after each edit.
    fn vader_reply(level: u8, edit: impl FnOnce(&mut [u8])) -> Vec<u8> {
        let mut frame = vec![0; 33];
        frame[..8].copy_from_slice(&[0, 0x5a, 0xa5, 1, 1, 0, 0x82, 1]);
        frame[12] = level;
        edit(&mut frame);
        frame[32] = frame[3..32].iter().map(|b| u16::from(*b)).sum::<u16>() as u8;
        frame
    }

    #[test]
    fn vader_query_is_unnumbered_and_levels_are_tenths_not_apex_fifths() {
        let candidate = target(&vader());
        assert!(!candidate.verified_identity);
        for charging in [0, 1] {
            for tier in 0..=10 {
                let sample = read_with(&candidate, |packet, _| {
                    assert_eq!(packet.len(), 33);
                    assert_eq!(&packet[..6], &[0, 0x5a, 0xa5, 1, 2, 3]);
                    assert!(packet[6..].iter().all(|b| *b == 0));
                    Some(vader_reply(charging << 4 | tier, |_| {}))
                })
                .unwrap();
                assert!(sample.target.verified_identity && sample.connected);
                assert_eq!(sample.target.name, VADER_5_PRO);
                assert_eq!(sample.target.family, DeviceFamily::Gamepad);
                let b = sample.battery.unwrap();
                assert!(b.approximate && b.percent.is_none());
                assert_eq!(b.estimated_percent, Some(tier * 10));
                assert_eq!(b.charging, Some(charging == 1));
            }
        }
    }

    #[test]
    fn vader_rejects_cross_model_corrupt_short_unsolicited_and_unknown_reports() {
        let sample = target(&vader());
        for (offset, value) in [
            (0, 4),
            (1, 0),
            (2, 0),
            (3, 0xef),
            (4, 2),
            (5, 1),
            (6, 0x80),
            (6, 0x90),
            (7, 0),
            (7, 2),
            (12, 11),
            (12, 0x20),
            (12, 0xff),
        ] {
            let r = vader_reply(7, |r| r[offset] = value);
            assert!(read_with(&sample, |_, _| Some(r.clone())).is_err());
        }
        let valid = vader_reply(10, |_| {});
        let mut corrupt = valid.clone();
        corrupt[12] = 9;
        for r in [
            valid[..32].to_vec(),
            [valid, vec![0]].concat(),
            corrupt,
            reply(3, 0),
            request(&vader()),
        ] {
            assert!(read_with(&sample, |_, _| Some(r.clone())).is_err());
        }
        assert!(read_with(&sample, |_, _| None).is_err());
    }

    #[test]
    fn vader_requires_exact_management_interface_and_isolates_receivers() {
        let i = vader();
        let other = HidInterface {
            path: i.path.replace("unit-a", "unit-b"),
            ..i.clone()
        };
        assert_eq!(candidates(&[i.clone(), other.clone()]).len(), 2);
        assert_ne!(target(&i).key, target(&other).key);
        let wrong_length = HidInterface {
            input_len: 32,
            ..i.clone()
        };
        assert!(candidates(&[i.clone(), wrong_length.clone()]).is_empty());
        for wrong in [
            wrong_length,
            HidInterface {
                path: i.path.replace("mi_02", "mi_03"),
                ..i.clone()
            },
            HidInterface {
                product: "Flydigi APEX5".into(),
                ..i.clone()
            },
            HidInterface {
                usage_page: 0xffee,
                usage: 0,
                ..i.clone()
            },
            HidInterface {
                output_len: 32,
                ..i.clone()
            },
            HidInterface {
                feature_len: 33,
                ..i.clone()
            },
        ] {
            assert!(read_with(&target(&wrong), |_, _| panic!("wrong interface")).is_err());
        }
    }
}
