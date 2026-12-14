use super::*;

// ───────────────────────── 电量页 ─────────────────────────

fn home_device_labels_with_threshold(
    reading: &crate::device::DeviceReading,
    low_threshold: u8,
) -> (&'static str, &'static str) {
    if reading.is_discovering() {
        return (crate::ui::feedback::text("已发现", "Discovered"),
            crate::ui::feedback::text("正在确认连接与电量", "Checking connection and battery"));
    }
    if reading.quality == crate::device::ReadingQuality::Unavailable {
        return (crate::ui::feedback::text("暂未读到电量", "Battery unavailable"),
            crate::ui::feedback::text("请唤醒设备或检查连接后刷新", "Wake the device or check its connection, then refresh"));
    }
    let status = if !reading.connected {
        crate::tr!("未连接")
    } else if reading.is_charging() {
        crate::tr!("正在充电")
    } else {
        crate::tr!("已连接")
    };
    let hint = if !reading.connected {
        crate::tr!("连接后更新读数")
    } else if reading.is_charging() {
        crate::tr!("正在为设备充电")
    } else if let Some(level) = reading.coarse_level() {
        crate::i18n::battery_level(level)
    } else if reading.is_low_below(low_threshold) {
        crate::tr!("电量偏低")
    } else if reading.display_percent().is_some() {
        crate::tr!("使用中")
    } else {
        crate::tr!("电量未知")
    };
    (status, hint)
}

#[cfg(test)]
fn home_device_labels(reading: &crate::device::DeviceReading) -> (&'static str, &'static str) {
    home_device_labels_with_threshold(reading, crate::settings::DEFAULT_LOW_BATTERY_THRESHOLD)
}

fn home_empty_message(discovery_pending: bool) -> &'static str {
    if discovery_pending {
        crate::ui::feedback::text("正在查找设备…", "Finding devices…")
    } else {
        crate::tr!("连接设备后会自动显示。")
    }
}


#[allow(clippy::too_many_arguments)]
fn home_device_card(
    p: &mut Painter,
    ui: &mut Ui,
    d: &Data,
    dev: &crate::device::DeviceReading,
    index: usize,
    r: R,
    is_target: bool,
    is_ghost: bool,
    lift: f32,
) {
    let t = p.t;
    if is_ghost {
        p.round(
            R::new(r.x + 2.0, r.y + 4.0 + lift * 2.0, r.w, r.h),
            12.0,
            with_alpha(t.text, (18.0 + lift * 18.0) as u8),
        );
    }
    let is_hovered = !is_ghost && ui.device_drag.is_none() && ui.hover == Some(Act::SelectDevice(index));
    let anim_progress = {
        let value = ui.card_hover_anims.entry(dev.key.clone()).or_insert(0.0);
        let target = if is_hovered { 1.0f32 } else { 0.0f32 };
        if (*value - target).abs() > 0.005 {
            let step = 0.14f32;
            if *value < target {
                *value = (*value + step).min(target);
            } else {
                *value = (*value - step).max(target);
            }
            ui.anim_hint = true;
        } else {
            *value = target;
        }
        *value
    };
    let ease = anim_progress * (2.0 - anim_progress);
    if ease > 0.01 && !is_ghost {
        p.round(
            R::new(r.x, r.y + 1.0, r.w, r.h),
            10.0,
            with_alpha(t.accent, (0x14 as f32 * ease) as u8),
        );
    }
    let card_background = lerp_argb(t.card, t.card_hover, ease);
    let card_border = if is_target || is_ghost {
        t.accent
    } else {
        lerp_argb(t.border, t.accent, ease)
    };
    p.card(r, 10.0, card_background, card_border);
    if !is_ghost {
        ui.hot(r, Act::SelectDevice(index));
    }
    let kind = d.cfg.device_kind(dev);
    let kind_label = kind.label();
    let displayed = dev.display_percent();
    let charging = dev.is_charging();
    let connected = dev.connected;
    let low_threshold = d.cfg.low_battery_threshold_for(&dev.key);
    let color = ring_color(
        t,
        connected,
        charging,
        displayed.map_or(100, |percent| percent.value),
        low_threshold,
    );
    let info_x = r.x + 20.0;
    let text_width = (r.w - 110.0).max(80.0);
    let icon_color = if !connected {
        t.text3
    } else if is_hovered || is_ghost {
        t.accent
    } else {
        t.text2
    };
    let first_line_y = r.y + 18.0;
    crate::ui::panel_icons::draw(
        p,
        crate::ui::panel_icons::Icon::Device(kind),
        R::new(info_x - 2.0, first_line_y - 2.0, 16.0, 16.0),
        icon_color,
        0.0,
    );
    p.text(
        kind_label,
        R::new(info_x + 17.0, first_line_y - 2.0, 36.0, 18.0),
        11.5,
        false,
        if connected { t.text2 } else { t.text3 },
        Align::Left,
    );
    p.text(
        "·",
        R::new(info_x + 48.0, first_line_y - 2.0, 10.0, 18.0),
        11.5,
        false,
        t.text3,
        Align::Center,
    );
    let dot_x = info_x + 62.0;
    let dot_center_y = first_line_y + 7.0;
    if !connected {
        p.circle(dot_x, dot_center_y, 3.0, t.text3);
    } else if charging {
        p.circle(dot_x, dot_center_y, 5.0, with_alpha(t.green, 0x38));
        p.circle(dot_x, dot_center_y, 3.2, t.green);
    } else {
        p.circle(dot_x, dot_center_y, 3.0, t.accent);
    }
    let (status, hint) = home_device_labels_with_threshold(dev, low_threshold);
    p.text(
        status,
        R::new(dot_x + 8.0, first_line_y - 2.0, text_width - 70.0, 18.0),
        11.5,
        charging,
        if charging { t.green } else if connected { t.text2 } else { t.text3 },
        Align::Left,
    );
    p.text(
        d.cfg.device_name(dev),
        R::new(info_x, r.y + 42.0, text_width, 24.0),
        15.5,
        true,
        t.text,
        Align::Left,
    );
    p.text(
        hint,
        R::new(info_x, r.y + 74.0, text_width, 20.0),
        12.0,
        false,
        if dev.is_low_below(low_threshold) { t.warn } else { t.text2 },
        Align::Left,
    );
    let ring_center_x = r.right() - 56.0;
    let ring_center_y = r.cy();
    let ring_radius = 32.0;
    p.ring(
        ring_center_x,
        ring_center_y,
        ring_radius,
        4.2,
        displayed.map_or(0, |percent| percent.value) as f32 / 100.0,
        color,
        color,
        t.track,
    );
    p.text(
        &dev.battery_text(true),
        R::new(ring_center_x - 30.0, ring_center_y - 11.0, 60.0, 22.0),
        if displayed.is_some_and(|percent| percent.approximate) { 15.0 } else { 18.0 },
        true,
        if connected { t.text } else { t.text3 },
        Align::Center,
    );
}

/// 首页是否应展示「开启开机自启」轻量引导条。
///
/// 仅在用户未关闭过该提示、当前明确处于 `Disabled`（不含首帧 `Unknown`、用户已在系统设置禁用或组策略禁用）
/// 且未与商店更新卡片同时出现时展示，确保不闪烁、不打扰。
fn should_show_autostart_prompt(
    dismissed: bool,
    state: crate::autostart::AutoStartState,
    showing_update: bool,
) -> bool {
    !dismissed
        && !showing_update
        && state == crate::autostart::AutoStartState::Disabled
}

