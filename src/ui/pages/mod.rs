
use crate::ui::dropdown::{drop_current, drop_selected, options};
use crate::ui::gfx::{lerp_argb, with_alpha, Align, Painter, R};
use crate::ui::layout::{self, font, Frame};
use crate::ui::palette::{
    hsv_to_rgb, pack_custom_rgb, palette_colors, palette_index, rgb_to_hsv, PAL_CELL, PAL_COLS,
    PAL_GAP,
};
use crate::ui::theme::Theme;
use crate::ui::widget::{Act, Drop, Edit, Icon, Page, Pref, SettingsSection, Slide, Ui};

/// 页面要显示的数据。由 `gui.rs` 从 `Shared` 里凑出来。
pub use crate::ui::viewdata::Data;

// ───────────────────────── 通用小工具 ─────────────────────────

fn link_text(d: &Data) -> &'static str {
    if let Some(basic) = d.basic { return basic.target.backend.name(); }
    match d.link_mode {
        "Wired" => crate::tr!("有线"),
        "Wireless24G" => crate::tr!("2.4G 无线"),
        _ => {
            let has_dongle = d
                .ident
                .map(|i| !i.dongle_sn.trim().is_empty())
                .unwrap_or(false);
            if has_dongle {
                crate::tr!("2.4G 无线")
            } else {
                crate::tr!("有线")
            }
        }
    }
}

/// 垂直推进游标。页面的所有 y 都靠它往前走。
///
/// 用游标而不是一堆手算的常量：加一行不用改后面所有数字，
/// 而且「这一行到底多高」只有一处定义。
struct Cursor {
    y: f32,
    x: f32,
    w: f32,
}

impl Cursor {
    fn new(f: &Frame) -> Cursor {
        Cursor {
            y: f.content.y,
            x: f.content.x,
            w: f.content.w,
        }
    }

    fn h2(&mut self, p: &mut Painter, s: &str, first: bool) {
        let top = self.y + if first { 4.0 } else { 26.0 };
        p.text(
            s,
            R::new(self.x, top, self.w, layout::H2_H),
            font::H2,
            true,
            p.t.text2,
            Align::Left,
        );
        self.y = top + layout::H2_H + 10.0;
    }

    /// 卡片背景。返回卡片的矩形（内容坐标）。
    fn card(&mut self, p: &mut Painter, h: f32) -> R {
        self.card_w(p, self.w, h)
    }

    /// 指定宽度的卡片。用于并排的两张卡（hero + 侧栏）。
    ///
    /// 不推进游标 —— 并排的卡片共用一个 `y`，谁都不该先跳走。
    /// 调用方要么自己 `c.y = card.bottom()`，要么再画右卡。
    fn card_w(&mut self, p: &mut Painter, w: f32, h: f32) -> R {
        let r = R::new(self.x, self.y, w, h);
        p.card(r, layout::R_CARD, p.t.card, p.t.border);
        r
    }
}

fn row_label(p: &mut Painter, area: R, title: &str, desc: Option<&str>, ctl_w: f32) -> R {
    let text_w = (area.w - ctl_w - 18.0).max(40.0);
    if let Some(d) = desc {
        p.text(
            title,
            R::new(area.x, area.y + 10.0, text_w, 20.0),
            font::BODY,
            false,
            p.t.text,
            Align::Left,
        );
        p.text(
            d,
            R::new(area.x, area.y + 30.0, text_w, 16.0),
            font::HINT,
            false,
            p.t.text3,
            Align::Left,
        );
    } else {
        p.text(
            title,
            R::new(area.x, area.y, text_w, area.h),
            font::BODY,
            false,
            p.t.text,
            Align::Left,
        );
    }
    R::new(area.right() - ctl_w, area.y, ctl_w, area.h)
}

/// 卡片内一行设置项的绘制区：左右各留 18px，高度固定为一行。
///
/// 这个式子在本文件里手写过 20 多次，抽样一改就得挨个改；漏一处就是那行
/// 比其他行宽 4px，肉眼几乎看不出来，但会顶到卡片边。
fn row_area(card: R, y: f32) -> R {
    R::new(card.x + 18.0, y, card.w - 36.0, layout::ROW_H)
}

/// 行与行之间的分隔线：铺到卡片左右内边界，画在这一行的底部。
///
/// 这个式子手写过 14 次，且每处都要记得取 `t.border`；漏一处就是那一段
/// 没有分隔线，看起来像是两行并成了一行。
fn row_rule(p: &mut Painter, card: R, area: R) {
    let t = p.t;
    p.hline(card.x, card.right(), area.bottom(), t.border);
}

