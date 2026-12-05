use super::time::DateTime;
use regex::Regex;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    Exif,
    Video,
    Takeout,
    FileName,
    User,
    FileTime,
}

impl Source {
    pub fn describe(self) -> &'static str {
        match self {
            Source::Exif => "photo data (EXIF)",
            Source::Video => "video data",
            Source::Takeout => "Google Takeout data",
            Source::FileName => "file name",
            Source::User => "date you entered",
            Source::FileTime => "file's modified date",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dated {
    pub when: DateTime,
    pub source: Source,
}

fn plausible(dt: DateTime, max_year: i32) -> bool {
    dt.year >= 1950 && dt.year <= max_year
}

pub fn parse_exif_datetime(s: &str) -> Option<DateTime> {
    let s = s.trim().trim_matches('\0');
    let digits: Vec<u32> =
        s.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).filter_map(|p| p.parse().ok()).collect();
    match digits.as_slice() {
        [y, mo, d, h, mi, sec, ..] => DateTime::new(*y as i32, *mo, *d, *h, *mi, *sec),
        [y, mo, d] => DateTime::date(*y as i32, *mo, *d),
        _ => None,
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ExifInfo {
    pub taken: Option<DateTime>,
    pub camera: Option<String>,
}

pub fn read_exif(path: &Path, max_year: i32) -> ExifInfo {
    use exif::{In, Tag};
    let mut info = ExifInfo::default();
    let Ok(file) = File::open(path) else { return info };
    let Ok(exif) = exif::Reader::new().read_from_container(&mut BufReader::new(file)) else { return info };
    let text = |tag: Tag| -> Option<String> {
        match exif.get_field(tag, In::PRIMARY).map(|f| &f.value) {
            Some(exif::Value::Ascii(parts)) => parts
                .first()
                .map(|b| String::from_utf8_lossy(b).trim().trim_matches('\0').trim().to_string())
                .filter(|s| !s.is_empty()),
            _ => None,
        }
    };
    for tag in [Tag::DateTimeOriginal, Tag::DateTimeDigitized, Tag::DateTime] {
        if let Some(dt) = text(tag).and_then(|t| parse_exif_datetime(&t)) {
            if plausible(dt, max_year) {
                info.taken = Some(dt);
                break;
            }
        }
    }
    info.camera = camera_name(text(Tag::Make).as_deref(), text(Tag::Model).as_deref());
    info
}

pub fn camera_name(make: Option<&str>, model: Option<&str>) -> Option<String> {
    let tidy = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let make = make.map(tidy).filter(|s| !s.is_empty());
    let model = model.map(tidy).filter(|s| !s.is_empty());
    match (make, model) {
        (Some(mk), Some(md)) => {
            let first = mk.split_whitespace().next().unwrap_or(&mk).to_lowercase();
            Some(if md.to_lowercase().starts_with(&first) { md } else { format!("{} {}", mk, md) })
        }
        (None, Some(md)) => Some(md),
        (Some(mk), None) => Some(mk),
        (None, None) => None,
    }
}

#[cfg(test)]
pub fn from_exif(path: &Path, max_year: i32) -> Option<DateTime> {
    read_exif(path, max_year).taken
}

pub fn from_video(path: &Path, max_year: i32, local_offset: fn(i64) -> i64) -> Option<DateTime> {
    let mut f = BufReader::new(File::open(path).ok()?);
    let len = f.get_ref().metadata().ok()?.len();
    let moov = find_atom(&mut f, 0, len, b"moov")?;
    if let Some(dt) =
        written_creation(&mut f, &moov).and_then(|s| parse_video_date(&s, local_offset)).filter(|d| plausible(*d, max_year))
    {
        return Some(dt);
    }
    let secs_since_1904 = mvhd_creation(&mut f, &moov)?;
    if secs_since_1904 == 0 {
        return None;
    }
    let unix = secs_since_1904 as i64 - 2_082_844_800;
    let dt = DateTime::from_unix(unix + local_offset(unix));
    plausible(dt, max_year).then_some(dt)
}

pub fn parse_video_date(s: &str, local_offset: fn(i64) -> i64) -> Option<DateTime> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^\s*(\d{4})-(\d{2})-(\d{2})[T ](\d{2}):(\d{2})(?::(\d{2}))?(?:\.\d+)?\s*(Z|[+-]\d{2}:?\d{2})?").unwrap()
    });
    let c = re.captures(s)?;
    let n = |i: usize| c.get(i).map_or(0, |m| m.as_str().parse::<u32>().unwrap_or(0));
    let dt = DateTime::new(n(1) as i32, n(2), n(3), n(4), n(5), n(6))?;
    if c.get(7).is_some_and(|m| m.as_str() == "Z") {
        let unix = dt.to_unix();
        return Some(DateTime::from_unix(unix + local_offset(unix)));
    }
    Some(dt)
}

