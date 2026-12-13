use super::*;

fn interface(instance: &str, page: u16) -> HidInterface {
    let (collection, suffix) = if page == 0xff90 { (5, 4) } else { (6, 5) };
    HidInterface {
        path: format!(r"\\?\hid#vid_291d&pid_385d&mi_00&col{collection:02x}#8&{instance}&0&{suffix:04x}#{{hid}}"),
        vendor_id: 0x291d, product_id: 0x385d, usage_page: page, usage: 1,
        input_len: 64, output_len: 64, feature_len: 0,
        serial: "shared".into(), product: "MCHOSE V9 PRO".into(),
    }
}

// Reconstructed protocol fixtures, not complete hardware captures.
fn reply(percent: u8, status: u8) -> Vec<u8> {
    let mut frame = vec![0; 64];
    frame[..4].copy_from_slice(&[0x55, 0x65, percent, status]);
    frame
}

#[test]
fn pro_charging_levels_full_and_zero_preserve_device_values() {
    for percent in 0..=100 {
        for status in [0, 2, 3, 4] {
            let frame = reply(percent, status);
            let expected = if frame == query() { None } else {
                Some(Reading::Level { percent, charging: matches!(status, 0 | 3) })
            };
            assert_eq!(reading(Model::MchoseV9Pro, &frame), expected);
        }
    }
    // The upstream hardware report observed the level rising on the cable.
    for percent in [20, 60] {
        assert_eq!(reading(Model::MchoseV9Pro, &reply(percent, 0)),
            Some(Reading::Level { percent, charging: true }));
    }
    assert_eq!(reading(Model::MchoseV9Pro, &reply(97, 4)),
        Some(Reading::Level { percent: 97, charging: false }));
    // Other FF90 models retain their independently documented charging rules.
    assert_eq!(reading(Model::MchoseV9, &reply(60, 0)), Some(Reading::ExternalPower));
    assert_eq!(reading(Model::MchoseV9, &reply(97, 4)), None);
}

#[test]
fn pro_rejects_bad_frames_and_both_offline_messages_clear_previous_battery() {
    let target = Target::new(BackendId::Headset, &interface("one", 0xff90), 1);
    let mut off = vec![0; 64]; off[..2].copy_from_slice(&[0x55, 0x0a]);
    for frame in [off.clone(), reply(60, 0x1a)] {
        let parsed = reading(Model::MchoseV9Pro, &frame).unwrap();
        assert_eq!(parsed, Reading::Offline);
        let snapshot = snapshot(&target, Model::MchoseV9Pro, parsed);
        assert!(!snapshot.connected && snapshot.battery_unavailable);
        assert!(snapshot.battery.is_none() && snapshot.battery_at.is_none());
    }
    for frame in [reply(60, 0), reply(97, 4), off] {
        for length in 0..64 { assert!(reading(Model::MchoseV9Pro, &frame[..length]).is_none()); }
        let mut long = frame; long.push(0);
        assert!(reading(Model::MchoseV9Pro, &long).is_none());
    }
    for status in [0, 2, 3, 4] {
        for percent in [101, 255] { assert!(reading(Model::MchoseV9Pro, &reply(percent, status)).is_none()); }
    }
    for status in [1, 5, 255] { assert!(reading(Model::MchoseV9Pro, &reply(60, status)).is_none()); }
    assert!(reading(Model::MchoseV9Pro, &query()).is_none());
    let mut wrong = reply(60, 2); wrong[1] = 0x11;
    assert!(reading(Model::MchoseV9Pro, &wrong).is_none());
}

