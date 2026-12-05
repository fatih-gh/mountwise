use crate::cryptomator::{self, LockOutcome, Status as CryptoStatus};
use crate::rclone::{self, About, Progress, QueueItem, Rc, VfsStats};
use crate::win;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

#[derive(Debug, Clone)]
pub enum Msg {
    Task(win::Task),
    ToastAction(String),
    MassChange(usize),
    UpdateDownloaded(Result<(PathBuf, String), String>),
    AutoBackupDone(Box<AutoBackupResult>),
    BackupCheckDone(Box<BackupCheckResult>),
    RestoreDone(Box<crate::backup::restore::RestoreReport>),
    SettingsSaved(Result<(PathBuf, usize, bool), String>),
    SettingsOpened(Box<Result<crate::transfer::Bundle, String>>),
    OfflineDone(Box<crate::keepoffline::PassReport>),
    Duplicates(Vec<String>),
    LockDone(LockOutcome),
}

#[derive(Debug, Clone)]
pub struct BackupCheckResult {
    pub dest: String,
    pub report: crate::backup::verify::CheckReport,
    pub manual: bool,
}

#[derive(Debug, Clone)]
pub struct AutoBackupResult {
    pub mode: &'static str,
    pub source: String,
    pub dest: String,
    pub report: Result<crate::backup::run::Report, String>,
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub rc_ok: bool,
    pub stats: Option<VfsStats>,
    pub stats_at: Option<Instant>,
    pub progress: Option<Progress>,
    pub queue: Option<Vec<QueueItem>>,
    pub queue_error: Option<String>,
    pub crypto: CryptoStatus,
    pub cache_free: Option<u64>,
    pub login_problem: bool,
    pub about: Option<About>,
    pub rclone_version: Option<(u32, u32, u32)>,
    pub latest_rclone: Option<(u32, u32, u32)>,
    pub latest_app: Option<(u32, u32, u32)>,
    pub net: Option<win::NetStatus>,
    pub battery_saver: bool,
}

#[derive(Clone, Default)]
pub struct Control {
    pub rc: Option<Rc>,
    pub active: bool,
    pub want_queue: bool,
    pub drive: String,
    pub remote_name: String,
    pub rclone_exe: Option<PathBuf>,
    pub rclone_env: Vec<(String, String)>,
    pub cache_dir: Option<PathBuf>,
    pub log_path: Option<PathBuf>,
    pub log_offset: u64,
    pub check_updates: bool,
    pub check_app_updates: bool,
    pub monthly_duplicate_check: bool,
    pub quota_due: bool,
    pub version_due: bool,
    pub hold_uploads: bool,
}

pub struct Shared {
    pub snap: Mutex<Snapshot>,
    pub ctl: Mutex<Control>,
    pub inbox: Mutex<Vec<Msg>>,
    pub notice: native_windows_gui::NoticeSender,
    pub latest_file: PathBuf,
    pub latest_app_file: PathBuf,
    pub duplicate_check_file: PathBuf,
}

impl Shared {
    pub fn post(&self, m: Msg) {
        self.inbox.lock().unwrap().push(m);
        self.notice.notice();
    }

    pub fn ctl(&self) -> Control {
        self.ctl.lock().unwrap().clone()
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snap.lock().unwrap().clone()
    }
}

pub fn start(shared: Arc<Shared>) {
    let s = shared.clone();
    std::thread::spawn(move || fast_loop(s));
    let s = shared.clone();
    std::thread::spawn(move || slow_loop(s));
    std::thread::spawn(move || signal_loop(shared));
}