const APPLE_CREATION: &str = "com.apple.quicktime.creationdate";
const DAY: [u8; 4] = [0xA9, b'd', b'a', b'y'];
const DAY_KEY: &str = "\u{a9}day";

struct Atom {
    kind: [u8; 4],
    start: u64,
    end: u64,
}

fn atoms<R: Read + Seek>(r: &mut R, start: u64, end: u64) -> Vec<Atom> {
    let mut out = Vec::new();
    let mut pos = start;
    while pos + 8 <= end && out.len() < 4096 {
        let mut head = [0u8; 8];
        if r.seek(SeekFrom::Start(pos)).is_err() || r.read_exact(&mut head).is_err() {
            break;
        }
        let mut size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as u64;
        let mut header = 8;
        if size == 1 {
            let mut big = [0u8; 8];
            if r.read_exact(&mut big).is_err() {
                break;
            }
            size = u64::from_be_bytes(big);
            header = 16;
        } else if size == 0 {
            size = end - pos;
        }
        if size < header {
            break;
        }
        out.push(Atom {
            kind: [head[4], head[5], head[6], head[7]],
            start: pos + header,
            end: pos.saturating_add(size).min(end),
        });
        pos = pos.saturating_add(size);
    }
    out
}

fn find_atom<R: Read + Seek>(r: &mut R, start: u64, end: u64, kind: &[u8; 4]) -> Option<Atom> {
    atoms(r, start, end).into_iter().find(|a| &a.kind == kind)
}

