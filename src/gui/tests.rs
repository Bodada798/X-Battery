use super::*;

#[test]
fn taskbar_hides_disconnected_and_unselected_devices_but_keeps_connected_unknowns() {
    let mut cfg = Settings::default();
    let mut reading = crate::device::DeviceReading { key: "empty-state".into(),
        quality: crate::device::ReadingQuality::Unavailable, ..Default::default() };
    assert!(taskbar_strip_content(&[], &cfg).is_none());
    assert!(taskbar_strip_content(std::slice::from_ref(&reading), &cfg).is_none());
    reading.connected = true;
    let strip = taskbar_strip_content(std::slice::from_ref(&reading), &cfg).unwrap();
    assert_eq!(strip.items.len(), 1);
    assert!(strip.items[0].level.is_none());
    assert!(strip.empty_label.is_none());
    cfg.set_device_in_taskbar(&reading.key, false);
    assert!(taskbar_strip_content(std::slice::from_ref(&reading), &cfg).is_none());
    cfg.set_device_in_taskbar(&reading.key, true);
    reading.quality = crate::device::ReadingQuality::Discovering;
    assert!(taskbar_strip_content(std::slice::from_ref(&reading), &cfg).is_none());
    reading.quality = crate::device::ReadingQuality::Live;
    reading.battery = Some(crate::device::Battery { percent: Some(0), estimated_percent: None,
        charging: Some(false), voltage_mv: None, approximate: false, level: None });
    assert_eq!(taskbar_strip_content(&[reading], &cfg).unwrap().items[0].level.unwrap().value, 0);
}

mod config_action_tests {
    use super::*;
use super::actions::apply_edit;

    const SAVE_ERROR: &str = "injected settings save failure";
    const FIRST_DEVICE: &str = "1111111111111111";
    const SECOND_DEVICE: &str = "2222222222222222";
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    struct Fixture {
        canvas: Canvas,
        audio: crate::audio::Controls,
        shared: Arc<Mutex<Shared>>,
        signal: Signal,
        tray: TrayCtl,
        taskbar: crate::taskbar_widget::TaskbarWidget,
        name_dialog: crate::ui::device_name::Dialog,
        feedback_dialog: crate::ui::feedback::Dialog,
        store: StoreUpdates,
        _notice: nwg::Notice,
        window: nwg::Window,
        original_language: crate::i18n::Language,
    }

    impl Fixture {
        fn new() -> Self {
            nwg::init().unwrap();
            let mut window = nwg::Window::default();
            nwg::Window::builder().title("Configuration regression")
                .flags(nwg::WindowFlags::POPUP).ex_flags(0x0800_0080)
                .position((-32000, -32000)).size((800, 600)).build(&mut window).unwrap();
            let mut notice = nwg::Notice::default();
            nwg::Notice::builder().parent(&window).build(&mut notice).unwrap();
            let hwnd = window.handle.hwnd().unwrap() as win32::Handle;
            let canvas = Canvas::create(hwnd, 0, 0, 800, 600, 1.0, Rc::new(|| {})).unwrap();
            let language = crate::i18n::current();
            let cfg = Settings {
                theme: "light".into(), language,
                tray_device: Some(FIRST_DEVICE.into()), tray_device_name: "First mouse".into(),
                ..Settings::default()
            };
            let signal = Signal::new(cfg.refresh_interval_sec);
            let tray = TrayCtl::new(hwnd);
            tray.set_visibility(true);
            let mut shared = Shared::new(cfg);
            shared.readings = [(SECOND_DEVICE, "Second mouse"), (FIRST_DEVICE, "First mouse")]
                .into_iter().map(|(key, name)| crate::device::DeviceReading {
                    key: key.into(), name: name.into(), family: crate::device::DeviceFamily::Mouse,
                    ..Default::default()
                }).collect();
            canvas.with_ui_mut(|ui| {
                ui.sync_devices(&shared.readings);
                ui.selected_device = Some(SECOND_DEVICE.into());
                ui.tray_device_keys = vec![FIRST_DEVICE.into(), SECOND_DEVICE.into()];
                ui.mode = crate::ui::theme::Mode::Light;
                ui.theme_pref = 1;
                ui.close_remember = true;
            });
            Self {
                canvas, audio: crate::audio::Controls::new(|| {}),
                shared: Arc::new(Mutex::new(shared)), signal, tray,
                taskbar: crate::taskbar_widget::TaskbarWidget::new(hwnd, 0),
                name_dialog: crate::ui::device_name::Dialog::new(&window, notice.sender()).unwrap(),
                feedback_dialog: crate::ui::feedback::Dialog::new(&window, notice.sender(), || {}, None).unwrap(),
                store: StoreUpdates {
                    controller: crate::store::Controller::for_test(),
                    preparation: RefCell::new(None), writes_blocked: Cell::new(false),
                    ticking: Cell::new(false),
                },
                _notice: notice, window, original_language: language,
            }
        }

        fn env<'a>(&'a self, save: &'a dyn Fn(&Settings) -> Result<(), String>) -> UiEnv<'a> {
            UiEnv {
                audio: &self.audio, canvas: &self.canvas, shared: &self.shared,
                signal: &self.signal, window: &self.window, tray: &self.tray,
                taskbar: &self.taskbar, name_dialog: &self.name_dialog,
                feedback_dialog: &self.feedback_dialog, store: &self.store,
                save_settings: save, notifications_supported: || true,
            }
        }

        fn snapshot(&self) -> RuntimeSnapshot {
            let state = lock_shared(&self.shared);
            let (theme, theme_pref, close_dialog) = self.canvas.with_ui(|ui|
                (ui.mode, ui.theme_pref, ui.show_close_dialog));
            RuntimeSnapshot {
                config: state.cfg.to_text(),
                devices: state.readings.iter().map(|reading| reading.key.clone()).collect(),
                theme, theme_pref, close_dialog, tray_enabled: self.tray.enabled.get(),
                language: crate::i18n::current(),
                interval_ms: self.signal.interval_ms.load(Ordering::Relaxed),
                request: self.signal.current_request(),
                shutdown: self.signal.shutdown.load(Ordering::Relaxed),
                visible: self.window.visible(),
            }
        }

        fn status(&self) -> String {
            self.canvas.with_ui(|ui| ui.status.clone())
        }
    }

    impl std::ops::Drop for Fixture {
        fn drop(&mut self) {
            crate::i18n::apply(self.original_language);
        }
    }

    #[derive(Debug, PartialEq)]
    struct RuntimeSnapshot {
        config: String,
        devices: Vec<String>,
        theme: crate::ui::theme::Mode,
        theme_pref: u8,
        close_dialog: bool,
        tray_enabled: bool,
        language: crate::i18n::Language,
        interval_ms: u64,
        request: u64,
        shutdown: bool,
        visible: bool,
    }

    fn config_actions() -> Vec<Act> {
        let language = if crate::i18n::english() { 1 } else { 2 };
        vec![
            Act::ToggleDeviceTray, Act::SetTheme(2), Act::SetTheme(0),
            Act::PickDrop(Drop::Language, language), Act::PickDrop(Drop::UiScale, 3), Act::PickDrop(Drop::TrayDevice, 1),
            Act::PickDrop(Drop::TrayKind, 2), Act::PickDrop(Drop::Refresh, 0),
            Act::PickDrop(Drop::CacheTtl, 0), Act::PickDrop(Drop::CloseMode, 2),
            Act::SetTrayIconStyle(crate::settings::TrayIconStyle::BatteryNumber), Act::Toggle(Pref::TaskbarWidget),
            Act::SetTrayMultiIcons(true),
            Act::SetTrayIconStyle(crate::settings::TrayIconStyle::StackedBatteries),
            Act::SetTrayIconStyle(crate::settings::TrayIconStyle::ConcentricRings),
            Act::PickDrop(Drop::TraySecondary, 1),
            Act::Toggle(Pref::LowBatteryNotify),
        ]
    }

    fn valkyrie_fixture() -> (Fixture, crate::backends::Snapshot) {
        let fixture = Fixture::new();
        let basic = crate::backends::valkyrie_m3::tests::snapshot_for_test();
        lock_shared(&fixture.shared).publish_additional(basic.target.backend, vec![basic.clone()], 0, 1);
        fixture.canvas.with_ui_mut(|ui| ui.selected_device = Some(basic.target.key.clone()));
        (fixture, basic)
    }

    #[test]
    fn valkyrie_dpi_editor_and_presets_accept_new_values_and_reject_invalid_steps() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let (fixture, basic) = valkyrie_fixture();
        let backend = basic.target.backend;
        let stage = basic.dpi.stages[1];
        let context = basic.dpi.stage_context().unwrap();
        let save = |_: &Settings| Ok(());
        fixture.canvas.with_ui_mut(|ui| {
            ui.begin_edit(Edit::BasicDpiX(stage.index), "1600".into());
            ui.begin_edit(Edit::BasicDpiY(stage.index), "2500".into());
        });
        apply_edit(&fixture.env(&save), Edit::BasicDpiX(stage.index));
        {
            let mut shared = lock_shared(&fixture.shared);
            assert!(matches!(shared.source_pending.get_mut(&backend).unwrap().pop_front(),
                Some(Cmd::BasicDpiEdit { stage: submitted, context: submitted_context,
                    expected_y: 1200, x: 1600, y: 2500, .. }) if submitted == stage && submitted_context == context));
        }
        fixture.canvas.with_ui(|ui| {
            assert!(ui.edit_text(Edit::BasicDpiX(stage.index)).is_none());
            assert!(ui.edit_text(Edit::BasicDpiY(stage.index)).is_none());
        });

        fixture.canvas.with_ui_mut(|ui| ui.begin_edit(Edit::BasicDpiX(stage.index), "1625".into()));
        apply_edit(&fixture.env(&save), Edit::BasicDpiX(stage.index));
        assert!(lock_shared(&fixture.shared).source_pending[&backend].is_empty());
        assert_eq!(fixture.status(), crate::tr!("DPI 不在设备报告的可用范围内"));

        let mut presets = crate::device::DpiPresets { enabled: true, values: vec![800, 1200], ..Default::default() };
        assert!(presets.edit(0, 1600, &basic.dpi));
        assert!(!presets.edit(0, 1625, &basic.dpi));
        let mut cfg = Settings::default();
        cfg.dpi_presets.insert(basic.target.key.clone(), presets);
        assert!(matches!(dpi_preset_command(&cfg, &basic, 1600), Some(Cmd::BasicDpi { dpi: 1600, .. })));
    }

    #[test]
    fn valkyrie_fixed_table_rejects_add_and_remove_but_keeps_stage_switching() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let (fixture, basic) = valkyrie_fixture();
        let backend = basic.target.backend;
        let stage = basic.dpi.stages[0];
        let context = basic.dpi.stage_context().unwrap();
        let save = |_: &Settings| Ok(());
        assert_eq!(basic.dpi.stages.len(), 6);
        assert!(basic.dpi.stage_editable);
        assert_eq!(basic.dpi.max_stages, 0);
        handle_act(Act::AddBasicDpiStage, &fixture.env(&save));
        handle_act(Act::BasicDpiStageRemove(stage, context), &fixture.env(&save));
        fixture.canvas.with_ui(|ui| assert_eq!(ui.new_basic_dpi_count, 0));
        assert!(lock_shared(&fixture.shared).source_pending.get(&backend).is_none_or(|queue| queue.is_empty()));

        handle_act(Act::BasicDpiStage(stage, context), &fixture.env(&save));
        assert!(matches!(lock_shared(&fixture.shared).source_pending[&backend].front(),
            Some(Cmd::BasicDpiStage { stage: submitted, .. }) if *submitted == stage));
    }

    #[test]
    fn new_dpi_stage_keeps_input_when_queue_is_full_and_can_retry() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let fixture = Fixture::new();
        let backend = crate::backends::BackendId::Rapoo;
        let reading = crate::device::DeviceReading {
            key: SECOND_DEVICE.into(), name: "Rapoo VT1".into(), connected: true,
            family: crate::device::DeviceFamily::Mouse, ..Default::default()
        };
        let mut basic = mock_basic_snapshot(&reading);
        basic.target.backend = backend;
        basic.dpi.max_stages = 7;
        basic.dpi.configuration_token = Some(42);
        let target = basic.target.clone();
        {
            let mut shared = lock_shared(&fixture.shared);
            shared.publish_additional(backend, vec![basic], 0, 1);
            shared.source_pending.insert(backend, (0..MAX_PENDING).map(|_| Cmd::BasicDpiStageAdd {
                target: target.clone(), context: crate::device::StageContext::Configuration(42), x: 400, y: 400,
            }).collect());
        }
        fixture.canvas.with_ui_mut(|ui| {
            ui.selected_device = Some(SECOND_DEVICE.into());
            ui.new_basic_dpi_count = 2;
            ui.begin_edit(Edit::NewBasicDpiX(0), "1200".into());
            ui.begin_edit(Edit::NewBasicDpiY(0), "1400".into());
            ui.begin_edit(Edit::NewBasicDpiX(1), "2000".into());
        });
        let save = |_: &Settings| Ok(());
        apply_edit(&fixture.env(&save), Edit::NewBasicDpiX(0));
        fixture.canvas.with_ui(|ui| {
            assert_eq!(ui.new_basic_dpi_count, 2);
            assert_eq!(ui.edit_text(Edit::NewBasicDpiX(0)), Some("1200"));
            assert_eq!(ui.edit_text(Edit::NewBasicDpiY(0)), Some("1400"));
            assert_eq!(ui.edit_text(Edit::NewBasicDpiX(1)), Some("2000"));
        });
        assert_eq!(lock_shared(&fixture.shared).source_pending[&backend].len(), MAX_PENDING);
        lock_shared(&fixture.shared).source_pending.get_mut(&backend).unwrap().clear();
        apply_edit(&fixture.env(&save), Edit::NewBasicDpiX(0));
        fixture.canvas.with_ui(|ui| {
            assert_eq!(ui.new_basic_dpi_count, 1);
            assert_eq!(ui.edit_text(Edit::NewBasicDpiX(0)), Some("2000"));
            assert_eq!(ui.edit_text(Edit::NewBasicDpiY(0)), None);
        });
        let shared = lock_shared(&fixture.shared);
        assert!(matches!(shared.source_pending[&backend].front(),
            Some(Cmd::BasicDpiStageAdd { x: 1200, y: 1400, .. })));
    }

    #[test]
    fn set_cfg_returns_the_save_error_without_publishing_the_candidate() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let fixture = Fixture::new();
        let before = fixture.snapshot();
        let attempts = RefCell::new(Vec::new());
        let save = |cfg: &Settings| {
            attempts.borrow_mut().push(cfg.to_text());
            Err(SAVE_ERROR.into())
        };
        let error = fixture.env(&save).set_cfg(|cfg| cfg.theme = "dark".into()).unwrap_err();
        assert_eq!(error, crate::trf!("✘ 保存设置失败：{e}", e = SAVE_ERROR));
        assert_eq!(fixture.status(), error);
        assert_eq!(fixture.snapshot(), before);
        assert_eq!(attempts.borrow().len(), 1);
        assert_ne!(attempts.borrow()[0], before.config);
    }

    #[test]
    fn config_actions_preserve_runtime_and_failure_message_when_saving_fails() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        for action in config_actions() {
            let fixture = Fixture::new();
            let before = fixture.snapshot();
            let attempts = RefCell::new(Vec::new());
            let save = |cfg: &Settings| {
                attempts.borrow_mut().push(cfg.to_text());
                Err(SAVE_ERROR.into())
            };
            handle_act(action, &fixture.env(&save));
            assert_eq!(attempts.borrow().len(), 1, "{action:?}");
            assert_ne!(attempts.borrow()[0], before.config, "{action:?}");
            assert_eq!(fixture.snapshot(), before, "{action:?}");
            assert_eq!(fixture.status(), crate::trf!("✘ 保存设置失败：{e}", e = SAVE_ERROR), "{action:?}");
        }
    }

    #[test]
    fn update_preparation_blocks_config_actions_without_calling_the_saver() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        for action in config_actions().into_iter().chain([Act::ConfirmCloseDialog]) {
            let fixture = Fixture::new();
            lock_shared(&fixture.shared).store_update_pending = true;
            fixture.canvas.with_ui_mut(|ui| ui.show_close_dialog = action == Act::ConfirmCloseDialog);
            let before = fixture.snapshot();
            let save = |_: &Settings| -> Result<(), String> { panic!("blocked action reached saver: {action:?}") };
            handle_act(action, &fixture.env(&save));
            assert_eq!(fixture.snapshot(), before, "{action:?}");
            assert_eq!(fixture.status(), crate::ui::feedback::text(
                "更新准备期间暂时不能修改设置。", "Settings cannot be changed while preparing an update."), "{action:?}");
        }
    }

    #[test]
    fn config_actions_publish_runtime_only_after_a_successful_save() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        for action in config_actions().into_iter().filter(|action| *action != Act::SetTheme(0)) {
            let fixture = Fixture::new();
            let before = fixture.snapshot();
            let saved = RefCell::new(Vec::new());
            let save = |cfg: &Settings| {
                assert_eq!(fixture.canvas.with_ui(|ui| (ui.mode, ui.theme_pref)),
                    (before.theme, before.theme_pref), "{action:?}");
                assert_eq!(fixture.tray.enabled.get(), before.tray_enabled, "{action:?}");
                assert_eq!(crate::i18n::current(), before.language, "{action:?}");
                assert_eq!(fixture.signal.interval_ms.load(Ordering::Relaxed), before.interval_ms, "{action:?}");
                saved.borrow_mut().push(cfg.clone());
                Ok(())
            };
            handle_act(action, &fixture.env(&save));
            assert_eq!(saved.borrow().len(), 1, "{action:?}");
            let saved = saved.borrow();
            let cfg = &saved[0];
            assert_eq!(lock_shared(&fixture.shared).cfg.to_text(), cfg.to_text(), "{action:?}");
            assert!(!fixture.status().contains(SAVE_ERROR), "{action:?}");
            match action {
                Act::SetTheme(2) => assert_eq!(fixture.canvas.with_ui(|ui| (ui.mode, ui.theme_pref)),
                    (crate::ui::theme::Mode::Dark, 2)),
                Act::PickDrop(Drop::Language, _) => assert_eq!(crate::i18n::current(), cfg.language),
                Act::PickDrop(Drop::UiScale, _) => {
                    assert_eq!(cfg.ui_scale, 125);
                    assert_eq!(crate::ui::frame::ui_scale_pct(), 125);
                    assert!((fixture.canvas.scale() - crate::ui::frame::effective_scale(125)).abs() < 1e-4);
                    assert!(fixture.status().starts_with('✔'));
                    crate::ui::frame::set_ui_scale_pct(crate::settings::DEFAULT_UI_SCALE);
                }
                Act::PickDrop(Drop::Refresh, _) => {
                    assert_eq!(fixture.signal.interval_ms.load(Ordering::Relaxed), cfg.refresh_interval_sec * 1000);
                    assert_eq!(fixture.signal.current_request(), before.request + 1);
                    assert!(fixture.status().starts_with('✔'));
                }
                Act::PickDrop(Drop::CacheTtl, _) | Act::Toggle(Pref::TaskbarWidget | Pref::LowBatteryNotify) => {
                    assert!(fixture.status().starts_with('✔'));
                }
                _ => {}
            }
        }
    }

    #[test]
    fn dual_styles_preserve_the_taskbar_preference_and_pinned_devices() {
        use crate::settings::{TrayIconStyle, TraySlot};
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let fixture = Fixture::new();
        let env = fixture.env(&|_| Ok(()));
        assert!(env.cfg().taskbar_widget_enabled);
        handle_act(Act::SetTrayIconStyle(TrayIconStyle::StackedBatteries), &env);
        assert!(env.cfg().taskbar_widget_enabled);
        handle_act(Act::PickDrop(Drop::TraySecondary, 1), &env);
        assert_eq!(env.cfg().tray_key(TraySlot::Secondary), Some(SECOND_DEVICE));
        handle_act(Act::Toggle(Pref::TaskbarWidget), &env);
        handle_act(Act::SetTrayIconStyle(TrayIconStyle::ConcentricRings), &env);
        assert!(!env.cfg().taskbar_widget_enabled);
        handle_act(Act::Toggle(Pref::TaskbarWidget), &env);
        assert!(env.cfg().taskbar_widget_enabled);
        assert_eq!(env.cfg().tray_key(TraySlot::Primary), Some(FIRST_DEVICE));
        assert_eq!(env.cfg().tray_key(TraySlot::Secondary), Some(SECOND_DEVICE));
        handle_act(Act::ToggleDeviceTray, &env);
        assert_eq!(env.cfg().tray_key(TraySlot::Primary), Some(SECOND_DEVICE));
        handle_act(Act::SetSecondaryTrayDevice, &env);
        assert_eq!(env.cfg().tray_key(TraySlot::Secondary), Some(SECOND_DEVICE));
        assert_eq!(env.cfg().tray_icon_style, TrayIconStyle::ConcentricRings);
    }

    #[test]
    fn multi_tray_mode_toggles_per_device_visibility_without_clobbering_dual_pins() {
        use crate::settings::{TrayIconStyle, TraySlot};
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let fixture = Fixture::new();
        let env = fixture.env(&|_| Ok(()));

        handle_act(Act::SetTrayIconStyle(TrayIconStyle::BatteryNumber), &env);
        assert!(!env.cfg().uses_multi_tray_icons());
        handle_act(Act::SetTrayMultiIcons(true), &env);
        assert!(env.cfg().uses_multi_tray_icons());
        assert!(env.cfg().device_in_tray_multi(SECOND_DEVICE));

        // 选中设备在多设备平铺下点击 ToggleDeviceTray 切换其独立托盘开关。
        handle_act(Act::ToggleDeviceTray, &env);
        assert!(!env.cfg().device_in_tray_multi(SECOND_DEVICE));
        assert!(!env.cfg().is_device_shown_in_tray(SECOND_DEVICE));
        handle_act(Act::ToggleDeviceTray, &env);
        assert!(env.cfg().device_in_tray_multi(SECOND_DEVICE));

        // 切换到双设备样式后保留 tray_multi_icons 偏好，切回电量数字仍生效。
        handle_act(Act::SetTrayIconStyle(TrayIconStyle::StackedBatteries), &env);
        assert!(!env.cfg().uses_multi_tray_icons());
        assert_eq!(env.cfg().tray_key(TraySlot::Primary), Some(FIRST_DEVICE));
        handle_act(Act::SetTrayIconStyle(TrayIconStyle::BatteryNumber), &env);
        assert!(env.cfg().uses_multi_tray_icons());
    }

    #[test]
    fn no_battery_taskbar_prompt_and_global_hide_filter_dash_devices_only() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let with_battery = crate::device::DeviceReading {
            key: "0123456789abcdef".into(),
            name: "Wireless Mouse".into(),
            family: crate::device::DeviceFamily::Mouse,
            battery: Some(crate::device::Battery {
                percent: Some(80),
                estimated_percent: None,
                charging: Some(false),
                voltage_mv: None,
                approximate: false,
                level: None,
            }),
            connected: true,
            quality: crate::device::ReadingQuality::Live,
        };
        let wired_gamepad = crate::device::DeviceReading {
            key: "fedcba9876543210".into(),
            name: "Wired Gamepad".into(),
            family: crate::device::DeviceFamily::Gamepad,
            battery: None,
            connected: true,
            quality: crate::device::ReadingQuality::Unknown,
        };
        let discovering = crate::device::DeviceReading {
            key: "aaaaaaaaaaaaaaaa".into(),
            name: "Probing Keyboard".into(),
            family: crate::device::DeviceFamily::Keyboard,
            battery: None,
            connected: true,
            quality: crate::device::ReadingQuality::Discovering,
        };

        let mut cfg = Settings::default();
        assert!(!taskbar_shows_dash(&with_battery, &cfg));
        assert!(taskbar_shows_dash(&wired_gamepad, &cfg));
        assert!(!taskbar_shows_dash(&discovering, &cfg));

        let readings = vec![with_battery.clone(), wired_gamepad.clone(), discovering.clone()];
        let strip_default = taskbar_strip_content(&readings, &cfg).unwrap();
        assert_eq!(strip_default.items.len(), 2);

        // 开启全局隐藏无电量设备后，任务栏只保留有电量设备，引导条件自动消失。
        cfg.taskbar_hide_no_battery = true;
        assert!(!taskbar_shows_dash(&wired_gamepad, &cfg));
        let strip_filtered = taskbar_strip_content(&readings, &cfg).unwrap();
        assert_eq!(strip_filtered.items.len(), 1);
        assert_eq!(strip_filtered.items[0].level.map(|p| p.value), Some(80));

        // 首页一键隐藏动作只关闭无电量设备的任务栏显示，不影响有电量设备。
        let fixture = Fixture::new();
        {
            let mut s = lock_shared(&fixture.shared);
            s.readings = readings.clone();
            s.cfg.taskbar_widget_enabled = true;
            s.cfg.taskbar_hide_no_battery = false;
        }
        let saved = std::cell::RefCell::new(Vec::<Settings>::new());
        let save = |c: &Settings| {
            saved.borrow_mut().push(c.clone());
            Ok(())
        };
        handle_act(Act::HideNoBatteryFromTaskbar, &fixture.env(&save));
        {
            let s = lock_shared(&fixture.shared);
            assert!(s.cfg.device_in_taskbar(&with_battery.key));
            assert!(!s.cfg.device_in_taskbar(&wired_gamepad.key));
            assert!(s.cfg.device_in_taskbar(&discovering.key));
            assert!(!taskbar_shows_dash(&wired_gamepad, &s.cfg));
        }
        assert!(fixture.status().starts_with('✔'));

        handle_act(Act::DismissNoBatteryTaskbarPrompt, &fixture.env(&save));
        assert!(lock_shared(&fixture.shared).cfg.no_battery_taskbar_prompt_dismissed);

        handle_act(Act::Toggle(Pref::TaskbarHideNoBattery), &fixture.env(&save));
        assert!(lock_shared(&fixture.shared).cfg.taskbar_hide_no_battery);
    }

    #[test]
    fn battery_history_toggle_defaults_on_and_pauses_recording_when_disabled() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(Settings::default().battery_history_enabled);

        let fixture = Fixture::new();
        let save = |_: &Settings| Ok(());
        {
            let mut s = lock_shared(&fixture.shared);
            let now = std::time::Instant::now();
            s.devices.insert(
                "dev-hist-1".into(),
                DeviceSnapshot {
                    reading: crate::device::DeviceReading {
                        key: "dev-hist-1".into(),
                        name: "Test Mouse".into(),
                        family: crate::device::DeviceFamily::Mouse,
                        battery: Some(crate::device::Battery {
                            percent: Some(72),
                            estimated_percent: None,
                            charging: Some(false),
                            voltage_mv: None,
                            approximate: false,
                            level: None,
                        }),
                        connected: true,
                        quality: crate::device::ReadingQuality::Live,
                    },
                    state: None,
                    ident: Default::default(),
                    link: None,
                    full_at: now,
                    detail_loaded: false,
                    basic: None,
                    basic_status: None,
                    battery_at: Some(now),
                },
            );
            assert!(s.cfg.battery_history_enabled);
            s.observe_history();
            assert!(!s.history_tracker.take_pending().0.is_empty());
        }

        // 手动关闭电量历史记录后，不再产生待落盘采样点。
        handle_act(Act::Toggle(Pref::BatteryHistory), &fixture.env(&save));
        assert!(fixture.status().starts_with('✔'));
        {
            let mut s = lock_shared(&fixture.shared);
            assert!(!s.cfg.battery_history_enabled);
            assert!(s.histories.is_empty());
            s.observe_history();
            assert!(s.history_tracker.take_pending().0.is_empty());
        }

        // 重新开启后，新采集到的样本恢复正常记录。
        handle_act(Act::Toggle(Pref::BatteryHistory), &fixture.env(&save));
        assert!(fixture.status().starts_with('✔'));
        std::thread::sleep(Duration::from_millis(5));
        {
            let mut s = lock_shared(&fixture.shared);
            assert!(s.cfg.battery_history_enabled);
            if let Some(dev) = s.devices.get_mut("dev-hist-1") {
                dev.battery_at = Some(std::time::Instant::now());
            }
            s.observe_history();
            assert!(!s.history_tracker.take_pending().0.is_empty());
        }
    }

    #[test]
    fn remembering_close_mode_must_save_before_hiding_or_quitting() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        use crate::ui::widget::CloseChoice;
        for choice in [CloseChoice::Minimize, CloseChoice::Quit] {
            let fixture = Fixture::new();
            unsafe { winapi::um::winuser::ShowWindow(fixture.window.handle.hwnd().unwrap(),
                winapi::um::winuser::SW_SHOWNOACTIVATE); }
            fixture.canvas.with_ui_mut(|ui| {
                ui.show_close_dialog = true;
                ui.close_choice = choice;
            });
            let before = fixture.snapshot();
            let save = |_: &Settings| Err(SAVE_ERROR.into());
            handle_act(Act::ConfirmCloseDialog, &fixture.env(&save));
            assert_eq!(fixture.snapshot(), before);
            assert_eq!(fixture.status(), crate::trf!("✘ 保存设置失败：{e}", e = SAVE_ERROR));
        }
    }

    #[test]
    fn failed_last_entry_toggle_keeps_the_hidden_window_hidden() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        {
            let preference = Pref::TaskbarWidget;
            let fixture = Fixture::new();
            {
                let mut shared = lock_shared(&fixture.shared);
                shared.cfg.taskbar_widget_enabled = preference == Pref::TaskbarWidget;
                fixture.tray.set_visibility(true);
            }
            let before = fixture.snapshot();
            assert!(!before.visible);
            let save = |_: &Settings| Err(SAVE_ERROR.into());
            handle_act(Act::Toggle(preference), &fixture.env(&save));
            assert_eq!(fixture.snapshot(), before);
            assert_eq!(fixture.status(), crate::trf!("✘ 保存设置失败：{e}", e = SAVE_ERROR));
        }
    }
}

