use super::*;

impl App {
    pub(super) fn show_details(&self) {
        let snap = self.shared.snapshot();
        let (cfg, speed) = {
            let st = self.state.borrow();
            (st.config.clone(), st.speed_override.clone())
        };
        let limit = speed.unwrap_or_else(|| cfg.bandwidth_limit.clone());
        let mut lines = vec![
            format!("Remote:  {}", cfg.remote_spec()),
            format!("Drive:  {}", cfg.drive().unwrap_or_default()),
            format!("Cache folder:  {}", cfg.cache_dir_path(&self.paths.dir).display()),
            format!("rclone log:  {}", cfg.log_file_path(&self.paths.dir).display()),
            format!("Settings:  {}", self.paths.config.display()),
            format!(
                "rclone setup:  {}{}",
                self.rclone_setup_file(&cfg).map(|p| p.display().to_string()).unwrap_or_else(|| "none yet".into()),
                match self.rclone_setup_file(&cfg) {
                    Some(p) if config::rclone_config_file_is_encrypted(&p) => " (password-protected)",
                    Some(p) if p.is_file() => " (not password-protected)",
                    _ => "",
                }
            ),
            format!("Parallel uploads:  {}", cfg.transfers),
            format!("Upload speed limit:  {}", if limit.is_empty() { "none".to_string() } else { limit }),
        ];
        if let Some(d) = snap.stats.as_ref().and_then(|s| s.disk_cache.as_ref()) {
            lines.push(String::new());
            lines.push(format!("Cache used:  {} in {}", format::bytes(d.bytes_used), format::files(d.files)));
            if let Some(free) = snap.cache_free {
                lines.push(format!("Free on the cache disk:  {}", format::bytes(free as f64)));
            }
            lines.push(format!(
                "Uploading: {}   Queued: {}   Failed: {}",
                d.uploads_in_progress, d.uploads_queued, d.errored_files
            ));
            if d.out_of_space {
                lines.push("WARNING: the cache disk is out of space!".into());
            }
        }
        if let Some((used, total, _, pct)) = snap.about.as_ref().and_then(|a| a.usage()) {
            lines.push(format!(
                "{} storage:  {} of {} used ({}%)",
                cfg.cloud_name(),
                format::bytes(used),
                format::bytes(total),
                pct
            ));
        }
        if snap.login_problem {
            lines.push(String::new());
            lines.push(rclone::login_advice(&cfg.remote_name()));
        }
        if self.paths.portable {
            let outside = cfg.paths_outside(&self.paths.dir);
            lines.push(String::new());
            if outside.is_empty() {
                lines.push(format!("Portable: everything is kept in {}", self.paths.dir.display()));
            } else {
                lines.push("Portable, but these settings point outside the folder:".into());
                lines.extend(outside.into_iter().map(|o| format!("    {}", o)));
            }
        }
        lines.push(String::new());
        lines.push(format!(
            "rclone {}    Mountwise {}{}",
            snap.rclone_version.map(rclone::version_string).unwrap_or_else(|| "?".into()),
            env!("CARGO_PKG_VERSION"),
            if self.paths.portable { " (portable)" } else { "" }
        ));
        self.dialog(|h| win::info(h, &lines.join("\n")));
    }

    pub(super) fn refresh_ui(&self) {
        let snap = self.shared.snapshot();
        self.refresh_ui_with(&snap);
    }

