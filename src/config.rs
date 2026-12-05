use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct Config {
    pub rclone_path: String,
    pub rclone_config: String,
    pub temp_dir: String,
    pub remote: String,
    pub drive_letter: String,
    pub volume_name: String,
    pub cache_dir: String,
    pub log_file: String,
    pub cache_max_size: String,
    pub cache_max_age: String,
    pub cache_min_free_space: String,
    pub write_back: String,
    pub transfers: u32,
    pub bandwidth_limit: String,
    pub rc_port: u16,
    pub auto_mount_on_start: bool,
    pub warm_up_on_mount: bool,
    pub keep_awake_while_uploading: bool,
    pub block_shutdown_while_uploading: bool,
    pub auto_restart: bool,
    pub quota_warn_percent: u32,
    pub check_rclone_updates: bool,
    pub check_app_updates: bool,
    pub monthly_duplicate_check: bool,
    pub lock_vaults_on_exit: bool,
    pub lock_vaults_on_stop: bool,
    pub force_close_cryptomator: bool,
    pub start_cryptomator_after_mount: bool,
    pub cryptomator_path: String,
    pub extra_args: Vec<String>,
    pub tray_hotkey: String,
    pub jump_list: bool,
    pub modern_notifications: bool,
    pub mass_change_guard: bool,
    pub mass_change_limit: u32,
    pub pause_on_metered: bool,
    pub pause_on_battery_saver: bool,
    pub offline_folders: Vec<String>,

    pub backup_mode: String,
    pub backup_source: String,
    pub backup_destination: String,
    pub backup_folder_source: String,
    pub backup_folder_destination: String,
    pub backup_skip: String,
    pub backup_skip_hidden: bool,
    pub backup_layout: String,
    pub backup_month_names: String,
    pub backup_separate_apps: bool,
    pub backup_undated: String,
    pub backup_undated_folder: String,
    pub backup_verify: bool,
    pub backup_lock_when_done: bool,
    pub backup_keep_versions_days: u32,
    pub backup_auto_days: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            rclone_path: String::new(),
            rclone_config: String::new(),
            temp_dir: String::new(),
            remote: "gdrive:".into(),
            drive_letter: "G:".into(),
            volume_name: "Google Drive".into(),
            cache_dir: r"%LOCALAPPDATA%\rclone\cache".into(),
            log_file: r"%LOCALAPPDATA%\rclone\gdrive.log".into(),
            cache_max_size: "20G".into(),
            cache_max_age: "720h".into(),
            cache_min_free_space: "10G".into(),
            write_back: "10s".into(),
            transfers: 8,
            bandwidth_limit: String::new(),
            rc_port: 5572,
            auto_mount_on_start: true,
            warm_up_on_mount: true,
            keep_awake_while_uploading: true,
            block_shutdown_while_uploading: true,
            auto_restart: true,
            quota_warn_percent: 90,
            check_rclone_updates: true,
            check_app_updates: true,
            monthly_duplicate_check: true,
            lock_vaults_on_exit: true,
            lock_vaults_on_stop: true,
            force_close_cryptomator: false,
            start_cryptomator_after_mount: false,
            cryptomator_path: String::new(),
            extra_args: Vec::new(),
            tray_hotkey: "Ctrl+Alt+M".into(),
            jump_list: true,
            modern_notifications: true,
            mass_change_guard: true,
            mass_change_limit: 100,
            pause_on_metered: true,
            pause_on_battery_saver: true,
            offline_folders: Vec::new(),
            backup_mode: "photos".into(),
            backup_source: String::new(),
            backup_destination: String::new(),
            backup_folder_source: String::new(),
            backup_folder_destination: String::new(),
            backup_skip: crate::backup::plan::DEFAULT_SKIP.into(),
            backup_skip_hidden: true,
            backup_layout: "{year}/{month_folder}".into(),
            backup_month_names: "english".into(),
            backup_separate_apps: true,
            backup_undated: "separate".into(),
            backup_undated_folder: crate::backup::plan::DEFAULT_UNDATED_FOLDER.into(),
            backup_verify: true,
            backup_lock_when_done: false,
            backup_keep_versions_days: 90,
            backup_auto_days: 0,
        }
    }
}

impl Config {
    pub fn portable_default() -> Config {
        Config {
            rclone_config: r"rclone\rclone.conf".into(),
            temp_dir: r"data\temp".into(),
            cache_dir: r"data\cache".into(),
            log_file: r"data\rclone.log".into(),
            jump_list: false,
            modern_notifications: false,
            ..Config::default()
        }
    }

