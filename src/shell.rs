use super::*;
use slint::winit_030::winit;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::collections::VecDeque;
use std::rc::Weak;

slint::include_modules!();

const FLYOUT_TITLE: &str = "Mountwise tray";
const NWG_CLASS: &str = "NativeWindowsGuiWindow";

type BackupCache = (Option<std::time::SystemTime>, Option<(String, String)>);

pub(super) struct Shell {
    pub main: MainWindow,
    pub flyout: Flyout,
    flyout_closed_at: Rc<Cell<Option<Instant>>>,
    styled: Cell<bool>,
    placed: Cell<bool>,
    last_vaults: RefCell<Vec<VaultRow>>,
    last_activity: RefCell<Vec<ActivityRow>>,
    last_notices: RefCell<Vec<NoticeRow>>,
    last_backup: RefCell<BackupCache>,
    pub(super) probe: RefCell<Option<super::health::Probe>>,
    pub(super) wizard_checked: Cell<Option<std::time::Instant>>,
    pub(super) speed_rows: Rc<VecModel<SpeedRow>>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct LastBackup {
    when: String,
    text: String,
}

pub(super) fn select_backend() -> Result<(), String> {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    use winit::platform::windows::WindowAttributesExtWindows;
    let mut builder = winit::event_loop::EventLoop::<slint::winit_030::SlintEvent>::with_user_event();
    builder.with_msg_hook(|msg| unsafe { dialog_message(msg as *const MSG) });
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_event_loop_builder(builder)
        .with_winit_window_attributes_hook(
            |attrs| {
                if attrs.title == FLYOUT_TITLE {
                    attrs.with_skip_taskbar(true)
                } else {
                    attrs
                }
            },
        )
        .select()
        .map_err(|e| e.to_string())
}

unsafe fn dialog_message(msg: *const MSG) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetClassNameW, IsDialogMessageW, GA_ROOT, WM_KEYFIRST, WM_KEYLAST,
    };
    let m = &*msg;
    if m.hwnd.is_null() || m.message < WM_KEYFIRST || m.message > WM_KEYLAST {
        return false;
    }
    let root = GetAncestor(m.hwnd, GA_ROOT);
    if root.is_null() {
        return false;
    }
    let mut buf = [0u16; 64];
    let n = GetClassNameW(root, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 || String::from_utf16_lossy(&buf[..n as usize]) != NWG_CLASS {
        return false;
    }
    IsDialogMessageW(root, msg) != 0
}

use windows_sys::Win32::UI::WindowsAndMessaging::MSG;

fn hwnd_of(w: &slint::Window) -> Option<HWND> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    w.with_winit_window(|ww| match ww.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    })
    .flatten()
}

fn round_corners(hwnd: HWND) {
    use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
    let pref = DWMWCP_ROUND;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &pref as *const _ as *const _,
            std::mem::size_of_val(&pref) as u32,
        );
    }
}

fn work_area() -> (i32, i32, i32, i32) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA};
    let mut r = RECT { left: 0, top: 0, right: 1280, bottom: 720 };
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut RECT as *mut _, 0) };
    (r.left, r.top, r.right, r.bottom)
}

fn clock_text(stamp: &str) -> String {
    stamp.get(11..16).unwrap_or(stamp).to_string()
}

pub(super) fn when_text(stamp: &str) -> String {
    let today = win::timestamp();
    match (stamp.get(..10), today.get(..10)) {
        (Some(d), Some(t)) if d == t => format!("Today, {}", clock_text(stamp)),
        (Some(d), _) => format!("{} {}", d, clock_text(stamp)),
        _ => stamp.to_string(),
    }
}

impl Shell {
    pub fn new(title: &str) -> Result<Shell, slint::PlatformError> {
        let main = MainWindow::new()?;
        let flyout = Flyout::new()?;
        main.set_window_title(title.into());
        let speed_rows = Rc::new(VecModel::<SpeedRow>::default());
        main.set_st_speed_rows(ModelRc::from(speed_rows.clone()));
        main.set_st_speed_labels(ModelRc::new(VecModel::from(
            crate::schedule::RATES.iter().map(|r| slint::SharedString::from(r.0)).collect::<Vec<_>>(),
        )));
        Ok(Shell {
            main,
            flyout,
            flyout_closed_at: Rc::new(Cell::new(None)),
            styled: Cell::new(false),
            placed: Cell::new(false),
            last_vaults: RefCell::new(Vec::new()),
            last_activity: RefCell::new(Vec::new()),
            last_notices: RefCell::new(Vec::new()),
            last_backup: RefCell::new((None, None)),
            probe: RefCell::new(None),
            wizard_checked: Cell::new(None),
            speed_rows,
        })
    }

