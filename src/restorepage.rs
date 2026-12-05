use super::*;
use crate::backup::restore::{self, FileItem, Target};
use slint::{ModelRc, SharedString, VecModel};
use std::collections::HashSet;

const SHOWN: usize = 500;

#[derive(Default)]
pub(super) struct RestoreState {
    dests: Vec<(String, String, String)>,
    versions: Vec<String>,
    items: Vec<FileItem>,
    shown: Vec<usize>,
    selected: HashSet<usize>,
    running: bool,
}

fn version_label(stamp: &str) -> String {
    let readable = match (stamp.get(..10), stamp.get(11..16)) {
        (Some(d), Some(t)) => format!("{} {}", d, t.replace('.', ":")),
        _ => stamp.to_string(),
    };
    format!("As before the backup of {}", readable)
}

impl App {
    pub(super) fn wire_restore(self: &Rc<Self>) {
        let m = &self.shell.main;
        let w = Rc::downgrade(self);
        let w2 = w.clone();
        m.on_open_restore(move || {
            if let Some(a) = w2.upgrade() {
                a.show_restore();
            }
        });
        let w2 = w.clone();
        m.on_rs_dest_changed(move |i| {
            if let Some(a) = w2.upgrade() {
                a.restore_load(i.max(0) as usize, 0);
            }
        });
        let w2 = w.clone();
        m.on_rs_version_changed(move |i| {
            if let Some(a) = w2.upgrade() {
                let dest = a.shell.main.get_rs_dest().max(0) as usize;
                a.restore_load(dest, i.max(0) as usize);
            }
        });
        let w2 = w.clone();
        m.on_rs_search(move |q| {
            if let Some(a) = w2.upgrade() {
                a.restore_filter(&q);
            }
        });
        let w2 = w.clone();
        m.on_rs_toggle(move |i| {
            if let Some(a) = w2.upgrade() {
                a.restore_toggle(i.max(0) as usize);
            }
        });
        let w2 = w.clone();
        m.on_rs_select_all(move || {
            if let Some(a) = w2.upgrade() {
                a.restore_select_all();
            }
        });
        let w2 = w.clone();
        m.on_rs_to_folder(move || {
            if let Some(a) = w2.upgrade() {
                if a.modal.get() == 0 {
                    a.restore_to_folder();
                }
            }
        });
        m.on_rs_to_original(move || {
            if let Some(a) = w.upgrade() {
                if a.modal.get() == 0 {
                    a.restore_to_original();
                }
            }
        });
    }

    pub(super) fn show_restore(&self) {
        let mut dests: Vec<(String, String, String)> = Vec::new();
        for e in health::load_history(&self.paths).iter().rev().filter(|e| !e.stopped) {
            let key = e.dest.trim().to_lowercase();
            if !dests.iter().any(|d| d.0.trim().to_lowercase() == key) {
                dests.push((e.dest.clone(), e.mode.clone(), e.source.clone()));
            }
        }
        let current = self.shell.main.get_bk_dest().trim().to_lowercase();
        let pick = dests.iter().position(|d| d.0.trim().to_lowercase() == current).unwrap_or(0);
        let m = &self.shell.main;
        m.set_rs_dests(ModelRc::new(VecModel::from(
            dests
                .iter()
                .map(|(d, mode, _)| {
                    SharedString::from(format!("{}  ({})", d, if mode == "folder" { "folder" } else { "photos" }))
                })
                .collect::<Vec<_>>(),
        )));
        m.set_rs_query("".into());
        self.restore_state.borrow_mut().dests = dests;
        self.restore_load(pick, 0);
        m.set_page(8);
        self.show_main();
    }

    fn restore_load(&self, dest: usize, version: usize) {
        let m = &self.shell.main;
        let (root, mode, source) = match self.restore_state.borrow().dests.get(dest) {
            Some(d) => d.clone(),
            None => {
                m.set_rs_items(ModelRc::new(VecModel::from(Vec::<shell::RestoreItem>::new())));
                m.set_rs_message("There is no backup to restore from yet.".into());
                m.set_rs_selected(0);
                return;
            }
        };
        let root_path = PathBuf::from(root.trim());
        if !root_path.is_dir() {
            m.set_rs_items(ModelRc::new(VecModel::from(Vec::<shell::RestoreItem>::new())));
            m.set_rs_message(format!("{} isn't available. If it is in a vault, unlock the vault first.", root.trim()).into());
            m.set_rs_selected(0);
            return;
        }
        let versions = restore::versions(&root_path);
        let version = version.min(versions.len());
        let chosen = if version == 0 { None } else { versions.get(version - 1).map(String::as_str) };
        let items = restore::files(&root_path, chosen);
        let mut labels = vec![SharedString::from("Latest")];
        labels.extend(versions.iter().map(|v| SharedString::from(version_label(v))));
        m.set_rs_versions(ModelRc::new(VecModel::from(labels)));
        m.set_rs_dest(dest as i32);
        m.set_rs_version(version as i32);
        m.set_rs_can_original(mode == "folder" && !source.trim().is_empty() && std::path::Path::new(source.trim()).is_dir());
        {
            let mut st = self.restore_state.borrow_mut();
            st.versions = versions;
            st.items = items;
            st.selected.clear();
        }
        let query = m.get_rs_query().to_string();
        self.restore_filter(&query);
    }