mod autostart_publication_tests {
    use super::*;
    use crate::autostart::{AutoStartPath, AutoStartState};

    fn command_result() -> CmdResult {
        CmdResult { label: "test".into(), ok: Some("applied".into()), err: None, hint: "" }
    }

    #[test]
    fn slow_autostart_query_keeps_shared_available_until_atomic_publication() {
        let shared = Arc::new(Mutex::new(Shared::new(Settings::default())));
        {
            let mut state = lock_shared(&shared);
            state.rog_write_active = true;
            state.want_full = false;
        }
        let worker_shared = Arc::clone(&shared);
        let (started, entered) = std::sync::mpsc::channel();
        let (resume, paused) = std::sync::mpsc::channel();
        let expected = (AutoStartState::Enabled, AutoStartPath::WinRt);
        let worker = std::thread::spawn(move || {
            complete_rog_command(&worker_shared, &Cmd::AutoStart(true), None, command_result(), || {
                started.send(()).unwrap();
                paused.recv_timeout(Duration::from_secs(3)).unwrap();
                expected
            });
        });
        entered.recv_timeout(Duration::from_secs(3)).unwrap();
        let during_query = shared.try_lock().ok().map(|state|
            (state.rog_write_active, state.results.is_empty(), state.want_full, state.autostart));
        resume.send(()).unwrap();
        worker.join().unwrap();
        assert_eq!(during_query, Some((true, true, false,
            (AutoStartState::Unknown, AutoStartPath::Unknown))));
        let state = lock_shared(&shared);
        assert_eq!(state.autostart, expected);
        assert!(!state.rog_write_active);
        assert!(state.want_full);
        assert_eq!(state.results.len(), 1);
        assert_eq!(state.results[0].ok.as_deref(), Some("applied"));
    }

    #[test]
    fn device_command_completion_does_not_query_autostart() {
        let shared = Arc::new(Mutex::new(Shared::new(Settings::default())));
        let expected = (AutoStartState::Disabled, AutoStartPath::WinRt);
        lock_shared(&shared).autostart = expected;
        complete_rog_command(&shared, &Cmd::Stage(0), None, command_result(),
            || panic!("Device commands must not query autostart"));
        let state = lock_shared(&shared);
        assert_eq!(state.autostart, expected);
        assert_eq!(state.results.len(), 1);
    }
}

mod signal_tests {
    use super::*;

    #[test]
    fn quit_before_wait_skips_the_polling_interval_even_with_pending_work() {
        for pending in [false, true] {
            let signal = Signal::new(1);
            if pending { signal.request_refresh(); }
            signal.request_quit();
            let started = std::time::Instant::now();
            assert!(!signal.wait_for_work(&mut 0));
            assert!(started.elapsed() < Duration::from_millis(500));
        }
    }

    #[test]
    fn quit_wakes_all_concurrent_waiters() {
        let signal = Arc::new(Signal::new(60));
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let (sender, receiver) = std::sync::mpsc::channel();
        let workers: Vec<_> = (0..2).map(|_| {
            let signal = Arc::clone(&signal);
            let barrier = Arc::clone(&barrier);
            let sender = sender.clone();
            std::thread::spawn(move || {
                barrier.wait();
                sender.send(signal.wait_for_work_with_limit(&mut 0, Some(2000))).unwrap();
            })
        }).collect();
        barrier.wait();
        std::thread::sleep(Duration::from_millis(20));
        signal.request_quit();
        let results: Vec<_> = (0..2).map(|_| receiver.recv_timeout(Duration::from_millis(500))).collect();
        for worker in workers { worker.join().unwrap(); }
        assert_eq!(results, vec![Ok(false), Ok(false)]);
    }

    #[test]
    fn quit_serializes_with_the_wait_predicate_lock() {
        let signal = Arc::new(Signal::new(60));
        let guard = lock_poke(&signal.poke);
        let worker_signal = Arc::clone(&signal);
        let (started, entered) = std::sync::mpsc::channel();
        let (finished, done) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            started.send(()).unwrap();
            worker_signal.request_quit();
            finished.send(()).unwrap();
        });
        entered.recv_timeout(Duration::from_secs(1)).unwrap();
        let blocked = done.recv_timeout(Duration::from_millis(100));
        let shutdown_before_unlock = signal.shutdown.load(Ordering::Relaxed);
        drop(guard);
        worker.join().unwrap();
        assert_eq!(blocked, Err(std::sync::mpsc::RecvTimeoutError::Timeout));
        assert!(!shutdown_before_unlock);
        assert!(signal.shutdown.load(Ordering::Relaxed));
        assert!(!signal.wait_for_work(&mut 0));
    }
}

mod backend_tests {
    use super::*;
use super::store_updates::StorePreparation;
    use crate::backends::{BackendId, Snapshot, Target};
    use crate::device::{Battery, BatteryLevel, DeviceFamily, DeviceReading, Dpi};

    fn rog_energy_outcome() -> FetchOutcome {
        snapshot::fetch_light_with(3, "Wireless24G", |report_id, command, sub, _| {
            (sub == 0x07).then(|| vec![report_id, command, sub, 0, 0, 47, 4, 20, 0, 0, 0, 0, 0])
        })
    }

    #[test]
    fn rog_invalid_configuration_frames_never_publish_default_settings() {
        let mut shared = Shared::new(Settings::default());
        let mut outcome = rog_energy_outcome();
        let snapshot = Arc::make_mut(&mut outcome.snapshot);
        for key in ["12:04:02", "12:05:00", "12:03:00"] {
            snapshot.frames.insert(key.into(), vec![3, 0x12]);
            snapshot.failed.insert(key.into(), "short frame".into());
        }
        apply_outcome(&outcome, &mut shared, 0);
        assert!(shared.full.is_none());
        assert_eq!(shared.quick.unwrap().level, 47);
    }

    #[test]
    fn rog_partial_light_read_preserves_independent_settings() {
        let mut shared = Shared::new(Settings::default());
        let previous = proto::State { poll_code: 3, active_stage: 2, ..Default::default() };
        shared.full = Some(previous);
        apply_outcome(&rog_energy_outcome(), &mut shared, 0);
        let state = shared.ui_state().unwrap();
        assert_eq!(state.power, 47);
        assert_eq!(state.poll_code, 3);
        assert_eq!(state.active_stage, 2);
    }

    #[test]
    fn rog_partial_light_read_preserves_the_latest_valid_light_settings() {
        let mut shared = Shared::new(Settings::default());
        shared.full = Some(proto::State::default());
        let update = snapshot::fetch_light_with(3, "Wireless24G", |report_id, command, sub, _| {
            let mut frame = vec![0; 21];
            frame[..3].copy_from_slice(&[report_id, command, sub]);
            match sub {
                0x07 => frame[5] = 48,
                0x04 => frame[13] = 3,
                0x00 => frame[12] = 2,
                _ => return None,
            }
            Some(frame)
        });
        apply_outcome(&update, &mut shared, 0);
        apply_outcome(&rog_energy_outcome(), &mut shared, 0);
        let state = shared.ui_state().unwrap();
        assert_eq!(state.power, 47);
        assert_eq!(state.poll_code, 3);
        assert_eq!(state.active_stage, 2);
    }

    #[test]
    fn rog_unknown_mac_keeps_distinct_devices_and_cannot_verify_identity() {
        let first = history_owner_device("receiver-a", DeviceFamily::Mouse, true, None);
        let second = history_owner_device("receiver-b", DeviceFamily::Mouse, true, None);
        for mac in ["", "00:00:00:00:00:00", "FF:FF:FF:FF:FF:FF", "ff:ff:ff:ff:ff:ff"] {
            let identity = proto::Identity { mouse_mac: mac.into(), ..Default::default() };
            assert!(identity.device_id().is_none());
            let first_key = crate::backends::rog::identity_key(first.link.as_ref().unwrap(), &identity);
            let second_key = crate::backends::rog::identity_key(second.link.as_ref().unwrap(), &identity);
            assert_ne!(first_key, second_key);
        }
        let mut identity = proto::Identity { mouse_mac: "12:34:56:78:9A:BC".into(), ..Default::default() };
        let first_key = crate::backends::rog::identity_key(first.link.as_ref().unwrap(), &identity);
        let second_key = crate::backends::rog::identity_key(second.link.as_ref().unwrap(), &identity);
        assert_eq!(first_key, second_key);
        assert_eq!(first_key, crate::device::stable_key("device:12:34:56:78:9A:BC"));
        identity.mouse_sn = " synthetic-serial ".into();
        assert_eq!(identity.device_id(), Some("synthetic-serial"));
        assert_eq!(crate::backends::rog::identity_key(first.link.as_ref().unwrap(), &identity),
            crate::device::stable_key("device:synthetic-serial"));
    }

    #[test]
    fn rog_light_samples_require_current_identity_before_reusing_settings() {
        let mut previous = history_owner_device("receiver", DeviceFamily::Mouse, true, None);
        previous.ident.mouse_sn = "first-mouse".into();
        previous.ident.mouse_mac = "12:34:56:78:9A:BC".into();
        previous.ident.model_name = "Previous model".into();
        previous.state = Some(proto::State { poll_code: 3, active_stage: 2, ..Default::default() });
        let link = previous.link.as_ref().unwrap();
        previous.reading.key = crate::backends::rog::identity_key(link, &previous.ident);
        let mut outcome = rog_energy_outcome();
        assert!(rog_record(link, &outcome, Some(&previous)).is_none());
        Arc::make_mut(&mut outcome.snapshot).identity.mouse_sn = "first-mouse".into();
        let same = rog_record(link, &outcome, Some(&previous)).unwrap();
        assert_eq!(same.reading.key, previous.reading.key);
        assert_eq!(same.state.as_ref().unwrap().poll_code, 3);
        assert_eq!(same.reading.percent(), Some(47));
        Arc::make_mut(&mut outcome.snapshot).identity = proto::Identity {
            mouse_mac: "12:34:56:78:9a:bc".into(), ..Default::default()
        };
        let same = rog_record(link, &outcome, Some(&previous)).unwrap();
        assert_eq!(same.reading.key, previous.reading.key);
        assert_eq!(same.ident.mouse_sn, "first-mouse");
        assert!(same.state.is_some());
        Arc::make_mut(&mut outcome.snapshot).identity.mouse_sn = "replacement-mouse".into();
        let replacement = rog_record(link, &outcome, Some(&previous)).unwrap();
        assert_ne!(replacement.reading.key, previous.reading.key);
        assert_ne!(replacement.ident.model_name, "Previous model");
        assert!(replacement.state.is_none());
        assert_eq!(replacement.reading.percent(), Some(47));
    }

    #[test]
    fn rog_unrelated_identity_kinds_and_placeholder_macs_do_not_prove_continuity() {
        let serial = proto::Identity { mouse_sn: "first".into(), ..Default::default() };
        let mac = proto::Identity { mouse_mac: "12:34:56:78:9A:BC".into(), ..Default::default() };
        assert!(!serial.same_device(&mac));
        for value in ["", "00:00:00:00:00:00", "ff:ff:ff:ff:ff:ff"] {
            let unknown = proto::Identity { mouse_mac: value.into(), ..Default::default() };
            assert!(!unknown.same_device(&unknown));
        }
        let previous = history_owner_device("receiver", DeviceFamily::Mouse, true, None);
        let link = previous.link.as_ref().unwrap();
        let record = rog_record(link, &rog_energy_outcome(), Some(&previous)).unwrap();
        assert_eq!(record.reading.key, link.device_key());
        assert!(record.ident.device_id().is_none());
    }

    #[test]
    fn rog_failed_reads_preserve_measurement_age_and_require_presence_evidence_to_disconnect() {
        let mut device = history_owner_device("receiver", DeviceFamily::Mouse, true, None);
        let measured = std::time::Instant::now();
        let lifetime = Duration::from_secs(180);
        device.battery_at = Some(measured);
        device.reading.battery = snapshot(BackendId::Rog, "receiver", 75).battery;
        device.state = Some(proto::State::default());
        mark_rog_unread(&mut device, None, measured + Duration::from_secs(1), lifetime);
        assert!(device.reading.connected);
        assert_eq!(device.reading.quality, crate::device::ReadingQuality::Cached);
        assert_eq!(device.battery_at, Some(measured));
        assert!(device.state.is_none());
        let present = ["RECEIVER".into(), "independent-receiver".into()].into();
        mark_rog_unread(&mut device, Some(&present), measured + lifetime, lifetime);
        assert!(device.reading.connected);
        assert_eq!(device.reading.quality, crate::device::ReadingQuality::Stale);
        assert_eq!(device.reading.percent(), None);
        let present = ["independent-receiver".into()].into();
        mark_rog_unread(&mut device, Some(&present), measured + lifetime, lifetime);
        assert!(!device.reading.connected);
    }

    #[test]
    fn rog_fallback_channels_never_expose_or_execute_configuration_writes() {
        let mut previous = history_owner_device("nonexistent-test-path", DeviceFamily::Mouse, true, None);
        previous.ident.mouse_sn = "first-mouse".into();
        previous.state = Some(proto::State::default());
        previous.link.as_mut().unwrap().read_only = true;
        let mut outcome = rog_energy_outcome();
        Arc::make_mut(&mut outcome.snapshot).identity = previous.ident.clone();
        for (key, sub) in [("12:04:00", 4), ("12:04:02", 4), ("12:04:03", 4),
            ("12:00:00", 0), ("12:06:00", 6), ("12:03:00", 3), ("12:05:00", 5)] {
            let mut frame = vec![0; 64];
            frame[..3].copy_from_slice(&[3, 0x12, sub]);
            let snapshot = Arc::make_mut(&mut outcome.snapshot);
            snapshot.frames.insert(key.into(), frame);
            snapshot.failed.remove(key);
        }
        assert!(outcome.snapshot.configuration().is_ok());
        let record = rog_record(previous.link.as_ref().unwrap(), &outcome, Some(&previous)).unwrap();
        assert_eq!(record.reading.percent(), Some(47));
        assert!(record.state.is_none());
        let mut shared = Shared::new(Settings::default());
        apply_rog_outcome(&outcome, &record, &mut shared, 0);
        assert!(shared.full.is_none());
        assert!(shared.ui_state().is_none());
        let target = record.command_target();
        for result in [crate::commands::run_cmd(&Cmd::Stage(1), target.as_ref()),
            crate::commands::run_file_cmd(&Cmd::Restore("nonexistent-backup".into()), target.as_ref())] {
            assert!(result.ok.is_none());
            assert!(result.err.as_ref().unwrap().contains("配对信息未确认"));
        }
    }

    #[test]
    fn rog_replacement_identity_retires_the_old_device_even_without_a_battery_reply() {
        let mut old = history_owner_device("receiver-a", DeviceFamily::Mouse, true, None);
        old.ident.mouse_sn = "first-mouse".into();
        old.reading.battery = snapshot(BackendId::Rog, "receiver-a", 47).battery;
        old.battery_at = Some(std::time::Instant::now());
        old.state = Some(proto::State::default());
        let independent = history_owner_device("receiver-b", DeviceFamily::Mouse, true, None);
        let link = old.link.clone().unwrap();
        let mut records = BTreeMap::from([("first".into(), old), ("other".into(), independent)]);
        let mut outcome = rog_energy_outcome();
        let snapshot = Arc::make_mut(&mut outcome.snapshot);
        snapshot.identity.mouse_sn = "replacement-mouse".into();
        snapshot.frames.remove("12:07:00");
        assert!(reconcile_rog_identity(&mut records, &link, &snapshot.identity).is_none());
        assert!(rog_record(&link, &outcome, None).is_none());
        assert!(!records["first"].reading.connected);
        assert!(records["first"].state.is_none());
        assert_eq!(records["first"].reading.quality, crate::device::ReadingQuality::Stale);
        assert!(records["other"].reading.connected);
    }

    #[test]
    fn rog_serial_promotion_and_path_change_preserve_one_identity_and_preferences() {
        let mut previous = history_owner_device("receiver-a", DeviceFamily::Mouse, true, None);
        previous.ident.mouse_mac = "12:34:56:78:9A:BC".into();
        let mut link = previous.link.clone().unwrap();
        previous.reading.key = crate::backends::rog::identity_key(&link, &previous.ident);
        let old_key = previous.reading.key.clone();
        let mut outcome = rog_energy_outcome();
        let identity = &mut Arc::make_mut(&mut outcome.snapshot).identity;
        identity.mouse_mac = previous.ident.mouse_mac.clone();
        identity.mouse_sn = "confirmed-serial".into();
        let promoted = rog_record(&link, &outcome, Some(&previous)).unwrap();
        assert_ne!(promoted.reading.key, old_key);
        let mut shared = Shared::new(Settings::default());
        shared.active_key = Some(old_key.clone());
        shared.cfg.device_names.insert(old_key.clone(), "My device".into());
        shared.promote_device_key(&old_key, &promoted.reading.key);
        assert_eq!(shared.active_key.as_ref(), Some(&promoted.reading.key));
        assert_eq!(shared.cfg.device_names[&promoted.reading.key], "My device");
        let mut records = BTreeMap::from([(promoted.reading.key.clone(), promoted)]);
        link.iface.path = "receiver-c".into();
        let previous = reconcile_rog_identity(&mut records, &link, &outcome.snapshot.identity).unwrap();
        let reconnected = rog_record(&link, &outcome, Some(&previous)).unwrap();
        records.insert(reconnected.reading.key.clone(), reconnected);
        assert_eq!(records.len(), 1);
        assert_eq!(shared.active_key.as_ref(), records.keys().next());
        assert_eq!(records.values().next().unwrap().link.as_ref().unwrap().iface.path, "receiver-c");
    }

    #[test]
    fn rog_known_identity_retires_anonymous_channel_records_without_migrating_their_history() {
        let mut anonymous = history_owner_device("receiver", DeviceFamily::Mouse, true, None);
        let link = anonymous.link.clone().unwrap();
        anonymous.reading.key = link.device_key();
        let anonymous_key = anonymous.reading.key.clone();
        anonymous.reading.battery = snapshot(BackendId::Rog, "receiver", 47).battery;
        let mut known = history_owner_device("wired", DeviceFamily::Mouse, true, None);
        known.ident.mouse_sn = "known-device".into();
        known.reading.key = crate::backends::rog::identity_key(known.link.as_ref().unwrap(), &known.ident);
        let known_key = known.reading.key.clone();
        let mut shared = Shared::new(Settings::default());
        shared.cfg.device_names.insert(anonymous_key.clone(), "Unconfirmed device".into());
        shared.cfg.device_names.insert(known_key.clone(), "Known device".into());
        let mut records = BTreeMap::from([(anonymous_key.clone(), anonymous), (known_key.clone(), known)]);
        let mut outcome = rog_energy_outcome();
        Arc::make_mut(&mut outcome.snapshot).identity.mouse_sn = "known-device".into();
        let previous = reconcile_rog_identity(&mut records, &link, &outcome.snapshot.identity);
        let record = rog_record(&link, &outcome, previous.as_ref()).unwrap();
        records.insert(record.reading.key.clone(), record);
        shared.replace_rog_records(records);
        assert_eq!(shared.devices.len(), 1);
        assert!(shared.devices[&known_key].reading.connected);
        assert!(!shared.devices.contains_key(&anonymous_key));
        assert!(shared.key_aliases.is_empty());
        assert_eq!(shared.cfg.device_names[&known_key], "Known device");
        assert_eq!(shared.cfg.device_names[&anonymous_key], "Unconfirmed device");
    }

    #[test]
    fn rog_stalled_reader_expires_battery_without_disconnecting_other_devices() {
        let mut shared = Shared::new(Settings::default());
        let now = std::time::Instant::now();
        let mut device = history_owner_device("rog", DeviceFamily::Mouse, true, None);
        device.reading.battery = snapshot(BackendId::Rog, "rog", 70).battery;
        device.battery_at = Some(now);
        device.state = Some(proto::State::default());
        shared.full = device.state.clone();
        shared.primary_key = Some("rog".into());
        shared.devices.insert("rog".into(), device.clone());
        shared.expire_readings_at(now + rog_sample_lifetime(&shared.cfg) - Duration::from_secs(1));
        assert_eq!(shared.devices["rog"].reading.percent(), Some(70));
        let expired = now + rog_sample_lifetime(&shared.cfg);
        let mut other = snapshot(BackendId::Logitech, "other", 80);
        other.battery_at = Some(expired);
        merge_additional_at(&mut shared, BackendId::Logitech, vec![other].into(), expired);
        shared.expire_readings_at(expired);
        assert!(shared.devices["rog"].reading.connected);
        assert_eq!(shared.devices["rog"].reading.quality, crate::device::ReadingQuality::Stale);
        assert_eq!(shared.devices["rog"].reading.percent(), None);
        assert!(shared.devices["rog"].state.is_none());
        assert!(shared.full.is_none());
        assert_eq!(shared.devices["other"].reading.percent(), Some(80));
        device.battery_at = Some(expired + Duration::from_secs(1));
        shared.replace_rog_records(BTreeMap::from([("rog".into(), device)]));
        assert_eq!(shared.devices["rog"].reading.percent(), Some(70));
        assert_eq!(shared.devices["other"].reading.percent(), Some(80));
    }

    fn dormant_store_updates() -> StoreUpdates {
        StoreUpdates {
            controller: crate::store::Controller::for_test(),
            preparation: RefCell::new(None),
            writes_blocked: Cell::new(false),
            ticking: Cell::new(false),
        }
    }

    fn preparation(action: StorePreparationAction) -> StorePreparation {
        StorePreparation {
            action, started: std::time::Instant::now(), worker: None, result: None, canceled: false,
        }
    }

    #[test]
    fn store_preparation_does_not_stop_monitoring_workers() {
        let shared = Arc::new(Mutex::new(Shared::new(Settings::default())));
        let signal = Signal::new(60);
        lock_shared(&shared).store_update_pending = true;
        assert!(!submit(&shared, &signal, Cmd::Stage(0)));
        assert!(!signal.shutdown.load(Ordering::Relaxed));
        assert!(lock_shared(&shared).pending.is_empty());
    }

    #[test]
    fn restart_retry_waits_for_device_writes_and_remains_cancelable() {
        let shared = Arc::new(Mutex::new(Shared::new(Settings::default())));
        let signal = Signal::new(60);
        let updates = StoreUpdates {
            controller: crate::store::Controller::for_test_phase(crate::store::Phase::RestartFailed),
            ..dormant_store_updates()
        };
        lock_shared(&shared).pending.push_back((Cmd::Stage(0), None));
        assert!(updates.begin(StorePreparationAction::Restart, &shared));
        assert!(lock_shared(&shared).store_update_pending);
        assert!(updates.tick(&shared, &signal).1.is_none());
        assert!(updates.preparation.borrow().as_ref().unwrap().worker.is_none());
        assert_eq!(lock_shared(&shared).pending.len(), 1);
        assert!(!signal.shutdown.load(Ordering::Relaxed));
        updates.cancel();
        updates.tick(&shared, &signal);
        assert_eq!(updates.view().phase, crate::store::Phase::RestartFailed);
        assert!(!updates.busy());
        assert!(!lock_shared(&shared).store_update_pending);
        assert!(!signal.shutdown.load(Ordering::Relaxed));
    }

    #[test]
    fn store_preparation_waits_for_queued_and_in_flight_device_writes() {
        let mut state = Shared::new(Settings::default());
        assert!(!state.writes_pending());
        state.rog_write_active = true;
        assert!(state.writes_pending());
        state.rog_write_active = false;
        state.pending.push_back((Cmd::Stage(0), None));
        assert!(state.writes_pending());
        state.pending.clear();
        state.source_busy.insert(BackendId::CompX);
        assert!(state.writes_pending());
        state.source_busy.clear();
        state.source_pending.insert(BackendId::CompX, VecDeque::from([Cmd::Stage(0)]));
        assert!(state.writes_pending());
        state.source_pending.clear();
        assert!(!state.writes_pending());
    }

    #[test]
    fn canceling_store_preparation_restores_commands_without_setting_shutdown() {
        let shared = Arc::new(Mutex::new(Shared::new(Settings::default())));
        let signal = Signal::new(60);
        let updates = dormant_store_updates();
        lock_shared(&shared).store_update_pending = true;
        updates.writes_blocked.set(true);
        updates.preparation.replace(Some(preparation(StorePreparationAction::ExitToStore)));
        updates.cancel();
        assert!(updates.tick(&shared, &signal).1.is_none());
        assert!(!updates.busy());
        assert!(!lock_shared(&shared).store_update_pending);
        assert!(!signal.shutdown.load(Ordering::Relaxed));
        assert!(submit(&shared, &signal, Cmd::Stage(0)));
    }

    #[test]
    fn failed_checkpoint_keeps_the_app_running_and_restores_writes() {
        let shared = Arc::new(Mutex::new(Shared::new(Settings::default())));
        let signal = Signal::new(60);
        let updates = dormant_store_updates();
        let mut job = preparation(StorePreparationAction::Install);
        let (sender, receiver) = std::sync::mpsc::channel();
        sender.send(Err("save failed".into())).unwrap();
        job.worker = Some(receiver);
        updates.preparation.replace(Some(job));
        updates.writes_blocked.set(true);
        lock_shared(&shared).store_update_pending = true;
        assert_eq!(updates.tick(&shared, &signal).1.as_deref(), Some("save failed"));
        assert!(!updates.busy());
        assert!(!lock_shared(&shared).store_update_pending);
        assert!(!signal.shutdown.load(Ordering::Relaxed));
    }

    #[test]
    fn accepted_update_continues_after_a_successful_checkpoint() {
        let mut job = preparation(StorePreparationAction::Install);
        job.result = Some(Ok(()));
        assert!(job.can_finish());
        job.canceled = true;
        assert!(job.can_finish());
    }

    #[test]
    fn canceled_checkpoint_worker_finishes_before_writes_resume() {
        let mut job = preparation(StorePreparationAction::Install);
        let (_sender, receiver) = std::sync::mpsc::channel();
        job.worker = Some(receiver);
        job.canceled = true;
        assert!(!job.can_finish());
        job.result = Some(Ok(()));
        assert!(job.can_finish());
    }

    #[test]
    fn store_write_wait_timeout_does_not_discard_commands_or_stop_workers() {
        let shared = Arc::new(Mutex::new(Shared::new(Settings::default())));
        let signal = Signal::new(60);
        let updates = dormant_store_updates();
        let mut job = preparation(StorePreparationAction::Install);
        job.started -= Duration::from_secs(31);
        updates.preparation.replace(Some(job));
        updates.writes_blocked.set(true);
        let mut state = lock_shared(&shared);
        state.store_update_pending = true;
        state.pending.push_back((Cmd::Stage(0), None));
        drop(state);
        assert!(updates.tick(&shared, &signal).1.is_some());
        assert_eq!(lock_shared(&shared).pending.len(), 1);
        assert!(!lock_shared(&shared).store_update_pending);
        assert!(!signal.shutdown.load(Ordering::Relaxed));
    }