/// 绘制首页轻量「开启开机自启」引导卡片（窄窗自动换行，不裁切文字）。
fn autostart_prompt_card(p: &mut Painter, ui: &mut Ui, area: R) -> f32 {
    let t = p.t;
    let title = crate::tr!("开启开机自启");
    let desc = crate::tr!("开机后自动在后台常驻，随时在任务栏查看外设电量。");
    let enable_label = crate::tr!("开启自启");
    let dismiss_label = crate::tr!("暂不开启");

    let enable_w = (p.measure(enable_label, 12.5, true).0 + 28.0).max(84.0);
    let dismiss_w = (p.measure(dismiss_label, 12.5, false).0 + 24.0).max(76.0);
    let btns_w = enable_w + dismiss_w + 10.0;
    let inline = area.w - 36.0 - btns_w >= 260.0;

    let card_h = if inline { 68.0 } else { 112.0 };
    let card = R::new(area.x, area.y, area.w, card_h);
    p.card(card, 12.0, t.card, t.border);

    if inline {
        let text_w = (card.w - 36.0 - btns_w - 16.0).max(120.0);
        p.text(
            title,
            R::new(card.x + 18.0, card.y + 13.0, text_w, 22.0),
            13.5,
            true,
            t.text,
            Align::Left,
        );
        p.text(
            desc,
            R::new(card.x + 18.0, card.y + 37.0, text_w, 18.0),
            12.0,
            false,
            t.text2,
            Align::Left,
        );
        let btn_y = card.y + (card_h - 32.0) * 0.5;
        let enable_r = R::new(card.right() - 18.0 - enable_w, btn_y, enable_w, 32.0);
        let dismiss_r = R::new(enable_r.x - 10.0 - dismiss_w, btn_y, dismiss_w, 32.0);
        button(p, ui, dismiss_r, dismiss_label, false, Act::DismissAutoStartPrompt);
        button(p, ui, enable_r, enable_label, true, Act::EnableAutoStartPrompt);
    } else {
        let text_w = (card.w - 36.0).max(120.0);
        p.text(
            title,
            R::new(card.x + 18.0, card.y + 13.0, text_w, 22.0),
            13.5,
            true,
            t.text,
            Align::Left,
        );
        p.text_wrap(
            desc,
            R::new(card.x + 18.0, card.y + 37.0, text_w, 30.0),
            12.0,
            t.text2,
        );
        let btn_y = card.bottom() - 42.0;
        let enable_r = R::new(card.x + 18.0, btn_y, enable_w, 30.0);
        let dismiss_r = R::new(enable_r.right() + 10.0, btn_y, dismiss_w, 30.0);
        button(p, ui, enable_r, enable_label, true, Act::EnableAutoStartPrompt);
        button(p, ui, dismiss_r, dismiss_label, false, Act::DismissAutoStartPrompt);
    }
    card_h
}

/// 首页引导条：检测到已连接但无电量（任务栏显示为「—」）的设备时，引导用户一键关闭任务栏显示。
fn no_battery_taskbar_prompt_card(
    p: &mut Painter,
    ui: &mut Ui,
    d: &Data,
    dash_devices: &[&crate::device::DeviceReading],
    area: R,
) -> f32 {
    let t = p.t;
    let title = crate::ui::feedback::text(
        "任务栏中存在无电量设备（显示为「—」）",
        "Devices without battery show \"—\" on the taskbar",
    );
    let first_name = dash_devices
        .first()
        .map(|dev| d.cfg.device_name(dev))
        .unwrap_or("");
    let desc = if dash_devices.len() == 1 {
        if crate::i18n::english() {
            format!("\"{first_name}\" has no battery reading (battery-less or unsupported). Hide it from the taskbar, or restore anytime in device details.")
        } else {
            format!("「{first_name}」未读到电量（可能无电池或暂不支持），可关闭其任务栏显示，随时在设备详情恢复。")
        }
    } else if crate::i18n::english() {
        format!("\"{first_name}\" and {} other devices have no battery reading. Hide them from the taskbar, or restore anytime in device details.", dash_devices.len() - 1)
    } else {
        format!("「{first_name}」等 {} 台设备未读到电量，可一键关闭它们的任务栏显示，随时在设备详情恢复。", dash_devices.len())
    };
    let hide_label = crate::ui::feedback::text("关闭任务栏显示", "Hide from taskbar");
    let dismiss_label = crate::ui::feedback::text("不再提示", "Keep showing");

    let hide_w = (p.measure(hide_label, 12.5, true).0 + 28.0).max(108.0);
    let dismiss_w = (p.measure(dismiss_label, 12.5, false).0 + 24.0).max(76.0);
    let btns_w = hide_w + dismiss_w + 10.0;
    let inline = area.w - 36.0 - btns_w >= 260.0;

    let card_h = if inline { 68.0 } else { 114.0 };
    let card = R::new(area.x, area.y, area.w, card_h);
    p.card(card, 12.0, t.card, t.border);

    if inline {
        let text_w = (card.w - 36.0 - btns_w - 16.0).max(120.0);
        p.text(
            title,
            R::new(card.x + 18.0, card.y + 13.0, text_w, 22.0),
            13.5,
            true,
            t.text,
            Align::Left,
        );
        p.text(
            &desc,
            R::new(card.x + 18.0, card.y + 37.0, text_w, 18.0),
            12.0,
            false,
            t.text2,
            Align::Left,
        );
        let btn_y = card.y + (card_h - 32.0) * 0.5;
        let hide_r = R::new(card.right() - 18.0 - hide_w, btn_y, hide_w, 32.0);
        let dismiss_r = R::new(hide_r.x - 10.0 - dismiss_w, btn_y, dismiss_w, 32.0);
        button(p, ui, dismiss_r, dismiss_label, false, Act::DismissNoBatteryTaskbarPrompt);
        button(p, ui, hide_r, hide_label, true, Act::HideNoBatteryFromTaskbar);
    } else {
        let text_w = (card.w - 36.0).max(120.0);
        p.text(
            title,
            R::new(card.x + 18.0, card.y + 13.0, text_w, 22.0),
            13.5,
            true,
            t.text,
            Align::Left,
        );
        p.text_wrap(
            &desc,
            R::new(card.x + 18.0, card.y + 37.0, text_w, 34.0),
            12.0,
            t.text2,
        );
        let btn_y = card.bottom() - 42.0;
        let hide_r = R::new(card.x + 18.0, btn_y, hide_w, 30.0);
        let dismiss_r = R::new(hide_r.right() + 10.0, btn_y, dismiss_w, 30.0);
        button(p, ui, hide_r, hide_label, true, Act::HideNoBatteryFromTaskbar);
        button(p, ui, dismiss_r, dismiss_label, false, Act::DismissNoBatteryTaskbarPrompt);
    }
    card_h
}