    pub fn from_json(text: &str) -> Result<Config, String> {
        let text = text.trim_start_matches('\u{feff}');
        if text.trim().is_empty() {
            return Ok(Config::default());
        }
        serde_json::from_str::<Config>(text).map_err(|e| e.to_string())
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default() + "\n"
    }

    pub fn load(path: &Path) -> Result<Config, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Config::from_json(&text).map_err(|e| format!("{}: {}", path.display(), e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(format!("{}: {}", path.display(), e)),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, self.to_json()).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    pub fn cloud_name(&self) -> String {
        let n = self.volume_name.trim();
        if n.is_empty() {
            "The cloud drive".into()
        } else {
            n.to_string()
        }
    }

    pub fn drive(&self) -> Result<String, String> {
        normalize_drive(&self.drive_letter)
    }

    pub fn remote_spec(&self) -> String {
        let r = self.remote.trim();
        if r.contains(':') {
            r.to_string()
        } else {
            format!("{}:", r)
        }
    }

    pub fn remote_name(&self) -> String {
        let spec = self.remote_spec();
        format!("{}:", spec.split(':').next().unwrap_or_default())
    }

    pub fn cache_dir_path(&self, app_dir: &Path) -> PathBuf {
        resolve(app_dir, &self.cache_dir).unwrap_or_else(|| app_dir.join("data").join("cache"))
    }

    pub fn log_file_path(&self, app_dir: &Path) -> PathBuf {
        resolve(app_dir, &self.log_file).unwrap_or_else(|| app_dir.join("data").join("rclone.log"))
    }

    pub fn rclone_config_path(&self, app_dir: &Path) -> Option<PathBuf> {
        resolve(app_dir, &self.rclone_config)
    }

    pub fn temp_dir_path(&self, app_dir: &Path) -> Option<PathBuf> {
        resolve(app_dir, &self.temp_dir)
    }

    pub fn rclone_path_setting(&self, app_dir: &Path) -> Option<PathBuf> {
        resolve(app_dir, &self.rclone_path)
    }

    pub fn cryptomator_path_setting(&self, app_dir: &Path) -> Option<PathBuf> {
        resolve(app_dir, &self.cryptomator_path)
    }

    pub fn rclone_env(&self, app_dir: &Path) -> Vec<(String, String)> {
        let mut env = vec![
            ("RCLONE_ASK_PASSWORD".to_string(), "false".to_string()),
            ("RCLONE_CACHE_DIR".to_string(), self.cache_dir_path(app_dir).to_string_lossy().into_owned()),
        ];
        if let Some(c) = self.rclone_config_path(app_dir) {
            env.push(("RCLONE_CONFIG".into(), c.to_string_lossy().into_owned()));
        }
        if let Some(t) = self.temp_dir_path(app_dir) {
            env.push(("RCLONE_TEMP_DIR".into(), t.to_string_lossy().into_owned()));
        }
        env
    }

    pub fn paths_outside(&self, app_dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut check = |name: &str, p: Option<PathBuf>, default_outside: &str| match p {
            Some(p) if !is_inside(&p, app_dir) => out.push(format!("{}: {}", name, p.display())),
            None if !default_outside.is_empty() => out.push(format!("{}: {}", name, default_outside)),
            _ => {}
        };
        check("rclone setup", self.rclone_config_path(app_dir), r"%APPDATA%\rclone\rclone.conf");
        check("Cache", Some(self.cache_dir_path(app_dir)), "");
        check("rclone log", Some(self.log_file_path(app_dir)), "");
        check("Temporary files", self.temp_dir_path(app_dir), "Windows temp folder");
        out
    }

    pub fn validate(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.remote.trim().is_empty() {
            problems.push("The rclone remote is empty.".to_string());
        }
        if let Err(e) = self.drive() {
            problems.push(e);
        }
        if !is_size(&self.cache_max_size) {
            problems.push("Local cache size should look like 20G.".into());
        }
        if !is_size(&self.cache_min_free_space) {
            problems.push("Keep free on disk should look like 10G.".into());
        }
        if !is_duration(&self.write_back) {
            problems.push("Wait before uploading should look like 10s.".into());
        }
        if !is_duration(&self.cache_max_age) {
            problems.push("CacheMaxAge should look like 720h.".into());
        }
        if !is_bandwidth(&self.bandwidth_limit) {
            problems
                .push("The upload speed limit should be empty, like 5M:off, or a schedule like 08:00,5M:off 23:00,off.".into());
        }
        if !(1..=32).contains(&self.transfers) {
            problems.push("Parallel uploads must be between 1 and 32.".into());
        }
        if self.rc_port < 1024 {
            problems.push("RcPort must be 1024 or higher.".into());
        }
        if let Err(e) = parse_hotkey(&self.tray_hotkey) {
            problems.push(e);
        }
        problems
    }
}

pub const MOD_ALT: u32 = 1;
pub const MOD_CONTROL: u32 = 2;
pub const MOD_SHIFT: u32 = 4;
pub const MOD_WIN: u32 = 8;

pub fn parse_hotkey(text: &str) -> Result<Option<(u32, u32)>, String> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("off") || text.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let bad = || format!("The shortcut \"{}\" should look like Ctrl+Alt+M, or be empty for none.", text);
    let parts: Vec<String> = text.split('+').map(|p| p.trim().to_ascii_lowercase()).collect();
    let (key, mods) = parts.split_last().ok_or_else(bad)?;
    let mut flags = 0;
    for m in mods {
        flags |= match m.as_str() {
            "ctrl" | "control" => MOD_CONTROL,
            "alt" => MOD_ALT,
            "shift" => MOD_SHIFT,
            "win" | "windows" => MOD_WIN,
            _ => return Err(bad()),
        };
    }
    if flags & (MOD_CONTROL | MOD_ALT | MOD_WIN) == 0 {
        return Err(bad());
    }
    let vk = match key.as_bytes() {
        [c] if c.is_ascii_alphanumeric() => c.to_ascii_uppercase() as u32,
        [b'f', rest @ ..] => match std::str::from_utf8(rest).ok().and_then(|n| n.parse::<u32>().ok()) {
            Some(n @ 1..=24) => 0x6F + n,
            _ => return Err(bad()),
        },
        _ => return Err(bad()),
    };
    Ok(Some((flags, vk)))
}

