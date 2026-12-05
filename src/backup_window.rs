use super::*;
use crate::backup::{plan, run};
use std::path::Path;

const MAX_PENDING_UPLOAD: f64 = 2.0 * 1024.0 * 1024.0 * 1024.0;

const MONTH_STYLES: [(&str, &str); 2] = [("2024-05", "number"), ("2024-05 May", "english")];
const UNDATED_STYLES: [(&str, &str); 3] =
    [("Undated, by file date", "separate"), ("Undated, by folder name", "folders"), ("Mixed in, by file date", "mixed")];

#[derive(Default)]
pub(super) struct BackupUi {
    pub(super) picker: nwg::FileDialog,
}

pub(super) const BACKUP_MARKER: &str = "backup-running";
const KEEP_DAYS: [u32; 4] = [30, 90, 365, 0];
const AUTO_DAYS: [u32; 4] = [0, 1, 7, 30];

impl App {
    pub(super) fn backup_auto_changed(&self, i: i32) {
        let days = AUTO_DAYS[(i.max(0) as usize).min(AUTO_DAYS.len() - 1)];
        let mut cfg = Config::load(&self.paths.config).unwrap_or_else(|_| self.cfg());
        cfg.backup_auto_days = days;
        if let Err(e) = cfg.save(&self.paths.config) {
            return self.error(&format!("Settings could not be saved: {}", e));
        }
        log::write(&format!("Automatic backup every {} day(s) (0 = off)", days));
    }
}

pub(super) fn marker_active(marker: &Path) -> bool {
    std::fs::metadata(marker)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|age| age < Duration::from_secs(12 * 3600)))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Stage {
    Idle,
    Scanning,
    Ready,
    Copying,
    Uploading,
    Done,
}

pub(super) struct BackupState {
    pub(super) stage: Stage,
    pub(super) plan: Option<Arc<plan::Plan>>,
    pub cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    plan_file: Option<PathBuf>,
    report_file: Option<PathBuf>,
    pub(super) dest: PathBuf,
    uploads: bool,
    copy_finished: Option<Instant>,
    quiet_ticks: u32,
    lock_when_done: bool,
    summary: String,
    status: String,
    plan_key: String,
    new_bytes: u64,
    mode: plan::Mode,
    versions_removed: usize,
}

impl Default for BackupState {
    fn default() -> Self {
        BackupState {
            stage: Stage::Idle,
            plan: None,
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            plan_file: None,
            report_file: None,
            dest: PathBuf::new(),
            uploads: false,
            copy_finished: None,
            quiet_ticks: 0,
            lock_when_done: false,
            summary: String::new(),
            status: String::new(),
            plan_key: String::new(),
            new_bytes: 0,
            mode: plan::Mode::Photos,
            versions_removed: 0,
        }
    }
}

#[derive(Default)]
pub(super) struct BackupShared {
    scanned: usize,
    scan_result: Option<Result<plan::Plan, String>>,
    new_bytes: u64,
    progress: Option<run::Progress>,
    run_result: Option<run::Report>,
}

#[derive(Debug, Clone, PartialEq)]
enum Place {
    Nothing,
    Vault { name: String, at: String, on_drive: Option<bool> },
    CloudDrive,
    Elsewhere,
}

fn place_of(dest: &str, drive: &str, crypto: &crate::cryptomator::Status) -> Place {
    let d = dest.trim();
    if d.is_empty() {
        return Place::Nothing;
    }
    let lower = d.to_lowercase().replace('/', "\\");
    for u in &crypto.unlocked {
        let at = u.at.to_lowercase().trim_end_matches('\\').to_string();
        if lower == at || lower.starts_with(&format!("{}\\", at)) {
            return Place::Vault { name: u.name.clone(), at: u.at.clone(), on_drive: u.on_our_drive };
        }
    }
    if lower.starts_with(&drive.to_lowercase()) {
        Place::CloudDrive
    } else {
        Place::Elsewhere
    }
}

fn uploads_to_cloud(place: &Place) -> bool {
    match place {
        Place::Vault { on_drive, .. } => *on_drive != Some(false),
        Place::CloudDrive => true,
        _ => false,
    }
}

fn place_text(place: &Place, drive: &str) -> String {
    match place {
        Place::Nothing => "Choose a folder inside your unlocked Cryptomator vault.".into(),
        Place::Vault { name, at, on_drive: Some(false) } => {
            format!(
                "\u{2714} In the unlocked vault \"{}\" ({}). This vault isn't stored on {}, so Mountwise doesn't upload it.",
                name, at, drive
            )
        }
        Place::Vault { name, at, .. } => {
            format!(
                "\u{2714} In the unlocked vault \"{}\" ({}), stored on {}: encrypted by Cryptomator, then uploaded.",
                name, at, drive
            )
        }
        Place::CloudDrive => {
            format!("\u{26A0} This is the cloud drive itself ({}), not a vault: pictures would be uploaded unencrypted.", drive)
        }
        Place::Elsewhere => "\u{26A0} Not inside an unlocked Cryptomator vault: pictures would not be encrypted.".into(),
    }
}

struct Hooks {
    monitor: Arc<Shared>,
    shared: Arc<Mutex<BackupShared>>,
    dest: PathBuf,
    uploads: bool,
    keep_free: u64,
    last_notice: std::cell::Cell<Option<Instant>>,
}

