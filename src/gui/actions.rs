use super::*;

/// 处理一个 `Act` 时要用到的一堆句柄。
///
/// 打成一个结构而不是给 `handle_act` 传七个参数：这条链上每加一个能力
/// （比如新加一个「打开日志」按钮要 `ShellExecute`），改签名会波及每一处调用。
pub(super) struct UiEnv<'a> {
    pub(super) audio: &'a crate::audio::Controls,
    pub(super) canvas: &'a Canvas,
    pub(super) shared: &'a Arc<Mutex<Shared>>,
    pub(super) signal: &'a Signal,
    pub(super) window: &'a nwg::Window,
    pub(super) tray: &'a TrayCtl,
    pub(super) taskbar: &'a crate::taskbar_widget::TaskbarWidget,
    pub(super) name_dialog: &'a crate::ui::device_name::Dialog,
    pub(super) feedback_dialog: &'a crate::ui::feedback::Dialog,
    pub(super) store: &'a StoreUpdates,
    pub(super) save_settings: &'a dyn Fn(&Settings) -> Result<(), String>,
    pub(super) notifications_supported: fn() -> bool,
}

impl<'a> UiEnv<'a> {
    pub(super) fn basic(&self) -> Option<crate::backends::Snapshot> {
        let key = self.canvas.with_ui(|ui| ui.selected_device.clone())?;
        lock_shared(self.shared).devices.get(&key)?.basic.clone()
    }
    /// 在界面底部浮层显示一条提示，并立刻重画。
    pub(super) fn say(&self, text: impl Into<String>) {
        let t = text.into();
        self.canvas.with_ui_mut(|u| u.set_status(t));
        self.canvas.set_animating(true);
        self.canvas.repaint_now();
    }

    pub(super) fn state(&self) -> Option<proto::State> {
        let s = lock_shared(self.shared);
        let key = self.canvas.with_ui(|u| u.selected_device.clone());
        match key.as_ref().and_then(|k| s.devices.get(k)) {
            Some(d) => d.state.clone(),
            None if key.is_none() => s.ui_state(),
            None => None,
        }
    }

    pub(super) fn cfg(&self) -> Settings {
        lock_shared(self.shared).cfg.clone()
    }

    pub(super) fn set_cfg(&self, f: impl FnOnce(&mut Settings)) -> Result<(), String> {
        let mut shared = lock_shared(self.shared);
        if shared.store_update_pending {
            drop(shared);
            let error = crate::ui::feedback::text("更新准备期间暂时不能修改设置。", "Settings cannot be changed while preparing an update.").to_string();
            self.say(error.clone());
            return Err(error);
        }
        let mut snapshot = shared.cfg.clone();
        f(&mut snapshot);
        if snapshot.shows_tray_battery_device() && snapshot.tray_icon_style != shared.cfg.tray_icon_style {
            snapshot.ensure_tray_device(&shared.readings);
        }
        if let Err(error) = (self.save_settings)(&snapshot) {
            drop(shared);
            let error = crate::trf!("✘ 保存设置失败：{e}", e = error);
            self.say(error.clone());
            return Err(error);
        }
        shared.cfg = snapshot;
        shared.sort_readings();
        let language = shared.cfg.language;
        drop(shared);
        crate::i18n::apply(language);
        Ok(())
    }

    pub(super) fn toggle_multi_tray_device(&self, key: &str) {
        let next = !self.cfg().device_in_tray_multi(key);
        if self.set_cfg(|cfg| cfg.set_device_in_tray_multi(key, next)).is_ok() {
            self.sync_tray();
            self.say(if next {
                crate::ui::feedback::text(
                    "✔ 已在系统托盘独立显示此设备",
                    "✔ Showing a dedicated tray icon for this device",
                )
            } else {
                crate::ui::feedback::text(
                    "✔ 已从系统托盘隐藏此设备",
                    "✔ Hidden from dedicated tray icons",
                )
            });
            self.canvas.repaint_now();
        }
    }

    pub(super) fn pin_tray_device(&self, key: &str, slot: crate::settings::TraySlot) {
        let reading = lock_shared(self.shared).readings.iter().find(|r| r.key == key).cloned();
        let Some(reading) = reading else { return };
        if self.set_cfg(|cfg| {
            cfg.bind_tray_device(slot, &reading);
            if !cfg.tray_icon_style.is_dual() && slot == crate::settings::TraySlot::Primary {
                cfg.tray_icon_style = crate::settings::TrayIconStyle::BatteryNumber;
            }
        }).is_ok() {
            self.sync_tray();
            self.canvas.repaint_now();
        }
    }

    fn sync_tray(&self) {
        let (readings, cfg) = {
            let shared = lock_shared(self.shared);
            (shared.readings.clone(), shared.cfg.clone())
        };
        self.tray.sync(&readings, &cfg);
    }

    pub(super) fn submit(&self, cmd: Cmd) -> bool {
        lock_shared(self.shared).active_key = self.canvas.with_ui(|u| u.selected_device.clone());
        let ok = submit(self.shared, self.signal, cmd);
        if !ok {
            // 以前这里是什么都不说就返回 false —— 用户点了一下，
            // 界面上完全没有变化，只会以为功能坏了。现在至少给一句话。
            self.say(crate::tr!(
                "✘ 上一项设置仍在写入设备，请稍等片刻再试"
            ));
        }
        ok
    }
}

