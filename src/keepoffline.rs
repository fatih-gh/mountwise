use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_PROBLEMS: usize = 50;
pub const EVERY_SECS: u64 = 24 * 3600;

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct FolderReport {
    pub folder: String,
    pub files: u64,
    pub bytes: u64,
    pub problems: Vec<String>,
    pub missing: bool,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(default)]
pub struct PassReport {
    pub at: u64,
    pub when: String,
    pub folders: Vec<FolderReport>,
    pub cancelled: bool,
}

impl PassReport {
    pub fn files(&self) -> u64 {
        self.folders.iter().map(|f| f.files).sum()
    }

    pub fn bytes(&self) -> u64 {
        self.folders.iter().map(|f| f.bytes).sum()
    }

    pub fn problems(&self) -> usize {
        self.folders.iter().map(|f| f.problems.len() + usize::from(f.missing)).sum()
    }

    pub fn folder(&self, folder: &str) -> Option<&FolderReport> {
        self.folders.iter().find(|f| same(&f.folder, folder))
    }

    pub fn covers(&self, folders: &[String]) -> bool {
        folders.iter().all(|f| self.folder(f).is_some())
    }

    pub fn due(&self, folders: &[String], now: u64) -> bool {
        !folders.is_empty() && (!self.covers(folders) || now.saturating_sub(self.at) >= EVERY_SECS)
    }
}

pub fn same(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.trim().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    norm(a) == norm(b)
}

pub fn inside(path: &str, root: &str) -> bool {
    let norm = |s: &str| s.trim().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let (p, r) = (norm(path), norm(root));
    !r.is_empty() && (p == r || p.starts_with(&format!("{}\\", r)))
}

fn read_all(path: &Path, cancel: &AtomicBool, buf: &mut [u8]) -> Result<u64, String> {
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(total);
        }
        match f.read(buf) {
            Ok(0) => return Ok(total),
            Ok(n) => total += n as u64,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.to_string()),
        }
    }
}

pub fn read_folder(folder: &str, cancel: &AtomicBool) -> FolderReport {
    let mut rep = FolderReport { folder: folder.to_string(), ..Default::default() };
    let root = Path::new(folder.trim());
    if !root.is_dir() {
        rep.missing = true;
        return rep;
    }
    let mut buf = vec![0u8; 1 << 20];
    for entry in walkdir::WalkDir::new(root) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                if rep.problems.len() < MAX_PROBLEMS {
                    rep.problems.push(e.to_string());
                }
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        match read_all(entry.path(), cancel, &mut buf) {
            Ok(n) => {
                rep.files += 1;
                rep.bytes += n;
            }
            Err(e) => {
                if rep.problems.len() < MAX_PROBLEMS {
                    rep.problems.push(format!("{}: {}", entry.path().display(), e));
                }
            }
        }
    }
    rep
}

pub fn pass(folders: &[String], cancel: &AtomicBool, at: u64, when: &str) -> PassReport {
    let mut rep = PassReport { at, when: when.to_string(), ..Default::default() };
    for f in folders {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        rep.folders.push(read_folder(f, cancel));
    }
    rep.cancelled = cancel.load(Ordering::Relaxed);
    rep
}

pub fn load(file: &Path) -> PassReport {
    std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save(file: &Path, rep: &PassReport) -> Result<(), String> {
    let json = serde_json::to_string_pretty(rep).map_err(|e| e.to_string())?;
    std::fs::write(file, json).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::testdata::TempDir;

    #[test]
    fn reads_every_file_and_reports_missing_folders() {
        let t = TempDir::new("offline");
        let root = t.path().join("Work");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        std::fs::write(root.join("sub").join("b.bin"), vec![7u8; 3 << 20]).unwrap();
        let folders = vec![root.display().to_string(), t.path().join("Gone").display().to_string()];
        let rep = pass(&folders, &AtomicBool::new(false), 100, "2026-12-04 10:00:00");
        assert_eq!((rep.folders[0].files, rep.folders[0].bytes), (2, 5 + (3 << 20)));
        assert!(rep.folders[1].missing);
        assert_eq!((rep.files(), rep.problems(), rep.cancelled), (2, 1, false));
        let file = t.path().join("offline.json");
        save(&file, &rep).unwrap();
        assert_eq!(load(&file), rep);
    }

    #[test]
    fn stops_when_cancelled() {
        let t = TempDir::new("offline-cancel");
        std::fs::write(t.path().join("a.txt"), b"x").unwrap();
        let rep = pass(&[t.path().display().to_string()], &AtomicBool::new(true), 1, "");
        assert!(rep.cancelled);
        assert!(rep.folders.is_empty());
    }

    #[test]
    fn due_once_a_day_or_when_folders_change() {
        let rep = PassReport {
            at: 1_000,
            folders: vec![FolderReport { folder: r"G:\Work".into(), ..Default::default() }],
            ..Default::default()
        };
        let work = vec![r"g:\work\".to_string()];
        assert!(!rep.due(&work, 1_000 + 3600));
        assert!(rep.due(&work, 1_000 + EVERY_SECS));
        assert!(rep.due(&[r"G:\Work".into(), r"G:\Photos".into()], 1_001));
        assert!(!rep.due(&[], 1_000 + EVERY_SECS));
        assert!(PassReport::default().due(&work, 5));
    }

    #[test]
    fn folders_inside_a_drive_or_vault() {
        assert!(inside(r"G:\Work", "G:"));
        assert!(inside(r"g:\work\x", r"G:\Work\"));
        assert!(!inside(r"G:\Workshop", r"G:\Work"));
        assert!(!inside(r"H:\Work", "G:"));
        assert!(!inside(r"G:\Work", ""));
    }
}