fn fast_loop(shared: Arc<Shared>) {
    let mut peak = 0.0;
    let mut n: u64 = 0;
    let mut log_watch: Option<(PathBuf, u64)> = None;
    let mut log_pos: u64 = 0;
    let mut login_problem = false;
    loop {
        let ctl = shared.ctl();
        if ctl.active {
            if let Some(path) = &ctl.log_path {
                if log_watch.as_ref() != Some(&(path.clone(), ctl.log_offset)) {
                    log_watch = Some((path.clone(), ctl.log_offset));
                    log_pos = ctl.log_offset;
                    login_problem = false;
                }
                let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                if len > log_pos {
                    if rclone::log_shows_login_problem(&rclone::read_log_since(path, log_pos)) {
                        login_problem = true;
                    }
                    log_pos = len;
                } else if len < log_pos {
                    log_pos = 0;
                }
            }
        }
        let mut stats = None;
        let mut progress = None;
        let mut queue = None;
        let mut queue_error = None;
        let mut rc_ok = false;
        let mut stats_at = None;
        if let (true, Some(rc)) = (ctl.active, ctl.rc.as_ref()) {
            let asked = Instant::now();
            if let Ok(s) = rc.vfs_stats() {
                stats_at = Some(asked);
                rc_ok = true;
                let pending = s.pending().unwrap_or(0);
                if pending > 0 || ctl.want_queue {
                    match rc.vfs_queue() {
                        Ok(q) => {
                            hold_or_release(rc, &q, ctl.hold_uploads);
                            if pending > 0 {
                                let cs = rc.core_stats().unwrap_or_default();
                                progress = Some(rclone::progress(pending, &q, &cs, &mut peak));
                            }
                            queue = Some(q);
                        }
                        Err(e) => queue_error = Some(e),
                    }
                }
                if pending == 0 {
                    peak = 0.0;
                }
                stats = Some(s);
            }
        }
        let crypto = if n.is_multiple_of(3) { Some(crypto_status(&ctl.drive)) } else { None };
        let cache_free = if n.is_multiple_of(3) { ctl.cache_dir.as_deref().and_then(win::disk_free) } else { None };
        {
            let mut snap = shared.snap.lock().unwrap();
            snap.rc_ok = rc_ok;
            snap.stats = stats;
            snap.stats_at = stats_at;
            snap.progress = progress;
            snap.queue = queue;
            snap.queue_error = queue_error;
            if let Some(c) = crypto {
                snap.crypto = c;
            }
            if cache_free.is_some() {
                snap.cache_free = cache_free;
            }
            snap.login_problem = ctl.active && login_problem;
        }
        shared.notice.notice();
        n += 1;
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(500));
            let ctl = shared.ctl();
            if let (true, true, Some(rc)) = (ctl.active, ctl.hold_uploads, ctl.rc.as_ref()) {
                if let Ok(q) = rc.vfs_queue() {
                    hold_or_release(rc, &q, true);
                }
            }
        }
    }
}

fn hold_or_release(rc: &Rc, queue: &[rclone::QueueItem], hold: bool) {
    for item in queue.iter().filter(|i| !i.uploading && i.held() != hold) {
        let result = if hold { rc.queue_hold(item.id) } else { rc.queue_release(item.id) };
        if let Err(e) = result {
            crate::log::write(&format!("Could not {} the upload of {}: {}", if hold { "hold" } else { "release" }, item.name, e));
        }
    }
}

