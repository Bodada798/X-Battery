use super::*;

// ───────────────────────── 设置页 ─────────────────────────

pub fn settings_header(p: &mut Painter, ui: &mut Ui, d: &Data, f: &Frame) {
    let header = R::new(0.0, layout::CONTENT_TOP, f.viewport.w,
        layout::SETTINGS_BODY_TOP - layout::CONTENT_TOP);
    p.rect(header, p.t.bg);
    ui.chrome_hot(header, Act::None);
    let mut c = Cursor::new(f);
    let previous = if d.selected.is_some() { Page::Battery } else { Page::Home };
    let content_hits = ui.hots.len();
    page_heading(p, ui, &mut c, crate::tr!("设置"), Some(Act::Nav(previous)));
    ui.chrome.extend(ui.hots.drain(content_hits..));
    let tabs_w = c.w.min(660.0);
    let container = R::new(c.x, c.y, tabs_w, 36.0);
    p.round(container, 9.0, p.t.bg_sunken);
    p.round_stroke(container, 9.0, p.t.border, 1.0);
    let tabs = [
        (SettingsSection::General, crate::tr!("常规")),
        (SettingsSection::Battery, crate::tr!("电量与托盘")),
        (SettingsSection::Data, crate::tr!("数据与存储")),
        (SettingsSection::About, crate::tr!("关于")),
    ];
    let tab_width = (container.w - 6.0) / tabs.len() as f32;
    for (index, (section, label)) in tabs.into_iter().enumerate() {
        let r = R::new(container.x + 3.0 + index as f32 * tab_width, container.y + 3.0, tab_width, 30.0);
        let on = section == ui.settings_section;
        let act = Act::SettingsSection(section);
        if on {
            p.round(r, 7.0, p.t.accent);
            p.text(label, r, 12.5, true, p.t.accent_fg, Align::Center);
        } else {
            if ui.hover == Some(act) {
                p.round(r, 7.0, with_alpha(p.t.text, 0x0E));
            }
            p.text(label, r, 12.5, false, p.t.text2, Align::Center);
        }
        if section == SettingsSection::About && d.feedback_unread > 0 {
            p.dot(r.right() - 14.0, r.y + 8.5, 3.2, p.t.red);
        }
        ui.chrome_hot(r, act);
    }
    p.hline(c.x, c.x + c.w, c.y + 44.0, p.t.border);
}

pub(super) fn settings(p: &mut Painter, ui: &mut Ui, d: &Data, _f: &Frame, c: &mut Cursor) {
    match ui.settings_section {
        SettingsSection::General => settings_general(p, ui, d, c),
        SettingsSection::Battery => settings_battery(p, ui, d, c),
        SettingsSection::Data => settings_data(p, ui, d, c),
        SettingsSection::About => settings_about(p, ui, d, c),
    }
}

fn settings_general(p: &mut Painter, ui: &mut Ui, d: &Data, c: &mut Cursor) {
    c.h2(p, crate::tr!("外观"), true);
    let card = c.card(p, layout::ROW_H * 3.0);
    let mut y = card.y;
    {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::tr!("语言"),
            Some(crate::tr!("立即生效，无需重启")),
            180.0,
        );
        drop_button(
            p,
            ui,
            R::new(ctl.x, ctl.cy() - 15.0, 180.0, 30.0),
            Drop::Language,
            d,
        );
        row_rule(p, card, area);
        y += layout::ROW_H;
    }

    {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::tr!("配色"),
            Some(crate::tr!("跟随系统或手动选择")),
            210.0,
        );
        let sel = ui.theme_pref.min(2) as usize;
        segmented(
            p,
            ui,
            R::new(ctl.x, ctl.cy() - 15.0, 210.0, 30.0),
            &[
                crate::tr!("跟随系统"),
                crate::tr!("浅色"),
                crate::tr!("深色"),
            ],
            sel,
            |i| Act::SetTheme(i as u8),
        );
        row_rule(p, card, area);
        y += layout::ROW_H;
    }

    {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::ui::feedback::text("界面缩放", "Interface scale"),
            Some(crate::ui::feedback::text(
                "在系统缩放基础上等比缩放主界面，立即生效",
                "Scale the main window relative to system DPI; applies immediately",
            )),
            180.0,
        );
        drop_button(
            p,
            ui,
            R::new(ctl.x, ctl.cy() - 15.0, 180.0, 30.0),
            Drop::UiScale,
            d,
        );
    }
    c.y = card.bottom();

    c.h2(p, crate::tr!("启动与窗口"), false);
    let card = c.card(p, layout::ROW_H * 2.0);
    let mut y = card.y;
    // 开机自启
    {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::tr!("开机自动启动"),
            Some(d.autostart_text),
            40.0,
        );
        // 真实状态从 `autostart` 模块来，这里只显示；点击发 Toggle。
        // 开关的布尔量也直接用状态机的值：以前是 `autostart_text.contains("已启用")`，
        // 文案一改开关就跟着错（而它俩本来没有关系）。
        let on = d.autostart_on;
        let sw = R::new(ctl.x + 4.0, ctl.cy() - 10.0, 40.0, 20.0);
        p.switch(sw, on, true);
        ui.hot(sw, Act::Toggle(Pref::AutoStart));
        row_rule(p, card, area);
        y += layout::ROW_H;
    }
    // 关闭窗口动作
    {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::tr!("关闭窗口动作"),
            Some(crate::tr!("点击窗口右上角 × 按钮时的操作")),
            160.0,
        );
        drop_button(
            p,
            ui,
            R::new(ctl.x, ctl.cy() - 15.0, 160.0, 30.0),
            Drop::CloseMode,
            d,
        );
    }
    c.y = card.bottom();

    // 商店版与绿色版均展示自动检查更新与通知开关；关闭后仍可在“关于”页手动检查。
    if d.store.phase != crate::store::Phase::Unsupported {
        c.h2(p, crate::tr!("应用更新"), false);
        let rows = 1 + usize::from(d.cfg.auto_check_updates);
        let card = c.card(p, layout::ROW_H * rows as f32);
        let mut y = card.y;
        {
            let area = row_area(card, y);
            let auto_desc = if d.store.portable {
                crate::ui::feedback::text(
                    "每天自动检查 GitHub Releases 新版本，关闭后仍可在“关于”页手动检查",
                    "Check GitHub Releases daily; you can still check manually in About",
                )
            } else {
                crate::tr!("每天自动检查微软商店新版本，关闭后仍可在“关于”页手动检查")
            };
            let ctl = row_label(
                p,
                area,
                crate::tr!("自动检查更新"),
                Some(auto_desc),
                40.0,
            );
            let sw = R::new(ctl.x + 4.0, ctl.cy() - 10.0, 40.0, 20.0);
            p.switch(sw, d.cfg.auto_check_updates, true);
            ui.hot(sw, Act::Toggle(Pref::AutoCheckUpdates));
            if d.cfg.auto_check_updates {
                row_rule(p, card, area);
                y += layout::ROW_H;
            }
        }
        if d.cfg.auto_check_updates {
            let area = row_area(card, y);
            let notify_desc = if d.store.portable {
                crate::ui::feedback::text(
                    "检测到新版本时发送系统通知，支持一键更新或稍后提醒",
                    "Send a Windows notification when a new release is available",
                )
            } else {
                crate::tr!("检测到新版本时发送系统通知，支持直接静默更新或稍后")
            };
            let ctl = row_label(
                p,
                area,
                crate::tr!("更新通知提醒"),
                Some(notify_desc),
                40.0,
            );
            let sw = R::new(ctl.x + 4.0, ctl.cy() - 10.0, 40.0, 20.0);
            p.switch(sw, d.cfg.notify_updates, true);
            ui.hot(sw, Act::Toggle(Pref::UpdateNotify));
        }
        c.y = card.bottom();
    }
}

