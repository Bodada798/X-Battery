
use crate::paths;

/// 可选低电量提醒阈值档位（%）。
pub const LOW_BATTERY_THRESHOLDS: [u8; 5] = [10, 15, 20, 25, 30];
/// 默认低电量提醒阈值（%）。
pub const DEFAULT_LOW_BATTERY_THRESHOLD: u8 = 20;
/// 可选主界面整体缩放档位（相对系统 DPI 的百分比）。
pub const UI_SCALE_OPTIONS: [u16; 5] = [90, 100, 110, 125, 150];
/// 默认主界面缩放（100% 跟随系统 DPI）。
pub const DEFAULT_UI_SCALE: u16 = 100;

/// 任务栏电量条在水平任务栏上的停靠位置。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TaskbarPosition {
    Left,
    #[default]
    Right,
}

impl TaskbarPosition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }
}

/// 任务栏电量条显示的显示器目标。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum TaskbarMonitor {
    /// 仅主显示器（默认）。
    #[default]
    Primary,
    /// 所有启用了任务栏的显示器同时显示。
    All,
    /// 指定某一块显示器（Windows 硬件设备接口 ID，如 `\\?\DISPLAY#AUO7EAD#...`）。
    Display(String),
}

impl TaskbarMonitor {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Primary => "primary",
            Self::All => "all",
            Self::Display(device) => device.as_str(),
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        let trimmed = value.trim();
        if trimmed.is_empty()
            || trimmed.chars().any(char::is_control)
            || trimmed.chars().count() > 256
        {
            return None;
        }
        match trimmed.to_ascii_lowercase().as_str() {
            "primary" | "main" => Some(Self::Primary),
            "all" => Some(Self::All),
            _ => Some(Self::Display(trimmed.to_string())),
        }
    }
}

/// 两种双设备样式共享同一对固定位置。第一台也用于单设备数字样式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraySlot {
    Primary,
    Secondary,
}

impl TraySlot {
    pub const BOTH: [Self; 2] = [Self::Primary, Self::Secondary];

    pub fn label(self, style: TrayIconStyle) -> &'static str {
        match (style, self) {
            (TrayIconStyle::ConcentricRings, Self::Primary) => crate::tr!("外环"),
            (TrayIconStyle::ConcentricRings, Self::Secondary) => crate::tr!("内环"),
            (TrayIconStyle::StackedBatteries, Self::Primary) => crate::tr!("上层"),
            (TrayIconStyle::StackedBatteries, Self::Secondary) => crate::tr!("下层"),
            _ => crate::tr!("托盘显示"),
        }
    }
}

/// 系统托盘在「多设备平铺」模式下允许同时注册的最大独立图标数量，避免过多图标挤占通知区域。
pub const MAX_MULTI_TRAY_ICONS: usize = 8;

/// 系统托盘图标显示样式（软件图标 / 电量数字 / 双层电池 / 同心圆环）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrayIconStyle {
    BatteryNumber,
    #[default]
    AppIcon,
    StackedBatteries,
    ConcentricRings,
}

impl TrayIconStyle {
    pub const ALL: [Self; 4] = [
        Self::AppIcon, Self::BatteryNumber, Self::StackedBatteries, Self::ConcentricRings,
    ];

    pub fn is_dual(self) -> bool {
        matches!(self, Self::StackedBatteries | Self::ConcentricRings)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AppIcon => crate::tr!("软件图标"),
            Self::BatteryNumber => crate::tr!("电量数字"),
            Self::StackedBatteries => crate::tr!("双层电池"),
            Self::ConcentricRings => crate::tr!("同心圆环"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::BatteryNumber => "battery",
            Self::AppIcon => "app",
            Self::StackedBatteries => "stacked",
            Self::ConcentricRings => "rings",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "battery" | "number" => Some(Self::BatteryNumber),
            "app" | "logo" => Some(Self::AppIcon),
            "stacked" => Some(Self::StackedBatteries),
            "rings" => Some(Self::ConcentricRings),
            _ => None,
        }
    }
}

/// 全部可配置项。加新项时记得同时改 [`Settings::default`] 和 [`Settings::parse`]。
#[derive(Clone, Debug)]
pub struct Settings {
    pub device_tray: std::collections::BTreeMap<String, crate::tray_prefs::DeviceTray>,
    pub device_names: std::collections::BTreeMap<String, String>,
    pub dpi_presets: std::collections::BTreeMap<String, crate::device::DpiPresets>,
    /// 用户拖拽后的设备顺序。未知或已移除的设备会被忽略。
    pub device_order: Vec<String>,
    /// 用户隐藏、不在任务栏电量条中显示的设备 key 集合。
    pub taskbar_hidden: std::collections::BTreeSet<String>,
    /// 单台设备的低电量提醒阈值覆盖（%），未设置则跟随全局 `low_battery_threshold`。
    pub device_low_threshold: std::collections::BTreeMap<String, u8>,
    pub tray_device: Option<String>,
    pub tray_device_name: String,
    pub tray_secondary_device: Option<String>,
    pub tray_secondary_device_name: String,
    /// 快照缓存有效期（秒）。0 表示每次都重读设备。
    pub cache_ttl_sec: u64,
    /// 界面后台主动刷新的间隔（秒）。
    ///
    /// **和 `cache_ttl_sec` 不是一回事**：`cache_ttl_sec` 是「多快允许复用缓存」，
    /// 这个 `refresh_interval_sec` 是「多久主动去读一次设备」。
    pub refresh_interval_sec: u64,
    /// 系统托盘图标样式：显示设备电量数字、双设备图标或软件本体图标。
    pub tray_icon_style: TrayIconStyle,
    /// 「电量数字」样式下是否开启多设备平铺（每台设备独立占用一个系统托盘图标）。
    pub tray_multi_icons: bool,
    /// 在任务栏显示电量条。
    pub taskbar_widget_enabled: bool,
    /// 任务栏电量条显示位置：默认右侧（通知区域左侧），可选左侧。
    pub taskbar_widget_position: TaskbarPosition,
    /// 任务栏电量条显示的显示器目标：默认主显示器，可选指定副显示器或全部显示器。
    pub taskbar_widget_monitor: TaskbarMonitor,
    /// 任务栏电量条是否自动隐藏没有电池或暂未读到电量的设备（不再显示「—」）。
    pub taskbar_hide_no_battery: bool,
    /// 是否已关闭首页「任务栏中存在无电量设备」引导提示。
    pub no_battery_taskbar_prompt_dismissed: bool,
    /// MSIX 版是否启用 Windows 低电量通知。绿色版不显示也不调用。
    pub notify_low_battery: bool,
    /// 低电量提醒与任务栏标红阈值（%），默认 20，范围 5–50。
    pub low_battery_threshold: u8,
    /// MSIX 版是否在设备充至 100% 时通过 Windows 通知提醒拔线。
    pub notify_full_battery: bool,
    /// MSIX 版是否自动检查微软商店更新（默认开启；关闭后不再自动检查，但仍可手动检查）。
    pub auto_check_updates: bool,
    /// MSIX 版在开启自动检查更新后，是否于后台检测到新版本时发送 Windows 系统通知（默认开启）。
    pub notify_updates: bool,
    /// 窗口关闭时的行为："ask"（每次询问）、"minimize"（最小化到托盘）、"quit"（直接退出）。
    pub close_mode: String,
    /// 是否已处理过首页「开启开机自启」引导横幅（开启、暂不开启或在设置页手动切换后置为 true）。
    pub autostart_prompt_dismissed: bool,
    /// 是否已完成首次安装快速上手弹窗（旧版本升级时自动视为已完成，不打扰老用户）。
    pub onboarding_completed: bool,
    /// 是否记录并保存设备电量历史（默认开启；关闭后不再采集新样本或写入历史文件）。
    pub battery_history_enabled: bool,
    /// 界面配色：`"light"` 或 `"dark"`。
    ///
    /// 存成 `String` 而不是 [`crate::ui::theme::Mode`] 有两个原因：
    /// ① 这个文件是给人手改的，写 `theme=dark` 比 `theme=Dark` 自然；
    /// ② `settings.rs` 不该依赖 UI 模块 —— CLI 子命令也要能读设置，
    /// 而 UI 模块会链 gdiplus，把 CLI 拖进多余依赖。
    pub theme: String,
    pub language: crate::i18n::Language,
    /// 主界面整体缩放比例（相对系统 DPI 的百分比，默认 100，支持 90/100/110/125/150）。
    pub ui_scale: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            device_tray: Default::default(),
            device_names: Default::default(),
            dpi_presets: Default::default(),
            device_order: Vec::new(),
            taskbar_hidden: Default::default(),
            device_low_threshold: Default::default(),
            tray_device: None,
            tray_device_name: String::new(),
            tray_secondary_device: None,
            tray_secondary_device_name: String::new(),
            cache_ttl_sec: crate::snapshot::DEFAULT_TTL_SEC,
            // 全量 19 帧约 591ms，只读 3 帧约 150ms；60 秒一次的额外耗电是
            // 0.07 %/天量级，可忽略。取 15 秒唯一的代价是鼠标休眠时更频繁地
            // 撞上超时（一次 MISS 要等满 1200ms），所以默认 60 秒。
            refresh_interval_sec: 60,
            tray_icon_style: TrayIconStyle::AppIcon,
            tray_multi_icons: false,
            taskbar_widget_enabled: true,
            taskbar_widget_position: TaskbarPosition::Right,
            taskbar_widget_monitor: TaskbarMonitor::Primary,
            taskbar_hide_no_battery: false,
            no_battery_taskbar_prompt_dismissed: false,
            notify_low_battery: true,
            low_battery_threshold: DEFAULT_LOW_BATTERY_THRESHOLD,
            notify_full_battery: false,
            auto_check_updates: true,
            notify_updates: true,
            close_mode: "ask".to_string(),
            autostart_prompt_dismissed: false,
            onboarding_completed: false,
            battery_history_enabled: true,
            theme: "system".to_string(),
            language: crate::i18n::Language::System,
            ui_scale: DEFAULT_UI_SCALE,
        }
    }
}