fn segmented(
    p: &mut Painter,
    ui: &mut Ui,
    r: R,
    labels: &[&str],
    selected: usize,
    act_of: impl Fn(usize) -> Act,
) {
    // Win11 分段控件：外层凹陷底 + 3px 内边距 + 浮起的选中胶囊。
    p.round(r, 9.0, p.t.bg_sunken);
    p.round_stroke(r, 9.0, p.t.border, 1.0);
    let inner = r.inset(3.0);
    let n = labels.len().max(1);
    let seg_w = (inner.w - 2.0 * (n as f32 - 1.0)) / n as f32;
    for (i, label) in labels.iter().enumerate() {
        let x = inner.x + i as f32 * (seg_w + 2.0);
        let sr = R::new(x, inner.y, seg_w, inner.h);
        let on = i == selected;
        if on {
            // 选中项浮起：一层投影 + 强调色填充
            p.round(
                R::new(sr.x, sr.y + 1.0, sr.w, sr.h),
                7.0,
                with_alpha(0x0000_0000, 0x1C),
            );
            p.round(sr, 7.0, p.t.accent);
        } else if ui.hover == Some(act_of(i)) {
            p.round(sr, 7.0, with_alpha(p.t.text, 0x0C));
        }
        let fg = if on { p.t.accent_fg } else { p.t.text2 };
        p.text(label, sr, 12.0, on, fg, Align::Center);
        ui.hot(sr, act_of(i));
    }
}

/// 下拉框外观（`.select`）。点击区域是整个矩形。
fn select_box(p: &mut Painter, r: R, text: &str, open: bool) {
    let rad = 8.0;
    p.round(r, rad, p.t.bg_sunken);
    p.round_stroke(
        r,
        rad,
        if open { p.t.accent } else { p.t.border_strong },
        1.0,
    );
    p.text(
        text,
        R::new(r.x + 11.0, r.y, r.w - 32.0, r.h),
        12.5,
        false,
        p.t.text,
        Align::Left,
    );
    let cx = r.right() - 14.0;
    let cy = r.cy();
    let color = if open { p.t.accent } else { p.t.text3 };
    if open {
        p.polyline(
            &[(cx - 4.0, cy + 2.0), (cx, cy - 2.5), (cx + 4.0, cy + 2.0)],
            color,
            1.5,
        );
    } else {
        p.polyline(
            &[(cx - 4.0, cy - 2.0), (cx, cy + 2.5), (cx + 4.0, cy - 2.0)],
            color,
            1.5,
        );
    }
}

/// 主按钮 / 次按钮（`.btn`）。
pub(super) fn button(p: &mut Painter, ui: &mut Ui, r: R, label: &str, primary: bool, act: Act) {
    let hovered = ui.hover == Some(act);
    let rad = 8.0;
    if primary {
        let bg = if hovered {
            with_alpha(p.t.accent, 0xE0)
        } else {
            p.t.accent
        };
        p.round(
            R::new(r.x, r.y + 1.0, r.w, r.h),
            rad,
            with_alpha(0x0000_0000, 0x1E),
        );
        p.round(r, rad, bg);
        p.text(label, r, 12.5, true, p.t.accent_fg, Align::Center);
    } else {
        let bg = if hovered { p.t.card_hover } else { p.t.card };
        p.round(r, rad, bg);
        p.round_stroke(
            r,
            rad,
            if hovered { p.t.accent } else { p.t.border_strong },
            1.0,
        );
        p.text(label, r, 12.5, false, p.t.text, Align::Center);
    }
    ui.hot(r, act);
}

fn danger_button(p: &mut Painter, ui: &mut Ui, r: R, label: &str, act: Act) {
    let hovered = ui.hover == Some(act);
    let rad = 8.0;
    let bg = if hovered { with_alpha(p.t.red, 0xD8) } else { p.t.red };
    p.round(r, rad, bg);
    p.text(label, r, 12.5, true, p.t.accent_fg, Align::Center);
    ui.hot(r, act);
}

/// 输入框：显示焦点并登记原生插入光标。
fn num_box(p: &mut Painter, ui: &mut Ui, r: R, text: &str, edit: Edit) {
    let active = ui.focus == Some(edit) && !ui.show_close_dialog
        && !ui.show_update_dialog && !ui.show_onboarding_dialog && ui.open_drop().is_none();
    p.round(r, layout::R_CTL, p.t.bg_sunken);
    p.round_stroke(
        r,
        layout::R_CTL,
        if active { p.t.accent } else { p.t.border_strong },
        if active { 1.5 } else { 1.0 },
    );
    let text_r = R::new(r.x + 6.0, r.y, (r.w - 12.0).max(8.0), r.h);
    if active {
        let width = p.measure(text, 12.5, false).0.min((text_r.w - 4.0).max(0.0));
        ui.edit_caret = Some(R::new(text_r.cx() + width / 2.0 + 1.0, r.cy() - 8.0, 1.5, 16.0));
    }
    p.text(
        text,
        text_r,
        12.5,
        false,
        p.t.text,
        Align::Center,
    );
}

