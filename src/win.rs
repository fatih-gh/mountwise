use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, FILETIME, HANDLE, HWND, LPARAM, LRESULT, SYSTEMTIME, WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::NetworkManagement::WNet::WNetGetConnectionW;
use windows_sys::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetFileAttributesW, GetLogicalDrives, GetVolumeInformationW, FILE_ATTRIBUTE_REPARSE_POINT,
    INVALID_FILE_ATTRIBUTES,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
use windows_sys::Win32::System::RestartManager::{
    RmEndSession, RmRegisterResources, RmShutdown, RmStartSession, CCH_RM_SESSION_KEY, RM_UNIQUE_PROCESS,
};
use windows_sys::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, GetCurrentThreadId, GetProcessTimes, OpenEventW, OpenMutexW, OpenProcess,
    QueryFullProcessImageNameW, SetEvent, SetProcessShutdownParameters, TerminateProcess, WaitForMultipleObjects,
    WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, SYNCHRONIZATION_SYNCHRONIZE,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetSystemMetrics, MessageBoxW, SetForegroundWindow, SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx,
    CWPRETSTRUCT, IDYES, MB_DEFBUTTON2, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK,
    MB_SETFOREGROUND, MB_YESNO, MB_YESNOCANCEL, SM_CXICON, SM_CXSCREEN, SM_CXSMICON, SM_CYSCREEN, SW_SHOW, SW_SHOWNORMAL,
    WH_CALLWNDPROCRET, WM_INITDIALOG,
};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    Yes,
    No,
    Cancel,
}

unsafe extern "system" fn show_on_init(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam != 0 {
        let m = &*(lparam as *const CWPRETSTRUCT);
        if m.message == WM_INITDIALOG {
            ShowWindow(m.hwnd, SW_SHOW);
        }
    }
    CallNextHookEx(null_mut(), code, wparam, lparam)
}

fn message_box(owner: HWND, text: &str, flags: u32) -> i32 {
    let t = wide(text);
    let c = wide("Mountwise");
    unsafe {
        let hook = SetWindowsHookExW(WH_CALLWNDPROCRET, Some(show_on_init), null_mut(), GetCurrentThreadId());
        let r = MessageBoxW(owner, t.as_ptr(), c.as_ptr(), flags | MB_SETFOREGROUND);
        if !hook.is_null() {
            UnhookWindowsHookEx(hook);
        }
        r
    }
}

pub fn info(owner: HWND, text: &str) {
    message_box(owner, text, MB_OK | MB_ICONINFORMATION);
}

pub fn error(owner: HWND, text: &str) {
    message_box(owner, text, MB_OK | MB_ICONERROR);
}

pub fn ask_yes_no(owner: HWND, text: &str, warning: bool, safe_default_no: bool) -> bool {
    let mut flags = MB_YESNO | if warning { MB_ICONWARNING } else { MB_ICONQUESTION };
    if safe_default_no {
        flags |= MB_DEFBUTTON2;
    }
    message_box(owner, text, flags) == IDYES
}

pub fn ask_yes_no_cancel(owner: HWND, text: &str) -> Answer {
    match message_box(owner, text, MB_YESNOCANCEL | MB_ICONQUESTION) {
        IDYES => Answer::Yes,
        7 => Answer::No,
        _ => Answer::Cancel,
    }
}

pub fn bring_to_front(hwnd: HWND) {
    unsafe { SetForegroundWindow(hwnd) };
}

pub fn screen_size() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

pub fn small_icon_size() -> u32 {
    (unsafe { GetSystemMetrics(SM_CXSMICON) }).max(16) as u32
}

pub fn large_icon_size() -> u32 {
    (unsafe { GetSystemMetrics(SM_CXICON) }).max(32) as u32
}

pub fn keep_awake(on: bool) {
    let flags = if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS };
    unsafe { SetThreadExecutionState(flags) };
}

pub fn set_shutdown_reason(hwnd: HWND, reason: Option<&str>) {
    unsafe {
        match reason {
            Some(r) => {
                let w = wide(r);
                ShutdownBlockReasonCreate(hwnd, w.as_ptr());
            }
            None => {
                ShutdownBlockReasonDestroy(hwnd);
            }
        }
    }
}