fn slow_loop(shared: Arc<Shared>) {
    win::init_com();
    let mut last_quota: Option<Instant> = None;
    let mut last_update_try: Option<Instant> = None;
    let mut last_app_try: Option<Instant> = None;
    let mut last_dupe_try: Option<Instant> = None;
    loop {
        let net = win::net_status();
        let saver = win::battery_saver_on();
        {
            let mut snap = shared.snap.lock().unwrap();
            if snap.net != net || snap.battery_saver != saver {
                snap.net = net;
                snap.battery_saver = saver;
                drop(snap);
                shared.notice.notice();
            }
        }
        let ctl = shared.ctl();
        if ctl.version_due {
            shared.ctl.lock().unwrap().version_due = false;
            let v = ctl
                .rclone_exe
                .as_ref()
                .and_then(|exe| win::run_hidden(exe, &["version"], &ctl.rclone_env).ok())
                .and_then(|t| rclone::parse_version(&t));
            shared.snap.lock().unwrap().rclone_version = v;
            shared.notice.notice();
        }
        let quota_wanted = ctl.quota_due || last_quota.map(|t| t.elapsed() > Duration::from_secs(600)).unwrap_or(true);
        if let (true, true, Some(rc)) = (ctl.active, quota_wanted, ctl.rc.as_ref()) {
            shared.ctl.lock().unwrap().quota_due = false;
            last_quota = Some(Instant::now());
            match rc.about(&ctl.remote_name) {
                Ok(a) => {
                    shared.snap.lock().unwrap().about = Some(a);
                    shared.notice.notice();
                }
                Err(e) => crate::log::write(&format!("Storage check failed: {}", e)),
            }
        }
        if ctl.check_updates && last_update_try.map(|t| t.elapsed() > Duration::from_secs(3600)).unwrap_or(true) {
            last_update_try = Some(Instant::now());
            if let Some(v) = latest_rclone(&shared.latest_file) {
                shared.snap.lock().unwrap().latest_rclone = Some(v);
            }
        }
        if ctl.check_app_updates && last_app_try.map(|t| t.elapsed() > Duration::from_secs(3600)).unwrap_or(true) {
            last_app_try = Some(Instant::now());
            if let Some(v) = latest_app(&shared.latest_app_file) {
                shared.snap.lock().unwrap().latest_app = Some(v);
                shared.notice.notice();
            }
        }
        let hour_since_try = last_dupe_try.map(|t| t.elapsed() > Duration::from_secs(3600)).unwrap_or(true);
        if ctl.active && ctl.monthly_duplicate_check && hour_since_try && older_than(&shared.duplicate_check_file, 30 * 24 * 3600)
        {
            last_dupe_try = Some(Instant::now());
            if let Some(exe) = &ctl.rclone_exe {
                let started = Instant::now();
                let (ok, out) = win::run_hidden_all(exe, &["dedupe", "--dedupe-mode", "list", &ctl.remote_name], &ctl.rclone_env);
                let scan = rclone::parse_duplicate_scan(&out);
                crate::log::write(&format!(
                    "Monthly duplicate check of {}: {:?} ({} s)",
                    ctl.remote_name,
                    scan,
                    started.elapsed().as_secs()
                ));
                match scan {
                    rclone::DuplicateScan::Found(names) => {
                        mark_now(&shared.duplicate_check_file);
                        shared.post(Msg::Duplicates(names));
                    }
                    rclone::DuplicateScan::NotApplicable => mark_now(&shared.duplicate_check_file),
                    rclone::DuplicateScan::None if ok => mark_now(&shared.duplicate_check_file),
                    rclone::DuplicateScan::None => {}
                }
            }
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

fn older_than(stamp: &PathBuf, secs: u64) -> bool {
    let last = std::fs::read_to_string(stamp).ok().and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0);
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    now.saturating_sub(last) > secs
}

fn mark_now(stamp: &PathBuf) {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let _ = std::fs::write(stamp, now.to_string());
}

pub const RELEASES_PAGE: &str = "https://github.com/fatih-gh/mountwise/releases/latest";
const RELEASES_API: &str = "https://api.github.com/repos/fatih-gh/mountwise/releases/latest";

fn latest_app(cache: &PathBuf) -> Option<(u32, u32, u32)> {
    let fresh = std::fs::metadata(cache)
        .and_then(|m| m.modified())
        .map(|t| SystemTime::now().duration_since(t).unwrap_or_default() < Duration::from_secs(20 * 3600))
        .unwrap_or(false);
    if !fresh {
        let body = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(15))
            .user_agent("Mountwise")
            .build()
            .get(RELEASES_API)
            .call()
            .ok()
            .and_then(|r| r.into_json::<serde_json::Value>().ok())?;
        let tag = body.get("tag_name").and_then(|t| t.as_str()).unwrap_or_default().to_string();
        let v = rclone::parse_version(&tag)?;
        let _ = std::fs::write(cache, rclone::version_string(v));
    }
    std::fs::read_to_string(cache).ok().and_then(|t| rclone::parse_version(&t))
}

fn latest_rclone(cache: &PathBuf) -> Option<(u32, u32, u32)> {
    let fresh = std::fs::metadata(cache)
        .and_then(|m| m.modified())
        .map(|t| SystemTime::now().duration_since(t).unwrap_or_default() < Duration::from_secs(20 * 3600))
        .unwrap_or(false);
    if !fresh {
        let text = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(15))
            .user_agent("Mountwise")
            .build()
            .get("https://downloads.rclone.org/version.txt")
            .call()
            .ok()
            .and_then(|r| r.into_string().ok());
        let v = text.as_deref().and_then(rclone::parse_version)?;
        let _ = std::fs::write(cache, rclone::version_string(v));
    }
    std::fs::read_to_string(cache).ok().and_then(|t| rclone::parse_version(&t))
}

