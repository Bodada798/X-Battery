use std::ffi::c_void;
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::io::FromRawHandle;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Storage::Packaging::Appx::GetCurrentApplicationUserModelId;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Shell::{
    ApplicationActivationManager, IApplicationActivationManager, AO_NONE,
};

pub const HELPER_ARG: &str = "--complete-update-restart";
const HELPER_BACKGROUND_FLAG: &str = "--background";
const HELPER_WATCH_FLAG: &str = "--watch-update";
const STAGED_HELPER_PREFIX: &str = "store-restart-helper-";
const AUMID_PREFIX: &str = "Sonder.RBattery_";
const AUMID_SUFFIX: &str = "!App";

const READY: u8 = 1;
const SIGNAL_GO: u8 = 1;
const SIGNAL_CANCEL: u8 = 2;

const APPMODEL_ERROR_NO_APPLICATION: u32 = 15703;
const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PROC_THREAD_ATTRIBUTE_HANDLE_LIST: usize = 0x0002_0002;
const PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY: usize = 0x0002_0012;
const PROCESS_CREATION_DESKTOP_APP_BREAKAWAY_OVERRIDE: u32 = 0x0000_0004;
const SYNCHRONIZE: u32 = 0x0010_0000;

const MANUAL_RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(2)];
const WATCH_RETRY_DELAYS: [Duration; 11] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(2),
    Duration::from_secs(2),
    Duration::from_secs(2),
    Duration::from_secs(3),
    Duration::from_secs(3),
    Duration::from_secs(3),
    Duration::from_secs(3),
    Duration::from_secs(3),
    Duration::from_secs(3),
];

#[repr(C)]
struct SecurityAttributes {
    length: u32,
    security_descriptor: *mut c_void,
    inherit_handle: i32,
}

#[repr(C)]
struct StartupInfoW {
    cb: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32,
    y: u32,
    x_size: u32,
    y_size: u32,
    x_count_chars: u32,
    y_count_chars: u32,
    fill_attribute: u32,
    flags: u32,
    show_window: u16,
    cb_reserved2: u16,
    lp_reserved2: *mut u8,
    std_input: crate::win32::Handle,
    std_output: crate::win32::Handle,
    std_error: crate::win32::Handle,
}

#[repr(C)]
struct StartupInfoExW {
    startup_info: StartupInfoW,
    attribute_list: *mut c_void,
}

#[repr(C)]
struct ProcessInformation {
    process: crate::win32::Handle,
    thread: crate::win32::Handle,
    process_id: u32,
    thread_id: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreatePipe(
        read_pipe: *mut crate::win32::Handle,
        write_pipe: *mut crate::win32::Handle,
        pipe_attributes: *const SecurityAttributes,
        size: u32,
    ) -> i32;
    fn SetHandleInformation(handle: crate::win32::Handle, mask: u32, flags: u32) -> i32;
    fn InitializeProcThreadAttributeList(
        attribute_list: *mut c_void,
        attribute_count: u32,
        flags: u32,
        size: *mut usize,
    ) -> i32;
    fn UpdateProcThreadAttribute(
        attribute_list: *mut c_void,
        flags: u32,
        attribute: usize,
        value: *mut c_void,
        size: usize,
        previous_value: *mut c_void,
        return_size: *mut usize,
    ) -> i32;
    fn DeleteProcThreadAttributeList(attribute_list: *mut c_void);
    fn CreateProcessW(
        application_name: *const u16,
        command_line: *mut u16,
        process_attributes: *const SecurityAttributes,
        thread_attributes: *const SecurityAttributes,
        inherit_handles: i32,
        creation_flags: u32,
        environment: *mut c_void,
        current_directory: *const u16,
        startup_info: *const StartupInfoW,
        process_information: *mut ProcessInformation,
    ) -> i32;
    fn TerminateProcess(process: crate::win32::Handle, exit_code: u32) -> i32;
    fn OpenMutexW(desired_access: u32, inherit_handle: i32, name: *const u16) -> crate::win32::Handle;
}

