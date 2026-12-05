use crate::paths::{self, Paths};

use crate::win;
use std::path::{Path, PathBuf};
use std::time::Duration;
use winreg::enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS};
use winreg::RegKey;

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Mountwise";
const LINK_NAME: &str = "Mountwise.lnk";
const LEGACY_LINK_NAME: &str = "GDrive Mount.lnk";
const LEGACY_UNINSTALL_KEY: &str = "GDriveMount";

fn appdata() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default()
}

fn local_appdata() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default()
}

pub fn start_menu_link() -> PathBuf {
    appdata().join(r"Microsoft\Windows\Start Menu\Programs").join(LINK_NAME)
}

pub fn startup_link() -> PathBuf {
    appdata().join(r"Microsoft\Windows\Start Menu\Programs\Startup").join(LINK_NAME)
}

pub fn create_link(link: &Path, exe: &Path, args: &str) -> Result<(), String> {
    let mut sl = mslnk::ShellLink::new(exe).map_err(|e| format!("{:?}", e))?;
    if !args.is_empty() {
        sl.set_arguments(Some(args.to_string()));
    }
    sl.set_working_dir(exe.parent().map(|p| p.to_string_lossy().into_owned()));
    sl.set_icon_location(Some(exe.to_string_lossy().into_owned()));
    sl.set_name(Some("Mount a cloud drive with rclone, safely".into()));
    if let Some(dir) = link.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    sl.create_lnk(link).map_err(|e| format!("{:?}", e))
}

pub fn set_start_at_sign_in(on: bool, exe: &Path) -> Result<(), String> {
    let link = startup_link();
    if on {
        create_link(&link, exe, "--background")
    } else if link.exists() {
        std::fs::remove_file(&link).map_err(|e| e.to_string())
    } else {
        Ok(())
    }
}

pub fn install() -> i32 {
    match do_install() {
        Ok(msg) => {
            if !msg.is_empty() {
                win::info(std::ptr::null_mut(), &msg);
            }
            0
        }
        Err(e) => {
            win::error(std::ptr::null_mut(), &format!("Installing failed:\n\n{}", e));
            1
        }
    }
}

fn do_install() -> Result<String, String> {
    let here = Paths::current();
    let lad = local_appdata();
    let dir = paths::install_dir(&lad);
    let target = dir.join("Mountwise.exe");

    if win::app_running() {
        return Err("Mountwise (or the older GDrive Mount) is running. Press Stop, then right-click its tray icon and choose Exit. Then install again.".into());
    }
    remove_legacy_entries();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let same = here.exe.to_string_lossy().eq_ignore_ascii_case(&target.to_string_lossy());
    if !same {
        let mut last = String::new();
        let copied = (0..20).any(|_| match std::fs::copy(&here.exe, &target) {
            Ok(_) => true,
            Err(e) => {
                last = e.to_string();
                std::thread::sleep(Duration::from_millis(250));
                false
            }
        });
        if !copied {
            return Err(format!("Could not copy the app: {}", last));
        }
    }

    let bundled = here.dir.join("rclone.exe");
    if bundled.is_file() && !same {
        let _ = std::fs::copy(&bundled, dir.join("rclone.exe"));
    }
    for old in ["Mountwise.ps1", "Mountwise.ico", "Install.cmd", "README.md"] {
        let _ = std::fs::remove_file(dir.join(old));
    }

    create_link(&start_menu_link(), &target, "")?;
    let had_startup = startup_link().exists();
    if had_startup {
        create_link(&startup_link(), &target, "--background")?;
    }

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu.create_subkey(UNINSTALL_KEY).map_err(|e| e.to_string())?;
    let exe = target.to_string_lossy().into_owned();
    let size_kb = std::fs::metadata(&target).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
    let _ = key.set_value("DisplayName", &"Mountwise");
    let _ = key.set_value("DisplayVersion", &env!("CARGO_PKG_VERSION"));
    let _ = key.set_value("Publisher", &"Mountwise");
    let _ = key.set_value("DisplayIcon", &format!("{},0", exe));
    let _ = key.set_value("InstallLocation", &dir.to_string_lossy().into_owned());
    let _ = key.set_value("UninstallString", &format!("\"{}\" --uninstall", exe));
    let _ = key.set_value("NoModify", &1u32);
    let _ = key.set_value("NoRepair", &1u32);
    let _ = key.set_value("EstimatedSize", &size_kb);

    if !had_startup
        && win::ask_yes_no(
            std::ptr::null_mut(),
            "Mountwise is installed.\n\nStart it automatically when you sign in to Windows?",
            false,
            false,
        )
    {
        let _ = create_link(&startup_link(), &target, "--background");
    }
    win::shell_open(&target, None);
    Ok(String::new())
}

fn remove_legacy_entries() {
    let programs = appdata().join(r"Microsoft\Windows\Start Menu\Programs");
    for link in [programs.join(LEGACY_LINK_NAME), programs.join("Startup").join(LEGACY_LINK_NAME)] {
        let _ = std::fs::remove_file(link);
    }
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(parent) = hkcu.open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Uninstall", KEY_ALL_ACCESS) {
        let _ = parent.delete_subkey_all(LEGACY_UNINSTALL_KEY);
    }
}

pub fn uninstall() -> i32 {
    if win::app_running() {
        win::info(
            std::ptr::null_mut(),
            "Mountwise is running.\n\nOpen it, press Stop, then right-click the tray icon and choose Exit. Then uninstall again.",
        );
        return 1;
    }
    let lad = local_appdata();
    let dir = paths::install_dir(&lad);
    for link in [start_menu_link(), startup_link()] {
        let _ = std::fs::remove_file(link);
    }
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(parent) = hkcu.open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Uninstall", KEY_ALL_ACCESS) {
        let _ = parent.delete_subkey_all("Mountwise");
    }
    crate::toast::unregister();
    let installed = Paths::resolve(&dir.join("Mountwise.exe"), &lad);
    let backup = installed.data_dir.join("config-backup.json");
    let kept = installed.config.exists() && std::fs::copy(&installed.config, &backup).is_ok();
    let _ = std::process::Command::new("cmd.exe")
        .raw_arg(format!("/c ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"", dir.display()))
        .creation_flags(win::CREATE_NO_WINDOW)
        .spawn();
    let mut msg = String::from(
        "Mountwise was uninstalled.\n\nThe rclone cache and logs in %LOCALAPPDATA%\\rclone were kept, because the cache may hold files that haven't uploaded yet.",
    );
    if kept {
        msg.push_str(&format!("\n\nA copy of your settings was saved to:\n{}", backup.display()));
    }
    win::info(std::ptr::null_mut(), &msg);
    0
}

use std::os::windows::process::CommandExt;
