use super::*;

impl App {
    pub(super) fn open_rclone_setup(&self) {
        let cfg = self.cfg();
        let Some(exe) = find_rclone(&cfg, &self.paths.dir) else {
            return self.error("rclone.exe was not found.\n\nPut rclone.exe next to Mountwise.exe, or install it with:\n    winget install Rclone.Rclone");
        };
        if let Some(conf) = cfg.rclone_config_path(&self.paths.dir) {
            if let Some(dir) = conf.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
        }
        win::open_console(&format!("\"\"{}\" config\"", exe.display()), &self.console_env(&cfg));
    }

    pub(super) fn ensure_rclone_setup(&self, cfg: &Config) -> bool {
        let Some(conf) = cfg.rclone_config_path(&self.paths.dir) else { return true };
        if conf.is_file() {
            return true;
        }
        let pc_conf = crate::config::default_rclone_configs(
            std::env::var_os("APPDATA").map(PathBuf::from).as_deref(),
            std::env::var_os("USERPROFILE").map(PathBuf::from).as_deref(),
        )
        .into_iter()
        .find(|p| p.is_file() && p != &conf);
        if let Some(pc_conf) = pc_conf {
            let copy = self.dialog(|h| {
                win::ask_yes_no(
                    h,
                    &format!(
                        "This folder has no rclone setup yet.\n\nCopy your existing rclone setup (your remotes and cloud logins) from this PC into it?\n\nFrom: {}\nTo: {}\n\nAnyone who has this folder can use those logins, so keep the folder somewhere safe.",
                        pc_conf.display(),
                        conf.display()
                    ),
                    false,
                    false,
                )
            });
            if copy {
                if let Some(dir) = conf.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                return match std::fs::copy(&pc_conf, &conf) {
                    Ok(_) => {
                        log::write("Copied the PC's rclone setup into the portable folder");
                        true
                    }
                    Err(e) => {
                        self.error(&format!("The rclone setup could not be copied: {}", e));
                        false
                    }
                };
            }
        }
        let open = self.dialog(|h| {
            win::ask_yes_no(
                h,
                &format!(
                    "This folder has no rclone setup yet, so there is no remote to mount.\n\nOpen rclone's setup now? Create a remote named \"{}\" (for Google Drive, choose the type \"drive\"), then press Start again.\n\nThe setup is saved in:\n{}",
                    cfg.remote_name().trim_end_matches(':'),
                    conf.display()
                ),
                false,
                false,
            )
        });
        if open {
            self.open_rclone_setup();
        }
        false
    }

    pub(super) fn rclone_env(&self, cfg: &Config) -> Vec<(String, String)> {
        let mut env = cfg.rclone_env(&self.paths.dir);
        if let Some(p) = self.state.borrow().config_pass.clone() {
            env.push(("RCLONE_CONFIG_PASS".into(), p));
        }
        env
    }

    pub(super) fn console_env(&self, cfg: &Config) -> Vec<(String, String)> {
        self.rclone_env(cfg).into_iter().filter(|(k, _)| k != "RCLONE_ASK_PASSWORD").collect()
    }

    pub(super) fn rclone_setup_file(&self, cfg: &Config) -> Option<PathBuf> {
        cfg.rclone_config_path(&self.paths.dir).or_else(|| {
            config::default_rclone_configs(
                std::env::var_os("APPDATA").map(PathBuf::from).as_deref(),
                std::env::var_os("USERPROFILE").map(PathBuf::from).as_deref(),
            )
            .into_iter()
            .find(|p| p.is_file())
        })
    }

    fn password_file(&self) -> PathBuf {
        self.paths.data_dir.join("rclone-password.bin")
    }

    pub(super) fn saved_setup_password(&self) -> Option<String> {
        let blob = std::fs::read(self.password_file()).ok()?;
        String::from_utf8(win::unprotect_for_user(&blob)?).ok()
    }

    pub(super) fn forget_setup_password(&self) {
        if std::fs::remove_file(self.password_file()).is_ok() {
            log::write("Forgot the saved rclone setup password");
        }
    }

    fn remember_setup_password(&self, pass: &str) {
        match win::protect_for_user(pass.as_bytes()) {
            Some(blob) => match std::fs::write(self.password_file(), blob) {
                Ok(()) => log::write("Saved the rclone setup password for this Windows account"),
                Err(e) => log::write(&format!("The rclone setup password could not be saved: {}", e)),
            },
            None => log::write("Windows could not encrypt the rclone setup password, so it was not saved"),
        }
    }

    pub(super) fn ask_setup_password(&self, problem: Option<&str>) {
        let m = &self.shell.main;
        m.set_pw_message(
            format!(
                "{}Your rclone setup is protected with a password. Enter it to start the drive. Mountwise keeps it in memory until you exit, unless you choose to remember it: then it is stored encrypted, so that only your Windows account on this PC can read it.",
                problem.map(|m| format!("{}\n\n", m)).unwrap_or_default()
            )
            .into(),
        );
        m.set_pw_remember(self.password_file().is_file());
        m.set_pw_text("".into());
        m.set_pw_visible(true);
        self.show_main();
    }

