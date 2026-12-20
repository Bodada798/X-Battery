use super::*;

/// 托盘图标回调消息号。`WM_APP + 100`，避开 nwg 自己用的那些。
pub(super) const TRAY_CALLBACK_MSG: u32 = 0x8000 + 100;
/// Taskbar-adjacent strip callback. It routes into the same quick-view popup.
pub(super) const TASKBAR_CALLBACK_MSG: u32 = 0x8000 + 101;

// Shell 可能同时发送 WM_LBUTTONUP 和 NIN_SELECT，仅执行第一次通知。
pub(super) const NIN_SELECT: u32 = 0x0400;
pub(super) const NIN_KEYSELECT: u32 = 0x0401;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TrayAction {
    Open,
    Close,
    Main,
    Menu,
}

#[derive(Clone, Copy, Default)]
pub(super) struct TrayClicks {
    pressed_was_open: Option<bool>,
    last_release: Option<u32>,
    suppress_release: bool,
}

impl TrayClicks {
    /// 首次松开马上切换面板。只记录时间戳来识别重复通知和随后的双击。
    pub(super) fn handle(
        &mut self,
        event: u32,
        timestamp: u32,
        interval: u32,
        was_open: bool,
    ) -> Option<TrayAction> {
        use winapi::um::winuser::{
            WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONUP,
        };
        let recent = self.last_release.is_some_and(|t| timestamp.wrapping_sub(t) <= interval);
        let toggle = |open| if open { TrayAction::Close } else { TrayAction::Open };
        match event {
            WM_LBUTTONDOWN => {
                self.pressed_was_open = Some(was_open);
                self.suppress_release = false;
                None
            }
            WM_LBUTTONUP | NIN_SELECT => {
                if self.suppress_release || (self.pressed_was_open.is_none() && recent) {
                    return None;
                }
                self.last_release = Some(timestamp);
                Some(toggle(self.pressed_was_open.take().unwrap_or(was_open)))
            }
            WM_LBUTTONDBLCLK if !self.suppress_release => {
                self.last_release = None;
                if recent {
                    self.pressed_was_open = None;
                    self.suppress_release = true;
                    Some(TrayAction::Main)
                } else {
                    // 只有来自这个托盘图标的连续点击才打开主窗口。
                    self.pressed_was_open = Some(was_open);
                    None
                }
            }
            NIN_KEYSELECT => {
                *self = Self::default();
                Some(toggle(was_open))
            }
            WM_RBUTTONUP | WM_CONTEXTMENU => {
                *self = Self::default();
                Some(TrayAction::Menu)
            }
            _ => None,
        }
    }
}

/// 自己管的托盘图标。
///
/// 为什么不用 nwg 的 `TrayNotification`：它不暴露 `guidItem`，而托盘图标的
/// 显示/折叠状态 Windows 是按 **exe 路径** 记的 —— MSIX 每次更新换目录，
/// 系统就当成新程序，又折叠回溢出区（用户报的「更新之后托盘又被折叠」）。
/// 注册固定 GUID 后系统按 GUID 记，跨版本保持用户的选择。
/// 托盘诊断日志：只在异常路径写一行，正常时一个字节都不写。
///
/// 用户报「没有托盘」时我们这边复现不了 —— Win11 的 shell 会自己清理残留项，
/// 只有 Win10 才会因为幽灵 GUID 一直拒绝 `NIM_ADD`。把每次添加的落点记下来，
/// 让用户发一个文件就能定位，不用靠猜。
pub(super) fn tray_log(line: &str) {
    let Some(dir) = crate::paths::settings_file().parent().map(|p| p.to_path_buf()) else {
        return;
    };
    let path = dir.join("tray.log");
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<&str> = old.lines().collect();
    // 只留最近 20 行，避免一个长期开着的程序把日志写成大文件。
    if lines.len() >= 20 {
        lines.drain(..lines.len() - 19);
    }
    let mut text = lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    text.push_str(&format!("{secs} {line}\n"));
    let _ = crate::paths::write_atomic(&path, text.as_bytes());
}

