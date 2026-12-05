use super::*;

impl App {
    pub(super) fn try_attach(&self) -> bool {
        let (cfg, pass) = {
            let st = self.state.borrow();
            (st.config.clone(), st.rc_pass.clone())
        };
        let Ok(drive) = cfg.drive() else { return false };
        if !win::drive_exists(&drive) {
            return false;
        }
        let rc = RcClient::new(cfg.rc_port, &pass);
        let Some(proc) = rc.pid().ok().and_then(win::Process::open) else { return false };
        {
            let mut st = self.state.borrow_mut();
            st.engine.attached(Instant::now());
            st.rclone = Some(proc);
            st.rc = Some(rc.clone());
            st.login_warned = false;
        }
        {
            let log_path = cfg.log_file_path(&self.paths.dir);
            let mut ctl = self.shared.ctl.lock().unwrap();
            ctl.log_offset = std::fs::metadata(&log_path).map(|m| m.len()).unwrap_or(0);
            ctl.log_path = Some(log_path);
        }
        self.set_polling(Some(rc), true);
        self.balloon(Level::Info, &format!("Reconnected to the running drive on {}", drive), false);
        log::write("Took over the running drive");
        self.start_mass_guard(self.cfg().mass_change_guard);
        true
    }

    pub(super) fn tick_mount_when_online(self: &Rc<Self>, snap: &Snapshot) {
        let Some((since, logged)) = self.state.borrow().mount_when_online else { return };
        let waited = since.elapsed();
        let go = match snap.net {
            Some(n) if n.online => true,
            Some(_) => waited > Duration::from_secs(180),
            None => waited > Duration::from_secs(10),
        };
        if go {
            if logged {
                log::write("Starting the drive now that this PC is online");
            }
            self.start_mount();
        } else if !logged && snap.net.is_some() {
            log::write("Waiting for the internet before starting the drive");
            self.state.borrow_mut().mount_when_online = Some((since, true));
            self.refresh_ui();
        }
    }

    pub(super) fn waiting_for_internet(&self) -> bool {
        self.state.borrow().mount_when_online.is_some_and(|(_, logged)| logged)
    }