/// 把一个 `Act` 执行掉。
///
/// 界面本地的动作（切页、开弹层）在这里改 `Ui` 并重画；
/// 要写设备的交给后台线程。**这里没有一行写设备的代码** —— 全部转 [`Cmd`]。
pub(super) fn handle_act(a: Act, env: &UiEnv) {
    // 任何新动作都先把上一条提示清掉：否则写完设备的「✔ 已生效」会一直挂着，
    // 用户接着点别的东西时还以为是这次的结果。
    if !matches!(a, Act::None) {
        env.canvas.with_ui_mut(|u| u.clear_status());
    }

    if env.store.busy() && !matches!(a, Act::None | Act::Nav(_) | Act::SettingsSection(_)
        | Act::OpenStore | Act::CancelUpdate | Act::CloseUpdateDialog | Act::DismissUpdate | Act::DismissAutoStartPrompt | Act::SkipOnboarding) {
        env.say(crate::ui::feedback::text("正在准备或安装更新，请稍候。", "An update is being prepared or installed. Please wait."));
        return;
    }

    // 读不到设备时，凡是要读写设备的动作都只回一句话：
    // 控件照常响应点击（有按压反馈），但不进队列、不改任何状态。
    // 以前是整页锁死不登记命中，点了毫无反应，用户只会以为界面坏了。
    if a.needs_device() && env.canvas.with_ui(|u| u.locked) {
        env.say(crate::tr!("✘ 读不到设备：插好接收器，或动一下设备再试"));
        return;
    }

    match a {
        Act::RenameDevice => {
            let key = env.canvas.with_ui(|u| u.selected_device.clone());
            let s = lock_shared(env.shared);
            if let Some(device) = key
                .as_ref()
                .and_then(|key| s.readings.iter().find(|r| &r.key == key))
            {
                let name = s.cfg.device_name(device).to_string();
                let key = device.key.clone();
                let dark = crate::ui::theme::resolve(&s.cfg.theme) == crate::ui::theme::Mode::Dark;
                drop(s);
                env.name_dialog.show(env.window, &key, &name, dark);
            }
        }
        Act::SelectDevice(index) => {
            let key = env.canvas.with_ui(|u| u.device_keys.get(index).cloned());
            if let Some(key) = key {
                env.canvas.with_ui_mut(|u| u.select_device(&key));
                let mut s = lock_shared(env.shared);
                s.active_key = Some(key);
                s.want_full = true;
            }
            env.signal.request_refresh();
            env.canvas.repaint_now();
        }
        Act::ReorderDevice(from, to, revision) => {
            let displayed = env.canvas.with_ui(|ui| {
                (ui.device_list_revision == revision).then(|| ui.device_keys.clone())
            });
            if let Some(displayed) = displayed {
                persist_device_reorder(&mut lock_shared(env.shared), &displayed, from, to);
            }
            env.canvas.with_ui_mut(|ui| {
                ui.device_drag = None;
                ui.hover = None;
                ui.card_hover_anims.clear();
            });
            env.canvas.repaint_now();
        }
        Act::ToggleDeviceTray | Act::SetSecondaryTrayDevice => {
            if let Some(key) = env.canvas.with_ui(|u| u.selected_device.clone()) {
                if a == Act::ToggleDeviceTray && env.cfg().uses_multi_tray_icons() {
                    env.toggle_multi_tray_device(&key);
                } else {
                    let slot = if a == Act::SetSecondaryTrayDevice {
                        crate::settings::TraySlot::Secondary
                    } else {
                        crate::settings::TraySlot::Primary
                    };
                    env.pin_tray_device(&key, slot);
                }
            }
        }
        Act::ToggleDeviceTaskbar => {
            if let Some(key) = env.canvas.with_ui(|u| u.selected_device.clone()) {
                let next = !env.cfg().device_in_taskbar(&key);
                if env.set_cfg(|c| c.set_device_in_taskbar(&key, next)).is_err() {
                    return;
                }
                env.say(if next {
                    crate::ui::feedback::text(
                        "✔ 已在任务栏电量条中显示此设备",
                        "✔ Showing this device in the taskbar strip",
                    )
                } else {
                    crate::ui::feedback::text(
                        "✔ 已从任务栏电量条中隐藏此设备",
                        "✔ Hidden from the taskbar battery strip",
                    )
                });
                env.canvas.repaint_now();
            }
        }
        Act::None => {}

        Act::Nav(p) => {
            env.canvas.with_ui_mut(|u| {
                u.page = p;
                u.initial_route_done = true;
                u.dpi_delete_mode = false;
                u.set_open_drop(None);
            });
            // 切到需要全量数据的页 → 立刻补一次全量读取。
            // 否则第一次进性能页看到的是「还没读到」或者几分钟前的旧值。
            if matches!(p, Page::Perf | Page::Light | Page::Keys) {
                {
                    let mut s = lock_shared(env.shared);
                    s.want_full = true;
                }
                env.signal.request_refresh();
            }
            env.canvas.repaint_now();
        }

        Act::SettingsSection(section) => {
            env.canvas.with_ui_mut(|ui| ui.select_settings_section(section));
            env.canvas.repaint_now();
        }

        Act::SelectCloseChoice(c) => {
            env.canvas.with_ui_mut(|u| u.close_choice = c);
            env.canvas.repaint_now();
        }

        Act::ToggleCloseRemember => {
            env.canvas.with_ui_mut(|u| u.close_remember = !u.close_remember);
            env.canvas.repaint_now();
        }

        Act::CancelCloseDialog => {
            env.canvas.with_ui_mut(|u| u.show_close_dialog = false);
            env.canvas.repaint_now();
        }

        Act::ConfirmCloseDialog => {
            let (choice, remember) = env.canvas.with_ui(|u| (u.close_choice, u.close_remember));
            if remember {
                let mode = if choice == crate::ui::widget::CloseChoice::Minimize {
                    "minimize"
                } else {
                    "quit"
                };
                if env.set_cfg(|c| c.close_mode = mode.to_string()).is_err() { return; }
            }
            env.canvas.with_ui_mut(|u| u.show_close_dialog = false);
            env.canvas.repaint_now();

            if choice == crate::ui::widget::CloseChoice::Minimize {
                let cfg = env.cfg();
                let action = window_close_action("minimize", env.tray.available(),
                    cfg.taskbar_widget_enabled && env.taskbar.host_available());
                if action == WindowCloseAction::Hide {
                    env.window.set_visible(false);
                } else if let Some(hwnd) = env.window.handle.hwnd() {
                    unsafe { win32::ShowWindow(hwnd as _, 6); }
                }
                env.audio.set_active(1, false);
                // 藏起来了，把位图和字体还回去；恢复后首帧自动重建。
                env.canvas.release_render_memory();
            } else {
                env.signal.request_quit();
                nwg::stop_thread_dispatch();
            }
        }

        Act::SetTaskbarPosition(pos) => {
            if env.set_cfg(|c| c.taskbar_widget_position = pos).is_err() {
                return;
            }
            env.say(match pos {
                crate::settings::TaskbarPosition::Left => crate::ui::feedback::text(
                    "✔ 任务栏电量条已切换至左侧",
                    "✔ Taskbar battery strip moved to left",
                ),
                crate::settings::TaskbarPosition::Right => crate::ui::feedback::text(
                    "✔ 任务栏电量条已切换至右侧",
                    "✔ Taskbar battery strip moved to right",
                ),
            });
            env.canvas.repaint_now();
        }

        Act::SetTrayIconStyle(style) => {
            if env.set_cfg(|c| c.tray_icon_style = style).is_err() {
                return;
            }
            env.canvas.with_ui_mut(|u| {
                if u.open_drop().is_some_and(|d| d.tray_slot().is_some() || d == Drop::TaskbarMonitor) {
                    u.set_open_drop(None);
                }
            });
            env.sync_tray();
            env.say(crate::trf!("✔ 托盘图标已切换为{}", style.label()));
        }

        Act::SetTrayMultiIcons(multi) => {
            if env.set_cfg(|c| c.tray_multi_icons = multi).is_err() {
                return;
            }
            env.canvas.with_ui_mut(|u| {
                if u.open_drop().is_some_and(|d| d.tray_slot().is_some()) {
                    u.set_open_drop(None);
                }
            });
            env.sync_tray();
            env.say(if multi {
                crate::tr!("✔ 托盘已切换为多设备平铺")
            } else {
                crate::tr!("✔ 托盘已切换为单设备显示")
            });
            env.canvas.repaint_now();
        }

        Act::SetLowBatteryThreshold(pct) => {
            let clamped = pct.clamp(5, 50);
            if env.set_cfg(|c| c.low_battery_threshold = clamped).is_err() {
                return;
            }
            {
                let mut s = lock_shared(env.shared);
                let cfg = s.cfg.clone();
                s.low_alert_state
                    .retain(|key, _| cfg.device_low_threshold(key).is_some());
            }
            env.say(if crate::i18n::english() {
                format!("✔ Low battery threshold set to {clamped}%")
            } else {
                format!("✔ 低电量提醒阈值已设为 {clamped}%")
            });
            env.canvas.repaint_now();
        }

        Act::SetTheme(idx) => {
            let pref = match idx {
                1 => crate::ui::theme::PREF_LIGHT,
                2 => crate::ui::theme::PREF_DARK,
                _ => crate::ui::theme::PREF_SYSTEM,
            };
            apply_theme_pref(env, pref);
        }

        Act::OpenDrop(d) => {
            env.canvas.with_ui_mut(|u| u.set_open_drop(Some(d)));
            env.canvas.repaint_now();
        }

        Act::CloseDrop => {
            env.canvas.with_ui_mut(|u| u.set_open_drop(None));
            env.canvas.repaint_now();
        }

        Act::SetPaletteTab(tab) => {
            env.canvas.with_ui_mut(|u| u.palette_tab = tab);
            env.canvas.repaint_now();
        }

        Act::SetCustomHue(_d, hue) => {
            env.canvas.with_ui_mut(|u| u.custom_hue = hue);
            env.canvas.repaint_now();
        }

        Act::ToggleAdv(i) => {
            let idx = (i as usize).min(1);
            env.canvas.with_ui_mut(|u| u.adv[idx] = !u.adv[idx]);
            env.canvas.repaint_now();
        }

        Act::PickDrop(d, idx) => pick_drop(env, d, idx),

        Act::Focus(e) => {
            if let Edit::DpiPreset(index) = e {
                if let Some(basic) = env.basic() {
                    let presets = env.cfg().presets_for(&basic.target.key, &basic.dpi);
                    if let Some(value) = presets.values.get(usize::from(index)) {
                        env.canvas.with_ui_mut(|u| u.begin_edit(e, value.to_string()));
                    }
                }
                env.canvas.repaint_now();
                return;
            }
            if let Edit::NewBasicDpiX(_) | Edit::NewBasicDpiY(_) = e {
                if env.basic().is_some_and(|b| b.connected && b.dpi.stage_editable && b.dpi.max_stages > 1) {
                    env.canvas.with_ui_mut(|u| u.begin_edit(e, String::new()));
                }
                env.canvas.repaint_now();
                return;
            }
            if let Edit::BasicDpiX(index) | Edit::BasicDpiY(index) = e {
                if let Some(basic) = env.basic().filter(|b| b.connected && b.dpi.stage_editable) {
                    if let Some(original) = crate::ui::widget::BasicDpiDraft::from_snapshot(&basic,index) {
                        env.canvas.with_ui_mut(|u| {
                            let original = u.basic_dpi_drafts.entry(index).or_insert(original).clone();
                            let value = if matches!(e,Edit::BasicDpiX(_)) {original.stage.value} else {original.y};
                            u.begin_edit(e,value.to_string());
                        });
                    }
                }
                env.canvas.repaint_now();
                return;
            }
            if e == Edit::Dpi(0) {
                if let Some(basic) = env.basic() {
                    if basic.connected && basic.dpi.writable {
                        let init = basic.dpi.current.map(|dpi| dpi.to_string()).unwrap_or_default();
                        env.canvas.with_ui_mut(|ui| ui.begin_edit(e, init));
                        env.canvas.repaint_now();
                    }
                    return;
                }
            }
            // **这里必须自己建草稿**：`Ui::on_press` 命中 `Act::Focus` 时只设
            // `focus`，`edits` 里还是空的。不建草稿的话 `type_char` 找不到槽位
            // 直接返回 `false`，表现是「点进输入框后敲字没反应」。
            let st = env.state();
            // 读不到设备时进编辑态等于让用户改一个编出来的值（800 / 000000），
            // 改完写回设备才知道读的是假的 —— 直接拦住。
            if e.is_device() && !device_known(st.as_ref()) {
                // `on_press` 已经把焦点移过来了，这里要退回去 —— 留着焦点环
                // 用户会以为能输入，敲字却毫无反应。
                env.canvas.with_ui_mut(|u| u.focus = None);
                env.canvas.repaint_now();
                env.say(crate::tr!("✘ 读不到设备：插好接收器，或动一下设备再试"));
                return;
            }
            let init = edit_initial(e, st.as_ref());
            env.canvas.with_ui_mut(|u| u.begin_edit(e, init));
            env.canvas.repaint_now();
        }

        Act::ApplyEdit(e) => apply_edit(env, e),
        Act::UseDpiPreset(value) => {
            if let Some(basic) = env.basic() {
                if let Some(cmd) = dpi_preset_command(&env.cfg(), &basic, value) { env.submit(cmd); }
                else { env.say(crate::tr!("当前连接不支持 DPI 预设写入")); }
            }
        }
        Act::DpiPresetMode(_) | Act::DpiPresetCount(_) => {
            update_dpi_presets(env, a, None);
        }
        Act::BasicDpi(value) => {
            let basic = env.basic();
            if let Some(basic) = basic.filter(|basic| basic.connected && basic.dpi.writable && basic.dpi.values.contains(&value)) {
                drop_draft(env, Edit::Dpi(0));
                env.submit(Cmd::BasicDpi { target: basic.target, dpi: value });
            }
        }
        Act::BasicDpiStage(stage, context) => {
            let basic = env.basic();
            if let Some(basic) = basic.filter(|basic| basic.connected && basic.dpi.stage_writable
                && basic.dpi.stage_context() == Some(context) && basic.dpi.stages.contains(&stage)) {
                env.submit(Cmd::BasicDpiStage { target: basic.target, stage, context });
            }
        }
        Act::ToggleDpiDeleteMode => {
            env.canvas.with_ui_mut(|u| {
                u.dpi_delete_mode = !u.dpi_delete_mode;
            });
            env.canvas.repaint_now();
        }
        Act::BasicDpiStageRemove(stage, context) => {
            if let Some(basic) = env.basic().filter(|b| b.connected && b.dpi.stage_editable
                && b.dpi.max_stages > 1 && b.dpi.stages.len() > 1
                && b.dpi.active_stage != Some(stage.index)
                && b.dpi.stage_context() == Some(context)
                && b.dpi.stages.contains(&stage)) {
                if basic.dpi.stages.len() <= 2 {
                    env.canvas.with_ui_mut(|u| u.dpi_delete_mode = false);
                }
                env.submit(Cmd::BasicDpiStageRemove { target: basic.target, stage, context });
            }
        }
        Act::AddBasicDpiStage => {
            if let Some(basic) = env.basic().filter(|b| b.connected && b.dpi.stage_editable && b.dpi.max_stages > 1) {
                env.canvas.with_ui_mut(|u| {
                    let used = basic.dpi.stages.len() + usize::from(u.new_basic_dpi_count);
                    if used < usize::from(basic.dpi.max_stages) {
                        u.new_basic_dpi_count += 1;
                    }
                });
                env.canvas.repaint_now();
            }
        }
        Act::RemoveNewBasicDpiStage(slot) => {
            env.canvas.with_ui_mut(|u| u.remove_new_basic_dpi(slot));
            env.canvas.repaint_now();
        }
        Act::BasicPollingRate(hz) => {
            if let Some(basic) = env.basic().filter(|b| b.connected && b.polling_rate.writable
                && b.polling_rate.values.contains(&hz)) {
                env.submit(Cmd::BasicPollingRate { target: basic.target, hz });
            }
        }
        Act::BasicSensorMode(mode) => {
            if let Some(basic) = env.basic().filter(|b| b.connected && b.sensor_mode.writable
                && b.sensor_mode.values.contains(&mode)) {
                env.submit(Cmd::BasicSensorMode { target: basic.target, mode });
            }
        }

        Act::SetSlide(s, frac) => {
            // 拖拽中只改「这一帧显示什么」，**不写设备**。
            // 写一轮设备几十毫秒，拖一次会积压几十条命令，滑块会慢半拍。
            env.canvas.with_ui_mut(|u| u.set_live_frac(s, frac));
            if s == Slide::AudioVolume {
                let slot = env.canvas.with_ui(|u| u.audio_slot);
                env.audio.set_volume(slot, (frac.clamp(0.0, 1.0) * 100.0).round() as u8);
            }
            env.canvas.repaint_now();
        }

        Act::CommitSlide(s) => commit_slide(env, s),

        Act::SelectAudio(slot) => {
            env.canvas.with_ui_mut(|u| {
                u.audio_slot = slot;
                u.clear_live_frac(Slide::AudioVolume);
            });
            env.audio.refresh();
            env.canvas.repaint_now();
        }
        Act::ToggleMicrophone => {
            env.audio.toggle_microphone();
            env.canvas.repaint_now();
        }
        Act::OpenSoundSettings => {
            if let Err(error) = crate::audio::open_sound_settings() {
                env.say(format!("✘ {error}"));
            }
        }

        // `on_press` 只把它写进 `pressed_slide`，不需要额外处理。

        Act::Toggle(p) => toggle_pref(env, p),

        // 按键页已经改成 `Drop::ButtonTarget` 真下拉，这条只为穷尽 match 保留。

        Act::Backup => pick_backup_file(env, true),
        Act::Restore => pick_backup_file(env, false),

        Act::OpenHistoryFolder => {
            let p = crate::history::history_path();
            let dir = p.parent().map(|d| d.to_path_buf()).unwrap_or(p);
            open_in_explorer(env, &dir);
        }

        Act::ChangeHistoryPath => pick_save_path(env, SavePathKind::History),
        Act::ChangeSettingsPath => pick_save_path(env, SavePathKind::Settings),
        Act::ResetHistoryPath => reset_custom_path(env, SavePathKind::History),
        Act::ResetSettingsPath => reset_custom_path(env, SavePathKind::Settings),

        Act::OpenLightingSettings => {
            if let Err(e) = crate::dynlight::open_settings() {
                env.say(format!("✘ {e}"));
            }
        }

        // 重新探测 LampArray。这里会真的枚举 HID（约几十毫秒），
        // 但只在用户点按钮时发生，不是每帧，也不会在绘制路径上。
        Act::RefreshLighting => match crate::dynlight::refresh() {
            Some(l) => env.say(crate::trf!(
                "✔ 已识别灯效设备（{} 颗灯珠 · {}）",
                l.lamp_count,
                l.kind_name()
            )),
            None => env.say(crate::tr!("✘ 未发现支持系统动态光效的设备")),
        },

        Act::ClearHistory => {
            let p = crate::history::history_path();
            let q = crate::trf!(
                "确定清空历史记录？\n\n{}\n\n清空后续航估算会重新积累样本。",
                p.display()
            );
            if !ask_confirm(crate::tr!("清空历史记录"), &q) {
                return;
            }
            let gate = lock_shared(env.shared).history_gate.clone();
            let _guard = gate.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(e) = crate::history::clear_device_history() {
                env.say(crate::trf!("✘ 删除失败：{e}", e = e));
                return;
            }
            lock_shared(env.shared).reset_history();
            env.say(crate::tr!("✔ 历史记录已清空"));
        }

        Act::OpenRepo => open_url(env, "https://github.com/youmikk/X-Battery"),
        Act::CheckUpdate => {
            env.store.controller.check();
            env.canvas.repaint_now();
        }
        Act::UpdateNow => {
            if !env.store.view().available || env.store.view().phase.busy() {
                return;
            }
            env.canvas.with_ui_mut(|ui| ui.show_update_dialog = false);
            env.store.controller.update();
            env.canvas.repaint_now();
        }
        Act::ExitToStoreUpdate => {
            if env.store.begin(StorePreparationAction::ExitToStore, env.shared) {
                env.canvas.repaint_now();
            }
        }
        Act::RestartUpdatedApp => {
            if env.store.begin(StorePreparationAction::Restart, env.shared) {
                env.canvas.repaint_now();
            }
        }
        Act::CloseUpdateDialog => {
            env.canvas.with_ui_mut(|ui| ui.show_update_dialog = false);
            env.canvas.repaint_now();
        }
        Act::DismissUpdate => {
            env.canvas.with_ui_mut(|ui| ui.show_update_dialog = false);
            env.store.controller.dismiss();
            env.canvas.repaint_now();
        }
        Act::EnableAutoStartPrompt => {
            if !env.submit(Cmd::AutoStart(true)) {
                env.say(crate::tr!("✘ 当前有其他设置正在处理，开机自启暂未修改，请稍后再试"));
                return;
            }
            let _ = env.set_cfg(|c| c.autostart_prompt_dismissed = true);
            env.canvas.repaint_now();
        }
        Act::DismissAutoStartPrompt => {
            let _ = env.set_cfg(|c| c.autostart_prompt_dismissed = true);
            env.canvas.repaint_now();
        }
        Act::HideNoBatteryFromTaskbar => {
            let keys: Vec<String> = {
                let s = lock_shared(env.shared);
                s.readings
                    .iter()
                    .filter(|r| crate::gui::taskbar_shows_dash(r, &s.cfg))
                    .map(|r| r.key.clone())
                    .collect()
            };
            if keys.is_empty() {
                env.canvas.repaint_now();
                return;
            }
            if env
                .set_cfg(|c| {
                    for key in &keys {
                        c.set_device_in_taskbar(key, false);
                    }
                })
                .is_err()
            {
                return;
            }
            env.say(crate::ui::feedback::text(
                "✔ 已关闭无电量设备的任务栏显示，随时可在设备详情恢复",
                "✔ Hidden no-battery devices from the taskbar; re-enable anytime in device details",
            ));
        }
        Act::DismissNoBatteryTaskbarPrompt => {
            if env.set_cfg(|c| c.no_battery_taskbar_prompt_dismissed = true).is_err() {
                return;
            }
            env.canvas.repaint_now();
        }
        Act::ToggleOnboardingAutoStart => {
            env.canvas.with_ui_mut(|u| u.onboarding.autostart = !u.onboarding.autostart);
            env.canvas.repaint_now();
        }
        Act::ToggleOnboardingMinimize => {
            env.canvas.with_ui_mut(|u| {
                u.onboarding.minimize_on_close = !u.onboarding.minimize_on_close;
            });
            env.canvas.repaint_now();
        }
        Act::ToggleOnboardingTaskbar => {
            env.canvas.with_ui_mut(|u| {
                u.onboarding.taskbar_strip = !u.onboarding.taskbar_strip;
            });
            env.canvas.repaint_now();
        }
        Act::SelectOnboardingTaskbarPos(pos) => {
            env.canvas.with_ui_mut(|u| {
                u.onboarding.taskbar_strip = true;
                u.onboarding.taskbar_position = pos;
            });
            env.canvas.repaint_now();
        }
        Act::SelectOnboardingTrayStyle(style) => {
            env.canvas.with_ui_mut(|u| {
                u.onboarding.tray_style = style;
            });
            env.canvas.repaint_now();
        }
        Act::ApplyOnboarding => {
            let draft = env.canvas.with_ui(|u| u.onboarding);
            if env
                .set_cfg(|c| {
                    c.onboarding_completed = true;
                    c.autostart_prompt_dismissed = true;
                    c.close_mode = if draft.minimize_on_close {
                        "minimize".to_string()
                    } else {
                        "ask".to_string()
                    };
                    c.taskbar_widget_enabled = draft.taskbar_strip;
                    c.taskbar_widget_position = draft.taskbar_position;
                    c.tray_icon_style = draft.tray_style;
                })
                .is_err()
            {
                return;
            }
            env.sync_tray();
            env.canvas.with_ui_mut(|u| u.show_onboarding_dialog = false);
            if draft.autostart {
                if !env.submit(Cmd::AutoStart(true)) {
                    env.say(crate::tr!("✘ 当前有其他设置正在处理，开机自启暂未修改，请稍后再试"));
                }
            } else {
                env.say(crate::tr!("✔ 常用设置已应用"));
            }
            env.canvas.repaint_now();
        }
        Act::SkipOnboarding => {
            let _ = env.set_cfg(|c| {
                c.onboarding_completed = true;
                c.autostart_prompt_dismissed = true;
            });
            env.canvas.with_ui_mut(|u| u.show_onboarding_dialog = false);
            env.canvas.repaint_now();
        }
        Act::CancelUpdate => {
            env.store.cancel();
            env.canvas.repaint_now();
        }
        Act::ReviewStore => open_url(env, crate::store::REVIEW_URL),
        Act::SoftwareFeedback => {
            let dark = crate::ui::theme::resolve(&lock_shared(env.shared).cfg.theme) == crate::ui::theme::Mode::Dark;
            env.feedback_dialog.show_software(env.window, dark);
        }
        Act::DeviceFeedback | Act::FeedbackHistory => {
            let s = lock_shared(env.shared);
            let devices = feedback_candidates(&s);
            let dark = crate::ui::theme::resolve(&s.cfg.theme) == crate::ui::theme::Mode::Dark;
            drop(s);
            env.feedback_dialog.show(env.window, devices, dark, matches!(a, Act::FeedbackHistory));
        }
        Act::RefreshDevices => {
            env.signal.request_refresh();
            env.say(crate::ui::feedback::text(
                "正在重新扫描已连接设备…",
                "Rescanning connected devices…",
            ));
        }

        Act::OpenStore => open_url(env, crate::store::PRODUCT_URL),
    }
}