pub fn drive_exists(letter: &str) -> bool {
    let c = letter.chars().next().unwrap_or('?').to_ascii_uppercase();
    if !c.is_ascii_uppercase() {
        return false;
    }
    let mask = unsafe { GetLogicalDrives() };
    mask & (1 << (c as u32 - 'A' as u32)) != 0
}

pub fn used_drive_letters() -> Vec<String> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u32).filter(|i| mask & (1 << i) != 0).map(|i| format!("{}:", (b'A' + i as u8) as char)).collect()
}

pub fn volumes() -> Vec<crate::cryptomator::Volume> {
    const DRIVE_REMOTE: u32 = 4;
    const DRIVE_CDROM: u32 = 5;
    let mut out = Vec::new();
    for letter in used_drive_letters() {
        let root = wide(format!("{}\\", letter));
        let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
        let mut vol = crate::cryptomator::Volume { letter: letter.clone(), ..Default::default() };
        if kind == DRIVE_CDROM {
            continue;
        }
        if kind == DRIVE_REMOTE {
            let local = wide(&letter);
            let mut buf = vec![0u16; 1024];
            let mut len = buf.len() as u32;
            if unsafe { WNetGetConnectionW(local.as_ptr(), buf.as_mut_ptr(), &mut len) } == 0 {
                vol.remote = Some(from_wide(&buf));
            }
        } else {
            let mut label = vec![0u16; 261];
            let mut fs = vec![0u16; 261];
            let ok = unsafe {
                GetVolumeInformationW(
                    root.as_ptr(),
                    label.as_mut_ptr(),
                    261,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    fs.as_mut_ptr(),
                    261,
                )
            };
            if ok != 0 {
                vol.label = from_wide(&label);
                vol.fs_name = from_wide(&fs);
            }
        }
        out.push(vol);
    }
    out
}

pub fn disk_free(path: &Path) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let dir = path.ancestors().find(|p| p.is_dir())?;
    let w = wide(dir);
    let mut free: u64 = 0;
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, null_mut(), null_mut()) };
    (ok != 0).then_some(free)
}

pub fn is_mounted_folder(path: &Path) -> bool {
    let w = wide(path);
    let attrs = unsafe { GetFileAttributesW(w.as_ptr()) };
    attrs != INVALID_FILE_ATTRIBUTES && attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

pub struct Process {
    handle: HANDLE,
}

unsafe impl Send for Process {}

impl Process {
    pub fn open(pid: u32) -> Option<Process> {
        let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (!h.is_null()).then_some(Process { handle: h })
    }

    pub fn alive(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle, 0) != WAIT_OBJECT_0 }
    }

    pub fn kill(&self) {
        unsafe { TerminateProcess(self.handle, 1) };
    }

    pub fn wait(&self, timeout: std::time::Duration) -> bool {
        unsafe { WaitForSingleObject(self.handle, timeout.as_millis().min(u32::MAX as u128 - 1) as u32) == WAIT_OBJECT_0 }
    }

    pub fn wait_or_event(&self, event: &EventHandle) -> bool {
        let handles = [self.handle, event.0];
        let r = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
        r == WAIT_OBJECT_0 + 1
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle) };
    }
}

pub fn find_processes(exe_name: &str) -> Vec<u32> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap as isize == -1 {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            if from_wide(&e.szExeFile).eq_ignore_ascii_case(exe_name) {
                out.push(e.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

pub fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

fn process_alive(pid: u32) -> bool {
    Process::open(pid).map(|p| p.alive()).unwrap_or(false)
}

pub fn close_gracefully(pid: u32) -> Result<(), String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return Ok(());
        }
        let mut created: FILETIME = std::mem::zeroed();
        let mut t2: FILETIME = std::mem::zeroed();
        let mut t3: FILETIME = std::mem::zeroed();
        let mut t4: FILETIME = std::mem::zeroed();
        let got_times = GetProcessTimes(h, &mut created, &mut t2, &mut t3, &mut t4);
        CloseHandle(h);
        if got_times == 0 {
            return Err("Could not read the process start time.".into());
        }

        let mut session = 0u32;
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        let r = RmStartSession(&mut session, 0, key.as_mut_ptr());
        if r != 0 {
            return Err(format!("Restart Manager could not start (error {}).", r));
        }
        let app = RM_UNIQUE_PROCESS { dwProcessId: pid, ProcessStartTime: created };
        let mut r = RmRegisterResources(session, 0, null(), 1, &app, 0, null());
        if r == 0 {
            r = RmShutdown(session, 0, None);
        }
        RmEndSession(session);
        match r {
            0 => Ok(()),
            351 => Err("It did not close when asked.".into()),
            e => Err(format!("Restart Manager error {}.", e)),
        }
    }
}

