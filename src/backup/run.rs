use super::index::{self, Entry, Index};
use super::plan::{numbered, Item, Mode, Plan};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const PARTIAL: &str = ".mountwise-partial";

pub trait Hooks {
    fn hold(&self) -> Option<String> {
        None
    }
    fn progress(&self, _p: &Progress) {}
}

pub struct NoHooks;
impl Hooks for NoHooks {}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub copied: usize,
    pub copied_bytes: u64,
    pub already_backed_up: usize,
    pub duplicates: usize,
    pub updated: usize,
    pub moved: usize,
    pub failed: usize,
    pub current: String,
    pub waiting: Option<String>,
    pub bytes_per_sec: f64,
}

pub struct Options {
    pub verify: bool,
    pub stamp: String,
    pub keep_versions_days: u32,
}

#[derive(Debug, Default, Clone)]
pub struct Report {
    pub progress: Progress,
    pub cancelled: bool,
    pub failures: Vec<(PathBuf, String)>,
    pub duplicates: Vec<(PathBuf, String)>,
    pub updated: Vec<String>,
    pub moved: Vec<(String, String)>,
    pub report_file: Option<PathBuf>,
    pub versions_removed: usize,
    pub versions_freed: u64,
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

fn copy_hashing(src: &Path, tmp: &Path) -> std::io::Result<String> {
    let mut input = File::open(src)?;
    let mut out = OpenOptions::new().write(true).create(true).truncate(true).open(tmp)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    out.flush()?;
    out.sync_all()?;
    Ok(hex(&h.finalize()))
}

fn to_native(rel: &str) -> PathBuf {
    rel.split('/').collect()
}

pub fn run(plan: &Plan, dest_root: &Path, opts: &Options, hooks: &dyn Hooks, cancel: &AtomicBool, pause: &AtomicBool) -> Report {
    let mut rep = Report::default();
    let p = &mut rep.progress;
    p.files_total = plan.items.len();
    p.bytes_total = plan.total_bytes();
    let started = Instant::now();

    let mut idx = match Index::open(dest_root) {
        Ok(i) => i,
        Err(e) => {
            rep.failures.push((dest_root.to_path_buf(), format!("the backup's index could not be read: {}", e)));
            return rep;
        }
    };

    for item in &plan.items {
        loop {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let wait = if pause.load(Ordering::Relaxed) { Some("Paused".to_string()) } else { hooks.hold() };
            match wait {
                Some(reason) => {
                    if rep.progress.waiting.as_deref() != Some(reason.as_str()) {
                        rep.progress.waiting = Some(reason);
                        hooks.progress(&rep.progress);
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
                None => break,
            }
        }
        if cancel.load(Ordering::Relaxed) {
            rep.cancelled = true;
            break;
        }
        rep.progress.waiting = None;
        rep.progress.current = item.rel_dest.clone();
        hooks.progress(&rep.progress);

        let result = match plan.mode {
            Mode::Photos => back_up_one(item, dest_root, opts, &mut idx),
            Mode::Folder => mirror_one(item, dest_root, opts, &mut idx),
        };
        match result {
            Ok(Outcome::Copied) => {
                rep.progress.copied += 1;
                rep.progress.copied_bytes += item.size;
            }
            Ok(Outcome::Updated) => {
                rep.progress.updated += 1;
                rep.progress.copied_bytes += item.size;
                rep.updated.push(item.rel_dest.clone());
            }
            Ok(Outcome::AlreadyBackedUp) => rep.progress.already_backed_up += 1,
            Ok(Outcome::Moved(from)) => {
                rep.progress.moved += 1;
                rep.moved.push((from, item.rel_dest.clone()));
            }
            Ok(Outcome::Duplicate(of)) => {
                rep.progress.duplicates += 1;
                rep.duplicates.push((item.src.clone(), of));
            }
            Err(e) => {
                rep.progress.failed += 1;
                rep.failures.push((item.src.clone(), e));
            }
        }
        rep.progress.files_done += 1;
        rep.progress.bytes_done += item.size;
        let secs = started.elapsed().as_secs_f64();
        if secs > 0.5 {
            rep.progress.bytes_per_sec = rep.progress.copied_bytes as f64 / secs;
        }
        hooks.progress(&rep.progress);
    }
    rep.progress.current.clear();
    if !rep.cancelled && opts.keep_versions_days > 0 {
        let (n, bytes) = prune_versions(dest_root, &opts.stamp, opts.keep_versions_days);
        rep.versions_removed = n;
        rep.versions_freed = bytes;
    }
    rep.report_file = write_report(plan, dest_root, opts, &rep).ok();
    hooks.progress(&rep.progress);
    rep
}

enum Outcome {
    Copied,
    Updated,
    Moved(String),
    AlreadyBackedUp,
    Duplicate(String),
}

fn back_up_one(item: &Item, dest_root: &Path, opts: &Options, idx: &mut Index) -> Result<Outcome, String> {
    let key = index::source_key(&item.src, item.size, item.modified);
    if let Some(at) = idx.find_source(&key) {
        if dest_root.join(to_native(at)).is_file() {
            if item.relocate && !at.eq_ignore_ascii_case(&item.rel_dest) {
                let at = at.to_string();
                let hash = sha256_file(&item.src).map_err(|e| format!("could not be read: {}", e))?;
                return relocate(&at, item, &hash, &key, dest_root, opts, idx);
            }
            return Ok(Outcome::AlreadyBackedUp);
        }
    }
    let hash = sha256_file(&item.src).map_err(|e| format!("could not be read: {}", e))?;
    let original = item.src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(at) = idx.find_duplicate(&hash, &original) {
        if dest_root.join(to_native(at)).is_file() {
            let at = at.to_string();
            if at.eq_ignore_ascii_case(&item.rel_dest) {
                return Ok(Outcome::AlreadyBackedUp);
            }
            if item.relocate {
                return relocate(&at, item, &hash, &key, dest_root, opts, idx);
            }
            return Ok(Outcome::Duplicate(at));
        }
    }

    let (album, name) = item.rel_dest.rsplit_once('/').unwrap_or(("", item.rel_dest.as_str()));
    let mut chosen = None;
    for n in 1..10_000 {
        let rel = if album.is_empty() { numbered(name, n) } else { format!("{}/{}", album, numbered(name, n)) };
        let target = dest_root.join(to_native(&rel));
        match std::fs::metadata(&target) {
            Err(_) => {
                chosen = Some((rel, target));
                break;
            }
            Ok(m) if m.len() == item.size && sha256_file(&target).map(|h| h == hash).unwrap_or(false) => {
                idx.add(entry(&hash, item, &rel, &key, opts)).map_err(|e| format!("the index could not be updated: {}", e))?;
                return Ok(Outcome::AlreadyBackedUp);
            }
            Ok(_) => continue,
        }
    }
    let (rel, target) = chosen.ok_or("no free file name was found")?;

    let tmp = copy_verified(item, &target, &hash, opts)?;
    if target.exists() {
        let _ = std::fs::remove_file(&tmp);
        return Err("a file with this name appeared while copying".to_string());
    }
    if let Err(e) = std::fs::rename(&tmp, &target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("the copy could not be renamed: {}", e));
    }
    idx.add(entry(&hash, item, &rel, &key, opts)).map_err(|e| format!("copied, but the index could not be updated: {}", e))?;
    Ok(Outcome::Copied)
}

fn copy_verified(item: &Item, target: &Path, hash: &str, opts: &Options) -> Result<PathBuf, String> {
    let folder = target.parent().ok_or("bad destination")?;
    std::fs::create_dir_all(folder).map_err(|e| format!("the folder could not be created: {}", e))?;
    let tmp = target.with_file_name(format!("{}{}", target.file_name().unwrap_or_default().to_string_lossy(), PARTIAL));
    let result = (|| {
        let copied = copy_hashing(&item.src, &tmp).map_err(|e| format!("copying failed: {}", e))?;
        if copied != hash {
            return Err("the original changed while it was being copied; it will be tried again next time".to_string());
        }
        if opts.verify {
            let back = sha256_file(&tmp).map_err(|e| format!("the copy could not be read back: {}", e))?;
            if back != hash {
                return Err("the copy didn't match the original when read back".to_string());
            }
        }
        set_file_time(&tmp, item.stamp.unwrap_or(item.modified));
        Ok(())
    })();
    match result {
        Ok(()) => Ok(tmp),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn set_file_time(path: &Path, unix: i64) {
    if let Ok(f) = OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(unix.max(0) as u64));
    }
}

fn relocate(
    at: &str,
    item: &Item,
    hash: &str,
    key: &str,
    dest_root: &Path,
    opts: &Options,
    idx: &mut Index,
) -> Result<Outcome, String> {
    let (album, name) = item.rel_dest.rsplit_once('/').unwrap_or(("", item.rel_dest.as_str()));
    let from = dest_root.join(to_native(at));
    for n in 1..10_000 {
        let rel = if album.is_empty() { numbered(name, n) } else { format!("{}/{}", album, numbered(name, n)) };
        let target = dest_root.join(to_native(&rel));
        match std::fs::metadata(&target) {
            Err(_) => {
                let folder = target.parent().ok_or("bad destination")?;
                std::fs::create_dir_all(folder).map_err(|e| format!("the folder could not be created: {}", e))?;
                std::fs::rename(&from, &target).map_err(|e| format!("it could not be moved to its new folder: {}", e))?;
                if let Some(t) = item.stamp {
                    set_file_time(&target, t);
                }
                idx.add(entry(hash, item, &rel, key, opts))
                    .map_err(|e| format!("moved, but the index could not be updated: {}", e))?;
                return Ok(Outcome::Moved(at.to_string()));
            }
            Ok(m) if m.len() == item.size && sha256_file(&target).map(|h| h == hash).unwrap_or(false) => {
                idx.add(entry(hash, item, &rel, key, opts)).map_err(|e| format!("the index could not be updated: {}", e))?;
                return Ok(Outcome::AlreadyBackedUp);
            }
            Ok(_) => continue,
        }
    }
    Err("no free file name was found in its new folder".into())
}

pub fn versions_dir(dest_root: &Path, stamp: &str) -> PathBuf {
    dest_root.join(index::DIR).join("versions").join(stamp.replace(':', "."))
}

fn day_number(text: &str) -> Option<i64> {
    let y = text.get(..4)?.parse().ok()?;
    let m = text.get(5..7)?.parse().ok()?;
    let d = text.get(8..10)?.parse().ok()?;
    Some(super::time::DateTime::date(y, m, d)?.to_unix().div_euclid(86400))
}

pub fn prune_versions(dest_root: &Path, stamp: &str, keep_days: u32) -> (usize, u64) {
    let Some(today) = day_number(stamp) else { return (0, 0) };
    let current = versions_dir(dest_root, stamp);
    let Ok(entries) = std::fs::read_dir(dest_root.join(index::DIR).join("versions")) else { return (0, 0) };
    let mut removed = 0;
    let mut freed = 0;
    for e in entries.flatten() {
        let path = e.path();
        if path == current || !path.is_dir() {
            continue;
        }
        let Some(day) = day_number(&e.file_name().to_string_lossy()) else { continue };
        if today - day <= keep_days as i64 {
            continue;
        }
        let size: u64 = walkdir::WalkDir::new(&path)
            .into_iter()
            .filter_map(Result::ok)
            .filter_map(|f| f.metadata().ok())
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .sum();
        if std::fs::remove_dir_all(&path).is_ok() {
            removed += 1;
            freed += size;
        }
    }
    (removed, freed)
}

fn mirror_one(item: &Item, dest_root: &Path, opts: &Options, idx: &mut Index) -> Result<Outcome, String> {
    let key = index::source_key(&item.src, item.size, item.modified);
    let target = dest_root.join(to_native(&item.rel_dest));
    if idx.find_source(&key).is_some_and(|at| at.eq_ignore_ascii_case(&item.rel_dest)) && target.is_file() {
        return Ok(Outcome::AlreadyBackedUp);
    }
    let hash = sha256_file(&item.src).map_err(|e| format!("could not be read: {}", e))?;
    let existing = std::fs::metadata(&target).ok();
    if let Some(m) = &existing {
        if m.is_dir() {
            return Err("the backup has a folder with this file's name".to_string());
        }
        if m.len() == item.size && sha256_file(&target).map(|h| h == hash).unwrap_or(false) {
            idx.add(entry(&hash, item, &item.rel_dest, &key, opts))
                .map_err(|e| format!("the index could not be updated: {}", e))?;
            return Ok(Outcome::AlreadyBackedUp);
        }
    }
    let tmp = copy_verified(item, &target, &hash, opts)?;
    let outcome = if existing.is_some() {
        let old = versions_dir(dest_root, &opts.stamp).join(to_native(&item.rel_dest));
        let moved = old.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::rename(&target, &old).is_ok();
        if !moved {
            let _ = std::fs::remove_file(&tmp);
            return Err("the previous version could not be moved aside, so nothing was changed".to_string());
        }
        if let Err(e) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::rename(&old, &target);
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("the copy could not be renamed: {}", e));
        }
        Outcome::Updated
    } else {
        if let Err(e) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("the copy could not be renamed: {}", e));
        }
        Outcome::Copied
    };
    idx.add(entry(&hash, item, &item.rel_dest, &key, opts))
        .map_err(|e| format!("copied, but the index could not be updated: {}", e))?;
    Ok(outcome)
}