    #[test]
    fn unified_hid_scheduler_honors_per_backend_cadence_and_poke() {
        let signal = Signal::new(60);
        let start = std::time::Instant::now();
        let mut last_run = BTreeMap::new();
        let active = |backend| matches!(backend, BackendId::Rapoo | BackendId::DualSense);

        // 首次启动时全部 HID 后端都应立即执行（不含 Bluetooth / XInput）。
        let initial = due_hid_backends(
            &last_run,
            start,
            true,
            active,
            |limit| signal.work_interval_ms(limit),
        );
        assert!(!initial.contains(&BackendId::Bluetooth));
        assert!(!initial.contains(&BackendId::XInput));
        assert!(initial.contains(&BackendId::Rapoo));
        assert!(initial.contains(&BackendId::LogitechHeadset));
        assert_eq!(initial.len(), crate::backends::ADDITIONAL_BACKENDS.len() - 2);

        for backend in &initial {
            last_run.insert(*backend, start);
        }

        // 未接入设备的空转场景：2 秒和 10 秒时不应因缺席的 Rapoo/DualSense 触发全量扫描，
        // 统一等待用户刷新周期（60 秒）或热插拔事件唤醒。
        assert!(due_hid_backends(
            &last_run,
            start + Duration::from_secs(2),
            false,
            |_| false,
            |limit| signal.work_interval_ms(limit),
        )
        .is_empty());
        assert_eq!(
            next_hid_wait(
                &last_run,
                start + Duration::from_secs(2),
                |_| false,
                |limit| signal.work_interval_ms(limit),
            ),
            Duration::from_secs(58)
        );

        // 2 秒后只有当前已接入的 2s 活跃后端（Rapoo / DualSense）到期，且不需要重跑全量 HID 枚举。
        let at_2s = start + Duration::from_secs(2);
        let due_2s = due_hid_backends(
            &last_run,
            at_2s,
            false,
            active,
            |limit| signal.work_interval_ms(limit),
        );
        assert!(due_2s.contains(&BackendId::Rapoo));
        assert!(due_2s.contains(&BackendId::DualSense));
        assert!(!due_2s.contains(&BackendId::AulaG9));
        assert!(!due_2s.contains(&BackendId::Logitech));
        assert!(!due_2s.contains(&BackendId::LogitechHeadset));
        assert!(!needs_full_hid_scan(
            false,
            &due_2s,
            active,
            Some(start),
            at_2s,
            Duration::from_secs(60),
        ));

        // 收到手动刷新或 WM_DEVICECHANGE（force_all=true）时全部 HID 后端立刻唤醒并执行全量扫描。
        let forced = due_hid_backends(
            &last_run,
            start + Duration::from_millis(200),
            true,
            active,
            |limit| signal.work_interval_ms(limit),
        );
        assert_eq!(forced.len(), initial.len());
        assert!(needs_full_hid_scan(
            true,
            &forced,
            active,
            Some(start),
            start + Duration::from_millis(200),
            Duration::from_secs(60),
        ));

        // 下次等待时间在有活跃 2s 后端时精确贴合其周期。
        let wait = next_hid_wait(
            &last_run,
            start + Duration::from_millis(500),
            active,
            |limit| signal.work_interval_ms(limit),
        );
        assert_eq!(wait, Duration::from_millis(1500));
    }

    #[test]
    fn store_downloading_polls_fast_without_blocking_app_actions() {
        let updates = StoreUpdates {
            controller: crate::store::Controller::for_test_phase(crate::store::Phase::Downloading),
            ..dormant_store_updates()
        };
        assert!(!updates.busy());
        assert!(updates.polling());
        assert_eq!(updates.close_action("minimize", true, true), WindowCloseAction::Hide);
    }

    #[test]
    fn store_installation_overrides_close_to_tray_and_close_confirmation() {
        let updates = dormant_store_updates();
        updates.preparation.replace(Some(preparation(StorePreparationAction::Install)));
        for mode in ["ask", "minimize", "quit"] {
            assert_eq!(updates.close_action(mode, true, true), WindowCloseAction::Quit);
        }
        updates.preparation.replace(None);
        assert_eq!(updates.close_action("minimize", true, true), WindowCloseAction::Hide);
        assert_eq!(updates.close_action("ask", true, true), WindowCloseAction::Ask);
    }

    #[test]
    fn close_to_background_keeps_the_window_reachable_with_either_indicator() {
        for (tray, taskbar) in [(true, false), (false, true), (true, true)] {
            assert_eq!(window_close_action("minimize", tray, taskbar), WindowCloseAction::Hide);
            assert_eq!(window_close_action("ask", tray, taskbar), WindowCloseAction::Ask);
            assert_eq!(window_close_action("quit", tray, taskbar), WindowCloseAction::Quit);
        }
        assert_eq!(window_close_action("minimize", false, false), WindowCloseAction::Minimize);
        assert_eq!(window_close_action("quit", false, false), WindowCloseAction::Quit);
    }

    #[test]
    fn feedback_candidates_read_existing_shared_samples_and_configuration_without_refreshing_hardware() {
        let reading = DeviceReading { key: "feedback-device".into(), name: "Logitech G304".into(),
            family: DeviceFamily::Mouse, connected: true, battery: Some(Battery { percent: Some(25),
                estimated_percent: None, charging: Some(false), voltage_mv: None, approximate: false, level: None }),
            ..Default::default() };
        let mut shared = Shared::new(Settings::default());
        shared.replace_mock_readings(vec![reading]);
        let before = shared.refresh_generation;
        let current = feedback_candidates(&shared);
        assert_eq!(current.len(), 1);
        assert!(current[0].diagnostics.contains("Battery: 25%"));
        assert!(current[0].diagnostics.contains("Current DPI: 800"));
        assert!(current[0].diagnostics.contains("Polling rate: 1000 Hz"));
        assert!(current[0].diagnostics.contains("Captured at (Unix ms):"));
        shared.readings[0].battery.as_mut().unwrap().percent = Some(35);
        shared.readings[0].battery.as_mut().unwrap().charging = Some(true);
        let updated = feedback_candidates(&shared);
        assert!(updated[0].same_source(&current[0]));
        assert!(updated[0].diagnostics.contains("Battery: 35%"));
        assert!(updated[0].diagnostics.contains("Charging: yes"));
        let record = shared.devices.get_mut("feedback-device").unwrap();
        record.basic = None;
        record.state = Some(proto::State { active_stage: 2, poll_code: 2,
            enc: [proto::encode_dpi(400), proto::encode_dpi(800), proto::encode_dpi(1600), proto::encode_dpi(3200)],
            ..Default::default() });
        let rog = feedback_candidates(&shared);
        assert!(rog[0].diagnostics.contains("Current DPI: 800"));
        assert!(rog[0].diagnostics.contains("Polling rate: 500 Hz"));
        shared.devices.get_mut("feedback-device").unwrap().state = None;
        let unknown = feedback_candidates(&shared);
        assert!(unknown[0].diagnostics.contains("Current DPI: unknown"));
        assert!(unknown[0].diagnostics.contains("Polling rate: unknown"));
        assert_eq!(shared.refresh_generation, before);
        assert!(shared.pending.is_empty());
        assert!(shared.source_pending.values().all(VecDeque::is_empty));
    }

    #[test]
    fn mock_mouse_settings_survive_battery_refresh_without_changing_other_devices() {
        let mouse = DeviceReading {
            key: "mock-mouse".into(), name: "Logitech G304".into(),
            family: DeviceFamily::Mouse, connected: true, ..Default::default()
        };
        let other = DeviceReading {
            key: "mock-other".into(), name: "Razer mouse".into(),
            family: DeviceFamily::Mouse, connected: true, ..Default::default()
        };
        let mut shared = Shared::new(Settings::default());
        shared.replace_mock_readings(vec![mouse.clone(), other.clone()]);
        let target = shared.devices["mock-mouse"].basic.as_ref().unwrap().target.clone();
        apply_mock_cmd(&mut shared, &Cmd::BasicDpi { target: target.clone(), dpi: 2400 });
        apply_mock_cmd(&mut shared, &Cmd::BasicPollingRate { target, hz: 500 });
        shared.replace_mock_readings(vec![mouse, other]);
        let basic = shared.devices["mock-mouse"].basic.as_ref().unwrap();
        assert_eq!(basic.dpi.current, Some(2400));
        assert_eq!(basic.dpi.current_y, Some(2400));
        assert_eq!(basic.polling_rate.current, Some(500));
        let untouched = shared.devices["mock-other"].basic.as_ref().unwrap();
        assert_eq!(untouched.dpi.current, Some(800));
        assert_eq!(untouched.polling_rate.current, Some(1000));
    }

    #[test]
    fn mock_rog_mouse_keeps_its_hardware_controls_after_refresh() {
        let mouse = DeviceReading {
            key: "mock-rog".into(), name: "ROG Keris".into(),
            family: DeviceFamily::Mouse, connected: true, ..Default::default()
        };
        let mut shared = Shared::new(Settings::default());
        shared.replace_mock_readings(vec![mouse.clone()]);
        shared.active_key = Some("mock-rog".into());
        assert!(shared.devices["mock-rog"].basic.is_none());
        assert!(shared.devices["mock-rog"].state.is_some());
        apply_mock_cmd(&mut shared, &Cmd::Dpi { stage: 2, dpi: 2400, rgb: None });
        apply_mock_cmd(&mut shared, &Cmd::Poll(500));
        shared.replace_mock_readings(vec![mouse]);
        let device_state = shared.devices["mock-rog"].state.as_ref().unwrap();
        assert_eq!(device_state.enc[1], proto::encode_dpi(2400));
        assert_eq!(device_state.poll_code, proto::poll_code_of(500).unwrap());
    }

    #[test]
    fn mock_tray_stage_switch_updates_only_its_device_without_hardware_work() {
        let readings = crate::mock::parse("mouse|Logitech G304|88|0\nmouse|Logitech G304|62|1\n");
        let selected = readings[1].key.clone();
        let other = readings[0].key.clone();
        let mut state = Shared::new(Settings::default());
        state.replace_mock_readings(readings.clone());
        state.active_key = Some(other.clone());
        let target = state.devices[&selected].basic.as_ref().unwrap().target.clone();
        let shared = Arc::new(Mutex::new(state));
        let signal = Signal::new(60);
        for index in [2, 0, 3, 1, 2] {
            let popup = popup_dpi_states(&lock_shared(&shared));
            let stage = popup[&selected].stages[index];
            assert!(submit(&shared, &signal, Cmd::BasicDpiStage {
                target: target.clone(), stage, context: popup[&selected].context.unwrap(),
            }));
            let mut state = lock_shared(&shared);
            state.replace_mock_readings(readings.clone());
            let popup = popup_dpi_states(&state);
            assert_eq!(popup[&selected].current, Some(stage.value));
            assert_eq!(popup[&selected].active, Some(stage.index));
            assert_eq!(popup[&other].current, Some(800));
            assert_eq!(state.results.back().unwrap().err, None);
            assert!(state.results.back().unwrap().ok.is_some());
            assert!(state.pending.is_empty() && state.source_pending.is_empty());
            assert!(!state.writes_pending());
        }
    }

    #[test]
    fn mock_rog_switch_and_edit_use_selected_mouse_and_one_based_stages() {
        let readings = crate::mock::parse("mouse|ROG HARPE ACE|88|0\nmouse|ROG HARPE ACE|62|1\n");
        let selected = readings[1].key.clone();
        let other = readings[0].key.clone();
        let mut state = Shared::new(Settings::default());
        state.replace_mock_readings(readings.clone());
        state.active_key = Some(selected.clone());
        let shared = Arc::new(Mutex::new(state));
        let signal = Signal::new(60);
        assert!(submit(&shared, &signal, Cmd::Dpi { stage: 4, dpi: 2400, rgb: None }));
        assert!(submit(&shared, &signal, Cmd::Stage(4)));
        let mut state = lock_shared(&shared);
        state.active_key = Some(other.clone());
        state.replace_mock_readings(readings);
        let popup = popup_dpi_states(&state);
        assert_eq!(popup[&selected].current, Some(2400));
        assert_eq!(popup[&selected].active, Some(4));
        assert_eq!(popup[&other].current, Some(800));
        assert_eq!(popup[&other].stages[3].value, 3200);
        assert!(state.results.iter().all(|result| result.err.is_none() && result.ok.is_some()));
        assert!(!state.writes_pending());
    }

    #[test]
    fn mock_disconnected_mouse_does_not_report_a_successful_stage_switch() {
        let readings = crate::mock::parse("mouse|ROG HARPE ACE|88|0|offline\n");
        let key = readings[0].key.clone();
        let mut state = Shared::new(Settings::default());
        state.replace_mock_readings(readings);
        state.active_key = Some(key.clone());
        let shared = Arc::new(Mutex::new(state));
        assert!(submit(&shared, &Signal::new(60), Cmd::Stage(3)));
        let state = lock_shared(&shared);
        assert_eq!(state.devices[&key].state.as_ref().unwrap().active_stage, 2);
        assert!(state.results.back().unwrap().err.is_some());
        assert!(state.results.back().unwrap().ok.is_none());
        assert!(!state.writes_pending());
    }

    #[test]
    fn mock_commands_respect_store_update_preparation() {
        let readings = crate::mock::parse("mouse|Logitech G304|88|0\n");
        let key = readings[0].key.clone();
        let mut state = Shared::new(Settings::default());
        state.replace_mock_readings(readings);
        state.store_update_pending = true;
        let target = state.devices[&key].basic.as_ref().unwrap().target.clone();
        let shared = Arc::new(Mutex::new(state));
        assert!(!submit(&shared, &Signal::new(60), Cmd::BasicDpi { target, dpi: 1600 }));
        let state = lock_shared(&shared);
        assert_eq!(state.devices[&key].basic.as_ref().unwrap().dpi.current, Some(800));
        assert!(state.results.is_empty());
    }

    #[test]
    fn queued_device_reorder_cannot_reorder_a_changed_list() {
        let displayed = vec!["mouse".into(), "keyboard".into(), "headset".into()];
        let mut readings: Vec<_> = displayed.iter().map(|key: &String| DeviceReading {
            key: key.clone(), ..Default::default()
        }).collect();
        assert_eq!(reordered_device_keys(&displayed, &readings, 2, 0),
            Some(vec!["headset".into(), "mouse".into(), "keyboard".into()]));
        readings.swap(0, 1);
        assert!(reordered_device_keys(&displayed, &readings, 2, 0).is_none());
        readings.swap(0, 1);
        readings[1].key = "replacement".into();
        assert!(reordered_device_keys(&displayed, &readings, 2, 0).is_none());
        assert!(reordered_device_keys(&displayed, &[], 2, 0).is_none());
    }

