use super::*;

impl App {
    pub(super) fn start_mass_guard(&self, on: bool) {
        let (gen, quiet, limit, drive) = {
            let st = self.state.borrow();
            (
                st.mass_gen.clone(),
                st.mass_quiet.clone(),
                st.config.mass_change_limit as usize,
                st.config.drive().unwrap_or_default(),
            )
        };
        let mine = gen.fetch_add(1, Ordering::SeqCst) + 1;
        if !on || limit == 0 || drive.is_empty() || self.phase() != Phase::Running {
            return;
        }
        let shared = self.shared.clone();
        let marker = self.paths.data_dir.join(backup_window::BACKUP_MARKER);
        std::thread::spawn(move || {
            let mut guard = crate::massguard::MassGuard::new(limit, crate::massguard::WINDOW, crate::massguard::FRESH);
            let mut checked: Option<(Instant, bool)> = None;
            let root = format!("{}\\", drive);
            log::write(&format!("Watching {} for mass changes", drive));
            let result = win::watch_changes(&root, |change| {
                if gen.load(Ordering::SeqCst) != mine {
                    return false;
                }
                let cli_backup = match checked {
                    Some((t, v)) if t.elapsed() < Duration::from_secs(2) => v,
                    _ => {
                        let v = backup_window::marker_active(&marker);
                        checked = Some((Instant::now(), v));
                        v
                    }
                };
                if quiet.load(Ordering::Relaxed) || cli_backup {
                    return true;
                }
                if let Some(n) = guard.record(Instant::now(), change) {
                    shared.post(Msg::MassChange(n));
                }
                true
            });
            if let Err(e) = result {
                if gen.load(Ordering::SeqCst) == mine {
                    log::write(&format!("Mass-change guard: {}", e));
                }
            }
        });
    }

    pub(super) fn on_mass_change(&self, n: usize) {
        let drive = self.drive();
        log::write(&format!(
            "Mass change: {} existing files on {} were changed, renamed or deleted within a minute; uploads paused",
            n, drive
        ));
        self.state.borrow_mut().mass_alert = Some(n);
        self.save_pause();
        self.sync_pause(&self.shared.snapshot());
        self.balloon_click(
            Level::Error,
            &format!(
                "{} files on {} changed at once. If you didn't do this, it could be ransomware. Uploads are paused so your cloud copies stay safe.",
                n, drive
            ),
            Click::Guard,
        );
        self.refresh_ui();
    }

    pub(super) fn resume_after_mass_change(&self) {
        if self.state.borrow_mut().mass_alert.take().is_none() {
            return;
        }
        self.save_pause();
        self.sync_pause(&self.shared.snapshot());
        log::write("Uploads resumed after the mass-change warning");
        self.start_mass_guard(self.cfg().mass_change_guard);
        self.refresh_ui();
    }
}