pub fn wait_for_exit(pids: &[u32], timeout: std::time::Duration) -> bool {
    let until = std::time::Instant::now() + timeout;
    loop {
        if pids.iter().all(|p| !process_alive(*p)) {
            return true;
        }
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

pub fn force_kill(pid: u32) {
    if let Some(p) = Process::open(pid) {
        p.kill();
    }
}

pub fn run_hidden(exe: &Path, args: &[&str], env: &[(String, String)]) -> Result<String, String> {
    let out = Command::new(exe)
        .args(args)
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn run_hidden_all(exe: &Path, args: &[&str], env: &[(String, String)]) -> (bool, String) {
    match Command::new(exe)
        .args(args)
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&out.stderr));
            (out.status.success(), text)
        }
        Err(e) => (false, e.to_string()),
    }
}

pub fn open_console(command_line: &str, env: &[(String, String)]) {
    let _ = Command::new("cmd.exe")
        .raw_arg(format!("/k {}", command_line))
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn();
}

pub fn shell_open(target: &Path, args: Option<&str>) -> bool {
    let op = wide("open");
    let file = wide(target);
    let params = args.map(wide);
    let r = unsafe {
        ShellExecuteW(
            null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            params.as_ref().map_or(null(), |p| p.as_ptr()),
            null(),
            SW_SHOWNORMAL,
        )
    };
    r as isize > 32
}

pub fn find_on_path(exe: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|d| d.join(exe)).find(|p| p.is_file()))
}

pub const MUTEX_NAME: &str = r"Local\Mountwise-SingleInstance";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Show,
    TrayPanel,
    OpenDrive,
    BackUp,
    LockVaults,
    Uploads,
    Health,
    Exit,
    QuitForUpdate,
}

impl Task {
    pub const ALL: [Task; 9] = [
        Task::Show,
        Task::TrayPanel,
        Task::OpenDrive,
        Task::BackUp,
        Task::LockVaults,
        Task::Uploads,
        Task::Health,
        Task::Exit,
        Task::QuitForUpdate,
    ];

    pub fn flag(self) -> &'static str {
        match self {
            Task::Show => "show",
            Task::TrayPanel => "tray-panel",
            Task::OpenDrive => "open-drive",
            Task::BackUp => "back-up-now",
            Task::LockVaults => "lock-vaults",
            Task::Uploads => "uploads",
            Task::Health => "health",
            Task::Exit => "exit",
            Task::QuitForUpdate => "quit-for-update",
        }
    }

    pub fn event(self) -> String {
        self.event_for(crate::paths::profile().as_deref())
    }

    pub fn event_for(self, profile: Option<&str>) -> String {
        format!(r"Local\Mountwise-Task-{}{}", self.flag(), crate::paths::instance_suffix(profile))
    }

    pub fn quiet(self) -> bool {
        matches!(self, Task::TrayPanel | Task::OpenDrive | Task::LockVaults | Task::Exit | Task::QuitForUpdate)
    }
}

pub struct InstanceLock(HANDLE);

impl InstanceLock {
    pub fn acquire() -> Option<InstanceLock> {
        let name = wide(format!("{}{}", MUTEX_NAME, crate::paths::instance_suffix(crate::paths::profile().as_deref())));
        let h = unsafe { CreateMutexW(null(), 1, name.as_ptr()) };
        if h.is_null() {
            return None;
        }
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe { CloseHandle(h) };
            return None;
        }
        Some(InstanceLock(h))
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub const LEGACY_MUTEX_NAME: &str = r"Local\GDriveMount-SingleInstance";

pub fn instance_running(profile: Option<&str>) -> bool {
    mutex_exists(&format!("{}{}", MUTEX_NAME, crate::paths::instance_suffix(profile)))
}

pub fn app_running() -> bool {
    mutex_exists(MUTEX_NAME) || mutex_exists(LEGACY_MUTEX_NAME)
}

fn mutex_exists(name: &str) -> bool {
    let name = wide(name);
    let h = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr()) };
    if h.is_null() {
        false
    } else {
        unsafe { CloseHandle(h) };
        true
    }
}

