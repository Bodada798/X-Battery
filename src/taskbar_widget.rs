//! Optional battery strip directly left of the Windows notification area.
//!
//! Windows has no public notification-area text API. This is our own layered,
//! non-activating child window embedded in the taskbar. It hides itself
//! if the taskbar is missing, vertical, RTL or covered by a full-screen app.

use crate::win32::{Handle, Rect};
use core::ffi::c_void;
mod render;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap},
    ptr,
    sync::{
        atomic::{AtomicU32, AtomicUsize, Ordering},
        Condvar, Mutex, OnceLock,
    },
    time::Duration,
};

const CLASS_NAME: &str = "RBatteryTaskbarStrip";
const GWL_STYLE: i32 = -16;
const GWL_EXSTYLE: i32 = -20;
const WS_EX_LAYOUTRTL: u32 = 0x0040_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const WS_CHILD: u32 = 0x4000_0000;
#[cfg(test)]
const WS_POPUP: u32 = 0x8000_0000;
const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
#[cfg(test)]
const HWND_TOPMOST: Handle = !0usize as Handle;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOREDRAW: u32 = 0x0008;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SWP_NOOWNERZORDER: u32 = 0x0200;
const ULW_ALPHA: u32 = 0x0000_0002;
const WM_DESTROY: u32 = 0x0002;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_DISPLAYCHANGE: u32 = 0x007e;
const WM_MOUSEACTIVATE: u32 = 0x0021;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_MOUSELEAVE: u32 = 0x02a3;
const TME_LEAVE: u32 = 0x0000_0002;
const CS_DBLCLKS: u32 = 0x0008;
const WM_CANCELMODE: u32 = 0x001f;
const WM_DPICHANGED: u32 = 0x02e0;
const WM_THEMECHANGED: u32 = 0x031a;
const WM_DWMCOMPOSITIONCHANGED: u32 = 0x031e;
const WM_DWMCOLORIZATIONCOLORCHANGED: u32 = 0x0320;
const MA_NOACTIVATE: isize = 3;

pub const CLICK_QUERY_OPEN: usize = 1;
pub const CLICK_OPEN: usize = 2;
pub const CLICK_CLOSE: usize = 3;
pub const CLICK_OPEN_MAIN: usize = 4;
pub const CLICK_REPAINT: usize = 5;

#[derive(Clone, Copy, Default)]
struct ClickGesture {
    pressed: Option<(usize, bool)>,
    suppress_release: Option<usize>,
}

impl ClickGesture {
    fn press(&mut self, window: usize, popup_visible: bool) {
        self.suppress_release = None;
        self.pressed = Some((window, popup_visible));
    }

    fn double_click(&mut self, window: usize) {
        self.pressed = None;
        self.suppress_release = Some(window);
    }

    fn take_suppressed_release(&mut self, window: usize) -> bool {
        if self.suppress_release == Some(window) {
            self.suppress_release = None;
            true
        } else {
            false
        }
    }

    fn release(&mut self, window: usize, inside: bool) -> Option<usize> {
        let (pressed_window, was_visible) = self.pressed.take()?;
        (inside && pressed_window == window).then_some(if was_visible { CLICK_CLOSE } else { CLICK_OPEN })
    }

    fn cancel(&mut self, window: usize) {
        if self.pressed.is_some_and(|(pressed_window, _)| pressed_window == window) {
            self.pressed = None;
        }
        if self.suppress_release == Some(window) {
            self.suppress_release = None;
        }
    }
}

thread_local! {
    static CLICK_GESTURE: Cell<ClickGesture> = Cell::new(ClickGesture::default());
}

static NOTIFY_WINDOW: AtomicUsize = AtomicUsize::new(0);
static CLICK_MESSAGE: AtomicU32 = AtomicU32::new(0);
static CLASS_REGISTERED: AtomicU32 = AtomicU32::new(0);
static REPAINT_REQUESTED: AtomicU32 = AtomicU32::new(0);
static LOCATION_SYNC_PENDING: AtomicU32 = AtomicU32::new(0);
static HOVERED: AtomicUsize = AtomicUsize::new(0);
static TRACKED_TASKBARS: OnceLock<Mutex<Vec<usize>>> = OnceLock::new();

const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
const OBJID_WINDOW: i32 = 0;

type WinEventProc = unsafe extern "system" fn(
    hook: Handle,
    event: u32,
    hwnd: Handle,
    id_object: i32,
    id_child: i32,
    event_thread: u32,
    event_time: u32,
);

fn tracked_taskbars() -> &'static Mutex<Vec<usize>> {
    TRACKED_TASKBARS.get_or_init(|| Mutex::new(Vec::new()))
}

fn track_taskbar(taskbar: Handle) {
    if taskbar.is_null() { return; }
    let mut bars = tracked_taskbars().lock().unwrap_or_else(|p| p.into_inner());
    let key = taskbar as usize;
    if !bars.contains(&key) {
        bars.push(key);
    }
}

fn untrack_taskbar(taskbar: Handle) {
    if taskbar.is_null() { return; }
    let mut bars = tracked_taskbars().lock().unwrap_or_else(|p| p.into_inner());
    let key = taskbar as usize;
    if let Some(pos) = bars.iter().position(|item| *item == key) {
        bars.swap_remove(pos);
    }
}

