use super::*;

pub(super) fn is_mock_rog_mouse(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.contains("ROG")
        || upper.contains("ASUS")
        || upper.contains("GLADIUS")
        || upper.contains("CHAKRAM")
        || upper.contains("SPATHA")
        || upper.contains("KERIS")
        || upper.contains("HARPE")
}

pub(super) fn mock_rog_state() -> proto::State {
    proto::State {
        enc: [
            proto::encode_dpi(400),
            proto::encode_dpi(800),
            proto::encode_dpi(1600),
            proto::encode_dpi(3200),
        ],
        rgb: [
            [255, 60, 60],
            [60, 220, 80],
            [60, 140, 255],
            [255, 200, 40],
        ],
        active_stage: 2,
        poll_code: 3,
        debounce_code: 2,
        power: 1,
        light_rgb: [0, 160, 255],
        ..Default::default()
    }
}

pub(super) fn is_mock_atk_mouse(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.contains("ATK") || upper.contains("VXE")
}

pub(super) fn mock_basic_snapshot(reading: &crate::device::DeviceReading) -> crate::backends::Snapshot {
    let is_atk = is_mock_atk_mouse(&reading.name);
    let stages = vec![
        crate::device::DpiStage { index: 0, value: 400 },
        crate::device::DpiStage { index: 1, value: 800 },
        crate::device::DpiStage { index: 2, value: 1600 },
        crate::device::DpiStage { index: 3, value: 3200 },
    ];
    let stage_y = std::collections::BTreeMap::from([
        (0, 400), (1, 800), (2, 1600), (3, 3200),
    ]);
    let values = (100..=32000).step_by(50).collect();
    crate::backends::Snapshot {
        target: crate::backends::Target {
            key: reading.key.clone(),
            name: reading.name.clone(),
            family: crate::device::DeviceFamily::Mouse,
            backend: if is_atk {
                crate::backends::BackendId::CompX
            } else {
                crate::backends::BackendId::Logitech
            },
            endpoint: crate::backends::Endpoint::XInput { slot: 0, usb_id: None },
            address: 0,
            verified_identity: true,
            battery_source: crate::backends::BatterySource::Device,
        },
        battery: reading.battery.clone(),
        dpi: crate::device::Dpi {
            current: Some(800),
            current_y: Some(800),
            values,
            writable: true,
            write_effect: Some(if is_atk {
                crate::device::DpiWriteEffect::Stored
            } else {
                crate::device::DpiWriteEffect::Current
            }),
            stages,
            active_stage: Some(1),
            profile: Some(1),
            configuration_token: None,
            stage_writable: true,
            stage_editable: true,
            max_stages: 0,
            stage_y,
        },
        polling_rate: crate::device::PollingRate {
            current: Some(if is_atk { 8000 } else { 1000 }),
            values: vec![125, 250, 500, 1000, 2000, 4000, 8000],
            writable: true,
            ..Default::default()
        },
        sensor_mode: if is_atk {
            crate::device::SensorMode {
                current: Some(crate::device::SensorSamplingMode::Competitive),
                values: vec![
                    crate::device::SensorSamplingMode::Basic,
                    crate::device::SensorSamplingMode::Competitive,
                    crate::device::SensorSamplingMode::CompetitiveMax,
                ],
                writable: true,
            }
        } else {
            Default::default()
        },
        connected: reading.connected,
        battery_at: Some(std::time::Instant::now()),
        battery_unavailable: false,
    }
}