impl run::Hooks for Hooks {
    fn hold(&self) -> Option<String> {
        if !self.dest.is_dir() {
            return Some("Waiting: the backup folder isn't available. Is the vault still unlocked?".into());
        }
        if self.uploads {
            let snap = self.monitor.snapshot();
            if !snap.rc_ok {
                return Some("Waiting for the cloud drive to run.".into());
            }
            if let Some(p) = snap.progress.as_ref().filter(|p| p.remaining_bytes > MAX_PENDING_UPLOAD) {
                return Some(format!("Waiting for uploads to catch up ({} to upload).", format::bytes(p.remaining_bytes)));
            }
            if snap.cache_free.map(|f| f < self.keep_free.saturating_add(1 << 30)).unwrap_or(false) {
                return Some("Waiting: the disk with the upload cache is nearly full. Uploads free it up.".into());
            }
        }
        None
    }

    fn progress(&self, p: &run::Progress) {
        self.shared.lock().unwrap().progress = Some(p.clone());
        let due = self.last_notice.get().map(|t| t.elapsed() > Duration::from_millis(250)).unwrap_or(true);
        if due || p.current.is_empty() {
            self.last_notice.set(Some(Instant::now()));
            self.monitor.notice.notice();
        }
    }
}

pub(super) fn build() -> Result<BackupUi, nwg::NwgError> {
    let mut b = BackupUi::default();
    nwg::FileDialog::builder().title("Choose a folder").action(nwg::FileDialogAction::OpenDirectory).build(&mut b.picker)?;
    Ok(b)
}

pub(super) fn layout_labels() -> Vec<slint::SharedString> {
    let mut labels: Vec<slint::SharedString> = plan::LAYOUTS.iter().map(|(label, _)| (*label).into()).collect();
    labels.push("Own pattern".into());
    labels
}

fn stage_number(stage: Stage) -> i32 {
    match stage {
        Stage::Idle => 0,
        Stage::Scanning => 1,
        Stage::Ready => 2,
        Stage::Copying => 3,
        Stage::Uploading => 4,
        Stage::Done => 5,
    }
}

fn max_year() -> i32 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    crate::backup::time::DateTime::from_unix(now).year + 1
}

fn month_style(name: &str) -> plan::MonthNames {
    match name {
        "number" => plan::MonthNames::Number,
        _ => plan::MonthNames::English,
    }
}

pub(super) fn plan_options(cfg: &Config) -> plan::Options {
    plan::Options {
        layout: cfg.backup_layout.clone(),
        month_names: month_style(&cfg.backup_month_names),
        separate_apps: cfg.backup_separate_apps,
        undated: undated_of(&cfg.backup_undated),
        undated_folder: cfg.backup_undated_folder.clone(),
        max_year: max_year(),
        local_offset: win::utc_offset_at,
        skip: cfg.backup_skip.clone(),
        skip_hidden: cfg.backup_skip_hidden,
        user_dates: Default::default(),
    }
}

fn undated_of(name: &str) -> plan::Undated {
    match name {
        "folders" => plan::Undated::OriginalFolders,
        "mixed" => plan::Undated::FileDateMixed,
        _ => plan::Undated::FileDateSeparate,
    }
}

fn mode_of(name: &str) -> plan::Mode {
    if name == "folder" {
        plan::Mode::Folder
    } else {
        plan::Mode::Photos
    }
}

fn mode_name(mode: plan::Mode) -> &'static str {
    match mode {
        plan::Mode::Photos => "photos",
        plan::Mode::Folder => "folder",
    }
}

pub(super) fn mode_folders_of(cfg: &Config, mode: plan::Mode) -> (String, String) {
    mode_folders(cfg, mode)
}

fn mode_folders(cfg: &Config, mode: plan::Mode) -> (String, String) {
    match mode {
        plan::Mode::Photos => (cfg.backup_source.clone(), cfg.backup_destination.clone()),
        plan::Mode::Folder => (cfg.backup_folder_source.clone(), cfg.backup_folder_destination.clone()),
    }
}

fn set_mode_folders(cfg: &mut Config, mode: plan::Mode, source: String, dest: String) {
    match mode {
        plan::Mode::Photos => {
            cfg.backup_source = source;
            cfg.backup_destination = dest;
        }
        plan::Mode::Folder => {
            cfg.backup_folder_source = source;
            cfg.backup_folder_destination = dest;
        }
    }
}

fn same_or_inside(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        std::fs::canonicalize(p)
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .to_lowercase()
            .trim_end_matches('\\')
            .to_string()
    };
    let (a, b) = (norm(a), norm(b));
    a == b || a.starts_with(&format!("{}\\", b))
}

impl App {
    pub(super) fn backup_active(&self) -> bool {
        matches!(self.backup_state.borrow().stage, Stage::Scanning | Stage::Copying | Stage::Uploading)
            || self.state.borrow().auto_backup.running.is_some()
    }