/// 颜色小方块（`.swatch`，30×30 圆角 4）。`rgb == None` = 读不到设备，
/// 画成空框 + 斜线，而不是黑块 —— 黑块是个**合法的颜色**，用户会以为
/// 那真是鼠标当前的颜色。
fn swatch(p: &mut Painter, r: R, rgb: Option<[u8; 3]>) {
    match rgb {
        Some(c) => p.round(
            r,
            layout::R_CTL,
            with_alpha(
                0xFF00_0000 | ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32,
                0xFF,
            ),
        ),
        None => p.round(r, layout::R_CTL, p.t.bg_sunken),
    }
    p.round_stroke(r, layout::R_CTL, p.t.border_strong, 1.0);
    if rgb.is_none() {
        // 一道从左上到右下的细线，跟「无颜色」的通用画法一致
        p.line(
            r.x + 6.0,
            r.y + 6.0,
            r.right() - 6.0,
            r.bottom() - 6.0,
            p.t.text3,
            1.0,
        );
    }
}


mod battery;
mod light_keys;
mod palette;
mod perf;
mod settings;

use battery::{battery, cur_stage, home};
use light_keys::{keys, light};
use palette::{color_button, note, ring_color};
pub(crate) use palette::draw_palette;
use perf::{known_state, perf};
pub(crate) use perf::placeholder_state;
use settings::settings;
pub use settings::{draw_close_dialog, draw_onboarding_dialog, settings_header};

// ───────────────────────── 导航 ─────────────────────────

/// 导航用的图标。用线段画，不加载图片 —— 一个 16×16 的图标走 GDI+
/// 只要 5 条线，比解一个 PNG 再缓存的成本低得多。
fn draw_icon(p: &mut Painter, icon: Icon, r: R, color: u32, width: f32) {
    let x = r.x;
    let y = r.y;
    let w = r.w;
    let h = r.h;
    match icon {
        // 电池：外框 + 正极小凸起 + 内部电量条
        Icon::Battery => {
            let body = R::new(x, y + h * 0.22, w * 0.82, h * 0.56);
            p.round_stroke(body, 2.5, color, width);
            p.rect(R::new(x + w * 0.84, y + h * 0.38, w * 0.10, h * 0.24), color);
            p.round(
                R::new(body.x + 2.5, body.y + 2.5, body.w * 0.45, body.h - 5.0),
                1.2,
                color,
            );
        }
        // 性能：三条上升的柱子
        Icon::Perf => {
            for (i, frac) in [0.45f32, 0.72, 1.0].iter().enumerate() {
                let bh = h * 0.62 * frac;
                let bx = x + w * (0.12 + 0.30 * i as f32);
                p.round(
                    R::new(bx, y + h * 0.80 - bh, w * 0.18, bh),
                    1.0,
                    color,
                );
            }
        }
        // 灯光：灯泡轮廓 + 底座
        Icon::Light => {
            p.dot_ring(x + w * 0.5, y + h * 0.42, w * 0.30, color, width);
            p.line(
                x + w * 0.38,
                y + h * 0.76,
                x + w * 0.62,
                y + h * 0.76,
                color,
                width,
            );
            p.line(
                x + w * 0.42,
                y + h * 0.88,
                x + w * 0.58,
                y + h * 0.88,
                color,
                width,
            );
        }
        // 按键：一个圆角方框 + 中间一个小凹
        Icon::Keys => {
            p.round_stroke(
                R::new(x + w * 0.10, y + h * 0.20, w * 0.80, h * 0.58),
                3.0,
                color,
                width,
            );
            p.line(
                x + w * 0.30,
                y + h * 0.50,
                x + w * 0.70,
                y + h * 0.50,
                color,
                width,
            );
        }
    }
}

fn page_heading(p: &mut Painter, ui: &mut Ui, c: &mut Cursor, title: &str, back: Option<Act>) {
    let top = c.y + 8.0;
    let mut x = c.x;
    if let Some(act) = back {
        let r = R::new(x, top + (layout::H1_H - 32.0) / 2.0, 32.0, 32.0);
        if ui.hover == Some(act) {
            p.round(r, 7.0, p.t.accent_soft);
        }
        let cx = r.cx();
        let cy = r.cy();
        p.polyline(
            &[(cx + 2.0, cy - 5.0), (cx - 3.0, cy), (cx + 2.0, cy + 5.0)],
            p.t.text2,
            1.6,
        );
        p.line(cx - 3.0, cy, cx + 6.0, cy, p.t.text2, 1.6);
        ui.hot(r, act);
        x += 42.0;
    }
    p.text(
        title,
        R::new(x, top, c.x + c.w - x, layout::H1_H),
        font::H1,
        true,
        p.t.text,
        Align::Left,
    );
    c.y = top + layout::H1_H + 12.0;
}

