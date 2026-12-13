
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use native_windows_gui as nwg;

use crate::commands::{run_cmd, run_file_cmd};
use crate::hid;
use crate::proto;
use crate::settings::{self, Settings};
use crate::snapshot::{self, FetchOutcome};
use crate::ui::canvas::{self, Canvas};
use crate::ui::widget::{Act, Drop, Edit, Page, Pref, Slide};
use crate::win32;

mod rapoo_devices;
mod device_workers;
mod rog_refresh;
mod actions;
mod mock_support;
mod store_updates;
mod tray;
#[cfg(test)]
mod tests;

use actions::{handle_act, UiEnv};
use mock_support::{apply_mock_cmd, is_mock_rog_mouse, mock_basic_snapshot, mock_rog_state};
use store_updates::{StorePreparationAction, StoreUpdates};
use tray::{tray_log, TrayClicks, TrayCtl, TASKBAR_CALLBACK_MSG, TRAY_CALLBACK_MSG};

/// 托盘图标。**编进 exe**，不是运行时读文件。
///
/// 三个理由：绿色版是单文件发布（旁边不会有 `assets\`）、MSIX 里 exe 所在的
/// install 目录只读、`Icon::from_file` 在 strict=false 时读不到会 panic。
///
/// 注意：托盘图标现在由 `TrayCtl` 自己画（要固定 GUID），不再走这个字节流。
/// 留着它是为了**编译期校验** `assets/tray.ico` 一定存在且被打进 exe ——
/// `assets/app.rc` 靠它生成 exe 的图标资源，删了会让构建悄悄少一份资源。
#[used]
static TRAY_ICON: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/tray.ico"));

/// 窗口标题。用产品名，不写具体型号 —— 这是个通用 ROG 鼠标工具。
/// `main.rs` 的单实例检查靠这个标题找已有窗口，两处必须一致。
pub const WINDOW_TITLE: &str = "X-Battery";

/// 应用版本号。
///
/// 来源是 `build.rs` 烧进来的 `ROG_APP_VERSION`：平时等于 `Cargo.toml` 的
/// `version`，CI 发版时被 `ROG_BUILD_VERSION` 覆盖成 tag 的版本号。
/// 以前这里是手写常量，结果 GitHub 发到 v1.1.2 了、软件里还写着 1.1.0。
pub const APP_VERSION: &str = env!("ROG_APP_VERSION");
/// 窗口逻辑尺寸（用户定的 1100×740）。
///
/// 逻辑像素 —— 真正传给 `CreateWindowExW` 时要乘 `scale`
/// （nwg 没开 `high-dpi` feature，它的 `size` 是物理像素）。
const WIN_W: f32 = 1100.0;
const WIN_H: f32 = 740.0;

// ==================== 后台线程 ↔ GUI 线程的交接 ====================

/// 一次读取里「会变的那几项」。每轮轻量读取都会更新。
#[derive(Clone, Copy, Debug)]
struct Quick {
    level: u8,
    charging: bool,
    voltage_mv: u16,
    poll_code: Option<u8>,
    active_stage: Option<u8>,
}

impl Quick {
    fn from_snapshot(snapshot: &snapshot::Snapshot) -> Option<Self> {
        snapshot.battery()?;
        let state = &snapshot.state;
        Some(Self {
            level: state.power,
            charging: state.charging != 0,
            voltage_mv: state.voltage_mv,
            poll_code: snapshot.parsed_frame("12:04:00").then_some(state.poll_code),
            active_stage: snapshot.parsed_frame("12:00:00").then_some(state.active_stage),
        })
    }

    fn apply_to(self, state: &mut proto::State) {
        state.power = self.level;
        state.charging = u8::from(self.charging);
        state.voltage_mv = self.voltage_mv;
        if let Some(code) = self.poll_code { state.poll_code = code; }
        if let Some(stage) = self.active_stage { state.active_stage = stage; }
    }
}

#[derive(Default)]
enum Status {
    #[default]
    Idle,
    /// 正常读到数据。
    Ok,
    /// 设备在休眠 —— 这是**正常状态**，不是错误。UI 上要显示「移动一下鼠标」。
    Asleep,
    /// 后台正在执行一条写命令。
    Busy,
    /// 真的出错了，要用户去排查。
    Error(String),
}

/// 一条要写设备的命令。
///
/// **所有校验和写入逻辑都在 [`crate::ops`] 里**，这里只负责把界面上的意图
/// 编码成一个可以跨线程传递的值。
#[derive(Clone)]
pub(crate) enum Cmd {
    BasicDpi { target: crate::backends::Target, dpi: u16 },
    BasicDpiStage { target: crate::backends::Target, stage: crate::device::DpiStage, context: crate::device::StageContext },
    BasicDpiStageAdd { target: crate::backends::Target, context: crate::device::StageContext, x: u16, y: u16 },
    BasicDpiStageRemove { target: crate::backends::Target, stage: crate::device::DpiStage, context: crate::device::StageContext },
    BasicDpiEdit { target: crate::backends::Target, stage: crate::device::DpiStage, context: crate::device::StageContext, expected_y: u16, x: u16, y: u16 },
    BasicDpiPreset { target: crate::backends::Target, stage: crate::device::DpiStage, context: crate::device::StageContext, expected_y: u16, value: u16 },
    BasicPollingRate { target: crate::backends::Target, hz: u16 },
    BasicSensorMode { target: crate::backends::Target, mode: crate::device::SensorSamplingMode },
    Poll(i32),
    Dpi {
        stage: usize,
        dpi: i32,
        rgb: Option<[u8; 3]>,
    },
    Stage(u8),
    Debounce(u8),
    Snap(u8),
    Tuning(i16),
    Lod(u8),
    /// 灯光。三个 `Option` 字段为 `None` 表示「沿用设备当前值」。
    ///
    /// 不能传 `Some(0)`：`ops::set_light` 的 `probe`/`expect` 会把这三个字段
    /// 纳入读回断言，写死成 0 既会把设备原有值清零，又会让断言永不相等
    /// （报「写进去了但读回不一致」）。
    Light {
        mode: u8,
        bright: Option<u8>,
        rgb: Option<[u8; 3]>,
        dir: Option<u8>,
        random: Option<u8>,
        speed: Option<u8>,
    },
    Button {
        slot: usize,
        dst: u16,
        confirmed: bool,
    },
    /// 能量块三项。写它们会顺带 commit（`ops::set_*` 内部处理）。
    Sleep(u8),
    LowBatt(u8),
    FullEffect(u8),
    /// 开机自启。**不碰 HID**，在 `run_cmd` 里最先分叉。
    AutoStart(bool),
    /// 备份到文件（需要一次 17 帧的全量读取，所以放后台线程）。
    Backup(PathBuf),
    /// 从文件还原。
    Restore(PathBuf),
}

impl Cmd {
    fn basic_target(&self) -> Option<&crate::backends::Target> {
        match self {
            Self::BasicDpi { target, .. } | Self::BasicDpiStage { target, .. }
                | Self::BasicDpiStageAdd { target, .. } | Self::BasicDpiStageRemove { target, .. }
                | Self::BasicDpiEdit { target, .. } | Self::BasicDpiPreset { target, .. }
                | Self::BasicPollingRate { target, .. }
                | Self::BasicSensorMode { target, .. } => Some(target),
            _ => None,
        }
    }
    /// 结果行 / 提示里用的中文短名。
    pub(crate) fn label(&self) -> String {
        match self {
            Cmd::BasicDpi { dpi, .. } => format!("DPI {dpi}"),
            Cmd::BasicDpiPreset { value, .. } => format!("DPI {value}"),
            Cmd::BasicPollingRate { hz, .. } => crate::trf!("回报率 {hz} Hz", hz = hz),
            Cmd::BasicSensorMode { mode, .. } => crate::trf!("传感器模式 {}", mode.label()),
            Cmd::BasicDpiEdit { stage, x, y, .. } => format!("DPI {} · X {x} / Y {y}", stage.index + 1),
            Cmd::BasicDpiStage { stage, .. } => crate::trf!("DPI 档 {stage} → {dpi}",
                stage = usize::from(stage.index) + 1, dpi = stage.value),
            Cmd::BasicDpiStageAdd { x, y, .. } => format!("DPI + · X {x} / Y {y}"),
            Cmd::BasicDpiStageRemove { stage, .. } => format!("− DPI {} · {}", stage.index + 1, stage.value),
            Cmd::Poll(hz) => crate::trf!("回报率 {hz} Hz", hz = hz),
            Cmd::Dpi { stage, dpi, .. } => {
                crate::trf!("DPI 档 {stage} → {dpi}", dpi = dpi, stage = stage)
            }
            Cmd::Stage(s) => crate::trf!("当前档位 {s}", s = s),
            Cmd::Debounce(c) => crate::trf!("去抖 {c}", c = c),
            Cmd::Snap(v) => crate::trf!("角度吸附 {v}", v = v),
            Cmd::Tuning(v) => crate::trf!("角度微调 {v}", v = v),
            Cmd::Lod(v) => crate::trf!("抬起距离 {}", proto::lod_name(*v)),
            Cmd::Light { mode, .. } => crate::trf!("灯光 {}", crate::i18n::translate(&proto::light_mode_name(*mode))),
            Cmd::Button { slot, dst, .. } => {
                crate::trf!("按键槽 {slot} → 0x{dst:04X}", dst = dst, slot = slot)
            }
            Cmd::Sleep(c) => crate::trf!("自动休眠 {}", crate::i18n::translate(&proto::sleep_mode_name(*c))),
            Cmd::LowBatt(p) => crate::trf!("低电量阈值 {p}%", p = p),
            Cmd::FullEffect(v) => crate::trf!(
                "充满效果 {}",
                if *v != 0 {
                    crate::tr!("开")
                } else {
                    crate::tr!("关")
                }
            ),
            Cmd::AutoStart(on) => {
                if *on {
                    crate::tr!("开机自启开启").to_string()
                } else {
                    crate::tr!("开机自启关闭").to_string()
                }
            }
            Cmd::Backup(_) => crate::tr!("导出配置").to_string(),
            Cmd::Restore(_) => crate::tr!("还原配置").to_string(),
        }
    }
}

/// 后台线程执行一条命令后的结果。
///
/// `hint` 在那一刻就查好，避免把 [`crate::ops::ErrorKind`] 搬过线程边界
/// （它没有跨线程的必要，而 hint 是一张静态表）。
pub(crate) struct CmdResult {
    pub(crate) label: String,
    pub(crate) ok: Option<String>,
    pub(crate) err: Option<String>,
    /// 失败时该提醒用户做什么（「请确认鼠标接收器已插好」这类）。
    /// 由后台线程在出事那一刻查好，避免把 [`crate::ops::ErrorKind`] 搬过线程边界。
    pub(crate) hint: &'static str,
}

impl CmdResult {
    /// 变成界面底部那条浮层提示（精简文案）。
    fn toast(&self) -> String {
        match (&self.ok, &self.err) {
            (Some(m), _) => {
                if m == "已生效" || m == "Applied" {
                    crate::trf!("✔ {}已生效", self.label)
                } else {
                    crate::trf!("✔ {}：{m}", self.label, m = m)
                }
            }
            (None, Some(m)) => {
                let base = if m.contains("错误码 5") || m.contains("Win32 错误码 5") {
                    crate::trf!("✘ {}失败：权限不足 (错误 5)", self.label)
                } else if m.starts_with("无法写入") || m.starts_with("打开") {
                    crate::trf!("✘ {}：{m}", self.label, m = m)
                } else {
                    crate::trf!("✘ {}失败：{m}", self.label, m = m)
                };
                // `hint` 以前只写不读 —— 后台线程辛苦查出的「请确认接收器已插好」
                // 从来没到过用户眼前。失败时补在后面，成功时无关。
                if self.hint.is_empty() {
                    base
                } else {
                    crate::trf!("{base}；{}", self.hint, base = base)
                }
            }
            (None, None) => format!("✔ {}", self.label),
        }
    }
}

/// 低电量提醒的判据（纯函数，便于测）。
///
/// `armed` 是「还没提醒过」的闸门：跌到阈值以下提醒一次后关闸，回充到
/// `threshold + 5` 以上、或者开始充电，才重新上膛。
fn low_battery_alert_with_threshold(
    level: u8,
    charging: bool,
    threshold: u8,
    armed: &mut bool,
) -> bool {
    let rearm = threshold.saturating_add(5).min(95);
    if charging || level > rearm {
        *armed = true;
        return false;
    }
    if level > threshold || !*armed {
        return false;
    }
    *armed = false;
    true
}

/// 充满电提醒三态闸门：防止启动时插着满电设备误报，也防止 99%↔100% 涓流抖动重复提醒。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FullAlertState {
    #[default]
    Idle,
    Armed,
    Fired,
}

fn full_battery_alert(level: u8, charging: bool, state: &mut FullAlertState) -> bool {
    match *state {
        FullAlertState::Idle => {
            if charging && level < 100 {
                *state = FullAlertState::Armed;
            }
            false
        }
        FullAlertState::Armed => {
            if level >= 100 {
                // 部分设备（如 8BitDo / MCHOSE A5）充满瞬间直接报 100% + charging=false，
                // 只要前序已确认处于充电中（Armed），到达 100% 即视为充满完成。
                *state = FullAlertState::Fired;
                true
            } else if !charging {
                *state = FullAlertState::Idle;
                false
            } else {
                false
            }
        }
        FullAlertState::Fired => {
            // 96–100% 区间保留 Fired，防止插线涓流补电（100%→99% 停充→99% 补电→100%）重复提醒；
            // 仅在电量降至 ≤95%（或外层检测到明确断连）时才重置闸门。
            if level <= 95 {
                *state = if charging {
                    FullAlertState::Armed
                } else {
                    FullAlertState::Idle
                };
            }
            false
        }
    }
}

fn persist_device_reorder(shared: &mut Shared, displayed: &[String], from: usize, to: usize) {
    // 排列是用户偏好，与品牌读数分开保存。
    // Validate and save while holding the same lock as backend publication.
    let Some(order) = reordered_device_keys(displayed, &shared.readings, from, to) else { return; };
    let mut cfg = shared.cfg.clone();
    cfg.set_device_order(order);
    match settings::save(&cfg) {
        Ok(()) => {
            shared.cfg = cfg;
            shared.sort_readings();
        }
        Err(error) => crate::diagnostics::event(
            "device_order_save_failed",
            &format!("error={error}"),
        ),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowCloseAction {
    Ask,
    Hide,
    Minimize,
    Quit,
}

fn window_close_action(mode: &str, tray_enabled: bool, taskbar_visible: bool) -> WindowCloseAction {
    match mode {
        "ask" => WindowCloseAction::Ask,
        "minimize" if tray_enabled || taskbar_visible => WindowCloseAction::Hide,
        "minimize" => WindowCloseAction::Minimize,
        _ => WindowCloseAction::Quit,
    }
}

fn reordered_device_keys(
    displayed: &[String], readings: &[crate::device::DeviceReading], from: usize, to: usize,
) -> Option<Vec<String>> {
    if from == to || from >= displayed.len() || to >= displayed.len()
        || displayed.iter().ne(readings.iter().map(|reading| &reading.key)) {
        return None;
    }
    let mut order = displayed.to_vec();
    let key = order.remove(from);
    order.insert(to, key);
    Some(order)
}

fn low_battery_reading_with_threshold(
    reading: &crate::device::DeviceReading,
    threshold: u8,
    armed: &mut bool,
) -> Option<u8> {
    if reading.quality != crate::device::ReadingQuality::Live
        || reading.battery.as_ref().is_some_and(|b| b.approximate)
    {
        return None;
    }
    let percent = reading.percent()?;
    low_battery_alert_with_threshold(percent, reading.is_charging(), threshold, armed)
        .then_some(percent)
}

#[cfg(test)]
fn low_battery_reading(reading: &crate::device::DeviceReading, armed: &mut bool) -> Option<u8> {
    low_battery_reading_with_threshold(
        reading,
        crate::settings::DEFAULT_LOW_BATTERY_THRESHOLD,
        armed,
    )
}

fn full_battery_reading(
    reading: &crate::device::DeviceReading,
    state: &mut FullAlertState,
) -> bool {
    // 明确断连时立即重置闸门，避免旧的 Armed/Fired 状态跨拔插残留；
    // 在线但暂时缺有效读数（Cached/Stale）时保留当前状态。
    if !reading.connected && !reading.is_unconfirmed() {
        *state = FullAlertState::Idle;
        return false;
    }
    if reading.quality != crate::device::ReadingQuality::Live
        || reading.battery.as_ref().is_some_and(|b| b.approximate)
    {
        return false;
    }
    let Some(percent) = reading.percent() else {
        return false;
    };
    full_battery_alert(percent, reading.is_charging(), state)
}

#[derive(Clone)]
struct DeviceSnapshot {
    reading: crate::device::DeviceReading,
    state: Option<proto::State>,
    ident: proto::Identity,
    link: Option<hid::Link>,
    full_at: std::time::Instant,
    detail_loaded: bool,
    basic: Option<crate::backends::Snapshot>,
    basic_status: Option<crate::backends::status::Status>,
    battery_at: Option<std::time::Instant>,
}

fn feedback_candidates(shared: &Shared) -> Vec<crate::feedback::Candidate> {
    shared.readings.iter().map(|reading| {
        let record = shared.devices.get(&reading.key);
        let basic = record.and_then(|record| record.basic.as_ref());
        let link = record.and_then(|record| record.link.as_ref());
        let pending = device_workers::pending_target(shared, &reading.key);
        let pending_rog = rog_refresh::pending_interface(shared, &reading.key);
        let interface = basic.and_then(|basic| basic.target.hid().ok()).or_else(|| link.map(|link| &link.iface))
            .or_else(|| pending.and_then(|target| target.hid().ok())).or(pending_rog);
        let backend = basic.map(|basic| basic.target.backend).or_else(|| pending.map(|target| target.backend))
            .or_else(|| (link.is_some() || pending_rog.is_some()).then_some(crate::backends::BackendId::Rog));
        let family = match shared.cfg.device_kind(reading) {
            crate::tray_prefs::TrayKind::Mouse => crate::device::DeviceFamily::Mouse,
            crate::tray_prefs::TrayKind::Keyboard => crate::device::DeviceFamily::Keyboard,
            crate::tray_prefs::TrayKind::Headset => crate::device::DeviceFamily::Headset,
            crate::tray_prefs::TrayKind::Gamepad => crate::device::DeviceFamily::Gamepad,
            _ => crate::device::DeviceFamily::Unknown,
        };
        let connection = link.map(|link| match link.mode.as_str() {
            "Wireless24G" => "2.4GHz", "Wired" => "USB", "Bluetooth" => "Bluetooth", _ => "unknown",
        }).unwrap_or("unknown");
        let lifetime = basic.map(|basic| basic.target.sample_lifetime()).or_else(||
            backend.filter(|backend| *backend != crate::backends::BackendId::Rog).map(|backend| backend.sample_lifetime()))
            .unwrap_or_else(|| rog_sample_lifetime(&shared.cfg));
        let address = basic.map(|basic| basic.target.address);
        let (dpi, polling_rate) = if let Some(basic) = basic {
            (basic.dpi.clone(), basic.polling_rate.clone())
        } else if let Some(state) = record.and_then(|record| record.state.as_ref())
            .filter(|_| family == crate::device::DeviceFamily::Mouse) {
            let stages: Vec<_> = (0..proto::DPI_STAGES).filter_map(|index|
                u16::try_from(state.dpi(index)).ok().map(|value| crate::device::DpiStage { index: index as u8, value })).collect();
            let active = state.active_stage.checked_sub(1).filter(|index| usize::from(*index) < proto::DPI_STAGES);
            let dpi = crate::device::Dpi {
                current: active.and_then(|index| stages.iter().find(|stage| stage.index == index).map(|stage| stage.value)),
                active_stage: active, stages, profile: Some(u16::from(state.profile)),
                writable: link.is_some_and(|link| !link.read_only), ..Default::default()
            };
            let polling_rate = crate::device::PollingRate {
                current: [125, 250, 500, 1000, 2000, 4000, 8000].get(usize::from(state.poll_code)).copied(),
                ..Default::default()
            };
            (dpi, polling_rate)
        } else { Default::default() };
        crate::feedback::candidate(shared.cfg.device_name(reading).to_string(), reading, interface,
            backend, address, connection, family, record.and_then(|record| record.battery_at), lifetime,
            &dpi, &polling_rate)
    }).collect()
}

fn record_reading_diagnostic(surface: crate::diagnostics::readings::Surface,
    reading: &crate::device::DeviceReading, record: Option<&DeviceSnapshot>, cfg: &Settings,
    enabled: bool, now: std::time::Instant) {
    let matching = record.filter(|record| &record.reading == reading);
    let interface = matching.and_then(|record| record.basic.as_ref()
        .and_then(|snapshot| snapshot.target.hid().ok()).or_else(|| record.link.as_ref().map(|link| &link.iface)));
    let lifetime = matching.map(|record| record.basic.as_ref().map(|snapshot| snapshot.target.sample_lifetime())
        .unwrap_or_else(|| rog_sample_lifetime(cfg)));
    crate::diagnostics::readings::observe(surface, reading, matching.and_then(|record| record.battery_at),
        interface.map(|interface| interface.path.as_str()), lifetime,
        enabled && if surface == crate::diagnostics::readings::Surface::Taskbar {
            device_shown_in_taskbar_strip(reading, cfg)
        } else { reading.display_percent().is_some() || reading.coarse_level().is_some() }, now);
}

fn rog_sample_lifetime(settings: &Settings) -> Duration {
    Duration::from_secs(settings.refresh_interval_sec.saturating_mul(3).max(180))
}

impl DeviceSnapshot {
    fn command_target(&self) -> Option<crate::commands::RogTarget> {
        Some(crate::commands::RogTarget {
            link: self.link.clone()?,
            identity: snapshot::device_identity(&self.ident),
        })
    }
}

fn diagnostic_link(link: &hid::Link) -> crate::diagnostics::DeviceInfo {
    let receiver = (link.mode == "Wireless24G").then(|| {
        link.all_interfaces
            .iter()
            .find(|iface| crate::devices::find_dongle(iface.product_id).is_some())
            .unwrap_or(&link.iface)
    });
    crate::diagnostics::DeviceInfo {
        model: link.iface.product.clone(),
        key: link.device_key(),
        link_mode: link.mode.clone(),
        wired_pid: 0,
        wireless_pid: 0,
        receiver_name: receiver
            .map(|iface| {
                crate::devices::find_dongle(iface.product_id)
                    .map(|dongle| dongle.name_zh.to_string())
                    .unwrap_or_else(|| iface.product.clone())
            })
            .unwrap_or_default(),
        receiver_vendor_id: receiver.map(|iface| iface.vendor_id).unwrap_or_default(),
        receiver_product_id: receiver.map(|iface| iface.product_id).unwrap_or_default(),
        receiver_serial: String::new(),
        receiver_mac: String::new(),
        receiver_firmware: String::new(),
    }
}

fn diagnostic_device(record: &DeviceSnapshot) -> crate::diagnostics::DeviceInfo {
    let mut info = record
        .link
        .as_ref()
        .map(diagnostic_link)
        .unwrap_or_default();
    info.model = record.ident.display_name();
    info.key = record.reading.key.clone();
    info.wired_pid = record.ident.wired_pid;
    info.wireless_pid = record.ident.wireless_pid;
    info.receiver_serial = record.ident.dongle_sn.clone();
    info.receiver_mac = record.ident.dongle_mac.clone();
    info.receiver_firmware = record.ident.dongle_firmware.clone();
    info
}

fn diagnostic_facts<'a>(
    operation: &'a str,
    status: &'a str,
    family: &'a str,
    frames: usize,
    elapsed_ms: u128,
    device: Option<&'a crate::diagnostics::DeviceInfo>,
) -> crate::diagnostics::Facts<'a> {
    crate::diagnostics::Facts {
        version: APP_VERSION,
        operation,
        status,
        family,
        frames,
        elapsed_ms,
        history_rows: crate::history::cached_row_count(),
        device,
    }
}