    pub(super) fn show_backup(&self) {
        let m = &self.shell.main;
        if !self.backup_active() && self.backup_state.borrow().stage == Stage::Idle {
            let cfg = Config::load(&self.paths.config).unwrap_or_else(|_| self.cfg());
            let mode = mode_of(&cfg.backup_mode);
            self.backup_state.borrow_mut().mode = mode;
            m.set_bk_mode(if mode == plan::Mode::Folder { 1 } else { 0 });
            self.load_mode_folders(&cfg, mode);
            let preset = plan::LAYOUTS.iter().position(|(_, p)| *p == cfg.backup_layout);
            m.set_bk_layout(preset.unwrap_or(plan::LAYOUTS.len()) as i32);
            m.set_bk_pattern(cfg.backup_layout.replace('/', "\\").into());
            m.set_bk_months(MONTH_STYLES.iter().position(|(_, k)| *k == cfg.backup_month_names).unwrap_or(1) as i32);
            m.set_bk_skip(cfg.backup_skip.clone().into());
            m.set_bk_skip_hidden(cfg.backup_skip_hidden);
            m.set_bk_apps(cfg.backup_separate_apps);
            m.set_bk_undated(UNDATED_STYLES.iter().position(|(_, k)| *k == cfg.backup_undated).unwrap_or(0) as i32);
            m.set_bk_verify(cfg.backup_verify);
            m.set_bk_lock_when_done(cfg.backup_lock_when_done);
            m.set_bk_keep_versions(KEEP_DAYS.iter().position(|d| *d == cfg.backup_keep_versions_days).unwrap_or(1) as i32);
            m.set_bk_auto(AUTO_DAYS.iter().position(|d| *d == cfg.backup_auto_days).unwrap_or(0) as i32);
            self.backup_state.borrow_mut().summary.clear();
        }
        if m.get_page() == 3 {
            self.dates_done();
        } else {
            m.set_page(2);
        }
        self.backup_form_changed();
        self.update_backup_buttons();
        self.show_main();
    }

    fn form_mode(&self) -> plan::Mode {
        if self.shell.main.get_bk_mode() == 1 {
            plan::Mode::Folder
        } else {
            plan::Mode::Photos
        }
    }