/// 设备详情页快捷引导：当前设备未读到电量且仍在任务栏显示为「—」时，提供一键隐藏按钮。
fn detail_no_battery_taskbar_hint(p: &mut Painter, ui: &mut Ui, c: &mut Cursor) {
    let t = p.t;
    c.y += 14.0;
    let btn_label = crate::ui::feedback::text("关闭任务栏显示", "Hide from taskbar");
    let btn_w = (p.measure(btn_label, 12.5, true).0 + 26.0).max(116.0);
    let inline = c.w - 36.0 - btn_w >= 220.0;
    let card_h = if inline { 54.0 } else { 94.0 };
    let card = c.card(p, card_h);
    let msg = crate::ui::feedback::text(
        "此设备未读到电量（可能无内置电池或暂不支持），任务栏正显示为「—」。",
        "No battery reading for this device (battery-less or unsupported); it currently shows \"—\" on the taskbar.",
    );
    if inline {
        let text_w = (card.w - 36.0 - btn_w - 14.0).max(120.0);
        p.text(
            msg,
            R::new(card.x + 18.0, card.y, text_w, card.h),
            12.0,
            false,
            t.text2,
            Align::Left,
        );
        let btn_r = R::new(card.right() - 18.0 - btn_w, card.cy() - 15.0, btn_w, 30.0);
        button(p, ui, btn_r, btn_label, true, Act::ToggleDeviceTaskbar);
    } else {
        let text_w = (card.w - 36.0).max(120.0);
        p.text_wrap(
            msg,
            R::new(card.x + 18.0, card.y + 12.0, text_w, 36.0),
            12.0,
            t.text2,
        );
        let btn_r = R::new(card.x + 18.0, card.bottom() - 40.0, btn_w, 28.0);
        button(p, ui, btn_r, btn_label, true, Act::ToggleDeviceTaskbar);
    }
    c.y = card.bottom();
}

/// 首页仅展示设备读数，点击进入该设备的详情。
pub(super) fn home(p: &mut Painter, ui: &mut Ui, d: &Data, _f: &Frame, c: &mut Cursor) {
    let t = p.t;
    page_heading(p, ui, c, crate::tr!("设备"), None);
    p.text(
        crate::tr!("所有设备的电量，一眼就好。"),
        R::new(c.x, c.y - 14.0, c.w, 20.0),
        12.0,
        false,
        t.text2,
        Align::Left,
    );
    c.y += 25.0;
    let showing_update = ui.show_home_update(&d.store);
    if showing_update {
        c.y += crate::ui::store_updates::card(p, ui, &d.store, R::new(c.x, c.y, c.w, 0.0), true) + 18.0;
    } else if should_show_autostart_prompt(
        d.cfg.autostart_prompt_dismissed,
        d.autostart_state,
        showing_update,
    ) {
        c.y += autostart_prompt_card(p, ui, R::new(c.x, c.y, c.w, 0.0)) + 16.0;
    } else if !d.cfg.no_battery_taskbar_prompt_dismissed {
        let dash_devices: Vec<_> = d
            .readings
            .iter()
            .filter(|dev| crate::gui::taskbar_shows_dash(dev, d.cfg))
            .collect();
        if !dash_devices.is_empty() {
            c.y += no_battery_taskbar_prompt_card(p, ui, d, &dash_devices, R::new(c.x, c.y, c.w, 0.0)) + 16.0;
        }
    }
    if d.readings.is_empty() {
        if d.discovery_pending {
            p.text(
                home_empty_message(true),
                R::new(c.x, c.y + 32.0, c.w, 30.0),
                14.0,
                false,
                t.text3,
                Align::Center,
            );
            c.y += 100.0;
        } else {
            // 首次扫描完成后仍未检测到设备，在首页展示内联引导卡片，一键反馈适配或重新扫描。
            let card_h = 152.0;
            let card = R::new(c.x, c.y + 12.0, c.w, card_h);
            p.card(card, 12.0, t.card, t.border);
            let title = crate::ui::feedback::text("没有识别到你的设备？", "Device not detected?");
            let desc = crate::ui::feedback::text(
                "请确认接收器已连接并唤醒设备；如仍未显示，可点击下方按钮自动附带设备诊断日志，立即反馈给开发者适配。",
                "Make sure the receiver is connected and your device is awake. If it still doesn't show up, click below to report it with anonymized diagnostics.",
            );
            p.text(
                title,
                R::new(card.x + 22.0, card.y + 22.0, card.w - 44.0, 24.0),
                15.0,
                true,
                t.text,
                Align::Left,
            );
            p.text_wrap(
                desc,
                R::new(card.x + 22.0, card.y + 52.0, card.w - 44.0, 40.0),
                12.5,
                t.text2,
            );
            let fb_label = crate::ui::feedback::text("立即反馈给开发者", "Report to developer");
            let rescan_label = crate::ui::feedback::text("重新扫描", "Rescan");
            let fb_w = (p.measure(fb_label, 12.5, true).0 + 30.0).max(132.0);
            let rescan_w = (p.measure(rescan_label, 12.5, false).0 + 26.0).max(88.0);
            let btn_y = card.bottom() - 48.0;
            let fb_r = R::new(card.x + 22.0, btn_y, fb_w, 32.0);
            let rescan_r = R::new(fb_r.right() + 10.0, btn_y, rescan_w, 32.0);
            button(p, ui, fb_r, fb_label, true, Act::DeviceFeedback);
            button(p, ui, rescan_r, rescan_label, false, Act::RefreshDevices);
            c.y = card.bottom() + 20.0;
        }
        return;
    }
    let columns = if c.w < 420.0 { 1 } else { 2 };
    let gap = 16.0;
    let width = (c.w - gap * (columns - 1) as f32) / columns as f32;
    let height = 116.0;
    let drag = ui.device_drag;
    let reflow = drag
        .map(|drag| {
            (drag.target_changed_at.elapsed().as_secs_f32() * 1000.0 / 150.0).clamp(0.0, 1.0)
        })
        .unwrap_or(1.0);
    let reflow = reflow * reflow * (3.0 - 2.0 * reflow);
    let slot_rect = |slot: usize| {
        R::new(
            c.x + (slot % columns) as f32 * (width + gap),
            c.y + (slot / columns) as f32 * (height + gap),
            width,
            height,
        )
    };
    let flow_index = |source: usize, target: usize, index: usize| {
        if source < target && index > source && index <= target {
            index - 1
        } else if source > target && index >= target && index < source {
            index + 1
        } else {
            index
        }
    };
    if let Some(drag) = drag {
        let target_rect = slot_rect(drag.target);
        p.round(target_rect, 10.0, with_alpha(t.accent, 0x0A));
        p.round_stroke(target_rect, 10.0, with_alpha(t.accent, 0x60), 1.2);
    }
    for (index, dev) in d.readings.iter().enumerate() {
        if drag.is_some_and(|drag| drag.source == index) {
            continue;
        }
        let r = if let Some(drag) = drag {
            let before = slot_rect(flow_index(drag.source, drag.previous_target, index));
            let after = slot_rect(flow_index(drag.source, drag.target, index));
            R::new(
                before.x + (after.x - before.x) * reflow,
                before.y + (after.y - before.y) * reflow,
                width,
                height,
            )
        } else {
            slot_rect(index)
        };
        home_device_card(
            p,
            ui,
            d,
            dev,
            index,
            r,
            false,
            false,
            0.0,
        );
    }
    if let Some(drag) = drag {
        if let Some(dev) = d.readings.get(drag.source) {
            let lift =
                (drag.started_at.elapsed().as_secs_f32() * 1000.0 / 120.0).clamp(0.0, 1.0);
            let r = R::new(
                (drag.pointer_x - drag.grab_dx).clamp(c.x, c.x + c.w - width),
                drag.pointer_y - drag.grab_dy,
                width,
                height,
            );
            home_device_card(p, ui, d, dev, drag.source, r, false, true, lift);
            if lift < 1.0 || reflow < 1.0 {
                ui.anim_hint = true;
            }
        }
        // 拖拽中的卡片会移动，但目标判定始终使用原始卡片槽位，
        // 否则热区跟着动画跑，鼠标会在两个目标之间来回跳。
        for index in 0..d.readings.len() {
            ui.hot(slot_rect(index), Act::SelectDevice(index));
        }
    }
    c.y += d.readings.len().div_ceil(columns) as f32 * (height + gap);
}