    pub(super) fn start_mount(self: &Rc<Self>) {
        self.state.borrow_mut().mount_when_online = None;
        if matches!(self.phase(), Phase::Starting | Phase::Running | Phase::Stopping) {
            return;
        }
        let cfg = match Config::load(&self.paths.config) {
            Ok(c) => c,
            Err(e) => return self.error(&format!("Settings could not be read:\n{}", e)),
        };
        let problems = cfg.validate();
        if !problems.is_empty() {
            return self.error(&format!("Please fix these settings first:\n\n{}", problems.join("\n")));
        }
        let drive = cfg.drive().unwrap_or_default();
        let Some(exe) = find_rclone(&cfg, &self.paths.dir) else {
            return self.error("rclone.exe was not found.\n\nInstall it with:\n    winget install Rclone.Rclone\nor set RclonePath in config.json.");
        };
        if !win::winfsp_installed() {
            return self.offer_winfsp_install();
        }
        if win::drive_exists(&drive) {
            return self.error(&format!("{} is already in use.\n\nChoose another drive letter in Settings.", drive));
        }
        if !self.ensure_rclone_setup(&cfg) {
            return;
        }
        let encrypted = self.rclone_setup_file(&cfg).map(|p| config::rclone_config_file_is_encrypted(&p)).unwrap_or(false);
        let mut from_saved = false;
        if encrypted && self.state.borrow().config_pass.is_none() {
            match self.saved_setup_password() {
                Some(p) => {
                    self.state.borrow_mut().config_pass = Some(p);
                    from_saved = true;
                }
                None => return self.ask_setup_password(None),
            }
        }
        let env = self.rclone_env(&cfg);
        let remotes = match win::run_hidden(&exe, &["listremotes"], &env) {
            Ok(r) => r,
            Err(e) if encrypted && (e.contains("decrypt") || e.to_lowercase().contains("password")) => {
                self.state.borrow_mut().config_pass = None;
                if from_saved {
                    self.forget_setup_password();
                    return self
                        .ask_setup_password(Some("The saved password no longer opens the rclone setup. Enter the current one."));
                }
                return self.ask_setup_password(Some("That password didn't open the rclone setup. Try again."));
            }
            Err(_) => String::new(),
        };
        let remote_name = cfg.remote_name();
        if !remotes.lines().any(|l| l.trim().eq_ignore_ascii_case(&remote_name)) {
            let found: Vec<&str> = remotes.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            return self.error(&format!(
                "The remote \"{}\" does not exist in your rclone config.\n\nRemotes found: {}",
                remote_name,
                if found.is_empty() { "none".to_string() } else { found.join(", ") }
            ));
        }

        let log_path = cfg.log_file_path(&self.paths.dir);
        let _ = std::fs::create_dir_all(cfg.cache_dir_path(&self.paths.dir));
        if let Some(t) = cfg.temp_dir_path(&self.paths.dir) {
            let _ = std::fs::create_dir_all(t);
        }
        if let Some(dir) = log_path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::metadata(&log_path).map(|m| m.len() > 10 * 1024 * 1024).unwrap_or(false) {
            let _ = std::fs::rename(&log_path, log_path.with_extension("log.old"));
        }
        let offset = std::fs::metadata(&log_path).map(|m| m.len()).unwrap_or(0);

        let paused = self.wanted_pause(&self.shared.snapshot()).is_some();
        let (pass, speed) = {
            let st = self.state.borrow();
            (st.rc_pass.clone(), if paused { Some("1".to_string()) } else { st.speed_override.clone() })
        };
        let args = match rclone::mount_args(&cfg, &self.paths.dir, speed.as_deref()) {
            Ok(a) => a,
            Err(e) => return self.error(&e),
        };
        let child = Command::new(&exe)
            .args(&args)
            .envs(self.rclone_env(&cfg))
            .env("RCLONE_RC_USER", rclone::RC_USER)
            .env("RCLONE_RC_PASS", &pass)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(win::CREATE_NO_WINDOW)
            .spawn();
        let child = match child {
            Ok(c) => c,
            Err(e) => return self.error(&format!("rclone could not be started: {}", e)),
        };
        let Some(proc) = win::Process::open(child.id()) else {
            return self.error("rclone started but could not be watched.");
        };
        let rc = RcClient::new(cfg.rc_port, &pass);
        {
            let mut st = self.state.borrow_mut();
            st.engine.auto_restart = cfg.auto_restart;
            st.engine.started(Instant::now());
            st.rclone = Some(proc);
            st.rc = Some(rc.clone());
            st.log_offset = offset;
            st.login_warned = false;
            st.config = cfg.clone();
        }
        {
            let mut ctl = self.shared.ctl.lock().unwrap();
            ctl.drive = drive.clone();
            ctl.remote_name = remote_name.clone();
            ctl.rclone_exe = Some(exe);
            ctl.log_path = Some(log_path.clone());
            ctl.log_offset = offset;
            ctl.cache_dir = Some(cfg.cache_dir_path(&self.paths.dir));
            ctl.rclone_env = self.rclone_env(&cfg);
            ctl.check_updates = cfg.check_rclone_updates;
            ctl.check_app_updates = cfg.check_app_updates;
            ctl.monthly_duplicate_check = cfg.monthly_duplicate_check;
            ctl.version_due = true;
        }
        self.set_polling(Some(rc), true);
        log::write(&format!(
            "Mounting {} at {} (pid {}, {} parallel uploads)",
            cfg.remote_spec(),
            drive,
            child.id(),
            cfg.transfers
        ));
        self.refresh_ui();
    }

    pub(super) fn on_mount_ready(self: &Rc<Self>) {
        let (cfg, rc) = {
            let st = self.state.borrow();
            (st.config.clone(), st.rc.clone())
        };
        let drive = cfg.drive().unwrap_or_default();
        log::write("Mounted");
        self.balloon_click(Level::Info, &format!("{} is ready at {}", cfg.cloud_name(), drive), Click::Drive);
        self.start_mass_guard(cfg.mass_change_guard);
        if cfg.warm_up_on_mount {
            if let Some(rc) = rc {
                let stop = Arc::new(AtomicBool::new(false));
                self.state.borrow_mut().warm_up_stop = Some(stop.clone());
                monitor::start_warm_up(rc, drive.clone(), stop);
            }
        }
        if cfg.start_cryptomator_after_mount && win::find_processes(monitor::CRYPTOMATOR_EXE).is_empty() {
            if let Some(exe) = monitor::find_cryptomator(cfg.cryptomator_path_setting(&self.paths.dir)) {
                log::write("Opening Cryptomator");
                win::shell_open(&exe, None);
            }
        }
    }