fn read_bytes<R: Read + Seek>(r: &mut R, start: u64, len: u64) -> Option<Vec<u8>> {
    if len > 1 << 20 {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    r.seek(SeekFrom::Start(start)).ok()?;
    r.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn mvhd_creation<R: Read + Seek>(r: &mut R, moov: &Atom) -> Option<u64> {
    let a = find_atom(r, moov.start, moov.end, b"mvhd")?;
    let v = read_bytes(r, a.start, (a.end - a.start).min(12))?;
    if *v.first()? == 1 {
        Some(u64::from_be_bytes(v.get(4..12)?.try_into().ok()?))
    } else {
        Some(u32::from_be_bytes(v.get(4..8)?.try_into().ok()?) as u64)
    }
}

fn written_creation<R: Read + Seek>(r: &mut R, moov: &Atom) -> Option<String> {
    let children = atoms(r, moov.start, moov.end);
    let mut day = None;
    for a in children.iter().filter(|a| &a.kind == b"meta") {
        for (key, value) in meta_items(r, a) {
            if key == APPLE_CREATION {
                return Some(value);
            }
            if key == DAY_KEY && day.is_none() {
                day = Some(value);
            }
        }
    }
    for udta in children.iter().filter(|a| &a.kind == b"udta") {
        for a in atoms(r, udta.start, udta.end) {
            if a.kind == DAY && day.is_none() {
                day = quicktime_text(r, &a);
            } else if &a.kind == b"meta" {
                for (key, value) in meta_items(r, &a) {
                    if key == DAY_KEY && day.is_none() {
                        day = Some(value);
                    }
                }
            }
        }
    }
    day
}

fn meta_items<R: Read + Seek>(r: &mut R, meta: &Atom) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(peek) = read_bytes(r, meta.start, (meta.end - meta.start).min(8)) else { return out };
    let full_box = peek.len() < 8 || !peek[4..8].iter().all(u8::is_ascii_alphabetic);
    let start = if full_box { meta.start + 4 } else { meta.start };
    let children = atoms(r, start, meta.end);
    let keys = children
        .iter()
        .find(|a| &a.kind == b"keys")
        .and_then(|a| read_bytes(r, a.start, a.end - a.start))
        .map(|b| parse_keys(&b))
        .unwrap_or_default();
    let Some(ilst) = children.iter().find(|a| &a.kind == b"ilst") else { return out };
    for item in atoms(r, ilst.start, ilst.end) {
        let index = u32::from_be_bytes(item.kind) as usize;
        let key = if item.kind == DAY {
            DAY_KEY.to_string()
        } else if let Some(k) = keys.get(index.wrapping_sub(1)) {
            k.clone()
        } else {
            continue;
        };
        let Some(data) = find_atom(r, item.start, item.end, b"data") else { continue };
        let Some(v) = read_bytes(r, data.start, (data.end - data.start).min(4096)) else { continue };
        if v.len() > 8 {
            out.push((key, String::from_utf8_lossy(&v[8..]).trim_end_matches('\0').to_string()));
        }
    }
    out
}

fn parse_keys(b: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 8;
    while pos + 8 <= b.len() {
        let size = u32::from_be_bytes([b[pos], b[pos + 1], b[pos + 2], b[pos + 3]]) as usize;
        if size < 8 || pos + size > b.len() {
            break;
        }
        out.push(String::from_utf8_lossy(&b[pos + 8..pos + size]).into_owned());
        pos += size;
    }
    out
}

fn quicktime_text<R: Read + Seek>(r: &mut R, a: &Atom) -> Option<String> {
    let v = read_bytes(r, a.start, (a.end - a.start).min(4096))?;
    if v.get(4..8) == Some(b"data") {
        return v.get(16..).map(|t| String::from_utf8_lossy(t).trim_end_matches('\0').to_string());
    }
    let len = u16::from_be_bytes([*v.first()?, *v.get(1)?]) as usize;
    v.get(4..4 + len).map(|t| String::from_utf8_lossy(t).into_owned())
}

pub fn from_takeout_json(path: &Path, max_year: i32, local_offset: fn(i64) -> i64) -> Option<DateTime> {
    let text = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let ts = v.get("photoTakenTime")?.get("timestamp")?;
    let secs = ts.as_str().and_then(|s| s.parse::<i64>().ok()).or_else(|| ts.as_i64())?;
    let dt = DateTime::from_unix(secs + local_offset(secs));
    (secs > 0 && plausible(dt, max_year)).then_some(dt)
}

struct NamePatterns {
    whatsapp: Regex,
    datetime: Regex,
    epoch_ms: Regex,
    date: Regex,
}

fn patterns() -> &'static NamePatterns {
    static P: OnceLock<NamePatterns> = OnceLock::new();
    P.get_or_init(|| NamePatterns {
        whatsapp: Regex::new(r"(?i)(\d{4})-(\d{2})-(\d{2}) at (\d{1,2})\.(\d{2})\.(\d{2})(?:\s*([ap])\.?m\.?)?").unwrap(),
        datetime: Regex::new(
            r"(?:^|[^0-9])((?:19|20)\d{2})[-_.]?(\d{2})[-_.]?(\d{2})[ _T.-]?(\d{2})[-_.:h]?(\d{2})[-_.:m]?(\d{2})",
        )
        .unwrap(),
        epoch_ms: Regex::new(r"(?:^|[^0-9])(1\d{12})(?:[^0-9]|$)").unwrap(),
        date: Regex::new(r"(?:^|[^0-9])((?:19|20)\d{2})[-_.]?(0[1-9]|1[0-2])[-_.]?(0[1-9]|[12]\d|3[01])(?:[^0-9]|$)").unwrap(),
    })
}