pub(super) fn battery(p: &mut Painter, ui: &mut Ui, d: &Data, _f: &Frame, c: &mut Cursor) {
    let t = p.t;
    let selected = d.selected;
    let discovering = selected.is_some_and(|reading| reading.is_discovering());
    let unavailable = selected.is_some_and(|reading| reading.quality == crate::device::ReadingQuality::Unavailable);
    let displayed = match selected {
        Some(reading) => reading.display_percent(),
        None => d.state.map(|state| crate::device::BatteryPercent { value: state.power, approximate: false }),
    };
    let known_level = displayed.map(|p| p.value);
    let level = known_level.unwrap_or(0);
    let connected = selected.map(|r| r.connected).unwrap_or(d.state.is_some());
    let charging = selected.is_some_and(|r| r.is_charging());
    let hero = c.card(p, 175.0);
    let detail_threshold = selected
        .map(|reading| d.cfg.low_battery_threshold_for(&reading.key))
        .unwrap_or(d.cfg.low_battery_threshold);
    let color = ring_color(
        t,
        connected,
        charging,
        known_level.unwrap_or(100),
        detail_threshold,
    );
    let cx = hero.x + 84.0;
    let cy = hero.y + 87.0;
    p.ring(
        cx,
        cy,
        54.0,
        5.5,
        level as f32 / 100.0,
        color,
        color,
        t.track,
    );
    p.text(
        &displayed.map(|level| level.label(true)).unwrap_or_else(|| "—".into()),
        R::new(cx - 50.0, cy - 23.0, 100.0, 37.0),
        if displayed.is_some_and(|p| p.approximate) { 25.0 } else { 30.0 },
        false,
        t.text,
        Align::Center,
    );
    let status = if discovering {
        crate::ui::feedback::text("已发现", "Discovered")
    } else if unavailable {
        crate::ui::feedback::text("暂未读到电量", "Battery unavailable")
    } else if !connected {
        crate::tr!("未连接")
    } else if charging {
        crate::tr!("正在充电")
    } else if let Some(level) = selected.and_then(|reading| reading.coarse_level()) {
        crate::i18n::battery_level(level)
    } else {
        if known_level.is_some() { crate::tr!("使用中") } else { crate::tr!("电量未知") }
    };
    p.text(
        status,
        R::new(cx - 59.0, cy + 19.0, 118.0, 17.0),
        11.0,
        false,
        t.text2,
        Align::Center,
    );
    let x = hero.x + 166.0;
    let remaining = if discovering {
        crate::ui::feedback::text("正在确认连接与电量", "Checking connection and battery").to_string()
    } else if unavailable {
        crate::ui::feedback::text("请唤醒设备或检查连接后刷新", "Wake the device or check its connection, then refresh").to_string()
    } else if !connected {
        crate::tr!("等待设备连接").to_string()
    } else if d.estimate.known && d.estimate.percent_per_hour > 0.0 {
        d.estimate.localized_text()
    } else if d.estimate.known {
        crate::trf!("预计还能使用 {}", d.estimate.localized_short_text())
    } else if charging {
        crate::tr!("正在为设备充电").to_string()
    } else {
        crate::tr!("电量状态").to_string()
    };
    p.text(
        &remaining,
        R::new(x, hero.y + 42.0, hero.right() - x - 20.0, 28.0),
        18.0,
        false,
        t.text,
        Align::Left,
    );
    let link = if discovering {
        ""
    } else if connected {
        link_text(d)
    } else {
        crate::tr!("连接后更新读数")
    };
    p.text(
        link,
        R::new(x, hero.y + 84.0, hero.right() - x - 20.0, 22.0),
        12.0,
        false,
        t.text2,
        Align::Left,
    );
    if let Some(st) = d.state.filter(|_| !discovering) {
        if selected.is_some_and(|r| d.cfg.device_kind(r) == crate::tray_prefs::TrayKind::Mouse) {
            p.text(
                &format!(
                    "{} DPI  ·  {}",
                    st.dpi(cur_stage(st)),
                    crate::proto::poll_name(st.poll_code)
                ),
                R::new(x, hero.y + 116.0, hero.right() - x - 20.0, 20.0),
                12.0,
                false,
                t.text2,
                Align::Left,
            );
        }
    } else if let Some(basic) = d.basic.filter(|_| !discovering) {
        if selected.is_some_and(|reading| d.cfg.device_kind(reading) == crate::tray_prefs::TrayKind::Mouse) {
            let mut parts = Vec::new();
            if basic.target.backend == crate::backends::BackendId::AulaSc580Se && basic.connected {
                if let Some(stage) = basic.dpi.active_stage {
                    parts.push(crate::trf!("档位 {}", stage + 1));
                } else {
                    parts.push(crate::tr!("按鼠标 DPI 键查看当前档位").into());
                }
            }
            if let Some(dpi) = basic.dpi.current {
                parts.push(format!("{dpi} DPI"));
            }
            if let Some(hz) = basic.polling_rate.current {
                parts.push(format!("{hz} Hz"));
            }
            if !parts.is_empty() {
                p.text(
                    &parts.join("  ·  "),
                    R::new(x, hero.y + 116.0, hero.right() - x - 20.0, 20.0),
                    12.0,
                    false,
                    t.text2,
                    Align::Left,
                );
            }
        }
    }
    c.y = hero.bottom();
    if selected.is_some_and(|r| crate::gui::taskbar_shows_dash(r, d.cfg)) {
        detail_no_battery_taskbar_hint(p, ui, c);
    }
    if selected.is_some_and(|r| d.cfg.device_kind(r) == crate::tray_prefs::TrayKind::Headset) {
        headset_audio(p, ui, d, c);
    }
    device_tray_settings(p, ui, d, c);
    if !discovering && d.basic.is_none() && d.state.is_some()
        && selected.is_some_and(|reading| d.cfg.device_kind(reading) == crate::tray_prefs::TrayKind::Mouse)
    {
        rog_battery_settings(p, ui, d, c);
    }

    c.h2(p, crate::tr!("历史记录"), false);

    let chart = c.card(p, 220.0);
    draw_chart(p, chart, d, ui);
    // 卡片不会自己推进游标（它的返回值才是位置），必须手动前移 ——
    // 漏了这一步，「电源管理」的标题会画在图表卡片上面。
    c.y = chart.bottom();

    // ---- 续航明细 ----
    //
    // 结论已经放到电量环下面了，这里不再重复整句，只留「怎么算出来的」与「距上次充满已使用」，
    // 免得同一句话在一屏里出现两次。样本不足时这里才显示原因。
    let base_line = if d.estimate.known {
        Some(if d.estimate.stale_seconds > 0 {
            // 沿用旧结论时必须说明白，否则等于拿旧斜率冒充当前状态。
            crate::trf!(
                "参考 {}前的估算 · 等待设备更新电量后刷新",
                crate::i18n::age(d.estimate.stale_seconds)
            )
        } else if d.estimate.approximate {
            crate::trf!(
                "按最近 {} 个采样估算 · 变化 ≈{:+.1} %/h",
                d.estimate.samples,
                d.estimate.percent_per_hour
            )
        } else {
            crate::trf!(
                "按最近 {} 个采样估算 · 变化 {:+.2} %/h",
                d.estimate.samples,
                d.estimate.percent_per_hour
            )
        })
    } else if !d.estimate.text.is_empty() {
        Some(d.estimate.localized_text())
    } else {
        None
    };
    let detail_line = match (base_line, d.estimate.localized_since_full_text()) {
        (Some(base), Some(since_full)) => Some(format!("{base} · {since_full}")),
        (Some(base), None) => Some(base),
        (None, Some(since_full)) => Some(since_full),
        (None, None) => None,
    };
    if let Some(line) = detail_line {
        c.y += 14.0;
        p.text_wrap(
            &line,
            R::new(c.x + 6.0, c.y, c.w - 12.0, 44.0),
            font::HINT,
            t.text3,
        );
        c.y += 48.0;
    }
}

