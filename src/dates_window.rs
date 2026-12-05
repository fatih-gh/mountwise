use super::*;
use crate::backup::dates::Source;
use crate::backup::media::{self, Kind};
use crate::backup::plan;
use crate::backup::time::DateTime;
use crate::backup::userdates::{UserDate, UserDates};
use slint::{ModelRc, SharedPixelBuffer, VecModel};
use std::collections::{HashMap, HashSet};
use std::path::Path;

struct Row {
    src: PathBuf,
    folder: String,
    name: String,
    file_date: String,
    hash: String,
    video: bool,
}

type Thumbs = Arc<Mutex<Vec<(String, SharedPixelBuffer<slint::Rgba8Pixel>)>>>;

#[derive(Default)]
pub(super) struct DatesState {
    rows: Vec<Row>,
    folders: Vec<String>,
    folder: usize,
    selected: HashSet<usize>,
    dest: PathBuf,
    dates: UserDates,
    changed: bool,
    images: HashMap<String, slint::Image>,
    incoming: Thumbs,
    cancel: Arc<AtomicBool>,
}

fn local_text(unix: i64) -> String {
    let d = DateTime::from_unix(unix + win::utc_offset_at(unix));
    format!("{:04}-{:02}-{:02} {:02}:{:02}", d.year, d.month, d.day, d.hour, d.minute)
}

pub(super) fn has_undated(plan: &plan::Plan) -> bool {
    plan.mode == plan::Mode::Photos && plan.items.iter().any(|i| i.hash.is_some())
}

fn thumbnail(path: &Path) -> Option<SharedPixelBuffer<slint::Rgba8Pixel>> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
    img.apply_orientation(orientation);
    let t = img.thumbnail(200, 150).to_rgba8();
    Some(SharedPixelBuffer::clone_from_slice(t.as_raw(), t.width(), t.height()))
}

impl App {
    pub(super) fn show_dates(&self) {
        let (plan, dest) = {
            let st = self.backup_state.borrow();
            match &st.plan {
                Some(p) => (p.clone(), st.dest.clone()),
                None => return,
            }
        };
        let mut seen = HashSet::new();
        let mut rows = Vec::new();
        for it in &plan.items {
            let Some(hash) = &it.hash else { continue };
            if !matches!(it.kind, Kind::Photo | Kind::Raw | Kind::Video) {
                continue;
            }
            if !it.dated.is_none_or(|d| matches!(d.source, Source::FileTime | Source::User)) {
                continue;
            }
            let name = it.src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let dir = it.src.parent().map(Path::to_path_buf).unwrap_or_default();
            if !seen.insert((dir.to_string_lossy().to_lowercase(), media::group_key(&name))) {
                continue;
            }
            let folder = dir.strip_prefix(&plan.source).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            rows.push(Row {
                src: it.src.clone(),
                folder: if folder.is_empty() { "(top folder)".into() } else { folder },
                name,
                file_date: if it.modified > 0 { local_text(it.modified) } else { String::new() },
                hash: hash.clone(),
                video: it.kind == Kind::Video,
            });
        }
        let mut folders: Vec<String> = Vec::new();
        for r in &rows {
            if !folders.contains(&r.folder) {
                folders.push(r.folder.clone());
            }
        }
        let jobs: Vec<(String, PathBuf)> = rows.iter().filter(|r| !r.video).map(|r| (r.hash.clone(), r.src.clone())).collect();
        let cancel = Arc::new(AtomicBool::new(false));
        let incoming: Thumbs = Default::default();
        {
            let mut d = self.dates_state.borrow_mut();
            d.cancel.store(true, Ordering::Relaxed);
            *d = DatesState {
                rows,
                folders,
                dest: dest.clone(),
                dates: UserDates::load(&dest),
                incoming: incoming.clone(),
                cancel: cancel.clone(),
                ..Default::default()
            };
        }
        let notice = self.shared.notice;
        std::thread::spawn(move || {
            let mut done = 0;
            for (hash, path) in jobs {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(buf) = thumbnail(&path) {
                    incoming.lock().unwrap().push((hash, buf));
                    done += 1;
                    if done % 6 == 0 {
                        notice.notice();
                    }
                }
            }
            notice.notice();
        });
        {
            let mut st = self.backup_state.borrow_mut();
            if st.stage == backup_window::Stage::Ready {
                st.stage = backup_window::Stage::Idle;
            }
        }
        let m = &self.shell.main;
        m.set_dt_folder(0);
        m.set_dt_message("".into());
        m.set_page(3);
        self.push_dates_view();
        self.update_backup_buttons();
        self.show_main();
    }

    pub(super) fn take_thumbnails(&self) {
        let fresh = {
            let d = self.dates_state.borrow();
            let mut incoming = d.incoming.lock().unwrap();
            std::mem::take(&mut *incoming)
        };
        if fresh.is_empty() {
            return;
        }
        {
            let mut d = self.dates_state.borrow_mut();
            for (hash, buf) in fresh {
                d.images.insert(hash, slint::Image::from_rgba8(buf));
            }
        }
        if self.shell.main.get_page() == 3 {
            self.push_dates_view();
        }
    }

