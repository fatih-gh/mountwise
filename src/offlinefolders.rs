use super::*;
use crate::keepoffline::{self, PassReport};
use slint::{ModelRc, VecModel};

const CONSIDER_EVERY: Duration = Duration::from_secs(120);

fn state_file(paths: &Paths) -> PathBuf {
    paths.data_dir.join("offline-folders.json")
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn read_when(rep: &PassReport) -> String {
    match health::days_since(&rep.when) {
        Some(0) => "read today".into(),
        Some(1) => "read yesterday".into(),
        Some(d) => format!("read {} days ago", d),
        None => "not read yet".into(),
    }
}

impl App {
    pub(super) fn wire_offline(self: &Rc<Self>) {
        let m = &self.shell.main;
        let w = Rc::downgrade(self);
        let w2 = w.clone();
        m.on_st_offline_add(move || {
            if let Some(a) = w2.upgrade() {
                if a.modal.get() == 0 {
                    a.add_offline_folder();
                }
            }
        });
        m.on_st_offline_remove(move |i| {
            if let Some(a) = w.upgrade() {
                if a.modal.get() == 0 {
                    a.remove_offline_folder(i.max(0) as usize);
                }
            }
        });
    }

    pub(super) fn fill_offline(&self) {
        let cfg = self.cfg();
        let rep = keepoffline::load(&state_file(&self.paths));
        let rows: Vec<shell::OfflineRow> = cfg
            .offline_folders
            .iter()
            .map(|f| {
                let detail = match rep.folder(f) {
                    Some(r) if r.missing => {
                        format!("Not found when it was last read ({})", rep.when.get(..10).unwrap_or_default())
                    }
                    Some(r) if !r.problems.is_empty() => format!(
                        "{} files, {}; {} could not be read",
                        format::thousands(r.files),
                        format::bytes(r.bytes as f64),
                        r.problems.len()
                    ),
                    Some(r) => {
                        format!("{} files, {}, {}", format::thousands(r.files), format::bytes(r.bytes as f64), read_when(&rep))
                    }
                    None if self.state.borrow().offline_running.is_some() => "Reading now...".into(),
                    None => "Not read yet. Mountwise reads it while the drive runs and the internet is available.".into(),
                };
                shell::OfflineRow { path: f.clone().into(), detail: detail.into() }
            })
            .collect();
        let m = &self.shell.main;
        m.set_st_offline_rows(ModelRc::new(VecModel::from(rows)));
        m.set_st_offline_note(self.offline_note(&cfg, &rep).into());
    }

    fn offline_note(&self, cfg: &Config, rep: &PassReport) -> String {
        let cache = config::parse_size(&cfg.cache_max_size).unwrap_or(0);
        let bytes: u64 = cfg.offline_folders.iter().filter_map(|f| rep.folder(f)).map(|r| r.bytes).sum();
        if cache > 0 && bytes > cache {
            return format!(
                "These folders hold {} but the local cache keeps {}. Raise the local cache size, or keep fewer folders offline.",
                format::bytes(bytes as f64),
                format::bytes(cache as f64)
            );
        }
        format!(
            "Folders on {} or in a vault on it are copied to this PC and kept up to date once a day, so they open without internet. They count towards the local cache ({}).",
            cfg.drive_letter,
            format::bytes(cache as f64)
        )
    }

    fn save_offline_folders(&self, folders: Vec<String>) -> bool {
        let mut cfg = Config::load(&self.paths.config).unwrap_or_else(|_| self.cfg());
        cfg.offline_folders = folders.clone();
        if let Err(e) = cfg.save(&self.paths.config) {
            self.error(&format!("Settings could not be saved: {}", e));
            return false;
        }
        self.state.borrow_mut().config.offline_folders = folders;
        true
    }

    fn add_offline_folder(&self) {
        let drive = self.drive();
        let mut dlg = nwg::FileDialog::default();
        if nwg::FileDialog::builder()
            .title("Keep a folder available offline")
            .action(nwg::FileDialogAction::OpenDirectory)
            .default_folder(format!("{}\\", drive))
            .build(&mut dlg)
            .is_err()
        {
            return;
        }
        let owner = self.hwnd();
        if !self.dialog(|_| dlg.run(Some(nwg::ControlHandle::Hwnd(owner as _)))) {
            return;
        }
        let Ok(item) = dlg.get_selected_item() else { return };
        let folder = item.to_string_lossy().trim_end_matches('\\').to_string();
        let crypto = self.shared.snapshot().crypto;
        let in_vault = crypto.unlocked.iter().any(|u| u.on_our_drive != Some(false) && keepoffline::inside(&folder, &u.at));
        if !keepoffline::inside(&folder, &drive) && !in_vault {
            return self.error(&format!("Choose a folder on {} or in an unlocked vault on it.", drive));
        }
        let mut folders = self.cfg().offline_folders;
        if folders.iter().any(|f| keepoffline::inside(&folder, f)) {
            return self.error(&format!("{} is already kept offline.", folder));
        }
        folders.retain(|f| !keepoffline::inside(f, &folder));
        folders.push(folder.clone());
        if self.save_offline_folders(folders) {
            log::write(&format!("Keeping {} available offline", folder));
            self.state.borrow_mut().offline_considered = None;
            self.fill_offline();
        }
    }

    fn remove_offline_folder(&self, i: usize) {
        let mut folders = self.cfg().offline_folders;
        if i >= folders.len() {
            return;
        }
        let gone = folders.remove(i);
        if self.save_offline_folders(folders) {
            log::write(&format!("No longer keeping {} offline; its files leave the cache when space is needed", gone));
            self.fill_offline();
        }
    }

    pub(super) fn tick_offline(&self) {
        let blocked = self.phase() != Phase::Running
            || self.state.borrow().engine.offline
            || self.current_pause().is_some()
            || self.backup_active();
        if blocked {
            if let Some(c) = self.state.borrow().offline_running.as_ref() {
                c.store(true, Ordering::Relaxed);
            }
            return;
        }
        let folders = self.cfg().offline_folders;
        if folders.is_empty() || self.state.borrow().offline_running.is_some() {
            return;
        }
        {
            let mut st = self.state.borrow_mut();
            if st.offline_considered.is_some_and(|t| t.elapsed() < CONSIDER_EVERY) {
                return;
            }
            st.offline_considered = Some(Instant::now());
        }
        if !keepoffline::load(&state_file(&self.paths)).due(&folders, unix_now()) {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.state.borrow_mut().offline_running = Some(cancel.clone());
        log::write(&format!("Reading {} folder(s) to keep them available offline", folders.len()));
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let rep = keepoffline::pass(&folders, &cancel, unix_now(), &win::timestamp());
            shared.post(Msg::OfflineDone(Box::new(rep)));
        });
        self.fill_offline();
    }

    pub(super) fn cancel_offline_pass(&self) {
        if let Some(c) = self.state.borrow().offline_running.as_ref() {
            c.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn on_offline_done(&self, rep: PassReport) {
        self.state.borrow_mut().offline_running = None;
        log::write(&format!(
            "Offline folders: {} files ({}) read, {} problem(s){}",
            rep.files(),
            format::bytes(rep.bytes() as f64),
            rep.problems(),
            if rep.cancelled { ", stopped early" } else { "" }
        ));
        if rep.cancelled {
            self.fill_offline();
            return;
        }
        let cfg = self.cfg();
        let before = keepoffline::load(&state_file(&self.paths));
        let _ = keepoffline::save(&state_file(&self.paths), &rep);
        let cache = config::parse_size(&cfg.cache_max_size).unwrap_or(0);
        let fits_before = cache == 0 || before.bytes() <= cache;
        if cache > 0 && rep.bytes() > cache && fits_before {
            self.balloon_click(
                Level::Warning,
                &format!(
                    "The folders you keep offline hold {}, more than the local cache keeps ({}). Raise the local cache size in Settings.",
                    format::bytes(rep.bytes() as f64),
                    format::bytes(cache as f64)
                ),
                Click::Window,
            );
        } else if rep.problems() > 0 && before.problems() == 0 {
            self.balloon_click(
                Level::Warning,
                &format!("{} file(s) or folder(s) you keep offline could not be read. See Health.", rep.problems()),
                Click::Window,
            );
        }
        self.fill_offline();
        self.refresh_ui();
    }

    pub(super) fn offline_health(&self) -> Option<shell::HealthRow> {
        let cfg = self.cfg();
        if cfg.offline_folders.is_empty() {
            return None;
        }
        let rep = keepoffline::load(&state_file(&self.paths));
        let cache = config::parse_size(&cfg.cache_max_size).unwrap_or(0);
        let n = cfg.offline_folders.len();
        Some(if !rep.covers(&cfg.offline_folders) {
            shell::HealthRow {
                id: "offline".into(),
                title: "Offline folders".into(),
                detail: format!("{} folder(s) are read into the cache while the drive runs and the internet is available.", n)
                    .into(),
                state: 1,
                action: "Settings".into(),
            }
        } else if cache > 0 && rep.bytes() > cache {
            shell::HealthRow {
                id: "offline".into(),
                title: "Offline folders".into(),
                detail: format!(
                    "They hold {}, but the local cache keeps {}. Some files will not be available offline.",
                    format::bytes(rep.bytes() as f64),
                    format::bytes(cache as f64)
                )
                .into(),
                state: 2,
                action: "Settings".into(),
            }
        } else if rep.problems() > 0 {
            let first = rep.folders.iter().find_map(|f| {
                if f.missing {
                    Some(format!("{} was not found", f.folder))
                } else {
                    f.problems.first().cloned()
                }
            });
            shell::HealthRow {
                id: "offline".into(),
                title: "Offline folders".into(),
                detail: format!(
                    "{} problem(s) when they were {}: {}",
                    rep.problems(),
                    read_when(&rep),
                    first.unwrap_or_default()
                )
                .into(),
                state: 2,
                action: "Settings".into(),
            }
        } else {
            shell::HealthRow {
                id: "offline".into(),
                title: "Offline folders".into(),
                detail: format!(
                    "{} folder(s), {} files ({}) are on this PC, {}.",
                    n,
                    format::thousands(rep.files()),
                    format::bytes(rep.bytes() as f64),
                    read_when(&rep)
                )
                .into(),
                state: 0,
                action: "".into(),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_when_it_was_read() {
        assert_eq!(read_when(&PassReport::default()), "not read yet");
        let today = PassReport { when: win::timestamp(), ..Default::default() };
        assert_eq!(read_when(&today), "read today");
    }
}