pub(super) fn apply_theme_pref(env: &UiEnv, pref: &str) {
    let pref = crate::ui::theme::normalize_pref(pref);
    if env.set_cfg(|c| c.theme = pref.to_string()).is_err() { return; }
    let m = crate::ui::theme::resolve(pref);
    let idx = match pref {
        crate::ui::theme::PREF_LIGHT => 1u8,
        crate::ui::theme::PREF_DARK => 2,
        _ => 0,
    };
    env.canvas.with_ui_mut(|u| {
        u.mode = m;
        u.theme_pref = idx;
    });
    if let Some(h) = env.window.handle.hwnd() {
        crate::dwm::refresh_titlebar(h as crate::win32::Handle, m == crate::ui::theme::Mode::Dark);
    }
    env.canvas.repaint_now();
}

/// 色盘选中一个颜色。`slot` 是 `LIGHT_COLOR_SLOT`（灯光）或 0..3（DPI 档位）。
///
/// `idx` 在预设模式下是颜色下标，在色环模式下是打包的 24-bit RGB ——
/// `palette_color` 两种都认。
pub(super) fn pick_palette(env: &UiEnv, slot: u8, idx: usize) {
    let Some(rgb) = crate::ui::palette::palette_color(idx) else {
        return;
    };
    if slot == crate::ui::widget::LIGHT_COLOR_SLOT {
        let st = env.state();
        let mode = st.as_ref().map(|s| s.light_mode).unwrap_or(1);
        // 颜色变了要把草稿清掉：输入框里留着旧色号的话，
        // 用户接着点「应用」会把刚挑的颜色又改回去。
        drop_draft(env, Edit::LightColor);
        env.submit(Cmd::Light {
            mode,
            bright: None,
            rgb: Some(rgb),
            dir: None,
            random: None,
            speed: None,
        });
    } else {
        let i = (slot as usize) & 3;
        // 读不到设备就**不写**：`Cmd::Dpi` 必须给一整套值，拿不到当前 DPI
        // 就只能猜（以前猜 800），猜错就是把用户那一档的 DPI 一起改掉 ——
        // 用户点的是颜色，结果灵敏度变了，这是最糟的一种「顺手改坏」。
        let Some(st) = env.state() else {
            env.say(crate::tr!("✘ 读不到设备，动一下设备再选颜色"));
            return;
        };
        let dpi = st.dpi(i);
        drop_draft(env, Edit::DpiColor(i as u8));
        env.submit(Cmd::Dpi {
            stage: i + 1,
            dpi,
            rgb: Some(rgb),
        });
    }
}