    fn restore_filter(&self, query: &str) {
        {
            let mut st = self.restore_state.borrow_mut();
            st.shown = restore::matching(&st.items, query);
        }
        self.restore_push();
    }

    fn restore_push(&self) {
        let st = self.restore_state.borrow();
        let m = &self.shell.main;
        let rows: Vec<shell::RestoreItem> = st
            .shown
            .iter()
            .take(SHOWN)
            .map(|&i| shell::RestoreItem {
                path: st.items[i].rel.replace('/', "\\").into(),
                size: format::bytes(st.items[i].size as f64).into(),
                selected: st.selected.contains(&i),
            })
            .collect();
        m.set_rs_items(ModelRc::new(VecModel::from(rows)));
        m.set_rs_selected(st.selected.len() as i32);
        if !st.running {
            let message = if st.items.is_empty() {
                "Nothing to restore here.".to_string()
            } else if st.shown.len() > SHOWN {
                format!("{} files match; the first {} are shown. Search to narrow it down.", st.shown.len(), SHOWN)
            } else {
                format!("{} of {} files. {} selected.", st.shown.len(), st.items.len(), st.selected.len())
            };
            m.set_rs_message(message.into());
        }
    }

    fn restore_toggle(&self, row: usize) {
        {
            let mut st = self.restore_state.borrow_mut();
            let Some(&i) = st.shown.get(row) else { return };
            if !st.selected.remove(&i) {
                st.selected.insert(i);
            }
        }
        self.restore_push();
    }

    fn restore_select_all(&self) {
        {
            let mut st = self.restore_state.borrow_mut();
            let shown: Vec<usize> = st.shown.clone();
            if shown.iter().all(|i| st.selected.contains(i)) {
                st.selected.clear();
            } else {
                st.selected.extend(shown);
            }
        }
        self.restore_push();
    }

    fn restore_selection(&self) -> Option<(PathBuf, Option<String>, Vec<String>, String)> {
        let m = &self.shell.main;
        let st = self.restore_state.borrow();
        let (root, _, source) = st.dests.get(m.get_rs_dest().max(0) as usize)?.clone();
        let version = (m.get_rs_version().max(0) as usize).checked_sub(1).and_then(|v| st.versions.get(v).cloned());
        let mut rels: Vec<String> = st.selected.iter().map(|&i| st.items[i].rel.clone()).collect();
        rels.sort();
        (!rels.is_empty()).then(|| (PathBuf::from(root.trim()), version, rels, source))
    }

    fn restore_to_folder(&self) {
        let Some((root, version, rels, _)) = self.restore_selection() else { return };
        let picker = &self.backup.picker;
        let owner = self.hwnd();
        if !self.dialog(|_| picker.run(Some(nwg::ControlHandle::Hwnd(owner as _)))) {
            return;
        }
        let Ok(dir) = picker.get_selected_item() else { return };
        self.start_restore(root, version, rels, Target::Folder(PathBuf::from(dir)));
    }

    fn restore_to_original(&self) {
        let Some((root, version, rels, source)) = self.restore_selection() else { return };
        let sure = self.dialog(|h| {
            win::ask_yes_no(
                h,
                &format!(
                    "Put {} file(s) back in their original place in {}?\n\nFiles that are there now are kept next to them as \"name (before restore)\".",
                    rels.len(),
                    source.trim()
                ),
                false,
                false,
            )
        });
        if sure {
            self.start_restore(root, version, rels, Target::Original(PathBuf::from(source.trim())));
        }
    }

    fn start_restore(&self, root: PathBuf, version: Option<String>, rels: Vec<String>, target: Target) {
        self.restore_state.borrow_mut().running = true;
        let m = &self.shell.main;
        m.set_rs_busy(true);
        m.set_rs_message(format!("Restoring {} file(s)...", rels.len()).into());
        log::write(&format!(
            "Restoring {} file(s) from {} ({}) to {:?}",
            rels.len(),
            root.display(),
            version.as_deref().unwrap_or("latest"),
            target
        ));
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let report = restore::restore(&root, version.as_deref(), &rels, &target, &AtomicBool::new(false));
            shared.post(Msg::RestoreDone(Box::new(report)));
        });
    }

    pub(super) fn on_restore_done(&self, rep: crate::backup::restore::RestoreReport) {
        self.restore_state.borrow_mut().running = false;
        let m = &self.shell.main;
        m.set_rs_busy(false);
        log::write(&format!(
            "Restore finished: {} restored, {} kept aside, {} failed",
            rep.restored,
            rep.kept_aside,
            rep.failed.len()
        ));
        let mut text = format!("{} file(s) restored.", rep.restored);
        if rep.kept_aside > 0 {
            text.push_str(&format!(" {} file(s) that were there were kept as \"before restore\".", rep.kept_aside));
        }
        if !rep.failed.is_empty() {
            text.push_str(&format!(" {} could not be restored:", rep.failed.len()));
            for (f, why) in rep.failed.iter().take(5) {
                text.push_str(&format!("\n{}: {}", f.replace('/', "\\"), why));
            }
        }
        m.set_rs_message(text.clone().into());
        self.dialog(|h| win::info(h, &text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_labels() {
        assert_eq!(version_label("2026-11-01 10.05.00"), "As before the backup of 2026-11-01 10:05");
    }
}
