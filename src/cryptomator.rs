use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct VaultEntry {
    pub id: String,
    pub path: String,
    pub display_name: String,
    pub mount_point: Option<String>,
    pub auto_lock_when_idle: bool,
    pub auto_lock_idle_seconds: u64,
}

impl VaultEntry {
    pub fn name(&self) -> String {
        if !self.display_name.trim().is_empty() {
            return self.display_name.trim().to_string();
        }
        self.path
            .trim_end_matches(['\\', '/'])
            .rsplit(['\\', '/'])
            .next()
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.path.clone())
    }

    pub fn is_on_drive(&self, drive: &str) -> bool {
        let p = self.path.trim();
        p.len() >= 2 && p[..2].eq_ignore_ascii_case(drive)
    }

    pub fn mount_letter(&self) -> Option<String> {
        let m = self.mount_point.as_deref()?.trim().trim_end_matches('\\');
        (m.len() == 2 && m.ends_with(':')).then(|| m.to_ascii_uppercase())
    }

    pub fn mount_folder(&self) -> Option<PathBuf> {
        let m = self.mount_point.as_deref()?.trim();
        (m.len() > 3).then(|| PathBuf::from(m))
    }
}

#[derive(Deserialize, Debug, Default)]
#[serde(default)]
struct SettingsFile {
    directories: Vec<VaultEntry>,
}

pub fn parse_settings(text: &str) -> Result<Vec<VaultEntry>, String> {
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str::<SettingsFile>(text).map(|s| s.directories).map_err(|e| e.to_string())
}

pub fn settings_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Cryptomator").join("settings.json"))
}

pub fn load_vaults() -> Vec<VaultEntry> {
    settings_path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| parse_settings(&t).ok()).unwrap_or_default()
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Volume {
    pub letter: String,
    pub label: String,
    pub fs_name: String,
    pub remote: Option<String>,
}

