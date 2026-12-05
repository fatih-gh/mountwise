pub const RATES: [(&str, &str); 7] = [
    ("No limit", "off"),
    ("10 MB/s", "10M"),
    ("5 MB/s", "5M"),
    ("2 MB/s", "2M"),
    ("1 MB/s", "1M"),
    ("512 KB/s", "512K"),
    ("256 KB/s", "256K"),
];

#[derive(Debug, Clone, PartialEq)]
pub enum Speed {
    AllDay(usize),
    ByTime(Vec<(String, usize)>),
}

fn rate_index(rate: &str) -> Option<usize> {
    let upload = rate.split(':').next().unwrap_or(rate).trim();
    RATES.iter().position(|(_, r)| r.eq_ignore_ascii_case(upload))
}

fn valid_time(t: &str) -> bool {
    let Some((h, m)) = t.split_once(':') else { return false };
    h.len() == 2 && m.len() == 2 && h.parse::<u32>().is_ok_and(|h| h < 24) && m.parse::<u32>().is_ok_and(|m| m < 60)
}

pub fn normalize_time(t: &str) -> Option<String> {
    let t = t.trim();
    let (h, m) = t.split_once(':').unwrap_or((t, "00"));
    let text = format!("{:0>2}:{:0>2}", h.trim(), m.trim());
    valid_time(&text).then_some(text)
}

pub fn parse(text: &str) -> Option<Speed> {
    let text = text.trim();
    if text.is_empty() {
        return Some(Speed::AllDay(0));
    }
    if !text.contains(',') {
        return rate_index(text).map(Speed::AllDay);
    }
    let mut rows = Vec::new();
    for part in text.split_whitespace() {
        let (time, rate) = part.split_once(',')?;
        if !valid_time(time) {
            return None;
        }
        rows.push((time.to_string(), rate_index(rate)?));
    }
    Some(Speed::ByTime(rows))
}

fn rate_text(i: usize) -> String {
    match RATES.get(i).map(|r| r.1) {
        Some("off") | None => "off".to_string(),
        Some(r) => format!("{}:off", r),
    }
}

pub fn serialize(speed: &Speed) -> Result<String, String> {
    match speed {
        Speed::AllDay(0) => Ok(String::new()),
        Speed::AllDay(i) => Ok(rate_text(*i)),
        Speed::ByTime(rows) => {
            if rows.is_empty() {
                return Ok(String::new());
            }
            let mut sorted = Vec::new();
            for (time, rate) in rows {
                let t = normalize_time(time).ok_or_else(|| format!("\"{}\" is not a time like 08:00.", time.trim()))?;
                if sorted.iter().any(|(s, _): &(String, usize)| *s == t) {
                    return Err(format!("{} is in the schedule twice.", t));
                }
                sorted.push((t, *rate));
            }
            sorted.sort();
            Ok(sorted.iter().map(|(t, r)| format!("{},{}", t, rate_text(*r))).collect::<Vec<_>>().join(" "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_rclone_schedules() {
        assert_eq!(parse(""), Some(Speed::AllDay(0)));
        assert_eq!(parse("5M:off"), Some(Speed::AllDay(2)));
        assert_eq!(parse("1m"), Some(Speed::AllDay(4)));
        assert_eq!(parse("08:00,5M:off 23:00,off"), Some(Speed::ByTime(vec![("08:00".into(), 2), ("23:00".into(), 0)])));
        assert_eq!(parse("Mon-08:00,5M"), None, "weekday schedules stay as text");
        assert_eq!(parse("3M"), None, "speeds without a choice stay as text");
        assert_eq!(serialize(&Speed::AllDay(0)).unwrap(), "");
        assert_eq!(serialize(&Speed::AllDay(3)).unwrap(), "2M:off");
        let rows = Speed::ByTime(vec![("23:00".into(), 0), ("8".into(), 2), (" 12:30 ".into(), 5)]);
        assert_eq!(serialize(&rows).unwrap(), "08:00,5M:off 12:30,512K:off 23:00,off");
        assert_eq!(
            parse(&serialize(&rows).unwrap()),
            Some(Speed::ByTime(vec![("08:00".into(), 2), ("12:30".into(), 5), ("23:00".into(), 0)]))
        );
        assert!(serialize(&Speed::ByTime(vec![("25:00".into(), 1)])).is_err());
        assert!(serialize(&Speed::ByTime(vec![("08:00".into(), 1), ("8:00".into(), 2)])).is_err());
        assert_eq!(serialize(&Speed::ByTime(vec![])).unwrap(), "");
    }

    #[test]
    fn written_schedules_pass_the_settings_check() {
        let text = serialize(&Speed::ByTime(vec![("07:15".into(), 1), ("22:00".into(), 0)])).unwrap();
        let cfg = crate::config::Config { bandwidth_limit: text, ..Default::default() };
        assert!(cfg.validate().iter().all(|p| !p.contains("speed")), "{:?}", cfg.validate());
    }
}
