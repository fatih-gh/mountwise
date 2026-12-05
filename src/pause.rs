use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pause {
    Guard,
    User,
    Metered,
    BatterySaver,
}

impl Pause {
    pub(super) fn label(self) -> &'static str {
        match self {
            Pause::Guard => "ransomware guard",
            Pause::User => "you paused them",
            Pause::Metered => "metered connection",
            Pause::BatterySaver => "battery saver",
        }
    }

    pub(super) fn automatic(self) -> bool {
        matches!(self, Pause::Metered | Pause::BatterySaver)
    }
}

fn pause_file(paths: &Paths) -> PathBuf {
    paths.data_dir.join("uploads-paused.txt")
}

pub(super) fn live_limit(speed_override: Option<&str>, config_limit: &str) -> String {
    let limit = speed_override.unwrap_or(config_limit).trim();
    if limit.is_empty() || limit.contains(',') {
        "off".to_string()
    } else {
        limit.to_string()
    }
}

impl App {
    pub(super) fn wanted_pause(&self, snap: &Snapshot) -> Option<Pause> {
        let st = self.state.borrow();
        let auto = if st.config.pause_on_metered && snap.net.is_some_and(|n| n.online && n.metered) {
            Some(Pause::Metered)
        } else if st.config.pause_on_battery_saver && snap.battery_saver {
            Some(Pause::BatterySaver)
        } else {
            None
        };
        if st.mass_alert.is_some() {
            Some(Pause::Guard)
        } else if st.speed_override.as_deref() == Some("1") {
            Some(Pause::User)
        } else if auto.is_some() && auto != st.pause_override {
            auto
        } else {
            None
        }
    }

    pub(super) fn current_pause(&self) -> Option<Pause> {
        self.state.borrow().applied_pause
    }

    pub(super) fn sync_pause(&self, snap: &Snapshot) {
        {
            let mut st = self.state.borrow_mut();
            let auto_now = if st.config.pause_on_metered && snap.net.is_some_and(|n| n.online && n.metered) {
                Some(Pause::Metered)
            } else if st.config.pause_on_battery_saver && snap.battery_saver {
                Some(Pause::BatterySaver)
            } else {
                None
            };
            if st.pause_override.is_some() && st.pause_override != auto_now {
                st.pause_override = None;
            }
        }
        let wanted = self.wanted_pause(snap);
        let (before, rc, running, limit) = {
            let mut st = self.state.borrow_mut();
            let before = std::mem::replace(&mut st.applied_pause, wanted);
            st.engine.paused = wanted.map(|p| p.label().to_string());
            (
                before,
                st.rc.clone(),
                st.engine.phase == Phase::Running,
                live_limit(st.speed_override.as_deref(), &st.config.bandwidth_limit),
            )
        };
        self.shared.ctl.lock().unwrap().hold_uploads = wanted.is_some();
        if before == wanted {
            return;
        }
        log::write(&match wanted {
            Some(p) => format!("Uploads paused: {}", p.label()),
            None => format!("Uploads resumed (limit {})", limit),
        });
        if running {
            if let Some(rc) = rc {
                if let Err(e) = rc.set_bwlimit(if wanted.is_some() { "1" } else { &limit }) {
                    log::write(&format!("Could not change the upload limit: {}", e));
                }
            }
        }
        match (before, wanted) {
            (_, Some(p)) if p.automatic() => self.balloon(
                Level::Info,
                &format!(
                    "Uploads are paused because of the {}. Files wait safely in the local cache and upload when it ends.",
                    p.label()
                ),
                false,
            ),
            (Some(p), None) if p.automatic() => self.balloon(Level::Info, "Uploads continue.", false),
            _ => {}
        }
    }

    pub(super) fn save_pause(&self) {
        let st = self.state.borrow();
        let text = match (st.mass_alert, st.speed_override.as_deref()) {
            (Some(n), _) => Some(format!("guard {}", n)),
            (None, Some("1")) => Some("user".to_string()),
            _ => None,
        };
        let file = pause_file(&self.paths);
        match text {
            Some(t) => {
                let _ = std::fs::write(file, t);
            }
            None => {
                let _ = std::fs::remove_file(file);
            }
        }
    }

    pub(super) fn restore_pause(&self) {
        let Ok(text) = std::fs::read_to_string(pause_file(&self.paths)) else { return };
        let mut st = self.state.borrow_mut();
        let mut words = text.split_whitespace();
        match words.next() {
            Some("guard") => {
                st.mass_alert = Some(words.next().and_then(|n| n.parse().ok()).unwrap_or(0));
                log::write("Uploads stay paused: the ransomware guard warning from the last session was not resolved");
            }
            Some("user") => {
                st.speed_override = Some("1".into());
                log::write("Uploads stay paused, as they were when Mountwise closed");
            }
            _ => {}
        }
    }

    pub(super) fn upload_anyway(&self) {
        let mut st = self.state.borrow_mut();
        if let Some(p) = st.applied_pause.filter(|p| p.automatic()) {
            st.pause_override = Some(p);
            log::write(&format!("Uploading anyway despite the {}", p.label()));
        }
    }

    pub(super) fn resume_uploads(&self) {
        match self.current_pause() {
            Some(Pause::Guard) => self.resume_after_mass_change(),
            Some(Pause::User) => self.set_speed_limit(""),
            Some(_) => self.upload_anyway(),
            None => {}
        }
        self.sync_pause(&self.shared.snapshot());
        self.refresh_ui();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_limits() {
        assert_eq!(live_limit(None, ""), "off");
        assert_eq!(live_limit(None, "5M:off"), "5M:off");
        assert_eq!(live_limit(Some("1M:off"), "5M:off"), "1M:off");
        assert_eq!(live_limit(None, "08:00,5M:off 23:00,off"), "off");
    }
}