fn rog_battery_settings(p: &mut Painter, ui: &mut Ui, d: &Data, c: &mut Cursor) {
    let t = p.t;
    // ---- 设备设置 ----
    c.h2(p, crate::tr!("设备设置"), false);
    // 只管「标题 · 说明」，控件宽度由各行自己按控件类型定（下拉 150、
    // 输入框+按钮、开关 40）。曾经这里多一个宽度字段，三处调用全都无视它、
    // 直接写字面量，于是那个字段从没被读过，第三行的 60 还和实际用的 40 对不上。
    let st = known_state(d);
    let rows: [(&str, Option<&str>); 3] = [
        (
            crate::tr!("自动休眠"),
            Some(crate::tr!("设备静止多久后进入休眠以省电")),
        ),
        (
            crate::tr!("低电量阈值"),
            Some(crate::tr!("低于该电量时设备指示灯会闪")),
        ),
        (
            crate::tr!("充满效果"),
            Some(crate::tr!("充满电时播放一次灯效")),
        ),
    ];
    let total_h: f32 = rows.iter().map(|_| layout::ROW_H).sum();
    let card = c.card(p, total_h);
    let mut ry = card.y;
    let mut i = 0;

    // 自动休眠
    {
        let area = row_area(card, ry);
        let ctl = row_label(p, area, rows[i].0, rows[i].1, 150.0);
        drop_button(p, ui, R::new(ctl.x, ctl.cy() - 15.0, 150.0, 30.0), Drop::Sleep, d);
        if i + 1 < rows.len() {
            row_rule(p, card, area);
        }
        ry += layout::ROW_H;
        i += 1;
    }

    // 低电量阈值：输入框 + % + 应用
    {
        let area = row_area(card, ry);
        let ctl = row_label(p, area, rows[i].0, rows[i].1, 150.0);
        let edit = Edit::LowWarn;
        let txt = ui
            .edit_text(edit)
            .map(|s| s.to_string())
            .or_else(|| known_state(d).map(|s| s.low_warn.to_string()))
            .unwrap_or_else(|| "—".to_string());
        let box_r = R::new(ctl.x, ctl.cy() - 15.0, 62.0, 30.0);
        num_box(p, ui, box_r, &txt, edit);
        ui.hot(box_r, Act::Focus(edit));
        p.text(
            "%",
            R::new(box_r.right() + 4.0, ctl.y, 14.0, ctl.h),
            12.0,
            false,
            t.text2,
            Align::Left,
        );
        let btn = R::new(ctl.right() - 56.0, ctl.cy() - 15.0, 56.0, 30.0);
        button(p, ui, btn, crate::tr!("应用"), false, Act::ApplyEdit(edit));
        row_rule(p, card, area);
        ry += layout::ROW_H;
        i += 1;
    }

    // 充满效果
    {
        let area = row_area(card, ry);
        let ctl = row_label(p, area, rows[i].0, rows[i].1, 40.0);
        let on = st.map(|s| s.full_effect != 0).unwrap_or(true);
        let sw = R::new(ctl.right() - 40.0, ctl.cy() - 10.0, 40.0, 20.0);
        p.switch(sw, on, st.is_some());
        ui.hot(sw, Act::Toggle(Pref::FullEffect));
    }
    c.y = card.bottom();
}

fn headset_audio(p: &mut Painter, ui: &mut Ui, d: &Data, c: &mut Cursor) {
    use crate::ui::panel_icons::{self, Icon as PanelIcon};
    use crate::audio::Slot;
    let t = p.t;
    let audio = d.audio;
    if audio.output(ui.audio_slot).is_none() {
        if audio.headset.is_some() {
            ui.audio_slot = Slot::Headset;
        } else if audio.speaker.is_some() {
            ui.audio_slot = Slot::Speaker;
        }
    }
    c.h2(p, crate::tr!("声音设置"), false);
    let card = c.card(p, 182.0);
    let tabs = R::new(card.x + 18.0, card.y + 14.0, card.w - 36.0, 36.0);
    p.round(tabs, 9.0, t.bg_sunken);
    for (index, (label, icon, slot)) in [
        (crate::tr!("扬声器"), PanelIcon::Speaker, Slot::Speaker),
        (crate::tr!("耳机"), PanelIcon::Device(crate::tray_prefs::TrayKind::Headset), Slot::Headset),
    ].into_iter().enumerate() {
        let r = R::new(tabs.x + index as f32 * tabs.w / 2.0 + 3.0, tabs.y + 3.0,
            tabs.w / 2.0 - 6.0, tabs.h - 6.0);
        let available = audio.output(slot).is_some();
        let on = available && ui.audio_slot == slot;
        let act = Act::SelectAudio(slot);
        if on || (available && ui.hover == Some(act)) {
            p.round(r, 7.0, if on { t.accent_soft } else { t.card_hover });
        }
        let label_w = (p.measure(label, 12.0, on).0 + 8.0).min((r.w - 36.0).max(0.0));
        let group_x = r.cx() - (18.0 + 8.0 + label_w) / 2.0;
        panel_icons::draw(p, icon, R::new(group_x, r.cy() - 9.0, 18.0, 18.0),
            if on { t.accent } else { t.text3 }, 0.0);
        p.text(label, R::new(group_x + 26.0, r.y, label_w, r.h), 12.0, on,
            if available { t.text } else { t.text3 }, Align::Center);
        if available {
            ui.hot(r, act);
        }
    }

    let endpoint = audio.output(ui.audio_slot);
    p.text(crate::tr!("音量"), R::new(card.x + 18.0, card.y + 59.0, 58.0, 22.0),
        12.0, true, t.text2, Align::Left);
    let detail = R::new(card.x + 82.0, card.y + 59.0, card.w - 100.0, 22.0);
    if let Some(error) = &audio.error {
        p.text(error, detail, 11.0, false, t.red, Align::Left);
    } else if let Some(endpoint) = endpoint {
        p.text(&endpoint.name, detail, 11.0, false, t.text3, Align::Left);
    }
    let track = R::new(card.x + 18.0, card.y + 91.0, card.w - 103.0, 18.0);
    let frac = ui.live_frac(Slide::AudioVolume)
        .unwrap_or(endpoint.map_or(0.0, |e| e.volume as f32 / 100.0));
    if let Some(endpoint) = endpoint {
        p.slider(track, frac, true);
        ui.hot(track, Act::SetSlide(Slide::AudioVolume, frac));
        p.text(&format!("{}%", (frac * 100.0).round() as u8),
            R::new(card.right() - 74.0, card.y + 84.0, 56.0, 32.0),
            16.0, true, if endpoint.muted { t.text3 } else { t.text }, Align::Right);
    } else {
        p.text(crate::tr!("未检测到对应音频设备"),
            R::new(card.x + 18.0, card.y + 85.0, card.w - 36.0, 30.0),
            12.0, false, t.text3, Align::Left);
    }
    p.hline(card.x + 18.0, card.right() - 18.0, card.y + 125.0, t.border);
    let microphone = audio.microphone.as_ref();
    let muted = microphone.is_some_and(|e| e.muted);
    let mic = R::new(card.x + 18.0, card.y + 135.0, card.w - 173.0, 32.0);
    panel_icons::draw(p, PanelIcon::Microphone,
        R::new(mic.x, mic.cy() - 9.0, 18.0, 18.0),
        if muted { t.red } else { t.text2 }, 0.0);
    p.text(crate::tr!("麦克风"), R::new(mic.x + 27.0, mic.y, 92.0, mic.h),
        12.0, false, t.text2, Align::Left);
    p.text(if microphone.is_none() { "—" } else if muted { crate::tr!("已静音") } else { crate::tr!("已开启") },
        R::new(mic.x + 123.0, mic.y, (mic.w - 179.0).max(50.0), mic.h),
        11.0, true, if muted { t.red } else { t.accent }, Align::Left);
    let switch = R::new(mic.right() - 40.0, mic.cy() - 10.0, 40.0, 20.0);
    p.switch(switch, microphone.is_some() && !muted, microphone.is_some());
    if microphone.is_some() {
        ui.hot(mic, Act::ToggleMicrophone);
    }
    button(p, ui, R::new(card.right() - 132.0, mic.y, 114.0, 32.0),
        crate::tr!("声音设置"), false, Act::OpenSoundSettings);
    c.y = card.bottom();
}