fn device_header(p: &mut Painter, ui: &mut Ui, d: &Data, c: &mut Cursor) {
    let t = p.t;
    let name = d
        .selected
        .map(|r| d.cfg.device_name(r))
        .unwrap_or(crate::tr!("设备详情"));
    page_heading(p, ui, c, name, Some(Act::Nav(Page::Home)));
    let tabs = [
        (Page::Battery, crate::tr!("电量与设置")),
        (Page::Perf, crate::tr!("性能")),
        (Page::Light, crate::tr!("灯光")),
        (Page::Keys, crate::tr!("按键")),
    ];
    let is_mouse = d
        .selected
        .is_some_and(|r| d.cfg.device_kind(r) == crate::tray_prefs::TrayKind::Mouse);
    let visible_tabs: Vec<_> = tabs
        .into_iter()
        .filter(|(page, _)| {
            if d.selected.is_some_and(|reading| reading.is_unconfirmed()) {
                return *page == Page::Battery;
            }
            if let Some(basic) = d.basic {
                if matches!(page, Page::Light | Page::Keys)
                    || (*page == Page::Perf
                        && basic.dpi.current.is_none()
                        && !basic.dpi.writable
                        && !basic.dpi.stage_writable
                        && basic.polling_rate.current.is_none()
                        && !basic.polling_rate.writable
                        && basic.sensor_mode.current.is_none()
                        && !basic.sensor_mode.writable)
                {
                    return false;
                }
            }
            !(*page != Page::Battery && !is_mouse)
        })
        .collect();
    let count = visible_tabs.len();
    if count > 0 {
        // 按当前可见标签最宽文案自适应宽度（图标 14 + 间距 6 + 左右留白 28），
        // 避免英文 "Battery & settings" 在固定 126px 胶囊内左右贴边裁切。
        let tab_width = visible_tabs
            .iter()
            .map(|(_, label)| p.measure(label, 12.0, true).0 + 48.0)
            .fold(126.0f32, f32::max);
        let container_width = (count as f32 * tab_width + 6.0).min(c.w);
        let container = R::new(c.x, c.y, container_width, 36.0);
        p.round(container, 9.0, t.bg_sunken);
        p.round_stroke(container, 9.0, t.border, 1.0);
        let actual_tab_width = (container.w - 6.0) / count as f32;
        for (index, (page, label)) in visible_tabs.into_iter().enumerate() {
            let tab = R::new(
                container.x + 3.0 + index as f32 * actual_tab_width,
                container.y + 3.0,
                actual_tab_width,
                30.0,
            );
            let on = ui.page == page;
            let act = Act::Nav(page);
            let glyph = match page {
                Page::Battery => Icon::Battery,
                Page::Perf => Icon::Perf,
                Page::Light => Icon::Light,
                _ => Icon::Keys,
            };
            if on {
                p.round(tab, 7.0, t.accent);
            } else if ui.hover == Some(act) {
                p.round(tab, 7.0, with_alpha(t.text, 0x0E));
            }
            let icon_color = if on { t.accent_fg } else { t.text2 };
            let text_color = if on { t.accent_fg } else { t.text2 };
            let (text_width, _) = p.measure(label, 12.0, on);
            let total_width = 14.0 + 6.0 + text_width;
            let start_x = (tab.cx() - total_width * 0.5).max(tab.x + 6.0);
            let max_text_w = (tab.right() - (start_x + 20.0) - 4.0).max(0.0);
            draw_icon(
                p,
                glyph,
                R::new(start_x, tab.cy() - 7.0, 14.0, 14.0),
                icon_color,
                1.3,
            );
            p.text(
                label,
                R::new(start_x + 20.0, tab.y, (text_width + 2.0).min(max_text_w), tab.h),
                12.0,
                on,
                text_color,
                Align::Left,
            );
            ui.hot(tab, act);
        }
        p.hline(c.x, c.x + c.w, c.y + 44.0, t.border);
        c.y += 55.0;
    }
}

