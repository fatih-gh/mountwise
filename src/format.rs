pub fn bytes(b: f64) -> String {
    const K: f64 = 1024.0;
    if b >= K * K * K * K {
        format!("{:.2} TB", b / (K * K * K * K))
    } else if b >= K * K * K {
        format!("{:.1} GB", b / (K * K * K))
    } else if b >= K * K {
        format!("{:.1} MB", b / (K * K))
    } else if b >= K {
        format!("{:.0} KB", b / K)
    } else {
        format!("{:.0} B", b.max(0.0))
    }
}

pub fn speed(bytes_per_sec: f64) -> String {
    format!("{}/s", bytes(bytes_per_sec))
}

pub fn duration(secs: f64) -> String {
    if secs < 60.0 {
        "less than a minute".into()
    } else if secs < 3600.0 {
        format!("about {} min", (secs / 60.0).ceil() as u64)
    } else {
        let h = (secs / 3600.0).floor() as u64;
        let m = ((secs % 3600.0) / 60.0).round() as u64;
        format!("about {} h {} min", h, m)
    }
}

pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn files(n: u64) -> String {
    if n == 1 {
        "1 file".into()
    } else {
        format!("{} files", n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(bytes(0.0), "0 B");
        assert_eq!(bytes(1536.0), "2 KB");
        assert_eq!(bytes(5.0 * 1024.0 * 1024.0), "5.0 MB");
        assert_eq!(bytes(20.0 * 1024.0 * 1024.0 * 1024.0), "20.0 GB");
        assert_eq!(speed(12.0 * 1024.0 * 1024.0), "12.0 MB/s");
        assert_eq!(duration(30.0), "less than a minute");
        assert_eq!(duration(61.0), "about 2 min");
        assert_eq!(duration(3600.0 + 15.0 * 60.0), "about 1 h 15 min");
        assert_eq!(files(1), "1 file");
        assert_eq!(files(3), "3 files");
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(12345), "12,345");
        assert_eq!(thousands(1234567), "1,234,567");
    }
}
