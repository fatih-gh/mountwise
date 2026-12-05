pub const SUMS_NAME: &str = "SHA256SUMS.txt";

pub fn setup_name(version: (u32, u32, u32)) -> String {
    setup_name_for(version, cfg!(target_arch = "aarch64"))
}

pub fn setup_name_for(version: (u32, u32, u32), arm64: bool) -> String {
    format!("Mountwise-Setup-v{}.{}.{}{}.exe", version.0, version.1, version.2, if arm64 { "-arm64" } else { "" })
}

pub fn portable_name(version: (u32, u32, u32)) -> String {
    portable_name_for(version, cfg!(target_arch = "aarch64"))
}

pub fn portable_name_for(version: (u32, u32, u32), arm64: bool) -> String {
    format!("Mountwise-portable-v{}.{}.{}{}.zip", version.0, version.1, version.2, if arm64 { "-arm64" } else { "" })
}

pub fn sha256_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let file = parts.next()?.trim_start_matches('*');
        (file.eq_ignore_ascii_case(name) && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_checksum_of_a_file() {
        let a = "a".repeat(64);
        let b = "B".repeat(64);
        let sums = format!("{}  Mountwise-portable-v3.1.0.zip\n{} *Mountwise-Setup-v3.1.0.exe\r\nbroken line\n", a, b);
        assert_eq!(sha256_for(&sums, &setup_name_for((3, 1, 0), false)), Some("b".repeat(64)));
        assert_eq!(setup_name_for((3, 1, 0), true), "Mountwise-Setup-v3.1.0-arm64.exe");
        assert_eq!(portable_name_for((3, 1, 0), false), "Mountwise-portable-v3.1.0.zip");
        assert_eq!(portable_name_for((3, 1, 0), true), "Mountwise-portable-v3.1.0-arm64.zip");
        assert_eq!(sha256_for(&sums, &portable_name_for((3, 1, 0), false)), Some("a".repeat(64)));
        assert_eq!(sha256_for(&sums, "Mountwise-portable-v3.1.0.zip"), Some(a));
        assert_eq!(sha256_for(&sums, "Mountwise-Setup-v3.2.0.exe"), None);
        assert_eq!(sha256_for("xyz  Mountwise-Setup-v3.1.0.exe", "Mountwise-Setup-v3.1.0.exe"), None);
    }

    #[test]
    fn hex_is_lowercase() {
        assert_eq!(hex(&[0, 15, 255]), "000fff");
    }
}
