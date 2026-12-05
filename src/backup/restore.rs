use super::index;
use super::verify::latest_entries;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, PartialEq)]
pub struct FileItem {
    pub rel: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub enum Target {
    Folder(PathBuf),
    Original(PathBuf),
}

#[derive(Debug, Default, Clone)]
pub struct RestoreReport {
    pub restored: usize,
    pub kept_aside: usize,
    pub failed: Vec<(String, String)>,
    pub cancelled: bool,
}

fn native(rel: &str) -> PathBuf {
    rel.split(['/', '\\']).filter(|p| !p.is_empty() && *p != "..").collect()
}

pub fn versions(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(root.join(index::DIR).join("versions"))
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v.reverse();
    v
}

fn version_root(root: &Path, version: Option<&str>) -> PathBuf {
    match version {
        Some(v) => root.join(index::DIR).join("versions").join(v),
        None => root.to_path_buf(),
    }
}

pub fn files(root: &Path, version: Option<&str>) -> Vec<FileItem> {
    let mut items: Vec<FileItem> = match version {
        None => latest_entries(root).into_iter().map(|e| FileItem { rel: e.path, size: e.size }).collect(),
        Some(_) => {
            let base = version_root(root, version);
            walkdir::WalkDir::new(&base)
                .into_iter()
                .filter_map(Result::ok)
                .filter(|e| e.file_type().is_file())
                .filter_map(|e| {
                    let rel = e.path().strip_prefix(&base).ok()?.to_string_lossy().replace('\\', "/");
                    Some(FileItem { rel, size: e.metadata().map(|m| m.len()).unwrap_or(0) })
                })
                .collect()
        }
    };
    items.sort_by_key(|a| a.rel.to_lowercase());
    items
}

pub fn matching(items: &[FileItem], query: &str) -> Vec<usize> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    items
        .iter()
        .enumerate()
        .filter(|(_, it)| {
            let rel = it.rel.to_lowercase();
            words.iter().all(|w| rel.contains(w.as_str()))
        })
        .map(|(i, _)| i)
        .collect()
}

fn free_name(path: &Path, tag: &str) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let cut = name.rfind('.').filter(|&i| i > 0).unwrap_or(name.len());
    (1..)
        .map(|n| {
            let suffix = if n == 1 { format!(" ({})", tag) } else { format!(" ({} {})", tag, n) };
            path.with_file_name(format!("{}{}{}", &name[..cut], suffix, &name[cut..]))
        })
        .find(|p| !p.exists())
        .unwrap_or_else(|| path.to_path_buf())
}