pub fn signal(event: &str) -> bool {
    let name = wide(event);
    let h = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
    if h.is_null() {
        return false;
    }
    unsafe {
        SetEvent(h);
        CloseHandle(h);
    }
    true
}

pub struct EventHandle(HANDLE);
unsafe impl Send for EventHandle {}

pub fn clean_exit_event_name(pid: u32) -> String {
    format!(r"Local\Mountwise-CleanExit-{}", pid)
}

pub fn create_manual_event(event: &str) -> EventHandle {
    let name = wide(event);
    EventHandle(unsafe { CreateEventW(null(), 1, 0, name.as_ptr()) })
}

pub fn set_event(event: &EventHandle) {
    unsafe { SetEvent(event.0) };
}

pub fn shut_down_before_other_apps() {
    unsafe { SetProcessShutdownParameters(0x3FF, 0) };
}

pub fn create_event(event: &str) -> EventHandle {
    let name = wide(event);
    EventHandle(unsafe { CreateEventW(null(), 0, 0, name.as_ptr()) })
}

pub fn wait_any(events: &[EventHandle]) -> usize {
    let handles: Vec<HANDLE> = events.iter().map(|e| e.0).collect();
    let r = unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE) };
    r.wrapping_sub(WAIT_OBJECT_0) as usize
}

pub fn utc_offset_at(unix: i64) -> i64 {
    use crate::backup::time::DateTime;
    use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
    let d = DateTime::from_unix(unix);
    if !(1601..=30827).contains(&d.year) {
        return 0;
    }
    let utc = SYSTEMTIME {
        wYear: d.year as u16,
        wMonth: d.month as u16,
        wDayOfWeek: 0,
        wDay: d.day as u16,
        wHour: d.hour as u16,
        wMinute: d.minute as u16,
        wSecond: d.second as u16,
        wMilliseconds: 0,
    };
    let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
    if unsafe { SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) } == 0 {
        return 0;
    }
    DateTime::new(
        local.wYear as i32,
        local.wMonth as u32,
        local.wDay as u32,
        local.wHour as u32,
        local.wMinute as u32,
        local.wSecond as u32,
    )
    .map(|l| l.to_unix() - d.to_unix())
    .unwrap_or(0)
}

