use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;

static PATH: OnceLock<PathBuf> = OnceLock::new();
const MAX_BYTES: u64 = 2 * 1024 * 1024;

pub fn init(path: PathBuf) {
    if std::fs::metadata(&path).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        let _ = std::fs::rename(&path, path.with_extension("log.old"));
    }
    let _ = PATH.set(path);
}

pub fn write(msg: &str) {
    let Some(path) = PATH.get() else { return };
    #[cfg(windows)]
    let stamp = crate::win::timestamp();
    #[cfg(not(windows))]
    let stamp = format!("{:?}", std::time::SystemTime::now());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}  {}", stamp, msg.replace(['\r', '\n'], " | "));
    }
}