fn settings_battery(p: &mut Painter, ui: &mut Ui, d: &Data, c: &mut Cursor) {
    c.h2(p, crate::tr!("托盘与任务栏"), true);
    use crate::settings::{TrayIconStyle, TraySlot};
    let style = d.cfg.tray_icon_style;
    let show_tray_device = d.cfg.shows_tray_battery_device();
    let is_number = style == TrayIconStyle::BatteryNumber;
    let show_single_picker = is_number && !d.cfg.tray_multi_icons;
    let rows = 2
        + 3 * usize::from(d.cfg.taskbar_widget_enabled)
        + usize::from(is_number)
        + usize::from(show_single_picker)
        + 2 * usize::from(style.is_dual());
    let card = c.card(p, layout::ROW_H * rows as f32);
    let mut y = card.y;
    {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::tr!("在任务栏显示电量"),
            Some(crate::ui::feedback::text("无设备时自动隐藏，可通过托盘打开主页", "Hides with no devices; open Home from the tray")),
            40.0,
        );
        let sw = R::new(ctl.x + 4.0, ctl.cy() - 10.0, 40.0, 20.0);
        p.switch(sw, d.cfg.taskbar_widget_enabled, true);
        ui.hot(sw, Act::Toggle(Pref::TaskbarWidget));
        row_rule(p, card, area);
        y += layout::ROW_H;
    }
    if d.cfg.taskbar_widget_enabled {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::ui::feedback::text("任务栏显示位置", "Taskbar position"),
            Some(crate::ui::feedback::text(
                "选择电量条显示在任务栏的左侧或右侧",
                "Place the battery strip on the left or right side of the taskbar",
            )),
            140.0,
        );
        let sel = usize::from(d.cfg.taskbar_widget_position == crate::settings::TaskbarPosition::Right);
        segmented(
            p,
            ui,
            R::new(ctl.x, ctl.cy() - 15.0, 140.0, 30.0),
            &[
                crate::ui::feedback::text("左侧", "Left"),
                crate::ui::feedback::text("右侧", "Right"),
            ],
            sel,
            |i| {
                Act::SetTaskbarPosition(if i == 0 {
                    crate::settings::TaskbarPosition::Left
                } else {
                    crate::settings::TaskbarPosition::Right
                })
            },
        );
        row_rule(p, card, area);
        y += layout::ROW_H;
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::ui::feedback::text("显示显示器", "Taskbar display"),
            Some(crate::ui::feedback::text(
                "支持仅在主屏、指定副屏或全部显示器显示（副屏需开启系统多屏任务栏）",
                "Show on primary, a secondary display, or all displays",
            )),
            200.0,
        );
        drop_button(
            p,
            ui,
            R::new(ctl.x, ctl.cy() - 15.0, 200.0, 30.0),
            Drop::TaskbarMonitor,
            d,
        );
        row_rule(p, card, area);
        y += layout::ROW_H;
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::ui::feedback::text("自动隐藏无电量设备", "Hide devices without battery"),
            Some(crate::ui::feedback::text(
                "任务栏电量条不显示无电池或暂未读到电量的设备（不再显示「—」）",
                "Skip devices with no battery or unavailable reading on the taskbar",
            )),
            40.0,
        );
        let sw = R::new(ctl.x + 4.0, ctl.cy() - 10.0, 40.0, 20.0);
        p.switch(sw, d.cfg.taskbar_hide_no_battery, true);
        ui.hot(sw, Act::Toggle(Pref::TaskbarHideNoBattery));
        row_rule(p, card, area);
        y += layout::ROW_H;
    }
    {
        let mut area = row_area(card, y);
        if style.is_dual() {
            crate::tray_icon::DualIcon::from_readings(d.cfg, d.readings)
                .paint(p, style, area.x, area.cy() - 16.0);
            area.x += 46.0;
            area.w -= 46.0;
        }
        let hint = match style {
            TrayIconStyle::AppIcon => crate::tr!("单击查看全部设备"),
            TrayIconStyle::BatteryNumber => crate::tr!("无读数时显示软件图标"),
            TrayIconStyle::StackedBatteries => crate::tr!("其他设备低电量时，右侧显示红点"),
            TrayIconStyle::ConcentricRings => crate::tr!("其他设备低电量时，圆心显示红点"),
        };
        let ctl = row_label(p, area, crate::tr!("托盘显示样式"), Some(hint), 308.0);
        let styles = TrayIconStyle::ALL;
        segmented(
            p,
            ui,
            R::new(ctl.x, ctl.cy() - 16.0, ctl.w, 32.0),
            &styles.map(TrayIconStyle::label),
            styles.iter().position(|s| *s == style).unwrap_or(0),
            |i| Act::SetTrayIconStyle(styles[i]),
        );
        if show_tray_device {
            row_rule(p, card, area);
        }
        y += layout::ROW_H;
    }
    if style.is_dual() {
        for slot in TraySlot::BOTH {
            let area = row_area(card, y);
            let first = slot == TraySlot::Primary;
            let hint = if first {
                crate::tr!("切换双设备样式时保留所选设备")
            } else {
                crate::tr!("选择另一位置的设备可交换位置")
            };
            let ctl = row_label(p, area, slot.label(style), Some(hint), 232.0);
            drop_button(
                p, ui, R::new(ctl.x, ctl.cy() - 15.0, ctl.w, 30.0),
                if first { Drop::TrayDevice } else { Drop::TraySecondary }, d,
            );
            if first {
                row_rule(p, card, area);
            }
            y += layout::ROW_H;
        }
    } else if is_number {
        let area = row_area(card, y);
        let hint = if d.cfg.tray_multi_icons {
            crate::tr!("为每台开启托盘显示的设备独立显示电量图标（最多 8 个）")
        } else {
            crate::tr!("任务栏电量条会同时显示全部有电量设备")
        };
        let ctl = row_label(p, area, crate::tr!("电量数字模式"), Some(hint), 184.0);
        segmented(
            p,
            ui,
            R::new(ctl.x, ctl.cy() - 15.0, ctl.w, 30.0),
            &[crate::tr!("单设备"), crate::tr!("多设备平铺")],
            usize::from(d.cfg.tray_multi_icons),
            |i| Act::SetTrayMultiIcons(i == 1),
        );
        if show_single_picker {
            row_rule(p, card, area);
        }
        y += layout::ROW_H;
        if show_single_picker {
            let area = row_area(card, y);
            let ctl = row_label(
                p,
                area,
                crate::tr!("标准托盘图标设备"),
                Some(crate::tr!("任务栏电量条会同时显示全部有电量设备")),
                180.0,
            );
            drop_button(
                p,
                ui,
                R::new(ctl.x, ctl.cy() - 15.0, 180.0, 30.0),
                Drop::TrayDevice,
                d,
            );
        }
    }
    c.y = card.bottom();
    c.h2(p, crate::tr!("通知与告警"), false);
    let card = c.card(p, layout::ROW_H * 3.0);
    let mut y = card.y;
    {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::ui::feedback::text("低电量提醒阈值", "Low battery threshold"),
            Some(crate::ui::feedback::text(
                "全局默认，可在设备详情页单独覆盖",
                "Global default; can be overridden per device",
            )),
            240.0,
        );
        let thresholds = crate::settings::LOW_BATTERY_THRESHOLDS;
        let sel = thresholds
            .iter()
            .enumerate()
            .min_by_key(|(_, &v)| v.abs_diff(d.cfg.low_battery_threshold))
            .map(|(i, _)| i)
            .unwrap_or(2);
        segmented(
            p,
            ui,
            R::new(ctl.x, ctl.cy() - 15.0, 240.0, 30.0),
            &["10%", "15%", "20%", "25%", "30%"],
            sel,
            |i| Act::SetLowBatteryThreshold(thresholds[i]),
        );
        row_rule(p, card, area);
        y += layout::ROW_H;
    }
    {
        let area = row_area(card, y);
        let low_help = if crate::i18n::english() {
            if d.native_notifications_supported {
                format!("Send a Windows notification below {}%", d.cfg.low_battery_threshold)
            } else {
                format!(
                    "Send a Windows notification below {}% (Microsoft Store version only)",
                    d.cfg.low_battery_threshold
                )
            }
        } else if d.native_notifications_supported {
            format!("低于 {}% 时通过 Windows 通知提醒", d.cfg.low_battery_threshold)
        } else {
            format!("低于 {}% 时通过 Windows 通知提醒（仅微软商店版支持）", d.cfg.low_battery_threshold)
        };
        let ctl = row_label(
            p,
            area,
            crate::tr!("低电量系统通知"),
            Some(&low_help),
            40.0,
        );
        let sw = R::new(ctl.x + 4.0, ctl.cy() - 10.0, 40.0, 20.0);
        p.switch(sw, d.cfg.notify_low_battery, d.native_notifications_supported);
        if d.native_notifications_supported {
            ui.hot(sw, Act::Toggle(Pref::LowBatteryNotify));
        }
        row_rule(p, card, area);
        y += layout::ROW_H;
    }
    {
        let area = row_area(card, y);
        let full_help = if d.native_notifications_supported {
            crate::ui::feedback::text(
                "充电至 100% 时通过 Windows 通知提醒拔线",
                "Notify via Windows when a charging device reaches 100%",
            )
        } else {
            crate::ui::feedback::text(
                "充电至 100% 时通过 Windows 通知提醒拔线（仅微软商店版支持）",
                "Notify via Windows when a charging device reaches 100% (Microsoft Store version only)",
            )
        };
        let ctl = row_label(
            p,
            area,
            crate::ui::feedback::text("充满电系统通知", "Full battery notification"),
            Some(full_help),
            40.0,
        );
        let sw = R::new(ctl.x + 4.0, ctl.cy() - 10.0, 40.0, 20.0);
        p.switch(sw, d.cfg.notify_full_battery, d.native_notifications_supported);
        if d.native_notifications_supported {
            ui.hot(sw, Act::Toggle(Pref::FullBatteryNotify));
        }
    }
    c.y = card.bottom();
    c.h2(p, crate::tr!("设备采样与通信"), false);
    let card = c.card(p, layout::ROW_H * 2.0);
    let mut y = card.y;
    // 刷新间隔
    {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::tr!("后台刷新间隔"),
            Some(crate::tr!("读取设备状态的频率")),
            150.0,
        );
        drop_button(
            p,
            ui,
            R::new(ctl.x, ctl.cy() - 15.0, 150.0, 30.0),
            Drop::Refresh,
            d,
        );
        row_rule(p, card, area);
        y += layout::ROW_H;
    }
    // 缓存有效期
    {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::tr!("快照缓存有效期"),
            Some(crate::tr!("启用缓存可更快加载数据；关闭缓存则会每次实时向设备读取")),
            150.0,
        );
        drop_button(
            p,
            ui,
            R::new(ctl.x, ctl.cy() - 15.0, 150.0, 30.0),
            Drop::CacheTtl,
            d,
        );
    }
    c.y = card.bottom();
}