struct OwnedHandle(crate::win32::Handle);

impl OwnedHandle {
    fn is_valid(&self) -> bool {
        !self.0.is_null() && self.0 != crate::win32::INVALID_HANDLE_VALUE
    }

    fn into_raw(self) -> crate::win32::Handle {
        let raw = self.0;
        std::mem::forget(self);
        raw
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if self.is_valid() {
            unsafe {
                crate::win32::CloseHandle(self.0);
            }
        }
    }
}

struct AttrList {
    _buffer: Vec<u64>,
    ptr: *mut c_void,
}

impl AttrList {
    fn new(count: u32) -> Result<Self, String> {
        let mut size = 0usize;
        unsafe {
            InitializeProcThreadAttributeList(std::ptr::null_mut(), count, 0, &mut size);
        }
        if size == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut buffer = vec![0u64; size.div_ceil(8)];
        let ptr = buffer.as_mut_ptr() as *mut c_void;
        let ok = unsafe { InitializeProcThreadAttributeList(ptr, count, 0, &mut size) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(Self {
            _buffer: buffer,
            ptr,
        })
    }

    fn update(&mut self, attribute: usize, value: *mut c_void, size: usize) -> Result<(), String> {
        let ok = unsafe {
            UpdateProcThreadAttribute(
                self.ptr,
                0,
                attribute,
                value,
                size,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}

impl Drop for AttrList {
    fn drop(&mut self) {
        unsafe {
            DeleteProcThreadAttributeList(self.ptr);
        }
    }
}

fn com_failure(error: windows::core::Error) -> String {
    format!("HRESULT=0x{:08X}", error.code().0 as u32)
}

fn quote_windows_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '"')) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..backslashes * 2 + 1 {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            _ => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    for _ in 0..backslashes * 2 {
        out.push('\\');
    }
    out.push('"');
    out
}

fn build_command_line(exe: &Path, args: &[&str]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(quote_windows_arg(&exe.to_string_lossy()));
    for arg in args {
        parts.push(quote_windows_arg(arg));
    }
    parts.join(" ")
}

fn strip_extended_prefix(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        if !stripped.starts_with("UNC\\") && stripped.as_bytes().get(1) == Some(&b':') {
            return PathBuf::from(stripped);
        }
    }
    path
}

fn stage_helper_executable_in(dir: &Path, source: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let staged = dir.join(format!("{STAGED_HELPER_PREFIX}{}.exe", std::process::id()));
    let temp = dir.join(format!("{STAGED_HELPER_PREFIX}{}.tmp", std::process::id()));
    std::fs::copy(source, &temp).map_err(|error| error.to_string())?;
    let _ = std::fs::remove_file(&staged);
    if std::fs::rename(&temp, &staged).is_err() {
        let _ = std::fs::remove_file(&temp);
        std::fs::copy(source, &staged).map_err(|error| error.to_string())?;
    }
    let resolved = std::fs::canonicalize(&staged).unwrap_or(staged);
    Ok(strip_extended_prefix(resolved))
}

/// 清理上一次商店更新暂存在缓存目录中的重启监视器副本。
pub fn cleanup_staged_helpers() {
    cleanup_staged_helpers_in(&crate::paths::cache_dir());
}

fn cleanup_staged_helpers_in(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with(STAGED_HELPER_PREFIX)
            && (name.ends_with(".exe") || name.ends_with(".tmp"))
        {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn create_inheritable_pipe() -> Result<(OwnedHandle, OwnedHandle), String> {
    let sa = SecurityAttributes {
        length: std::mem::size_of::<SecurityAttributes>() as u32,
        security_descriptor: std::ptr::null_mut(),
        inherit_handle: 1,
    };
    let mut read = std::ptr::null_mut();
    let mut write = std::ptr::null_mut();
    let ok = unsafe { CreatePipe(&mut read, &mut write, &sa, 0) };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok((OwnedHandle(read), OwnedHandle(write)))
}

fn spawn_with_pipes(
    exe: &Path,
    args: &[&str],
    breakaway: bool,
) -> Result<(OwnedHandle, File, File), String> {
    let (stdin_read, stdin_write) = create_inheritable_pipe()?;
    let (stdout_read, stdout_write) = create_inheritable_pipe()?;
    // 父进程端句柄绝不能被子进程继承，否则父进程被杀时子进程读不到 EOF。
    for handle in [stdin_write.0, stdout_read.0] {
        let ok = unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }

    let app_wide = crate::win32::to_wide(&exe.to_string_lossy());
    let cmd_text = build_command_line(exe, args);
    let mut inherit_handles = [stdin_read.0, stdout_write.0];

    let mut try_spawn = |use_breakaway: bool| -> Result<ProcessInformation, String> {
        let mut cmd_wide = crate::win32::to_wide(&cmd_text);
        let mut attr_list = AttrList::new(if use_breakaway { 2 } else { 1 })?;
        attr_list.update(
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            inherit_handles.as_mut_ptr() as *mut c_void,
            std::mem::size_of_val(&inherit_handles),
        )?;
        let mut policy = PROCESS_CREATION_DESKTOP_APP_BREAKAWAY_OVERRIDE;
        if use_breakaway {
            attr_list.update(
                PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY,
                &mut policy as *mut u32 as *mut c_void,
                std::mem::size_of::<u32>(),
            )?;
        }
        let mut si = StartupInfoExW {
            startup_info: StartupInfoW {
                cb: std::mem::size_of::<StartupInfoExW>() as u32,
                reserved: std::ptr::null_mut(),
                desktop: std::ptr::null_mut(),
                title: std::ptr::null_mut(),
                x: 0,
                y: 0,
                x_size: 0,
                y_size: 0,
                x_count_chars: 0,
                y_count_chars: 0,
                fill_attribute: 0,
                flags: STARTF_USESTDHANDLES,
                show_window: 0,
                cb_reserved2: 0,
                lp_reserved2: std::ptr::null_mut(),
                std_input: stdin_read.0,
                std_output: stdout_write.0,
                std_error: std::ptr::null_mut(),
            },
            attribute_list: attr_list.ptr,
        };
        let mut pi = ProcessInformation {
            process: std::ptr::null_mut(),
            thread: std::ptr::null_mut(),
            process_id: 0,
            thread_id: 0,
        };
        let ok = unsafe {
            CreateProcessW(
                app_wide.as_ptr(),
                cmd_wide.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW,
                std::ptr::null_mut(),
                std::ptr::null(),
                &mut si.startup_info as *mut StartupInfoW,
                &mut pi,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(pi)
    };

    let pi = if breakaway {
        match try_spawn(true) {
            Ok(pi) => pi,
            Err(_) => try_spawn(false)?,
        }
    } else {
        try_spawn(false)?
    };
    let _thread = OwnedHandle(pi.thread);
    let process = OwnedHandle(pi.process);
    // 立刻关闭父进程侧的子端句柄，确保子进程退出时 stdout 立即返回 EOF。
    drop(stdin_read);
    drop(stdout_write);
    let stdin_file = unsafe { File::from_raw_handle(stdin_write.into_raw()) };
    let stdout_file = unsafe { File::from_raw_handle(stdout_read.into_raw()) };
    Ok((process, stdin_file, stdout_file))
}

pub struct Job {
    process: OwnedHandle,
    stdin: Option<File>,
    ready: Receiver<Result<(), String>>,
    started: Instant,
    armed: bool,
    watch_mode: bool,
    canceled: bool,
}

impl Job {
    fn spawn(hidden: bool, watch_mode: bool) -> Result<Self, String> {
        let application = application_id()?;
        let pid = std::process::id().to_string();
        let current = std::env::current_exe().map_err(|error| error.to_string())?;
        let executable = if watch_mode {
            stage_helper_executable_in(&crate::paths::cache_dir(), &current).unwrap_or(current)
        } else {
            current
        };
        let mut args = vec![HELPER_ARG, pid.as_str(), application.as_str()];
        if hidden {
            args.push(HELPER_BACKGROUND_FLAG);
        }
        if watch_mode {
            args.push(HELPER_WATCH_FLAG);
        }
        let (process, stdin, mut stdout) = spawn_with_pipes(&executable, &args, watch_mode)?;
        let (sender, ready) = mpsc::channel();
        std::thread::spawn(move || {
            let mut byte = [0];
            let result = stdout
                .read_exact(&mut byte)
                .map_err(|error| error.to_string())
                .and_then(|_| {
                    if byte == [READY] {
                        Ok(())
                    } else {
                        Err("Invalid restart acknowledgement".into())
                    }
                });
            let _ = sender.send(result);
        });
        Ok(Self {
            process,
            stdin: Some(stdin),
            ready,
            started: Instant::now(),
            armed: false,
            watch_mode,
            canceled: false,
        })
    }

    /// 显式重启（安装完成后宽限期到期或用户点击手动重启）。
    pub fn start(hidden: bool) -> Result<Self, String> {
        Self::spawn(hidden, false)
    }

    /// 安装前预武装的脱离包身份监视器：即便 Windows Store 以
    /// `ForceTargetApplicationShutdownOption` 直接强杀主进程，监视器也能存活并拉起新版本。
    pub fn start_watch(hidden: bool) -> Result<Self, String> {
        Self::spawn(hidden, true)
    }

    /// 非阻塞轮询显式重启助手就绪，就绪后发送 `SIGNAL_GO` 放行重启。
    pub fn poll(&mut self) -> Result<bool, String> {
        match self.ready.try_recv() {
            Ok(result) => {
                result?;
                self.authorize_restart()?;
                Ok(true)
            }
            Err(TryRecvError::Empty) if self.started.elapsed() < Duration::from_secs(10) => {
                Ok(false)
            }
            Err(_) => Err("Restart helper did not become ready".into()),
        }
    }

    /// 阻塞等待预武装监视器完成就绪握手（有严格上限，不卡主线程）。
    pub fn wait_ready(&mut self, timeout: Duration) -> Result<(), String> {
        match self.ready.recv_timeout(timeout) {
            Ok(result) => {
                result?;
                self.armed = true;
                Ok(())
            }
            Err(_) => Err("Restart watcher did not become ready".into()),
        }
    }

    /// 显式授权监视器在父进程退出后拉起新版本（用于商店返回 `Installed` 且宽限期已过）。
    pub fn authorize_restart(&mut self) -> Result<(), String> {
        let mut input = self.stdin.take().ok_or("Missing restart channel")?;
        input
            .write_all(&[SIGNAL_GO])
            .and_then(|_| input.flush())
            .map_err(|error| error.to_string())?;
        self.armed = true;
        Ok(())
    }

    /// 取消预武装监视器（更新失败、取消或无静默权限时调用），确保绝不误重启。
    pub fn cancel(&mut self) {
        self.canceled = true;
        if let Some(mut input) = self.stdin.take() {
            let _ = input.write_all(&[SIGNAL_CANCEL]);
            let _ = input.flush();
        }
        if !self.armed {
            unsafe {
                TerminateProcess(self.process.0, 1);
            }
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if self.watch_mode && self.armed && !self.canceled {
            // 保持脱离包身份的监视器存活；释放 stdin 写端后若父进程正在关闭，监视器将接管重拉。
            let _ = self.stdin.take();
            return;
        }
        if !self.armed {
            unsafe {
                TerminateProcess(self.process.0, 1);
            }
        }
    }
}

fn application_id() -> Result<String, String> {
    let mut length = 0;
    let result = unsafe { GetCurrentApplicationUserModelId(&mut length, None) };
    if result.0 != 122 || !(2..=1024).contains(&length) {
        return Err(format!("Application identity unavailable: {}", result.0));
    }
    let mut buffer = vec![0; length as usize];
    let result = unsafe {
        GetCurrentApplicationUserModelId(&mut length, Some(PWSTR(buffer.as_mut_ptr())))
    };
    if result.0 != 0 {
        return Err(format!("Application identity unavailable: {}", result.0));
    }
    let length = buffer
        .iter()
        .position(|value| *value == 0)
        .ok_or("Invalid application identity")?;
    String::from_utf16(&buffer[..length]).map_err(|error| error.to_string())
}

fn valid_breakaway_aumid(aumid: &str) -> bool {
    if !aumid.starts_with(AUMID_PREFIX) || !aumid.ends_with(AUMID_SUFFIX) || aumid.len() > 128 {
        return false;
    }
    let middle = &aumid[AUMID_PREFIX.len()..aumid.len() - AUMID_SUFFIX.len()];
    !middle.is_empty() && middle.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn verify_target_aumid(aumid: &str, watch_mode: bool) -> Result<(), String> {
    match application_id() {
        Ok(current) if current == aumid => Ok(()),
        Ok(_) => Err("Invalid restart identity".into()),
        Err(_) if watch_mode && valid_breakaway_aumid(aumid) => Ok(()),
        Err(error) => {
            if watch_mode && error.contains(&APPMODEL_ERROR_NO_APPLICATION.to_string()) {
                Err("Invalid breakaway restart identity".into())
            } else {
                Err(error)
            }
        }
    }
}

fn app_already_running() -> bool {
    let name = crate::win32::to_wide(crate::SINGLE_INSTANCE_MUTEX);
    let handle = unsafe { OpenMutexW(SYNCHRONIZE, 0, name.as_ptr()) };
    if handle.is_null() {
        false
    } else {
        unsafe {
            crate::win32::CloseHandle(handle);
        }
        true
    }
}

struct Parent(crate::win32::Handle);
impl Drop for Parent {
    fn drop(&mut self) {
        unsafe {
            crate::win32::CloseHandle(self.0);
        }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WatchDecision {
    Activate { from_kill: bool },
    Canceled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActivationOutcome {
    Activated(u32),
    AlreadyRunning,
}

fn decide_from_signal(signal: std::io::Result<u8>, watch_mode: bool) -> Result<WatchDecision, String> {
    match signal {
        Ok(SIGNAL_GO) => Ok(WatchDecision::Activate { from_kill: false }),
        Ok(SIGNAL_CANCEL) if watch_mode => Ok(WatchDecision::Canceled),
        Err(_) if watch_mode => Ok(WatchDecision::Activate { from_kill: true }),
        _ => Err("Restart canceled".into()),
    }
}

fn await_exit(
    acknowledge: impl FnOnce() -> Result<(), String>,
    authorize: impl FnOnce() -> Result<WatchDecision, String>,
    wait: impl FnOnce() -> bool,
    activate: impl FnOnce(bool) -> Result<(), String>,
) -> Result<(), String> {
    acknowledge()?;
    let from_kill = match authorize()? {
        WatchDecision::Canceled => return Ok(()),
        WatchDecision::Activate { from_kill } => from_kill,
    };
    if !wait() {
        return Err("Previous application did not exit".into());
    }
    activate(from_kill)
}

fn activate_with_policy(
    delays: &[Duration],
    mut already_running: impl FnMut() -> bool,
    mut activate: impl FnMut() -> Result<u32, String>,
    mut pause: impl FnMut(Duration),
) -> Result<ActivationOutcome, String> {
    for attempt in 0..=delays.len() {
        if already_running() {
            return Ok(ActivationOutcome::AlreadyRunning);
        }
        match activate() {
            Ok(pid) => return Ok(ActivationOutcome::Activated(pid)),
            Err(error) if attempt == delays.len() => return Err(error),
            Err(_) => pause(delays[attempt]),
        }
    }
    unreachable!()
}

fn activation_manager() -> Result<IApplicationActivationManager, String> {
    unsafe { CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER) }
        .map_err(com_failure)
}

struct ParsedHelperArgs {
    parent_id: u32,
    aumid: String,
    hidden: bool,
    watch_mode: bool,
}

fn parse_helper_args(arguments: &[String]) -> Result<ParsedHelperArgs, String> {
    if arguments.len() < 3 || arguments.len() > 5 || arguments[0] != HELPER_ARG {
        return Err("Invalid restart arguments".into());
    }
    let parent_id = arguments[1]
        .parse::<u32>()
        .map_err(|error| error.to_string())?;
    let aumid = arguments[2].clone();
    let mut hidden = false;
    let mut watch_mode = false;
    for flag in &arguments[3..] {
        if flag == HELPER_BACKGROUND_FLAG && !hidden {
            hidden = true;
        } else if flag == HELPER_WATCH_FLAG && !watch_mode {
            watch_mode = true;
        } else {
            return Err("Invalid restart arguments".into());
        }
    }
    Ok(ParsedHelperArgs {
        parent_id,
        aumid,
        hidden,
        watch_mode,
    })
}

pub fn helper(arguments: &[String]) -> Result<(), String> {
    let parsed = parse_helper_args(arguments)?;
    if parsed.parent_id == 0 || parsed.parent_id == std::process::id() {
        return Err("Invalid restart identity".into());
    }
    verify_target_aumid(&parsed.aumid, parsed.watch_mode)?;
    let handle = unsafe { crate::win32::OpenProcess(SYNCHRONIZE, 0, parsed.parent_id) };
    if handle.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let parent = Parent(handle);
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }.map_err(com_failure)?;
    let _apartment = Apartment;
    let _manager = activation_manager()?;
    let application = crate::win32::to_wide(&parsed.aumid);
    let restart = crate::win32::to_wide(if parsed.hidden {
        super::RESTART_BACKGROUND_ARG
    } else {
        super::RESTART_ARG
    });
    let delays: &[Duration] = if parsed.watch_mode {
        &WATCH_RETRY_DELAYS
    } else {
        &MANUAL_RETRY_DELAYS
    };
    let interactive_retry = !parsed.hidden && !parsed.watch_mode;
    await_exit(
        || {
            std::io::stdout()
                .write_all(&[READY])
                .and_then(|_| std::io::stdout().flush())
                .map_err(|error| error.to_string())
        },
        || {
            let mut byte = [0];
            let read = std::io::stdin().read_exact(&mut byte).map(|()| byte[0]);
            decide_from_signal(read, parsed.watch_mode)
        },
        || unsafe { crate::win32::WaitForSingleObject(parent.0, 60_000) == 0 },
        |from_kill| {
            // 留出缓冲等待 AppXDeploymentServer 完成新包注册及 Restart Manager 接管机会。
            let settle = if from_kill {
                Duration::from_millis(2500)
            } else {
                Duration::from_millis(1500)
            };
            std::thread::sleep(settle);
            loop {
                let result = activate_with_policy(
                    delays,
                    app_already_running,
                    || {
                        let manager = activation_manager()?;
                        unsafe {
                            manager.ActivateApplication(
                                PCWSTR(application.as_ptr()),
                                PCWSTR(restart.as_ptr()),
                                AO_NONE,
                            )
                        }
                        .map_err(com_failure)
                    },
                    std::thread::sleep,
                );
                match result {
                    Ok(ActivationOutcome::Activated(pid)) => {
                        let mode = if parsed.watch_mode {
                            if from_kill { "watch_kill" } else { "watch_go" }
                        } else {
                            "manual"
                        };
                        crate::diagnostics::event(
                            "store_restart_activated",
                            &format!("pid={pid} mode={mode}"),
                        );
                        return Ok(());
                    }
                    Ok(ActivationOutcome::AlreadyRunning) => {
                        crate::diagnostics::event(
                            "store_restart_already_running",
                            "existing instance detected",
                        );
                        return Ok(());
                    }
                    Err(error) => {
                        crate::diagnostics::event("store_restart_failed", &error);
                        if !interactive_retry {
                            return Err(error);
                        }
                        let message = crate::win32::to_wide(&format!(
                            "{}\n{error}",
                            crate::ui::feedback::text(
                                "更新已安装，重新打开失败。",
                                "Update installed. Unable to reopen the app."
                            )
                        ));
                        let title = crate::win32::to_wide("X-Battery");
                        let choice = unsafe {
                            crate::win32::MessageBoxW(
                                std::ptr::null_mut(),
                                message.as_ptr(),
                                title.as_ptr(),
                                0x15,
                            )
                        };
                        if choice != 4 {
                            return Err(error);
                        }
                    }
                }
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn activation_waits_for_readiness_authorization_and_parent_exit() {
        let events = RefCell::new(Vec::new());
        await_exit(
            || {
                events.borrow_mut().push("ready");
                Ok(())
            },
            || {
                events.borrow_mut().push("authorized");
                Ok(WatchDecision::Activate { from_kill: false })
            },
            || {
                events.borrow_mut().push("exited");
                true
            },
            |from_kill| {
                assert!(!from_kill);
                events.borrow_mut().push("activated");
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            *events.borrow(),
            ["ready", "authorized", "exited", "activated"]
        );
    }

    #[test]
    fn failed_preparation_canceled_parent_and_exit_timeout_never_activate() {
        assert!(await_exit(|| Err("failed".into()), || panic!(), || panic!(), |_| panic!()).is_err());
        assert!(await_exit(|| Ok(()), || Err("canceled".into()), || panic!(), |_| panic!()).is_err());
        assert!(await_exit(
            || Ok(()),
            || Ok(WatchDecision::Activate { from_kill: false }),
            || false,
            |_| panic!()
        )
        .is_err());
        assert_eq!(
            await_exit(
                || Ok(()),
                || Ok(WatchDecision::Activate { from_kill: true }),
                || true,
                |from_kill| {
                    assert!(from_kill);
                    Err("activation failed".into())
                }
            ),
            Err("activation failed".into())
        );
        // 监视模式下收到 CANCEL 必须直接返回 Ok 且永不等待或激活。
        await_exit(
            || Ok(()),
            || Ok(WatchDecision::Canceled),
            || panic!("canceled watcher must not wait"),
            |_| panic!("canceled watcher must not activate"),
        )
        .unwrap();
    }

    #[test]
    fn watch_signal_mapping_handles_go_cancel_and_store_kill_eof() {
        let eof = || Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "eof"));
        assert_eq!(
            decide_from_signal(Ok(SIGNAL_GO), true),
            Ok(WatchDecision::Activate { from_kill: false })
        );
        assert_eq!(
            decide_from_signal(Ok(SIGNAL_CANCEL), true),
            Ok(WatchDecision::Canceled)
        );
        assert_eq!(
            decide_from_signal(eof(), true),
            Ok(WatchDecision::Activate { from_kill: true })
        );
        // 非监视模式：EOF 与 CANCEL 一律视为取消报错，不触发重启。
        assert!(decide_from_signal(eof(), false).is_err());
        assert!(decide_from_signal(Ok(SIGNAL_CANCEL), false).is_err());
        assert_eq!(
            decide_from_signal(Ok(SIGNAL_GO), false),
            Ok(WatchDecision::Activate { from_kill: false })
        );
    }

    #[test]
    fn activation_retries_respect_already_running_and_stop_after_success() {
        let mut attempts = 0;
        let mut delays = Vec::new();
        let result = activate_with_policy(
            &MANUAL_RETRY_DELAYS,
            || false,
            || {
                attempts += 1;
                if attempts == 2 {
                    Ok(42)
                } else {
                    Err("busy".into())
                }
            },
            |delay| delays.push(delay),
        );
        assert_eq!(result, Ok(ActivationOutcome::Activated(42)));
        assert_eq!(attempts, 2);
        assert_eq!(delays, [Duration::from_secs(1)]);

        // Restart Manager 已提前拉起新版本时，绝不重复激活。
        let mut called = 0;
        let skipped = activate_with_policy(
            &WATCH_RETRY_DELAYS,
            || true,
            || {
                called += 1;
                Ok(99)
            },
            |_| panic!("should not pause when already running"),
        );
        assert_eq!(skipped, Ok(ActivationOutcome::AlreadyRunning));
        assert_eq!(called, 0);

        // 重试中途检测到已有实例（例如系统在 1 秒后完成了拉起）立即停止。
        let mut checks = 0;
        let mid_skip = activate_with_policy(
            &WATCH_RETRY_DELAYS,
            || {
                checks += 1;
                checks >= 2
            },
            || Err("deploying".into()),
            |_| {},
        );
        assert_eq!(mid_skip, Ok(ActivationOutcome::AlreadyRunning));
    }

    #[test]
    fn breakaway_aumid_matches_manifest_identity_and_rejects_foreign_apps() {
        assert!(include_str!("../../msix/package.props.psd1")
            .contains("IdentityName = 'Sonder.RBattery'"));
        assert!(valid_breakaway_aumid("Sonder.RBattery_wm3rvpzgxb7kt!App"));
        assert!(!valid_breakaway_aumid("Sonder.RBattery_!App"));
        assert!(!valid_breakaway_aumid("Sonder.RBattery_wm3rvpzgxb7kt!Other"));
        assert!(!valid_breakaway_aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"));
        assert!(!valid_breakaway_aumid("Sonder.RBattery_wm3rvpzgxb7kt!App & calc"));
    }

    #[test]
    fn helper_arg_parsing_and_staging_cleanup_roundtrip() {
        let parsed = parse_helper_args(&[
            HELPER_ARG.into(),
            "1234".into(),
            "Sonder.RBattery_wm3rvpzgxb7kt!App".into(),
            HELPER_BACKGROUND_FLAG.into(),
            HELPER_WATCH_FLAG.into(),
        ])
        .unwrap();
        assert_eq!(parsed.parent_id, 1234);
        assert!(parsed.hidden && parsed.watch_mode);
        assert!(parse_helper_args(&[HELPER_ARG.into(), "1234".into()]).is_err());

        let dir = std::env::temp_dir().join(format!("xbattery-stage-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src = std::env::current_exe().unwrap();
        let staged = stage_helper_executable_in(&dir, &src).unwrap();
        assert!(staged.exists());
        assert!(staged
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(STAGED_HELPER_PREFIX));
        cleanup_staged_helpers_in(&dir);
        assert!(!staged.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn windows_argument_quoting_preserves_spaces_and_quotes() {
        assert_eq!(quote_windows_arg("simple"), "simple");
        assert_eq!(
            quote_windows_arg(r"C:\Program Files\X Battery\x-battery.exe"),
            r#""C:\Program Files\X Battery\x-battery.exe""#
        );
        assert_eq!(quote_windows_arg(r#"a"b\"#), r#""a\"b\\""#);
    }

    #[test]
    fn breakaway_spawn_with_pipes_transfers_stdout_and_closes_cleanly() {
        let comspec = std::env::var_os("COMSPEC")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"));
        let (process, stdin, mut stdout) =
            spawn_with_pipes(&comspec, &["/C", "echo", "READY_PIPE"], true).unwrap();
        drop(stdin);
        let mut out = String::new();
        stdout.read_to_string(&mut out).unwrap();
        assert!(out.contains("READY_PIPE"), "unexpected stdout: {out:?}");
        assert_eq!(
            unsafe { crate::win32::WaitForSingleObject(process.0, 5_000) },
            0
        );
    }
}