fn rog_record(link: &hid::Link, outcome: &FetchOutcome, previous: Option<&DeviceSnapshot>) -> Option<DeviceSnapshot> {
    let current = &outcome.snapshot.identity;
    if current.device_id().is_none() && previous.is_some_and(|device| device.ident.device_id().is_some()) {
        return None;
    }
    let battery = outcome.snapshot.battery()?;
    let same = previous.filter(|device| device.ident.same_device(current)
        || (device.ident.device_id().is_none() && current.device_id().is_none()));
    let mut ident = same.map(|device| device.ident.clone()).unwrap_or_default();
    for (stored, observed) in [
        (&mut ident.model_name, &current.model_name),
        (&mut ident.mouse_sn, &current.mouse_sn),
        (&mut ident.dongle_sn, &current.dongle_sn),
        (&mut ident.dongle_mac, &current.dongle_mac),
        (&mut ident.dongle_firmware, &current.dongle_firmware),
    ] {
        if !observed.is_empty() { stored.clone_from(observed); }
    }
    if (proto::Identity { mouse_mac: current.mouse_mac.clone(), ..Default::default() }).device_id().is_some() {
        ident.mouse_mac.clone_from(&current.mouse_mac);
    }
    if current.wired_pid != 0 { ident.wired_pid = current.wired_pid; }
    if current.wireless_pid != 0 { ident.wireless_pid = current.wireless_pid; }
    if outcome.snapshot.frames.contains_key("7D:20:02") { ident.booster = current.booster; }
    if ident.model_name.is_empty() { ident.model_name = link.iface.product.clone(); }
    let key = crate::backends::rog::identity_key(link, &ident);
    let name = ident.display_name();
    let family = crate::device::family_of(&name);
    let configuration = outcome.snapshot.configuration().ok();
    let mut state = configuration.as_ref().map(|configuration| configuration.state().clone())
        .or_else(|| same.and_then(|device| device.state.clone()));
    if let (Some(state), Some(quick)) = (&mut state, Quick::from_snapshot(&outcome.snapshot)) {
        quick.apply_to(state);
    }
    if link.read_only || ident.device_id().is_none() { state = None; }
    Some(DeviceSnapshot {
        reading: crate::device::DeviceReading {
            key, name: if name.is_empty() { family.noun().into() } else { name }, family,
            battery: Some(battery), connected: true, quality: crate::device::ReadingQuality::Live,
        },
        state, ident, link: Some(link.clone()), basic: None, basic_status: None,
        battery_at: outcome.snapshot.taken,
        full_at: if configuration.is_some() { std::time::Instant::now() }
            else { same.map(|device| device.full_at).unwrap_or_else(std::time::Instant::now) },
        detail_loaded: configuration.is_some() || same.is_some_and(|device| device.detail_loaded),
    })
}

fn mark_rog_unread(device: &mut DeviceSnapshot, present: Option<&std::collections::BTreeSet<String>>,
    now: std::time::Instant, lifetime: Duration) {
    if present.is_some_and(|paths| device.link.as_ref().is_some_and(|link|
        !paths.iter().any(|path| path.eq_ignore_ascii_case(&link.iface.path)))) {
        device.reading.connected = false;
    }
    device.state = None;
    device.reading.quality = match device.battery_at {
        Some(measured) if device.reading.connected && now.saturating_duration_since(measured) < lifetime =>
            crate::device::ReadingQuality::Cached,
        Some(_) => crate::device::ReadingQuality::Stale,
        None => crate::device::ReadingQuality::Unknown,
    };
}

fn reconcile_rog_identity(records: &mut BTreeMap<String, DeviceSnapshot>, link: &hid::Link,
    identity: &proto::Identity) -> Option<DeviceSnapshot> {
    let link_key = link.device_key();
    let same = records.values().filter(|previous| previous.ident.same_device(identity))
        .max_by_key(|previous| previous.battery_at).cloned();
    if same.is_some() {
        records.retain(|_, previous| !(previous.ident.device_id().is_none()
            && previous.link.as_ref().is_some_and(|previous| previous.device_key() == link_key)));
    }
    for previous in records.values_mut().filter(|previous|
        previous.link.as_ref().is_some_and(|previous| previous.device_key() == link_key)
            && previous.ident.conflicts_with(identity)) {
        previous.reading.connected = false;
        previous.reading.quality = crate::device::ReadingQuality::Stale;
        previous.state = None;
    }
    same
}


fn merge_additional(shared: &mut Shared, backend: crate::backends::BackendId, poll: crate::backends::Poll) {
    merge_additional_at(shared, backend, poll, std::time::Instant::now());
}

fn legacy_rog_history_owner(
    devices: &std::collections::BTreeMap<String, DeviceSnapshot>,
) -> Option<String> {
    let owners: Vec<_> = devices
        .values()
        .filter(|device| {
            device.basic.is_none()
                && device.link.is_some()
                && device.reading.family == crate::device::DeviceFamily::Mouse
        })
        .collect();
    (owners.len() == 1).then(|| owners[0].reading.key.clone())
}

fn coalesce_rapoo_paired_poll(shared: &mut Shared, poll: &mut crate::backends::Poll) {
    let existing = shared.devices.keys().cloned().collect();
    let changes = shared.rapoo_devices.coalesce(poll, &existing);
    if !changes.retired_keys.is_empty() {
        shared.history_epoch = shared.history_epoch.wrapping_add(1);
        shared.key_aliases.retain(|old, _| !changes.retired_keys.contains(old));
        let (samples, mut aliases) = shared.history_tracker.take_pending();
        aliases.retain(|(old, _)| !changes.retired_keys.contains(old));
        shared.history_tracker.retry(samples, aliases);
        for key in &changes.interrupted_keys { shared.history_tracker.interrupt(key); }
        shared.devices.retain(|key, device| !device.basic.as_ref().is_some_and(|basic|
            shared.rapoo_devices.card_key(&basic.target).is_some_and(|owner| owner != key.as_str())));
        if let Some(queue) = shared.source_pending.get_mut(&crate::backends::BackendId::Rapoo) {
            queue.retain(|cmd| {
                let changed = cmd.basic_target().is_some_and(|target|
                    shared.rapoo_devices.card_key(target).is_some_and(|owner| owner != target.key.as_str()));
                if changed {
                    shared.results.push_back(CmdResult { label: cmd.label(), ok: None,
                        err: Some("设备关联已变化，请重新选择后重试".into()), hint: "" });
                }
                !changed
            });
        }
    }
    for (old, new) in changes.migrations {
        if shared.promote_device_key(&old, &new) { shared.device_keys_dirty = true; }
        if let Some(mut device) = shared.devices.remove(&old) {
            device.reading.key = new.clone();
            if let Some(basic) = &mut device.basic { basic.target.key = new.clone(); }
            shared.devices.entry(new).or_insert(device);
        }
    }
}