fn compact_path(path: &str, max_len: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max_len {
        path.to_string()
    } else if max_len <= 3 {
        chars[..max_len].iter().collect()
    } else {
        let prefix_len = 12.min(max_len - 3);
        let prefix: String = chars[..prefix_len].iter().collect();
        let suffix_len = max_len - prefix_len - 3;
        let suffix: String = chars[chars.len() - suffix_len..].iter().collect();
        format!("{prefix}...{suffix}")
    }
}


fn settings_data(p: &mut Painter, ui: &mut Ui, d: &Data, c: &mut Cursor) {
    c.h2(p, crate::tr!("数据备份与历史"), true);
    let card = c.card(p, layout::ROW_H * 3.0);
    let mut y = card.y;
    // 备份与还原
    {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::tr!("备份与还原"),
            Some(crate::tr!("将设备的完整参数设置备份为本地文本文件")),
            230.0,
        );
        let b1 = R::new(ctl.x, ctl.cy() - 15.0, 105.0, 30.0);
        button(p, ui, b1, crate::tr!("备份到文件"), false, Act::Backup);
        let b2 = R::new(b1.right() + 10.0, ctl.cy() - 15.0, 105.0, 30.0);
        button(p, ui, b2, crate::tr!("从文件还原"), false, Act::Restore);
        row_rule(p, card, area);
        y += layout::ROW_H;
    }
    // 记录电量历史开关（默认开启，可手动关闭以停止采样与写盘）
    {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::ui::feedback::text("记录电量历史", "Record battery history"),
            Some(crate::ui::feedback::text(
                "关闭后不再采集新电量采样点、写入历史文件或计算续航估算",
                "Stop sampling, saving history files, and estimating battery life when off",
            )),
            44.0,
        );
        let sw = R::new(ctl.x + 4.0, ctl.cy() - 10.0, 40.0, 20.0);
        p.switch(sw, d.cfg.battery_history_enabled, true);
        ui.hot(sw, Act::Toggle(Pref::BatteryHistory));
        row_rule(p, card, area);
        y += layout::ROW_H;
    }
    // 历史记录
    {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::tr!("电量历史"),
            Some(crate::tr!("电量采样点，最多保留 48 小时")),
            230.0,
        );
        let b1 = R::new(ctl.x, ctl.cy() - 15.0, 130.0, 30.0);
        button(
            p,
            ui,
            b1,
            crate::tr!("打开所在文件夹"),
            false,
            Act::OpenHistoryFolder,
        );
        let b2 = R::new(b1.right() + 10.0, ctl.cy() - 15.0, 80.0, 30.0);
        button(p, ui, b2, crate::tr!("清空"), false, Act::ClearHistory);
    }
    c.y = card.bottom();

    // ---- 存储路径 ----
    c.h2(p, crate::tr!("存储路径管理"), false);
    let card = c.card(p, layout::ROW_H * 2.0);
    {
        // 历史文件
        let area = row_area(card, card.y);
        let hp = crate::history::history_path().display().to_string();
        let short_hp = compact_path(&hp, 36);
        let status = if crate::history::history_path_is_custom() {
            crate::tr!("已自定义")
        } else {
            crate::tr!("默认")
        };
        let title = crate::trf!("历史文件保存位置（{status}）", status = status);
        let ctl = row_label(p, area, &title, Some(&short_hp), 128.0);
        let b1 = R::new(ctl.right() - 54.0, ctl.cy() - 15.0, 54.0, 30.0);
        button(p, ui, b1, crate::tr!("更改"), false, Act::ChangeHistoryPath);
        let b2 = R::new(b1.x - 62.0, ctl.cy() - 15.0, 54.0, 30.0);
        button(p, ui, b2, crate::tr!("默认"), false, Act::ResetHistoryPath);
        row_rule(p, card, area);
    }
    {
        // 设置文件
        let area = row_area(card, card.y + layout::ROW_H);
        let sp = crate::paths::settings_file().display().to_string();
        let short_sp = compact_path(&sp, 36);
        let status = if crate::paths::custom_settings_file().is_some() {
            crate::tr!("已自定义")
        } else {
            crate::tr!("默认")
        };
        let title = crate::trf!("设置文件保存位置（{status}）", status = status);
        let ctl = row_label(p, area, &title, Some(&short_sp), 128.0);
        let b1 = R::new(ctl.right() - 54.0, ctl.cy() - 15.0, 54.0, 30.0);
        button(
            p,
            ui,
            b1,
            crate::tr!("更改"),
            false,
            Act::ChangeSettingsPath,
        );
        let b2 = R::new(b1.x - 62.0, ctl.cy() - 15.0, 54.0, 30.0);
        button(p, ui, b2, crate::tr!("默认"), false, Act::ResetSettingsPath);
    }
    c.y = card.bottom();

}

