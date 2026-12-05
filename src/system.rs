use super::*;

impl App {
    pub(super) fn update_tray_badge(&self) {
        let several = self.paths.profile.is_some() || !paths::list_profiles(&self.paths.profiles_dir()).is_empty();
        let letter = Config::load(&self.paths.config)
            .ok()
            .filter(|_| several)
            .and_then(|c| c.drive().ok())
            .and_then(|d| d.chars().next())
            .map(|c| c.to_ascii_uppercase());
        if self.badged.borrow().as_ref().map(|b| b.0) == letter {
            return;
        }
        let size = win::small_icon_size() as i32;
        let made = letter.and_then(|l| {
            let icons: Vec<nwg::Icon> = self
                .icons
                .small
                .iter()
                .filter_map(|base| win::badge_icon(base.handle as _, size, l))
                .map(|h| {
                    let mut icon = nwg::Icon::default();
                    icon.handle = h as _;
                    icon
                })
                .collect();
            if icons.len() == self.icons.small.len() {
                Some((l, icons))
            } else {
                icons.iter().for_each(|i| win::destroy_icon(i.handle as _));
                log::write("The tray icon could not show the drive letter");
                None
            }
        });
        if let Some((l, _)) = &made {
            log::write(&format!("Tray icon shows the drive letter {}", l));
        }
        if let Some((_, old)) = std::mem::replace(&mut *self.badged.borrow_mut(), made) {
            old.iter().for_each(|i| win::destroy_icon(i.handle as _));
        }
        self.state.borrow_mut().last_icon = None;
    }

    pub(super) fn update_jump_list(&self, on: bool) {
        let Ok(exe) = std::env::current_exe() else { return };
        std::thread::spawn(move || {
            let result = if on { crate::jumplist::set(&exe) } else { crate::jumplist::clear() };
            match result {
                Ok(()) if on => log::write("Taskbar jump list is set"),
                Ok(()) => log::write("Taskbar jump list removed"),
                Err(e) => log::write(&format!("The taskbar jump list could not be changed: {}", e)),
            }
        });
    }

    pub(super) fn set_toasts(&self, on: bool) {
        let result = if on {
            crate::toast::register(&self.paths.data_dir)
        } else {
            crate::toast::unregister();
            Ok(())
        };
        match result {
            Ok(()) => {
                self.state.borrow_mut().toasts_on = on;
                log::write(if on { "Using Windows notifications with buttons" } else { "Using tray balloon notifications" });
            }
            Err(e) => {
                self.state.borrow_mut().toasts_on = false;
                log::write(&format!("Windows notifications could not be set up: {}", e));
            }
        }
    }

    pub(super) fn toast_action(self: &Rc<Self>, id: &str) {
        if self.modal.get() > 0 {
            return;
        }
        log::write(&format!("Notification action: {}", id));
        match id {
            "queue" => self.show_queue(),
            "retry" => self.retry_uploads(),
            "duplicates" => self.check_duplicates(),
            "history" => self.show_history(),
            "report" => self.open_last_report(),
            "lock" => self.begin_lock(AfterLock::Nothing, false),
            "open-drive" => self.open_drive(),
            "mass-resume" => self.resume_after_mass_change(),
            "resume" => self.resume_uploads(),
            "backup" => self.show_backup(),
            _ => self.show_window(),
        }
    }

    pub(super) fn run_task(self: &Rc<Self>, task: win::Task) {
        if self.modal.get() > 0 {
            return;
        }
        match task {
            win::Task::Show => self.show_window(),
            win::Task::TrayPanel => self.toggle_flyout(),
            win::Task::OpenDrive => {
                let drive = self.drive();
                if win::drive_exists(&drive) {
                    self.open_drive();
                } else {
                    self.balloon(Level::Info, &format!("The drive {} isn't running. Start it first.", drive), false);
                }
            }
            win::Task::BackUp => self.show_backup(),
            win::Task::LockVaults => self.begin_lock(AfterLock::Nothing, false),
            win::Task::Uploads => self.show_queue(),
            win::Task::Health => self.show_health(),
            win::Task::Exit => self.request_exit(),
            win::Task::QuitForUpdate => {
                if self.paths.profile.is_some() && !self.backup_active() {
                    log::write("Closing for the Mountwise update; the drive keeps running");
                    self.exit_now();
                }
            }
        }
    }

    pub(super) fn register_hotkey(&self, text: &str) -> Result<(), String> {
        if self.paths.profile.is_some() {
            return Ok(());
        }
        let host = self.host_hwnd();
        win::unregister_hotkey(host, HOTKEY_ID);
        match config::parse_hotkey(text)? {
            None => Ok(()),
            Some((mods, vk)) => {
                if win::register_hotkey(host, HOTKEY_ID, mods, vk) {
                    log::write(&format!("Shortcut {} opens the tray pop-up", text.trim()));
                    Ok(())
                } else {
                    Err(format!("The shortcut {} is already used by another app. Choose another one.", text.trim()))
                }
            }
        }
    }
}
