//! Azoth on OMNI uses the keyboard collection and 12:01, independently of mouse settings.
use super::*;
use crate::hid::{self, HidDevice};
use std::time::Instant;

pub struct RogKeyboard;
const AZOTH: u16 = 0x1a85;
const SCOPE_II_96: u16 = 0x1ab0;
const KEYBOARD_PIDS: [u16; 2] = [AZOTH, SCOPE_II_96];
const KEYBOARD_REPORT: u8 = 2;
const LENGTH: u16 = 64;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn control(i: &HidInterface, keyboard: bool) -> bool {
    let (page, collection) = if keyboard { (0xff00, "col02") } else { (0xff02, "col01") };
    i.vendor_id == hid::VID_ASUS && i.product_id == hid::PID_DONGLE
        && i.usage_page == page && i.usage == 1
        && i.input_len == LENGTH && i.output_len == LENGTH && i.feature_len == 0
        && i.path.to_ascii_lowercase().split('#').nth(1).is_some_and(|part| {
            let fields: Vec<_> = part.split('&').collect();
            fields.contains(&"mi_02") && fields.contains(&collection)
        })
}

fn proven(api: &HidApi, i: &HidInterface, keyboard: bool) -> bool {
    control(i, keyboard) && descriptor::Descriptor::open(api, i)
        .is_some_and(|d| d.only_input_output_report(i, if keyboard { KEYBOARD_REPORT } else { 1 }, LENGTH))
}

fn pairs(interfaces: &[HidInterface]) -> Vec<(&HidInterface, &HidInterface)> {
    interfaces.iter().filter(|i| control(i, true)).filter_map(|keyboard| {
        let group = channel::collection_group(keyboard);
        let members: Vec<_> = interfaces.iter().filter(|i| channel::collection_group(i) == group).collect();
        if members.iter().filter(|i| control(i, true)).count() != 1 { return None; }
        let management: Vec<_> = members.into_iter().filter(|i| control(i, false)).collect();
        let [management] = management.as_slice() else { return None; };
        Some((keyboard, *management))
    }).collect()
}

fn model_name(pid: u16) -> Option<&'static str> {
    match pid {
        AZOTH => Some("ROG Azoth"),
        SCOPE_II_96 => Some("ROG Strix Scope II 96"),
        _ => None,
    }
}

fn target_name(pid: u16) -> Option<String> {
    model_name(pid).map(|name| format!("{name} (OMNI)"))
}

fn paired(frame: &[u8]) -> Option<(u16, u8)> {
    if frame.len() != usize::from(LENGTH) || !frame.starts_with(&[1, 0xa0, 0]) {
        return None;
    }
    let count = u16::from_le_bytes([frame[3], frame[4]]) as usize;
    let entries = frame.get(5..5 + count * 4)?;
    let mut matched = None;
    for entry in entries.as_chunks::<4>().0 {
        let pid = u16::from_le_bytes([entry[0], entry[1]]);
        if KEYBOARD_PIDS.contains(&pid) {
            if matched.is_some() || entry[2] != KEYBOARD_REPORT {
                return None;
            }
            matched = Some((pid, entry[2]));
        }
    }
    matched
}

fn request(keyboard: bool) -> [u8; LENGTH as usize] {
    let mut packet = [0; LENGTH as usize];
    packet[..3].copy_from_slice(if keyboard { &[KEYBOARD_REPORT, 0x12, 1] } else { &[1, 0xa0, 0] });
    packet
}

fn battery(frame: &[u8]) -> Option<Battery> {
    if frame.len() != usize::from(LENGTH) || frame[..3] != [KEYBOARD_REPORT, 0x12, 1]
        || frame[6] > 100 || frame == request(true) { return None; }
    Some(Battery { percent: Some(frame[6]), charging: match frame[9] { 0 => Some(false), 1 => Some(true), _ => None },
        estimated_percent: None, voltage_mv: None, approximate: false, level: None })
}

fn target(i: &HidInterface, pid: u16) -> Target {
    let mut target = Target::new(BackendId::RogKeyboard, i, KEYBOARD_REPORT);
    target.name = target_name(pid).expect("known OMNI keyboard PID");
    target.family = DeviceFamily::Keyboard;
    target
}