/// 下拉框选中一项。
pub(super) fn pick_drop(env: &UiEnv, d: Drop, idx: usize) {
    // 先关弹层：无论这一项能不能执行，点完都该收起来。
    env.canvas.with_ui_mut(|u| u.set_open_drop(None));

    // 灯光页「方向」借 `LightMode` + 100 当哨兵（`pages.rs:1718`）。
    // **不先分叉的话**会把方向点击当成「选了一个不存在的灯效模式」。
    if d == Drop::LightMode && idx >= 100 {
        let dir = (idx - 100) as u8;
        let st = env.state();
        let mode = st.as_ref().map(|s| s.light_mode).unwrap_or(1);
        env.submit(Cmd::Light {
            mode,
            bright: None,
            rgb: None,
            dir: Some(dir),
            random: None,
            speed: None,
        });
        return;
    }

    // 色盘**必须先于** `option_value` 分叉。
    //
    // 色盘的「值」不是 `option_value` 那套「下标 → 协议值」映射：
    // 预设模式下 `idx` 是 0..36 的颜色下标，要查表换成 RGB；
    // 色环模式下 `idx` 本身就是打包好的 24-bit RGB。
    //
    // 原来这段写在下面 `match d` 里，而 `option_value(Palette, _)` 恒返回
    // `None`（`raw_options` 对 Palette 故意返回空表），于是 `let Some(code)
    // = ... else { return }` 直接把它挡掉了 —— `Drop::Palette` 那一支是
    // **永远走不到的死代码**。表现就是「点颜色完全没反应，弹层还照常关掉」。
    if let Drop::Palette(slot) = d {
        pick_palette(env, slot, idx);
        return;
    }

    if d == Drop::TaskbarMonitor {
        let monitor = env
            .canvas
            .with_ui(|u| u.taskbar_monitor_options.get(idx).cloned());
        if let Some(monitor) = monitor {
            if env
                .set_cfg(|cfg| cfg.taskbar_widget_monitor = monitor.clone())
                .is_err()
            {
                return;
            }
            env.say(match monitor {
                crate::settings::TaskbarMonitor::Primary => crate::ui::feedback::text(
                    "✔ 任务栏电量条已切换至主显示器",
                    "✔ Taskbar strip set to primary display",
                ),
                crate::settings::TaskbarMonitor::All => crate::ui::feedback::text(
                    "✔ 任务栏电量条已切换至全部显示器",
                    "✔ Taskbar strip set to all displays",
                ),
                crate::settings::TaskbarMonitor::Display(_) => crate::ui::feedback::text(
                    "✔ 任务栏电量条已切换至指定副显示器",
                    "✔ Taskbar strip set to selected display",
                ),
            });
            env.canvas.repaint_now();
        }
        return;
    }

    if let Some(slot) = d.tray_slot() {
        let key = env.canvas.with_ui(|u| u.tray_device_keys.get(idx).cloned());
        if let Some(key) = key {
            env.pin_tray_device(&key, slot);
        }
        return;
    }

    let Some(code) = crate::ui::dropdown::option_value(d, idx) else {
        return;
    };

    match d {
        Drop::Language => {
            if let Some(language) = crate::i18n::Language::ALL.get(code) {
                if env.set_cfg(|cfg| cfg.language = *language).is_err() { return; }
                env.canvas.with_ui_mut(|ui| ui.clear_status());
                env.canvas.repaint_now();
            }
        }
        Drop::UiScale => {
            if let Ok(pct) = u16::try_from(code) {
                if crate::settings::UI_SCALE_OPTIONS.contains(&pct) {
                    if env.set_cfg(|cfg| cfg.ui_scale = pct).is_err() { return; }
                    let old_scale = env.canvas.scale();
                    let new_scale = crate::ui::frame::effective_scale(pct);
                    crate::ui::frame::set_ui_scale_pct(pct);
                    env.canvas.set_scale(new_scale);
                    if let Some(hwnd) = env.window.handle.hwnd() {
                        crate::ui::frame::resize_for_scale(hwnd as crate::win32::Handle, old_scale, new_scale);
                    }
                    env.canvas.refit();
                    env.say(if crate::i18n::english() {
                        format!("✔ Interface scale set to {pct}%")
                    } else {
                        format!("✔ 界面缩放已设为 {pct}%")
                    });
                }
            }
        }
        Drop::TrayDevice | Drop::TraySecondary | Drop::TaskbarMonitor => {}
        Drop::TrayKind => {
            if let Some(key) = env.canvas.with_ui(|u| u.selected_device.clone()) {
                if let Some(kind) = crate::tray_prefs::TrayKind::ALL.get(code) {
                    if env.set_cfg(|c| c.device_tray.entry(key).or_default().kind = *kind).is_err() { return; }
                    env.canvas.repaint_now();
                }
            }
        }
        Drop::DeviceLowThreshold => {
            if let Some(key) = env.canvas.with_ui(|u| u.selected_device.clone()) {
                let threshold = (code > 0).then_some((code as u8).clamp(5, 50));
                if env
                    .set_cfg(|c| c.set_device_low_threshold(&key, threshold))
                    .is_err()
                {
                    return;
                }
                lock_shared(env.shared).low_alert_state.remove(&key);
                env.say(match threshold {
                    Some(pct) => {
                        if crate::i18n::english() {
                            format!("✔ Low battery threshold for this device set to {pct}%")
                        } else {
                            format!("✔ 此设备的低电量提醒阈值已设为 {pct}%")
                        }
                    }
                    None => crate::ui::feedback::text(
                        "✔ 此设备的低电量提醒阈值已恢复跟随全局",
                        "✔ Device low battery threshold set to follow global default",
                    )
                    .to_string(),
                });
                env.canvas.repaint_now();
            }
        }
        Drop::Sleep => {
            env.submit(Cmd::Sleep(code as u8));
        }
        Drop::Poll => {
            // 值就是 poll_code（0..3），ops 要的是 Hz。
            pub(super) const HZ: [i32; 4] = [125, 250, 500, 1000];
            if let Some(hz) = HZ.get(code) {
                env.submit(Cmd::Poll(*hz));
            }
        }
        Drop::Stage => {
            // 值是 1 基档位（1..=4），协议也是 1..=4。
            env.submit(Cmd::Stage(code as u8));
        }
        Drop::Debounce => {
            env.submit(Cmd::Debounce(code as u8));
        }
        Drop::Lod => {
            env.submit(Cmd::Lod(code as u8));
        }
        Drop::LightMode => {
            let st = env.state();
            let bright = st.as_ref().map(|s| s.light_bright);
            let rgb = st.as_ref().map(|s| s.light_rgb);
            env.submit(Cmd::Light {
                mode: code as u8,
                bright,
                rgb,
                dir: None,
                random: None,
                speed: None,
            });
        }
        Drop::Refresh => {
            if env.set_cfg(|c| c.refresh_interval_sec = code as u64).is_err() { return; }
            env.signal
                .interval_ms
                .store((code as u64).saturating_mul(1000), Ordering::Relaxed);
            env.signal.request_refresh();
            env.say(crate::trf!("✔ 刷新间隔改为 {code} 秒", code = code));
        }
        Drop::CacheTtl => {
            if env.set_cfg(|c| c.cache_ttl_sec = code as u64).is_err() { return; }
            env.say(crate::trf!(
                "✔ 缓存有效期改为 {}",
                if code == 0 {
                    crate::tr!("不缓存（每次实时读取）").to_string()
                } else {
                    crate::trf!("{code} 秒", code = code)
                }
            ));
        }
        Drop::ButtonTarget(slot) => {
            let dst = code as u16;
            let slot = (slot as usize) & 7;
            // 绑成 `0000` 以后鼠标上那个键就彻底失效了，必须二次确认。
            let confirmed = if dst == 0 {
                let name = crate::i18n::translate(proto::BUTTON_NAME[slot]);
                ask_confirm(
                    crate::tr!("停用鼠标按键"),
                    &crate::trf!("确定停用「{name}」吗？\n\n停用后该按键会暂时屏蔽操作，之后随时可以恢复或还原备份。", name = name),
                )
            } else {
                true
            };
            if !confirmed {
                return;
            }
            env.submit(Cmd::Button {
                slot,
                dst,
                confirmed,
            });
        }
        Drop::Palette(_) => {
            // 已在函数开头分叉处理（见那里的注释），这里只为让 match 穷尽。
            unreachable!("Palette 在 option_value 之前已分叉")
        }
        Drop::CloseMode => {
            let mode = match idx {
                1 => "minimize",
                2 => "quit",
                _ => "ask",
            };
            if env.set_cfg(|c| c.close_mode = mode.to_string()).is_err() {}
        }
    }
}