pub fn from_filename(name: &str, max_year: i32) -> Option<DateTime> {
    let p = patterns();
    let n = |c: &regex::Captures, i: usize| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
    let ok = |dt: Option<DateTime>| dt.filter(|d| d.year >= 1995 && d.year <= max_year);

    if let Some(c) = p.whatsapp.captures(name) {
        let mut hour = n(&c, 4)?;
        match c.get(7).map(|m| m.as_str().to_ascii_lowercase()) {
            Some(ap) if ap == "p" && hour < 12 => hour += 12,
            Some(ap) if ap == "a" && hour == 12 => hour = 0,
            _ => {}
        }
        if let Some(dt) = ok(DateTime::new(n(&c, 1)? as i32, n(&c, 2)?, n(&c, 3)?, hour, n(&c, 5)?, n(&c, 6)?)) {
            return Some(dt);
        }
    }
    for c in p.datetime.captures_iter(name) {
        if let Some(dt) = ok(DateTime::new(n(&c, 1)? as i32, n(&c, 2)?, n(&c, 3)?, n(&c, 4)?, n(&c, 5)?, n(&c, 6)?)) {
            return Some(dt);
        }
    }
    for c in p.epoch_ms.captures_iter(name) {
        let ms: i64 = c.get(1)?.as_str().parse().ok()?;
        let dt = DateTime::from_unix(ms / 1000);
        if dt.year >= 2004 && dt.year <= max_year {
            return Some(dt);
        }
    }
    for c in p.date.captures_iter(name) {
        if let Some(dt) = ok(DateTime::date(n(&c, 1)? as i32, n(&c, 2)?, n(&c, 3)?)) {
            return Some(dt);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: i32 = 2030;

    fn s(dt: Option<DateTime>) -> String {
        dt.map(|d| d.to_string()).unwrap_or_else(|| "none".into())
    }

    #[test]
    fn exif_strings() {
        assert_eq!(s(parse_exif_datetime("2024:05:12 14:30:00")), "2024-05-12 14:30:00");
        assert_eq!(s(parse_exif_datetime("2024-05-12T14:30:00+03:00")), "2024-05-12 14:30:00");
        assert_eq!(s(parse_exif_datetime("0000:00:00 00:00:00")), "none");
        assert_eq!(s(parse_exif_datetime("    :  :     :  :  ")), "none");
    }

    #[test]
    fn file_names() {
        let cases = [
            ("IMG_20240512_143000.jpg", "2024-05-12 14:30:00"),
            ("PXL_20240512_143000123.jpg", "2024-05-12 14:30:00"),
            ("Screenshot_2024-05-12-14-30-00-123_com.app.png", "2024-05-12 14:30:00"),
            ("Screenshot 2024-05-12 at 14.30.00.png", "2024-05-12 14:30:00"),
            ("WhatsApp Image 2024-05-12 at 2.30.00 PM.jpeg", "2024-05-12 14:30:00"),
            ("WhatsApp Image 2024-05-12 at 14.30.00 (1).jpeg", "2024-05-12 14:30:00"),
            ("IMG-20240512-WA0003.jpg", "2024-05-12 00:00:00"),
            ("signal-2024-05-12-143000.jpg", "2024-05-12 14:30:00"),
            ("FB_IMG_1715524200000.jpg", "2024-05-12 14:30:00"),
            ("VID_20231231_235959.mp4", "2023-12-31 23:59:59"),
            ("2019-07-04 Fireworks.jpg", "2019-07-04 00:00:00"),
            ("IMG_1234.jpg", "none"),
            ("DSC_0001.NEF", "none"),
            ("photo_20241399.jpg", "none"),
            ("scan_00000000.jpg", "none"),
            ("IMG_20351212_101010.jpg", "none"),
        ];
        for (name, want) in cases {
            assert_eq!(s(from_filename(name, MAX)), want, "{}", name);
        }
    }

    fn plus3(_: i64) -> i64 {
        3 * 3600
    }

    #[test]
    fn video_headers() {
        use super::super::plan::utc;
        use super::super::testdata;
        let dir = testdata::TempDir::new("video");
        let write = |name: &str, data: Vec<u8>| {
            let p = dir.path().join(name);
            std::fs::write(&p, data).unwrap();
            p
        };
        let since_1904 = |unix: i64| (unix + 2_082_844_800) as u32;
        let clip = write("clip.mp4", testdata::mp4_with_creation(since_1904(1_715_524_200)));
        assert_eq!(s(from_video(&clip, MAX, utc)), "2024-05-12 14:30:00");
        assert_eq!(s(from_video(&clip, MAX, plus3)), "2024-05-12 17:30:00");
        assert_eq!(s(from_video(&write("zero.mp4", testdata::mp4_with_creation(0)), MAX, utc)), "none");
        assert_eq!(s(from_video(&write("junk.mp4", b"not a video at all".to_vec()), MAX, utc)), "none");

        let new_year = since_1904(1_704_058_200);
        let iphone = write("IMG_1.MOV", testdata::mov_with_apple_creation(new_year, "2024-01-01T00:30:00+0300"));
        assert_eq!(s(from_video(&iphone, MAX, utc)), "2024-01-01 00:30:00");
        assert_eq!(s(from_video(&iphone, MAX, plus3)), "2024-01-01 00:30:00");
        let camera = write("cam.mp4", testdata::mp4_with_day(new_year, "2022-06-01T10:00:00+0200"));
        assert_eq!(s(from_video(&camera, MAX, utc)), "2022-06-01 10:00:00");
        let unreadable = write("bad.MOV", testdata::mov_with_apple_creation(new_year, "garbage"));
        assert_eq!(s(from_video(&unreadable, MAX, utc)), "2023-12-31 21:30:00");
        let year_only = write("year.mp4", testdata::mp4_with_day(new_year, "2023"));
        assert_eq!(s(from_video(&year_only, MAX, plus3)), "2024-01-01 00:30:00");
    }

    #[test]
    fn video_date_text() {
        use super::super::plan::utc;
        assert_eq!(s(parse_video_date("2024-01-01T00:30:00+0300", utc)), "2024-01-01 00:30:00");
        assert_eq!(s(parse_video_date("2023-07-04 20:15:00 -05:00", plus3)), "2023-07-04 20:15:00");
        assert_eq!(s(parse_video_date("2023-07-04T20:15", utc)), "2023-07-04 20:15:00");
        assert_eq!(s(parse_video_date("2024-01-01T00:30:00.123Z", plus3)), "2024-01-01 03:30:00");
        assert_eq!(s(parse_video_date("2024-01-01T00:30:00Z", utc)), "2024-01-01 00:30:00");
        assert_eq!(s(parse_video_date("2023", utc)), "none");
        assert_eq!(s(parse_video_date("2023-13-01T00:00:00", utc)), "none");
    }

    #[test]
    fn exif_in_jpeg() {
        let dir = super::super::testdata::TempDir::new("exif");
        let p = dir.path().join("a.jpg");
        std::fs::write(&p, super::super::testdata::jpeg_with_exif_date("2021:08:15 09:05:30")).unwrap();
        assert_eq!(s(from_exif(&p, MAX)), "2021-08-15 09:05:30");
        let none = dir.path().join("b.jpg");
        std::fs::write(&none, super::super::testdata::jpeg_without_exif()).unwrap();
        assert_eq!(s(from_exif(&none, MAX)), "none");
    }

    #[test]
    fn camera_names() {
        assert_eq!(camera_name(Some("Apple"), Some("iPhone 13 Pro")).as_deref(), Some("Apple iPhone 13 Pro"));
        assert_eq!(camera_name(Some("Canon"), Some("Canon EOS R6")).as_deref(), Some("Canon EOS R6"));
        assert_eq!(camera_name(Some("NIKON CORPORATION"), Some("NIKON D750")).as_deref(), Some("NIKON D750"));
        assert_eq!(camera_name(Some("  samsung "), Some("SM-G991B")).as_deref(), Some("samsung SM-G991B"));
        assert_eq!(camera_name(None, None), None);
    }

    #[test]
    fn takeout_json() {
        let dir = super::super::testdata::TempDir::new("takeout");
        let p = dir.path().join("IMG_1.jpg.json");
        std::fs::write(&p, r#"{"title":"IMG_1.jpg","photoTakenTime":{"timestamp":"1715524200","formatted":"May 12, 2024"}}"#)
            .unwrap();
        assert_eq!(s(from_takeout_json(&p, MAX, super::super::plan::utc)), "2024-05-12 14:30:00");
        assert_eq!(s(from_takeout_json(&p, MAX, plus3)), "2024-05-12 17:30:00");
        std::fs::write(&p, r#"{"title":"x"}"#).unwrap();
        assert_eq!(s(from_takeout_json(&p, MAX, super::super::plan::utc)), "none");
    }
}
