use native_windows_gui as nwg;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use std::os::windows::process::CommandExt;
use windows_sys::Win32::Foundation::HWND;

use crate::config::{self, Config};
use crate::cryptomator::LockOutcome;
use crate::engine::{DiskWatch, Effect, Engine, Icon, Level, Observation, Phase, QuotaWatch};
use crate::format;
use crate::install;
use crate::log;
use crate::monitor::{self, Control, Msg, Shared, Snapshot};
use crate::paths::{self, Paths};
use crate::rclone::{self, Rc as RcClient};
use crate::win::{self, Answer};

#[path = "autobackup.rs"]
mod autobackup;
#[path = "backup_window.rs"]
mod backup_window;
#[path = "backupcheck.rs"]
mod backupcheck;
pub use backup_window::backup_cli;
use backup_window::{BackupShared, BackupState, BackupUi};
#[path = "clouds.rs"]
mod clouds;
#[path = "dates_window.rs"]
mod dates_window;
#[path = "drive.rs"]
mod drive;
#[path = "exiting.rs"]
mod exiting;
#[path = "guardwatch.rs"]
mod guardwatch;
#[path = "health.rs"]
mod health;
#[path = "movepc.rs"]
mod movepc;
#[path = "offlinefolders.rs"]
mod offlinefolders;
#[path = "pages.rs"]
mod pages;
#[path = "pause.rs"]
mod pause;
#[path = "rcsetup.rs"]
mod rcsetup;
#[path = "restorepage.rs"]
mod restorepage;
#[path = "status.rs"]
mod status;
#[path = "system.rs"]
mod system;
#[path = "update.rs"]
mod update;
#[path = "wizard.rs"]
mod wizard;
use pause::Pause;
#[path = "shell.rs"]
mod shell;
use dates_window::DatesState;
use shell::{Shell, ShellView};

const WM_QUERYENDSESSION: u32 = 0x0011;
const WM_ENDSESSION: u32 = 0x0016;
const WM_HOTKEY: u32 = 0x0312;
const HOTKEY_ID: i32 = 1;
const SPEED_PRESETS: [(&str, &str); 6] = [
    ("Use setting (default)", ""),
    ("No limit", "off"),
    ("1 MB/s", "1M:off"),
    ("2 MB/s", "2M:off"),
    ("5 MB/s", "5M:off"),
    ("10 MB/s", "10M:off"),
];

#[derive(Default)]
struct Icons {
    small: Vec<nwg::Icon>,
    large: Vec<nwg::Icon>,
    app: nwg::Icon,
}

fn icon_index(i: Icon) -> usize {
    match i {
        Icon::Stopped => 0,
        Icon::Busy => 1,
        Icon::Ok => 2,
        Icon::Uploading => 3,
        Icon::Error => 4,
    }
}

#[derive(Default)]
struct MainUi {
    window: nwg::Window,
    tray: nwg::TrayNotification,
    notice: nwg::Notice,
    timer: nwg::AnimationTimer,

    menu: nwg::Menu,
    mi_open_app: nwg::MenuItem,
    mi_status: nwg::MenuItem,
    mi_start: nwg::MenuItem,
    mi_stop: nwg::MenuItem,
    mi_cancel_stop: nwg::MenuItem,
    mi_drive: nwg::MenuItem,
    mi_cryptomator: nwg::MenuItem,
    mi_lock: nwg::MenuItem,
    mi_queue: nwg::MenuItem,
    mi_backup: nwg::MenuItem,
    speed_menu: nwg::Menu,
    speed_items: Vec<nwg::MenuItem>,
    mi_details: nwg::MenuItem,
    mi_dupes: nwg::MenuItem,
    mi_log: nwg::MenuItem,
    mi_settings: nwg::MenuItem,
    mi_rclone_setup: nwg::MenuItem,
    mi_protect: nwg::MenuItem,
    mi_startup: nwg::MenuItem,
    mi_exit: nwg::MenuItem,
    separators: Vec<nwg::MenuSeparator>,
}

fn check_get(c: &Config, key: &str) -> bool {
    match key {
        "AutoMountOnStart" => c.auto_mount_on_start,
        "WarmUpOnMount" => c.warm_up_on_mount,
        "KeepAwakeWhileUploading" => c.keep_awake_while_uploading,
        "BlockShutdownWhileUploading" => c.block_shutdown_while_uploading,
        "AutoRestart" => c.auto_restart,
        "CheckRcloneUpdates" => c.check_rclone_updates,
        "CheckAppUpdates" => c.check_app_updates,
        "MonthlyDuplicateCheck" => c.monthly_duplicate_check,
        "LockVaultsOnExit" => c.lock_vaults_on_exit,
        "LockVaultsOnStop" => c.lock_vaults_on_stop,
        "ForceCloseCryptomator" => c.force_close_cryptomator,
        "StartCryptomatorAfterMount" => c.start_cryptomator_after_mount,
        "JumpList" => c.jump_list,
        "ModernNotifications" => c.modern_notifications,
        "MassChangeGuard" => c.mass_change_guard,
        "PauseOnMetered" => c.pause_on_metered,
        "PauseOnBatterySaver" => c.pause_on_battery_saver,
        _ => false,
    }
}