fn device_tray_settings(p: &mut Painter, ui: &mut Ui, d: &Data, c: &mut Cursor) {
    let Some(device) = d.selected else { return };
    let pref = d.cfg.tray_for(&device.key);
    let show_tray_device = d.cfg.shows_tray_battery_device();
    let selected = d.cfg.is_device_shown_in_tray(&device.key);
    let in_taskbar = d.cfg.device_in_taskbar(&device.key);
    let custom_low = d.cfg.device_low_threshold(&device.key);
    c.h2(p, crate::tr!("设备偏好"), false);
    let rows = 3
        + usize::from(show_tray_device)
        + usize::from(d.cfg.taskbar_widget_enabled);
    let card = c.card(p, layout::ROW_H * rows as f32);
    let mut y = card.y;
    if d.cfg.tray_icon_style.is_dual() {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::tr!("托盘常驻位置"),
            Some(crate::tr!("选择此设备在托盘图标中的位置")),
            158.0,
        );
        for (i, slot) in crate::settings::TraySlot::BOTH.into_iter().enumerate() {
            let active = d.cfg.tray_slot(&device.key) == Some(slot);
            let act = if i == 0 { Act::ToggleDeviceTray } else { Act::SetSecondaryTrayDevice };
            button(
                p, ui, R::new(ctl.x + 82.0 * i as f32, ctl.cy() - 15.0, 76.0, 30.0),
                slot.label(d.cfg.tray_icon_style), active, if active { Act::None } else { act },
            );
        }
        row_rule(p, card, area);
        y += layout::ROW_H;
    } else if d.cfg.uses_multi_tray_icons() {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::tr!("在托盘独立显示"),
            Some(crate::tr!("关闭后此设备不再占用独立托盘图标")),
            40.0,
        );
        let sw = R::new(ctl.x + 4.0, ctl.cy() - 10.0, 40.0, 20.0);
        p.switch(sw, selected, true);
        ui.hot(sw, Act::ToggleDeviceTray);
        row_rule(p, card, area);
        y += layout::ROW_H;
    } else if show_tray_device {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::tr!("标准托盘图标设备"),
            Some(crate::tr!("任务栏电量条会同时显示全部有电量设备")),
            150.0,
        );
        button(
            p,
            ui,
            R::new(ctl.x, ctl.cy() - 15.0, 150.0, 30.0),
            if selected {
                crate::tr!("已在标准托盘显示")
            } else {
                crate::tr!("设为标准托盘图标")
            },
            selected,
            if selected {
                Act::None
            } else {
                Act::ToggleDeviceTray
            },
        );
        row_rule(p, card, area);
        y += layout::ROW_H;
    }
    if d.cfg.taskbar_widget_enabled {
        let area = row_area(card, y);
        let ctl = row_label(
            p,
            area,
            crate::ui::feedback::text("在任务栏显示", "Show in taskbar"),
            Some(crate::ui::feedback::text(
                "关闭后此设备将从任务栏电量条中隐藏",
                "Hide this device from the taskbar battery strip when off",
            )),
            40.0,
        );
        let sw = R::new(ctl.x + 4.0, ctl.cy() - 10.0, 40.0, 20.0);
        p.switch(sw, in_taskbar, true);
        ui.hot(sw, Act::ToggleDeviceTaskbar);
        row_rule(p, card, area);
        y += layout::ROW_H;
    }
    let area = row_area(card, y);
    let ctl = row_label(
        p,
        area,
        crate::tr!("设备名称"),
        Some(d.cfg.device_name(device)),
        150.0,
    );
    button(
        p,
        ui,
        R::new(ctl.x, ctl.cy() - 15.0, 150.0, 30.0),
        crate::tr!("编辑名称"),
        false,
        Act::RenameDevice,
    );
    row_rule(p, card, area);
    let area = row_area(card, y + layout::ROW_H);
    let help = if pref.kind == crate::tray_prefs::TrayKind::Auto {
        crate::trf!(
            "自动识别为{}，可手动纠正",
            d.cfg.device_kind(device).label()
        )
    } else {
        crate::tr!("手动选择优先于自动识别").to_string()
    };
    let ctl = row_label(p, area, crate::tr!("设备类型"), Some(&help), 150.0);
    drop_button(
        p,
        ui,
        R::new(ctl.x, ctl.cy() - 15.0, 150.0, 30.0),
        Drop::TrayKind,
        d,
    );
    row_rule(p, card, area);
    let area = row_area(card, y + layout::ROW_H * 2.0);
    let low_help = if custom_low.is_some() {
        crate::ui::feedback::text(
            "已为此设备单独设置（仅控制软件标红与提醒）",
            "Custom for this device (in-app highlight & alerts only)",
        )
    } else {
        crate::ui::feedback::text(
            "跟随全局默认（仅控制软件标红与提醒）",
            "Following global default (in-app highlight & alerts only)",
        )
    };
    let ctl = row_label(
        p,
        area,
        crate::ui::feedback::text("低电量提醒阈值", "Low battery threshold"),
        Some(low_help),
        150.0,
    );
    drop_button(
        p,
        ui,
        R::new(ctl.x, ctl.cy() - 15.0, 150.0, 30.0),
        Drop::DeviceLowThreshold,
        d,
    );
    c.y = card.bottom();
}