fn exchange(i: &HidInterface, keyboard: bool) -> Option<Vec<u8>> {
    let started = Instant::now();
    let result = HidDevice::open(i).ok().and_then(|mut device|
        device.transact_with_input_report(&request(keyboard), if keyboard { KEYBOARD_REPORT } else { 1 },
            1200, |frame| if keyboard { battery(frame).is_some() }
            else { frame.len() == usize::from(LENGTH) && frame.starts_with(&[1, 0xa0, 0]) }));
    trace::record(i, BackendId::RogKeyboard, if keyboard { "query-battery" } else { "query-pairing-table" },
        if keyboard { 0x12 } else { 0xa0 }, u8::from(keyboard), usize::from(LENGTH),
        result.as_ref().map_or(0, Vec::len), started,
        if result.is_some() { trace::Outcome::Ok } else { trace::Outcome::NoReply });
    result
}

fn read_with(target: &Target, mut ask: impl FnMut(bool) -> Option<Vec<u8>>) -> Result<Snapshot, String> {
    if target.backend != BackendId::RogKeyboard || target.address != KEYBOARD_REPORT || !control(target.hid()?, true) {
        return Err(UNAVAILABLE.into());
    }
    let before = ask(false).as_deref().and_then(paired).ok_or(UNAVAILABLE)?;
    if target.name != target_name(before.0).ok_or(UNAVAILABLE)? {
        return Err(UNAVAILABLE.into());
    }
    let frame = ask(true).ok_or(UNAVAILABLE)?;
    let battery = battery(&frame).ok_or(UNAVAILABLE)?;
    let measured = Instant::now();
    if ask(false).as_deref().and_then(paired) != Some(before) { return Err(UNAVAILABLE.into()); }
    Ok(Snapshot { target: target.clone(), battery: Some(battery), battery_at: Some(measured),
        connected: true, battery_unavailable: false, dpi: Dpi::default(),
        polling_rate: Default::default(), sensor_mode: Default::default() })
}

impl DeviceBackend for RogKeyboard {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let mut targets = Vec::new();
        for (keyboard, management) in pairs(interfaces) {
            let lock = command_channel_lock(keyboard);
            let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            if proven(api, keyboard, true) && proven(api, management, false) {
                if let Some((pid, _)) = exchange(management, false).as_deref().and_then(paired) {
                    targets.push(target(keyboard, pid));
                }
            }
        }
        Ok(targets)
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let original = target.hid()?;
        let interfaces = enumeration::scan(api)?.interfaces;
        let (keyboard, management) = pairs(&interfaces).into_iter()
            .find(|(keyboard, _)| keyboard.path.eq_ignore_ascii_case(&original.path)).ok_or(UNAVAILABLE)?;
        let lock = command_channel_lock(keyboard);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        if !proven(api, keyboard, true) || !proven(api, management, false) { return Err(UNAVAILABLE.into()); }
        read_with(target, |query_keyboard| exchange(if query_keyboard { keyboard } else { management }, query_keyboard))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface(instance: &str, keyboard: bool) -> HidInterface {
        let col = if keyboard { 2 } else { 1 };
        HidInterface { path: format!(r"\\?\hid#vid_0b05&pid_1ace&mi_02&col{col:02x}#7&{instance}&0&00{:02x}#{{fixture}}", col - 1),
            vendor_id: hid::VID_ASUS, product_id: hid::PID_DONGLE, usage_page: if keyboard { 0xff00 } else { 0xff02 },
            usage: 1, input_len: 64, output_len: 64, feature_len: 0, product: "ROG OMNI RECEIVER".into(), serial: "same".into() }
    }

    fn pairing() -> Vec<u8> {
        let mut frame = vec![0; 64];
        frame[..13].copy_from_slice(&[1, 0xa0, 0, 2, 0, 0x65, 0x1b, 3, 0, 0x85, 0x1a, 2, 0]);
        frame
    }

    fn reading() -> Vec<u8> {
        let mut frame = request(true).to_vec(); frame[6] = 73; frame[9] = 1; frame
    }