/// 当前档位下标（`active_stage` 是 1-based，可能为 0）。
///
/// `active_stage == 0` 表示还没读到（不是「第 0 档」），
/// 直接 `- 1` 会变成 255 或 panic，所以先 `saturating_sub` 再夹上限。
/// 用完 `as usize` 再 `.min()`：`DPI_STAGES` 是 `usize`，`active_stage` 是 `u8`，
/// 两个类型不能直接比。
pub(super) fn cur_stage(s: &crate::proto::State) -> usize {
    let idx = s.active_stage.saturating_sub(1) as usize;
    idx.min(crate::proto::DPI_STAGES - 1)
}

/// Four equally spaced intervals must still include both measured extremes.
/// Moving a fixed-size window up to fit its maximum can otherwise clip its
/// minimum (for example, a 3–18% range becoming a 4–20% axis).
fn chart_axis_bounds(minimum: i32, maximum: i32) -> (i32, i32) {
    let first_step = ((maximum - minimum).max(1) + 3) / 4;
    for step in first_step..=25 {
        let mut lo = (minimum / step) * step;
        let mut hi = lo + 4 * step;
        if hi > 100 {
            hi = 100;
            lo = hi - 4 * step;
        }
        if lo <= minimum && hi >= maximum {
            return (lo, hi);
        }
    }
    (0, 100)
}

fn chart_geom(
    pl: &crate::chart::Plot,
    plot: R,
    lo: i32,
    span: f32,
) -> crate::ui::widget::ChartGeom {
    let map_x = |fx: f32| -> f32 { plot.x + fx.clamp(0.0, 1.0) * plot.w };
    let map_y = |level: f32| -> f32 {
        let fy = (level - lo as f32) / span;
        plot.bottom() - fy.clamp(0.0, 1.0) * plot.h
    };
    let pts = pl.points.iter().map(|point| (map_x(point.fx), map_y(point.level as f32)))
        .collect();
    let mut bands = Vec::new();
    let segments = pl.segments.iter().map(|segment| {
        let curve: Vec<(f32, f32)> = segment.curve.iter()
            .map(|point| (map_x(point.fx), map_y(point.level))).collect();
        let mut area = Vec::new();
        if let (Some(first), Some(last)) = (curve.first(), curve.last()) {
            if last.0 > first.0 {
                if segment.charging {
                    bands.push(R::new(first.0, plot.y, last.0 - first.0, plot.h));
                }
                if !segment.approximate {
                    area.reserve(curve.len() + 2);
                    area.push((first.0, plot.bottom()));
                    area.extend(curve.iter().copied());
                    area.push((last.0, plot.bottom()));
                }
            }
        }
        crate::ui::widget::ChartSegmentGeom {
            samples: segment.samples.clone(),
            curve,
            area,
            approximate: segment.approximate,
        }
    }).collect();

    crate::ui::widget::ChartGeom {
        key: (
            pl.revision,
            plot.x.to_bits(),
            plot.y.to_bits(),
            plot.w.to_bits(),
            plot.h.to_bits(),
            lo as u32,
            (lo as f32 + span) as u32,
        ),
        pts,
        segments,
        bands,
    }
}