pub(super) struct TrayCtl {
    pub(super) hwnd: win32::Handle,
    pub(super) enabled: Cell<bool>,
    pub(super) entries: std::cell::RefCell<Vec<TrayEntry>>,
}

pub(super) struct TrayEntry {
    pub(super) present: bool,
    pub(super) key: String,
    pub(super) slot: u8,
    pub(super) id: win32::TrayId,
    pub(super) icon: win32::Handle,
    pub(super) signature: String,
    pub(super) tip: String,
}

fn number_reading<'a>(reading: Option<&'a crate::device::DeviceReading>, cfg: &Settings)
    -> Option<&'a crate::device::DeviceReading> {
    reading.filter(|r| cfg.tray_icon_style == crate::settings::TrayIconStyle::BatteryNumber
        && r.display_percent().is_some())
}

fn base_slot() -> u8 {
    // 测试与 mock 预览使用独立 GUID 槽位段，避免覆盖真实应用在系统托盘的位置记忆。
    if cfg!(test) {
        240
    } else if crate::mock::enabled() {
        128
    } else {
        0
    }
}

fn device_tooltip(
    reading: Option<&crate::device::DeviceReading>,
    cfg: &Settings,
    readings: &[crate::device::DeviceReading],
) -> String {
    reading
        .map(|r| {
            format!(
                "{} · {}{}",
                cfg.device_name(r),
                r.battery
                    .as_ref()
                    .and_then(|battery| battery.display_percent())
                    .map(|level| level.label(true))
                    .or_else(|| r.coarse_level().map(|level| crate::i18n::battery_level(level).to_string()))
                    .unwrap_or_else(|| crate::tr!("电量未知").to_string()),
                if r.is_discovering() {
                    crate::ui::feedback::text("（正在确认连接与电量）", " (checking connection and battery)")
                } else if !r.connected {
                    crate::tr!("（上次记录，未连接）")
                } else if r.quality == crate::device::ReadingQuality::Cached {
                    crate::tr!("（上次记录，等待更新）")
                } else if r.quality == crate::device::ReadingQuality::Stale {
                    crate::tr!("（上次记录已过期）")
                } else if r.is_charging() {
                    crate::tr!("（充电中）")
                } else {
                    ""
                }
            )
        })
        .unwrap_or_else(|| {
            if !cfg.uses_multi_tray_icons() && cfg.tray_device.is_some() && !readings.is_empty() {
                format!(
                    "{} · {}",
                    cfg.tray_name(crate::settings::TraySlot::Primary),
                    crate::tr!("未连接")
                )
            } else {
                crate::tr!("X-Battery · 打开设备页面").to_string()
            }
        })
}

fn app_icon_handle() -> Option<win32::Handle> {
    let h = win32::load_app_icon(crate::tray_icon::icon_size());
    if h.is_null() {
        crate::tray_icon::render_unknown()
    } else {
        Some(h)
    }
}

impl TrayCtl {
    pub(super) fn new(hwnd: win32::Handle) -> Self {
        Self {
            hwnd,
            enabled: Cell::new(false),
            entries: Default::default(),
        }
    }

    pub(super) fn set_visibility(&self, enabled: bool) {
        self.enabled.set(enabled);
        if !enabled {
            for entry in self.entries.borrow_mut().drain(..) {
                win32::tray_remove(self.hwnd, entry.id);
                unsafe {
                    win32::DestroyIcon(entry.icon);
                }
            }
        }
    }

    pub(super) fn sync(&self, readings: &[crate::device::DeviceReading], cfg: &Settings) {
        self.sync_with(
            readings,
            cfg,
            |id, icon, tip| win32::tray_update(self.hwnd, id, Some(icon), Some(tip)),
            |icon, tip, slot| {
                let result = win32::tray_add(self.hwnd, TRAY_CALLBACK_MSG, icon, tip, slot);
                if result.is_none() {
                    tray_log("add failed");
                }
                result
            },
            |id| win32::tray_remove(self.hwnd, id),
        );
    }

