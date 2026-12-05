use super::index::{self, Entry};
use super::run::sha256_file;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Default, Clone)]
pub struct CheckReport {
    pub in_backup: usize,
    pub checked: usize,
    pub bytes: u64,
    pub missing: Vec<String>,
    pub damaged: Vec<String>,
    pub cancelled: bool,
    pub report_file: Option<PathBuf>,
}

impl CheckReport {
    pub fn problems(&self) -> usize {
        self.missing.len() + self.damaged.len()
    }
}

pub fn latest_entries(root: &Path) -> Vec<Entry> {
    let Ok(f) = std::fs::File::open(root.join(index::DIR).join("index.jsonl")) else { return Vec::new() };
    let mut order: Vec<String> = Vec::new();
    let mut latest: HashMap<String, Entry> = HashMap::new();
    for line in BufReader::new(f).lines() {
        let Ok(line) = line else { break };
        let Ok(e) = serde_json::from_str::<Entry>(&line) else { continue };
        let key = e.path.to_lowercase();
        if !latest.contains_key(&key) {
            order.push(key.clone());
        }
        latest.insert(key, e);
    }
    order.into_iter().filter_map(|k| latest.remove(&k)).collect()
}

fn native(rel: &str) -> PathBuf {
    rel.split('/').collect()
}

fn shuffle(n: usize, seed: u64) -> Vec<usize> {
    let mut v: Vec<usize> = (0..n).collect();
    let mut x = seed | 1;
    for i in (1..n).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.swap(i, (x % (i as u64 + 1)) as usize);
    }
    v
}

