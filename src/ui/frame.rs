
use crate::win32::Handle;
use crate::win32::{GetMonitorInfoW, MonitorFromWindow, MonitorInfo};
use std::sync::atomic::{AtomicU16, Ordering};

static UI_SCALE_PCT: AtomicU16 = AtomicU16::new(crate::settings::DEFAULT_UI_SCALE);

pub fn set_ui_scale_pct(pct: u16) {
    let pct = if crate::settings::UI_SCALE_OPTIONS.contains(&pct) {
        pct
    } else {
        crate::settings::DEFAULT_UI_SCALE
    };
    UI_SCALE_PCT.store(pct, Ordering::Relaxed);
}

pub fn ui_scale_pct() -> u16 {
    UI_SCALE_PCT.load(Ordering::Relaxed)
}

/// 计算主界面有效缩放倍率（系统 DPI 缩放 × 用户界面缩放档位），并钳在安全区间内。
pub fn effective_scale_for(system_scale: f32, ui_scale_pct: u16) -> f32 {
    let base = if system_scale.is_finite() && system_scale > 0.2 && system_scale < 8.0 {
        system_scale
    } else {
        1.0
    };
    let factor = if crate::settings::UI_SCALE_OPTIONS.contains(&ui_scale_pct) {
        f32::from(ui_scale_pct) / 100.0
    } else {
        1.0
    };
    (base * factor).clamp(0.5, 4.0)
}

pub fn effective_scale(ui_scale_pct: u16) -> f32 {
    effective_scale_for(crate::dwm::system_scale(), ui_scale_pct)
}

// ── 窗口样式位 ──
const GWL_STYLE: i32 = -16;
const WS_CAPTION: isize = 0x00C0_0000;
const WS_SYSMENU: isize = 0x0008_0000;
const WS_THICKFRAME: isize = 0x0004_0000;
const WS_MINIMIZEBOX: isize = 0x0002_0000;
const WS_MAXIMIZEBOX: isize = 0x0001_0000;
const WS_MAXIMIZE: isize = 0x0100_0000;

// ── 消息 ──
const WM_CLOSE: u32 = 0x0010;
const WM_SYSCOMMAND: u32 = 0x0112;

pub const HTCLIENT: isize = 1;
pub const HTCAPTION: isize = 2;
pub const HTMINBUTTON: isize = 8;
pub const HTMAXBUTTON: isize = 9;
pub const HTLEFT: isize = 10;
pub const HTRIGHT: isize = 11;
pub const HTTOP: isize = 12;
pub const HTTOPLEFT: isize = 13;
pub const HTTOPRIGHT: isize = 14;
pub const HTBOTTOM: isize = 15;
pub const HTBOTTOMLEFT: isize = 16;
pub const HTBOTTOMRIGHT: isize = 17;
pub const HTCLOSE: isize = 20;

/// 边缘缩放的抓取宽度（**逻辑像素**）。
///
/// 8 是 Windows 的惯用值（`SM_CXPADDEDBORDER` + 边框宽度之和）。
/// 太窄用户抓不住，太宽会把卡片边缘的点击吃掉。
const RESIZE_BORDER: f32 = 8.0;

// ── 系统命令 ──
pub const SC_MINIMIZE: usize = 0xF020;
pub const SC_MAXIMIZE: usize = 0xF030;
pub const SC_RESTORE: usize = 0xF120;

/// 拿掉系统标题栏，保留缩放边框。
///
/// 必须在窗口建好之后、`dispatch_thread_events` 之前调。
/// 返回 `true` = 样式改成功（或本来就是对的）。
pub fn go_frameless(hwnd: Handle) -> bool {
    let style = crate::ui::canvas::get_window_long(hwnd, GWL_STYLE);
    if style == 0 {
        return false;
    }
    let mut new_style = style;
    // 去掉 caption 和系统菜单（左上角那个图标菜单）
    new_style &= !WS_CAPTION;
    new_style &= !WS_SYSMENU;
    // **保留并补齐**这几个：没有 WS_THICKFRAME 就没有边缘缩放和 Aero Snap；
    // 没有 MIN/MAXBOX 的话，最大化按钮点了也没用，任务栏右键菜单也是灰的。
    new_style |= WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
    if new_style == style {
        return true;
    }
    crate::ui::canvas::set_window_long(hwnd, GWL_STYLE, new_style);
    // 改完样式要通知系统重算非客户区，否则那一圈 8px 边框仍然按旧样式留着，
    // 客户区比窗口小一圈、页面右下角露白。
    crate::ui::canvas::set_window_pos(
        hwnd,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
    );
    true
}

const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_FRAMECHANGED: u32 = 0x0020;

