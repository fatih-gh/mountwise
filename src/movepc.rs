use super::*;
use crate::transfer::{self, Bundle};

#[derive(Default)]
pub(super) struct MoveState {
    importing: bool,
    file: PathBuf,
    data: Vec<u8>,
}

fn describe(cfg: &Config) -> String {
    let name = if cfg.volume_name.trim().is_empty() { "Cloud drive" } else { cfg.volume_name.trim() };
    format!("{} at {} ({})", name, cfg.drive_letter, cfg.remote)
}

impl App {
    pub(super) fn wire_move(self: &Rc<Self>) {
        let m = &self.shell.main;
        let w = Rc::downgrade(self);
        let w2 = w.clone();
        m.on_st_export(move || {
            if let Some(a) = w2.upgrade() {
                if a.modal.get() == 0 {
                    a.begin_export();
                }
            }
        });
        let w2 = w.clone();
        m.on_st_import(move || {
            if let Some(a) = w2.upgrade() {
                if a.modal.get() == 0 {
                    a.begin_import();
                }
            }
        });
        let w2 = w.clone();
        m.on_tf_ok(move || {
            if let Some(a) = w2.upgrade() {
                if a.modal.get() == 0 {
                    a.transfer_ok();
                }
            }
        });
        m.on_tf_cancel(move || {
            if let Some(a) = w.upgrade() {
                a.close_transfer();
            }
        });
    }

    fn show_transfer(&self, title: &str, message: &str, confirm: bool, ok: &str) {
        let m = &self.shell.main;
        m.set_tf_title(title.into());
        m.set_tf_message(message.into());
        m.set_tf_confirm(confirm);
        m.set_tf_pass("".into());
        m.set_tf_pass2("".into());
        m.set_tf_error("".into());
        m.set_tf_ok_text(ok.into());
        m.set_tf_busy(false);
        m.set_tf_visible(true);
        self.show_main();
    }

    fn close_transfer(&self) {
        let m = &self.shell.main;
        if m.get_tf_busy() {
            return;
        }
        m.set_tf_visible(false);
        m.set_tf_pass("".into());
        m.set_tf_pass2("".into());
        *self.move_state.borrow_mut() = MoveState::default();
    }

    fn pick_settings_file(&self, save: bool) -> Option<PathBuf> {
        let mut dlg = nwg::FileDialog::default();
        nwg::FileDialog::builder()
            .title(if save { "Save settings to a file" } else { "Open a settings file" })
            .action(if save { nwg::FileDialogAction::Save } else { nwg::FileDialogAction::Open })
            .filters(format!("Mountwise settings (*.{})|All files (*.*)", transfer::EXTENSION))
            .build(&mut dlg)
            .ok()?;
        let owner = self.hwnd();
        if !self.dialog(|_| dlg.run(Some(nwg::ControlHandle::Hwnd(owner as _)))) {
            return None;
        }
        let item = dlg.get_selected_item().ok()?.to_string_lossy().into_owned();
        Some(if save { transfer::with_extension(&item) } else { PathBuf::from(item) })
    }

    fn begin_export(&self) {
        *self.move_state.borrow_mut() = MoveState::default();
        self.show_transfer(
            "Save settings to a file",
            "Choose a password for the file; you need it on the new PC. The file holds your cloud login, so keep the file and the password safe.",
            true,
            "Save settings",
        );
    }

    fn begin_import(&self) {
        if self.paths.profile.is_some() {
            return self.error("Open the settings file in the main Mountwise window.");
        }
        if !matches!(self.phase(), Phase::Stopped | Phase::Error) {
            return self.error("Stop the drive first, then open the settings file.");
        }
        let Some(file) = self.pick_settings_file(false) else { return };
        let data = match std::fs::read(&file) {
            Ok(d) => d,
            Err(e) => return self.error(&format!("{} could not be read: {}", file.display(), e)),
        };
        if !transfer::is_settings_file(&data) {
            return self.error(&format!("{} is not a Mountwise settings file.", file.display()));
        }
        *self.move_state.borrow_mut() = MoveState { importing: true, file, data };
        self.show_transfer(
            "Open a settings file",
            "Enter the password that was chosen when the settings were saved.",
            false,
            "Open settings",
        );
    }

