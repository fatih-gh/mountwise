use crate::config::Config;
use crate::paths::{self, Paths};
use aes_gcm::aead::{Aead, Nonce, Payload};
use aes_gcm::{Aes256Gcm, Key, KeyInit};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::path::{Path, PathBuf};

pub const EXTENSION: &str = "mwsettings";
pub const ROUNDS: u32 = 600_000;
pub const MIN_PASSWORD: usize = 8;
const MAGIC: &[u8; 8] = b"MWSETv1\0";
const SALT: usize = 16;
const NONCE: usize = 12;
const HEADER: usize = MAGIC.len() + 4 + SALT + NONCE;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Bundle {
    pub created: String,
    pub config: Config,
    pub rclone_conf: Option<String>,
    pub profiles: Vec<Profile>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Profile {
    pub name: String,
    pub config: Config,
}

#[derive(Debug, PartialEq)]
pub enum OpenError {
    NotSettings,
    WrongPassword,
    Damaged,
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            OpenError::NotSettings => "This is not a Mountwise settings file.",
            OpenError::WrongPassword => "The password is wrong, or the file is damaged.",
            OpenError::Damaged => "The settings file is damaged.",
        })
    }
}

fn key_for(password: &str, salt: &[u8], rounds: u32) -> Key<Aes256Gcm> {
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, rounds, &mut key);
    Key::<Aes256Gcm>::from(key)
}

pub fn seal(bundle: &Bundle, password: &str, rounds: u32) -> Result<Vec<u8>, String> {
    let json = serde_json::to_vec(bundle).map_err(|e| e.to_string())?;
    let mut salt = [0u8; SALT];
    let mut nonce = [0u8; NONCE];
    getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(HEADER + json.len() + 16);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&rounds.to_le_bytes());
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);
    let cipher = Aes256Gcm::new(&key_for(password, &salt, rounds));
    let sealed = cipher
        .encrypt(&Nonce::<Aes256Gcm>::from(nonce), Payload { msg: &json, aad: &out })
        .map_err(|_| "The settings could not be encrypted.".to_string())?;
    out.extend_from_slice(&sealed);
    Ok(out)
}

pub fn is_settings_file(data: &[u8]) -> bool {
    data.len() > HEADER && data.starts_with(MAGIC)
}

pub fn open(data: &[u8], password: &str) -> Result<Bundle, OpenError> {
    if !is_settings_file(data) {
        return Err(OpenError::NotSettings);
    }
    let (header, sealed) = data.split_at(HEADER);
    let rounds = u32::from_le_bytes(header[8..12].try_into().map_err(|_| OpenError::Damaged)?);
    if !(1_000..=10_000_000).contains(&rounds) {
        return Err(OpenError::Damaged);
    }
    let salt = &header[12..12 + SALT];
    let nonce: [u8; NONCE] = header[12 + SALT..].try_into().map_err(|_| OpenError::Damaged)?;
    let cipher = Aes256Gcm::new(&key_for(password, salt, rounds));
    let json = cipher
        .decrypt(&Nonce::<Aes256Gcm>::from(nonce), Payload { msg: sealed, aad: header })
        .map_err(|_| OpenError::WrongPassword)?;
    serde_json::from_slice(&json).map_err(|_| OpenError::Damaged)
}

pub fn collect(main: &Paths, rclone_conf: Option<&Path>, created: &str) -> Result<Bundle, String> {
    let config = Config::load(&main.config)?;
    let rclone_conf = match rclone_conf.filter(|p| p.is_file()) {
        Some(p) => Some(std::fs::read_to_string(p).map_err(|e| format!("{}: {}", p.display(), e))?),
        None => None,
    };
    let dir = main.profiles_dir();
    let mut profiles = Vec::new();
    for name in paths::list_profiles(&dir) {
        let config = Config::load(&dir.join(&name).join("config.json"))?;
        profiles.push(Profile { name, config });
    }
    Ok(Bundle { created: created.into(), config, rclone_conf, profiles })
}

fn localize(cfg: &Config, main: &Paths, profile: Option<&str>, shared_rclone_config: &str) -> Config {
    let base = if main.portable { Config::portable_default() } else { Config::default() };
    let mut out = Config {
        rclone_path: base.rclone_path.clone(),
        rclone_config: shared_rclone_config.to_string(),
        temp_dir: base.temp_dir.clone(),
        cache_dir: base.cache_dir.clone(),
        log_file: base.log_file.clone(),
        cryptomator_path: String::new(),
        ..cfg.clone()
    };
    if main.portable {
        out.jump_list = base.jump_list;
        out.modern_notifications = base.modern_notifications;
    }
    if let Some(name) = profile {
        let dir = main.profiles_dir().join(name);
        let place = |leaf: &str| -> String {
            if main.portable {
                format!(r"data\profiles\{}\{}", name, leaf)
            } else {
                dir.join(leaf).to_string_lossy().into_owned()
            }
        };
        out.cache_dir = place("cache");
        out.log_file = place("rclone.log");
        out.temp_dir = place("temp");
        out.jump_list = false;
    }
    out
}