/// 窗口当前是不是最大化（`WS_MAXIMIZE` 位）。
pub fn is_maximized(hwnd: Handle) -> bool {
    crate::ui::canvas::get_window_long(hwnd, GWL_STYLE) & WS_MAXIMIZE != 0
}

pub fn owner_is_maximized(hwnd: Handle) -> bool {
    let parent = crate::ui::canvas::get_parent(hwnd);
    is_maximized(if parent.is_null() { hwnd } else { parent })
}

fn monitor_work_rect(hwnd: Handle) -> Option<crate::win32::Rect> {
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if mon.is_null() {
        return None;
    }
    let mut mi = MonitorInfo {
        cb_size: std::mem::size_of::<MonitorInfo>() as u32,
        ..Default::default()
    };
    (unsafe { GetMonitorInfoW(mon, &mut mi) } != 0).then_some(mi.rc_work)
}

fn clamp_rect_to_work(
    cur: crate::win32::Rect,
    want_w: i32,
    want_h: i32,
    min_w: i32,
    min_h: i32,
    work: crate::win32::Rect,
) -> (i32, i32, i32, i32) {
    let max_w = work.width().max(320);
    let max_h = work.height().max(240);
    let w = want_w.clamp(min_w.min(max_w), max_w);
    let h = want_h.clamp(min_h.min(max_h), max_h);
    let cx = cur.left + cur.width() / 2;
    let cy = cur.top + cur.height() / 2;
    let x = (cx - w / 2).clamp(work.left, (work.right - w).max(work.left));
    let y = (cy - h / 2).clamp(work.top, (work.bottom - h).max(work.top));
    (x, y, w, h)
}