fn merge_additional_at(shared: &mut Shared, backend: crate::backends::BackendId, poll: crate::backends::Poll,
    now: std::time::Instant) {
    merge_additional_update(shared, backend, poll, now, Publication::Complete);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Publication { Complete, Presence, Battery, Detail }

fn dpi_context_changed(live: &crate::device::Dpi, stored: &crate::device::Dpi) -> bool {
    [(live.current, stored.current), (live.current_y, stored.current_y), (live.profile, stored.profile)]
        .iter().any(|(new, old)| new.is_some() && new != old)
        || live.active_stage.is_some_and(|stage| Some(stage) != stored.active_stage)
}

fn preserve_configuration(snapshot: &mut crate::backends::Snapshot, previous: &DeviceSnapshot,
    now: std::time::Instant) {
    let Some(stored) = &previous.basic else { return; };
    if !snapshot.connected || !stored.connected || !snapshot.target.same_channel(&stored.target)
        || snapshot.target.key != stored.target.key || snapshot.target.verified_identity != stored.target.verified_identity {
        return;
    }
    let live = snapshot.dpi.clone();
    if dpi_context_changed(&live, &stored.dpi) { return; }
    snapshot.dpi = stored.dpi.clone();
    for (stored, live) in [(&mut snapshot.dpi.current, live.current),
        (&mut snapshot.dpi.current_y, live.current_y), (&mut snapshot.dpi.profile, live.profile)] {
        if live.is_some() { *stored = live; }
    }
    if live.active_stage.is_some() { snapshot.dpi.active_stage = live.active_stage; }
    snapshot.polling_rate = stored.polling_rate.clone();
    snapshot.sensor_mode = stored.sensor_mode.clone();
    if now.saturating_duration_since(previous.full_at) >= Duration::from_secs(30) {
        snapshot.disable_writes();
    }
}

fn merge_additional_update(shared: &mut Shared, backend: crate::backends::BackendId,
    mut poll: crate::backends::Poll, now: std::time::Instant, publication: Publication) {
    // A removed SC580SE USB path is a retired transport, not another offline mouse.
    if backend == crate::backends::BackendId::AulaSc580Se
        && matches!(publication, Publication::Presence | Publication::Complete) {
        if let Some(present) = &poll.present_channels {
            shared.devices.retain(|key, device| {
                let removed = device.basic.as_ref().is_some_and(|s| s.target.backend == backend
                    && !present.contains(&s.target.channel_key()));
                if removed { shared.history_tracker.interrupt(key); }
                !removed
            });
        }
    }
    let incoming: Vec<_> = poll.snapshots.iter().map(|snapshot| snapshot.target.clone()).collect();
    if backend==crate::backends::BackendId::Rapoo {
        if let Some(paths) = &poll.present_channels {
            shared.rapoo_endpoint_snapshots.retain(|(path, _), _|
                paths.iter().any(|present| present.eq_ignore_ascii_case(path)));
        }
        for snapshot in &poll.snapshots {
            let mut endpoint = snapshot.clone();
            endpoint.disable_writes();
            shared.rapoo_endpoint_snapshots.insert(
                (endpoint.target.channel_key().to_ascii_lowercase(), endpoint.target.address), endpoint);
        }
        if matches!(publication, Publication::Battery | Publication::Detail) {
            let siblings: Vec<_> = shared.rapoo_endpoint_snapshots.values()
                .filter(|snapshot| snapshot.target.backend == backend
                    && !incoming.iter().any(|target| target.same_channel(&snapshot.target))
                    && poll.present_channels.as_ref().is_some_and(|paths| paths.iter()
                        .any(|path| path.eq_ignore_ascii_case(&snapshot.target.channel_key())))
                    && crate::backends::rapoo::device_signature(&snapshot.target).is_some_and(|signature|
                        !signature.serial.trim().is_empty() && incoming.iter().any(|target|
                            crate::backends::rapoo::device_signature(target).is_some_and(|other|
                                other.model == signature.model && other.serial == signature.serial))))
                .cloned().map(|mut snapshot| {
                    if let Some(previous) = shared.rapoo_devices.card_key(&snapshot.target)
                        .and_then(|key| shared.devices.get(key)) {
                        snapshot.target.key = previous.reading.key.clone();
                        preserve_configuration(&mut snapshot, previous, now);
                    }
                    snapshot.target.key = snapshot.target.unverified_key();
                    snapshot
                }).collect();
            poll.snapshots.extend(siblings);
        }
        for snapshot in &poll.snapshots {
            let Ok(i)=snapshot.target.hid() else {continue;};
            let old=crate::device::stable_key(&format!("{}:{:04x}:{:04x}:{}:{}",backend.name(),i.vendor_id,i.product_id,i.serial,snapshot.target.address));
            if poll.legacy_key_migrations.get(&old) != Some(&snapshot.target.key) { continue; }
            if old!=snapshot.target.key && (shared.cfg.device_names.contains_key(&old)
                || shared.cfg.device_tray.contains_key(&old) || shared.cfg.dpi_presets.contains_key(&old)
                || shared.cfg.device_order.contains(&old) || shared.cfg.tray_device.as_ref()==Some(&old)) {
                if shared.promote_device_key(&old,&snapshot.target.key) {shared.device_keys_dirty=true;}
                shared.cfg.device_names.remove(&old);
                shared.cfg.device_tray.remove(&old);
                shared.devices.remove(&old);
            }
        }
        coalesce_rapoo_paired_poll(shared, &mut poll);
    }
    // A paired CompX mouse moves both endpoints onto one key; carry the per-endpoint data over once.
    for snapshot in &poll.snapshots {
        let Some(old) = crate::backends::compx::unpaired_key(&snapshot.target) else { continue; };
        if shared.key_aliases.contains_key(&old) { continue; }
        if shared.promote_device_key(&old, &snapshot.target.key) { shared.device_keys_dirty = true; }
        shared.devices.remove(&old);
    }
    for device in shared.devices.values_mut() {
        if matches!(publication, Publication::Battery | Publication::Detail) { continue; }
        if let Some(basic) = &mut device.basic {
            if basic.target.backend != backend { continue; }
            let connection = poll.present_channels.as_ref().and_then(|paths| {
                let present = if backend == crate::backends::BackendId::Rapoo {
                    shared.rapoo_devices.is_present(&device.reading.key)
                        .unwrap_or_else(|| paths.contains(&basic.target.channel_key()))
                } else { paths.contains(&basic.target.channel_key()) };
                (!present).then_some(false)
            });
            let status = device.basic_status.get_or_insert_with(Default::default);
            if publication == Publication::Presence && connection.is_none()
                && shared.source_discoveries.get(&backend).is_some_and(|scan|
                    scan.targets.iter().any(|target| target.same_channel(&basic.target))) { continue; }
            status.observe(connection, None, now, basic.target.sample_lifetime());
            if backend == crate::backends::BackendId::AulaSc580Se && !status.connected {
                basic.dpi = Default::default();
            }
            if backend == crate::backends::BackendId::XInput && connection == Some(false) {
                // A slot can be reused by a different controller after disconnection.
                status.clear_battery();
                basic.battery = None;
                basic.battery_at = None;
                device.reading.battery = None;
            }
            basic.connected = status.connected;
            basic.disable_writes();
            device.reading.connected = status.connected;
            device.reading.quality = status.quality;
        }
    }
    for mut snapshot in poll.snapshots {
        if backend == crate::backends::BackendId::Bluetooth
            && shared.devices.values().any(|device| {
                device.basic.as_ref().is_some_and(|other| {
                    other.connected
                        && other.target.backend != crate::backends::BackendId::Bluetooth
                        && crate::backends::bluetooth::same_physical_device(
                            &snapshot.target,
                            &other.target,
                        )
                })
            })
        {
            continue;
        }
        if backend != crate::backends::BackendId::Bluetooth {
            let duplicates: Vec<String> = shared
                .devices
                .iter()
                .filter_map(|(key, device)| {
                    device.basic.as_ref().and_then(|other| {
                        (other.target.backend == crate::backends::BackendId::Bluetooth
                            && crate::backends::bluetooth::same_physical_device(
                                &other.target,
                                &snapshot.target,
                            ))
                        .then(|| key.clone())
                    })
                })
                .collect();
            for old_key in duplicates {
                if shared.promote_device_key(&old_key, &snapshot.target.key) {
                    shared.device_keys_dirty = true;
                }
                shared.devices.remove(&old_key);
            }
        }
        if backend == crate::backends::BackendId::ReadonlyTable && shared.devices.values().any(|device|
            device.basic.as_ref().is_some_and(|other| other.target.backend.precedes_readonly_table()
                && other.connected && other.target.same_hid_path(&snapshot.target))) { continue; }
        if backend.precedes_readonly_table() {
            shared.devices.retain(|_, device| !device.basic.as_ref().is_some_and(|other|
                other.target.backend == crate::backends::BackendId::ReadonlyTable && other.target.same_hid_path(&snapshot.target)));
        }
        if backend == crate::backends::BackendId::StandardHid && shared.devices.values().any(|device|
            device.basic.as_ref().is_some_and(|other| other.target.backend.precedes_standard()
                && other.connected && other.target.same_hid_path(&snapshot.target))) { continue; }
        if backend.precedes_standard() {
            shared.devices.retain(|_, device| !device.basic.as_ref().is_some_and(|other|
                other.target.backend == crate::backends::BackendId::StandardHid && other.target.same_hid_path(&snapshot.target)));
        }
        let previous = shared.devices.values().filter(|device| device.basic.as_ref().is_some_and(|other|
            other.target.same_channel(&snapshot.target)))
            .max_by_key(|device| (device.reading.connected, device.full_at))
            .and_then(|device| device.basic.as_ref()).map(|other| other.target.clone());
        if previous.is_none() && snapshot.target.verified_identity {
            let discovery_key = snapshot.target.unverified_key();
            if discovery_key != snapshot.target.key && !shared.key_aliases.contains_key(&discovery_key)
                && shared.promote_device_key(&discovery_key, &snapshot.target.key) {
                shared.device_keys_dirty = true;
            }
        }
        if previous.as_ref().is_some_and(|previous| previous.verified_identity && !snapshot.target.verified_identity) {
            for device in shared.devices.values_mut().filter(|device| device.basic.as_ref()
                .is_some_and(|basic| basic.target.same_channel(&snapshot.target))) {
                if let Some(basic) = &mut device.basic { basic.disable_writes(); }
                if let Some(status) = &mut device.basic_status {
                    status.observe(None, None, now, backend.sample_lifetime());
                    device.reading.quality = status.quality;
                }
            }
            continue;
        }
        if let Some(previous) = previous.filter(|previous| previous.key != snapshot.target.key) {
            if snapshot.target.verified_identity && !previous.verified_identity {
                if shared.promote_device_key(&previous.key, &snapshot.target.key) { shared.device_keys_dirty = true; }
                shared.devices.remove(&previous.key);
            } else if let Some(device) = shared.devices.get_mut(&previous.key) {
                if let Some(status) = &mut device.basic_status {
                    status.observe(Some(false), None, now, backend.sample_lifetime());
                }
                device.reading.connected = false;
                device.reading.quality = crate::device::ReadingQuality::Stale;
                if let Some(basic) = &mut device.basic { basic.connected = false; }
            }
        }
        let key = snapshot.target.key.clone();
        if backend == crate::backends::BackendId::XInput && !shared.devices.contains_key(&key) {
            // XInput identifies a slot, not a physical controller across restarts.
            shared.history_tracker.interrupt(&key);
        }
        let previous = shared.devices.get(&key);
        let battery_only = publication == Publication::Battery || (publication == Publication::Detail
            && !incoming.iter().any(|target| target.same_channel(&snapshot.target)));
        if battery_only && backend != crate::backends::BackendId::AulaSc580Se {
            if let Some(previous) = previous { preserve_configuration(&mut snapshot, previous, now); }
        }
        let full_at = if battery_only {
            previous.map(|previous| previous.full_at).unwrap_or(now)
        } else { now };
        let detail_loaded = if battery_only {
            previous.is_some_and(|previous| previous.detail_loaded)
        } else {
            true
        };
        let mut status = previous.and_then(|device| device.basic_status.clone()).unwrap_or_default();
        if backend == crate::backends::BackendId::Bluetooth && previous.and_then(|d| d.basic.as_ref())
            .is_some_and(|old| old.target.battery_source != snapshot.target.battery_source) {
            // Windows can carry an older timestamp than a protocol sample.
            // Switch the whole sample when its source changes.
            status.clear_battery();
        }
        status.observe_sample(Some(snapshot.connected), snapshot.battery.as_ref(), snapshot.battery_at,
            now, snapshot.target.sample_lifetime());
        if backend == crate::backends::BackendId::Bluetooth && snapshot.connected
            && !matches!(snapshot.target.battery_source,
                crate::backends::BatterySource::SonyMdr
                    | crate::backends::BatterySource::Soundcore
                    | crate::backends::BatterySource::AirPods) {
            status.confirm_cached(now, snapshot.battery.as_ref());
        }
        if snapshot.battery_unavailable { status.clear_battery(); }
        if backend != crate::backends::BackendId::AulaSc580Se && snapshot.dpi.current.is_none()
            && !snapshot.dpi.writable && !(battery_only && snapshot.dpi.profile.is_some()) {
            if let Some(previous) = previous.and_then(|device| device.basic.as_ref()) {
                snapshot.dpi = previous.dpi.clone();
                snapshot.dpi.disable_writes();
            }
        }
        let reading = crate::device::DeviceReading {
            key: key.clone(), name: snapshot.target.name.clone(), family: snapshot.target.family,
            battery: status.battery.clone(),
            connected: status.connected,
            quality: status.quality,
        };
        let ident = proto::Identity { model_name: snapshot.target.name.clone(), ..Default::default() };
        let link = (backend == crate::backends::BackendId::Bluetooth)
            .then(|| snapshot.target.hid().ok().cloned())
            .flatten()
            .map(|iface| hid::Link {
                mode: "Bluetooth".into(),
                report_id: 0,
                read_only: true,
                iface,
                all_interfaces: Vec::new(),
            });
        shared.devices.insert(key, DeviceSnapshot { reading, ident, state: None, link,
            battery_at: status.measured_at,
            full_at, detail_loaded, basic: Some(snapshot), basic_status: Some(status) });
    }
    shared.rebuild_readings();
}

struct Shared {
    mock_mode: bool,
    store_update_pending: bool,
    rog_write_active: bool,
    device_keys_dirty: bool,
    refresh_generation: u64,
    completed_requests: BTreeMap<crate::backends::BackendId, u64>,
    source_write_gen: BTreeMap<crate::backends::BackendId, u64>,
    source_channel_gen: BTreeMap<(crate::backends::BackendId, String), u64>,
    source_pending: BTreeMap<crate::backends::BackendId, VecDeque<Cmd>>,
    source_busy: std::collections::BTreeSet<crate::backends::BackendId>,
    source_running: BTreeMap<crate::backends::BackendId, usize>,
    source_discoveries: BTreeMap<crate::backends::BackendId, crate::backends::BackendScan>,
    source_completed: BTreeMap<(crate::backends::BackendId, String), u64>,
    discovery_pending: std::collections::BTreeSet<crate::backends::BackendId>,
    rog_discoveries: Vec<hid::HidInterface>,
    rog_discovery_completed: std::collections::BTreeSet<String>,
    devices: std::collections::BTreeMap<String, DeviceSnapshot>,
    rapoo_devices: rapoo_devices::Devices,
    rapoo_endpoint_snapshots: BTreeMap<(String, u8), crate::backends::Snapshot>,
    key_aliases: std::collections::BTreeMap<String, String>,
    active_key: Option<String>,
    detail_key: Option<String>,
    primary_key: Option<String>,
    /// 最近一次**全量**快照里解析出的状态。`None` = 还没读全过。
    ///
    /// 性能/灯光/按键三页只能用它 —— 3 帧轻量读取里 DPI 编码、颜色、按键表
    /// 都是默认值，拿它刷那三页会把界面刷成假的（DPI 全 100、颜色全黑）。
    full: Option<proto::State>,
    /// 全量快照里的身份信息（型号、SN、固件）。
    ident: Option<proto::Identity>,
    link_mode: String,
    /// 每轮都会更新的那几项。叠在 `full` 上，电量才是活的。
    quick: Option<Quick>,
    /// 最近一次**成功**读到电量的时刻。
    ///
    /// 托盘要能区分「这是现在」和「这是几分钟前的缓存」：刷新线程在设备休眠、
    /// 接收器掉线时会沿用上一次读数，界面上不标注就变成撒谎。
    last_ok_at: Option<std::time::Instant>,
    /// 低电量提醒的闸门：`true` = 还没提醒过。
    low_alert_armed: std::collections::BTreeMap<String, bool>,
    /// 充满电提醒的三态闸门。
    full_alert_state: std::collections::BTreeMap<String, FullAlertState>,
    /// 当前设备的族（鼠标/耳机/键盘），提示语按它说话。
    device_family: crate::device::DeviceFamily,
    /// 设备列表与当前详情独立更新。
    pub readings: Vec<crate::device::DeviceReading>,
    /// 写操作代次。每提交一条写命令自增。
    ///
    /// 后台读取是「先读设备、再回填」，中间可能隔着几百毫秒。这段时间里用户
    /// 提交了写命令，读回来的就是**写之前**的状态；不回填还好，回填了界面会
    /// 把刚写进去的值显示成写之前的（用户看到「设置又跳回去了」）。
    write_gen: u64,
    status: Status,
    frames: usize,
    elapsed_ms: u128,
    history_tracker: crate::history::Tracker,
    histories: BTreeMap<String, crate::history::HistoryView>,
    /// Serializes disk work with clear/path changes without holding the UI lock.
    history_gate: Arc<std::sync::Mutex<()>>,
    history_epoch: u64,
    /// 本地设置。界面改了就更新这里再落盘。
    cfg: Settings,
    autostart: (crate::autostart::AutoStartState, crate::autostart::AutoStartPath),
    /// 待执行的写命令队列。
    ///
    /// **以前是单个 `Option<Cmd>`**：后台正在写设备或正在读全量快照时
    /// （全量要 590~1000ms，休眠时更久），用户再点一下就被 `submit` 静默丢掉，
    /// 界面上一点反馈都没有 —— 表现就是「我选了下拉项，但什么都没发生」。
    /// 用户报的「去抖切换没反应」有一个真实成因就是它：点开下拉选值时
    /// 恰好上一轮全量读取还没完。
    ///
    /// 改成队列后连点几下都会依次执行。上限 [`MAX_PENDING`] 防止用户
    /// 疯狂拖滑块时堆几百条命令、松手后设备还在慢慢追。
    pending: VecDeque<(Cmd, Option<crate::commands::RogTarget>)>,
    /// 最近一条命令的结果，GUI 线程取走一次就清空。
    results: VecDeque<CmdResult>,
    /// 下一轮要不要读全量。
    want_full: bool,
    /// 本地有未读开发者回复的反馈数量。
    feedback_unread: usize,
}

impl Shared {
    fn expire_readings(&mut self) {
        self.expire_readings_at(std::time::Instant::now());
    }

    fn expire_readings_at(&mut self, now: std::time::Instant) {
        let mut changed = false;
        let rog_lifetime = rog_sample_lifetime(&self.cfg);
        for device in self.devices.values_mut() {
            if let (Some(basic), Some(status)) = (&mut device.basic, &mut device.basic_status) {
                if status.expire(now, basic.target.sample_lifetime()) {
                    device.reading.quality = status.quality;
                    basic.disable_writes();
                    if status.quality == crate::device::ReadingQuality::Stale {
                        record_reading_diagnostic(crate::diagnostics::readings::Surface::Expired,
                            &device.reading, Some(device), &self.cfg, true, now);
                    }
                    changed = true;
                }
            } else if device.basic.is_none()
                && device.battery_at.is_some_and(|at| now.saturating_duration_since(at) >= rog_lifetime)
                && device.reading.quality != crate::device::ReadingQuality::Stale {
                device.reading.quality = crate::device::ReadingQuality::Stale;
                record_reading_diagnostic(crate::diagnostics::readings::Surface::Expired,
                    &device.reading, Some(device), &self.cfg, true, now);
                device.state = None;
                if self.primary_key.as_ref() == Some(&device.reading.key) {
                    self.full = None;
                    self.quick = None;
                }
                changed = true;
            }
        }
        if changed { self.rebuild_readings(); }
    }

    #[cfg(test)]
    fn replace_rog_records(&mut self, records: BTreeMap<String, DeviceSnapshot>) {
        self.devices.retain(|_, device| device.basic.is_some());
        self.devices.extend(records);
        self.rebuild_readings();
    }

    fn publish_additional(&mut self, backend: crate::backends::BackendId, poll: impl Into<crate::backends::Poll>,
        generation: u64, request: u64) -> bool {
        if generation != *self.source_write_gen.get(&backend).unwrap_or(&0) { return false; }
        merge_additional(self, backend, poll.into());
        self.complete_refresh(backend, request);
        true
    }

    fn replace_mock_readings(&mut self, readings: Vec<crate::device::DeviceReading>) {
        self.mock_mode = true;
        self.discovery_pending.clear();
        let now = std::time::Instant::now();
        let mut old_devices = std::mem::take(&mut self.devices);
        self.devices = readings
            .into_iter()
            .map(|reading| {
                let key = reading.key.clone();
                let ident = proto::Identity {
                    model_name: reading.name.clone(),
                    ..Default::default()
                };
                let previous = old_devices.remove(&key);
                let (device_state, basic) = if let Some(previous) = previous {
                    let mut basic = previous.basic;
                    if let Some(snapshot) = &mut basic {
                        snapshot.battery = reading.battery.clone();
                        snapshot.connected = reading.connected;
                    }
                    (previous.state, basic)
                } else if reading.family == crate::device::DeviceFamily::Mouse {
                    if is_mock_rog_mouse(&reading.name) {
                        (Some(mock_rog_state()), None)
                    } else {
                        (None, Some(mock_basic_snapshot(&reading)))
                    }
                } else {
                    (None, None)
                };
                (
                    key,
                    DeviceSnapshot {
                        reading,
                        state: device_state,
                        ident,
                        link: None,
                        full_at: now,
                        detail_loaded: true,
                        basic,
                        basic_status: None,
                        battery_at: Some(now),
                    },
                )
            })
            .collect();
        if self.primary_key.as_ref().is_none_or(|key| !self.devices.contains_key(key)) {
            self.primary_key = None;
        }
        self.rebuild_readings();
    }

    fn rebuild_readings(&mut self) {
        let now = std::time::Instant::now();
        let redundant_slot = crate::backends::flydigi::redundant_slot(
            self.devices.values().filter_map(|device| device.basic.as_ref()), now);
        for device in self.devices.values() {
            record_reading_diagnostic(crate::diagnostics::readings::Surface::Published,
                &device.reading, Some(device), &self.cfg, redundant_slot != Some(device.reading.key.as_str()), now);
        }
        self.readings = self.devices.values().filter(|device| redundant_slot != Some(device.reading.key.as_str()))
            .map(|device| device.reading.clone()).collect();
        self.readings.extend(device_workers::pending_readings(self));
        self.readings.extend(rog_refresh::pending_readings(self));
        self.sort_readings();
        self.observe_history();
    }

    fn observe_history(&mut self) {
        if self.store_update_pending || !self.cfg.battery_history_enabled {
            return;
        }
        let now = std::time::Instant::now();
        let unix = crate::snapshot::now_unix() as i64;
        for (key, device) in &self.devices {
            let mode = match device.link.as_ref().map(|link| link.mode.as_str()) {
                Some("Wired") => 1, Some("Wireless24G") => 2, Some("Bluetooth") => 3, _ => 0,
            };
            let lifetime = device.basic.as_ref().map(|basic| basic.target.sample_lifetime())
                .unwrap_or_else(|| rog_sample_lifetime(&self.cfg));
            self.history_tracker.observe(&device.reading, device.battery_at, mode, now, unix, lifetime);
            if !device.reading.connected || device.reading.display_percent().is_none() {
                if let Some(view) = self.histories.get_mut(key) { view.estimate = Default::default(); }
            }
        }
    }

    fn reset_history(&mut self) {
        self.history_epoch = self.history_epoch.wrapping_add(1);
        self.histories.clear();
        self.history_tracker.reset();
    }

    /// 用户在设置中关闭电量历史记录时暂停采样并清空内存中的旧估算，但保留磁盘上原有历史文件。
    fn pause_history(&mut self) {
        self.history_epoch = self.history_epoch.wrapping_add(1);
        self.histories.clear();
        self.history_tracker.reset();
    }

    fn reload_history(&mut self) {
        self.history_epoch = self.history_epoch.wrapping_add(1);
        self.histories.clear();
    }

    fn complete_refresh(&mut self, backend: crate::backends::BackendId, request: u64) {
        let completed = self.completed_requests.entry(backend).or_default();
        *completed = (*completed).max(request);
        self.refresh_generation = self.completed_requests.values().copied().min().unwrap_or(0);
    }
    fn complete_rog_refresh(&mut self, generation: u64, request: u64) -> bool {
        if outcome_is_stale(generation, self.write_gen) { return false; }
        self.complete_refresh(crate::backends::BackendId::Rog, request);
        true
    }
    fn sort_readings(&mut self) {
        let cfg = &self.cfg;
        self.readings.sort_by(|a, b| {
            (
                cfg.device_order_index(&a.key).unwrap_or(usize::MAX),
                cfg.device_kind(a).order(),
                cfg.device_name(a),
                &a.key,
            )
                .cmp(&(
                    cfg.device_order_index(&b.key).unwrap_or(usize::MAX),
                    cfg.device_kind(b).order(),
                    cfg.device_name(b),
                    &b.key,
                ))
        });
    }

    fn new(cfg: Settings) -> Shared {
        Shared {
            mock_mode: false,
            store_update_pending: false,
            rog_write_active: false,
            device_keys_dirty: false,
            refresh_generation: 0,
            completed_requests: std::iter::once(crate::backends::BackendId::Rog).chain(crate::backends::ADDITIONAL_BACKENDS)
                .map(|backend| (backend, 0)).collect(),
            source_write_gen: Default::default(),
            source_channel_gen: Default::default(),
            source_pending: Default::default(),
            source_busy: Default::default(),
            source_running: Default::default(),
            source_discoveries: Default::default(),
            source_completed: Default::default(),
            discovery_pending: std::iter::once(crate::backends::BackendId::Rog)
                .chain(crate::backends::ADDITIONAL_BACKENDS).collect(),
            rog_discoveries: Vec::new(),
            rog_discovery_completed: Default::default(),
            devices: Default::default(),
            rapoo_devices: Default::default(),
            rapoo_endpoint_snapshots: Default::default(),
            key_aliases: Default::default(),
            active_key: None,
            detail_key: None,
            primary_key: None,
            full: None,
            ident: None,
            link_mode: String::new(),
            quick: None,
            last_ok_at: None,
            low_alert_armed: Default::default(),
            full_alert_state: Default::default(),
            device_family: crate::device::DeviceFamily::Unknown,
            readings: Vec::new(),
            write_gen: 0,
            status: Status::Idle,
            frames: 0,
            elapsed_ms: 0,
            history_tracker: Default::default(),
            histories: Default::default(),
            history_gate: Arc::new(std::sync::Mutex::new(())),
            history_epoch: 0,
            cfg,
            autostart: (crate::autostart::AutoStartState::Unknown, crate::autostart::AutoStartPath::Unknown),
            pending: VecDeque::new(),
            results: VecDeque::new(),
            want_full: false,
            feedback_unread: 0,
        }
    }

    fn writes_pending(&self) -> bool {
        self.rog_write_active || !self.pending.is_empty() || !self.source_busy.is_empty()
            || self.source_pending.values().any(|queue| !queue.is_empty())
    }

    // 完整身份晚于首次电量返回时，保留选择和托盘偏好。
    fn promote_device_key(&mut self, old: &str, new: &str) -> bool {
        self.history_epoch = self.history_epoch.wrapping_add(1);
        self.history_tracker.promote(old, new);
        if let Some(view) = self.histories.remove(old) {
            self.histories.entry(new.into()).or_insert(view);
        }
        for key in self.key_aliases.values_mut() {
            if key == old {
                *key = new.to_string();
            }
        }
        self.key_aliases.insert(old.to_string(), new.to_string());
        if let Some(armed) = self.low_alert_armed.remove(old) {
            self.low_alert_armed.entry(new.into()).or_insert(armed);
        }
        if let Some(full_state) = self.full_alert_state.remove(old) {
            self.full_alert_state.entry(new.into()).or_insert(full_state);
        }
        for selected in [&mut self.active_key, &mut self.primary_key, &mut self.detail_key] {
            if selected.as_deref() == Some(old) {
                *selected = Some(new.to_string());
            }
        }
        let tray_changed = self.cfg.tray_device.as_deref() == Some(old);
        if tray_changed {
            self.cfg.tray_device = Some(new.to_string());
        }
        let mut changed = tray_changed;
        if self.cfg.taskbar_hidden.remove(&old.to_ascii_lowercase()) {
            self.cfg.taskbar_hidden.insert(new.to_ascii_lowercase());
            changed = true;
        }
        let old_low_key = old.to_ascii_lowercase();
        let new_low_key = new.to_ascii_lowercase();
        if let Some(threshold) = self.cfg.device_low_threshold.remove(&old_low_key) {
            self.cfg.device_low_threshold.entry(new_low_key).or_insert(threshold);
            changed = true;
        }
        let mut order = self.cfg.device_order.clone();
        for key in &mut order {
            if key == old { *key = new.to_string(); changed = true; }
        }
        self.cfg.set_device_order(order);
        if !self.cfg.device_names.contains_key(new) {
            if let Some(name) = self.cfg.device_names.remove(old) {
                self.cfg.device_names.insert(new.to_string(), name);
                changed = true;
            }
        }
        if let Some(presets) = self.cfg.dpi_presets.remove(old) {
            self.cfg.dpi_presets.entry(new.to_string()).or_insert(presets);
            changed = true;
        }
        if self.cfg.device_tray.contains_key(new) {
            return changed;
        }
        if let Some(pref) = self.cfg.device_tray.get(old).copied() {
            self.cfg.device_tray.insert(new.to_string(), pref);
            return true;
        }
        changed
    }

    /// 界面要显示的状态：全量快照 + 活电量。
    fn ui_state(&self) -> Option<proto::State> {
        let mut st = self.full.clone()?;
        if let Some(q) = self.quick {
            q.apply_to(&mut st);
        }
        Some(st)
    }

    fn autostart_text(&self) -> String {
        crate::trf!(
            "{}（{}）",
            auto_state_short(self.autostart.0),
            crate::i18n::translate(self.autostart.1.short())
        )
    }

    /// 开机自启当前是否打开。开关状态必须来自状态机，不能靠 `autostart_text()`
    /// 里的「已开启」四个字去反推 —— 文案一改（比如加个「已开启（由策略）」）
    /// 开关就跟着错，而这两件事本来没有关系。
    fn autostart_on(&self) -> bool {
        self.autostart.0.is_enabled()
    }

    /// 底部浮层要常驻显示的**异常**文字。
    ///
    /// 只有「真的出错」和「正在写设备」才返回非空：
    /// - `Asleep` 不返回 —— 那是正常状态，电量页上已经有「休眠中」胶囊了，
    ///   再来一条浮层就是重复；而且它会一直挂着，用户以为出了什么问题。
    /// - `Idle` / `Ok` 不返回 —— 没什么可说的。
    ///
    /// `Error(String)` 的 payload 以前**没有任何出口**（`Status::Error` 只被
    /// 匹配成一句「读取出错」，原因丢掉）。用户看到的状态和「鼠标休眠」一模一样，
    /// 不知道是该动鼠标还是该查线缆。
    fn error_text(&self) -> String {
        match &self.status {
            Status::Error(e) => crate::trf!("读取设备失败：{e}", e = e),
            Status::Busy => crate::tr!("正在写设备 ……").to_string(),
            _ => String::new(),
        }
    }
}

fn popup_dpi_states(shared: &Shared) -> BTreeMap<String, crate::ui::tray_popup::DpiState> {
    shared
        .devices
        .iter()
        .filter_map(|(key, device)| {
            if let Some(basic) = &device.basic {
                let presets = shared.cfg.dpi_presets.get(key);
                let custom = presets.is_some_and(|p| p.enabled);
                let (stages, value_control) = basic.dpi.shortcut_stages(presets);
                if stages.is_empty() && basic.dpi.current.is_none() { return None; }
                let active = if !value_control { basic.dpi.active_stage } else {
                    stages.iter().find(|stage| Some(stage.value) == basic.dpi.current
                        && basic.dpi.current_y.is_none_or(|y| y == stage.value)).map(|stage| stage.index)
                };
                let disabled = if value_control { stages.iter().filter(|stage| !basic.dpi.values.contains(&stage.value))
                    .map(|stage|stage.index).collect() } else { Vec::new() };
                let loading = !device.detail_loaded
                    && basic.connected
                    && crate::backends::has_configuration(basic.target.backend);
                return Some((key.clone(), crate::ui::tray_popup::DpiState { stages, active,
                    current: basic.dpi.current, current_y: basic.dpi.current_y,
                    stage_y:if value_control {BTreeMap::new()} else {basic.dpi.stage_y.clone()},context: basic.dpi.stage_context(),
                    custom, loading, disabled, value_control, writable: basic.connected &&
                        if !value_control { basic.dpi.stage_writable } else { basic.dpi.writable
                            && (!custom || basic.dpi.write_effect.is_some()) } }));
            }
            let state = device.state.as_ref()?;
            Some((
                key.clone(),
                crate::ui::tray_popup::DpiState {
                    stages: (0..4).map(|index| crate::device::DpiStage {
                        index: index as u8 + 1, value: state.dpi(index) as u16 }).collect(),
                    current: Some(state.dpi(usize::from(state.active_stage.clamp(1, 4) - 1)) as u16),
                    current_y: None,
                    stage_y: BTreeMap::new(),
                    active: Some(state.active_stage.clamp(1, 4)),
                    context: None,
                    writable: true,
                    value_control: false,
                    custom: false,
                    loading: false,
                    disabled: Vec::new(),
                },
            ))
        })
        .collect()
}

fn popup_estimates(shared: &Shared) -> BTreeMap<String, crate::history::Estimate> {
    shared
        .histories
        .iter()
        .map(|(key, view)| (key.clone(), view.estimate.clone()))
        .collect()
}

/// 该设备当前是否实际渲染在任务栏电量条中。
pub(crate) fn device_shown_in_taskbar_strip(
    reading: &crate::device::DeviceReading,
    cfg: &Settings,
) -> bool {
    cfg.device_in_taskbar(&reading.key)
        && reading.connected
        && !reading.is_discovering()
        && (!cfg.taskbar_hide_no_battery || reading.display_percent().is_some() || reading.is_charging())
}

/// 该设备当前是否正以无电量占位符「—」显示在任务栏中（用于引导用户隐藏无电池/读不到电量的设备）。
pub(crate) fn taskbar_shows_dash(
    reading: &crate::device::DeviceReading,
    cfg: &Settings,
) -> bool {
    cfg.taskbar_widget_enabled
        && device_shown_in_taskbar_strip(reading, cfg)
        && reading.display_percent().is_none()
        && !reading.is_charging()
}

fn taskbar_strip_content(
    readings: &[crate::device::DeviceReading],
    cfg: &Settings,
) -> Option<crate::taskbar_widget::StripContent> {
    let items = readings
        .iter()
        .filter(|reading| device_shown_in_taskbar_strip(reading, cfg))
        .map(|reading| crate::taskbar_widget::StripItem {
            level: reading.display_percent(),
            charging: reading.is_charging(),
            kind: cfg.device_kind(reading),
            low_threshold: cfg.low_battery_threshold_for(&reading.key),
        })
        .collect::<Vec<_>>();
    if items.is_empty() { return None; }
    Some(crate::taskbar_widget::StripContent { items, empty_label: None })
}

fn dpi_preset_command(cfg: &Settings, basic: &crate::backends::Snapshot, value: u16) -> Option<Cmd> {
    let presets = cfg.dpi_presets.get(&basic.target.key)?;
    if !presets.enabled || !presets.values.contains(&value) || !basic.connected
        || !basic.dpi.writable || basic.dpi.write_effect.is_none() || !basic.dpi.values.contains(&value) {
        return None;
    }
    if basic.target.backend == crate::backends::BackendId::CompX {
        // Numerical writes on this family rewrite the active onboard row. Bind
        // that row now, so a queued command cannot edit a newly selected stage.
        let stage = *basic.dpi.stages.iter().find(|s| Some(s.index) == basic.dpi.active_stage)?;
        if !basic.dpi.stage_editable { return None; }
        return Some(Cmd::BasicDpiPreset { target:basic.target.clone(),stage,context:basic.dpi.stage_context()?,
            expected_y:*basic.dpi.stage_y.get(&stage.index)?,value });
    }
    Some(Cmd::BasicDpi {target:basic.target.clone(),dpi:value})
}

/// 「有活了」的信号 + 关闭开关。
///
/// 用 `Condvar` + 计数而不是「睡固定时长」：用户点「立即刷新」时能立刻醒，
/// 改刷新间隔也能立刻生效（`interval_ms` 是原子量，改完 `notify_all` 一次）。
struct Signal {
    poke: Mutex<u64>,
    cv: Condvar,
    interval_ms: AtomicU64,
    wake_probe: AtomicBool,
    shutdown: AtomicBool,
    /// 最近一次用户活动触发的补读时刻（节流用）。
    last_activity: Mutex<Option<std::time::Instant>>,
    /// 最近一次系统设备热插拔（`WM_DEVICECHANGE`）触发的刷新时刻（节流 1 秒）。
    last_device_change: Mutex<Option<std::time::Instant>>,
}

impl Signal {
    fn new(interval_sec: u64) -> Signal {
        Signal {
            poke: Mutex::new(0),
            last_activity: Mutex::new(None),
            last_device_change: Mutex::new(None),
            cv: Condvar::new(),
            interval_ms: AtomicU64::new(interval_sec.saturating_mul(1000)),
            wake_probe: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
        }
    }

    /// 「请求退出」的唯一出口：置标志 + 唤醒后台线程。
    /// 结束消息循环（`nwg::stop_thread_dispatch()`）留给调用点 —— 那是 UI 线程的事。
    fn request_quit(&self) {
        let _guard = lock_poke(&self.poke);
        self.shutdown.store(true, Ordering::Relaxed);
        self.cv.notify_all();
    }

    /// 用户刚动过界面 —— 提前补读一次，别等到下一个心跳。
    ///
    /// 节流 10 秒：连点几个设置不该把设备刷爆。返回 `true` 表示这次真的触发了。
    fn note_activity(&self) -> bool {
        let now = std::time::Instant::now();
        let due = {
            let mut last = self
                .last_activity
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let due = activity_due(*last, now);
            if due {
                *last = Some(now);
            }
            due
        };
        if due {
            self.request_refresh();
        }
        due
    }

    /// 收到 Windows `WM_DEVICECHANGE` 热插拔事件时节流唤醒后台扫描，兼顾即插即用与低空转。
    fn note_device_change(&self) -> bool {
        let now = std::time::Instant::now();
        let due = {
            let mut last = self
                .last_device_change
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let due = last
                .map(|t| now.saturating_duration_since(t) >= Duration::from_secs(1))
                .unwrap_or(true);
            if due {
                *last = Some(now);
            }
            due
        };
        if due {
            self.request_refresh();
        }
        due
    }

    fn request_refresh(&self) {
        let mut n = lock_poke(&self.poke);
        *n += 1;
        self.cv.notify_all();
    }

    fn current_request(&self) -> u64 { *lock_poke(&self.poke) }

    fn set_wake_probe(&self, active: bool) {
        self.wake_probe.store(active, Ordering::Relaxed);
    }

    /// 等到「有新工作」或「过了一个间隔」。返回 `false` = 该退出了。
    fn wait_for_work(&self, seen: &mut u64) -> bool {
        self.wait_for_work_with_limit(seen, None)
    }

    fn work_interval_ms(&self, limit: Option<u64>) -> u64 {
        let configured = self.interval_ms.load(Ordering::Relaxed).max(1000);
        let interval = if self.wake_probe.load(Ordering::Relaxed) {
            configured.min(WAKE_PROBE_INTERVAL_MS)
        } else {
            configured
        };
        limit.map_or(interval, |limit| interval.min(limit.max(1)))
    }

    fn wait_for_work_with_limit(&self, seen: &mut u64, limit: Option<u64>) -> bool {
        let interval = self.work_interval_ms(limit);
        self.wait_until_poked_or_timeout(seen, Duration::from_millis(interval))
            .is_some()
    }

    /// 等待指定时长，若收到新刷新/写入信号或退出信号则立即返回。
    /// 返回 `None` 表示已请求退出，`Some(poked)` 表示是否因新信号被提前唤醒。
    fn wait_until_poked_or_timeout(&self, seen: &mut u64, timeout: Duration) -> Option<bool> {
        let (request, _) = self.cv.wait_timeout_while(
            lock_poke(&self.poke), timeout,
            |request| *request == *seen && !self.shutdown.load(Ordering::Relaxed),
        ).unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.shutdown.load(Ordering::Relaxed) {
            return None;
        }
        let poked = *request != *seen;
        *seen = *request;
        Some(poked)
    }
}

fn hid_backends() -> impl Iterator<Item = crate::backends::BackendId> {
    crate::backends::ADDITIONAL_BACKENDS.into_iter().filter(|backend| {
        !matches!(backend, crate::backends::BackendId::Bluetooth | crate::backends::BackendId::XInput)
    })
}

fn hid_backend_interval_ms(
    backend: crate::backends::BackendId,
    active: bool,
    interval_ms: &impl Fn(Option<u64>) -> u64,
) -> u64 {
    // 只有当前确实接入了该后端物理设备时，才启用被动/快节奏上限（如 2s/10s）；
    // 未接入设备的后端仅按用户刷新周期兜底，配合 WM_DEVICECHANGE 即插即用，避免空机每 2 秒全量扫 HID。
    if active {
        interval_ms(backend.publish_interval_limit_ms())
    } else {
        interval_ms(None)
    }
}

fn due_hid_backends(
    last_run: &BTreeMap<crate::backends::BackendId, std::time::Instant>,
    now: std::time::Instant,
    force_all: bool,
    is_active: impl Fn(crate::backends::BackendId) -> bool,
    interval_ms: impl Fn(Option<u64>) -> u64,
) -> Vec<crate::backends::BackendId> {
    hid_backends()
        .filter(|backend| {
            force_all
                || last_run.get(backend).is_none_or(|last| {
                    let due_ms = hid_backend_interval_ms(*backend, is_active(*backend), &interval_ms);
                    now.saturating_duration_since(*last) >= Duration::from_millis(due_ms)
                })
        })
        .collect()
}

fn next_hid_wait(
    last_run: &BTreeMap<crate::backends::BackendId, std::time::Instant>,
    now: std::time::Instant,
    is_active: impl Fn(crate::backends::BackendId) -> bool,
    interval_ms: impl Fn(Option<u64>) -> u64,
) -> Duration {
    let mut soonest: Option<Duration> = None;
    for backend in hid_backends() {
        let interval = Duration::from_millis(hid_backend_interval_ms(
            backend,
            is_active(backend),
            &interval_ms,
        ));
        let remaining = last_run
            .get(&backend)
            .map_or(Duration::ZERO, |last| {
                interval.saturating_sub(now.saturating_duration_since(*last))
            });
        soonest = Some(soonest.map_or(remaining, |cur| cur.min(remaining)));
    }
    soonest.unwrap_or(Duration::from_secs(1)).max(Duration::from_millis(50))
}

/// 仅当强制刷新、到达完整发现周期或有非活跃后端到期时才执行全量 SetupDi/HID 枚举；
/// 已接入设备的快节奏刷新直接复用缓存目标通知其专属 worker，免去反复打开系统无关 HID 句柄。
fn needs_full_hid_scan(
    force_all: bool,
    due: &[crate::backends::BackendId],
    is_active: impl Fn(crate::backends::BackendId) -> bool,
    last_full_scan: Option<std::time::Instant>,
    now: std::time::Instant,
    full_interval: Duration,
) -> bool {
    force_all
        || last_full_scan.is_none_or(|last| now.saturating_duration_since(last) >= full_interval)
        || due.iter().any(|backend| !is_active(*backend))
}

/// 休眠时缩短轮询间隔，让鼠标移动唤醒后能自动恢复托盘电量。
const WAKE_PROBE_INTERVAL_MS: u64 = 3_000;

fn lock_poke(m: &Mutex<u64>) -> std::sync::MutexGuard<'_, u64> {
    match m.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

/// 取共享状态。**锁中毒也继续用** —— 宁可数据旧一点，也不要整个 UI 停摆。
fn lock_shared(s: &Arc<Mutex<Shared>>) -> std::sync::MutexGuard<'_, Shared> {
    match s.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

/// 主窗口每帧绘制所需的共享状态快照。
///
/// 统一在单次 `lock_shared` 内拷完所需字段并立即释放锁，避免在 `Data` 结构体字面量中
/// 出现多个临时 `MutexGuard` 导致主线程自死锁，也不在绘制期间持锁阻塞后台线程。
struct PaintSnapshot {
    state: Option<proto::State>,
    ident: Option<proto::Identity>,
    link_mode: String,
    cfg: Settings,
    autostart_text: String,
    autostart_on: bool,
    autostart_state: crate::autostart::AutoStartState,
    err_text: String,
    readings: Vec<crate::device::DeviceReading>,
    record: Option<DeviceSnapshot>,
    history: crate::history::HistoryView,
    discovery_pending: bool,
    feedback_unread: usize,
}

fn capture_paint_snapshot(shared: &Arc<Mutex<Shared>>, ui: &mut crate::ui::widget::Ui) -> PaintSnapshot {
    let (
        mut state,
        mut ident,
        mut link_mode,
        cfg,
        autostart_text,
        autostart_on,
        autostart_state,
        mut err_text,
        readings,
        record,
        history,
        discovery_pending,
        feedback_unread,
        basic_busy,
    ) = {
        let mut s = lock_shared(shared);
        if let Some(key) = ui.selected_device.as_ref().and_then(|k| s.key_aliases.get(k)) {
            if s.devices.contains_key(key) {
                ui.selected_device = Some(key.clone());
            }
        }
        let readings = s.readings.clone();
        ui.sync_devices(&readings);
        s.active_key = ui.selected_device.clone();
        s.detail_key = matches!(ui.page, Page::Perf | Page::Light | Page::Keys)
            .then(|| ui.selected_device.clone())
            .flatten();
        let now = std::time::Instant::now();
        for reading in readings.iter().filter(|reading| {
            ui.page == crate::ui::widget::Page::Home
                || ui.selected_device.as_ref() == Some(&reading.key)
        }) {
            record_reading_diagnostic(
                crate::diagnostics::readings::Surface::Main,
                reading,
                s.devices.get(&reading.key),
                &s.cfg,
                true,
                now,
            );
        }
        let record = ui
            .selected_device
            .as_ref()
            .and_then(|k| s.devices.get(k))
            .cloned();
        let history = ui
            .selected_device
            .as_ref()
            .and_then(|key| s.histories.get(key))
            .cloned()
            .unwrap_or_default();
        let basic_busy = record
            .as_ref()
            .and_then(|r| r.basic.as_ref())
            .is_some_and(|basic| s.source_busy.contains(&basic.target.backend));
        (
            s.ui_state(),
            s.ident.clone(),
            s.link_mode.clone(),
            s.cfg.clone(),
            s.autostart_text(),
            s.autostart_on(),
            s.autostart.0,
            s.error_text(),
            readings,
            record,
            history,
            !s.discovery_pending.is_empty(),
            s.feedback_unread,
            basic_busy,
        )
    };
    let selected_present = ui
        .selected_device
        .as_ref()
        .is_some_and(|key| readings.iter().any(|r| &r.key == key));
    if let Some(record) = &record {
        if record.basic.is_some() {
            err_text = if basic_busy {
                crate::tr!("正在写设备 ……").to_string()
            } else {
                String::new()
            };
        }
        state = record.state.clone();
        ident = Some(record.ident.clone());
        link_mode = record
            .link
            .as_ref()
            .map(|l| l.mode.clone())
            .unwrap_or_default();
    } else if selected_present {
        state = None;
        ident = None;
        link_mode.clear();
        err_text.clear();
    }
    PaintSnapshot {
        state,
        ident,
        link_mode,
        cfg,
        autostart_text,
        autostart_on,
        autostart_state,
        err_text,
        readings,
        record,
        history,
        discovery_pending,
        feedback_unread,
    }
}

fn complete_rog_command(
    shared: &Arc<Mutex<Shared>>, cmd: &Cmd, target: Option<&hid::Link>, result: CmdResult,
    read_autostart: impl FnOnce() -> (crate::autostart::AutoStartState, crate::autostart::AutoStartPath),
) {
    let autostart = matches!(cmd, Cmd::AutoStart(_)).then(read_autostart);
    let mut state = lock_shared(shared);
    state.rog_write_active = false;
    if let Some(target) = target {
        for device in state.devices.values_mut() {
            if device.link.as_ref().is_some_and(|link| link.device_key() == target.device_key()) {
                device.state = None;
            }
        }
    }
    if let Some(autostart) = autostart {
        state.autostart = autostart;
    }
    state.results.push_back(result);
    state.want_full = true;
}

// ==================== 界面动作的执行 ====================

/// 等一个后台线程收尾，最多 `budget`。
///
/// 限制退出时等待HID查询和历史文件锁的时间；结束轮询后再保存待写采样。
fn join_bounded(h: std::thread::JoinHandle<()>, budget: Duration) {
    let start = std::time::Instant::now();
    while !h.is_finished() && start.elapsed() < budget {
        std::thread::sleep(Duration::from_millis(20));
    }
    if h.is_finished() {
        let _ = h.join();
    }
}

// ==================== 结果处理 ====================

/// 用户活动触发的补读要不要真的发一次。
///
/// 第一次活动总是触发；之后 `ACTIVITY_MIN_GAP` 内不再重复，免得连点几个
/// 下拉就把设备刷爆。
fn activity_due(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    match last {
        None => true,
        Some(t) => now.saturating_duration_since(t) >= ACTIVITY_MIN_GAP,
    }
}

/// 两次活动补读的最小间隔。
const ACTIVITY_MIN_GAP: std::time::Duration = std::time::Duration::from_secs(10);

/// 这次读取是不是「写命令之前」的旧结果。
///
/// 单独抽出来是因为它只有两个数字，但判错方向会让界面永远显示旧值或永远不刷新。
fn outcome_is_stale(gen_at_read: u64, current: u64) -> bool {
    gen_at_read != current
}

/// 出错时追加一段诊断日志（`<设置目录>/diagnostics.log`）。
fn write_diagnostics(
    status: &str,
    family: &str,
    frames: usize,
    elapsed_ms: u128,
    device: Option<&crate::diagnostics::DeviceInfo>,
) {
    let facts = diagnostic_facts(
        "device_read_failed",
        status,
        family,
        frames,
        elapsed_ms,
        device,
    );
    let _ = crate::diagnostics::append(&crate::diagnostics::log_path(), &facts);
}

fn apply_rog_outcome(outcome: &FetchOutcome, record: &DeviceSnapshot, shared: &mut Shared,
    generation: u64) -> Option<Quick> {
    if outcome_is_stale(generation, shared.write_gen) { return None; }
    let sample = apply_outcome(outcome, shared, generation);
    shared.primary_key = Some(record.reading.key.clone());
    shared.full = record.state.clone();
    shared.ident = Some(record.ident.clone());
    shared.device_family = record.reading.family;
    sample
}

fn apply_outcome(out: &FetchOutcome, s: &mut Shared, gen_at_read: u64) -> Option<Quick> {
    // `elapsed` 为零 = 缓存命中（`SnapshotCache` 的约定）
    let snap = &out.snapshot;
    // 链路模式跟着快照一起更新（`fetch` / `fetch_light` 都会写这个字段）。
    if !snap.link_mode.is_empty() {
        s.link_mode = snap.link_mode.clone();
    }

    if out.frames_read == 0 {
        // 一帧都没读到。区分「休眠」和「真错」靠 failed 里的原因文字。
        let reason = snap
            .failed
            .values()
            .next()
            .cloned()
            .unwrap_or_else(|| crate::tr!("设备暂未响应，请确认接收器已插稳或轻动设备唤醒后再试").to_string());
        // 三态：接收器在、设备不应答 = 休眠（动一下就能唤醒）；接收器都不在 =
        // 真错误（要用户去查线和口）。两件事用一句话说会把人引向错误方向。
        let link = crate::linkstate::classify(0, snap.identity.dongle_sn.as_str());
        s.status = match link {
            crate::linkstate::LinkState::ReceiverOnly => Status::Asleep,
            _ => Status::Error(format!(
                "{}（{reason}）",
                crate::linkstate::describe(link)
            )),
        };
        // 真读不到设备时落一份诊断文本，用户能直接把事实贴过来。
        if matches!(link, crate::linkstate::LinkState::Absent) {
            if let Status::Error(ref text) = s.status {
                let device = s
                    .primary_key
                    .as_ref()
                    .and_then(|key| s.devices.get(key))
                    .map(diagnostic_device);
                write_diagnostics(
                    text,
                    crate::device::family_of(&snap.identity.model_name).noun(),
                    s.frames,
                    s.elapsed_ms,
                    device.as_ref(),
                );
            }
        }
        s.full = None;
        s.quick = None;
        s.last_ok_at = None;
        s.elapsed_ms = 0;
        return None;
    }

    // 读的过程中用户提交了写命令 → 这份结果是写之前的状态，整轮丢弃。
    if outcome_is_stale(gen_at_read, s.write_gen) {
        return None;
    }

    let Some(q) = Quick::from_snapshot(snap) else {
        // 保留上一轮的电量显示（比清成「—」更不吓人），但**不产生新采样**。
        s.frames = out.frames_read;
        s.elapsed_ms = out.elapsed.as_millis();
        s.status = Status::Asleep;
        return None;
    };
    s.quick = Some(q);
    s.last_ok_at = Some(std::time::Instant::now());

    if let Ok(configuration) = snap.configuration() {
        s.device_family = crate::device::family_of(&snap.identity.model_name);
        s.full = Some(configuration.state().clone());
        s.ident = Some(snap.identity.clone());
    }
    if let Some(state) = &mut s.full {
        q.apply_to(state);
    }

    s.frames = out.frames_read;
    s.elapsed_ms = out.elapsed.as_millis();
    s.status = Status::Ok;
    Some(q)
}

/// 命令队列上限。
///
/// 拖滑块时 `Act::CommitSlide` 一次只发一条，但用户可能连点几个下拉、
/// 再按几下「应用」。给到 4 就够覆盖正常手速，又不会在后台卡住时
/// 堆出一长串「等会儿再写」的旧值（那会让松手后的设备慢慢追你早就改掉的数）。
const MAX_PENDING: usize = 4;

/// 把请求排进队列。
///
/// 返回 `false` = **这条命令没进队列**（队列满了）。调用方该把这个告诉用户，
/// 不能像以前那样静默丢掉 —— 用户点了一下却什么都没发生，只会以为是坏的。
///
/// `Status::Busy` 只表示「后台正在写设备」。读快照期间**不再拒绝新命令**：
/// 那时设备是空闲的，命令完全可以排队等这一轮读完。
fn submit(shared: &Arc<Mutex<Shared>>, signal: &Signal, cmd: Cmd) -> bool {
    {
        let mut state = lock_shared(shared);
        if state.store_update_pending { return false; }
        if state.mock_mode {
            apply_mock_cmd(&mut state, &cmd);
            drop(state);
            signal.request_refresh();
            return true;
        }
    }
    if let Some(target) = cmd.basic_target() {
        let backend = target.backend;
        if backend != crate::backends::BackendId::Rog {
            let group = crate::backends::communication_group(target);
            let mut state = lock_shared(shared);
            if state.store_update_pending { return false; }
            let queue = state.source_pending.entry(backend).or_default();
            if queue.len() >= MAX_PENDING { return false; }
            queue.push_back(cmd);
            let generation = state.source_write_gen.entry(backend).or_default();
            *generation = generation.wrapping_add(1);
            let generation = state.source_channel_gen.entry((backend, group)).or_default();
            *generation = generation.wrapping_add(1);
            state.source_busy.insert(backend);
            drop(state);
            signal.request_refresh();
            return true;
        }
    }
    {
        let mut s = lock_shared(shared);
        if s.store_update_pending { return false; }
        if s.pending.len() >= MAX_PENDING {
            return false;
        }
        if !matches!(cmd, Cmd::AutoStart(_)) && cmd.basic_target().is_none()
            && s.active_key.as_ref().and_then(|key| s.devices.get(key)).is_some_and(|record| record.basic.is_some()) {
            return false;
        }
        let target = match cmd.basic_target() {
            Some(target) => s.devices.values().find(|device|
                device.link.as_ref().is_some_and(|link| target.hid().is_ok_and(|i| link.iface.path == i.path)
                    && link.report_id == target.address)).and_then(DeviceSnapshot::command_target),
            None => s.active_key.as_ref().and_then(|key| s.devices.get(key)).and_then(DeviceSnapshot::command_target),
        };
        s.pending.push_back((cmd, target));
        s.status = Status::Busy;
        s.write_gen = s.write_gen.wrapping_add(1);
    }
    signal.request_refresh();
    true
}

// 后台线程做一次读取。
//
// `full == true` 读 17 帧（身份 + 性能 + 灯光 + 按键全都有），
// `false` 只读 3 帧（电量 / 回报率 / 档位）。3 帧约 95 ms，17 帧约 590 ms。
//
// 每次重新 `open_link` 而不长期持有句柄：鼠标休眠/唤醒、接收器重连都会让
// 旧句柄失效，长期持有反而要处理一堆失效重开逻辑。
// ==================== 后台线程执行命令 ====================

// 写设备时 `ops` 的 `keep` / `save` 两个开关。
//
// 抽成常量不是为了省字，是因为 **`keep` 这个名字的正反语义极容易写反**：
// `keep = false` 会走 `ops::cycle` 的步骤 4，**把旧值写回去**。
// ==================== 辅助函数 ====================

/// 自启状态的**短**名（设置页那一行）。
///
/// 不用 `AutoStartState::describe()`：那句最长 23 个汉字，放不下会被截断。
fn auto_state_short(s: crate::autostart::AutoStartState) -> &'static str {
    use crate::autostart::AutoStartState as S;
    match s {
        S::Disabled => crate::tr!("未启用"),
        S::DisabledByUser => crate::tr!("已被用户关闭"),
        S::Enabled => crate::tr!("已启用"),
        S::DisabledByPolicy => crate::tr!("组策略禁止"),
        S::EnabledByPolicy => crate::tr!("组策略启用"),
        S::Unknown => crate::tr!("状态未知"),
    }
}