pub(super) fn update_dpi_presets(env: &UiEnv, action: Act, value: Option<u16>) {
    let Some(basic) = env.basic() else { return; };
    let key = basic.target.key.clone();
    let mut shared = lock_shared(env.shared);
    let mut cfg = shared.cfg.clone();
    let mut presets = cfg.presets_for(&key, &basic.dpi);
    let changed = match action {
        Act::DpiPresetMode(enabled) => {
            if enabled && basic.dpi.write_effect.is_none() { false }
            else { presets.enabled = enabled; true }
        }
        Act::DpiPresetCount(count) => presets.set_count(usize::from(count), &basic.dpi),
        Act::ApplyEdit(Edit::DpiPreset(index)) => value.is_some_and(|v| presets.edit(usize::from(index), v, &basic.dpi)),
        _ => false,
    };
    if !changed || !presets.valid() {
        drop(shared);
        env.say(crate::tr!("预设需使用设备支持的 DPI，不能重复，可设置 1～4 档"));
        return;
    }
    cfg.dpi_presets.insert(key, presets);
    if let Err(error) = settings::save(&cfg) {
        drop(shared);
        env.say(crate::trf!("✘ 保存设置失败：{e}", e = error));
        return;
    }
    shared.cfg = cfg;
    drop(shared);
    env.canvas.with_ui_mut(|u| {
        for index in 0..crate::device::MAX_DPI_PRESETS as u8 { u.drop_edit(Edit::DpiPreset(index)); }
    });
    env.canvas.repaint_now();
}