pub fn restore(root: &Path, version: Option<&str>, rels: &[String], target: &Target, cancel: &AtomicBool) -> RestoreReport {
    let base = version_root(root, version);
    let mut rep = RestoreReport::default();
    for rel in rels {
        if cancel.load(Ordering::Relaxed) {
            rep.cancelled = true;
            break;
        }
        let from = base.join(native(rel));
        let result = (|| -> Result<bool, String> {
            if !from.is_file() {
                return Err("it is not in the backup".into());
            }
            let (to, aside) = match target {
                Target::Folder(dir) => {
                    let to = dir.join(native(rel));
                    (if to.exists() { free_name(&to, "restored") } else { to }, false)
                }
                Target::Original(dir) => {
                    let to = dir.join(native(rel));
                    let mut aside = false;
                    if to.exists() {
                        std::fs::rename(&to, free_name(&to, "before restore"))
                            .map_err(|e| format!("the file that is there now could not be kept aside: {}", e))?;
                        aside = true;
                    }
                    (to, aside)
                }
            };
            if let Some(dir) = to.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::copy(&from, &to).map_err(|e| e.to_string())?;
            let size = std::fs::metadata(&from).map(|m| m.len()).unwrap_or(0);
            if std::fs::metadata(&to).map(|m| m.len()).unwrap_or(u64::MAX) != size {
                return Err("the copy is incomplete".into());
            }
            Ok(aside)
        })();
        match result {
            Ok(aside) => {
                rep.restored += 1;
                if aside {
                    rep.kept_aside += 1;
                }
            }
            Err(e) => rep.failed.push((rel.clone(), e)),
        }
    }
    rep
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::index::{Entry, Index};
    use crate::backup::testdata::TempDir;

    fn put(path: &Path, content: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn backup() -> TempDir {
        let t = TempDir::new("restore");
        let root = t.path();
        put(&root.join("docs/notes.txt"), b"new notes");
        put(&root.join("docs/plan.txt"), b"plan");
        put(&root.join(".mountwise/versions/2026-11-01 10.00.00/docs/notes.txt"), b"old notes");
        put(&root.join(".mountwise/versions/2026-12-01 09.00.00/docs/plan.txt"), b"old plan");
        let mut idx = Index::open(root).unwrap();
        for (p, size) in [("docs/notes.txt", 9), ("docs/plan.txt", 4)] {
            idx.add(Entry { sha256: "x".into(), size, path: p.into(), ..Default::default() }).unwrap();
        }
        t
    }

    #[test]
    fn lists_latest_files_versions_and_searches() {
        let t = backup();
        assert_eq!(versions(t.path()), vec!["2026-12-01 09.00.00".to_string(), "2026-11-01 10.00.00".to_string()]);
        let latest = files(t.path(), None);
        assert_eq!(latest.iter().map(|f| f.rel.as_str()).collect::<Vec<_>>(), vec!["docs/notes.txt", "docs/plan.txt"]);
        let old = files(t.path(), Some("2026-11-01 10.00.00"));
        assert_eq!(old, vec![FileItem { rel: "docs/notes.txt".into(), size: 9 }]);
        assert_eq!(matching(&latest, "NOTES"), vec![0]);
        assert_eq!(matching(&latest, "docs txt"), vec![0, 1]);
        assert_eq!(matching(&latest, ""), vec![0, 1]);
    }

    #[test]
    fn restores_to_a_folder_without_overwriting() {
        let t = backup();
        let out = t.path().join("out");
        put(&out.join("docs/notes.txt"), b"something else");
        let rels = vec!["docs/notes.txt".to_string(), "docs/plan.txt".to_string(), "docs/gone.txt".to_string()];
        let rep = restore(t.path(), None, &rels, &Target::Folder(out.clone()), &AtomicBool::new(false));
        assert_eq!(rep.restored, 2);
        assert_eq!(rep.failed.len(), 1);
        assert_eq!(std::fs::read(out.join("docs/notes.txt")).unwrap(), b"something else");
        assert_eq!(std::fs::read(out.join("docs/notes (restored).txt")).unwrap(), b"new notes");
        assert_eq!(std::fs::read(out.join("docs/plan.txt")).unwrap(), b"plan");
    }

    #[test]
    fn restores_an_old_version_to_the_original_place() {
        let t = backup();
        let source = t.path().join("source");
        put(&source.join("docs/notes.txt"), b"current notes");
        let rels = vec!["docs/notes.txt".to_string()];
        let rep =
            restore(t.path(), Some("2026-11-01 10.00.00"), &rels, &Target::Original(source.clone()), &AtomicBool::new(false));
        assert_eq!((rep.restored, rep.kept_aside), (1, 1));
        assert_eq!(std::fs::read(source.join("docs/notes.txt")).unwrap(), b"old notes");
        assert_eq!(std::fs::read(source.join("docs/notes (before restore).txt")).unwrap(), b"current notes");
        let again =
            restore(t.path(), Some("2026-11-01 10.00.00"), &rels, &Target::Original(source.clone()), &AtomicBool::new(false));
        assert_eq!(again.kept_aside, 1);
        assert!(source.join("docs/notes (before restore 2).txt").is_file());
    }

    #[test]
    fn paths_cannot_escape_the_target() {
        let t = backup();
        let out = t.path().join("out");
        let rep =
            restore(t.path(), None, &["../docs/plan.txt".to_string()], &Target::Folder(out.clone()), &AtomicBool::new(false));
        assert_eq!(rep.restored, 1);
        assert!(out.join("docs/plan.txt").is_file());
    }
}