fn draw_chart(p: &mut Painter, card: R, d: &Data, ui: &mut crate::ui::widget::Ui) {
    let t = p.t;
    let head_y = card.y + 16.0;
    let title = crate::tr!("近 48 小时");
    let title_width = p.measure(title, 13.0, true).0.ceil() + 6.0;
    p.text(title, R::new(card.x + 18.0, head_y, title_width, 18.0),
        13.0, true, t.text, Align::Left);

    let slope = if d.estimate.known && d.estimate.approximate {
        format!("≈{:+.1} %/h", d.estimate.percent_per_hour)
    } else if d.estimate.known {
        format!("{:+.2} %/h", d.estimate.percent_per_hour)
    } else {
        String::new()
    };
    let slope_width = if slope.is_empty() { 0.0 } else { p.measure(&slope, 12.0, true).0.ceil() + 12.0 };
    let right = card.right() - 18.0;
    if !slope.is_empty() {
        p.text(&slope, R::new(right - slope_width, head_y, slope_width, 18.0),
            12.0, true,
            if d.estimate.percent_per_hour < 0.0 { t.green } else { t.warn },
            Align::Right);
    }
    let samples = crate::trf!("{} 个采样点", d.rows);
    let samples_width = p.measure(&samples, 11.5, false).0.ceil() + 8.0;
    let samples_right = right - slope_width - if slope.is_empty() { 0.0 } else { 14.0 };
    p.text(&samples, R::new(samples_right - samples_width, head_y, samples_width, 18.0),
        11.5, false, t.text3, Align::Right);

    let mut legend_x = card.x + 18.0 + title_width + 14.0;
    if d.plot.is_some_and(|plot| plot.has_charging_interval()) {
        let label = crate::tr!("充电");
        let width = p.measure(label, font::TINY, false).0.ceil() + 8.0;
        p.dot(legend_x + 4.0, head_y + 9.0, 3.5,
            with_alpha(crate::ui::theme::CHARGING_GREEN, 0xB0));
        p.text(label, R::new(legend_x + 13.0, head_y, width, 18.0),
            font::TINY, false, t.text3, Align::Left);
        legend_x += width + 27.0;
    }
    if d.plot.is_some_and(|plot| plot.has_approximate()) {
        let label = crate::i18n::translate("≈ 粗略电量");
        p.text(label, R::new(legend_x, head_y,
            (samples_right - samples_width - legend_x - 12.0).max(0.0), 18.0),
            font::TINY, false, t.text3, Align::Left);
    }

    // 绘图区：左边留 42px 给 Y 轴标签，底部留 20px 给 X 轴时间。
    let plot = R::new(card.x + 42.0, head_y + 26.0, card.w - 42.0 - 18.0, 146.0);

    // ── 坐标轴 ────────────────────────────────────────────────────────
    // 刻度要「整除」：四条线等距，否则会出现 92 / 95 / 97 / 100 这种
    // 间距不齐的刻度，一眼看着就毛糙。做法是先按数据跨度取一个整数步长，
    // 再把上下界对齐到步长的整数倍，顶格不超过 100%。
    let (lo, hi) = match d.plot.filter(|p| p.enough()) {
        Some(pl) => {
            let mut mn = 100u8;
            let mut mx = 0u8;
            for pt in &pl.points {
                mn = mn.min(pt.level);
                mx = mx.max(pt.level);
            }
            // 上下各留 2% 余量，否则折线贴着框边
            let (mn, mx) = (mn.saturating_sub(2) as i32, (mx as i32 + 2).min(100));
            chart_axis_bounds(mn, mx)
        }
        None => (0, 100),
    };
    let span = (hi - lo).max(1) as f32;

    // 归一化坐标 → 像素的那几步在 `chart_geom` 里做，结果按
    // (数据构建代号, 绘图区, 纵轴范围) 缓存，不在每帧重算。
    // 底轴：比网格线略深一点，给图表一条"地面"
    p.line(
        plot.x,
        plot.bottom(),
        plot.right(),
        plot.bottom(),
        with_alpha(t.text, 0x1E),
        1.0,
    );
    // 4 条水平网格 + 左侧刻度（顶格带 % 号，其余纯数字，少点视觉噪音）
    for i in 1..=4 {
        let frac = i as f32 / 4.0;
        let gy = plot.bottom() - frac * plot.h;
        p.hline(plot.x, plot.right(), gy, with_alpha(t.text, 0x0D));
        let level = lo + (span * frac) as i32;
        // 四条刻度都带 %：只给顶格加会让 92 看起来像个编号。
        let label = format!("{level}%");
        p.text(
            &label,
            R::new(card.x + 2.0, gy - 8.0, 38.0, 16.0),
            font::TINY,
            false,
            t.text3,
            Align::Right,
        );
    }

    if !d.cfg.battery_history_enabled {
        p.text(
            crate::ui::feedback::text(
                "已关闭电量历史记录，可在「设置 → 数据与备份」中重新开启",
                "Battery history recording is off. Re-enable it in Settings → Data & backup.",
            ),
            R::new(plot.x, plot.cy() - 10.0, plot.w, 20.0),
            12.0,
            false,
            t.text3,
            Align::Center,
        );
        return;
    }

    match d.plot {
        None => {
            // 还没读完第一遍 —— 说「正在读取」，不要说「样本不足」。
            // 后者会让用户以为历史文件是空的（其实可能有 7 条）。
            p.text(
                crate::i18n::translate(crate::chart::LOADING_TEXT),
                R::new(plot.x, plot.cy() - 10.0, plot.w, 20.0),
                12.0,
                false,
                t.text3,
                Align::Center,
            );
        }
        Some(pl) if !pl.enough() => {
            p.text(
                crate::i18n::translate(crate::chart::NOT_ENOUGH_TEXT),
                R::new(plot.x, plot.cy() - 10.0, plot.w, 20.0),
                12.0,
                false,
                t.text3,
                Align::Center,
            );
        }
        Some(pl) => {
            let n = pl.points.len();
            // 像素几何只在「数据变了 / 绘图区尺寸变了 / 纵轴范围变了」时重算。
            // 充电动画每 16ms 重绘整帧，但采样 30 秒才更新一次 —— 不缓存的话
            // 每秒白建 60 遍三份 Vec（最多两千多点），全在 UI 线程上。
            let key = (
                pl.revision,
                plot.x.to_bits(),
                plot.y.to_bits(),
                plot.w.to_bits(),
                plot.h.to_bits(),
                lo as u32,
                hi as u32,
            );
            if ui.chart.as_ref().map(|g| g.key) != Some(key) {
                ui.chart = Some(chart_geom(pl, plot, lo, span));
            }
            let g = ui.chart.as_ref().expect("上一行刚填过");
            let pts = &g.pts;

            // 充电时段：整列淡绿底带。比在折线上换颜色更直观 ——
            // 一眼就能看出"这段在充、那段在放"。
            for band in &g.bands {
                p.rect(*band, with_alpha(crate::ui::theme::CHARGING_GREEN, 0x12));
            }

            // 每段各自填充和描边，休眠缺口与精度切换不相连。
            // 粗略电量只显示报告的阶梯，不填充以免暗示连续精度。
            for segment in &g.segments {
                if !segment.approximate && segment.area.len() >= 3 {
                    p.fill_polygon(&segment.area, with_alpha(t.accent, 0x32), with_alpha(t.accent, 0x00));
                }
                p.stroke_path(&segment.curve, t.accent, 2.0);
                if segment.samples.len() == 1 {
                    let (x, y) = pts[segment.samples.start];
                    p.dot(x, y, 3.0, t.accent);
                }
            }

            // 数据点：点多了就只标最新那个，否则满屏小圈
            if n <= 14 {
                for (i, (x, y)) in pts.iter().enumerate() {
                    if i + 1 == n {
                        continue;
                    }
                    p.dot(*x, *y, 3.0, t.card);
                    p.dot_ring(*x, *y, 3.0, with_alpha(t.accent, 0xD8), 1.8);
                }
            }
            if let Some((x, y)) = pts.last() {
                // 卡片右侧留有空间，末点留在真实时刻，不向左错开折线。
                p.dot(*x, *y, 8.0, with_alpha(t.accent, 0x22));
                p.dot(*x, *y, 4.4, t.card);
                p.dot_ring(*x, *y, 4.0, t.accent, 2.2);
                if let Some(last) = pl.points.last().filter(|point| point.approximate) {
                    let label = format!("≈{}%", last.level);
                    let width = p.measure(&label, font::TINY, true).0.ceil() + 16.0;
                    let label_y = (*y - 22.0).clamp(plot.y + 2.0, plot.bottom() - 21.0);
                    let label_rect = R::new((*x - width - 12.0).max(plot.x), label_y, width, 19.0);
                    p.round(label_rect, 5.0, t.card);
                    p.text(&label, label_rect, font::TINY, true, t.accent, Align::Center);
                }
            }

            // X 轴：起点 / 中点 / 终点三个时间，比只有首尾更容易定位。
            // 每处配一条极淡的竖线，把时间刻度和曲线对上。
            let ty = plot.bottom() + 6.0;
            for gx in [plot.x, plot.cx(), plot.right() - 0.5] {
                p.line(gx, plot.y, gx, plot.bottom(), with_alpha(t.text, 0x08), 1.0);
            }
            let fmt = crate::settings::format_unix_local;
            if let Some(first) = fmt(pl.first_ts) {
                p.text(
                    &first,
                    R::new(plot.x, ty, 84.0, 14.0),
                    font::TINY,
                    false,
                    t.text3,
                    Align::Left,
                );
            }
            if let Some(last) = fmt(pl.last_ts) {
                p.text(
                    &last,
                    R::new(plot.right() - 84.0, ty, 84.0, 14.0),
                    font::TINY,
                    false,
                    t.text3,
                    Align::Right,
                );
            }
            if pl.last_ts > pl.first_ts + 600 {
                if let Some(mid) = fmt((pl.first_ts + pl.last_ts) / 2) {
                    p.text(
                        &mid,
                        R::new(plot.cx() - 42.0, ty, 84.0, 14.0),
                        font::TINY,
                        false,
                        with_alpha(t.text3, 0xB0),
                        Align::Center,
                    );
                }
            }
        }
    }
}


