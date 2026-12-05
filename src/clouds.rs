use super::*;
use slint::{ModelRc, VecModel};

fn launch(exe: &std::path::Path, profile: Option<&str>, background: bool) {
    let mut cmd = Command::new(exe);
    if let Some(p) = profile {
        cmd.args(["--profile", p]);
    }
    if background {
        cmd.arg("--background");
    }
    if let Err(e) = cmd.spawn() {
        log::write(&format!("Could not start Mountwise for {}: {}", profile.unwrap_or("the main cloud"), e));
    }
}

pub(super) fn next_free_letter(taken: &[String]) -> Option<String> {
    (b'H'..=b'Z').chain(b'D'..=b'G').map(|c| format!("{}:", c as char)).find(|l| !taken.iter().any(|t| t.eq_ignore_ascii_case(l)))
}

impl App {
    pub(super) fn wire_clouds(self: &Rc<Self>) {
        let m = &self.shell.main;
        let w = Rc::downgrade(self);
        let w2 = w.clone();
        m.on_st_add_cloud(move || {
            if let Some(a) = w2.upgrade() {
                if a.modal.get() == 0 {
                    a.add_cloud();
                }
            }
        });
        let w2 = w.clone();
        m.on_st_open_cloud(move |id| {
            if let Some(a) = w2.upgrade() {
                a.open_cloud(&id);
            }
        });
        m.on_st_remove_cloud(move |id| {
            if let Some(a) = w.upgrade() {
                if a.modal.get() == 0 {
                    a.remove_cloud(&id);
                }
            }
        });
    }

    fn all_clouds(&self) -> Vec<(Option<String>, Paths, Config)> {
        let main = self.paths.main();
        let mut out = vec![(None, main.clone(), Config::load(&main.config).unwrap_or_default())];
        for name in paths::list_profiles(&main.profiles_dir()) {
            let p = main.clone().with_profile(Some(&name));
            let cfg = Config::load(&p.config).unwrap_or_default();
            out.push((Some(name), p, cfg));
        }
        out
    }

    pub(super) fn fill_clouds(&self) {
        let rows: Vec<shell::CloudRow> = self
            .all_clouds()
            .into_iter()
            .map(|(id, _, cfg)| {
                let current = id == self.paths.profile;
                let running = current || win::instance_running(id.as_deref());
                shell::CloudRow {
                    id: id.clone().unwrap_or_default().into(),
                    name: cfg.volume_name.clone().into(),
                    detail: format!(
                        "{} · {}{}",
                        cfg.drive_letter,
                        if cfg.remote.trim().is_empty() { "not set up yet".to_string() } else { cfg.remote.clone() },
                        if running { " · running" } else { "" }
                    )
                    .into(),
                    running,
                    current,
                }
            })
            .collect();
        self.shell.main.set_st_clouds(ModelRc::new(VecModel::from(rows)));
    }

    pub(super) fn launch_profiles(&self) {
        if self.paths.profile.is_some() {
            return;
        }
        for name in paths::list_profiles(&self.paths.profiles_dir()) {
            if !win::instance_running(Some(&name)) {
                log::write(&format!("Starting the cloud \"{}\"", name));
                launch(&self.paths.exe, Some(&name), true);
            }
        }
    }

    fn add_cloud(&self) {
        let clouds = self.all_clouds();
        let main = self.paths.main();
        let existing: Vec<String> = clouds.iter().filter_map(|c| c.0.clone()).collect();
        let Some(name) =
            (2..100).map(|n| format!("cloud{}", n)).find(|n| !existing.contains(n) && !main.profiles_dir().join(n).exists())
        else {
            return;
        };
        let mut taken = win::used_drive_letters();
        taken.extend(clouds.iter().map(|c| c.2.drive_letter.clone()));
        let Some(letter) = next_free_letter(&taken) else {
            return self.error("There is no free drive letter for another cloud.");
        };
        let port = clouds.iter().map(|c| c.2.rc_port).max().unwrap_or(5572).saturating_add(1);
        let base = Config::load(&main.config).unwrap_or_default();
        let dir = main.profiles_dir().join(&name);
        let place = |leaf: &str| -> String {
            if main.portable {
                format!(r"data\profiles\{}\{}", name, leaf)
            } else {
                dir.join(leaf).to_string_lossy().into_owned()
            }
        };
        let cfg = Config {
            remote: String::new(),
            volume_name: "Cloud drive".into(),
            drive_letter: letter.clone(),
            rc_port: port,
            cache_dir: place("cache"),
            log_file: place("rclone.log"),
            temp_dir: place("temp"),
            backup_source: String::new(),
            backup_destination: String::new(),
            backup_folder_source: String::new(),
            backup_folder_destination: String::new(),
            jump_list: false,
            ..base
        };
        if let Err(e) = std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|_| cfg.save(&dir.join("config.json")))
        {
            return self.error(&format!("The new cloud could not be created: {}", e));
        }
        log::write(&format!("Added the cloud \"{}\" at {}", name, letter));
        launch(&self.paths.exe, Some(&name), false);
        self.fill_clouds();
        self.update_tray_badge();
    }

    fn open_cloud(&self, id: &str) {
        let profile = (!id.is_empty()).then_some(id);
        if win::instance_running(profile) {
            win::signal(&win::Task::Show.event_for(profile));
        } else {
            launch(&self.paths.exe, profile, false);
        }
        self.fill_clouds();
    }

    fn remove_cloud(&self, id: &str) {
        if id.is_empty() || Some(id) == self.paths.profile.as_deref() || !paths::valid_profile(id) {
            return;
        }
        if win::instance_running(Some(id)) {
            return self
                .error("That cloud is still running. Open it, press Stop, then right-click its tray icon and choose Exit.");
        }
        let dir = self.paths.profiles_dir().join(id);
        let cfg = Config::load(&dir.join("config.json")).unwrap_or_default();
        let sure = self.dialog(|h| {
            win::ask_yes_no(
                h,
                &format!(
                    "Remove the cloud \"{}\" ({}) from Mountwise?\n\nIts settings are removed. The upload cache and logs stay in:\n{}\n\nDelete that folder yourself once you are sure nothing is waiting to upload.",
                    cfg.volume_name,
                    cfg.drive_letter,
                    dir.display()
                ),
                false,
                false,
            )
        });
        if !sure {
            return;
        }
        match std::fs::rename(dir.join("config.json"), dir.join("config.removed.json")) {
            Ok(()) => log::write(&format!("Removed the cloud \"{}\"", id)),
            Err(e) => self.error(&format!("The cloud could not be removed: {}", e)),
        }
        self.fill_clouds();
        self.update_tray_badge();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_skip_taken_ones() {
        assert_eq!(next_free_letter(&["G:".into()]), Some("H:".into()));
        assert_eq!(next_free_letter(&["h:".into(), "I:".into()]), Some("J:".into()));
        let all: Vec<String> = (b'D'..=b'Z').map(|c| format!("{}:", c as char)).collect();
        assert_eq!(next_free_letter(&all), None);
    }
}