    fn load_mode_folders(&self, cfg: &Config, mode: plan::Mode) {
        let (source, dest) = mode_folders(cfg, mode);
        let (folder, vault_folder) = match mode {
            plan::Mode::Photos => ("Pictures", "Photos"),
            plan::Mode::Folder => ("Documents", "Documents"),
        };
        let source = if source.is_empty() {
            std::env::var_os("USERPROFILE")
                .map(|p| PathBuf::from(p).join(folder).to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            source
        };
        let mut dest = dest;
        if dest.is_empty() {
            if let Some(u) = self.shared.snapshot().crypto.unlocked.first() {
                dest = format!("{}\\{}", u.at.trim_end_matches('\\'), vault_folder);
            }
        }
        self.shell.main.set_bk_source(source.into());
        self.shell.main.set_bk_dest(dest.into());
    }

    fn switch_backup_mode(&self) {
        let new_mode = self.form_mode();
        let old_mode = self.backup_state.borrow().mode;
        if new_mode == old_mode {
            return;
        }
        self.backup_state.borrow_mut().mode = new_mode;
        let mut cfg = Config::load(&self.paths.config).unwrap_or_else(|_| self.cfg());
        let m = &self.shell.main;
        set_mode_folders(&mut cfg, old_mode, m.get_bk_source().trim().to_string(), m.get_bk_dest().trim().to_string());
        cfg.backup_mode = mode_name(new_mode).to_string();
        let _ = cfg.save(&self.paths.config);
        self.load_mode_folders(&cfg, new_mode);
    }

    pub(super) fn backup_form_changed(&self) {
        let m = &self.shell.main;
        if !self.backup_active() {
            self.switch_backup_mode();
        }
        let photos = self.form_mode() == plan::Mode::Photos;
        let idx = m.get_bk_layout().max(0) as usize;
        let own = idx >= plan::LAYOUTS.len();
        m.set_bk_own_pattern(own);
        if let Some((_, preset)) = plan::LAYOUTS.get(idx) {
            let preset = preset.replace('/', "\\");
            if m.get_bk_pattern().as_str() != preset {
                m.set_bk_pattern(preset.into());
            }
        }
        let opts = self.form_plan_options();
        let example = if !photos {
            "Files and folders keep their names and places. A changed file is updated; the previous version is kept in .mountwise\\versions. Files you delete later stay in the backup.".to_string()
        } else {
            match plan::validate_layout(&opts.layout) {
                Ok(()) => {
                    let mut t = format!("Example: {}", plan::example_path(&opts));
                    if opts.separate_apps {
                        let shot = plan::album_for(
                            crate::backup::time::DateTime::new(2024, 5, 12, 9, 0, 0),
                            None,
                            crate::backup::media::App::Screenshots,
                            "",
                            &opts,
                        );
                        t.push_str(&format!("\n{}\\Screenshot_20240512.png", shot.replace('/', "\\")));
                    }
                    t
                }
                Err(e) => format!("\u{26A0} {}", e),
            }
        };
        m.set_bk_example(example.into());
        self.refresh_backup_place();
        let stale = {
            let st = self.backup_state.borrow();
            st.stage == Stage::Ready && st.plan_key != self.form_key()
        };
        if stale {
            let mut st = self.backup_state.borrow_mut();
            st.stage = Stage::Idle;
            st.status = "The choices changed. Press Preview again.".into();
        }
        self.update_backup_buttons();
    }

    fn form_key(&self) -> String {
        let m = &self.shell.main;
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}",
            m.get_bk_mode(),
            m.get_bk_skip().trim(),
            m.get_bk_skip_hidden(),
            m.get_bk_source().trim(),
            m.get_bk_dest().trim(),
            m.get_bk_pattern().trim(),
            m.get_bk_months(),
            m.get_bk_apps(),
            m.get_bk_undated()
        )
    }

    fn form_plan_options(&self) -> plan::Options {
        let m = &self.shell.main;
        plan::Options {
            layout: m.get_bk_pattern().trim().replace('\\', "/"),
            month_names: month_style(MONTH_STYLES[(m.get_bk_months().max(0) as usize).min(1)].1),
            separate_apps: m.get_bk_apps(),
            undated: undated_of(UNDATED_STYLES[(m.get_bk_undated().max(0) as usize).min(2)].1),
            undated_folder: Config::load(&self.paths.config).map(|c| c.backup_undated_folder).unwrap_or_default(),
            max_year: max_year(),
            local_offset: win::utc_offset_at,
            skip: m.get_bk_skip().trim().to_string(),
            skip_hidden: m.get_bk_skip_hidden(),
            user_dates: Default::default(),
        }
    }

    fn refresh_backup_place(&self) {
        let m = &self.shell.main;
        let place = place_of(&m.get_bk_dest(), &self.drive(), &self.shared.snapshot().crypto);
        let kind = match &place {
            Place::Nothing => 0,
            Place::Vault { on_drive: Some(false), .. } => 2,
            Place::Vault { .. } => 1,
            Place::CloudDrive | Place::Elsewhere => 2,
        };
        let text = place_text(&place, &self.drive()).trim_start_matches(['\u{2714}', '\u{26A0}', ' ']).to_string();
        if m.get_bk_place().as_str() != text {
            m.set_bk_place(text.into());
        }
        m.set_bk_place_kind(kind);
    }

    pub(super) fn choose_backup_folder(&self, for_source: bool) {
        let m = &self.shell.main;
        let current = if for_source { m.get_bk_source() } else { m.get_bk_dest() };
        let start = Path::new(current.as_str()).ancestors().find(|p| p.is_dir()).map(|p| p.to_string_lossy().into_owned());
        let picker = &self.backup.picker;
        if let Some(s) = start {
            let _ = picker.set_default_folder(&s);
        }
        let owner = self.hwnd();
        let chosen = self.dialog(|_| picker.run(Some(nwg::ControlHandle::Hwnd(owner as _))));
        if chosen {
            if let Ok(p) = picker.get_selected_item() {
                let p: slint::SharedString = p.to_string_lossy().as_ref().into();
                if for_source {
                    m.set_bk_source(p);
                } else {
                    m.set_bk_dest(p);
                }
                self.backup_state.borrow_mut().stage = Stage::Idle;
                self.backup_form_changed();
            }
        }
    }

    fn read_backup_form(&self) -> Option<(PathBuf, PathBuf, Place)> {
        let m = &self.shell.main;
        let source = PathBuf::from(m.get_bk_source().trim());
        let dest = PathBuf::from(m.get_bk_dest().trim());
        let opts = self.form_plan_options();
        if let Ok(mut cfg) = Config::load(&self.paths.config) {
            let mode = self.form_mode();
            cfg.backup_mode = mode_name(mode).to_string();
            set_mode_folders(&mut cfg, mode, source.to_string_lossy().into_owned(), dest.to_string_lossy().into_owned());
            cfg.backup_skip = opts.skip.clone();
            cfg.backup_skip_hidden = opts.skip_hidden;
            cfg.backup_layout = opts.layout.clone();
            cfg.backup_month_names = MONTH_STYLES[(m.get_bk_months().max(0) as usize).min(1)].1.to_string();
            cfg.backup_separate_apps = m.get_bk_apps();
            cfg.backup_undated = UNDATED_STYLES[(m.get_bk_undated().max(0) as usize).min(2)].1.to_string();
            cfg.backup_verify = m.get_bk_verify();
            cfg.backup_lock_when_done = m.get_bk_lock_when_done();
            cfg.backup_keep_versions_days = KEEP_DAYS[(m.get_bk_keep_versions().max(0) as usize).min(KEEP_DAYS.len() - 1)];
            let _ = cfg.save(&self.paths.config);
        }
        let photos = self.form_mode() == plan::Mode::Photos;
        let problem = if !source.is_dir() {
            Some("Choose the folder to back up: it doesn't exist.".to_string())
        } else if dest.as_os_str().is_empty() {
            Some("Choose where in your vault the backup goes.".to_string())
        } else if same_or_inside(&dest, &source) {
            Some("The backup can't go inside the folder it backs up. Choose another folder.".to_string())
        } else if same_or_inside(&source, &dest) {
            Some("The folder to back up can't be inside the backup folder. Choose another folder.".to_string())
        } else if photos {
            plan::validate_layout(&opts.layout).err()
        } else {
            None
        };
        if let Some(p) = problem {
            self.dialog(|h| win::info(h, &p));
            return None;
        }
        let place = place_of(&dest.to_string_lossy(), &self.drive(), &self.shared.snapshot().crypto);
        Some((source, dest, place))
    }

    fn space_line(&self, dest: &Path, new_bytes: u64) -> Option<(String, bool)> {
        let snap = self.shared.snapshot();
        let place = place_of(&dest.to_string_lossy(), &self.drive(), &snap.crypto);
        if !uploads_to_cloud(&place) {
            return None;
        }
        let cloud = self.cfg().cloud_name();
        let pending = snap.progress.as_ref().map(|p| p.remaining_bytes.max(0.0) as u64).unwrap_or(0);
        let needed = new_bytes.saturating_add(pending);
        let waiting = if pending >= 1 << 20 {
            format!(" (with {} still waiting to upload)", format::bytes(pending as f64))
        } else {
            String::new()
        };
        let free = snap.about.as_ref().and_then(|a| a.free.or_else(|| a.usage().map(|u| u.2)));
        Some(match free {
            Some(f) if needed as f64 > f => (
                format!(
                    "\u{26A0} Not enough space on {}: this backup needs about {}{}, but only {} is free. Free up space, or back up a smaller folder.",
                    cloud,
                    format::bytes(needed as f64),
                    waiting,
                    format::bytes(f)
                ),
                true,
            ),
            Some(f) => (
                format!(
                    "Space: this backup adds about {} to {}{}; {} is free.",
                    format::bytes(needed as f64),
                    cloud,
                    waiting,
                    format::bytes(f)
                ),
                false,
            ),
            None => (format!("Space: this backup adds about {} to {}{}.", format::bytes(needed as f64), cloud, waiting), false),
        })
    }

    pub(super) fn backup_preview(&self) {
        let Some((source, dest, place)) = self.read_backup_form() else { return };
        let mut opts = self.form_plan_options();
        let encrypted = matches!(place, Place::Vault { .. });
        let mode = self.form_mode();
        if uploads_to_cloud(&place) {
            self.shared.ctl.lock().unwrap().quota_due = true;
        }
        let key = self.form_key();
        {
            let mut st = self.backup_state.borrow_mut();
            st.plan_key = key;
            st.stage = Stage::Scanning;
            st.cancel = Arc::new(AtomicBool::new(false));
            st.dest = dest.clone();
            st.plan = None;
            st.plan_file = None;
            st.report_file = None;
            st.new_bytes = 0;
            st.summary.clear();
            st.status =
                if mode == plan::Mode::Photos { "Reading dates from your pictures..." } else { "Reading the folder..." }.into();
        }
        *self.backup_shared.lock().unwrap() = BackupShared::default();
        log::write(&format!("Backup preview of {} ({})", source.display(), mode_name(mode)));
        let shared = self.backup_shared.clone();
        let cancel = self.backup_state.borrow().cancel.clone();
        let notice = self.shared.notice;
        std::thread::spawn(move || {
            if mode == plan::Mode::Photos {
                opts.user_dates = Arc::new(crate::backup::userdates::UserDates::load(&dest));
            }
            let mut last = Instant::now();
            let mut report = |n| {
                shared.lock().unwrap().scanned = n;
                if last.elapsed() > Duration::from_millis(250) {
                    last = Instant::now();
                    notice.notice();
                }
            };
            let result = match mode {
                plan::Mode::Photos => plan::scan(&source, &opts, &cancel, &mut report),
                plan::Mode::Folder => plan::scan_folder(&source, &opts, &cancel, &mut report),
            };
            let new_bytes = result.as_ref().map(|p| run::bytes_to_add(p, &dest, encrypted)).unwrap_or(0);
            let mut sh = shared.lock().unwrap();
            sh.new_bytes = new_bytes;
            sh.scan_result = Some(result);
            drop(sh);
            notice.notice();
        });
        self.update_backup_buttons();
    }

    pub(super) fn backup_start(self: &Rc<Self>) {
        let Some((_, dest, place)) = self.read_backup_form() else { return };
        let Some(plan) = self.backup_state.borrow().plan.clone() else { return };
        let drive = self.drive();
        let warning = match &place {
            Place::CloudDrive | Place::Elsewhere => Some(place_text(&place, &drive)),
            _ => None,
        };
        let question = format!(
            "{}Back up {} {} ({}) into\r\n{}?\r\n\r\nThe files you back up are only read: nothing is moved or changed.",
            warning.map(|w| format!("{}\r\n\r\n", w)).unwrap_or_default(),
            format::thousands(plan.items.len() as u64),
            if plan.mode == plan::Mode::Photos { "pictures" } else { "files" },
            format::bytes(plan.total_bytes() as f64),
            dest.display()
        );
        let risky = matches!(place, Place::CloudDrive | Place::Elsewhere);
        if !self.dialog(|h| win::ask_yes_no(h, &question, risky, risky)) {
            return;
        }
        let new_bytes = self.backup_state.borrow().new_bytes;
        if let Some((line, true)) = self.space_line(&dest, new_bytes) {
            let ask = format!("{}\r\n\r\nUploads stop when the cloud is full. Start anyway?", line);
            log::write(&line);
            if !self.dialog(|h| win::ask_yes_no(h, &ask, true, true)) {
                return;
            }
        }
        if let Err(e) = std::fs::create_dir_all(&dest) {
            return self.error(&format!("The backup folder could not be created: {}", e));
        }
        let uploads = uploads_to_cloud(&place);
        let cfg = self.cfg();
        let keep_free = config::parse_size(&cfg.cache_min_free_space).unwrap_or(10 << 30);
        let verify = self.shell.main.get_bk_verify();
        let keep_versions_days = KEEP_DAYS[(self.shell.main.get_bk_keep_versions().max(0) as usize).min(KEEP_DAYS.len() - 1)];
        {
            let mut st = self.backup_state.borrow_mut();
            st.stage = Stage::Copying;
            st.cancel = Arc::new(AtomicBool::new(false));
            st.pause = Arc::new(AtomicBool::new(false));
            st.uploads = uploads;
            st.dest = dest.clone();
            st.copy_finished = None;
            st.quiet_ticks = 0;
            st.lock_when_done = self.shell.main.get_bk_lock_when_done();
            st.report_file = None;
            st.status = "Copying...".into();
        }
        {
            let mut sh = self.backup_shared.lock().unwrap();
            sh.progress = None;
            sh.run_result = None;
        }
        log::write(&format!("Backup started: {} files into {} (uploads: {})", plan.items.len(), dest.display(), uploads));
        let (cancel, pause) = {
            let st = self.backup_state.borrow();
            (st.cancel.clone(), st.pause.clone())
        };
        let monitor = self.shared.clone();
        let shared = self.backup_shared.clone();
        let stamp = win::timestamp();
        std::thread::spawn(move || {
            let hooks = Hooks {
                monitor: monitor.clone(),
                shared: shared.clone(),
                dest: dest.clone(),
                uploads,
                keep_free,
                last_notice: Default::default(),
            };
            let report = run::run(&plan, &dest, &run::Options { verify, stamp, keep_versions_days }, &hooks, &cancel, &pause);
            shared.lock().unwrap().run_result = Some(report);
            monitor.notice.notice();
        });
        self.update_backup_buttons();
    }

    pub(super) fn backup_pause(&self) {
        {
            let st = self.backup_state.borrow();
            let paused = !st.pause.load(Ordering::Relaxed);
            st.pause.store(paused, Ordering::Relaxed);
        }
        self.update_backup_buttons();
    }

    pub(super) fn backup_cancel(&self) {
        let stage = self.backup_state.borrow().stage;
        match stage {
            Stage::Scanning | Stage::Copying => {
                let mut st = self.backup_state.borrow_mut();
                st.cancel.store(true, Ordering::Relaxed);
                st.status = "Stopping after the current file...".into();
            }
            Stage::Uploading => {
                let mut st = self.backup_state.borrow_mut();
                st.stage = Stage::Done;
                st.status = "Stopped waiting. The uploads continue in the background.".into();
            }
            _ => {}
        }
        self.update_backup_buttons();
    }

    pub(super) fn open_backup_file(&self, plan: bool) {
        let st = self.backup_state.borrow();
        let file = if plan { st.plan_file.clone() } else { st.report_file.clone() };
        drop(st);
        if let Some(f) = file.filter(|f| f.is_file()) {
            win::shell_open(&PathBuf::from("notepad.exe"), Some(&format!("\"{}\"", f.display())));
        }
    }

    pub(super) fn update_backup_buttons(&self) {
        let st = self.backup_state.borrow();
        let progress = self.backup_shared.lock().unwrap().progress.clone().unwrap_or_default();
        let photos = st.plan.as_ref().map(|p| p.mode == plan::Mode::Photos).unwrap_or(self.form_mode() == plan::Mode::Photos);
        let thousands = |n: usize| format::thousands(n as u64);
        let (headline, detail) = match st.stage {
            Stage::Copying => (
                format!("{} of {} done", thousands(progress.files_done), thousands(progress.files_total)),
                format!(
                    "{} of {}{}",
                    format::bytes(progress.bytes_done as f64),
                    format::bytes(progress.bytes_total as f64),
                    if progress.bytes_per_sec > 0.0 {
                        format!(" · {}", format::speed(progress.bytes_per_sec))
                    } else {
                        String::new()
                    }
                ),
            ),
            Stage::Uploading => ("Uploading the encrypted files".to_string(), st.status.clone()),
            Stage::Done => (st.status.clone(), String::new()),
            _ => (String::new(), String::new()),
        };
        let busy = matches!(st.stage, Stage::Scanning | Stage::Copying | Stage::Uploading);
        let run = shell::BackupRun {
            stage: stage_number(st.stage),
            status: st.status.clone().into(),
            progress: if progress.bytes_total > 0 {
                progress.bytes_done as f32 / progress.bytes_total as f32
            } else if matches!(st.stage, Stage::Uploading | Stage::Done) {
                1.0
            } else {
                0.0
            },
            headline: headline.into(),
            detail: detail.into(),
            current: if st.stage == Stage::Copying { progress.current.replace('/', "\\") } else { String::new() }.into(),
            waiting: if st.stage == Stage::Copying { progress.waiting.clone().unwrap_or_default() } else { String::new() }.into(),
            copied: thousands(progress.copied).into(),
            already: thousands(progress.already_backed_up).into(),
            duplicates: thousands(if photos { progress.duplicates } else { progress.updated }).into(),
            problems: thousands(progress.failed).into(),
            problems_count: progress.failed as i32,
            paused: st.pause.load(Ordering::Relaxed),
            uploads: st.uploads,
            lock_step: st.lock_when_done,
            has_plan: st.plan_file.is_some(),
            has_report: st.report_file.is_some(),
            can_preview: !busy,
            can_start: st.stage == Stage::Ready,
            can_set_dates: st.stage == Stage::Ready && st.plan.as_ref().is_some_and(|p| super::dates_window::has_undated(p)),
            summary: st.summary.clone().into(),
        };
        drop(st);
        if self.shell.main.get_bk_run() != run {
            self.shell.main.set_bk_run(run);
        }
    }

    pub(super) fn tick_backup(self: &Rc<Self>) {
        self.take_thumbnails();
        let stage = self.backup_state.borrow().stage;
        self.state.borrow().mass_quiet.store(matches!(stage, Stage::Copying | Stage::Uploading), Ordering::Relaxed);
        if stage == Stage::Idle || stage == Stage::Done || stage == Stage::Ready {
            if self.shell.main.get_page() == 2 {
                self.refresh_backup_place();
            }
            return;
        }
        match stage {
            Stage::Scanning => {
                let (scanned, result, new_bytes) = {
                    let mut sh = self.backup_shared.lock().unwrap();
                    (sh.scanned, sh.scan_result.take(), sh.new_bytes)
                };
                match result {
                    None => {
                        self.backup_state.borrow_mut().status =
                            format!("Reading: {} files so far...", format::thousands(scanned as u64));
                    }
                    Some(Ok(plan)) => {
                        let dest = self.backup_state.borrow().dest.clone();
                        let mut summary = plan.summary(&dest);
                        if let Some((line, _)) = self.space_line(&dest, new_bytes) {
                            summary.push_str(&format!("\r\n{}\r\n", line));
                        }
                        let plan_file = self.paths.data_dir.join("backup-plan.txt");
                        let _ = std::fs::write(&plan_file, plan.details());
                        let ready = !plan.items.is_empty();
                        let mut st = self.backup_state.borrow_mut();
                        st.status = if ready {
                            "Preview ready. Check it, then press Start backup."
                        } else {
                            "Nothing to back up was found in that folder."
                        }
                        .into();
                        st.summary = summary.replace("\r\n", "\n");
                        st.plan_file = Some(plan_file);
                        st.plan = Some(Arc::new(plan));
                        st.new_bytes = new_bytes;
                        st.stage = if ready { Stage::Ready } else { Stage::Idle };
                    }
                    Some(Err(e)) => {
                        let mut st = self.backup_state.borrow_mut();
                        st.summary = e;
                        st.status = "The preview could not be made.".into();
                        st.stage = Stage::Idle;
                    }
                }
            }
            Stage::Copying => {
                let result = self.backup_shared.lock().unwrap().run_result.take();
                if let Some(report) = result {
                    self.backup_copy_finished(report);
                }
            }
            Stage::Uploading => {
                let snap = self.shared.snapshot();
                let (finished, uploads) = {
                    let st = self.backup_state.borrow();
                    (st.copy_finished, st.uploads)
                };
                let settle = Duration::from_secs(15);
                let pending = if snap.rc_ok { snap.stats.as_ref().and_then(|s| s.pending()) } else { None };
                let line = match (&snap.progress, pending) {
                    (Some(p), Some(n)) if n > 0 => {
                        let mut line = format!("{} left", format::files(n));
                        if p.remaining_bytes > 0.0 {
                            line.push_str(&format!(", {}", format::bytes(p.remaining_bytes)));
                        }
                        if let Some(eta) = p.eta_secs {
                            line.push_str(&format!(", {}", format::duration(eta)));
                        }
                        line
                    }
                    _ => "Waiting for the last uploads to finish...".to_string(),
                };
                self.backup_state.borrow_mut().status = line;
                let quiet = pending == Some(0) && finished.map(|t| t.elapsed() > settle).unwrap_or(true);
                let ticks = {
                    let mut st = self.backup_state.borrow_mut();
                    st.quiet_ticks = if quiet { st.quiet_ticks + 1 } else { 0 };
                    st.quiet_ticks
                };
                if !uploads || ticks >= 3 {
                    self.backup_all_done();
                }
            }
            _ => {}
        }
        self.update_backup_buttons();
    }

    fn backup_copy_finished(self: &Rc<Self>, report: run::Report) {
        let p = &report.progress;
        log::write(&format!(
            "Backup copy finished: {} copied, {} updated, {} already there, {} duplicates, {} failed, cancelled: {}",
            p.copied, p.updated, p.already_backed_up, p.duplicates, p.failed, report.cancelled
        ));
        let uploads = {
            let mut st = self.backup_state.borrow_mut();
            st.report_file = report.report_file.clone();
            st.versions_removed = report.versions_removed;
            st.copy_finished = Some(Instant::now());
            st.uploads && !report.cancelled
        };
        if report.cancelled {
            let entry = self.history_entry(true);
            super::shell::record_backup(&self.paths, "", entry);
            let mut st = self.backup_state.borrow_mut();
            st.status = "Stopped. Finished files are kept; start the backup again to continue.".into();
            st.stage = Stage::Done;
        } else if uploads {
            let mut st = self.backup_state.borrow_mut();
            st.status = "Copied. Uploading the encrypted files...".into();
            st.stage = Stage::Uploading;
        } else {
            self.backup_all_done();
        }
    }

    fn history_entry(&self, stopped: bool) -> super::health::HistoryEntry {
        let st = self.backup_state.borrow();
        let shared = self.backup_shared.lock().unwrap();
        let p = shared.progress.as_ref();
        super::health::HistoryEntry {
            when: win::timestamp(),
            mode: mode_name(st.mode).into(),
            source: st.plan.as_ref().map(|p| p.source.display().to_string()).unwrap_or_default(),
            dest: st.dest.display().to_string(),
            copied: p.map(|p| p.copied).unwrap_or(0),
            updated: p.map(|p| p.updated).unwrap_or(0),
            moved: p.map(|p| p.moved).unwrap_or(0),
            failed: p.map(|p| p.failed).unwrap_or(0),
            report: st.report_file.as_ref().map(|f| f.display().to_string()).unwrap_or_default(),
            stopped,
            versions_removed: st.versions_removed,
        }
    }

    fn backup_all_done(self: &Rc<Self>) {
        let (lock, uploads) = {
            let mut st = self.backup_state.borrow_mut();
            st.stage = Stage::Done;
            (st.lock_when_done, st.uploads)
        };
        let failed = self.backup_shared.lock().unwrap().progress.as_ref().map(|p| p.failed).unwrap_or(0);
        let copied = self.backup_shared.lock().unwrap().progress.as_ref().map(|p| p.copied + p.updated).unwrap_or(0);
        let text = if failed > 0 {
            format!("Backup finished with {} problem(s). See the report.", failed)
        } else if uploads {
            format!("Backup finished: {} new or changed file(s), all encrypted and uploaded.", format::thousands(copied as u64))
        } else {
            format!("Backup finished: {} new or changed file(s) copied.", format::thousands(copied as u64))
        };
        self.backup_state.borrow_mut().status = text.clone();
        log::write(&text);
        super::shell::record_backup(&self.paths, &text, self.history_entry(false));
        self.balloon_click(if failed > 0 { Level::Warning } else { Level::Info }, &text, super::Click::Backup);
        if lock && failed == 0 {
            self.begin_lock(AfterLock::Nothing, true);
        }
        self.update_backup_buttons();
    }
}

