use super::*;
use crate::backup::verify;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MAX_FILES: usize = 300;
const MAX_BYTES: u64 = 2 << 30;
const EVERY_DAYS: i64 = 30;

#[derive(Serialize, Deserialize, Clone, Default)]
pub(super) struct CheckRecord {
    pub when: String,
    pub dest: String,
    pub checked: usize,
    pub problems: usize,
    pub report: String,
}

fn checks_file(paths: &Paths) -> PathBuf {
    paths.data_dir.join("backup-checks.json")
}

pub(super) fn load_checks(paths: &Paths) -> HashMap<String, CheckRecord> {
    std::fs::read_to_string(checks_file(paths)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn key(dest: &str) -> String {
    dest.trim().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

fn today_number() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86400).unwrap_or(1)
}

impl App {
    pub(super) fn backup_destinations(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in health::load_history(&self.paths).iter().rev().filter(|e| !e.stopped) {
            if !out.iter().any(|d| key(d) == key(&e.dest)) {
                out.push(e.dest.clone());
            }
        }
        out
    }

    pub(super) fn check_backup_now(&self) {
        let m = &self.shell.main;
        let dest = m.get_bk_dest().trim().to_string();
        if dest.is_empty() || !std::path::Path::new(&dest).join(crate::backup::index::DIR).is_dir() {
            return self.error("There is no backup to check in that folder yet. Back up first, or choose the backup folder.");
        }
        self.start_backup_check(dest, true);
    }

    pub(super) fn start_backup_check(&self, dest: String, manual: bool) {
        if self.state.borrow().check_running.is_some() {
            if manual {
                self.dialog(|h| win::info(h, "A backup check is already running."));
            }
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.state.borrow_mut().check_running = Some(cancel.clone());
        log::write(&format!("Checking the backup in {}", dest));
        if manual {
            self.balloon(
                Level::Info,
                "Checking your backup. Mountwise reads back a sample of the files; this can take a while.",
                false,
            );
        }
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let root = PathBuf::from(&dest);
            let mut report = verify::check(&root, MAX_FILES, MAX_BYTES, today_number(), &cancel, &mut |_, _| {});
            report.report_file = verify::write_report(&root, &win::timestamp(), &report).ok();
            shared.post(Msg::BackupCheckDone(Box::new(monitor::BackupCheckResult { dest, report, manual })));
        });
        self.refresh_ui();
    }

    pub(super) fn on_backup_check_done(&self, r: monitor::BackupCheckResult) {
        self.state.borrow_mut().check_running = None;
        let rep = &r.report;
        log::write(&format!(
            "Backup check of {}: {} of {} files checked, {} missing, {} damaged{}",
            r.dest,
            rep.checked,
            rep.in_backup,
            rep.missing.len(),
            rep.damaged.len(),
            if rep.cancelled { ", stopped" } else { "" }
        ));
        let report = rep.report_file.as_ref().map(|f| f.display().to_string()).unwrap_or_default();
        if !rep.cancelled {
            let mut all = load_checks(&self.paths);
            all.insert(
                key(&r.dest),
                CheckRecord {
                    when: win::timestamp(),
                    dest: r.dest.clone(),
                    checked: rep.checked,
                    problems: rep.problems(),
                    report: report.clone(),
                },
            );
            if let Ok(json) = serde_json::to_string_pretty(&all) {
                let _ = std::fs::write(checks_file(&self.paths), json);
            }
        }
        let summary = if rep.problems() > 0 {
            format!(
                "The backup check found problems in {}: {} missing and {} damaged of {} files checked. Back up again to repair them.",
                r.dest,
                rep.missing.len(),
                rep.damaged.len(),
                rep.checked
            )
        } else {
            format!("Backup check: all {} checked files in {} are intact.", rep.checked, r.dest)
        };
        if r.manual && !rep.cancelled {
            let open = self.dialog(|h| win::ask_yes_no(h, &format!("{}\n\nOpen the report?", summary), false, false));
            if open && !report.is_empty() {
                win::shell_open(&PathBuf::from(&report), None);
            }
        } else if rep.problems() > 0 {
            self.balloon_click(Level::Warning, &summary, Click::Backup);
        }
        self.refresh_ui();
    }

    pub(super) fn tick_backup_check(&self) {
        if self.phase() != Phase::Running
            || self.backup_active()
            || self.current_pause().is_some()
            || self.state.borrow().check_running.is_some()
            || self.state.borrow().auto_backup.running.is_some()
        {
            return;
        }
        {
            let mut st = self.state.borrow_mut();
            if st.check_considered.is_some_and(|t| t.elapsed() < Duration::from_secs(600)) {
                return;
            }
            st.check_considered = Some(Instant::now());
        }
        let checks = load_checks(&self.paths);
        for dest in self.backup_destinations() {
            let due = checks.get(&key(&dest)).and_then(|c| health::days_since(&c.when)).is_none_or(|d| d >= EVERY_DAYS);
            let root = std::path::Path::new(dest.trim());
            if due && root.join(crate::backup::index::DIR).is_dir() {
                return self.start_backup_check(dest, false);
            }
        }
    }

    pub(super) fn cancel_backup_check(&self) {
        if let Some(c) = &self.state.borrow().check_running {
            c.store(true, Ordering::Relaxed);
        }
    }
}