fn settings_about(p: &mut Painter, ui: &mut Ui, d: &Data, c: &mut Cursor) {
    use crate::ui::feedback_icons::{self, Icon as FeedbackIcon};

    let t = p.t;
    let tr = |zh: &'static str, en: &'static str| {
        if crate::i18n::english() { en } else { zh }
    };
    let light = t.bg == crate::ui::theme::LIGHT.bg;
    let sunken = if light { 0xFFF5F7F4 } else { t.bg_sunken };
    let hover = if light { 0xFFF3F6F0 } else { t.card_hover };
    let w = c.w.min(760.0);
    let x = c.x + (c.w - w) / 2.0;
    let y = c.y + if c.w < 730.0 { 25.0 } else { 34.0 };

    let draw_button = |p: &mut Painter, ui: &mut Ui, r: R, label: &str,
                       act: Act, next: bool| {
        let fill = if ui.hover == Some(act) { hover } else { t.card };
        p.card(r, 8.0, fill, t.border_strong);
        let suffix_w = if next { 23.0 } else { 0.0 };
        let label_rect = R::new(r.x + 10.0, r.y, r.w - 20.0 - suffix_w, r.h);
        p.text(
            label,
            label_rect,
            12.0,
            false,
            t.text,
            Align::Center,
        );
        if next {
            feedback_icons::draw(p, FeedbackIcon::Next,
                R::new(r.right() - 24.0, r.cy() - 8.0, 16.0, 16.0), t.text);
        }
        ui.hot(r, act);
    };

    let logo = R::new(x, y, 58.0, 58.0);
    p.image_rounded(crate::ui::gfx::about_icon_bitmap(), logo, 15.0);
    let brand_x = logo.right() + 15.0;
    let brand_w = p.measure(crate::gui::WINDOW_TITLE, 23.0, true).0.ceil() + 12.0;
    p.text(crate::gui::WINDOW_TITLE, R::new(brand_x, y, brand_w, 36.0),
        23.0, true, t.text, Align::Left);
    let version = format!("v{}", d.version);
    let version_w = p.measure(&version, 13.0, true).0 + 20.0;
    let badge = R::new(brand_x + brand_w + 10.0, y + 5.0, version_w, 26.0);
    p.round(badge, 7.0, t.accent_soft);
    p.text(&version, badge, 13.0, true, t.accent, Align::Center);
    // 将“检查更新”按钮右对齐到页头右侧，与下方卡片右缘对齐并和图标垂直居中。
    let mut tagline_right = x + w;
    if d.store.phase != crate::store::Phase::Unsupported {
        let check_label = if d.store.phase.busy() {
            if matches!(d.store.phase, crate::store::Phase::Checking) {
                tr("检查中…", "Checking…")
            } else {
                tr("更新中…", "Updating…")
            }
        } else {
            tr("检查更新", "Check for updates")
        };
        let check_w = (p.measure(check_label, 12.0, false).0 + 28.0).max(88.0);
        let check = R::new(x + w - check_w, logo.cy() - 17.0, check_w, 34.0);
        if d.store.phase.busy() {
            p.card(check, 8.0, sunken, t.border);
            p.text(check_label, check, 12.0, false, t.text3, Align::Center);
        } else {
            draw_button(p, ui, check, check_label, Act::CheckUpdate, false);
        }
        tagline_right = (check.x - 16.0).max(brand_x + 120.0);
    }
    p.text(tr("所有设备的电量，一眼就好。", "Battery levels at a glance."),
        R::new(brand_x, y + 36.0, (tagline_right - brand_x).max(80.0), 19.0),
        12.0, false, t.text2, Align::Left);

    let row_h = 74.0;
    let update = R::new(x, logo.bottom() + 24.0, w, 0.0);
    let update_h = crate::ui::store_updates::card(p, ui, &d.store, update, false);
    let project_y = if update_h > 0.0 { update.y + update_h + 18.0 } else { update.y };
    let project = R::new(x, project_y, w, row_h);
    p.card(project, 10.0, t.card, t.border);
    let repo_w = (p.measure("GitHub", 12.0, false).0 + 53.0).max(86.0);
    let repo = R::new(project.right() - 18.0 - repo_w, project.cy() - 18.0, repo_w, 36.0);
    let store_label = tr("微软商城", "Microsoft Store");
    let store_w = (p.measure(store_label, 12.0, false).0 + 53.0).max(86.0);
    let store = R::new(repo.x - 8.0 - store_w, repo.y, store_w, repo.h);
    let project_text_w = store.x - (project.x + 18.0) - 16.0;
    p.text(tr("项目主页", "Project homepage"),
        R::new(project.x + 18.0, project.y + 14.0, project_text_w, 22.0),
        14.0, false, t.text, Align::Left);
    p.text(tr("查看源代码、支持设备与更新记录", "Source code, supported devices and updates"),
        R::new(project.x + 18.0, project.y + 41.0, project_text_w, 19.0),
        12.0, false, t.text2, Align::Left);
    draw_button(p, ui, store, store_label, Act::OpenStore, true);
    draw_button(p, ui, repo, "GitHub", Act::OpenRepo, true);

    let heading_y = project.bottom() + 24.0;
    p.text(tr("支持与反馈", "Support & feedback"),
        R::new(x + 2.0, heading_y, w - 4.0, 19.0),
        12.0, true, t.text2, Align::Left);
    let rows = [
        (FeedbackIcon::Message, tr("反馈设备", "Device feedback"),
            tr("设备未识别、电量异常或其他使用问题", "Unrecognized devices, battery issues or other problems"),
            tr("反馈", "Feedback"), Act::DeviceFeedback),
        (FeedbackIcon::File, tr("反馈软件问题", "Software feedback"),
            tr("描述软件问题，附带诊断摘要", "Describe the problem and include a diagnostic summary"),
            tr("反馈", "Feedback"), Act::SoftwareFeedback),
        (FeedbackIcon::History, tr("我的反馈", "My feedback"),
            tr("查看处理进度和回复，补充设备信息", "Track progress, read replies and add device details"),
            tr("查看", "View"), Act::FeedbackHistory),
        (FeedbackIcon::Message, tr("评价 X-Battery", "Review X-Battery"),
            tr("你的好评，是开发者持续更新的最大动力", "Your positive review is the developer's greatest motivation to keep improving"),
            tr("前往", "View"), Act::ReviewStore),
    ];
    let support = R::new(x, heading_y + 29.0, w, row_h * rows.len() as f32);
    p.card(support, 10.0, t.card, t.border);
    for (index, (icon, title, description, label, act)) in rows.into_iter().enumerate() {
        let row = R::new(support.x, support.y + index as f32 * row_h, support.w, row_h);
        if index != 0 {
            p.hline(row.x + 1.0, row.right() - 1.0, row.y, t.border);
        }
        let icon_box = R::new(row.x + 18.0, row.cy() - 17.5, 35.0, 35.0);
        p.round(icon_box, 8.0, sunken);
        feedback_icons::draw(p, icon,
            R::new(icon_box.cx() - 10.0, icon_box.cy() - 10.0, 20.0, 20.0), t.text2);
        let has_unread = act == Act::FeedbackHistory && d.feedback_unread > 0;
        if has_unread {
            p.dot(icon_box.right() - 3.0, icon_box.y + 3.0, 4.0, t.red);
        }
        let text_x = icon_box.right() + 12.0;
        let control = R::new(row.right() - 18.0 - 86.0, row.cy() - 18.0, 86.0, 36.0);
        let text_w = control.x - text_x - 16.0;
        p.text(title, R::new(text_x, row.y + 14.0, text_w, 22.0),
            14.0, false, t.text, Align::Left);
        let unread_desc = if has_unread {
            Some(if crate::i18n::english() {
                format!("{} feedback item(s) have new developer replies", d.feedback_unread)
            } else {
                format!("有 {} 条反馈收到了开发者新回复，点击查看", d.feedback_unread)
            })
        } else {
            None
        };
        p.text(
            unread_desc.as_deref().unwrap_or(description),
            R::new(text_x, row.y + 41.0, text_w, 19.0),
            12.0,
            has_unread,
            if has_unread { t.red } else { t.text2 },
            Align::Left,
        );
        draw_button(p, ui, control, label, act, false);
        if has_unread {
            p.dot(control.right() - 4.0, control.y + 4.0, 3.5, t.red);
        }
    }
    let foot = R::new(x, support.bottom() + 25.0, w, 19.0);
    p.text(tr("X-Battery · Windows 外设电量与设置", "X-Battery · Windows peripheral batteries and settings"),
        foot, 12.0, false, t.text3, Align::Center);
    c.y = foot.bottom();
}

