use super::dates::{self, Dated, Source};
use super::media::{self, App, Kind};
use super::time::DateTime;
use super::userdates::{Precision, UserDates};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub const LAYOUTS: [(&str, &str); 11] = [
    ("Year \\ Month", "{year}/{month_folder}"),
    ("Year \\ Month \\ Day", "{year}/{month_folder}/{date}"),
    ("Year \\ Day", "{year}/{date}"),
    ("Year \\ Month number \\ Day number", "{year}/{month}/{day}"),
    ("Year \\ Month name \\ Day number", "{year}/{month_name}/{day}"),
    ("Year \\ Month number and name \\ Day number", "{year}/{month} {month_name}/{day}"),
    ("Year \\ Month name", "{year}/{month_name}"),
    ("Month (one level)", "{month_folder}"),
    ("Day (one level)", "{date}"),
    ("Year only", "{year}"),
    ("Year \\ Camera", "{year}/{camera}"),
];

pub const DEFAULT_LAYOUT: &str = "{year}/{month_folder}";
pub const DEFAULT_SKIP: &str = "Thumbs.db; desktop.ini; .DS_Store; *.tmp; ~$*";
pub const NOT_MEDIA: &str = "not a photo or video";
pub const SKIPPED_BY_RULE: &str = "matches a skip rule";
pub const SKIPPED_HIDDEN: &str = "hidden or system";
pub const DEFAULT_UNDATED_FOLDER: &str = "Undated";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Undated {
    #[default]
    FileDateSeparate,
    OriginalFolders,
    FileDateMixed,
}
const TOKENS: [&str; 8] = ["year", "month", "month_name", "month_folder", "day", "date", "quarter", "camera"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonthNames {
    Number,
    English,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub layout: String,
    pub month_names: MonthNames,
    pub separate_apps: bool,
    pub undated: Undated,
    pub undated_folder: String,
    pub max_year: i32,
    pub local_offset: fn(i64) -> i64,
    pub skip: String,
    pub skip_hidden: bool,
    pub user_dates: std::sync::Arc<UserDates>,
}

pub fn utc(_: i64) -> i64 {
    0
}

impl Default for Options {
    fn default() -> Self {
        Options {
            layout: DEFAULT_LAYOUT.to_string(),
            month_names: MonthNames::English,
            separate_apps: true,
            undated: Undated::FileDateSeparate,
            undated_folder: DEFAULT_UNDATED_FOLDER.to_string(),
            max_year: 2100,
            local_offset: utc,
            skip: DEFAULT_SKIP.to_string(),
            skip_hidden: true,
            user_dates: Default::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub src: PathBuf,
    pub rel_dest: String,
    pub album: String,
    pub size: u64,
    pub modified: i64,
    pub kind: Kind,
    pub dated: Option<Dated>,
    pub camera: Option<String>,
    pub stamp: Option<i64>,
    pub relocate: bool,
    pub hash: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Photos,
    Folder,
}

#[derive(Debug, Default)]
pub struct Plan {
    pub mode: Mode,
    pub undated: Undated,
    pub undated_folder: String,
    pub source: PathBuf,
    pub items: Vec<Item>,
    pub ignored: Vec<(PathBuf, String)>,
}

pub fn validate_layout(pattern: &str) -> Result<(), String> {
    let p = pattern.trim().replace('\\', "/");
    if p.is_empty() {
        return Err("The folder pattern is empty.".into());
    }
    if p.chars().any(|c| "<>:\"|?*".contains(c)) {
        return Err("The folder pattern can't contain < > : \" | ? *".into());
    }
    let parts: Vec<&str> = p.split('/').filter(|s| !s.trim().is_empty()).collect();
    if parts.is_empty() || parts.len() > 6 {
        return Err("Use between 1 and 6 folder levels.".into());
    }
    if parts.iter().any(|s| s.trim() == "." || s.trim() == "..") {
        return Err("The folder pattern can't contain . or .. folders.".into());
    }
    let mut rest = p.as_str();
    let mut tokens = 0;
    while let Some(open) = rest.find('{') {
        let close = rest[open..].find('}').ok_or("A { has no matching }.")? + open;
        let name = &rest[open + 1..close];
        if !TOKENS.contains(&name) {
            return Err(format!("Unknown token {{{}}}. Use: {}", name, TOKENS.map(|t| format!("{{{}}}", t)).join(" ")));
        }
        tokens += 1;
        rest = &rest[close + 1..];
    }
    if rest.contains('}') || (tokens == 0 && p.contains('}')) {
        return Err("A } has no matching {.".into());
    }
    if tokens == 0 {
        return Err("Use at least one token, such as {year}, so pictures are sorted.".into());
    }
    Ok(())
}

fn needs(component: &str) -> Precision {
    if component.contains("{day}") || component.contains("{date}") {
        Precision::Day
    } else if ["{month}", "{month_name}", "{month_folder}", "{quarter}"].iter().any(|t| component.contains(t)) {
        Precision::Month
    } else {
        Precision::Year
    }
}

pub fn album_entered(d: DateTime, precision: Precision, camera: Option<&str>, app: App, opts: &Options) -> String {
    let pattern = if validate_layout(&opts.layout).is_ok() { opts.layout.as_str() } else { DEFAULT_LAYOUT };
    let kept: Vec<&str> = pattern.split(['/', '\\']).take_while(|c| needs(c) <= precision).collect();
    let pattern = if kept.iter().any(|c| !c.trim().is_empty()) { kept.join("/") } else { "{year}".to_string() };
    let base = render_layout(&pattern, d, camera, opts.month_names);
    if opts.separate_apps && app != App::Camera {
        format!("{}/{}", app.folder(), base)
    } else {
        base
    }
}

fn entered_date(
    found: &[Found],
    members: &[usize],
    hashes: &[Option<String>],
    dates: &UserDates,
) -> Option<super::userdates::Entered> {
    let mut order: Vec<usize> = (0..members.len()).filter(|&k| found[members[k]].kind != Kind::Sidecar).collect();
    order.extend((0..members.len()).filter(|&k| found[members[k]].kind == Kind::Sidecar));
    order.into_iter().find_map(|k| hashes[k].as_deref().and_then(|h| dates.get(h)).and_then(|d| d.entered()))
}

pub fn render_layout(pattern: &str, d: DateTime, camera: Option<&str>, names: MonthNames) -> String {
    let i = (d.month as usize).saturating_sub(1).min(11);
    let month_name = ENGLISH[i];
    let camera = camera.map(safe_folder).filter(|c| !c.is_empty()).unwrap_or_else(|| "Unknown camera".into());
    let out = pattern
        .replace('\\', "/")
        .replace("{year}", &format!("{:04}", d.year))
        .replace("{month_folder}", &month_folder(d.year, d.month, names))
        .replace("{month_name}", month_name)
        .replace("{month}", &format!("{:02}", d.month))
        .replace("{day}", &format!("{:02}", d.day))
        .replace("{date}", &format!("{:04}-{:02}-{:02}", d.year, d.month, d.day))
        .replace("{quarter}", &format!("Q{}", d.month.div_ceil(3)))
        .replace("{camera}", &camera);
    out.split('/').map(safe_folder).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/")
}

fn safe_folder(s: &str) -> String {
    let cleaned: String = s.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '-' } else { c }).collect();
    cleaned.trim().trim_end_matches(['.', ' ']).to_string()
}

pub fn example_path(opts: &Options) -> String {
    let d = DateTime::new(2024, 5, 12, 14, 30, 0).unwrap();
    let album = album_for(Some(d), Some("Apple iPhone 13"), App::Camera, "", opts);
    format!("{}/IMG_1234.jpg", album).replace('/', "\\")
}

const ENGLISH: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

pub fn month_folder(year: i32, month: u32, names: MonthNames) -> String {
    let i = (month as usize).saturating_sub(1).min(11);
    match names {
        MonthNames::Number => format!("{:04}-{:02}", year, month),
        MonthNames::English => format!("{:04}-{:02} {}", year, month, ENGLISH[i]),
    }
}

pub fn undated_folder(opts: &Options) -> String {
    let name = opts
        .undated_folder
        .replace('\\', "/")
        .split('/')
        .map(safe_folder)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    if name.is_empty() {
        DEFAULT_UNDATED_FOLDER.to_string()
    } else {
        name
    }
}

pub fn album_of(dated: Option<Dated>, camera: Option<&str>, app: App, rel_dir: &str, opts: &Options) -> String {
    match dated {
        Some(d) if d.source == Source::FileTime && opts.undated == Undated::FileDateSeparate => {
            format!("{}/{}", undated_folder(opts), album_for(Some(d.when), camera, App::Camera, rel_dir, opts))
        }
        _ => album_for(dated.map(|d| d.when), camera, app, rel_dir, opts),
    }
}

pub fn album_for(dated: Option<DateTime>, camera: Option<&str>, app: App, rel_dir: &str, opts: &Options) -> String {
    let Some(d) = dated else {
        let dir = clean_rel(rel_dir);
        let folder = undated_folder(opts);
        return if dir.is_empty() { folder } else { format!("{}/{}", folder, dir) };
    };
    let pattern = if validate_layout(&opts.layout).is_ok() { opts.layout.as_str() } else { DEFAULT_LAYOUT };
    let base = render_layout(pattern, d, camera, opts.month_names);
    if opts.separate_apps && app != App::Camera {
        format!("{}/{}", app.folder(), base)
    } else {
        base
    }
}

fn clean_rel(rel: &str) -> String {
    rel.replace('\\', "/")
        .split('/')
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .map(|p| p.trim_end_matches(['.', ' ']).to_string())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

fn rel_dir_of(source: &Path, file: &Path) -> String {
    file.parent().and_then(|p| p.strip_prefix(source).ok()).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default()
}

fn skip_dir(name: &str) -> bool {
    let n = name.to_lowercase();
    n == super::index::DIR
        || n == "$recycle.bin"
        || n == "system volume information"
        || n == ".thumbnails"
        || n == ".trashed"
        || n.starts_with(".trashed-")
}

struct Found {
    path: PathBuf,
    name: String,
    size: u64,
    modified: i64,
    kind: Kind,
}

pub struct Skip {
    rules: Vec<Vec<String>>,
    hidden: bool,
}

impl Skip {
    pub fn new(text: &str, hidden: bool) -> Skip {
        let rules = text
            .split([';', '\n'])
            .map(|r| r.trim().replace('\\', "/").to_lowercase())
            .map(|r| r.split('/').filter(|c| !c.trim().is_empty()).map(|c| c.trim().to_string()).collect::<Vec<_>>())
            .filter(|r| !r.is_empty())
            .collect();
        Skip { rules, hidden }
    }

    pub fn matches(&self, rel: &[String]) -> bool {
        self.rules
            .iter()
            .any(|rule| rule.len() <= rel.len() && rel[rel.len() - rule.len()..].iter().zip(rule).all(|(c, p)| wildcard(p, c)))
    }
}

pub fn wildcard(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

fn is_hidden(e: &walkdir::DirEntry) -> bool {
    if e.file_name().to_string_lossy().starts_with('.') {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if let Ok(m) = e.metadata() {
            return m.file_attributes() & 0x6 != 0;
        }
    }
    false
}

struct Walked {
    path: PathBuf,
    rel: String,
    name: String,
    size: u64,
    modified: i64,
}

fn walk(
    source: &Path,
    opts: &Options,
    cancel: &AtomicBool,
    plan: &mut Plan,
    progress: &mut dyn FnMut(usize),
) -> Result<Vec<Walked>, String> {
    if !source.is_dir() {
        return Err(format!("The folder doesn't exist: {}", source.display()));
    }
    let skip = Skip::new(&opts.skip, opts.skip_hidden);
    let mut skipped: Vec<(PathBuf, String)> = Vec::new();
    let mut out = Vec::new();
    let walker = walkdir::WalkDir::new(source).follow_links(false).sort_by_file_name().into_iter().filter_entry(|e| {
        if e.depth() == 0 {
            return true;
        }
        let name = e.file_name().to_string_lossy();
        if (e.file_type().is_dir() && skip_dir(&name)) || name.ends_with(".mountwise-partial") {
            return false;
        }
        let why = if skip.hidden && is_hidden(e) {
            Some(SKIPPED_HIDDEN)
        } else {
            let rel: Vec<String> = e
                .path()
                .strip_prefix(source)
                .map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect())
                .unwrap_or_default();
            skip.matches(&rel).then_some(SKIPPED_BY_RULE)
        };
        match why {
            Some(why) => {
                skipped.push((e.path().to_path_buf(), why.to_string()));
                false
            }
            None => true,
        }
    });
    for entry in walker {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled.".into());
        }
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                plan.ignored.push((e.path().map(Path::to_path_buf).unwrap_or_default(), format!("could not be read: {}", e)));
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(e) => {
                plan.ignored.push((entry.path().to_path_buf(), format!("could not be read: {}", e)));
                continue;
            }
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let rel = entry.path().strip_prefix(source).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        out.push(Walked {
            path: entry.path().to_path_buf(),
            rel,
            name: entry.file_name().to_string_lossy().into_owned(),
            size: meta.len(),
            modified,
        });
        if out.len().is_multiple_of(200) {
            progress(out.len());
        }
    }
    plan.ignored.extend(skipped);
    progress(out.len());
    Ok(out)
}

pub fn scan_folder(source: &Path, opts: &Options, cancel: &AtomicBool, progress: &mut dyn FnMut(usize)) -> Result<Plan, String> {
    let mut plan = Plan { mode: Mode::Folder, source: source.to_path_buf(), ..Default::default() };
    for w in walk(source, opts, cancel, &mut plan, progress)? {
        let album = w.rel.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
        plan.items.push(Item {
            src: w.path,
            rel_dest: w.rel,
            album,
            size: w.size,
            modified: w.modified,
            kind: media::kind_of(&w.name),
            dated: None,
            camera: None,
            stamp: None,
            relocate: false,
            hash: None,
        });
    }
    plan.items.sort_by_key(|i| i.rel_dest.to_lowercase());
    Ok(plan)
}

pub fn scan(source: &Path, opts: &Options, cancel: &AtomicBool, progress: &mut dyn FnMut(usize)) -> Result<Plan, String> {
    let mut plan =
        Plan { source: source.to_path_buf(), undated: opts.undated, undated_folder: undated_folder(opts), ..Default::default() };
    let mut found: Vec<Found> = Vec::new();
    for w in walk(source, opts, cancel, &mut plan, progress)? {
        let kind = media::kind_of(&w.name);
        if kind == Kind::Other {
            plan.ignored.push((w.path, NOT_MEDIA.into()));
            continue;
        }
        found.push(Found { path: w.path, name: w.name, size: w.size, modified: w.modified, kind });
    }

    let mut groups: BTreeMap<(PathBuf, String), Vec<usize>> = BTreeMap::new();
    for (i, f) in found.iter().enumerate() {
        let dir = f.path.parent().map(Path::to_path_buf).unwrap_or_default();
        groups.entry((dir, media::group_key(&f.name))).or_default().push(i);
    }

    let mut taken: HashSet<String> = HashSet::new();
    let mut checked = 0usize;
    for ((dir, _), mut members) in groups {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled.".into());
        }
        members.sort_by_key(|&i| (found[i].kind, found[i].name.to_lowercase()));
        if members.iter().all(|&i| found[i].kind == Kind::Sidecar) {
            for &i in &members {
                plan.ignored.push((found[i].path.clone(), "an edit or data file without its photo".into()));
            }
            continue;
        }
        let (mut dated, camera) = date_group(&found, &members, opts);
        let rel_dir = rel_dir_of(source, &dir.join("x"));
        let primary = &found[members[0]];
        let app = media::app_of(&rel_dir, &primary.name);
        let real_date = dated.is_some_and(|d| d.source != Source::FileTime);
        let hashes: Vec<Option<String>> = if real_date {
            vec![None; members.len()]
        } else {
            members.iter().map(|&i| super::run::sha256_file(&found[i].path).ok()).collect()
        };
        let entered = if real_date { None } else { entered_date(&found, &members, &hashes, &opts.user_dates) };
        let album = match entered {
            Some(e) => {
                dated = Some(Dated { when: e.when, source: Source::User });
                album_entered(e.when, e.precision, camera.as_deref(), app, opts)
            }
            None => album_of(dated, camera.as_deref(), app, &rel_dir, opts),
        };

        let mut n = 1;
        let names: Vec<String> = loop {
            let candidate: Vec<String> = members.iter().map(|&i| numbered(&found[i].name, n)).collect();
            if candidate.iter().all(|c| !taken.contains(&format!("{}/{}", album, c).to_lowercase())) {
                break candidate;
            }
            n += 1;
        };
        for ((&i, name), hash) in members.iter().zip(names).zip(hashes) {
            taken.insert(format!("{}/{}", album, name).to_lowercase());
            let f = &found[i];
            plan.items.push(Item {
                src: f.path.clone(),
                rel_dest: format!("{}/{}", album, name),
                album: album.clone(),
                size: f.size,
                modified: f.modified,
                kind: f.kind,
                dated,
                camera: camera.clone(),
                stamp: entered.and_then(|e| e.unix),
                relocate: entered.is_some(),
                hash,
            });
        }
        checked += members.len();
        if checked % 200 < members.len() {
            progress(checked);
        }
    }
    plan.items.sort_by_key(|i| (i.album.to_lowercase(), looks_like_copy(file_name(&i.rel_dest)), i.rel_dest.to_lowercase()));
    Ok(plan)
}