#[derive(Debug)]
pub struct Applied {
    pub config: Config,
    pub profiles: Vec<String>,
    pub rclone_conf: Option<PathBuf>,
    pub kept: Option<PathBuf>,
}

fn keep(file: &Path, kept: &Path, rel: &Path) -> Result<(), String> {
    if !file.is_file() {
        return Ok(());
    }
    let to = kept.join(rel);
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::copy(file, &to).map(|_| ()).map_err(|e| format!("{}: {}", file.display(), e))
}

pub fn apply(bundle: &Bundle, main: &Paths, stamp: &str, default_rclone_conf: Option<PathBuf>) -> Result<Applied, String> {
    let main = main.main();
    let base = if main.portable { Config::portable_default() } else { Config::default() };
    let config = localize(&bundle.config, &main, None, &base.rclone_config);
    let conf_target = config.rclone_config_path(&main.dir).or(default_rclone_conf);
    let profiles: Vec<&Profile> = bundle.profiles.iter().filter(|p| paths::valid_profile(&p.name)).collect();

    let kept = main.data_dir.join(format!("before-import {}", stamp.replace(':', ".")));
    keep(&main.config, &kept, Path::new("config.json"))?;
    if bundle.rclone_conf.is_some() {
        if let Some(t) = &conf_target {
            keep(t, &kept, Path::new("rclone.conf"))?;
        }
    }
    for p in &profiles {
        let file = main.profiles_dir().join(&p.name).join("config.json");
        keep(&file, &kept, &Path::new("profiles").join(&p.name).join("config.json"))?;
    }

    let mut written_conf = None;
    if let (Some(text), Some(t)) = (&bundle.rclone_conf, &conf_target) {
        if let Some(dir) = t.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(t, text).map_err(|e| format!("{}: {}", t.display(), e))?;
        written_conf = Some(t.clone());
    }
    if let Some(dir) = main.config.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    config.save(&main.config)?;
    let mut names = Vec::new();
    for p in profiles {
        let dir = main.profiles_dir().join(&p.name);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        localize(&p.config, &main, Some(&p.name), &config.rclone_config).save(&dir.join("config.json"))?;
        names.push(p.name.clone());
    }
    Ok(Applied { config, profiles: names, rclone_conf: written_conf, kept: kept.is_dir().then_some(kept) })
}