/// 自启失败/无法生效时给用户的完整解释。
pub(crate) fn autostart_hint(
    requested_on: bool,
    state: crate::autostart::AutoStartState,
    path: crate::autostart::AutoStartPath,
) -> String {
    use crate::autostart::{AutoStartPath as P, AutoStartState as S};

    let where_ = match path {
        P::WinRt => crate::tr!("系统「设置 → 应用 → 启动」"),
        P::Registry => crate::tr!("系统「设置 → 应用 → 启动」或任务管理器「启动」页"),
        P::Unknown => crate::tr!("系统「设置 → 应用 → 启动」"),
    };

    if requested_on {
        match state {
            S::Enabled | S::EnabledByPolicy => {
                crate::trf!("已开启开机自启（{}）。" , crate::i18n::translate(state.describe()))
            }
            S::DisabledByUser => crate::trf!("你在系统设置中关闭过开机自启，软件无法直接替你改回，请前往 {where_} 开启「{WINDOW_TITLE}」。" , WINDOW_TITLE = WINDOW_TITLE, where_ = where_),
            S::DisabledByPolicy => {
                crate::tr!("受系统策略限制，暂无法由应用开启开机自启，如需调整请联系管理员。").to_string()
            }
            S::Disabled => crate::trf!("未能自动开启开机自启，请前往 {where_} 手动开启。" , where_ = where_),
            S::Unknown => crate::trf!("读不到自启状态，请到 {where_} 确认。" , where_ = where_),
        }
    } else {
        match state {
            S::Enabled | S::EnabledByPolicy => {
                crate::trf!(
                    "未能自动关闭开机自启（{}），请前往 {where_} 手动关闭。",
                    crate::i18n::translate(state.describe()),
                    where_ = where_
                )
            }
            _ => crate::trf!(
                "已关闭开机自启（{}）。",
                crate::i18n::translate(state.describe())
            ),
        }
    }
}

