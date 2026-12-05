use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Paths {
    pub exe: PathBuf,
    pub dir: PathBuf,
    pub portable: bool,
    pub config: PathBuf,
    pub data_dir: PathBuf,
    pub app_log: PathBuf,
    pub rc_pass: PathBuf,
    pub profile: Option<String>,
}

pub fn install_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join("Programs").join("Mountwise")
}

impl Paths {
    pub fn resolve(exe: &Path, local_app_data: &Path) -> Paths {
        let exe_dir = exe.parent().unwrap_or(Path::new(".")).to_path_buf();
        let installed = same_dir(&exe_dir, &install_dir(local_app_data));
        let data_dir = if installed { local_app_data.join("Mountwise") } else { exe_dir.join("data") };
        Paths {
            exe: exe.to_path_buf(),
            dir: exe_dir.clone(),
            portable: !installed,
            config: exe_dir.join("config.json"),
            app_log: data_dir.join("Mountwise.log"),
            rc_pass: data_dir.join("rc-pass.txt"),
            data_dir,
            profile: None,
        }
    }

    pub fn with_profile(self, name: Option<&str>) -> Paths {
        let Some(name) = name else { return self };
        let root = self.data_dir.join("profiles").join(name);
        Paths {
            config: root.join("config.json"),
            app_log: root.join("Mountwise.log"),
            rc_pass: root.join("rc-pass.txt"),
            data_dir: root,
            profile: Some(name.to_string()),
            ..self
        }
    }

    pub fn profiles_dir(&self) -> PathBuf {
        match &self.profile {
            Some(_) => self.data_dir.parent().map(Path::to_path_buf).unwrap_or_else(|| self.data_dir.clone()),
            None => self.data_dir.join("profiles"),
        }
    }

    pub fn main(&self) -> Paths {
        match &self.profile {
            None => self.clone(),
            Some(_) => {
                let data_dir = self.profiles_dir().parent().map(Path::to_path_buf).unwrap_or_default();
                Paths {
                    exe: self.exe.clone(),
                    dir: self.dir.clone(),
                    portable: self.portable,
                    config: self.dir.join("config.json"),
                    app_log: data_dir.join("Mountwise.log"),
                    rc_pass: data_dir.join("rc-pass.txt"),
                    data_dir,
                    profile: None,
                }
            }
        }
    }

    pub fn current() -> Paths {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("Mountwise.exe"));
        let lad = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        Paths::resolve(&exe, &lad).with_profile(profile().as_deref())
    }
}

pub fn valid_profile(name: &str) -> bool {
    !name.is_empty() && name.len() <= 32 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn profile_from_args(args: &[String]) -> Option<String> {
    let i = args.iter().position(|a| a.eq_ignore_ascii_case("--profile"))?;
    let name = args.get(i + 1)?.trim().to_string();
    valid_profile(&name).then_some(name)
}

pub fn profile() -> Option<String> {
    static PROFILE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    PROFILE.get_or_init(|| profile_from_args(&std::env::args().collect::<Vec<_>>())).clone()
}

pub fn instance_suffix(profile: Option<&str>) -> String {
    profile.map(|p| format!("-{}", p.to_lowercase())).unwrap_or_default()
}

pub fn list_profiles(profiles_dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(profiles_dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter(|e| e.path().join("config.json").is_file())
                .filter_map(|e| e.file_name().to_str().map(str::to_string))
                .filter(|n| valid_profile(n))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase();
    norm(a) == norm(b)
}

pub fn rc_password(path: &Path) -> String {
    if let Ok(p) = std::fs::read_to_string(path) {
        let p = p.trim().to_string();
        if p.len() >= 16 {
            return p;
        }
    }
    let pw = random_token();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, &pw);
    pw
}

pub fn random_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for i in 0..2u64 {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(i);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_vs_portable() {
        let lad = PathBuf::from("/home/u/AppData/Local");
        let inst = Paths::resolve(&lad.join("Programs/Mountwise/Mountwise.exe"), &lad);
        assert!(!inst.portable);
        assert_eq!(inst.data_dir, lad.join("Mountwise"));
        assert_eq!(inst.config, lad.join("Programs/Mountwise/config.json"));

        #[cfg(windows)]
        let mixed = Paths::resolve(
            Path::new(r"C:\Users\Me\AppData\Local/programs/MOUNTWISE\Mountwise.exe"),
            Path::new(r"C:\Users\Me\AppData\Local"),
        );
        #[cfg(windows)]
        assert!(!mixed.portable, "separators and case don't matter");

        let port = Paths::resolve(Path::new("/mnt/usb/Tools/Mountwise.exe"), &lad);
        assert!(port.portable);
        assert_eq!(port.dir, PathBuf::from("/mnt/usb/Tools"));
        assert_eq!(port.data_dir, PathBuf::from("/mnt/usb/Tools/data"));
        assert_eq!(port.rc_pass, PathBuf::from("/mnt/usb/Tools/data/rc-pass.txt"));
        assert_eq!(port.app_log, PathBuf::from("/mnt/usb/Tools/data/Mountwise.log"));
    }

    #[test]
    fn profiles_live_in_their_own_folder() {
        let lad = PathBuf::from("/home/u/AppData/Local");
        let main = Paths::resolve(Path::new("/mnt/usb/Tools/Mountwise.exe"), &lad);
        let p = main.clone().with_profile(Some("cloud2"));
        assert_eq!(p.config, PathBuf::from("/mnt/usb/Tools/data/profiles/cloud2/config.json"));
        assert_eq!(p.data_dir, PathBuf::from("/mnt/usb/Tools/data/profiles/cloud2"));
        assert_eq!(p.app_log, PathBuf::from("/mnt/usb/Tools/data/profiles/cloud2/Mountwise.log"));
        assert_eq!(p.dir, main.dir, "relative paths in settings still start at the app folder");
        assert_eq!(p.profiles_dir(), main.profiles_dir());
        assert_eq!(p.main(), main);
        assert_eq!(main.clone().with_profile(None), main);
    }

    #[test]
    fn profile_names() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(profile_from_args(&args(&["--background", "--profile", "cloud2"])), Some("cloud2".into()));
        assert_eq!(profile_from_args(&args(&["--PROFILE", "one_drive"])), Some("one_drive".into()));
        assert_eq!(profile_from_args(&args(&["--profile", "..\\x"])), None);
        assert_eq!(profile_from_args(&args(&["--profile"])), None);
        assert_eq!(profile_from_args(&args(&[])), None);
        assert_eq!(instance_suffix(Some("Cloud2")), "-cloud2");
        assert_eq!(instance_suffix(None), "");
    }

    #[test]
    fn lists_only_folders_with_settings() {
        let dir = std::env::temp_dir().join(format!("mw-profiles-{}", random_token()));
        for (name, conf) in [("cloud2", true), ("empty", false), ("bad name", true)] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            if conf {
                std::fs::write(dir.join(name).join("config.json"), "{}").unwrap();
            }
        }
        assert_eq!(list_profiles(&dir), vec!["cloud2".to_string()]);
        assert!(list_profiles(&dir.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tokens_are_random() {
        let a = random_token();
        let b = random_token();
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }
}