pub fn timestamp() -> String {
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

pub fn watch_changes(root: &str, mut f: impl FnMut(crate::massguard::Change) -> bool) -> Result<(), String> {
    use crate::massguard::Change;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED, FILE_ACTION_REMOVED,
        FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY,
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_NOTIFY_INFORMATION,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    let path = wide(root);
    let h = unsafe {
        CreateFileW(
            path.as_ptr(),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(format!("{} can't be watched (error {})", root, unsafe { GetLastError() }));
    }
    let mut buf = vec![0u64; 8192];
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
    let result = loop {
        let mut got = 0u32;
        let ok = unsafe {
            ReadDirectoryChangesW(
                h,
                buf.as_mut_ptr() as *mut _,
                (buf.len() * 8) as u32,
                1,
                filter,
                &mut got,
                std::ptr::null_mut(),
                None,
            )
        };
        if ok == 0 {
            break Err(format!("watching {} stopped (error {})", root, unsafe { GetLastError() }));
        }
        let base = buf.as_ptr() as *const u8;
        let mut offset = 0usize;
        let mut keep = true;
        while got > 0 && offset + std::mem::size_of::<FILE_NOTIFY_INFORMATION>() <= got as usize {
            let info = unsafe { &*(base.add(offset) as *const FILE_NOTIFY_INFORMATION) };
            let name = unsafe {
                String::from_utf16_lossy(std::slice::from_raw_parts(info.FileName.as_ptr(), info.FileNameLength as usize / 2))
            };
            let change = match info.Action {
                FILE_ACTION_ADDED => Some(Change::Added(name)),
                FILE_ACTION_MODIFIED => Some(Change::Modified(name)),
                FILE_ACTION_REMOVED => Some(Change::Removed(name)),
                FILE_ACTION_RENAMED_OLD_NAME => Some(Change::RenamedFrom(name)),
                FILE_ACTION_RENAMED_NEW_NAME => Some(Change::RenamedTo(name)),
                _ => None,
            };
            if let Some(c) = change {
                keep = f(c) && keep;
            }
            if info.NextEntryOffset == 0 {
                break;
            }
            offset += info.NextEntryOffset as usize;
        }
        if !keep {
            break Ok(());
        }
    };
    unsafe { CloseHandle(h) };
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NetStatus {
    pub online: bool,
    pub metered: bool,
}

pub fn init_com() {
    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
}

pub fn net_status() -> Option<NetStatus> {
    use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkCostType, NetworkInformation};
    let profile = match NetworkInformation::GetInternetConnectionProfile() {
        Ok(p) => p,
        Err(e) if e.code().0 == 0 => return Some(NetStatus { online: false, metered: false }),
        Err(_) => return None,
    };
    let online = profile.GetNetworkConnectivityLevel().ok()? == NetworkConnectivityLevel::InternetAccess;
    let metered = profile
        .GetConnectionCost()
        .ok()
        .map(|c| {
            let kind = c.NetworkCostType().unwrap_or(NetworkCostType::Unknown);
            kind == NetworkCostType::Fixed
                || kind == NetworkCostType::Variable
                || c.Roaming().unwrap_or(false)
                || c.OverDataLimit().unwrap_or(false)
        })
        .unwrap_or(false);
    Some(NetStatus { online, metered })
}

pub fn battery_saver_on() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    unsafe { GetSystemPowerStatus(&mut s) != 0 && s.SystemStatusFlag == 1 }
}

pub fn badge_icon(base: *mut core::ffi::c_void, size: i32, letter: char) -> Option<*mut core::ffi::c_void> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GdiFlush, GetDC,
        GetDIBits, ReleaseDC, SelectObject, SetBkMode, SetTextColor, ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER, FW_BOLD,
        OUT_DEFAULT_PRECIS, TRANSPARENT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, GetIconInfo, ICONINFO};
    if !(8..=256).contains(&size) || base.is_null() {
        return None;
    }
    let n = size as usize;
    unsafe {
        let mut info: ICONINFO = std::mem::zeroed();
        if GetIconInfo(base, &mut info) == 0 {
            return None;
        }
        let screen = GetDC(std::ptr::null_mut());
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size;
        bmi.bmiHeader.biHeight = -size;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut px = vec![0u8; n * n * 4];
        let got = GetDIBits(screen, info.hbmColor, 0, size as u32, px.as_mut_ptr() as *mut _, &mut bmi, DIB_RGB_COLORS);
        DeleteObject(info.hbmColor);
        DeleteObject(info.hbmMask);
        if got == 0 {
            ReleaseDC(std::ptr::null_mut(), screen);
            return None;
        }
        if px.chunks(4).all(|p| p[3] == 0) {
            px.chunks_mut(4).for_each(|p| p[3] = 255);
        }
        let badge = ((size as f32) * 0.62).round() as i32;
        let (bx, by) = (size - badge, size - badge);
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(screen, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        let dc = CreateCompatibleDC(screen);
        let old_bitmap = SelectObject(dc, dib);
        let face = wide("Segoe UI");
        let font = CreateFontW(
            -(badge * 9 / 10),
            0,
            0,
            0,
            FW_BOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            DEFAULT_PITCH as u32,
            face.as_ptr(),
        );
        let old_font = SelectObject(dc, font);
        SetTextColor(dc, 0x00FF_FFFF);
        SetBkMode(dc, TRANSPARENT as _);
        let mut text: Vec<u16> = letter.to_string().encode_utf16().collect();
        let mut r = RECT { left: bx, top: by, right: size, bottom: size };
        DrawTextW(dc, text.as_mut_ptr(), text.len() as i32, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        GdiFlush();
        let mask =
            if bits.is_null() { vec![0u8; n * n * 4] } else { std::slice::from_raw_parts(bits as *const u8, n * n * 4).to_vec() };
        SelectObject(dc, old_font);
        DeleteObject(font);
        SelectObject(dc, old_bitmap);
        DeleteDC(dc);
        DeleteObject(dib);
        for y in by..size {
            for x in bx..size {
                let corner = (x == bx || x == size - 1) && (y == by || y == size - 1);
                if corner {
                    continue;
                }
                let i = (y as usize * n + x as usize) * 4;
                let edge = x == bx || y == by || x == size - 1 || y == size - 1;
                let shade = if edge { 0xF0u8 } else { 0x24u8 };
                px[i..i + 3].fill(shade);
                px[i + 3] = 255;
                let cover = mask[i + 2] as u32;
                if cover > 0 && !edge {
                    for c in 0..3 {
                        px[i + c] = ((px[i + c] as u32 * (255 - cover) + 255 * cover) / 255) as u8;
                    }
                }
            }
        }
        let mut out_bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(screen, &bmi, DIB_RGB_COLORS, &mut out_bits, std::ptr::null_mut(), 0);
        ReleaseDC(std::ptr::null_mut(), screen);
        if out_bits.is_null() {
            DeleteObject(color);
            return None;
        }
        std::ptr::copy_nonoverlapping(px.as_ptr(), out_bits as *mut u8, px.len());
        let mask_bitmap = CreateBitmap(size, size, 1, 1, std::ptr::null());
        let icon_info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask_bitmap, hbmColor: color };
        let icon = CreateIconIndirect(&icon_info);
        DeleteObject(color);
        DeleteObject(mask_bitmap);
        if icon.is_null() {
            None
        } else {
            Some(icon)
        }
    }
}