    pub(super) fn stop_warm_up(&self) {
        if let Some(stop) = self.state.borrow_mut().warm_up_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.cancel_offline_pass();
    }

    pub(super) fn request_stop(self: &Rc<Self>, then_exit: bool) {
        match self.phase() {
            Phase::Starting => {
                let fx = {
                    let mut st = self.state.borrow_mut();
                    st.engine.exit_after_stop = then_exit;
                    st.engine.begin_stop(Instant::now(), true)
                };
                fx.into_iter().for_each(|f| self.apply(f));
                return;
            }
            Phase::Running => {}
            _ => {
                if then_exit {
                    self.exit_now();
                }
                return;
            }
        }
        let lock_on_stop = self.state.borrow().config.lock_vaults_on_stop;
        let unlocked = monitor::crypto_status(&self.drive()).unlocked_on_drive();
        if unlocked {
            if lock_on_stop {
                return self.begin_lock(AfterLock::Stop { then_exit }, true);
            }
            let ok = self.dialog(|h| {
                win::ask_yes_no(h, "A Cryptomator vault is still unlocked.\n\nLock it in Cryptomator first, then press Stop again.\n\nStop anyway?", true, true)
            });
            if !ok {
                return;
            }
        }
        self.continue_stop(then_exit);
    }

    pub(super) fn continue_stop(self: &Rc<Self>, then_exit: bool) {
        if self.phase() != Phase::Running {
            if then_exit {
                self.exit_now();
            }
            return;
        }
        let rc = self.state.borrow().rc.clone();
        let pending = rc.and_then(|rc| rc.vfs_stats().ok()).and_then(|s| s.pending());
        match pending {
            None => {
                let force = then_exit
                    || self.dialog(|h| {
                        win::ask_yes_no(h, "rclone is not answering, so the upload status is unknown.\n\nForce stop? Unfinished uploads stay in the cache and resume the next time you start.", true, true)
                    });
                if then_exit {
                    log::write("Exit: rclone is not answering; stopping it. Unfinished uploads stay in the cache and resume at the next start");
                }
                if force {
                    self.do_stop(then_exit, true);
                }
            }
            Some(0) => self.do_stop(then_exit, false),
            Some(n) if self.current_pause().is_some() => {
                let reason = self.current_pause().map(|p| p.label()).unwrap_or_default();
                if then_exit {
                    log::write(&format!(
                        "Exit: uploads are paused ({}); {} stay in the local cache and upload after the next start",
                        reason,
                        format::files(n)
                    ));
                    self.do_stop(then_exit, false);
                    return;
                }
                let stop = self.dialog(|h| {
                    win::ask_yes_no(
                        h,
                        &format!(
                            "Uploads are paused ({}). {} stay in the local cache and upload the next time the drive runs with uploads on.\n\nStop the drive now?",
                            reason,
                            format::files(n)
                        ),
                        false,
                        false,
                    )
                });
                if stop {
                    self.do_stop(false, false);
                }
            }
            Some(n) => {
                let wait = then_exit
                    || self.dialog(|h| {
                        win::ask_yes_no(
                            h,
                            &format!("{} still uploading.\n\nStop automatically as soon as they finish?", format::files(n)),
                            false,
                            false,
                        )
                    });
                if wait {
                    self.state.borrow_mut().engine.queue_stop(Instant::now(), then_exit);
                    if then_exit {
                        log::write(&format!("Exit: waiting for {} to upload, then stopping the drive", format::files(n)));
                        self.balloon(
                            Level::Info,
                            &format!(
                                "{} still uploading. Mountwise stops the drive and exits as soon as they finish. Don't close the lid until then.",
                                format::files(n)
                            ),
                            false,
                        );
                    } else {
                        self.balloon(Level::Info, "Will stop when uploads finish. Don't close the lid until then.", false);
                    }
                    self.refresh_ui();
                }
            }
        }
    }

    pub(super) fn do_stop(self: &Rc<Self>, then_exit: bool, force: bool) {
        self.stop_warm_up();
        let fx = {
            let mut st = self.state.borrow_mut();
            st.engine.exit_after_stop = then_exit;
            st.engine.begin_stop(Instant::now(), force)
        };
        fx.into_iter().for_each(|f| self.apply(f));
        self.refresh_ui();
    }

    pub(super) fn cancel_queued_stop(&self) {
        let mut st = self.state.borrow_mut();
        st.engine.stop_when_idle = false;
        st.engine.exit_after_stop = false;
    }
}