    pub(super) fn close_password_prompt(&self) {
        self.shell.main.set_pw_text("".into());
        self.shell.main.set_pw_visible(false);
    }

    pub(super) fn password_entered(self: &Rc<Self>) {
        let pass = self.shell.main.get_pw_text().to_string();
        if pass.is_empty() {
            return;
        }
        if self.shell.main.get_pw_remember() {
            self.remember_setup_password(&pass);
        } else {
            self.forget_setup_password();
        }
        self.state.borrow_mut().config_pass = Some(pass);
        self.close_password_prompt();
        self.start_mount();
    }

    pub(super) fn manage_setup_password(&self) {
        if matches!(self.phase(), Phase::Starting | Phase::Running | Phase::Stopping) {
            return self.dialog(|h| {
                win::info(
                    h,
                    "Press Stop first. The running drive uses the rclone setup, and would write it back without the change.",
                )
            });
        }
        let cfg = self.cfg();
        let Some(exe) = find_rclone(&cfg, &self.paths.dir) else { return self.error("rclone.exe was not found.") };
        let Some(file) = self.rclone_setup_file(&cfg).filter(|p| p.is_file()) else {
            return self
                .dialog(|h| win::info(h, "There is no rclone setup yet. Press Start, or choose Set up rclone remotes, first."));
        };
        let command = if config::rclone_config_file_is_encrypted(&file) {
            match self.dialog(|h| {
                win::ask_yes_no_cancel(
                    h,
                    "Your rclone setup already has a password.\n\nYes = change the password\nNo = remove the password (the setup is stored readable again)\nCancel = keep it as it is",
                )
            }) {
                Answer::Yes => "set",
                Answer::No => "remove",
                Answer::Cancel => return,
            }
        } else {
            let ok = self.dialog(|h| {
                win::ask_yes_no(
                    h,
                    &format!(
                        "Protect your rclone setup with a password?\n\n{}\n\nIt holds your cloud logins. With a password it is stored encrypted, and Mountwise asks for the password when the drive starts. Keep the password safe: without it you have to set up rclone again.\n\nA window opens where rclone asks for the new password.",
                        file.display()
                    ),
                    false,
                    false,
                )
            });
            if !ok {
                return;
            }
            "set"
        };
        log::write(&format!("rclone config encryption {}", command));
        win::open_console(
            &format!(
                "\"\"{}\" config encryption {} & echo. & echo Done. Close this window, then press Start in Mountwise.\"",
                exe.display(),
                command
            ),
            &self.console_env(&cfg),
        );
        self.state.borrow_mut().config_pass = None;
        self.forget_setup_password();
    }

    pub(super) fn offer_winfsp_install(&self) {
        let msi = std::fs::read_dir(self.paths.dir.join("setup")).ok().and_then(|entries| {
            entries.filter_map(Result::ok).map(|e| e.path()).find(|p| {
                let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                name.starts_with("winfsp") && name.ends_with(".msi")
            })
        });
        let Some(msi) = msi else {
            return self.error(
                "WinFsp is not installed. rclone needs it to create a drive letter.\n\nInstall it with:\n    winget install WinFsp.WinFsp\nthen press Start again.",
            );
        };
        let install = self.dialog(|h| {
            win::ask_yes_no(
                h,
                &format!(
                    "WinFsp is not installed on this PC. rclone needs it to create a drive letter.\n\nInstall it now from the copy in this folder?\n{}\n\nWinFsp is a driver, so it is installed on the PC (not in this folder), and Windows asks for permission. When its installer has finished, press Start again.",
                    msi.display()
                ),
                false,
                false,
            )
        });
        if install {
            log::write(&format!("Starting the WinFsp installer: {}", msi.display()));
            win::shell_open(&PathBuf::from("msiexec.exe"), Some(&format!("/i \"{}\"", msi.display())));
        }
    }

    pub(super) fn upgrade_rclone(&self) {
        if matches!(self.phase(), Phase::Starting | Phase::Running | Phase::Stopping) {
            return self.dialog(|h| win::info(h, "Press Stop first. rclone can't be updated while the drive is running."));
        }
        let cfg = self.cfg();
        let exe = find_rclone(&cfg, &self.paths.dir);
        let bundled = exe.as_ref().map(|e| e.parent() == Some(self.paths.dir.as_path())).unwrap_or(false);
        match exe {
            Some(exe) if bundled => win::open_console(
                &format!(
                    "\"\"{}\" selfupdate & echo. & echo When it says it is done, close this window and press Start.\"",
                    exe.display()
                ),
                &cfg.rclone_env(&self.paths.dir),
            ),
            _ => win::open_console(
                "\"winget upgrade --id Rclone.Rclone --exact & echo. & echo When it says it is done, close this window and press Start.\"",
                &[],
            ),
        }
        let _ = std::fs::remove_file(&self.shared.latest_file);
        self.shared.ctl.lock().unwrap().version_due = true;
    }
}