/// 绘制「关闭窗口」确认模态对话框。
pub fn draw_close_dialog(p: &mut Painter, ui: &mut Ui, win_w: f32, win_h: f32) {
    let t = p.t;
    // 半透明遮罩蒙层
    p.rect(R::new(0.0, 0.0, win_w, win_h), 0x7500_0000);

    // 居中卡片
    let w = if crate::i18n::english() { 500.0 } else { 420.0 };
    let h = 240.0;
    let r = R::new((win_w - w) / 2.0, (win_h - h) / 2.0, w, h);
    p.card(r, 12.0, t.card, t.border);

    // 标题与副标题
    p.text(
        crate::tr!("关闭应用"),
        R::new(r.x + 24.0, r.y + 20.0, w - 48.0, 24.0),
        16.0,
        true,
        t.text,
        Align::Left,
    );
    p.text(
        crate::tr!("请选择点击关闭按钮时的操作："),
        R::new(r.x + 24.0, r.y + 48.0, w - 48.0, 20.0),
        12.5,
        false,
        t.text2,
        Align::Left,
    );

    // 单选项 1：最小化到系统托盘
    let opt1 = R::new(r.x + 24.0, r.y + 78.0, w - 48.0, 32.0);
    let sel1 = ui.close_choice == crate::ui::widget::CloseChoice::Minimize;
    p.circle_stroke(opt1.x + 10.0, opt1.cy(), 7.0, if sel1 { t.accent } else { t.border }, 1.5);
    if sel1 {
        p.circle(opt1.x + 10.0, opt1.cy(), 4.0, t.accent);
    }
    p.text(
        crate::tr!("最小化到系统托盘（在后台继续运行）"),
        R::new(opt1.x + 26.0, opt1.y + 4.0, opt1.w - 26.0, 24.0),
        13.0,
        false,
        t.text,
        Align::Left,
    );
    ui.dialog_hot(opt1, Act::SelectCloseChoice(crate::ui::widget::CloseChoice::Minimize));

    // 单选项 2：直接退出程序
    let opt2 = R::new(r.x + 24.0, r.y + 114.0, w - 48.0, 32.0);
    let sel2 = ui.close_choice == crate::ui::widget::CloseChoice::Quit;
    p.circle_stroke(opt2.x + 10.0, opt2.cy(), 7.0, if sel2 { t.accent } else { t.border }, 1.5);
    if sel2 {
        p.circle(opt2.x + 10.0, opt2.cy(), 4.0, t.accent);
    }
    p.text(
        crate::tr!("直接退出程序"),
        R::new(opt2.x + 26.0, opt2.y + 4.0, opt2.w - 26.0, 24.0),
        13.0,
        false,
        t.text,
        Align::Left,
    );
    ui.dialog_hot(opt2, Act::SelectCloseChoice(crate::ui::widget::CloseChoice::Quit));

    // 复选框：记住我的选择
    let cb_r = R::new(r.x + 24.0, r.y + 154.0, w - 48.0, 24.0);
    p.checkbox(
        R::new(cb_r.x + 2.0, cb_r.cy() - 8.0, 16.0, 16.0),
        ui.close_remember,
        true,
    );
    p.text(
        crate::tr!("记住我的选择，下次不再提示"),
        R::new(cb_r.x + 26.0, cb_r.y, cb_r.w - 26.0, 24.0),
        12.5,
        false,
        t.text2,
        Align::Left,
    );
    ui.dialog_hot(cb_r, Act::ToggleCloseRemember);

    // 底部按钮栏：确定 / 取消
    let btn_w = 84.0;
    let btn_h = 32.0;
    let btn_y = r.bottom() - 44.0;
    let confirm_r = R::new(r.right() - 24.0 - btn_w, btn_y, btn_w, btn_h);
    let cancel_r = R::new(confirm_r.x - 12.0 - btn_w, btn_y, btn_w, btn_h);

    // 取消按钮
    p.round(cancel_r, 6.0, t.card);
    p.round_stroke(cancel_r, 6.0, t.border, 1.0);
    p.text(
        crate::tr!("取消"),
        cancel_r,
        13.0,
        false,
        t.text,
        Align::Center,
    );
    ui.dialog_hot(cancel_r, Act::CancelCloseDialog);

    // 确定按钮
    p.round(confirm_r, 6.0, t.accent);
    p.text(
        crate::tr!("确定"),
        confirm_r,
        13.0,
        true,
        0xFFFF_FFFF,
        Align::Center,
    );
    ui.dialog_hot(confirm_r, Act::ConfirmCloseDialog);
}

