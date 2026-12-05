use super::*;
use slint::{ModelRc, SharedString, VecModel};
use std::collections::HashMap;

const SWITCHES: [(&str, &str, &str, i32); 18] = [
    ("AutoMountOnStart", "Start the drive when Mountwise starts", "", 0),
    ("LockVaultsOnExit", "Lock vaults when I exit Mountwise", "Also when Windows shuts down or Mountwise is closed by force.", 1),
    ("LockVaultsOnStop", "Lock vaults before the drive stops", "", 1),
    ("ForceCloseCryptomator", "Force-close Cryptomator without asking", "Only when it doesn't close when asked.", 1),
    ("KeepAwakeWhileUploading", "Keep the PC awake while uploading", "Closing the lid or choosing Sleep still works.", 1),
    ("BlockShutdownWhileUploading", "Ask Windows to wait at shutdown while uploading", "", 1),
    ("AutoRestart", "Restart rclone if it crashes", "", 1),
    (
        "MassChangeGuard",
        "Pause uploads when many files change at once",
        "Protects your cloud copies from ransomware: if many existing files change or disappear within a minute, uploads pause until you check.",
        1,
    ),
    ("StartCryptomatorAfterMount", "Open Cryptomator when the drive is ready", "", 2),
    ("WarmUpOnMount", "Pre-load vaults after starting", "Makes opening a vault faster the first time.", 2),
    ("StartAtSignIn", "Start Mountwise when I sign in", "", 3),
    (
        "PauseOnMetered",
        "Pause uploads on metered connections",
        "Like a phone hotspot. Files wait in the local cache. Windows decides which networks are metered.",
        3,
    ),
    ("PauseOnBatterySaver", "Pause uploads in battery saver", "Uploads continue when battery saver turns off.", 3),
    (
        "JumpList",
        "Add shortcuts to the taskbar icon",
        "Right-click the icon for Open drive, Back up now, Lock all vaults and more. Windows keeps this list in your user profile.",
        3,
    ),
    (
        "ModernNotifications",
        "Notifications with buttons",
        "Windows notifications with buttons like Retry now and Open report. Windows keeps the registration in your user profile.",
        3,
    ),
    ("CheckRcloneUpdates", "Check for rclone updates daily", "", 3),
    ("CheckAppUpdates", "Check for Mountwise updates daily", "", 3),
    ("MonthlyDuplicateCheck", "Check for duplicate names monthly", "Some clouds allow two files with the same name.", 3),
];

const SPEEDS: [&str; 5] = ["", "off", "5M:off", "1M:off", "1"];

fn kits_file(paths: &Paths) -> PathBuf {
    paths.data_dir.join("recovery-kits.json")
}