#[cfg(test)]
mod device_label_tests {
    use super::{home_device_labels, home_empty_message};
    use crate::device::{Battery, DeviceReading, ReadingQuality};

    #[test]
    fn discovering_empty_home_only_asks_for_a_connection_after_scanning() {
        assert_eq!(home_empty_message(true), crate::ui::feedback::text("正在查找设备…", "Finding devices…"));
        assert_eq!(home_empty_message(false), crate::tr!("连接设备后会自动显示。"));
        assert_ne!(home_empty_message(true), home_empty_message(false));
    }

    #[test]
    fn discovering_card_is_distinct_from_offline_and_live_devices() {
        let mut reading = DeviceReading { quality: ReadingQuality::Discovering, ..Default::default() };
        assert_eq!(home_device_labels(&reading), (crate::ui::feedback::text("已发现", "Discovered"),
            crate::ui::feedback::text("正在确认连接与电量", "Checking connection and battery")));
        assert_eq!(reading.battery_text(true), "—");
        reading.quality = ReadingQuality::Unavailable;
        assert_eq!(home_device_labels(&reading), (crate::ui::feedback::text("暂未读到电量", "Battery unavailable"),
            crate::ui::feedback::text("请唤醒设备或检查连接后刷新", "Wake the device or check its connection, then refresh")));
        assert_eq!(reading.battery_text(true), "—");
        reading.quality = ReadingQuality::Unknown;
        assert_eq!(home_device_labels(&reading), (crate::tr!("未连接"), crate::tr!("连接后更新读数")));
        reading.connected = true;
        assert_eq!(home_device_labels(&reading), (crate::tr!("已连接"), crate::tr!("电量未知")));
        reading.quality = ReadingQuality::Live;
        reading.battery = Some(Battery { percent: Some(0), estimated_percent: None, charging: Some(false),
            voltage_mv: None, approximate: false, level: None });
        assert_eq!(home_device_labels(&reading), (crate::tr!("已连接"), crate::tr!("电量偏低")));
        assert_eq!(reading.battery_text(true), "0%");
        reading.battery.as_mut().unwrap().charging = Some(true);
        assert_eq!(home_device_labels(&reading), (crate::tr!("正在充电"), crate::tr!("正在为设备充电")));
    }

    #[test]
    fn ring_color_follows_custom_low_threshold() {
        let theme = &crate::ui::theme::LIGHT;
        assert_eq!(super::ring_color(theme, true, false, 25, 30), theme.red);
        assert_eq!(super::ring_color(theme, true, false, 25, 20), theme.accent);
        assert_eq!(super::ring_color(theme, true, false, 15, 10), theme.accent);
        assert_eq!(super::ring_color(theme, true, false, 10, 10), theme.red);
        assert_eq!(
            super::ring_color(theme, true, true, 10, 30),
            crate::ui::theme::CHARGING_GREEN
        );
    }
}

#[cfg(test)]
mod battery_chart_tests {
    use super::{chart_axis_bounds, chart_geom, R};
    use crate::history::{HistoryRow, HIST_GAP_BREAK_SEC};

    #[test]
    fn four_interval_axes_keep_every_reported_level_visible() {
        for minimum in 0..=100 {
            for maximum in minimum..=100 {
                let (lo, hi) = chart_axis_bounds(minimum, maximum);
                assert!(lo <= minimum && hi >= maximum,
                    "{minimum}..{maximum} is clipped by {lo}..{hi}");
                assert!(lo >= 0 && hi <= 100 && lo < hi);
                assert_eq!((hi - lo) % 4, 0);
            }
        }
    }

    #[test]
    fn geometry_keeps_charging_fills_and_singletons_on_their_own_intervals() {
        let resumed = 60 + HIST_GAP_BREAK_SEC + 1;
        let rows = [
            HistoryRow::new(0, 40, true, 2),
            HistoryRow::new(60, 41, true, 2),
            HistoryRow::new(resumed, 80, true, 2),
        ];
        let plot = crate::chart::build(&rows);
        let rect = R::new(20.0, 40.0, 600.0, 120.0);
        let geometry = chart_geom(&plot, rect, 0, 100.0);
        assert_eq!(geometry.segments.len(), 2);
        assert_eq!(geometry.bands.len(), 1);
        assert_eq!(geometry.bands[0].right(), geometry.pts[1].0);
        assert!(geometry.segments[0].area.iter().all(|point| point.0 <= geometry.pts[1].0));
        assert!(geometry.segments[1].area.is_empty());
        assert_eq!(geometry.segments[1].samples, 2..3);
        assert_eq!(geometry.pts[2].0, rect.right());
    }

    #[test]
    fn coarse_geometry_has_no_precision_fill_or_unconfirmed_charge_band() {
        let mut rows = [HistoryRow::new(0, 60, true, 2), HistoryRow::new(60, 40, true, 2)];
        for row in &mut rows {
            row.approximate = true;
            row.charging_known = false;
        }
        let plot = crate::chart::build(&rows);
        let geometry = chart_geom(&plot, R::new(0.0, 0.0, 600.0, 100.0), 0, 100.0);
        assert_eq!(geometry.segments.len(), 1);
        assert_eq!(geometry.segments[0].curve.len(), 3);
        assert!(geometry.segments[0].area.is_empty());
        assert!(geometry.bands.is_empty());
    }

    #[test]
    fn autostart_prompt_visibility_respects_state_dismissal_and_update_banner() {
        use crate::autostart::AutoStartState as S;
        assert!(super::should_show_autostart_prompt(false, S::Disabled, false));
        assert!(!super::should_show_autostart_prompt(true, S::Disabled, false));
        assert!(!super::should_show_autostart_prompt(false, S::Disabled, true));
        for state in [
            S::Unknown,
            S::Enabled,
            S::EnabledByPolicy,
            S::DisabledByUser,
            S::DisabledByPolicy,
        ] {
            assert!(!super::should_show_autostart_prompt(false, state, false));
        }
    }
}

