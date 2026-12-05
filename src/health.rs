use super::*;
use serde::{Deserialize, Serialize};
use slint::{ModelRc, VecModel};

const OK: i32 = 0;
const INFO: i32 = 1;
const WARN: i32 = 2;
const ERROR: i32 = 3;
const HISTORY_KEEP: usize = 200;

#[derive(Serialize, Deserialize, Clone, Default)]
pub(super) struct HistoryEntry {
    pub when: String,
    pub mode: String,
    pub source: String,
    pub dest: String,
    pub copied: usize,
    pub updated: usize,
    pub moved: usize,
    pub failed: usize,
    #[serde(default)]
    pub report: String,
    #[serde(default)]
    pub stopped: bool,
    #[serde(default)]
    pub versions_removed: usize,
}

#[derive(Clone)]
pub(super) struct Probe {
    at: Instant,
    winfsp: bool,
    rclone: Option<PathBuf>,
    setup: bool,
    protected: bool,
}

fn history_file(paths: &Paths) -> PathBuf {
    paths.data_dir.join("backup-history.jsonl")
}

pub(super) fn load_history(paths: &Paths) -> Vec<HistoryEntry> {
    std::fs::read_to_string(history_file(paths))
        .map(|t| t.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

pub(super) fn append_history(paths: &Paths, entry: HistoryEntry) {
    let mut all = load_history(paths);
    all.push(entry);
    let skip = all.len().saturating_sub(HISTORY_KEEP);
    let text: String = all[skip..].iter().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
    let _ = std::fs::write(history_file(paths), text);
}

fn result_text(e: &HistoryEntry) -> String {
    let mut parts = Vec::new();
    if e.copied > 0 {
        parts.push(format!("{} new", format::thousands(e.copied as u64)));
    }
    if e.updated > 0 {
        parts.push(format!("{} changed", format::thousands(e.updated as u64)));
    }
    if e.moved > 0 {
        parts.push(format!("{} moved", format::thousands(e.moved as u64)));
    }
    if e.failed > 0 {
        parts.push(format!("{} failed", format::thousands(e.failed as u64)));
    }
    if e.versions_removed > 0 {
        parts.push(format!("old versions from {} earlier backup(s) removed", e.versions_removed));
    }
    let mut text = if parts.is_empty() { "Nothing new to back up".to_string() } else { parts.join(", ") };
    if e.stopped {
        text.push_str(" (stopped before the end)");
    }
    text
}

pub(super) fn days_since(stamp: &str) -> Option<i64> {
    let date = |s: &str| -> Option<i64> {
        let y = s.get(..4)?.parse().ok()?;
        let m = s.get(5..7)?.parse().ok()?;
        let d = s.get(8..10)?.parse().ok()?;
        Some(crate::backup::time::DateTime::date(y, m, d)?.to_unix() / 86400)
    };
    Some(date(&win::timestamp())? - date(stamp)?)
}

fn row(id: &str, title: &str, detail: String, state: i32, action: &str) -> shell::HealthRow {
    shell::HealthRow { id: id.into(), title: title.into(), detail: detail.into(), state, action: action.into() }
}

impl App {
    pub(super) fn wire_health(self: &Rc<Self>) {
        let m = &self.shell.main;
        let w = Rc::downgrade(self);
        let w2 = w.clone();
        m.on_health_fix(move |id| {
            if let Some(a) = w2.upgrade() {
                if a.modal.get() == 0 {
                    a.health_fix(&id);
                }
            }
        });
        let w2 = w.clone();
        m.on_open_history(move || {
            if let Some(a) = w2.upgrade() {
                a.show_history();
            }
        });
        m.on_history_open_report(move |i| {
            if let Some(a) = w.upgrade() {
                a.history_open_report(i);
            }
        });
    }

    fn probe(&self, fresh: bool) -> Probe {
        if let Some(p) = self.shell.probe.borrow().as_ref().filter(|p| !fresh && p.at.elapsed() < Duration::from_secs(30)) {
            return p.clone();
        }
        let cfg = self.cfg();
        let setup = self.rclone_setup_file(&cfg);
        let p = Probe {
            at: Instant::now(),
            winfsp: win::winfsp_installed(),
            rclone: find_rclone(&cfg, &self.paths.dir),
            setup: setup.as_ref().is_some_and(|f| f.is_file()),
            protected: setup.as_ref().is_some_and(|f| config::rclone_config_file_is_encrypted(f)),
        };
        *self.shell.probe.borrow_mut() = Some(p.clone());
        p
    }

    fn health_rows(&self, snap: &Snapshot, fresh: bool) -> Vec<shell::HealthRow> {
        let p = self.probe(fresh);
        let (cfg, phase, kits) = {
            let st = self.state.borrow();
            (st.config.clone(), st.engine.phase, st.kits.clone())
        };
        let drive = cfg.drive().unwrap_or_default();
        let cloud = cfg.cloud_name();
        let running = phase == Phase::Running;
        let mut rows = Vec::new();

        rows.push(if p.winfsp {
            row("winfsp", "WinFsp driver", "Installed. rclone uses it to create the drive letter.".into(), OK, "")
        } else {
            row("winfsp", "WinFsp driver", "Not installed. rclone needs it to create the drive letter.".into(), ERROR, "Install")
        });

        rows.push(match (&p.rclone, snap.rclone_version, snap.latest_rclone) {
            (None, _, _) => row("rclone-missing", "rclone", "rclone wasn't found.".into(), ERROR, "Install"),
            (Some(_), Some(have), Some(latest)) if latest > have => row(
                "rclone-update",
                "rclone",
                format!(
                    "Version {} is installed; {} is available.",
                    rclone::version_string(have),
                    rclone::version_string(latest)
                ),
                INFO,
                "Update",
            ),
            (Some(exe), have, _) => row(
                "rclone",
                "rclone",
                match have {
                    Some(v) => format!("Version {}, up to date.", rclone::version_string(v)),
                    None => format!("Found at {}.", exe.display()),
                },
                OK,
                "",
            ),
        });

        rows.push(if p.setup && !cfg.remote.trim().is_empty() {
            row("setup", "Cloud setup", format!("Using {}.", cfg.remote_spec()), OK, "")
        } else {
            row("setup", "Cloud setup", "No cloud is set up yet.".into(), ERROR, "Set up")
        });

        rows.push(match phase {
            Phase::Running => row("drive", "Drive", format!("Running at {}.", drive), OK, ""),
            Phase::Starting => row("drive", "Drive", format!("Starting at {}...", drive), INFO, ""),
            Phase::Stopping => row("drive", "Drive", "Stopping...".into(), INFO, ""),
            Phase::Stopped if self.waiting_for_internet() => row(
                "drive",
                "Drive",
                "Waiting for the internet. The drive starts as soon as this PC is online.".into(),
                INFO,
                "Start now",
            ),
            Phase::Stopped => row("drive", "Drive", "Stopped.".into(), WARN, "Start"),
            Phase::Error => row("drive", "Drive", "Stopped because of an error. Status details has more.".into(), ERROR, "Start"),
        });

        if snap.login_problem {
            rows.push(row(
                "login",
                "Cloud login",
                format!("The {} login expired or was revoked. Reconnect to sign in again.", cloud),
                ERROR,
                "Reconnect",
            ));
        } else if running {
            rows.push(row("login", "Cloud login", "Signed in.".into(), OK, ""));
        }

        if let Some((used, total, _, pct)) = snap.about.as_ref().and_then(|a| a.usage()) {
            let detail = format!("{} of {} used ({}%).", format::bytes(used), format::bytes(total), pct);
            rows.push(if pct >= cfg.quota_warn_percent {
                row("quota", "Cloud storage", format!("{} Uploads stop when it is full.", detail), WARN, "")
            } else {
                row("quota", "Cloud storage", detail, OK, "")
            });
        }

        let disk = snap.stats.as_ref().and_then(|s| s.disk_cache.as_ref());
        if let Some(free) = snap.cache_free {
            const GB: u64 = 1024 * 1024 * 1024;
            let keep = config::parse_size(&cfg.cache_min_free_space).unwrap_or(0);
            let full = disk.is_some_and(|d| d.out_of_space);
            let text = format!("{} free on the disk with the upload cache.", format::bytes(free as f64));
            rows.push(if full || free < GB {
                row("cache", "Cache disk", format!("{} New files can't be cached. Free some space.", text), ERROR, "")
            } else if free < keep {
                row("cache", "Cache disk", format!("{} It should keep {} free.", text, format::bytes(keep as f64)), WARN, "")
            } else {
                row("cache", "Cache disk", text, OK, "")
            });
        }

        if let Some(d) = disk.filter(|_| running) {
            rows.push(if d.errored_files > 0 {
                row("uploads", "Uploads", format!("{} failed and will be retried.", format::files(d.errored_files)), WARN, "Show")
            } else if d.uploads_in_progress + d.uploads_queued > 0 {
                row(
                    "uploads",
                    "Uploads",
                    format!("{} waiting to upload.", format::files(d.uploads_in_progress + d.uploads_queued)),
                    OK,
                    "Show",
                )
            } else {
                row("uploads", "Uploads", "Everything is uploaded.".into(), OK, "")
            });
        }

        match self.current_pause() {
            Some(Pause::User) if running => rows.push(row(
                "pause",
                "Uploads paused",
                "You paused uploads. Files wait safely in the local cache.".into(),
                WARN,
                "Resume",
            )),
            Some(p) if p.automatic() && running => rows.push(row(
                "pause",
                "Uploads paused",
                format!("Paused because of the {}. They continue when it ends.", p.label()),
                INFO,
                "Upload anyway",
            )),
            _ => {}
        }
        if snap.net.is_some_and(|n| !n.online) && running {
            rows.push(row(
                "offline",
                "Internet",
                "This PC is offline. Files wait safely in the local cache and upload when it's back online.".into(),
                WARN,
                "",
            ));
        }

        let vaults = &snap.crypto.vaults_on_drive;
        if !vaults.is_empty() {
            let open = snap.crypto.without_idle_lock();
            rows.push(if open.is_empty() {
                row("idle", "Vault auto-lock", "All vaults lock by themselves when not used.".into(), OK, "")
            } else {
                row(
                    "idle",
                    "Vault auto-lock",
                    format!(
                        "{} stay unlocked when you are away. Turn on auto-lock in the vault's options in Cryptomator.",
                        open.join(", ")
                    ),
                    WARN,
                    "Open Cryptomator",
                )
            });
            let missing: Vec<String> =
                vaults.iter().filter(|v| !kits.contains_key(&v.path.trim().to_lowercase())).map(|v| v.name()).collect();
            rows.push(if missing.is_empty() {
                row("kits", "Recovery kits", "Saved for every vault.".into(), OK, "")
            } else {
                row(
                    "kits",
                    "Recovery kits",
                    format!("Not saved for {}. A kit helps if the vault's key file is ever damaged.", missing.join(", ")),
                    INFO,
                    "Vaults",
                )
            });
        }

        rows.push(if cfg.lock_vaults_on_exit {
            row("exit-lock", "Lock on exit", "Vaults are locked when Mountwise exits or Windows shuts down.".into(), OK, "")
        } else {
            row(
                "exit-lock",
                "Lock on exit",
                "Vaults stay unlocked after Mountwise exits or Windows shuts down.".into(),
                WARN,
                "Turn on",
            )
        });

        let alert = self.state.borrow().mass_alert;
        rows.push(match (cfg.mass_change_guard && cfg.mass_change_limit > 0, alert) {
            (_, Some(n)) => row(
                "mass",
                "Ransomware guard",
                format!("{} files changed at once. Uploads are paused until you check your files.", n),
                ERROR,
                "Resume uploads",
            ),
            (true, None) => row(
                "mass",
                "Ransomware guard",
                format!("Uploads pause if {} or more existing files change within a minute.", cfg.mass_change_limit),
                OK,
                "",
            ),
            (false, None) => row(
                "mass-on",
                "Ransomware guard",
                "Turned off. If ransomware changed your files, the damaged copies would upload right away.".into(),
                WARN,
                "Turn on",
            ),
        });

        if let Some(r) = self.offline_health() {
            rows.push(r);
        }

        let checks = backupcheck::load_checks(&self.paths);
        if let Some(bad) = checks.values().find(|c| c.problems > 0) {
            rows.push(row(
                "check-report",
                "Backup check",
                format!(
                    "{} problem(s) found in {} on {}. Back up again to repair them.",
                    bad.problems,
                    bad.dest,
                    bad.when.get(..10).unwrap_or_default()
                ),
                WARN,
                "Open report",
            ));
        } else if let Some(last) = checks.values().max_by(|a, b| a.when.cmp(&b.when)) {
            rows.push(row(
                "check",
                "Backup check",
                format!(
                    "The last check read back {} files on {}; all were intact.",
                    last.checked,
                    last.when.get(..10).unwrap_or_default()
                ),
                OK,
                "",
            ));
        }

        rows.push(match self.last_backup_stamp() {
            None => row("backup", "Backup", "No backup yet.".into(), INFO, "Back up"),
            Some(stamp) => match days_since(&stamp) {
                Some(d) if d > 30 => row("backup", "Backup", format!("The last backup was {} days ago.", d), WARN, "Back up"),
                Some(0) => row("backup", "Backup", "Backed up today.".into(), OK, ""),
                Some(1) => row("backup", "Backup", "Backed up yesterday.".into(), OK, ""),
                Some(d) => row("backup", "Backup", format!("Backed up {} days ago.", d), OK, ""),
                None => row("backup", "Backup", format!("Last backup: {}.", stamp), OK, ""),
            },
        });

        if p.setup {
            rows.push(if p.protected {
                row(
                    "protect",
                    "rclone setup password",
                    if self.saved_setup_password().is_some() {
                        "Your cloud login in rclone.conf is password-protected. The password is remembered for your Windows account on this PC.".into()
                    } else {
                        "Your cloud login in rclone.conf is password-protected.".into()
                    },
                    OK,
                    "",
                )
            } else {
                row(
                    "protect",
                    "rclone setup password",
                    "Your cloud login in rclone.conf is not password-protected. Anyone with this file can open your cloud."
                        .into(),
                    INFO,
                    "Protect",
                )
            });
        }

        let have = rclone::parse_version(env!("CARGO_PKG_VERSION"));
        rows.push(match (snap.latest_app, have) {
            (Some(latest), Some(have)) if latest > have => row(
                "app-update",
                "Mountwise",
                format!("Version {} is available. You have {}.", rclone::version_string(latest), env!("CARGO_PKG_VERSION")),
                INFO,
                if self.can_self_update() { "Update now" } else { "Download" },
            ),
            _ => row("app", "Mountwise", format!("Version {}.", env!("CARGO_PKG_VERSION")), OK, ""),
        });

        rows.sort_by_key(|r| -r.state);
        rows
    }

    pub(super) fn update_health(&self, snap: &Snapshot, fresh: bool) {
        let rows = self.health_rows(snap, fresh);
        let worst = rows.iter().map(|r| r.state).max().unwrap_or(OK);
        let count = |s: i32| rows.iter().filter(|r| r.state == s).count();
        let summary = match worst {
            ERROR => format!("{} problem(s) need fixing.", count(ERROR)),
            WARN => format!("{} thing(s) need attention.", count(WARN)),
            INFO => format!("Everything works. {} suggestion(s) below.", count(INFO)),
            _ => "Everything looks good.".to_string(),
        };
        let m = &self.shell.main;
        if m.get_health_worst() != worst {
            m.set_health_worst(worst);
        }
        if m.get_health_summary() != summary {
            m.set_health_summary(summary.into());
        }
        let old: Vec<shell::HealthRow> = {
            use slint::Model;
            m.get_health_rows().iter().collect()
        };
        if old != rows {
            m.set_health_rows(ModelRc::new(VecModel::from(rows)));
        }
    }

    fn go_to(&self, page: i32) {
        self.shell.main.set_page(page);
        self.page_changed(page);
    }

    fn health_fix(self: &Rc<Self>, id: &str) {
        match id {
            "winfsp" => self.offer_winfsp_install(),
            "rclone-missing" => {
                win::open_console(
                    "\"winget install --id Rclone.Rclone --exact & echo. & echo When it says it is done, close this window and press Start.\"",
                    &[],
                );
            }
            "rclone-update" => self.upgrade_rclone(),
            "setup" => self.show_wizard(),
            "drive" => self.start_mount(),
            "login" => {
                let cfg = self.cfg();
                if let Some(exe) = find_rclone(&cfg, &self.paths.dir) {
                    win::open_console(
                        &format!(
                            "\"\"{}\" config reconnect {} & echo. & echo When it says it is done, close this window and press Start.\"",
                            exe.display(),
                            cfg.remote_name()
                        ),
                        &self.console_env(&cfg),
                    );
                }
            }
            "uploads" => self.go_to(4),
            "idle" => self.open_cryptomator(),
            "kits" => self.go_to(1),
            "exit-lock" => self.health_switch("LockVaultsOnExit"),
            "mass" => self.resume_after_mass_change(),
            "pause" => self.resume_uploads(),
            "check-report" => {
                if let Some(bad) = backupcheck::load_checks(&self.paths).values().find(|c| c.problems > 0) {
                    win::shell_open(&PathBuf::from(&bad.report), None);
                }
            }
            "mass-on" => {
                self.health_switch("MassChangeGuard");
                self.start_mass_guard(true);
            }
            "backup" => self.go_to(2),
            "offline" => self.go_to(5),
            "protect" => self.manage_setup_password(),
            "app-update" => self.start_update(),
            _ => {}
        }
        self.update_health(&self.shared.snapshot(), true);
    }

    fn health_switch(&self, key: &str) {
        let mut cfg = Config::load(&self.paths.config).unwrap_or_else(|_| self.cfg());
        check_set(&mut cfg, key, true);
        if let Err(e) = cfg.save(&self.paths.config) {
            return self.error(&format!("Settings could not be saved: {}", e));
        }
        log::write(&format!("Setting {} = true", key));
        self.apply_saved_config(&cfg);
    }

    pub(super) fn show_history(&self) {
        let rows: Vec<shell::HistoryRow> = load_history(&self.paths)
            .iter()
            .rev()
            .map(|e| shell::HistoryRow {
                when: shell::when_text(&e.when).into(),
                kind: if e.mode == "folder" { "Folder backup" } else { "Photo backup" }.into(),
                into: format!("{}  →  {}", e.source, e.dest).into(),
                result: result_text(e).into(),
                problems: e.failed as i32,
                has_report: !e.report.is_empty() && std::path::Path::new(&e.report).is_file(),
            })
            .collect();
        let m = &self.shell.main;
        m.set_history_rows(ModelRc::new(VecModel::from(rows)));
        m.set_page(7);
        self.page_changed(7);
        self.show_main();
    }

    pub(super) fn open_last_report(&self) {
        if load_history(&self.paths).last().is_some_and(|e| !e.report.is_empty()) {
            self.history_open_report(0);
        } else {
            self.show_history();
        }
    }

    fn history_open_report(&self, i: i32) {
        let all = load_history(&self.paths);
        let Some(e) = all.iter().rev().nth(i.max(0) as usize) else { return };
        let report = PathBuf::from(&e.report);
        if report.is_file() {
            win::shell_open(&report, None);
        } else {
            self.error(&format!("The report is no longer there:\n{}\n\nIs the vault unlocked?", report.display()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_lists_only_what_happened() {
        let e = HistoryEntry { copied: 1200, moved: 2, ..Default::default() };
        assert_eq!(result_text(&e), "1,200 new, 2 moved");
        let e = HistoryEntry { stopped: true, ..Default::default() };
        assert_eq!(result_text(&e), "Nothing new to back up (stopped before the end)");
    }
}