pub fn backup_cli(args: &[String]) -> i32 {
    let paths = Paths::current();
    let _ = std::fs::create_dir_all(&paths.data_dir);
    log::init(paths.app_log.clone());
    let pos: Vec<&String> = args.iter().filter(|a| !a.starts_with("--") && !a.starts_with('/')).collect();
    let (Some(source), Some(dest)) = (pos.first(), pos.get(1)) else {
        log::write("--backup needs a folder to back up and a destination folder");
        return 2;
    };
    let cfg = Config::load(&paths.config).unwrap_or_default();
    let mut opts = plan_options(&cfg);
    let mode = if args.iter().any(|a| a == "--folder") {
        plan::Mode::Folder
    } else if args.iter().any(|a| a == "--photos") {
        plan::Mode::Photos
    } else {
        mode_of(&cfg.backup_mode)
    };
    let (source, dest) = (PathBuf::from(source.as_str()), PathBuf::from(dest.as_str()));
    if same_or_inside(&dest, &source) || same_or_inside(&source, &dest) {
        log::write("--backup: the folder and the backup can't be inside each other");
        return 2;
    }
    log::write(&format!("Backup from the command line ({}): {} -> {}", mode_name(mode), source.display(), dest.display()));
    let never = AtomicBool::new(false);
    if mode == plan::Mode::Photos {
        opts.user_dates = Arc::new(crate::backup::userdates::UserDates::load(&dest));
    }
    let scanned = match mode {
        plan::Mode::Photos => plan::scan(&source, &opts, &never, &mut |_| {}),
        plan::Mode::Folder => plan::scan_folder(&source, &opts, &never, &mut |_| {}),
    };
    let plan = match scanned {
        Ok(p) => p,
        Err(e) => {
            log::write(&format!("Backup failed: {}", e));
            return 1;
        }
    };
    let _ = std::fs::create_dir_all(&dest);
    let marker = paths.data_dir.join(BACKUP_MARKER);
    let _ = std::fs::write(&marker, std::process::id().to_string());
    let rep = run::run(
        &plan,
        &dest,
        &run::Options { verify: cfg.backup_verify, stamp: win::timestamp(), keep_versions_days: cfg.backup_keep_versions_days },
        &run::NoHooks,
        &never,
        &never,
    );
    let _ = std::fs::remove_file(&marker);
    let p = &rep.progress;
    log::write(&format!(
        "Backup finished: {} copied, {} already there, {} duplicates, {} failed, {} updated, {} moved; report: {}",
        p.copied,
        p.already_backed_up,
        p.duplicates,
        p.failed,
        p.updated,
        p.moved,
        rep.report_file.as_ref().map(|f| f.display().to_string()).unwrap_or_default()
    ));
    super::shell::record_backup(
        &paths,
        &format!(
            "{} new or changed file(s) backed up{}",
            p.copied + p.updated,
            if p.failed > 0 { ", with problems" } else { "" }
        ),
        super::health::HistoryEntry {
            when: win::timestamp(),
            mode: mode_name(mode).into(),
            source: source.display().to_string(),
            dest: dest.display().to_string(),
            copied: p.copied,
            updated: p.updated,
            moved: p.moved,
            failed: p.failed,
            report: rep.report_file.as_ref().map(|f| f.display().to_string()).unwrap_or_default(),
            stopped: false,
            versions_removed: rep.versions_removed,
        },
    );
    if p.failed == 0 {
        0
    } else {
        1
    }
}