// 托盘悬停提示（多行）：鼠标名称 / 连接方式 / 电量 / 当前 DPI 与档位。

/// 从输入框读一个十进制/十六进制整数。
///
/// 空白返回 `None`（调用方据此保留原值，而不是当成 0）。
fn parse_num(s: &str) -> Option<i64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return i64::from_str_radix(hex, 16).ok();
    }
    t.parse::<i64>().ok()
}

// 解析按键页的目标值。
//
// **裸写的数字一律当十六进制**，和 CLI 的 `setbutton <slot> <dstHex>` 一致。
// 这里不能复用 [`parse_num`]：那个把裸数字当十进制（DPI 需要那样），
// 于是 `01F0` 会解析失败 —— 用户照着提示输，程序却说输入框是空的。

/// 解析用户输入的颜色。允许 `ff1929` / `#ff1929` / `FF1929`。
fn parse_color(s: &str) -> Result<Option<[u8; 3]>, String> {
    let t = s.trim().trim_start_matches('#');
    if t.is_empty() {
        return Ok(None);
    }
    crate::backup::parse_rgb(t).map(Some)
}

/// 二次确认框。返回 `true` = 用户点了「是」。
///
/// 按钮组合 `MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2`：
/// 默认按钮放在**第二个**（否）—— 用户手快按回车时不会误把按键绑成「无功能」。
fn ask_confirm(title: &str, text: &str) -> bool {
    ask_confirm_owned(std::ptr::null_mut(), title, text)
}

