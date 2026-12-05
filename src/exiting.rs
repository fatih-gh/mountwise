use super::*;

impl App {
    pub(super) fn request_exit(self: &Rc<Self>) {
        self.cancel_backup_check();
        let gui_backup =
            matches!(self.backup_state.borrow().stage, backup_window::Stage::Scanning | backup_window::Stage::Copying);
        if gui_backup || self.cancel_auto_backup() {
            self.backup_state.borrow().cancel.store(true, Ordering::Relaxed);
            if !std::mem::replace(&mut self.state.borrow_mut().exit_waits_for_backup, true) {
                log::write("Exit: stopping the backup first; it continues where it stopped the next time");
                self.balloon(Level::Info, "Stopping the backup, then exiting safely...", false);
            }
            let app = self.clone();
            slint::Timer::single_shot(Duration::from_millis(500), move || app.request_exit());
            return;
        }
        self.state.borrow_mut().exit_waits_for_backup = false;
        let stop_drive = match self.phase() {
            Phase::Running | Phase::Starting => true,
            Phase::Stopping => {
                self.state.borrow_mut().engine.exit_after_stop = true;
                return;
            }
            _ => false,
        };
        let lock_on_exit = self.state.borrow().config.lock_vaults_on_exit;
        let crypto = monitor::crypto_status(&self.drive());
        let lock = (stop_drive && crypto.unlocked_on_drive()) || (lock_on_exit && crypto.any_unlocked());
        log::write(&format!(
            "Exit: {}{}",
            if lock { "locking the vaults, then " } else { "" },
            if stop_drive { "stopping the drive safely" } else { "closing" }
        ));
        if lock {
            return self.begin_lock(AfterLock::Exit { stop_drive }, true);
        }
        self.finish_exit(stop_drive);
    }

    pub(super) fn finish_exit(self: &Rc<Self>, stop_drive: bool) {
        if stop_drive && self.phase() == Phase::Starting {
            self.do_stop(true, true);
        } else if stop_drive {
            self.continue_stop(true);
        } else {
            self.exit_now();
        }
    }

    pub(super) fn on_session_end(&self) {
        let (cfg, pass) = match self.state.try_borrow_mut() {
            Ok(mut st) => {
                st.exiting = true;
                (st.config.clone(), st.rc_pass.clone())
            }
            Err(_) => (Config::load(&self.paths.config).unwrap_or_default(), paths::rc_password(&self.paths.rc_pass)),
        };
        log::write("Windows is ending the session: locking the vaults, then unmounting the drive");
        win::signal(&win::clean_exit_event_name(std::process::id()));
        win::set_shutdown_reason(self.host_hwnd(), Some("Locking your vaults and unmounting the drive safely"));
        if cfg.lock_vaults_on_exit {
            let outcome = match monitor::lock_all_within(false, Duration::from_secs(5)) {
                LockOutcome::NeedsForce(_) => monitor::lock_all_within(true, Duration::from_secs(3)),
                other => other,
            };
            log::write(&format!("Session end: vaults {:?}", outcome));
        }
        let rc = RcClient::new(cfg.rc_port, &pass);
        let rclone = rc.pid().ok().and_then(win::Process::open);
        if let Some(p) = rclone {
            let _ = rc.quit();
            if !p.wait(Duration::from_secs(5)) {
                p.kill();
                log::write("Session end: rclone ended; unfinished uploads continue at the next start");
            } else {
                log::write("Session end: drive unmounted");
            }
        }
        win::set_shutdown_reason(self.host_hwnd(), None);
        win::keep_awake(false);
    }

    pub(super) fn exit_now(&self) {
        self.state.borrow_mut().exiting = true;
        self.stop_warm_up();
        win::keep_awake(false);
        win::set_shutdown_reason(self.host_hwnd(), None);
        self.ui.tray.set_visibility(false);
        log::write("Exit");
        let _ = slint::ComponentHandle::hide(&self.shell.flyout);
        let _ = slint::ComponentHandle::hide(&self.shell.main);
        let _ = slint::quit_event_loop();
    }

    pub(super) fn begin_lock(self: &Rc<Self>, after: AfterLock, automatic: bool) {
        let force = {
            let mut st = self.state.borrow_mut();
            if st.locking {
                return;
            }
            st.locking = true;
            st.after_lock = Some(after);
            st.config.force_close_cryptomator
        };
        let what = if automatic {
            "Locking your Cryptomator vaults first (closing Cryptomator)..."
        } else {
            "Locking your Cryptomator vaults (closing Cryptomator)..."
        };
        self.balloon(Level::Info, what, false);
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let outcome = monitor::lock_all(force);
            shared.post(Msg::LockDone(outcome));
        });
        self.refresh_ui();
    }

    pub(super) fn on_lock_done(self: &Rc<Self>, outcome: LockOutcome) {
        let after = {
            let mut st = self.state.borrow_mut();
            st.locking = false;
            st.after_lock.take().unwrap_or(AfterLock::Nothing)
        };
        log::write(&format!("Lock vaults: {:?}", outcome));
        match outcome {
            LockOutcome::NothingToLock => self.continue_after_lock(after),
            LockOutcome::Locked => {
                self.balloon(Level::Info, "Cryptomator closed and locked your vaults.", false);
                self.continue_after_lock(after);
            }
            LockOutcome::ForceClosed => {
                self.balloon(Level::Warning, "Cryptomator was force-closed. Your vaults are locked.", false);
                self.continue_after_lock(after);
            }
            LockOutcome::NeedsForce(why) => {
                let exiting = matches!(after, AfterLock::Exit { .. } | AfterLock::Stop { then_exit: true });
                if exiting {
                    log::write(&format!(
                        "Exit: Cryptomator didn't close by itself ({}); force-closing it",
                        why.trim_end_matches('.')
                    ));
                }
                let force = exiting || self.dialog(|h| {
                    win::ask_yes_no(
                        h,
                        &format!(
                            "Cryptomator didn't close by itself ({}).\n\nForce-close it? That locks all vaults right away, but a file being saved into a vault at this moment could be damaged.\n\nChoose No to lock your vaults in Cryptomator yourself.",
                            why.trim_end_matches('.')
                        ),
                        true,
                        true,
                    )
                });
                if force {
                    {
                        let mut st = self.state.borrow_mut();
                        st.locking = true;
                        st.after_lock = Some(after);
                    }
                    let shared = self.shared.clone();
                    std::thread::spawn(move || shared.post(Msg::LockDone(monitor::lock_all(true))));
                } else if !matches!(after, AfterLock::Nothing) {
                    self.balloon(Level::Warning, "Cancelled. Lock your vaults in Cryptomator, then try again.", false);
                }
            }
            LockOutcome::Failed(e) => {
                self.error(&format!("Your vaults could not be locked: {}\n\nLock them in Cryptomator yourself.", e))
            }
        }
        self.refresh_ui();
    }

    pub(super) fn continue_after_lock(self: &Rc<Self>, after: AfterLock) {
        match after {
            AfterLock::Nothing => {}
            AfterLock::Stop { then_exit } => self.continue_stop(then_exit),
            AfterLock::Exit { stop_drive } => self.finish_exit(stop_drive),
        }
    }
}