impl Settings {
    fn parse_collect(text: &str) -> (Settings, Vec<String>) {
        let mut s = Settings::default();
        // 手改文件打错值不该让程序起不来，但也不能一声不响地当没看见：
        // 逐条记下来，由 load() 打到 stderr。
        let mut warnings: Vec<String> = Vec::new();
        // 旧版本同时写 close_to_tray 和 close_mode，两者表达同一件事。
        // 现在只认 close_mode；close_to_tray 仅在文件里没出现 close_mode 时兜底换算。
        let mut legacy_close: Option<bool> = None;
        let mut saw_close_mode = false;
        let mut saw_onboarding = false;
        let mut legacy_tray_enabled = None;
        let mut saw_tray_style = false;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "tray_device" => {
                    if v.len() == 16 && v.bytes().all(|b| b.is_ascii_hexdigit()) {
                        s.tray_device = Some(v.to_ascii_lowercase());
                    }
                }
                "tray_device_name" => s.tray_device_name = v.to_string(),
                "tray_secondary_device" => {
                    if v.len() == 16 && v.bytes().all(|b| b.is_ascii_hexdigit()) {
                        s.tray_secondary_device = Some(v.to_ascii_lowercase());
                    }
                }
                "tray_secondary_device_name" => s.tray_secondary_device_name = v.to_string(),
                "device_order" => {
                    let mut seen = std::collections::BTreeSet::new();
                    s.device_order = v
                        .split(',')
                        .map(str::trim)
                        .filter(|id| {
                            id.len() == 16
                                && id.bytes().all(|b| b.is_ascii_hexdigit())
                                && seen.insert(id.to_ascii_lowercase())
                        })
                        .map(str::to_ascii_lowercase)
                        .collect();
                }
                "taskbar_hidden" => {
                    s.taskbar_hidden = v
                        .split(',')
                        .map(str::trim)
                        .filter(|id| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                        .map(str::to_ascii_lowercase)
                        .collect();
                }
                "language" => match crate::i18n::Language::parse(v) {
                    Some(language) => s.language = language,
                    None => warnings.push(format!("language={v} 只认 system/zh-CN/en，已忽略")),
                },
                "ui_scale" => match v.trim_end_matches('%').parse::<u16>() {
                    Ok(pct) if UI_SCALE_OPTIONS.contains(&pct) => s.ui_scale = pct,
                    _ => warnings.push(format!("ui_scale={v} 只认 90/100/110/125/150，已忽略")),
                },
                "cache_ttl_sec" => match v.parse::<u64>() {
                    Ok(n) => s.cache_ttl_sec = n,
                    Err(_) => warnings.push(format!("cache_ttl_sec={v} 不是非负整数，已忽略")),
                },
                "refresh_interval_sec" => match v.parse::<u64>() {
                    // 0 会让后台线程空转，钳一个下限出来
                    Ok(n) => s.refresh_interval_sec = n.max(5),
                    Err(_) => {
                        warnings.push(format!("refresh_interval_sec={v} 不是非负整数，已忽略"))
                    }
                },
                "tray_enabled" => match parse_bool(v) {
                    Some(b) => legacy_tray_enabled = Some(b),
                    None => {
                        warnings.push(format!("tray_enabled={v} 不是布尔值（true/false），已忽略"))
                    }
                },
                "tray_icon_style" => match TrayIconStyle::parse(v) {
                    Some(style) => { s.tray_icon_style = style; saw_tray_style = true; },
                    None => warnings.push(format!(
                        "tray_icon_style={v} 只认 battery/app/stacked/rings，已忽略"
                    )),
                },
                "tray_multi_icons" => match parse_bool(v) {
                    Some(b) => s.tray_multi_icons = b,
                    None => warnings.push(format!(
                        "tray_multi_icons={v} 不是布尔值（true/false），已忽略"
                    )),
                },
                "taskbar_widget_enabled" => match parse_bool(v) {
                    Some(b) => s.taskbar_widget_enabled = b,
                    None => warnings.push(format!(
                        "taskbar_widget_enabled={v} 不是布尔值（true/false），已忽略"
                    )),
                },
                "taskbar_widget_position" => match TaskbarPosition::parse(v) {
                    Some(pos) => s.taskbar_widget_position = pos,
                    None => warnings.push(format!(
                        "taskbar_widget_position={v} 不是有效位置（left/right），已忽略"
                    )),
                },
                "taskbar_widget_monitor" => match TaskbarMonitor::parse(v) {
                    Some(monitor) => s.taskbar_widget_monitor = monitor,
                    None => warnings.push(format!(
                        "taskbar_widget_monitor={v} 不是有效显示器目标，已忽略"
                    )),
                },
                "taskbar_hide_no_battery" => match parse_bool(v) {
                    Some(b) => s.taskbar_hide_no_battery = b,
                    None => warnings.push(format!(
                        "taskbar_hide_no_battery={v} 不是布尔值（true/false），已忽略"
                    )),
                },
                "no_battery_taskbar_prompt_dismissed" => match parse_bool(v) {
                    Some(b) => s.no_battery_taskbar_prompt_dismissed = b,
                    None => warnings.push(format!(
                        "no_battery_taskbar_prompt_dismissed={v} 不是布尔值（true/false），已忽略"
                    )),
                },
                "notify_low_battery" => match parse_bool(v) {
                    Some(b) => s.notify_low_battery = b,
                    None => warnings.push(format!(
                        "notify_low_battery={v} 不是布尔值（true/false），已忽略"
                    )),
                },
                "low_battery_threshold" => match v.parse::<u8>() {
                    Ok(pct) if (5..=50).contains(&pct) => s.low_battery_threshold = pct,
                    _ => warnings.push(format!(
                        "low_battery_threshold={v} 必须是 5–50 之间的整数，已忽略"
                    )),
                },
                "notify_full_battery" => match parse_bool(v) {
                    Some(b) => s.notify_full_battery = b,
                    None => warnings.push(format!(
                        "notify_full_battery={v} 不是布尔值（true/false），已忽略"
                    )),
                },
                "auto_check_updates" => match parse_bool(v) {
                    Some(b) => s.auto_check_updates = b,
                    None => warnings.push(format!(
                        "auto_check_updates={v} 不是布尔值（true/false），已忽略"
                    )),
                },
                "notify_updates" => match parse_bool(v) {
                    Some(b) => s.notify_updates = b,
                    None => warnings.push(format!(
                        "notify_updates={v} 不是布尔值（true/false），已忽略"
                    )),
                },
                "autostart_prompt_dismissed" => match parse_bool(v) {
                    Some(b) => s.autostart_prompt_dismissed = b,
                    None => warnings.push(format!(
                        "autostart_prompt_dismissed={v} 不是布尔值（true/false），已忽略"
                    )),
                },
                "onboarding_completed" => {
                    saw_onboarding = true;
                    match parse_bool(v) {
                        Some(b) => s.onboarding_completed = b,
                        None => warnings.push(format!(
                            "onboarding_completed={v} 不是布尔值（true/false），已忽略"
                        )),
                    }
                }
                "battery_history_enabled" => match parse_bool(v) {
                    Some(b) => s.battery_history_enabled = b,
                    None => warnings.push(format!(
                        "battery_history_enabled={v} 不是布尔值（true/false），已忽略"
                    )),
                },
                "close_to_tray" => match parse_bool(v) {
                    Some(b) => legacy_close = Some(b),
                    None => warnings.push(format!("close_to_tray={v} 不是布尔值，已忽略")),
                },
                "close_mode" => {
                    let want = v.trim().to_ascii_lowercase();
                    if want == "ask" || want == "minimize" || want == "quit" {
                        s.close_mode = want;
                        saw_close_mode = true;
                    } else {
                        warnings.push(format!("close_mode={v} 只认 ask/minimize/quit，已忽略"));
                    }
                }
                "theme" => {
                    // 认 system/light/dark；写成 Light/Dark/System 也认，省得用户猜大小写。
                    // 打错的值不致命，但要留痕，否则「我明明设了深色」查不出原因。
                    let want = v.trim().to_ascii_lowercase();
                    if want == "light" || want == "dark" || want == "system" {
                        s.theme = want;
                    } else {
                        warnings.push(format!("theme={v} 只认 system/light/dark，已忽略"));
                    }
                }
                key if key.starts_with("dpi_presets.") => {
                    let id = &key[12..];
                    let parsed = (|| {
                        if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
                        let mut parts = v.split(';');
                        let mode = parts.next()?;
                        let list = parts.next()?;
                        let hidden = parts.next().unwrap_or("");
                        if parts.next().is_some() { return None; }
                        let enabled = match mode { "1" => true, "0" => false, _ => return None };
                        let values = if list.is_empty() { Vec::new() } else {
                            list.split(',').map(|v| v.parse::<u16>().ok()).collect::<Option<Vec<_>>>()?
                        };
                        let hidden = if hidden.is_empty() { Vec::new() } else {
                            hidden.split(',').map(|v| v.parse::<u16>().ok()).collect::<Option<Vec<_>>>()?
                        };
                        let mut pref = crate::device::DpiPresets { enabled, values, hidden };
                        pref.values.sort_unstable();
                        pref.hidden.sort_unstable();
                        pref.valid().then_some(pref)
                    })();
                    if let Some(pref) = parsed { s.dpi_presets.insert(id.to_ascii_lowercase(), pref); }
                    else { warnings.push("DPI 预设配置无效，已忽略".into()); }
                }
                key if key.starts_with("device_name.") => {
                    let id = &key[12..];
                    if id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())
                        && s.set_device_name(&id.to_ascii_lowercase(), v).is_err() {
                            warnings.push("设备名称无效，已忽略".to_string());
                        }
                }
                key if key.starts_with("device_tray.") => {
                    let id = &key[12..];
                    if id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
                        if let Some(pref) = crate::tray_prefs::DeviceTray::parse(v) {
                            s.device_tray.insert(id.to_ascii_lowercase(), pref);
                        } else {
                            warnings.push("设备托盘配置无效，已忽略".to_string());
                        }
                    }
                }
                key if key.starts_with("device_low_threshold.") => {
                    let id = &key[21..];
                    if id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
                        match v.parse::<u8>() {
                            Ok(pct) if (5..=50).contains(&pct) => {
                                s.device_low_threshold.insert(id.to_ascii_lowercase(), pct);
                            }
                            _ => warnings.push(format!(
                                "device_low_threshold.{id}={v} 必须是 5–50 之间的整数，已忽略"
                            )),
                        }
                    }
                }
                _ => {}
            }
        }
        if !saw_close_mode {
            if let Some(b) = legacy_close {
                s.close_mode = if b { "minimize" } else { "quit" }.to_string();
            }
        }
        // 老版本已有的 settings.ini 不含 onboarding_completed 字段，升级时不弹首次上手弹窗。
        if !saw_onboarding {
            s.onboarding_completed = true;
        }
        // Keep an existing visible tray's style. Previously disabled trays start
        // with the app icon; old versions without a style used battery digits.
        if legacy_tray_enabled == Some(false) {
            s.tray_icon_style = TrayIconStyle::AppIcon;
        } else if legacy_tray_enabled == Some(true) && !saw_tray_style {
            s.tray_icon_style = TrayIconStyle::BatteryNumber;
        }
        s.deduplicate_tray_devices();
        (s, warnings)
    }

    pub fn to_text(&self) -> String {
        let mut s = String::new();
        s.push_str("# X-Battery 设置\n");
        s.push_str("# 位置：%APPDATA%\\rog-mouse-ctl\\settings.ini\n");
        s.push_str("# 删除本文件即恢复默认值。改完重启程序生效。\n\n");
        s.push_str("# 快照缓存有效期（秒）。一次读全 19 帧约 591ms，缓存命中则零成本。\n");
        s.push_str("# 设为 0 表示每次都重新读设备。\n");
        s.push_str(&format!("cache_ttl_sec={}\n\n", self.cache_ttl_sec));
        s.push_str("# 界面后台主动刷新的间隔（秒），最小 5。\n");
        s.push_str("# 注意这和上面的缓存有效期不是一回事：缓存管「多快能复用旧数据」，\n");
        s.push_str("# 这里管「多久真去读一次设备」。鼠标休眠时会读不到，\n");
        s.push_str("# 程序应显示「休眠中」而不是报错 —— 动一下鼠标就能唤醒。\n");
        s.push_str(&format!("refresh_interval_sec={}\n\n", self.refresh_interval_sec));
        s.push_str("# 托盘始终保留；此项用于兼容旧版本。\ntray_enabled=true\n");
        s.push_str("# 系统托盘图标样式：app=软件图标，battery=电量数字，stacked=双层电池，rings=同心圆环。\n");
        s.push_str(&format!(
            "tray_icon_style={}\n",
            self.tray_icon_style.as_str()
        ));
        s.push_str("# 电量数字样式下是否启用多设备平铺（true=每台设备独立托盘图标，false=单设备）。\n");
        s.push_str(&format!("tray_multi_icons={}\n\n", self.tray_multi_icons));
        s.push_str("# 是否在任务栏显示电量条（true/false）。\n");
        s.push_str(&format!(
            "taskbar_widget_enabled={}\n",
            self.taskbar_widget_enabled
        ));
        s.push_str("# 任务栏电量条显示位置（left=左侧，right=右侧，默认 right）。\n");
        s.push_str(&format!(
            "taskbar_widget_position={}\n",
            self.taskbar_widget_position.as_str()
        ));
        s.push_str("# 任务栏电量条显示的显示器（primary=仅主屏，all=全部显示器，或 \\\\.\\DISPLAY2 等指定设备名）。\n");
        s.push_str(&format!(
            "taskbar_widget_monitor={}\n",
            self.taskbar_widget_monitor.as_str()
        ));
        s.push_str("# 任务栏电量条是否自动隐藏无电量或暂未读到电量的设备（true/false，默认 false）。\n");
        s.push_str(&format!(
            "taskbar_hide_no_battery={}\n",
            self.taskbar_hide_no_battery
        ));
        s.push_str("# 是否已关闭首页无电量设备任务栏隐藏引导提示（true/false）。\n");
        s.push_str(&format!(
            "no_battery_taskbar_prompt_dismissed={}\n\n",
            self.no_battery_taskbar_prompt_dismissed
        ));
        s.push_str("# Microsoft Store 版本是否启用 Windows 低电量通知（true/false）。\n");
        s.push_str(&format!(
            "notify_low_battery={}\n",
            self.notify_low_battery
        ));
        s.push_str("# 低电量提醒与任务栏标红阈值（%，默认 20，范围 5-50）。\n");
        s.push_str(&format!(
            "low_battery_threshold={}\n",
            self.low_battery_threshold
        ));
        s.push_str("# Microsoft Store 版本是否在充至 100% 时发送 Windows 充满电通知（true/false）。\n");
        s.push_str(&format!(
            "notify_full_battery={}\n",
            self.notify_full_battery
        ));
        s.push_str("# Microsoft Store 版本是否自动检查更新（true/false，默认 true）。\n");
        s.push_str(&format!(
            "auto_check_updates={}\n",
            self.auto_check_updates
        ));
        s.push_str("# Microsoft Store 版本在自动检查到更新时是否发送系统通知（true/false，默认 true）。\n");
        s.push_str(&format!(
            "notify_updates={}\n\n",
            self.notify_updates
        ));
        s.push_str("# 关闭窗口动作：ask=每次询问，minimize=最小化到系统托盘，quit=直接退出。\n");
        s.push_str(&format!("close_mode={}\n", self.close_mode));
        s.push_str("# 是否已关闭首页开机自启引导提示（true/false）。\n");
        s.push_str(&format!(
            "autostart_prompt_dismissed={}\n",
            self.autostart_prompt_dismissed
        ));
        s.push_str("# 是否已完成首次安装快速上手引导（true/false）。\n");
        s.push_str(&format!(
            "onboarding_completed={}\n",
            self.onboarding_completed
        ));
        s.push_str("# 是否记录设备电量历史曲线与续航估算（true/false，默认 true）。\n");
        s.push_str(&format!(
            "battery_history_enabled={}\n\n",
            self.battery_history_enabled
        ));
        s.push_str("# 界面配色：system（默认，跟随系统深浅色）/ light（浅色）/ dark（深色）。\n");
        s.push_str("# 程序里也能切换，切换后这里会被回写。\n");
        s.push_str(&format!("theme={}\n", self.theme));
        s.push_str("# Language: system / zh-CN / en.\n");
        s.push_str(&format!("language={}\n", self.language.code()));
        s.push_str("# 主界面缩放百分比（相对系统 DPI）：90 / 100（默认）/ 110 / 125 / 150。\n");
        s.push_str(&format!("ui_scale={}\n", self.ui_scale));
        if let Some(key) = &self.tray_device {
            s.push_str(&format!("tray_device={key}\n"));
            s.push_str(&format!(
                "tray_device_name={}\n",
                self.tray_device_name.replace(['\r', '\n'], " ")
            ));
        }
        if let Some(key) = &self.tray_secondary_device {
            s.push_str(&format!("tray_secondary_device={key}\n"));
            s.push_str(&format!(
                "tray_secondary_device_name={}\n",
                self.tray_secondary_device_name.replace(['\r', '\n'], " ")
            ));
        }
        for (key, pref) in &self.device_tray {
            s.push_str(&format!("device_tray.{key}={}\n", pref.text()));
        }
        for (key, name) in &self.device_names {
            s.push_str(&format!("device_name.{key}={name}\n"));
        }
        for (key, threshold) in &self.device_low_threshold {
            s.push_str(&format!("device_low_threshold.{key}={threshold}\n"));
        }
        for (key, presets) in &self.dpi_presets {
            let values = presets.values.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
            let hidden = presets.hidden.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
            s.push_str(&format!("dpi_presets.{key}={};{values};{hidden}\n", u8::from(presets.enabled)));
        }
        if !self.device_order.is_empty() {
            s.push_str(&format!("device_order={}\n", self.device_order.join(",")));
        }
        if !self.taskbar_hidden.is_empty() {
            let hidden = self.taskbar_hidden.iter().cloned().collect::<Vec<_>>().join(",");
            s.push_str(&format!("taskbar_hidden={hidden}\n"));
        }
        s
    }

    pub fn device_name<'a>(&'a self, device: &'a crate::device::DeviceReading) -> &'a str {
        self.device_names
            .get(&device.key)
            .map(String::as_str)
            .unwrap_or(&device.name)
    }

    pub fn presets_for(&self, key: &str, dpi: &crate::device::Dpi) -> crate::device::DpiPresets {
        self.dpi_presets.get(key).cloned().unwrap_or_else(|| crate::device::DpiPresets {
            enabled: false,
            values: dpi.quick_values().into_iter().filter(|v| dpi.values.contains(v)).collect(),
            hidden: Vec::new(),
        })
    }

    pub fn device_order_index(&self, key: &str) -> Option<usize> {
        self.device_order.iter().position(|candidate| candidate == key)
    }

    pub fn set_device_order(&mut self, keys: impl IntoIterator<Item = String>) {
        let mut seen = std::collections::BTreeSet::new();
        self.device_order = keys
            .into_iter()
            .map(|key| key.to_ascii_lowercase())
            .filter(|key| {
                key.len() == 16
                    && key.bytes().all(|b| b.is_ascii_hexdigit())
                    && seen.insert(key.clone())
            })
            .collect();
    }

    pub fn tray_key(&self, slot: TraySlot) -> Option<&str> {
        match slot {
            TraySlot::Primary => self.tray_device.as_deref(),
            TraySlot::Secondary => self.tray_secondary_device.as_deref(),
        }
    }

    pub fn tray_name(&self, slot: TraySlot) -> &str {
        self.tray_key(slot)
            .and_then(|key| self.device_names.get(key))
            .map(String::as_str)
            .unwrap_or(match slot {
                TraySlot::Primary => &self.tray_device_name,
                TraySlot::Secondary => &self.tray_secondary_device_name,
            })
    }

    pub fn shows_tray_battery_device(&self) -> bool {
        self.tray_icon_style != TrayIconStyle::AppIcon
    }

    /// 当前是否处于「电量数字 + 多设备平铺（多托盘图标）」模式。
    pub fn uses_multi_tray_icons(&self) -> bool {
        self.tray_icon_style == TrayIconStyle::BatteryNumber && self.tray_multi_icons
    }

    /// 多设备平铺模式下，指定设备是否允许在系统托盘中独立显示图标（默认开启）。
    pub fn device_in_tray_multi(&self, key: &str) -> bool {
        self.tray_for(key).enabled
    }

    /// 设置多设备平铺模式下指定设备是否在系统托盘中独立显示图标。
    pub fn set_device_in_tray_multi(&mut self, key: &str, enabled: bool) {
        let entry = self.device_tray.entry(key.to_string()).or_default();
        entry.enabled = enabled;
    }

    pub fn tray_slot(&self, key: &str) -> Option<TraySlot> {
        if self.uses_multi_tray_icons() {
            None
        } else if self.shows_tray_battery_device() && self.tray_device.as_deref() == Some(key) {
            Some(TraySlot::Primary)
        } else if self.tray_icon_style.is_dual() && self.tray_secondary_device.as_deref() == Some(key) {
            Some(TraySlot::Secondary)
        } else {
            None
        }
    }

    pub fn is_device_shown_in_tray(&self, key: &str) -> bool {
        if self.uses_multi_tray_icons() {
            self.device_in_tray_multi(key)
        } else {
            self.tray_slot(key).is_some()
        }
    }

    fn deduplicate_tray_devices(&mut self) {
        if self.tray_secondary_device == self.tray_device || self.tray_secondary_device.is_none() {
            self.tray_secondary_device = None;
            self.tray_secondary_device_name.clear();
        }
    }

    pub fn migrate_tray_key(&mut self, old: &str, new: &str) -> bool {
        let mut changed = false;
        for key in [&mut self.tray_device, &mut self.tray_secondary_device] {
            if key.as_deref() == Some(old) {
                *key = Some(new.to_owned());
                changed = true;
            }
        }
        if changed {
            self.deduplicate_tray_devices();
        }
        changed
    }

    /// 选到另一个位置的设备时交换两台，保证不会重复显示同一设备。
    pub fn bind_tray_device(&mut self, slot: TraySlot, reading: &crate::device::DeviceReading) {
        let other = match slot {
            TraySlot::Primary => TraySlot::Secondary,
            TraySlot::Secondary => TraySlot::Primary,
        };
        if self.tray_key(other) == Some(&reading.key) {
            std::mem::swap(&mut self.tray_device, &mut self.tray_secondary_device);
            std::mem::swap(&mut self.tray_device_name, &mut self.tray_secondary_device_name);
        }
        let (key, name) = match slot {
            TraySlot::Primary => (&mut self.tray_device, &mut self.tray_device_name),
            TraySlot::Secondary => (&mut self.tray_secondary_device, &mut self.tray_secondary_device_name),
        };
        *key = Some(reading.key.clone());
        name.clone_from(&reading.name);
    }

    pub fn set_device_name(&mut self, key: &str, name: &str) -> Result<(), &'static str> {
        if name.chars().any(char::is_control) || name.trim().chars().count() > 64 {
            return Err(crate::tr!("名称最多 64 个字符，不能包含换行或控制字符"));
        }
        let name = name.trim();
        if name.is_empty() {
            self.device_names.remove(key);
        } else {
            self.device_names.insert(key.to_string(), name.to_string());
        }
        Ok(())
    }

    pub fn device_in_taskbar(&self, key: &str) -> bool {
        let normalized = key.trim().to_ascii_lowercase();
        !self.taskbar_hidden.contains(&normalized)
    }

    pub fn set_device_in_taskbar(&mut self, key: &str, visible: bool) {
        let normalized = key.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            return;
        }
        if visible {
            self.taskbar_hidden.remove(&normalized);
        } else {
            self.taskbar_hidden.insert(normalized);
        }
    }

    pub fn device_low_threshold(&self, key: &str) -> Option<u8> {
        let normalized = key.trim().to_ascii_lowercase();
        self.device_low_threshold.get(&normalized).copied()
    }

    pub fn low_battery_threshold_for(&self, key: &str) -> u8 {
        self.device_low_threshold(key).unwrap_or(self.low_battery_threshold)
    }

    pub fn set_device_low_threshold(&mut self, key: &str, threshold: Option<u8>) {
        let normalized = key.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            return;
        }
        match threshold {
            Some(pct) => {
                self.device_low_threshold.insert(normalized, pct.clamp(5, 50));
            }
            None => {
                self.device_low_threshold.remove(&normalized);
            }
        }
    }

    pub fn tray_for(&self, key: &str) -> crate::tray_prefs::DeviceTray {
        self.device_tray.get(key).copied().unwrap_or_default()
    }

    /// 所有界面统一使用手动类型；只有自动识别才读取检测结果。
    pub fn device_kind(
        &self,
        device: &crate::device::DeviceReading,
    ) -> crate::tray_prefs::TrayKind {
        self.tray_for(&device.key).kind.resolve(device.family)
    }

    /// 首次选定后固定身份；设备断开或顺序变化时不自动换成另一台。
    pub fn ensure_tray_device(&mut self, readings: &[crate::device::DeviceReading]) -> bool {
        let dual = self.tray_icon_style.is_dual();
        let mut changed = false;
        // 唯一设备可被手动移到下层 / 内环，切回数字时仍应能看到它。
        if self.tray_icon_style == TrayIconStyle::BatteryNumber && self.tray_device.is_none()
            && self.tray_secondary_device.is_some()
        {
            self.tray_device = self.tray_secondary_device.take();
            self.tray_device_name = std::mem::take(&mut self.tray_secondary_device_name);
            changed = true;
        }
        for slot in TraySlot::BOTH {
            if slot == TraySlot::Secondary && !dual {
                break;
            }
            let chosen = if let Some(key) = self.tray_key(slot) {
                readings.iter().find(|r| r.key == key)
            } else {
                readings.iter()
                    .filter(|r| self.tray_device.as_ref() != Some(&r.key)
                        && self.tray_secondary_device.as_ref() != Some(&r.key))
                    .filter(|r| !dual || r.display_percent().is_some() || r.coarse_level().is_some())
                    .min_by_key(|r| (
                        !self.tray_for(&r.key).enabled,
                        self.device_kind(r).order(),
                        &r.key,
                    ))
            };
            let Some(chosen) = chosen else { continue };
            let saved_name = match slot {
                TraySlot::Primary => &self.tray_device_name,
                TraySlot::Secondary => &self.tray_secondary_device_name,
            };
            if self.tray_key(slot) != Some(&chosen.key) || *saved_name != chosen.name {
                self.bind_tray_device(slot, chosen);
                changed = true;
            }
        }
        changed
    }

    /// 写出默认配置文件。GUI 首次启动 / `cache` 子命令会用到。
    pub fn write_default_if_missing() {
        if paths::settings_file().exists() {
            return;
        }
        let _ = save(&Settings::default());
    }
}

