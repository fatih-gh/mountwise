use std::time::{Duration, Instant};

pub const MOUNT_TIMEOUT: Duration = Duration::from_secs(45);
pub const QUIT_TIMEOUT: Duration = Duration::from_secs(30);
pub const RESTART_DELAY: Duration = Duration::from_secs(5);
pub const MAX_CRASHES: usize = 3;
pub const CRASH_WINDOW: Duration = Duration::from_secs(600);
pub const BATCH_FILES: u64 = 10;
pub const BATCH_TIME: Duration = Duration::from_secs(60);
pub const FAILURE_REPEAT: Duration = Duration::from_secs(1800);
pub const ONLINE_GRACE: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Stopped,
    Starting,
    Running,
    Stopping,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Notify(Level, String),
    NotifyQueue(String),
    StartFailed(String),
    MountReady,
    KillRclone,
    QuitRclone,
    RestartMount,
    Stopped,
    ExitApp,
}

#[derive(Debug, Clone, Copy)]
pub struct Observation {
    pub now: Instant,
    pub rclone_alive: bool,
    pub drive_present: bool,
    pub pending: Option<u64>,
    pub pending_at: Option<Instant>,
    pub errored: u64,
    pub online: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Stopped,
    Busy,
    Ok,
    Uploading,
    Error,
}

#[derive(Debug)]
pub struct Engine {
    pub phase: Phase,
    since: Instant,
    pub error: String,
    pub last_pending: u64,
    last_errored: u64,
    pub status_known: bool,
    pub stop_when_idle: bool,
    pub stop_queued_at: Option<Instant>,
    pub exit_after_stop: bool,
    pub auto_restart: bool,
    crashes: Vec<Instant>,
    pub restart_at: Option<Instant>,
    kill_sent: bool,
    batch: Option<(Instant, u64)>,
    failures_notified: Option<(Instant, u64)>,
    online_since: Option<Instant>,
    offline_notified: bool,
    pub offline: bool,
    pub paused: Option<String>,
}

impl Engine {
    pub fn new(now: Instant) -> Engine {
        Engine {
            phase: Phase::Stopped,
            since: now,
            error: String::new(),
            last_pending: 0,
            last_errored: 0,
            status_known: false,
            stop_when_idle: false,
            stop_queued_at: None,
            exit_after_stop: false,
            auto_restart: true,
            crashes: Vec::new(),
            restart_at: None,
            kill_sent: false,
            batch: None,
            failures_notified: None,
            online_since: Some(now),
            offline_notified: false,
            offline: false,
            paused: None,
        }
    }

    fn enter(&mut self, phase: Phase, now: Instant) {
        self.phase = phase;
        self.since = now;
        self.kill_sent = false;
    }

    pub fn started(&mut self, now: Instant) {
        self.enter(Phase::Starting, now);
        self.error.clear();
        self.restart_at = None;
        self.last_pending = 0;
        self.last_errored = 0;
        self.status_known = false;
        self.batch = None;
        self.failures_notified = None;
    }

    pub fn attached(&mut self, now: Instant) {
        self.started(now);
        self.enter(Phase::Running, now);
    }

    pub fn queue_stop(&mut self, now: Instant, then_exit: bool) {
        self.stop_when_idle = true;
        self.stop_queued_at = Some(now);
        self.exit_after_stop = then_exit;
    }

    pub fn begin_stop(&mut self, now: Instant, force: bool) -> Vec<Effect> {
        self.stop_when_idle = false;
        self.stop_queued_at = None;
        self.restart_at = None;
        self.enter(Phase::Stopping, now);
        if force {
            self.kill_sent = true;
            vec![Effect::KillRclone]
        } else {
            vec![Effect::QuitRclone]
        }
    }

    pub fn uploading(&self) -> bool {
        (self.phase == Phase::Running && self.last_pending > 0) || self.phase == Phase::Stopping
    }