/// 首次安装「快速上手」单页引导弹窗：一次配好开机自启、关闭常驻、任务栏电量条（左/右）与托盘数字图标，
/// 同时展示托盘快速面板、DPI/回报率切换及右键直达设备详情页的操作指引。
pub fn draw_onboarding_dialog(p: &mut Painter, ui: &mut Ui, win_w: f32, win_h: f32) {
    use crate::settings::TaskbarPosition;
    let t = p.t;
    let en = crate::i18n::english();

    // 半透明遮罩蒙层
    p.rect(R::new(0.0, 0.0, win_w, win_h), 0x7500_0000);

    // 居中卡片（小窗口下自动收窄，避免超出客户区）
    let w = (if en { 548.0_f32 } else { 496.0_f32 }).min((win_w - 32.0).max(360.0));
    let h = (if en { 496.0_f32 } else { 472.0_f32 }).min((win_h - 24.0).max(400.0));
    let r = R::new((win_w - w) / 2.0, (win_h - h) / 2.0, w, h);
    p.card(r, 12.0, t.card, t.border);

    let pad = 24.0;
    let inner_w = w - pad * 2.0;
    let mut y = r.y + 20.0;

    // 标题与副标题
    p.text(
        crate::tr!("欢迎使用 X-Battery"),
        R::new(r.x + pad, y, inner_w, 26.0),
        17.0,
        true,
        t.text,
        Align::Left,
    );
    y += 28.0;
    p.text_wrap(
        crate::tr!("完成几项常用设置，随时在任务栏查看电量与调节外设。"),
        R::new(r.x + pad, y, inner_w, if en { 34.0 } else { 22.0 }),
        12.5,
        t.text2,
    );
    y += if en { 38.0 } else { 28.0 };

    // 勾选 1：开机自动启动
    let row1 = R::new(r.x + pad, y, inner_w, 42.0);
    p.checkbox(
        R::new(row1.x + 2.0, row1.y + 4.0, 16.0, 16.0),
        ui.onboarding.autostart,
        true,
    );
    p.text(
        crate::tr!("开机自动启动"),
        R::new(row1.x + 26.0, row1.y + 1.0, row1.w - 26.0, 20.0),
        13.0,
        true,
        t.text,
        Align::Left,
    );
    p.text(
        crate::tr!("开机后静默常驻后台，无需每次手动打开。"),
        R::new(row1.x + 26.0, row1.y + 22.0, row1.w - 26.0, 18.0),
        11.5,
        false,
        t.text3,
        Align::Left,
    );
    ui.dialog_hot(row1, Act::ToggleOnboardingAutoStart);
    y += 46.0;

    // 勾选 2：关闭主窗口时后台常驻
    let row2 = R::new(r.x + pad, y, inner_w, 42.0);
    p.checkbox(
        R::new(row2.x + 2.0, row2.y + 4.0, 16.0, 16.0),
        ui.onboarding.minimize_on_close,
        true,
    );
    p.text(
        crate::tr!("关闭主窗口时后台常驻"),
        R::new(row2.x + 26.0, row2.y + 1.0, row2.w - 26.0, 20.0),
        13.0,
        true,
        t.text,
        Align::Left,
    );
    p.text(
        crate::tr!("点击右上角关闭仅隐藏主窗口，保留任务栏电量条与托盘。"),
        R::new(row2.x + 26.0, row2.y + 22.0, row2.w - 26.0, 18.0),
        11.5,
        false,
        t.text3,
        Align::Left,
    );
    ui.dialog_hot(row2, Act::ToggleOnboardingMinimize);
    y += 46.0;

    // 勾选 3：在任务栏显示电量 + 同行右侧紧凑「左侧 / 右侧」位置切换
    let pos_w = if en { 56.0 } else { 52.0 };
    let pos_gap = 6.0;
    let pos_total_w = pos_w * 2.0 + pos_gap;
    let row3_text_w = (inner_w - 26.0 - pos_total_w - 10.0).max(140.0);
    let row3_hit = R::new(r.x + pad, y, inner_w - pos_total_w - 8.0, 42.0);
    p.checkbox(
        R::new(row3_hit.x + 2.0, row3_hit.y + 4.0, 16.0, 16.0),
        ui.onboarding.taskbar_strip,
        true,
    );
    p.text(
        crate::tr!("在任务栏显示电量"),
        R::new(row3_hit.x + 26.0, row3_hit.y + 1.0, row3_text_w, 20.0),
        13.0,
        true,
        t.text,
        Align::Left,
    );
    p.text(
        crate::tr!("直接在任务栏显示多台设备图标与实时电量，可选左侧或右侧。"),
        R::new(row3_hit.x + 26.0, row3_hit.y + 22.0, inner_w - 26.0, 18.0),
        11.5,
        false,
        t.text3,
        Align::Left,
    );
    ui.dialog_hot(row3_hit, Act::ToggleOnboardingTaskbar);

    let pos_y = y;
    let pos_h = 24.0;
    let pos_x0 = r.right() - pad - pos_total_w;
    for (idx, (pos, label)) in [
        (TaskbarPosition::Left, crate::tr!("左侧")),
        (TaskbarPosition::Right, crate::tr!("右侧")),
    ]
    .into_iter()
    .enumerate()
    {
        let seg_r = R::new(pos_x0 + idx as f32 * (pos_w + pos_gap), pos_y, pos_w, pos_h);
        let enabled = ui.onboarding.taskbar_strip;
        let active = enabled && ui.onboarding.taskbar_position == pos;
        let act = Act::SelectOnboardingTaskbarPos(pos);
        let hovered = enabled && ui.hover == Some(act);
        let bg = if active {
            with_alpha(t.accent, 0x24)
        } else if hovered {
            t.bg_sunken
        } else {
            t.card
        };
        let border = if active { t.accent } else { t.border };
        let fg = if !enabled {
            t.text3
        } else if active {
            t.accent
        } else {
            t.text2
        };
        p.round(seg_r, 6.0, bg);
        p.round_stroke(seg_r, 6.0, border, if active { 1.3 } else { 1.0 });
        p.text(label, seg_r, 11.5, active, fg, Align::Center);
        if enabled {
            ui.dialog_hot(seg_r, act);
        }
    }
    y += 46.0;

    // 首次使用时也可直接选择一个双设备图标。
    let row4 = R::new(r.x + pad, y, inner_w, 46.0);
    p.text(
        crate::tr!("托盘显示样式"),
        R::new(row4.x + 2.0, row4.y, row4.w - 2.0, 20.0),
        13.0, true, t.text, Align::Left,
    );
    let item_w = (inner_w - 18.0) / 4.0;
    for (index, style) in crate::settings::TrayIconStyle::ALL.into_iter().enumerate() {
        let label = style.label();
        let rect = R::new(row4.x + index as f32 * (item_w + 6.0), row4.y + 22.0, item_w, 24.0);
        let active = ui.onboarding.tray_style == style;
        p.round(rect, 6.0, if active { with_alpha(t.accent, 0x24) } else { t.card });
        p.round_stroke(rect, 6.0, if active { t.accent } else { t.border }, 1.0);
        p.text(label, rect, 11.5, active, if active { t.accent } else { t.text2 }, Align::Center);
        ui.dialog_hot(rect, Act::SelectOnboardingTrayStyle(style));
    }
    y += 56.0;

    // 快捷操作指引卡片（托盘快捷面板 + DPI/回报率切换 + 右键直达设备详情）
    let tips_bottom = r.bottom() - 56.0;
    let tips_h = (tips_bottom - y).max(108.0);
    let tips_r = R::new(r.x + pad, y, inner_w, tips_h);
    p.round(tips_r, 10.0, t.bg_sunken);
    p.round_stroke(tips_r, 10.0, t.border, 1.0);
    p.text(
        crate::tr!("快捷操作指引"),
        R::new(tips_r.x + 14.0, tips_r.y + 10.0, tips_r.w - 28.0, 20.0),
        12.5,
        true,
        t.text,
        Align::Left,
    );
    let tips = [
        crate::tr!("• 左键单击任务栏电量条或托盘图标，展开快速面板查看全部设备。"),
        crate::tr!("• 在快速面板左键点击设备可原地展开抽屉，支持型号可直接切换 DPI 与回报率。"),
        crate::tr!("• 右键点击快速面板中的设备行，可直达该设备的详情与设置页。"),
    ];
    let mut ty = tips_r.y + 34.0;
    let line_step = ((tips_r.bottom() - 10.0 - ty) / 3.0).max(24.0);
    for tip in tips {
        p.text_wrap(
            tip,
            R::new(tips_r.x + 14.0, ty, tips_r.w - 28.0, line_step),
            11.5,
            t.text2,
        );
        ty += line_step;
    }

    // 底部按钮栏：跳过 / 应用并开始使用
    let apply_label = crate::tr!("应用并开始使用");
    let skip_label = crate::tr!("跳过");
    let apply_w = (p.measure(apply_label, 13.0, true).0 + 32.0).max(126.0);
    let skip_w = (p.measure(skip_label, 13.0, false).0 + 28.0).max(78.0);
    let btn_h = 34.0;
    let btn_y = r.bottom() - 46.0;
    let apply_r = R::new(r.right() - pad - apply_w, btn_y, apply_w, btn_h);
    let skip_r = R::new(apply_r.x - 10.0 - skip_w, btn_y, skip_w, btn_h);

    let skip_hovered = ui.hover == Some(Act::SkipOnboarding);
    p.round(skip_r, 7.0, if skip_hovered { t.bg_sunken } else { t.card });
    p.round_stroke(skip_r, 7.0, t.border, 1.0);
    p.text(skip_label, skip_r, 13.0, false, t.text, Align::Center);
    ui.dialog_hot(skip_r, Act::SkipOnboarding);

    let apply_hovered = ui.hover == Some(Act::ApplyOnboarding);
    p.round(
        apply_r,
        7.0,
        if apply_hovered {
            with_alpha(t.accent, 0xE0)
        } else {
            t.accent
        },
    );
    p.text(apply_label, apply_r, 13.0, true, 0xFFFF_FFFF, Align::Center);
    ui.dialog_hot(apply_r, Act::ApplyOnboarding);
}

#[cfg(test)]
mod compact_path_tests {
    use super::compact_path;

    #[test]
    fn shortened_paths_preserve_unicode_prefix_and_filename() {
        let path = format!("C:\\{}\\history.jsonl", "电量历史资料".repeat(10));
        let shortened = compact_path(&path, 36);
        let prefix: String = path.chars().take(12).collect();
        assert_eq!(shortened.chars().count(), 36);
        assert!(shortened.starts_with(&prefix));
        assert!(shortened.ends_with("\\history.jsonl"));
        assert!(shortened.contains("..."));
    }

    #[test]
    fn short_paths_are_unchanged_and_small_limits_do_not_panic() {
        assert_eq!(compact_path("C:\\data", 36), "C:\\data");
        for max_len in 0..16 {
            assert!(compact_path("C:\\很长的历史文件保存路径\\history.jsonl", max_len).chars().count() <= max_len);
        }
    }
}
