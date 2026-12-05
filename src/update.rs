use super::*;
use crate::release;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Update {
    #[default]
    Idle,
    Downloading,
    Ready(PathBuf, String),
    Failed(String),
}

const DOWNLOAD_BASE: &str = "https://github.com/fatih-gh/mountwise/releases/download";

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .user_agent("Mountwise")
        .build()
}

pub(super) fn download_release_file(version: (u32, u32, u32), name: &str, dir: &std::path::Path) -> Result<PathBuf, String> {
    let tag = format!("v{}", rclone::version_string(version));
    let name = name.to_string();
    let a = agent();
    let sums = a
        .get(&format!("{}/{}/{}", DOWNLOAD_BASE, tag, release::SUMS_NAME))
        .call()
        .map_err(|e| format!("the checksums could not be downloaded: {}", e))?
        .into_string()
        .map_err(|e| e.to_string())?;
    let want = release::sha256_for(&sums, &name).ok_or_else(|| format!("{} is not listed in {}", name, release::SUMS_NAME))?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let target = dir.join(&name);
    let partial = dir.join(format!("{}.part", name));
    let mut reader = a
        .get(&format!("{}/{}/{}", DOWNLOAD_BASE, tag, name))
        .call()
        .map_err(|e| format!("{} could not be downloaded: {}", name, e))?
        .into_reader();
    let mut file = std::fs::File::create(&partial).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("the download stopped: {}", e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    drop(file);
    let got = release::hex(&hasher.finalize());
    if got != want {
        let _ = std::fs::remove_file(&partial);
        return Err("the download doesn't match its published checksum, so it was deleted".into());
    }
    let _ = std::fs::remove_file(&target);
    std::fs::rename(&partial, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

fn extract_portable_exe(zip: &std::path::Path, dir: &std::path::Path) -> Result<PathBuf, String> {
    let out = dir.join("extracted");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let tar = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join(r"System32\tar.exe");
    let status = Command::new(&tar)
        .arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(&out)
        .creation_flags(win::CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("the update could not be unpacked: {}", e))?;
    if !status.success() {
        return Err("the update could not be unpacked".into());
    }
    walkdir::WalkDir::new(&out)
        .into_iter()
        .filter_map(Result::ok)
        .map(|e| e.into_path())
        .find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Mountwise.exe")))
        .ok_or_else(|| "the update has no Mountwise.exe".to_string())
}

pub(super) fn download_update(version: (u32, u32, u32), portable: bool, dir: &std::path::Path) -> Result<PathBuf, String> {
    if portable {
        let zip = download_release_file(version, &release::portable_name(version), dir)?;
        let exe = extract_portable_exe(&zip, dir);
        let _ = std::fs::remove_file(&zip);
        exe
    } else {
        download_release_file(version, &release::setup_name(version), dir)
    }
}

impl App {
    pub(super) fn can_self_update(&self) -> bool {
        self.paths.profile.is_none()
    }

    pub(super) fn start_update(&self) {
        if !self.can_self_update() {
            win::shell_open(&PathBuf::from(monitor::RELEASES_PAGE), None);
            return;
        }
        let Some(version) = self.shared.snapshot().latest_app else { return };
        match self.state.borrow().update.clone() {
            Update::Downloading => return,
            Update::Ready(path, v) if v == rclone::version_string(version) => {
                return self.confirm_update(path, v);
            }
            _ => {}
        }
        self.state.borrow_mut().update = Update::Downloading;
        log::write(&format!("Downloading Mountwise {}", rclone::version_string(version)));
        let shared = self.shared.clone();
        let dir = self.paths.data_dir.join("update");
        let portable = self.paths.portable;
        std::thread::spawn(move || {
            let result = download_update(version, portable, &dir).map(|p| (p, rclone::version_string(version)));
            shared.post(Msg::UpdateDownloaded(result));
        });
        self.refresh_ui();
    }

    pub(super) fn on_update_downloaded(self: &Rc<Self>, result: Result<(PathBuf, String), String>) {
        match result {
            Ok((path, version)) => {
                log::write(&format!("Mountwise {} is downloaded and verified", version));
                self.state.borrow_mut().update = Update::Ready(path.clone(), version.clone());
                self.refresh_ui();
                self.confirm_update(path, version);
            }
            Err(e) => {
                log::write(&format!("The update could not be downloaded: {}", e));
                self.state.borrow_mut().update = Update::Failed(e.clone());
                self.refresh_ui();
                self.error(&format!(
                    "Mountwise could not download the update: {}.\n\nYou can download it from the releases page instead.",
                    e
                ));
            }
        }
    }

    fn confirm_update(&self, path: PathBuf, version: String) {
        let yes = self.dialog(|h| {
            win::ask_yes_no(
                h,
                &format!(
                    "Mountwise {} is ready to install.\n\nMountwise closes for a few seconds and starts again. Your drives keep running, so uploads continue.\n\nInstall it now?",
                    version
                ),
                false,
                false,
            )
        });
        if yes {
            self.install_update(path, version);
        }
    }

    fn install_update(&self, path: PathBuf, version: String) {
        if self.backup_active() {
            return self.error("A backup is running. Install the update when it has finished.");
        }
        if matches!(self.phase(), Phase::Starting | Phase::Stopping) {
            return self.error("The drive is starting or stopping. Try again in a moment.");
        }
        for name in paths::list_profiles(&self.paths.profiles_dir()) {
            if win::instance_running(Some(&name)) {
                win::signal(&win::Task::QuitForUpdate.event_for(Some(&name)));
            }
        }
        log::write(&format!("Installing Mountwise {}; the drives keep running", version));
        self.state.borrow_mut().update = Update::Ready(path, version);
        self.state.borrow_mut().installing = true;
        self.exit_now();
    }

    pub(super) fn pending_update(&self) -> Option<PathBuf> {
        let st = self.state.borrow();
        match (&st.update, st.installing) {
            (Update::Ready(path, _), true) => Some(path.clone()),
            _ => None,
        }
    }
}

pub(super) fn replace_exe_after_exit(new_exe: &std::path::Path, exe: &std::path::Path, data_dir: &std::path::Path) {
    let quote = |p: &std::path::Path| p.display().to_string().replace('\'', "''");
    let script = format!(
        "$new = '{}'\r\n$old = '{}'\r\nfor ($i = 0; $i -lt 60; $i++) {{\r\n  try {{ Copy-Item -LiteralPath $new -Destination $old -Force -ErrorAction Stop; break }} catch {{ Start-Sleep -Milliseconds 500 }}\r\n}}\r\nStart-Process -FilePath $old\r\n",
        quote(new_exe),
        quote(exe)
    );
    let file = data_dir.join("update").join("apply-update.ps1");
    if let Err(e) = std::fs::write(&file, script) {
        return log::write(&format!("The update could not be prepared: {}", e));
    }
    let spawned = Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"])
        .arg(&file)
        .creation_flags(win::CREATE_NO_WINDOW)
        .spawn();
    match spawned {
        Ok(_) => log::write("Replacing Mountwise.exe with the new version"),
        Err(e) => log::write(&format!("The update could not be started: {}", e)),
    }
}

pub(super) fn run_setup_after_exit(setup: &std::path::Path) {
    let command =
        format!("/c ping -n 4 127.0.0.1 >nul & \"{}\" /SILENT /SUPPRESSMSGBOXES /NORESTART /restart=1", setup.display());
    match Command::new("cmd.exe").raw_arg(command).creation_flags(win::CREATE_NO_WINDOW).spawn() {
        Ok(_) => log::write("Started the setup"),
        Err(e) => log::write(&format!("The setup could not be started: {}", e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_mountwise_from_a_portable_zip() {
        let base = std::env::temp_dir().join(format!("mw-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src = base.join("src").join("Mountwise-arm64");
        std::fs::create_dir_all(src.join("licenses")).unwrap();
        std::fs::write(src.join("Mountwise.exe"), b"new app").unwrap();
        std::fs::write(src.join("licenses").join("a.txt"), b"x").unwrap();
        let zip = base.join("portable.zip");
        let tar = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap().join(r"System32\tar.exe");
        let made = Command::new(tar)
            .arg("-a")
            .arg("-cf")
            .arg(&zip)
            .arg("-C")
            .arg(base.join("src"))
            .arg("Mountwise-arm64")
            .status()
            .unwrap();
        assert!(made.success());
        let exe = extract_portable_exe(&zip, &base.join("out")).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new app");
        let _ = std::fs::remove_dir_all(&base);
    }
}