    #[test]
    fn airpods_cached_samples_expire_and_switch_to_windows_without_duplicate_cards() {
        use crate::backends::BatterySource;
        let now = std::time::Instant::now();
        let mut shared = Shared::new(Settings::default());
        let mut sample = snapshot(BackendId::Bluetooth, "airpods-headset", 70);
        sample.target.battery_source = BatterySource::AirPods;
        sample.battery_at = Some(now);
        sample.battery.as_mut().unwrap().approximate = true;
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![sample.clone()].into(), now);
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![sample.clone()].into(), now + Duration::from_secs(200));
        assert_eq!(shared.devices["airpods-headset"].basic_status.as_ref().unwrap().confirmed_at, None);
        shared.expire_readings_at(now + crate::backends::airpods::SAMPLE_LIFETIME);
        assert_eq!(shared.devices["airpods-headset"].reading.percent(), None);
        sample.target.battery_source = BatterySource::Windows;
        sample.battery_at = Some(now - Duration::from_secs(10));
        sample.battery.as_mut().unwrap().percent = Some(65);
        sample.battery.as_mut().unwrap().approximate = false;
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![sample].into(), now + Duration::from_secs(320));
        assert_eq!(shared.devices.len(), 1);
        assert_eq!(shared.devices["airpods-headset"].reading.percent(), Some(65));
    }

    #[test]
    fn soundcore_cached_samples_expire_and_switch_to_windows_without_duplicate_cards() {
        use crate::backends::BatterySource;
        let now = std::time::Instant::now();
        let mut shared = Shared::new(Settings::default());
        let mut sample = snapshot(BackendId::Bluetooth, "soundcore-headset", 40);
        sample.target.battery_source = BatterySource::Soundcore;
        sample.battery_at = Some(now);
        sample.battery.as_mut().unwrap().approximate = true;
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![sample.clone()].into(), now);
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![sample.clone()].into(), now+Duration::from_secs(400));
        assert_eq!(shared.devices["soundcore-headset"].basic_status.as_ref().unwrap().confirmed_at, None);
        shared.expire_readings_at(now + crate::backends::soundcore::SAMPLE_LIFETIME);
        assert_eq!(shared.devices["soundcore-headset"].reading.percent(), None);
        sample.target.battery_source = BatterySource::Windows;
        sample.battery_at = Some(now-Duration::from_secs(10));
        sample.battery.as_mut().unwrap().percent = Some(45);
        sample.battery.as_mut().unwrap().approximate = false;
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![sample].into(), now+Duration::from_secs(700));
        assert_eq!(shared.devices.len(), 1);
        assert_eq!(shared.devices["soundcore-headset"].reading.percent(), Some(45));
    }

    #[test]
    fn sony_mdr_samples_expire_and_switch_to_older_windows_sample_without_duplicate_cards() {
        use crate::backends::BatterySource;
        let now = std::time::Instant::now();
        let mut shared = Shared::new(Settings::default());
        let mut sample = snapshot(BackendId::Bluetooth, "sony-headset", 15);
        sample.target.battery_source = BatterySource::SonyMdr;
        sample.battery_at = Some(now);
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![sample.clone()].into(), now);
        let later = now + Duration::from_secs(400);
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![sample.clone()].into(), later);
        assert_eq!(shared.devices["sony-headset"].reading.percent(), Some(15));
        assert_eq!(shared.devices["sony-headset"].basic_status.as_ref().unwrap().confirmed_at, None);
        shared.expire_readings_at(now + crate::backends::sony_mdr::SAMPLE_LIFETIME);
        assert_eq!(shared.devices["sony-headset"].reading.percent(), None);
        sample.target.battery_source = BatterySource::Windows;
        sample.battery_at = Some(now - Duration::from_secs(10));
        sample.battery.as_mut().unwrap().percent = Some(20);
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![sample.clone()].into(), now + Duration::from_secs(700));
        assert_eq!(shared.devices.len(), 1);
        assert_eq!(shared.devices["sony-headset"].reading.percent(), Some(20));
        assert_eq!(shared.devices["sony-headset"].battery_at, sample.battery_at);
        sample.target.battery_source = BatterySource::SonyMdr;
        sample.battery_at = Some(now + Duration::from_secs(710));
        sample.battery.as_mut().unwrap().percent = Some(14);
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![sample].into(), now + Duration::from_secs(710));
        assert_eq!(shared.devices.len(), 1);
        assert_eq!(shared.devices["sony-headset"].reading.percent(), Some(14));
        assert_eq!(shared.devices["sony-headset"].basic_status.as_ref().unwrap().confirmed_at, None);
    }

    fn snapshot(backend: BackendId, key: &str, percent: u8) -> Snapshot {
        Snapshot { target: Target { key: key.into(), name: "Test mouse".into(), family: DeviceFamily::Mouse,
            backend, address: 1, verified_identity: false, battery_source: crate::backends::BatterySource::Device, endpoint: crate::backends::Endpoint::Hid(hid::HidInterface {
                path: key.into(), serial: String::new(), product: "Test mouse".into(),
                vendor_id: 0, product_id: 0, usage_page: 1, usage: 2,
                input_len: 20, output_len: 20, feature_len: 0,
            }) }, connected: true, battery_unavailable: false, battery_at: Some(std::time::Instant::now()), polling_rate: Default::default(),
 sensor_mode: Default::default(), dpi: Dpi::default(), battery: Some(Battery { estimated_percent: None, percent: Some(percent),
                charging: Some(false), voltage_mv: None, approximate: false, level: None }) }
    }

    fn history_owner_device(
        key: &str,
        family: DeviceFamily,
        linked: bool,
        basic: Option<Snapshot>,
    ) -> DeviceSnapshot {
        let iface = hid::HidInterface {
            path: key.into(), serial: String::new(), product: "Test mouse".into(),
            vendor_id: 0, product_id: 0, usage_page: 1, usage: 2,
            input_len: 20, output_len: 20, feature_len: 0,
        };
        DeviceSnapshot {
            reading: DeviceReading {
                key: key.into(), name: "Test mouse".into(), family, battery: None,
                connected: true, quality: crate::device::ReadingQuality::Live,
            },
            ident: Default::default(),
            state: None,
            link: linked.then(|| hid::Link {
                mode: "Wireless24G".into(), report_id: 0, read_only: false, iface,
                all_interfaces: Vec::new(),
            }),
            battery_at: None,
            full_at: std::time::Instant::now(),
            detail_loaded: true,
            basic,
            basic_status: None,
        }
    }

    #[test]
    fn legacy_rog_history_ignores_bluetooth_mice_with_link_metadata() {
        let bluetooth = history_owner_device(
            "bluetooth",
            DeviceFamily::Mouse,
            true,
            Some(snapshot(BackendId::Bluetooth, "bluetooth", 80)),
        );
        let mut devices = std::collections::BTreeMap::from([("bluetooth".into(), bluetooth)]);
        assert_eq!(legacy_rog_history_owner(&devices), None);

        devices.insert(
            "rog".into(),
            history_owner_device("rog", DeviceFamily::Mouse, true, None),
        );
        assert_eq!(legacy_rog_history_owner(&devices).as_deref(), Some("rog"));

        devices.insert(
            "rog-two".into(),
            history_owner_device("rog-two", DeviceFamily::Mouse, true, None),
        );
        assert_eq!(legacy_rog_history_owner(&devices), None);
    }

    #[test]
    fn history_collects_each_device_family_without_republishing_cached_samples() {
        let mut shared = Shared::new(Settings::default());
        let at = std::time::Instant::now();
        for (backend, key, family) in [
            (BackendId::Rapoo, "mouse", DeviceFamily::Mouse),
            (BackendId::MchoseK87s, "keyboard", DeviceFamily::Keyboard),
            (BackendId::Moondrop, "headset", DeviceFamily::Headset),
            (BackendId::XInput, "gamepad", DeviceFamily::Gamepad),
        ] {
            let mut sample = snapshot(backend, key, 70);
            sample.target.family = family; sample.battery_at = Some(at);
            shared.publish_additional(backend, vec![sample.clone()], 0, 1);
            let (rows, _) = shared.history_tracker.take_pending();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].0, key);
            assert_eq!(rows[0].1.level, 70);
            shared.publish_additional(backend, vec![sample], 0, 2);
            assert!(shared.history_tracker.take_pending().0.is_empty());
        }
        assert_eq!(shared.devices.len(), 4);
    }

    #[test]
    fn history_alias_on_first_verified_report_survives_a_path_reload() {
        let mut shared = Shared::new(Settings::default());
        let mut sample = snapshot(BackendId::Logitech, "channel", 70);
        let old = sample.target.unverified_key();
        sample.target.key = "verified-device".into(); sample.target.verified_identity = true;
        shared.publish_additional(BackendId::Logitech, vec![sample.clone()], 0, 1);
        shared.reload_history();
        let (rows, aliases) = shared.history_tracker.take_pending();
        assert_eq!(rows[0].0, "verified-device");
        assert!(aliases.contains(&(old, "verified-device".into())));
        sample.target.key = "replacement".into();
        shared.publish_additional(BackendId::Logitech, vec![sample], 0, 2);
        let (_, aliases) = shared.history_tracker.take_pending();
        assert!(!aliases.iter().any(|(from, to)| from == "verified-device" && to == "replacement"));
    }

    #[test]
    fn history_clear_drops_queued_samples_and_does_not_reuse_the_current_measurement() {
        let mut shared = Shared::new(Settings::default());
        let sample = snapshot(BackendId::Rapoo, "mouse", 70);
        shared.publish_additional(BackendId::Rapoo, vec![sample.clone()], 0, 1);
        shared.reset_history();
        shared.publish_additional(BackendId::Rapoo, vec![sample], 0, 2);
        assert!(shared.history_tracker.take_pending().0.is_empty());
    }

    #[test]
    fn taskbar_strip_lists_every_connected_device_with_battery_in_display_order() {
        let reading = |key: &str, family: DeviceFamily, percent: Option<u8>,
            connected: bool| DeviceReading {
            key: key.into(),
            name: key.into(),
            family,
            battery: percent.map(|percent| Battery {
                percent: Some(percent),
                estimated_percent: None,
                charging: Some(key == "mouse"),
                voltage_mv: None,
                approximate: false,
                level: None,
            }),
            connected,
            quality: crate::device::ReadingQuality::Live,
        };
        let readings = vec![
            reading("mouse", DeviceFamily::Mouse, Some(81), true),
            reading("keyboard", DeviceFamily::Keyboard, Some(64), true),
            reading("offline", DeviceFamily::Headset, Some(50), false),
        ];
        let mut cfg = Settings::default();
        cfg.device_tray
            .entry("keyboard".into())
            .or_default()
            .kind = crate::tray_prefs::TrayKind::Headset;
        let strip = taskbar_strip_content(&readings, &cfg).unwrap();
        assert_eq!(strip.items.len(), 2);
        assert_eq!(strip.items[0].level.map(|level| level.value), Some(81));
        assert!(strip.items[0].charging);
        assert_eq!(strip.items[0].kind, crate::tray_prefs::TrayKind::Mouse);
        assert_eq!(strip.items[1].level.map(|level| level.value), Some(64));
        assert!(!strip.items[1].charging);
        assert_eq!(strip.items[1].kind, crate::tray_prefs::TrayKind::Headset);
        assert!(taskbar_strip_content(&readings[2..], &cfg).is_none());
    }

    #[test]
    fn rog_refresh_preserves_concurrent_additional_reading() {
        let mut shared = Shared::new(Settings::default());
        shared.publish_additional(BackendId::Logitech, vec![snapshot(BackendId::Logitech, "logitech", 75)], 0, 1);
        shared.replace_rog_records(BTreeMap::new());
        assert_eq!(shared.readings.len(), 1);
        assert_eq!(shared.readings[0].percent(), Some(75));
    }

    #[test]
    fn compx_stage_edit_and_rate_share_their_backend_queue_and_stale_poll_guard() {
        let shared=Arc::new(Mutex::new(Shared::new(Settings::default())));let signal=Signal::new(60);
        let target=snapshot(BackendId::CompX,"compx",75).target;
        let stage=crate::device::DpiStage {index:1,value:1600};
        assert!(submit(&shared,&signal,Cmd::BasicDpiEdit {target:target.clone(),stage,context:crate::device::StageContext::Profile(0),expected_y:1600,x:800,y:1600}));
        assert!(submit(&shared,&signal,Cmd::BasicPollingRate {target,hz:500}));
        let mut state=lock_shared(&shared);
        assert_eq!(state.source_pending[&BackendId::CompX].len(),2);
        assert_eq!(state.source_write_gen[&BackendId::CompX],2);
        assert!(!state.publish_additional(BackendId::CompX,vec![snapshot(BackendId::CompX,"compx",75)],1,1));
        assert!(state.publish_additional(BackendId::Rapoo,vec![snapshot(BackendId::Rapoo,"rapoo",70)],0,1));
    }
    #[test]
    fn dpi_draft_remembers_device_profile_and_both_original_axes() {
        let mut reading=snapshot(BackendId::CompX,"compx",75);
        reading.dpi.profile=Some(0);
        reading.dpi.stages=vec![crate::device::DpiStage {index:1,value:800}];
        reading.dpi.stage_y.insert(1,1600);
        let original=crate::ui::widget::BasicDpiDraft::from_snapshot(&reading,1).unwrap();
        reading.dpi.profile=Some(1);
        assert_ne!(Some(original.clone()),crate::ui::widget::BasicDpiDraft::from_snapshot(&reading,1));
        reading.dpi.profile=Some(0);reading.dpi.stage_y.insert(1,800);
        assert_ne!(Some(original.clone()),crate::ui::widget::BasicDpiDraft::from_snapshot(&reading,1));
        reading.dpi.stage_y.insert(1,1600);reading.target.key="replacement".into();
        assert_ne!(Some(original),crate::ui::widget::BasicDpiDraft::from_snapshot(&reading,1));
    }
    #[test]
    fn tray_custom_presets_keep_order_disable_invalid_values_and_never_fake_readback() {
        let mut shared = Shared::new(Settings::default());
        let mut reading = snapshot(BackendId::Logitech,"preset-mouse",75);
        reading.dpi = Dpi { current:Some(800), current_y:Some(800),values:vec![400,800,1600],
            writable:true,write_effect:Some(crate::device::DpiWriteEffect::Current),..Default::default() };
        shared.cfg.dpi_presets.insert("preset-mouse".into(),crate::device::DpiPresets {
            enabled:true,values:vec![800,1200,1600], ..Default::default() });
        shared.publish_additional(BackendId::Logitech,vec![reading.clone()],0,1);
        let popup = popup_dpi_states(&shared);
        let p = &popup["preset-mouse"];
        assert!(p.custom && p.value_control && p.writable);
        assert_eq!(p.stages.iter().map(|s|s.value).collect::<Vec<_>>(),vec![800,1200,1600]);
        assert_eq!(p.active,Some(0)); assert_eq!(p.disabled,vec![1]);
        reading.dpi.current = Some(1600); reading.dpi.current_y = Some(800);
        shared.publish_additional(BackendId::Logitech,vec![reading],0,2);
        assert_eq!(popup_dpi_states(&shared)["preset-mouse"].active,None);
        shared.publish_additional(BackendId::Logitech,crate::backends::Poll::default(),0,3);
        assert!(!popup_dpi_states(&shared)["preset-mouse"].writable);
    }
    #[test]
    fn stored_preset_command_binds_original_stage_and_rejects_deleted_or_disabled_presets() {
        let mut reading=snapshot(BackendId::CompX,"stored",75);
        let stage=crate::device::DpiStage {index:2,value:800};
        reading.dpi=Dpi {current:Some(800),current_y:Some(800),values:vec![800,1600],writable:true,
            stage_editable:true,write_effect:Some(crate::device::DpiWriteEffect::Stored),stages:vec![stage],active_stage:Some(2),
            profile:Some(1),stage_y:[(2,800)].into(),..Default::default()};
        let mut cfg=Settings::default();
        cfg.dpi_presets.insert("stored".into(),crate::device::DpiPresets {enabled:true,values:vec![1600], ..Default::default()});
        assert!(matches!(dpi_preset_command(&cfg,&reading,1600),Some(Cmd::BasicDpiPreset {
            stage:s,context:crate::device::StageContext::Profile(1),expected_y:800,value:1600,.. }) if s == stage));
        assert!(dpi_preset_command(&cfg,&reading,800).is_none());
        cfg.dpi_presets.get_mut("stored").unwrap().enabled=false;
        assert!(dpi_preset_command(&cfg,&reading,1600).is_none());
        cfg.dpi_presets.get_mut("stored").unwrap().enabled=true;
        reading.dpi.disable_writes();
        assert!(dpi_preset_command(&cfg,&reading,1600).is_none());
    }
    #[test]
    fn razer_config_context_reaches_main_window_tray_and_its_own_worker() {
        let mut reading=snapshot(BackendId::Razer,"razer",75);
        let stage=crate::device::DpiStage {index:1,value:800};
        reading.dpi.configuration_token=Some(0x1234);reading.dpi.stages=vec![stage];reading.dpi.stage_y.insert(1,1600);
        reading.dpi.stage_writable=true;reading.dpi.stage_editable=true;
        let draft=crate::ui::widget::BasicDpiDraft::from_snapshot(&reading,1).unwrap();
        assert_eq!(draft.context,crate::device::StageContext::Configuration(0x1234));
        let mut state=Shared::new(Settings::default());state.publish_additional(BackendId::Razer,vec![reading.clone()],0,1);
        let popup=popup_dpi_states(&state);assert_eq!(popup["razer"].context,Some(draft.context));assert!(popup["razer"].writable);
        reading.dpi.configuration_token=Some(0x5678);
        assert_ne!(Some(draft.clone()),crate::ui::widget::BasicDpiDraft::from_snapshot(&reading,1));
        let shared=Arc::new(Mutex::new(state));let signal=Signal::new(60);
        assert!(submit(&shared,&signal,Cmd::BasicDpiStage {target:reading.target.clone(),stage,context:draft.context}));
        assert!(submit(&shared,&signal,Cmd::BasicDpiEdit {target:reading.target,stage,context:draft.context,expected_y:1600,x:1600,y:3200}));
        let state=lock_shared(&shared);assert_eq!(state.source_pending[&BackendId::Razer].len(),2);
        assert_eq!(state.source_write_gen[&BackendId::Razer],2);
    }
    #[test]
    fn razer_first_serial_identity_promotes_preferences_from_the_discovery_key() {
        let mut first=snapshot(BackendId::Razer,"temporary",75);
        first.target=Target::new(BackendId::Razer,first.target.hid().unwrap(),0);
        let discovery_key=first.target.key.clone();
        let mut shared=Shared::new(Settings::default());
        shared.cfg.device_names.insert(discovery_key.clone(),"My mouse".into());
        shared.publish_additional(BackendId::Razer,vec![first.clone()],0,1);
        first.target.key="confirmed-unit".into();first.target.verified_identity=true;
        shared.publish_additional(BackendId::Razer,vec![first],0,2);
        assert!(!shared.devices.contains_key(&discovery_key));
        assert_eq!(shared.cfg.device_names.get("confirmed-unit").map(String::as_str),Some("My mouse"));
    }
    #[test]
    fn richer_hid_reading_replaces_identity_verified_bluetooth_and_preserves_preferences() {
        let address = ["AA", "BB", "01", "02", "03", "04"].concat();
        let bluetooth_interface = hid::HidInterface {
            path: format!("bluetooth:{address}"),
            serial: address.clone(),
            product: "Example Headphones".into(),
            vendor_id: 0,
            product_id: 0,
            usage_page: 0,
            usage: 0,
            input_len: 0,
            output_len: 0,
            feature_len: 0,
        };
        let standard_interface = hid::HidInterface {
            path: format!("\\\\?\\HID#BTHENUM#7&{address}&0&0000#{{hid}}"),
            serial: String::new(),
            product: "Example Headphones".into(),
            vendor_id: 0x1234,
            product_id: 0x5678,
            usage_page: 1,
            usage: 2,
            input_len: 8,
            output_len: 0,
            feature_len: 8,
        };
        let mut standard = snapshot(BackendId::StandardHid, "standard", 70);
        standard.target = Target::new(BackendId::StandardHid, &standard_interface, 0);
        let mut bluetooth = snapshot(BackendId::Bluetooth, "bluetooth", 71);
        bluetooth.target = Target::new(BackendId::Bluetooth, &bluetooth_interface, 0);
        let standard_key = standard.target.key.clone();
        let bluetooth_key = bluetooth.target.key.clone();

        let mut shared = Shared::new(Settings::default());
        shared.cfg.device_names.insert(standard_key.clone(), "My headphones".into());
        shared.cfg.device_order = vec![standard_key.clone()];
        shared.cfg.tray_device = Some(standard_key.clone());
        let now = std::time::Instant::now();
        merge_additional_at(&mut shared, BackendId::StandardHid, vec![standard.clone()].into(), now);
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![bluetooth.clone()].into(), now + Duration::from_secs(1));

        assert_eq!(shared.devices.len(), 1);
        assert!(shared.devices.contains_key(&standard_key));
        shared
            .devices
            .get_mut(&standard_key)
            .unwrap()
            .basic
            .as_mut()
            .unwrap()
            .connected = false;
        merge_additional_at(
            &mut shared,
            BackendId::Bluetooth,
            vec![bluetooth.clone()].into(),
            now + Duration::from_secs(2),
        );
        assert!(shared.devices.contains_key(&bluetooth_key));

        let mut shared = Shared::new(Settings::default());
        shared.cfg.device_names.insert(bluetooth_key.clone(), "My headphones".into());
        shared.cfg.device_order = vec![bluetooth_key.clone()];
        shared.cfg.tray_device = Some(bluetooth_key.clone());
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![bluetooth].into(), now);
        merge_additional_at(&mut shared, BackendId::StandardHid, vec![standard].into(), now + Duration::from_secs(1));
        assert_eq!(shared.devices.len(), 1);
        assert!(shared.devices.contains_key(&standard_key));
        assert_eq!(shared.cfg.device_names.get(&standard_key).map(String::as_str), Some("My headphones"));
        assert_eq!(shared.cfg.device_order, vec![standard_key.clone()]);
        assert_eq!(shared.cfg.tray_device.as_deref(), Some(standard_key.as_str()));
    }
    #[test]
    fn razer_sibling_fallback_preserves_preferences_and_latest_receiver_identity() {
        let mut first = snapshot(BackendId::Razer, "temporary", 75);
        first.target.hid_mut().path = "hid#vid_1532&pid_00c1&mi_00&col01#7&aaaa&0&0001#{hid}".into();
        first.target = Target::new(BackendId::Razer, first.target.hid().unwrap(), 0);
        let discovery_key = first.target.key.clone();
        let mut shared = Shared::new(Settings::default());
        let now = std::time::Instant::now();
        shared.cfg.device_names.insert(discovery_key.clone(), "Custom mouse".into());
        merge_additional_at(&mut shared, BackendId::Razer, vec![first.clone()].into(), now);
        first.target.hid_mut().path = first.target.hid().unwrap().path.replace("col01", "col02").replace("0001#", "0002#");
        first.target.key = "a-first-serial".into();
        first.target.verified_identity = true;
        merge_additional_at(&mut shared, BackendId::Razer, vec![first.clone()].into(), now + Duration::from_secs(1));
        assert_eq!(shared.devices.len(), 1);
        assert_eq!(shared.cfg.device_names["a-first-serial"], "Custom mouse");
        first.target.key = "z-replacement-serial".into();
        merge_additional_at(&mut shared, BackendId::Razer, vec![first.clone()].into(), now + Duration::from_secs(2));
        assert!(!shared.devices["a-first-serial"].reading.connected);
        first.target = Target::new(BackendId::Razer, first.target.hid().unwrap(), 0);
        first.target.hid_mut().path = first.target.hid().unwrap().path.replace("col02", "col01").replace("0002#", "0001#");
        first.dpi.writable = true;
        merge_additional_at(&mut shared, BackendId::Razer, vec![first].into(), now + Duration::from_secs(3));
        assert_eq!(shared.devices.len(), 2);
        assert!(!shared.devices["a-first-serial"].reading.connected);
        assert_ne!(shared.devices["z-replacement-serial"].reading.quality, crate::device::ReadingQuality::Live);
        assert!(!shared.devices["z-replacement-serial"].basic.as_ref().unwrap().dpi.writable);
        assert!(!shared.cfg.device_names.contains_key("z-replacement-serial"));
    }
    #[test]
    fn incremental_identity_loss_revokes_writes_without_renewing_the_previous_sample() {
        for backend in [BackendId::Logitech, BackendId::Razer] {
            for publication in [Publication::Battery, Publication::Detail] {
                for same_key in [false, true] {
                    let mut known = snapshot(backend, "known", 75);
                    if backend == BackendId::Razer {
                        known.target.hid_mut().path = "hid#vid_1532&pid_00c1&mi_00&col01#7&aaaa&0&0001#{hid}".into();
                    }
                    known.target.verified_identity = true;
                    known.dpi = Dpi { current: Some(800), writable: true, stage_writable: true,
                        stage_editable: true, ..Default::default() };
                    known.polling_rate = crate::device::PollingRate { current: Some(1000),
                        writable: true, ..Default::default() };
                    let mut other = known.clone();
                    other.target.key = "other".into();
                    other.target.hid_mut().path = "other-interface".into();
                    let mut shared = Shared::new(Settings::default());
                    let now = std::time::Instant::now();
                    known.battery_at = Some(now);
                    merge_additional_at(&mut shared, backend, vec![known.clone(), other.clone()].into(), now);
                    let before = shared.devices[&known.target.key].clone();
                    let untouched = shared.devices[&other.target.key].clone();
                    let mut unknown = known.clone();
                    unknown.target.verified_identity = false;
                    if backend == BackendId::Razer {
                        unknown.target.hid_mut().path = "hid#vid_1532&pid_00c1&mi_00&col02#7&aaaa&0&0002#{hid}".into();
                    }
                    if !same_key { unknown.target.key = unknown.target.unverified_key(); }
                    unknown.battery.as_mut().unwrap().percent = Some(12);
                    unknown.battery_at = Some(now + Duration::from_secs(1));
                    unknown.dpi = Dpi::default();
                    unknown.polling_rate = Default::default();
                    merge_additional_update(&mut shared, backend, vec![unknown].into(),
                        now + Duration::from_secs(1), publication);
                    assert_eq!(shared.devices.len(), 2);
                    let current = &shared.devices[&known.target.key];
                    let basic = current.basic.as_ref().unwrap();
                    assert!(!basic.dpi.writable && !basic.dpi.stage_writable
                        && !basic.dpi.stage_editable && !basic.polling_rate.writable);
                    assert_eq!(basic.dpi.current, Some(800));
                    assert_eq!(basic.battery, known.battery);
                    assert_eq!(basic.battery_at, known.battery_at);
                    assert_eq!(current.reading.percent(), Some(75));
                    assert_eq!(current.reading.quality, crate::device::ReadingQuality::Cached);
                    assert!(current.reading.connected);
                    assert!(!current.basic_status.as_ref().unwrap().connection_known);
                    assert_eq!(current.battery_at, before.battery_at);
                    assert_eq!(current.full_at, before.full_at);
                    assert_eq!(shared.devices[&other.target.key].reading, untouched.reading);
                    assert_eq!(shared.devices[&other.target.key].basic.as_ref().unwrap().dpi, other.dpi);
                    assert!(shared.devices[&other.target.key].basic.as_ref().unwrap().polling_rate.writable);
                }
            }
        }
    }

    #[test]
    fn partial_dpi_read_preserves_independent_live_rate_but_failed_poll_disables_all_writes() {
        let mut shared=Shared::new(Settings::default());
        let mut first=snapshot(BackendId::CompX,"compx",75);
        first.dpi.current=Some(800);first.dpi.stage_editable=true;
        first.polling_rate=crate::device::PollingRate {current:Some(1000),values:vec![500,1000],writable:true,..Default::default()};
        shared.publish_additional(BackendId::CompX,vec![first.clone()],0,1);
        first.dpi=Dpi::default();first.polling_rate.current=Some(500);
        shared.publish_additional(BackendId::CompX,vec![first],0,2);
        let basic=shared.devices["compx"].basic.as_ref().unwrap();
        assert_eq!(basic.dpi.current,Some(800));assert!(!basic.dpi.stage_editable);
        assert_eq!(basic.polling_rate.current,Some(500));assert!(basic.polling_rate.writable);
        shared.publish_additional(BackendId::CompX,crate::backends::Poll::default(),0,3);
        let basic=shared.devices["compx"].basic.as_ref().unwrap();
        assert!(!basic.dpi.stage_editable);assert!(!basic.polling_rate.writable);
    }

    #[test]
    fn failed_poll_keeps_last_battery_and_card_but_never_write_permission() {
        let mut shared = Shared::new(Settings::default());
        let mut first = snapshot(BackendId::Logitech, "logitech", 75);
        first.dpi.writable = true;
        shared.publish_additional(BackendId::Logitech, vec![first], 0, 1);
        let poll = crate::backends::Poll { snapshots: vec![],
            present_channels: Some(["logitech".to_string()].into_iter().collect()), ..Default::default() };
        shared.publish_additional(BackendId::Logitech, poll, 0, 2);
        let device = &shared.devices["logitech"];
        assert!(device.reading.connected);
        assert_eq!(device.reading.percent(), Some(75));
        assert_eq!(device.reading.quality, crate::device::ReadingQuality::Cached);
        assert!(!device.basic.as_ref().unwrap().dpi.writable);
        assert!(!device.basic_status.as_ref().unwrap().connection_known);
        shared.publish_additional(BackendId::Logitech, crate::backends::Poll::default(), 0, 3);
        assert!(shared.devices["logitech"].reading.connected);
        shared.publish_additional(BackendId::Logitech, crate::backends::Poll {
            snapshots: vec![], present_channels: Some(Default::default()), ..Default::default() }, 0, 4);
        assert!(!shared.devices["logitech"].reading.connected);
        assert_eq!(shared.devices["logitech"].reading.battery.as_ref().unwrap().percent, Some(75));
    }

    #[test]
    fn partial_read_and_invalid_battery_do_not_erase_or_refresh_previous_valid_charge() {
        let mut shared = Shared::new(Settings::default());
        let first = snapshot(BackendId::Logitech, "logitech", 75);
        shared.publish_additional(BackendId::Logitech, vec![first.clone()], 0, 1);
        let measured = shared.devices["logitech"].basic_status.as_ref().unwrap().measured_at;
        let mut partial = first.clone(); partial.battery = None;
        shared.publish_additional(BackendId::Logitech, vec![partial], 0, 2);
        assert_eq!(shared.devices["logitech"].reading.percent(), Some(75));
        let mut invalid = first;
        invalid.battery.as_mut().unwrap().percent = Some(255);
        shared.publish_additional(BackendId::Logitech, vec![invalid], 0, 3);
        assert_eq!(shared.devices["logitech"].reading.percent(), Some(75));
        assert_eq!(shared.devices["logitech"].basic_status.as_ref().unwrap().measured_at, measured);
    }

    #[test]
    fn cached_low_battery_does_not_create_or_rearm_a_notification() {
        let mut reading = DeviceReading { connected: true, quality: crate::device::ReadingQuality::Cached,
            battery: snapshot(BackendId::Logitech, "logitech", 10).battery, ..Default::default() };
        let mut armed = true;
        assert_eq!(low_battery_reading(&reading, &mut armed), None);
        assert!(armed);
        reading.quality = crate::device::ReadingQuality::Live;
        assert_eq!(low_battery_reading(&reading, &mut armed), Some(10));
        assert!(!armed);
    }

    #[test]
    fn rapoo_reports_stay_visible_past_global_refresh_interval_and_recover_after_silence() {
        let now = std::time::Instant::now();
        let signal = Signal::new(60);
        let interval_ms = signal.work_interval_ms(BackendId::Rapoo.publish_interval_limit_ms());
        assert_eq!(interval_ms, 2000);
        assert_eq!(signal.work_interval_ms(BackendId::Logitech.publish_interval_limit_ms()), 60000);
        let mut shared = Shared::new(Settings::default());
        let first = snapshot(BackendId::Rapoo, "rapoo", 75);
        let lifetime = BackendId::Rapoo.sample_lifetime().as_secs();
        let pause_end = 90 + lifetime + 14;
        let mut measurement = now;
        for second in 0..=(pause_end + 16) {
            let tick = now + Duration::from_secs(second);
            let reporting = second <= 90 || second > pause_end;
            if reporting && second % 3 == 0 { measurement = tick; }
            if second * 1000 % interval_ms == 0 {
                let snapshots = if tick.duration_since(measurement) < BackendId::Rapoo.sample_lifetime() {
                    let mut reading = first.clone(); reading.battery_at = Some(measurement);
                    vec![reading]
                } else { Vec::new() };
                merge_additional_at(&mut shared, BackendId::Rapoo, crate::backends::Poll { snapshots,
                    present_channels: Some(["rapoo".into()].into_iter().collect()), ..Default::default() }, tick);
            }
            shared.expire_readings_at(tick);
            let device = &shared.devices["rapoo"];
            assert!(device.reading.connected);
            if second <= 90 + lifetime - 2 || second >= pause_end + 2 {
                assert_eq!(device.reading.percent(), Some(75), "battery lost at second {second}");
            } else if (90 + lifetime + 2..=pause_end).contains(&second) {
                assert_eq!(device.reading.percent(), None);
                assert_eq!(device.reading.battery.as_ref().unwrap().percent, Some(75));
            }
        }
        signal.wake_probe.store(true, Ordering::Relaxed);
        assert_eq!(signal.work_interval_ms(BackendId::Rapoo.publish_interval_limit_ms()), 2000);
        assert_eq!(signal.work_interval_ms(None), WAKE_PROBE_INTERVAL_MS);
    }

    #[test]
    fn ndiy_n1_receiver_samples_refresh_independently_and_expire() {
        let backend = BackendId::NdiyN1;
        let now = std::time::Instant::now();
        let signal = Signal::new(60);
        assert_eq!(hid_backend_interval_ms(backend, true, &|limit| signal.work_interval_ms(limit)), 10_000);
        assert_eq!(hid_backend_interval_ms(backend, false, &|limit| signal.work_interval_ms(limit)), 60_000);
        let mut shared = Shared::new(Settings::default());
        let mut sample = snapshot(backend, "ndiy-n1", 63);
        sample.target.name = "NDIY-狂牙 N1".into();
        sample.target.family = DeviceFamily::Mouse;
        sample.target.verified_identity = true;
        sample.battery = Some(Battery { percent: Some(63), estimated_percent: None,
            charging: None, voltage_mv: None, approximate: false, level: None });
        sample.battery_at = Some(now);
        merge_additional_at(&mut shared, backend, vec![sample.clone()].into(), now);
        assert_eq!(shared.readings[0].battery_text(true), "63%");
        assert_eq!(shared.readings[0].family, DeviceFamily::Mouse);
        assert_eq!(shared.devices["ndiy-n1"].basic_status.as_ref().unwrap().measured_at, Some(now));

        let later = now + Duration::from_secs(30);
        sample.battery_at = Some(later);
        sample.battery.as_mut().unwrap().percent = Some(48);
        merge_additional_at(&mut shared, backend, vec![sample].into(), later);
        assert_eq!(shared.readings[0].battery_text(true), "48%");
        shared.expire_readings_at(later + backend.sample_lifetime());
        assert_eq!(shared.readings[0].battery_text(true), "—");
    }

    #[test]
    fn gamepad_estimates_refresh_independently_expire_and_recover_in_device_readings() {
        let backend = BackendId::DualSense;
        let now = std::time::Instant::now();
        let signal = Signal::new(60);
        assert_eq!(signal.work_interval_ms(backend.publish_interval_limit_ms()), 2000);
        let mut shared = Shared::new(Settings::default());
        let mut sample = snapshot(backend, "controller", 55);
        sample.target.family = DeviceFamily::Gamepad;
        sample.battery_at = Some(now);
        sample.battery = Some(Battery { percent: None, estimated_percent: Some(55), charging: Some(false),
            voltage_mv: None, approximate: true, level: Some(BatteryLevel::Good) });
        merge_additional_at(&mut shared, backend, vec![sample.clone()].into(), now);
        assert_eq!(shared.readings[0].battery_text(true), "≈55%");
        assert_eq!(shared.readings[0].family, DeviceFamily::Gamepad);
        let mut armed = true;
        assert_eq!(low_battery_reading(&shared.readings[0], &mut armed), None);
        let poll = crate::backends::Poll { snapshots: Vec::new(),
            present_channels: Some(["controller".into()].into_iter().collect()), ..Default::default() };
        merge_additional_at(&mut shared, backend, poll, now + Duration::from_secs(3));
        assert_eq!(shared.readings[0].battery_text(false), "≈55");
        shared.expire_readings_at(now + backend.sample_lifetime());
        assert_eq!(shared.readings[0].battery_text(true), "—");
        sample.battery_at = Some(now + Duration::from_secs(9));
        sample.battery.as_mut().unwrap().estimated_percent = Some(45);
        merge_additional_at(&mut shared, backend, vec![sample].into(), now + Duration::from_secs(9));
        assert_eq!(shared.readings[0].battery_text(true), "≈45%");
        assert!(shared.devices["controller"].basic.as_ref().unwrap().dpi.stages.is_empty());
        merge_additional_at(&mut shared, backend, crate::backends::Poll {
            snapshots: Vec::new(), present_channels: Some(Default::default()),
            ..Default::default()
        }, now + Duration::from_secs(10));
        assert!(!shared.readings[0].connected);
        assert_eq!(shared.readings[0].battery_text(true), "—");
    }

    #[test]
    fn identical_headset_receivers_keep_battery_charge_and_taskbar_lifecycles_independent() {
        let backend = BackendId::HyperX;
        let now = std::time::Instant::now();
        let headset = |instance: &str, percent| {
            let mut sample = snapshot(backend, instance, percent);
            let interface = sample.target.hid_mut();
            interface.path = format!(r"\\?\hid#vid_03f0&pid_0696&mi_00#synthetic-{instance}#{{test}}");
            interface.serial = "same-receiver-serial".into();
            interface.product = "HyperX Cloud II Wireless".into();
            interface.vendor_id = 0x03f0; interface.product_id = 0x0696;
            interface.usage_page = 0xff90; interface.usage = 0x0303;
            interface.input_len = 20; interface.output_len = 52;
            sample.target = Target::new(backend, interface, 0);
            sample.target.family = DeviceFamily::Headset;
            sample.battery_at = Some(now);
            sample
        };
        let mut first = headset("first", 20);
        let mut second = headset("second", 80);
        let mut other = snapshot(BackendId::Logitech, "other-brand", 55);
        other.battery_at = Some(now);
        let first_key = first.target.key.clone();
        let second_key = second.target.key.clone();
        assert_ne!(first_key, second_key);
        let mut shared = Shared::new(Settings::default());
        shared.cfg.device_order = vec![first_key.clone(), second_key.clone(), "other-brand".into()];
        let poll = |samples: Vec<Snapshot>, both_present| crate::backends::Poll {
            snapshots: samples,
            present_channels: Some(if both_present {
                [first.target.channel_key(), second.target.channel_key()].into_iter().collect()
            } else { [second.target.channel_key()].into_iter().collect() }),
            ..Default::default()
        };
        let strip = |shared: &Shared| taskbar_strip_content(&shared.readings, &shared.cfg).unwrap()
            .items.into_iter().map(|item| (item.level.map(|level| level.value), item.charging)).collect::<Vec<_>>();
        merge_additional_at(&mut shared, backend, poll(vec![first.clone(), second.clone()], true), now);
        merge_additional_at(&mut shared, BackendId::Logitech, vec![other.clone()].into(), now);
        assert_eq!(strip(&shared), vec![(Some(20), false), (Some(80), false), (Some(55), false)]);

        let next = now + Duration::from_secs(10);
        second.battery_at = Some(next);
        second.battery.as_mut().unwrap().percent = Some(79);
        second.battery.as_mut().unwrap().charging = Some(true);
        merge_additional_at(&mut shared, backend, poll(vec![second.clone()], true), next);
        assert_eq!(shared.devices[&first_key].basic_status.as_ref().unwrap().measured_at, Some(now));
        assert_eq!(shared.devices[&first_key].reading.quality, crate::device::ReadingQuality::Cached);
        assert_eq!(strip(&shared), vec![(Some(20), false), (Some(79), true), (Some(55), false)]);

        let expired = now + backend.sample_lifetime();
        second.battery_at = Some(expired);
        other.battery_at = Some(expired);
        merge_additional_at(&mut shared, backend, poll(vec![second.clone()], true), expired);
        merge_additional_at(&mut shared, BackendId::Logitech, vec![other].into(), expired);
        shared.expire_readings_at(expired);
        assert!(shared.devices[&first_key].reading.connected);
        assert_eq!(shared.devices[&first_key].reading.battery_text(true), "—");
        assert_eq!(strip(&shared), vec![(None, false), (Some(79), true), (Some(55), false)]);

        second.battery_at = Some(expired + Duration::from_secs(1));
        merge_additional_at(&mut shared, backend, poll(vec![second.clone()], false), expired + Duration::from_secs(1));
        assert!(!shared.devices[&first_key].reading.connected);
        assert!(shared.devices[&second_key].reading.connected);
        assert!(shared.devices["other-brand"].reading.connected);
        assert_eq!(strip(&shared), vec![(Some(79), true), (Some(55), false)]);

        let restored = expired + Duration::from_secs(2);
        first.battery_at = Some(restored);
        first.battery.as_mut().unwrap().percent = Some(21);
        second.battery_at = Some(restored);
        merge_additional_at(&mut shared, backend, poll(vec![first.clone(), second.clone()], true), restored);
        assert_eq!(shared.devices.len(), 3);
        assert_eq!(shared.devices[&first_key].reading.quality, crate::device::ReadingQuality::Live);
        assert_eq!(strip(&shared), vec![(Some(21), false), (Some(79), true), (Some(55), false)]);
    }

    #[test]
    fn langtu_silent_receiver_keeps_sample_age_and_wake_restores_estimated_taskbar_level() {
        let backend = BackendId::LangtuT98;
        let now = std::time::Instant::now();
        assert_eq!(Signal::new(60).work_interval_ms(backend.publish_interval_limit_ms()), 15000);
        let mut shared = Shared::new(Settings::default());
        let mut sample = snapshot(backend, "langtu", 78);
        sample.target.family = DeviceFamily::Keyboard;
        sample.battery_at = Some(now);
        sample.battery = Some(Battery { percent: None, estimated_percent: Some(78),
            charging: None, voltage_mv: None, approximate: true, level: None });
        merge_additional_at(&mut shared, backend, vec![sample.clone()].into(), now);
        assert_eq!(shared.readings[0].battery_text(true), "≈78%");
        for seconds in [15, 60, 119, 120, 240] {
            let time = now + Duration::from_secs(seconds);
            merge_additional_at(&mut shared, backend, crate::backends::Poll {
                snapshots: Vec::new(), present_channels: Some(["langtu".into()].into_iter().collect()),
                ..Default::default()
            }, time);
            shared.expire_readings_at(time);
            assert!(shared.readings[0].connected);
            assert_eq!(shared.devices["langtu"].basic_status.as_ref().unwrap().measured_at, Some(now));
            assert_eq!(shared.readings[0].battery_text(true), if seconds < 120 { "≈78%" } else { "—" });
            let strip = taskbar_strip_content(&shared.readings, &shared.cfg).unwrap();
            assert_eq!(strip.items.len(), 1);
            assert_eq!(strip.items[0].level.is_some(), seconds < 120);
            assert!(strip.empty_label.is_none());
        }
        let woke = now + Duration::from_secs(241);
        sample.battery_at = Some(woke);
        sample.battery.as_mut().unwrap().estimated_percent = Some(77);
        merge_additional_at(&mut shared, backend, vec![sample].into(), woke);
        assert_eq!(shared.readings[0].battery_text(true), "≈77%");
        let item = &taskbar_strip_content(&shared.readings, &shared.cfg).unwrap().items[0];
        assert_eq!(item.level.unwrap().label(true), "≈77%");
        assert!(!item.charging);
        assert_eq!(item.kind, crate::tray_prefs::TrayKind::Keyboard);
    }

    #[test]
    fn mouse_adapter_samples_expire_independently_and_recover_after_disconnect() {
        for backend in [BackendId::Pulsar, BackendId::Inphic, BackendId::InphicIn9, BackendId::Delux, BackendId::HecateWireless, BackendId::HecateG5m] {
        let interval = if backend == BackendId::HecateG5m { 60_000 } else { 10_000 };
        assert_eq!(Signal::new(60).work_interval_ms(backend.publish_interval_limit_ms()), interval);
        let now = std::time::Instant::now();
        let mut shared = Shared::new(Settings::default());
        let mut first = snapshot(backend, "pulsar-first", 20);
        let mut second = snapshot(backend, "pulsar-second", 80);
        let mut other = snapshot(BackendId::Logitech, "other-mouse", 55);
        for sample in [&mut first, &mut second, &mut other] { sample.battery_at = Some(now); }
        merge_additional_at(&mut shared, backend, vec![first.clone(), second.clone()].into(), now);
        merge_additional_at(&mut shared, BackendId::Logitech, vec![other].into(), now);
        let poll = |snapshots, present| crate::backends::Poll {
            snapshots, present_channels: Some(if present {
                ["pulsar-first".into(), "pulsar-second".into()].into_iter().collect()
            } else { ["pulsar-second".into()].into_iter().collect() }), ..Default::default()
        };
        let next = now + Duration::from_secs(10);
        second.battery_at = Some(next);
        let charge_known = backend != BackendId::HecateWireless;
        second.battery.as_mut().unwrap().charging = charge_known.then_some(true);
        merge_additional_at(&mut shared, backend, poll(vec![second.clone()], true), next);
        assert_eq!(shared.devices["pulsar-first"].basic_status.as_ref().unwrap().measured_at, Some(now));
        assert_eq!(shared.devices["pulsar-first"].reading.battery_text(true), "20%");
        assert_eq!(shared.devices["other-mouse"].reading.battery_text(true), "55%");
        let expired = now + backend.sample_lifetime();
        second.battery_at = Some(expired);
        merge_additional_at(&mut shared, backend, poll(vec![second.clone()], true), expired);
        shared.expire_readings_at(expired);
        assert!(shared.devices["pulsar-first"].reading.connected);
        assert_eq!(shared.devices["pulsar-first"].reading.battery_text(true), "—");
        assert_eq!(shared.devices["pulsar-second"].reading.battery_text(true), "80%");
        assert!(taskbar_strip_content(&shared.readings, &shared.cfg).unwrap().items.iter()
            .any(|item| item.charging == charge_known && item.level.is_some_and(|level| level.label(true) == "80%")));
        first.connected = false;
        first.battery = None;
        first.battery_at = None;
        first.battery_unavailable = true;
        merge_additional_at(&mut shared, backend, poll(vec![first], true), expired);
        assert!(!shared.devices["pulsar-first"].reading.connected);
        assert!(shared.devices["pulsar-second"].reading.connected);
        let woke = expired + Duration::from_secs(1);
        let mut first = snapshot(backend, "pulsar-first", 19);
        first.battery_at = Some(woke);
        merge_additional_at(&mut shared, backend, poll(vec![first], true), woke);
        assert!(shared.devices["pulsar-first"].reading.connected);
        assert_eq!(shared.devices["pulsar-first"].reading.battery_text(true), "19%");
        merge_additional_at(&mut shared, backend, poll(vec![second], false), woke);
        assert!(!shared.devices["pulsar-first"].reading.connected);
        assert!(shared.devices["pulsar-second"].reading.connected);
        }
    }

    #[test]
    fn batch_query_adapters_preserve_timestamps_and_expire_independently() {
        for backend in [BackendId::AulaL9, BackendId::MchoseA5, BackendId::RazerKraken,
            BackendId::MchoseG3, BackendId::MchoseReadonly,
            BackendId::Nuphy, BackendId::Rainy75V2, BackendId::EndgameWe,
            BackendId::Evo80, BackendId::SemicoKeyboard] {
            assert_eq!(Signal::new(60).work_interval_ms(backend.publish_interval_limit_ms()),60000);
            let now=std::time::Instant::now();let mut shared=Shared::new(Settings::default());
            let mut first=snapshot(backend,"batch-first",63);let mut second=snapshot(backend,"batch-second",80);
            for s in [&mut first,&mut second] {s.battery_at=Some(now);s.battery.as_mut().unwrap().charging=Some(true);
                s.target.family=match backend {
                    BackendId::RazerKraken => DeviceFamily::Headset,
                    BackendId::Nuphy | BackendId::Rainy75V2 | BackendId::Evo80
                        | BackendId::SemicoKeyboard => DeviceFamily::Keyboard,
                    _ => DeviceFamily::Mouse,
                };}
            let present=|snapshots|crate::backends::Poll {snapshots,
                present_channels:Some(["batch-first".into(),"batch-second".into()].into_iter().collect()),..Default::default()};
            // Kraken is first published on its later charge round, retaining the POWER timestamp.
            let published=if backend==BackendId::RazerKraken {now+Duration::from_secs(60)} else {now};
            merge_additional_at(&mut shared,backend,present(vec![first.clone(),second.clone()]),published);
            let cached=published+Duration::from_secs(10);
            merge_additional_at(&mut shared,backend,present(vec![first.clone()]),cached);
            assert_eq!(shared.devices["batch-first"].basic_status.as_ref().unwrap().measured_at,Some(now));
            let expired=now+backend.sample_lifetime();second.battery_at=Some(expired);
            merge_additional_at(&mut shared,backend,present(vec![second]),expired);shared.expire_readings_at(expired);
            assert_eq!(shared.devices["batch-first"].reading.battery_text(true),"—");
            assert!(!shared.devices["batch-first"].reading.is_charging());
            assert_eq!(shared.devices["batch-second"].reading.battery_text(true),"80%");
            first.battery_at=Some(expired+Duration::from_secs(1));first.battery.as_mut().unwrap().charging=None;
            first.battery.as_mut().unwrap().percent=Some(0);
            merge_additional_at(&mut shared,backend,present(vec![first]),expired+Duration::from_secs(1));
            assert_eq!(shared.devices["batch-first"].reading.battery_text(true),"0%");assert!(!shared.devices["batch-first"].reading.is_charging());
        }
    }

    #[test]
    fn aula_g9_placeholder_battery_swap_and_silence_remain_isolated() {
        let backend = BackendId::AulaG9;
        assert_eq!(Signal::new(60).work_interval_ms(backend.publish_interval_limit_ms()), 2000);
        let now = std::time::Instant::now();
        let mut shared = Shared::new(Settings::default());
        let mut first = snapshot(backend, "g9-first", 76);
        let mut second = snapshot(backend, "g9-second", 35);
        for sample in [&mut first, &mut second] {
            sample.target.family = DeviceFamily::Headset;
            sample.battery_at = Some(now);
            sample.battery.as_mut().unwrap().charging = Some(true);
        }
        let present = |snapshots| crate::backends::Poll { snapshots,
            present_channels: Some(["g9-first".into(), "g9-second".into()].into_iter().collect()), ..Default::default() };
        merge_additional_at(&mut shared, backend, present(vec![first.clone(), second.clone()]), now);
        let unknown = now + Duration::from_secs(2);
        first.battery_at = Some(unknown);
        first.battery.as_mut().unwrap().percent = None;
        first.battery.as_mut().unwrap().charging = None;
        first.battery_unavailable = true;
        merge_additional_at(&mut shared, backend, present(vec![first.clone()]), unknown);
        assert!(shared.devices["g9-first"].reading.connected);
        assert_eq!(shared.devices["g9-first"].reading.battery_text(true), "—");
        assert!(!shared.devices["g9-first"].reading.is_charging());
        assert_eq!(shared.devices["g9-second"].reading.battery_text(true), "35%");
        let swapped = now + Duration::from_secs(4);
        first.battery_at = Some(swapped);
        first.battery_unavailable = false;
        first.battery.as_mut().unwrap().percent = Some(10);
        merge_additional_at(&mut shared, backend, present(vec![first.clone()]), swapped);
        assert_eq!(shared.devices["g9-first"].reading.battery_text(true), "10%");
        let full = now + Duration::from_secs(6);
        first.battery_at = Some(full);
        first.battery.as_mut().unwrap().percent = Some(100);
        merge_additional_at(&mut shared, backend, present(vec![first]), full);
        assert_eq!(shared.devices["g9-first"].reading.battery_text(true), "100%");
        let expired = now + backend.sample_lifetime();
        merge_additional_at(&mut shared, backend, present(Vec::new()), expired);
        shared.expire_readings_at(expired);
        assert_eq!(shared.devices["g9-second"].reading.battery_text(true), "—");
        assert!(!shared.devices["g9-second"].reading.is_charging());
        assert_eq!(shared.devices["g9-first"].reading.battery_text(true), "100%");
        second.battery_at = Some(expired);
        second.battery.as_mut().unwrap().percent = Some(0);
        merge_additional_at(&mut shared, backend, present(vec![second.clone()]), expired);
        assert_eq!(shared.devices["g9-second"].reading.battery_text(true), "0%");
        assert!(shared.devices["g9-second"].reading.is_charging());
        let unplugged = crate::backends::Poll { snapshots: Vec::new(),
            present_channels: Some(["g9-second".into()].into_iter().collect()), ..Default::default() };
        merge_additional_at(&mut shared, backend, unplugged, expired + Duration::from_secs(1));
        assert!(!shared.devices["g9-first"].reading.connected);
        assert!(shared.devices["g9-second"].reading.connected);
        assert_eq!(shared.devices["g9-second"].reading.family, DeviceFamily::Headset);
    }

    #[test]
    fn hecate_g5m_cached_samples_and_unknown_flags_do_not_extend_charging() {
        let backend = BackendId::HecateG5m;
        let now = std::time::Instant::now();
        let mut shared = Shared::new(Settings::default());
        let mut sample = snapshot(backend, "hecate-g5m", 22);
        sample.battery_at = Some(now);
        sample.battery.as_mut().unwrap().charging = Some(true);
        let present = |snapshots| crate::backends::Poll { snapshots,
            present_channels: Some(["hecate-g5m".into()].into_iter().collect()), ..Default::default() };
        merge_additional_at(&mut shared, backend, present(vec![sample.clone()]), now);
        for seconds in [2, 10, 59] {
            let later = now + Duration::from_secs(seconds);
            merge_additional_at(&mut shared, backend, present(vec![sample.clone()]), later);
            assert_eq!(shared.devices["hecate-g5m"].basic_status.as_ref().unwrap().measured_at, Some(now));
            assert!(shared.readings[0].is_charging());
        }
        for seconds in [60, 119, 120] {
            let later = now + Duration::from_secs(seconds);
            merge_additional_at(&mut shared, backend, present(Vec::new()), later);
            shared.expire_readings_at(later);
            assert_eq!(shared.devices["hecate-g5m"].basic_status.as_ref().unwrap().measured_at, Some(now));
            assert_eq!(shared.readings[0].battery_text(true), if seconds < 120 { "22%" } else { "—" });
        }
        assert!(!shared.readings[0].is_charging());
        let woke = now + Duration::from_secs(180);
        sample.battery_at = Some(woke);
        sample.battery.as_mut().unwrap().percent = Some(31);
        sample.battery.as_mut().unwrap().charging = None;
        merge_additional_at(&mut shared, backend, present(vec![sample.clone()]), woke);
        assert_eq!(shared.readings[0].battery_text(true), "31%");
        assert_eq!(shared.readings[0].quality, crate::device::ReadingQuality::Live);
        assert!(!shared.readings[0].is_charging());
        assert_eq!(shared.devices["hecate-g5m"].basic.as_ref().unwrap().battery.as_ref().unwrap().charging, None);
        let full = woke + Duration::from_secs(60);
        sample.battery_at = Some(full);
        sample.battery.as_mut().unwrap().percent = Some(100);
        sample.battery.as_mut().unwrap().charging = Some(false);
        merge_additional_at(&mut shared, backend, present(vec![sample]), full);
        assert_eq!(shared.readings[0].battery_text(true), "100%");
        assert!(!shared.readings[0].is_charging());
    }

    #[test]
    fn headset_query_timeouts_expire_and_explicit_offline_clears_before_wake() {
        for backend in [BackendId::Inzone, BackendId::HyperX] {
        let now = std::time::Instant::now();
        assert_eq!(Signal::new(60).work_interval_ms(backend.publish_interval_limit_ms()), 10000);
        let mut shared = Shared::new(Settings::default());
        let mut sample = snapshot(backend, "headset", 61);
        sample.target.family = DeviceFamily::Headset;
        sample.battery_at = Some(now);
        merge_additional_at(&mut shared, backend, vec![sample.clone()].into(), now);
        assert_eq!(shared.devices["headset"].reading.battery_text(true), "61%");
        let silent = crate::backends::Poll { snapshots: Vec::new(),
            present_channels: Some(["headset".into()].into_iter().collect()), ..Default::default() };
        merge_additional_at(&mut shared, backend, silent, now + Duration::from_secs(10));
        assert!(shared.devices["headset"].reading.connected);
        assert_eq!(shared.devices["headset"].reading.quality, crate::device::ReadingQuality::Cached);
        assert_eq!(shared.devices["headset"].basic_status.as_ref().unwrap().measured_at, Some(now));
        shared.expire_readings_at(now + backend.sample_lifetime());
        assert_eq!(shared.devices["headset"].reading.battery_text(true), "—");
        let mut offline = sample.clone();
        offline.connected = false; offline.battery = None; offline.battery_at = None;
        offline.battery_unavailable = true;
        merge_additional_at(&mut shared, backend, vec![offline].into(), now + Duration::from_secs(121));
        assert!(!shared.devices["headset"].reading.connected);
        assert!(shared.devices["headset"].reading.battery.is_none());
        sample.battery_at = Some(now + Duration::from_secs(122));
        sample.battery.as_mut().unwrap().percent = Some(59);
        merge_additional_at(&mut shared, backend, vec![sample].into(), now + Duration::from_secs(122));
        assert!(shared.devices["headset"].reading.connected);
        assert_eq!(shared.devices["headset"].reading.battery_text(true), "59%");
        assert_eq!(shared.devices["headset"].reading.quality, crate::device::ReadingQuality::Live);
        assert_eq!(shared.devices["headset"].reading.family, DeviceFamily::Headset);
        }
    }

    #[test]
    fn queried_device_silence_keeps_sample_age_then_wake_restores_tray_without_manual_refresh() {
        for (backend, family) in [(BackendId::VgnKeyboard, DeviceFamily::Keyboard),
            (BackendId::VgnBeiying, DeviceFamily::Keyboard),
            (BackendId::MchoseQhw, DeviceFamily::Keyboard), (BackendId::Keyboard20, DeviceFamily::Keyboard),
            (BackendId::MchoseGlw, DeviceFamily::Keyboard),
            (BackendId::MchoseK99, DeviceFamily::Keyboard),
            (BackendId::Moondrop, DeviceFamily::Headset),
            (BackendId::RapooLegacy, DeviceFamily::Mouse),
            (BackendId::RapooOffice, DeviceFamily::Mouse),
            (BackendId::AulaHfd, DeviceFamily::Keyboard),
            (BackendId::MchoseMc, DeviceFamily::Headset),
            (BackendId::MchoseR9, DeviceFamily::Headset),
            (BackendId::RapooMt560, DeviceFamily::Mouse),
            (BackendId::AulaV9Pro, DeviceFamily::Mouse),
            (BackendId::DareuEm901, DeviceFamily::Mouse),
            (BackendId::AulaHfdMechanical, DeviceFamily::Keyboard),
            (BackendId::AulaF99, DeviceFamily::Keyboard),
            (BackendId::AulaF108, DeviceFamily::Keyboard),
            (BackendId::AtkNano, DeviceFamily::Mouse),
            (BackendId::AtkHoltek, DeviceFamily::Mouse),
            (BackendId::Lingbao, DeviceFamily::Mouse),
            (BackendId::MchoseK87s, DeviceFamily::Keyboard),
            (BackendId::FifineHt6, DeviceFamily::Headset),
            (BackendId::EweadnX87, DeviceFamily::Keyboard),
            (BackendId::Xiberia, DeviceFamily::Headset),
            (BackendId::Edifier, DeviceFamily::Headset), (BackendId::EweadnS9Pro, DeviceFamily::Mouse),
            (BackendId::EweadnS9, DeviceFamily::Mouse),
            (BackendId::Dareu, DeviceFamily::Mouse),
            (BackendId::VgnDragonfly3, DeviceFamily::Mouse),
            (BackendId::VgnRy, DeviceFamily::Mouse),
            (BackendId::MchoseModern, DeviceFamily::Mouse),
            (BackendId::MchoseMouse, DeviceFamily::Mouse), (BackendId::GearHub, DeviceFamily::Mouse), (BackendId::G3m, DeviceFamily::Mouse), (BackendId::Aula, DeviceFamily::Mouse),
            (BackendId::EightBitDo, DeviceFamily::Gamepad),
            (BackendId::Flydigi, DeviceFamily::Gamepad),
            (BackendId::GameSir, DeviceFamily::Gamepad)] {
        let now = std::time::Instant::now();
        let interval = match backend {
            BackendId::AulaF108 => 15000,
            BackendId::AulaHfdMechanical => 30000,
            BackendId::RapooMt560 => 2000,
            _ => 10000,
        };
        assert_eq!(Signal::new(60).work_interval_ms(backend.publish_interval_limit_ms()), interval);
        let mut shared = Shared::new(Settings::default());
        let mut sample = snapshot(backend, "keyboard", 93);
        sample.target.family = family;
        sample.battery_at = Some(now);
        sample.battery.as_mut().unwrap().charging = None;
        merge_additional_at(&mut shared, backend, vec![sample.clone()].into(), now);
        for second in [10, 60, 119, 120, 130] {
            let time = now + Duration::from_secs(second);
            let sleeping = crate::backends::Poll { snapshots: Vec::new(),
                present_channels: Some(["keyboard".into()].into_iter().collect()), ..Default::default() };
            merge_additional_at(&mut shared, backend, sleeping, time);
            shared.expire_readings_at(time);
            let device = &shared.devices["keyboard"];
            assert!(device.reading.connected);
            assert_eq!(device.basic_status.as_ref().unwrap().measured_at, Some(now));
            assert_eq!(device.reading.battery_text(true), if second < 120 { "93%" } else { "—" });
        }
        let woke = now + Duration::from_secs(140);
        sample.battery_at = Some(woke); sample.battery.as_mut().unwrap().percent = Some(92);
        merge_additional_at(&mut shared, backend, vec![sample].into(), woke);
        assert_eq!(shared.readings[0].battery_text(true), "92%");
        assert_eq!(shared.readings[0].quality, crate::device::ReadingQuality::Live);
        assert_eq!(shared.readings[0].family, family);
        }
    }

    #[test]
    fn new_receiver_explicit_sleep_clears_tray_level_and_wake_returns_it() {
        for backend in [BackendId::VgnRy, BackendId::MchoseModern, BackendId::MchoseMc,
            BackendId::AtkHoltek, BackendId::FifineHt6, BackendId::MchoseR9] {
            let mut shared = Shared::new(Settings::default());
            let now = std::time::Instant::now();
            let mut sample = snapshot(backend, "mouse", 85);
            sample.target.family = if matches!(backend, BackendId::MchoseMc | BackendId::FifineHt6) {
                DeviceFamily::Headset
            } else { DeviceFamily::Mouse };
            sample.battery_at = Some(now);
            merge_additional_at(&mut shared, backend, vec![sample.clone()].into(), now);
            assert_eq!(shared.readings[0].battery_text(true), "85%");
            let mut sleep = sample.clone();
            sleep.connected = false;
            sleep.battery = None;
            sleep.battery_at = None;
            sleep.battery_unavailable = true;
            merge_additional_at(&mut shared, backend, vec![sleep].into(), now + Duration::from_secs(10));
            assert!(!shared.devices["mouse"].reading.connected);
            assert!(shared.devices["mouse"].reading.battery.is_none());
            let woke = now + Duration::from_secs(20);
            sample.battery_at = Some(woke);
            sample.battery.as_mut().unwrap().percent = Some(84);
            merge_additional_at(&mut shared, backend, vec![sample].into(), woke);
            assert!(shared.readings[0].connected);
            assert_eq!(shared.readings[0].battery_text(true), "84%");
        }
    }

    #[test]
    fn fresh_charging_unknown_clears_percentage_and_shows_charge_in_main_and_tray() {
        for backend in [BackendId::RapooOffice, BackendId::Headset, BackendId::GameSir, BackendId::InphicIn9, BackendId::Delux] {
            let mut shared = Shared::new(Settings::default());
            let now = std::time::Instant::now();
            let mut sample = snapshot(backend, "charging", 47);
            sample.battery_at = Some(now);
            merge_additional_at(&mut shared, backend, vec![sample.clone()].into(), now);
            assert_eq!(shared.readings[0].battery_text(true), "47%");
            let measured = now + Duration::from_secs(10);
            sample.battery.as_mut().unwrap().percent = None;
            sample.battery.as_mut().unwrap().charging = Some(true);
            sample.battery_at = Some(measured);
            merge_additional_at(&mut shared, backend, vec![sample].into(), measured);
            assert_eq!(shared.readings[0].battery_text(true), "—");
            assert!(shared.readings[0].is_charging());
            assert!(shared.devices["charging"].reading.is_charging());
            merge_additional_at(&mut shared, backend, Vec::new().into(), measured + Duration::from_secs(120));
            assert!(!shared.readings[0].is_charging());
            assert_eq!(shared.readings[0].battery_text(true), "—");
        }
    }

    #[test]
    fn charge_only_and_unknown_state_clear_numbers_for_one_receiver() {
        for backend in [BackendId::InphicIn9, BackendId::Delux] {
        for had_percentage in [false, true] {
            let now = std::time::Instant::now();
            let mut shared = Shared::new(Settings::default());
            let mut first = snapshot(backend, "in9-first", 12);
            let mut second = snapshot(backend, "in9-second", 81);
            first.battery_at = Some(now);
            second.battery_at = Some(now);
            shared.cfg.device_order = vec!["in9-first".into(), "in9-second".into(), "other-brand".into()];
            let mut other = snapshot(BackendId::Logitech, "other-brand", 55);
            other.battery_at = Some(now);
            merge_additional_at(&mut shared, BackendId::Logitech, vec![other].into(), now);
            let presence = |snapshots| crate::backends::Poll { snapshots,
                present_channels: Some(["in9-first".into(), "in9-second".into()].into_iter().collect()),
                ..Default::default() };
            if had_percentage {
                merge_additional_at(&mut shared, backend, presence(vec![first.clone(), second.clone()]), now);
                assert!(shared.devices["in9-first"].reading.is_low());
            }
            let charging_at = now + Duration::from_secs(10);
            first.battery_at = Some(charging_at);
            first.battery.as_mut().unwrap().percent = None;
            first.battery.as_mut().unwrap().charging = Some(true);
            merge_additional_at(&mut shared, backend, presence(vec![first.clone(), second]), charging_at);
            let reading = &shared.devices["in9-first"].reading;
            assert!(reading.connected && reading.is_charging() && !reading.is_low());
            assert_eq!(reading.battery_text(true), "—");
            assert_eq!(low_battery_reading(reading, &mut true), None);
            assert_eq!(shared.devices["in9-second"].reading.battery_text(true), "81%");
            assert_eq!(shared.devices["other-brand"].reading.battery_text(true), "55%");
            let strip = taskbar_strip_content(&shared.readings, &shared.cfg).unwrap();
            assert_eq!(strip.items.len(), 3);
            assert!(strip.items[0].level.is_none());
            assert!(strip.items[0].charging);
            assert_eq!(strip.items[1].level.unwrap().value, 81);
            assert!(!strip.items[1].charging);
            merge_additional_at(&mut shared, backend, presence(vec![first.clone()]),
                charging_at + Duration::from_secs(5));
            assert!(shared.devices["in9-first"].reading.is_charging());
            assert_eq!(shared.devices["in9-first"].basic_status.as_ref().unwrap().measured_at, Some(charging_at));
            let unknown_at = charging_at + Duration::from_secs(10);
            first.battery_at = Some(unknown_at);
            first.battery.as_mut().unwrap().charging = None;
            first.battery_unavailable = true;
            merge_additional_at(&mut shared, backend, presence(vec![first.clone()]), unknown_at);
            assert!(shared.devices["in9-first"].reading.battery.is_none());
            assert!(!shared.devices["in9-first"].reading.is_charging());
            assert_eq!(low_battery_reading(&shared.devices["in9-first"].reading, &mut true), None);
            assert_eq!(shared.devices["in9-second"].basic_status.as_ref().unwrap().measured_at, Some(now));
            let strip = taskbar_strip_content(&shared.readings, &shared.cfg).unwrap();
            assert_eq!(strip.items.len(), 3);
            assert!(strip.items[0].level.is_none() && !strip.items[0].charging);
            let recovered_at = unknown_at + Duration::from_secs(10);
            first.battery_at = Some(recovered_at);
            first.battery.as_mut().unwrap().percent = Some(82);
            first.battery.as_mut().unwrap().charging = Some(false);
            first.battery_unavailable = false;
            merge_additional_at(&mut shared, backend, presence(vec![first]), recovered_at);
            assert_eq!(shared.devices["in9-first"].reading.battery_text(true), "82%");
            assert!(!shared.devices["in9-first"].reading.is_charging());
            assert_eq!(shared.devices.len(), 3);
            assert!(!crate::backends::has_configuration(backend));
        }
        }
    }

    #[test]
    fn mojhon_discovery_and_battery_updates_keep_receiver_and_xinput_states_separate() {
        let backend = BackendId::Mojhon;
        let now = std::time::Instant::now();
        let mut shared = Shared::new(Settings::default());
        let make_sample = |path: &str, percent| {
            let mut sample = snapshot(backend, path, percent);
            sample.target.family = DeviceFamily::Gamepad;
            sample.target.name = "MOJHON GALE2".into();
            sample.battery_at = Some(now);
            sample
        };
        let mut first = make_sample("mojhon-first", 36);
        let mut second = make_sample("mojhon-second", 72);
        let presence = |snapshots| crate::backends::Poll {
            snapshots,
            present_channels: Some(["mojhon-first".into(), "mojhon-second".into()].into_iter().collect()),
            ..Default::default()
        };
        shared.source_discoveries.insert(backend, crate::backends::BackendScan {
            targets: vec![first.target.clone(), second.target.clone()], presence: presence(Vec::new()),
        });
        shared.rebuild_readings();
        assert_eq!(shared.readings.len(), 2);
        assert!(shared.readings.iter().all(|reading| reading.is_discovering()
            && reading.family == DeviceFamily::Gamepad && reading.battery_text(true) == "—"));
        assert!(!crate::backends::has_configuration(backend));
        assert_eq!(Signal::new(60).work_interval_ms(backend.publish_interval_limit_ms()), 10_000);
        first.battery.as_mut().unwrap().charging = Some(true);
        merge_additional_at(&mut shared, backend, presence(vec![first.clone(), second.clone()]), now);
        let mut wired = snapshot(BackendId::XInput, "unused", 100);
        wired.target = crate::backends::xinput::target(0);
        wired.battery = None;
        wired.battery_at = None;
        wired.battery_unavailable = true;
        let wired_key = wired.target.key.clone();
        merge_additional_at(&mut shared, BackendId::XInput, vec![wired].into(), now);
        assert_eq!(shared.devices[&wired_key].reading.battery_text(true), "—");
        assert_eq!(shared.devices["mojhon-first"].reading.battery_text(true), "36%");
        assert!(shared.devices["mojhon-first"].reading.is_charging());
        assert!(taskbar_strip_content(&shared.readings, &shared.cfg).unwrap().items.iter().any(|item|
            item.kind == crate::tray_prefs::TrayKind::Gamepad && item.charging
                && item.level.is_some_and(|level| level.label(true) == "36%")));
        let next = now + Duration::from_secs(10);
        second.battery_at = Some(next);
        merge_additional_at(&mut shared, backend, presence(vec![second.clone()]), next);
        assert_eq!(shared.devices["mojhon-first"].basic_status.as_ref().unwrap().measured_at, Some(now));
        first.connected = false;
        first.battery = None;
        first.battery_at = None;
        first.battery_unavailable = true;
        merge_additional_at(&mut shared, backend, presence(vec![first.clone()]), next);
        assert!(!shared.devices["mojhon-first"].reading.connected);
        assert_eq!(shared.devices["mojhon-first"].reading.battery_text(true), "—");
        assert!(!shared.devices["mojhon-first"].reading.is_charging());
        assert_eq!(shared.devices["mojhon-second"].reading.battery_text(true), "72%");
        first.connected = true;
        merge_additional_at(&mut shared, backend, presence(vec![first]), next);
        assert!(shared.devices["mojhon-first"].reading.connected);
        assert_eq!(shared.devices["mojhon-first"].reading.battery_text(true), "—");
        let expired = next + backend.sample_lifetime();
        shared.expire_readings_at(expired);
        assert_eq!(shared.devices["mojhon-second"].reading.battery_text(true), "—");
        let mut recovered = make_sample("mojhon-first", 35);
        recovered.battery_at = Some(expired);
        merge_additional_at(&mut shared, backend, presence(vec![recovered]), expired);
        assert_eq!(shared.devices["mojhon-first"].reading.battery_text(true), "35%");
        assert_eq!(shared.devices[&wired_key].reading.battery_text(true), "—");
        shared.source_discoveries.remove(&backend);
        merge_additional_at(&mut shared, backend, crate::backends::Poll {
            present_channels: Some(["mojhon-second".into()].into_iter().collect()), ..Default::default()
        }, expired);
        assert!(!shared.devices["mojhon-first"].reading.connected);
        assert!(shared.devices["mojhon-second"].reading.connected);
    }

    #[test]
    fn xinput_slots_clear_wired_and_replaced_battery_without_affecting_other_devices() {
        let mut shared = Shared::new(Settings::default());
        let backend = BackendId::XInput;
        let now = std::time::Instant::now();
        let mut first = snapshot(backend, "unused", 50);
        first.target = crate::backends::xinput::target(0);
        first.battery_at = Some(now);
        first.battery = Some(Battery { percent: None, estimated_percent: Some(50), charging: None,
            voltage_mv: None, approximate: true, level: Some(BatteryLevel::Medium) });
        let key = first.target.key.clone();
        let mut other = first.clone(); other.target = crate::backends::xinput::target(1);
        let other_key = other.target.key.clone();
        merge_additional_at(&mut shared, backend, vec![first.clone(), other.clone()].into(), now);
        assert_eq!(shared.devices[&key].reading.battery_text(true), "≈50%");
        let mut wired = first.clone(); wired.battery = None; wired.battery_at = None;
        wired.battery_unavailable = true;
        merge_additional_at(&mut shared, backend, vec![wired, other.clone()].into(), now + Duration::from_secs(1));
        assert_eq!(shared.devices[&key].reading.battery_text(true), "—");
        assert!(shared.devices[&key].reading.connected);
        assert_eq!(shared.devices[&other_key].reading.battery_text(true), "≈50%");
        first.battery_at = Some(now + Duration::from_secs(2));
        merge_additional_at(&mut shared, backend, vec![first, other.clone()].into(), now + Duration::from_secs(2));
        merge_additional_at(&mut shared, backend, vec![other.clone()].into(), now + Duration::from_secs(3));
        assert!(!shared.devices[&key].reading.connected);
        let mut replacement = snapshot(backend, "unused", 99);
        replacement.target = crate::backends::xinput::target(0);
        replacement.battery = None; replacement.battery_at = None;
        merge_additional_at(&mut shared, backend, vec![replacement, other].into(), now + Duration::from_secs(4));
        assert!(shared.devices[&key].reading.connected);
        assert_eq!(shared.devices[&key].reading.battery_text(true), "—");
        assert_eq!(shared.devices[&other_key].reading.battery_text(true), "≈50%");
    }

    #[test]
    fn standard_topology_resolution_recovers_without_reusing_old_identity() {
        assert_standard_topology_transition(None, Some("usb\\vid_1234&pid_5678\\receiver-a"));
    }

    #[test]
    fn standard_topology_loss_recovers_without_reusing_old_identity() {
        assert_standard_topology_transition(Some("usb\\vid_1234&pid_5678\\receiver-a"), None);
    }

    fn assert_standard_topology_transition(first_group: Option<&str>, next_group: Option<&str>) {
        let mut shared = Shared::new(Settings::default());
        let now = std::time::Instant::now();
        let interface = hid::HidInterface {
            path: "receiver-a-col01".into(), serial: "shared-serial".into(), product: "HID mouse".into(),
            vendor_id: 0x1234, product_id: 0x5678, usage_page: 1, usage: 2,
            input_len: 8, output_len: 0, feature_len: 8,
        };
        let other_interface = hid::HidInterface { path: "receiver-b-col01".into(), ..interface.clone() };
        let first = crate::backends::standard::snapshot_for_test(&interface, first_group, 90, now);
        let other = crate::backends::standard::snapshot_for_test(&other_interface,
            Some("usb\\vid_1234&pid_5678\\receiver-b"), 70, now);
        let old_key = first.target.key.clone();
        let other_key = other.target.key.clone();
        merge_additional_at(&mut shared, BackendId::StandardHid, vec![first, other.clone()].into(), now);
        shared.cfg.device_names.insert(old_key.clone(), "Old discovery preference".into());
        shared.history_tracker.take_pending();

        let measured = now + Duration::from_secs(1);
        let next = crate::backends::standard::snapshot_for_test(&interface, next_group, 25, measured);
        let new_key = next.target.key.clone();
        assert_ne!(new_key, old_key);
        assert_ne!(new_key, other_key);
        merge_additional_at(&mut shared, BackendId::StandardHid, vec![next, other.clone()].into(), measured);
        let current = shared.devices.get(&new_key).expect("successful Standard HID sample must be published");
        assert_eq!(current.reading.percent(), Some(25));
        assert_eq!(current.battery_at, Some(measured));
        assert_eq!(current.reading.quality, crate::device::ReadingQuality::Live);
        let basic = current.basic.as_ref().unwrap();
        assert!(!basic.target.verified_identity);
        assert!(!basic.dpi.writable && !basic.dpi.stage_writable && !basic.polling_rate.writable);
        assert!(!shared.devices[&old_key].reading.connected);
        assert_eq!(shared.devices[&other_key].reading.percent(), Some(70));
        assert!(!shared.cfg.device_names.contains_key(&new_key));
        assert_eq!(shared.cfg.device_names[&old_key], "Old discovery preference");
        assert!(shared.key_aliases.is_empty());
        let (samples, aliases) = shared.history_tracker.take_pending();
        assert!(aliases.is_empty());
        assert!(samples.iter().all(|(key, _)| key != &old_key));

        let measured = measured + Duration::from_secs(1);
        let next = crate::backends::standard::snapshot_for_test(&interface, next_group, 24, measured);
        merge_additional_at(&mut shared, BackendId::StandardHid, vec![next, other].into(), measured);
        assert_eq!(shared.devices[&new_key].reading.percent(), Some(24));
        assert_eq!(shared.devices[&new_key].battery_at, Some(measured));
        assert!(!shared.devices[&old_key].reading.connected);
        assert_eq!(shared.devices.len(), 3);
    }

    #[test]
    fn same_channel_refresh_never_promotes_a_retired_discovery_record() {
        let mut shared = Shared::new(Settings::default());
        let now = std::time::Instant::now();
        let mut sample = snapshot(BackendId::Logitech, "receiver", 90);
        sample.battery_at = Some(now);
        sample.target.key = "retired-discovery".into();
        merge_additional_at(&mut shared, BackendId::Logitech, vec![sample.clone()].into(), now);
        shared.cfg.device_names.insert(sample.target.key.clone(), "Retired device".into());
        sample.target.key = "current-discovery".into();
        merge_additional_at(&mut shared, BackendId::Logitech, vec![sample.clone()].into(), now + Duration::from_secs(1));
        sample.target.key = "confirmed-current".into();
        sample.target.verified_identity = true;
        merge_additional_at(&mut shared, BackendId::Logitech, vec![sample.clone()].into(), now + Duration::from_secs(2));
        shared.history_tracker.take_pending();
        sample.battery.as_mut().unwrap().percent = Some(25);
        sample.battery_at = Some(now + Duration::from_secs(3));
        merge_additional_at(&mut shared, BackendId::Logitech, vec![sample].into(), now + Duration::from_secs(3));
        assert_eq!(shared.devices["confirmed-current"].reading.percent(), Some(25));
        assert!(!shared.devices["retired-discovery"].reading.connected);
        assert_eq!(shared.cfg.device_names["retired-discovery"], "Retired device");
        assert!(!shared.cfg.device_names.contains_key("confirmed-current"));
        assert!(!shared.key_aliases.contains_key("retired-discovery"));
        assert!(shared.history_tracker.take_pending().1.is_empty());
        assert_eq!(shared.devices.len(), 2);
    }

    #[test]
    fn additional_identity_promotion_preserves_name_type_tray_and_order() {
        let mut shared = Shared::new(Settings::default());
        let mut first = snapshot(BackendId::Logitech, "interface", 75);
        first.target.key = Target::new(BackendId::Logitech, first.target.hid().unwrap(), first.target.address).key;
        let old = first.target.key.clone();
        shared.publish_additional(BackendId::Logitech, vec![first.clone()], 0, 1);
        shared.active_key = Some(old.clone());
        shared.primary_key = Some(old.clone());
        shared.cfg.tray_device = Some(old.clone());
        shared.cfg.device_names.insert(old.clone(), "Custom device".into());
        let presets = crate::device::DpiPresets {enabled:true,values:vec![800,1600], ..Default::default()};
        shared.cfg.dpi_presets.insert(old.clone(),presets.clone());
        shared.cfg.device_order = vec![old.clone()];
        let pref = crate::tray_prefs::DeviceTray { kind: crate::tray_prefs::TrayKind::Generic,
            ..Default::default() };
        shared.cfg.device_tray.insert(old.clone(), pref);
        let new = crate::device::stable_key("verified-unit");
        first.target.key = new.clone();
        first.target.verified_identity = true;
        shared.publish_additional(BackendId::Logitech, vec![first], 0, 2);
        assert!(!shared.devices.contains_key(&old));
        assert_eq!(shared.key_aliases[&old], new);
        assert_eq!(shared.active_key.as_ref(), Some(&new));
        assert_eq!(shared.primary_key.as_ref(), Some(&new));
        assert_eq!(shared.cfg.tray_device.as_ref(), Some(&new));
        assert_eq!(shared.cfg.device_names[&new], "Custom device");
        assert_eq!(shared.cfg.dpi_presets[&new],presets);
        assert!(!shared.cfg.dpi_presets.contains_key(&old));
        assert_eq!(shared.cfg.device_tray[&new], pref);
        assert_eq!(shared.cfg.device_order, vec![new]);
        assert!(shared.device_keys_dirty);
    }

    #[test]
    fn missing_identity_keeps_card_without_authorizing_writes_or_inheriting_on_replacement() {
        let mut shared = Shared::new(Settings::default());
        let mut first = snapshot(BackendId::Logitech, "interface", 75);
        let link_key = Target::new(BackendId::Logitech, first.target.hid().unwrap(), first.target.address).key;
        let old = crate::device::stable_key("first-unit");
        first.target.key = old.clone();
        first.target.verified_identity = true;
        first.dpi.writable = true;
        shared.publish_additional(BackendId::Logitech, vec![first.clone()], 0, 1);
        shared.cfg.device_names.insert(old.clone(), "Custom first device".into());
        shared.cfg.dpi_presets.insert(old.clone(),crate::device::DpiPresets {enabled:true,values:vec![800], ..Default::default()});
        first.target.key = link_key;
        first.target.verified_identity = false;
        shared.publish_additional(BackendId::Logitech, vec![first.clone()], 0, 2);
        assert_eq!(shared.devices.len(), 1);
        assert!(shared.devices[&old].reading.connected);
        assert!(!shared.devices[&old].basic.as_ref().unwrap().dpi.writable);
        let new = crate::device::stable_key("replacement-unit");
        first.target.key = new.clone();
        first.target.verified_identity = true;
        shared.publish_additional(BackendId::Logitech, vec![first], 0, 3);
        assert!(!shared.devices[&old].reading.connected);
        assert!(shared.devices[&new].reading.connected);
        assert!(!shared.cfg.device_names.contains_key(&new));
        assert!(!shared.cfg.dpi_presets.contains_key(&new));
        assert_eq!(shared.cfg.dpi_presets[&old].values,vec![800]);
        assert_eq!(shared.cfg.device_names[&old], "Custom first device");
        assert!(!shared.device_keys_dirty);
    }

    #[test]
    fn missing_identity_never_attributes_a_new_measurement_to_the_previous_device() {
        for backend in [BackendId::Logitech, BackendId::Razer] {
            let mut shared = Shared::new(Settings::default());
            let now = std::time::Instant::now();
            let mut sample = snapshot(backend, "receiver", 75);
            sample.target.key = "confirmed-first".into();
            sample.target.verified_identity = true;
            sample.battery_at = Some(now);
            merge_additional_at(&mut shared, backend, vec![sample.clone()].into(), now);
            shared.history_tracker.take_pending();
            sample.target.key = sample.target.unverified_key();
            sample.target.verified_identity = false;
            sample.battery.as_mut().unwrap().percent = Some(12);
            sample.battery_at = Some(now + Duration::from_secs(1));
            merge_additional_at(&mut shared, backend, vec![sample.clone()].into(), now + Duration::from_secs(1));
            let previous = &shared.devices["confirmed-first"];
            assert_eq!(previous.reading.percent(), Some(75));
            assert_eq!(previous.reading.quality, crate::device::ReadingQuality::Cached);
            assert_eq!(previous.battery_at, Some(now));
            assert!(shared.history_tracker.take_pending().0.is_empty());
            sample.target.key = "confirmed-replacement".into();
            sample.target.verified_identity = true;
            merge_additional_at(&mut shared, backend, vec![sample].into(), now + Duration::from_secs(2));
            assert!(!shared.devices["confirmed-first"].reading.connected);
            assert_eq!(shared.devices["confirmed-replacement"].reading.percent(), Some(12));
        }
    }

    #[test]
    fn writes_reject_only_their_own_backend_stale_readings() {
        let shared = Arc::new(Mutex::new(Shared::new(Settings::default())));
        let signal = Signal::new(60);
        let target = snapshot(BackendId::Logitech, "logitech", 75).target;
        assert!(submit(&shared, &signal, Cmd::BasicDpi { target, dpi: 800 }));
        let mut state = lock_shared(&shared);
        assert_eq!(state.write_gen, 0);
        assert!(!state.publish_additional(BackendId::Logitech, vec![snapshot(BackendId::Logitech, "logitech", 50)], 0, 1));
        assert_eq!(state.completed_requests[&BackendId::Logitech], 0);
        assert!(state.publish_additional(BackendId::StandardHid, vec![snapshot(BackendId::StandardHid, "standard", 70)], 0, 1));
        assert!(state.publish_additional(BackendId::Logitech, vec![snapshot(BackendId::Logitech, "logitech", 75)], 1, 1));
        assert_eq!(state.devices["logitech"].reading.percent(), Some(75));
    }

    #[test]
    fn rog_basic_dpi_reaches_the_rog_command_queue() {
        let shared = Arc::new(Mutex::new(Shared::new(Settings::default())));
        let signal = Signal::new(60);
        let target = snapshot(BackendId::Rog, "rog", 75).target;
        assert!(submit(&shared, &signal, Cmd::BasicDpi { target, dpi: 800 }));
        let state = lock_shared(&shared);
        assert_eq!(state.pending.len(), 1);
        assert_eq!(state.write_gen, 1);
        assert!(state.source_pending.is_empty());
    }

    #[test]
    fn rog_queue_keeps_selected_identity_when_receiver_record_changes() {
        let shared = Arc::new(Mutex::new(Shared::new(Settings::default())));
        let signal = Signal::new(60);
        let mut selected = history_owner_device("selected", DeviceFamily::Mouse, true, None);
        selected.ident.mouse_sn = "first-mouse".into();
        {
            let mut state = lock_shared(&shared);
            state.devices.insert("selected".into(), selected);
            state.active_key = Some("selected".into());
        }
        assert!(submit(&shared, &signal, Cmd::Stage(2)));
        let mut state = lock_shared(&shared);
        state.devices.get_mut("selected").unwrap().ident.mouse_sn = "replacement-mouse".into();
        let (_, target) = state.pending.front().unwrap();
        assert_eq!(target.as_ref().unwrap().identity.as_deref(), Some("serial:first-mouse"));
        assert_eq!(target.as_ref().unwrap().link.iface.path, "selected");
    }

    #[test]
    fn onboard_dpi_preserves_fifth_slot_and_uses_its_backend_queue() {
        let shared = Arc::new(Mutex::new(Shared::new(Settings::default())));
        let signal = Signal::new(60);
        let mut reading = snapshot(BackendId::Logitech, "logitech", 75);
        let stage = crate::device::DpiStage { index: 4, value: 3200 };
        reading.dpi = Dpi { current: Some(3200),
            stages: vec![crate::device::DpiStage { index: 0, value: 800 }, stage],
            active_stage: Some(4), profile: Some(1), stage_writable: true, ..Default::default() };
        let target = reading.target.clone();
        lock_shared(&shared).publish_additional(BackendId::Logitech, vec![reading], 0, 1);
        let popup = popup_dpi_states(&lock_shared(&shared));
        assert_eq!(popup["logitech"].stages[1], stage);
        assert_eq!(popup["logitech"].active, Some(4));
        assert!(!popup["logitech"].value_control);
        assert!(submit(&shared, &signal, Cmd::BasicDpiStage { target, stage, context: crate::device::StageContext::Profile(1) }));
        let state = lock_shared(&shared);
        assert!(state.pending.is_empty());
        assert_eq!(state.source_pending[&BackendId::Logitech].len(), 1);
        assert_eq!(state.source_write_gen[&BackendId::Logitech], 1);
    }

    #[test]
    fn configuration_bound_stages_use_their_backend_queue_and_disable_writes_after_partial_reads() {
        for (backend, key, last) in [(BackendId::Rapoo, "rapoo", 6), (BackendId::Dareu, "dareu", 4),
            (BackendId::MchoseMouse, "mchose", 5), (BackendId::GearHub, "gearhub", 7), (BackendId::Aula, "aula", 5)] {
        let shared=Arc::new(Mutex::new(Shared::new(Settings::default())));let signal=Signal::new(60);
        let mut reading=snapshot(backend,key,70);
        reading.dpi=Dpi {current:Some(800),current_y:Some(1600),active_stage:Some(1),profile:Some(2),
            configuration_token:Some(42),stage_writable:true,
            stages:vec![crate::device::DpiStage {index:1,value:800},crate::device::DpiStage {index:last,value:25600}],
            stage_y:[(1,1600),(last,30000)].into(),..Default::default()};
        let target=reading.target.clone();
        lock_shared(&shared).publish_additional(backend,vec![reading.clone()],0,1);
        let p=popup_dpi_states(&lock_shared(&shared));let dpi=&p[key];
        assert!(!dpi.custom && !dpi.value_control && dpi.writable);
        assert_eq!(dpi.stages[1].index,last);assert_eq!(dpi.context,Some(crate::device::StageContext::Configuration(42)));
        assert_eq!(dpi.current_y,Some(1600));assert_eq!(dpi.stage_y[&last],30000);
        assert!(submit(&shared,&signal,Cmd::BasicDpiStage {target,stage:dpi.stages[1],context:dpi.context.unwrap()}));
        assert_eq!(lock_shared(&shared).source_pending[&backend].len(),1);
        reading.dpi=Dpi {current:Some(800),current_y:Some(1600),..Default::default()};
        lock_shared(&shared).publish_additional(backend,vec![reading],1,2);
        assert!(!popup_dpi_states(&lock_shared(&shared))[key].writable);
        assert_eq!(lock_shared(&shared).readings[0].percent(),Some(70));
        }
    }

    #[test]
    fn rapoo_serial_preference_migration_requires_an_unambiguous_receiver_and_runs_once() {
        let mut a=snapshot(BackendId::Rapoo,"a",70);a.target.hid_mut().serial ="same".into();
        a.target.hid_mut().vendor_id =0x24ae;a.target.hid_mut().product_id =0x1415;
        let old=crate::device::stable_key("Rapoo nRF54L:24ae:1415:same:1");
        let mut cfg=Settings::default();cfg.device_names.insert(old.clone(),"Custom".into());
        cfg.device_tray.insert(old.clone(),Default::default());cfg.tray_device=Some(old.clone());
        let mut shared=Shared::new(cfg.clone());
        shared.publish_additional(BackendId::Rapoo,vec![a.clone()],0,1);
        assert_eq!(shared.cfg.device_names["a"],"Custom");
        assert_eq!(shared.cfg.tray_device.as_deref(),Some("a"));
        assert!(!shared.cfg.device_tray.contains_key(&old));
        shared.device_keys_dirty=false;
        shared.publish_additional(BackendId::Rapoo,vec![a.clone()],0,2);
        assert!(!shared.device_keys_dirty);
        let mut b=a.clone();b.target.key="b".into();b.target.hid_mut().path ="b".into();
        let mut shared=Shared::new(cfg.clone());
        let mut partial = crate::backends::Poll::from_snapshots(vec![a.clone(), b.clone()]);
        partial.snapshots.retain(|sample| sample.target.key == "a");
        shared.publish_additional(BackendId::Rapoo, partial, 0, 1);
        assert!(shared.cfg.device_names.contains_key(&old));
        assert!(!shared.cfg.device_names.contains_key("a"));
        assert_eq!(shared.cfg.tray_device.as_deref(), Some(old.as_str()));
        let mut shared=Shared::new(cfg);
        shared.publish_additional(BackendId::Rapoo,vec![a,b],0,1);
        assert!(shared.cfg.device_names.contains_key(&old));
        assert!(!shared.cfg.device_names.contains_key("a"));assert!(!shared.cfg.device_names.contains_key("b"));
        assert_eq!(shared.readings.len(),2);
    }

    #[test]
    fn rapoo_paired_wired_and_receiver_coalesce_and_replug_replaces_unplugged_card() {
        let mk_rapoo = |pid: u16, path: &str, serial: &str, percent: u8, connected: bool| {
            let iface = hid::HidInterface {
                vendor_id: 0x24ae, product_id: pid, usage_page: 0xff00, usage: 2,
                input_len: 19, output_len: 0, feature_len: 0, serial: serial.into(),
                product: "Rapoo VT1".into(), path: path.into(),
            };
            let mut snap = snapshot(BackendId::Rapoo, path, percent);
            snap.target = Target::new(BackendId::Rapoo, &iface, 0);
            snap.target.name = "Rapoo VT1".into();
            snap.connected = connected;
            if !connected {
                snap.battery = None;
                snap.battery_unavailable = true;
                snap.battery_at = None;
            }
            snap
        };

        let rx_a = mk_rapoo(0x1415, r"\\?\hid#vid_24ae&pid_1415&mi_01&col09#a&1111&0&0008#hid", "2507-54L", 58, true);
        let rx_a_key = rx_a.target.key.clone();
        let wired_offline_rx = mk_rapoo(0x1415, r"\\?\hid#vid_24ae&pid_1415&mi_01&col09#a&1111&0&0008#hid", "2507-54L", 0, false);
        let wired = mk_rapoo(0x4615, r"\\?\hid#vid_24ae&pid_4615&mi_01&col09#a&2222&0&0008#hid", "2507-54L", 59, true);
        let rx_b = mk_rapoo(0x1415, r"\\?\hid#vid_24ae&pid_1415&mi_01&col09#a&3333&0&0008#hid", "2507-54L", 60, true);
        let rx_b_key = rx_b.target.key.clone();

        let mut cfg = Settings::default();
        cfg.device_names.insert(rx_a_key.clone(), "My VT1".into());
        cfg.device_order = vec![rx_a_key.clone()];
        let mut shared = Shared::new(cfg);

        // 1. 仅 2.4G 接收器连接：产生 1 张卡。
        shared.publish_additional(BackendId::Rapoo, vec![rx_a], 0, 1);
        assert_eq!(shared.readings.len(), 1);
        assert_eq!(shared.readings[0].percent(), Some(58));

        // 2. 同时插上有线充电且 2.4G 暂停上报：仍然只显示 1 张卡并沿用有线电量。
        shared.publish_additional(BackendId::Rapoo, vec![wired_offline_rx, wired], 0, 2);
        assert_eq!(shared.readings.len(), 1);
        assert_eq!(shared.readings[0].key, rx_a_key);
        assert!(shared.readings[0].connected);
        assert_eq!(shared.readings[0].percent(), Some(59));

        // 3. 拔出后将 2.4G 接收器插到另一 USB 端口：旧离线卡平滑迁移，不留重复离线卡。
        shared.publish_additional(BackendId::Rapoo, crate::backends::Poll {
            present_channels: Some(Default::default()), ..Default::default()
        }, 0, 3);
        assert_eq!(shared.readings.len(), 1);
        assert!(!shared.readings[0].connected);

        shared.publish_additional(BackendId::Rapoo, vec![rx_b], 0, 4);
        assert_eq!(shared.readings.len(), 1);
        assert_eq!(shared.readings[0].key, rx_a_key);
        assert!(shared.readings[0].connected);
        assert_eq!(shared.readings[0].percent(), Some(60));
        assert_eq!(shared.cfg.device_names.get(&rx_a_key).map(String::as_str), Some("My VT1"));
        assert_eq!(shared.cfg.device_order, vec![rx_a_key.clone()]);
        assert_eq!(shared.key_aliases.get(&rx_b_key), Some(&rx_a_key));
    }

    fn rapoo_endpoint(pid: u16, path: &str, serial: &str, connected: bool) -> Snapshot {
        let interface = hid::HidInterface {
            vendor_id: 0x24ae, product_id: pid, usage_page: 0xff00, usage: 2,
            input_len: 19, output_len: 0, feature_len: 0, serial: serial.into(),
            product: "Rapoo VT1".into(), path: path.into(),
        };
        let mut sample = snapshot(BackendId::Rapoo, path, 58);
        sample.target = Target::new(BackendId::Rapoo, &interface, 0);
        sample.connected = connected;
        sample.dpi = Dpi {
            current: Some(800), current_y: Some(900), profile: Some(1),
            configuration_token: Some(u64::from(pid)), active_stage: Some(0),
            stages: vec![crate::device::DpiStage { index: 0, value: 800 }],
            stage_y: [(0, 900)].into(), stage_writable: connected, stage_editable: connected,
            max_stages: 7, ..Default::default()
        };
        sample.polling_rate = crate::device::PollingRate {
            current: Some(1000), values: vec![500, 1000], writable: connected, ..Default::default()
        };
        if !connected {
            sample.battery = None;
            sample.battery_at = None;
            sample.battery_unavailable = true;
        }
        sample
    }

    fn rapoo_poll(snapshots: Vec<Snapshot>, present: &[&Snapshot]) -> crate::backends::Poll {
        let mut poll = crate::backends::Poll::from_snapshots(present.iter().map(|sample| (*sample).clone()).collect());
        poll.snapshots = snapshots;
        poll
    }

    #[test]
    fn rapoo_incremental_both_endpoints_offline_in_either_order_keeps_one_offline_card() {
        for reverse in [false, true] {
            for publication in [Publication::Battery, Publication::Detail] {
                let mut receiver = rapoo_endpoint(0x1415, "receiver", "pair", true);
                let mut wired = rapoo_endpoint(0x4615, "wired", "pair", true);
                let now = std::time::Instant::now();
                receiver.battery_at = Some(now);
                wired.battery_at = Some(now);
                let mut shared = Shared::new(Settings::default());
                shared.source_discoveries.insert(BackendId::Rapoo, crate::backends::BackendScan {
                    targets: vec![receiver.target.clone(), wired.target.clone()],
                    presence: rapoo_poll(Vec::new(), &[&receiver, &wired]),
                });
                merge_additional_at(&mut shared, BackendId::Rapoo,
                    rapoo_poll(vec![receiver.clone(), wired.clone()], &[&receiver, &wired]), now);
                assert_eq!(shared.devices.len(), 1);
                assert_eq!(shared.readings.len(), 1);
                let key = shared.readings[0].key.clone();
                let endpoints = if reverse { [&wired, &receiver] } else { [&receiver, &wired] };
                for (index, endpoint) in endpoints.iter().enumerate() {
                    let mut offline = (*endpoint).clone();
                    offline.connected = false;
                    offline.battery = None;
                    offline.battery_at = None;
                    offline.battery_unavailable = true;
                    offline.dpi = Dpi::default();
                    offline.polling_rate = Default::default();
                    merge_additional_update(&mut shared, BackendId::Rapoo,
                        rapoo_poll(vec![offline], &[&receiver, &wired]),
                        now + Duration::from_secs(index as u64 + 1), publication);
                    assert_eq!(shared.devices.len(), 1);
                    assert_eq!(shared.readings.len(), 1);
                    assert_eq!(shared.readings[0].key, key);
                    let current = &shared.devices[&key];
                    assert_eq!(current.reading.connected, index == 0);
                    assert_eq!(current.basic.as_ref().unwrap().connected, index == 0);
                    if index == 0 {
                        assert!(current.basic.as_ref().unwrap().target.same_channel(&endpoints[1].target));
                        assert_eq!(current.reading.percent(), Some(58));
                        assert_eq!(current.full_at, now);
                    } else {
                        let basic = current.basic.as_ref().unwrap();
                        assert!(!basic.dpi.writable && !basic.dpi.stage_writable
                            && !basic.dpi.stage_editable && !basic.polling_rate.writable);
                        assert!(current.reading.battery.is_none());
                        assert!(current.basic_status.as_ref().unwrap().connection_known);
                    }
                }
                let mut recovered = endpoints[0].clone();
                recovered.battery.as_mut().unwrap().percent = Some(59);
                recovered.battery_at = Some(now + Duration::from_secs(3));
                recovered.dpi = Dpi::default();
                recovered.polling_rate = Default::default();
                merge_additional_update(&mut shared, BackendId::Rapoo,
                    rapoo_poll(vec![recovered.clone()], &[&receiver, &wired]),
                    now + Duration::from_secs(3), Publication::Battery);
                assert_eq!(shared.readings.len(), 1);
                assert!(shared.readings[0].connected);
                assert_eq!(shared.readings[0].percent(), Some(59));
                assert_eq!(shared.readings[0].key, key);
                assert!(shared.devices[&key].basic.as_ref().unwrap().target.same_channel(&recovered.target));
            }
        }
    }

    #[test]
    fn rapoo_cached_endpoint_never_restores_revoked_writes_or_survives_removal() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", true);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        let now = std::time::Instant::now();
        let mut shared = Shared::new(Settings::default());
        shared.source_discoveries.insert(BackendId::Rapoo, crate::backends::BackendScan {
            targets: vec![receiver.target.clone(), wired.target.clone()],
            presence: rapoo_poll(Vec::new(), &[&receiver, &wired]),
        });
        merge_additional_at(&mut shared, BackendId::Rapoo,
            rapoo_poll(vec![receiver.clone(), wired.clone()], &[&receiver, &wired]), now);
        let key = shared.readings[0].key.clone();
        shared.devices.get_mut(&key).unwrap().basic.as_mut().unwrap().disable_writes();
        let mut offline = receiver.clone();
        offline.connected = false;
        offline.battery = None;
        offline.battery_at = None;
        offline.battery_unavailable = true;
        offline.dpi = Dpi::default();
        offline.polling_rate = Default::default();
        merge_additional_update(&mut shared, BackendId::Rapoo,
            rapoo_poll(vec![offline.clone()], &[&receiver, &wired]),
            now + Duration::from_secs(1), Publication::Battery);
        let current = &shared.devices[&key];
        assert!(current.reading.connected);
        assert_eq!(current.full_at, now);
        assert_eq!(shared.readings.len(), 1);
        let basic = current.basic.as_ref().unwrap();
        assert!(!basic.dpi.stage_writable && !basic.dpi.stage_editable && !basic.polling_rate.writable);
        assert_eq!(basic.battery_at, wired.battery_at);
        merge_additional_update(&mut shared, BackendId::Rapoo,
            rapoo_poll(Vec::new(), &[&receiver]), now + Duration::from_secs(2), Publication::Presence);
        assert_eq!(shared.rapoo_endpoint_snapshots.len(), 1);
        merge_additional_update(&mut shared, BackendId::Rapoo,
            rapoo_poll(vec![offline.clone()], &[&receiver]), now + Duration::from_secs(2), Publication::Battery);
        merge_additional_update(&mut shared, BackendId::Rapoo,
            rapoo_poll(vec![offline], &[&receiver, &wired]),
            now + Duration::from_secs(3), Publication::Battery);
        assert_eq!(shared.readings.len(), 1);
        assert!(!shared.devices[&key].reading.connected);
        assert_eq!(shared.rapoo_endpoint_snapshots.len(), 1);
    }

    #[test]
    fn rapoo_incremental_battery_keeps_paired_configuration_without_refreshing_its_age() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", true);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        let mut shared = Shared::new(Settings::default());
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver.clone(), wired.clone()].into());
        let key = shared.readings[0].key.clone();
        let before = shared.devices[&key].clone();
        for endpoint in [&receiver, &wired] {
            let mut light = endpoint.clone();
            light.dpi = Default::default();
            light.polling_rate = Default::default();
            merge_additional_update(&mut shared, BackendId::Rapoo,
                rapoo_poll(vec![light], &[&receiver, &wired]), std::time::Instant::now(), Publication::Battery);
            assert_eq!(shared.devices.len(), 1);
            assert_eq!(shared.readings[0].key, key);
            assert_eq!(shared.devices[&key].full_at, before.full_at);
            let snapshot = shared.devices[&key].basic.as_ref().unwrap();
            assert!(snapshot.target.same_channel(&wired.target));
            assert_eq!(snapshot.dpi, wired.dpi);
            assert_eq!(snapshot.polling_rate, wired.polling_rate);
        }
    }

    #[test]
    fn rapoo_incremental_offline_receiver_preserves_wired_device_and_unplug_switches_endpoint() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", false);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        let mut shared = Shared::new(Settings::default());
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver.clone(), wired.clone()].into());
        let key = shared.readings[0].key.clone();
        merge_additional_update(&mut shared, BackendId::Rapoo,
            rapoo_poll(vec![receiver.clone()], &[&receiver, &wired]), std::time::Instant::now(), Publication::Battery);
        assert_eq!(shared.devices.len(), 1);
        assert!(shared.devices[&key].reading.connected);
        assert_eq!(shared.devices[&key].reading.percent(), Some(58));
        assert!(shared.devices[&key].basic.as_ref().unwrap().dpi.stage_editable);
        let mut live_receiver = rapoo_endpoint(0x1415, "receiver", "pair", true);
        live_receiver.dpi = Default::default();
        live_receiver.polling_rate = Default::default();
        merge_additional_update(&mut shared, BackendId::Rapoo,
            rapoo_poll(vec![live_receiver.clone()], &[&live_receiver]), std::time::Instant::now(), Publication::Battery);
        assert_eq!(shared.devices.len(), 1);
        let snapshot = shared.devices[&key].basic.as_ref().unwrap();
        assert!(snapshot.target.same_channel(&receiver.target));
        assert!(!snapshot.dpi.stage_editable && !snapshot.polling_rate.writable);
    }

    #[test]
    fn rapoo_pair_survives_alternating_read_failures_and_recovery() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", true);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        let key = receiver.target.key.clone();
        let now = std::time::Instant::now();
        let mut shared = Shared::new(Settings::default());
        for (step, samples) in [
            vec![receiver.clone(), wired.clone()], vec![wired.clone()],
            vec![receiver.clone()], Vec::new(), vec![receiver.clone(), wired.clone()],
        ].into_iter().enumerate() {
            merge_additional_at(&mut shared, BackendId::Rapoo,
                rapoo_poll(samples, &[&receiver, &wired]), now + Duration::from_secs(step as u64));
            assert_eq!(shared.devices.len(), 1);
            assert_eq!(shared.readings[0].key, key);
            assert!(shared.readings[0].connected);
            let basic = shared.devices[&key].basic.as_ref().unwrap();
            assert_eq!(basic.dpi.stage_editable, step != 3);
            assert_eq!(basic.polling_rate.writable, step != 3);
            if step == 1 { assert_eq!(basic.target.channel_key(), "wired"); }
            if step == 2 { assert_eq!(basic.target.channel_key(), "receiver"); }
        }
    }

    #[test]
    fn rapoo_pair_keeps_writable_endpoint_and_configuration_for_each_arrival_order() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", false);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        for first in [None, Some(receiver.clone()), Some(wired.clone())] {
            let mut shared = Shared::new(Settings::default());
            let key = first.as_ref().unwrap_or(&receiver).target.key.clone();
            if let Some(first) = first { merge_additional(&mut shared, BackendId::Rapoo, vec![first].into()); }
            merge_additional(&mut shared, BackendId::Rapoo, vec![receiver.clone(), wired.clone()].into());
            assert_eq!(shared.devices.len(), 1);
            let basic = shared.devices[&key].basic.as_ref().unwrap();
            assert_eq!(basic.target.key, key);
            assert!(basic.target.same_channel(&wired.target));
            assert_eq!(basic.target.hid().unwrap().product_id, 0x4615);
            assert_eq!(basic.dpi, wired.dpi);
            assert_eq!(basic.polling_rate, wired.polling_rate);
            let command = Cmd::BasicDpiStage {
                target: basic.target.clone(), stage: basic.dpi.stages[0],
                context: basic.dpi.stage_context().unwrap(),
            };
            let Cmd::BasicDpiStage { target, context, .. } = command else { unreachable!() };
            assert!(target.same_channel(&wired.target));
            assert_eq!(context, wired.dpi.stage_context().unwrap());
        }
    }

    #[test]
    fn rapoo_pair_switches_writes_on_unplug_and_never_reuses_failed_endpoint_writes() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", true);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        let mut shared = Shared::new(Settings::default());
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver.clone(), wired.clone()].into());
        let key = shared.readings[0].key.clone();
        for endpoint in [&receiver, &wired, &receiver] {
            merge_additional(&mut shared, BackendId::Rapoo, vec![endpoint.clone()].into());
            let basic = shared.devices[&key].basic.as_ref().unwrap();
            assert_eq!(shared.devices.len(), 1);
            assert!(basic.target.same_channel(&endpoint.target));
            assert_eq!(basic.dpi, endpoint.dpi);
        }
        merge_additional(&mut shared, BackendId::Rapoo, rapoo_poll(Vec::new(), &[&wired]));
        assert!(shared.readings[0].connected);
        assert!(!shared.devices[&key].basic.as_ref().unwrap().dpi.stage_editable);
        merge_additional(&mut shared, BackendId::Rapoo, Vec::new().into());
        assert!(!shared.readings[0].connected);
        merge_additional(&mut shared, BackendId::Rapoo, vec![wired.clone()].into());
        assert_eq!(shared.devices.len(), 1);
        assert_eq!(shared.devices[&key].basic.as_ref().unwrap().dpi, wired.dpi);
    }

    #[test]
    fn rapoo_offline_receiver_does_not_clear_failed_wired_sample() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", false);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        let mut shared = Shared::new(Settings::default());
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver.clone(), wired.clone()].into());
        let key = shared.readings[0].key.clone();
        let measured = shared.devices[&key].battery_at;
        merge_additional(&mut shared, BackendId::Rapoo, rapoo_poll(vec![receiver.clone()], &[&receiver, &wired]));
        assert_eq!(shared.devices.len(), 1);
        assert!(shared.readings[0].connected);
        assert_eq!(shared.devices[&key].battery_at, measured);
        let basic = shared.devices[&key].basic.as_ref().unwrap();
        assert!(basic.target.same_channel(&wired.target));
        assert!(!basic.dpi.stage_editable);
        assert!(!basic.polling_rate.writable);
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver].into());
        assert!(!shared.readings[0].connected);
    }

    #[test]
    fn rapoo_unknown_or_different_serial_never_inherits_preferences_or_history() {
        for (old_serial, new_serial) in [("known", ""), ("", "known"), ("", ""), ("known", "other"), (" ", " ")] {
            let old = rapoo_endpoint(0x1415, "old", old_serial, true);
            let next = rapoo_endpoint(0x1415, "next", new_serial, true);
            let old_key = old.target.key.clone();
            let next_key = next.target.key.clone();
            let mut shared = Shared::new(Settings::default());
            shared.cfg.device_names.insert(old_key.clone(), "Mouse A".into());
            shared.cfg.device_order = vec![old_key.clone()];
            shared.cfg.device_tray.insert(old_key.clone(), Default::default());
            shared.cfg.tray_device = Some(old_key.clone());
            shared.cfg.dpi_presets.insert(old_key.clone(), Default::default());
            merge_additional(&mut shared, BackendId::Rapoo, vec![old].into());
            shared.history_tracker.take_pending();
            merge_additional(&mut shared, BackendId::Rapoo, vec![next].into());
            assert_eq!(shared.devices.len(), 2);
            assert_eq!(shared.cfg.device_names[&old_key], "Mouse A");
            assert_eq!(shared.cfg.device_order, vec![old_key.clone()]);
            assert_eq!(shared.cfg.tray_device.as_ref(), Some(&old_key));
            assert!(!shared.cfg.device_names.contains_key(&next_key));
            assert!(!shared.cfg.device_tray.contains_key(&next_key));
            assert!(!shared.cfg.dpi_presets.contains_key(&next_key));
            assert!(!shared.key_aliases.contains_key(&old_key));
            assert!(shared.history_tracker.take_pending().1.is_empty());
        }
    }

    #[test]
    fn rapoo_unknown_serial_never_pairs_wired_and_receiver() {
        for (receiver_serial, wired_serial) in [("known", ""), ("", "known"), ("", "")] {
            let receiver = rapoo_endpoint(0x1415, "receiver", receiver_serial, false);
            let wired = rapoo_endpoint(0x4615, "wired", wired_serial, true);
            let mut shared = Shared::new(Settings::default());
            merge_additional(&mut shared, BackendId::Rapoo, vec![receiver, wired].into());
            assert_eq!(shared.devices.len(), 2);
            assert!(shared.key_aliases.is_empty());
        }
    }

    #[test]
    fn rapoo_identical_receivers_block_pairing_even_after_one_disappears() {
        let first = rapoo_endpoint(0x1415, "first", "duplicate", true);
        let second = rapoo_endpoint(0x1415, "second", "duplicate", true);
        let wired = rapoo_endpoint(0x4615, "wired", "duplicate", true);
        let mut shared = Shared::new(Settings::default());
        merge_additional(&mut shared, BackendId::Rapoo, vec![first.clone(), second.clone()].into());
        merge_additional(&mut shared, BackendId::Rapoo,
            rapoo_poll(vec![first.clone(), wired.clone()], &[&first, &second, &wired]));
        assert_eq!(shared.devices.len(), 3);
        merge_additional(&mut shared, BackendId::Rapoo, vec![first.clone(), wired.clone()].into());
        assert_eq!(shared.devices.len(), 3);
        assert!(shared.key_aliases.is_empty());
        let moved = rapoo_endpoint(0x1415, "moved", "duplicate", true);
        merge_additional(&mut shared, BackendId::Rapoo, vec![moved].into());
        assert_eq!(shared.devices.len(), 4);
        assert!(shared.key_aliases.is_empty());
    }

    #[test]
    fn rapoo_unread_second_receiver_blocks_first_pairing() {
        let first = rapoo_endpoint(0x1415, "first", "duplicate", true);
        let second = rapoo_endpoint(0x1415, "second", "duplicate", true);
        let wired = rapoo_endpoint(0x4615, "wired", "duplicate", true);
        let mut shared = Shared::new(Settings::default());
        merge_additional(&mut shared, BackendId::Rapoo,
            rapoo_poll(vec![first.clone(), wired.clone()], &[&first, &second, &wired]));
        assert_eq!(shared.devices.len(), 2);
        assert!(shared.key_aliases.is_empty());
        merge_additional(&mut shared, BackendId::Rapoo, vec![first, second, wired].into());
        assert_eq!(shared.devices.len(), 3);
        assert!(shared.key_aliases.is_empty());
    }

    #[test]
    fn rapoo_pair_separates_when_second_identical_receiver_arrives() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", true);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        let other = rapoo_endpoint(0x1415, "other", "pair", true);
        let key = receiver.target.key.clone();
        let mut shared = Shared::new(Settings::default());
        shared.cfg.device_names.insert(key.clone(), "Receiver A".into());
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver.clone(), wired.clone()].into());
        shared.histories.insert(key.clone(), crate::history::HistoryView { rows: 7, ..Default::default() });
        merge_additional(&mut shared, BackendId::Rapoo,
            vec![receiver.clone(), wired.clone(), other.clone()].into());
        let wired_key = shared.rapoo_devices.card_key(&wired.target).unwrap().to_string();
        assert_eq!(shared.devices.len(), 3);
        assert_ne!(wired_key, wired.target.key);
        assert_ne!(wired_key, key);
        assert!(shared.devices.contains_key(&key));
        assert!(shared.devices.contains_key(&other.target.key));
        assert_eq!(shared.devices[&wired_key].basic.as_ref().unwrap().dpi, wired.dpi);
        assert_eq!(shared.devices[&key].basic.as_ref().unwrap().dpi, receiver.dpi);
        assert_eq!(shared.cfg.device_names[&key], "Receiver A");
        assert!(!shared.cfg.device_names.contains_key(&wired_key));
        assert_eq!(shared.histories[&key].rows, 7);
        assert!(!shared.histories.contains_key(&wired_key));
        assert!(!shared.key_aliases.contains_key(&wired.target.key));
        assert!(!shared.key_aliases.contains_key(&other.target.key));
        assert!(shared.history_tracker.take_pending().1.is_empty());
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver, wired.clone()].into());
        assert_eq!(shared.devices.len(), 3);
        assert_eq!(shared.rapoo_devices.card_key(&wired.target), Some(wired_key.as_str()));
    }

    #[test]
    fn rapoo_unread_second_receiver_revokes_pair_and_discards_misowned_cache() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", false);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        let other = rapoo_endpoint(0x1415, "other", "pair", true);
        let key = receiver.target.key.clone();
        let mut shared = Shared::new(Settings::default());
        shared.active_key = Some(key.clone());
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver.clone(), wired.clone()].into());
        assert!(shared.devices[&key].basic.as_ref().unwrap().target.same_channel(&wired.target));
        merge_additional(&mut shared, BackendId::Rapoo,
            rapoo_poll(vec![wired.clone()], &[&receiver, &wired, &other]));
        let wired_key = shared.rapoo_devices.card_key(&wired.target).unwrap().to_string();
        assert_eq!(shared.devices.len(), 1);
        assert_eq!(shared.active_key.as_ref(), Some(&key));
        assert!(!shared.devices.contains_key(&key));
        assert!(!shared.devices.contains_key(&other.target.key));
        assert!(!shared.readings.iter().any(|reading| reading.key == key));
        assert_eq!(shared.devices[&wired_key].basic.as_ref().unwrap().dpi, wired.dpi);
        assert!(shared.key_aliases.is_empty());
        assert!(shared.history_tracker.take_pending().1.is_empty());
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver, wired.clone(), other].into());
        assert_eq!(shared.devices.len(), 3);
        assert_eq!(shared.rapoo_devices.card_key(&wired.target), Some(wired_key.as_str()));
    }

    #[test]
    fn rapoo_separation_without_selected_endpoint_sample_never_reuses_its_configuration() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", false);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        let other = rapoo_endpoint(0x1415, "other", "pair", true);
        let key = receiver.target.key.clone();
        let mut shared = Shared::new(Settings::default());
        shared.active_key = Some(key.clone());
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver.clone(), wired.clone()].into());
        merge_additional(&mut shared, BackendId::Rapoo,
            rapoo_poll(vec![other.clone()], &[&receiver, &wired, &other]));
        let wired_key = shared.rapoo_devices.card_key(&wired.target).unwrap().to_string();
        assert!(!shared.devices.contains_key(&key));
        assert!(!shared.devices.contains_key(&wired_key));
        assert_eq!(shared.devices.len(), 1);
        let mut partial_receiver = receiver.clone();
        partial_receiver.connected = true;
        partial_receiver.dpi = Dpi::default();
        partial_receiver.polling_rate = Default::default();
        merge_additional(&mut shared, BackendId::Rapoo,
            rapoo_poll(vec![partial_receiver, other.clone()], &[&receiver, &wired, &other]));
        let basic = shared.devices[&key].basic.as_ref().unwrap();
        assert!(basic.target.same_channel(&receiver.target));
        assert_eq!(basic.dpi, Dpi::default());
        assert_eq!(basic.polling_rate, crate::device::PollingRate::default());
        assert!(shared.devices[&key].reading.battery.is_none());
        assert!(!shared.devices.contains_key(&wired_key));
        assert_eq!(shared.active_key.as_ref(), Some(&key));
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver, wired.clone(), other].into());
        assert_eq!(shared.devices.len(), 3);
        assert_eq!(shared.devices[&wired_key].basic.as_ref().unwrap().dpi, wired.dpi);
    }

    #[test]
    fn rapoo_old_and_new_ports_returning_together_revoke_the_port_alias() {
        let old = rapoo_endpoint(0x1415, "old-port", "same", true);
        let moved = rapoo_endpoint(0x1415, "new-port", "same", true);
        let key = old.target.key.clone();
        let mut shared = Shared::new(Settings::default());
        merge_additional(&mut shared, BackendId::Rapoo, vec![old.clone()].into());
        merge_additional(&mut shared, BackendId::Rapoo, vec![moved.clone()].into());
        assert_eq!(shared.devices.len(), 1);
        assert_eq!(shared.key_aliases.get(&moved.target.key), Some(&key));
        merge_additional(&mut shared, BackendId::Rapoo, rapoo_poll(vec![moved.clone()], &[&old, &moved]));
        let moved_key = shared.rapoo_devices.card_key(&moved.target).unwrap().to_string();
        assert_ne!(moved_key, moved.target.key);
        assert_ne!(moved_key, key);
        assert!(!shared.devices.contains_key(&key));
        assert!(shared.devices.contains_key(&moved_key));
        assert!(shared.key_aliases.is_empty());
        assert!(shared.history_tracker.take_pending().1.is_empty());
        merge_additional(&mut shared, BackendId::Rapoo, vec![old.clone(), moved.clone()].into());
        assert_eq!(shared.devices.len(), 2);
        assert!(shared.devices[&key].basic.as_ref().unwrap().target.same_channel(&old.target));
        assert!(shared.devices[&moved_key].basic.as_ref().unwrap().target.same_channel(&moved.target));
        merge_additional(&mut shared, BackendId::Rapoo, vec![moved.clone()].into());
        assert_eq!(shared.devices.len(), 2);
        assert_eq!(shared.rapoo_devices.card_key(&moved.target), Some(moved_key.as_str()));
    }

    #[test]
    fn rapoo_detached_samples_use_fresh_keys_despite_in_flight_history_aliases() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", false);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        let other = rapoo_endpoint(0x1415, "other", "pair", true);
        let key = receiver.target.key.clone();
        let mut shared = Shared::new(Settings::default());
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver.clone(), wired.clone()].into());
        let (old_samples, in_flight_aliases) = shared.history_tracker.take_pending();
        assert!(in_flight_aliases.contains(&(wired.target.key.clone(), key.clone())));
        merge_additional(&mut shared, BackendId::Rapoo,
            rapoo_poll(vec![wired.clone(), other.clone()], &[&receiver, &wired, &other]));
        let independent = shared.rapoo_devices.card_key(&wired.target).unwrap().to_string();
        assert_ne!(independent, wired.target.key);
        assert_ne!(independent, key);
        assert!(!in_flight_aliases.iter().any(|(from, to)| from == &independent || to == &independent));
        let (new_samples, new_aliases) = shared.history_tracker.take_pending();
        assert!(new_aliases.is_empty());
        assert!(new_samples.iter().any(|(sample_key, _)| sample_key == &independent));
        shared.history_tracker.retry(old_samples, in_flight_aliases);
        shared.history_tracker.retry(new_samples, new_aliases);
        let (retried_samples, retried_aliases) = shared.history_tracker.take_pending();
        assert!(retried_samples.iter().any(|(sample_key, _)| sample_key == &independent));
        assert!(!retried_aliases.iter().any(|(from, to)| from == &independent || to == &independent));
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver, wired.clone(), other].into());
        assert_eq!(shared.rapoo_devices.card_key(&wired.target), Some(independent.as_str()));
    }

    #[test]
    fn rapoo_incomplete_discovery_does_not_permanently_mark_a_unique_pair_ambiguous() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", true);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        let mut shared = Shared::new(Settings::default());
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver.clone(), wired.clone()].into());
        let mut incomplete = rapoo_poll(vec![receiver.clone(), wired.clone()], &[&receiver, &wired]);
        incomplete.legacy_key_migrations.clear();
        merge_additional(&mut shared, BackendId::Rapoo, incomplete);
        assert_eq!(shared.devices.len(), 2);
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver.clone(), wired.clone()].into());
        assert_eq!(shared.devices.len(), 1);
        assert_eq!(shared.rapoo_devices.card_key(&receiver.target), shared.rapoo_devices.card_key(&wired.target));
        assert!(shared.readings[0].connected);
    }

    #[test]
    fn rapoo_separation_cancels_only_queued_commands_with_changed_endpoint_ownership() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", true);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        let other = rapoo_endpoint(0x1415, "other", "pair", true);
        let key = receiver.target.key.clone();
        let mut shared = Shared::new(Settings::default());
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver.clone(), wired.clone()].into());
        let selected = shared.devices[&key].basic.as_ref().unwrap();
        assert!(selected.target.same_channel(&wired.target));
        let stale_stage = Cmd::BasicDpiStage {
            target: selected.target.clone(), stage: selected.dpi.stages[0],
            context: selected.dpi.stage_context().unwrap(),
        };
        let stale_rate = Cmd::BasicPollingRate { target: selected.target.clone(), hz: 500 };
        let cancelled_labels = vec![stale_stage.label(), stale_rate.label()];
        let anchor = Cmd::BasicDpiStage {
            target: receiver.target.clone(), stage: receiver.dpi.stages[0],
            context: receiver.dpi.stage_context().unwrap(),
        };
        let logitech = snapshot(BackendId::Logitech, "logitech", 70);
        shared.source_pending.insert(BackendId::Rapoo, [stale_stage, anchor, stale_rate].into());
        shared.source_pending.insert(BackendId::Logitech,
            [Cmd::BasicDpi { target: logitech.target.clone(), dpi: 1600 }].into());
        shared.source_write_gen.insert(BackendId::Rapoo, 3);
        merge_additional(&mut shared, BackendId::Rapoo,
            vec![receiver.clone(), wired.clone(), other].into());
        let remaining = &shared.source_pending[&BackendId::Rapoo];
        assert_eq!(remaining.len(), 1);
        let target = remaining[0].basic_target().unwrap();
        assert_eq!(target.key, key);
        assert!(target.same_channel(&receiver.target));
        assert_eq!(shared.source_pending[&BackendId::Logitech].len(), 1);
        assert!(shared.source_pending[&BackendId::Logitech][0].basic_target().unwrap().same_channel(&logitech.target));
        assert_eq!(shared.source_write_gen[&BackendId::Rapoo], 3);
        assert_eq!(shared.results.iter().map(|result| result.label.clone()).collect::<Vec<_>>(), cancelled_labels);
        assert!(shared.results.iter().all(|result| result.ok.is_none()
            && result.err.as_deref() == Some("设备关联已变化，请重新选择后重试") && result.hint.is_empty()));
    }

    #[test]
    fn rapoo_two_distinct_pairs_keep_endpoints_and_histories_separate() {
        let first = rapoo_endpoint(0x1415, "first", "one", true);
        let first_wired = rapoo_endpoint(0x4615, "first-wired", "one", true);
        let second = rapoo_endpoint(0x1415, "second", "two", true);
        let second_wired = rapoo_endpoint(0x4615, "second-wired", "two", true);
        let mut shared = Shared::new(Settings::default());
        merge_additional(&mut shared, BackendId::Rapoo,
            vec![first.clone(), first_wired.clone(), second.clone(), second_wired.clone()].into());
        merge_additional(&mut shared, BackendId::Rapoo, rapoo_poll(vec![first_wired.clone(), second.clone()],
            &[&first, &first_wired, &second, &second_wired]));
        assert_eq!(shared.devices.len(), 2);
        assert!(shared.devices[&first.target.key].basic.as_ref().unwrap().target.same_channel(&first_wired.target));
        assert!(shared.devices[&second.target.key].basic.as_ref().unwrap().target.same_channel(&second.target));
        let aliases = shared.history_tracker.take_pending().1;
        assert!(aliases.contains(&(first_wired.target.key, first.target.key)));
        assert!(aliases.contains(&(second_wired.target.key, second.target.key)));
        assert_eq!(aliases.len(), 2);
    }

    #[test]
    fn rapoo_port_move_preserves_card_selection_preferences_and_history() {
        let old = rapoo_endpoint(0x1415, "old", "unique", true);
        let moved = rapoo_endpoint(0x1415, "moved", "unique", true);
        let key = old.target.key.clone();
        let mut shared = Shared::new(Settings::default());
        shared.active_key = Some(key.clone());
        shared.cfg.device_names.insert(key.clone(), "My mouse".into());
        shared.cfg.tray_device = Some(key.clone());
        shared.cfg.device_order = vec![key.clone()];
        merge_additional(&mut shared, BackendId::Rapoo, vec![old.clone()].into());
        shared.history_tracker.take_pending();
        merge_additional(&mut shared, BackendId::Rapoo, vec![moved.clone()].into());
        assert_eq!(shared.devices.len(), 1);
        assert_eq!(shared.active_key.as_ref(), Some(&key));
        assert_eq!(shared.cfg.device_names[&key], "My mouse");
        assert_eq!(shared.cfg.tray_device.as_ref(), Some(&key));
        assert_eq!(shared.cfg.device_order, vec![key.clone()]);
        assert!(shared.devices[&key].basic.as_ref().unwrap().target.same_channel(&moved.target));
        assert!(shared.history_tracker.take_pending().1.contains(&(moved.target.key.clone(), key.clone())));
        merge_additional(&mut shared, BackendId::Rapoo, vec![old].into());
        assert_eq!(shared.devices.len(), 1);
        assert!(!shared.key_aliases.contains_key(&key));
    }

    #[test]
    fn rapoo_enumeration_failure_preserves_pair_but_cannot_infer_port_move() {
        let receiver = rapoo_endpoint(0x1415, "receiver", "pair", true);
        let wired = rapoo_endpoint(0x4615, "wired", "pair", true);
        let mut shared = Shared::new(Settings::default());
        merge_additional(&mut shared, BackendId::Rapoo, vec![receiver.clone(), wired.clone()].into());
        merge_additional(&mut shared, BackendId::Rapoo, crate::backends::Poll::default());
        assert_eq!(shared.devices.len(), 1);
        assert!(shared.readings[0].connected);
        assert!(!shared.devices[&receiver.target.key].basic.as_ref().unwrap().dpi.stage_editable);
        merge_additional(&mut shared, BackendId::Rapoo, crate::backends::Poll {
            snapshots: vec![wired], ..Default::default()
        });
        assert_eq!(shared.devices.len(), 1);
        let moved = rapoo_endpoint(0x1415, "moved", "pair", true);
        merge_additional(&mut shared, BackendId::Rapoo, crate::backends::Poll {
            snapshots: vec![moved.clone()], ..Default::default()
        });
        assert_eq!(shared.devices.len(), 2);
        assert!(shared.devices.contains_key(&moved.target.key));
    }

    #[test]
    fn rapoo_reused_path_with_changed_or_unknown_identity_keeps_cards_separate() {
        let old = rapoo_endpoint(0x1415, "same-path", "known", true);
        for serial in ["", "different"] {
            let next = rapoo_endpoint(0x1415, "same-path", serial, true);
            let mut shared = Shared::new(Settings::default());
            shared.cfg.device_names.insert(old.target.key.clone(), "Old mouse".into());
            merge_additional(&mut shared, BackendId::Rapoo, vec![old.clone()].into());
            merge_additional(&mut shared, BackendId::Rapoo, vec![next.clone()].into());
            assert_eq!(shared.devices.len(), 2);
            assert!(!shared.devices[&old.target.key].reading.connected);
            let current = shared.readings.iter().find(|reading| reading.connected).unwrap();
            assert_ne!(current.key, old.target.key);
            assert!(!shared.cfg.device_names.contains_key(&current.key));
            assert!(!shared.key_aliases.contains_key(&old.target.key));
            merge_additional(&mut shared, BackendId::Rapoo, vec![next].into());
            assert_eq!(shared.devices.len(), 2);
        }
    }

    #[test]
    fn rog_read_started_before_a_write_cannot_complete_refresh() {
        let mut state = Shared::new(Settings::default());
        state.write_gen = 1;
        assert!(!state.complete_rog_refresh(0, 2));
        assert_eq!(state.completed_requests[&BackendId::Rog], 0);
        assert!(state.complete_rog_refresh(1, 2));
        assert_eq!(state.completed_requests[&BackendId::Rog], 2);
    }

    #[test]
    fn refresh_finishes_only_after_all_backends_reach_requested_epoch() {
        let mut shared = Shared::new(Settings::default());
        shared.complete_refresh(BackendId::Rog, 3);
        for backend in crate::backends::ADDITIONAL_BACKENDS {
            if backend != BackendId::StandardHid { shared.complete_refresh(backend, 3); }
        }
        assert_eq!(shared.refresh_generation, 0);
        shared.complete_refresh(BackendId::StandardHid, 2);
        assert_eq!(shared.refresh_generation, 2);
        shared.complete_refresh(BackendId::StandardHid, 3);
        shared.complete_refresh(BackendId::Rog, 1);
        assert_eq!(shared.refresh_generation, 3);
    }

    #[test]
    fn refresh_signal_is_observed_by_multiple_subscribers() {
        let signal = Arc::new(Signal::new(60));
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let threads: Vec<_> = (0..2).map(|_| {
            let signal = Arc::clone(&signal);
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                let mut seen = 0;
                barrier.wait();
                assert!(signal.wait_for_work(&mut seen));
                seen
            })
        }).collect();
        barrier.wait();
        signal.request_refresh();
        for thread in threads { assert_eq!(thread.join().unwrap(), 1); }
    }

    #[test]
    fn unknown_and_coarse_battery_cannot_create_percentage_notifications() {
        let mut reading = DeviceReading { connected: true, ..Default::default() };
        let mut armed = true;
        assert_eq!(low_battery_reading(&reading, &mut armed), None);
        reading.battery = Some(Battery { estimated_percent: Some(20), percent: None, charging: None, voltage_mv: None,
            approximate: true, level: Some(BatteryLevel::Low) });
        assert!(reading.is_low());
        assert_eq!(reading.battery_text(true), "≈20%");
        assert_eq!(low_battery_reading(&reading, &mut armed), None);
        assert!(armed);
        for level in [BatteryLevel::Critical, BatteryLevel::Low, BatteryLevel::Medium,
            BatteryLevel::Good, BatteryLevel::Full] {
            reading.battery.as_mut().unwrap().level = Some(level);
            assert_eq!(reading.is_low(), matches!(level, BatteryLevel::Critical | BatteryLevel::Low));
            assert_eq!(low_battery_reading(&reading, &mut armed), None);
            assert!(armed);
        }
        reading.battery.as_mut().unwrap().percent = Some(80);
        reading.battery.as_mut().unwrap().approximate = false;
        assert!(!reading.is_low());
        reading.battery.as_mut().unwrap().percent = Some(0);
        reading.battery.as_mut().unwrap().approximate = true;
        assert_eq!(low_battery_reading(&reading, &mut armed), None);
        reading.battery.as_mut().unwrap().approximate = false;
        // 首次 0% 瞬态读数不会直接触发告警；同一采样重投也不触发，只有连续两次独立 0% 采样才触发。
        let mut zero_state = LowAlertState::default();
        let t1 = std::time::Instant::now();
        let t2 = t1 + Duration::from_secs(30);
        assert_eq!(low_battery_reading_with_state(&reading, 20, Some(t1), &mut zero_state), None);
        assert!(zero_state.armed);
        assert_eq!(low_battery_reading_with_state(&reading, 20, Some(t1), &mut zero_state), None);
        assert!(zero_state.armed);
        assert_eq!(low_battery_reading_with_state(&reading, 20, Some(t2), &mut zero_state), Some(0));
        assert!(!zero_state.armed);

        // 首次 0% 瞬态后立刻恢复正常电量（如 86%），防抖状态清零，绝不误报。
        let mut glitch_state = LowAlertState::default();
        assert_eq!(low_battery_reading_with_state(&reading, 20, Some(t1), &mut glitch_state), None);
        reading.battery.as_mut().unwrap().percent = Some(86);
        assert_eq!(low_battery_reading_with_state(&reading, 20, Some(t2), &mut glitch_state), None);
        assert!(glitch_state.armed);
        assert_eq!(glitch_state.pending_zero_at, None);
        assert_eq!(glitch_state.pending_zero_count, 0);

        // 1%~阈值内的真实低电量仍立即触发，无额外延迟。
        reading.battery.as_mut().unwrap().percent = Some(15);
        assert_eq!(low_battery_reading_with_state(&reading, 20, Some(t2), &mut glitch_state), Some(15));
        assert!(!glitch_state.armed);

        reading.connected = false;
        assert_eq!(low_battery_reading(&reading, &mut armed), None);
    }

    #[test]
    fn bluetooth_unchanged_pnp_battery_remains_displayed_past_sample_lifetime() {
        let mut shared = Shared::new(Settings::default());
        let start = std::time::Instant::now();
        let lifetime = BackendId::Bluetooth.sample_lifetime();
        let mut bt = snapshot(BackendId::Bluetooth, "bt:aa:bb:cc:dd:ee:ff", 90);
        bt.battery_at = Some(start);
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![bt.clone()].into(), start);
        assert_eq!(shared.readings[0].quality, crate::device::ReadingQuality::Live);
        assert_eq!(shared.readings[0].display_percent().map(|p| p.value), Some(90));

        // 模拟蓝牙耳机电量长时间停留在 90%，Bluetooth 后台每 30 秒轮询保持 unchanged battery_at = start。
        for step in [30, 60, 90] {
            merge_additional_at(
                &mut shared,
                BackendId::Bluetooth,
                vec![bt.clone()].into(),
                start + Duration::from_secs(step),
            );
        }
        shared.expire_readings_at(start + lifetime);
        assert_eq!(shared.readings[0].quality, crate::device::ReadingQuality::Cached);
        assert_eq!(shared.readings[0].display_percent().map(|p| p.value), Some(90));

        // 超过 120 秒后继续轮询确认在线，依然保持 Cached 并正常显示 90%。
        let t300 = start + Duration::from_secs(300);
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![bt.clone()].into(), t300);
        shared.expire_readings_at(t300 + Duration::from_secs(30));
        assert!(shared.readings[0].connected);
        assert_eq!(shared.readings[0].quality, crate::device::ReadingQuality::Cached);
        assert_eq!(shared.readings[0].display_percent().map(|p| p.value), Some(90));

        // 一旦电量下降并出现新采样时间，立即恢复为 Live。
        let t360 = start + Duration::from_secs(360);
        let mut changed = bt.clone();
        changed.battery.as_mut().unwrap().percent = Some(80);
        changed.battery_at = Some(t360);
        merge_additional_at(&mut shared, BackendId::Bluetooth, vec![changed].into(), t360);
        assert_eq!(shared.readings[0].quality, crate::device::ReadingQuality::Live);
        assert_eq!(shared.readings[0].display_percent().map(|p| p.value), Some(80));

        // 蓝牙连接断开（不在 present_channels 内）时立即标记未连接并隐藏百分比。
        let empty = crate::backends::Poll {
            snapshots: Vec::new(),
            present_channels: Some(Default::default()),
            ..Default::default()
        };
        merge_additional_at(&mut shared, BackendId::Bluetooth, empty, t360 + Duration::from_secs(10));
        assert!(!shared.readings[0].connected);
        assert_eq!(shared.readings[0].quality, crate::device::ReadingQuality::Stale);
        assert_eq!(shared.readings[0].display_percent(), None);
    }

    #[test]
    fn custom_low_threshold_full_battery_alert_and_taskbar_filter_work() {
        let mut armed = true;
        assert!(!low_battery_alert_with_threshold(31, false, 30, &mut armed));
        assert!(low_battery_alert_with_threshold(30, false, 30, &mut armed));
        assert!(!armed);
        assert!(!low_battery_alert_with_threshold(28, false, 30, &mut armed));
        // 回充超过 threshold + 5（35%）才重新上膛
        assert!(!low_battery_alert_with_threshold(35, false, 30, &mut armed));
        assert!(!armed);
        assert!(!low_battery_alert_with_threshold(36, false, 30, &mut armed));
        assert!(armed);
        assert!(low_battery_alert_with_threshold(29, false, 30, &mut armed));

        // 充满电三态闸门：启动即 100% 不误报
        let mut full_state = FullAlertState::default();
        assert!(!full_battery_alert(100, true, &mut full_state));
        assert_eq!(full_state, FullAlertState::Idle);
        // 充电过程中观测到 < 100% 后进入 Armed，首次到 100% 触发一次
        assert!(!full_battery_alert(97, true, &mut full_state));
        assert_eq!(full_state, FullAlertState::Armed);
        assert!(full_battery_alert(100, true, &mut full_state));
        assert_eq!(full_state, FullAlertState::Fired);
        // 99% <-> 100% 抖动不重复触发
        assert!(!full_battery_alert(99, true, &mut full_state));
        assert!(!full_battery_alert(100, true, &mut full_state));
        // 跌到 <= 95% 重新上膛，未充满拔线重置为 Idle
        assert!(!full_battery_alert(95, true, &mut full_state));
        assert_eq!(full_state, FullAlertState::Armed);
        assert!(!full_battery_alert(96, false, &mut full_state));
        assert_eq!(full_state, FullAlertState::Idle);

        // P2 #1：充满瞬间即停止充电（如 8BitDo / MCHOSE A5 返回 100% + charging=false）
        let mut stop_on_full = FullAlertState::default();
        assert!(!full_battery_alert(100, false, &mut stop_on_full));
        assert_eq!(stop_on_full, FullAlertState::Idle);
        assert!(!full_battery_alert(99, true, &mut stop_on_full));
        assert_eq!(stop_on_full, FullAlertState::Armed);
        assert!(full_battery_alert(100, false, &mut stop_on_full));
        assert_eq!(stop_on_full, FullAlertState::Fired);
        // 后续持续报 100% + charging=false，以及插线涓流补电（99% 停充 → 99% 恢复补电 → 100%）均不重复触发
        assert!(!full_battery_alert(100, false, &mut stop_on_full));
        assert_eq!(stop_on_full, FullAlertState::Fired);
        assert!(!full_battery_alert(99, false, &mut stop_on_full));
        assert_eq!(stop_on_full, FullAlertState::Fired);
        assert!(!full_battery_alert(99, true, &mut stop_on_full));
        assert_eq!(stop_on_full, FullAlertState::Fired);
        assert!(!full_battery_alert(100, false, &mut stop_on_full));
        assert_eq!(stop_on_full, FullAlertState::Fired);
        // 电量回落至 <=95% 后重置，下轮充电到 100% 可再次提醒
        assert!(!full_battery_alert(95, false, &mut stop_on_full));
        assert_eq!(stop_on_full, FullAlertState::Idle);
        assert!(!full_battery_alert(95, true, &mut stop_on_full));
        assert_eq!(stop_on_full, FullAlertState::Armed);
        assert!(full_battery_alert(100, false, &mut stop_on_full));

        // P2 #2：明确断连重置充满闸门，在线 Cached/Stale 保留闸门
        let mut conn_state = FullAlertState::Fired;
        let cached = DeviceReading {
            connected: true,
            quality: crate::device::ReadingQuality::Cached,
            ..Default::default()
        };
        assert!(!full_battery_reading(&cached, &mut conn_state));
        assert_eq!(conn_state, FullAlertState::Fired);
        for quality in [crate::device::ReadingQuality::Discovering, crate::device::ReadingQuality::Unavailable] {
            let pending = crate::device::DeviceReading { quality, ..Default::default() };
            assert!(!full_battery_reading(&pending, &mut conn_state));
            assert_eq!(conn_state, FullAlertState::Fired);
        }
        let offline = DeviceReading {
            connected: false,
            quality: crate::device::ReadingQuality::Stale,
            ..Default::default()
        };
        assert!(!full_battery_reading(&offline, &mut conn_state));
        assert_eq!(conn_state, FullAlertState::Idle);
        // 断连重连后 98% -> 100% 可再次提醒
        let charging_98 = DeviceReading {
            connected: true,
            quality: crate::device::ReadingQuality::Live,
            battery: Some(Battery {
                percent: Some(98),
                estimated_percent: None,
                charging: Some(true),
                voltage_mv: None,
                approximate: false,
                level: None,
            }),
            ..Default::default()
        };
        let charging_100 = DeviceReading {
            battery: Some(Battery {
                percent: Some(100),
                estimated_percent: None,
                charging: Some(true),
                voltage_mv: None,
                approximate: false,
                level: None,
            }),
            ..charging_98.clone()
        };
        assert!(!full_battery_reading(&charging_98, &mut conn_state));
        assert!(full_battery_reading(&charging_100, &mut conn_state));

        // P2 #3：promote_device_key 同步迁移 taskbar_hidden、device_low_threshold 与通知闸门
        let mut promo_shared = Shared::new(Settings::default());
        let old_key = "0123456789abcdef";
        let new_key = "fedcba9876543210";
        promo_shared.cfg.set_device_in_taskbar(old_key, false);
        promo_shared.cfg.set_device_low_threshold(old_key, Some(30));
        promo_shared.full_alert_state.insert(old_key.into(), FullAlertState::Armed);
        assert!(promo_shared.promote_device_key(old_key, new_key));
        assert!(promo_shared.cfg.device_in_taskbar(old_key));
        assert!(!promo_shared.cfg.device_in_taskbar(new_key));
        assert_eq!(promo_shared.cfg.device_low_threshold(old_key), None);
        assert_eq!(promo_shared.cfg.device_low_threshold(new_key), Some(30));
        assert_eq!(
            promo_shared.full_alert_state.get(new_key),
            Some(&FullAlertState::Armed)
        );

        // 任务栏单设备过滤与自定义标红阈值透传
        let mut cfg = Settings {
            low_battery_threshold: 25,
            ..Default::default()
        };
        let d1 = DeviceReading {
            key: "0123456789abcdef".into(),
            name: "Mouse A".into(),
            family: crate::device::DeviceFamily::Mouse,
            battery: Some(Battery {
                percent: Some(60),
                estimated_percent: None,
                charging: Some(false),
                voltage_mv: None,
                approximate: false,
                level: None,
            }),
            connected: true,
            quality: crate::device::ReadingQuality::Live,
        };
        let d2 = DeviceReading {
            key: "fedcba9876543210".into(),
            name: "Keyboard B".into(),
            family: crate::device::DeviceFamily::Keyboard,
            battery: Some(Battery {
                percent: Some(80),
                estimated_percent: None,
                charging: Some(false),
                voltage_mv: None,
                approximate: false,
                level: None,
            }),
            connected: true,
            quality: crate::device::ReadingQuality::Live,
        };
        let readings = vec![d1, d2];
        cfg.set_device_low_threshold("0123456789abcdef", Some(30));
        let full = taskbar_strip_content(&readings, &cfg).unwrap();
        assert_eq!(full.items.len(), 2);
        assert_eq!(full.items[0].low_threshold, 30);
        assert_eq!(full.items[1].low_threshold, 25);

        cfg.set_device_in_taskbar("0123456789abcdef", false);
        let filtered = taskbar_strip_content(&readings, &cfg).unwrap();
        assert_eq!(filtered.items.len(), 1);
        assert_eq!(filtered.items[0].level.map(|p| p.value), Some(80));

        cfg.set_device_in_taskbar("fedcba9876543210", false);
        assert!(taskbar_strip_content(&readings, &cfg).is_none());

        // 阶段 1 仅电量/当前 DPI 返回时标记 loading=true，阶段 2 完整详情返回后 loading=false
        let mut shared = Shared::new(Settings::default());
        let now = std::time::Instant::now();
        let mut stage1 = snapshot(BackendId::Rapoo, "rapoo:1", 50);
        stage1.dpi.current = Some(800);
        merge_additional_update(&mut shared, BackendId::Rapoo, vec![stage1.clone()].into(), now, Publication::Battery);
        let key = shared.readings[0].key.clone();
        let dpi1 = popup_dpi_states(&shared).remove(&key).unwrap();
        assert!(dpi1.loading);
        assert!(!dpi1.writable);

        let mut stage2 = stage1;
        stage2.dpi.stages = vec![
            crate::device::DpiStage { index: 0, value: 400 },
            crate::device::DpiStage { index: 1, value: 800 },
        ];
        stage2.dpi.stage_writable = true;
        merge_additional_update(&mut shared, BackendId::Rapoo, vec![stage2].into(), now + Duration::from_secs(1), Publication::Detail);
        let dpi2 = popup_dpi_states(&shared).remove(&key).unwrap();
        assert!(!dpi2.loading);
        assert!(dpi2.writable);
        assert_eq!(dpi2.stages.len(), 2);
    }

    #[test]
    fn paint_snapshot_captures_all_fields_in_single_lock_without_deadlock() {
        let shared = Arc::new(Mutex::new(Shared::new(Settings::default())));
        {
            let mut s = lock_shared(&shared);
            s.discovery_pending.insert(BackendId::Logitech);
            s.feedback_unread = 3;
            s.source_busy.insert(BackendId::Logitech);
            s.publish_additional(
                BackendId::Logitech,
                vec![snapshot(BackendId::Logitech, "dev-logi", 82)],
                0,
                1,
            );
        }
        let mut ui = crate::ui::widget::Ui::default();
        ui.selected_device = Some("dev-logi".into());

        let snap = capture_paint_snapshot(&shared, &mut ui);
        assert!(snap.discovery_pending);
        assert_eq!(snap.feedback_unread, 3);
        assert_eq!(snap.readings.len(), 1);
        assert!(snap.record.is_some());
        assert!(!snap.err_text.is_empty());
        // 快照返回后共享锁必须已经释放，否则会再次引发 UI 线程死锁。
        assert!(shared.try_lock().is_ok());
    }
}