    fn push_dates_view(&self) {
        let d = self.dates_state.borrow();
        let m = &self.shell.main;
        let current = d.folders.get(d.folder).cloned().unwrap_or_default();
        let items: Vec<shell::DateItem> = d
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.folder == current)
            .map(|(i, r)| {
                let image = d.images.get(&r.hash).cloned();
                shell::DateItem {
                    name: r.name.clone().into(),
                    folder: r.folder.clone().into(),
                    file_date: r.file_date.clone().into(),
                    set: d.dates.get(&r.hash).map(|u| u.local.clone()).unwrap_or_default().into(),
                    selected: d.selected.contains(&i),
                    has_image: image.is_some(),
                    image: image.unwrap_or_default(),
                    video: r.video,
                }
            })
            .collect();
        let folders: Vec<shell::FolderRow> = d
            .folders
            .iter()
            .map(|f| shell::FolderRow { name: f.clone().into(), count: d.rows.iter().filter(|r| &r.folder == f).count() as i32 })
            .collect();
        m.set_dt_items(ModelRc::new(VecModel::from(items)));
        m.set_dt_folders(ModelRc::new(VecModel::from(folders)));
        m.set_dt_folder(d.folder as i32);
        m.set_dt_total(d.rows.len() as i32);
        m.set_dt_selected(d.selected.len() as i32);
    }

    fn folder_rows(&self) -> Vec<usize> {
        let d = self.dates_state.borrow();
        let current = d.folders.get(d.folder).cloned().unwrap_or_default();
        d.rows.iter().enumerate().filter(|(_, r)| r.folder == current).map(|(i, _)| i).collect()
    }

    pub(super) fn dates_pick_folder(&self, i: i32) {
        {
            let mut d = self.dates_state.borrow_mut();
            d.folder = (i.max(0) as usize).min(d.folders.len().saturating_sub(1));
            d.selected.clear();
        }
        self.shell.main.set_dt_message("".into());
        self.push_dates_view();
    }

    pub(super) fn dates_toggle(&self, i: i32) {
        let rows = self.folder_rows();
        if let Some(&row) = rows.get(i.max(0) as usize) {
            let mut d = self.dates_state.borrow_mut();
            if !d.selected.remove(&row) {
                d.selected.insert(row);
            }
        }
        self.push_dates_view();
    }

    pub(super) fn dates_select_all(&self) {
        let rows = self.folder_rows();
        {
            let mut d = self.dates_state.borrow_mut();
            let all = rows.iter().all(|r| d.selected.contains(r));
            if all {
                d.selected.clear();
            } else {
                d.selected.extend(rows);
            }
        }
        self.push_dates_view();
    }

    pub(super) fn dates_apply(&self, clear: bool) {
        let m = &self.shell.main;
        let date = m.get_dt_date().trim().to_string();
        let time = m.get_dt_time().trim().to_string();
        let text = if time.is_empty() { date } else { format!("{} {}", date, time) };
        let result = {
            let mut d = self.dates_state.borrow_mut();
            let targets: Vec<usize> = d.selected.iter().copied().collect();
            let mut error = None;
            for &i in &targets {
                let Some(row) = d.rows.get(i) else { continue };
                let (hash, name) = (row.hash.clone(), row.name.clone());
                if clear {
                    d.dates.by_hash.remove(&hash);
                    continue;
                }
                match UserDate::new(&text, &name, win::utc_offset_at) {
                    Ok(u) => {
                        d.dates.by_hash.insert(hash, u);
                    }
                    Err(e) => {
                        error = Some(e);
                        break;
                    }
                }
            }
            match error {
                Some(e) => Err(e),
                None => d
                    .dates
                    .save(&d.dest)
                    .map(|_| targets.len())
                    .map_err(|e| format!("The dates could not be saved in the backup folder: {}. Is the vault unlocked?", e)),
            }
        };
        match result {
            Err(e) => m.set_dt_message(e.into()),
            Ok(n) => {
                {
                    let mut d = self.dates_state.borrow_mut();
                    d.changed = true;
                    d.selected.clear();
                }
                let what = if clear { "Date cleared" } else { "Date set" };
                m.set_dt_message(format!("{} for {} picture(s). Go back to Backup to see the new plan.", what, n).into());
                log::write(&format!("{} for {} picture(s)", what, n));
                self.push_dates_view();
            }
        }
    }

    pub(super) fn dates_done(&self) {
        let changed = {
            let mut d = self.dates_state.borrow_mut();
            d.cancel.store(true, Ordering::Relaxed);
            std::mem::take(&mut d.changed)
        };
        self.shell.main.set_page(2);
        let idle = self.backup_state.borrow().stage == backup_window::Stage::Idle;
        if changed || idle {
            self.backup_preview();
        }
    }
}