pub fn is_encrypted_rclone_config(text: &str) -> bool {
    text.lines().take(5).any(|l| l.trim_start().starts_with("RCLONE_ENCRYPT_V0:"))
}

pub fn rclone_config_file_is_encrypted(path: &Path) -> bool {
    use std::io::Read;
    let mut head = vec![0u8; 512];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    is_encrypted_rclone_config(&String::from_utf8_lossy(&head[..n]))
}

pub fn default_rclone_configs(appdata: Option<&Path>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(a) = appdata {
        out.push(a.join("rclone").join("rclone.conf"));
    }
    if let Some(h) = home {
        out.push(h.join(".config").join("rclone").join("rclone.conf"));
        out.push(h.join(".rclone.conf"));
    }
    out
}

pub fn resolve(base: &Path, value: &str) -> Option<PathBuf> {
    let v = expand_env(value.trim());
    if v.is_empty() {
        return None;
    }
    Some(if is_absolute_windows(&v) { PathBuf::from(v) } else { base.join(v) })
}

fn is_absolute_windows(p: &str) -> bool {
    let b = p.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || p.starts_with('\\')
        || p.starts_with('/')
}

fn is_inside(p: &Path, dir: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase();
    let (p, d) = (norm(p), norm(dir));
    p == d || p.starts_with(&format!("{}/", d))
}

pub fn normalize_drive(s: &str) -> Result<String, String> {
    let t = s.trim().trim_end_matches('\\').trim_end_matches(':');
    let mut chars = t.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphabetic() => Ok(format!("{}:", c.to_ascii_uppercase())),
        _ => Err(format!("The drive letter must look like G: (got \"{}\").", s)),
    }
}

pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim();
    if !is_size(s) {
        return None;
    }
    let (num, unit) = match s.char_indices().last() {
        Some((i, c)) if c.is_ascii_alphabetic() => (&s[..i], c.to_ascii_uppercase()),
        _ => (s, 'K'),
    };
    let mult: f64 = match unit {
        'B' => 1.0,
        'K' => 1024.0,
        'M' => 1024.0 * 1024.0,
        'G' => 1024.0 * 1024.0 * 1024.0,
        'T' => 1024f64.powi(4),
        'P' => 1024f64.powi(5),
        _ => return None,
    };
    num.parse::<f64>().ok().map(|n| (n * mult) as u64)
}

pub fn is_size(s: &str) -> bool {
    let s = s.trim();
    let num = s.trim_end_matches(|c: char| "bBkKmMgGtTpP".contains(c));
    let suffix_len = s.len() - num.len();
    suffix_len <= 1 && !num.is_empty() && num.parse::<f64>().map(|v| v >= 0.0).unwrap_or(false)
}