#[test]
fn fallback_is_one_proven_sibling_and_never_another_receiver_or_interface() {
    let primary = interface("one", 0xff90);
    let alternate = interface("one", 0xff82);
    let another = interface("two", 0xff82);
    let found = pro_fallback_with(&primary, &[primary.clone(), another.clone(), alternate.clone()], |_| true).unwrap();
    assert_eq!(found.path, alternate.path);
    assert!(pro_fallback_with(&primary, &[primary.clone(), another], |_| panic!("wrong receiver")).is_none());
    assert!(pro_fallback_with(&primary, std::slice::from_ref(&alternate), |_| panic!("primary is gone")).is_none());
    assert!(pro_fallback_with(&primary, &[primary.clone(), alternate.clone()], |_| false).is_none());

    for change in [
        |i: &mut HidInterface| i.vendor_id = 0x3837,
        |i: &mut HidInterface| i.product_id = 0x600a,
        |i: &mut HidInterface| i.usage_page = 0xff22,
        |i: &mut HidInterface| i.usage = 2,
        |i: &mut HidInterface| i.input_len = 63,
        |i: &mut HidInterface| i.output_len = 65,
        |i: &mut HidInterface| i.feature_len = 64,
        |i: &mut HidInterface| i.path = i.path.replace("mi_00", "mi_01"),
    ] {
        let mut wrong = alternate.clone(); change(&mut wrong);
        assert!(pro_fallback_with(&primary, &[primary.clone(), wrong], |_| panic!("unqualified sibling")).is_none());
    }
    let mut duplicate = alternate.clone();
    duplicate.path = duplicate.path.replace("col06", "col07").replace("0005", "0006");
    assert!(pro_fallback_with(&primary, &[primary.clone(), alternate.clone(), duplicate], |_| panic!("ambiguous sibling")).is_none());
    let mut duplicate = primary.clone();
    duplicate.path = duplicate.path.replace("col05", "col07").replace("0004", "0006");
    assert!(pro_fallback_with(&primary, &[primary.clone(), alternate, duplicate], |_| panic!("ambiguous primary")).is_none());
}

#[test]
fn dropped_primary_query_retries_once_and_stops_on_a_valid_reply() {
    let primary = interface("one", 0xff90);
    let mut calls = 0;
    let parsed = read_pro_with(&primary, Some(8), || panic!("primary recovered"), |i, request, timeout| {
        assert_eq!(i.path, primary.path);
        assert_eq!(request, query()); assert_eq!(timeout, 1200);
        calls += 1;
        (calls == 2).then(|| reply(60, 0))
    }).unwrap();
    assert_eq!(calls, 2);
    assert_eq!(parsed, Reading::Level { percent: 60, charging: true });
}

#[test]
fn fallback_is_lazy_bounded_and_preserves_the_original_device_identity() {
    let primary = interface("one", 0xff90);
    let alternate = interface("one", 0xff82);
    let target = Target::new(BackendId::Headset, &primary, 1);
    let mut paths = Vec::new();
    let parsed = read_pro_with(&primary, None, || Some(alternate.clone()), |i, request, timeout| {
        paths.push(i.path.clone());
        assert_eq!(request, query()); assert_eq!(timeout, 1200);
        (i.path == alternate.path).then(|| reply(42, 2))
    }).unwrap();
    assert_eq!(paths, vec![primary.path.clone(), primary.path.clone(), alternate.path.clone()]);
    let sample = snapshot(&target, Model::MchoseV9Pro, parsed);
    assert_eq!(sample.target.key, target.key);
    assert_eq!(sample.target.hid().unwrap().path, primary.path);
    assert_eq!(sample.battery.unwrap().percent, Some(42));
    assert!(sample.battery_at.is_some());
    let mut attempts = 0;
    assert!(read_pro_with(&primary, Some(8), || Some(alternate), |_, _, _| {
        attempts += 1; Some(query().to_vec())
    }).is_err());
    assert_eq!(attempts, 3);
}

#[test]
fn valid_offline_charging_and_full_replies_never_probe_an_alternate() {
    let primary = interface("one", 0xff90);
    let mut off = vec![0; 64]; off[..2].copy_from_slice(&[0x55, 0x0a]);
    for frame in [reply(0, 2), reply(60, 0), reply(97, 4), reply(60, 0x1a), off] {
        let mut attempts = 0;
        assert!(read_pro_with(&primary, Some(8), || panic!("valid response"), |_, _, _| {
            attempts += 1; Some(frame.clone())
        }).is_ok());
        assert_eq!(attempts, 1);
    }
}

#[test]
fn firmware_version_never_blocks_readonly_battery_query() {
    let primary = interface("one", 0xff90);
    for version in [None, Some(0), Some(7), Some(8), Some(123)] {
        assert_eq!(
            read_pro_with(&primary, version, || panic!("unexpected fallback"),
                |_, _, _| Some(reply(60, 2))).unwrap(),
            Reading::Level { percent: 60, charging: false }
        );
    }
}
