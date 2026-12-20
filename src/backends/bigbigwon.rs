//! Read-only BIGBIG WON / MOJHON controller battery query.
//!
//! `413D:2104` exposes the controller as XInput plus a vendor configuration
//! collection (`FF7A:0001`, 65-byte Windows input/output buffers). The private
//! exchange is `A5 <length> <command> <payload...> <sum>`. Only the documented
//! power query `A5 04 04 AD` is sent; its reply is
//! `A5 06 04 <percent> <charging> <sum>`.

use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct BigBigWon;

const VID: u16 = 0x413d;
const PID: u16 = 0x2104;
const LENGTH: u16 = 65;
const WIRE_LENGTH: usize = 64;
const REPLY_TIMEOUT_MS: u32 = 800;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == VID
        && interface.product_id == PID
        && interface.usage_page == 0xff7a
        && interface.usage == 1
}

fn control(interface: &HidInterface) -> bool {
    management(interface)
        && interface.input_len == LENGTH
        && interface.output_len == LENGTH
        && interface.feature_len == 0
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|interface| {
            control(interface)
                && interfaces
                    .iter()
                    .filter(|other| {
                        control(other)
                            && channel::collection_group(interface)
                                == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn descriptor_gate(
    interface: &HidInterface,
    proof: impl FnOnce(u16, u16) -> Option<(u8, u8)>,
) -> bool {
    control(interface) && proof(LENGTH, LENGTH) == Some((0, 0))
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    descriptor_gate(interface, |input, output| {
        descriptor::Descriptor::open(api, interface)?
            .single_input_output_byte_report_ids(interface, input, output)
    })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::BigBigWon, interface, 0);
    target.name = if crate::i18n::english() {
        "BIGBIG WON controller".into()
    } else {
        "墨将 BIGBIGWON 手柄".into()
    };
    target.family = DeviceFamily::Gamepad;
    target
}

fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte))
}

fn request() -> [u8; LENGTH as usize] {
    let mut packet = [0u8; LENGTH as usize];
    packet[1..5].copy_from_slice(&[0xa5, 0x04, 0x04, 0xad]);
    packet
}

fn frame(response: &[u8]) -> Option<&[u8]> {
    let wire = match response.len() {
        WIRE_LENGTH => response,
        length if length == usize::from(LENGTH) && response[0] == 0 => &response[1..],
        _ => return None,
    };
    let length = usize::from(*wire.get(1)?);
    if wire.first() != Some(&0xa5)
        || !(3..=WIRE_LENGTH).contains(&length)
        || checksum(&wire[..length - 1]) != wire[length - 1]
    {
        return None;
    }
    Some(&wire[..length])
}