    pub fn main_hwnd(&self) -> Option<HWND> {
        if self.main.window().is_visible() {
            hwnd_of(self.main.window())
        } else {
            None
        }
    }
}

fn last_backup_file(paths: &Paths) -> PathBuf {
    paths.data_dir.join("last-backup.json")
}

pub(super) fn record_backup(paths: &Paths, text: &str, entry: super::health::HistoryEntry) {
    if !entry.stopped {
        let last = LastBackup { when: entry.when.clone(), text: text.to_string() };
        if let Ok(json) = serde_json::to_string(&last) {
            let _ = std::fs::write(last_backup_file(paths), json);
        }
    }
    super::health::append_history(paths, entry);
}

fn callback(app: &Weak<App>, f: impl Fn(&Rc<App>) + 'static) -> impl Fn() + 'static {
    let app = app.clone();
    move || {
        if let Some(a) = app.upgrade() {
            if a.modal.get() == 0 {
                f(&a);
            }
        }
    }
}

impl App {
    pub(super) fn wire_shell(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        let m = &self.shell.main;
        m.on_start(callback(&w, |a| a.start_mount()));
        m.on_stop(callback(&w, |a| a.request_stop(false)));
        m.on_open_drive(callback(&w, |a| a.open_drive()));
        m.on_keep_running(callback(&w, |a| a.cancel_queued_stop()));
        m.on_details(callback(&w, |a| a.show_details()));
        m.on_lock_all(callback(&w, |a| a.begin_lock(AfterLock::Nothing, false)));
        m.on_open_cryptomator(callback(&w, |a| a.open_cryptomator()));
        m.on_open_backup(callback(&w, |a| a.show_backup()));
        m.set_bk_layouts(ModelRc::new(VecModel::from(backup_window::layout_labels())));
        m.on_bk_form_changed(callback(&w, |a| a.backup_form_changed()));
        m.on_bk_choose_source(callback(&w, |a| a.choose_backup_folder(true)));
        m.on_bk_choose_dest(callback(&w, |a| a.choose_backup_folder(false)));
        m.on_bk_preview(callback(&w, |a| a.backup_preview()));
        m.on_bk_start(callback(&w, |a| a.backup_start()));
        m.on_bk_check(callback(&w, |a| a.check_backup_now()));
        let w2 = w.clone();
        m.on_bk_auto_changed(move |i| {
            if let Some(a) = w2.upgrade() {
                a.backup_auto_changed(i);
            }
        });
        m.on_bk_pause(callback(&w, |a| a.backup_pause()));
        m.on_bk_stop(callback(&w, |a| a.backup_cancel()));
        m.on_bk_open_plan(callback(&w, |a| a.open_backup_file(true)));
        m.on_bk_open_report(callback(&w, |a| a.open_backup_file(false)));
        m.on_bk_set_dates(callback(&w, |a| a.show_dates()));
        m.on_dt_back(callback(&w, |a| a.dates_done()));
        m.on_pw_ok(callback(&w, |a| a.password_entered()));
        m.on_pw_cancel(callback(&w, |a| a.close_password_prompt()));
        m.on_dt_select_all(callback(&w, |a| a.dates_select_all()));
        m.on_dt_apply(callback(&w, |a| a.dates_apply(false)));
        m.on_dt_clear(callback(&w, |a| a.dates_apply(true)));
        {
            let w = w.clone();
            m.on_dt_pick_folder(move |i| {
                if let Some(a) = w.upgrade() {
                    a.dates_pick_folder(i);
                }
            });
        }
        {
            let w = w.clone();
            m.on_dt_toggle(move |i| {
                if let Some(a) = w.upgrade() {
                    a.dates_toggle(i);
                }
            });
        }
        m.on_open_uploads(callback(&w, |a| a.show_queue()));
        m.on_open_settings(callback(&w, |a| a.show_settings()));
        {
            let w = w.clone();
            m.on_notice_action(move |id| {
                if let Some(a) = w.upgrade() {
                    if a.modal.get() == 0 {
                        a.notice_action(&id);
                    }
                }
            });
        }
        {
            let w = w.clone();
            m.window().on_close_requested(move || {
                if let Some(a) = w.upgrade() {
                    let first = !std::mem::replace(&mut a.state.borrow_mut().hid_hint_shown, true);
                    if first {
                        a.ui.tray.show(
                            "Still running in the tray. Click the cloud icon for quick actions, or right-click it and choose Exit to quit.",
                            Some("Mountwise"),
                            Some(nwg::TrayNotificationFlags::INFO_ICON | nwg::TrayNotificationFlags::SILENT),
                            None,
                        );
                    }
                }
                slint::CloseRequestResponse::HideWindow
            });
        }

        let f = &self.shell.flyout;
        f.on_open_drive(callback(&w, |a| {
            a.hide_flyout();
            a.open_drive();
        }));
        f.on_backup_now(callback(&w, |a| {
            a.hide_flyout();
            a.show_backup();
        }));
        f.on_lock_all(callback(&w, |a| {
            a.hide_flyout();
            a.begin_lock(AfterLock::Nothing, false);
        }));
        f.on_dismiss(callback(&w, |a| a.hide_flyout()));
        f.on_open_app(callback(&w, |a| {
            a.hide_flyout();
            a.show_window();
        }));
        f.on_start(callback(&w, |a| {
            a.hide_flyout();
            a.start_mount();
        }));
        f.on_stop(callback(&w, |a| {
            a.hide_flyout();
            a.request_stop(false);
        }));
        f.on_more(callback(&w, |a| {
            a.hide_flyout();
            a.show_menu();
        }));
        let closed_at = self.shell.flyout_closed_at.clone();
        f.window().on_winit_window_event(move |window, event| {
            if let winit::event::WindowEvent::Focused(false) = event {
                closed_at.set(Some(Instant::now()));
                let _ = window.hide();
            }
            EventResult::Propagate
        });
    }

    pub(super) fn show_main(&self) {
        let m = &self.shell.main;
        let _ = m.show();
        if !self.shell.placed.replace(true) {
            let (left, top, right, bottom) = work_area();
            let scale = m.window().scale_factor();
            let width = (1000.0 * scale).min((right - left) as f32 - 24.0 * scale);
            let height = (700.0 * scale).min((bottom - top) as f32 - 24.0 * scale);
            m.window().set_size(slint::PhysicalSize::new(width as u32, height as u32));
            let x = left + ((right - left) as f32 - width) as i32 / 2;
            let y = top + ((bottom - top) as f32 - height) as i32 / 2;
            m.window().set_position(slint::PhysicalPosition::new(x, y));
            if let Some(h) = hwnd_of(m.window()) {
                win::mica_title_bar(h);
            }
        }
        m.window().with_winit_window(|w| {
            w.set_minimized(false);
            w.focus_window();
        });
        if let Some(h) = hwnd_of(m.window()) {
            win::bring_to_front(h);
        }
    }

    pub(super) fn hide_flyout(&self) {
        let _ = self.shell.flyout.hide();
    }

    pub(super) fn toggle_flyout(&self) {
        let f = &self.shell.flyout;
        if f.window().is_visible() {
            let _ = f.hide();
            return;
        }
        if self.shell.flyout_closed_at.get().is_some_and(|t| t.elapsed() < Duration::from_millis(400)) {
            return;
        }
        self.refresh_ui();
        if f.show().is_err() {
            self.show_window();
            return;
        }
        let size = f.window().size();
        let (left, top, right, bottom) = work_area();
        let (sw, sh) = win::screen_size();
        let margin = (12.0 * f.window().scale_factor()) as i32;
        let x = if left > 0 && right >= sw { left + margin } else { right - size.width as i32 - margin };
        let y = if top > 0 && bottom >= sh { top + margin } else { bottom - size.height as i32 - margin };
        f.window().set_position(slint::PhysicalPosition::new(x, y));
        if let Some(h) = hwnd_of(f.window()) {
            if !self.shell.styled.replace(true) {
                round_corners(h);
            }
            win::bring_to_front(h);
        }
        f.window().with_winit_window(|w| w.focus_window());
    }

    fn notice_action(&self, id: &str) {
        match id {
            "login" => {
                let advice = rclone::login_advice(&self.cfg().remote_name());
                self.dialog(|h| win::info(h, &advice));
            }
            "rclone" => self.upgrade_rclone(),
            "app" => self.start_update(),
            "details" => self.show_details(),
            "mass" => self.resume_after_mass_change(),
            "resume" | "anyway" => self.resume_uploads(),
            _ => {}
        }
    }

    pub(super) fn note_activity(&self, text: &str) {
        let mut st = self.state.borrow_mut();
        st.activity.push_front((clock_text(&win::timestamp()), text.to_string()));
        st.activity.truncate(8);
    }

    pub(super) fn last_backup_stamp(&self) -> Option<String> {
        self.last_backup_raw().map(|(when, _)| when)
    }

    fn last_backup(&self) -> Option<(String, String)> {
        self.last_backup_raw().map(|(when, text)| (when_text(&when), text))
    }

    fn last_backup_raw(&self) -> Option<(String, String)> {
        let file = last_backup_file(&self.paths);
        let modified = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        let mut cache = self.shell.last_backup.borrow_mut();
        if cache.0 != modified {
            let parsed = std::fs::read_to_string(&file)
                .ok()
                .and_then(|t| serde_json::from_str::<LastBackup>(&t).ok())
                .map(|b| (b.when, b.text));
            *cache = (modified, parsed);
        }
        cache.1.clone()
    }

    pub(super) fn update_shell(&self, snap: &Snapshot, view: ShellView) {
        let last_backup = self.last_backup();
        let s = &self.shell;
        let (backup_title, backup_detail) = match last_backup {
            Some((when, text)) => (when, text),
            None => ("No backup yet".to_string(), "Back up photos or a folder into a vault.".to_string()),
        };
        let status = DriveStatus { backup_title: backup_title.into(), backup_detail: backup_detail.into(), ..view.status };
        if s.main.get_status() != status {
            s.main.set_status(status.clone());
            s.flyout.set_status(status);
        }
        if *s.last_vaults.borrow() != view.vaults {
            s.main.set_vaults(ModelRc::new(VecModel::from(view.vaults.clone())));
            s.flyout.set_vaults(ModelRc::new(VecModel::from(view.vaults.clone())));
            *s.last_vaults.borrow_mut() = view.vaults;
        }
        if *s.last_activity.borrow() != view.activity {
            s.main.set_activity(ModelRc::new(VecModel::from(view.activity.clone())));
            *s.last_activity.borrow_mut() = view.activity;
        }
        if *s.last_notices.borrow() != view.notices {
            s.main.set_notices(ModelRc::new(VecModel::from(view.notices.clone())));
            *s.last_notices.borrow_mut() = view.notices;
        }
        let _ = snap;
    }
}

pub(super) struct ShellView {
    pub status: DriveStatus,
    pub vaults: Vec<VaultRow>,
    pub activity: Vec<ActivityRow>,
    pub notices: Vec<NoticeRow>,
}

pub(super) fn activity_rows(items: &VecDeque<(String, String)>) -> Vec<ActivityRow> {
    items.iter().take(6).map(|(t, text)| ActivityRow { time: t.into(), text: text.into() }).collect()
}

pub(super) fn notice(id: &str, kind: i32, text: String, action: &str) -> NoticeRow {
    NoticeRow { id: id.into(), kind, text: text.into(), action: action.into() }
}

pub(super) fn vault_rows(c: &crate::cryptomator::Status, kits: &std::collections::HashMap<String, String>) -> Vec<VaultRow> {
    let mut rows = Vec::new();
    for v in &c.vaults_on_drive {
        let name = v.name();
        let at = c.unlocked.iter().find(|u| u.name.eq_ignore_ascii_case(&name)).filter(|_| c.running);
        rows.push(VaultRow {
            name: name.clone().into(),
            detail: match at {
                Some(u) => format!("Unlocked at {} · stored in {}", u.at, v.path.trim()),
                None => format!("Locked · stored in {}", v.path.trim()),
            }
            .into(),
            unlocked: at.is_some(),
            on_drive: true,
            idle_lock: v.auto_lock_when_idle,
            kit: kits.get(&v.path.trim().to_lowercase()).cloned().unwrap_or_default().into(),
        });
    }
    for u in c.unlocked.iter().filter(|u| c.running && !c.vaults_on_drive.iter().any(|v| v.name().eq_ignore_ascii_case(&u.name)))
    {
        rows.push(VaultRow {
            name: u.name.clone().into(),
            detail: format!("Unlocked at {} · not stored on this drive", u.at).into(),
            unlocked: true,
            on_drive: false,
            idle_lock: false,
            kit: Default::default(),
        });
    }
    rows
}
