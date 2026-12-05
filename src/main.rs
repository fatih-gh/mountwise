#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]

mod backup;
mod config;
mod cryptomator;
mod engine;
mod format;
mod keepoffline;
mod log;
mod massguard;
mod paths;
mod rclone;
mod release;
mod schedule;
mod transfer;

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod guard;
#[cfg(windows)]
mod install;
#[cfg(windows)]
mod jumplist;
#[cfg(windows)]
mod monitor;
#[cfg(windows)]
mod toast;
#[cfg(windows)]
mod win;

fn main() {
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().skip(1).map(|a| a.to_ascii_lowercase()).collect();
        let has = |name: &str| {
            args.iter().any(|a| a == &format!("--{}", name) || a == &format!("-{}", name) || a == &format!("/{}", name))
        };
        let raw: Vec<String> = std::env::args().skip(1).collect();
        let code = if has("guard") {
            guard::run(&raw)
        } else if has("backup") {
            app::backup_cli(&raw)
        } else if has("install") {
            install::install()
        } else if has("uninstall") {
            install::uninstall()
        } else {
            let task = win::Task::ALL.into_iter().find(|t| *t != win::Task::Show && has(t.flag())).unwrap_or(win::Task::Show);
            app::run(has("background") || task.quiet(), task)
        };
        std::process::exit(code);
    }
    #[cfg(not(windows))]
    {
        eprintln!("Mountwise runs on Windows. On other systems only the tests are built: cargo test");
        std::process::exit(1);
    }
}