pub fn looks_like_copy(name: &str) -> bool {
    let lower = name.to_lowercase();
    let stem = lower.rsplit_once('.').map(|(s, _)| s).unwrap_or(&lower);
    if stem.contains("copy") || stem.contains("kopya") || stem.contains("kopie") || stem.contains("copia") {
        return true;
    }
    stem.strip_suffix(')')
        .and_then(|s| s.rsplit_once(" ("))
        .map(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or(false)
}

pub fn numbered(name: &str, n: usize) -> String {
    if n <= 1 {
        return name.to_string();
    }
    let lower = name.to_lowercase();
    let base_end = lower.find(".supplemental").or_else(|| lower.strip_suffix(".json").map(str::len)).unwrap_or(name.len());
    let cut = name[..base_end].rfind('.').filter(|&i| i > 0).unwrap_or(base_end);
    format!("{} ({}){}", &name[..cut], n, &name[cut..])
}

fn date_group(found: &[Found], members: &[usize], opts: &Options) -> (Option<Dated>, Option<String>) {
    let mut camera = None;
    let mut exif_date = None;
    for &i in members {
        let f = &found[i];
        if matches!(f.kind, Kind::Photo | Kind::Raw) {
            let info = dates::read_exif(&f.path, opts.max_year);
            camera = camera.or(info.camera);
            if exif_date.is_none() {
                exif_date = info.taken;
            }
            if camera.is_some() && exif_date.is_some() {
                break;
            }
        }
    }
    if let Some(d) = exif_date {
        return (Some(Dated { when: d, source: Source::Exif }), camera);
    }
    (date_without_exif(found, members, opts), camera)
}

fn date_without_exif(found: &[Found], members: &[usize], opts: &Options) -> Option<Dated> {
    let max = opts.max_year;
    let mk = |when, source| Some(Dated { when, source });
    for &i in members {
        let f = &found[i];
        if f.kind == Kind::Video {
            if let Some(d) = dates::from_video(&f.path, max, opts.local_offset) {
                return mk(d, Source::Video);
            }
        }
    }
    for &i in members {
        let f = &found[i];
        if f.kind == Kind::Sidecar && f.name.to_lowercase().ends_with(".json") {
            if let Some(d) = dates::from_takeout_json(&f.path, max, opts.local_offset) {
                return mk(d, Source::Takeout);
            }
        }
    }
    for &i in members {
        if let Some(d) = dates::from_filename(&found[i].name, max) {
            return mk(d, Source::FileName);
        }
    }
    if opts.undated != Undated::OriginalFolders {
        let f = &found[members[0]];
        if f.modified > 0 {
            let d = DateTime::from_unix(f.modified + (opts.local_offset)(f.modified));
            if d.year >= 1990 && d.year <= max {
                return mk(d, Source::FileTime);
            }
        }
    }
    None
}

impl Plan {
    pub fn total_bytes(&self) -> u64 {
        self.items.iter().map(|i| i.size).sum()
    }

    fn not_backed_up(&self) -> String {
        if self.ignored.is_empty() {
            return String::new();
        }
        let mut by_reason: BTreeMap<String, usize> = BTreeMap::new();
        for (_, why) in &self.ignored {
            let label = match why.split(':').next().unwrap_or_default() {
                NOT_MEDIA => "not photos or videos",
                SKIPPED_BY_RULE => "matching your skip rules (folders count once)",
                SKIPPED_HIDDEN => "hidden or system files and folders",
                "could not be read" => "could not be read",
                _ => "edit or data files without their photo",
            };
            *by_reason.entry(label.to_string()).or_default() += 1;
        }
        let mut out = String::from("\r\nNot backed up (listed in the full plan):\r\n");
        for (label, n) in by_reason {
            out.push_str(&format!("  {:>8}  {}\r\n", crate::format::thousands(n as u64), label));
        }
        out
    }

    fn folder_summary(&self, dest: &Path) -> String {
        let fmt_n = |n: usize| crate::format::thousands(n as u64);
        let mut out = String::new();
        out.push_str(&format!("From: {}\r\nInto: {}\r\n\r\n", self.source.display(), dest.display()));
        let folders: HashSet<&str> = self.items.iter().map(|i| i.album.as_str()).filter(|a| !a.is_empty()).collect();
        out.push_str(&format!(
            "{} files ({}) in {} folders, copied as they are.\r\n",
            fmt_n(self.items.len()),
            crate::format::bytes(self.total_bytes() as f64),
            fmt_n(folders.len())
        ));
        let mut by_top: BTreeMap<String, (usize, u64)> = BTreeMap::new();
        for it in &self.items {
            let top = match it.rel_dest.split_once('/') {
                Some((first, _)) => format!("{}\\", first),
                None => "(top level)".to_string(),
            };
            let e = by_top.entry(top).or_default();
            e.0 += 1;
            e.1 += it.size;
        }
        out.push_str("\r\nBy folder:\r\n");
        for (k, (n, b)) in &by_top {
            out.push_str(&format!("  {:<24} {:>8} files  {:>10}\r\n", k, fmt_n(*n), crate::format::bytes(*b as f64)));
        }
        out.push_str(&self.not_backed_up());
        out.push_str(
            "\r\nYour folder is only read: nothing in it is moved, renamed or changed. Files that are already\r\n\
             in the backup are skipped. A file that changed is updated, and the previous version is kept in\r\n\
             .mountwise\\versions. Files you delete later stay in the backup.\r\n",
        );
        out
    }

    pub fn summary(&self, dest: &Path) -> String {
        if self.mode == Mode::Folder {
            return self.folder_summary(dest);
        }
        let fmt_n = |n: usize| crate::format::thousands(n as u64);
        let mut out = String::new();
        out.push_str(&format!("From: {}\r\nInto: {}\r\n\r\n", self.source.display(), dest.display()));
        let videos = self.items.iter().filter(|i| i.kind == Kind::Video).count();
        let photos = self.items.iter().filter(|i| matches!(i.kind, Kind::Photo | Kind::Raw)).count();
        out.push_str(&format!(
            "Photos: {}   Videos: {}   Edit/data files: {}\r\n",
            fmt_n(photos),
            fmt_n(videos),
            fmt_n(self.items.len() - photos - videos)
        ));
        out.push_str(&format!(
            "{} photos and videos ({}) go into {} albums.\r\n",
            fmt_n(self.items.len()),
            crate::format::bytes(self.total_bytes() as f64),
            self.albums().len()
        ));

        let mut by_top: BTreeMap<String, (usize, u64)> = BTreeMap::new();
        for it in &self.items {
            let top = top_label(&it.album);
            let e = by_top.entry(top).or_default();
            e.0 += 1;
            e.1 += it.size;
        }
        out.push_str("\r\nBy year and source:\r\n");
        for (k, (n, b)) in &by_top {
            out.push_str(&format!("  {:<24} {:>8} files  {:>10}\r\n", k, fmt_n(*n), crate::format::bytes(*b as f64)));
        }

        let mut by_source: BTreeMap<Option<Source>, usize> = BTreeMap::new();
        for it in &self.items {
            *by_source.entry(it.dated.map(|d| d.source)).or_default() += 1;
        }
        out.push_str("\r\nHow each date was found:\r\n");
        for (s, n) in &by_source {
            let what = s.map(|s| s.describe().to_string()).unwrap_or_else(|| format!("no date: goes to {}", self.undated_folder));
            out.push_str(&format!("  {:<34} {:>8}\r\n", what, fmt_n(*n)));
        }
        if let Some(n) = by_source.get(&Some(Source::FileTime)) {
            let where_to = match self.undated {
                Undated::FileDateMixed => {
                    "They are mixed with the others. Choose the Undated folder in the options to keep them apart.".to_string()
                }
                _ => format!("They go into {}, sorted by that date.", self.undated_folder.replace('/', "\\")),
            };
            out.push_str(&format!(
                "  Note: {} file(s) have no date in their data or name, so their modified date is used.\r\n        That is often the day they were copied. {}\r\n",
                fmt_n(*n),
                where_to
            ));
        }
        let undated = self.items.iter().filter(|i| i.dated.is_none_or(|d| d.source == Source::FileTime)).count();
        if undated > 0 {
            out.push_str(&format!(
                "  {} picture(s) have no real date. If you know when they were taken, press Set dates...\r\n",
                fmt_n(undated)
            ));
        }
        out.push_str(&self.not_backed_up());
        out.push_str(
            "\r\nYour gallery is only read: nothing in it is moved, renamed or changed. Pictures that are\r\n\
             already in the backup (same file name and same content) are skipped while copying.\r\n",
        );
        out
    }

    pub fn albums(&self) -> HashSet<&str> {
        self.items.iter().map(|i| i.album.as_str()).collect()
    }

    pub fn details(&self) -> String {
        let mut out = String::from("Mountwise backup plan\r\n=====================\r\n\r\n");
        if self.mode == Mode::Folder {
            for it in &self.items {
                out.push_str(&format!("    {}  ({})\r\n", it.rel_dest.replace('/', "\\"), crate::format::bytes(it.size as f64)));
            }
            if !self.ignored.is_empty() {
                out.push_str("\r\nNot backed up\r\n");
                for (p, why) in &self.ignored {
                    out.push_str(&format!("    {}  ({})\r\n", p.display(), why));
                }
            }
            return out;
        }
        let mut by_album: BTreeMap<&str, Vec<&Item>> = BTreeMap::new();
        for it in &self.items {
            by_album.entry(&it.album).or_default().push(it);
        }
        for (album, items) in by_album {
            out.push_str(&format!("{}  ({} files)\r\n", album, items.len()));
            for it in items {
                let mut how =
                    it.dated.map(|d| format!("{}, from {}", d.when, d.source.describe())).unwrap_or_else(|| "no date".into());
                if let Some(c) = &it.camera {
                    how.push_str(&format!(", {}", c));
                }
                out.push_str(&format!("    {}  <-  {}  [{}]\r\n", file_name(&it.rel_dest), it.src.display(), how));
            }
        }
        if !self.ignored.is_empty() {
            out.push_str("\r\nNot backed up\r\n");
            for (p, why) in &self.ignored {
                out.push_str(&format!("    {}  ({})\r\n", p.display(), why));
            }
        }
        out
    }
}

fn file_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

fn top_label(album: &str) -> String {
    let mut parts = album.split('/');
    let first = parts.next().unwrap_or_default();
    let second = parts.next().unwrap_or_default();
    let is_year = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    if is_year(first) || !is_year(second) {
        first.to_string()
    } else {
        format!("{} {}", first, second)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::testdata::{self, TempDir};
    use std::collections::HashMap;

    fn opts() -> Options {
        Options { max_year: 2030, undated: Undated::OriginalFolders, ..Options::default() }
    }

    fn parts(s: &str) -> Vec<String> {
        s.to_lowercase().split('/').map(String::from).collect()
    }

    #[test]
    fn wildcards_and_skip_rules() {
        assert!(wildcard("*.tmp", "a.tmp"));
        assert!(wildcard("~$*", "~$draft.docx"));
        assert!(wildcard("img_??.jpg", "img_12.jpg"));
        assert!(!wildcard("img_??.jpg", "img_123.jpg"));
        assert!(wildcard("*", ""));
        assert!(wildcard("a*b*c", "axxbyyc"));
        assert!(!wildcard("a*b", "ac"));
        let skip = Skip::new("Thumbs.db; *.tmp ; WhatsApp\\Media\\*Sent ;\n cache;;", false);
        assert!(skip.matches(&parts("DCIM/Thumbs.db")));
        assert!(skip.matches(&parts("Work/x.TMP")));
        assert!(skip.matches(&parts("Phone/WhatsApp/Media/WhatsApp Images Sent")));
        assert!(!skip.matches(&parts("WhatsApp/Media/WhatsApp Images")));
        assert!(skip.matches(&parts("a/cache")));
        assert!(!skip.matches(&parts("a/cached")));
        assert!(!Skip::new("", true).matches(&parts("anything")));
    }

    #[test]
    fn skip_rules_while_scanning_photos() {
        let g = TempDir::new("skip-photos");
        g.file("DCIM/IMG_20240512_143000.jpg", b"a");
        g.file("DCIM/.thumbs/IMG_20240512_143000.jpg", b"b");
        g.file("DCIM/Thumbs.db", b"c");
        g.file("WhatsApp/Sent/IMG-20240512-WA0001.jpg", b"d");
        g.file("Docs/report.pdf", b"e");
        let mut o = opts();
        o.skip = format!("{}; WhatsApp\\Sent", DEFAULT_SKIP);
        let plan = scan(g.path(), &o, &AtomicBool::new(false), &mut |_| {}).unwrap();
        let dests: Vec<&str> = plan.items.iter().map(|i| i.rel_dest.as_str()).collect();
        assert_eq!(dests, ["2024/2024-05 May/IMG_20240512_143000.jpg"]);
        let why = |end: &str| plan.ignored.iter().find(|(p, _)| p.ends_with(end)).map(|(_, w)| w.as_str());
        assert_eq!(why(".thumbs"), Some(SKIPPED_HIDDEN));
        assert_eq!(why("Thumbs.db"), Some(SKIPPED_BY_RULE));
        assert_eq!(why("Sent"), Some(SKIPPED_BY_RULE));
        assert_eq!(why("report.pdf"), Some(NOT_MEDIA));
        let summary = plan.summary(Path::new("E:/Photos"));
        assert!(summary.contains("matching your skip rules"), "{}", summary);
        assert!(summary.contains("hidden or system"), "{}", summary);

        o.skip = String::new();
        o.skip_hidden = false;
        let all = scan(g.path(), &o, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(all.items.len(), 3);
    }

    #[test]
    fn folder_scan_keeps_the_tree() {
        let g = TempDir::new("folder-scan");
        g.file("a.txt", b"1");
        g.file("Taxes/2024/return.pdf", b"2");
        g.file(".git/config", b"3");
        g.file("Work/~$draft.docx", b"4");
        g.file("Work/notes.tmp", b"5");
        let plan = scan_folder(g.path(), &opts(), &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(plan.mode, Mode::Folder);
        let dests: Vec<(&str, &str)> = plan.items.iter().map(|i| (i.rel_dest.as_str(), i.album.as_str())).collect();
        assert_eq!(dests, [("a.txt", ""), ("Taxes/2024/return.pdf", "Taxes/2024")]);
        assert_eq!(plan.ignored.len(), 3);
        let summary = plan.summary(Path::new("E:/Backup"));
        assert!(summary.contains("2 files"), "{}", summary);
        assert!(summary.contains("Taxes\\"), "{}", summary);
        assert!(plan.details().contains("Taxes\\2024\\return.pdf"));
        assert!(scan_folder(&g.path().join("missing"), &opts(), &AtomicBool::new(false), &mut |_| {}).is_err());
    }

    #[test]
    fn entered_dates_fill_as_many_levels_as_they_know() {
        let d = DateTime::new(2015, 7, 14, 18, 30, 0).unwrap();
        let mut o = opts();
        let a = |p: Precision, o: &Options| album_entered(d, p, None, App::Camera, o);
        assert_eq!(a(Precision::Year, &o), "2015");
        assert_eq!(a(Precision::Month, &o), "2015/2015-07 July");
        assert_eq!(a(Precision::Minute, &o), "2015/2015-07 July");
        o.layout = "{year}/{month_folder}/{date}".into();
        assert_eq!(a(Precision::Month, &o), "2015/2015-07 July");
        assert_eq!(a(Precision::Day, &o), "2015/2015-07 July/2015-07-14");
        o.layout = "{month_folder}".into();
        assert_eq!(a(Precision::Year, &o), "2015");
        assert_eq!(album_entered(d, Precision::Day, None, App::Screenshots, &o), "Screenshots/2015-07 July");
    }

    #[test]
    fn entered_dates_place_undated_pictures() {
        use crate::backup::userdates::{UserDate, UserDates};
        let g = TempDir::new("entered");
        let scan_bytes = testdata::jpeg_without_exif();
        g.file("Old Scans/scan001.jpg", &scan_bytes);
        g.file("Old Scans/scan002.jpg", &testdata::jpeg_with_exif_salted("2001:02:03 04:05:06", 9));
        let mut dates = UserDates::default();
        let hash = crate::backup::run::sha256_file(&g.path().join("Old Scans/scan001.jpg")).unwrap();
        fn plus2(_: i64) -> i64 {
            7200
        }
        dates.by_hash.insert(hash, UserDate::new("1998-08-20 17:45", "scan001.jpg", plus2).unwrap());
        let wrong = crate::backup::run::sha256_file(&g.path().join("Old Scans/scan002.jpg")).unwrap();
        dates.by_hash.insert(wrong, UserDate::new("1990", "scan002.jpg", plus2).unwrap());
        let mut o = opts();
        o.user_dates = std::sync::Arc::new(dates);
        let plan = scan(g.path(), &o, &AtomicBool::new(false), &mut |_| {}).unwrap();
        let one = plan.items.iter().find(|i| i.rel_dest.ends_with("scan001.jpg")).unwrap();
        assert_eq!(one.rel_dest, "1998/1998-08 August/scan001.jpg");
        assert_eq!(one.dated.map(|d| d.source), Some(Source::User));
        assert_eq!(one.stamp, Some(DateTime::new(1998, 8, 20, 15, 45, 0).unwrap().to_unix()));
        assert!(one.relocate);
        let two = plan.items.iter().find(|i| i.rel_dest.ends_with("scan002.jpg")).unwrap();
        assert_eq!(two.rel_dest, "2001/2001-02 February/scan002.jpg", "a real date wins over an entered one");
        assert!(!two.relocate);
        assert!(plan.summary(Path::new("E:/Photos")).contains("date you entered"));
    }

    #[test]
    fn album_paths() {
        let d = DateTime::new(2024, 5, 12, 14, 30, 0);
        let cam = Some("Apple iPhone 13");
        let mut o = opts();
        assert_eq!(album_for(d, cam, App::Camera, "DCIM", &o), "2024/2024-05 May");
        assert_eq!(album_for(d, cam, App::WhatsApp, "", &o), "WhatsApp/2024/2024-05 May");
        o.month_names = MonthNames::Number;
        o.layout = "{year}/{month_folder}/{date}".into();
        assert_eq!(album_for(d, cam, App::Screenshots, "", &o), "Screenshots/2024/2024-05/2024-05-12");
        o.separate_apps = false;
        o.layout = "{year}".into();
        assert_eq!(album_for(d, cam, App::Screenshots, "", &o), "2024");
        assert_eq!(album_for(None, cam, App::Camera, "Old/../Scans/", &o), "Undated/Old/Scans");
        assert_eq!(album_for(None, cam, App::Camera, "", &o), "Undated");
        o.undated_folder = "  No date\\Check ".into();
        assert_eq!(album_for(None, cam, App::Camera, "Scans", &o), "No date/Check/Scans");
        o.undated_folder = "..".into();
        assert_eq!(album_for(None, cam, App::Camera, "", &o), "Undated");
    }

    #[test]
    fn every_ready_made_layout() {
        let d = DateTime::new(2024, 5, 12, 14, 30, 0).unwrap();
        let want = [
            "2024/2024-05 May",
            "2024/2024-05 May/2024-05-12",
            "2024/2024-05-12",
            "2024/05/12",
            "2024/May/12",
            "2024/05 May/12",
            "2024/May",
            "2024-05 May",
            "2024-05-12",
            "2024",
            "2024/Apple iPhone 13",
        ];
        assert_eq!(LAYOUTS.len(), want.len());
        for ((label, pattern), want) in LAYOUTS.iter().zip(want) {
            assert!(validate_layout(pattern).is_ok(), "{}", label);
            assert_eq!(render_layout(pattern, d, Some("Apple iPhone 13"), MonthNames::English), want, "{}", label);
        }
        assert_eq!(render_layout("{year}/{camera}", d, None, MonthNames::English), "2024/Unknown camera");
        assert_eq!(render_layout("{year}/{camera}", d, Some("Weird: Cam?"), MonthNames::English), "2024/Weird- Cam-");
    }

    #[test]
    fn custom_layouts() {
        let d = DateTime::new(2024, 11, 3, 9, 0, 0).unwrap();
        let r = |p: &str, n| render_layout(p, d, None, n);
        assert_eq!(r("{year}\\{month_name}\\{day}", MonthNames::Number), "2024/November/03");
        assert_eq!(r("Photos {year}/{quarter}", MonthNames::English), "Photos 2024/Q4");
        assert_eq!(r("{year}-{month}/{date} trip", MonthNames::English), "2024-11/2024-11-03 trip");
        for bad in ["", "Photos", "{year}/{nope}", "{year", "{year}/../x", "a/b/c/d/e/f/{year}", "{year}?"] {
            assert!(validate_layout(bad).is_err(), "{:?} should be refused", bad);
        }
        for good in ["{year}", "{year}\\{month}", "Pictures/{year}/{month_name}", "{camera}"] {
            assert!(validate_layout(good).is_ok(), "{:?} should be accepted", good);
        }
        let mut o = opts();
        o.layout = "{year}/{month_name}".into();
        assert_eq!(example_path(&o), "2024\\May\\IMG_1234.jpg");
    }

    #[test]
    fn numbering() {
        assert_eq!(numbered("IMG_1.jpg", 1), "IMG_1.jpg");
        assert_eq!(numbered("IMG_1.jpg", 2), "IMG_1 (2).jpg");
        assert_eq!(numbered("IMG_1.jpg.json", 2), "IMG_1 (2).jpg.json");
        assert_eq!(numbered("IMG_1.jpg.supplemental-metadata.json", 3), "IMG_1 (3).jpg.supplemental-metadata.json");
        assert_eq!(numbered("README", 2), "README (2)");
    }

    #[test]
    fn scans_a_realistic_gallery() {
        let g = TempDir::new("gallery");
        g.file("DCIM/Camera/IMG_20200101_000000.jpg", &testdata::jpeg_with_exif_date("2024:05:12 14:30:00"));
        g.file("DCIM/IMG_1234.JPG", &testdata::jpeg_with_exif_date("2023:07:04 20:15:00"));
        g.file("DCIM/IMG_1234.MOV", &testdata::mp4_with_creation(0));
        g.file("DCIM/IMG_1234.AAE", b"<plist/>");
        g.file("DCIM/clip.mp4", &testdata::mp4_with_creation((1_640_995_200i64 + 2_082_844_800) as u32));
        g.file("WhatsApp/Media/WhatsApp Images/IMG-20220315-WA0001.jpg", &testdata::jpeg_without_exif());
        g.file("Pictures/Screenshot_2021-11-02-10-00-00.png", b"png");
        g.file("Takeout/IMG_9.jpg", &testdata::jpeg_without_exif());
        g.file("Takeout/IMG_9.jpg.json", br#"{"photoTakenTime":{"timestamp":"1262304000"}}"#);
        g.file("Old Scans/scan001.jpg", &testdata::jpeg_without_exif());
        g.file("notes.txt", b"hello");
        g.file("DCIM/IMG_5555.AAE", b"<plist/>");
        g.file("A/DSC_1.jpg", &testdata::jpeg_with_exif_salted("2019:06:01 10:00:00", 1));
        g.file("B/DSC_1.jpg", &testdata::jpeg_with_exif_salted("2019:06:02 10:00:00", 2));

        let plan = scan(g.path(), &opts(), &AtomicBool::new(false), &mut |_| {}).unwrap();
        let dest: HashMap<String, Option<Source>> =
            plan.items.iter().map(|i| (i.rel_dest.clone(), i.dated.map(|d| d.source))).collect();
        let want = [
            ("2024/2024-05 May/IMG_20200101_000000.jpg", Some(Source::Exif)),
            ("2023/2023-07 July/IMG_1234.JPG", Some(Source::Exif)),
            ("2023/2023-07 July/IMG_1234.MOV", Some(Source::Exif)),
            ("2023/2023-07 July/IMG_1234.AAE", Some(Source::Exif)),
            ("2022/2022-01 January/clip.mp4", Some(Source::Video)),
            ("WhatsApp/2022/2022-03 March/IMG-20220315-WA0001.jpg", Some(Source::FileName)),
            ("Screenshots/2021/2021-11 November/Screenshot_2021-11-02-10-00-00.png", Some(Source::FileName)),
            ("2010/2010-01 January/IMG_9.jpg", Some(Source::Takeout)),
            ("2010/2010-01 January/IMG_9.jpg.json", Some(Source::Takeout)),
            ("Undated/Old Scans/scan001.jpg", None),
            ("2019/2019-06 June/DSC_1.jpg", Some(Source::Exif)),
            ("2019/2019-06 June/DSC_1 (2).jpg", Some(Source::Exif)),
        ];
        for (path, src) in want {
            assert_eq!(dest.get(path), Some(&src), "{} missing or wrong; plan: {:#?}", path, dest);
        }
        assert_eq!(plan.items.len(), want.len());
        let ignored: Vec<String> =
            plan.ignored.iter().map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert!(ignored.contains(&"notes.txt".to_string()));
        assert!(ignored.contains(&"IMG_5555.AAE".to_string()));
        let summary = plan.summary(Path::new("E:/Photos"));
        assert!(summary.contains("12 photos and videos"), "{}", summary);
        assert!(plan.details().contains("Undated/Old Scans"));
    }

    #[test]
    #[ignore]
    fn print_plan() {
        let dir = std::env::var("MOUNTWISE_SCAN").expect("set MOUNTWISE_SCAN to a folder");
        let plan = scan(Path::new(&dir), &opts(), &AtomicBool::new(false), &mut |_| {}).unwrap();
        for it in &plan.items {
            let src = it.src.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/");
            println!("{}\t{}", it.rel_dest, src);
        }
    }

    #[test]
    fn file_time_fallback_and_cancel() {
        let g = TempDir::new("gallery2");
        g.file("x.jpg", &testdata::jpeg_without_exif());
        g.file("Scans/IMG_20240512_143000.jpg", &testdata::jpeg_without_exif());
        let mut o = opts();
        o.undated = Undated::FileDateSeparate;
        let plan = scan(g.path(), &o, &AtomicBool::new(false), &mut |_| {}).unwrap();
        let x = plan.items.iter().find(|i| i.rel_dest.ends_with("x.jpg")).unwrap();
        assert_eq!(x.dated.map(|d| d.source), Some(Source::FileTime));
        let year = x.dated.unwrap().when.year;
        assert!(x.rel_dest.starts_with(&format!("Undated/{}/{}-", year, year)), "{}", x.rel_dest);
        let named = plan.items.iter().find(|i| i.rel_dest.ends_with("IMG_20240512_143000.jpg")).unwrap();
        assert_eq!(named.rel_dest, "2024/2024-05 May/IMG_20240512_143000.jpg");
        let summary = plan.summary(Path::new("E:/Photos"));
        assert!(summary.contains("They go into Undated"), "{}", summary);
        assert!(summary.contains("Undated "), "{}", summary);

        o.undated = Undated::FileDateMixed;
        let mixed = scan(g.path(), &o, &AtomicBool::new(false), &mut |_| {}).unwrap();
        let x = mixed.items.iter().find(|i| i.rel_dest.ends_with("x.jpg")).unwrap();
        assert!(x.rel_dest.starts_with(&format!("{}/", year)), "{}", x.rel_dest);

        o.undated = Undated::OriginalFolders;
        let folders = scan(g.path(), &o, &AtomicBool::new(false), &mut |_| {}).unwrap();
        let x = folders.items.iter().find(|i| i.rel_dest.ends_with("x.jpg")).unwrap();
        assert_eq!(x.rel_dest, "Undated/x.jpg");
        assert!(scan(g.path(), &o, &AtomicBool::new(true), &mut |_| {}).is_err());
        assert!(scan(&g.path().join("missing"), &o, &AtomicBool::new(false), &mut |_| {}).is_err());
    }
}