pub fn is_duration(s: &str) -> bool {
    let mut rest = s.trim();
    if rest.is_empty() {
        return false;
    }
    while !rest.is_empty() {
        let digits = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
        if digits == 0 || rest[..digits].parse::<f64>().is_err() {
            return false;
        }
        rest = &rest[digits..];
        let unit = ["ms", "us", "ns", "h", "m", "s", "d"].iter().find(|u| rest.starts_with(**u));
        match unit {
            Some(u) => rest = &rest[u.len()..],
            None => return false,
        }
    }
    true
}

pub fn is_bandwidth(s: &str) -> bool {
    fn rate(r: &str) -> bool {
        r.split(':').count() <= 2 && r.split(':').all(|p| p.eq_ignore_ascii_case("off") || is_size(p))
    }
    let s = s.trim();
    if s.is_empty() {
        return true;
    }
    if !s.contains(',') {
        return rate(s);
    }
    s.split_whitespace().all(|slot| {
        let mut it = slot.splitn(2, ',');
        let (when, r) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
        let day_time = when.rsplit('-').next().unwrap_or(when);
        let hhmm: Vec<&str> = day_time.split(':').collect();
        hhmm.len() == 2 && hhmm.iter().all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_digit())) && rate(r)
    })
}

pub fn expand_env(s: &str) -> String {
    expand_with(s, |name| std::env::var(name).ok())
}

