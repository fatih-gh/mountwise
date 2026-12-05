use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

pub const DIR: &str = ".mountwise";
const FILE: &str = "index.jsonl";

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Entry {
    pub sha256: String,
    pub size: u64,
    pub path: String,
    #[serde(default)]
    pub source_key: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub added: String,
}

pub struct Index {
    path: PathBuf,
    by_hash: HashMap<String, Vec<(String, String)>>,
    by_source: HashMap<String, String>,
    file: Option<File>,
}

impl Index {
    pub fn open(backup_root: &Path) -> Result<Index, String> {
        let path = backup_root.join(DIR).join(FILE);
        let mut idx = Index { path, by_hash: HashMap::new(), by_source: HashMap::new(), file: None };
        if let Ok(f) = File::open(&idx.path) {
            for line in BufReader::new(f).lines() {
                let Ok(line) = line else { break };
                if let Ok(e) = serde_json::from_str::<Entry>(&line) {
                    idx.remember(&e);
                }
            }
        }
        Ok(idx)
    }

    fn remember(&mut self, e: &Entry) {
        let name = original_name(e).to_lowercase();
        let same = self.by_hash.entry(e.sha256.clone()).or_default();
        if !same.iter().any(|(n, _)| *n == name) {
            same.push((name, e.path.clone()));
        }
        if !e.source_key.is_empty() {
            self.by_source.insert(e.source_key.clone(), e.path.clone());
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.by_hash.values().map(Vec::len).sum()
    }

    pub fn find_duplicate(&self, sha256: &str, file_name: &str) -> Option<&str> {
        let name = file_name.to_lowercase();
        self.by_hash.get(sha256)?.iter().find(|(n, _)| *n == name).map(|(_, p)| p.as_str())
    }

    pub fn find_source(&self, key: &str) -> Option<&str> {
        self.by_source.get(key).map(String::as_str)
    }

    pub fn add(&mut self, e: Entry) -> Result<(), String> {
        if self.file.is_none() {
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                let readme = dir.join("README.txt");
                if !readme.exists() {
                    let _ = std::fs::write(
                        &readme,
                        "This folder belongs to Mountwise's photo backup. index.jsonl lists every backed-up file, so a\r\n\
                         backup can resume and skip pictures that are already here. reports\\ has a report of each backup.\r\n\
                         Deleting it is safe, but the next backup then has to check existing files again.\r\n",
                    );
                }
            }
            self.file = Some(OpenOptions::new().create(true).append(true).open(&self.path).map_err(|e| e.to_string())?);
        }
        let line = serde_json::to_string(&e).map_err(|e| e.to_string())?;
        let f = self.file.as_mut().unwrap();
        writeln!(f, "{}", line).map_err(|e| e.to_string())?;
        f.flush().map_err(|e| e.to_string())?;
        self.remember(&e);
        Ok(())
    }
}

fn original_name(e: &Entry) -> &str {
    if !e.name.is_empty() {
        return &e.name;
    }
    let from_source = e.source_key.split('|').next().unwrap_or_default();
    let from = if from_source.is_empty() { e.path.as_str() } else { from_source };
    from.rsplit(['/', '\\']).next().unwrap_or(from)
}

pub fn source_key(path: &Path, size: u64, modified_secs: i64) -> String {
    format!("{}|{}|{}", path.to_string_lossy().to_lowercase(), size, modified_secs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::testdata::TempDir;

    #[test]
    fn writes_reads_and_survives_damage() {
        let t = TempDir::new("index");
        let mut idx = Index::open(t.path()).unwrap();
        assert_eq!(idx.len(), 0);
        let e = Entry {
            sha256: "ab".into(),
            size: 3,
            path: "2024/a.jpg".into(),
            source_key: "c:/x/a.jpg|3|9".into(),
            name: "A.jpg".into(),
            added: "now".into(),
        };
        idx.add(e).unwrap();
        let old = Entry {
            sha256: "ef".into(),
            size: 1,
            path: "2024/b (2).jpg".into(),
            source_key: "c:\\x\\b.jpg|1|9".into(),
            ..Default::default()
        };
        idx.add(old).unwrap();
        let mut f = OpenOptions::new().append(true).open(t.path().join(DIR).join(FILE)).unwrap();
        write!(f, "{{\"sha256\":\"cd\",\"si").unwrap();
        drop(f);
        let idx = Index::open(t.path()).unwrap();
        assert_eq!(idx.find_duplicate("ab", "a.JPG"), Some("2024/a.jpg"), "same content and name (any case)");
        assert_eq!(idx.find_duplicate("ab", "a copy.jpg"), None, "same content, other name: not a duplicate");
        assert_eq!(idx.find_duplicate("ef", "b.jpg"), Some("2024/b (2).jpg"));
        assert_eq!(idx.find_source("c:/x/a.jpg|3|9"), Some("2024/a.jpg"));
        assert_eq!(idx.find_duplicate("cd", "x"), None);
        assert_eq!(idx.len(), 2);
        assert!(t.path().join(DIR).join("README.txt").exists());
    }
}