pub fn destroy_icon(icon: *mut core::ffi::c_void) {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(icon) };
}

fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let mut entropy = b"Mountwise rclone setup".to_vec();
    let mut input = data.to_vec();
    let inb = CRYPT_INTEGER_BLOB { cbData: input.len() as u32, pbData: input.as_mut_ptr() };
    let ent = CRYPT_INTEGER_BLOB { cbData: entropy.len() as u32, pbData: entropy.as_mut_ptr() };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &inb,
                std::ptr::null(),
                &ent,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &inb,
                std::ptr::null_mut(),
                &ent,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
    };
    if ok == 0 || out.pbData.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe { LocalFree(out.pbData as _) };
    Some(bytes)
}

pub fn protect_for_user(data: &[u8]) -> Option<Vec<u8>> {
    dpapi(data, true)
}

pub fn unprotect_for_user(data: &[u8]) -> Option<Vec<u8>> {
    dpapi(data, false)
}

pub fn register_hotkey(hwnd: HWND, id: i32, mods: u32, vk: u32) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, MOD_NOREPEAT};
    unsafe { RegisterHotKey(hwnd, id, mods | MOD_NOREPEAT, vk) != 0 }
}

pub fn unregister_hotkey(hwnd: HWND, id: i32) {
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey(hwnd, id) };
}

pub fn mica_title_bar(hwnd: HWND) {
    use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE};
    let kind = DWMSBT_MAINWINDOW;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            &kind as *const _ as *const _,
            std::mem::size_of_val(&kind) as u32,
        );
    }
}

pub fn winfsp_installed() -> bool {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for key in [r"SOFTWARE\WOW6432Node\WinFsp", r"SOFTWARE\WinFsp"] {
        if let Ok(k) = hklm.open_subkey(key) {
            if let Ok(dir) = k.get_value::<String, _>("InstallDir") {
                if Path::new(&dir).join(r"bin\winfsp-x64.dll").exists() {
                    return true;
                }
            }
        }
    }
    std::env::var_os("ProgramFiles(x86)").map(|p| Path::new(&p).join(r"WinFsp\bin\winfsp-x64.dll").exists()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_encryption_round_trip() {
        let blob = protect_for_user(b"secret password").unwrap();
        assert!(!blob.windows(6).any(|w| w == b"secret"), "the password must not be stored readable");
        assert_eq!(unprotect_for_user(&blob).unwrap(), b"secret password");
        assert!(unprotect_for_user(b"not a blob").is_none());
    }
}