unsafe extern "system" fn taskbar_location_event_proc(
    _hook: Handle,
    _event: u32,
    hwnd: Handle,
    id_object: i32,
    id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if id_object != OBJID_WINDOW || id_child != 0 || hwnd.is_null() {
        return;
    }
    let tracked = tracked_taskbars()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains(&(hwnd as usize));
    if !tracked {
        return;
    }
    if LOCATION_SYNC_PENDING.swap(1, Ordering::AcqRel) == 0 {
        let notify = NOTIFY_WINDOW.load(Ordering::Relaxed) as Handle;
        let message = CLICK_MESSAGE.load(Ordering::Relaxed);
        if !notify.is_null() && message != 0 {
            unsafe { PostMessageW(notify, message, CLICK_REPAINT, 0) };
        } else {
            LOCATION_SYNC_PENDING.store(0, Ordering::Release);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorOption {
    pub id: String,
    pub label: String,
}

const EDD_GET_DEVICE_INTERFACE_NAME: u32 = 0x0000_0001;
const MONITOR_DEFAULTTONULL: u32 = 0;
const MONITOR_DEFAULTTOPRIMARY: u32 = 1;

#[repr(C)]
struct MonitorInfoExW {
    cb_size: u32,
    rc_monitor: Rect,
    rc_work: Rect,
    flags: u32,
    sz_device: [u16; 32],
}

#[repr(C)]
struct DisplayDeviceW {
    cb: u32,
    device_name: [u16; 32],
    device_string: [u16; 128],
    state_flags: u32,
    device_id: [u16; 128],
    device_key: [u16; 128],
}

#[repr(C)]
struct TrackMouseEventInfo {
    cb_size: u32,
    dw_flags: u32,
    hwnd_track: Handle,
    dw_hover_time: u32,
}

type WndProc = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;
type EnumWndProc = unsafe extern "system" fn(Handle, isize) -> i32;

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    wnd_proc: Option<WndProc>,
    cls_extra: i32,
    wnd_extra: i32,
    h_instance: Handle,
    h_icon: Handle,
    h_cursor: Handle,
    hbr_background: Handle,
    menu_name: *const u16,
    class_name: *const u16,
    h_icon_sm: Handle,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Size {
    cx: i32,
    cy: i32,
}

#[repr(C)]
struct BlendFunction {
    blend_op: u8,
    blend_flags: u8,
    source_constant_alpha: u8,
    alpha_format: u8,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(class: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        parameter: *mut c_void,
    ) -> Handle;
    fn DefWindowProcW(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize;
    fn FindWindowExW(
        parent: Handle,
        after: Handle,
        class_name: *const u16,
        title: *const u16,
    ) -> Handle;
    fn GetWindowRect(hwnd: Handle, out: *mut Rect) -> i32;
    fn GetClientRect(hwnd: Handle, out: *mut Rect) -> i32;
    fn GetParent(hwnd: Handle) -> Handle;
    fn ScreenToClient(hwnd: Handle, point: *mut Point) -> i32;
    fn SetCapture(hwnd: Handle) -> Handle;
    fn GetCapture() -> Handle;
    fn ReleaseCapture() -> i32;
    fn SetWindowPos(
        hwnd: Handle,
        after: Handle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
    fn ShowWindow(hwnd: Handle, command: i32) -> i32;
    fn IsWindow(hwnd: Handle) -> i32;
    fn DestroyWindow(hwnd: Handle) -> i32;
    fn GetWindowLongW(hwnd: Handle, index: i32) -> i32;
    fn GetForegroundWindow() -> Handle;
    fn GetShellWindow() -> Handle;
    fn GetWindowThreadProcessId(hwnd: Handle, process_id: *mut u32) -> u32;
    fn GetCurrentProcessId() -> u32;
    fn IsWindowVisible(hwnd: Handle) -> i32;
    fn IsIconic(hwnd: Handle) -> i32;
    fn EnumChildWindows(parent: Handle, callback: EnumWndProc, lparam: isize) -> i32;
    fn EnumWindows(callback: EnumWndProc, lparam: isize) -> i32;
    fn GetClassNameW(hwnd: Handle, out: *mut u16, max_count: i32) -> i32;
    fn GetDpiForWindow(hwnd: Handle) -> u32;
    fn PostMessageW(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> i32;
    fn TrackMouseEvent(event: *mut TrackMouseEventInfo) -> i32;
    fn LoadCursorW(instance: Handle, cursor: *const u16) -> Handle;
    fn UpdateLayeredWindow(
        hwnd: Handle,
        dst: Handle,
        dst_point: *const Point,
        size: *const Size,
        src: Handle,
        src_point: *const Point,
        key: u32,
        blend: *const BlendFunction,
        flags: u32,
    ) -> i32;
    fn MonitorFromPoint(point: Point, flags: u32) -> Handle;
    fn EnumDisplayDevicesW(
        device: *const u16,
        dev_num: u32,
        display_device: *mut DisplayDeviceW,
        flags: u32,
    ) -> i32;
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        hmod_win_event_proc: Handle,
        pfn_win_event_proc: WinEventProc,
        id_process: u32,
        id_thread: u32,
        dw_flags: u32,
    ) -> Handle;
    fn UnhookWinEvent(hook: Handle) -> i32;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StripContent {
    pub items: Vec<StripItem>,
    pub empty_label: Option<String>,
}

impl StripContent {
    fn is_displayable(&self) -> bool {
        !self.items.is_empty() || self.empty_label.as_deref().is_some_and(|label| !label.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StripItem {
    pub level: Option<crate::device::BatteryPercent>,
    pub charging: bool,
    pub kind: crate::tray_prefs::TrayKind,
    pub low_threshold: u8,
}

struct StripInstance {
    hwnd: Handle,
    taskbar: Handle,
    location_hook: Handle,
    is_primary: bool,
    layout: Option<(StripContent, bool, u32, render::Layout)>,
    rendered: Option<(usize, i32, bool)>,
    rendered_size: (i32, i32),
    hide_ticks: u8,
    last_pos: (i32, i32),
}

impl StripInstance {
    fn new(hwnd: Handle, taskbar: Handle, is_primary: bool) -> Self {
        let location_hook = if !hwnd.is_null() && !taskbar.is_null() {
            track_taskbar(taskbar);
            let mut pid = 0u32;
            let tid = unsafe { GetWindowThreadProcessId(taskbar, &mut pid) };
            if pid != 0 && tid != 0 {
                unsafe {
                    SetWinEventHook(
                        EVENT_OBJECT_LOCATIONCHANGE,
                        EVENT_OBJECT_LOCATIONCHANGE,
                        ptr::null_mut(),
                        taskbar_location_event_proc,
                        pid,
                        tid,
                        WINEVENT_OUTOFCONTEXT,
                    )
                }
            } else {
                ptr::null_mut()
            }
        } else {
            ptr::null_mut()
        };
        Self {
            hwnd,
            taskbar,
            location_hook,
            is_primary,
            layout: None,
            rendered: None,
            rendered_size: (0, 0),
            hide_ticks: 0,
            last_pos: (i32::MIN, i32::MIN),
        }
    }

    fn hide_now(&mut self) {
        if !self.hwnd.is_null() && unsafe { IsWindowVisible(self.hwnd) } != 0 {
            unsafe { ShowWindow(self.hwnd, 0) };
        }
        self.hide_ticks = 0;
        let _ = HOVERED.compare_exchange(
            self.hwnd as usize,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        self.rendered = None;
        self.rendered_size = (0, 0);
        self.last_pos = (i32::MIN, i32::MIN);
        REPAINT_REQUESTED.store(1, Ordering::Release);
    }

    fn request_hide(&mut self, is_visible: bool) {
        if !is_visible {
            self.hide_ticks = 0;
            return;
        }
        self.hide_ticks = self.hide_ticks.saturating_add(1);
        if self.hide_ticks >= 2 {
            self.hide_now();
        }
    }

    fn screen_rect(&self) -> Option<Rect> {
        let hwnd = self.hwnd;
        if hwnd.is_null()
            || unsafe { IsWindow(hwnd) } == 0
            || unsafe { IsWindowVisible(hwnd) } == 0
        {
            return None;
        }
        let mut rect = Rect::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) } != 0
            && rect.right > rect.left
            && rect.bottom > rect.top
        {
            return Some(rect);
        }
        let (screen_x, screen_y) = self.last_pos;
        let (width, height) = self.rendered_size;
        if screen_x != i32::MIN && width > 0 && height > 0 {
            Some(Rect::new(screen_x, screen_y, screen_x + width, screen_y + height))
        } else {
            None
        }
    }

    fn host_available(&self) -> bool {
        let taskbar = self.taskbar;
        if taskbar.is_null() || unsafe { IsWindow(taskbar) } == 0 {
            return false;
        }
        let mut bar = Rect::default();
        if unsafe { GetWindowRect(taskbar, &mut bar) } == 0
            || unsafe { GetWindowLongW(taskbar, GWL_EXSTYLE) } as u32 & WS_EX_LAYOUTRTL != 0
            || bar.bottom - bar.top > bar.right - bar.left
        {
            return false;
        }
        if self.is_primary {
            let tray = find_tray_notify(taskbar);
            let mut tray_rect = Rect::default();
            !tray.is_null()
                && unsafe { GetWindowRect(tray, &mut tray_rect) } != 0
                && horizontal_taskbar_supported(bar, tray_rect)
        } else {
            bar.right > bar.left && bar.bottom > bar.top
        }
    }

    fn destroy(&mut self) {
        let hook = core::mem::replace(&mut self.location_hook, ptr::null_mut());
        if !hook.is_null() {
            unsafe { UnhookWinEvent(hook) };
        }
        let taskbar = core::mem::replace(&mut self.taskbar, ptr::null_mut());
        if !taskbar.is_null() {
            untrack_taskbar(taskbar);
        }
        let hwnd = core::mem::replace(&mut self.hwnd, ptr::null_mut());
        if !hwnd.is_null() {
            let _ = HOVERED.compare_exchange(hwnd as usize, 0, Ordering::AcqRel, Ordering::Acquire);
            if unsafe { IsWindow(hwnd) } != 0 {
                unsafe { DestroyWindow(hwnd) };
            }
        }
        self.layout = None;
        self.rendered = None;
        self.rendered_size = (0, 0);
        self.hide_ticks = 0;
        self.last_pos = (i32::MIN, i32::MIN);
    }

    fn paint_and_position(
        &mut self,
        content: Option<&StripContent>,
        light: bool,
        position: crate::settings::TaskbarPosition,
        invalidated: bool,
    ) {
        let hwnd = self.hwnd;
        let taskbar = self.taskbar;
        if hwnd.is_null() || taskbar.is_null() {
            return;
        }
        let was_visible = unsafe { IsWindowVisible(hwnd) } != 0;
        let mut bar = Rect::default();
        let dpi = unsafe { GetDpiForWindow(taskbar) };
        let scale = (if dpi == 0 { 96 } else { dpi }) as f32 / 96.0;
        // Only a full-screen window covering this taskbar's monitor hides it.
        let monitor = unsafe { crate::win32::MonitorFromWindow(taskbar, 2) };
        let mut monitor_info: crate::win32::MonitorInfo = unsafe { core::mem::zeroed() };
        monitor_info.cb_size = core::mem::size_of::<crate::win32::MonitorInfo>() as u32;
        if unsafe { GetWindowRect(taskbar, &mut bar) } == 0
            || unsafe { IsWindowVisible(taskbar) } == 0
            || unsafe { GetWindowLongW(taskbar, GWL_EXSTYLE) } as u32 & WS_EX_LAYOUTRTL != 0
            || bar.bottom - bar.top > bar.right - bar.left
            || monitor.is_null()
            || unsafe { crate::win32::GetMonitorInfoW(monitor, &mut monitor_info) } == 0
        {
            self.request_hide(was_visible);
            return;
        }
        let Some(tray_rect) = detect_tray_rect(taskbar, bar, self.is_primary, scale) else {
            self.request_hide(was_visible);
            return;
        };
        let tray = find_tray_notify(taskbar);
        if !horizontal_taskbar_exposed(bar, tray_rect, monitor_info.rc_monitor) {
            self.hide_now();
            return;
        }
        let foreground = unsafe { GetForegroundWindow() };
        let mut foreground_process = 0u32;
        if !foreground.is_null() {
            unsafe { GetWindowThreadProcessId(foreground, &mut foreground_process) };
        }
        let mut foreground_rect = Rect::default();
        let foreground_fullscreen = !foreground.is_null()
            && foreground_process != unsafe { GetCurrentProcessId() }
            && foreground != taskbar
            && foreground != hwnd
            && (tray.is_null() || foreground != tray)
            && foreground != unsafe { GetShellWindow() }
            && unsafe { IsWindowVisible(foreground) } != 0
            && unsafe { GetWindowRect(foreground, &mut foreground_rect) } != 0
            && covers_monitor(foreground_rect, monitor_info.rc_monitor);
        if foreground_fullscreen {
            self.hide_now();
            return;
        }
        self.hide_ticks = 0;
        let Some(content) = content.filter(|c| c.is_displayable()) else {
            self.hide_now();
            return;
        };
        if !self.layout.as_ref().is_some_and(|(old, old_light, old_dpi, _)| {
            old == content && *old_light == light && *old_dpi == dpi
        }) {
            let Some(measured) = render::Layout::new(content, light, scale) else {
                self.hide_now();
                return;
            };
            self.layout = Some((content.clone(), light, dpi, measured));
            self.rendered = None;
        }
        let measured = &self.layout.as_ref().unwrap().3;
        let available_width = strip_available_width(bar, tray_rect, scale, position);
        let max_visible = measured.visible_count(available_width);
        if max_visible == 0 {
            self.request_hide(was_visible);
            return;
        }
        let mut obstacles = collect_taskbar_obstacles(taskbar, hwnd, bar, tray_rect);
        if let Some(widgets_rect) = detect_win11_widgets_obstacle(taskbar, bar, scale, self.is_primary) {
            obstacles.push(widgets_rect);
        }
        let Some((visible, x)) = (1..=max_visible).rev().find_map(|count| {
            let candidate_w = measured.width(count);
            place_strip(bar, tray_rect, candidate_w, scale, position, &obstacles)
                .map(|origin_x| (count, origin_x))
        }) else {
            self.request_hide(was_visible);
            return;
        };
        let height = bar.bottom - bar.top;
        let hovered = HOVERED.load(Ordering::Acquire) == hwnd as usize;
        let render_key = (visible, height, hovered);
        let needs_repaint =
            !was_visible || invalidated || self.rendered != Some(render_key);
        let raster = if needs_repaint {
            let Some(raster) = measured.raster(visible, height, hovered) else {
                self.hide_now();
                return;
            };
            Some(raster)
        } else {
            None
        };
        let (width, height) = if let Some(raster) = &raster {
            (raster.width, raster.height)
        } else {
            let size = self.rendered_size;
            if size.0 <= 0 || size.1 <= 0 {
                self.hide_now();
                return;
            }
            size
        };
        let y = bar.top + (bar.bottom - bar.top - height) / 2;
        let current_pos = (x, y);
        let desired = Rect::new(x, y, x + width, y + height);
        let mut current = Rect::default();
        let geometry_changed = !was_visible
            || unsafe { GetWindowRect(hwnd, &mut current) } == 0
            || current != desired;
        if was_visible && !needs_repaint && !geometry_changed {
            return;
        }
        if let Some(raster) = &raster {
            if !paint_raster(hwnd, raster, current_pos) {
                self.hide_now();
                return;
            }
            self.rendered = Some(render_key);
            self.rendered_size = (raster.width, raster.height);
        }
        if !was_visible || (geometry_changed && raster.is_none()) {
            let mut client_position = Point { x, y };
            if unsafe { ScreenToClient(taskbar, &mut client_position) } == 0 {
                self.hide_now();
                return;
            }
            let flags = SWP_NOACTIVATE
                | SWP_NOOWNERZORDER
                | if was_visible {
                    SWP_NOZORDER | SWP_NOREDRAW
                } else {
                    SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE
                };
            let positioned = unsafe {
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    client_position.x,
                    client_position.y,
                    width,
                    height,
                    flags,
                )
            };
            if positioned == 0 {
                crate::diagnostics::event_once(
                    "taskbar_widget_position_failed",
                    &format!("GetLastError={}", crate::win32::last_error()),
                );
                self.hide_now();
                return;
            }
        }
        self.last_pos = current_pos;
    }
}

pub struct TaskbarWidget {
    instances: RefCell<Vec<StripInstance>>,
    updates: WindowUpdates,
    // Read-only queries during a synchronous window callback use the last
    // completed state instead of borrowing the instances being updated.
    visible_rects: RefCell<Vec<(Handle, Rect)>>,
    available: Cell<bool>,
    enabled: Cell<bool>,
    light: Cell<bool>,
    position: Cell<crate::settings::TaskbarPosition>,
    monitor: RefCell<crate::settings::TaskbarMonitor>,
    content: RefCell<Option<StripContent>>,
}

#[derive(Default)]
struct WindowUpdates {
    running: Cell<bool>,
    pending: Cell<bool>,
    recreate: Cell<bool>,
}

struct ReadWindowGuard<'a>(&'a Cell<bool>);
impl<'a> ReadWindowGuard<'a> {
    fn new(running: &'a Cell<bool>) -> Self {
        running.set(true);
        Self(running)
    }
}
impl Drop for ReadWindowGuard<'_> {
    fn drop(&mut self) { self.0.set(false); }
}

impl WindowUpdates {
    fn run(&self, recreate: bool, mut update: impl FnMut(bool)) {
        self.pending.set(true);
        self.recreate.set(self.recreate.get() || recreate);
        if self.running.replace(true) { return; }
        struct Reset<'a>(&'a Cell<bool>);
        impl Drop for Reset<'_> {
            fn drop(&mut self) { self.0.set(false); }
        }
        let _reset = Reset(&self.running);
        // Win32 can synchronously call back while creating, painting or
        // destroying a child window. Coalesce those requests; a continuous
        // stream must yield to the message loop and resume at the next tick.
        for _ in 0..2 {
            if !self.pending.replace(false) { break; }
            update(self.recreate.replace(false));
        }
    }
}

fn request_hover_repaint() {
    REPAINT_REQUESTED.store(1, Ordering::Release);
    let notify = NOTIFY_WINDOW.load(Ordering::Relaxed) as Handle;
    let message = CLICK_MESSAGE.load(Ordering::Relaxed);
    if !notify.is_null() && message != 0 {
        unsafe { PostMessageW(notify, message, CLICK_REPAINT, 0) };
    }
}

unsafe extern "system" fn window_proc(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_MOUSEMOVE => {
            let key = hwnd as usize;
            if HOVERED.swap(key, Ordering::AcqRel) != key {
                let mut track = TrackMouseEventInfo {
                    cb_size: core::mem::size_of::<TrackMouseEventInfo>() as u32,
                    dw_flags: TME_LEAVE,
                    hwnd_track: hwnd,
                    dw_hover_time: 0,
                };
                unsafe { TrackMouseEvent(&mut track) };
                request_hover_repaint();
            }
            0
        }
        WM_MOUSELEAVE => {
            if HOVERED
                .compare_exchange(hwnd as usize, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                request_hover_repaint();
            }
            0
        }
        WM_LBUTTONDOWN => {
            let notify = NOTIFY_WINDOW.load(Ordering::Relaxed) as Handle;
            let message = CLICK_MESSAGE.load(Ordering::Relaxed);
            if !notify.is_null() && message != 0 {
                // Capture actual visibility at mouse-down, before focus changes.
                let visible = unsafe { crate::win32::SendMessageW(notify, message, CLICK_QUERY_OPEN, 0) } != 0;
                CLICK_GESTURE.with(|cell| {
                    let mut gesture = cell.get();
                    gesture.press(hwnd as usize, visible);
                    cell.set(gesture);
                });
                unsafe { SetCapture(hwnd); }
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            CLICK_GESTURE.with(|cell| {
                let mut gesture = cell.get();
                gesture.double_click(hwnd as usize);
                cell.set(gesture);
            });
            if unsafe { GetCapture() } == hwnd { unsafe { ReleaseCapture(); } }
            let notify = NOTIFY_WINDOW.load(Ordering::Relaxed) as Handle;
            let message = CLICK_MESSAGE.load(Ordering::Relaxed);
            if !notify.is_null() && message != 0 {
                unsafe { PostMessageW(notify, message, CLICK_OPEN_MAIN, 0) };
            }
            0
        }
        WM_LBUTTONUP => {
            let mut rect = Rect::default();
            let x = (lp as u16) as i16 as i32;
            let y = ((lp >> 16) as u16) as i16 as i32;
            let inside = unsafe { GetClientRect(hwnd, &mut rect) } != 0
                && x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom;
            let suppressed = CLICK_GESTURE.with(|cell| {
                let mut gesture = cell.get();
                let suppressed = gesture.take_suppressed_release(hwnd as usize);
                cell.set(gesture);
                suppressed
            });
            if suppressed {
                if unsafe { GetCapture() } == hwnd { unsafe { ReleaseCapture(); } }
                return 0;
            }
            let action = CLICK_GESTURE.with(|cell| {
                let mut gesture = cell.get();
                let action = gesture.release(hwnd as usize, inside);
                cell.set(gesture);
                action
            });
            if unsafe { GetCapture() } == hwnd { unsafe { ReleaseCapture(); } }
            let notify = NOTIFY_WINDOW.load(Ordering::Relaxed) as Handle;
            let message = CLICK_MESSAGE.load(Ordering::Relaxed);
            let action = action.or_else(|| {
                if !inside || notify.is_null() || message == 0 {
                    return None;
                }
                let visible = unsafe {
                    crate::win32::SendMessageW(notify, message, CLICK_QUERY_OPEN, 0)
                } != 0;
                Some(if visible { CLICK_CLOSE } else { CLICK_OPEN })
            });
            if let Some(action) = action.filter(|_| !notify.is_null() && message != 0) {
                unsafe { PostMessageW(notify, message, action, hwnd as isize) };
            }
            0
        }
        WM_CANCELMODE | WM_DESTROY => {
            CLICK_GESTURE.with(|cell| {
                let mut gesture = cell.get();
                gesture.cancel(hwnd as usize);
                cell.set(gesture);
            });
            if HOVERED
                .compare_exchange(hwnd as usize, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
                && msg == WM_CANCELMODE
            {
                request_hover_repaint();
            }
            if msg == WM_CANCELMODE && unsafe { GetCapture() } == hwnd { unsafe { ReleaseCapture(); } }
            0
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED | WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED
        | WM_DWMCOLORIZATIONCOLORCHANGED => {
            REPAINT_REQUESTED.store(1, Ordering::Release);
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE,
        WM_ERASEBKGND => 1,
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

impl TaskbarWidget {
    pub fn new(notify: Handle, click_message: u32) -> Self {
        NOTIFY_WINDOW.store(notify as usize, Ordering::Relaxed);
        CLICK_MESSAGE.store(click_message, Ordering::Relaxed);
        REPAINT_REQUESTED.store(1, Ordering::Release);
        Self {
            instances: RefCell::new(Vec::new()),
            updates: WindowUpdates::default(),
            visible_rects: RefCell::new(Vec::new()),
            available: Cell::new(false),
            enabled: Cell::new(false),
            light: Cell::new(false),
            position: Cell::new(crate::settings::TaskbarPosition::Right),
            monitor: RefCell::new(crate::settings::TaskbarMonitor::Primary),
            content: RefCell::new(None),
        }
    }

    pub fn sync(
        &self,
        enabled: bool,
        content: Option<StripContent>,
        light: bool,
        position: crate::settings::TaskbarPosition,
        monitor: &crate::settings::TaskbarMonitor,
    ) {
        self.enabled.set(enabled);
        self.light.set(light);
        self.position.set(position);
        {
            let mut cur = self.monitor.borrow_mut();
            if *cur != *monitor {
                *cur = monitor.clone();
                REPAINT_REQUESTED.store(1, Ordering::Release);
            }
        }
        *self.content.borrow_mut() = content;
        self.update(false);
    }

    pub fn tick(&self) {
        self.update(false);
    }

    pub fn recreate(&self) {
        self.update(true);
    }

    fn update(&self, recreate: bool) {
        LOCATION_SYNC_PENDING.store(0, Ordering::Release);
        self.updates.run(recreate, |recreate| {
            if recreate || !self.enabled.get() { self.destroy(); }
            if self.enabled.get() {
                self.ensure_windows();
                self.paint_and_position();
            }
            let instances = self.instances.borrow();
            let rects = instances.iter().filter_map(|inst|
                inst.screen_rect().map(|rect| (inst.hwnd, rect))).collect();
            let available = instances.iter().any(StripInstance::host_available);
            drop(instances);
            *self.visible_rects.borrow_mut() = rects;
            self.available.set(available);
        });
    }

    pub fn invalidate(&self) {
        REPAINT_REQUESTED.store(1, Ordering::Release);
    }

    /// 返回指定被点击电量条窗口的屏幕矩形；未指定句柄时回退首个可见实例。
    pub fn screen_rect_for(&self, clicked: Handle) -> Option<Rect> {
        if self.updates.running.get() {
            let rects = self.visible_rects.borrow();
            return rects.iter().find(|(hwnd, _)| *hwnd == clicked)
                .or_else(|| rects.first()).map(|(_, rect)| *rect);
        }
        // Protect read-side Win32 calls too: a callback may request a rebuild.
        let _guard = ReadWindowGuard::new(&self.updates.running);
        let instances = self.instances.borrow();
        if !clicked.is_null() {
            if let Some(rect) = instances
                .iter()
                .find(|inst| inst.hwnd == clicked)
                .and_then(StripInstance::screen_rect)
            {
                return Some(rect);
            }
        }
        instances.iter().find_map(StripInstance::screen_rect)
    }

    pub fn host_available(&self) -> bool {
        if !self.enabled.get()
            || !self
                .content
                .borrow()
                .as_ref()
                .is_some_and(StripContent::is_displayable)
        {
            return false;
        }
        if self.updates.running.get() { return self.available.get(); }
        let _guard = ReadWindowGuard::new(&self.updates.running);
        self.instances.borrow().iter().any(StripInstance::host_available)
    }

    fn ensure_windows(&self) {
        let primary_raw = unsafe {
            crate::win32::FindWindowW(crate::win32::to_wide("Shell_TrayWnd").as_ptr(), ptr::null())
        };
        let primary = (!primary_raw.is_null() && !find_tray_notify(primary_raw).is_null())
            .then_some(primary_raw as usize);
        let secondaries: Vec<(usize, String)> = secondary_taskbar_handles()
            .into_iter()
            .map(|h| (h as usize, monitor_id_for_bar(h)))
            .collect();
        let target = self.monitor.borrow().clone();
        let (desired, _) = select_target_bars(&target, primary, &secondaries);
        if desired.is_empty() && primary_raw.is_null() {
            crate::diagnostics::event_once(
                "taskbar_widget_unavailable",
                "Shell_TrayWnd or TrayNotifyWnd was not found",
            );
        }

        let mut instances = self.instances.borrow_mut();

        // 先移除不再匹配或已失效的实例。
        instances.retain_mut(|inst| {
            let alive = !inst.hwnd.is_null()
                && unsafe { IsWindow(inst.hwnd) } != 0
                && !inst.taskbar.is_null()
                && unsafe { IsWindow(inst.taskbar) } != 0
                && unsafe { GetParent(inst.hwnd) } == inst.taskbar
                && desired.contains(&(inst.taskbar as usize));
            if alive {
                true
            } else {
                inst.destroy();
                false
            }
        });

        // 为新出现的目标任务栏创建子窗口。
        for bar_id in desired {
            let bar = bar_id as Handle;
            if instances.iter().any(|inst| inst.taskbar == bar) {
                continue;
            }
            let is_primary = Some(bar_id) == primary;
            let hwnd = create_strip_window(bar);
            if hwnd.is_null() {
                continue;
            }
            crate::win32::disable_window_ime(hwnd);
            instances.push(StripInstance::new(hwnd, bar, is_primary));
        }

        let secondary_xaml: Vec<usize> = instances
            .iter()
            .filter(|s| {
                !s.is_primary
                    && find_tray_notify(s.taskbar).is_null()
                    && has_win11_xaml_taskbar(s.taskbar)
            })
            .map(|s| s.taskbar as usize)
            .collect();
        update_uia_targets(secondary_xaml);
    }

    fn paint_and_position(&self) {
        let invalidated = REPAINT_REQUESTED.swap(0, Ordering::AcqRel) != 0;
        let content = self.content.borrow().clone();
        let light = self.light.get();
        let position = self.position.get();
        let mut instances = self.instances.borrow_mut();
        for inst in instances.iter_mut() {
            inst.paint_and_position(content.as_ref(), light, position, invalidated);
        }
    }

    fn destroy(&self) {
        update_uia_targets(Vec::new());
        let mut instances = self.instances.borrow_mut();
        for inst in instances.iter_mut() {
            inst.destroy();
        }
        instances.clear();
        REPAINT_REQUESTED.store(1, Ordering::Release);
    }
}

fn find_tray_notify(taskbar: Handle) -> Handle {
    unsafe {
        FindWindowExW(
            taskbar,
            ptr::null_mut(),
            crate::win32::to_wide("TrayNotifyWnd").as_ptr(),
            ptr::null(),
        )
    }
}

/// 识别目标任务栏的右侧时钟/通知区边界：
/// - 主屏或 StartAllBack 副屏：读取 `TrayNotifyWnd`
/// - Win10 副屏：读取 `ClockButton` / 资讯控件
/// - Win11 XAML 副屏：复用后台独立 `IUIAutomation` 线程实测的 `SystemTrayIcon` 边界
fn detect_tray_rect(taskbar: Handle, bar: Rect, is_primary: bool, scale: f32) -> Option<Rect> {
    let tray = find_tray_notify(taskbar);
    if !tray.is_null() {
        let mut tray_rect = Rect::default();
        if unsafe { GetWindowRect(tray, &mut tray_rect) } != 0
            && (is_primary || unsafe { IsWindowVisible(tray) } != 0)
            && horizontal_taskbar_supported(bar, tray_rect)
        {
            return Some(tray_rect);
        }
        if is_primary {
            return None;
        }
    } else if is_primary {
        return None;
    }

    let edge_margin = (scale * 8.0).round() as i32;
    if !has_win11_xaml_taskbar(taskbar) {
        let mut right = bar.right - edge_margin;
        for cls in ["ClockButton", "TrayClockWClass", "ShellFeedsTaskbarViewWindow", "DynamicContent2"] {
            let child = unsafe {
                FindWindowExW(
                    taskbar,
                    ptr::null_mut(),
                    crate::win32::to_wide(cls).as_ptr(),
                    ptr::null(),
                )
            };
            let mut r = Rect::default();
            if !child.is_null()
                && unsafe { IsWindowVisible(child) } != 0
                && unsafe { GetWindowRect(child, &mut r) } != 0
                && r.left > bar.left
                && r.right <= bar.right + 16
                && r.right > r.left
                && r.left < right
            {
                right = r.left;
            }
        }
        return Some(Rect::new(right, bar.top, bar.right, bar.bottom));
    }

    let span = uia_span_for(taskbar as usize)?;
    if !span.measured {
        return None;
    }
    let right = span
        .clock_left
        .filter(|&left| left > bar.left && left <= bar.right)
        .unwrap_or(bar.right - edge_margin);
    Some(Rect::new(right, bar.top, bar.right, bar.bottom))
}

// ---- 多显示器硬件标识与 Win11 副屏时钟后台 UIA 实测 ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SecondarySpan {
    measured: bool,
    clock_left: Option<i32>,
}

#[derive(Default)]
struct UiaState {
    targets: Vec<usize>,
    spans: HashMap<usize, SecondarySpan>,
    dirty: bool,
}

fn uia_hub() -> &'static (Mutex<UiaState>, Condvar) {
    static HUB: OnceLock<(Mutex<UiaState>, Condvar)> = OnceLock::new();
    HUB.get_or_init(|| (Mutex::new(UiaState::default()), Condvar::new()))
}

fn start_uia_thread_once() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("x-battery-taskbar-uia".into())
            .spawn(uia_worker_loop);
    });
}

fn update_uia_targets(targets: Vec<usize>) {
    if targets.is_empty() && uia_hub().0.lock().is_ok_and(|g| g.targets.is_empty()) {
        return;
    }
    if !targets.is_empty() {
        start_uia_thread_once();
    }
    if let Ok(mut state) = uia_hub().0.lock() {
        let changed = state.targets != targets;
        state.targets = targets.clone();
        state.spans.retain(|k, _| targets.contains(k));
        if changed && !state.targets.is_empty() {
            state.dirty = true;
            uia_hub().1.notify_all();
        }
    }
}

fn uia_span_for(bar: usize) -> Option<SecondarySpan> {
    let state = uia_hub().0.lock().ok()?;
    state.spans.get(&bar).copied()
}

fn uia_worker_loop() {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};

    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let _guard = com_ok.then_some(ComGuard);
    let uia: Option<IUIAutomation> = if com_ok {
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.ok()
    } else {
        None
    };

    let (lock, cv) = uia_hub();
    loop {
        let targets = {
            let mut state = match lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            while state.targets.is_empty() {
                state = match cv.wait(state) {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
            }
            if !state.dirty {
                let (next, _) = match cv.wait_timeout(state, Duration::from_secs(3)) {
                    Ok(res) => res,
                    Err(p) => p.into_inner(),
                };
                state = next;
            }
            state.dirty = false;
            state.targets.clone()
        };
        if targets.is_empty() {
            continue;
        }
        let mut updates = Vec::with_capacity(targets.len());
        for bar in targets {
            let span = measure_secondary_clock(uia.as_ref(), bar as Handle);
            updates.push((bar, span));
        }
        let mut notify_repaint = false;
        if let Ok(mut state) = lock.lock() {
            for (bar, span) in updates {
                if state.targets.contains(&bar) {
                    let prev = state.spans.insert(bar, span);
                    if prev != Some(span) {
                        notify_repaint = true;
                    }
                }
            }
        }
        if notify_repaint {
            request_hover_repaint();
        }
    }
}

fn measure_secondary_clock(
    uia: Option<&windows::Win32::UI::Accessibility::IUIAutomation>,
    bar: Handle,
) -> SecondarySpan {
    use windows::core::BSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{TreeScope_Descendants, UIA_AutomationIdPropertyId};

    let mut br = Rect::default();
    if unsafe { GetWindowRect(bar, &mut br) } == 0 || br.right <= br.left {
        return SecondarySpan {
            measured: false,
            clock_left: None,
        };
    }
    let Some(uia) = uia else {
        return SecondarySpan {
            measured: true,
            clock_left: None,
        };
    };
    let Ok(root) = (unsafe { uia.ElementFromHandle(HWND(bar)) }) else {
        return SecondarySpan {
            measured: false,
            clock_left: None,
        };
    };
    let prop = VARIANT::from(BSTR::from("SystemTrayIcon"));
    let Ok(cond) = (unsafe { uia.CreatePropertyCondition(UIA_AutomationIdPropertyId, &prop) }) else {
        return SecondarySpan {
            measured: true,
            clock_left: None,
        };
    };
    let mut clock_left: Option<i32> = None;
    if let Ok(all) = unsafe { root.FindAll(TreeScope_Descendants, &cond) } {
        let len = unsafe { all.Length() }.unwrap_or(0);
        for i in 0..len {
            if let Ok(el) = unsafe { all.GetElement(i) } {
                if let Ok(r) = unsafe { el.CurrentBoundingRectangle() } {
                    if r.right > r.left && r.left >= br.left && r.right <= br.right + 16 {
                        clock_left = Some(clock_left.map_or(r.left, |cur| cur.min(r.left)));
                    }
                }
            }
        }
    }
    SecondarySpan {
        measured: true,
        clock_left,
    }
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn secondary_taskbar_handles() -> Vec<Handle> {
    let mut out = Vec::new();
    let cls = crate::win32::to_wide("Shell_SecondaryTrayWnd");
    let mut after = ptr::null_mut();
    loop {
        let bar = unsafe { FindWindowExW(ptr::null_mut(), after, cls.as_ptr(), ptr::null()) };
        if bar.is_null() {
            break;
        }
        if unsafe { IsWindowVisible(bar) } != 0 {
            out.push(bar);
        }
        after = bar;
    }
    out
}

fn monitor_id_for_bar(bar: Handle) -> String {
    let mon = unsafe { crate::win32::MonitorFromWindow(bar, MONITOR_DEFAULTTONULL) };
    if mon.is_null() {
        return String::new();
    }
    let mut mi: MonitorInfoExW = unsafe { core::mem::zeroed() };
    mi.cb_size = core::mem::size_of::<MonitorInfoExW>() as u32;
    if unsafe {
        crate::win32::GetMonitorInfoW(mon, (&mut mi as *mut MonitorInfoExW).cast())
    } == 0
    {
        return String::new();
    }
    let mut dd: DisplayDeviceW = unsafe { core::mem::zeroed() };
    dd.cb = core::mem::size_of::<DisplayDeviceW>() as u32;
    if unsafe {
        EnumDisplayDevicesW(
            mi.sz_device.as_ptr(),
            0,
            &mut dd,
            EDD_GET_DEVICE_INTERFACE_NAME,
        )
    } != 0
    {
        let id = wide_to_string(&dd.device_id);
        if !id.is_empty() {
            return id;
        }
    }
    wide_to_string(&mi.sz_device)
}

fn monitor_label_for_bar(bar: Handle) -> String {
    let mon = unsafe { crate::win32::MonitorFromWindow(bar, MONITOR_DEFAULTTONULL) };
    let mut mi: MonitorInfoExW = unsafe { core::mem::zeroed() };
    mi.cb_size = core::mem::size_of::<MonitorInfoExW>() as u32;
    if mon.is_null()
        || unsafe { crate::win32::GetMonitorInfoW(mon, (&mut mi as *mut MonitorInfoExW).cast()) } == 0
    {
        return crate::ui::feedback::text("其他显示器", "Other monitor").to_string();
    }
    let dev = wide_to_string(&mi.sz_device);
    let mut label = if let Some(idx) = dev.find("DISPLAY") {
        let num = &dev[idx + 7..];
        if crate::i18n::english() {
            format!("Display {num}")
        } else {
            format!("显示器 {num}")
        }
    } else {
        crate::ui::feedback::text("其他显示器", "Other monitor").to_string()
    };
    let primary_mon = unsafe { MonitorFromPoint(Point { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut pm: MonitorInfoExW = unsafe { core::mem::zeroed() };
    pm.cb_size = core::mem::size_of::<MonitorInfoExW>() as u32;
    if !primary_mon.is_null()
        && unsafe {
            crate::win32::GetMonitorInfoW(primary_mon, (&mut pm as *mut MonitorInfoExW).cast())
        } != 0
    {
        let dx = (mi.rc_monitor.left + mi.rc_monitor.right - pm.rc_monitor.left - pm.rc_monitor.right) / 2;
        let dy = (mi.rc_monitor.top + mi.rc_monitor.bottom - pm.rc_monitor.top - pm.rc_monitor.bottom) / 2;
        let side = if dx.abs() >= dy.abs() {
            if dx < 0 {
                crate::ui::feedback::text("左侧", "left")
            } else {
                crate::ui::feedback::text("右侧", "right")
            }
        } else if dy < 0 {
            crate::ui::feedback::text("上方", "above")
        } else {
            crate::ui::feedback::text("下方", "below")
        };
        if crate::i18n::english() {
            label.push_str(&format!(" ({side})"));
        } else {
            label.push_str(&format!("（{side}）"));
        }
    }
    label
}

pub fn available_secondary_monitors() -> Vec<MonitorOption> {
    let mut out: Vec<MonitorOption> = secondary_taskbar_handles()
        .into_iter()
        .filter_map(|bar| {
            let id = monitor_id_for_bar(bar);
            (!id.is_empty()).then(|| MonitorOption {
                id,
                label: monitor_label_for_bar(bar),
            })
        })
        .collect();
    out.sort_by(|a, b| a.label.cmp(&b.label).then_with(|| a.id.cmp(&b.id)));
    out
}

fn monitor_model(id: &str) -> Option<&str> {
    let start = id.find("DISPLAY#")? + 8;
    let rest = &id[start..];
    let end = rest.find('#')?;
    (end > 0).then_some(&rest[..end])
}

pub fn match_monitor_index(ids: &[String], target: &str) -> Option<usize> {
    if let Some(pos) = ids.iter().position(|id| id.eq_ignore_ascii_case(target)) {
        return Some(pos);
    }
    let model = monitor_model(target)?;
    let mut found: Option<usize> = None;
    for (i, id) in ids.iter().enumerate() {
        if monitor_model(id) == Some(model) {
            if found.is_some() {
                return None;
            }
            found = Some(i);
        }
    }
    found
}

pub fn find_monitor_option<'a>(
    monitors: &'a [MonitorOption],
    target: &str,
) -> Option<&'a MonitorOption> {
    let ids: Vec<String> = monitors.iter().map(|m| m.id.clone()).collect();
    match_monitor_index(&ids, target).map(|i| &monitors[i])
}

fn select_target_bars(
    monitor: &crate::settings::TaskbarMonitor,
    primary: Option<usize>,
    secondaries: &[(usize, String)],
) -> (Vec<usize>, bool) {
    match monitor {
        crate::settings::TaskbarMonitor::Primary => (primary.into_iter().collect(), false),
        crate::settings::TaskbarMonitor::All => {
            let mut out: Vec<usize> = primary.into_iter().collect();
            out.extend(secondaries.iter().map(|(h, _)| *h));
            (out, false)
        }
        crate::settings::TaskbarMonitor::Display(id) => {
            let ids: Vec<String> = secondaries.iter().map(|(_, s)| s.clone()).collect();
            if let Some(idx) = match_monitor_index(&ids, id) {
                (vec![secondaries[idx].0], false)
            } else {
                (primary.into_iter().collect(), !id.is_empty())
            }
        }
    }
}

fn create_strip_window(taskbar: Handle) -> Handle {
    if CLASS_REGISTERED.swap(1, Ordering::AcqRel) == 0 {
        let class_name = crate::win32::to_wide(CLASS_NAME);
        let cursor = unsafe { LoadCursorW(ptr::null_mut(), 32512usize as *const u16) };
        let class = WndClassExW {
            cb_size: core::mem::size_of::<WndClassExW>() as u32,
            style: CS_DBLCLKS,
            wnd_proc: Some(window_proc),
            cls_extra: 0,
            wnd_extra: 0,
            h_instance: unsafe { crate::win32::GetModuleHandleW(ptr::null()) },
            h_icon: ptr::null_mut(),
            h_cursor: cursor,
            hbr_background: ptr::null_mut(),
            menu_name: ptr::null(),
            class_name: class_name.as_ptr(),
            h_icon_sm: ptr::null_mut(),
        };
        if unsafe { RegisterClassExW(&class) } == 0 {
            crate::diagnostics::event_once(
                "taskbar_widget_register_failed",
                &format!("GetLastError={}", crate::win32::last_error()),
            );
            CLASS_REGISTERED.store(0, Ordering::Release);
            return ptr::null_mut();
        }
    }
    let class_name = crate::win32::to_wide(CLASS_NAME);
    let window_name = crate::win32::to_wide("X-Battery Taskbar Strip");
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            window_name.as_ptr(),
            WS_CHILD | WS_CLIPSIBLINGS,
            0,
            0,
            1,
            1,
            taskbar,
            ptr::null_mut(),
            crate::win32::GetModuleHandleW(ptr::null()),
            ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        crate::diagnostics::event_once(
            "taskbar_widget_create_failed",
            &format!("GetLastError={}", crate::win32::last_error()),
        );
    }
    hwnd
}

fn paint_raster(hwnd: Handle, raster: &render::Raster, position: (i32, i32)) -> bool {
    let mut destination = Point { x: position.0, y: position.1 };
    if unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32 & WS_CHILD != 0
        && unsafe { ScreenToClient(GetParent(hwnd), &mut destination) } == 0
    {
        return false;
    }
    let Some(bitmap) = raster.bitmap() else { return false; };
    let screen = unsafe { crate::win32::GetDC(ptr::null_mut()) };
    if screen.is_null() {
        unsafe { crate::win32::DeleteObject(bitmap) };
        return false;
    }
    let memory = unsafe { crate::win32::CreateCompatibleDC(screen) };
    if memory.is_null() {
        unsafe {
            crate::win32::ReleaseDC(ptr::null_mut(), screen);
            crate::win32::DeleteObject(bitmap);
        }
        return false;
    }
    let previous = unsafe { crate::win32::SelectObject(memory, bitmap) };
    let size = Size { cx: raster.width, cy: raster.height };
    let source = Point { x: 0, y: 0 };
    let blend = BlendFunction {
        blend_op: 0,
        blend_flags: 0,
        source_constant_alpha: 255,
        alpha_format: 1,
    };
    let painted = unsafe {
        UpdateLayeredWindow(
            hwnd, screen, &destination, &size, memory, &source, 0, &blend, ULW_ALPHA,
        ) != 0
    };
    let error = (!painted).then(crate::win32::last_error);
    unsafe {
        crate::win32::SelectObject(memory, previous);
        crate::win32::DeleteObject(bitmap);
        crate::win32::DeleteDC(memory);
        crate::win32::ReleaseDC(ptr::null_mut(), screen);
    }
    if let Some(error) = error {
        crate::diagnostics::event_once(
            "taskbar_widget_paint_failed", &format!("GetLastError={error}"),
        );
    }
    painted
}

fn covers_monitor(window: Rect, monitor: Rect) -> bool {
    monitor.right > monitor.left && monitor.bottom > monitor.top
        && window.left <= monitor.left && window.top <= monitor.top
        && window.right >= monitor.right && window.bottom >= monitor.bottom
}

fn horizontal_taskbar_exposed(bar: Rect, tray: Rect, monitor: Rect) -> bool {
    if !horizontal_taskbar_supported(bar, tray) {
        return false;
    }
    // 自动隐藏任务栏收起时只露出 ~2px 边线；只要滑出面积超过 8px 即立刻显示，
    // 作为 WS_CHILD 随任务栏本体同步滑动，避免停稳后突然弹出。
    let overlap = bar.bottom.min(monitor.bottom) - bar.top.max(monitor.top);
    overlap > 8
}

fn strip_available_width(
    bar: Rect,
    tray: Rect,
    scale: f32,
    position: crate::settings::TaskbarPosition,
) -> i32 {
    let margin = (scale * 2.0).round() as i32;
    let left_margin = (scale * 10.0).round() as i32;
    match position {
        crate::settings::TaskbarPosition::Right => (tray.left - bar.left - margin).max(0),
        crate::settings::TaskbarPosition::Left => {
            (tray.left - bar.left - left_margin - margin).max(0)
        }
    }
}

fn strip_origin_x(
    bar: Rect,
    tray: Rect,
    width: i32,
    scale: f32,
    position: crate::settings::TaskbarPosition,
) -> i32 {
    let margin = (scale * 2.0).round() as i32;
    let left_margin = (scale * 10.0).round() as i32;
    match position {
        crate::settings::TaskbarPosition::Right => tray.left - width - margin,
        crate::settings::TaskbarPosition::Left => bar.left + left_margin,
    }
}

/// 判断窗口类名是否属于 Windows 原生任务栏骨架/容器控件（不应视作第三方贴图障碍）。
fn is_builtin_taskbar_child_class(class_name: &str) -> bool {
    matches!(
        class_name.to_ascii_lowercase().as_str(),
        "shell_traywnd"
            | "shell_secondarytraywnd"
            | "workerw"
            | "traynotifywnd"
            | "trayclockwclass"
            | "trayshowdesktopbuttonwclass"
            | "rebarwindow32"
            | "mstaskswwclass"
            | "mstasklistwclass"
            | "toolbarwindow32"
            | "start"
            | "button"
            | "traybutton"
            | "trayinputindicatorwclass"
            | "inputindicatorbutton"
            | "clockbutton"
            | "syspager"
            | "windows.ui.composition.desktopwindowcontentbridge"
            | "windows.ui.input.inputsite.windowclass"
            | "desktopwindowxamlsource"
            | "taskbarframe"
            | "cicerouiwndframe"
            | "tooltips_class32"
    )
}

/// 判断顶层窗口类名是否属于 Windows 系统壳或输入法浮层（不视作第三方贴图障碍）。
fn is_builtin_toplevel_class(class_name: &str) -> bool {
    matches!(
        class_name.to_ascii_lowercase().as_str(),
        "shell_traywnd"
            | "shell_secondarytraywnd"
            | "notifyiconoverflowwindow"
            | "toplevelforoverflowxamlisland"
            | "toplevelwindowforoverflowxamlisland"
            | "xaml_windowedpopupclass"
            | "progman"
            | "workerw"
            | "edgeuiinputtopwndclass"
            | "tooltips_class32"
            | "ime"
            | "msctfime ui"
            | "windows.ui.core.corewindow"
            | "applicationframewindow"
    )
}

/// 判断候选矩形是否符合任务栏带内的第三方挂件/贴图几何特征。
///
/// 过滤掉过窄的装饰线、超过任务栏 45% 宽度的全宽容器，以及完全落在系统通知区内的控件。
fn is_obstacle_rect(rect: Rect, bar: Rect, tray: Rect) -> bool {
    let bar_w = bar.right - bar.left;
    let bar_h = bar.bottom - bar.top;
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    if bar_w <= 0 || bar_h <= 0 || w < 8 || h < 8 {
        return false;
    }
    if w > (bar_w * 45) / 100 {
        return false;
    }
    let overlap_y = rect.bottom.min(bar.bottom) - rect.top.max(bar.top);
    if overlap_y < (bar_h / 3).max(8) {
        return false;
    }
    rect.left < tray.left && rect.right > bar.left
}

/// 判断顶层悬浮窗口是否属于紧贴在任务栏带上的窄条挂件/贴图。
fn is_floating_taskbar_widget(rect: Rect, ex_style: u32, bar: Rect, tray: Rect) -> bool {
    if ex_style & (WS_EX_TOPMOST | WS_EX_TOOLWINDOW) == 0 {
        return false;
    }
    let bar_h = bar.bottom - bar.top;
    let h = rect.bottom - rect.top;
    if h > bar_h + 16 || rect.top < bar.top - 12 || rect.bottom > bar.bottom + 12 {
        return false;
    }
    is_obstacle_rect(rect, bar, tray)
}

fn window_class_name(hwnd: Handle) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn read_reg_dword(root: usize, subkey: &str, value_name: &str) -> Option<u32> {
    use crate::win32::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW};
    const KEY_QUERY_VALUE: u32 = 0x0001;
    let sub = crate::win32::to_wide(subkey);
    let name = crate::win32::to_wide(value_name);
    let mut hk: usize = 0;
    unsafe {
        if RegOpenKeyExW(root, sub.as_ptr(), 0, KEY_QUERY_VALUE, &mut hk) != 0 {
            return None;
        }
        let mut ty: u32 = 0;
        let mut val: u32 = 0;
        let mut blen: u32 = core::mem::size_of::<u32>() as u32;
        let rc = RegQueryValueExW(
            hk,
            name.as_ptr(),
            ptr::null_mut(),
            &mut ty,
            (&mut val as *mut u32).cast::<u8>(),
            &mut blen,
        );
        RegCloseKey(hk);
        if rc == 0 {
            Some(val)
        } else {
            None
        }
    }
}

/// 判断目标任务栏是否使用 Windows 11 XAML Island 宿主（Windows 10 不包含该子窗口类）。
fn has_win11_xaml_taskbar(taskbar: Handle) -> bool {
    let bridge = crate::win32::to_wide("Windows.UI.Composition.DesktopWindowContentBridge");
    let island = crate::win32::to_wide("DesktopWindowXamlSource");
    unsafe {
        !FindWindowExW(taskbar, ptr::null_mut(), bridge.as_ptr(), ptr::null()).is_null()
            || !FindWindowExW(taskbar, ptr::null_mut(), island.as_ptr(), ptr::null()).is_null()
    }
}

/// 判断主任务栏左侧是否被 Windows 11 小组件按钮占用；若是则返回需要避让的安全矩形。
///
/// Win11 小组件按钮绘制在全宽 XAML Island 内，常规 Win32 子窗口枚举无法测得其边界，
/// 因此结合 `TaskbarDa`（小组件开关，默认开启）、`TaskbarAl`（任务栏对齐，默认居中）与
/// 组策略 `AllowNewsAndInterests` 判定，并在左侧预留小组件安全宽度。
fn win11_widgets_obstacle(
    bar: Rect,
    scale: f32,
    is_primary: bool,
    has_xaml_bridge: bool,
    taskbar_da: Option<u32>,
    taskbar_al: Option<u32>,
    policy_allow_widgets: Option<u32>,
) -> Option<Rect> {
    if !is_primary || !has_xaml_bridge {
        return None;
    }
    if taskbar_da == Some(0) || policy_allow_widgets == Some(0) || taskbar_al == Some(0) {
        return None;
    }
    let reserve = (scale * 176.0).round().max(96.0) as i32;
    if bar.right - bar.left < reserve * 4 {
        return None;
    }
    Some(Rect::new(bar.left, bar.top, bar.left + reserve, bar.bottom))
}

fn detect_win11_widgets_obstacle(
    taskbar: Handle,
    bar: Rect,
    scale: f32,
    is_primary: bool,
) -> Option<Rect> {
    if !is_primary || !has_win11_xaml_taskbar(taskbar) {
        return None;
    }
    const HKCU: usize = 0xFFFF_FFFF_8000_0001;
    const HKLM: usize = 0xFFFF_FFFF_8000_0002;
    let adv = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
    let taskbar_da = read_reg_dword(HKCU, adv, "TaskbarDa");
    let taskbar_al = read_reg_dword(HKCU, adv, "TaskbarAl");
    let policy_allow = read_reg_dword(
        HKLM,
        r"SOFTWARE\Policies\Microsoft\Dsh",
        "AllowNewsAndInterests",
    );
    win11_widgets_obstacle(
        bar,
        scale,
        is_primary,
        true,
        taskbar_da,
        taskbar_al,
        policy_allow,
    )
}

fn direct_children_with(mut next: impl FnMut(Handle) -> Handle) -> Vec<Handle> {
    let mut children = Vec::new();
    let mut visited = BTreeSet::new();
    let mut after = ptr::null_mut();
    // Another process can reorder or destroy windows while we walk them.
    // Bound both repeated handles and a continuously changing child list.
    for _ in 0..256 {
        let child = next(after);
        if child.is_null() || !visited.insert(child as usize) { break; }
        children.push(child);
        after = child;
    }
    children
}

/// 枚举任务栏内嵌入的第三方子窗口与悬浮在任务栏带上的第三方挂件/贴图。
fn collect_taskbar_obstacles(taskbar: Handle, self_hwnd: Handle, bar: Rect, tray: Rect) -> Vec<Rect> {
    collect_taskbar_obstacles_with(taskbar, self_hwnd, bar, tray, |parent, child, top, context| unsafe {
        EnumChildWindows(parent, child, context);
        EnumWindows(top, context);
    })
}

fn collect_taskbar_obstacles_with(taskbar: Handle, self_hwnd: Handle, bar: Rect, tray: Rect,
    enumerate: impl FnOnce(Handle, EnumWndProc, EnumWndProc, isize)) -> Vec<Rect> {
    if taskbar.is_null() { return Vec::new(); }
    struct Collector {
        self_hwnd: Handle,
        self_pid: u32,
        bar: Rect,
        tray: Rect,
        obstacles: Vec<Rect>,
        visited: BTreeSet<usize>,
    }

    unsafe extern "system" fn enum_child_proc(hwnd: Handle, lparam: isize) -> i32 {
        let ctx = unsafe { &mut *(lparam as *mut Collector) };
        if !ctx.visited.insert(hwnd as usize)
            || hwnd == ctx.self_hwnd || unsafe { IsWindowVisible(hwnd) } == 0 {
            return 1;
        }
        let mut rect = Rect::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
            return 1;
        }
        if !is_obstacle_rect(rect, ctx.bar, ctx.tray) {
            return 1;
        }
        let class = window_class_name(hwnd);
        if class.is_empty() || is_builtin_taskbar_child_class(&class) {
            return 1;
        }
        ctx.obstacles.push(rect);
        1
    }

    unsafe extern "system" fn enum_top_proc(hwnd: Handle, lparam: isize) -> i32 {
        let ctx = unsafe { &mut *(lparam as *mut Collector) };
        if !ctx.visited.insert(hwnd as usize)
            || hwnd == ctx.self_hwnd
            || unsafe { IsWindowVisible(hwnd) } == 0
            || unsafe { IsIconic(hwnd) } != 0
        {
            return 1;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == ctx.self_pid {
            return 1;
        }
        let mut rect = Rect::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
            return 1;
        }
        let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        if !is_floating_taskbar_widget(rect, ex_style, ctx.bar, ctx.tray) {
            return 1;
        }
        let class = window_class_name(hwnd);
        if class.is_empty() || is_builtin_toplevel_class(&class) {
            return 1;
        }
        ctx.obstacles.push(rect);
        1
    }

    let mut collector = Collector {
        self_hwnd,
        self_pid: unsafe { GetCurrentProcessId() },
        bar,
        tray,
        obstacles: Vec::new(),
        visited: BTreeSet::new(),
    };
    let ptr = (&mut collector as *mut Collector) as isize;
    // System panels can make EnumChildWindows omit taskbar children (#42).
    // FindWindowExW still resolves them against the known parent. Query each
    // live rectangle; do not reserve a cached width or special-case Argus.
    for child in direct_children_with(|after| unsafe {
        FindWindowExW(taskbar, after, ptr::null(), ptr::null())
    }) {
        if unsafe { GetParent(child) } == taskbar {
            unsafe { enum_child_proc(child, ptr); }
        }
    }
    enumerate(taskbar, enum_child_proc, enum_top_proc, ptr);
    collector.obstacles
}

/// 在考虑第三方任务栏挂件/贴图的前提下，计算不重叠的任务栏电量条水平起点 `x`。
///
/// 无障碍物时退化为原有的 `strip_origin_x`；若与任意障碍物相交则按停靠方向迭代顺移，
/// 若避让后剩余宽度不足以容纳 `width` 返回 `None`（由调用方自动缩减显示设备数）。
fn place_strip(
    bar: Rect,
    tray: Rect,
    width: i32,
    scale: f32,
    position: crate::settings::TaskbarPosition,
    obstacles: &[Rect],
) -> Option<i32> {
    if width <= 0 {
        return None;
    }
    let margin = (scale * 2.0).round() as i32;
    let left_margin = (scale * 10.0).round() as i32;
    let gap = (scale * 4.0).round().max(2.0) as i32;
    let max_right = tray.left - margin;
    let max_iters = obstacles.len() + 1;

    match position {
        crate::settings::TaskbarPosition::Right => {
            let min_x = bar.left + margin;
            let mut x = strip_origin_x(bar, tray, width, scale, position);
            for _ in 0..max_iters {
                if x < min_x {
                    return None;
                }
                let right = x + width;
                let blocking_left = obstacles
                    .iter()
                    .filter(|obs| obs.right > x && obs.left < right)
                    .map(|obs| obs.left)
                    .min();
                let Some(obs_left) = blocking_left else {
                    return Some(x);
                };
                x = obs_left - gap - width;
            }
            None
        }
        crate::settings::TaskbarPosition::Left => {
            let mut x = strip_origin_x(bar, tray, width, scale, position);
            if x < bar.left + left_margin {
                x = bar.left + left_margin;
            }
            for _ in 0..max_iters {
                let right = x + width;
                if right > max_right {
                    return None;
                }
                let blocking_right = obstacles
                    .iter()
                    .filter(|obs| obs.left < right && obs.right > x)
                    .map(|obs| obs.right)
                    .max();
                let Some(obs_right) = blocking_right else {
                    return Some(x);
                };
                x = obs_right + gap;
            }
            None
        }
    }
}

fn horizontal_taskbar_supported(bar: Rect, tray: Rect) -> bool {
    bar.right > bar.left && bar.bottom > bar.top
        && bar.bottom - bar.top <= bar.right - bar.left
        && tray.right > tray.left && tray.bottom > tray.top
        && tray.left >= bar.left && tray.right <= bar.right + 16
        && tray.top < bar.bottom && tray.bottom > bar.top
}

impl Drop for TaskbarWidget {
    fn drop(&mut self) {
        self.enabled.set(false);
        self.update(false);
        NOTIFY_WINDOW.store(0, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synchronous_destroy_callback_defers_rebuild_and_reads_without_borrow_panics() {
        thread_local! {
            static WIDGET: Cell<*const TaskbarWidget> = const { Cell::new(ptr::null()) };
            static CALLBACKS: Cell<u32> = const { Cell::new(0) };
        }
        unsafe extern "system" fn callback(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize {
            if msg == WM_DESTROY {
                WIDGET.with(|slot| {
                    let widget = slot.get();
                    if widget.is_null() { return; }
                    let widget = unsafe { &*widget };
                    CALLBACKS.with(|count| count.set(count.get() + 1));
                    assert!(widget.screen_rect_for(hwnd).is_none());
                    assert!(!widget.host_available());
                    widget.recreate();
                    widget.tick();
                    widget.sync(false, None, false, crate::settings::TaskbarPosition::Right,
                        &crate::settings::TaskbarMonitor::Primary);
                });
            }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        let class_name = crate::win32::to_wide("XBatteryReentrantDestroyTest");
        let instance = unsafe { crate::win32::GetModuleHandleW(ptr::null()) };
        let class = WndClassExW {
            cb_size: core::mem::size_of::<WndClassExW>() as u32,
            style: 0, wnd_proc: Some(callback), cls_extra: 0, wnd_extra: 0,
            h_instance: instance, h_icon: ptr::null_mut(), h_cursor: ptr::null_mut(),
            hbr_background: ptr::null_mut(), menu_name: ptr::null(),
            class_name: class_name.as_ptr(), h_icon_sm: ptr::null_mut(),
        };
        assert_ne!(unsafe { RegisterClassExW(&class) }, 0);
        let hwnd = unsafe { CreateWindowExW(0, class_name.as_ptr(), ptr::null(), WS_POPUP,
            -32000, -32000, 1, 1, ptr::null_mut(), ptr::null_mut(), instance, ptr::null_mut()) };
        assert!(!hwnd.is_null());
        let widget = TaskbarWidget::new(ptr::null_mut(), 0);
        widget.instances.borrow_mut().push(StripInstance::new(hwnd, ptr::null_mut(), false));
        WIDGET.with(|slot| slot.set(&widget));
        widget.tick();
        WIDGET.with(|slot| slot.set(ptr::null()));
        CALLBACKS.with(|count| assert_eq!(count.get(), 1));
        assert_eq!(unsafe { IsWindow(hwnd) }, 0);
        assert!(widget.instances.borrow().is_empty());
        assert!(!widget.updates.running.get() && !widget.updates.pending.get()
            && !widget.updates.recreate.get());
    }

    #[test]
    fn reentrant_updates_are_bounded_and_recreate_survives_until_next_tick() {
        let updates = WindowUpdates::default();
        let mut calls = Vec::new();
        updates.run(false, |recreate| {
            calls.push(recreate);
            updates.run(true, |_| panic!("must not run inside an update"));
        });
        assert_eq!(calls, [false, true]);
        assert!(updates.pending.get() && updates.recreate.get());
        updates.run(false, |recreate| calls.push(recreate));
        assert_eq!(calls, [false, true, true]);
        assert!(!updates.pending.get() && !updates.recreate.get() && !updates.running.get());
        {
            let _read = ReadWindowGuard::new(&updates.running);
            updates.run(true, |_| panic!("must defer during read-side window calls"));
        }
        updates.run(false, |recreate| assert!(recreate));
        assert!(!updates.pending.get());
    }

    #[test]
    fn strip_click_uses_visibility_at_press_and_allows_immediate_reopen() {
        let mut gesture = ClickGesture::default();
        gesture.press(10, true);
        assert_eq!(gesture.release(10, true), Some(CLICK_CLOSE));
        // No time-based suppression after an outside click, Escape or another entry.
        gesture.press(10, false);
        assert_eq!(gesture.release(10, true), Some(CLICK_OPEN));
        assert_eq!(gesture.release(10, true), None);
    }

    #[test]
    fn strip_click_cancels_when_capture_is_lost_or_released_outside() {
        let mut gesture = ClickGesture::default();
        gesture.press(10, false);
        gesture.cancel(10);
        assert_eq!(gesture.release(10, true), None);
        gesture.press(10, true);
        assert_eq!(gesture.release(10, false), None);
        gesture.press(10, false);
        assert_eq!(gesture.release(20, true), None);
        gesture.double_click(10);
        assert!(gesture.take_suppressed_release(10));
        assert!(!gesture.take_suppressed_release(10));
    }

    #[test]
    fn strip_layout_positions_left_and_right_within_horizontal_taskbar() {
        let bar = Rect::new(0, 1032, 1920, 1080);
        let tray = Rect::new(1680, 1032, 1920, 1080);
        let right_avail = strip_available_width(bar, tray, 1.0, crate::settings::TaskbarPosition::Right);
        let right_x = strip_origin_x(bar, tray, 120, 1.0, crate::settings::TaskbarPosition::Right);
        assert_eq!(right_avail, 1678);
        assert_eq!(right_x, 1558);

        let left_avail = strip_available_width(bar, tray, 1.0, crate::settings::TaskbarPosition::Left);
        let left_x = strip_origin_x(bar, tray, 120, 1.0, crate::settings::TaskbarPosition::Left);
        assert_eq!(left_avail, 1668);
        assert_eq!(left_x, 10);
        assert!(left_x + 120 <= tray.left);
    }

    #[test]
    fn direct_child_walk_stops_when_windows_disappear_repeat_or_keep_changing() {
        assert!(direct_children_with(|_| ptr::null_mut()).is_empty());
        let handles = [1usize, 2, 1];
        let mut index = 0;
        let children = direct_children_with(|after| {
            assert_eq!(after as usize, [0, 1, 2][index]);
            let handle = handles[index];
            index += 1;
            handle as Handle
        });
        assert_eq!(children, [1usize as Handle, 2usize as Handle]);
        assert_eq!(index, 3);
        let mut calls = 0;
        assert_eq!(direct_children_with(|_| {
            calls += 1;
            calls as Handle
        }).len(), 256);
        assert_eq!(calls, 256);
    }

    #[test]
    fn native_widget_is_avoided_even_when_shell_enumeration_omits_it() {
        struct Host(Handle);
        impl Drop for Host {
            fn drop(&mut self) { unsafe { DestroyWindow(self.0); } }
        }
        let instance = unsafe { crate::win32::GetModuleHandleW(ptr::null()) };
        let visible = 0x1000_0000;
        let create = |class: &str, parent: Handle, x, width, shown| {
            let class = crate::win32::to_wide(class);
            let hwnd = unsafe {
                CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class.as_ptr(), ptr::null(),
                    if parent.is_null() { WS_POPUP } else { WS_CHILD }
                        | if shown { visible } else { 0 },
                    x, if parent.is_null() { -32000 } else { 0 }, width, 48,
                    parent, ptr::null_mut(), instance, ptr::null_mut())
            };
            assert!(!hwnd.is_null());
            hwnd
        };
        let host = Host(create("STATIC", ptr::null_mut(), -32000, 1000, true));
        let widget = create("STATIC", host.0, 700, 160, true);
        let own_strip = create("STATIC", host.0, 565, 131, true);
        create("STATIC", host.0, 650, 40, false); // hidden widget
        create("STATIC", host.0, 0, 1000, true); // full-width container
        create("BUTTON", host.0, 520, 100, true); // native taskbar control
        create("STATIC", host.0, 900, 100, true); // inside the tray
        create("STATIC", host.0, 480, 3, true); // decoration
        let bar = Rect::new(-32000, -32000, -31000, -31952);
        let tray = Rect::new(-31100, -32000, -31000, -31952);
        let omitted = || collect_taskbar_obstacles_with(host.0, own_strip, bar, tray, |_, _, _, _| {});
        let expected = Rect::new(-31300, -32000, -31140, -31952);
        assert_eq!(omitted(), [expected]);
        // Both discovery paths see the widget, but it occupies one obstacle.
        assert_eq!(collect_taskbar_obstacles(host.0, own_strip, bar, tray), [expected]);
        let x = place_strip(bar, tray, 131, 1.0,
            crate::settings::TaskbarPosition::Right, &omitted()).unwrap();
        assert_eq!(x + 131 + 4, expected.left);
        // A growing/moving widget must be measured again, not cached at its old width.
        assert_ne!(unsafe { SetWindowPos(widget, ptr::null_mut(), 640, 0, 200, 48,
            SWP_NOACTIVATE | SWP_NOZORDER) }, 0);
        assert_eq!(omitted(), [Rect::new(-31360, -32000, -31160, -31952)]);
        unsafe { ShowWindow(widget, 0); }
        assert!(omitted().is_empty());
        assert!(collect_taskbar_obstacles(ptr::null_mut(), own_strip, bar, tray).is_empty());
    }

    #[test]
    fn embedded_strip_keeps_surface_and_click_bounds_when_taskbar_or_popup_is_raised() {
        struct NativeWindow(Handle);
        impl Drop for NativeWindow {
            fn drop(&mut self) {
                unsafe { DestroyWindow(self.0); }
            }
        }
        let create_host = || {
            let class = crate::win32::to_wide("STATIC");
            let window = unsafe {
                CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    class.as_ptr(), ptr::null(), WS_POPUP, 0, 0, 1, 1,
                    ptr::null_mut(), ptr::null_mut(),
                    crate::win32::GetModuleHandleW(ptr::null()), ptr::null_mut())
            };
            assert!(!window.is_null());
            NativeWindow(window)
        };
        let taskbar = create_host();
        assert!(!taskbar.0.is_null());
        let strip = NativeWindow(create_strip_window(taskbar.0));
        let popup = create_host();
        assert!(!strip.0.is_null() && !popup.0.is_null());
        assert_eq!(unsafe { GetParent(strip.0) }, taskbar.0);
        let mut raster = render::Raster {
            width: 128,
            height: 48,
            pixels: vec![0x0100_0000; 128 * 48],
        };
        let mut expected = Rect::new(-32000, -32000, -31872, -31952);
        let host_raster = render::Raster {
            width: 400, height: 48, pixels: vec![0x0100_0000; 400 * 48],
        };
        assert!(paint_raster(taskbar.0, &host_raster, (-32000, -32000)));
        assert!(paint_raster(strip.0, &raster, (-32000, -32000)));
        assert!(paint_raster(popup.0, &raster, (-32000, -32000)));
        let unchanged = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER;
        for window in [taskbar.0, popup.0] {
            assert_ne!(unsafe {
                SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0,
                    unchanged | SWP_SHOWWINDOW)
            }, 0);
        }
        assert_ne!(unsafe {
            SetWindowPos(strip.0, ptr::null_mut(), 0, 0, 0, 0,
                unchanged | SWP_SHOWWINDOW)
        }, 0);
        for _ in 0..8 {
            for window in [popup.0, taskbar.0] {
                assert_ne!(unsafe {
                    SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, unchanged)
                }, 0);
                assert_eq!(unsafe { GetParent(strip.0) }, taskbar.0);
                assert_ne!(unsafe { IsWindowVisible(strip.0) }, 0);
                let mut actual = Rect::default();
                assert_ne!(unsafe { GetWindowRect(strip.0, &mut actual) }, 0);
                assert_eq!(actual, expected);
                assert_ne!(unsafe { GetClientRect(strip.0, &mut actual) }, 0);
                assert_eq!(actual, Rect::new(0, 0, raster.width, raster.height));
            }
        }
        raster.width = 160;
        raster.pixels = vec![0x0100_0000; 160 * 48];
        expected = Rect::new(-31800, -32000, -31640, -31952);
        assert!(paint_raster(strip.0, &raster, (-31800, -32000)));
        let mut actual = Rect::default();
        assert_ne!(unsafe { GetWindowRect(strip.0, &mut actual) }, 0);
        assert_eq!(actual, expected);
        assert_ne!(unsafe { GetClientRect(strip.0, &mut actual) }, 0);
        assert_eq!(actual, Rect::new(0, 0, 160, 48));
        assert_ne!(unsafe {
            SetWindowPos(taskbar.0, HWND_TOPMOST, -31900, -31900, 0, 0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOOWNERZORDER)
        }, 0);
        assert_ne!(unsafe { GetWindowRect(strip.0, &mut actual) }, 0);
        assert_eq!(actual, Rect::new(-31700, -31900, -31540, -31852));
        unsafe { ShowWindow(taskbar.0, 0); }
        assert_eq!(unsafe { IsWindowVisible(strip.0) }, 0);
        assert_ne!(unsafe {
            SetWindowPos(taskbar.0, HWND_TOPMOST, 0, 0, 0, 0,
                unchanged | SWP_SHOWWINDOW)
        }, 0);
        assert_ne!(unsafe { IsWindowVisible(strip.0) }, 0);
        unsafe { ShowWindow(strip.0, 0); }
        assert_ne!(unsafe {
            SetWindowPos(strip.0, ptr::null_mut(), 0, 0, 0, 0,
                unchanged | SWP_NOZORDER | SWP_SHOWWINDOW)
        }, 0);
        assert_eq!(unsafe { GetParent(strip.0) }, taskbar.0);
        assert_ne!(unsafe { GetClientRect(strip.0, &mut actual) }, 0);
        assert_eq!(actual, Rect::new(0, 0, 160, 48));
    }

    #[test]
    fn empty_placeholder_is_an_available_background_entry() {
        struct OwnedWindow(Handle);
        impl Drop for OwnedWindow {
            fn drop(&mut self) {
                unsafe { DestroyWindow(self.0); }
            }
        }
        let instance = unsafe { crate::win32::GetModuleHandleW(ptr::null()) };
        let host_class = crate::win32::to_wide("STATIC");
        let host = OwnedWindow(unsafe {
            CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                host_class.as_ptr(), ptr::null(), WS_POPUP, -32000, -32000, 800, 48,
                ptr::null_mut(), ptr::null_mut(), instance, ptr::null_mut())
        });
        assert!(!host.0.is_null());
        let tray_class_name = crate::win32::to_wide("TrayNotifyWnd");
        let tray_class = WndClassExW {
            cb_size: core::mem::size_of::<WndClassExW>() as u32,
            style: 0,
            wnd_proc: Some(DefWindowProcW),
            cls_extra: 0,
            wnd_extra: 0,
            h_instance: instance,
            h_icon: ptr::null_mut(),
            h_cursor: ptr::null_mut(),
            hbr_background: ptr::null_mut(),
            menu_name: ptr::null(),
            class_name: tray_class_name.as_ptr(),
            h_icon_sm: ptr::null_mut(),
        };
        assert_ne!(unsafe { RegisterClassExW(&tray_class) }, 0);
        let tray = OwnedWindow(unsafe {
            CreateWindowExW(0, tray_class_name.as_ptr(), ptr::null(), WS_CHILD,
                600, 0, 200, 48, host.0, ptr::null_mut(), instance, ptr::null_mut())
        });
        assert!(!tray.0.is_null());
        let widget = TaskbarWidget::new(ptr::null_mut(), 0);
        widget.enabled.set(true);
        widget
            .instances
            .borrow_mut()
            .push(StripInstance::new(ptr::null_mut(), host.0, true));
        *widget.content.borrow_mut() = Some(StripContent {
            items: vec![StripItem {
                level: Some(crate::device::BatteryPercent { value: 50, approximate: false }),
                charging: false,
                kind: crate::tray_prefs::TrayKind::Mouse,
                low_threshold: crate::settings::DEFAULT_LOW_BATTERY_THRESHOLD,
            }],
            empty_label: None,
        });
        assert!(widget.host_available(), "fake host must pass the original availability checks");
        let empty = StripContent {
            items: Vec::new(),
            empty_label: Some("No devices".into()),
        };
        assert!(render::Layout::new(&empty, true, 1.0).is_some());
        *widget.content.borrow_mut() = Some(empty);
        assert!(widget.host_available(), "a renderable empty placeholder must remain a background entry point");
    }

    #[test]
    fn only_fullscreen_on_the_taskbar_monitor_hides_the_strip() {
        let primary = Rect::new(0, 0, 1920, 1080);
        let secondary = Rect::new(-1920, 0, 0, 1080);
        assert!(covers_monitor(primary, primary));
        assert!(!covers_monitor(secondary, primary));
        assert!(!covers_monitor(Rect::new(0, 0, 1920, 1032), primary));
        assert!(covers_monitor(Rect::new(-1920, 0, 1920, 1080), primary));
        assert!(!covers_monitor(primary, Rect::default()));
    }

    #[test]
    fn autohidden_taskbar_does_not_leave_floating_text_on_the_desktop() {
        let monitor = Rect::new(-1920, 0, 0, 1080);
        let bar = Rect::new(-1920, 1032, 0, 1080);
        let tray = Rect::new(-220, 1032, 0, 1080);
        assert!(horizontal_taskbar_exposed(bar, tray, monitor));
        let hidden_bar = Rect::new(-1920, 1078, 0, 1126);
        let hidden_tray = Rect::new(-220, 1078, 0, 1126);
        assert!(horizontal_taskbar_supported(hidden_bar, hidden_tray));
        assert!(!horizontal_taskbar_exposed(hidden_bar, hidden_tray, monitor));
        assert!(!horizontal_taskbar_exposed(Rect::new(-1920, 1078, 0, 1126), tray, monitor));
        assert!(!horizontal_taskbar_exposed(Rect::new(-1920, -46, 0, 2), tray, monitor));
        assert!(horizontal_taskbar_exposed(Rect::new(-1920, 0, 0, 48),
            Rect::new(-220, 0, 0, 48), monitor));
        // 自动隐藏任务栏开始从底部或顶部滑出时（露出超过 8px），立即放行以随动画平滑滑入。
        assert!(horizontal_taskbar_exposed(
            Rect::new(-1920, 1068, 0, 1116),
            Rect::new(-220, 1068, 0, 1116),
            monitor
        ));
        assert!(horizontal_taskbar_exposed(
            Rect::new(-1920, -36, 0, 12),
            Rect::new(-220, -36, 0, 12),
            monitor
        ));
        assert!(!horizontal_taskbar_exposed(bar, Rect::default(), monitor));
    }

    #[test]
    fn strip_placement_avoids_third_party_taskbar_widgets_and_overlays() {
        use crate::settings::TaskbarPosition;
        let bar = Rect::new(0, 1032, 1920, 1080);
        let tray = Rect::new(1680, 1032, 1920, 1080);

        // 无障碍物时与原逻辑保持一致。
        assert_eq!(
            place_strip(bar, tray, 120, 1.0, TaskbarPosition::Right, &[]),
            Some(1680 - 120 - 2)
        );
        assert_eq!(
            place_strip(bar, tray, 120, 1.0, TaskbarPosition::Left, &[]),
            Some(10)
        );

        // 通知区紧左侧存在第三方网速条（如 TrafficMonitor）与贴图时，连续向左避让且留出间距。
        let traffic_monitor = Rect::new(1520, 1034, 1676, 1078);
        let sticker = Rect::new(1410, 1034, 1510, 1078);
        assert_eq!(
            place_strip(bar, tray, 120, 1.0, TaskbarPosition::Right, &[traffic_monitor]),
            Some(1520 - 4 - 120)
        );
        assert_eq!(
            place_strip(
                bar,
                tray,
                120,
                1.0,
                TaskbarPosition::Right,
                &[traffic_monitor, sticker]
            ),
            Some(1410 - 4 - 120)
        );

        // 靠左停靠时，左侧存在贴图/小组件会自动向右顺移。
        let left_widget = Rect::new(0, 1034, 150, 1078);
        assert_eq!(
            place_strip(bar, tray, 120, 1.0, TaskbarPosition::Left, &[left_widget]),
            Some(150 + 4)
        );

        // 障碍物过滤：全宽容器（Win11 XAML 宿主）与普通应用高窗口不被误判为贴图障碍。
        let xaml_full_width = Rect::new(0, 1032, 1920, 1080);
        assert!(!is_obstacle_rect(xaml_full_width, bar, tray));
        let normal_app = Rect::new(1400, 200, 1650, 1078);
        assert!(!is_floating_taskbar_widget(normal_app, WS_EX_TOPMOST, bar, tray));
        assert!(is_floating_taskbar_widget(traffic_monitor, WS_EX_TOPMOST, bar, tray));
        assert!(!is_floating_taskbar_widget(traffic_monitor, 0, bar, tray));
        assert!(is_builtin_taskbar_child_class("Windows.UI.Composition.DesktopWindowContentBridge"));
        assert!(!is_builtin_taskbar_child_class("TrafficMonitorTaskbarWnd"));

        // 避让后空间不足时返回 None，以便调用方自动缩减显示设备数。
        let near_left = Rect::new(0, 1034, 100, 1078);
        let wide_block = Rect::new(120, 1034, 1676, 1078);
        assert_eq!(
            place_strip(bar, tray, 120, 1.0, TaskbarPosition::Right, &[near_left, wide_block]),
            None
        );
    }

    #[test]
    fn multi_monitor_selection_targets_main_all_or_specific_display_with_fallback() {
        use crate::settings::TaskbarMonitor;
        let primary = Some(100usize);
        let sec_left = (200usize, r"\\?\DISPLAY#AUO7EAD#4&111#0001".to_string());
        let sec_right = (300usize, r"\\?\DISPLAY#DELA1B2#4&222#0002".to_string());
        let secondaries = [sec_left.clone(), sec_right.clone()];

        assert_eq!(
            select_target_bars(&TaskbarMonitor::Primary, primary, &secondaries),
            (vec![100], false)
        );
        assert_eq!(
            select_target_bars(&TaskbarMonitor::All, primary, &secondaries),
            (vec![100, 200, 300], false)
        );
        // 精确硬件设备接口匹配仅选中对应副屏任务栏。
        assert_eq!(
            select_target_bars(
                &TaskbarMonitor::Display(sec_left.1.clone()),
                primary,
                &secondaries,
            ),
            (vec![200], false)
        );
        // 显卡独显直连切换导致实例段变化时，唯一显示器型号兜底匹配。
        assert_eq!(
            select_target_bars(
                &TaskbarMonitor::Display(r"\\?\DISPLAY#DELA1B2#5&999#0002".into()),
                primary,
                &secondaries,
            ),
            (vec![300], false)
        );
        // 存在两台同型号显示器时不误猜，安全回退到主屏。
        let dup_secondaries = [
            (200usize, r"\\?\DISPLAY#SAM0001#4&111#0001".to_string()),
            (300usize, r"\\?\DISPLAY#SAM0001#4&222#0002".to_string()),
        ];
        assert_eq!(
            select_target_bars(
                &TaskbarMonitor::Display(r"\\?\DISPLAY#SAM0001#5&999#0003".into()),
                primary,
                &dup_secondaries,
            ),
            (vec![100], true)
        );
        // 所选副屏断开时回退显示于主屏，避免丢失任务栏入口。
        assert_eq!(
            select_target_bars(
                &TaskbarMonitor::Display(r"\\?\DISPLAY#MISSING#4&111#0001".into()),
                primary,
                &secondaries,
            ),
            (vec![100], true)
        );
    }

    #[test]
    fn win11_widgets_obstacle_shifts_left_docked_strip_and_respects_settings() {
        use crate::settings::TaskbarPosition;
        let bar = Rect::new(0, 1032, 1920, 1080);
        let tray = Rect::new(1680, 1032, 1920, 1080);

        // Win11 主屏默认开启小组件且居中对齐时，靠左停靠自动向右避让小组件区域。
        let widgets = win11_widgets_obstacle(bar, 1.0, true, true, Some(1), Some(1), None).unwrap();
        assert_eq!(widgets, Rect::new(0, 1032, 176, 1080));
        assert_eq!(
            place_strip(bar, tray, 120, 1.0, TaskbarPosition::Left, &[widgets]),
            Some(176 + 4)
        );
        // 靠右停靠不受左侧小组件影响。
        assert_eq!(
            place_strip(bar, tray, 120, 1.0, TaskbarPosition::Right, &[widgets]),
            Some(1680 - 120 - 2)
        );

        // 125% DPI 缩放下按比例预留宽度。
        let widgets_125 = win11_widgets_obstacle(bar, 1.25, true, true, None, None, None).unwrap();
        assert_eq!(widgets_125, Rect::new(0, 1032, 220, 1080));
        assert_eq!(
            place_strip(bar, tray, 150, 1.25, TaskbarPosition::Left, &[widgets_125]),
            Some(220 + 5)
        );

        // 关闭小组件、组策略禁用、任务栏左对齐、副屏或 Win10 非 XAML 任务栏均不额外占用左侧空间。
        assert!(win11_widgets_obstacle(bar, 1.0, true, true, Some(0), Some(1), None).is_none());
        assert!(win11_widgets_obstacle(bar, 1.0, true, true, Some(1), Some(1), Some(0)).is_none());
        assert!(win11_widgets_obstacle(bar, 1.0, true, true, Some(1), Some(0), None).is_none());
        assert!(win11_widgets_obstacle(bar, 1.0, false, true, Some(1), Some(1), None).is_none());
        assert!(win11_widgets_obstacle(bar, 1.0, true, false, Some(1), Some(1), None).is_none());
    }
}
