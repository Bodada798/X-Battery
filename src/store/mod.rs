mod api;
pub mod portable;
mod state;
pub mod restart;

use api::{Api, Completion, Pending, TransferStart};
use portable::{PortableCompletion, PortablePending, PortableRelease};
use state::{CheckKind, Record, State};
pub use state::{local_day, Failure, InstallProgress, InstallStage, Phase, View};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Services::Store::StorePackageUpdate;

pub const PRODUCT_URL: &str = "ms-windows-store://pdp/?ProductId=9NRC8HCD4BZ7";
pub const REVIEW_URL: &str = "ms-windows-store://review/?ProductId=9NRC8HCD4BZ7";
pub const UPDATES_URL: &str = "ms-windows-store://downloadsandupdates";
pub const RESTART_ARG: &str = "--updated";
/// 更新前主窗口处于后台隐藏态时，重启后保持静默常驻后台不弹出主窗口。
pub const RESTART_BACKGROUND_ARG: &str = "--updated-background";
/// 系统通知按钮通过内部协议向运行中主窗口投递更新/反馈跳转动作的消息号与参数。
pub const WM_STORE_ACTION: u32 = 0x8000 + 0x41;
pub const WM_FEEDBACK_OPEN: u32 = 0x8000 + 0x42;
pub const STORE_ACTION_UPDATE_NOW: usize = 1;
pub const STORE_ACTION_DISMISS: usize = 2;
/// 持久化待处理文件后的纯唤醒信号：只触发统一消费入口，不再携带重复动作。
pub const STORE_ACTION_WAKE: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingAction {
    UpdateNow(u32),
    Dismiss(u32),
    OpenFeedback(u32, u64),
}

impl PendingAction {
    fn encode(self) -> String {
        match self {
            Self::UpdateNow(day) => format!("update-now:{day}"),
            Self::Dismiss(day) => format!("dismiss:{day}"),
            Self::OpenFeedback(day, number) => format!("open-feedback:{day}:{number}"),
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim().split(':');
        let kind = parts.next()?;
        let day = parts.next()?.parse::<u32>().ok()?;
        match kind {
            "update-now" if parts.next().is_none() => Some(Self::UpdateNow(day)),
            "dismiss" if parts.next().is_none() => Some(Self::Dismiss(day)),
            "open-feedback" => {
                let number = parts.next()?.parse::<u64>().ok()?;
                (parts.next().is_none() && number > 0).then_some(Self::OpenFeedback(day, number))
            }
            _ => None,
        }
    }
}
/// Windows `RegisterApplicationRestart` 要求进程至少运行满 60 秒才允许系统在更新后自动重启。
const RESTART_MIN_UPTIME: Duration = Duration::from_secs(60);
/// 商店安装接口返回 `Completed` 后，给 Windows Restart Manager / AppX 部署服务预留的关闭接管窗口；
/// 避免抢在系统切换新版本包前就提前重拉旧版本，且不提前注销 `RegisterApplicationRestart`。
const RESTART_MANAGER_GRACE: Duration = Duration::from_secs(12);

struct Inner {
    state: State,
    pending: Option<Pending>,
    updates: Vec<StorePackageUpdate>,
    portable_pending: Option<PortablePending>,
    portable_release: Option<PortableRelease>,
    installed_at: Option<Instant>,
}

pub struct Controller {
    hwnd: crate::win32::Handle,
    is_portable: bool,
    path: PathBuf,
    pending_actions: RefCell<PendingActionConsumer>,
    inner: RefCell<Inner>,
    api: RefCell<Option<Api>>,
    in_api: Cell<bool>,
    started: Cell<bool>,
    restart_hidden: Cell<bool>,
    created_at: Instant,
    restart: RefCell<Option<restart::Job>>,
    watcher: RefCell<Option<restart::Job>>,
}

fn cache_path() -> PathBuf {
    crate::paths::cache_dir().join("store-updates.json")
}

fn pending_actions_dir() -> PathBuf {
    crate::paths::cache_dir().join("store-pending-actions")
}

static PENDING_WRITE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PENDING_CLAIM_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 每条待处理通知动作写入队列目录下的独立 `.act` 文件（原子落盘），
/// 确保不同动作（如 `UpdateNow` 与 `OpenFeedback`）在消费前绝不会互相覆盖。
fn save_pending_action_in(dir: &std::path::Path, action: PendingAction) -> Result<(), String> {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let seq = PENDING_WRITE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file = dir.join(format!("{ms:016}-{:08}-{seq:08}.act", std::process::id()));
    crate::paths::write_atomic(&file, action.encode().as_bytes())
}

/// 先把单个待处理 `.act` 文件原子移动到本进程本次消费独有的 `.tmp` 路径以取得所有权；
/// 若文件不存在或被禁止删除/重命名的句柄占用，直接返回 `None`。
fn claim_pending_action_at(path: &std::path::Path) -> Option<PathBuf> {
    let seq = PENDING_CLAIM_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = path.file_name()?.to_string_lossy();
    let name = name.split_once(".act.claim-").map_or_else(|| name.to_string(), |(stem, _)| format!("{stem}.act"));
    let claimed = path.with_file_name(format!(
        "{name}.claim-{}-{seq}.tmp",
        std::process::id(),
    ));
    std::fs::rename(path, &claimed).ok()?;
    Some(claimed)
}

fn pending_action_file(path: &std::path::Path) -> bool {
    if path.extension().and_then(|ext| ext.to_str()) == Some("act") { return true; }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else { return false; };
    let Some((_, owner)) = name.rsplit_once(".act.claim-") else { return false; };
    let Some(owner) = owner.strip_suffix(".tmp") else { return false; };
    let Some((pid, seq)) = owner.split_once('-') else { return false; };
    pid.parse::<u32>().is_ok() && seq.parse::<u64>().is_ok()
}

struct PendingActionConsumer {
    dir: PathBuf,
    claimed: Option<PathBuf>,
}

impl PendingActionConsumer {
    fn new(dir: PathBuf) -> Self {
        Self { dir, claimed: None }
    }

