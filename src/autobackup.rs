use super::*;
use crate::backup::{plan, run};
use std::collections::HashMap;

const CHECK_EVERY: Duration = Duration::from_secs(60);
const START_GRACE: Duration = Duration::from_secs(120);
const MODES: [(plan::Mode, &str); 2] = [(plan::Mode::Photos, "photos"), (plan::Mode::Folder, "folder")];

pub(super) struct AutoBackup {
    started: Instant,
    checked: Option<Instant>,
    pub(super) running: Option<Arc<AtomicBool>>,
    reminded: HashMap<&'static str, String>,
}

impl Default for AutoBackup {
    fn default() -> Self {
        AutoBackup { started: Instant::now(), checked: None, running: None, reminded: HashMap::new() }
    }
}

fn same_path(a: &str, b: &str) -> bool {
    let norm = |p: &str| p.trim().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    norm(a) == norm(b)
}

fn reachable(dest: &str) -> bool {
    let p = std::path::Path::new(dest.trim());
    p.is_dir() || p.parent().is_some_and(|d| d.is_dir())
}

impl App {
    pub(super) fn tick_auto_backup(&self) {
        {
            let mut st = self.state.borrow_mut();
            let a = &mut st.auto_backup;
            if a.started.elapsed() < START_GRACE || a.checked.is_some_and(|t| t.elapsed() < CHECK_EVERY) {
                return;
            }
            a.checked = Some(Instant::now());
        }
        let cfg = Config::load(&self.paths.config).unwrap_or_else(|_| self.cfg());
        if cfg.backup_auto_days == 0
            || self.phase() != Phase::Running
            || self.backup_active()
            || self.current_pause().is_some()
            || self.state.borrow().auto_backup.running.is_some()
        {
            return;
        }
        let history = health::load_history(&self.paths);
        let today = win::timestamp().get(..10).unwrap_or_default().to_string();
        for (mode, name) in MODES {
            let (source, dest) = backup_window::mode_folders_of(&cfg, mode);
            if source.trim().is_empty() || dest.trim().is_empty() {
                continue;
            }
            let done: Vec<&health::HistoryEntry> =
                history.iter().filter(|e| e.mode == name && same_path(&e.dest, &dest) && !e.stopped).collect();
            let Some(last) = done.last() else { continue };
            let age = health::days_since(&last.when).unwrap_or(0);
            if age < cfg.backup_auto_days as i64 || !std::path::Path::new(source.trim()).is_dir() {
                continue;
            }
            if !reachable(&dest) {
                let mut st = self.state.borrow_mut();
                if st.auto_backup.reminded.get(name) != Some(&today) {
                    st.auto_backup.reminded.insert(name, today.clone());
                    drop(st);
                    log::write(&format!("Automatic {} backup is due, but {} isn't available", name, dest));
                    self.balloon_click(
                        Level::Info,
                        &format!(
                            "Your {} backup is {} days old. Unlock the vault for {} and Mountwise backs up by itself, or back up now.",
                            if mode == plan::Mode::Photos { "photo" } else { "folder" },
                            age,
                            dest.trim()
                        ),
                        Click::BackupNow,
                    );
                }
                continue;
            }
            self.start_auto_backup(mode, name, source.trim().to_string(), dest.trim().to_string(), &cfg);
            return;
        }
    }

    fn start_auto_backup(&self, mode: plan::Mode, name: &'static str, source: String, dest: String, cfg: &Config) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.state.borrow_mut().auto_backup.running = Some(cancel.clone());
        log::write(&format!("Automatic {} backup started: {} -> {}", name, source, dest));
        let mut opts = backup_window::plan_options(cfg);
        let verify = cfg.backup_verify;
        let keep_versions_days = cfg.backup_keep_versions_days;
        let shared = self.shared.clone();
        let marker = self.paths.data_dir.join(backup_window::BACKUP_MARKER);
        std::thread::spawn(move || {
            let _ = std::fs::write(&marker, std::process::id().to_string());
            let (src, dst) = (PathBuf::from(&source), PathBuf::from(&dest));
            if mode == plan::Mode::Photos {
                opts.user_dates = Arc::new(crate::backup::userdates::UserDates::load(&dst));
            }
            let scanned = match mode {
                plan::Mode::Photos => plan::scan(&src, &opts, &cancel, &mut |_| {}),
                plan::Mode::Folder => plan::scan_folder(&src, &opts, &cancel, &mut |_| {}),
            };
            let report = scanned.map(|p| {
                let _ = std::fs::create_dir_all(&dst);
                let never = AtomicBool::new(false);
                run::run(
                    &p,
                    &dst,
                    &run::Options { verify, stamp: win::timestamp(), keep_versions_days },
                    &run::NoHooks,
                    &cancel,
                    &never,
                )
            });
            let _ = std::fs::remove_file(&marker);
            shared.post(Msg::AutoBackupDone(Box::new(monitor::AutoBackupResult { mode: name, source, dest, report })));
        });
    }

    pub(super) fn cancel_auto_backup(&self) -> bool {
        match &self.state.borrow().auto_backup.running {
            Some(c) => {
                c.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    pub(super) fn on_auto_backup_done(&self, r: monitor::AutoBackupResult) {
        self.state.borrow_mut().auto_backup.running = None;
        let rep = match r.report {
            Ok(rep) => rep,
            Err(e) => {
                log::write(&format!("Automatic {} backup failed: {}", r.mode, e));
                return;
            }
        };
        let p = &rep.progress;
        log::write(&format!(
            "Automatic {} backup finished: {} copied, {} updated, {} moved, {} failed, cancelled: {}",
            r.mode, p.copied, p.updated, p.moved, p.failed, rep.cancelled
        ));
        let entry = health::HistoryEntry {
            when: win::timestamp(),
            mode: r.mode.into(),
            source: r.source,
            dest: r.dest,
            copied: p.copied,
            updated: p.updated,
            moved: p.moved,
            failed: p.failed,
            report: rep.report_file.as_ref().map(|f| f.display().to_string()).unwrap_or_default(),
            stopped: rep.cancelled,
            versions_removed: rep.versions_removed,
        };
        let changed = p.copied + p.updated;
        let text = if p.failed > 0 {
            format!("Automatic backup finished with {} problem(s). See the report.", p.failed)
        } else {
            format!("Automatic backup: {} new or changed file(s) backed up.", format::thousands(changed as u64))
        };
        super::shell::record_backup(&self.paths, &text, entry);
        if !rep.cancelled && (changed > 0 || p.failed > 0) {
            self.balloon_click(if p.failed > 0 { Level::Warning } else { Level::Info }, &text, Click::Backup);
        }
        self.refresh_ui();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_compare_loosely() {
        assert!(same_path(r"R:\Backup\", "r:/backup"));
        assert!(!same_path(r"R:\Backup", r"R:\Backup2"));
    }
}