    fn transfer_ok(&self) {
        let m = &self.shell.main;
        if m.get_tf_busy() || !m.get_tf_visible() {
            return;
        }
        let pass = m.get_tf_pass().to_string();
        if self.move_state.borrow().importing {
            if pass.is_empty() {
                return m.set_tf_error("Enter the password.".into());
            }
            let data = self.move_state.borrow().data.clone();
            m.set_tf_error("".into());
            m.set_tf_busy(true);
            let shared = self.shared.clone();
            std::thread::spawn(move || {
                let result = transfer::open(&data, &pass).map_err(|e| e.to_string());
                shared.post(Msg::SettingsOpened(Box::new(result)));
            });
            return;
        }
        if pass.chars().count() < transfer::MIN_PASSWORD {
            return m.set_tf_error(format!("Use at least {} characters.", transfer::MIN_PASSWORD).into());
        }
        if pass != m.get_tf_pass2().as_str() {
            return m.set_tf_error("The two passwords are different.".into());
        }
        let Some(file) = self.pick_settings_file(true) else { return };
        let main = self.paths.main();
        let main_cfg = Config::load(&main.config).unwrap_or_else(|_| self.cfg());
        let conf = self.rclone_setup_file(&main_cfg);
        let bundle = match transfer::collect(&main, conf.as_deref(), &win::timestamp()) {
            Ok(b) => b,
            Err(e) => return m.set_tf_error(format!("The settings could not be read: {}", e).into()),
        };
        m.set_tf_error("".into());
        m.set_tf_busy(true);
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let result = transfer::seal(&bundle, &pass, transfer::ROUNDS)
                .and_then(|data| std::fs::write(&file, data).map_err(|e| format!("{}: {}", file.display(), e)))
                .map(|_| (file, bundle.profiles.len(), bundle.rclone_conf.is_some()));
            shared.post(Msg::SettingsSaved(result));
        });
    }

    pub(super) fn on_settings_saved(&self, result: Result<(PathBuf, usize, bool), String>) {
        let m = &self.shell.main;
        m.set_tf_busy(false);
        match result {
            Err(e) => m.set_tf_error(format!("The file could not be saved: {}", e).into()),
            Ok((file, clouds, conf)) => {
                self.close_transfer();
                log::write(&format!(
                    "Settings saved to {} ({} more cloud(s){})",
                    file.display(),
                    clouds,
                    if conf { ", with the rclone setup" } else { ", without an rclone setup" }
                ));
                let text = format!(
                    "Your settings are saved in {}.\n\nOn the new PC, open this file in Mountwise (Settings, Move to a new PC, or the first-run window) and enter the password. Without the password the file can't be opened.",
                    file.display()
                );
                self.dialog(|h| win::info(h, &text));
            }
        }
    }

    pub(super) fn on_settings_opened(self: &Rc<Self>, result: Result<Bundle, String>) {
        let m = &self.shell.main;
        m.set_tf_busy(false);
        let bundle = match result {
            Ok(b) => b,
            Err(e) => {
                m.set_tf_pass("".into());
                return m.set_tf_error(e.into());
            }
        };
        let file = self.move_state.borrow().file.clone();
        self.close_transfer();
        if !matches!(self.phase(), Phase::Stopped | Phase::Error) {
            return self.error("Stop the drive first, then open the settings file.");
        }
        let running: Vec<&str> =
            bundle.profiles.iter().map(|p| p.name.as_str()).filter(|n| win::instance_running(Some(n))).collect();
        if !running.is_empty() {
            return self.error(&format!("Close these clouds first, then open the file again: {}", running.join(", ")));
        }
        let mut what = vec![describe(&bundle.config)];
        what.extend(bundle.profiles.iter().map(|p| describe(&p.config)));
        if bundle.rclone_conf.is_some() {
            what.push("The rclone setup with your cloud login".into());
        }
        let created = if bundle.created.is_empty() { String::new() } else { format!(", saved on {}", bundle.created) };
        let question = format!(
            "This file holds{}:\n\n{}\n\nUse these settings on this PC? The settings that are here now are kept in a folder named \"before-import\".",
            created,
            what.iter().map(|w| format!("    {}", w)).collect::<Vec<_>>().join("\n")
        );
        if !self.dialog(|h| win::ask_yes_no(h, &question, false, false)) {
            return;
        }
        let pc_conf =
            config::default_rclone_configs(std::env::var_os("APPDATA").map(PathBuf::from).as_deref(), None).into_iter().next();
        let applied = match transfer::apply(&bundle, &self.paths, &win::timestamp(), pc_conf) {
            Ok(a) => a,
            Err(e) => return self.error(&format!("The settings could not be used: {}", e)),
        };
        log::write(&format!(
            "Settings loaded from {}: {} ({} more cloud(s)){}{}",
            file.display(),
            describe(&applied.config),
            applied.profiles.len(),
            applied.rclone_conf.as_ref().map(|c| format!("; rclone setup written to {}", c.display())).unwrap_or_default(),
            applied.kept.as_ref().map(|k| format!("; previous settings kept in {}", k.display())).unwrap_or_default()
        ));
        if applied.rclone_conf.is_some() {
            self.forget_setup_password();
        }
        let cfg = applied.config;
        let old = self.cfg();
        self.apply_saved_config(&cfg);
        self.update_tray_badge();
        if old.tray_hotkey != cfg.tray_hotkey {
            let _ = self.register_hotkey(&cfg.tray_hotkey);
        }
        if old.jump_list != cfg.jump_list {
            self.update_jump_list(cfg.jump_list);
        }
        if old.modern_notifications != cfg.modern_notifications {
            self.set_toasts(cfg.modern_notifications);
        }
        if old.mass_change_guard != cfg.mass_change_guard {
            self.start_mass_guard(cfg.mass_change_guard);
        }
        let wizard = m.get_wz_visible();
        if wizard {
            self.show_wizard();
        } else {
            self.fill_settings();
            self.launch_profiles();
        }
        let next = if wizard { "Finish the remaining steps to start the drive." } else { "Press Start to use the drive." };
        let text = format!("The settings from the other PC are in use. {}", next);
        self.dialog(|h| win::info(h, &text));
        self.refresh_ui();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_a_cloud() {
        let cfg = Config { volume_name: " ".into(), drive_letter: "K:".into(), remote: "gdrive:".into(), ..Config::default() };
        assert_eq!(describe(&cfg), "Cloud drive at K: (gdrive:)");
    }
}