fn check_set(c: &mut Config, key: &str, v: bool) {
    match key {
        "AutoMountOnStart" => c.auto_mount_on_start = v,
        "WarmUpOnMount" => c.warm_up_on_mount = v,
        "KeepAwakeWhileUploading" => c.keep_awake_while_uploading = v,
        "BlockShutdownWhileUploading" => c.block_shutdown_while_uploading = v,
        "AutoRestart" => c.auto_restart = v,
        "CheckRcloneUpdates" => c.check_rclone_updates = v,
        "CheckAppUpdates" => c.check_app_updates = v,
        "MonthlyDuplicateCheck" => c.monthly_duplicate_check = v,
        "LockVaultsOnExit" => c.lock_vaults_on_exit = v,
        "LockVaultsOnStop" => c.lock_vaults_on_stop = v,
        "ForceCloseCryptomator" => c.force_close_cryptomator = v,
        "StartCryptomatorAfterMount" => c.start_cryptomator_after_mount = v,
        "JumpList" => c.jump_list = v,
        "ModernNotifications" => c.modern_notifications = v,
        "MassChangeGuard" => c.mass_change_guard = v,
        "PauseOnMetered" => c.pause_on_metered = v,
        "PauseOnBatterySaver" => c.pause_on_battery_saver = v,
        _ => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Click {
    Window,
    Queue,
    Duplicates,
    Backup,
    Drive,
    Guard,
    BackupNow,
}

impl Click {
    fn toast(self) -> (&'static str, &'static [(&'static str, &'static str)]) {
        match self {
            Click::Window => ("open", &[]),
            Click::Queue => ("queue", &[("Show uploads", "queue"), ("Retry now", "retry")]),
            Click::Duplicates => ("duplicates", &[("Show the names", "duplicates")]),
            Click::Backup => ("history", &[("Open report", "report"), ("Lock vaults", "lock")]),
            Click::Drive => ("open", &[("Open drive", "open-drive")]),
            Click::Guard => ("open", &[("Resume uploads", "mass-resume"), ("Open drive", "open-drive")]),
            Click::BackupNow => ("backup", &[("Back up now", "backup")]),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum AfterLock {
    Nothing,
    Stop { then_exit: bool },
    Exit { stop_drive: bool },
}

struct State {
    config: Config,
    engine: Engine,
    quota: QuotaWatch,
    disk: DiskWatch,
    login_warned: bool,
    rclone: Option<win::Process>,
    rc: Option<RcClient>,
    rc_pass: String,
    log_offset: u64,
    speed_override: Option<String>,
    balloon_click: Click,
    keep_awake: bool,
    block_reason: Option<String>,
    after_lock: Option<AfterLock>,
    locking: bool,
    warm_up_stop: Option<Arc<AtomicBool>>,
    hid_hint_shown: bool,
    idle_tip_shown: bool,
    last_icon: Option<Icon>,
    last_tip: String,
    config_pass: Option<String>,
    exiting: bool,
    activity: std::collections::VecDeque<(String, String)>,
    kits: std::collections::HashMap<String, String>,
    toasts: std::collections::VecDeque<windows::UI::Notifications::ToastNotification>,
    toasts_on: bool,
    mass_gen: Arc<std::sync::atomic::AtomicU64>,
    mass_quiet: Arc<AtomicBool>,
    mass_alert: Option<usize>,
    exit_waits_for_backup: bool,
    mount_when_online: Option<(Instant, bool)>,
    check_running: Option<Arc<AtomicBool>>,
    check_considered: Option<Instant>,
    offline_running: Option<Arc<AtomicBool>>,
    offline_considered: Option<Instant>,
    applied_pause: Option<Pause>,
    auto_backup: autobackup::AutoBackup,
    pause_override: Option<Pause>,
    update: update::Update,
    installing: bool,
}

pub struct App {
    ui: MainUi,
    backup: BackupUi,
    backup_state: RefCell<BackupState>,
    backup_shared: Arc<Mutex<BackupShared>>,
    dates_state: RefCell<DatesState>,
    restore_state: RefCell<restorepage::RestoreState>,
    move_state: RefCell<movepc::MoveState>,
    shell: Shell,
    icons: Icons,
    paths: Paths,
    shared: Arc<Shared>,
    state: RefCell<State>,
    modal: Cell<u32>,
    handlers: RefCell<Vec<nwg::EventHandler>>,
    raw_handler: RefCell<Option<nwg::RawEventHandler>>,
    badged: RefCell<Option<(char, Vec<nwg::Icon>)>>,
}

pub fn run(background: bool, task: win::Task) -> i32 {
    let paths = Paths::current();
    let _ = std::fs::create_dir_all(&paths.data_dir);
    log::init(paths.app_log.clone());
    std::panic::set_hook(Box::new(|info| log::write(&format!("CRASH: {}", info))));

    let Some(_instance) = win::InstanceLock::acquire() else {
        if task != win::Task::Show || !background {
            win::signal(&task.event());
        }
        return 0;
    };
    if task == win::Task::Exit {
        return 0;
    }

    win::shut_down_before_other_apps();
    let clean_exit = crate::guard::start(&paths);
    let mut fresh = !paths.config.exists();
    let kept = paths.data_dir.join("config-backup.json");
    if fresh && !paths.portable && paths.profile.is_none() && kept.is_file() && std::fs::copy(&kept, &paths.config).is_ok() {
        log::write("Restored the settings saved when Mountwise was uninstalled");
        fresh = false;
    }
    let config = match Config::load(&paths.config) {
        Ok(c) => c,
        Err(e) => {
            win::error(
                std::ptr::null_mut(),
                &format!("config.json could not be read:\n\n{}\n\nFix or delete the file, then start the app again.", e),
            );
            return 1;
        }
    };
    let config = if fresh && paths.portable { Config::portable_default() } else { config };
    if fresh {
        let _ = config.save(&paths.config);
    }

    if let Err(e) = shell::select_backend() {
        win::error(std::ptr::null_mut(), &format!("The user interface could not start: {}", e));
        return 1;
    }
    if let Err(e) = nwg::init() {
        win::error(std::ptr::null_mut(), &format!("The user interface could not start: {}", e));
        return 1;
    }
    let title = match &paths.profile {
        Some(_) => format!("Mountwise - {}", config.volume_name),
        None if paths.portable => "Mountwise (portable)".to_string(),
        None => "Mountwise".to_string(),
    };
    let shell = match Shell::new(&title) {
        Ok(s) => s,
        Err(e) => {
            win::error(std::ptr::null_mut(), &format!("The user interface could not start: {}", e));
            return 1;
        }
    };
    let app = match App::build(paths, config, shell) {
        Ok(a) => a,
        Err(e) => {
            win::error(std::ptr::null_mut(), &format!("The user interface could not start: {}", e));
            return 1;
        }
    };
    app.wire_shell();
    app.wire_pages();
    app.wire_health();
    app.wire_wizard();
    app.wire_clouds();
    app.wire_restore();
    app.wire_move();
    app.wire_offline();
    {
        let app = app.clone();
        slint::Timer::single_shot(Duration::from_millis(50), move || {
            app.start(background);
            if task != win::Task::Show {
                let app = app.clone();
                slint::Timer::single_shot(Duration::from_millis(1500), move || app.run_task(task));
            }
        });
    }
    let _ = slint::run_event_loop_until_quit();
    app.cleanup();
    if let Some(e) = &clean_exit {
        win::set_event(e);
    }
    if let Some(update) = app.pending_update() {
        drop(_instance);
        if app.paths.portable {
            update::replace_exe_after_exit(&update, &app.paths.exe, &app.paths.data_dir);
        } else {
            update::run_setup_after_exit(&update);
        }
    }
    0
}

impl App {
    fn build(paths: Paths, config: Config, shell: Shell) -> Result<Rc<App>, nwg::NwgError> {
        let mut ui = MainUi::default();
        let mut icons = Icons::default();
        let embed = nwg::EmbedResource::load(None)?;
        let small = win::small_icon_size();
        let large = win::large_icon_size();
        for id in 101..=105 {
            icons.small.push(embed.icon(id, Some((small, small))).unwrap_or_default());
            icons.large.push(embed.icon(id, Some((large, large))).unwrap_or_default());
        }
        icons.app = embed.icon(1, None).unwrap_or_default();

        let mut global = nwg::Font::default();
        nwg::Font::builder().family("Segoe UI").size(16).build(&mut global)?;
        nwg::Font::set_global_default(Some(global));

        let title = if paths.portable { "Mountwise (portable)" } else { "Mountwise" };
        nwg::Window::builder()
            .flags(nwg::WindowFlags::WINDOW | nwg::WindowFlags::MINIMIZE_BOX)
            .size((470, 500))
            .position(window_position(470, 500))
            .title(title)
            .icon(Some(&icons.app))
            .build(&mut ui.window)?;
        let w = &ui.window;

        nwg::TrayNotification::builder().parent(w).icon(Some(&icons.small[0])).tip(Some("Mountwise")).build(&mut ui.tray)?;
        nwg::Notice::builder().parent(w).build(&mut ui.notice)?;
        nwg::AnimationTimer::builder().parent(w).interval(Duration::from_millis(1000)).active(true).build(&mut ui.timer)?;

        nwg::Menu::builder().popup(true).parent(w).build(&mut ui.menu)?;
        let m = &ui.menu;
        let item = |text: &str, out: &mut nwg::MenuItem| nwg::MenuItem::builder().text(text).parent(m).build(out);
        let mut seps: Vec<nwg::MenuSeparator> = Vec::new();
        let mut sep = || -> Result<(), nwg::NwgError> {
            let mut s = nwg::MenuSeparator::default();
            nwg::MenuSeparator::builder().parent(m).build(&mut s)?;
            seps.push(s);
            Ok(())
        };
        item("Open Mountwise", &mut ui.mi_open_app)?;
        sep()?;
        nwg::MenuItem::builder().text("Stopped").disabled(true).parent(m).build(&mut ui.mi_status)?;
        sep()?;
        item("Start (mount)", &mut ui.mi_start)?;
        item("Stop (unmount safely)", &mut ui.mi_stop)?;
        item("Cancel queued stop", &mut ui.mi_cancel_stop)?;
        item("Open drive", &mut ui.mi_drive)?;
        sep()?;
        item("Open Cryptomator", &mut ui.mi_cryptomator)?;
        item("Lock all Cryptomator vaults", &mut ui.mi_lock)?;
        sep()?;
        item("Backup...", &mut ui.mi_backup)?;
        item("Upload queue...", &mut ui.mi_queue)?;
        nwg::Menu::builder().text("Upload speed limit").parent(m).build(&mut ui.speed_menu)?;
        for (i, (name, _)) in SPEED_PRESETS.iter().enumerate() {
            let mut it = nwg::MenuItem::default();
            nwg::MenuItem::builder().text(name).check(i == 0).parent(&ui.speed_menu).build(&mut it)?;
            ui.speed_items.push(it);
        }
        item("Status details...", &mut ui.mi_details)?;
        item("Check Drive for duplicate names...", &mut ui.mi_dupes)?;
        item("Open rclone log", &mut ui.mi_log)?;
        item("Settings...", &mut ui.mi_settings)?;
        item("Set up rclone remotes...", &mut ui.mi_rclone_setup)?;
        item("Password for the rclone setup...", &mut ui.mi_protect)?;
        sep()?;
        nwg::MenuItem::builder()
            .text("Start at sign-in")
            .check(install::startup_link().exists())
            .parent(m)
            .build(&mut ui.mi_startup)?;
        sep()?;
        item("Exit", &mut ui.mi_exit)?;
        ui.separators = seps;

        let backup = backup_window::build()?;

        let shared = Arc::new(Shared {
            snap: Mutex::new(Snapshot::default()),
            ctl: Mutex::new(Control::default()),
            inbox: Mutex::new(Vec::new()),
            notice: ui.notice.sender(),
            latest_file: paths.data_dir.join("rclone-latest.txt"),
            latest_app_file: paths.data_dir.join("mountwise-latest.txt"),
            duplicate_check_file: paths.data_dir.join("last-duplicate-check.txt"),
        });
        let rc_pass = paths::rc_password(&paths.rc_pass);
        let now = Instant::now();
        let mut engine = Engine::new(now);
        engine.auto_restart = config.auto_restart;
        let state = State {
            config,
            engine,
            quota: QuotaWatch::default(),
            disk: DiskWatch::default(),
            login_warned: false,
            rclone: None,
            rc: None,
            rc_pass,
            log_offset: 0,
            speed_override: None,
            balloon_click: Click::Window,
            keep_awake: false,
            block_reason: None,
            after_lock: None,
            locking: false,
            warm_up_stop: None,
            hid_hint_shown: false,
            idle_tip_shown: false,
            last_icon: None,
            last_tip: String::new(),
            config_pass: None,
            exiting: false,
            activity: Default::default(),
            kits: pages::load_kits(&paths),
            toasts: Default::default(),
            toasts_on: false,
            mass_gen: Default::default(),
            mass_quiet: Default::default(),
            mass_alert: None,
            exit_waits_for_backup: false,
            mount_when_online: None,
            check_running: None,
            check_considered: Some(Instant::now()),
            offline_running: None,
            offline_considered: Some(Instant::now()),
            applied_pause: None,
            auto_backup: Default::default(),
            pause_override: None,
            update: Default::default(),
            installing: false,
        };

        let app = Rc::new(App {
            ui,
            backup,
            backup_state: RefCell::new(BackupState::default()),
            backup_shared: Arc::new(Mutex::new(BackupShared::default())),
            dates_state: RefCell::new(DatesState::default()),
            restore_state: RefCell::new(Default::default()),
            move_state: RefCell::new(Default::default()),
            shell,
            icons,
            paths,
            shared,
            state: RefCell::new(state),
            modal: Cell::new(0),
            handlers: RefCell::new(Vec::new()),
            raw_handler: RefCell::new(None),
            badged: RefCell::new(None),
        });

        {
            let handle = app.ui.window.handle;
            let weak = Rc::downgrade(&app);
            let h = nwg::full_bind_event_handler(&handle, move |evt, data, handle| {
                if let Some(app) = weak.upgrade() {
                    app.on_event(evt, &data, handle);
                }
            });
            app.handlers.borrow_mut().push(h);
        }
        let weak = Rc::downgrade(&app);
        let raw = nwg::bind_raw_event_handler(&app.ui.window.handle, 0x10000, move |_h, msg, w, _l| {
            if msg == WM_HOTKEY && w as i32 == HOTKEY_ID {
                if let Some(app) = weak.upgrade() {
                    if app.modal.get() == 0 {
                        app.toggle_flyout();
                    }
                }
                return Some(0);
            }
            if msg == WM_ENDSESSION && w != 0 {
                if let Some(app) = weak.upgrade() {
                    app.on_session_end();
                }
                return Some(0);
            }
            if msg == WM_QUERYENDSESSION {
                if let Some(app) = weak.upgrade() {
                    if app.should_block_shutdown() {
                        log::write("Windows is shutting down while uploads are pending; asked it to wait");
                        return Some(0);
                    }
                }
            }
            None
        })?;
        *app.raw_handler.borrow_mut() = Some(raw);
        Ok(app)
    }

    fn start(self: &Rc<Self>, background: bool) {
        self.restore_pause();
        let cfg = self.cfg();
        log::write(&format!(
            "Started Mountwise {}{}",
            env!("CARGO_PKG_VERSION"),
            if self.paths.portable { " (portable)" } else { "" }
        ));
        if self.paths.profile.is_none() {
            if let Err(e) = self.register_hotkey(&cfg.tray_hotkey) {
                log::write(&e);
            }
            if cfg.jump_list {
                self.update_jump_list(true);
            }
        }
        if cfg.modern_notifications {
            self.set_toasts(true);
        }
        self.update_tray_badge();
        let version_file = self.paths.data_dir.join("version.txt");
        let last = std::fs::read_to_string(&version_file).unwrap_or_default();
        if last.trim() != env!("CARGO_PKG_VERSION") {
            let _ = std::fs::write(&version_file, env!("CARGO_PKG_VERSION"));
            if !last.trim().is_empty() {
                self.balloon(Level::Info, &format!("Mountwise was updated to {}.", env!("CARGO_PKG_VERSION")), false);
            }
        }
        {
            let mut ctl = self.shared.ctl.lock().unwrap();
            ctl.drive = cfg.drive().unwrap_or_default();
            ctl.remote_name = cfg.remote_name();
            ctl.rclone_exe = find_rclone(&cfg, &self.paths.dir);
            ctl.rclone_env = cfg.rclone_env(&self.paths.dir);
            ctl.cache_dir = Some(cfg.cache_dir_path(&self.paths.dir));
            ctl.check_updates = cfg.check_rclone_updates;
            ctl.check_app_updates = cfg.check_app_updates;
            ctl.monthly_duplicate_check = cfg.monthly_duplicate_check;
            ctl.version_due = true;
        }
        monitor::start(self.shared.clone());

        self.refresh_ui();
        if !background {
            self.show_window();
        }
        let attached = self.try_attach();
        if !attached && self.needs_wizard() {
            self.show_wizard();
        } else if !attached && cfg.auto_mount_on_start {
            self.state.borrow_mut().mount_when_online = Some((Instant::now(), false));
        }
        self.launch_profiles();
        self.refresh_ui();
    }

    fn cleanup(&self) {
        win::unregister_hotkey(self.host_hwnd(), HOTKEY_ID);
        win::keep_awake(false);
        win::set_shutdown_reason(self.host_hwnd(), None);
        if let Some(h) = self.raw_handler.borrow_mut().take() {
            let _ = nwg::unbind_raw_event_handler(&h);
        }
        for h in self.handlers.borrow_mut().drain(..) {
            nwg::unbind_event_handler(&h);
        }
    }

    fn host_hwnd(&self) -> HWND {
        self.ui.window.handle.hwnd().map(|h| h as HWND).unwrap_or(std::ptr::null_mut())
    }

    fn hwnd(&self) -> HWND {
        self.shell.main_hwnd().unwrap_or_else(|| self.host_hwnd())
    }

    fn cfg(&self) -> Config {
        self.state.borrow().config.clone()
    }

    fn phase(&self) -> Phase {
        self.state.borrow().engine.phase
    }

    fn drive(&self) -> String {
        self.state.borrow().config.drive().unwrap_or_else(|_| "G:".into())
    }

    fn dialog<R>(&self, f: impl FnOnce(HWND) -> R) -> R {
        self.modal.set(self.modal.get() + 1);
        let r = f(self.hwnd());
        self.modal.set(self.modal.get() - 1);
        r
    }

    fn error(&self, text: &str) {
        log::write(&format!("ERROR: {}", text));
        self.dialog(|h| win::error(h, text));
    }

    fn balloon(&self, level: Level, text: &str, opens_queue: bool) {
        self.balloon_click(level, text, if opens_queue { Click::Queue } else { Click::Window });
    }

    fn balloon_click(&self, level: Level, text: &str, click: Click) {
        self.note_activity(text);
        self.state.borrow_mut().balloon_click = click;
        if self.state.borrow().toasts_on {
            let (launch, buttons) = click.toast();
            let shared = self.shared.clone();
            match crate::toast::show(text, launch, buttons, move |id| shared.post(Msg::ToastAction(id))) {
                Ok(t) => {
                    let mut st = self.state.borrow_mut();
                    st.toasts.push_back(t);
                    while st.toasts.len() > 10 {
                        st.toasts.pop_front();
                    }
                    return;
                }
                Err(e) => {
                    log::write(&format!("Windows notification failed, using the tray balloon instead: {}", e));
                    self.state.borrow_mut().toasts_on = false;
                }
            }
        }
        let flags = match level {
            Level::Info => nwg::TrayNotificationFlags::INFO_ICON,
            Level::Warning => nwg::TrayNotificationFlags::WARNING_ICON,
            Level::Error => nwg::TrayNotificationFlags::ERROR_ICON,
        };
        self.ui.tray.show(text, Some("Mountwise"), Some(flags | nwg::TrayNotificationFlags::SILENT), None);
    }

    fn set_polling(&self, rc: Option<RcClient>, active: bool) {
        let mut ctl = self.shared.ctl.lock().unwrap();
        ctl.rc = rc;
        ctl.active = active;
        if active {
            ctl.quota_due = true;
        }
    }

    fn show_window(&self) {
        self.show_main();
    }

    fn should_block_shutdown(&self) -> bool {
        match self.state.try_borrow() {
            Ok(st) => st.config.block_shutdown_while_uploading && st.engine.uploading(),
            Err(_) => false,
        }
    }

    fn on_event(self: &Rc<Self>, evt: nwg::Event, data: &nwg::EventData, handle: nwg::ControlHandle) {
        use nwg::Event as E;
        let ui = &self.ui;
        match evt {
            E::OnTimerTick if handle == ui.timer.handle => self.tick(),
            E::OnNotice if handle == ui.notice.handle => self.tick(),
            E::OnMousePress(nwg::MousePressEvent::MousePressLeftUp) if handle == ui.tray.handle => self.toggle_flyout(),
            E::OnContextMenu if handle == ui.tray.handle => self.show_menu(),
            E::OnTrayNotificationUserClose if handle == ui.tray.handle => {
                let click = self.state.borrow().balloon_click;
                match click {
                    Click::Queue => self.show_queue(),
                    Click::Duplicates => self.check_duplicates(),
                    Click::Backup => self.show_history(),
                    Click::BackupNow => self.show_backup(),
                    Click::Window | Click::Drive | Click::Guard => self.show_window(),
                }
            }
            E::OnWindowClose => {
                if let nwg::EventData::OnWindowClose(close) = data {
                    if handle == ui.window.handle && self.state.borrow().exiting {
                        return;
                    }
                    close.close(false);
                }
                if handle == ui.window.handle {
                    ui.window.set_visible(false);
                    let first = !std::mem::replace(&mut self.state.borrow_mut().hid_hint_shown, true);
                    if first {
                        self.balloon(
                            Level::Info,
                            "Still running in the tray. Right-click the cloud icon and choose Exit to quit.",
                            false,
                        );
                    }
                }
            }
            E::OnMenuItemSelected if self.modal.get() == 0 => self.on_menu(handle),
            _ => {}
        }
    }

    fn on_menu(self: &Rc<Self>, h: nwg::ControlHandle) {
        let ui = &self.ui;
        if h == ui.mi_open_app.handle {
            self.show_window();
        } else if h == ui.mi_start.handle {
            self.start_mount();
        } else if h == ui.mi_stop.handle {
            self.request_stop(false);
        } else if h == ui.mi_cancel_stop.handle {
            self.cancel_queued_stop();
        } else if h == ui.mi_drive.handle {
            self.open_drive();
        } else if h == ui.mi_cryptomator.handle {
            self.open_cryptomator();
        } else if h == ui.mi_lock.handle {
            self.begin_lock(AfterLock::Nothing, false);
        } else if h == ui.mi_backup.handle {
            self.show_backup();
        } else if h == ui.mi_queue.handle {
            self.show_queue();
        } else if h == ui.mi_details.handle {
            self.show_details();
        } else if h == ui.mi_dupes.handle {
            self.check_duplicates();
        } else if h == ui.mi_log.handle {
            self.open_log();
        } else if h == ui.mi_settings.handle {
            self.show_settings();
        } else if h == ui.mi_rclone_setup.handle {
            self.open_rclone_setup();
        } else if h == ui.mi_protect.handle {
            self.manage_setup_password();
        } else if h == ui.mi_startup.handle {
            let on = !ui.mi_startup.checked();
            self.set_start_at_sign_in(on);
        } else if h == ui.mi_exit.handle {
            self.request_exit();
        } else if let Some(i) = ui.speed_items.iter().position(|it| it.handle == h) {
            self.set_speed_limit(SPEED_PRESETS[i].1);
        }
    }

    fn show_menu(&self) {
        let (x, y) = nwg::GlobalCursor::position();
        self.popup_menu_at(x, y);
    }

    fn popup_menu_at(&self, x: i32, y: i32) {
        win::bring_to_front(self.host_hwnd());
        self.ui.menu.popup(x, y);
    }

    fn tick(self: &Rc<Self>) {
        if self.modal.get() > 0 || self.state.try_borrow_mut().is_err() {
            return;
        }
        let msgs: Vec<Msg> = std::mem::take(&mut *self.shared.inbox.lock().unwrap());
        for m in msgs {
            match m {
                Msg::Task(t) => self.run_task(t),
                Msg::LockDone(outcome) => self.on_lock_done(outcome),
                Msg::ToastAction(id) => self.toast_action(&id),
                Msg::MassChange(n) => self.on_mass_change(n),
                Msg::UpdateDownloaded(r) => self.on_update_downloaded(r),
                Msg::AutoBackupDone(r) => self.on_auto_backup_done(*r),
                Msg::BackupCheckDone(r) => self.on_backup_check_done(*r),
                Msg::RestoreDone(r) => self.on_restore_done(*r),
                Msg::SettingsSaved(r) => self.on_settings_saved(r),
                Msg::SettingsOpened(r) => self.on_settings_opened(*r),
                Msg::OfflineDone(r) => self.on_offline_done(*r),
                Msg::Duplicates(names) => {
                    let remote = self.cfg().remote_name();
                    let sample: Vec<&str> = names.iter().take(3).map(String::as_str).collect();
                    self.balloon_click(
                        Level::Warning,
                        &format!(
                            "The monthly check found {} name(s) that exist twice on {}, e.g. {}. This can confuse a Cryptomator vault. Click to see them.",
                            names.len(),
                            remote,
                            sample.join(", ")
                        ),
                        Click::Duplicates,
                    );
                }
            }
        }

        let snap = self.shared.snapshot();
        self.sync_pause(&snap);
        self.tick_mount_when_online(&snap);
        let effects = {
            let mut st = self.state.borrow_mut();
            let drive = st.config.drive().unwrap_or_default();
            let obs = Observation {
                now: Instant::now(),
                rclone_alive: st.rclone.as_ref().map(|p| p.alive()).unwrap_or(false),
                drive_present: win::drive_exists(&drive),
                pending: if snap.rc_ok { snap.stats.as_ref().and_then(|s| s.pending()) } else { None },
                pending_at: snap.stats_at,
                errored: snap.stats.as_ref().and_then(|s| s.disk_cache.as_ref()).map(|d| d.errored_files).unwrap_or(0),
                online: snap.net.map(|n| n.online).unwrap_or(true),
            };
            let mut fx = st.engine.tick(obs);
            if let Some((used, total, free, _)) = snap.about.as_ref().and_then(|a| a.usage()) {
                let (warn, name) = (st.config.quota_warn_percent, st.config.cloud_name());
                fx.extend(st.quota.check(used, total, free, warn, &name));
            }
            if st.engine.phase == Phase::Running {
                if let Some(free) = snap.cache_free {
                    let keep_free = config::parse_size(&st.config.cache_min_free_space).unwrap_or(10 << 30);
                    let full = snap.stats.as_ref().and_then(|s| s.disk_cache.as_ref()).map(|d| d.out_of_space).unwrap_or(false);
                    fx.extend(st.disk.check(free, keep_free, full));
                }
                if snap.login_problem && !st.login_warned {
                    st.login_warned = true;
                    log::write("rclone's log shows a refused cloud login");
                    fx.push(Effect::Notify(
                        Level::Error,
                        format!(
                            "Your cloud login stopped working, so uploads can't finish. Run: rclone config reconnect {}",
                            st.config.remote_name()
                        ),
                    ));
                }
            }
            fx
        };
        for fx in effects {
            self.apply(fx);
        }
        self.refresh_ui_with(&snap);
        self.tick_pages(&snap);
        self.tick_backup();
        self.tick_auto_backup();
        self.tick_backup_check();
        self.tick_offline();
    }

    fn apply(self: &Rc<Self>, fx: Effect) {
        match fx {
            Effect::Notify(level, text) => {
                log::write(&format!("Notice: {}", text));
                self.balloon(level, &text, false)
            }
            Effect::NotifyQueue(text) => {
                log::write(&format!("Notice: {}", text));
                self.balloon(Level::Warning, &text, true)
            }
            Effect::StartFailed(what) => {
                let (cfg, offset) = {
                    let mut st = self.state.borrow_mut();
                    st.rclone = None;
                    (st.config.clone(), st.log_offset)
                };
                self.set_polling(None, false);
                let log_path = cfg.log_file_path(&self.paths.dir);
                let hint = rclone::failure_hint(
                    &rclone::read_log_since(&log_path, offset),
                    &cfg.remote_name(),
                    cfg.rc_port,
                    &log_path.display().to_string(),
                );
                self.error(&format!("{}\n\n{}", what, hint));
            }
            Effect::MountReady => self.on_mount_ready(),
            Effect::KillRclone => {
                if let Some(p) = self.state.borrow().rclone.as_ref() {
                    log::write("Ending rclone");
                    p.kill();
                }
            }
            Effect::QuitRclone => {
                log::write("Stopping: rclone finishes and unmounts");
                if let Some(rc) = self.state.borrow().rc.clone() {
                    std::thread::spawn(move || rc.quit());
                }
            }
            Effect::RestartMount => {
                log::write("Restarting rclone automatically");
                self.start_mount();
            }
            Effect::Stopped => {
                self.stop_warm_up();
                {
                    let mut st = self.state.borrow_mut();
                    st.rclone = None;
                    st.rc = None;
                }
                self.set_polling(None, false);
                log::write("Stopped");
            }
            Effect::ExitApp => self.exit_now(),
        }
    }

    fn open_cryptomator(&self) {
        let cfg = self.cfg();
        match monitor::find_cryptomator(cfg.cryptomator_path_setting(&self.paths.dir)) {
            Some(exe) => {
                win::shell_open(&exe, None);
            }
            None => self
                .error("Cryptomator was not found.\n\nInstall it from cryptomator.org, or set CryptomatorPath in config.json."),
        }
    }

    fn open_drive(&self) {
        let drive = self.drive();
        if win::drive_exists(&drive) {
            win::shell_open(&PathBuf::from(format!("{}\\", drive)), None);
        }
    }

    fn open_log(&self) {
        let path = self.cfg().log_file_path(&self.paths.dir);
        if path.exists() {
            win::shell_open(&PathBuf::from("notepad.exe"), Some(&format!("\"{}\"", path.display())));
        } else {
            self.dialog(|h| win::info(h, "There is no rclone log yet. It is created when the drive starts."));
        }
    }

    fn set_start_at_sign_in(&self, on: bool) {
        if let Err(e) = install::set_start_at_sign_in(on, &self.paths.exe) {
            self.error(&format!("Could not change the sign-in setting: {}", e));
        }
        let now = install::startup_link().exists();
        self.ui.mi_startup.set_checked(now);
    }

    fn set_speed_limit(&self, rate: &str) {
        let (override_, running, schedule) = {
            let mut st = self.state.borrow_mut();
            st.speed_override = if rate.is_empty() { None } else { Some(rate.to_string()) };
            let schedule = st.speed_override.is_none() && st.config.bandwidth_limit.contains(',');
            (st.speed_override.clone(), st.engine.phase == Phase::Running, schedule)
        };
        self.save_pause();
        for (i, it) in self.ui.speed_items.iter().enumerate() {
            it.set_checked(SPEED_PRESETS[i].1 == override_.as_deref().unwrap_or(""));
        }
        let label = if rate == "1" { "Paused" } else { SPEED_PRESETS.iter().find(|p| p.1 == rate).map(|p| p.0).unwrap_or(rate) };
        let before = self.current_pause();
        self.sync_pause(&self.shared.snapshot());
        let after = self.current_pause();
        if !running {
            self.balloon(Level::Info, &format!("Upload speed: {} (applies when the drive starts)", label), false);
            return;
        }
        match after {
            Some(Pause::User) => self.balloon(Level::Info, "Uploads are paused. Files wait safely in the local cache.", false),
            Some(p) => self.balloon(
                Level::Info,
                &format!("Uploads stay paused because of the {}. The new speed applies when they continue.", p.label()),
                false,
            ),
            None if before.is_some() => self.balloon(Level::Info, &format!("Uploads continue. Upload speed: {}", label), false),
            None if schedule => {
                self.balloon(Level::Info, "The speed schedule from Settings applies the next time the drive starts.", false)
            }
            None => {
                let live = {
                    let st = self.state.borrow();
                    pause::live_limit(st.speed_override.as_deref(), &st.config.bandwidth_limit)
                };
                let rc = self.state.borrow().rc.clone();
                match rc.map(|rc| rc.set_bwlimit(&live)) {
                    Some(Ok(())) => {
                        log::write(&format!("Speed limit set to {}", live));
                        self.balloon(Level::Info, &format!("Upload speed: {}", label), false);
                    }
                    Some(Err(e)) => self.error(&format!("Could not change the speed limit: {}", e)),
                    None => {}
                }
            }
        }
    }

    fn check_duplicates(&self) {
        let cfg = self.cfg();
        let Some(exe) = find_rclone(&cfg, &self.paths.dir) else { return self.error("rclone.exe was not found.") };
        win::open_console(
            &format!(
                "\"\"{}\" dedupe --dedupe-mode list {} & echo. & echo Finished. If nothing is listed above, there are no duplicates.\"",
                exe.display(),
                cfg.remote_name()
            ),
            &self.rclone_env(&cfg),
        );
    }
}

fn window_position(w: i32, h: i32) -> (i32, i32) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA};
    let mut r = RECT { left: 0, top: 0, right: 1280, bottom: 720 };
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut RECT as *mut _, 0) };
    let scale = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForSystem() } as f64 / 96.0;
    let (right, bottom) = ((r.right as f64 / scale) as i32, (r.bottom as f64 / scale) as i32);
    ((right - w - 24).max(0), (bottom - h - 48).max(0))
}

fn set_menu_text(item: &nwg::MenuItem, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetMenuItemInfoW, MENUITEMINFOW, MIIM_STRING};
    if let nwg::ControlHandle::MenuItem(menu, id) = item.handle {
        let mut w = win::wide(text);
        let mut mii: MENUITEMINFOW = unsafe { std::mem::zeroed() };
        mii.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
        mii.fMask = MIIM_STRING;
        mii.dwTypeData = w.as_mut_ptr();
        mii.cch = (w.len() - 1) as u32;
        unsafe { SetMenuItemInfoW(menu as _, id, 0, &mii) };
    }
}

fn find_rclone(cfg: &Config, app_dir: &std::path::Path) -> Option<PathBuf> {
    if let Some(p) = cfg.rclone_path_setting(app_dir) {
        return p.is_file().then_some(p);
    }
    let bundled = app_dir.join("rclone.exe");
    if bundled.is_file() {
        return Some(bundled);
    }
    win::find_on_path("rclone.exe")
}
