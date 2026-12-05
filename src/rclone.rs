use crate::config::Config;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

pub const RC_USER: &str = "mountwise";

#[derive(Clone)]
pub struct Rc {
    port: u16,
    auth: String,
    agent: ureq::Agent,
}

impl Rc {
    pub fn new(port: u16, password: &str) -> Rc {
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(2)).try_proxy_from_env(false).build();
        let token = base64(format!("{}:{}", RC_USER, password).as_bytes());
        Rc { port, auth: format!("Basic {}", token), agent }
    }

    pub fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let url = format!("http://127.0.0.1:{}/{}", self.port, method);
        match self.agent.post(&url).timeout(timeout).set("Authorization", &self.auth).send_json(params) {
            Ok(resp) => resp.into_json::<Value>().map_err(|e| e.to_string()),
            Err(ureq::Error::Status(code, resp)) => {
                let body = resp.into_string().unwrap_or_default();
                Err(format!("rclone answered {}: {}", code, body.trim()))
            }
            Err(e) => Err(e.to_string()),
        }
    }

    fn quick(&self, method: &str, params: Value) -> Result<Value, String> {
        self.call(method, params, Duration::from_secs(3))
    }

    pub fn vfs_stats(&self) -> Result<VfsStats, String> {
        serde_json::from_value(self.quick("vfs/stats", json!({}))?).map_err(|e| e.to_string())
    }

    pub fn vfs_queue(&self) -> Result<Vec<QueueItem>, String> {
        let v = self.quick("vfs/queue", json!({}))?;
        let q: QueueResponse = serde_json::from_value(v).map_err(|e| e.to_string())?;
        Ok(q.queue.unwrap_or_default())
    }

    pub fn queue_retry(&self, id: u64) -> Result<(), String> {
        self.quick("vfs/queue-set-expiry", json!({ "id": id, "expiry": -1.0e9, "relative": false })).map(|_| ())
    }

    pub fn queue_hold(&self, id: u64) -> Result<(), String> {
        self.quick("vfs/queue-set-expiry", json!({ "id": id, "expiry": HOLD_SECONDS, "relative": false })).map(|_| ())
    }

    pub fn queue_release(&self, id: u64) -> Result<(), String> {
        self.quick("vfs/queue-set-expiry", json!({ "id": id, "expiry": 0.0, "relative": false })).map(|_| ())
    }

    pub fn core_stats(&self) -> Result<CoreStats, String> {
        serde_json::from_value(self.quick("core/stats", json!({}))?).map_err(|e| e.to_string())
    }

    pub fn pid(&self) -> Result<u32, String> {
        let v = self.quick("core/pid", json!({}))?;
        v.get("pid").and_then(Value::as_u64).map(|p| p as u32).ok_or_else(|| "no pid".into())
    }

    pub fn quit(&self) -> Result<(), String> {
        let _ = self.quick("core/quit", json!({}));
        Ok(())
    }

    pub fn set_bwlimit(&self, rate: &str) -> Result<(), String> {
        self.quick("core/bwlimit", json!({ "rate": rate })).map(|_| ())
    }

    pub fn about(&self, remote_name: &str) -> Result<About, String> {
        let v = self.call("operations/about", json!({ "fs": remote_name }), Duration::from_secs(60))?;
        serde_json::from_value(v).map_err(|e| e.to_string())
    }

    pub fn refresh_all(&self) -> Result<(), String> {
        self.call("vfs/refresh", json!({ "recursive": true }), Duration::from_secs(1800)).map(|_| ())
    }
}

fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DiskCache {
    pub bytes_used: f64,
    pub files: u64,
    pub uploads_in_progress: u64,
    pub uploads_queued: u64,
    pub errored_files: u64,
    pub out_of_space: bool,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct VfsStats {
    pub disk_cache: Option<DiskCache>,
}

impl VfsStats {
    pub fn pending(&self) -> Option<u64> {
        self.disk_cache.as_ref().map(|d| d.uploads_in_progress + d.uploads_queued)
    }
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct QueueItem {
    #[serde(default)]
    pub id: u64,
    pub name: String,
    pub size: f64,
    pub uploading: bool,
    pub tries: u32,
    #[serde(default)]
    pub expiry: f64,
}

pub const HOLD_SECONDS: f64 = 1.0e9;

impl QueueItem {
    pub fn held(&self) -> bool {
        self.expiry > HOLD_SECONDS / 2.0
    }
}

#[derive(Deserialize, Debug, Default)]
#[serde(default)]
struct QueueResponse {
    queue: Option<Vec<QueueItem>>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Transfer {
    pub name: String,
    pub size: f64,
    pub bytes: f64,
    pub speed: f64,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct CoreStats {
    pub speed: f64,
    pub transferring: Option<Vec<Transfer>>,
}

#[derive(Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct About {
    pub total: Option<f64>,
    pub used: Option<f64>,
    pub free: Option<f64>,
}

impl About {
    pub fn usage(&self) -> Option<(f64, f64, f64, u32)> {
        let total = self.total.filter(|t| *t > 0.0)?;
        let used = self.used.unwrap_or(0.0);
        let free = self.free.unwrap_or(total - used).max(0.0);
        Some((used, total, free, ((used / total) * 100.0).round() as u32))
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Progress {
    pub files: u64,
    pub remaining_bytes: f64,
    pub speed: f64,
    pub eta_secs: Option<f64>,
    pub percent: Option<u32>,
}

pub fn progress(pending: u64, queue: &[QueueItem], stats: &CoreStats, peak: &mut f64) -> Progress {
    let transfers = stats.transferring.as_deref().unwrap_or(&[]);
    let mut remaining = 0.0;
    let mut speed = 0.0;
    for item in queue {
        match transfers.iter().find(|t| t.name == item.name) {
            Some(t) => {
                remaining += (item.size - t.bytes).max(0.0);
                speed += t.speed;
            }
            None => remaining += item.size,
        }
    }
    if speed <= 0.0 && !transfers.is_empty() {
        speed = stats.speed;
    }
    if remaining > *peak {
        *peak = remaining;
    }
    let percent = if *peak > 0.0 { Some((100.0 * (1.0 - remaining / *peak)).round().clamp(0.0, 100.0) as u32) } else { None };
    Progress {
        files: pending.max(queue.len() as u64),
        remaining_bytes: remaining,
        speed,
        eta_secs: if speed > 0.0 { Some(remaining / speed) } else { None },
        percent,
    }
}

pub fn mount_args(cfg: &Config, app_dir: &Path, speed_override: Option<&str>) -> Result<Vec<String>, String> {
    let drive = cfg.drive()?;
    let mut a: Vec<String> = vec![
        "mount".into(),
        cfg.remote_spec(),
        drive,
        "--volname".into(),
        cfg.volume_name.clone(),
        "--vfs-cache-mode".into(),
        "full".into(),
        "--vfs-cache-max-size".into(),
        cfg.cache_max_size.clone(),
        "--vfs-cache-max-age".into(),
        cfg.cache_max_age.clone(),
        "--vfs-cache-min-free-space".into(),
        cfg.cache_min_free_space.clone(),
        "--vfs-write-back".into(),
        cfg.write_back.clone(),
        "--transfers".into(),
        cfg.transfers.clamp(1, 32).to_string(),
        "--dir-cache-time".into(),
        "1000h".into(),
        "--poll-interval".into(),
        "15s".into(),
        "--buffer-size".into(),
        "32M".into(),
        "--drive-chunk-size".into(),
        "32M".into(),
        "--retries".into(),
        "10".into(),
        "--low-level-retries".into(),
        "20".into(),
        "--rc".into(),
        "--rc-addr".into(),
        format!("127.0.0.1:{}", cfg.rc_port),
        "--cache-dir".into(),
        cfg.cache_dir_path(app_dir).to_string_lossy().into_owned(),
        "--log-file".into(),
        cfg.log_file_path(app_dir).to_string_lossy().into_owned(),
        "--log-level".into(),
        "INFO".into(),
    ];
    if let Some(t) = cfg.temp_dir_path(app_dir) {
        a.push("--temp-dir".into());
        a.push(t.to_string_lossy().into_owned());
    }
    let limit = speed_override.unwrap_or(cfg.bandwidth_limit.trim());
    if !limit.is_empty() {
        a.push("--bwlimit".into());
        a.push(limit.to_string());
    }
    a.extend(cfg.extra_args.iter().cloned());
    Ok(a)
}

pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let start = text
        .find('v')
        .map(|i| i + 1)
        .filter(|i| text[*i..].starts_with(|c: char| c.is_ascii_digit()))
        .or_else(|| text.find(|c: char| c.is_ascii_digit()))?;
    let digits: String = text[start..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let mut it = digits.split('.').map(|p| p.parse::<u32>());
    match (it.next(), it.next(), it.next()) {
        (Some(Ok(a)), Some(Ok(b)), Some(Ok(c))) => Some((a, b, c)),
        _ => None,
    }
}

pub fn version_string(v: (u32, u32, u32)) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}

pub fn read_log_since(path: &Path, offset: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if offset <= len {
        let _ = f.seek(SeekFrom::Start(offset));
    }
    let mut buf = Vec::new();
    let _ = f.take(4 * 1024 * 1024).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

pub fn log_shows_login_problem(log: &str) -> bool {
    let lower = log.to_lowercase();
    ["invalid_grant", "token expired", "couldn't fetch token", "unauthorized_client", "token has been expired or revoked"]
        .iter()
        .any(|k| lower.contains(k))
}

pub fn login_advice(remote_name: &str) -> String {
    format!(
        "Your cloud login expired or was revoked.\n\nOpen a terminal and run:\n    rclone config reconnect {}\nthen press Start again.\n\nGoogle Drive with your own OAuth client: set it to \"In production\" in Google Cloud Console. While it is in \"Testing\", Google ends the login every 7 days.",
        remote_name
    )
}

#[derive(Debug, Clone, PartialEq)]
pub enum DuplicateScan {
    Found(Vec<String>),
    None,
    NotApplicable,
}

pub fn parse_duplicate_scan(output: &str) -> DuplicateScan {
    if output.to_lowercase().contains("can't have duplicate names") {
        return DuplicateScan::NotApplicable;
    }
    let found: Vec<String> = output
        .lines()
        .filter(|l| l.contains("duplicate names") || l.contains("duplicate directories"))
        .filter_map(|l| {
            let after = l.split_once("NOTICE:").map(|(_, r)| r).unwrap_or(l).trim();
            after.rsplit_once(": Found").map(|(name, _)| name.trim().to_string())
        })
        .collect();
    if found.is_empty() {
        DuplicateScan::None
    } else {
        DuplicateScan::Found(found)
    }
}

pub fn failure_hint(log: &str, remote_name: &str, rc_port: u16, log_path: &str) -> String {
    let lower = log.to_lowercase();
    if log_shows_login_problem(log) {
        return login_advice(remote_name);
    }
    if lower.contains("didn't find section in config file") || lower.contains("not found in config") {
        return format!("The remote \"{}\" was not found in your rclone config.", remote_name);
    }
    if lower.contains("bwlimit") {
        return "The upload speed limit setting is not valid. Open Settings and fix or clear it.".into();
    }
    if lower.contains("winfsp") || lower.contains("cgofuse") {
        return "WinFsp problem. Reinstall it:\n    winget install WinFsp.WinFsp\nthen restart Windows.".into();
    }
    if lower.contains("only one usage of each socket") || lower.contains("address already in use") || lower.contains("bind:") {
        return format!("Port {} is used by another program. Change RcPort in config.json.", rc_port);
    }
    let errors: Vec<&str> =
        log.lines().filter(|l| l.contains("ERROR") || l.contains("CRITICAL") || l.contains("Fatal")).collect();
    if !errors.is_empty() {
        let tail = &errors[errors.len().saturating_sub(6)..];
        return format!("rclone reported:\n\n{}", tail.join("\n"));
    }
    format!("See the rclone log for details:\n{}", log_path)
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_reference() {
        assert_eq!(base64(b"mountwise:abc"), "bW91bnR3aXNlOmFiYw==");
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(base64(b"ab"), "YWI=");
    }

    #[test]
    fn parses_rc_responses() {
        let stats: VfsStats = serde_json::from_str(r#"{"diskCache":{"bytesUsed":1048576,"erroredFiles":1,"files":3,"hashType":0,"outOfSpace":false,"path":"x","pathMeta":"y","uploadsInProgress":2,"uploadsQueued":5},"fs":"gdrive:","inUse":1,"metadataCache":{"dirs":4,"files":9}}"#).unwrap();
        assert_eq!(stats.pending(), Some(7));
        assert_eq!(stats.disk_cache.unwrap().errored_files, 1);
        let none: VfsStats = serde_json::from_str("{}").unwrap();
        assert_eq!(none.pending(), None);

        let q: QueueResponse = serde_json::from_str(
            r#"{"queue":[{"name":"a.jpg","id":1,"size":100,"expiry":-1.5,"tries":0,"delay":5,"uploading":true}]}"#,
        )
        .unwrap();
        assert_eq!(q.queue.unwrap()[0].name, "a.jpg");

        let about: About = serde_json::from_str(r#"{"total":100,"used":91,"trashed":1,"other":0,"free":9}"#).unwrap();
        assert_eq!(about.usage(), Some((91.0, 100.0, 9.0, 91)));
        let unlimited: About = serde_json::from_str(r#"{"used":5}"#).unwrap();
        assert_eq!(unlimited.usage(), None);
    }

    #[test]
    fn upload_progress() {
        let queue = vec![
            QueueItem { id: 1, name: "a".into(), size: 100.0, uploading: true, tries: 0, expiry: 0.0 },
            QueueItem { id: 2, name: "b".into(), size: 300.0, uploading: false, tries: 0, expiry: HOLD_SECONDS },
        ];
        let stats = CoreStats {
            speed: 0.0,
            transferring: Some(vec![Transfer { name: "a".into(), size: 100.0, bytes: 40.0, speed: 20.0 }]),
        };
        let mut peak = 0.0;
        let p = progress(2, &queue, &stats, &mut peak);
        assert_eq!(p.remaining_bytes, 360.0);
        assert_eq!(p.speed, 20.0);
        assert_eq!(p.eta_secs, Some(18.0));
        assert_eq!(p.percent, Some(0));
        let p2 = progress(1, &queue[1..], &CoreStats::default(), &mut peak);
        assert_eq!(p2.percent, Some(17));
        assert_eq!(p2.eta_secs, None);
    }

    #[test]
    fn mount_arguments() {
        let mut c = Config::default();
        c.bandwidth_limit = "5M:off".into();
        c.extra_args = vec!["--drive-pacer-burst".into(), "200".into()];
        let dir = Path::new("/apps/gdm");
        let a = mount_args(&c, dir, None).unwrap();
        assert_eq!(&a[..3], &["mount", "gdrive:", "G:"]);
        let joined = a.join(" ");
        assert!(joined.contains("--vfs-cache-mode full"));
        assert!(joined.contains("--transfers 8"));
        assert!(joined.contains("--rc-addr 127.0.0.1:5572"));
        assert!(joined.contains("--bwlimit 5M:off"));
        assert!(joined.ends_with("--drive-pacer-burst 200"));
        assert!(!joined.contains("rc-pass"), "the password must not be on the command line");
        let b = mount_args(&c, dir, Some("1M:off")).unwrap().join(" ");
        assert!(b.contains("--bwlimit 1M:off"));
        assert!(!b.contains("--temp-dir"), "default: Windows' temp folder");
        let p = mount_args(&Config::portable_default(), dir, None).unwrap().join(" ");
        assert!(p.contains(&format!("--temp-dir {}", dir.join(r"data\temp").display())), "{}", p);
        assert!(p.contains(&format!("--cache-dir {}", dir.join(r"data\cache").display())), "{}", p);
    }

    #[test]
    fn versions() {
        assert_eq!(parse_version("rclone v1.68.2\n- os/version: windows 11"), Some((1, 68, 2)));
        assert_eq!(parse_version("v1.69.0-beta.8400"), Some((1, 69, 0)));
        assert_eq!(parse_version("rclone v1.70.1"), Some((1, 70, 1)));
        assert_eq!(parse_version("nothing"), None);
        assert!(parse_version("rclone v1.68.2").unwrap() < (1, 69, 0));
    }

    #[test]
    fn login_problems_in_the_log() {
        assert!(log_shows_login_problem(
            "2026/12/01 ERROR : photo.jpg: Failed to copy: couldn't fetch token: invalid_grant: maybe token expired?"
        ));
        assert!(log_shows_login_problem("oauth2: \"invalid_grant\" \"Token has been expired or revoked.\""));
        assert!(!log_shows_login_problem("INFO  : photo.jpg: Copied (new)"));
    }

    #[test]
    fn duplicate_scans() {
        let out = "2026/12/01 10:00:00 NOTICE: Vault/d/AB/CD.c9r: Found 2 files with duplicate names\n2026/12/01 10:00:01 NOTICE: Photos: Found 2 duplicate directories\n";
        assert_eq!(parse_duplicate_scan(out), DuplicateScan::Found(vec!["Vault/d/AB/CD.c9r".into(), "Photos".into()]));
        assert_eq!(parse_duplicate_scan("2026/12/01 NOTICE: done\n"), DuplicateScan::None);
        assert_eq!(
            parse_duplicate_scan("ERROR : can't have duplicate names here. Perhaps you wanted --by-hash ?"),
            DuplicateScan::NotApplicable
        );
    }

    #[test]
    fn hints() {
        assert!(failure_hint("ERROR : couldn't fetch token: invalid_grant", "gdrive:", 5572, "x")
            .contains("rclone config reconnect gdrive:"));
        assert!(
            failure_hint("Fatal error: bind: Only one usage of each socket address", "gdrive:", 5572, "x").contains("Port 5572")
        );
        assert!(
            failure_hint("Fatal error: failed to mount FUSE fs: cgofuse: cannot find winfsp", "g:", 1, "x").contains("WinFsp")
        );
        assert!(failure_hint("INFO : nothing\nERROR : boom", "g:", 1, "x").contains("ERROR : boom"));
        assert!(failure_hint("", "g:", 1, "C:\\log").contains("C:\\log"));
    }
}
