use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Added(String),
    Modified(String),
    Removed(String),
    RenamedFrom(String),
    RenamedTo(String),
}

pub struct MassGuard {
    limit: usize,
    window: Duration,
    fresh: Duration,
    added: HashMap<String, Instant>,
    touched: VecDeque<(Instant, String)>,
    seen: HashSet<String>,
    tripped: bool,
    calls: u64,
}

pub const WINDOW: Duration = Duration::from_secs(60);
pub const FRESH: Duration = Duration::from_secs(60);

fn ignored(path: &str) -> bool {
    let name = path.rsplit('\\').next().unwrap_or(path);
    path.starts_with(".mountwise") || path.contains("\\.mountwise") || name.starts_with("~$") || name.ends_with(".tmp")
}

impl MassGuard {
    pub fn new(limit: usize, window: Duration, fresh: Duration) -> MassGuard {
        MassGuard {
            limit,
            window,
            fresh,
            added: HashMap::new(),
            touched: VecDeque::new(),
            seen: HashSet::new(),
            tripped: false,
            calls: 0,
        }
    }

    #[cfg(test)]
    pub fn tripped(&self) -> bool {
        self.tripped
    }

    #[cfg(test)]
    pub fn reset(&mut self) {
        self.touched.clear();
        self.seen.clear();
        self.tripped = false;
    }

    fn is_fresh(&self, now: Instant, path: &str) -> bool {
        self.added.get(path).is_some_and(|t| now.duration_since(*t) < self.fresh)
    }

    pub fn record(&mut self, now: Instant, change: Change) -> Option<usize> {
        self.calls += 1;
        if self.calls.is_multiple_of(1000) {
            let fresh = self.fresh;
            self.added.retain(|_, t| now.duration_since(*t) < fresh);
        }
        let (path, existing) = match change {
            Change::Added(p) | Change::RenamedTo(p) => {
                self.added.insert(p.to_lowercase(), now);
                return None;
            }
            Change::Modified(p) | Change::Removed(p) | Change::RenamedFrom(p) => (p.to_lowercase(), true),
        };
        if !existing || self.limit == 0 || ignored(&path) || self.is_fresh(now, &path) {
            return None;
        }
        while self.touched.front().is_some_and(|(t, _)| now.duration_since(*t) > self.window) {
            if let Some((_, p)) = self.touched.pop_front() {
                self.seen.remove(&p);
            }
        }
        if self.seen.insert(path.clone()) {
            self.touched.push_back((now, path));
        }
        if !self.tripped && self.touched.len() >= self.limit {
            self.tripped = true;
            return Some(self.touched.len());
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard() -> MassGuard {
        MassGuard::new(5, Duration::from_secs(60), Duration::from_secs(60))
    }

    #[test]
    fn many_changes_to_old_files_trip_once() {
        let mut g = guard();
        let t = Instant::now();
        for i in 0..4 {
            assert_eq!(g.record(t, Change::Modified(format!("docs\\file{}.docx", i))), None);
        }
        assert_eq!(g.record(t, Change::Modified("docs\\file1.docx".into())), None, "the same file counts once");
        assert_eq!(g.record(t, Change::Removed("docs\\file9.docx".into())), Some(5));
        assert_eq!(g.record(t, Change::RenamedFrom("docs\\other.docx".into())), None, "only the first trip is reported");
        assert!(g.tripped());
        g.reset();
        assert!(!g.tripped());
    }

    #[test]
    fn new_files_and_their_writes_are_not_counted() {
        let mut g = guard();
        let t = Instant::now();
        for i in 0..20 {
            let p = format!("photos\\img{}.jpg", i);
            g.record(t, Change::Added(p.clone()));
            assert_eq!(g.record(t + Duration::from_secs(5), Change::Modified(p.clone())), None);
            assert_eq!(g.record(t + Duration::from_secs(6), Change::Removed(p)), None);
        }
        assert!(!g.tripped());
        for i in 0..4 {
            g.record(t + Duration::from_secs(120), Change::Modified(format!("photos\\img{}.jpg", i)));
        }
        assert_eq!(
            g.record(t + Duration::from_secs(120), Change::Modified("photos\\img4.jpg".into())),
            Some(5),
            "old enough now"
        );
    }

    #[test]
    fn changes_spread_over_time_do_not_trip() {
        let mut g = guard();
        let t = Instant::now();
        for i in 0..50 {
            assert_eq!(g.record(t + Duration::from_secs(i * 20), Change::Modified(format!("f{}", i))), None);
        }
    }

    #[test]
    fn own_files_and_temp_files_are_ignored() {
        let mut g = guard();
        let t = Instant::now();
        for i in 0..10 {
            g.record(t, Change::Modified(format!("Backup\\.mountwise\\versions\\v{}", i)));
            g.record(t, Change::Removed(format!(".mountwise\\x{}", i)));
            g.record(t, Change::Removed(format!("docs\\~$doc{}.docx", i)));
            g.record(t, Change::Removed(format!("docs\\x{}.tmp", i)));
        }
        assert!(!g.tripped());
    }

    #[test]
    fn zero_limit_turns_it_off() {
        let mut g = MassGuard::new(0, Duration::from_secs(60), Duration::from_secs(60));
        let t = Instant::now();
        for i in 0..100 {
            assert_eq!(g.record(t, Change::Removed(format!("f{}", i))), None);
        }
    }
}