pub fn with_extension(path: &str) -> PathBuf {
    let p = PathBuf::from(path);
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)) {
        p
    } else {
        PathBuf::from(format!("{}.{}", path, EXTENSION))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::testdata::TempDir;

    fn sample() -> Bundle {
        Bundle {
            created: "2026-12-04 10:00:00".into(),
            config: Config {
                remote: "gdrive:".into(),
                drive_letter: "K:".into(),
                cache_dir: r"D:\old\cache".into(),
                rclone_path: r"C:\old\rclone.exe".into(),
                cryptomator_path: r"C:\old\Cryptomator.exe".into(),
                backup_destination: r"K:\Vault\Photos".into(),
                ..Config::portable_default()
            },
            rclone_conf: Some("[gdrive]\ntype = drive\ntoken = {\"secret\":\"x\"}\n".into()),
            profiles: vec![
                Profile {
                    name: "cloud2".into(),
                    config: Config { remote: "onedrive:".into(), drive_letter: "L:".into(), ..Config::default() },
                },
                Profile { name: "..\\evil".into(), config: Config::default() },
            ],
        }
    }

    #[test]
    fn seals_and_opens_with_the_right_password_only() {
        let b = sample();
        let data = seal(&b, "correct horse", 1_000).unwrap();
        assert!(is_settings_file(&data));
        assert!(!String::from_utf8_lossy(&data).contains("secret"), "the content is encrypted");
        assert_eq!(open(&data, "correct horse").unwrap(), b);
        assert_eq!(open(&data, "wrong horse"), Err(OpenError::WrongPassword));
        let mut damaged = data.clone();
        let last = damaged.len() - 1;
        damaged[last] ^= 1;
        assert_eq!(open(&damaged, "correct horse"), Err(OpenError::WrongPassword));
        let mut header = data.clone();
        header[20] ^= 1;
        assert_eq!(open(&header, "correct horse"), Err(OpenError::WrongPassword));
        assert_eq!(open(b"{\"not\":\"it\"}", "x"), Err(OpenError::NotSettings));
        assert_ne!(seal(&b, "correct horse", 1_000).unwrap(), data, "every file gets its own salt and nonce");
    }

    #[test]
    fn known_key_derivation() {
        let mut out = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(b"password", b"salt", 1, &mut out);
        assert_eq!(crate::release::hex(&out), "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b");
    }

    fn portable_at(dir: &Path) -> Paths {
        Paths::resolve(&dir.join("Mountwise.exe"), &dir.join("lad"))
    }

    #[test]
    fn collects_and_applies_to_a_new_portable_copy() {
        let old = TempDir::new("transfer-old");
        let old_paths = portable_at(old.path());
        std::fs::create_dir_all(old_paths.data_dir.join("profiles").join("cloud2")).unwrap();
        let b = sample();
        b.config.save(&old_paths.config).unwrap();
        b.profiles[0].config.save(&old_paths.data_dir.join("profiles").join("cloud2").join("config.json")).unwrap();
        let conf = old.path().join("rclone").join("rclone.conf");
        std::fs::create_dir_all(conf.parent().unwrap()).unwrap();
        std::fs::write(&conf, b.rclone_conf.as_deref().unwrap()).unwrap();
        let collected = collect(&old_paths, Some(&conf), "now").unwrap();
        assert_eq!(collected.profiles.len(), 1);
        assert_eq!(collected.rclone_conf, b.rclone_conf);

        let new = TempDir::new("transfer-new");
        let new_paths = portable_at(new.path());
        Config::portable_default().save(&new_paths.config).unwrap();
        let applied = apply(&collected, &new_paths, "2026-12-04 11:00:00", None).unwrap();
        assert_eq!(applied.profiles, vec!["cloud2".to_string()]);
        let written = applied.rclone_conf.clone().unwrap();
        assert!(written.starts_with(new.path()) && written.to_string_lossy().ends_with("rclone.conf"));
        assert_eq!(std::fs::read_to_string(&written).unwrap(), b.rclone_conf.clone().unwrap());
        let cfg = Config::load(&new_paths.config).unwrap();
        assert_eq!((cfg.drive_letter.as_str(), cfg.remote.as_str()), ("K:", "gdrive:"));
        assert_eq!(cfg.backup_destination, r"K:\Vault\Photos");
        assert_eq!((cfg.cache_dir.as_str(), cfg.rclone_path.as_str(), cfg.cryptomator_path.as_str()), (r"data\cache", "", ""));
        let p = Config::load(&new_paths.data_dir.join("profiles").join("cloud2").join("config.json")).unwrap();
        assert_eq!((p.remote.as_str(), p.drive_letter.as_str()), ("onedrive:", "L:"));
        assert_eq!((p.cache_dir.as_str(), p.rclone_config.as_str()), (r"data\profiles\cloud2\cache", r"rclone\rclone.conf"));
        let kept = applied.kept.unwrap();
        assert!(kept.join("config.json").is_file(), "the settings that were there are kept");
        assert!(!new_paths.data_dir.join("profiles").join("..\\evil").exists());
    }

    #[test]
    fn applies_to_an_installed_copy() {
        let t = TempDir::new("transfer-installed");
        let lad = t.path().join("lad");
        let exe = paths::install_dir(&lad).join("Mountwise.exe");
        let target = Paths::resolve(&exe, &lad);
        assert!(!target.portable);
        let appdata_conf = t.path().join("appdata").join("rclone").join("rclone.conf");
        std::fs::create_dir_all(appdata_conf.parent().unwrap()).unwrap();
        std::fs::write(&appdata_conf, "[other]\ntype = local\n").unwrap();
        let applied = apply(&sample(), &target, "2026-12-04 12:00:00", Some(appdata_conf.clone())).unwrap();
        assert_eq!(applied.config.rclone_config, "");
        assert_eq!(applied.rclone_conf.as_deref(), Some(appdata_conf.as_path()));
        assert!(std::fs::read_to_string(&appdata_conf).unwrap().contains("[gdrive]"));
        assert_eq!(std::fs::read_to_string(applied.kept.unwrap().join("rclone.conf")).unwrap(), "[other]\ntype = local\n");
        let p = Config::load(&target.data_dir.join("profiles").join("cloud2").join("config.json")).unwrap();
        assert!(Path::new(&p.cache_dir).starts_with(target.data_dir.join("profiles").join("cloud2")));
    }

    #[test]
    fn adds_the_extension() {
        assert_eq!(with_extension(r"C:\x\My settings"), PathBuf::from(r"C:\x\My settings.mwsettings"));
        assert_eq!(with_extension(r"C:\x\a.MWSETTINGS"), PathBuf::from(r"C:\x\a.MWSETTINGS"));
    }
}
