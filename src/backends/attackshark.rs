//! Read-only passive battery reports from the Attack Shark 1D57:FA60 receiver.
use super::*;
use crate::hid::HidDevice;
use std::time::{Duration, Instant};

pub struct AttackShark;

const VID: u16 = 0x1d57;
const PID: u16 = 0xfa60;
const USAGE_PAGE: u16 = 0x000a;
const REPORT_LEN: u16 = 5;
const WAIT_MS: u64 = 5_500;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reading {
    percent: u8,
    state: u8,
    model: u8,
}

fn control(interface: &HidInterface) -> bool {
    interface.vendor_id == VID
        && interface.product_id == PID
        && interface.usage_page == USAGE_PAGE
        && interface.usage == 0
        && interface.input_len == REPORT_LEN
        && interface.output_len == 0
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|interface| control(interface))
        .collect()
}

fn model_name(model: u8) -> &'static str {
    match model {
        0x00 => "ARDOR GAMING Fury V2",
        0x02 => "Attack Shark X8 SE",
        0x06 => "Attack Shark X8 Plus",
        0x07 => "Attack Shark X11 SE",
        0x08 => "Attack Shark X8 Pro",
        0x10 => "Attack Shark X6 / R1",
        0x24 => "Attack Shark V6",
        0x47 => "IO Nova SE",
        0x4e => "Attack Shark X3 Max",
        0x55 => "Attack Shark X11",
        0xbe => "Attack Shark X11 Pro",
        0xe5 => "Attack Shark V3 Pro",
        _ => "Attack Shark mouse",
    }
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::AttackShark, interface, 0);
    target.name = "Attack Shark mouse".into();
    target.family = DeviceFamily::Mouse;
    target
}

fn decode(report: &[u8]) -> Option<Reading> {
    if report.len() < REPORT_LEN as usize || report[0] != 0x03 {
        return None;
    }
    // Fury V2 uses report ID 0 as a four-quarter level. Its low half is
    // unrelated to the percentage and must not be interpreted as a level.
    if report[1] == 0 && report[2] == 0x40 {
        let percent = match report[3] >> 4 {
            0x1 => 25,
            0x3 => 50,
            0x7 => 75,
            0xf => 100,
            _ => return None,
        };
        return Some(Reading {
            percent,
            state: 1,
            model: 0,
        });
    }
    if report[1] == 0
        || !matches!(report[2], 0x40 | 0x41)
        || !matches!(report[3], 1..=3)
        || report[4] > 100
    {
        return None;
    }
    let percent = if report[1] == 0x10 {
        report[4].checked_mul(10)?
    } else {
        report[4]
    };
    if percent > 100 {
        return None;
    }
    Some(Reading {
        percent,
        state: report[3],
        model: report[1],
    })
}

fn pick(frames: &[Reading]) -> Option<Reading> {
    if let Some(reading) = frames
        .windows(2)
        .find_map(|pair| (pair[0] == pair[1]).then_some(pair[0]))
    {
        return Some(reading);
    }
    match frames {
        [reading] if reading.percent == 100 && reading.state == 1 => None,
        _ => frames.last().copied(),
    }
}