    pub(super) fn refresh_ui_with(&self, snap: &Snapshot) {
        let ui = &self.ui;
        let mut st = self.state.borrow_mut();
        let drive = st.config.drive().unwrap_or_else(|_| "G:".into());
        let cloud = st.config.cloud_name();
        let phase = st.engine.phase;
        let pending = st.engine.last_pending;
        let uploading = phase == Phase::Running && pending > 0;
        let progress = if uploading { snap.progress.clone() } else { None };
        let upload_line = progress.as_ref().map(|p| {
            let mut parts = vec![format!("{} left", format::files(p.files))];
            if p.remaining_bytes > 0.0 {
                parts.push(format::bytes(p.remaining_bytes));
            }
            if p.speed > 0.0 {
                parts.push(format::speed(p.speed));
            }
            if let Some(eta) = p.eta_secs {
                parts.push(format::duration(eta));
            }
            parts.join(", ")
        });
        let short_line = progress.as_ref().map(|p| {
            if p.speed > 0.0 {
                format!("{}, {}", format::files(p.files), format::speed(p.speed))
            } else {
                format::files(p.files)
            }
        });
        let (icon, text) = st.engine.status(&drive, short_line.as_deref());
        let text = if st.locking { format!("{} - locking vaults...", text) } else { text };

        if st.last_icon != Some(icon) {
            match self.badged.borrow().as_ref() {
                Some((_, b)) => ui.tray.set_icon(&b[icon_index(icon)]),
                None => ui.tray.set_icon(&self.icons.small[icon_index(icon)]),
            }
            st.last_icon = Some(icon);
        }
        let tip: String = format!("Mountwise - {}", text).chars().take(120).collect();
        if tip != st.last_tip {
            ui.tray.set_tip(&tip);
            set_menu_text(&ui.mi_status, &text);
            st.last_tip = tip;
        }

        let busy = st.engine.uploading();
        let want_awake = st.config.keep_awake_while_uploading && busy;
        if want_awake != st.keep_awake {
            win::keep_awake(want_awake);
            st.keep_awake = want_awake;
            log::write(&format!("Keep awake: {}", want_awake));
        }
        let reason = (st.config.block_shutdown_while_uploading && busy).then(|| {
            format!(
                "{} still uploading to {}. Shutting down now delays them until next time.",
                format::files(st.engine.last_pending.max(1)),
                st.config.cloud_name()
            )
        });
        if reason != st.block_reason {
            win::set_shutdown_reason(self.host_hwnd(), reason.as_deref());
            st.block_reason = reason;
        }

        let can_start = matches!(phase, Phase::Stopped | Phase::Error);
        let can_stop = matches!(phase, Phase::Running | Phase::Starting);
        ui.mi_start.set_enabled(can_start);
        ui.mi_stop.set_enabled(can_stop);
        ui.mi_drive.set_enabled(phase == Phase::Running);
        ui.mi_cancel_stop.set_enabled(st.engine.stop_when_idle);

        let upper = cloud.to_uppercase();
        let (eyebrow, headline, detail) = match phase {
            Phase::Running if uploading && st.applied_pause.is_some() => (
                format!("{} · RUNNING AT {}", upper, drive),
                format!("Uploads paused, {} waiting", format::files(pending)),
                match st.applied_pause {
                    Some(Pause::Guard) => {
                        "Paused by the ransomware guard. Check your files, then choose Resume uploads.".to_string()
                    }
                    Some(Pause::User) => "Files wait safely in the local cache until you resume.".to_string(),
                    Some(p) => format!("Paused because of the {}. Files wait safely in the local cache.", p.label()),
                    None => String::new(),
                },
            ),
            Phase::Running if uploading && st.engine.offline => (
                format!("{} · RUNNING AT {}", upper, drive),
                format!("Offline, {} waiting", format::files(pending)),
                "Files wait safely in the local cache and upload when you're back online.".to_string(),
            ),
            Phase::Running if uploading => (
                format!("{} · RUNNING AT {}", upper, drive),
                format!("Uploading {}", format::files(pending)),
                format!(
                    "{}. {}",
                    upload_line.clone().unwrap_or_default(),
                    if st.engine.stop_when_idle { "The drive stops when this is done." } else { "Stopping waits for this." }
                ),
            ),
            Phase::Running if !st.engine.status_known => (
                format!("{} · RUNNING AT {}", upper, drive),
                format!("{} is running", cloud),
                format!("Open it as drive {}. The upload status isn't known right now.", drive),
            ),
            Phase::Running => (
                format!("{} · RUNNING AT {}", upper, drive),
                format!("{} is ready", cloud),
                format!("Open it as drive {}. Everything is uploaded.", drive),
            ),
            Phase::Starting => (
                format!("{} · STARTING", upper),
                "Starting...".into(),
                format!("Mounting {} as {}", st.config.remote_spec(), drive),
            ),
            Phase::Stopping => (format!("{} · STOPPING", upper), "Stopping...".into(), "Unmounting the drive safely.".into()),
            Phase::Stopped if st.mount_when_online.is_some_and(|(_, logged)| logged) => (
                format!("{} · WAITING", upper),
                "Waiting for the internet".to_string(),
                "The drive starts as soon as this PC is online. Press Start to try now.".to_string(),
            ),
            Phase::Stopped => {
                (format!("{} · STOPPED", upper), format!("{} is stopped", cloud), "Press Start to mount the drive.".into())
            }
            Phase::Error => (format!("{} · PROBLEM", upper), text.clone(), "Press Start to try again, or open the log.".into()),
        };
        let usage = snap.about.as_ref().and_then(|a| a.usage());
        let c = &snap.crypto;
        let no_idle = c.without_idle_lock();
        let vault_hint = if !no_idle.is_empty() {
            format!(
                "Tip: turn on \"Lock when idle\" in Cryptomator's vault options for {}. Then a forgotten vault locks itself.",
                no_idle.join(", ")
            )
        } else {
            String::new()
        };
        if !no_idle.is_empty() && !st.idle_tip_shown {
            st.idle_tip_shown = true;
            log::write(&format!("Vaults without idle auto-lock: {}", no_idle.join(", ")));
        }
        let status = shell::DriveStatus {
            kind: match icon {
                Icon::Stopped => 0,
                Icon::Busy => 1,
                Icon::Ok => 2,
                Icon::Uploading => 3,
                Icon::Error => 4,
            },
            eyebrow: eyebrow.into(),
            headline: headline.into(),
            detail: detail.into(),
            show_progress: uploading,
            progress: progress.as_ref().and_then(|p| p.percent).map(|p| p as f32 / 100.0).unwrap_or(0.0),
            progress_known: progress.as_ref().is_some_and(|p| p.percent.is_some()),
            can_start,
            can_stop,
            stop_label: if phase == Phase::Starting { "Cancel" } else { "Stop" }.into(),
            can_open: phase == Phase::Running,
            open_label: format!("Open {}", drive).into(),
            stop_queued: st.engine.stop_when_idle,
            storage_known: usage.is_some(),
            storage_free: usage.map(|(_, _, free, _)| format!("{} free", format::bytes(free))).unwrap_or_default().into(),
            storage_used: usage
                .map(|(used, total, _, pct)| format!("{} of {} used ({}%)", format::bytes(used), format::bytes(total), pct))
                .unwrap_or_default()
                .into(),
            storage_fraction: usage.map(|(used, total, _, _)| (used / total) as f32).unwrap_or(0.0),
            storage_warn: usage.is_some_and(|(_, _, _, pct)| pct >= st.config.quota_warn_percent),
            backup_title: Default::default(),
            backup_detail: Default::default(),
            cryptomator_running: c.running,
            can_lock: c.running && !st.locking,
            vault_hint: vault_hint.into(),
            drive_line: format!("{} at {}", cloud, drive).into(),
        };

        let mut notices = Vec::new();
        if snap.login_problem && phase == Phase::Running {
            notices.push(shell::notice(
                "login",
                2,
                format!("Your {} login stopped working, so uploads can't finish.", cloud),
                "How to fix",
            ));
        }
        if let Some((_, _, free, pct)) = usage.filter(|u| u.3 >= st.config.quota_warn_percent) {
            notices.push(shell::notice(
                "details",
                1,
                format!("{} is {}% full; {} free. New files may fail to upload.", cloud, pct, format::bytes(free)),
                "Details",
            ));
        }
        match st.applied_pause {
            Some(Pause::User) => notices.push(shell::notice(
                "resume",
                1,
                "Uploads are paused. Files wait safely in the local cache.".into(),
                "Resume",
            )),
            Some(p) if p.automatic() && phase == Phase::Running => notices.push(shell::notice(
                "anyway",
                0,
                format!("Uploads are paused because of the {}. They continue when it ends.", p.label()),
                "Upload anyway",
            )),
            _ => {}
        }
        if let Some(n) = st.mass_alert {
            notices.push(shell::notice(
                "mass",
                2,
                format!(
                    "{} files on {} were changed or deleted within a minute. If you didn't do this, it could be ransomware. Uploads are paused so your cloud copies stay safe.",
                    n, drive
                ),
                "Resume uploads",
            ));
        }
        if st.locking {
            notices.push(shell::notice("", 0, "Locking your vaults...".into(), ""));
        }
        if let (Some(have), Some(latest)) = (snap.rclone_version, snap.latest_rclone) {
            if st.config.check_rclone_updates && latest > have {
                notices.push(shell::notice(
                    "rclone",
                    0,
                    format!(
                        "rclone {} is available (you have {}).",
                        rclone::version_string(latest),
                        rclone::version_string(have)
                    ),
                    "Update",
                ));
            }
        }
        if let Some(latest) = snap.latest_app.filter(|latest| {
            st.config.check_app_updates
                && rclone::parse_version(env!("CARGO_PKG_VERSION")).map(|have| *latest > have).unwrap_or(false)
        }) {
            let installed = !self.paths.portable && self.paths.profile.is_none();
            notices.push(match &st.update {
                update::Update::Downloading => {
                    shell::notice("", 0, format!("Downloading Mountwise {}...", rclone::version_string(latest)), "")
                }
                update::Update::Ready(_, v) => {
                    shell::notice("app", 0, format!("Mountwise {} is downloaded and ready to install.", v), "Install")
                }
                _ => shell::notice(
                    "app",
                    0,
                    format!("Mountwise {} is available.", rclone::version_string(latest)),
                    if installed { "Update now" } else { "Download" },
                ),
            });
        }

        let view =
            ShellView { status, vaults: shell::vault_rows(c, &st.kits), activity: shell::activity_rows(&st.activity), notices };
        let startup = install::startup_link().exists();
        ui.mi_startup.set_checked(startup);
        drop(st);
        self.update_shell(snap, view);
    }
}