    pub fn tick(&mut self, o: Observation) -> Vec<Effect> {
        let mut fx = Vec::new();
        let age = o.now.saturating_duration_since(self.since);

        if self.phase == Phase::Error {
            if let Some(at) = self.restart_at {
                if o.now >= at {
                    self.restart_at = None;
                    fx.push(Effect::RestartMount);
                }
            }
            return fx;
        }

        match self.phase {
            Phase::Starting => {
                if !o.rclone_alive {
                    self.enter(Phase::Error, o.now);
                    self.error = "Start failed".into();
                    fx.push(Effect::StartFailed("The drive could not be started.".into()));
                } else if o.drive_present {
                    self.enter(Phase::Running, o.now);
                    fx.push(Effect::MountReady);
                } else if age > MOUNT_TIMEOUT {
                    self.enter(Phase::Error, o.now);
                    self.error = "Start timed out".into();
                    fx.push(Effect::KillRclone);
                    fx.push(Effect::StartFailed(format!("The drive did not appear within {} seconds.", MOUNT_TIMEOUT.as_secs())));
                }
            }
            Phase::Running => {
                if !o.rclone_alive {
                    self.enter(Phase::Error, o.now);
                    self.error = "rclone stopped unexpectedly".into();
                    self.crashes.retain(|t| o.now.saturating_duration_since(*t) < CRASH_WINDOW);
                    self.crashes.push(o.now);
                    if self.auto_restart && self.crashes.len() <= MAX_CRASHES {
                        self.restart_at = Some(o.now + RESTART_DELAY);
                        fx.push(Effect::Notify(
                            Level::Warning,
                            "rclone stopped unexpectedly and will restart in 5 seconds. If a vault was unlocked, lock and unlock it again.".into(),
                        ));
                    } else {
                        fx.push(Effect::Notify(
                            Level::Error,
                            "rclone stopped unexpectedly. Press Start to try again. Pending uploads resume when it runs.".into(),
                        ));
                    }
                    return fx;
                }
                self.status_known = o.pending.is_some();
                self.track_network(&o, &mut fx);
                if let Some(p) = o.pending {
                    if p > 0 {
                        let (start, peak) = self.batch.unwrap_or((o.now, 0));
                        self.batch = Some((start, peak.max(p)));
                    } else if let Some((start, peak)) = self.batch.take() {
                        let big = peak >= BATCH_FILES || o.now.saturating_duration_since(start) >= BATCH_TIME;
                        if big && !self.stop_when_idle {
                            fx.push(Effect::Notify(Level::Info, "All uploads finished.".into()));
                        }
                    }
                    self.last_pending = p;
                }
                self.track_failures(&o, &mut fx);
                self.last_errored = o.errored;
                let fresh = match (self.stop_queued_at, o.pending_at) {
                    (None, _) => true,
                    (Some(q), Some(p)) => p >= q,
                    (Some(_), None) => false,
                };
                if self.stop_when_idle && o.pending == Some(0) && fresh {
                    fx.extend(self.begin_stop(o.now, false));
                }
            }
            Phase::Stopping => {
                if !o.rclone_alive {
                    self.enter(Phase::Stopped, o.now);
                    self.last_pending = 0;
                    fx.push(Effect::Notify(Level::Info, "The drive stopped.".into()));
                    fx.push(Effect::Stopped);
                    if self.exit_after_stop {
                        fx.push(Effect::ExitApp);
                    }
                } else if age > QUIT_TIMEOUT && !self.kill_sent {
                    self.kill_sent = true;
                    fx.push(Effect::KillRclone);
                }
            }
            Phase::Stopped | Phase::Error => {}
        }
        fx
    }

    fn track_network(&mut self, o: &Observation, fx: &mut Vec<Effect>) {
        if o.online {
            if self.offline {
                self.offline = false;
                self.online_since = Some(o.now);
            }
            self.offline_notified = false;
            return;
        }
        self.offline = true;
        self.online_since = None;
        if !self.offline_notified && o.pending.unwrap_or(0) > 0 {
            self.offline_notified = true;
            fx.push(Effect::Notify(
                Level::Info,
                "You're offline. Files wait safely in the local cache and upload when you're back online.".into(),
            ));
        }
    }

    fn track_failures(&mut self, o: &Observation, fx: &mut Vec<Effect>) {
        if o.errored == 0 {
            self.failures_notified = None;
            return;
        }
        let settled = self.online_since.is_some_and(|t| o.now.saturating_duration_since(t) >= ONLINE_GRACE);
        if !o.online || !settled || self.paused.is_some() {
            return;
        }
        let due = match self.failures_notified {
            None => true,
            Some((at, count)) => o.errored > count && o.now.saturating_duration_since(at) >= FAILURE_REPEAT,
        };
        if due {
            self.failures_notified = Some((o.now, o.errored));
            fx.push(Effect::NotifyQueue(format!(
                "{} file(s) failed to upload. rclone keeps retrying. Click to see the upload queue.",
                o.errored
            )));
        }
    }