fn entry(hash: &str, item: &Item, rel: &str, key: &str, opts: &Options) -> Entry {
    Entry {
        sha256: hash.to_string(),
        size: item.size,
        path: rel.to_string(),
        source_key: key.to_string(),
        name: item.src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        added: opts.stamp.clone(),
    }
}

fn write_report(plan: &Plan, dest_root: &Path, opts: &Options, rep: &Report) -> std::io::Result<PathBuf> {
    let p = &rep.progress;
    let mut t = String::new();
    let kind = if plan.mode == Mode::Folder { "folder" } else { "photo" };
    t.push_str(&format!("Mountwise {} backup, {}\r\n\r\n", kind, opts.stamp));
    t.push_str(&format!("From: {}\r\nInto: {}\r\n\r\n", plan.source.display(), dest_root.display()));
    if rep.cancelled {
        t.push_str("STOPPED before the end. Start the backup again to continue; finished files are kept.\r\n\r\n");
    }
    t.push_str(&format!("Copied and verified:        {:>8}  ({})\r\n", p.copied, crate::format::bytes(p.copied_bytes as f64)));
    if plan.mode == Mode::Folder {
        t.push_str(&format!("Updated, old version kept:  {:>8}\r\n", p.updated));
    }
    if p.moved > 0 {
        t.push_str(&format!("Moved to their new folder:  {:>8}\r\n", p.moved));
    }
    t.push_str(&format!("Already in the backup:      {:>8}\r\n", p.already_backed_up));
    if plan.mode == Mode::Photos {
        t.push_str(&format!("Duplicates (same name and content): {:>3}\r\n", p.duplicates));
    }
    t.push_str(&format!("Failed:                     {:>8}\r\n", p.failed));
    if rep.versions_removed > 0 {
        t.push_str(&format!(
            "Old versions removed:       {:>8}  ({}; versions are kept for {} days)\r\n",
            rep.versions_removed,
            crate::format::bytes(rep.versions_freed as f64),
            opts.keep_versions_days
        ));
    }
    t.push_str(&format!("Not backed up:              {:>8}  (see the plan)\r\n", plan.ignored.len()));
    if !rep.failures.is_empty() {
        t.push_str("\r\nFailed (nothing was changed in your files; they are tried again next time):\r\n");
        for (f, why) in &rep.failures {
            t.push_str(&format!("    {}: {}\r\n", f.display(), why));
        }
    }
    if !rep.updated.is_empty() {
        t.push_str(&format!(
            "\r\nUpdated (the previous versions are in {}):\r\n",
            versions_dir(dest_root, &opts.stamp).strip_prefix(dest_root).unwrap_or(Path::new("")).display()
        ));
        for f in &rep.updated {
            t.push_str(&format!("    {}\r\n", f.replace('/', "\\")));
        }
    }
    if !rep.moved.is_empty() {
        t.push_str("\r\nMoved to the folder for the date you entered:\r\n");
        for (from, to) in &rep.moved {
            t.push_str(&format!("    {}  ->  {}\r\n", from.replace('/', "\\"), to.replace('/', "\\")));
        }
    }
    if !rep.duplicates.is_empty() {
        t.push_str("\r\nSkipped because a picture with the same name and the same content is already in the backup:\r\n");
        for (f, at) in &rep.duplicates {
            t.push_str(&format!("    {}  =  {}\r\n", f.display(), at));
        }
    }
    let dir = dest_root.join(index::DIR).join("reports");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("backup {}.txt", opts.stamp.replace(':', ".")));
    std::fs::write(&file, t)?;
    Ok(file)
}