    #[test]
    fn keyboard_and_mouse_pairings_are_independent_and_full_pairing_table_is_required() {
        let table = pairing();
        assert_eq!(paired(&table), Some((AZOTH, KEYBOARD_REPORT)));
        assert_eq!(hid::parse_pairing_table(&table, &[hid::PID_MOUSE_WIRELESS]), Some(3));
        for len in 0..table.len() { assert!(paired(&table[..len]).is_none()); }
        for index in [0, 1, 2, 9, 10, 11] {
            let mut wrong = table.clone(); wrong[index] ^= 0x10; assert!(paired(&wrong).is_none());
        }
        let mut mouse_only = table.clone(); mouse_only[3] = 1;
        assert!(paired(&mouse_only).is_none());
        let target = target(&interface("receiver", true), AZOTH);
        let mut queries = Vec::new();
        let sample = read_with(&target, |keyboard| { queries.push(keyboard); Some(if keyboard { reading() } else { pairing() }) }).unwrap();
        assert_eq!(queries, [false, true, false]);
        assert_eq!((sample.battery.as_ref().unwrap().percent, sample.battery.as_ref().unwrap().charging), (Some(73), Some(true)));
        assert_eq!(sample.target.family, DeviceFamily::Keyboard);
        assert!(!sample.dpi.writable && !sample.polling_rate.writable);
        assert!(read_with(&target, |keyboard| { assert!(!keyboard); Some(mouse_only.clone()) }).is_err());
        let mut count = 0;
        assert!(read_with(&target, |keyboard| {
            count += 1;
            Some(if count == 3 { mouse_only.clone() } else if keyboard { reading() } else { pairing() })
        }).is_err());
    }

    #[test]
    fn collections_are_bound_to_one_receiver_and_ambiguous_pairs_are_rejected() {
        let a = interface("first", true); let ac = interface("first", false);
        let b = interface("second", true); let bc = interface("second", false);
        assert!(std::sync::Arc::ptr_eq(&command_channel_lock(&a), &command_channel_lock(&ac)));
        assert!(!std::sync::Arc::ptr_eq(&command_channel_lock(&a), &command_channel_lock(&b)));
        assert!(pairs(&[a.clone(), bc.clone()]).is_empty());
        assert!(pairs(&[a.clone(), ac.clone(), ac.clone()]).is_empty());
        let interfaces = [a.clone(), ac, b.clone(), bc];
        assert_eq!(pairs(&interfaces).len(), 2);
        assert_ne!(target(&a, AZOTH).key, target(&b, AZOTH).key);
        for change in [|i: &mut HidInterface| i.usage_page = 0xff01,
            |i: &mut HidInterface| i.path = i.path.replace("col02", "col03"),
            |i: &mut HidInterface| i.product_id = 0x1a85,
            |i: &mut HidInterface| i.output_len = 65] {
            let mut wrong = a.clone(); change(&mut wrong);
            assert!(!control(&wrong, true));
        }
    }

    #[test]
    fn scope_ii_96_uses_the_same_pairing_and_battery_channel() {
        let mut table = pairing();
        table[9..11].copy_from_slice(&SCOPE_II_96.to_le_bytes());
        assert_eq!(paired(&table), Some((SCOPE_II_96, KEYBOARD_REPORT)));
        let target = target(&interface("scope", true), SCOPE_II_96);
        assert_eq!(target.name, "ROG Strix Scope II 96 (OMNI)");
        let sample = read_with(&target, |keyboard| {
            Some(if keyboard { reading() } else { table.clone() })
        }).unwrap();
        assert_eq!(sample.target.name, target.name);
        assert_eq!(sample.battery.unwrap().percent, Some(73));

        let mut both = pairing();
        both[13..17].copy_from_slice(&[0xb0, 0x1a, 2, 0]);
        both[3..5].copy_from_slice(&3u16.to_le_bytes());
        assert!(paired(&both).is_none());

        let mut wrong = target.clone();
        wrong.name = "ROG Azoth (OMNI)".into();
        assert!(read_with(&wrong, |keyboard| {
            Some(if keyboard { reading() } else { table.clone() })
        }).is_err());
    }

    #[test]
    fn battery_requires_full_keyboard_reply_and_never_accepts_mouse_reply_or_echo() {
        let good = reading();
        for len in 0..good.len() { assert!(battery(&good[..len]).is_none()); }
        assert!(battery(&request(true)).is_none());
        let mut extra = good.clone(); extra.push(0); assert!(battery(&extra).is_none());
        for offset in 0..3 {
            let mut wrong = good.clone(); wrong[offset] ^= 1; assert!(battery(&wrong).is_none());
        }
        let mut wrong = good.clone(); wrong[6] = 101; assert!(battery(&wrong).is_none());
        let mut unknown_charge = good; unknown_charge[9] = 0xff;
        assert_eq!(battery(&unknown_charge).unwrap().charging, None);
    }
}