mod tray_click_tests {
    use super::tray::{TrayAction::*, TrayClicks, NIN_KEYSELECT, NIN_SELECT};
    use winapi::um::winuser::{
        WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP,
    };

    #[test]
    fn single_click_and_duplicate_select_only_toggle_popup_once() {
        for (first, duplicate) in [(WM_LBUTTONUP, NIN_SELECT), (NIN_SELECT, WM_LBUTTONUP)] {
            let mut clicks = TrayClicks::default();
            assert_eq!(clicks.handle(WM_LBUTTONDOWN, 900, 500, false), None);
            // No timer tick or second event needed to open.
            assert_eq!(clicks.handle(first, 1000, 500, false), Some(Open));
            assert_eq!(clicks.handle(duplicate, 1001, 500, true), None);
            assert_eq!(clicks.handle(duplicate, 1002, 500, true), None);
            assert_eq!(clicks.handle(WM_LBUTTONDBLCLK, 1600, 500, false), None);
        }
    }

    #[test]
    fn double_notification_without_first_local_click_falls_back_to_single() {
        let mut clicks = TrayClicks::default();
        assert_eq!(clicks.handle(WM_LBUTTONDBLCLK, 1000, 500, false), None);
        assert_eq!(clicks.handle(WM_LBUTTONUP, 1010, 500, false), Some(Open));
    }