    fn read_claimed(&mut self, claimed: &std::path::Path) -> Option<Option<PendingAction>> {
        use std::io::Read;
        let read = (|| {
            let mut text = String::new();
            std::fs::File::open(claimed)?.take(65).read_to_string(&mut text)?;
            Ok::<_, std::io::Error>(text)
        })();
        match read {
            Ok(text) => {
                self.finish_claim(claimed)?;
                Some((text.len() <= 64).then(|| PendingAction::parse(&text)).flatten())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.claimed = None;
                Some(None)
            }
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                self.finish_claim(claimed)?;
                Some(None)
            }
            // 临时读锁（例如错误 32）返回 None 表示挂起，保留 self.claimed 下次继续恢复读取。
            Err(_) => None,
        }
    }

    fn finish_claim(&mut self, claimed: &std::path::Path) -> Option<()> {
        // 先持久化消费确认；删除失败的文件不能在下次启动时重新执行。
        let done = claimed.with_extension("done");
        std::fs::rename(claimed, &done).ok()?;
        self.claimed = None;
        let _ = std::fs::remove_file(done);
        Some(())
    }

    /// 统一队列消费入口（FIFO）：
    /// 1. 优先恢复上次已原子认领但遇到临时读锁的独占文件；
    /// 2. 主实例持有单实例互斥体，可恢复旧进程未确认的 claim，并按文件名消费新动作。
    fn take(&mut self) -> Option<PendingAction> {
        if self.dir.as_os_str().is_empty() {
            return None;
        }
        if let Some(existing) = self.claimed.clone() {
            match self.read_claimed(&existing) {
                Some(Some(action)) => return Some(action),
                Some(None) => {}
                None => return None,
            }
        }
        let entries = std::fs::read_dir(&self.dir).ok()?;
        let mut candidates: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| pending_action_file(path))
            .collect();
        candidates.sort();
        for candidate in candidates {
            let Some(claimed) = claim_pending_action_at(&candidate) else {
                continue;
            };
            self.claimed = Some(claimed.clone());
            match self.read_claimed(&claimed) {
                Some(Some(action)) => return Some(action),
                Some(None) => continue,
                None => return None,
            }
        }
        None
    }
}

pub fn save_pending_action(action: PendingAction) -> Result<(), String> {
    save_pending_action_in(&pending_actions_dir(), action)
}

fn installed_version_key(supported: bool) -> String {
    if supported {
        api::installed_version()
            .map(|version| format!("{}|{version}", crate::gui::APP_VERSION))
            .unwrap_or_else(|_| crate::gui::APP_VERSION.into())
    } else {
        crate::gui::APP_VERSION.into()
    }
}

fn load_record(path: &std::path::Path, version: &str) -> Record {
    let record = if std::fs::metadata(path).is_ok_and(|metadata| metadata.len() <= 4096) {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    } else {
        Record::default()
    };
    record.for_version(version)
}

fn save_record(path: &std::path::Path, record: &Record) {
    let result = serde_json::to_vec(record)
        .map_err(|error| error.to_string())
        .and_then(|bytes| crate::paths::write_atomic(path, &bytes));
    if let Err(error) = result {
        crate::diagnostics::event_once("store_update_cache_failed", &error);
    }
}