/// 容忍 `true`/`false`/`1`/`0`/`yes`/`no`（大小写不敏感）。
/// 手写配置文件的人不会记得程序到底认哪种写法。
fn parse_bool(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// 读设置：文件不存在算正常（返回默认值）；读不动则**返回错误**，不再假装成功。
///
/// 以前是 `Err(_) => Settings::default()`，于是「权限被拒 / 文件被独占 /
/// 路径指向一个目录」全部变成「一切正常，用默认值」——用户改的设置凭空消失，
/// 界面上还看不出任何异常。现在把原因带出来。
pub fn try_load() -> Result<(Settings, Vec<String>), String> {
    let p = paths::settings_file();
    match std::fs::read_to_string(&p) {
        Ok(t) => Ok(Settings::parse_collect(&t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Settings::default(), Vec::new())),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

/// 读设置，读不到就告警 + 用默认值（GUI / CLI 的通用入口）。
///
/// 告警走 stderr：GUI 下用户看不到，但日志与命令行调用能看到；
/// 静默失败比打一行日志危险得多。
pub fn load() -> Settings {
    match try_load() {
        Ok((s, warnings)) => {
            for w in warnings {
                eprintln!("⚠ 设置文件：{w}");
            }
            s
        }
        Err(e) => {
            eprintln!("⚠ 读取设置失败（{e}），本次用默认值。检查文件是否存在/可读。");
            Settings::default()
        }
    }
}

/// 写设置。失败时返回错误（调用方决定是警告还是致命）。
///
/// 走原子写：中途崩溃留下半份 settings.ini，下次启动会把整份配置读成默认值。
pub fn save(s: &Settings) -> Result<(), String> {
    let result = paths::with_settings_file(|path| paths::write_atomic(path, s.to_text().as_bytes()));
    #[cfg(not(test))]
    if let Err(error) = &result {
        crate::diagnostics::event_once("settings_save_failed", error);
    }
    result
}

pub fn relocate(s: &Settings, path: Option<std::path::PathBuf>) -> Result<(), String> {
    paths::set_custom_settings_file(path, s.to_text().as_bytes())
}

/// 用于备份文件名的**本地**时间戳 `YYYYMMDD-HHMMSS`。
///
/// 走 kernel32 的 `GetLocalTime` 而不是自己算 UTC：
/// 之前用 `UNIX_EPOCH` 换算，22:26 的备份文件名会写成 `142627`，
/// 和用户在资源管理器里看到的时间差 8 小时，非常容易误判成「备份是旧的」。
pub fn timestamp_for_filename() -> String {
    let st = local_time();
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        st.year, st.month, st.day, st.hour, st.minute, st.second
    )
}

/// 给人看的本地时间 `YYYY-MM-DD HH:MM:SS`，写进备份文件头方便事后对照。
pub fn timestamp_for_humans() -> String {
    let st = local_time();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        st.year, st.month, st.day, st.hour, st.minute, st.second
    )
}

fn local_time() -> crate::win32::SystemTime {
    let mut st = crate::win32::SystemTime::default();
    // SAFETY: `GetLocalTime` 只写 `*mut SYSTEMTIME`，指针来自栈上具名变量。
    unsafe { crate::win32::GetLocalTime(&mut st) };
    st
}

/// 把 unix 秒转成本地时间 `MM-DD HH:MM`。
///
/// 用 `FileTimeToLocalFileTime` + `FileTimeToSystemTime` 走系统换算，
/// 不自己实现时区规则 —— 那样夏令时/时区改动都会算错。
/// 失败返回 `None`，调用方自己退化成显示 unix 秒。
pub fn format_unix_local(unix: i64) -> Option<String> {
    // unix 秒 → FILETIME（1601-01-01 起的 100ns 计数）
    const EPOCH_DIFF_SEC: i64 = 11_644_473_600; // 1601-01-01 到 1970-01-01
    let secs = unix.checked_add(EPOCH_DIFF_SEC)?;
    if secs < 0 {
        return None;
    }
    let ft_ticks = (secs as u64).checked_mul(10_000_000)?;

    let local_ft = crate::win32::FileTime {
        low: (ft_ticks & 0xFFFF_FFFF) as u32,
        high: (ft_ticks >> 32) as u32,
    };

    let mut local = crate::win32::FileTime::default();
    let mut st = crate::win32::SystemTime::default();
    // SAFETY: 三个指针都指向栈上具名变量，两个 API 只写输出参数。
    unsafe {
        if crate::win32::FileTimeToLocalFileTime(&local_ft, &mut local) == 0 {
            return None;
        }
        if crate::win32::FileTimeToSystemTime(&local, &mut st) == 0 {
            return None;
        }
    }
    Some(format!(
        "{:02}-{:02} {:02}:{:02}",
        st.month, st.day, st.hour, st.minute
    ))
}

#[cfg(test)]
mod preset_tests {
    use super::*;
    use crate::device::DpiPresets;

    #[test]
    fn preset_settings_roundtrip_per_device_with_sorted_values_and_hidden_stages() {
        let mut cfg = Settings::default();
        cfg.dpi_presets.insert("0123456789abcdef".into(), DpiPresets { enabled: true, values: vec![400,800], hidden: vec![1600,3200] });
        cfg.dpi_presets.insert("fedcba9876543210".into(), DpiPresets { enabled: false, values: vec![1200], ..Default::default() });
        let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
        assert!(warnings.is_empty());
        assert_eq!(loaded.dpi_presets, cfg.dpi_presets);
        let mut restored=loaded.dpi_presets["0123456789abcdef"].clone();
        let dpi=crate::device::Dpi {values:vec![400,800,1600,3200],
            write_effect:Some(crate::device::DpiWriteEffect::Current),..Default::default()};
        assert!(restored.set_count(4,&dpi));
        assert_eq!(restored.values,vec![400,800,1600,3200]);
        let (sorted, warnings) = Settings::parse_collect("dpi_presets.0123456789abcdef=1;1600,400,800");
        assert!(warnings.is_empty());
        assert_eq!(sorted.dpi_presets["0123456789abcdef"].values, vec![400,800,1600]);
    }

    #[test]
    fn corrupt_presets_are_rejected_without_loading_a_partial_list() {
        for bad in ["1;800,0", "1;800,800", "1;400,no", "2;400", "1;65536", "1;1,2,3,4,5", "1;", "1;400;400", "1;400;800,1600,3200,6400", "1;400;800;1600"] {
            let (cfg, warnings) = Settings::parse_collect(&format!("dpi_presets.0123456789abcdef={bad}\nlanguage=en"));
            assert!(cfg.dpi_presets.is_empty(), "{bad}");
            assert_eq!(warnings.len(), 1);
            assert_eq!(cfg.language, crate::i18n::Language::English);
        }
    }

    #[test]
    fn taskbar_widget_setting_roundtrips_and_bad_values_are_ignored() {
        let mut cfg = Settings::default();
        assert!(cfg.taskbar_widget_enabled);
        assert_eq!(cfg.taskbar_widget_position, TaskbarPosition::Right);
        cfg.taskbar_widget_enabled = false;
        cfg.taskbar_widget_position = TaskbarPosition::Left;
        let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
        assert!(warnings.is_empty());
        assert!(!loaded.taskbar_widget_enabled);
        assert_eq!(loaded.taskbar_widget_position, TaskbarPosition::Left);
        let (fallback, warnings) = Settings::parse_collect(
            "taskbar_widget_enabled=maybe\ntaskbar_widget_position=center",
        );
        assert!(fallback.taskbar_widget_enabled);
        assert_eq!(fallback.taskbar_widget_position, TaskbarPosition::Right);
        assert_eq!(warnings.len(), 2);
    }

    #[test]
    fn tray_is_permanent_and_legacy_disabled_settings_migrate_to_app_icon() {
        let cfg = Settings::default();
        assert_eq!(cfg.tray_icon_style, TrayIconStyle::AppIcon);
        assert!(cfg.taskbar_widget_enabled);
        let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
        assert!(warnings.is_empty());
        assert_eq!(loaded.tray_icon_style, TrayIconStyle::AppIcon);
        assert!(loaded.to_text().contains("tray_enabled=true"));
        for text in ["tray_enabled=false\ntray_icon_style=battery", "tray_icon_style=battery\ntray_enabled=false"] {
            let (loaded, warnings) = Settings::parse_collect(text);
            assert!(warnings.is_empty());
            assert_eq!(loaded.tray_icon_style, TrayIconStyle::AppIcon);
        }
        for text in ["tray_enabled=true", "tray_enabled=true\ntray_icon_style=battery"] {
            assert_eq!(Settings::parse_collect(text).0.tray_icon_style, TrayIconStyle::BatteryNumber);
        }
        let (fallback, warnings) = Settings::parse_collect("tray_enabled=maybe");
        assert_eq!(fallback.tray_icon_style, TrayIconStyle::AppIcon);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn battery_alert_and_taskbar_visibility_settings_roundtrip() {
        let mut cfg = Settings::default();
        assert_eq!(cfg.low_battery_threshold, DEFAULT_LOW_BATTERY_THRESHOLD);
        assert!(!cfg.notify_full_battery);
        assert!(cfg.device_in_taskbar("0123456789abcdef"));

        cfg.low_battery_threshold = 15;
        cfg.notify_full_battery = true;
        cfg.set_device_in_taskbar("0123456789ABCDEF", false);
        cfg.set_device_low_threshold("0123456789ABCDEF", Some(30));
        assert!(!cfg.device_in_taskbar("0123456789abcdef"));
        assert_eq!(cfg.low_battery_threshold_for("0123456789abcdef"), 30);
        assert_eq!(cfg.low_battery_threshold_for("fedcba9876543210"), 15);

        let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
        assert!(warnings.is_empty());
        assert_eq!(loaded.low_battery_threshold, 15);
        assert!(loaded.notify_full_battery);
        assert!(!loaded.device_in_taskbar("0123456789abcdef"));
        assert!(loaded.device_in_taskbar("fedcba9876543210"));
        assert_eq!(loaded.device_low_threshold("0123456789abcdef"), Some(30));
        assert_eq!(loaded.low_battery_threshold_for("0123456789abcdef"), 30);
        assert_eq!(loaded.device_low_threshold("fedcba9876543210"), None);
        assert_eq!(loaded.low_battery_threshold_for("fedcba9876543210"), 15);

        let (fallback, warnings) = Settings::parse_collect(
            "low_battery_threshold=99\nnotify_full_battery=nope\ntaskbar_hidden=invalid,0123456789ABCDEF\ndevice_low_threshold.0123456789ABCDEF=99",
        );
        assert_eq!(fallback.low_battery_threshold, DEFAULT_LOW_BATTERY_THRESHOLD);
        assert!(!fallback.notify_full_battery);
        assert!(!fallback.device_in_taskbar("0123456789abcdef"));
        assert_eq!(fallback.taskbar_hidden.len(), 1);
        assert_eq!(fallback.device_low_threshold("0123456789abcdef"), None);
        assert_eq!(warnings.len(), 3);
    }

    #[test]
    fn autostart_prompt_dismissed_setting_roundtrip() {
        let mut cfg = Settings::default();
        assert!(!cfg.autostart_prompt_dismissed);
        cfg.autostart_prompt_dismissed = true;
        let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
        assert!(warnings.is_empty());
        assert!(loaded.autostart_prompt_dismissed);

        let (fallback, warnings) = Settings::parse_collect("autostart_prompt_dismissed=invalid");
        assert!(!fallback.autostart_prompt_dismissed);
        assert!(fallback.onboarding_completed);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn onboarding_completed_distinguishes_fresh_install_from_legacy_upgrade() {
        // 全新安装默认未完成引导，写出默认配置后再读回依然保持未完成直到用户确认。
        let fresh = Settings::default();
        assert!(!fresh.onboarding_completed);
        let (reloaded_fresh, warnings) = Settings::parse_collect(&fresh.to_text());
        assert!(warnings.is_empty());
        assert!(!reloaded_fresh.onboarding_completed);

        // 老用户已有的配置文件不含 onboarding_completed 字段，升级自动跳过首次大窗。
        let (legacy, warnings) = Settings::parse_collect("theme=dark\nclose_mode=minimize\n");
        assert!(warnings.is_empty());
        assert!(legacy.onboarding_completed);

        let done = Settings {
            onboarding_completed: true,
            ..Settings::default()
        };
        let (reloaded_done, warnings) = Settings::parse_collect(&done.to_text());
        assert!(warnings.is_empty());
        assert!(reloaded_done.onboarding_completed);
    }

    #[test]
    fn dual_slots_survive_reload_sleep_reordering_and_style_changes() {
        let devices = crate::mock::parse("headset|Headset|12|0\nkeyboard|Keyboard|100|0\nmouse|Mouse|76|0");
        let mut cfg = Settings { tray_icon_style: TrayIconStyle::StackedBatteries, ..Default::default() };
        assert!(cfg.ensure_tray_device(&devices));
        assert_eq!(cfg.tray_name(TraySlot::Primary), "Mouse");
        assert_eq!(cfg.tray_name(TraySlot::Secondary), "Keyboard");
        assert!(!cfg.ensure_tray_device(&devices[..1]));
        let mut reversed = devices.clone();
        reversed.reverse();
        assert!(!cfg.ensure_tray_device(&reversed));
        cfg.set_device_name(&devices[1].key, "Work keyboard").unwrap();
        for style in [TrayIconStyle::StackedBatteries, TrayIconStyle::ConcentricRings] {
            cfg.tray_icon_style = style;
            let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(loaded.tray_icon_style, style);
            assert_eq!(loaded.tray_slot(&devices[2].key), Some(TraySlot::Primary));
            assert_eq!(loaded.tray_slot(&devices[1].key), Some(TraySlot::Secondary));
            assert_eq!(loaded.tray_name(TraySlot::Secondary), "Work keyboard");
            assert_eq!(loaded.tray_slot(&devices[0].key), None);
        }
        cfg.bind_tray_device(TraySlot::Primary, &devices[1]);
        assert_eq!(cfg.tray_name(TraySlot::Primary), "Work keyboard");
        assert_eq!(cfg.tray_name(TraySlot::Secondary), "Mouse");
        cfg.tray_icon_style = TrayIconStyle::BatteryNumber;
        assert!(!cfg.is_device_shown_in_tray(&devices[2].key));
        assert!(cfg.is_device_shown_in_tray(&devices[1].key));
        cfg.tray_icon_style = TrayIconStyle::ConcentricRings;
        assert!(cfg.is_device_shown_in_tray(&devices[2].key));
    }

    #[test]
    fn digits_can_use_the_only_device_after_it_was_moved_to_the_inner_ring() {
        let devices = crate::mock::parse("keyboard|Keyboard|55|0");
        let mut cfg = Settings { tray_icon_style: TrayIconStyle::ConcentricRings, ..Default::default() };
        cfg.ensure_tray_device(&devices);
        cfg.bind_tray_device(TraySlot::Secondary, &devices[0]);
        assert!(!cfg.ensure_tray_device(&devices));
        assert_eq!(cfg.tray_slot(&devices[0].key), Some(TraySlot::Secondary));
        cfg.tray_icon_style = TrayIconStyle::BatteryNumber;
        assert!(cfg.ensure_tray_device(&devices));
        assert_eq!(cfg.tray_slot(&devices[0].key), Some(TraySlot::Primary));
        assert_eq!(cfg.tray_name(TraySlot::Primary), "Keyboard");
        assert!(cfg.tray_secondary_device.is_none());
    }

    #[test]
    fn dual_selection_ignores_unknown_batteries_and_deduplicates_after_id_migration() {
        let mut devices = crate::mock::parse("mouse|Mouse|0|0\nkeyboard|Keyboard|55|0");
        devices[1].battery = None;
        let mut cfg = Settings { tray_icon_style: TrayIconStyle::ConcentricRings, ..Default::default() };
        assert!(cfg.ensure_tray_device(&devices));
        assert_eq!(cfg.tray_device.as_ref(), Some(&devices[0].key));
        assert!(cfg.tray_secondary_device.is_none());
        cfg.bind_tray_device(TraySlot::Secondary, &devices[1]);
        let new_key = "1234567890abcdef";
        assert!(cfg.migrate_tray_key(&devices[1].key, new_key));
        assert_eq!(cfg.tray_key(TraySlot::Secondary), Some(new_key));
        assert!(cfg.migrate_tray_key(new_key, &devices[0].key));
        assert!(cfg.tray_secondary_device.is_none());
        assert!(cfg.tray_secondary_device_name.is_empty());
        let text = format!("{}tray_secondary_device={}\ntray_secondary_device_name=Duplicate\n",
            cfg.to_text(), devices[0].key.to_uppercase());
        let loaded = Settings::parse_collect(&text).0;
        assert_eq!(loaded.tray_device, cfg.tray_device);
        assert!(loaded.tray_secondary_device.is_none());
        assert_eq!(loaded.tray_name(TraySlot::Secondary), "");
    }

    #[test]
    fn tray_icon_style_setting_roundtrip_and_fallback() {
        let mut cfg = Settings::default();
        assert_eq!(cfg.tray_icon_style, TrayIconStyle::AppIcon);
        cfg.tray_icon_style = TrayIconStyle::BatteryNumber;
        let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
        assert!(warnings.is_empty());
        assert_eq!(loaded.tray_icon_style, TrayIconStyle::BatteryNumber);

        let (fallback, warnings) = Settings::parse_collect("tray_icon_style=unknown");
        assert_eq!(fallback.tray_icon_style, TrayIconStyle::AppIcon);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn update_check_and_notification_settings_default_true_and_roundtrip() {
        let mut cfg = Settings::default();
        assert!(cfg.auto_check_updates);
        assert!(cfg.notify_updates);

        cfg.auto_check_updates = false;
        cfg.notify_updates = false;
        let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
        assert!(warnings.is_empty());
        assert!(!loaded.auto_check_updates);
        assert!(!loaded.notify_updates);

        let (fallback, warnings) =
            Settings::parse_collect("auto_check_updates=maybe\nnotify_updates=nope");
        assert!(fallback.auto_check_updates);
        assert!(fallback.notify_updates);
        assert_eq!(warnings.len(), 2);
    }

    #[test]
    fn taskbar_monitor_setting_roundtrip_and_validation() {
        let mut cfg = Settings::default();
        assert_eq!(cfg.taskbar_widget_monitor, TaskbarMonitor::Primary);

        cfg.taskbar_widget_monitor = TaskbarMonitor::All;
        let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
        assert!(warnings.is_empty());
        assert_eq!(loaded.taskbar_widget_monitor, TaskbarMonitor::All);

        cfg.taskbar_widget_monitor =
            TaskbarMonitor::Display(r"\\?\DISPLAY#AUO7EAD#4&123#{id}".into());
        let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
        assert!(warnings.is_empty());
        assert_eq!(
            loaded.taskbar_widget_monitor,
            TaskbarMonitor::Display(r"\\?\DISPLAY#AUO7EAD#4&123#{id}".into())
        );

        let (main_alias, warnings) = Settings::parse_collect("taskbar_widget_monitor=main");
        assert!(warnings.is_empty());
        assert_eq!(main_alias.taskbar_widget_monitor, TaskbarMonitor::Primary);

        let (fallback, warnings) = Settings::parse_collect("taskbar_widget_monitor=");
        assert_eq!(fallback.taskbar_widget_monitor, TaskbarMonitor::Primary);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn ui_scale_setting_roundtrip_and_validation() {
        for pct in UI_SCALE_OPTIONS {
            let cfg = Settings { ui_scale: pct, ..Default::default() };
            let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
            assert!(warnings.is_empty());
            assert_eq!(loaded.ui_scale, pct);
        }
        let (loaded_pct, warnings_pct) = Settings::parse_collect("ui_scale=125%\n");
        assert!(warnings_pct.is_empty());
        assert_eq!(loaded_pct.ui_scale, 125);

        let (fallback, warnings) = Settings::parse_collect("ui_scale=175\n");
        assert_eq!(fallback.ui_scale, DEFAULT_UI_SCALE);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn taskbar_hide_no_battery_and_prompt_dismissed_roundtrip() {
        let cfg = Settings {
            taskbar_hide_no_battery: true,
            no_battery_taskbar_prompt_dismissed: true,
            ..Default::default()
        };
        let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
        assert!(warnings.is_empty());
        assert!(loaded.taskbar_hide_no_battery);
        assert!(loaded.no_battery_taskbar_prompt_dismissed);

        let (bad, warnings) = Settings::parse_collect(
            "taskbar_hide_no_battery=maybe\nno_battery_taskbar_prompt_dismissed=2\n",
        );
        assert!(!bad.taskbar_hide_no_battery);
        assert!(!bad.no_battery_taskbar_prompt_dismissed);
        assert_eq!(warnings.len(), 2);
    }

    #[test]
    fn battery_history_enabled_defaults_true_and_roundtrips() {
        assert!(Settings::default().battery_history_enabled);
        let cfg = Settings { battery_history_enabled: false, ..Default::default() };
        let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
        assert!(warnings.is_empty());
        assert!(!loaded.battery_history_enabled);

        let (bad, warnings) = Settings::parse_collect("battery_history_enabled=invalid\n");
        assert!(bad.battery_history_enabled);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn tray_multi_icons_defaults_false_roundtrips_and_gates_per_device_visibility() {
        let mut cfg = Settings::default();
        assert!(!cfg.tray_multi_icons);
        assert!(!cfg.uses_multi_tray_icons());

        cfg.tray_icon_style = TrayIconStyle::BatteryNumber;
        cfg.tray_multi_icons = true;
        assert!(cfg.uses_multi_tray_icons());
        assert!(cfg.device_in_tray_multi("0123456789abcdef"));
        assert!(cfg.is_device_shown_in_tray("0123456789abcdef"));
        assert!(cfg.tray_slot("0123456789abcdef").is_none());

        cfg.set_device_in_tray_multi("0123456789abcdef", false);
        assert!(!cfg.device_in_tray_multi("0123456789abcdef"));
        assert!(!cfg.is_device_shown_in_tray("0123456789abcdef"));

        let (loaded, warnings) = Settings::parse_collect(&cfg.to_text());
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(loaded.tray_multi_icons);
        assert!(loaded.uses_multi_tray_icons());
        assert!(!loaded.device_in_tray_multi("0123456789abcdef"));

        // 切换到双设备样式或软件图标时，tray_multi_icons 配置保留但 uses_multi_tray_icons 为 false。
        cfg.tray_icon_style = TrayIconStyle::StackedBatteries;
        assert!(!cfg.uses_multi_tray_icons());

        let (bad, warnings) = Settings::parse_collect("tray_multi_icons=maybe\n");
        assert!(!bad.tray_multi_icons);
        assert_eq!(warnings.len(), 1);
    }
}