pub fn expand_with(s: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match lookup(name) {
                    Some(v) => out.push_str(&v),
                    None => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    #[test]
    fn hotkeys() {
        assert_eq!(parse_hotkey("Ctrl+Alt+M"), Ok(Some((MOD_CONTROL | MOD_ALT, 'M' as u32))));
        assert_eq!(parse_hotkey(" win + shift + f12 "), Ok(Some((MOD_WIN | MOD_SHIFT, 0x7B))));
        assert_eq!(parse_hotkey("Ctrl+1"), Ok(Some((MOD_CONTROL, '1' as u32))));
        assert_eq!(parse_hotkey(""), Ok(None));
        assert_eq!(parse_hotkey("off"), Ok(None));
        assert!(parse_hotkey("Shift+M").is_err());
        assert!(parse_hotkey("M").is_err());
        assert!(parse_hotkey("Ctrl+Alt+F25").is_err());
        assert!(parse_hotkey("Hyper+M").is_err());
        assert!(parse_hotkey("Ctrl+Alt+").is_err());
    }

    use super::*;

    #[test]
    fn reads_powershell_config_with_bom_and_missing_new_fields() {
        let text = "\u{feff}{\n    \"RclonePath\":  \"\",\n    \"Remote\":  \"gdrive:\",\n    \"DriveLetter\":  \"G:\",\n    \"Transfers\":  8,\n    \"VaultFolder\": \"Cryptomator\",\n    \"ExtraArgs\":  [ ]\n}";
        let c = Config::from_json(text).unwrap();
        assert_eq!(c.remote, "gdrive:");
        assert_eq!(c.transfers, 8);
        assert!(c.lock_vaults_on_exit, "new settings get their defaults");
        assert_eq!(c.rc_port, 5572);
    }

    #[test]
    fn round_trips_with_powershell_field_names() {
        let json = Config::default().to_json();
        assert!(json.contains("\"RclonePath\""));
        assert!(json.contains("\"RcPort\": 5572"));
        assert!(json.contains("\"KeepAwakeWhileUploading\": true"));
        assert_eq!(Config::from_json(&json).unwrap(), Config::default());
    }

    #[test]
    fn drive_letters() {
        assert_eq!(normalize_drive("g").unwrap(), "G:");
        assert_eq!(normalize_drive(" G:\\ ").unwrap(), "G:");
        assert!(normalize_drive("GG:").is_err());
        assert!(normalize_drive("").is_err());
        assert!(normalize_drive("1:").is_err());
    }

    #[test]
    fn remotes() {
        let mut c = Config::default();
        c.remote = "gdrive".into();
        assert_eq!(c.remote_spec(), "gdrive:");
        c.remote = "gdrive:Photos/2024".into();
        assert_eq!(c.remote_name(), "gdrive:");
        assert_eq!(c.remote_spec(), "gdrive:Photos/2024");
    }

    #[test]
    fn sizes_durations_bandwidth() {
        for ok in ["20G", "10g", "1.5G", "500M", "1024", "0"] {
            assert!(is_size(ok), "{}", ok);
        }
        for bad in ["", "G", "20GG", "-1G", "abc"] {
            assert!(!is_size(bad), "{}", bad);
        }
        for ok in ["10s", "1m30s", "720h", "500ms", "1.5h"] {
            assert!(is_duration(ok), "{}", ok);
        }
        for bad in ["", "10", "s", "10x", "1h-2m"] {
            assert!(!is_duration(bad), "{}", bad);
        }
        for ok in ["", "off", "5M", "5M:off", "08:00,5M:off 23:00,off", "Mon-10:00,1M"] {
            assert!(is_bandwidth(ok), "{}", ok);
        }
        for bad in ["fast", "5M:off:1", "8:00,5M", "08:00 5M"] {
            assert!(!is_bandwidth(bad), "{}", bad);
        }
    }

    #[test]
    fn sizes_in_bytes() {
        assert_eq!(parse_size("10G"), Some(10 * 1024 * 1024 * 1024));
        assert_eq!(parse_size("1.5M"), Some(1536 * 1024));
        assert_eq!(parse_size("2048"), Some(2048 * 1024));
        assert_eq!(parse_size("100B"), Some(100));
        assert_eq!(parse_size("lots"), None);
    }

    #[test]
    fn env_expansion() {
        let look = |n: &str| if n == "LOCALAPPDATA" { Some(r"C:\Users\me\AppData\Local".to_string()) } else { None };
        assert_eq!(expand_with(r"%LOCALAPPDATA%\rclone", look), r"C:\Users\me\AppData\Local\rclone");
        assert_eq!(expand_with("%NOPE%\\x", look), "%NOPE%\\x");
        assert_eq!(expand_with("100%", look), "100%");
        assert_eq!(expand_with("a%%b", look), "a%%b");
    }

    #[test]
    fn portable_paths_stay_inside_the_folder() {
        let dir = Path::new("/apps/Mountwise");
        let p = Config::portable_default();
        assert!(p.paths_outside(dir).is_empty(), "{:?}", p.paths_outside(dir));
        assert_eq!(p.cache_dir_path(dir), dir.join(r"data\cache"));
        assert_eq!(p.rclone_config_path(dir), Some(dir.join(r"rclone\rclone.conf")));
        let env = p.rclone_env(dir);
        assert!(env.iter().any(|(k, v)| k == "RCLONE_CONFIG" && v.ends_with("rclone.conf")));
        assert!(env.iter().any(|(k, v)| k == "RCLONE_ASK_PASSWORD" && v == "false"));
        for key in ["RCLONE_CONFIG", "RCLONE_CACHE_DIR", "RCLONE_TEMP_DIR"] {
            let v = env.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).unwrap_or_default();
            assert!(is_inside(Path::new(&v), dir), "{} = {}", key, v);
        }
        let found = default_rclone_configs(Some(Path::new("/A")), Some(Path::new("/H")));
        assert_eq!(found[0], Path::new("/A").join("rclone").join("rclone.conf"));
        assert_eq!(found.len(), 3);

        let mut d = Config::default();
        d.cache_dir = r"C:\Users\me\AppData\Local\rclone\cache".into();
        d.log_file = r"C:\Users\me\AppData\Local\rclone\gdrive.log".into();
        let outside = d.paths_outside(dir);
        assert_eq!(outside.len(), 4, "{:?}", outside);
        assert!(!Config::default().rclone_env(dir).iter().any(|(k, _)| k == "RCLONE_CONFIG"));
    }

    #[test]
    fn detects_encrypted_rclone_configs() {
        assert!(is_encrypted_rclone_config("# Encrypted rclone configuration File\n\nRCLONE_ENCRYPT_V0:\nabc"));
        assert!(!is_encrypted_rclone_config("[gdrive]\ntype = drive\ntoken = {}\n"));
        assert!(!is_encrypted_rclone_config(""));
    }

    #[test]
    fn resolves_relative_and_absolute_paths() {
        let base = Path::new("/apps/x");
        assert_eq!(resolve(base, ""), None);
        assert_eq!(resolve(base, r"data\cache"), Some(base.join(r"data\cache")));
        assert_eq!(resolve(base, r"D:\cache"), Some(PathBuf::from(r"D:\cache")));
        assert_eq!(resolve(base, r"\\nas\share"), Some(PathBuf::from(r"\\nas\share")));
        assert!(is_inside(Path::new(r"/Apps/X/data\cache"), base));
        assert!(!is_inside(Path::new("/apps/xy/data"), base));
    }

    #[test]
    fn validation_catches_bad_values() {
        let mut c = Config::default();
        assert!(c.validate().is_empty());
        c.cache_max_size = "lots".into();
        c.transfers = 0;
        c.bandwidth_limit = "fast".into();
        assert_eq!(c.validate().len(), 3);
    }
}