// ───────────────────────── 入口 ─────────────────────────

/// 画当前页正文（内容坐标，滚动由 canvas 施加）。
pub fn page(p: &mut Painter, ui: &mut Ui, d: &Data, f: &Frame) {
    if d.basic.is_some() && matches!(ui.page, Page::Light | Page::Keys) {
        ui.page = Page::Battery;
    }
    if matches!(ui.page, Page::Perf | Page::Light | Page::Keys)
        && d.selected
            .is_some_and(|r| r.is_unconfirmed() || d.cfg.device_kind(r) != crate::tray_prefs::TrayKind::Mouse)
    {
        ui.page = Page::Battery;
        ui.set_open_drop(None);
        ui.cancel_edit();
    }
    // 读不到设备时，只有**依赖设备状态**的页面才锁定：设置页、灯光页、电量页
    // 的内容要么是本地设置、要么是只读展示，锁了反而没法用。
    // 占位状态（`State::default()`）也算读不到 —— 否则开关/下拉照常可点。
    ui.locked = !d.state.is_some_and(|s| !placeholder_state(s));
    if let Some(basic) = d.basic { ui.locked = !basic.connected ||
        !(basic.dpi.writable || basic.dpi.stage_writable || basic.dpi.stage_editable || basic.polling_rate.writable || basic.sensor_mode.writable); }
    ui.locked |= d.selected.is_some_and(|reading| reading.is_unconfirmed());

    let mut c = Cursor::new(f);
    if !matches!(ui.page, Page::Home | Page::Settings) {
        device_header(p, ui, d, &mut c);
    }
    match ui.page {
        Page::Home => home(p, ui, d, f, &mut c),
        Page::Battery => battery(p, ui, d, f, &mut c),
        Page::Perf => perf(p, ui, d, &mut c),
        Page::Light => light(p, ui, d, f, &mut c),
        Page::Keys => keys(p, ui, d, f, &mut c),
        Page::Settings => settings(p, ui, d, f, &mut c),
    }
    // 底部留白：不留的话最后一个卡片会紧贴窗口底边，
    // 而且滚到底时「最后一行是否完整可见」会算错。
    let total = c.y + layout::PAGE_PAD_BOTTOM;
    ui.set_content_h(ui.page, total);

    // 下拉弹层画在最上层（它的登记项最后加入 → 命中优先级最高）
    if let Some(drop) = ui.open_drop() {
        match drop {
            // 色盘是网格布局，和文字下拉不是同一套定位，走单独一支
            Drop::Palette(slot) => {
                if let Some(anchor) = ui.drop_rect() {
                    let cur = match slot {
                        crate::ui::widget::LIGHT_COLOR_SLOT => d.state.map(|s| s.light_rgb),
                        i => d.state.map(|s| s.rgb[(i as usize) & 3]),
                    };
                    draw_palette(p, ui, slot, anchor, cur, f);
                }
            }
            _ => draw_drop(p, ui, d, drop, f.viewport.bottom()),
        }
    }

    // 提示浮层画在最后面、且**钉在视口底部**（不随滚动走）。
    draw_toast(p, ui, d, f);
}