/// 「应用」按钮：读草稿 → 校验 → 提交。
pub(super) fn apply_edit(env: &UiEnv, e: Edit) {
    if let Edit::DpiPreset(index) = e {
        let Some(text) = env.canvas.with_ui(|u| u.edit_text(e).map(str::to_string)) else {return;};
        let value = text.trim().parse::<u16>().ok();
        update_dpi_presets(env, Act::ApplyEdit(Edit::DpiPreset(index)), value);
        return;
    }
    if let Edit::NewBasicDpiX(slot) | Edit::NewBasicDpiY(slot) = e {
        if let Some(basic) = env.basic().filter(|b| b.connected && b.dpi.stage_editable && b.dpi.max_stages > 1) {
            if let Some(context) = basic.dpi.stage_context() {
                let (raw_x, raw_y) = env.canvas.with_ui(|u| (
                    u.edit_text(Edit::NewBasicDpiX(slot)).unwrap_or("").trim().to_string(),
                    u.edit_text(Edit::NewBasicDpiY(slot)).unwrap_or("").trim().to_string(),
                ));
                let parsed = match (raw_x.is_empty(), raw_y.is_empty()) {
                    (false, true) => raw_x.parse::<u16>().ok().map(|v| (v, v)),
                    (true, false) => raw_y.parse::<u16>().ok().map(|v| (v, v)),
                    (false, false) => raw_x.parse::<u16>().ok().zip(raw_y.parse::<u16>().ok()),
                    (true, true) => None,
                };
                if let Some((x, y)) = parsed.filter(|(x, y)| basic.dpi.values.contains(x) && basic.dpi.values.contains(y)) {
                    if env.submit(Cmd::BasicDpiStageAdd { target: basic.target, context, x, y }) {
                        env.canvas.with_ui_mut(|u| u.remove_new_basic_dpi(slot));
                    }
                    return;
                }
            }
        }
        env.say(crate::tr!("DPI 不在设备报告的可用范围内"));
        return;
    }
    if let Edit::BasicDpiX(index) | Edit::BasicDpiY(index) = e {
        if let Some(basic) = env.basic().filter(|b| b.connected && b.dpi.stage_editable) {
            let current = crate::ui::widget::BasicDpiDraft::from_snapshot(&basic,index);
            let original = env.canvas.with_ui(|u|u.basic_dpi_drafts.get(&index).cloned()).or_else(||current.clone());
            if original != current {
                drop_draft(env,Edit::BasicDpiX(index)); drop_draft(env,Edit::BasicDpiY(index));
                env.canvas.with_ui_mut(|u| {u.basic_dpi_drafts.remove(&index);});
                env.say(crate::i18n::translate("设备档位或配置已变化，请刷新后重试"));
                return;
            }
            if let Some(original) = original {
                let (stage,context,current_y) = (original.stage,original.context,original.y);
                let draft = |edit, value: u16| env.canvas.with_ui(|u| u.edit_text(edit)
                    .map(|s| s.trim().parse::<u16>().ok()).unwrap_or(Some(value)));
                if let (Some(x),Some(y)) = (draft(Edit::BasicDpiX(index),stage.value),draft(Edit::BasicDpiY(index),current_y)) {
                    if basic.dpi.values.contains(&x) && basic.dpi.values.contains(&y) {
                        env.submit(Cmd::BasicDpiEdit { target: basic.target, stage, context, expected_y: current_y, x, y });
                        drop_draft(env,Edit::BasicDpiX(index)); drop_draft(env,Edit::BasicDpiY(index));
                        env.canvas.with_ui_mut(|u| {u.basic_dpi_drafts.remove(&index);});
                        return;
                    }
                }
            }
        }
        env.say(crate::tr!("DPI 不在设备报告的可用范围内"));
        return;
    }
    if e == Edit::Dpi(0) {
        if let Some(basic) = env.basic() {
            let text = env.canvas.with_ui(|ui| ui.edit_text(e).map(str::to_string));
            let dpi = text.as_deref().and_then(|text| text.trim().parse::<u16>().ok());
            if let Some(dpi) = dpi.filter(|dpi| basic.connected && basic.dpi.writable && basic.dpi.values.contains(dpi)) {
                env.submit(Cmd::BasicDpi { target: basic.target, dpi });
                drop_draft(env, e);
            } else { env.say(crate::tr!("DPI 不在设备报告的可用范围内")); }
            return;
        }
    }
    let st = env.state();

    match e {
        Edit::BasicDpiX(_) | Edit::BasicDpiY(_) | Edit::NewBasicDpiX(_) | Edit::NewBasicDpiY(_) | Edit::DpiPreset(_) => (),
        Edit::LowWarn => {
            let txt = env.canvas.with_ui(|u| u.edit_text(e).map(str::to_string));
            let Some(v) = txt.as_deref().and_then(parse_num) else {
                env.say(crate::tr!("✘ 请输入 0–100 的整数"));
                return;
            };
            if !(0..=100).contains(&v) {
                env.say(crate::tr!("✘ 低电量阈值必须在 0–100 之间"));
                return;
            }
            drop_draft(env, e);
            env.submit(Cmd::LowBatt(v as u8));
        }

        Edit::Dpi(i) | Edit::DpiColor(i) => {
            let i = (i as usize) & 3;
            let dpi_txt = env.canvas.with_ui(|u| u.edit_text(Edit::Dpi(i as u8)).map(str::to_string));
            let col_txt =
                env.canvas.with_ui(|u| u.edit_text(Edit::DpiColor(i as u8)).map(str::to_string));

            // 用户没填的那一半要沿用设备当前值。设备读不到时**不能**编一个
            // 800 DPI / 纯黑出来写回去 —— 那会把用户那一档 DPI 和指示灯颜色
            // 一起改掉，而界面上看不出发生过什么。
            let typed_dpi = dpi_txt.as_deref().and_then(parse_num);
            let typed_rgb = match col_txt.as_deref() {
                Some(t) if !t.trim().is_empty() => Some(t.to_string()),
                _ => None,
            };
            if st.is_none() && (typed_dpi.is_none() || typed_rgb.is_none()) {
                env.say(crate::tr!("✘ 读不到设备，动一下设备再改"));
                return;
            }

            let dpi = match typed_dpi {
                Some(v) if (proto::DPI_MIN as i64..=proto::DPI_MAX as i64).contains(&v) => v as i32,
                Some(_) => {
                    env.say(crate::trf!(
                        "✘ DPI 必须在 {}–{} 之间（步进 {}）",
                        proto::DPI_MIN,
                        proto::DPI_MAX,
                        proto::DPI_STEP
                    ));
                    return;
                }
                None => st.as_ref().map(|s| s.dpi(i)).unwrap_or(proto::DPI_MIN),
            };

            let rgb = match typed_rgb.as_deref() {
                Some(t) => match parse_color(t) {
                    Ok(Some(c)) => c,
                    Ok(None) => st.as_ref().map(|s| s.rgb[i]).unwrap_or([0, 0, 0]),
                    Err(msg) => {
                        env.say(format!("✘ {msg}"));
                        return;
                    }
                },
                None => st.as_ref().map(|s| s.rgb[i]).unwrap_or([0, 0, 0]),
            };

            drop_draft(env, Edit::Dpi(i as u8));
            drop_draft(env, Edit::DpiColor(i as u8));
            env.submit(Cmd::Dpi {
                stage: i + 1,
                dpi,
                rgb: Some(rgb),
            });
        }

        Edit::LightColor => {
            let txt = env.canvas.with_ui(|u| u.edit_text(e).map(str::to_string));
            let cur = st.as_ref().map(|s| s.light_rgb).unwrap_or([0, 0, 0]);
            let rgb = match txt.as_deref() {
                Some(t) if !t.trim().is_empty() => match parse_color(t) {
                    Ok(Some(c)) => c,
                    Ok(None) => cur,
                    Err(msg) => {
                        env.say(format!("✘ {msg}"));
                        return;
                    }
                },
                _ => {
                    env.say(crate::tr!("✘ 请输入形如 ff1929 的颜色"));
                    return;
                }
            };
            let mode = st.as_ref().map(|s| s.light_mode).unwrap_or(1);
            drop_draft(env, e);
            env.submit(Cmd::Light {
                mode,
                bright: None,
                rgb: Some(rgb),
                dir: None,
                random: None,
                speed: None,
            });
        }

    }
}