pub(super) fn load_kits(paths: &Paths) -> HashMap<String, String> {
    std::fs::read_to_string(kits_file(paths)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn safe_name(s: &str) -> String {
    s.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '-' } else { c }).collect::<String>().trim().to_string()
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

impl App {
    pub(super) fn wire_pages(self: &Rc<Self>) {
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
        m.on_up_retry(on(|a| a.retry_uploads()));
        m.on_st_save(on(|a| a.save_settings_page()));
        m.on_st_edit_file(on(|a| {
            win::shell_open(&PathBuf::from("notepad.exe"), Some(&format!("\"{}\"", a.paths.config.display())));
        }));
        m.on_st_setup_remotes(on(|a| a.open_rclone_setup()));
        m.on_st_protect(on(|a| a.manage_setup_password()));
        let w2 = w.clone();
        m.on_up_speed_changed(move |i| {
            if let Some(a) = w2.upgrade() {
                a.set_speed_limit(SPEEDS[(i.max(0) as usize).min(SPEEDS.len() - 1)]);
            }
        });
        let w2 = w.clone();
        let rows = self.shell.speed_rows.clone();
        m.on_st_speed_add(move || {
            let last = {
                use slint::Model;
                rows.iter().last().map(|r| r.rate).unwrap_or(2)
            };
            rows.push(shell::SpeedRow { time: "".into(), rate: if last == 0 { 2 } else { 0 } });
        });
        let rows = self.shell.speed_rows.clone();
        m.on_st_speed_remove(move |i| {
            use slint::Model;
            if (i.max(0) as usize) < rows.row_count() {
                rows.remove(i.max(0) as usize);
            }
        });
        let rows = self.shell.speed_rows.clone();
        m.on_st_speed_edit(move |i, time, rate| {
            use slint::Model;
            if (i.max(0) as usize) < rows.row_count() {
                rows.set_row_data(i.max(0) as usize, shell::SpeedRow { time, rate });
            }
        });
        m.on_st_switch_changed(move |key, on| {
            if let Some(a) = w2.upgrade() {
                a.switch_changed(&key, on);
            }
        });
        let w2 = w.clone();
        m.on_save_kit(move |i| {
            if let Some(a) = w2.upgrade() {
                if a.modal.get() == 0 {
                    a.save_recovery_kit(i);
                }
            }
        });
        let w2 = w.clone();
        m.on_page_changed(move |page| {
            if let Some(a) = w2.upgrade() {
                a.page_changed(page);
            }
        });
    }

    pub(super) fn show_queue(&self) {
        self.shell.main.set_page(4);
        self.page_changed(4);
        self.show_main();
    }

    pub(super) fn show_health(&self) {
        self.shell.main.set_page(6);
        self.page_changed(6);
        self.show_main();
    }

    pub(super) fn show_settings(&self) {
        self.shell.main.set_page(5);
        self.page_changed(5);
        self.show_main();
    }

    pub(super) fn page_changed(&self, page: i32) {
        self.shared.ctl.lock().unwrap().want_queue = page == 4;
        match page {
            4 => self.update_uploads(&self.shared.snapshot()),
            5 => self.fill_settings(),
            6 => self.update_health(&self.shared.snapshot(), true),
            _ => {}
        }
    }

    pub(super) fn tick_pages(&self, snap: &Snapshot) {
        if slint::ComponentHandle::window(&self.shell.main).is_visible() && self.shell.main.get_page() == 4 {
            self.update_uploads(snap);
        }
        self.update_health(snap, false);
        self.tick_wizard();
    }

    fn update_uploads(&self, snap: &Snapshot) {
        let m = &self.shell.main;
        let running = self.phase() == Phase::Running;
        let mut rows = Vec::new();
        let mut failed = 0;
        let message = if !running {
            "The drive is not running.".to_string()
        } else {
            match snap.queue.as_ref() {
                None => match &snap.queue_error {
                    Some(e) => format!("Could not read the queue (needs rclone 1.64 or newer): {}", e),
                    None => "Reading the queue...".into(),
                },
                Some(items) => {
                    let mut sorted: Vec<_> = items.iter().collect();
                    sorted.sort_by(|a, b| b.uploading.cmp(&a.uploading).then(a.name.cmp(&b.name)));
                    for it in sorted {
                        let (status, kind) = if it.uploading {
                            ("Uploading".to_string(), 0)
                        } else if it.tries > 0 {
                            failed += 1;
                            (format!("Failed {} time(s), will retry", it.tries), 2)
                        } else {
                            ("Waiting".to_string(), 1)
                        };
                        rows.push(shell::QueueRow {
                            name: it.name.replace('/', "\\").into(),
                            size: format::bytes(it.size).into(),
                            status: status.into(),
                            kind,
                        });
                    }
                    if items.is_empty() {
                        "Nothing waiting. Everything is uploaded.".into()
                    } else if failed > 0 {
                        format!(
                            "{} in the queue, {} with errors (details in the rclone log)",
                            format::files(items.len() as u64),
                            failed
                        )
                    } else {
                        format!("{} in the queue", format::files(items.len() as u64))
                    }
                }
            }
        };
        let message = match self.current_pause() {
            Some(p) if running => format!("Uploads are paused ({}). {}", p.label(), message),
            _ => message,
        };
        let progress = snap.progress.clone().filter(|_| running);
        let view = shell::UploadsView {
            waiting: format::thousands(rows.len() as u64).into(),
            left: progress.as_ref().map(|p| format::bytes(p.remaining_bytes.max(0.0))).unwrap_or_else(|| "0 B".into()).into(),
            speed: progress
                .as_ref()
                .filter(|p| p.speed > 0.0)
                .map(|p| {
                    let mut s = format::speed(p.speed);
                    if let Some(eta) = p.eta_secs {
                        s.push_str(&format!(" · {}", format::duration(eta)));
                    }
                    s
                })
                .unwrap_or_else(|| "-".into())
                .into(),
            message: message.into(),
            failed,
            running,
        };
        if m.get_up_view() != view {
            m.set_up_view(view);
        }
        let current = self.state.borrow().speed_override.clone().unwrap_or_default();
        let index = SPEEDS.iter().position(|s| *s == current).unwrap_or(0) as i32;
        if m.get_up_speed() != index {
            m.set_up_speed(index);
        }
        let old: Vec<shell::QueueRow> = {
            use slint::Model;
            m.get_up_rows().iter().collect()
        };
        if old != rows {
            m.set_up_rows(model(rows));
        }
    }

    pub(super) fn retry_uploads(&self) {
        let snap = self.shared.snapshot();
        let Some(rc) = self.state.borrow().rc.clone() else { return };
        let failed: Vec<u64> = snap.queue.iter().flatten().filter(|i| !i.uploading && i.tries > 0).map(|i| i.id).collect();
        let mut done = 0;
        for id in &failed {
            if rc.queue_retry(*id).is_ok() {
                done += 1;
            }
        }
        log::write(&format!("Asked rclone to retry {} failed upload(s) now", done));
    }

    pub(super) fn fill_settings(&self) {
        let cfg = Config::load(&self.paths.config).unwrap_or_else(|_| self.cfg());
        let speed = crate::schedule::parse(&cfg.bandwidth_limit);
        let rows: Vec<shell::SpeedRow> = match &speed {
            Some(crate::schedule::Speed::ByTime(r)) => {
                r.iter().map(|(t, i)| shell::SpeedRow { time: t.clone().into(), rate: *i as i32 }).collect()
            }
            _ => Vec::new(),
        };
        self.shell.speed_rows.set_vec(rows);
        let env = self.rclone_env(&cfg);
        let remotes = find_rclone(&cfg, &self.paths.dir)
            .and_then(|exe| win::run_hidden(&exe, &["listremotes"], &env).ok())
            .unwrap_or_default();
        let found: Vec<&str> = remotes.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let current = cfg.drive().unwrap_or_else(|_| "G:".into());
        let used = win::used_drive_letters();
        let letters: Vec<String> =
            (b'D'..=b'Z').map(|c| format!("{}:", c as char)).filter(|l| l == &current || !used.contains(l)).collect();
        let letter = letters.iter().position(|l| l == &current).unwrap_or(0) as i32;
        let protected = self.rclone_setup_file(&cfg).is_some_and(|p| config::rclone_config_file_is_encrypted(&p));
        let view = shell::SettingsView {
            remote: cfg.remote.clone().into(),
            remotes: if found.is_empty() {
                "No rclone remotes found yet.".to_string()
            } else {
                format!("Your remotes: {}", found.join(", "))
            }
            .into(),
            letters: model(letters.into_iter().map(SharedString::from).collect()),
            letter,
            volume: cfg.volume_name.clone().into(),
            transfers: cfg.transfers as i32,
            speed: cfg.bandwidth_limit.clone().into(),
            speed_mode: match &speed {
                Some(crate::schedule::Speed::AllDay(_)) => 0,
                Some(crate::schedule::Speed::ByTime(_)) => 1,
                None => 2,
            },
            speed_all_day: match &speed {
                Some(crate::schedule::Speed::AllDay(i)) => *i as i32,
                _ => 0,
            },
            cache_size: cfg.cache_max_size.clone().into(),
            keep_free: cfg.cache_min_free_space.clone().into(),
            write_back: cfg.write_back.clone().into(),
            hotkey: cfg.tray_hotkey.clone().into(),
            protected,
            message: "".into(),
        };
        let m = &self.shell.main;
        m.set_st_view(view);
        let startup = install::startup_link().exists();
        let group = |g: i32| -> ModelRc<shell::SwitchRow> {
            model(
                SWITCHES
                    .iter()
                    .filter(|s| s.3 == g)
                    .map(|(key, label, detail, group)| shell::SwitchRow {
                        key: (*key).into(),
                        label: (*label).into(),
                        detail: (*detail).into(),
                        group: *group,
                        on: if *key == "StartAtSignIn" { startup } else { check_get(&cfg, key) },
                    })
                    .collect(),
            )
        };
        m.set_st_drive_switches(group(0));
        m.set_st_safety_switches(group(1));
        m.set_st_crypto_switches(group(2));
        m.set_st_pc_switches(group(3));
        self.fill_clouds();
        self.fill_offline();
    }

    fn switch_changed(&self, key: &str, on: bool) {
        if key == "StartAtSignIn" {
            self.set_start_at_sign_in(on);
            return;
        }
        let mut cfg = Config::load(&self.paths.config).unwrap_or_else(|_| self.cfg());
        check_set(&mut cfg, key, on);
        if let Err(e) = cfg.save(&self.paths.config) {
            return self.error(&format!("Settings could not be saved: {}", e));
        }
        log::write(&format!("Setting {} = {}", key, on));
        self.apply_saved_config(&cfg);
        if key == "JumpList" {
            self.update_jump_list(on);
        }
        if key == "ModernNotifications" {
            self.set_toasts(on);
        }
        if key == "MassChangeGuard" {
            self.start_mass_guard(on);
        }
    }

    fn save_settings_page(&self) {
        let m = &self.shell.main;
        let mut view = m.get_st_view();
        let mut cfg = Config::load(&self.paths.config).unwrap_or_else(|_| self.cfg());
        cfg.remote = view.remote.trim().to_string();
        {
            use slint::Model;
            if let Some(d) = view.letters.row_data(view.letter.max(0) as usize) {
                cfg.drive_letter = d.to_string();
            }
        }
        cfg.volume_name = view.volume.trim().to_string();
        cfg.transfers = view.transfers.clamp(1, 32) as u32;
        let speed = match view.speed_mode {
            0 => crate::schedule::serialize(&crate::schedule::Speed::AllDay(view.speed_all_day.max(0) as usize)),
            1 => {
                use slint::Model;
                let rows = self.shell.speed_rows.iter().map(|r| (r.time.to_string(), r.rate.max(0) as usize)).collect();
                crate::schedule::serialize(&crate::schedule::Speed::ByTime(rows))
            }
            _ => Ok(view.speed.trim().to_string()),
        };
        cfg.bandwidth_limit = match speed {
            Ok(s) => s,
            Err(e) => {
                view.message = format!("Upload speed: {}", e).into();
                m.set_st_view(view);
                return;
            }
        };
        cfg.cache_max_size = view.cache_size.trim().to_uppercase();
        cfg.cache_min_free_space = view.keep_free.trim().to_uppercase();
        cfg.write_back = view.write_back.trim().to_string();
        cfg.tray_hotkey = view.hotkey.trim().to_string();
        let problems = cfg.validate();
        if !problems.is_empty() {
            view.message = problems.join(" ").into();
            m.set_st_view(view);
            return;
        }
        if let Err(e) = cfg.save(&self.paths.config) {
            return self.error(&format!("Settings could not be saved: {}", e));
        }
        log::write("Settings saved");
        let running = self.apply_saved_config(&cfg);
        self.update_tray_badge();
        let hotkey = self.register_hotkey(&cfg.tray_hotkey);
        view.message = match hotkey {
            Err(e) => e,
            Ok(()) if running => "Saved. Drive changes apply after Stop and Start.".to_string(),
            Ok(()) => "Saved.".to_string(),
        }
        .into();
        m.set_st_view(view);
        self.refresh_ui();
    }

    pub(super) fn apply_saved_config(&self, cfg: &Config) -> bool {
        let running = {
            let mut st = self.state.borrow_mut();
            let running = !matches!(st.engine.phase, Phase::Stopped | Phase::Error);
            if running {
                let c = &mut st.config;
                c.keep_awake_while_uploading = cfg.keep_awake_while_uploading;
                c.block_shutdown_while_uploading = cfg.block_shutdown_while_uploading;
                c.auto_restart = cfg.auto_restart;
                c.check_rclone_updates = cfg.check_rclone_updates;
                c.check_app_updates = cfg.check_app_updates;
                c.monthly_duplicate_check = cfg.monthly_duplicate_check;
                c.lock_vaults_on_exit = cfg.lock_vaults_on_exit;
                c.lock_vaults_on_stop = cfg.lock_vaults_on_stop;
                c.force_close_cryptomator = cfg.force_close_cryptomator;
                c.start_cryptomator_after_mount = cfg.start_cryptomator_after_mount;
                c.warm_up_on_mount = cfg.warm_up_on_mount;
                c.auto_mount_on_start = cfg.auto_mount_on_start;
                c.mass_change_guard = cfg.mass_change_guard;
                c.pause_on_metered = cfg.pause_on_metered;
                c.pause_on_battery_saver = cfg.pause_on_battery_saver;
                c.modern_notifications = cfg.modern_notifications;
                c.jump_list = cfg.jump_list;
                c.tray_hotkey = cfg.tray_hotkey.clone();
                st.engine.auto_restart = cfg.auto_restart;
            } else {
                st.config = cfg.clone();
                st.engine.auto_restart = cfg.auto_restart;
            }
            running
        };
        let mut ctl = self.shared.ctl.lock().unwrap();
        ctl.check_updates = cfg.check_rclone_updates;
        ctl.check_app_updates = cfg.check_app_updates;
        ctl.monthly_duplicate_check = cfg.monthly_duplicate_check;
        if !running {
            ctl.drive = cfg.drive().unwrap_or_default();
            ctl.remote_name = cfg.remote_name();
            ctl.rclone_exe = find_rclone(cfg, &self.paths.dir);
            ctl.rclone_env = cfg.rclone_env(&self.paths.dir);
        }
        running
    }

    fn save_recovery_kit(&self, i: i32) {
        let snap = self.shared.snapshot();
        let Some(v) = snap.crypto.vaults_on_drive.get(i.max(0) as usize).cloned() else { return };
        let vault_dir = PathBuf::from(v.path.trim());
        let files: Vec<PathBuf> = std::fs::read_dir(&vault_dir)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| {
                        let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                        p.is_file() && (n == "vault.cryptomator" || n.starts_with("masterkey.cryptomator"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if files.is_empty() {
            return self.error(&format!(
                "The key files of the vault \"{}\" weren't found in {}. Is the drive running?",
                v.name(),
                vault_dir.display()
            ));
        }
        let picker = &self.backup.picker;
        let owner = self.hwnd();
        if !self.dialog(|_| picker.run(Some(nwg::ControlHandle::Hwnd(owner as _)))) {
            return;
        }
        let Ok(target_root) = picker.get_selected_item() else { return };
        let date = win::timestamp().get(..10).unwrap_or_default().to_string();
        let target = PathBuf::from(target_root).join(safe_name(&format!("Mountwise recovery kit - {} - {}", v.name(), date)));
        let result = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(&target)?;
            for f in &files {
                if let Some(name) = f.file_name() {
                    std::fs::copy(f, target.join(name))?;
                }
            }
            std::fs::write(
                target.join("README.txt"),
                format!(
                    "Recovery kit for the Cryptomator vault \"{}\"\r\n\
                     Vault folder: {}\r\nSaved: {}\r\n\r\n\
                     These files are the vault's key files. They are encrypted with your vault password, so they\r\n\
                     are safe to keep here, but they are needed to open the vault.\r\n\r\n\
                     If the vault's own copies are lost or damaged, copy these files back into the vault folder\r\n\
                     and open the vault in Cryptomator with your password.\r\n\r\n\
                     Also keep the vault's recovery key with this kit: in Cryptomator, open the vault's options,\r\n\
                     choose Recovery key > Show recovery key, and write it down or print it. With the recovery key\r\n\
                     you can reset a forgotten password.\r\n",
                    v.name(),
                    v.path,
                    date
                ),
            )
        })();
        if let Err(e) = result {
            return self.error(&format!("The recovery kit could not be saved: {}", e));
        }
        let mut kits = load_kits(&self.paths);
        kits.insert(v.path.trim().to_lowercase(), date);
        if let Ok(json) = serde_json::to_string_pretty(&kits) {
            let _ = std::fs::write(kits_file(&self.paths), json);
        }
        self.state.borrow_mut().kits = kits;
        log::write(&format!("Saved a recovery kit for {} to {}", v.name(), target.display()));
        self.dialog(|h| {
            win::info(
                h,
                &format!(
                    "The recovery kit was saved to:\n{}\n\nAlso keep the vault's recovery key with it: in Cryptomator, open the vault's options and choose Recovery key > Show recovery key.",
                    target.display()
                ),
            )
        });
        self.refresh_ui();
    }
}