/// 仅调整窗口外框使其客户区满足给定逻辑尺寸，不改变窗口位置，也不套用主窗口最小尺寸（供弹窗与通用窗口使用）。
pub fn keep_client_size(hwnd: Handle, want_w: f32, want_h: f32, scale: f32) {
    let want_pw = (want_w * scale).round() as i32;
    let want_ph = (want_h * scale).round() as i32;
    let mut cr = crate::win32::Rect::default();
    let mut wr = crate::win32::Rect::default();
    crate::ui::canvas::get_client_rect(hwnd, &mut cr);
    crate::ui::canvas::get_window_rect(hwnd, &mut wr);
    let dw = (wr.width() - cr.width()).max(0);
    let dh = (wr.height() - cr.height()).max(0);
    crate::ui::canvas::set_window_pos(
        hwnd,
        0,
        0,
        want_pw + dw,
        want_ph + dh,
        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
}

/// 主窗口启动时对齐客户区尺寸，并按所在显示器工作区钳制尺寸与位置，避免高界面缩放档位超出屏幕。
pub fn fit_main_client_size(hwnd: Handle, want_w: f32, want_h: f32, scale: f32) {
    let want_pw = (want_w * scale).round() as i32;
    let want_ph = (want_h * scale).round() as i32;
    let mut cr = crate::win32::Rect::default();
    let mut wr = crate::win32::Rect::default();
    crate::ui::canvas::get_client_rect(hwnd, &mut cr);
    crate::ui::canvas::get_window_rect(hwnd, &mut wr);
    let dw = (wr.width() - cr.width()).max(0);
    let dh = (wr.height() - cr.height()).max(0);
    if let Some(work) = monitor_work_rect(hwnd) {
        let (min_w, min_h) = crate::ui::layout::min_window_size(scale);
        let (x, y, w, h) = clamp_rect_to_work(wr, want_pw + dw, want_ph + dh, min_w, min_h, work);
        crate::ui::canvas::set_window_pos(hwnd, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    } else {
        crate::ui::canvas::set_window_pos(
            hwnd,
            0,
            0,
            want_pw + dw,
            want_ph + dh,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// 切换主界面缩放档位时，以当前窗口中心为锚点等比缩放窗口，并限制在所在显示器工作区内。
pub fn resize_for_scale(hwnd: Handle, old_scale: f32, new_scale: f32) {
    if is_maximized(hwnd)
        || !(old_scale.is_finite() && old_scale > 0.2 && new_scale.is_finite() && new_scale > 0.2)
    {
        return;
    }
    let mut cr = crate::win32::Rect::default();
    let mut wr = crate::win32::Rect::default();
    crate::ui::canvas::get_client_rect(hwnd, &mut cr);
    crate::ui::canvas::get_window_rect(hwnd, &mut wr);
    let dw = (wr.width() - cr.width()).max(0);
    let dh = (wr.height() - cr.height()).max(0);
    let logical_w = (cr.width().max(1) as f32) / old_scale;
    let logical_h = (cr.height().max(1) as f32) / old_scale;
    let want_w = (logical_w * new_scale).round() as i32 + dw;
    let want_h = (logical_h * new_scale).round() as i32 + dh;
    let (min_w, min_h) = crate::ui::layout::min_window_size(new_scale);
    if let Some(work) = monitor_work_rect(hwnd) {
        let (x, y, w, h) = clamp_rect_to_work(wr, want_w, want_h, min_w, min_h, work);
        crate::ui::canvas::set_window_pos(hwnd, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    } else {
        crate::ui::canvas::set_window_pos(
            hwnd,
            0,
            0,
            want_w.max(min_w),
            want_h.max(min_h),
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

const SWP_NOACTIVATE: u32 = 0x0010;

/// 处理 `WM_NCCALCSIZE`。返回 `Some(r)` 表示已处理，`None` 交给 `DefWindowProc`。
///
/// **无论 wparam 为何值，一律返回 0（客户区 = 整个窗口矩形）**。
/// 这一条是彻底去掉系统标题栏的核心：
/// 以前在 `wparam == 0` 时返回了 `None`，导致在窗口隐藏重显或某些 `SetWindowPos` 时
/// Windows 默认过程介入、重新算出了 21px 经典蓝条标题栏。
/// 全部返回 0 后，系统永远不会为本窗口生成非客户区标题栏。
pub fn on_nccalcsize(_wparam: usize) -> Option<isize> {
    Some(0)
}

pub fn logical_hit(
    x: f32,
    y: f32,
    client_w: f32,
    client_h: f32,
    title_h: f32,
    maximized: bool,
) -> isize {
    // ① 三条按钮
    if (0.0..=title_h).contains(&y) {
        if let Some(b) = crate::ui::titlebar::hit(x, y, client_w) {
            return match b {
                crate::ui::titlebar::Btn::Minimize => HTMINBUTTON,
                crate::ui::titlebar::Btn::Maximize => HTMAXBUTTON,
                crate::ui::titlebar::Btn::Close => HTCLOSE,
            };
        }
    }

    // ② 四边 + 四角缩放。**最大化时不给边缘命中码** —— 用户想把窗口往下
    //    拖回来时，碰到的是「上边缘缩放」而不是标题栏拖动，窗口纹丝不动。
    if !maximized {
        let b = RESIZE_BORDER;
        let left = x < b;
        let right = x > client_w - b;
        let top = y < b;
        let bottom = y > client_h - b;
        // 角的优先级高于边（先判两组都成立的情况）
        match (left, right, top, bottom) {
            (true, _, true, _) => return HTTOPLEFT,
            (_, true, true, _) => return HTTOPRIGHT,
            (true, _, _, true) => return HTBOTTOMLEFT,
            (_, true, _, true) => return HTBOTTOMRIGHT,
            (true, _, _, _) => return HTLEFT,
            (_, true, _, _) => return HTRIGHT,
            (_, _, true, _) => return HTTOP,
            (_, _, _, true) => return HTBOTTOM,
            _ => {}
        }
    }

    // 设置齿轮属于客户区，不能触发窗口拖动。
    if crate::ui::titlebar::settings_rect(client_w).contains(x, y) {
        return HTCLIENT;
    }
    // ③ 标题栏其余部分 = 可拖动
    if (0.0..=title_h).contains(&y) {
        return HTCAPTION;
    }

    HTCLIENT
}

/// 这个命中码要不要交给系统做非客户区操作（拖动 / 缩放）。
pub fn is_nc_drag(hit: isize) -> bool {
    hit == HTCAPTION || (HTLEFT..=HTBOTTOMRIGHT).contains(&hit)
}

/// 这个命中码是不是三条窗口按钮之一。
pub fn is_sys_button(hit: isize) -> bool {
    matches!(hit, HTMINBUTTON | HTMAXBUTTON | HTCLOSE)
}

/// 点三条按钮时发对应的系统命令。返回 `true` = 已处理。
///
/// 最小化/最大化走 `WM_SYSCOMMAND`（系统动画、任务栏状态同步都在里面）；
/// 关闭走 `WM_CLOSE` —— **不能直接 `DestroyWindow`**，那样会绕过
/// gui.rs 的「关闭到托盘」判断，用户勾了托盘也会被直接杀掉。
pub fn on_sys_button(hwnd: Handle, hit: isize) -> bool {
    match hit {
        HTMINBUTTON => {
            sys_command(hwnd, SC_MINIMIZE);
            true
        }
        HTMAXBUTTON => {
            if is_maximized(hwnd) {
                sys_command(hwnd, SC_RESTORE);
            } else {
                sys_command(hwnd, SC_MAXIMIZE);
            }
            true
        }
        HTCLOSE => {
            crate::ui::canvas::post_message(hwnd, WM_CLOSE, 0, 0);
            true
        }
        _ => false,
    }
}

/// 双击标题栏 → 最大化 / 还原。
pub fn toggle_maximize(hwnd: Handle) {
    if is_maximized(hwnd) {
        sys_command(hwnd, SC_RESTORE);
    } else {
        sys_command(hwnd, SC_MAXIMIZE);
    }
}

/// 发一个系统命令。
///
/// 用 `PostMessageW(WM_SYSCOMMAND)` 而不是直接调 `ShowWindow`：
/// 前者会走完整的系统流程（含 `WM_GETMINMAXINFO`、任务栏状态同步、动画）。
pub fn sys_command(hwnd: Handle, cmd: usize) {
    crate::ui::canvas::post_message(hwnd, WM_SYSCOMMAND, cmd, 0);
}

/// 处理 `WM_GETMINMAXINFO`：修正最大化时的位置和尺寸，别盖住任务栏。
///
/// 无边框窗口的经典坑：`WS_THICKFRAME` 让系统以为边框宽度是 8px，
/// 最大化后窗口比工作区大一圈 —— 任务栏被盖掉、右侧多出 8px 在屏幕外。
/// 修法是拿 `MonitorInfo.rc_work` 自己算。
///
/// `lparam` 指向 `MINMAXINFO`。字段布局（x64，每个字段 4 字节）：
/// ```c
/// 偏移 0  POINT ptReserved
/// 偏移 8  POINT ptMaxSize
/// 偏移 16 POINT ptMaxPosition
/// 偏移 24 POINT ptMinTrackSize
/// 偏移 32 POINT ptMaxTrackSize
/// ```
pub fn on_getminmaxinfo(hwnd: Handle, lparam: isize) {
    if lparam == 0 {
        return;
    }
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if mon.is_null() {
        return;
    }
    let mut mi = MonitorInfo {
        cb_size: std::mem::size_of::<MonitorInfo>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(mon, &mut mi) } == 0 {
        return;
    }
    let work = mi.rc_work;
    let full = mi.rc_monitor;
    let (raw_min_w, raw_min_h) = crate::ui::layout::min_window_size(effective_scale(ui_scale_pct()));
    let min_w = raw_min_w.min(work.width().max(320));
    let min_h = raw_min_h.min(work.height().max(240));

    // SAFETY: `lparam` 是系统给的 `MINMAXINFO*`，按文档布局写。
    // 用 `*mut i32` 逐字段写而不是声明一个 Rust 结构体：那个结构体
    // 只在 Win32 这里用一次，多一个 `#[repr(C)]` 类型就多一处可能对不齐的地方。
    unsafe {
        let base = lparam as *mut i32;
        // ptMaxSize（偏移 8 = 第 2 个 i32 起）
        *base.add(2) = work.width();
        *base.add(3) = work.height();
        // ptMaxPosition（偏移 16 = 第 4 个 i32 起）：相对**显示器**原点的偏移，
        // 不是屏幕绝对坐标 —— 多显示器时写绝对坐标会让窗口跳到主屏左上角。
        *base.add(4) = work.left - full.left;
        *base.add(5) = work.top - full.top;
        // ptMinTrackSize（偏移 24 = 第 6、7 个 i32）：拖边框时系统不会让我们
        // 缩到比这更小，页面也就不会挤成一条缝。
        *base.add(6) = min_w;
        *base.add(7) = min_h;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_scale_combines_system_dpi_and_valid_ui_scale() {
        assert!((effective_scale_for(1.0, 100) - 1.0).abs() < 1e-6);
        assert!((effective_scale_for(1.5, 125) - 1.875).abs() < 1e-6);
        assert!((effective_scale_for(1.0, 90) - 0.9).abs() < 1e-6);
        // 非法系统缩放或非法档位安全回落到 1.0。
        assert!((effective_scale_for(f32::NAN, 125) - 1.25).abs() < 1e-6);
        assert!((effective_scale_for(1.25, 200) - 1.25).abs() < 1e-6);
        // 极端高倍率钳制在上限 4.0。
        assert!((effective_scale_for(3.5, 150) - 4.0).abs() < 1e-6);
    }

    #[test]
    fn clamp_rect_to_work_keeps_scaled_window_inside_monitor_bounds() {
        let work = crate::win32::Rect::new(0, 0, 1920, 1040);
        let cur = crate::win32::Rect::new(100, 100, 1200, 840);
        let (x, y, w, h) = clamp_rect_to_work(cur, 2100, 1200, 900, 600, work);
        assert_eq!((x, y, w, h), (0, 0, 1920, 1040));

        // 贴近右边界放大时自动向左回拉，防止关闭按钮跑出屏幕外。
        let near_edge = crate::win32::Rect::new(1100, 300, 1900, 900);
        let (x2, y2, w2, h2) = clamp_rect_to_work(near_edge, 1100, 740, 800, 560, work);
        assert!(x2 >= work.left && x2 + w2 <= work.right);
        assert!(y2 >= work.top && y2 + h2 <= work.bottom);
    }
}