    fn sync_with(
        &self,
        readings: &[crate::device::DeviceReading],
        cfg: &Settings,
        mut update: impl FnMut(win32::TrayId, win32::Handle, &str) -> bool,
        mut add: impl FnMut(win32::Handle, &str, u8) -> Option<win32::TrayId>,
        mut remove: impl FnMut(win32::TrayId) -> bool,
    ) {
        self.set_visibility(true);
        let base = base_slot();
        let multi = cfg.uses_multi_tray_icons();
        let wanted: Vec<String> = if multi {
            let mut keys: Vec<String> = readings
                .iter()
                .filter(|r| cfg.device_in_tray_multi(&r.key) && number_reading(Some(r), cfg).is_some())
                .take(crate::settings::MAX_MULTI_TRAY_ICONS)
                .map(|r| r.key.clone())
                .collect();
            if keys.is_empty() {
                // 无可显示电量的设备时保留 slot=base 的软件图标兜底，确保托盘入口始终可见。
                keys.push(String::new());
            }
            keys
        } else {
            vec![cfg.tray_device.clone().unwrap_or_default()]
        };

        let single_mode = !multi || (wanted.len() == 1 && wanted[0].is_empty());
        let mut entries = self.entries.borrow_mut();

        if single_mode {
            // 切回单图标模式或兜底模式时，仅保留主槽位 base，移除其余多设备图标。
            if let Some(pos) = entries.iter().position(|e| e.slot == base) {
                if pos != 0 {
                    entries.swap(0, pos);
                }
                for entry in entries.drain(1..) {
                    let _ = remove(entry.id);
                    unsafe {
                        win32::DestroyIcon(entry.icon);
                    }
                }
            } else {
                for entry in entries.drain(..) {
                    let _ = remove(entry.id);
                    unsafe {
                        win32::DestroyIcon(entry.icon);
                    }
                }
            }

            let key = wanted.into_iter().next().unwrap_or_default();
            let reading = readings.iter().find(|r| r.key == key);
            let pref = cfg.tray_for(&key);
            let content = crate::tray_prefs::TrayContent::Number;
            let dual = cfg
                .tray_icon_style
                .is_dual()
                .then(|| crate::tray_icon::DualIcon::from_readings(cfg, readings));
            let tip = if let Some(icon) = &dual {
                icon.tooltip(cfg, readings)
            } else {
                device_tooltip(reading, cfg, readings)
            };
            let signature = format!(
                "{:?}:{pref:?}:{content:?}:{:?}:{dual:?}:{}:{}:{tip}",
                reading,
                cfg.tray_icon_style,
                crate::tray_icon::icon_size(),
                crate::autostart::system_uses_light_theme()
            );
            if entries
                .iter()
                .any(|entry| entry.present && entry.key == key && entry.signature == signature)
            {
                return;
            }
            let icon = if let Some(icon) = dual {
                icon.render(cfg.tray_icon_style).or_else(app_icon_handle)
            } else if let Some(r) = number_reading(reading, cfg) {
                crate::tray_icon::render_device(
                    r.display_percent(),
                    r.is_charging(),
                    cfg.device_kind(r),
                    content,
                )
            } else {
                app_icon_handle()
            };
            let Some(icon) = icon else { return };
            if let Some(entry) = entries.first_mut() {
                let updated = entry.present && update(entry.id, icon, &tip);
                let added = if updated {
                    None
                } else {
                    add(icon, &tip, entry.slot)
                };
                entry.present = updated || added.is_some();
                if let Some(id) = added {
                    entry.id = id;
                }
                if entry.present {
                    unsafe {
                        win32::DestroyIcon(entry.icon);
                    }
                    entry.key = key;
                    entry.icon = icon;
                    entry.signature = signature;
                    entry.tip = tip;
                } else {
                    unsafe {
                        win32::DestroyIcon(icon);
                    }
                }
            } else if let Some(id) = add(icon, &tip, base) {
                entries.push(TrayEntry {
                    present: true,
                    key,
                    slot: base,
                    id,
                    icon,
                    signature,
                    tip,
                });
            } else {
                unsafe {
                    win32::DestroyIcon(icon);
                }
            }
            return;
        }

        // 多设备平铺模式：
        // 1. 仅允许保留一个占据 base 槽位的孤立旧图标（如刚从单图标/兜底切来）供首个新设备原地复用，
        //    避免闪烁；其余不在 wanted 列表中的旧图标全部移除并释放 HICON。
        let has_new_device = wanted
            .iter()
            .any(|key| !entries.iter().any(|entry| entry.key == *key));
        let keep_reusable_base = has_new_device
            && entries
                .iter()
                .any(|entry| entry.slot == base && !wanted.contains(&entry.key));
        let mut kept = Vec::with_capacity(entries.len());
        for entry in entries.drain(..) {
            if wanted.contains(&entry.key) || (keep_reusable_base && entry.slot == base) {
                kept.push(entry);
            } else {
                let _ = remove(entry.id);
                unsafe {
                    win32::DestroyIcon(entry.icon);
                }
            }
        }
        *entries = kept;

        // 2. 逐台更新或注册独立托盘图标；已有设备保留其原有 slot，新设备优先复用孤立 base 或取最小空闲 slot。
        let content = crate::tray_prefs::TrayContent::Number;
        for key in &wanted {
            let reading = readings.iter().find(|r| r.key == *key);
            let pref = cfg.tray_for(key);
            let tip = device_tooltip(reading, cfg, readings);
            let signature = format!(
                "{:?}:{pref:?}:{content:?}:{:?}:multi:{}:{}:{tip}",
                reading,
                cfg.tray_icon_style,
                crate::tray_icon::icon_size(),
                crate::autostart::system_uses_light_theme()
            );
            if let Some(entry) = entries.iter_mut().find(|entry| entry.key == *key) {
                if entry.present && entry.signature == signature {
                    continue;
                }
                let icon = if let Some(r) = number_reading(reading, cfg) {
                    crate::tray_icon::render_device(
                        r.display_percent(),
                        r.is_charging(),
                        cfg.device_kind(r),
                        content,
                    )
                } else {
                    app_icon_handle()
                };
                let Some(icon) = icon else { continue };
                let updated = entry.present && update(entry.id, icon, &tip);
                let added = if updated {
                    None
                } else {
                    add(icon, &tip, entry.slot)
                };
                entry.present = updated || added.is_some();
                if let Some(id) = added {
                    entry.id = id;
                }
                if entry.present {
                    unsafe {
                        win32::DestroyIcon(entry.icon);
                    }
                    entry.icon = icon;
                    entry.signature = signature;
                    entry.tip = tip;
                } else {
                    unsafe {
                        win32::DestroyIcon(icon);
                    }
                }
                continue;
            }

            let icon = if let Some(r) = number_reading(reading, cfg) {
                crate::tray_icon::render_device(
                    r.display_percent(),
                    r.is_charging(),
                    cfg.device_kind(r),
                    content,
                )
            } else {
                app_icon_handle()
            };
            let Some(icon) = icon else { continue };

            if let Some(entry) = entries
                .iter_mut()
                .find(|entry| entry.slot == base && !wanted.contains(&entry.key))
            {
                let updated = entry.present && update(entry.id, icon, &tip);
                let added = if updated {
                    None
                } else {
                    add(icon, &tip, entry.slot)
                };
                entry.present = updated || added.is_some();
                if let Some(id) = added {
                    entry.id = id;
                }
                if entry.present {
                    unsafe {
                        win32::DestroyIcon(entry.icon);
                    }
                    entry.key = key.clone();
                    entry.icon = icon;
                    entry.signature = signature;
                    entry.tip = tip;
                } else {
                    unsafe {
                        win32::DestroyIcon(icon);
                    }
                }
                continue;
            }

            let next_slot = (0..crate::settings::MAX_MULTI_TRAY_ICONS as u8)
                .map(|offset| base.wrapping_add(offset))
                .find(|slot| !entries.iter().any(|entry| entry.slot == *slot));
            let Some(slot) = next_slot else {
                unsafe {
                    win32::DestroyIcon(icon);
                }
                continue;
            };
            if let Some(id) = add(icon, &tip, slot) {
                entries.push(TrayEntry {
                    present: true,
                    key: key.clone(),
                    slot,
                    id,
                    icon,
                    signature,
                    tip,
                });
            } else {
                unsafe {
                    win32::DestroyIcon(icon);
                }
            }
        }

        // 兜底清理：若渲染失败导致孤立条目未被复用，则移除它避免残留无效占位。
        let mut final_entries = Vec::with_capacity(entries.len());
        for entry in entries.drain(..) {
            if wanted.contains(&entry.key) {
                final_entries.push(entry);
            } else {
                let _ = remove(entry.id);
                unsafe {
                    win32::DestroyIcon(entry.icon);
                }
            }
        }
        *entries = final_entries;
    }