fn read_with(
    target: &Target,
    mut read_report: impl FnMut(u32) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let interface = target.hid()?;
    if target.backend != BackendId::AttackShark || target.address != 0 || !control(interface) {
        return Err(UNAVAILABLE.into());
    }
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    let mut frames = Vec::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let started = Instant::now();
        let Some(report) = read_report(left.as_millis().max(1) as u32) else {
            if started.elapsed() < Duration::from_millis(50) {
                break;
            }
            continue;
        };
        if let Some(reading) = decode(&report) {
            frames.push(reading);
            if frames.len() >= 2 && frames[frames.len() - 2] == reading {
                break;
            }
        }
    }

    let mut out_target = target.clone();
    let Some(reading) = pick(&frames) else {
        return Ok(Snapshot {
            target: out_target,
            battery: None,
            battery_at: None,
            battery_unavailable: true,
            connected: false,
            dpi: Dpi::default(),
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
        });
    };
    out_target.name = model_name(reading.model).into();
    out_target.verified_identity = true;
    Ok(Snapshot {
        target: out_target,
        battery: Some(Battery {
            percent: Some(reading.percent),
            estimated_percent: None,
            charging: Some(reading.state == 3),
            voltage_mv: None,
            approximate: false,
            level: None,
        }),
        battery_at: Some(Instant::now()),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for AttackShark {
    fn discover(&self, _: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let mut groups = std::collections::BTreeSet::new();
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|interface| groups.insert(channel::collection_group(interface)))
            .map(target)
            .collect())
    }

    fn read(&self, _: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut device = HidDevice::open_read_only(interface)?;
        read_with(target, |timeout| device.read_report(timeout))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface(product_id: u16) -> HidInterface {
        HidInterface {
            path: format!(r"\\?\hid#vid_1d57&pid_{product_id:04x}&mi_02#8&unit-a&0000#{{hid}}"),
            vendor_id: VID,
            product_id,
            usage_page: USAGE_PAGE,
            usage: 0,
            input_len: 5,
            output_len: 0,
            feature_len: 0,
            serial: "shared".into(),
            product: "2.4G Wireless Device".into(),
        }
    }

    #[test]
    fn exact_collection_and_pid_are_required() {
        let valid = interface(PID);
        assert!(control(&valid));
        assert_eq!(candidates(std::slice::from_ref(&valid)).len(), 1);
        for change in [
            |i: &mut HidInterface| i.vendor_id = 0x1234,
            |i: &mut HidInterface| i.product_id = 0xfa65,
            |i: &mut HidInterface| i.usage_page = 0xff00,
            |i: &mut HidInterface| i.usage = 1,
            |i: &mut HidInterface| i.input_len = 6,
            |i: &mut HidInterface| i.output_len = 5,
        ] {
            let mut wrong = valid.clone();
            change(&mut wrong);
            assert!(!control(&wrong));
        }
        assert_eq!(target(&valid).name, "Attack Shark mouse");
        assert_eq!(target(&valid).family, DeviceFamily::Mouse);
    }

    #[test]
    fn parses_documented_frames_and_rejects_link_blinks_and_bad_ranges() {
        assert_eq!(
            decode(&[0x03, 0x55, 0x40, 0x03, 0x64]),
            Some(Reading {
                percent: 100,
                state: 3,
                model: 0x55
            })
        );
        assert_eq!(
            decode(&[0x03, 0x4e, 0x41, 0x01, 0x52]),
            Some(Reading {
                percent: 82,
                state: 1,
                model: 0x4e
            })
        );
        assert_eq!(
            decode(&[0x03, 0x10, 0x40, 0x01, 0x09]),
            Some(Reading {
                percent: 90,
                state: 1,
                model: 0x10
            })
        );
        assert_eq!(
            decode(&[0x03, 0x00, 0x40, 0xf7, 0x0a]),
            Some(Reading {
                percent: 100,
                state: 1,
                model: 0
            })
        );
        for invalid in [
            vec![0x03, 0x55, 0x01, 0x00, 0x00],
            vec![0x03, 0x00, 0x40, 0x00, 0x01],
            vec![0x03, 0x55, 0x40, 0x00, 0x64],
            vec![0x03, 0x55, 0x40, 0x04, 0x64],
            vec![0x03, 0x55, 0x40, 0x01, 0x65],
            vec![0x03, 0x10, 0x40, 0x01, 0x0b],
            vec![0x03, 0x55, 0x42, 0x01, 0x64],
            vec![0x03, 0x55, 0x40, 0x01],
        ] {
            assert!(decode(&invalid).is_none(), "{invalid:?}");
        }
    }

    #[test]
    fn one_reconnect_full_frame_is_not_published_without_confirmation() {
        let full = Reading {
            percent: 100,
            state: 1,
            model: 0x55,
        };
        let normal = Reading {
            percent: 63,
            state: 1,
            model: 0x55,
        };
        assert_eq!(pick(&[full]), None);
        assert_eq!(pick(&[full, full]), Some(full));
        assert_eq!(pick(&[full, normal]), Some(normal));
        assert_eq!(pick(&[normal, normal, full]), Some(normal));
    }

    #[test]
    fn passive_read_never_writes_and_returns_offline_without_frames() {
        let target = target(&interface(PID));
        let empty = read_with(&target, |_| None).unwrap();
        assert!(!empty.connected);
        assert!(empty.battery_unavailable);
        assert!(empty.battery.is_none());

        let mut reports = vec![
            Some(vec![0x03, 0x55, 0x40, 0x03, 0x3c]),
            Some(vec![0x03, 0x55, 0x40, 0x03, 0x3c]),
        ];
        let sample = read_with(&target, |_| reports.remove(0)).unwrap();
        assert!(sample.connected && sample.target.verified_identity);
        assert_eq!(sample.target.name, "Attack Shark X11");
        let battery = sample.battery.unwrap();
        assert_eq!(battery.percent, Some(60));
        assert_eq!(battery.charging, Some(true));
    }
}