pub(super) fn drop_draft(env: &UiEnv, e: Edit) {
    env.canvas.with_ui_mut(|u| u.drop_edit(e));
}

/// 松开滑块：把最终值写进设备。
///
/// 只有这一处会写 —— 拖动过程中的几十个 `SetSlide` 只改显示。
pub(super) fn commit_slide(env: &UiEnv, s: Slide) {
    let frac = env.canvas.with_ui(|u| u.live_frac(s));
    match s {
        Slide::Tune => {
            let f = frac.unwrap_or(0.5);
            // 滑块映射 −20..20（步进 5），与 `pages.rs` 的 `(val+20)/40` 对称。
            let raw = (f * 40.0 - 20.0).round() as i16;
            let v = (raw / 5).clamp(-4, 4) * 5;
            env.canvas.with_ui_mut(|u| u.clear_live_frac(s));
            env.submit(Cmd::Tuning(v));
        }
        Slide::AudioVolume => {
            env.canvas.with_ui_mut(|u| u.clear_live_frac(s));
            env.canvas.repaint_now();
        }
    }
}

/// 开关类选项。
pub(super) fn toggle_pref(env: &UiEnv, p: Pref) {
    let st = env.state();
    match p {
        Pref::TaskbarWidget => {
            let on = !env.cfg().taskbar_widget_enabled;
            if env.set_cfg(|c| c.taskbar_widget_enabled = on).is_err() { return; }
            if !on {
                env.canvas.with_ui_mut(|u| {
                    if u.open_drop() == Some(Drop::TaskbarMonitor) {
                        u.set_open_drop(None);
                    }
                });
            }
            if !on && !env.tray.available() {
                env.window.set_visible(true);
            }
            env.say(crate::trf!(
                "✔ 任务栏电量条已{}",
                if on {
                    crate::tr!("开启")
                } else {
                    crate::tr!("关闭")
                }
            ));
        }
        Pref::TaskbarHideNoBattery => {
            let on = !env.cfg().taskbar_hide_no_battery;
            if env.set_cfg(|c| c.taskbar_hide_no_battery = on).is_err() { return; }
            env.say(if on {
                crate::ui::feedback::text(
                    "✔ 任务栏已开启自动隐藏无电量设备",
                    "✔ Taskbar now hides devices without battery readings",
                )
            } else {
                crate::ui::feedback::text(
                    "✔ 任务栏已关闭自动隐藏无电量设备",
                    "✔ Taskbar now shows devices without battery readings",
                )
            });
        }
        Pref::LowBatteryNotify => {
            if !(env.notifications_supported)() {
                return;
            }
            let on = !env.cfg().notify_low_battery;
            if env.set_cfg(|c| c.notify_low_battery = on).is_err() { return; }
            env.say(crate::trf!(
                "✔ 低电量系统通知已{}",
                if on {
                    crate::tr!("开启")
                } else {
                    crate::tr!("关闭")
                }
            ));
        }
        Pref::FullBatteryNotify => {
            if !(env.notifications_supported)() {
                return;
            }
            let on = !env.cfg().notify_full_battery;
            if env.set_cfg(|c| c.notify_full_battery = on).is_err() { return; }
            env.say(if crate::i18n::english() {
                if on {
                    "✔ Full battery notification enabled"
                } else {
                    "✔ Full battery notification disabled"
                }
            } else if on {
                "✔ 充满电系统通知已开启"
            } else {
                "✔ 充满电系统通知已关闭"
            });
        }
        Pref::AutoCheckUpdates => {
            let on = !env.cfg().auto_check_updates;
            if env.set_cfg(|c| c.auto_check_updates = on).is_err() { return; }
            env.say(if crate::i18n::english() {
                if on {
                    "✔ Automatic update checks enabled"
                } else {
                    "✔ Automatic update checks disabled"
                }
            } else if on {
                "✔ 自动检查更新已开启"
            } else {
                "✔ 自动检查更新已关闭"
            });
        }
        Pref::UpdateNotify => {
            let on = !env.cfg().notify_updates;
            if env.set_cfg(|c| c.notify_updates = on).is_err() { return; }
            env.say(if crate::i18n::english() {
                if on {
                    "✔ Update notifications enabled"
                } else {
                    "✔ Update notifications disabled"
                }
            } else if on {
                "✔ 更新通知提醒已开启"
            } else {
                "✔ 更新通知提醒已关闭"
            });
        }
        Pref::AutoStart => {
            let on = lock_shared(env.shared).autostart_on();
            if !env.submit(Cmd::AutoStart(!on)) {
                env.say(crate::tr!("✘ 当前有其他设置正在处理，开机自启暂未修改，请稍后再试"));
            } else if !env.cfg().autostart_prompt_dismissed {
                let _ = env.set_cfg(|c| c.autostart_prompt_dismissed = true);
            }
        }
        Pref::BatteryHistory => {
            let on = !env.cfg().battery_history_enabled;
            if env.set_cfg(|c| c.battery_history_enabled = on).is_err() {
                return;
            }
            {
                let mut s = lock_shared(env.shared);
                if on {
                    s.reload_history();
                } else {
                    s.pause_history();
                }
            }
            env.say(if on {
                crate::ui::feedback::text(
                    "✔ 已开启电量历史记录",
                    "✔ Battery history recording enabled",
                )
            } else {
                crate::ui::feedback::text(
                    "✔ 已关闭电量历史记录（不再写入新采样）",
                    "✔ Battery history recording disabled",
                )
            });
        }
        Pref::FullEffect => {
            let cur = st.as_ref().map(|s| s.full_effect != 0).unwrap_or(true);
            env.submit(Cmd::FullEffect(if cur { 0 } else { 1 }));
        }
        Pref::AngleSnap => {
            let cur = st.as_ref().map(|s| s.angle_snap).unwrap_or(0);
            env.submit(Cmd::Snap(if cur == 0 { 1 } else { 0 }));
        }
    }
}

