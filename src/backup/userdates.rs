use super::time::DateTime;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const FILE: &str = "dates.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Precision {
    Year,
    Month,
    Day,
    Minute,
    Second,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserDate {
    pub local: String,
    #[serde(default)]
    pub offset_secs: i64,
    #[serde(default)]
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entered {
    pub when: DateTime,
    pub precision: Precision,
    pub unix: Option<i64>,
}

impl UserDate {
    pub fn new(text: &str, name: &str, local_offset: fn(i64) -> i64) -> Result<UserDate, String> {
        let (when, precision) = parse(text).ok_or_else(|| {
            format!("\"{}\" isn't a date Mountwise understands. Use 2015, 2015-07, 2015-07-14 or 2015-07-14 18:30.", text.trim())
        })?;
        let offset = if precision >= Precision::Day { offset_for_local(when, local_offset) } else { 0 };
        Ok(UserDate { local: normalize(when, precision), offset_secs: offset, name: name.to_string() })
    }

    pub fn entered(&self) -> Option<Entered> {
        let (when, precision) = parse(&self.local)?;
        let unix = (precision >= Precision::Day).then(|| when.to_unix() - self.offset_secs);
        Some(Entered { when, precision, unix })
    }
}

pub fn offset_for_local(local: DateTime, local_offset: fn(i64) -> i64) -> i64 {
    let wall = local.to_unix();
    let first = local_offset(wall);
    local_offset(wall - first)
}

pub fn parse(text: &str) -> Option<(DateTime, Precision)> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let (date, time) = match t.split_once(['T', ' ']) {
        Some((d, rest)) => (d.trim(), Some(rest.trim())),
        None => (t, None),
    };
    let parts: Vec<&str> = date.split(['-', '.', '/']).collect();
    if parts.iter().any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let num = |s: &str| s.parse::<u32>().ok();
    let (year, month, day) = match parts.as_slice() {
        [y] if y.len() == 4 => (num(y)?, None, None),
        [y, m] if y.len() == 4 => (num(y)?, Some(num(m)?), None),
        [y, m, d] if y.len() == 4 => (num(y)?, Some(num(m)?), Some(num(d)?)),
        [d, m, y] if y.len() == 4 && date.contains('.') => (num(y)?, Some(num(m)?), Some(num(d)?)),
        _ => return None,
    };
    if !(1800..=9999).contains(&year) {
        return None;
    }
    let (hour, minute, second, time_precision) = match time {
        None | Some("") => (12, 0, 0, None),
        Some(t) => {
            let p: Vec<&str> = t.split(':').collect();
            match p.as_slice() {
                [h, m] => (num(h)?, num(m)?, 0, Some(Precision::Minute)),
                [h, m, s] => (num(h)?, num(m)?, num(s)?, Some(Precision::Second)),
                _ => return None,
            }
        }
    };
    if time_precision.is_some() && day.is_none() {
        return None;
    }
    let precision = match (month, day, time_precision) {
        (None, _, _) => Precision::Year,
        (Some(_), None, _) => Precision::Month,
        (Some(_), Some(_), None) => Precision::Day,
        (Some(_), Some(_), Some(p)) => p,
    };
    let when = DateTime::new(year as i32, month.unwrap_or(1), day.unwrap_or(1), hour, minute, second)?;
    Some((when, precision))
}