fn ask_confirm_owned(hwnd: win32::Handle, title: &str, text: &str) -> bool {
    const MB_YESNO: u32 = 0x0000_0004;
    const MB_ICONWARNING: u32 = 0x0000_0030;
    const MB_DEFBUTTON2: u32 = 0x0000_0100;
    const IDYES: i32 = 6;

    let t = crate::win32::to_wide(text);
    let c = crate::win32::to_wide(title);
    let r = unsafe {
        crate::win32::MessageBoxW(
            hwnd,
            t.as_ptr(),
            c.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    r == IDYES
}

// ==================== 入口 ====================

/// 启动 GUI。返回时进程就要退出了。
pub fn run(
    start_hidden: bool,
    after_update: bool,
    start_update: bool,
    open_feedback: Option<u64>,
) -> Result<(), String> {
    crate::diagnostics::install_panic_hook(APP_VERSION);
    let cfg = settings::load();
    crate::i18n::apply(cfg.language);
    nwg::init().map_err(|e| crate::trf!("界面框架初始化失败：{e}", e = e))?;
    Settings::write_default_if_missing();
    // 盘上写的配色和界面默认值必须一开始就一致，否则首帧是浅色、
    // 用户一拖窗口就变成深色。`system` 在这里按系统深浅色换算成具体配色。
    let mode = crate::ui::theme::resolve(&cfg.theme);

    // 缩放比要自己算：nwg 没开 `high-dpi` feature 时 `scale_factor()` 恒返 1.0，
    // 传给 `CreateWindowExW` 的尺寸就是物理像素。叠加用户界面缩放档位。
    crate::ui::frame::set_ui_scale_pct(cfg.ui_scale);
    let scale = crate::ui::frame::effective_scale(cfg.ui_scale);

    // 灯光页要显示「有没有 HID LampArray 设备」。枚举 HID 要几十毫秒，
    // 绝不能落在第一次 WM_PAINT 里，所以在这里（消息循环之前）先探一次。
    crate::dynlight::init();

    // ── 主窗口 ──────────────────────────────────────────────
    let mut window = nwg::Window::default();
    nwg::Window::builder()
        .title(crate::mock::window_title())
        .size(((WIN_W * scale) as i32, (WIN_H * scale) as i32))
        .center(true)
        // **先隐藏**：全部初始化（读设置/托盘图标/字体/画布/后台线程）都在主线程
        // 同步做完才开消息循环，这期间窗口若可见就是"显示着但不响应"，
        // Explorer 会把鼠标转成转圈。`MAIN_WINDOW` = WS_OVERLAPPEDWINDOW **但不含 WS_VISIBLE**，
        // 初始化完、dispatch 前再 ShowWindow。
        .flags(nwg::WindowFlags::MAIN_WINDOW)
        .build(&mut window)
        .map_err(|e| crate::trf!("无法创建应用主窗口：{e}", e = e))?;

    let hwnd = window
        .handle
        .hwnd()
        .ok_or_else(|| crate::tr!("主窗口未就绪").to_string())?
        as crate::win32::Handle;

    // 深色标题栏要和界面配色一起决定，否则浅色界面配深色标题栏很割裂。
    crate::dwm::set_dark_titlebar(hwnd, mode == crate::ui::theme::Mode::Dark);

    // alt+tab / 任务栏取的是窗口图标，窗口不显式设置就是一块空白。
    crate::win32::set_window_icon(
        hwnd,
        crate::win32::load_app_icon(32),
        crate::win32::load_app_icon(16),
    );

    // ── 去掉系统标题栏 ──────────────────────────────────────
    //
    // 顺序是**承重的**，不能调换：
    //   ① 先挂子类拦 `WM_NCCALCSIZE` / `WM_GETMINMAXINFO`；
    //   ② 再改窗口样式（`go_frameless` 内部的 `SWP_FRAMECHANGED` 会立刻触发
    //      一次非客户区重算，没挂子类的话那一次会按旧样式算出带标题栏的客户区，
    //      内容区一启动就少 39 像素高）；
    //   ③ 最后按「窗口比客户区多出来的部分」把窗口补到正好 1100×740。
    //
    // 为什么不是 `WS_POPUP` 重建窗口：那会连 `WS_THICKFRAME` 一起丢掉，
    // 边缘缩放、Aero Snap、最大化动画、任务栏右键菜单全要自己实现。
    // 只拿掉 caption、保留 thickframe，这些系统行为一个都不丢。
    let raw_handler = {
        const ID_NCCALCSIZE: usize = 0x10001;
        const ID_MINMAXINFO: usize = 0x10002;
        const ID_NCACTIVATE: usize = 0x10003;
        const ID_NCPAINT: usize = 0x10004;
        // handler_id 必须 > 0xFFFF，否则 nwg 直接 panic（那是它自己保留的区间）
        let nccalcs =
            nwg::bind_raw_event_handler(&window.handle, ID_NCCALCSIZE, |_h, msg, wp, _lp| {
                const WM_NCCALCSIZE: u32 = 0x0083;
                if msg == WM_NCCALCSIZE {
                    // 返回 0 = 客户区铺满整个窗口矩形，标题栏视觉上消失，
                    // 但 DWM 的圆角/投影/动画照旧
                    return crate::ui::frame::on_nccalcsize(wp);
                }
                None
            })
            .map_err(|e| crate::trf!("窗口布局组件初始化失败：{e}", e = e))?;

        let minmax =
            nwg::bind_raw_event_handler(&window.handle, ID_MINMAXINFO, |h, msg, _wp, lp| {
                const WM_GETMINMAXINFO: u32 = 0x0024;
                if msg == WM_GETMINMAXINFO {
                    // nwg 的 `h` 是 winapi 的 `HWND`，我们自己的签名用 `*mut c_void`
                    // —— 两者都是指针，`as` 转一下就对了。
                    crate::ui::frame::on_getminmaxinfo(h as crate::win32::Handle, lp);
                }
                None
            })
            .map_err(|e| crate::trf!("窗口尺寸调整初始化失败：{e}", e = e))?;

        let ncact =
            nwg::bind_raw_event_handler(&window.handle, ID_NCACTIVATE, |_h, msg, _wp, _lp| {
                const WM_NCACTIVATE: u32 = 0x0086;
                if msg == WM_NCACTIVATE {
                    // 返回 Some(1) 阻止 DefWindowProcW 绘制系统默认非客户区（经典蓝条标题栏）
                    return Some(1);
                }
                None
            })
            .map_err(|e| crate::trf!("窗口激活处理初始化失败：{e}", e = e))?;

        let ncpaint =
            nwg::bind_raw_event_handler(&window.handle, ID_NCPAINT, |_h, msg, _wp, _lp| {
                const WM_NCPAINT: u32 = 0x0085;
                if msg == WM_NCPAINT {
                    // 返回 Some(0) 阻止系统绘制默认外边框
                    return Some(0);
                }
                None
            })
            .map_err(|e| crate::trf!("窗口边框绘制初始化失败：{e}", e = e))?;

        (nccalcs, minmax, ncact, ncpaint)
    };
    let (_raw_nccalcs, _raw_minmax, _raw_ncact, _raw_ncpaint) = raw_handler;

    crate::ui::frame::go_frameless(hwnd);
    // 客户区要从 1100×740 起算。改样式之后客户区已经变成「整个窗口」，
    // 所以这一步是把窗口本身收到「客户区正好 1100×740」（高缩放档位下自动钳制在工作区内）。
    crate::ui::frame::fit_main_client_size(hwnd, WIN_W, WIN_H, scale);
    // 无边框窗口默认是直角硬边，开系统原生圆角让它和桌面柔和衔接（#5）。
    // Win10 等老系统上这一步静默失败，退回直角，属于正常降级。
    crate::dwm::set_round_corners(hwnd);

    // ── 托盘 ────────────────────────────────────────────────
    // parent 必须是 MessageWindow
    let mut msg_window = nwg::MessageWindow::default();
    nwg::MessageWindow::builder()
        .build(&mut msg_window)
        .map_err(|e| crate::trf!("后台消息窗口创建失败：{e}", e = e))?;

    let mut menu = nwg::Menu::default();
    nwg::Menu::builder()
        .popup(true)
        .parent(&msg_window)
        .build(&mut menu)
        .map_err(|e| crate::trf!("系统托盘菜单创建失败：{e}", e = e))?;

    let mut mi_home = nwg::MenuItem::default();
    nwg::MenuItem::builder()
        .text(crate::ui::feedback::text("打开主页", "Open home"))
        .parent(&menu).build(&mut mi_home)
        .map_err(|e| crate::trf!("托盘菜单项初始化失败：{e}", e = e))?;
    let mut mi_quit = nwg::MenuItem::default();
    nwg::MenuItem::builder()
        .text(crate::tr!("退出"))
        .parent(&menu)
        .build(&mut mi_quit)
        .map_err(|e| crate::trf!("托盘菜单项初始化失败：{e}", e = e))?;

    // 托盘图标自己管（见 `TrayCtl` 注释：nwg 不暴露 guidItem，做不到跨版本固定）。
    // 图标在消息循环起来之后再添加 —— 那时 `msg_window` 才能收回调消息。
    //
    // 用 `Arc` 包一层：主窗口处理器（要建 `UiEnv`，里面借 `&TrayCtl`）和托盘
    // 回调处理器（要处理 explorer 重启后的 `TaskbarCreated`）都得拿到它。
    let tray = std::rc::Rc::new(TrayCtl::new(
        msg_window.handle.hwnd().unwrap_or(std::ptr::null_mut()) as win32::Handle
    ));
    let tray_exit = std::rc::Rc::clone(&tray);
    tray.sync(&[], &cfg);
    let message_hwnd = msg_window.handle.hwnd().unwrap_or(std::ptr::null_mut()) as win32::Handle;
    let taskbar_widget = Rc::new(crate::taskbar_widget::TaskbarWidget::new(
        message_hwnd,
        TASKBAR_CALLBACK_MSG,
    ));
    taskbar_widget.sync(
        cfg.taskbar_widget_enabled,
        None,
        crate::autostart::system_uses_light_theme(),
        cfg.taskbar_widget_position,
        &cfg.taskbar_widget_monitor,
    );

    let mut notice = nwg::Notice::default();
    nwg::Notice::builder()
        .parent(&window)
        .build(&mut notice)
        .map_err(|e| crate::trf!("界面消息通道创建失败：{e}", e = e))?;

    // ── 共享状态 ────────────────────────────────────────────
    let shared = Arc::new(Mutex::new(Shared::new(cfg.clone())));
    if let Some(readings) = crate::mock::readings() {
        lock_shared(&shared).replace_mock_readings(readings);
    }
    let signal = Arc::new(Signal::new(cfg.refresh_interval_sec));
    crate::notifications::init_portable_identity();
    let store_updates = Rc::new(StoreUpdates::new(hwnd));
    let initial_feedback_open =
        open_feedback.or_else(|| store_updates.controller.consume_pending_action());
    let pending_feedback_open = Rc::new(Cell::new(initial_feedback_open));
    if start_update {
        store_updates.controller.request_update();
    }
    let sender = notice.sender();
    if initial_feedback_open.is_some() {
        sender.notice();
    }
    let audio = crate::audio::Controls::new(move || sender.notice());
    let popup = Rc::new(crate::ui::tray_popup::Popup::new(sender, audio.clone())?);
    let name_dialog = crate::ui::device_name::Dialog::new(&window, sender)?;
    let capture_signal = Arc::clone(&signal);
    let feedback_shared = Arc::clone(&shared);
    let feedback_dialog = Rc::new(crate::ui::feedback::Dialog::new(
        &window,
        sender,
        move || capture_signal.request_refresh(),
        Some(Box::new(move || feedback_candidates(&lock_shared(&feedback_shared)))),
    )?);

    {
        let shared_a = Arc::clone(&shared);
        std::thread::spawn(move || {
            let st = crate::autostart::state();
            let unread = crate::feedback::client::unread_reply_count();
            {
                let mut s = lock_shared(&shared_a);
                s.autostart = st;
                s.feedback_unread = unread;
            }
            sender.notice();
        });
    }

    // ── 内容区 ──────────────────────────────────────────────
    //
    // 整个客户区交给 canvas。`damage` 只是「有东西变了，快重画」，
    // 真正的绘制由注册进去的 painter 在 `WM_PAINT` 里跑。
    let sender_d = sender;
    let damage: Rc<dyn Fn()> = Rc::new(move || sender_d.notice());
    let (cw, ch) = window.size();
    let canvas = Canvas::create(hwnd, 0, 0, cw as i32, ch as i32, scale, damage)
        .map_err(|e| crate::trf!("窗口显示画布创建失败：{e}", e = e))?;
    // 句柄先留一份：`canvas` 后面会被 move 进事件闭包，但「显示窗口前先画
    // 首帧」那一步在闭包外，只能靠这个裸句柄。
    let canvas_hwnd = canvas.hwnd();
    // 首帧就带上配色：`Ui::default()` 里是 Light，盘上可能是 Dark/system。
    let theme_pref = match crate::ui::theme::normalize_pref(&cfg.theme) {
        crate::ui::theme::PREF_LIGHT => 1u8,
        crate::ui::theme::PREF_DARK => 2,
        _ => 0,
    };
    canvas.with_ui_mut(|u| {
        u.mode = mode;
        u.theme_pref = theme_pref;
        if after_update {
            u.open_after_update();
        } else if !start_hidden && !cfg.onboarding_completed && !crate::mock::enabled() {
            u.show_onboarding_dialog = true;
            u.onboarding = crate::ui::widget::OnboardingDraft::default();
        }
    });

    {
        let shared_p = Arc::clone(&shared);
        let audio_p = audio.clone();
        let store_p = Rc::clone(&store_updates);
        canvas.set_painter(Box::new(move |inner, fonts, ui, args| {
            // 只在单次锁里拷完本帧快照，**不在锁里画**，也不在 `Data` 构造中重复取锁。
            let theme = *ui.mode.theme();
            let snapshot = capture_paint_snapshot(&shared_p, ui);
            let selected = ui
                .selected_device
                .as_ref()
                .and_then(|key| snapshot.readings.iter().find(|r| &r.key == key));
            let audio = audio_p.snapshot();
            let data = crate::ui::viewdata::Data {
                discovery_pending: snapshot.discovery_pending,
                selected,
                state: snapshot.state.as_ref(),
                ident: snapshot.ident.as_ref(),
                link_mode: &snapshot.link_mode,
                // 常驻错误文字（读不到设备的原因 / 正在写设备）。
                // 瞬时提示走 `ui.status`，由 `pages::draw_toast` 优先显示。
                status: snapshot.err_text,
                plot: snapshot.history.plot.as_deref(),
                estimate: &snapshot.history.estimate,
                rows: snapshot.history.rows,
                cfg: &snapshot.cfg,
                autostart_text: &snapshot.autostart_text,
                autostart_on: snapshot.autostart_on,
                autostart_state: snapshot.autostart_state,
                native_notifications_supported: crate::notifications::supported(),
                version: APP_VERSION,
                readings: &snapshot.readings,
                audio: &audio,
                basic: snapshot.record.as_ref().and_then(|record| record.basic.as_ref()),
                store: store_p.view(),
                feedback_unread: snapshot.feedback_unread,
                taskbar_monitors: crate::taskbar_widget::available_secondary_monitors(),
            };
            canvas::draw_frame(inner, fonts, ui, args, &theme, &data)
        }));
    }

    let history_thread = {
        let shared_c = Arc::clone(&shared);
        let signal_c = Arc::clone(&signal);
        let sender_c = sender;
        std::thread::spawn(move || {
            let gate = lock_shared(&shared_c).history_gate.clone();
            let mut cached: crate::history::DeviceHistoryFile = Default::default();
            let mut plotted: crate::history::DeviceRows = Default::default();
            let mut plots: BTreeMap<String, Arc<crate::chart::Plot>> = Default::default();
            let mut loaded_epoch = None;
            let mut reload_at = std::time::Instant::now();
            let mut last_enabled = true;
            while !signal_c.shutdown.load(Ordering::Relaxed) {
                let mut notify_ui = false;
                {
                    let _guard = gate.lock().unwrap_or_else(|e| e.into_inner());
                    let enabled = lock_shared(&shared_c).cfg.battery_history_enabled;
                    if !enabled {
                        if last_enabled {
                            cached = Default::default();
                            plotted.clear();
                            plots.clear();
                            loaded_epoch = None;
                            let mut s = lock_shared(&shared_c);
                            s.histories.clear();
                            let _ = s.history_tracker.take_pending();
                            notify_ui = true;
                        }
                        last_enabled = false;
                    } else {
                        if !last_enabled {
                            loaded_epoch = None;
                            last_enabled = true;
                        }
                        let (samples, aliases, aliases_changed, owner, epoch, keys) = {
                            let mut s = lock_shared(&shared_c);
                            s.observe_history();
                            let (samples, pending_aliases) = s.history_tracker.take_pending();
                            let aliases_changed = !pending_aliases.is_empty();
                            let mut aliases: Vec<_> = s.key_aliases.iter().map(|(old,new)| (old.clone(),new.clone())).collect();
                            aliases.extend(pending_aliases);
                            // Legacy files had no key and only sampled the primary
                            // ROG mouse. Do not assign them when ownership is ambiguous.
                            let owner = legacy_rog_history_owner(&s.devices);
                            (samples, aliases, aliases_changed, owner, s.history_epoch,
                                s.devices.keys().cloned().collect::<Vec<_>>())
                        };
                        let reloading = loaded_epoch != Some(epoch) || reload_at.elapsed() >= Duration::from_secs(30);
                        let result = if !samples.is_empty() || aliases_changed
                            || (reloading && !aliases.is_empty())
                            || (owner.is_some() && !cached.legacy.is_empty()) {
                            Some(crate::history::update_device_history(&samples, &aliases, owner.as_deref()))
                        } else if reloading { Some(crate::history::load_device_history()) } else { None };
                        if let Some(result) = result {
                            match result {
                                Ok(file) => {
                                    cached = file;
                                    loaded_epoch = Some(epoch);
                                    reload_at = std::time::Instant::now();
                                    notify_ui = true;
                                }
                                Err(error) => {
                                    crate::diagnostics::event_once("history_update_failed", &error);
                                    lock_shared(&shared_c).history_tracker.retry(samples, aliases);
                                }
                            }
                        }
                        if loaded_epoch == Some(epoch) {
                            let mut views = BTreeMap::new();
                            for key in keys {
                                let rows = cached.devices.get(&key).map(Vec::as_slice).unwrap_or(&[]);
                                if plotted.get(&key).map(Vec::as_slice) != Some(rows) {
                                    plots.insert(key.clone(), Arc::new(crate::chart::build(rows)));
                                    plotted.insert(key.clone(), rows.to_vec());
                                    notify_ui = true;
                                }
                                views.insert(key.clone(), crate::history::HistoryView {
                                    plot: plots.get(&key).cloned(), rows: rows.len(),
                                    estimate: Default::default(),
                                });
                            }
                            let mut s = lock_shared(&shared_c);
                            if s.history_epoch == epoch {
                                let now = snapshot::now_unix() as i64;
                                for (key, view) in &mut views {
                                    let rows = cached.devices.get(key).map(Vec::as_slice).unwrap_or(&[]);
                                    view.estimate = s.history_tracker.estimate(key, rows, now);
                                }
                                let changed = s.histories.len() != views.len()
                                    || s.histories.iter().zip(views.iter()).any(|((ka, va), (kb, vb))| {
                                        ka != kb
                                            || va.rows != vb.rows
                                            || va.estimate.known != vb.estimate.known
                                            || va.estimate.text != vb.estimate.text
                                            || va.estimate.samples != vb.estimate.samples
                                            || va.estimate.stale_seconds != vb.estimate.stale_seconds
                                            || va.estimate.approximate != vb.estimate.approximate
                                            || va.plot.as_ref().map(|p| p.revision) != vb.plot.as_ref().map(|p| p.revision)
                                    });
                                if changed {
                                    s.histories = views;
                                    notify_ui = true;
                                }
                            }
                        }
                    }
                }
                if notify_ui {
                    sender_c.notice();
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        })
    };

    // 蓝牙与 XInput 保留独立线程互不阻塞；其余 72 个 HID 后端合并为 1 条统一发现线程，
    // 仅对当前实际插着物理设备的后端按需启停 `device-reader` 读写线程，消除空转常驻线程开销。
    let mut additional_threads: Vec<std::thread::JoinHandle<()>> = [
        crate::backends::BackendId::Bluetooth,
        crate::backends::BackendId::XInput,
    ]
    .into_iter()
    .map(|backend| {
        let shared_t = Arc::clone(&shared);
        let signal_t = Arc::clone(&signal);
        let sender_t = sender;
        std::thread::spawn(move || {
            if crate::mock::enabled() { return; }
            let mut seen = 0;
            let mut had_targets = false;
            loop {
                // 未接入 XInput 手柄时退回 10s 兜底（热插拔仍由 WM_DEVICECHANGE 即时唤醒），
                // 避免无手柄机器每 2 秒空轮询并唤醒主界面线程。
                let limit = if backend == crate::backends::BackendId::XInput && !had_targets {
                    Some(10_000)
                } else {
                    backend.publish_interval_limit_ms()
                };
                let wait = Duration::from_millis(signal_t.work_interval_ms(limit));
                let Some(poked) = signal_t.wait_until_poked_or_timeout(&mut seen, wait) else {
                    break;
                };
                let generation = *lock_shared(&shared_t).source_write_gen.get(&backend).unwrap_or(&0);
                let poll = crate::backends::poll_backend(backend, false).unwrap_or_default();
                let has_targets = !poll.snapshots.is_empty();
                let mut state = lock_shared(&shared_t);
                let pending_removed = state.discovery_pending.remove(&backend);
                state.publish_additional(backend, poll, generation, seen);
                let mut saved_keys = false;
                if state.device_keys_dirty {
                    if settings::save(&state.cfg).is_ok() {
                        state.device_keys_dirty = false;
                        saved_keys = true;
                    } else {
                        tray_log("device identity preferences save failed");
                    }
                }
                drop(state);
                if poked || had_targets || has_targets || pending_removed || saved_keys {
                    sender_t.notice();
                }
                had_targets = has_targets;
            }
        })
    })
    .collect();

    {
        let shared_t = Arc::clone(&shared);
        let signal_t = Arc::clone(&signal);
        let sender_t = sender;
        let hid_thread = std::thread::Builder::new()
            .name("hid-discovery".into())
            .spawn(move || {
                if crate::mock::enabled() { return; }
                let mut seen = 0;
                let mut workers: BTreeMap<crate::backends::BackendId, device_workers::Workers> =
                    BTreeMap::new();
                let mut cached_scans: BTreeMap<crate::backends::BackendId, crate::backends::BackendScan> =
                    BTreeMap::new();
                let mut last_run: BTreeMap<crate::backends::BackendId, std::time::Instant> =
                    BTreeMap::new();
                let mut last_full_scan: Option<std::time::Instant> = None;
                let mut force_all = true;
                loop {
                    if signal_t.shutdown.load(Ordering::Relaxed) { break; }
                    let now = std::time::Instant::now();
                    let due = due_hid_backends(
                        &last_run,
                        now,
                        force_all,
                        |backend| workers.contains_key(&backend),
                        |limit| signal_t.work_interval_ms(limit),
                    );
                    let full_interval = Duration::from_millis(signal_t.work_interval_ms(None));
                    let run_full_scan = !due.is_empty()
                        && needs_full_hid_scan(
                            force_all,
                            &due,
                            |backend| workers.contains_key(&backend),
                            last_full_scan,
                            now,
                            full_interval,
                        );
                    let was_forced = force_all;
                    force_all = false;
                    if !due.is_empty() {
                        if run_full_scan {
                            let pass = crate::backends::HidDiscoveryPass::scan();
                            let pass_time = std::time::Instant::now();
                            last_full_scan = Some(pass_time);
                            let mut notify_ui = was_forced;
                            for backend in due {
                                last_run.insert(backend, pass_time);
                                let scan_result = match &pass {
                                    Ok(shared_pass) => shared_pass.discover(backend),
                                    Err(error) => Err(error.clone()),
                                };
                                match scan_result {
                                    Ok(scan) => {
                                        let had_cached = cached_scans.contains_key(&backend);
                                        if scan.targets.is_empty() {
                                            cached_scans.remove(&backend);
                                        } else {
                                            cached_scans.insert(backend, scan.clone());
                                        }
                                        {
                                            let mut state = lock_shared(&shared_t);
                                            if state.discovery_pending.remove(&backend) {
                                                notify_ui = true;
                                            }
                                            if scan.targets.is_empty() {
                                                if state.source_discoveries.remove(&backend).is_some() {
                                                    notify_ui = true;
                                                }
                                            } else {
                                                state.source_discoveries.insert(backend, scan.clone());
                                                notify_ui = true;
                                            }
                                            state.source_completed.retain(|(source, group), _| {
                                                *source != backend
                                                    || scan.targets.iter().any(|target| {
                                                        crate::backends::communication_group(target)
                                                            == *group
                                                    })
                                            });
                                            merge_additional_update(
                                                &mut state,
                                                backend,
                                                scan.presence.clone(),
                                                std::time::Instant::now(),
                                                Publication::Presence,
                                            );
                                            device_workers::cancel_missing_commands(
                                                &mut state,
                                                backend,
                                                &scan.targets,
                                            );
                                            if scan.targets.is_empty() {
                                                state.complete_refresh(backend, seen);
                                            }
                                        }
                                        if !scan.targets.is_empty() || workers.contains_key(&backend) {
                                            workers.entry(backend).or_default().update(
                                                backend, &scan, seen, &shared_t, &signal_t, sender_t,
                                            );
                                        }
                                        if had_cached && scan.targets.is_empty() {
                                            workers.remove(&backend);
                                            notify_ui = true;
                                        }
                                    }
                                    Err(error) => {
                                        crate::diagnostics::event_once("device_discovery_failed", &error);
                                        cached_scans.remove(&backend);
                                        workers.remove(&backend);
                                        let mut state = lock_shared(&shared_t);
                                        state.discovery_pending.remove(&backend);
                                        merge_additional(&mut state, backend, Default::default());
                                        state.complete_refresh(backend, seen);
                                        notify_ui = true;
                                    }
                                }
                            }
                            {
                                let mut state = lock_shared(&shared_t);
                                if state.device_keys_dirty {
                                    if settings::save(&state.cfg).is_ok() {
                                        state.device_keys_dirty = false;
                                        notify_ui = true;
                                    } else {
                                        tray_log("device identity preferences save failed");
                                    }
                                }
                            }
                            if notify_ui {
                                sender_t.notice();
                            }
                        } else {
                            // 仅已连接设备的快节奏心跳：直接复用缓存目标唤醒专属 worker，
                            // 不触发系统全量 HID 枚举，大幅降低后台 I/O 与 CPU 占用。
                            let tick_time = std::time::Instant::now();
                            for backend in due {
                                last_run.insert(backend, tick_time);
                                if let Some(scan) = cached_scans.get(&backend) {
                                    workers.entry(backend).or_default().update(
                                        backend, scan, seen, &shared_t, &signal_t, sender_t,
                                    );
                                }
                            }
                        }
                    }
                    let wait = next_hid_wait(
                        &last_run,
                        std::time::Instant::now(),
                        |backend| workers.contains_key(&backend),
                        |limit| signal_t.work_interval_ms(limit),
                    );
                    match signal_t.wait_until_poked_or_timeout(&mut seen, wait) {
                        Some(poked) => {
                            if poked {
                                force_all = true;
                            }
                        }
                        None => break,
                    }
                }
            })
            .expect("spawn hid-discovery thread");
        additional_threads.push(hid_thread);
    }

    // ── 主刷新线程 ──────────────────────────────────────────
    let refresh_thread = {
        let shared_t = Arc::clone(&shared);
        let signal_t = Arc::clone(&signal);
        let sender_t = sender;
        std::thread::spawn(move || {
            let mut seen = 0u64;
            if crate::mock::enabled() {
                while signal_t.wait_for_work(&mut seen) {
                    let readings = crate::mock::readings().unwrap_or_default();
                    let mut state = lock_shared(&shared_t);
                    state.replace_mock_readings(readings);
                    state.want_full = false;
                    state.status = Status::Ok;
                    state.frames = 0;
                    state.elapsed_ms = 0;
                    drop(state);
                    sender_t.notice();
                }
                return;
            }
            loop {
                if !signal_t.wait_for_work(&mut seen) {
                    return;
                }

                // ① 把队列里的写命令**全部**执行掉，一条一轮。
                //
                // 以前每轮只取一条，并且取的是单个 `Option`，所以第二条
                // 要么被丢掉要么等一整轮（读完 17 帧 590~1000ms）。
                // 现在按顺序排空：用户连点两个下拉，两条都会落地，
                // 而且后一条能正确覆盖前一条。
                //
                // 循环上限 `MAX_PENDING` 再多给几条余量：`drain` 期间
                // 界面线程可能又塞进新的（那是好事，说明用户还在操作），
                // 但不能让这个 loop 无限跑下去、把读取饿死。
                let mut ran = 0usize;
                loop {
                    let cmd = {
                        let mut state = lock_shared(&shared_t);
                        let command = state.pending.pop_front();
                        state.rog_write_active = command.is_some();
                        command
                    };
                    let Some((cmd, target)) = cmd else { break };
                    let res = match &cmd {
                        Cmd::Backup(_) | Cmd::Restore(_) => run_file_cmd(&cmd, target.as_ref()),
                        _ => run_cmd(&cmd, target.as_ref()),
                    };
                    complete_rog_command(&shared_t, &cmd, target.as_ref().map(|target| &target.link), res, crate::autostart::state);
                    sender_t.notice();
                    ran += 1;
                    if ran >= MAX_PENDING * 2 {
                        break;
                    }
                }

                // 队列空了才把 Busy 放下 —— 否则界面会闪一下「空闲」，
                // 下一轮又变回「正在写设备」。
                {
                    let mut s = lock_shared(&shared_t);
                    if s.pending.is_empty() && matches!(s.status, Status::Busy) {
                        s.status = Status::Ok;
                    }
                }

                let (full, gen_at_read) = {
                    let mut s = lock_shared(&shared_t);
                    let full = s.want_full;
                    s.want_full = false;
                    (full, s.write_gen)
                };
                rog_refresh::run(&shared_t, full, gen_at_read, sender_t);
                lock_shared(&shared_t).complete_rog_refresh(gen_at_read, seen);

                let wake_probe = {
                    let s = lock_shared(&shared_t);
                    matches!(s.status, Status::Asleep)
                };
                signal_t.set_wake_probe(wake_probe);

                sender_t.notice();
            }
        })
    };

    // ── 事件处理 ────────────────────────────────────────────
    //
    // 闭包是 `Fn`，所以所有可变状态都要放进 `Cell` / `RefCell`。
    // 多图标集合的签名：变了才重建，否则每拍都要重画 N 张图标。

    let h_mi_quit = mi_quit.handle;
    let h_mi_home = mi_home.handle;

    let shared_e = Arc::clone(&shared);
    let signal_e = Arc::clone(&signal);
    let canvas_e = canvas.clone();
    let canvas_tray = canvas.clone();
    let canvas_menu = canvas.clone();
    let popup_events = Rc::clone(&popup);
    let popup_tray = Rc::clone(&popup);

    // explorer 重启后系统广播这条消息，收到要把托盘图标重新加回去。
    // 消息号要在主处理器 move 走 `tray` 之前先备好一份 Rc。
    let taskbar_created = crate::win32::register_window_message("TaskbarCreated");
    let tray_tb = std::rc::Rc::clone(&tray);

    let canvas_min = canvas_e.clone();
    let shared_language = Arc::clone(&shared);
    let audio_min = audio.clone();
    let tray_broadcast = std::rc::Rc::clone(&tray_tb);
    let taskbar_broadcast = Rc::clone(&taskbar_widget);
    let store_min = Rc::clone(&store_updates);
    let signal_min = Arc::clone(&signal);
    let store_e = Rc::clone(&store_updates);
    let pending_feedback_open_min = Rc::clone(&pending_feedback_open);
    let pending_feedback_open_e = Rc::clone(&pending_feedback_open);
    let sender_min = sender;
    let feedback_next_poll = Cell::new(
        std::time::Instant::now() + std::time::Duration::from_secs(30),
    );
    let feedback_poll_in_flight = Arc::new(AtomicBool::new(false));
    let session_ending = Rc::new(Cell::new(false));
    let session_ending_min = Rc::clone(&session_ending);
    let session_ending_e = Rc::clone(&session_ending);
    let store_fast_timer = Cell::new(false);
    const STORE_TIMER: usize = 90;
    // 第二个参数是**处理器 id**（nwg 要求 > 0xFFFF），要过滤的消息在回调里判。
    let min_handler =
        nwg::bind_raw_event_handler(&window.handle, 0x10006, move |_h, msg, wp, _lp| {
            if msg == 0x0011 {
                session_ending_min.set(true);
                lock_shared(&shared_language).store_update_pending = true;
                return Some(1);
            }
            if msg == 0x0016 {
                if wp != 0 {
                    signal_min.request_quit();
                    nwg::stop_thread_dispatch();
                } else {
                    session_ending_min.set(false);
                    if !store_min.busy() {
                        lock_shared(&shared_language).store_update_pending = false;
                    }
                }
                return Some(0);
            }
            if msg == 0x0219 && matches!(wp, 0x0007 | 0x8000 | 0x8004) {
                // USB/HID 外设热插拔时立即节流触发发现扫描，无需平时高频全量扫 HID。
                signal_min.note_device_change();
                return None;
            }
            if msg == crate::store::WM_STORE_ACTION {
                // 通知按钮通过内部协议投递动作，全程在后台执行，绝不强行弹出主窗口；
                // STORE_ACTION_WAKE 仅唤醒统一持久化消费入口，避免双路重复触发。
                if wp == crate::store::STORE_ACTION_UPDATE_NOW {
                    store_min.controller.request_update();
                } else if wp == crate::store::STORE_ACTION_DISMISS {
                    store_min.controller.dismiss();
                } else if wp == crate::store::STORE_ACTION_WAKE {
                    if let Some(number) = store_min.controller.consume_pending_action() {
                        pending_feedback_open_min.set(Some(number));
                        sender_min.notice();
                    }
                }
                if store_min.polling() && !store_fast_timer.replace(true) {
                    unsafe { win32::SetTimer(hwnd, STORE_TIMER, 200, 0); }
                }
                canvas_min.invalidate();
                return Some(0);
            }
            if msg == crate::store::WM_FEEDBACK_OPEN {
                if wp > 0 {
                    pending_feedback_open_min.set(Some(wp as u64));
                    sender_min.notice();
                }
                return Some(0);
            }
            if msg == 0x0113 && wp == STORE_TIMER {
                if !session_ending_min.get() {
                    // 按需低频检查未关闭反馈的新开发者回复：启动后 30 秒首查，此后每 45 分钟查一次；
                    // 本地无未关闭反馈时 poll_unread_replies 直接零流量返回。
                    let now = std::time::Instant::now();
                    if !crate::mock::enabled()
                        && now >= feedback_next_poll.get()
                        && !feedback_poll_in_flight.swap(true, Ordering::AcqRel)
                    {
                        feedback_next_poll.set(now + std::time::Duration::from_secs(45 * 60));
                        let shared_fb = Arc::clone(&shared_language);
                        let in_flight = Arc::clone(&feedback_poll_in_flight);
                        let notify_sender = sender_min;
                        let spawned = std::thread::Builder::new()
                            .name("feedback-reply-poll".into())
                            .spawn(move || {
                                struct ResetOnDrop(Arc<AtomicBool>);
                                impl std::ops::Drop for ResetOnDrop {
                                    fn drop(&mut self) {
                                        self.0.store(false, Ordering::Release);
                                    }
                                }
                                let _guard = ResetOnDrop(in_flight);
                                let outcome =
                                    crate::feedback::client::poll_unread_replies();
                                let changed = {
                                    let mut s = lock_shared(&shared_fb);
                                    let prev = s.feedback_unread;
                                    s.feedback_unread = outcome.unread_count;
                                    prev != outcome.unread_count
                                };
                                if changed {
                                    notify_sender.notice();
                                }
                                if crate::notifications::supported() {
                                    for item in outcome.new_notices {
                                        match crate::notifications::show_feedback_reply(
                                            item.number,
                                            &item.device_name,
                                        ) {
                                            Ok(()) => crate::feedback::client::mark_reply_notified(
                                                item.number,
                                                item.reply_id,
                                            ),
                                            Err(error) => crate::diagnostics::event_once(
                                                "feedback_reply_notification_failed",
                                                &error,
                                            ),
                                        }
                                    }
                                }
                            });
                        if spawned.is_err() {
                            feedback_poll_in_flight.store(false, Ordering::Release);
                        }
                    }
                    let (auto_check, notify_updates) = {
                        let s = lock_shared(&shared_language);
                        (s.cfg.auto_check_updates, s.cfg.notify_updates)
                    };
                    store_min.controller.poll_auto_check(auto_check);
                    let main_active = unsafe {
                        win32::IsWindowVisible(hwnd) != 0 && win32::IsIconic(hwnd) == 0
                            && win32::GetForegroundWindow() == hwnd
                    };
                    let (changed, error) = store_min.tick(&shared_language, &signal_min);
                    let fast = store_min.polling();
                    if store_fast_timer.replace(fast) != fast {
                        unsafe { win32::SetTimer(hwnd, STORE_TIMER, if fast { 200 } else { 1000 }, 0); }
                    }
                    let home_active = canvas_min.with_ui(|ui| ui.can_prompt_update(main_active));
                    let mandatory = store_min.controller.view().mandatory;
                    if (auto_check || mandatory) && store_min.controller.take_prompt(home_active) {
                        canvas_min.with_ui_mut(|ui| {
                            ui.cancel_press();
                            ui.dialog_hots.clear();
                            ui.show_update_dialog = true;
                        });
                        canvas_min.focus();
                        canvas_min.invalidate();
                    }
                    if ((auto_check && notify_updates) || mandatory)
                        && crate::notifications::supported()
                        && store_min.controller.take_notification(main_active)
                    {
                        let latest_version = store_min.view().latest_version;
                        std::thread::spawn(move || {
                            let res = if mandatory {
                                crate::notifications::show_mandatory_update_available()
                            } else {
                                crate::notifications::show_update_available(
                                    latest_version.as_deref(),
                                )
                            };
                            if let Err(error) = res {
                                crate::diagnostics::event_once("store_update_notification_failed", &error);
                            }
                        });
                    }
                    if let Some(error) = error {
                        canvas_min.with_ui_mut(|ui| ui.set_status(format!("{} {error}", crate::ui::feedback::text("✘ 更新准备失败：", "✘ Update preparation failed:"))));
                        canvas_min.set_animating(true);
                    }
                    if changed { canvas_min.invalidate(); }
                }
                return Some(0);
            }
            if taskbar_created != 0 && msg == taskbar_created {
                tray_broadcast.re_add();
                taskbar_broadcast.recreate();
            }
            if matches!(msg, 0x007e | 0x02e0 | 0x031a | 0x031e | 0x0320) {
                taskbar_broadcast.invalidate();
            }
            if matches!(msg, 0x0231 | 0x0232) {
                canvas_min.set_resizing(msg == 0x0231);
            }

            // SIZE_MINIMIZED = 1
            if msg == 0x0005 && wp == 1 {
                canvas_min.release_render_memory();
                audio_min.set_active(1, false);
            }
            if (msg == 0x0005 && wp != 1) || (msg == 0x0018 && wp != 0) {
                sender.notice();
            }
            if msg == 0x001A {
                let cfg = lock_shared(&shared_language).cfg.clone();
                if crate::i18n::apply(cfg.language) {
                    canvas_min.invalidate();
                }
                sender.notice();
            }
            None
        })
        .map_err(|e| crate::trf!("窗口缩放处理初始化失败：{e}", e = e))?;

    let wh = window.handle;
    let taskbar_updates = Rc::clone(&taskbar_widget);
    let handler = nwg::full_bind_event_handler(&wh, move |evt, evt_data, _handle| {
        use nwg::Event as E;

        match evt {
            E::OnWindowClose => {
                let s = lock_shared(&shared_e);
                let action = if session_ending_e.get() {
                    WindowCloseAction::Quit
                } else {
                    store_e.close_action(&s.cfg.close_mode, tray.available(),
                        s.cfg.taskbar_widget_enabled && taskbar_updates.host_available())
                };
                drop(s);

                if action == WindowCloseAction::Ask {
                    // 取消直接关闭，弹出模态确认对话框
                    if let nwg::EventData::OnWindowClose(d) = evt_data {
                        d.close(false);
                    }
                    canvas_e.with_ui_mut(|u| {
                        u.show_close_dialog = true;
                        u.close_choice = crate::ui::widget::CloseChoice::Minimize;
                        u.close_remember = false;
                    });
                    canvas_e.repaint_now();
                } else if matches!(action, WindowCloseAction::Hide | WindowCloseAction::Minimize) {
                    // 最小化到托盘
                    if let nwg::EventData::OnWindowClose(d) = evt_data {
                        d.close(false);
                    }
                    if action == WindowCloseAction::Hide {
                        window.set_visible(false);
                    } else {
                        unsafe { win32::ShowWindow(hwnd, 6); }
                    }
                    audio.set_active(1, false);
                    // 同上：收进托盘后不再重绘，渲染内存全部归还。
                    canvas_e.release_render_memory();
                } else {
                    signal_e.request_quit();
                    nwg::stop_thread_dispatch();
                }
            }

            // 拉窗口大小 / 最大化 → 内容区子窗口必须跟着长。
            E::OnResize | E::OnWindowMaximize => {
                // 最小化时窗口不可见，回收渲染内存（恢复时首帧会重新分配）。
                if unsafe { crate::win32::IsIconic(hwnd) } != 0 {
                    canvas_e.release_render_memory();
                }
                canvas.refit();
            }

            E::OnNotice => {
                feedback_dialog.poll();
                if let Some(unread) = feedback_dialog.take_unread_update() {
                    let mut s = lock_shared(&shared_e);
                    if s.feedback_unread != unread {
                        s.feedback_unread = unread;
                        drop(s);
                        canvas.invalidate();
                    }
                }
                if let Some(number) = pending_feedback_open_e.take() {
                    unsafe {
                        win32::ShowWindow(hwnd, 9);
                        win32::SetForegroundWindow(hwnd);
                    }
                    let (devices, dark) = {
                        let s = lock_shared(&shared_e);
                        (
                            feedback_candidates(&s),
                            crate::ui::theme::resolve(&s.cfg.theme)
                                == crate::ui::theme::Mode::Dark,
                        )
                    };
                    feedback_dialog.show_issue(&window, devices, dark, number);
                }
                lock_shared(&shared_e).expire_readings();
                for request in name_dialog.take_requests() {
                    crate::diagnostics::event(
                        "device_rename_requested",
                        &format!(
                            "key={} name_chars={}",
                            request.key,
                            request.name.chars().count()
                        ),
                    );
                    let mut s = lock_shared(&shared_e);
                    let key = s
                        .key_aliases
                        .get(&request.key)
                        .cloned()
                        .unwrap_or(request.key);
                    let mut cfg = s.cfg.clone();
                    let result = cfg
                        .set_device_name(&key, &request.name)
                        .map_err(str::to_string)
                        .and_then(|()| settings::save(&cfg));
                    if result.is_ok() {
                        s.cfg = cfg;
                        s.sort_readings();
                        crate::diagnostics::event(
                            "device_rename_saved",
                            &format!("key={key}"),
                        );
                    } else if let Err(error) = &result {
                        crate::diagnostics::event(
                            "device_rename_failed",
                            &format!("key={key} error={error}"),
                        );
                    }
                    drop(s);
                    name_dialog.finish(result.as_ref().err().map(String::as_str));
                    canvas.repaint_now();
                }
                for action in popup_events.take_actions() {
                    use crate::ui::tray_popup::Action;
                    match action {
                        Action::Refresh => {
                            let generation = signal_e.current_request();
                            popup_events.refresh_started(generation);
                            signal_e.request_refresh();
                        }
                        Action::Quit => {
                            popup_events.hide();
                            signal_e.request_quit();
                            nwg::stop_thread_dispatch();
                        }
                        Action::SetDpiStage(key, stage) => {
                            if lock_shared(&shared_e).devices.get(&key).is_some_and(|record| record.basic.is_some()) { continue; }
                            canvas.with_ui_mut(|ui| ui.select_device(&key));
                            {
                                let mut shared = lock_shared(&shared_e);
                                shared.active_key = Some(key);
                                shared.want_full = true;
                            }
                            if !submit(&shared_e, &signal_e, Cmd::Stage(stage)) {
                                popup_events.hide();
                            }
                        }
                        Action::SetDpiValue(key, dpi) => {
                            let basic = lock_shared(&shared_e).devices.get(&key).and_then(|record| record.basic.clone());
                            if let Some(basic) = basic.filter(|basic| basic.connected && basic.dpi.writable && basic.dpi.values.contains(&dpi)) {
                                submit(&shared_e, &signal_e, Cmd::BasicDpi { target: basic.target, dpi });
                            }
                        }
                        Action::SetDpiPreset(key, dpi) => {
                            let cmd = {
                                let shared = lock_shared(&shared_e);
                                shared.devices.get(&key).and_then(|r| r.basic.as_ref())
                                    .and_then(|basic| dpi_preset_command(&shared.cfg,basic,dpi))
                            };
                            if let Some(cmd) = cmd { submit(&shared_e,&signal_e,cmd); }
                        }
                        Action::SetOnboardDpiStage(key, stage, context) => {
                            let basic = lock_shared(&shared_e).devices.get(&key).and_then(|record| record.basic.clone());
                            if let Some(basic) = basic.filter(|basic| basic.connected && basic.dpi.stage_writable
                                && basic.dpi.stage_context() == Some(context) && basic.dpi.stages.contains(&stage)) {
                                submit(&shared_e, &signal_e, Cmd::BasicDpiStage { target: basic.target, stage, context });
                            }
                        }
                        Action::ReorderDevices(displayed, from, to) => {
                            persist_device_reorder(&mut lock_shared(&shared_e), &displayed, from, to);
                        }
                        Action::OpenDevice(key) => {
                            popup_events.hide();
                            canvas.with_ui_mut(|u| {
                                u.select_device(&key);
                                u.page = Page::Battery;
                                u.initial_route_done = true;
                            });
                            {
                                let mut shared = lock_shared(&shared_e);
                                shared.active_key = Some(key);
                                shared.want_full = true;
                            }
                            signal_e.request_refresh();
                            unsafe {
                                win32::ShowWindow(hwnd, 9);
                                win32::SetForegroundWindow(hwnd);
                            }
                            canvas.repaint_now();
                        }
                        Action::Settings | Action::Main => {
                            popup_events.hide();
                            match action {
                                Action::Settings => canvas.with_ui_mut(|u| {
                                    u.page = Page::Settings;
                                    u.initial_route_done = true;
                                }),
                                Action::Main => canvas.with_ui_mut(|u| {
                                    u.page = Page::Home;
                                    u.initial_route_done = true;
                                }),
                                _ => {}
                            }
                            unsafe {
                                win32::ShowWindow(hwnd, 9);
                                win32::SetForegroundWindow(hwnd);
                            }
                            canvas.repaint_now();
                        }
                        _ => {}
                    }
                }

                // ① canvas 攒下的交互动作
                let acts = canvas.take_acts();
                if !acts.is_empty() {
                    let env = UiEnv {
                        audio: &audio,
                        canvas: &canvas,
                        shared: &shared_e,
                        signal: &signal_e,
                        window: &window,
                        tray: &tray,
                        taskbar: &taskbar_updates,
                        name_dialog: &name_dialog,
                        feedback_dialog: &feedback_dialog,
                        store: &store_e,
                        save_settings: &settings::save,
                        notifications_supported: crate::notifications::supported,
                    };
                    for a in acts {
                        handle_act(a, &env);
                    }
                    // 用户在动界面：顺手补读一次，读数不该停在几分钟前。
                    signal_e.note_activity();
                }

                let audio_active = window.visible() && unsafe { crate::win32::IsIconic(hwnd) } == 0 && canvas.with_ui(|ui| {
                    let shared = lock_shared(&shared_e);
                    ui.page == Page::Battery && shared.readings.iter().any(|r| {
                        Some(&r.key) == ui.selected_device.as_ref()
                            && shared.cfg.device_kind(r) == crate::tray_prefs::TrayKind::Headset
                    })
                });
                audio.set_active(1, audio_active);

                // ② 后台回报的命令结果
                let result = { lock_shared(&shared_e).results.pop_front() };
                if let Some(r) = result {
                    let text = r.toast();
                    canvas.with_ui_mut(|u| u.set_status(text));
                    canvas.set_animating(true);
                    canvas.repaint_now();
                }

                {
                    let mut s = lock_shared(&shared_e);
                    let readings = s.readings.clone();
                    if s.cfg.ensure_tray_device(&readings) {
                        if let Err(e) = settings::save(&s.cfg) {
                            tray_log(&format!("save selection failed: {e}"));
                        }
                    }
                    tray.sync(&s.readings, &s.cfg);
                    let mut low_alerts = Vec::new();
                    let mut full_alerts = Vec::new();
                    for reading in &readings {
                        let key = reading.key.clone();
                        let name = s.cfg.device_name(reading).to_string();
                        let low_threshold = s.cfg.low_battery_threshold_for(&key);
                        let armed = s.low_alert_armed.entry(key.clone()).or_insert(true);
                        if let Some(level) =
                            low_battery_reading_with_threshold(reading, low_threshold, armed)
                        {
                            low_alerts.push((key.clone(), name.clone(), level, low_threshold));
                        }
                        let full_state = s.full_alert_state.entry(key.clone()).or_default();
                        if full_battery_reading(reading, full_state) {
                            full_alerts.push((key, name));
                        }
                    }
                    if !low_alerts.is_empty() {
                        canvas.with_ui_mut(|u| {
                            u.set_status(crate::tr!("设备电量低，建议充电").to_string())
                        });
                    }
                    let notify_low = s.cfg.notify_low_battery;
                    let notify_full = s.cfg.notify_full_battery;
                    let (readings, cfg, dpi, estimates, generation) = (
                        s.readings.clone(),
                        s.cfg.clone(),
                        popup_dpi_states(&s),
                        popup_estimates(&s),
                        s.refresh_generation,
                    );
                    let now = std::time::Instant::now();
                    for reading in &readings {
                        record_reading_diagnostic(crate::diagnostics::readings::Surface::Taskbar,
                            reading, s.devices.get(&reading.key), &cfg, cfg.taskbar_widget_enabled, now);
                    }
                    drop(s);
                    taskbar_updates.sync(
                        cfg.taskbar_widget_enabled,
                        taskbar_strip_content(&readings, &cfg),
                        crate::autostart::system_uses_light_theme(),
                        cfg.taskbar_widget_position,
                        &cfg.taskbar_widget_monitor,
                    );
                    if notify_low && crate::notifications::supported() {
                        for (key, name, level, threshold) in low_alerts {
                            if let Err(error) = crate::notifications::show_low_battery(
                                &key,
                                &name,
                                level,
                                threshold,
                            ) {
                                crate::diagnostics::event_once(
                                    "low_battery_notification_failed",
                                    &error,
                                );
                            }
                        }
                    }
                    if notify_full && crate::notifications::supported() {
                        for (key, name) in full_alerts {
                            if let Err(error) =
                                crate::notifications::show_full_battery(&key, &name)
                            {
                                crate::diagnostics::event_once(
                                    "full_battery_notification_failed",
                                    &error,
                                );
                            }
                        }
                    }
                    popup_events.update(&readings, &cfg, &dpi, &estimates, generation);
                    if !tray.available() && !taskbar_updates.host_available() {
                        popup_events.hide();
                    }
                }

                canvas.invalidate();
            }

            _ => {}
        }
    });

    // ── 托盘图标回调 ────────────────────────────────────────
    //
    // 图标是我们自己用 `Shell_NotifyIconW` 加的（见 `TrayCtl`），鼠标事件会
    // 发到 `TRAY_CALLBACK_MSG`，由 `msg_window` 接收。nwg 那条「托盘事件」
    // 通道已经不参与，所以这里用裸处理器。
    let shared_tray = Arc::clone(&shared);
    const CLICK_TIMER: usize = 87;
    const TASKBAR_TIMER: usize = 89;
    let clicks = Cell::new(TrayClicks::default());
    let anchor = Cell::new(win32::Rect::default());
    let taskbar_strip = Rc::clone(&taskbar_widget);
    let tray_retry_ticks = Cell::new(0u8);
    let tray_handler = unsafe {
        nwg::bind_raw_event_handler(&msg_window.handle, 0x10005, move |h, msg, wp, lp| {
            let message_hwnd = h as win32::Handle;
            if taskbar_created != 0 && msg == taskbar_created {
                clicks.set(TrayClicks::default());
                win32::KillTimer(message_hwnd, CLICK_TIMER);
                tray_tb.re_add();
                return Some(0);
            }
            if msg == 0x0113 && wp == TASKBAR_TIMER {
                taskbar_strip.tick();
                // A hidden window must remain reachable when the last battery
                // expires, Explorer restarts or the taskbar strip is unavailable.
                if !tray_tb.available() {
                    let ticks = tray_retry_ticks.get().saturating_add(1);
                    tray_retry_ticks.set(ticks);
                    if ticks >= 5 {
                        tray_retry_ticks.set(0);
                        let s = lock_shared(&shared_tray);
                        tray_tb.sync(&s.readings, &s.cfg);
                    }
                } else { tray_retry_ticks.set(0); }
                if !tray_tb.available() && !taskbar_strip.host_available()
                    && win32::IsWindowVisible(hwnd) == 0 {
                    win32::ShowWindow(hwnd, 7); // SW_SHOWMINNOACTIVE
                }
                return Some(0);
            }
            if msg == TASKBAR_CALLBACK_MSG {
                if wp == crate::taskbar_widget::CLICK_REPAINT {
                    taskbar_strip.tick();
                    return Some(0);
                }
                // A previous standard-tray click must not later toggle this popup.
                clicks.set(TrayClicks::default());
                win32::KillTimer(message_hwnd, CLICK_TIMER);
                if wp == crate::taskbar_widget::CLICK_QUERY_OPEN {
                    return Some(isize::from(popup_tray.was_open()));
                }
                if wp == crate::taskbar_widget::CLICK_CLOSE {
                    popup_tray.hide();
                } else if wp == crate::taskbar_widget::CLICK_OPEN_MAIN {
                    popup_tray.hide();
                    canvas_tray.with_ui_mut(|u| {
                        u.page = Page::Home;
                        u.initial_route_done = true;
                    });
                    win32::ShowWindow(hwnd, 9);
                    win32::SetForegroundWindow(hwnd);
                    canvas_tray.repaint_now();
                } else if wp == crate::taskbar_widget::CLICK_OPEN {
                    let Some(rect) = taskbar_strip.screen_rect_for(lp as win32::Handle) else { return Some(0); };
                    let (readings, cfg, dpi, estimates, generation) = {
                        let s = lock_shared(&shared_tray);
                        (
                            s.readings.clone(),
                            s.cfg.clone(),
                            popup_dpi_states(&s),
                            popup_estimates(&s),
                            s.refresh_generation,
                        )
                    };
                    popup_tray.update(&readings, &cfg, &dpi, &estimates, generation);
                    if tray_tb.available() || taskbar_strip.host_available() {
                        popup_tray.show(rect);
                    }
                }
                return Some(0);
            }
            if msg == 0x0113 && wp == CLICK_TIMER {
                win32::KillTimer(message_hwnd, CLICK_TIMER);
                let mut click = clicks.get();
                let was_open = click.finish_single();
                clicks.set(click);
                if let Some(was_open) = was_open {
                    if was_open {
                        popup_tray.hide();
                    } else {
                        let (readings, cfg, dpi, estimates, generation) = {
                            let s = lock_shared(&shared_tray);
                            (
                                s.readings.clone(),
                                s.cfg.clone(),
                                popup_dpi_states(&s),
                                popup_estimates(&s),
                                s.refresh_generation,
                            )
                        };
                        popup_tray.update(&readings, &cfg, &dpi, &estimates, generation);
                        if tray_tb.available() || taskbar_strip.host_available() {
                            popup_tray.show(anchor.get());
                        }
                    }
                }
                return Some(0);
            }
            if msg != TRAY_CALLBACK_MSG {
                return None;
            }
            if tray_tb.device_for_callback(wp, lp).is_none() {
                return Some(0);
            }
            let event = (lp as u32) & 0xffff;
            let timestamp = win32::GetMessageTime() as u32;
            let icon_rect = tray_tb
                .entries
                .borrow()
                .first()
                .and_then(|entry| win32::tray_rect(message_hwnd, entry.id));
            let (x, y) = nwg::GlobalCursor::position();
            let current = icon_rect.unwrap_or(win32::Rect {
                left: x,
                top: y,
                right: x + 16,
                bottom: y + 16,
            });
            match event {
                0x0205 | 0x007b => {
                    let mut click = clicks.get();
                    click.cancel();
                    clicks.set(click);
                    win32::KillTimer(message_hwnd, CLICK_TIMER);
                    popup_tray.hide();
                    if let Some((parent, id)) = mi_home.handle.hmenu_item() {
                        let text = win32::to_wide(crate::ui::feedback::text("打开主页", "Open home"));
                        win32::ModifyMenuW(parent as win32::Handle, id, 0, id as usize, text.as_ptr());
                    }
                    if let Some((parent, id)) = mi_quit.handle.hmenu_item() {
                        let text = win32::to_wide(crate::tr!("退出"));
                        win32::ModifyMenuW(
                            parent as win32::Handle,
                            id,
                            0,
                            id as usize,
                            text.as_ptr(),
                        );
                    }
                    menu.popup(x, y);
                }
                0x0201 => {
                    let mut click = clicks.get();
                    click.press(popup_tray.was_open());
                    clicks.set(click);
                    anchor.set(current);
                }
                0x0203 => {
                    let mut click = clicks.get();
                    let double = click.double_click(timestamp, win32::GetDoubleClickTime());
                    if !double && !click.suppress_release {
                        click.press(popup_tray.was_open());
                        anchor.set(current);
                    }
                    clicks.set(click);
                    win32::KillTimer(message_hwnd, CLICK_TIMER);
                    if double {
                        popup_tray.hide();
                        canvas_tray.with_ui_mut(|u| {
                            u.page = Page::Home;
                            u.initial_route_done = true;
                        });
                        win32::ShowWindow(hwnd, 9);
                        win32::SetForegroundWindow(hwnd);
                        canvas_tray.repaint_now();
                    }
                }
                0x0202 | 0x0400 => {
                    let mut click = clicks.get();
                    let single = click.release(timestamp, popup_tray.was_open());
                    clicks.set(click);
                    if single {
                        anchor.set(current);
                        win32::SetTimer(message_hwnd, CLICK_TIMER, win32::GetDoubleClickTime(), 0);
                    }
                }
                0x0401 => {
                    let mut click = clicks.get();
                    click.cancel();
                    clicks.set(click);
                    win32::KillTimer(message_hwnd, CLICK_TIMER);
                    if popup_tray.was_open() {
                        popup_tray.hide();
                    } else {
                        let (readings, cfg, dpi, estimates, generation) = {
                            let s = lock_shared(&shared_tray);
                            (
                                s.readings.clone(),
                                s.cfg.clone(),
                                popup_dpi_states(&s),
                                popup_estimates(&s),
                                s.refresh_generation,
                            )
                        };
                        popup_tray.update(&readings, &cfg, &dpi, &estimates, generation);
                        popup_tray.show(current);
                    }
                }
                _ => {}
            }
            Some(0)
        })
    }
    .map_err(|e| crate::trf!("托盘交互初始化失败：{e}", e = e))?;
    unsafe {
        win32::SetTimer(message_hwnd, TASKBAR_TIMER, 1000, 0);
        win32::SetTimer(hwnd, STORE_TIMER, 1000, 0);
    }

    // ── 菜单事件处理器 ──────────────────────────────────────
    let signal_m = Arc::clone(&signal);
    let popup_menu = Rc::clone(&popup);
    let msg_handler = nwg::full_bind_event_handler(&msg_window.handle, move |evt, _evt_data, handle| {
        use nwg::Event as E;
        match evt {
            E::OnMenuItemSelected if handle == h_mi_home => {
                popup_menu.hide();
                canvas_menu.with_ui_mut(|ui| { ui.page = Page::Home; ui.initial_route_done = true; });
                unsafe { win32::ShowWindow(hwnd, 9); win32::SetForegroundWindow(hwnd); }
                canvas_menu.repaint_now();
            }
            E::OnMenuItemSelected if handle == h_mi_quit => {
                signal_m.request_quit();
                nwg::stop_thread_dispatch();
            }
            _ => {}
        }
    });

    {
        let mut s = lock_shared(&shared);
        s.want_full = true;
    }
    signal.request_refresh();

    // 自启保留后台；定时器在托盘和任务栏入口均不可用时补回最小化窗口。
    let show_main = !start_hidden;
    crate::diagnostics::event("app_launch_window", &format!(
        "start_hidden={start_hidden} tray_enabled={} taskbar_widget_enabled={} show_main={show_main}",
        true, cfg.taskbar_widget_enabled,
    ));
    if show_main {
        unsafe {
            let _ = crate::win32::ShowWindow(hwnd, 1);
        }
        // 显示之后**在同一条线程里立刻**把首帧画完，再进消息循环。
        //
        // 为什么不能放在 ShowWindow 之前：`WM_PAINT` 只会投递给**可见**的
        // 窗口，父窗口还藏着的时候对子窗口 `UpdateWindow` 是空操作，画不出来。
        // 而放在这里，窗口刚可见、消息循环还没转，中间只隔一条语句，
        // 用户看不到那个「黑框之后再变正常」的闪跳。
        crate::ui::canvas::repaint_hwnd(canvas_hwnd);
        unsafe {
            let _ = crate::win32::SetForegroundWindow(hwnd);
        }
    }

    nwg::dispatch_thread_events();

    unsafe { win32::KillTimer(hwnd, STORE_TIMER); }
    store_updates.controller.shutdown();

    // Stop polling before the final history flush. A slow HID worker may outlive
    // its bounded join, so reject publications after this final cutoff.
    signal.request_quit();
    // 系统会话结束或 Restart Manager 更新关闭时缩短等待上限，避免超时触发系统强杀。
    let fast_exit = session_ending.get();
    let main_join = Duration::from_millis(if fast_exit { 300 } else { 4000 });
    let aux_join = Duration::from_millis(if fast_exit { 300 } else { 1500 });
    join_bounded(history_thread, main_join);
    join_bounded(refresh_thread, main_join);
    for thread in additional_threads { join_bounded(thread, aux_join); }
    {
        let gate = lock_shared(&shared).history_gate.clone();
        let _guard = gate.lock().unwrap_or_else(|e| e.into_inner());
        let (samples, aliases) = {
            let mut s = lock_shared(&shared);
            if let Err(error) = settings::save(&s.cfg) {
                crate::diagnostics::event_once("settings_shutdown_failed", &error);
            }
            s.write_gen = s.write_gen.wrapping_add(1);
            for generation in s.source_channel_gen.values_mut() {
                *generation = generation.wrapping_add(1);
            }
            for backend in crate::backends::ADDITIONAL_BACKENDS {
                let generation = s.source_write_gen.entry(backend).or_default();
                *generation = generation.wrapping_add(1);
            }
            let (samples, aliases) = if s.cfg.battery_history_enabled {
                let (samples, mut aliases) = s.history_tracker.take_pending();
                aliases.extend(s.key_aliases.iter().map(|(old, new)| (old.clone(), new.clone())));
                (samples, aliases)
            } else {
                let _ = s.history_tracker.take_pending();
                (Vec::new(), Vec::new())
            };
            (samples, aliases)
        };
        if !samples.is_empty() || !aliases.is_empty() {
            if let Err(error) = crate::history::update_device_history(&samples, &aliases, None) {
                crate::diagnostics::event_once("history_shutdown_failed", &error);
            }
        }
    }

    nwg::unbind_event_handler(&handler);
    nwg::unbind_event_handler(&msg_handler);
    let _ = nwg::unbind_raw_event_handler(&tray_handler);
    let _ = nwg::unbind_raw_event_handler(&min_handler);
    // 托盘图标必须显式移除，否则任务栏上留一个点不动的幽灵图标。
    // 用独立克隆的 `Arc` 走 `set_visibility(false)`：它会按当前身份
    // （GUID 或退回的编号）删除，也会释放图标句柄。
    tray_exit.set_visibility(false);
    Ok(())
}