    #[test]
    fn genuine_double_click_opens_main_once_and_consumes_trailing_releases() {
        let mut clicks = TrayClicks::default();
        assert_eq!(clicks.handle(WM_LBUTTONDOWN, 990, 500, false), None);
        assert_eq!(clicks.handle(WM_LBUTTONUP, 1000, 500, false), Some(Open));
        assert_eq!(clicks.handle(NIN_SELECT, 1002, 500, true), None);
        assert_eq!(clicks.handle(WM_LBUTTONDBLCLK, 1100, 500, true), Some(Main));
        assert_eq!(clicks.handle(WM_LBUTTONDBLCLK, 1101, 500, false), None);
        assert_eq!(clicks.handle(WM_LBUTTONUP, 1110, 500, false), None);
        assert_eq!(clicks.handle(NIN_SELECT, 1111, 500, false), None);
    }

    #[test]
    fn double_click_does_not_reopen_popup_on_release() {
        let mut clicks = TrayClicks::default();
        assert_eq!(clicks.handle(WM_LBUTTONDOWN, 990, 500, true), None);
        assert_eq!(clicks.handle(WM_LBUTTONUP, 1000, 500, false), Some(Close));
        assert_eq!(clicks.handle(WM_LBUTTONDBLCLK, 1100, 500, false), Some(Main));
        assert_eq!(clicks.handle(WM_LBUTTONUP, 1110, 500, false), None);
        assert_eq!(clicks.handle(NIN_SELECT, 1111, 500, false), None);
        assert_eq!(clicks.handle(WM_LBUTTONDOWN, 1290, 500, false), None);
        assert_eq!(clicks.handle(WM_LBUTTONUP, 1300, 500, false), Some(Open));
    }