fn battery(response: &[u8]) -> Option<Battery> {
    let wire = frame(response)?;
    if wire.len() != 6 || wire[2] != 0x04 || wire[3] > 100 || wire[4] > 1 {
        return None;
    }
    Some(Battery {
        percent: Some(wire[3]),
        estimated_percent: None,
        charging: Some(wire[4] == 1),
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn read_with(
    target: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let interface = target.hid()?;
    if target.backend != BackendId::BigBigWon
        || target.address != 0
        || !control(interface)
        || target.key != super::bigbigwon::target(interface).key
    {
        return Err(UNAVAILABLE.into());
    }
    let response = exchange(&request()).ok_or(UNAVAILABLE)?;
    let battery = battery(&response).ok_or(UNAVAILABLE)?;
    Ok(Snapshot {
        target: target.clone(),
        battery: Some(battery),
        battery_at: Some(Instant::now()),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for BigBigWon {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|interface| proven(api, interface))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        if target.backend != BackendId::BigBigWon
            || target.address != 0
            || !proven(api, interface)
            || target.key != super::bigbigwon::target(interface).key
        {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut device = HidDevice::open(interface)?;
        read_with(target, |packet| {
            let started = Instant::now();
            let response =
                device.transact_with_input_report(packet, 0, REPLY_TIMEOUT_MS, |reply| {
                    battery(reply).is_some()
                });
            trace::record(
                interface,
                BackendId::BigBigWon,
                "query-battery",
                0,
                0x04,
                packet.len(),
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

    fn interface(instance: &str) -> HidInterface {
        HidInterface {
            path: format!(r"\\?\hid#vid_413d&pid_2104&mi_02&col01#8&{instance}&0001#{{hid}}"),
            vendor_id: VID,
            product_id: PID,
            usage_page: 0xff7a,
            usage: 1,
            input_len: LENGTH,
            output_len: LENGTH,
            feature_len: 0,
            product: "XBOX 360 For Windows".into(),
            serial: "shared".into(),
        }
    }

    fn reply(percent: u8, charging: u8) -> Vec<u8> {
        let mut wire = vec![0u8; WIRE_LENGTH];
        wire[..5].copy_from_slice(&[0xa5, 0x06, 0x04, percent, charging]);
        wire[5] = checksum(&wire[..5]);
        wire
    }

    #[test]
    fn request_is_the_single_documented_power_query() {
        let packet = request();
        assert_eq!(packet.len(), usize::from(LENGTH));
        assert_eq!(&packet[..5], &[0, 0xa5, 0x04, 0x04, 0xad]);
        assert!(packet[5..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn reply_accepts_only_valid_percent_charge_and_checksum() {
        for percent in 0..=100 {
            for (state, charging) in [(0, false), (1, true)] {
                let sample = battery(&reply(percent, state)).unwrap();
                assert_eq!(sample.percent, Some(percent));
                assert_eq!(sample.charging, Some(charging));
                assert_eq!(
                    (sample.level, sample.estimated_percent, sample.voltage_mv),
                    (None, None, None)
                );
            }
        }
        let mut captured = vec![0u8; WIRE_LENGTH];
        captured[..6].copy_from_slice(&[0xa5, 0x06, 0x04, 0x4f, 0x00, 0xfe]);
        assert_eq!(battery(&captured).unwrap().percent, Some(79));

        let mut wrong_sum = reply(50, 0);
        wrong_sum[5] ^= 1;
        assert!(battery(&wrong_sum).is_none());
        let mut wrong_length = reply(50, 0);
        wrong_length[1] = 5;
        assert!(battery(&wrong_length).is_none());
        let mut wrong_command = reply(50, 0);
        wrong_command[2] = 0xfa;
        wrong_command[5] = checksum(&wrong_command[..5]);
        assert!(battery(&wrong_command).is_none());
        for percent in [101, 255] {
            assert!(battery(&reply(percent, 0)).is_none());
        }
        for state in [2, 255] {
            assert!(battery(&reply(50, state)).is_none());
        }
        for length in 0..WIRE_LENGTH {
            assert!(battery(&reply(50, 0)[..length]).is_none());
        }
        let mut windows = vec![0];
        windows.extend_from_slice(&reply(64, 1));
        assert_eq!(battery(&windows).unwrap().percent, Some(64));
    }

    #[test]
    fn exact_pid_collection_and_unnumbered_reports_are_required() {
        let valid = interface("valid");
        assert!(control(&valid));
        assert_eq!(candidates(std::slice::from_ref(&valid)).len(), 1);
        assert!(descriptor_gate(&valid, |input, output| {
            assert_eq!((input, output), (65, 65));
            Some((0, 0))
        }));
        assert!(!descriptor_gate(&valid, |_, _| Some((0, 1))));

        for change in [
            |i: &mut HidInterface| i.vendor_id = 0x3537,
            |i: &mut HidInterface| i.product_id = 0x2106,
            |i: &mut HidInterface| i.usage_page = 0xffab,
            |i: &mut HidInterface| i.usage = 0,
            |i: &mut HidInterface| i.input_len = 64,
            |i: &mut HidInterface| i.output_len = 64,
            |i: &mut HidInterface| i.feature_len = 1,
        ] {
            let mut wrong = valid.clone();
            change(&mut wrong);
            assert!(!control(&wrong));
        }

        let mut duplicate = valid.clone();
        duplicate.path = duplicate.path.replace("col01", "col02");
        assert!(candidates(&[valid, duplicate]).is_empty());
    }

    #[test]
    fn read_produces_a_read_only_gamepad_snapshot() {
        let target = target(&interface("read"));
        let sample = read_with(&target, |packet| {
            assert_eq!(packet, &request());
            Some(reply(73, 1))
        })
        .unwrap();
        assert_eq!(sample.target.family, DeviceFamily::Gamepad);
        assert_eq!(sample.target.name, "墨将 BIGBIGWON 手柄");
        assert!(sample.connected && sample.battery_at.is_some());
        assert!(!sample.dpi.writable && !sample.polling_rate.writable);
        let battery = sample.battery.unwrap();
        assert_eq!((battery.percent, battery.charging), (Some(73), Some(true)));
    }
}