    pub fn status(&self, drive: &str, upload_line: Option<&str>) -> (Icon, String) {
        let mut text = match self.phase {
            Phase::Stopped => "Stopped".to_string(),
            Phase::Starting => "Starting...".to_string(),
            Phase::Stopping => "Stopping...".to_string(),
            Phase::Error => {
                if self.restart_at.is_some() {
                    format!("{}, restarting...", self.error)
                } else {
                    self.error.clone()
                }
            }
            Phase::Running if self.last_pending > 0 && self.paused.is_some() => {
                format!("Uploads paused ({}), {} file(s) waiting", self.paused.as_deref().unwrap_or_default(), self.last_pending)
            }
            Phase::Running if self.last_pending > 0 && self.offline => {
                format!("Offline, {} file(s) waiting to upload", self.last_pending)
            }
            Phase::Running if self.last_pending > 0 => match upload_line {
                Some(l) if !l.is_empty() => format!("Uploading: {}", l),
                _ => format!("Uploading {} file(s)", self.last_pending),
            },
            Phase::Running if !self.status_known => format!("Running on {} (status unknown)", drive),
            Phase::Running => format!("Running on {}, all uploaded", drive),
        };
        if self.stop_when_idle {
            text.push_str(", stop queued");
        }
        let icon = match self.phase {
            Phase::Stopped => Icon::Stopped,
            Phase::Starting | Phase::Stopping => Icon::Busy,
            Phase::Error => Icon::Error,
            Phase::Running if self.last_pending > 0 => Icon::Uploading,
            Phase::Running => Icon::Ok,
        };
        (icon, text)
    }
}

#[derive(Debug, Default)]
pub struct QuotaWatch {
    warned: u8,
}

impl QuotaWatch {
    pub fn check(&mut self, used: f64, total: f64, free: f64, warn_percent: u32, name: &str) -> Option<Effect> {
        let percent = if total > 0.0 { (used / total * 100.0).round() as u32 } else { 0 };
        if free < 1024.0 * 1024.0 * 1024.0 && self.warned < 2 {
            self.warned = 2;
            return Some(Effect::Notify(
                Level::Error,
                format!("{} is almost full: only {} left. Uploads will fail when it's full.", name, crate::format::bytes(free)),
            ));
        }
        if percent >= warn_percent && self.warned < 1 {
            self.warned = 1;
            return Some(Effect::Notify(
                Level::Warning,
                format!("{} is {}% full ({} left).", name, percent, crate::format::bytes(free)),
            ));
        }
        None
    }
}

#[derive(Debug, Default)]
pub struct DiskWatch {
    level: u8,
}