pub fn encrypted_size(n: u64) -> u64 {
    88 + n + n.div_ceil(32 * 1024) * 48
}

pub fn bytes_to_add(plan: &Plan, dest_root: &Path, encrypted: bool) -> u64 {
    let idx = Index::open(dest_root).ok();
    plan.items
        .iter()
        .filter(|it| {
            let key = index::source_key(&it.src, it.size, it.modified);
            idx.as_ref().and_then(|i| i.find_source(&key)).is_none()
        })
        .map(|it| if encrypted { encrypted_size(it.size) } else { it.size })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::plan::{scan, Options as PlanOptions};
    use crate::backup::testdata::{self, TempDir};

    fn opts() -> Options {
        Options { verify: true, stamp: "2026-12-02 10.00.00".into(), keep_versions_days: 90 }
    }

    fn plan_of(g: &TempDir) -> Plan {
        let o = PlanOptions { max_year: 2030, undated: crate::backup::plan::Undated::OriginalFolders, ..PlanOptions::default() };
        scan(g.path(), &o, &AtomicBool::new(false), &mut |_| {}).unwrap()
    }

    fn files_under(root: &Path) -> Vec<String> {
        let mut v: Vec<String> = walkdir::WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .map(|e| e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"))
            .filter(|p| !p.starts_with(".mountwise"))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn backs_up_verifies_resumes_and_skips_duplicates() {
        let g = TempDir::new("src");
        let d = TempDir::new("dst");
        let a = testdata::jpeg_with_exif_salted("2024:05:12 14:30:00", 1);
        g.file("Camera/IMG_1.jpg", &a);
        g.file("Camera/IMG_2.jpg", &testdata::jpeg_with_exif_salted("2024:05:13 09:00:00", 2));
        g.file("Copies/IMG_1 copy.jpg", &a);
        g.file("Other/IMG_1.jpg", &a);
        g.file("Screenshot_2023-01-02-03-04-05.png", b"png bytes");
        let before: Vec<(String, Vec<u8>)> =
            files_under(g.path()).into_iter().map(|p| (p.clone(), std::fs::read(g.path().join(&p)).unwrap())).collect();

        let plan = plan_of(&g);
        let rep = run(&plan, d.path(), &opts(), &NoHooks, &AtomicBool::new(false), &AtomicBool::new(false));
        assert_eq!(rep.progress.copied, 4, "{:?}", rep.failures);
        assert_eq!(rep.progress.duplicates, 1);
        assert_eq!(rep.progress.failed, 0);
        assert_eq!(
            files_under(d.path()),
            vec![
                "2024/2024-05 May/IMG_1 copy.jpg".to_string(),
                "2024/2024-05 May/IMG_1.jpg".to_string(),
                "2024/2024-05 May/IMG_2.jpg".to_string(),
                "Screenshots/2023/2023-01 January/Screenshot_2023-01-02-03-04-05.png".to_string(),
            ]
        );
        assert_eq!(std::fs::read(d.path().join("2024/2024-05 May/IMG_1.jpg")).unwrap(), a);
        assert_eq!(std::fs::read(d.path().join("2024/2024-05 May/IMG_1 copy.jpg")).unwrap(), a);
        let report = std::fs::read_to_string(rep.report_file.unwrap()).unwrap();
        assert!(report.contains("Copied and verified:               4"), "{}", report);
        assert!(report.contains("Duplicates (same name and content):   1"), "{}", report);

        for (p, data) in &before {
            assert_eq!(&std::fs::read(g.path().join(p)).unwrap(), data, "{} changed", p);
        }

        let again = run(&plan_of(&g), d.path(), &opts(), &NoHooks, &AtomicBool::new(false), &AtomicBool::new(false));
        assert_eq!(again.progress.copied, 0);
        assert_eq!(again.progress.already_backed_up, 4);
        assert_eq!(again.progress.duplicates, 1);
    }

    #[test]
    fn space_counts_only_files_not_backed_up_yet() {
        let g = TempDir::new("space-src");
        let d = TempDir::new("space-dst");
        g.file("Camera/IMG_1.jpg", &testdata::jpeg_with_exif_salted("2024:05:12 14:30:00", 1));
        g.file("Camera/IMG_2.jpg", &testdata::jpeg_with_exif_salted("2024:05:13 09:00:00", 2));
        let plan = plan_of(&g);
        assert_eq!(bytes_to_add(&plan, d.path(), false), plan.total_bytes());
        let sealed: u64 = plan.items.iter().map(|i| encrypted_size(i.size)).sum();
        assert_eq!(bytes_to_add(&plan, d.path(), true), sealed);
        run(&plan, d.path(), &opts(), &NoHooks, &AtomicBool::new(false), &AtomicBool::new(false));
        assert_eq!(bytes_to_add(&plan_of(&g), d.path(), false), 0);
        let new = testdata::jpeg_with_exif_salted("2024:05:14 09:00:00", 3);
        g.file("Camera/IMG_3.jpg", &new);
        assert_eq!(bytes_to_add(&plan_of(&g), d.path(), false), new.len() as u64);
        assert_eq!(encrypted_size(0), 88);
        assert_eq!(encrypted_size(32 * 1024), 88 + 32 * 1024 + 48);
        assert_eq!(encrypted_size(32 * 1024 + 1), 88 + 32 * 1024 + 1 + 96);
    }

    #[test]
    fn folder_backup_mirrors_and_keeps_old_versions() {
        let g = TempDir::new("mirror-src");
        let d = TempDir::new("mirror-dst");
        g.file("a.txt", b"one");
        g.file("Taxes/2024/return.pdf", b"pdf");
        g.file("Work/~$lock.docx", b"lock");
        let folder = |g: &TempDir| {
            crate::backup::plan::scan_folder(g.path(), &PlanOptions::default(), &AtomicBool::new(false), &mut |_| {}).unwrap()
        };
        let go = |plan: &Plan| run(plan, d.path(), &opts(), &NoHooks, &AtomicBool::new(false), &AtomicBool::new(false));

        let first = go(&folder(&g));
        assert_eq!((first.progress.copied, first.progress.failed), (2, 0), "{:?}", first.failures);
        assert_eq!(files_under(d.path()), ["Taxes/2024/return.pdf", "a.txt"]);

        let second = go(&folder(&g));
        assert_eq!((second.progress.copied, second.progress.already_backed_up, second.progress.updated), (0, 2, 0));

        g.file("a.txt", b"two!");
        let third = go(&folder(&g));
        assert_eq!((third.progress.copied, third.progress.already_backed_up, third.progress.updated), (0, 1, 1));
        assert_eq!(std::fs::read(d.path().join("a.txt")).unwrap(), b"two!");
        let old = versions_dir(d.path(), &opts().stamp).join("a.txt");
        assert_eq!(std::fs::read(&old).unwrap(), b"one");
        let report = std::fs::read_to_string(third.report_file.unwrap()).unwrap();
        assert!(report.contains("Mountwise folder backup"), "{}", report);
        assert!(report.contains("Updated, old version kept:         1"), "{}", report);
        assert!(!report.contains("Duplicates"), "{}", report);

        std::fs::remove_dir_all(g.path().join("Taxes")).unwrap();
        let fourth = go(&folder(&g));
        assert_eq!(fourth.progress.copied + fourth.progress.updated, 0);
        assert!(d.path().join("Taxes/2024/return.pdf").is_file());

        std::fs::create_dir_all(d.path().join("b.txt")).unwrap();
        g.file("b.txt", b"file");
        let clash = go(&folder(&g));
        assert_eq!(clash.progress.failed, 1);
    }

    #[test]
    fn entered_dates_move_undated_backups_and_set_their_time() {
        use crate::backup::userdates::{UserDate, UserDates};
        let g = TempDir::new("move-src");
        let d = TempDir::new("move-dst");
        let bytes = testdata::jpeg_without_exif();
        g.file("Scans/scan001.jpg", &bytes);
        let go = |o: &PlanOptions| {
            let plan = scan(g.path(), o, &AtomicBool::new(false), &mut |_| {}).unwrap();
            run(&plan, d.path(), &opts(), &NoHooks, &AtomicBool::new(false), &AtomicBool::new(false))
        };
        let mut o =
            PlanOptions { max_year: 2030, undated: crate::backup::plan::Undated::OriginalFolders, ..PlanOptions::default() };
        let first = go(&o);
        assert_eq!(first.progress.copied, 1);
        assert_eq!(files_under(d.path()), ["Undated/Scans/scan001.jpg"]);

        fn utc(_: i64) -> i64 {
            0
        }
        let mut dates = UserDates::default();
        dates.by_hash.insert(
            sha256_file(&g.path().join("Scans/scan001.jpg")).unwrap(),
            UserDate::new("1998-08-20 17:45", "scan001.jpg", utc).unwrap(),
        );
        o.user_dates = std::sync::Arc::new(dates);
        let second = go(&o);
        assert_eq!((second.progress.moved, second.progress.copied, second.progress.failed), (1, 0, 0), "{:?}", second.failures);
        assert_eq!(files_under(d.path()), ["1998/1998-08 August/scan001.jpg"]);
        let moved = d.path().join("1998/1998-08 August/scan001.jpg");
        assert_eq!(std::fs::read(&moved).unwrap(), bytes);
        let mtime =
            std::fs::metadata(&moved).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        assert_eq!(mtime as i64, crate::backup::time::DateTime::new(1998, 8, 20, 17, 45, 0).unwrap().to_unix());
        let report = std::fs::read_to_string(second.report_file.unwrap()).unwrap();
        assert!(report.contains("Moved to their new folder:         1"), "{}", report);

        let third = go(&o);
        assert_eq!((third.progress.moved, third.progress.copied, third.progress.already_backed_up), (0, 0, 1));

        let fresh = TempDir::new("move-fresh");
        let plan = scan(g.path(), &o, &AtomicBool::new(false), &mut |_| {}).unwrap();
        let rep = run(&plan, fresh.path(), &opts(), &NoHooks, &AtomicBool::new(false), &AtomicBool::new(false));
        assert_eq!(rep.progress.copied, 1);
        let stamped = fresh.path().join("1998/1998-08 August/scan001.jpg");
        let mtime =
            std::fs::metadata(&stamped).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        assert_eq!(mtime as i64, crate::backup::time::DateTime::new(1998, 8, 20, 17, 45, 0).unwrap().to_unix());
    }

    #[test]
    fn never_overwrites_a_different_file_and_adopts_identical_ones() {
        let g = TempDir::new("src2");
        let d = TempDir::new("dst2");
        let mine = testdata::jpeg_with_exif_salted("2024:05:12 14:30:00", 7);
        g.file("IMG_1.jpg", &mine);
        g.file("IMG_2.jpg", &testdata::jpeg_with_exif_salted("2024:05:12 15:00:00", 8));
        d.file("2024/2024-05 May/IMG_1.jpg", b"someone else's picture");
        d.file("2024/2024-05 May/IMG_2.jpg", &testdata::jpeg_with_exif_salted("2024:05:12 15:00:00", 8));

        let rep = run(&plan_of(&g), d.path(), &opts(), &NoHooks, &AtomicBool::new(false), &AtomicBool::new(false));
        assert_eq!(rep.progress.copied, 1);
        assert_eq!(rep.progress.already_backed_up, 1);
        assert_eq!(std::fs::read(d.path().join("2024/2024-05 May/IMG_1.jpg")).unwrap(), b"someone else's picture");
        assert_eq!(std::fs::read(d.path().join("2024/2024-05 May/IMG_1 (2).jpg")).unwrap(), mine);
        assert!(files_under(d.path()).iter().all(|p| !p.ends_with(PARTIAL)));
    }

    #[test]
    fn cancel_and_hold() {
        struct HoldOnce(std::cell::Cell<u32>);
        impl Hooks for HoldOnce {
            fn hold(&self) -> Option<String> {
                let n = self.0.get();
                self.0.set(n + 1);
                (n < 1).then(|| "Waiting for uploads".to_string())
            }
        }
        let g = TempDir::new("src3");
        let d = TempDir::new("dst3");
        g.file("IMG_20240101_000000.jpg", b"one");
        g.file("IMG_20240102_000000.jpg", b"two");
        let rep = run(
            &plan_of(&g),
            d.path(),
            &opts(),
            &HoldOnce(std::cell::Cell::new(0)),
            &AtomicBool::new(false),
            &AtomicBool::new(false),
        );
        assert_eq!(rep.progress.copied, 2);

        let d2 = TempDir::new("dst4");
        let rep = run(&plan_of(&g), d2.path(), &opts(), &NoHooks, &AtomicBool::new(true), &AtomicBool::new(false));
        assert!(rep.cancelled);
        assert_eq!(rep.progress.copied, 0);
    }

    #[test]
    fn old_versions_are_removed_after_the_kept_days() {
        let d = TempDir::new("prune");
        let versions = d.path().join(index::DIR).join("versions");
        for (name, size) in [("2026-01-05 09.00.00", 300), ("2026-11-30 10.00.00", 20), ("2026-12-02 10.00.00", 5), ("notes", 7)]
        {
            std::fs::create_dir_all(versions.join(name).join("sub")).unwrap();
            std::fs::write(versions.join(name).join("sub").join("a.txt"), vec![1u8; size]).unwrap();
        }
        assert_eq!(prune_versions(d.path(), "2026-12-02 10:00:00", 90), (1, 300));
        assert!(!versions.join("2026-01-05 09.00.00").exists());
        assert!(versions.join("2026-11-30 10.00.00").exists(), "recent versions are kept");
        assert!(versions.join("2026-12-02 10.00.00").exists(), "this backup's versions are kept");
        assert!(versions.join("notes").exists(), "folders that aren't backup dates are left alone");
        assert_eq!(prune_versions(d.path(), "2026-12-02 10:00:00", 1), (1, 20));
        assert_eq!(prune_versions(d.path().join("missing").as_path(), "2026-12-02 10:00:00", 1), (0, 0));
    }
}