fn dismiss_offline_at(path: &std::path::Path, version: &str, day: u32) -> Result<(), String> {
    let mut record = load_record(path, version);
    if !record.mandatory {
        record.dismissed_day = Some(day);
    }
    let bytes = serde_json::to_vec(&record).map_err(|error| error.to_string())?;
    crate::paths::write_atomic(path, &bytes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DismissOfflineOutcome {
    pub queued_action: bool,
    pub saved_cache: bool,
}

/// 主程序未就绪或未运行时点击通知里的「稍后」按钮，分别返回动作队列入队结果与离线缓存写入结果。
pub fn dismiss_offline() -> DismissOfflineOutcome {
    let day = local_day();
    let queued_action = save_pending_action(PendingAction::Dismiss(day)).is_ok();
    let packaged = crate::autostart::is_packaged();
    let supported = !crate::mock::enabled();
    let saved_cache = if supported {
        let path = cache_path();
        let version = installed_version_key(packaged);
        dismiss_offline_at(&path, &version, day).is_ok()
    } else {
        false
    };
    DismissOfflineOutcome {
        queued_action,
        saved_cache,
    }
}

impl Controller {
    #[cfg(test)]
    pub(crate) fn for_test_phase(phase: Phase) -> Self {
        let controller = Self::for_test();
        controller.inner.borrow_mut().state.phase = phase;
        controller
    }

    #[cfg(test)]
    pub(crate) fn for_test() -> Self {
        Self {
            hwnd: std::ptr::null_mut(),
            is_portable: false,
            path: PathBuf::new(),
            pending_actions: RefCell::new(PendingActionConsumer::new(PathBuf::new())),
            inner: RefCell::new(Inner {
                state: State::new(
                    Record::default().for_version(crate::gui::APP_VERSION),
                    false,
                ),
                pending: None,
                updates: Vec::new(),
                portable_pending: None,
                portable_release: None,
                installed_at: None,
            }),
            api: RefCell::new(None),
            in_api: Cell::new(false),
            started: Cell::new(false),
            restart_hidden: Cell::new(false),
            created_at: Instant::now() - Duration::from_secs(60),
            restart: RefCell::new(None),
            watcher: RefCell::new(None),
        }
    }

    pub fn new(hwnd: crate::win32::Handle) -> Self {
        let packaged = crate::autostart::is_packaged();
        let supported = !crate::mock::enabled();
        let path = cache_path();
        let pending_actions_dir = pending_actions_dir();
        let version = installed_version_key(packaged);
        let record = load_record(&path, &version);
        Self {
            hwnd,
            is_portable: !packaged,
            path,
            pending_actions: RefCell::new(PendingActionConsumer::new(pending_actions_dir)),
            inner: RefCell::new(Inner {
                state: State::new(record, supported),
                pending: None,
                updates: Vec::new(),
                portable_pending: None,
                portable_release: None,
                installed_at: None,
            }),
            api: RefCell::new(None),
            in_api: Cell::new(false),
            started: Cell::new(false),
            restart_hidden: Cell::new(false),
            created_at: Instant::now(),
            restart: RefCell::new(None),
            watcher: RefCell::new(None),
        }
    }

    pub fn view(&self) -> View {
        let mut view = self.inner.borrow().state.view(local_day());
        view.portable = self.is_portable;
        if matches!(view.phase, Phase::AwaitingPreparation | Phase::Preparing) {
            view.restart_wait_secs = self.restart_wait_secs();
        }
        view
    }

    fn save(&self) {
        let record = self.inner.borrow().state.record.clone();
        save_record(&self.path, &record);
    }

    fn with_api<T>(
        &self,
        action: impl FnOnce(&Api) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        self.in_api.set(true);
        let cached = self.api.borrow_mut().take();
        let api = match cached.map(Ok).unwrap_or_else(|| Api::new(self.hwnd)) {
            Ok(api) => api,
            Err(error) => {
                self.in_api.set(false);
                return Err(error);
            }
        };
        let result = action(&api);
        self.api.replace(Some(api));
        self.in_api.set(false);
        result
    }

    fn can_silently_download(&self) -> bool {
        if self.in_api.get() {
            return false;
        }
        self.with_api(|api| Ok(api.can_silently_download()))
            .unwrap_or(false)
    }

    fn start_check(&self, kind: CheckKind) {
        if self.in_api.get() || !self.inner.borrow_mut().state.begin_check(kind, local_day()) {
            return;
        }
        self.save();
        if self.is_portable {
            self.inner.borrow_mut().portable_pending = Some(portable::start_check());
            return;
        }
        match self.with_api(Api::check) {
            Ok(pending) => self.inner.borrow_mut().pending = Some(pending),
            Err(error) => self
                .inner
                .borrow_mut()
                .state
                .check_failed(error, Instant::now()),
        }
    }

    pub fn poll_auto_check(&self, enabled: bool) {
        if !enabled {
            return;
        }
        let first = !self.started.replace(true);
        if first || self.inner.borrow().state.daily_auto_check_due(local_day()) {
            self.start_check(CheckKind::Automatic);
        }
    }

    pub fn check(&self) {
        self.start_check(CheckKind::Manual);
    }

    pub fn update(&self) {
        if !self.view().available { return; }
        self.start_check(CheckKind::BeforeUpdate);
    }

    /// 处理通知按钮或冷启动触发的「立即更新」请求：
    /// 不依赖过期的 `available` 缓存，且在检查进行中或 API 重入期间保留待执行意图。
    pub fn request_update(&self) {
        let start_now = self.inner.borrow_mut().state.request_update();
        if start_now && !self.in_api.get() {
            self.start_check(CheckKind::BeforeUpdate);
        }
    }

    /// 当应用运行时长尚未满 60 秒时，先仅下载更新包，边下载边自然消耗重启等待窗口。
    fn start_download(&self) {
        let (updates, silent_only) = {
            let mut inner = self.inner.borrow_mut();
            inner.state.phase = Phase::Downloading;
            inner.state.failure = None;
            inner.state.progress = Some(InstallProgress {
                stage: InstallStage::Pending,
                percent: 0,
            });
            (inner.updates.clone(), inner.state.auto_mandatory_active)
        };
        match self.with_api(|api| api.download(&updates, silent_only)) {
            Ok(TransferStart::Pending(pending)) => self.inner.borrow_mut().pending = Some(pending),
            Ok(TransferStart::SilentUnavailable) => {
                self.inner.borrow_mut().state.fallback_mandatory_to_prompt();
            }
            Err(error) => {
                crate::diagnostics::event("store_update_failed", &error.diagnostic());
                let mut inner = self.inner.borrow_mut();
                inner.state.phase = Phase::UpdateFailed;
                inner.state.failure = Some(error);
                inner.state.progress = None;
                inner.state.downloaded = false;
                inner.state.auto_mandatory_active = false;
            }
        }
    }

    fn start_transfer(&self) {
        let (updates, silent_only) = {
            let mut inner = self.inner.borrow_mut();
            inner.state.phase = Phase::Installing;
            inner.state.failure = None;
            inner.installed_at = None;
            inner.state.progress = Some(InstallProgress {
                stage: InstallStage::Pending,
                percent: 0,
            });
            (inner.updates.clone(), inner.state.auto_mandatory_active)
        };
        match self.with_api(|api| api.update(&updates, silent_only)) {
            Ok(TransferStart::Pending(pending)) => self.inner.borrow_mut().pending = Some(pending),
            Ok(TransferStart::SilentUnavailable) => {
                self.inner.borrow_mut().state.fallback_mandatory_to_prompt();
                self.cancel_update_watcher();
                api::unregister_restart();
            }
            Err(error) => {
                crate::diagnostics::event("store_update_failed", &error.diagnostic());
                let mut inner = self.inner.borrow_mut();
                inner.state.phase = Phase::UpdateFailed;
                inner.state.failure = Some(error);
                inner.state.progress = None;
                inner.state.downloaded = false;
                inner.state.auto_mandatory_active = false;
                drop(inner);
                self.cancel_update_watcher();
                api::unregister_restart();
            }
        }
    }

    pub fn begin_install(&self) -> bool {
        if self.in_api.get() {
            return false;
        }
        let mut inner = self.inner.borrow_mut();
        let has_target = if self.is_portable {
            inner.portable_release.is_some()
        } else {
            !inner.updates.is_empty()
        };
        if inner.state.phase != Phase::AwaitingPreparation || !has_target {
            return false;
        }
        inner.state.phase = Phase::Preparing;
        true
    }

    pub fn window_hidden(&self) -> bool {
        !self.hwnd.is_null()
            && unsafe {
                crate::win32::IsWindowVisible(self.hwnd) == 0
                    || crate::win32::IsIconic(self.hwnd) != 0
            }
    }

    pub fn install(&self, hidden: bool) {
        if self.inner.borrow().state.phase != Phase::Preparing || !self.restart_ready() {
            return;
        }
        self.restart_hidden.set(hidden);
        if self.is_portable {
            let release = self.inner.borrow().portable_release.clone();
            let Some(release) = release else {
                self.preparation_failed();
                return;
            };
            let mut inner = self.inner.borrow_mut();
            inner.state.phase = Phase::Installing;
            inner.state.failure = None;
            inner.state.progress = Some(InstallProgress {
                stage: InstallStage::Downloading,
                percent: 0,
            });
            inner.portable_pending = Some(portable::start_install(release, hidden));
            return;
        }
        if let Err(error) = api::register_restart(hidden) {
            crate::diagnostics::event("store_restart_registration_failed", &error.diagnostic());
            let mut inner = self.inner.borrow_mut();
            inner.state.phase = Phase::UpdateFailed;
            inner.state.failure = Some(error);
            return;
        }
        // 在调用商店安装前先预武装脱离包身份的重启监视器，防止 Store 以
        // `ForceTargetApplicationShutdownOption` 直接强杀进程后漏走 Restart Manager。
        self.arm_update_watcher(hidden);
        self.start_transfer();
    }

    fn arm_update_watcher(&self, hidden: bool) {
        self.cancel_update_watcher();
        match restart::Job::start_watch(hidden) {
            Ok(mut job) => match job.wait_ready(Duration::from_millis(1500)) {
                Ok(()) => {
                    self.watcher.replace(Some(job));
                    crate::diagnostics::event(
                        "store_restart_watcher_armed",
                        if hidden { "background" } else { "foreground" },
                    );
                }
                Err(error) => {
                    job.cancel();
                    crate::diagnostics::event("store_restart_watcher_failed", &error);
                }
            },
            Err(error) => {
                crate::diagnostics::event("store_restart_watcher_failed", &error);
            }
        }
    }

    fn cancel_update_watcher(&self) {
        if let Some(mut job) = self.watcher.borrow_mut().take() {
            job.cancel();
        }
    }

    pub fn restart_wait_secs(&self) -> Option<u8> {
        if self.is_portable {
            return None;
        }
        let elapsed = self.created_at.elapsed();
        if elapsed >= RESTART_MIN_UPTIME {
            return None;
        }
        let remaining = RESTART_MIN_UPTIME - elapsed;
        let secs = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
        Some(secs.clamp(1, 60) as u8)
    }

    pub fn restart_ready(&self) -> bool {
        self.restart_wait_secs().is_none()
    }

    pub fn preparation_failed(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.state.phase = Phase::UpdateFailed;
        inner.state.progress = None;
        inner.state.downloaded = false;
        inner.state.auto_mandatory_active = false;
    }

    pub fn preparation_canceled(&self) {
        crate::diagnostics::event("store_update_canceled", "preparation");
        let mut inner = self.inner.borrow_mut();
        inner.state.phase = Phase::Canceled;
        inner.state.progress = None;
        inner.state.downloaded = false;
        inner.state.auto_mandatory_active = false;
    }

    pub fn restart(&self) {
        if !matches!(self.view().phase, Phase::Installed | Phase::RestartFailed)
            || self.restart.borrow().is_some()
        {
            return;
        }
        if let Some(mut watcher) = self.watcher.borrow_mut().take() {
            if watcher.authorize_restart().is_ok() {
                api::unregister_restart();
                self.inner.borrow_mut().state.phase = Phase::Restarting;
                return;
            }
            watcher.cancel();
        }
        let result = restart::Job::start(self.restart_hidden.get());
        match result {
            Ok(job) => {
                self.restart.replace(Some(job));
                self.inner.borrow_mut().state.phase = Phase::Installed;
            }
            Err(error) => self.restart_failed(&error),
        }
    }

    fn restart_failed(&self, error: &str) {
        crate::diagnostics::event("store_restart_failed", error);
        let mut inner = self.inner.borrow_mut();
        inner.state.phase = Phase::RestartFailed;
        inner.state.progress = None;
        drop(inner);
        api::unregister_restart();
    }

    pub fn installing(&self) -> bool {
        matches!(
            self.inner.borrow().state.phase,
            Phase::Preparing | Phase::Installing | Phase::Installed | Phase::Restarting
        )
    }

    pub fn dismiss(&self) {
        self.inner.borrow_mut().state.dismiss(local_day());
        self.save();
    }

    pub fn take_prompt(&self, home_active: bool) -> bool {
        let show = self.inner.borrow_mut().state.take_prompt(home_active, local_day());
        if show { self.save(); }
        show
    }

    pub fn take_notification(&self, main_active: bool) -> bool {
        let notify = self.inner.borrow_mut().state.take_notification(main_active, local_day());
        if notify { self.save(); }
        notify
    }

    pub fn cancel(&self) {
        if self.in_api.get() || self.installing() || self.view().phase == Phase::Unsupported {
            return;
        }
        self.cancel_update_watcher();
        let pending = self.inner.borrow_mut().pending.take();
        if let Some(pending) = pending {
            pending.cancel();
        }
        let portable_pending = self.inner.borrow_mut().portable_pending.take();
        if let Some(pending) = portable_pending {
            pending.cancel();
        }
        let mut inner = self.inner.borrow_mut();
        inner.state.phase = Phase::Canceled;
        inner.state.retry_at = None;
        inner.state.failure = None;
        inner.state.progress = None;
        inner.state.downloaded = false;
        inner.state.pending_update = false;
        inner.state.auto_mandatory_active = false;
    }

    /// 按 FIFO 顺序消费队列目录中所有就绪的待处理通知动作；
    /// 若包含跳转反馈详情动作，返回对应议题号交由 GUI 弹出反馈窗口。
    pub fn consume_pending_action(&self) -> Option<u64> {
        let mut open_feedback = None;
        while let Some(action) = self.pending_actions.borrow_mut().take() {
            match action {
                PendingAction::OpenFeedback(day, number) => {
                    if day == local_day() {
                        open_feedback = Some(number);
                    }
                }
                PendingAction::UpdateNow(day) => {
                    if self.inner.borrow().state.phase != Phase::Unsupported && day == local_day() {
                        self.request_update();
                    }
                }
                PendingAction::Dismiss(day) => {
                    if self.inner.borrow().state.phase != Phase::Unsupported {
                        let mut inner = self.inner.borrow_mut();
                        if inner.state.record.dismissed_day.is_none_or(|prev| day >= prev) {
                            inner.state.dismiss(day);
                            drop(inner);
                            self.save();
                        }
                    }
                }
            }
        }
        open_feedback
    }

    pub fn tick(&self, auto_check_enabled: bool) -> bool {
        if self.in_api.get() {
            return false;
        }
        let before = self.view();
        if let Some(number) = self.consume_pending_action() {
            if !self.hwnd.is_null() {
                if let Ok(code) = usize::try_from(number) {
                    unsafe {
                        let _ = crate::win32::PostMessageW(self.hwnd, WM_FEEDBACK_OPEN, code, 0);
                    }
                }
            }
        }
        let portable_pending = self.inner.borrow_mut().portable_pending.take();
        if let Some(pending) = portable_pending {
            match pending.poll() {
                Ok(None) => {
                    let progress = pending.progress();
                    let mut inner = self.inner.borrow_mut();
                    if let Some(progress) = progress {
                        inner.state.progress = Some(progress);
                    }
                    inner.portable_pending = Some(pending);
                }
                Ok(Some(PortableCompletion::Checked(release))) => {
                    let available = release.is_some();
                    {
                        let mut inner = self.inner.borrow_mut();
                        inner.state.record.latest_version =
                            release.as_ref().map(|r| r.version.clone());
                        inner.portable_release = release;
                        inner
                            .state
                            .checked_with_mandatory(available, false, false, local_day());
                    }
                    self.save();
                }
                Ok(Some(PortableCompletion::Restarting)) => {
                    crate::diagnostics::event("store_update_installed", "Portable update applied");
                    {
                        let mut inner = self.inner.borrow_mut();
                        inner.state.phase = Phase::Restarting;
                        inner.state.record.available = false;
                        inner.state.record.mandatory = false;
                        inner.state.record.latest_version = None;
                        inner.state.progress = Some(InstallProgress {
                            stage: InstallStage::Deploying,
                            percent: 100,
                        });
                    }
                    self.save();
                }
                Ok(Some(PortableCompletion::Canceled)) => {
                    crate::diagnostics::event("store_update_canceled", "Portable operation canceled");
                    let mut inner = self.inner.borrow_mut();
                    inner.state.phase = Phase::Canceled;
                    inner.state.retry_at = None;
                    inner.state.failure = None;
                    inner.state.progress = None;
                }
                Err(error) => {
                    crate::diagnostics::event("store_update_failed", &error.diagnostic());
                    let mut inner = self.inner.borrow_mut();
                    if inner.state.phase == Phase::Checking {
                        inner.state.check_failed(error, Instant::now());
                    } else {
                        inner.state.phase = Phase::UpdateFailed;
                        inner.state.failure = Some(error);
                        inner.state.progress = None;
                    }
                }
            }
        }
        let pending = self.inner.borrow_mut().pending.take();
        if let Some(pending) = pending {
            self.in_api.set(true);
            let result = pending.poll();
            self.in_api.set(false);
            match result {
                Ok(None) => {
                    let progress = pending.progress();
                    let mut inner = self.inner.borrow_mut();
                    if let Some(progress) = progress {
                        inner.state.progress = Some(progress);
                    }
                    inner.pending = Some(pending);
                }
                Ok(Some(Completion::Checked { updates, mandatory })) => {
                    let available = !updates.is_empty();
                    let can_silent = if available && mandatory {
                        self.can_silently_download()
                    } else {
                        false
                    };
                    let (auto_started, start_download) = {
                        let mut inner = self.inner.borrow_mut();
                        let auto_started = inner.state.checked_with_mandatory(
                            available,
                            mandatory,
                            can_silent,
                            local_day(),
                        );
                        inner.updates = updates;
                        (
                            auto_started,
                            inner.state.phase == Phase::AwaitingPreparation && !self.restart_ready(),
                        )
                    };
                    if available && mandatory {
                        crate::diagnostics::event(
                            "store_mandatory_update_detected",
                            if auto_started {
                                "auto_silent"
                            } else if can_silent {
                                "already_attempted"
                            } else {
                                "prompt_only"
                            },
                        );
                    }
                    self.save();
                    if start_download {
                        self.start_download();
                    }
                }
                Ok(Some(Completion::Downloaded)) => {
                    let mut inner = self.inner.borrow_mut();
                    inner.state.phase = Phase::AwaitingPreparation;
                    inner.state.downloaded = true;
                    inner.state.failure = None;
                    inner.state.progress = None;
                }
                Ok(Some(Completion::Installed)) => {
                    crate::diagnostics::event("store_update_installed", "Store operation completed");
                    let mut inner = self.inner.borrow_mut();
                    inner.state.phase = Phase::Installed;
                    inner.state.record.available = false;
                    inner.state.record.mandatory = false;
                    inner.state.auto_mandatory_active = false;
                    inner.state.downloaded = false;
                    inner.state.progress = Some(InstallProgress {
                        stage: InstallStage::Deploying,
                        percent: 100,
                    });
                    // 保留 `RegisterApplicationRestart` 登记，优先让 Windows Restart Manager
                    // 在完成新包注册后优雅关闭本进程并拉起新版本；仅超时仍未被系统关闭时才启用助手兜底。
                    inner.installed_at = Some(Instant::now());
                    drop(inner);
                    self.save();
                }
                Ok(Some(Completion::Canceled)) => {
                    crate::diagnostics::event("store_update_canceled", "Store operation canceled");
                    let installing = self.installing();
                    let mut inner = self.inner.borrow_mut();
                    inner.state.phase = Phase::Canceled;
                    inner.state.retry_at = None;
                    inner.state.failure = None;
                    inner.state.progress = None;
                    inner.state.downloaded = false;
                    inner.state.auto_mandatory_active = false;
                    drop(inner);
                    if installing {
                        self.cancel_update_watcher();
                        api::unregister_restart();
                    }
                }
                Err(error) => {
                    crate::diagnostics::event("store_update_failed", &error.diagnostic());
                    let mut inner = self.inner.borrow_mut();
                    let installing = inner.state.phase == Phase::Installing;
                    inner.state.downloaded = false;
                    inner.state.auto_mandatory_active = false;
                    if inner.state.phase == Phase::Checking {
                        inner.state.check_failed(error, Instant::now());
                    } else {
                        inner.state.phase = Phase::UpdateFailed;
                        inner.state.failure = Some(error);
                        inner.state.progress = None;
                    }
                    drop(inner);
                    if installing {
                        self.cancel_update_watcher();
                        api::unregister_restart();
                    }
                }
            }
        }
        if self.inner.borrow_mut().state.take_pending_update() {
            self.start_check(CheckKind::BeforeUpdate);
        }
        if auto_check_enabled && self.inner.borrow().state.retry_due(Instant::now()) {
            self.start_check(CheckKind::Automatic);
        }
        let fallback_restart_due = {
            let inner = self.inner.borrow();
            inner.state.phase == Phase::Installed
                && self.restart.borrow().is_none()
                && inner
                    .installed_at
                    .is_some_and(|at| at.elapsed() >= RESTART_MANAGER_GRACE)
        };
        if fallback_restart_due {
            self.restart();
        }
        let restart = self.restart.borrow_mut().take();
        if let Some(mut job) = restart {
            match job.poll() {
                Ok(false) => { self.restart.replace(Some(job)); }
                Ok(true) => {
                    api::unregister_restart();
                    self.inner.borrow_mut().state.phase = Phase::Restarting;
                }
                Err(error) => self.restart_failed(&error),
            }
        }
        before != self.view()
    }

    pub fn shutdown(&self) {
        self.restart.replace(None);
        if self.installing() {
            // 安装/重启阶段退出时保留预武装监视器，由系统或监视器接管拉起新版本。
            let _ = self.watcher.borrow_mut().take();
        } else {
            self.cancel_update_watcher();
        }
        let pending = self.inner.borrow_mut().pending.take();
        if let Some(pending) = pending {
            if !self.installing() {
                pending.cancel();
            }
        }
        let portable_pending = self.inner.borrow_mut().portable_pending.take();
        if let Some(pending) = portable_pending {
            if !self.installing() {
                pending.cancel();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_action_survives_recreated_consumer_and_ignores_acknowledged_files() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("xbattery-recovered-claim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let action = PendingAction::OpenFeedback(local_day(), 31);
        let path = dir.join("0001.act");
        std::fs::write(&path, action.encode()).unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(2 | 4).open(&path).unwrap();
        for _ in 0..2 {
            let mut consumer = PendingActionConsumer::new(dir.clone());
            assert_eq!(consumer.take(), None);
            assert!(consumer.claimed.as_ref().is_some_and(|path| path.exists()));
        }
        drop(lock);
        let mut restarted = PendingActionConsumer::new(dir.clone());
        assert_eq!(restarted.take(), Some(action));
        assert_eq!(restarted.take(), None);
        std::fs::write(dir.join("0002.act.claim-1-0.done"), action.encode()).unwrap();
        std::fs::write(dir.join("unrelated.tmp"), action.encode()).unwrap();
        assert_eq!(PendingActionConsumer::new(dir.clone()).take(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_or_invalid_cache_has_no_cached_update() {
        let missing = crate::paths::cache_dir().join("missing-store-update-cache-test.json");
        let loaded = load_record(&missing, "1.4.8");
        assert_eq!(loaded.schema, 1);
        assert!(!loaded.available);
        assert!(loaded.auto_check_day.is_none());
    }

    #[test]
    fn all_store_links_use_official_protocol_and_the_existing_product() {
        assert_eq!(
            PRODUCT_URL,
            "ms-windows-store://pdp/?ProductId=9NRC8HCD4BZ7"
        );
        assert_eq!(
            REVIEW_URL,
            "ms-windows-store://review/?ProductId=9NRC8HCD4BZ7"
        );
        assert_eq!(UPDATES_URL, "ms-windows-store://downloadsandupdates");
    }

    #[test]
    fn installation_waits_for_restart_manager_minimum_runtime() {
        let mut controller = Controller::for_test_phase(Phase::Preparing);
        controller.created_at = Instant::now();
        assert!(!controller.restart_ready());
        assert!(controller.restart_wait_secs().is_some_and(|secs| (1..=60).contains(&secs)));
        assert_eq!(controller.view().restart_wait_secs, controller.restart_wait_secs());
        controller.install(false);
        assert_eq!(controller.view().phase, Phase::Preparing);
        assert!(controller.inner.borrow().pending.is_none());
        controller.created_at -= Duration::from_secs(60);
        assert!(controller.restart_ready());
        assert_eq!(controller.restart_wait_secs(), None);
        assert_eq!(controller.view().restart_wait_secs, None);
    }

    #[test]
    fn download_phase_is_not_installing_and_can_be_canceled() {
        let controller = Controller::for_test_phase(Phase::Downloading);
        assert!(!controller.installing());
        assert!(controller.view().phase.busy());
        controller.cancel();
        assert_eq!(controller.view().phase, Phase::Canceled);
        assert!(!controller.view().downloaded);
    }

    #[test]
    fn installed_phase_waits_for_restart_manager_grace_before_fallback_restart() {
        let controller = Controller::for_test_phase(Phase::Installed);
        controller.inner.borrow_mut().installed_at = Some(Instant::now());
        // 宽限期内不抢跑重启助手，保留系统 Restart Manager 接管机会。
        controller.tick(true);
        assert_eq!(controller.view().phase, Phase::Installed);
        assert!(controller.restart.borrow().is_none());
        // 超过宽限期仍未被系统关闭时，进入兜底重启路径（测试环境无包身份会记录为 RestartFailed）。
        controller.inner.borrow_mut().installed_at =
            Some(Instant::now() - RESTART_MANAGER_GRACE - Duration::from_secs(1));
        controller.tick(true);
        assert_eq!(controller.view().phase, Phase::RestartFailed);
    }

    #[test]
    fn offline_dismiss_persists_dismissed_day_without_losing_cached_availability() {
        let path = std::env::temp_dir().join(format!(
            "xbattery-store-dismiss-offline-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let mut cached = Record::default().for_version("1.5.10");
        cached.available = true;
        cached.notified_day = Some(20261207);
        save_record(&path, &cached);

        dismiss_offline_at(&path, "1.5.10", 20261207).unwrap();
        let reloaded = load_record(&path, "1.5.10");
        let _ = std::fs::remove_file(&path);

        assert!(reloaded.available);
        assert_eq!(reloaded.dismissed_day, Some(20261207));
        assert_eq!(reloaded.notified_day, Some(20261207));
    }

    #[test]
    fn pending_action_handoff_roundtrips_and_consumes_multiple_independent_actions() {
        let dir = std::env::temp_dir().join(format!(
            "xbattery-store-pending-queue-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let today = local_day();

        // F2 回归：消费前先后持久化不同动作（UpdateNow 与 OpenFeedback），各自独立入队不互相覆盖，
        // 统一消费入口按 FIFO 顺序将两条动作全部执行。
        save_pending_action_in(&dir, PendingAction::UpdateNow(today)).unwrap();
        save_pending_action_in(&dir, PendingAction::OpenFeedback(today, 18)).unwrap();
        let controller = Controller::for_test_phase(Phase::Checking);
        *controller.pending_actions.borrow_mut() = PendingActionConsumer::new(dir.clone());
        assert_eq!(controller.consume_pending_action(), Some(18));
        assert!(controller.inner.borrow().state.pending_update);
        assert_eq!(controller.inner.borrow().state.check_kind, CheckKind::BeforeUpdate);

        // 旧日期的 UpdateNow 不应被误触发；同日 Dismiss 应写入状态并清理队列文件。
        save_pending_action_in(&dir, PendingAction::UpdateNow(20200101)).unwrap();
        let stale = Controller::for_test_phase(Phase::Idle);
        *stale.pending_actions.borrow_mut() = PendingActionConsumer::new(dir.clone());
        assert_eq!(stale.consume_pending_action(), None);
        assert!(!stale.inner.borrow().state.pending_update);

        save_pending_action_in(&dir, PendingAction::Dismiss(today)).unwrap();
        let mut dismiss_ctrl = Controller::for_test_phase(Phase::Available);
        dismiss_ctrl.path = std::env::temp_dir().join(format!(
            "xbattery-store-pending-cache-{}.json",
            std::process::id()
        ));
        *dismiss_ctrl.pending_actions.borrow_mut() = PendingActionConsumer::new(dir.clone());
        assert_eq!(dismiss_ctrl.consume_pending_action(), None);
        let _ = std::fs::remove_file(&dismiss_ctrl.path);
        assert_eq!(dismiss_ctrl.inner.borrow().state.record.dismissed_day, Some(today));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pending_action_atomic_claim_preserves_concurrent_write_and_recovers_from_locks() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = std::env::temp_dir().join(format!(
            "xbattery-store-claim-race-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let today = local_day();

        let only_act = |d: &std::path::Path| -> PathBuf {
            std::fs::read_dir(d)
                .unwrap()
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| p.extension().and_then(|ext| ext.to_str()) == Some("act"))
                .unwrap()
        };

        // 1. 消费者认领旧动作 A 后、清理前，生产者通过真实 write_atomic 入队新动作 B：
        // 清理 A 绝不能误删 B，后续消费必须仍能取到 B。
        save_pending_action_in(&dir, PendingAction::Dismiss(today)).unwrap();
        let mut consumer = PendingActionConsumer::new(dir.clone());
        let first_file = only_act(&dir);
        let claimed = claim_pending_action_at(&first_file).expect("should claim action A");
        consumer.claimed = Some(claimed.clone());
        save_pending_action_in(&dir, PendingAction::UpdateNow(today)).unwrap();
        assert_eq!(consumer.take(), Some(PendingAction::Dismiss(today)));
        assert!(!claimed.exists());
        assert_eq!(consumer.take(), Some(PendingAction::UpdateNow(today)));
        assert_eq!(consumer.take(), None);

        // 2. 真实 Windows 文件句柄共享读写但禁止删除（无 FILE_SHARE_DELETE）：
        // 无法原子认领时必须返回 None，不得反复消费未取得所有权的旧动作；释放句柄后再正常消费一次。
        save_pending_action_in(&dir, PendingAction::UpdateNow(today)).unwrap();
        let locked_file = only_act(&dir);
        let no_delete = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x0000_0001 | 0x0000_0002)
            .open(&locked_file)
            .unwrap();
        assert_eq!(consumer.take(), None);
        assert_eq!(consumer.take(), None);
        assert!(locked_file.exists());
        drop(no_delete);

        assert_eq!(consumer.take(), Some(PendingAction::UpdateNow(today)));
        assert_eq!(consumer.take(), None);

        // 3. 真实 Windows 文件句柄允许重命名但暂时禁止读取（仅 FILE_SHARE_WRITE | FILE_SHARE_DELETE）：
        // rename 认领成功但 read_to_string 返回错误 32 时，绝不能删除认领文件；释放句柄后应自动恢复读取。
        save_pending_action_in(&dir, PendingAction::UpdateNow(today)).unwrap();
        let unreadable_file = only_act(&dir);
        let no_read = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x0000_0002 | 0x0000_0004)
            .open(&unreadable_file)
            .unwrap();
        assert_eq!(consumer.take(), None);
        let retained = consumer.claimed.clone().expect("claimed path must be retained for retry");
        assert!(retained.exists(), "transient read error must not delete claimed file");
        drop(no_read);

        assert_eq!(consumer.take(), Some(PendingAction::UpdateNow(today)));
        assert!(consumer.claimed.is_none());
        assert!(!retained.exists());

        // 4. 取消更新后收到迟到的唤醒信号（或先唤醒消费、取消后再 tick），绝不得再次触发更新。
        save_pending_action_in(&dir, PendingAction::UpdateNow(today)).unwrap();
        let ctrl = Controller::for_test_phase(Phase::Checking);
        *ctrl.pending_actions.borrow_mut() = PendingActionConsumer::new(dir.clone());
        ctrl.consume_pending_action();
        assert!(ctrl.inner.borrow().state.pending_update);
        ctrl.cancel();
        assert_eq!(ctrl.view().phase, Phase::Canceled);
        assert!(!ctrl.inner.borrow().state.pending_update);
        ctrl.consume_pending_action();
        assert_eq!(ctrl.view().phase, Phase::Canceled);
        assert!(!ctrl.inner.borrow().state.pending_update);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