/// 底部提示浮层。
///
/// 三路文字都汇到这里：
/// 1. `gui.rs` 的 `say(...)`（「✔ 已保存」「✘ 保存设置失败：…」）；
/// 2. 后台命令的结果（「写入生效 已还原」）；
/// 3. `d.status` —— 后台读设备**失败**的原因。
///
/// 第 3 路以前根本没有出口：`Shared::status` 里的 `Error(String)` 那个
/// payload 谁也没读，表现为「读不出设备」和「设备休眠」在界面上长得一样，
/// 用户不知道是该动鼠标还是该排查线缆。判据是 `d.status` 非空。
///
/// 优先级：**瞬时提示（`ui.status`）压过常驻错误**。用户刚点了「应用」，
/// 他此刻要看的是这次点击的结果，不是上一轮读盘失败的那句话。
fn draw_toast(p: &mut Painter, ui: &mut Ui, d: &Data, f: &Frame) {
    /// 完全显示的时长。
    const HOLD: f32 = 2.0;
    /// 淡出时长。
    const FADE: f32 = 0.32;

    // 自动消退：瞬时提示（有 `status_time`）到点自己消失，
    // 常驻错误（`d.status`）没有时间戳，一直留着直到问题消失。
    let mut fade = 1.0f32;
    if let Some(t0) = ui.status_time {
        let el = t0.elapsed().as_secs_f32();
        if el >= HOLD + FADE {
            ui.clear_status();
        } else if el > HOLD {
            fade = 1.0 - (el - HOLD) / FADE;
        }
    }

    let transient = ui.status.trim();
    let raw = if !transient.is_empty() {
        transient
    } else {
        d.status.trim()
    };
    if raw.is_empty() {
        return;
    }

    // 剥掉正文里的 ✔ / ✘ 前缀 —— 状态图标已经表达了同一件事，
    // 留着就是「✘ 打叉图标 + ✘ 字符」双份。
    let mut kind = 2u8; // 0=错误 1=成功 2=普通
    let mut body = raw;
    for (pre, k) in [("✘", 0u8), ("✔", 1u8), ("⚠", 2u8), ("!", 2u8)] {
        if let Some(rest) = body.strip_prefix(pre) {
            kind = k;
            body = rest.trim_start();
            break;
        }
    }
    if body.is_empty() {
        return;
    }

    let t = p.t;
    let scroll = ui.scroll_y(ui.page);
    let view_h = f.viewport.bottom();

    let (fg_icon, bg_icon) = match kind {
        0 => (t.red, t.red_soft),
        1 => (t.green, t.green_soft),
        _ => (t.accent, t.accent_soft),
    };
    let glyph = match kind {
        0 => "×",
        1 => "✓",
        _ => "i",
    };

    // 宽度跟着文字走，最宽不超过内容区。
    let (tw, _) = p.measure(body, font::HINT, false);
    let icon_d = 18.0;
    let pad_x = 12.0;
    let gap = 9.0;
    let w = (tw + pad_x * 2.0 + icon_d + gap).min(f.width.max(180.0));
    let h = 40.0;
    let r = R::new(
        f.content.x + (f.width - w) / 2.0,
        scroll + view_h - h - 20.0,
        w,
        h,
    );

    let a = |c: u32| with_alpha(c, ((c >> 24) as f32 * fade) as u8);

    // 投影：两层偏移淡色，近似 Win11 的浮起感（GDI+ 没有 box-shadow）。
    if fade > 0.99 {
        p.round(
            R::new(r.x + 1.0, r.y + 3.0, r.w, r.h),
            11.0,
            with_alpha(0x0000_0000, 0x22),
        );
    }
    // 卡片本体：比页面底色高一层，靠描边和投影区分，不用刺眼的纯黑胶囊。
    p.round(r, 11.0, a(t.card));
    p.round_stroke(r, 11.0, a(t.border_strong), 1.0);

    // 左侧圆形状态徽标
    let cx = r.x + pad_x + icon_d / 2.0;
    let cy = r.cy();
    p.circle(cx, cy, icon_d / 2.0, a(bg_icon));
    p.text(
        glyph,
        R::new(cx - 7.0, cy - 8.0, 14.0, 16.0),
        11.0,
        true,
        a(fg_icon),
        Align::Center,
    );

    p.text(
        body,
        R::new(r.x + pad_x + icon_d + gap, r.y, r.w - pad_x * 2.0 - icon_d - gap, r.h),
        font::HINT,
        false,
        a(t.text),
        Align::Left,
    );

    // 吃掉点击：否则浮层底下的按钮会被误触（`ui.hot` 登记后
    // `hit()` 倒序取最后一个，这里登记得晚所以优先）。
    ui.hot(r, Act::None);
}

// ───────────────────────── 下拉弹层 ─────────────────────────

/// 画下拉框本体，并登记「打开弹层」。点击区域是整个矩形。
///
/// 必须在**绘制该行时**调用：它要拿到那一行的矩形，而弹层本身的矩形
/// 由 [`draw_drop`] 在最后登记（那时代码已经知道弹层该开在哪儿）。
fn drop_button(p: &mut Painter, ui: &mut Ui, r: R, drop: Drop, d: &Data) {
    let widest = options(drop, d)
        .iter()
        .map(|(label, _)| p.measure(label, 12.5, true).0 + 32.0)
        .fold(r.w, f32::max)
        .min(if drop == Drop::TaskbarMonitor { 280.0 } else { 240.0 });
    let width = if drop.tray_slot().is_some() {
        r.w
    } else {
        widest
    };
    let r = R::new(r.right() - width, r.y, width, r.h);
    let open = ui.open_drop() == Some(drop);
    select_box(p, r, &drop_current(drop, d), open);
    ui.hot(r, Act::OpenDrop(drop));
    // 记下这个下拉框的位置，弹层要贴着它开
    if open {
        let menu_w = widest.max(160.0);
        let menu_x = if drop.tray_slot().is_some() || drop == Drop::TaskbarMonitor {
            r.right() - menu_w
        } else {
            r.x
        };
        ui.set_drop_rect(R::new(menu_x, r.bottom() + 4.0, menu_w, 0.0));
        ui.set_drop_btn(r);
    }
}