fn signal_loop(shared: Arc<Shared>) {
    let events: Vec<_> = win::Task::ALL.iter().map(|t| win::create_event(&t.event())).collect();
    loop {
        match win::Task::ALL.get(win::wait_any(&events)) {
            Some(t) => shared.post(Msg::Task(*t)),
            None => std::thread::sleep(Duration::from_secs(1)),
        }
    }
}

pub const CRYPTOMATOR_EXE: &str = "Cryptomator.exe";

pub fn crypto_status(drive: &str) -> CryptoStatus {
    let running = !win::find_processes(CRYPTOMATOR_EXE).is_empty();
    let vaults = cryptomator::load_vaults();
    let vaults_on_drive =
        if drive.is_empty() { Vec::new() } else { vaults.iter().filter(|v| v.is_on_drive(drive)).cloned().collect() };
    let unlocked = if running {
        let folders: Vec<PathBuf> =
            vaults.iter().filter_map(|v| v.mount_folder()).filter(|f| win::is_mounted_folder(f)).collect();
        cryptomator::find_unlocked(&vaults, &win::volumes(), &folders, drive)
    } else {
        Vec::new()
    };
    CryptoStatus { running, vaults_on_drive, unlocked }
}

pub fn lock_all(force: bool) -> LockOutcome {
    lock_all_within(force, Duration::from_secs(15))
}

pub fn lock_all_within(force: bool, wait: Duration) -> LockOutcome {
    let pids = win::find_processes(CRYPTOMATOR_EXE);
    if pids.is_empty() {
        return LockOutcome::NothingToLock;
    }
    if force {
        crate::log::write("Force-closing Cryptomator");
        for p in &pids {
            win::force_kill(*p);
        }
        return if win::wait_for_exit(&pids, wait.min(Duration::from_secs(10))) {
            LockOutcome::ForceClosed
        } else {
            LockOutcome::Failed("Cryptomator could not be closed.".into())
        };
    }
    crate::log::write("Asking Cryptomator to close (it locks its vaults when it closes)");
    let mut why = String::new();
    for p in &pids {
        if let Err(e) = win::close_gracefully(*p) {
            why = e;
        }
    }
    if win::wait_for_exit(&pids, wait) {
        LockOutcome::Locked
    } else {
        LockOutcome::NeedsForce(if why.is_empty() { "It is still running.".into() } else { why })
    }
}

pub fn find_cryptomator(configured: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(p) = configured {
        return p.is_file().then_some(p);
    }
    if let Some(p) = win::find_processes(CRYPTOMATOR_EXE).first().and_then(|pid| win::process_path(*pid)) {
        return Some(p);
    }
    [
        std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join(r"Cryptomator\Cryptomator.exe")),
        std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join(r"Programs\Cryptomator\Cryptomator.exe")),
    ]
    .into_iter()
    .flatten()
    .find(|p| p.is_file())
}

pub fn start_warm_up(rc: Rc, drive: String, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let t = Instant::now();
        let vaults: Vec<_> = cryptomator::load_vaults().into_iter().filter(|v| v.is_on_drive(&drive)).collect();
        if vaults.is_empty() {
            crate::log::write("Warm-up: no Cryptomator vaults on the drive in Cryptomator's settings; skipped");
            return;
        }
        if let Err(e) = rc.refresh_all() {
            crate::log::write(&format!("Warm-up: listing failed: {}", e));
        }
        let names = ["dir.c9r", "masterkey.cryptomator", "vault.cryptomator", "masterkey.cryptomator.bkup"];
        let mut n = 0;
        for v in &vaults {
            for entry in walkdir::WalkDir::new(&v.path).into_iter().filter_map(Result::ok) {
                if stop.load(Ordering::Relaxed) {
                    crate::log::write("Warm-up: stopped");
                    return;
                }
                if entry.file_type().is_file()
                    && names.iter().any(|x| entry.file_name().to_string_lossy().eq_ignore_ascii_case(x))
                    && std::fs::read(entry.path()).is_ok()
                {
                    n += 1;
                }
            }
        }
        crate::log::write(&format!(
            "Warm-up: pre-loaded {} metadata files from {} vault(s) in {} s",
            n,
            vaults.len(),
            t.elapsed().as_secs()
        ));
    });
}