    #[test]
    fn expired_click_and_cancelled_click_cannot_open_main_window() {
        for cancel in [WM_CONTEXTMENU, WM_RBUTTONUP] {
            let mut clicks = TrayClicks::default();
            assert_eq!(clicks.handle(WM_LBUTTONUP, 1000, 500, false), Some(Open));
            assert_eq!(clicks.handle(WM_LBUTTONDBLCLK, 1600, 500, true), None);
            assert_eq!(clicks.handle(WM_LBUTTONUP, 1700, 500, false), Some(Close));
            assert_eq!(clicks.handle(cancel, 1720, 500, false), Some(Menu));
            assert_eq!(clicks.handle(WM_LBUTTONDBLCLK, 1750, 500, false), None);
        }
    }

    #[test]
    fn popup_open_state_is_captured_before_deactivation() {
        let mut clicks = TrayClicks::default();
        assert_eq!(clicks.handle(WM_LBUTTONDOWN, 900, 500, true), None);
        assert_eq!(clicks.handle(WM_LBUTTONUP, 1000, 500, false), Some(Close));
        assert_eq!(clicks.handle(WM_LBUTTONDOWN, 1010, 500, false), None);
        assert_eq!(clicks.handle(WM_LBUTTONUP, 1020, 500, false), Some(Open));
    }

    #[test]
    fn system_message_timestamp_wrap_keeps_double_click_valid() {
        let mut clicks = TrayClicks::default();
        assert_eq!(clicks.handle(WM_LBUTTONUP, u32::MAX - 20, 500, false), Some(Open));
        assert_eq!(clicks.handle(WM_LBUTTONDBLCLK, 20, 500, true), Some(Main));
    }

    #[test]
    fn hover_does_not_toggle_and_keyboard_or_select_only_events_are_immediate() {
        let mut clicks = TrayClicks::default();
        assert_eq!(clicks.handle(WM_MOUSEMOVE, 10, 5000, false), None);
        assert_eq!(clicks.handle(NIN_SELECT, 20, 5000, false), Some(Open));
        assert_eq!(clicks.handle(WM_MOUSEMOVE, 30, 5000, true), None);
        assert_eq!(clicks.handle(NIN_KEYSELECT, 50, 5000, true), Some(Close));
        assert_eq!(clicks.handle(NIN_KEYSELECT, 60, 5000, false), Some(Open));
        assert_eq!(clicks.handle(NIN_SELECT, 70, 5000, true), Some(Close));
        assert_eq!(clicks.handle(NIN_SELECT, 5071, 5000, false), Some(Open));
    }
}
