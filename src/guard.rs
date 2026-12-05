use crate::config::Config;
use crate::cryptomator::LockOutcome;
use crate::log;
use crate::monitor;
use crate::paths::{self, Paths};
use crate::rclone::Rc as RcClient;
use crate::win;
use std::time::Duration;

pub fn start(paths: &Paths) -> Option<win::EventHandle> {
    use std::os::windows::process::CommandExt;
    let pid = std::process::id();
    let clean = win::create_manual_event(&win::clean_exit_event_name(pid));
    let mut cmd = std::process::Command::new(&paths.exe);
    cmd.args(["--guard", &pid.to_string()]);
    if let Some(p) = &paths.profile {
        cmd.args(["--profile", p]);
    }
    let spawned = cmd.creation_flags(win::CREATE_NO_WINDOW).spawn();
    match spawned {
        Ok(_) => Some(clean),
        Err(e) => {
            log::write(&format!("The watchdog could not start: {}", e));
            None
        }
    }
}

pub fn run(args: &[String]) -> i32 {
    let pid = args.iter().skip_while(|a| !a.eq_ignore_ascii_case("--guard")).nth(1).and_then(|p| p.parse::<u32>().ok());
    let Some(pid) = pid else { return 2 };
    let Some(app) = win::Process::open(pid) else { return 0 };
    let clean = win::create_manual_event(&win::clean_exit_event_name(pid));
    if app.wait_or_event(&clean) {
        return 0;
    }
    let paths = Paths::current();
    log::init(paths.app_log.clone());
    let cfg = Config::load(&paths.config).unwrap_or_default();
    let drive = cfg.drive().unwrap_or_default();
    let rc = RcClient::new(cfg.rc_port, &paths::rc_password(&paths.rc_pass));
    let rclone = rc.pid().ok().and_then(win::Process::open);
    if rclone.is_none() && !win::drive_exists(&drive) {
        log::write("Watchdog: Mountwise ended unexpectedly; nothing was mounted");
        return 0;
    }
    log::write("Watchdog: Mountwise ended unexpectedly. Locking the vaults, then unmounting the drive");
    let crypto = monitor::crypto_status(&drive);
    if crypto.running {
        if !cfg.lock_vaults_on_exit && crypto.unlocked_on_drive() {
            log::write("Watchdog: a vault on the drive is unlocked and locking on exit is off, so the drive stays mounted");
            return 1;
        }
        let outcome = match monitor::lock_all(false) {
            LockOutcome::NeedsForce(_) if cfg.force_close_cryptomator => monitor::lock_all(true),
            other => other,
        };
        match outcome {
            LockOutcome::Locked | LockOutcome::ForceClosed | LockOutcome::NothingToLock => log::write("Watchdog: vaults locked"),
            other => {
                log::write(&format!("Watchdog: Cryptomator did not close ({:?}), so the drive stays mounted", other));
                win::error(
                    std::ptr::null_mut(),
                    "Mountwise closed unexpectedly, and Cryptomator didn't close when asked, so your vaults may still be unlocked.\n\nLock them in Cryptomator, then start Mountwise again.",
                );
                return 1;
            }
        }
    }
    if let Some(p) = rclone {
        let _ = rc.quit();
        if !p.wait(Duration::from_secs(30)) {
            log::write("Watchdog: rclone didn't stop in time; ending it. Unfinished uploads continue at the next start");
            p.kill();
        }
    }
    log::write("Watchdog: the drive is unmounted. Unfinished uploads continue at the next start");
    0
}