/// 决定下拉弹层最终落在哪（翻上还是翻下）。
///
/// `anchor` 是 `drop_button` 初次估的矩形（紧贴按钮下方）；`h` 是弹层完整高度；
/// `view_h` 是当前视口高度。
///
/// 判定在**视口空间**做（`btn_bottom - scroll` 等）：
/// - 默认往下开（`btn.bottom() + 4.0`）；
/// - 如果往下开会戳出视口底边、且往上开的空间更大，就**翻到按钮上方**（`btn.y - h - 4.0`）；
/// - 这样在页面滚到任何位置、任何窗口高度下，弹层的全部选项都一定在可视区内。
fn place_drop(ui: &Ui, anchor: R, h: f32, view_h: f32) -> R {
    let scroll = ui.scroll_y(ui.page);
    let view_top = scroll + if ui.page == Page::Settings {
        layout::SETTINGS_BODY_TOP
    } else {
        layout::CONTENT_TOP
    };
    let view_bottom = scroll + view_h;
    let btn = ui.drop_btn().unwrap_or(anchor);

    let down_y = btn.bottom() + 4.0;
    let up_y = btn.y - h - 4.0;

    // 默认往下。只有当「下面放不下」且「上面空间更大」时才翻到上面
    let down_overflow = (down_y + h) > (view_bottom - 8.0);
    let y = if down_overflow {
        let space_below = (view_bottom - 8.0) - down_y;
        let space_above = btn.y - (view_top + 8.0);
        if space_above >= h || space_above > space_below {
            up_y.max(view_top + 8.0)
        } else {
            down_y
        }
    } else {
        down_y
    };

    R::new(anchor.x, y, anchor.w, h)
}

/// 画已经打开的弹层。
///
/// 弹层用**内容坐标**登记（和页面同一套），因为它是跟着内容滚动的。
fn draw_drop(p: &mut Painter, ui: &mut Ui, d: &Data, drop: Drop, view_h: f32) {
    let Some(anchor) = ui.drop_rect() else {
        return;
    };
    let opts = options(drop, d);
    if drop.tray_slot().is_some() {
        ui.tray_device_keys = d.readings.iter().map(|r| r.key.clone()).collect();
    } else if drop == Drop::TaskbarMonitor {
        ui.taskbar_monitor_options = super::dropdown::taskbar_monitor_entries(d)
            .into_iter()
            .map(|(_, monitor)| monitor)
            .collect();
    }
    // 空表直接返回：色盘走 `draw_palette`，但它也经过这里（`page()` 里
    // 按 `Drop` 分派）。不返回的话会画出一个 8px 高的空壳，
    // 而且 `set_drop_rect` 会把它登记成一个几乎点不到的矩形。
    if opts.is_empty() {
        return;
    }
    let item_h = 30.0;
    let h = opts.len() as f32 * item_h + 8.0;
    let r = place_drop(ui, anchor, h, view_h);

    // 阴影用两层淡色框近似（GDI+ 没有 box-shadow）
    p.round(
        R::new(r.x + 1.0, r.y + 2.0, r.w, r.h),
        layout::R_CARD,
        with_alpha(0x0000_0000, 0x28),
    );
    p.card(r, layout::R_CARD, p.t.card, p.t.border_strong);

    let sel = drop_selected(drop, d);
    for (i, (label, _)) in opts.iter().enumerate() {
        let ir = R::new(r.x + 4.0, r.y + 4.0 + i as f32 * item_h, r.w - 8.0, item_h);
        let act = Act::PickDrop(drop, i);
        let on = i == sel;
        if on {
            p.round(ir, 3.0, p.t.accent_soft);
        } else if ui.hover == Some(act) {
            p.round(ir, 3.0, with_alpha(p.t.text, 0x0C));
        }
        p.text(
            label,
            R::new(ir.x + 8.0, ir.y, ir.w - 16.0, ir.h),
            12.5,
            on,
            if on { p.t.accent } else { p.t.text },
            Align::Left,
        );
        // 选中项右侧打勾
        if on {
            let cx = ir.right() - 16.0;
            let cy = ir.cy();
            p.polyline(
                &[
                    (cx - 4.0, cy),
                    (cx - 1.0, cy + 3.0),
                    (cx + 5.0, cy - 4.0),
                ],
                p.t.accent,
                1.6,
            );
        }
        ui.hot(ir, act);
    }
    ui.set_drop_rect(r);
}