pub(super) fn apply_mock_cmd(state: &mut Shared, cmd: &Cmd) {
    let target_key = cmd.basic_target().map(|target| target.key.clone())
        .or_else(|| state.active_key.clone());
    if !matches!(cmd, Cmd::AutoStart(_)) && !target_key.as_ref()
        .and_then(|key| state.devices.get(key)).is_some_and(|device| device.reading.connected) {
        state.results.push_back(CmdResult { label: cmd.label(), ok: None,
            err: Some(crate::tr!("所选设备已断开，请重新连接").into()), hint: "" });
        return;
    }

    match cmd {
        Cmd::BasicDpiStage { stage, .. } => {
            if let Some(key) = target_key.as_ref() {
                if let Some(device) = state.devices.get_mut(key) {
                    if let Some(basic) = &mut device.basic {
                        basic.dpi.active_stage = Some(stage.index);
                        basic.dpi.current = Some(stage.value);
                        let vertical = basic.dpi.stage_y.get(&stage.index).copied().unwrap_or(stage.value);
                        basic.dpi.current_y = Some(vertical);
                    }
                }
            }
        }
        Cmd::BasicDpiStageAdd { x, y, .. } => {
            if let Some(key) = target_key.as_ref() {
                if let Some(device) = state.devices.get_mut(key) {
                    if let Some(basic) = &mut device.basic {
                        let idx = basic.dpi.stages.len() as u8;
                        basic.dpi.stages.push(crate::device::DpiStage { index: idx, value: *x });
                        basic.dpi.stage_y.insert(idx, *y);
                    }
                }
            }
        }
        Cmd::BasicDpiStageRemove { stage, .. } => {
            if let Some(key) = target_key.as_ref() {
                if let Some(device) = state.devices.get_mut(key) {
                    if let Some(basic) = &mut device.basic {
                        basic.dpi.stages.retain(|saved| saved.index != stage.index);
                        basic.dpi.stage_y.remove(&stage.index);
                    }
                }
            }
        }
        Cmd::BasicDpiEdit { stage, x, y, .. } => {
            if let Some(key) = target_key.as_ref() {
                if let Some(device) = state.devices.get_mut(key) {
                    if let Some(basic) = &mut device.basic {
                        if let Some(saved) = basic.dpi.stages.iter_mut().find(|saved| saved.index == stage.index) {
                            saved.value = *x;
                        }
                        basic.dpi.stage_y.insert(stage.index, *y);
                        if basic.dpi.active_stage == Some(stage.index) {
                            basic.dpi.current = Some(*x);
                            basic.dpi.current_y = Some(*y);
                        }
                    }
                }
            }
        }
        Cmd::BasicDpiPreset { stage, value, .. } => {
            if let Some(key) = target_key.as_ref() {
                if let Some(device) = state.devices.get_mut(key) {
                    if let Some(basic) = &mut device.basic {
                        if let Some(saved) = basic.dpi.stages.iter_mut().find(|saved| saved.index == stage.index) {
                            saved.value = *value;
                        }
                        basic.dpi.stage_y.insert(stage.index, *value);
                        if basic.dpi.active_stage == Some(stage.index) {
                            basic.dpi.current = Some(*value);
                            basic.dpi.current_y = Some(*value);
                        }
                    }
                }
            }
        }
        Cmd::BasicDpi { dpi, .. } => {
            if let Some(key) = target_key.as_ref() {
                if let Some(device) = state.devices.get_mut(key) {
                    if let Some(basic) = &mut device.basic {
                        basic.dpi.current = Some(*dpi);
                        basic.dpi.current_y = Some(*dpi);
                    }
                }
            }
        }
        Cmd::BasicPollingRate { hz, .. } => {
            if let Some(key) = target_key.as_ref() {
                if let Some(device) = state.devices.get_mut(key) {
                    if let Some(basic) = &mut device.basic {
                        basic.polling_rate.current = Some(*hz);
                    }
                }
            }
        }
        Cmd::BasicSensorMode { mode, .. } => {
            if let Some(key) = target_key.as_ref() {
                if let Some(device) = state.devices.get_mut(key) {
                    if let Some(basic) = &mut device.basic {
                        basic.sensor_mode.current = Some(*mode);
                    }
                }
            }
        }
        Cmd::Stage(stage) => {
            if let Some(device_state) = target_key.as_ref().and_then(|key| state.devices.get_mut(key))
                .and_then(|device| device.state.as_mut()) {
                device_state.active_stage = *stage;
            }
        }
        Cmd::Dpi { stage, dpi, rgb } => {
            if let Some(device_state) = target_key.as_ref().and_then(|key| state.devices.get_mut(key))
                .and_then(|device| device.state.as_mut()) {
                if (1..=proto::DPI_STAGES).contains(stage) {
                    device_state.enc[*stage - 1] = proto::encode_dpi(*dpi);
                    if let Some(color) = rgb {
                        device_state.rgb[*stage - 1] = *color;
                    }
                }
            }
        }
        Cmd::Poll(hz) => {
            let code = proto::poll_code_of(*hz).unwrap_or(3);
            if let Some(device_state) = target_key.as_ref().and_then(|key| state.devices.get_mut(key))
                .and_then(|device| device.state.as_mut()) {
                device_state.poll_code = code;
            }
        }
        Cmd::Debounce(code) => {
            if let Some(device_state) = target_key.as_ref().and_then(|key| state.devices.get_mut(key))
                .and_then(|device| device.state.as_mut()) {
                device_state.debounce_code = *code;
            }
        }
        Cmd::Snap(enabled) => {
            if let Some(device_state) = target_key.as_ref().and_then(|key| state.devices.get_mut(key))
                .and_then(|device| device.state.as_mut()) {
                device_state.angle_snap = *enabled;
            }
        }
        Cmd::Tuning(enabled) => {
            if let Some(device_state) = target_key.as_ref().and_then(|key| state.devices.get_mut(key))
                .and_then(|device| device.state.as_mut()) {
                device_state.angle_tuning = *enabled;
            }
        }
        Cmd::Light { mode, rgb, .. } => {
            if let Some(device_state) = target_key.as_ref().and_then(|key| state.devices.get_mut(key))
                .and_then(|device| device.state.as_mut()) {
                device_state.power = *mode;
                if let Some(color) = rgb {
                    device_state.light_rgb = *color;
                }
            }
        }
        Cmd::AutoStart(enabled) => {
            state.autostart = (
                if *enabled {
                    crate::autostart::AutoStartState::Enabled
                } else {
                    crate::autostart::AutoStartState::Disabled
                },
                state.autostart.1,
            );
        }
        _ => {}
    }

    state.results.push_back(CmdResult {
        label: cmd.label(),
        ok: Some("已生效".into()),
        err: None,
        hint: "",
    });
}