    pub(super) fn available(&self) -> bool {
        self.enabled.get() && self.entries.borrow().iter().any(|entry| entry.present)
    }

    pub(super) fn callback_id(&self, wp: usize, lp: isize) -> Option<win32::TrayId> {
        let _ = lp;
        let v4 = (wp as u32) >> 16;
        let uid = if v4 != 0 { v4 } else { wp as u32 };
        self.entries
            .borrow()
            .iter()
            .find(|e| e.present && e.id.uid == uid)
            .map(|e| e.id)
    }

    pub(super) fn re_add(&self) {
        for entry in self.entries.borrow_mut().iter_mut() {
            entry.present = false;
            if let Some(id) = win32::tray_add(
                self.hwnd,
                TRAY_CALLBACK_MSG,
                entry.icon,
                &entry.tip,
                entry.slot,
            ) {
                entry.id = id;
                entry.present = true;
            }
        }
    }
}

impl std::ops::Drop for TrayCtl {
    fn drop(&mut self) {
        self.set_visibility(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{Battery, DeviceReading, ReadingQuality};

    #[test]
    fn failed_registration_retries_and_failed_update_does_not_claim_an_entry_exists() {
        let tray = TrayCtl::new(std::ptr::null_mut());
        let mut cfg = Settings::default();
        let id = |slot| win32::TrayId { guid: win32::tray_guid_at(slot), uid: 500 + u32::from(slot), uses_guid: false };
        tray.sync_with(&[], &cfg, |_, _, _| panic!("no registered icon"), |_, _, _| None, |_| true);
        assert!(!tray.available());
        tray.sync_with(&[], &cfg, |_, _, _| panic!("add retry required"), |_, _, slot| Some(id(slot)), |_| true);
        assert!(tray.available());
        tray.sync_with(&[], &cfg, |_, _, _| panic!("unchanged registered icon"), |_, _, _| panic!("no duplicate"), |_| true);
        cfg.tray_icon_style = crate::settings::TrayIconStyle::BatteryNumber;
        tray.sync_with(&[], &cfg, |_, _, _| false, |_, _, _| None, |_| true);
        assert!(!tray.available());
        // Return to the old signature: it must still retry, despite cached pixels.
        cfg.tray_icon_style = crate::settings::TrayIconStyle::AppIcon;
        tray.sync_with(&[], &cfg, |_, _, _| panic!("lost icon requires add"), |_, _, slot| Some(id(slot)), |_| true);
        assert!(tray.available());
    }

    #[test]
    fn dual_styles_update_the_same_icon_for_both_slots_and_extra_devices() {
        use crate::settings::TrayIconStyle;
        let tray = TrayCtl::new(std::ptr::null_mut());
        let mut devices = crate::mock::parse("mouse|Mouse|76|0\nkeyboard|Keyboard|100|0\nheadset|Headset|50|0");
        let mut cfg = Settings { tray_icon_style: TrayIconStyle::StackedBatteries, ..Default::default() };
        cfg.ensure_tray_device(&devices);
        let adds = Cell::new(0);
        let updates = Cell::new(0);
        let sync = |cfg: &Settings, devices: &[DeviceReading]| {
            tray.sync_with(devices, cfg, |id, icon, _| {
                assert_eq!(id.uid, 700);
                assert!(!icon.is_null());
                updates.set(updates.get() + 1);
                true
            }, |icon, tip, slot| {
                assert!(!icon.is_null());
                assert!(tip.contains("76%") && tip.contains("100%"));
                adds.set(adds.get() + 1);
                Some(win32::TrayId { guid: win32::tray_guid_at(slot), uid: 700, uses_guid: false })
            }, |_| true);
            assert_eq!(tray.entries.borrow().len(), 1);
        };
        sync(&cfg, &devices);
        sync(&cfg, &devices);
        assert_eq!(updates.get(), 0);
        devices[1].battery.as_mut().unwrap().percent = Some(65);
        sync(&cfg, &devices);
        cfg.tray_icon_style = TrayIconStyle::ConcentricRings;
        sync(&cfg, &devices);
        devices[2].battery.as_mut().unwrap().percent = Some(12);
        sync(&cfg, &devices);
        assert!(tray.entries.borrow()[0].tip.lines().next().unwrap().contains("Headset"));
        cfg.set_device_low_threshold(&devices[2].key, Some(5));
        sync(&cfg, &devices);
        devices[0].connected = false;
        sync(&cfg, &devices);
        assert_eq!(updates.get(), 5);
        assert_eq!(adds.get(), 1);
    }

    #[test]
    fn multi_icons_mode_allocates_stable_slots_caps_count_and_falls_back_cleanly() {
        use crate::settings::{TrayIconStyle, MAX_MULTI_TRAY_ICONS};
        let tray = TrayCtl::new(std::ptr::null_mut());
        let mut devices = crate::mock::parse(
            "mouse|Mouse|76|0\nkeyboard|Keyboard|100|0\nheadset|Headset|50|0",
        );
        let mut cfg = Settings {
            tray_icon_style: TrayIconStyle::BatteryNumber,
            tray_multi_icons: true,
            ..Default::default()
        };
        let adds = Cell::new(0usize);
        let updates = Cell::new(0usize);
        let removes = Cell::new(0usize);
        let sync = |cfg: &Settings, devices: &[DeviceReading]| {
            tray.sync_with(
                devices,
                cfg,
                |_id, icon, _| {
                    assert!(!icon.is_null());
                    updates.set(updates.get() + 1);
                    true
                },
                |icon, _tip, slot| {
                    assert!(!icon.is_null());
                    adds.set(adds.get() + 1);
                    Some(win32::TrayId {
                        guid: win32::tray_guid_at(slot),
                        uid: 1000 + u32::from(slot),
                        uses_guid: false,
                    })
                },
                |_id| {
                    removes.set(removes.get() + 1);
                    true
                },
            );
        };

        // 1. 首次同步：3 台设备分配 3 个独立槽位，且二次同步零更新。
        sync(&cfg, &devices);
        assert_eq!(tray.entries.borrow().len(), 3);
        assert_eq!(adds.get(), 3);
        let mouse_slot = tray.entries.borrow().iter().find(|e| e.key == devices[0].key).unwrap().slot;
        let kb_slot = tray.entries.borrow().iter().find(|e| e.key == devices[1].key).unwrap().slot;
        let hs_slot = tray.entries.borrow().iter().find(|e| e.key == devices[2].key).unwrap().slot;
        assert_ne!(mouse_slot, kb_slot);
        assert_ne!(kb_slot, hs_slot);
        assert_ne!(mouse_slot, hs_slot);
        // 每个图标都能通过 callback_id 精准定位到自己的 TrayId。
        for entry in tray.entries.borrow().iter() {
            let resolved = tray.callback_id(entry.id.uid as usize, 0).unwrap();
            assert_eq!(resolved.uid, entry.id.uid);
            let v4_wp = (entry.id.uid << 16 | 0x0202) as usize;
            let v4_lp = ((500u32 << 16) | 1200) as isize;
            assert_eq!(tray.callback_id(v4_wp, v4_lp).unwrap().uid, entry.id.uid);
        }

        sync(&cfg, &devices);
        assert_eq!(adds.get(), 3);
        assert_eq!(updates.get(), 0);
        assert_eq!(removes.get(), 0);

        // 2. 单独隐藏键盘后，仅移除键盘图标，鼠标和耳机槽位保持不变。
        cfg.set_device_in_tray_multi(&devices[1].key, false);
        sync(&cfg, &devices);
        assert_eq!(tray.entries.borrow().len(), 2);
        assert_eq!(removes.get(), 1);
        assert_eq!(tray.entries.borrow().iter().find(|e| e.key == devices[0].key).unwrap().slot, mouse_slot);
        assert_eq!(tray.entries.borrow().iter().find(|e| e.key == devices[2].key).unwrap().slot, hs_slot);

        // 3. 全部设备无有效电量时，自动收敛回 1 个 base 槽位软件图标兜底，托盘不消失。
        for d in &mut devices {
            d.connected = false;
            d.battery = None;
        }
        sync(&cfg, &devices);
        assert_eq!(tray.entries.borrow().len(), 1);
        assert_eq!(tray.entries.borrow()[0].slot, base_slot());
        assert!(tray.available());

        // 4. 设备数量超出上限时，最多注册 MAX_MULTI_TRAY_ICONS 个独立图标。
        let mut many = Vec::new();
        for i in 0..(MAX_MULTI_TRAY_ICONS + 3) {
            let mut item = crate::mock::parse(&format!("mouse|M{i}|{}|0", 20 + i)).pop().unwrap();
            item.key = format!("{i:016x}");
            many.push(item);
        }
        sync(&cfg, &many);
        assert_eq!(tray.entries.borrow().len(), MAX_MULTI_TRAY_ICONS);

        // 5. 切回单设备模式后，回收全部多余槽位，只保留 base 槽位 1 个图标。
        cfg.tray_multi_icons = false;
        sync(&cfg, &many);
        assert_eq!(tray.entries.borrow().len(), 1);
        assert_eq!(tray.entries.borrow()[0].slot, base_slot());
    }

    #[test]
    fn digits_return_after_unknown_or_disconnected_device_recovers_including_zero() {
        let mut cfg = Settings::default();
        let mut reading = DeviceReading { connected: true, quality: ReadingQuality::Live,
            battery: Some(Battery { percent: Some(42), estimated_percent: None, charging: None,
                voltage_mv: None, approximate: false, level: None }), ..Default::default() };
        assert!(number_reading(Some(&reading), &cfg).is_none());
        cfg.tray_icon_style = crate::settings::TrayIconStyle::BatteryNumber;
        assert!(number_reading(Some(&reading), &cfg).is_some());
        for quality in [ReadingQuality::Unavailable, ReadingQuality::Stale, ReadingQuality::Discovering] {
            reading.quality = quality;
            assert!(number_reading(Some(&reading), &cfg).is_none());
        }
        reading.quality = ReadingQuality::Live;
        reading.connected = false;
        assert!(number_reading(Some(&reading), &cfg).is_none());
        reading.connected = true;
        reading.battery.as_mut().unwrap().percent = Some(0);
        assert_eq!(number_reading(Some(&reading), &cfg).unwrap().display_percent().unwrap().value, 0);
        reading.battery = None;
        assert!(number_reading(Some(&reading), &cfg).is_none());
        assert!(number_reading(None, &cfg).is_none());
    }
}