impl DiskWatch {
    pub fn check(&mut self, free: u64, keep_free: u64, out_of_space: bool) -> Option<Effect> {
        const GB: u64 = 1024 * 1024 * 1024;
        let level = if out_of_space || free < GB {
            2
        } else if free < keep_free {
            1
        } else {
            0
        };
        let previous = std::mem::replace(&mut self.level, level);
        if level <= previous {
            return None;
        }
        let free_text = crate::format::bytes(free as f64);
        Some(if level == 2 {
            Effect::Notify(
                Level::Error,
                format!("The disk with the upload cache is almost full ({} free). New files can't be cached and uploads can stall. Free some space.", free_text),
            )
        } else {
            Effect::Notify(
                Level::Warning,
                format!(
                    "Only {} free on the disk with the upload cache, less than the {} it should keep free. Free some space soon.",
                    free_text,
                    crate::format::bytes(keep_free as f64)
                ),
            )
        })
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    fn obs(now: Instant, alive: bool, drive: bool, pending: Option<u64>) -> Observation {
        Observation { now, rclone_alive: alive, drive_present: drive, pending, pending_at: Some(now), errored: 0, online: true }
    }

    #[test]
    fn normal_start_upload_stop() {
        let t0 = Instant::now();
        let mut e = Engine::new(t0);
        e.started(t0);
        assert!(e.tick(obs(t0, true, false, None)).is_empty());
        assert_eq!(e.tick(obs(t0, true, true, None)), vec![Effect::MountReady]);
        assert_eq!(e.phase, Phase::Running);
        assert_eq!(e.status("G:", None).0, Icon::Ok);
        assert!(e.tick(obs(t0, true, true, Some(3))).is_empty());
        assert!(e.uploading());
        assert_eq!(e.status("G:", None), (Icon::Uploading, "Uploading 3 file(s)".into()));
        assert!(e.tick(obs(t0, true, true, Some(0))).is_empty(), "a few files finishing quickly is not announced");
        assert!(e.tick(obs(t0, true, true, Some(BATCH_FILES))).is_empty());
        assert_eq!(e.tick(obs(t0, true, true, Some(0))), vec![Effect::Notify(Level::Info, "All uploads finished.".into())]);
        e.tick(obs(t0, true, true, Some(1)));
        assert_eq!(
            e.tick(obs(t0 + BATCH_TIME, true, true, Some(0))),
            vec![Effect::Notify(Level::Info, "All uploads finished.".into())],
            "a long upload is announced"
        );
        assert!(!e.uploading());
        assert_eq!(e.begin_stop(t0, false), vec![Effect::QuitRclone]);
        assert!(e.uploading(), "stopping counts as busy");
        let fx = e.tick(obs(t0, false, false, None));
        assert!(fx.contains(&Effect::Stopped));
        assert_eq!(e.phase, Phase::Stopped);
    }

    #[test]
    fn start_failures() {
        let t0 = Instant::now();
        let mut e = Engine::new(t0);
        e.started(t0);
        let fx = e.tick(obs(t0, false, false, None));
        assert!(matches!(fx[0], Effect::StartFailed(_)));
        assert_eq!(e.phase, Phase::Error);

        e.started(t0);
        let fx = e.tick(obs(t0 + MOUNT_TIMEOUT + Duration::from_secs(1), true, false, None));
        assert_eq!(fx[0], Effect::KillRclone);
        assert_eq!(e.phase, Phase::Error);
    }

    #[test]
    fn crash_restarts_with_a_limit() {
        let t0 = Instant::now();
        let mut e = Engine::new(t0);
        for i in 0..MAX_CRASHES {
            let t = t0 + Duration::from_secs(i as u64 * 10);
            e.attached(t);
            e.tick(obs(t, false, false, None));
            assert!(e.restart_at.is_some(), "crash {} should restart", i + 1);
            assert!(e.tick(obs(t + Duration::from_secs(1), false, false, None)).is_empty());
            assert_eq!(e.tick(obs(t + RESTART_DELAY, false, false, None)), vec![Effect::RestartMount]);
        }
        let t = t0 + Duration::from_secs(100);
        e.attached(t);
        e.tick(obs(t, false, false, None));
        assert!(e.restart_at.is_none(), "too many crashes: no more automatic restarts");
        assert!(e.status("G:", None).1.contains("stopped unexpectedly"));
    }

    #[test]
    fn stop_when_idle_and_exit_after() {
        let t0 = Instant::now();
        let mut e = Engine::new(t0);
        e.attached(t0);
        e.tick(obs(t0, true, true, Some(2)));
        e.stop_when_idle = true;
        e.exit_after_stop = true;
        assert!(e.status("G:", None).1.ends_with("stop queued"));
        assert!(e.tick(obs(t0, true, true, Some(1))).is_empty());
        let fx = e.tick(obs(t0, true, true, Some(0)));
        assert!(fx.contains(&Effect::QuitRclone));
        assert_eq!(e.phase, Phase::Stopping);
        let fx = e.tick(obs(t0 + QUIT_TIMEOUT + Duration::from_secs(1), true, true, None));
        assert_eq!(fx, vec![Effect::KillRclone]);
        assert!(e.tick(obs(t0 + QUIT_TIMEOUT + Duration::from_secs(2), true, true, None)).is_empty(), "kill only once");
        let fx = e.tick(obs(t0 + QUIT_TIMEOUT + Duration::from_secs(3), false, false, None));
        assert!(fx.contains(&Effect::ExitApp));
    }

    #[test]
    fn a_reading_from_before_the_stop_request_does_not_stop_the_drive() {
        let t0 = Instant::now();
        let mut e = Engine::new(t0);
        e.attached(t0);
        let asked = t0 + Duration::from_secs(5);
        e.queue_stop(asked, true);
        let stale = Observation {
            pending_at: Some(asked - Duration::from_millis(800)),
            ..obs(asked + Duration::from_millis(200), true, true, Some(0))
        };
        assert!(e.tick(stale).is_empty(), "a reading taken before the file was queued must not stop the drive");
        assert_eq!(e.phase, Phase::Running);
        assert!(e.tick(obs(asked + Duration::from_secs(2), true, true, Some(1))).is_empty());
        let fx = e.tick(obs(asked + Duration::from_secs(9), true, true, Some(0)));
        assert!(fx.contains(&Effect::QuitRclone));
        assert!(e.exit_after_stop);
    }

    #[test]
    fn failed_uploads_notify_rarely() {
        let t0 = Instant::now();
        let mut e = Engine::new(t0);
        e.attached(t0);
        let t = t0 + ONLINE_GRACE;
        let mut o = obs(t, true, true, Some(5));
        o.errored = 2;
        assert!(matches!(e.tick(o)[0], Effect::NotifyQueue(_)));
        assert!(e.tick(o).is_empty());
        o.errored = 4;
        o.now = t + Duration::from_secs(60);
        assert!(e.tick(o).is_empty(), "more failures soon after are not announced again");
        o.now = t + FAILURE_REPEAT + Duration::from_secs(60);
        assert!(matches!(e.tick(o)[0], Effect::NotifyQueue(_)), "still growing after half an hour");
        o.errored = 0;
        assert!(e.tick(o).is_empty());
        o.errored = 1;
        assert!(matches!(e.tick(o)[0], Effect::NotifyQueue(_)), "a new problem after recovery is announced");
    }

    #[test]
    fn offline_is_one_calm_notice() {
        let t0 = Instant::now();
        let mut e = Engine::new(t0);
        e.attached(t0);
        let mut o = obs(t0 + ONLINE_GRACE, true, true, Some(3));
        o.online = false;
        o.errored = 3;
        let fx = e.tick(o);
        assert_eq!(fx.len(), 1);
        assert!(matches!(&fx[0], Effect::Notify(Level::Info, t) if t.contains("offline")));
        assert!(e.status("G:", None).1.starts_with("Offline"));
        o.errored = 5;
        assert!(e.tick(o).is_empty(), "no failure notices while offline");
        o.online = true;
        o.now += Duration::from_secs(10);
        assert!(e.tick(o).is_empty(), "failures right after reconnecting are retried quietly");
        o.now += ONLINE_GRACE;
        assert!(matches!(e.tick(o)[0], Effect::NotifyQueue(_)), "still failing two minutes after reconnecting");
    }

    #[test]
    fn paused_status_and_no_failure_notices() {
        let t0 = Instant::now();
        let mut e = Engine::new(t0);
        e.attached(t0);
        e.paused = Some("you paused them".into());
        let mut o = obs(t0 + ONLINE_GRACE, true, true, Some(4));
        o.errored = 1;
        assert!(e.tick(o).is_empty());
        assert_eq!(e.status("G:", None).1, "Uploads paused (you paused them), 4 file(s) waiting");
    }

    #[test]
    fn disk_warnings() {
        let gb = 1024 * 1024 * 1024;
        let mut d = DiskWatch::default();
        assert!(d.check(50 * gb, 10 * gb, false).is_none());
        assert!(matches!(d.check(8 * gb, 10 * gb, false), Some(Effect::Notify(Level::Warning, _))));
        assert!(d.check(7 * gb, 10 * gb, false).is_none(), "warn once per level");
        assert!(matches!(d.check(gb / 2, 10 * gb, false), Some(Effect::Notify(Level::Error, _))));
        assert!(d.check(20 * gb, 10 * gb, false).is_none(), "recovered");
        assert!(matches!(d.check(20 * gb, 10 * gb, true), Some(Effect::Notify(Level::Error, _))), "rclone says out of space");
    }

    #[test]
    fn quota_warnings() {
        let gb = 1024.0 * 1024.0 * 1024.0;
        let mut q = QuotaWatch::default();
        assert!(q.check(50.0 * gb, 100.0 * gb, 50.0 * gb, 90, "Google Drive").is_none());
        assert!(matches!(q.check(91.0 * gb, 100.0 * gb, 9.0 * gb, 90, "Google Drive"), Some(Effect::Notify(Level::Warning, _))));
        assert!(q.check(92.0 * gb, 100.0 * gb, 8.0 * gb, 90, "Google Drive").is_none());
        assert!(matches!(q.check(99.5 * gb, 100.0 * gb, 0.5 * gb, 90, "Google Drive"), Some(Effect::Notify(Level::Error, _))));
        assert!(q.check(99.9 * gb, 100.0 * gb, 0.1 * gb, 90, "Google Drive").is_none());
    }
}