/// 打开文件对话框，然后把备份/还原交给后台线程。
///
/// 对话框本身必须在 GUI 线程上跑（它自己会跑一个嵌套消息循环），但**读写设备
/// 不能**在这里做：备份要读 17 帧，约 590ms，冻结窗口这么久用户会以为卡死。
pub(super) fn pick_backup_file(env: &UiEnv, save: bool) {
    let mut fd = nwg::FileDialog::default();
    let (title, action) = if save {
        (crate::tr!("选择备份保存位置"), nwg::FileDialogAction::Save)
    } else {
        (
            crate::tr!("选择要还原的备份文件"),
            nwg::FileDialogAction::Open,
        )
    };
    let folder = crate::paths::backup_dir().to_string_lossy().into_owned();
    if let Err(e) = nwg::FileDialog::builder()
        .title(title)
        .action(action)
        .filters(crate::tr!("X-Battery 备份(*.txt)|所有文件(*.*)"))
        .default_folder(folder)
        .build(&mut fd)
    {
        env.say(crate::trf!("✘ 打开文件对话框失败：{e}", e = e));
        return;
    }
    if !fd.run(Some(env.window)) {
        return;
    }
    let Ok(item) = fd.get_selected_item() else {
        env.say(crate::tr!("✘ 未读取到所选文件"));
        return;
    };
    let path = PathBuf::from(item);
    let cmd = if save {
        Cmd::Backup(path)
    } else {
        Cmd::Restore(path)
    };
    if !env.submit(cmd) {
        env.say(crate::tr!("✘ 当前有其他设置正在处理，请稍后再试"));
    }
}

/// 用系统 shell 打开一个文件夹（`explorer.exe` 的 spawn 在部分受限环境下
/// 返回 Ok 但窗口并不出现，`ShellExecuteW` 走的是真正的 shell 激活，可靠）。
pub(super) fn open_in_explorer(env: &UiEnv, dir: &std::path::Path) {
    let directory = match crate::paths::directory_for_shell(dir) {
        Ok(directory) => directory,
        Err(error) => {
            env.say(format!("✘ {error}"));
            return;
        }
    };
    if let Err(e) = crate::dynlight::shell_open(&directory.to_string_lossy()) {
        env.say(crate::trf!("✘ 打不开文件夹：{e}", e = e));
    }
}

/// 用默认浏览器打开一个 http(s) 链接（「关于」里的仓库 / 商店页）。
pub(super) fn open_url(env: &UiEnv, url: &str) {
    if let Err(e) = crate::dynlight::shell_open(url) {
        env.say(crate::trf!("✘ 打不开链接：{e}", e = e));
    }
}

/// 设置页里「更改保存位置」的两类目标。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SavePathKind {
    History,
    Settings,
}

impl SavePathKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            SavePathKind::History => crate::tr!("历史文件"),
            SavePathKind::Settings => crate::tr!("设置文件"),
        }
    }
    pub(super) fn current(self) -> std::path::PathBuf {
        match self {
            SavePathKind::History => crate::history::history_path(),
            SavePathKind::Settings => crate::paths::settings_file(),
        }
    }
    pub(super) fn filters(self) -> &'static str {
        match self {
            SavePathKind::History => crate::tr!("历史记录(*.tsv)|所有文件(*.*)"),
            SavePathKind::Settings => crate::tr!("配置文件(*.ini)|所有文件(*.*)"),
        }
    }
}

/// 让用户选一个新的保存位置，并把旧数据搬过去。
pub(super) fn pick_save_path(env: &UiEnv, kind: SavePathKind) {
    let mut fd = nwg::FileDialog::default();
    let old = kind.current();
    let default_folder = old
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Err(e) = nwg::FileDialog::builder()
        .title(crate::trf!("选择{}的保存位置", kind.label()))
        .action(nwg::FileDialogAction::Save)
        .filters(kind.filters())
        .default_folder(default_folder)
        .build(&mut fd)
    {
        env.say(crate::trf!("✘ 打开文件对话框失败：{e}", e = e));
        return;
    }
    if !fd.run(Some(env.window)) {
        return;
    }
    let Ok(item) = fd.get_selected_item() else {
        env.say(crate::tr!("✘ 未读取到所选路径"));
        return;
    };
    let new_path = std::path::PathBuf::from(item);
    if new_path == old {
        env.say(crate::tr!("保存位置与当前相同"));
        return;
    }
    let gate = lock_shared(env.shared).history_gate.clone();
    let _guard = (kind == SavePathKind::History).then(|| gate.lock().unwrap_or_else(|e| e.into_inner()));
    let res = match kind {
        SavePathKind::History => crate::history::set_custom_history_path(Some(new_path.clone())),
        SavePathKind::Settings => {
            let current = lock_shared(env.shared).cfg.clone();
            crate::settings::relocate(&current, Some(new_path.clone()))
        }
    };
    match res {
        Ok(()) => {
            if kind == SavePathKind::History { lock_shared(env.shared).reload_history(); }
            env.say(crate::trf!(
                "✔ {}已改到 {}",
                kind.label(),
                new_path.display()
            ));
            env.signal.request_refresh();
            env.canvas.repaint_now();
        }
        Err(e) => env.say(format!("✘ {e}")),
    }
}

/// 恢复默认保存位置。
pub(super) fn reset_custom_path(env: &UiEnv, kind: SavePathKind) {
    let gate = lock_shared(env.shared).history_gate.clone();
    let _guard = (kind == SavePathKind::History).then(|| gate.lock().unwrap_or_else(|e| e.into_inner()));
    let res = match kind {
        SavePathKind::History => crate::history::set_custom_history_path(None),
        SavePathKind::Settings => {
            let current = lock_shared(env.shared).cfg.clone();
            crate::settings::relocate(&current, None)
        }
    };
    match res {
        Ok(()) => {
            if kind == SavePathKind::History { lock_shared(env.shared).reload_history(); }
            env.say(crate::trf!("✔ {}已恢复默认位置", kind.label()));
            env.signal.request_refresh();
            env.canvas.repaint_now();
        }
        Err(e) => env.say(format!("✘ {e}")),
    }
}

/// 输入框的初始文本。**必须和 `pages.rs` 里 `unwrap_or_else` 显示的值逐字一致**，
/// 否则点进输入框的一瞬间数字会跳一下。
/// 设备状态是不是真的读到了（占位值不算）。
pub(super) fn device_known(st: Option<&proto::State>) -> bool {
    st.is_some_and(|s| !crate::ui::pages::placeholder_state(s))
}

/// 进编辑态时的草稿初值。
///
/// 读不到设备时返回空串 —— 编一个 800 / 000000 出来，用户会以为那就是设备
/// 当前值，改完写回设备才发现读的是假的。
pub(super) fn edit_initial(e: Edit, st: Option<&proto::State>) -> String {
    let known = st.filter(|s| !crate::ui::pages::placeholder_state(s));
    let hex = |c: [u8; 3]| format!("{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
    match e {
        Edit::BasicDpiX(_) | Edit::BasicDpiY(_) | Edit::NewBasicDpiX(_) | Edit::NewBasicDpiY(_) | Edit::DpiPreset(_) => String::new(),
        Edit::LowWarn => known.map(|s| s.low_warn.to_string()).unwrap_or_default(),
        Edit::Dpi(i) => known
            .map(|s| s.dpi((i as usize) & 3).to_string())
            .unwrap_or_default(),
        Edit::DpiColor(i) => known.map(|s| hex(s.rgb[(i as usize) & 3])).unwrap_or_default(),
        Edit::LightColor => known.map(|s| hex(s.light_rgb)).unwrap_or_default(),
    }
}