pub fn normalize(d: DateTime, precision: Precision) -> String {
    match precision {
        Precision::Year => format!("{:04}", d.year),
        Precision::Month => format!("{:04}-{:02}", d.year, d.month),
        Precision::Day => format!("{:04}-{:02}-{:02}", d.year, d.month, d.day),
        Precision::Minute => format!("{:04}-{:02}-{:02} {:02}:{:02}", d.year, d.month, d.day, d.hour, d.minute),
        Precision::Second => {
            format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", d.year, d.month, d.day, d.hour, d.minute, d.second)
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UserDates {
    pub by_hash: BTreeMap<String, UserDate>,
}

impl UserDates {
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.by_hash.is_empty()
    }

    pub fn get(&self, sha256: &str) -> Option<&UserDate> {
        self.by_hash.get(sha256)
    }

    pub fn path(backup_root: &Path) -> PathBuf {
        backup_root.join(super::index::DIR).join(FILE)
    }

    pub fn load(backup_root: &Path) -> UserDates {
        let by_hash =
            std::fs::read_to_string(Self::path(backup_root)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        UserDates { by_hash }
    }

    pub fn save(&self, backup_root: &Path) -> Result<(), String> {
        let path = Self::path(backup_root);
        let dir = path.parent().ok_or("bad backup folder")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(&self.by_hash).map_err(|e| e.to_string())?;
        let tmp = dir.join(format!("{}.tmp", FILE));
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::testdata::TempDir;

    fn plus3(_: i64) -> i64 {
        3 * 3600
    }

    fn summer_time(unix: i64) -> i64 {
        if unix >= 1_720_000_000 {
            2 * 3600
        } else {
            3600
        }
    }

    fn p(t: &str) -> Option<(String, Precision)> {
        parse(t).map(|(d, pr)| (normalize(d, pr), pr))
    }

    #[test]
    fn understands_dates_people_type() {
        assert_eq!(p("2015"), Some(("2015".into(), Precision::Year)));
        assert_eq!(p(" 2015-7 "), Some(("2015-07".into(), Precision::Month)));
        assert_eq!(p("2015-07-14"), Some(("2015-07-14".into(), Precision::Day)));
        assert_eq!(p("2015/07/14 18:30"), Some(("2015-07-14 18:30".into(), Precision::Minute)));
        assert_eq!(p("2015-07-14T18:30:15"), Some(("2015-07-14 18:30:15".into(), Precision::Second)));
        assert_eq!(p("14.07.2015"), Some(("2015-07-14".into(), Precision::Day)));
        assert_eq!(p("14.07.2015 09:05"), Some(("2015-07-14 09:05".into(), Precision::Minute)));
        for bad in ["", "15", "2015-13", "2015-02-30", "2015-07-14 25:00", "2015 18:30", "14/07/2015", "July 2015", "1700"] {
            assert_eq!(p(bad), None, "{:?}", bad);
        }
    }

    #[test]
    fn keeps_the_users_time_zone() {
        let d = UserDate::new("2015-07-14 18:30", "scan.jpg", plus3).unwrap();
        assert_eq!(d.local, "2015-07-14 18:30");
        assert_eq!(d.offset_secs, 3 * 3600);
        let e = d.entered().unwrap();
        assert_eq!(e.precision, Precision::Minute);
        assert_eq!(e.unix, Some(DateTime::new(2015, 7, 14, 15, 30, 0).unwrap().to_unix()));
        let year = UserDate::new("2015", "scan.jpg", plus3).unwrap();
        assert_eq!(year.entered().unwrap().unix, None);
        let day = UserDate::new("2015-07-14", "scan.jpg", plus3).unwrap().entered().unwrap();
        assert_eq!(day.when.hour, 12);
        assert!(UserDate::new("someday", "x", plus3).is_err());
        let summer = DateTime::new(2024, 7, 14, 1, 30, 0).unwrap();
        assert_eq!(offset_for_local(summer, summer_time), 2 * 3600);
    }

    #[test]
    fn saved_in_the_backup() {
        let t = TempDir::new("userdates");
        assert!(UserDates::load(t.path()).is_empty());
        let mut all = UserDates::default();
        all.by_hash.insert("ab".into(), UserDate::new("2015-07", "a.jpg", plus3).unwrap());
        all.save(t.path()).unwrap();
        let back = UserDates::load(t.path());
        assert_eq!(back, all);
        assert_eq!(back.get("ab").unwrap().local, "2015-07");
        std::fs::write(UserDates::path(t.path()), "{ broken").unwrap();
        assert!(UserDates::load(t.path()).is_empty());
    }
}
