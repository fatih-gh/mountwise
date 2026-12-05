use super::*;
use slint::{ModelRc, SharedString, VecModel};

const PROVIDERS: [(&str, &str, &str); 5] = [
    ("Google Drive", "drive", "gdrive"),
    ("OneDrive", "onedrive", "onedrive"),
    ("Dropbox", "dropbox", "dropbox"),
    ("pCloud", "pcloud", "pcloud"),
    ("Cloud drive", "", "remote"),
];

pub(super) fn valid_remote_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl App {
    pub(super) fn wire_wizard(self: &Rc<Self>) {
        let m = &self.shell.main;
        let w = Rc::downgrade(self);
        let on = |f: fn(&Rc<App>)| {
            let w = w.clone();
            move || {
                if let Some(a) = w.upgrade() {
                    if a.modal.get() == 0 {
                        f(&a);
                    }
                }
            }
        };
        m.on_wz_install_winfsp(on(|a| a.wizard_install_winfsp()));
        m.on_wz_install_rclone(on(|_| {
            win::open_console(
                "\"winget install --id Rclone.Rclone --exact & echo. & echo When it says it is done, close this window.\"",
                &[],
            );
        }));
        m.on_wz_copy_setup(on(|a| a.wizard_copy_setup()));
        m.on_wz_connect(on(|a| a.wizard_connect()));
        m.on_wz_get_cryptomator(on(|_| {
            win::shell_open(&PathBuf::from("https://cryptomator.org/downloads/"), None);
        }));
        m.on_wz_finish(on(|a| a.wizard_finish()));
        m.on_wz_skip(on(|a| a.close_wizard()));
        let w2 = w.clone();
        m.on_wz_provider_changed(move |i| {
            if let Some(a) = w2.upgrade() {
                a.wizard_provider(i);
            }
        });
    }

    pub(super) fn needs_wizard(&self) -> bool {
        let cfg = self.cfg();
        !win::winfsp_installed() || cfg.remote.trim().is_empty() || !self.rclone_setup_file(&cfg).is_some_and(|f| f.is_file())
    }

    pub(super) fn show_wizard(&self) {
        let cfg = self.cfg();
        let used = win::used_drive_letters();
        let current = cfg.drive().unwrap_or_else(|_| "G:".into());
        let letters: Vec<String> =
            (b'D'..=b'Z').map(|c| format!("{}:", c as char)).filter(|l| l == &current || !used.contains(l)).collect();
        let letter = letters.iter().position(|l| l == &current).unwrap_or(0) as i32;
        let name = cfg.remote_name().trim_end_matches(':').to_string();
        let provider = PROVIDERS.iter().position(|p| p.0 == cfg.volume_name).unwrap_or(0) as i32;
        let view = shell::WizardView {
            letters: ModelRc::new(VecModel::from(letters.into_iter().map(SharedString::from).collect::<Vec<_>>())),
            letter,
            name: name.into(),
            provider,
            volume: cfg.volume_name.clone().into(),
            sign_in: install::startup_link().exists(),
            ..Default::default()
        };
        let m = &self.shell.main;
        m.set_wz_view(view);
        self.refresh_wizard(true);
        m.set_wz_visible(true);
        self.show_main();
        log::write("Showing the setup wizard");
    }

    pub(super) fn close_wizard(&self) {
        self.shell.main.set_wz_visible(false);
        self.shell.wizard_checked.set(None);
    }

    pub(super) fn tick_wizard(&self) {
        if !self.shell.main.get_wz_visible() {
            return;
        }
        if self.shell.wizard_checked.get().is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        self.refresh_wizard(false);
    }

    fn pc_rclone_setup(&self, conf: &std::path::Path) -> Option<PathBuf> {
        config::default_rclone_configs(
            std::env::var_os("APPDATA").map(PathBuf::from).as_deref(),
            std::env::var_os("USERPROFILE").map(PathBuf::from).as_deref(),
        )
        .into_iter()
        .find(|p| p.is_file() && p != conf)
    }

    fn refresh_wizard(&self, first: bool) {
        self.shell.wizard_checked.set(Some(Instant::now()));
        let cfg = self.cfg();
        let m = &self.shell.main;
        let mut v = m.get_wz_view();
        v.winfsp = win::winfsp_installed();
        let exe = find_rclone(&cfg, &self.paths.dir);
        v.rclone = exe.is_some();
        v.rclone_detail = match &exe {
            Some(e) if e.parent() == Some(self.paths.dir.as_path()) => "Included with Mountwise.".into(),
            Some(e) => format!("Found at {}.", e.display()).into(),
            None => "rclone talks to your cloud. It wasn't found on this PC.".into(),
        };
        let conf = self.rclone_setup_file(&cfg);
        let has_conf = conf.as_ref().is_some_and(|c| c.is_file());
        v.pc_setup = match conf.as_ref().filter(|_| !has_conf).and_then(|c| self.pc_rclone_setup(c)) {
            Some(p) => format!("Copies your remotes and logins from {}", p.display()).into(),
            None => "".into(),
        };
        let remotes: Vec<String> = match (&exe, has_conf) {
            (Some(exe), true) if !conf.as_ref().is_some_and(|c| config::rclone_config_file_is_encrypted(c)) => {
                win::run_hidden(exe, &["listremotes"], &self.rclone_env(&cfg))
                    .unwrap_or_default()
                    .lines()
                    .map(|l| l.trim().trim_end_matches(':').to_string())
                    .filter(|l| !l.is_empty())
                    .collect()
            }
            (Some(_), true) => vec![v.name.to_string()],
            _ => Vec::new(),
        };
        if first && !remotes.is_empty() && !remotes.iter().any(|r| r == v.name.as_str()) {
            v.name = remotes[0].clone().into();
        }
        v.remote_ok = remotes.iter().any(|r| r == v.name.as_str());
        v.remote_detail = if v.remote_ok {
            format!("Connected. Using the rclone remote \"{}\".", v.name).into()
        } else if remotes.is_empty() {
            "Sign in to your cloud once. rclone keeps the login on this PC.".into()
        } else {
            format!("Remotes found: {}. Pick one by its name, or sign in to add a new one.", remotes.join(", ")).into()
        };
        v.cryptomator = monitor::find_cryptomator(cfg.cryptomator_path_setting(&self.paths.dir)).is_some();
        m.set_wz_view(v);
    }

    fn wizard_provider(&self, i: i32) {
        let m = &self.shell.main;
        let mut v = m.get_wz_view();
        let p = PROVIDERS[(i.max(0) as usize).min(PROVIDERS.len() - 1)];
        if PROVIDERS.iter().any(|q| q.2 == v.name.as_str()) || v.name.is_empty() {
            v.name = p.2.into();
        }
        if PROVIDERS.iter().any(|q| q.0 == v.volume.as_str()) || v.volume.is_empty() {
            v.volume = p.0.into();
        }
        m.set_wz_view(v);
        self.refresh_wizard(false);
    }

    fn wizard_install_winfsp(&self) {
        let has_msi = std::fs::read_dir(self.paths.dir.join("setup")).ok().is_some_and(|mut entries| {
            entries.any(|e| {
                e.ok().is_some_and(|e| {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    n.starts_with("winfsp") && n.ends_with(".msi")
                })
            })
        });
        if has_msi {
            self.offer_winfsp_install();
        } else {
            win::open_console(
                "\"winget install --id WinFsp.WinFsp --exact & echo. & echo When it says it is done, close this window.\"",
                &[],
            );
        }
    }

    fn wizard_copy_setup(&self) {
        let cfg = self.cfg();
        let Some(conf) = self.rclone_setup_file(&cfg) else { return };
        let Some(from) = self.pc_rclone_setup(&conf) else { return };
        if let Some(dir) = conf.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match std::fs::copy(&from, &conf) {
            Ok(_) => log::write("Copied the PC's rclone setup"),
            Err(e) => self.error(&format!("The rclone setup could not be copied: {}", e)),
        }
        self.refresh_wizard(true);
    }

    fn wizard_connect(&self) {
        let m = &self.shell.main;
        let mut v = m.get_wz_view();
        let name = v.name.trim().to_string();
        if !valid_remote_name(&name) {
            v.message = "The name can only use letters, digits, - and _.".into();
            m.set_wz_view(v);
            return;
        }
        v.message = "".into();
        m.set_wz_view(v.clone());
        let cfg = self.cfg();
        let Some(exe) = find_rclone(&cfg, &self.paths.dir) else { return };
        if let Some(dir) = cfg.rclone_config_path(&self.paths.dir).and_then(|c| c.parent().map(PathBuf::from)) {
            let _ = std::fs::create_dir_all(dir);
        }
        let kind = PROVIDERS[(v.provider.max(0) as usize).min(PROVIDERS.len() - 1)].1;
        let command = if kind.is_empty() {
            format!("\"\"{}\" config\"", exe.display())
        } else {
            format!(
                "\"\"{}\" config create {} {} & echo. & echo When it says Success, close this window and go back to Mountwise.\"",
                exe.display(),
                name,
                kind
            )
        };
        log::write(&format!("Setup wizard: connecting \"{}\" ({})", name, if kind.is_empty() { "rclone config" } else { kind }));
        win::open_console(&command, &self.console_env(&cfg));
    }

    fn wizard_finish(self: &Rc<Self>) {
        let m = &self.shell.main;
        let mut v = m.get_wz_view();
        let mut cfg = Config::load(&self.paths.config).unwrap_or_else(|_| self.cfg());
        cfg.remote = format!("{}:", v.name.trim());
        {
            use slint::Model;
            if let Some(d) = v.letters.row_data(v.letter.max(0) as usize) {
                cfg.drive_letter = d.to_string();
            }
        }
        if !v.volume.trim().is_empty() {
            cfg.volume_name = v.volume.trim().to_string();
        }
        let problems = cfg.validate();
        if !problems.is_empty() {
            v.message = problems.join(" ").into();
            m.set_wz_view(v);
            return;
        }
        if let Err(e) = cfg.save(&self.paths.config) {
            return self.error(&format!("Settings could not be saved: {}", e));
        }
        self.apply_saved_config(&cfg);
        if v.sign_in != install::startup_link().exists() {
            self.set_start_at_sign_in(v.sign_in);
        }
        log::write(&format!("Setup wizard finished: {} at {}", cfg.remote, cfg.drive_letter));
        if self.paths.profile.is_some() {
            self.shell.main.set_window_title(format!("Mountwise - {}", cfg.volume_name).into());
        }
        self.close_wizard();
        self.shell.main.set_page(0);
        self.start_mount();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_names() {
        assert!(valid_remote_name("gdrive"));
        assert!(valid_remote_name("my-drive_2"));
        assert!(!valid_remote_name(""));
        assert!(!valid_remote_name("my drive"));
        assert!(!valid_remote_name("x&calc"));
    }
}