pub fn check(
    root: &Path,
    max_files: usize,
    max_bytes: u64,
    seed: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> CheckReport {
    let entries = latest_entries(root);
    let mut rep = CheckReport { in_backup: entries.len(), ..Default::default() };
    let mut by_hash: HashMap<&str, Vec<&str>> = HashMap::new();
    for e in &entries {
        by_hash.entry(e.sha256.as_str()).or_default().push(e.path.as_str());
    }
    let order = shuffle(entries.len(), seed);
    let wanted = max_files.min(entries.len());
    for i in order {
        if rep.checked >= wanted || (rep.bytes >= max_bytes && rep.checked > 0) {
            break;
        }
        if cancel.load(Ordering::Relaxed) {
            rep.cancelled = true;
            break;
        }
        let e = &entries[i];
        let file = root.join(native(&e.path));
        rep.checked += 1;
        progress(rep.checked, wanted);
        if !file.is_file() {
            let moved = by_hash
                .get(e.sha256.as_str())
                .is_some_and(|paths| paths.iter().any(|p| *p != e.path && root.join(native(p)).is_file()));
            if !moved {
                rep.missing.push(e.path.clone());
            }
            continue;
        }
        rep.bytes += e.size;
        match sha256_file(&file) {
            Ok(h) if h.eq_ignore_ascii_case(&e.sha256) => {}
            _ => rep.damaged.push(e.path.clone()),
        }
    }
    rep
}

pub fn write_report(root: &Path, stamp: &str, rep: &CheckReport) -> std::io::Result<PathBuf> {
    let mut t = format!("Mountwise backup check, {}\r\n\r\nBackup: {}\r\n\r\n", stamp, root.display());
    t.push_str(&format!("Files in the backup:   {:>8}\r\n", rep.in_backup));
    t.push_str(&format!("Checked (a sample):    {:>8}  ({})\r\n", rep.checked, crate::format::bytes(rep.bytes as f64)));
    t.push_str(&format!("Missing:               {:>8}\r\n", rep.missing.len()));
    t.push_str(&format!("Damaged:               {:>8}\r\n", rep.damaged.len()));
    if rep.cancelled {
        t.push_str("\r\nThe check was stopped before the end.\r\n");
    }
    if !rep.damaged.is_empty() {
        t.push_str("\r\nDamaged (the content is not what was backed up; back the files up again):\r\n");
        for f in &rep.damaged {
            t.push_str(&format!("    {}\r\n", f.replace('/', "\\")));
        }
    }
    if !rep.missing.is_empty() {
        t.push_str("\r\nMissing (deleted from the backup, or not uploaded completely):\r\n");
        for f in &rep.missing {
            t.push_str(&format!("    {}\r\n", f.replace('/', "\\")));
        }
    }
    if rep.problems() == 0 && rep.checked > 0 {
        t.push_str("\r\nEvery checked file is intact.\r\n");
    }
    let dir = root.join(index::DIR).join("reports");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("check {}.txt", stamp.replace(':', ".")));
    std::fs::write(&file, t)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::index::Index;
    use crate::backup::testdata::TempDir;

    fn add(idx: &mut Index, root: &Path, path: &str, content: &[u8]) {
        let file = root.join(native(path));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, content).unwrap();
        let sha256 = sha256_file(&file).unwrap();
        idx.add(Entry { sha256, size: content.len() as u64, path: path.into(), ..Default::default() }).unwrap();
    }

    #[test]
    fn finds_missing_and_damaged_files_but_not_moved_ones() {
        let t = TempDir::new("verify");
        let root = t.path();
        let mut idx = Index::open(root).unwrap();
        add(&mut idx, root, "2024/a.jpg", b"aaa");
        add(&mut idx, root, "2024/b.jpg", b"bbb");
        add(&mut idx, root, "2024/c.jpg", b"ccc");
        add(&mut idx, root, "docs/notes.txt", b"v1");
        add(&mut idx, root, "docs/notes.txt", b"v2, newer");
        add(&mut idx, root, "Undated/scan.jpg", b"scan");
        drop(idx);
        std::fs::write(root.join("2024").join("b.jpg"), b"bit rot").unwrap();
        std::fs::remove_file(root.join("2024").join("c.jpg")).unwrap();
        let mut idx = Index::open(root).unwrap();
        add(&mut idx, root, "1998/scan.jpg", b"scan");
        drop(idx);
        std::fs::remove_file(root.join("Undated").join("scan.jpg")).unwrap();

        assert_eq!(latest_entries(root).len(), 6, "the newer notes.txt replaces the older entry");
        let rep = check(root, 100, u64::MAX, 7, &AtomicBool::new(false), &mut |_, _| {});
        assert_eq!(rep.in_backup, 6);
        assert_eq!(rep.checked, 6);
        assert_eq!(rep.damaged, vec!["2024/b.jpg".to_string()]);
        assert_eq!(rep.missing, vec!["2024/c.jpg".to_string()], "a picture moved to its date folder is not missing");
        let report = write_report(root, "2026-12-04 10:00:00", &rep).unwrap();
        let text = std::fs::read_to_string(report).unwrap();
        assert!(text.contains("2024\\b.jpg") && text.contains("2024\\c.jpg"));
    }

    #[test]
    fn checks_a_limited_sample() {
        let t = TempDir::new("verify-sample");
        let root = t.path();
        let mut idx = Index::open(root).unwrap();
        for i in 0..20 {
            add(&mut idx, root, &format!("f/{}.bin", i), &[i as u8; 10]);
        }
        drop(idx);
        let mut seen = 0;
        let rep = check(root, 5, u64::MAX, 1, &AtomicBool::new(false), &mut |n, of| {
            seen = n;
            assert_eq!(of, 5);
        });
        assert_eq!((rep.checked, seen, rep.problems()), (5, 5, 0));
        let rep = check(root, 100, 25, 1, &AtomicBool::new(false), &mut |_, _| {});
        assert_eq!(rep.checked, 3, "stops once the byte budget is used");
        let a = check(root, 5, u64::MAX, 3, &AtomicBool::new(false), &mut |_, _| {});
        let b = check(root, 5, u64::MAX, 3, &AtomicBool::new(false), &mut |_, _| {});
        assert_eq!((a.checked, b.checked), (5, 5));
        let cancel = AtomicBool::new(true);
        assert!(check(root, 5, u64::MAX, 1, &cancel, &mut |_, _| {}).cancelled);
    }

    #[test]
    fn empty_backup() {
        let t = TempDir::new("verify-empty");
        let rep = check(t.path(), 10, u64::MAX, 1, &AtomicBool::new(false), &mut |_, _| {});
        assert_eq!((rep.in_backup, rep.checked), (0, 0));
    }
}