impl Volume {
    pub fn looks_like_vault(&self) -> bool {
        let fs = self.fs_name.to_ascii_lowercase();
        let fuse = (fs.contains("crypt") || fs.contains("fuse") || fs.contains("dokan")) && !fs.contains("rclone");
        let webdav = self.remote.as_deref().map(|r| {
            let r = r.to_ascii_lowercase();
            r.starts_with(r"\\localhost@") || r.starts_with(r"\\127.0.0.1@")
        });
        fuse || webdav.unwrap_or(false)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct UnlockedVault {
    pub name: String,
    pub at: String,
    pub on_our_drive: Option<bool>,
}

pub fn find_unlocked(
    vaults: &[VaultEntry],
    volumes: &[Volume],
    mounted_folders: &[PathBuf],
    our_drive: &str,
) -> Vec<UnlockedVault> {
    let mut out = Vec::new();
    for vol in volumes.iter().filter(|v| !v.letter.eq_ignore_ascii_case(our_drive) && v.looks_like_vault()) {
        let matched = vaults.iter().find(|e| {
            e.mount_letter().map(|l| l.eq_ignore_ascii_case(&vol.letter)).unwrap_or(false)
                || (!vol.label.is_empty() && e.name().eq_ignore_ascii_case(vol.label.trim()))
        });
        out.push(UnlockedVault {
            name: matched.map(|e| e.name()).unwrap_or_else(|| {
                if vol.label.trim().is_empty() {
                    "Unknown vault".into()
                } else {
                    vol.label.trim().to_string()
                }
            }),
            at: vol.letter.clone(),
            on_our_drive: matched.map(|e| e.is_on_drive(our_drive)),
        });
    }
    for e in vaults {
        if let Some(folder) = e.mount_folder() {
            if mounted_folders.iter().any(|m| m == &folder) {
                out.push(UnlockedVault {
                    name: e.name(),
                    at: folder.display().to_string(),
                    on_our_drive: Some(e.is_on_drive(our_drive)),
                });
            }
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    pub running: bool,
    pub vaults_on_drive: Vec<VaultEntry>,
    pub unlocked: Vec<UnlockedVault>,
}

impl Status {
    pub fn any_unlocked(&self) -> bool {
        self.running && !self.unlocked.is_empty()
    }

    pub fn unlocked_on_drive(&self) -> bool {
        self.running && self.unlocked.iter().any(|u| u.on_our_drive != Some(false))
    }

    pub fn without_idle_lock(&self) -> Vec<String> {
        self.vaults_on_drive.iter().filter(|v| !v.auto_lock_when_idle).map(|v| v.name()).collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LockOutcome {
    NothingToLock,
    Locked,
    NeedsForce(String),
    ForceClosed,
    Failed(String),
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    fn vault(name: &str, path: &str, mount: Option<&str>, idle: bool) -> VaultEntry {
        VaultEntry {
            display_name: name.into(),
            path: path.into(),
            mount_point: mount.map(String::from),
            auto_lock_when_idle: idle,
            ..Default::default()
        }
    }

    #[test]
    fn parses_settings_json() {
        let text = "\u{feff}{\"directories\":[{\"id\":\"a1\",\"path\":\"G:\\\\Cryptomator\\\\Photos\",\"displayName\":\"Photos\",\"unlockAfterStartup\":false,\"mountPoint\":null,\"autoLockWhenIdle\":true,\"autoLockIdleSeconds\":1800}],\"autoCloseVaults\":false,\"showTrayIcon\":true}";
        let v = parse_settings(text).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].name(), "Photos");
        assert!(v[0].is_on_drive("G:"));
        assert!(v[0].auto_lock_when_idle);
        assert_eq!(v[0].auto_lock_idle_seconds, 1800);
    }

    #[test]
    fn names_and_mount_points() {
        let v = vault("", r"G:\Backups\Family Photos", Some("X:\\"), false);
        assert_eq!(v.name(), "Family Photos");
        assert_eq!(v.mount_letter().as_deref(), Some("X:"));
        assert_eq!(v.mount_folder(), None);
        let f = vault("Docs", r"D:\Docs", Some(r"C:\Vaults\Docs"), false);
        assert_eq!(f.mount_folder(), Some(PathBuf::from(r"C:\Vaults\Docs")));
        assert!(!f.is_on_drive("G:"));
    }

    #[test]
    fn finds_unlocked_vaults() {
        let vaults = vec![
            vault("Photos", r"G:\Cryptomator\Photos", None, false),
            vault("Work", r"D:\Work", Some("W:"), true),
            vault("Docs", r"G:\Docs", Some(r"C:\Vaults\Docs"), false),
        ];
        let volumes = vec![
            Volume { letter: "G:".into(), label: "Google Drive".into(), fs_name: "FUSE-rclone".into(), remote: None },
            Volume { letter: "C:".into(), label: "Windows".into(), fs_name: "NTFS".into(), remote: None },
            Volume { letter: "E:".into(), label: "Photos".into(), fs_name: "cryptoFs".into(), remote: None },
            Volume { letter: "W:".into(), label: "".into(), fs_name: "FUSE-Cryptomator".into(), remote: None },
            Volume {
                letter: "Z:".into(),
                label: "".into(),
                fs_name: "NTFS".into(),
                remote: Some(r"\\localhost@42427\DavWWWRoot\abc".into()),
            },
            Volume { letter: "N:".into(), label: "".into(), fs_name: "NTFS".into(), remote: Some(r"\\nas\share".into()) },
        ];
        let folders = vec![PathBuf::from(r"C:\Vaults\Docs")];
        let u = find_unlocked(&vaults, &volumes, &folders, "G:");
        let names: Vec<_> = u.iter().map(|x| (x.name.as_str(), x.at.as_str(), x.on_our_drive)).collect();
        assert_eq!(
            names,
            vec![
                ("Photos", "E:", Some(true)),
                ("Work", "W:", Some(false)),
                ("Unknown vault", "Z:", None),
                ("Docs", r"C:\Vaults\Docs", Some(true)),
            ]
        );
    }

    #[test]
    fn status_summary() {
        let s = Status {
            running: true,
            vaults_on_drive: vec![vault("Photos", r"G:\P", None, false), vault("Old", r"G:\O", None, true)],
            unlocked: vec![UnlockedVault { name: "Photos".into(), at: "E:".into(), on_our_drive: Some(true) }],
        };
        assert!(s.any_unlocked());
        assert!(s.unlocked_on_drive());
        let elsewhere = Status {
            unlocked: vec![UnlockedVault { name: "Work".into(), at: "W:".into(), on_our_drive: Some(false) }],
            ..s.clone()
        };
        assert!(elsewhere.any_unlocked() && !elsewhere.unlocked_on_drive());
        assert_eq!(s.without_idle_lock(), vec!["Photos".to_string()]);
        let stopped = Status { running: false, ..s.clone() };
        assert!(!stopped.any_unlocked());
    }
}
