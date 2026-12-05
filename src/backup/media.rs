#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Photo,
    Raw,
    Video,
    Sidecar,
    Other,
}

pub fn kind_of(file_name: &str) -> Kind {
    let lower = file_name.to_lowercase();
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "heic" | "heif" | "hif" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "avif" => {
            Kind::Photo
        }
        "dng" | "cr2" | "cr3" | "crw" | "nef" | "nrw" | "arw" | "srf" | "sr2" | "orf" | "rw2" | "raf" | "srw" | "pef" | "x3f"
        | "3fr" | "iiq" | "rwl" => Kind::Raw,
        "mp4" | "m4v" | "mov" | "qt" | "3gp" | "3g2" | "avi" | "mkv" | "mts" | "m2ts" | "wmv" | "webm" | "mpg" | "mpeg" => {
            Kind::Video
        }
        "xmp" | "aae" | "json" => Kind::Sidecar,
        _ => Kind::Other,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[allow(clippy::enum_variant_names)]
pub enum App {
    Camera,
    Screenshots,
    WhatsApp,
    Telegram,
    Signal,
}

impl App {
    pub fn folder(self) -> &'static str {
        match self {
            App::Camera => "",
            App::Screenshots => "Screenshots",
            App::WhatsApp => "WhatsApp",
            App::Telegram => "Telegram",
            App::Signal => "Signal",
        }
    }
}

pub fn app_of(rel_dir: &str, file_name: &str) -> App {
    let name = file_name.to_lowercase();
    let dir = rel_dir.to_lowercase().replace('\\', "/");
    let in_dir = |needle: &str| dir.split('/').any(|part| part.contains(needle));
    let screenshot_words = [
        "screenshot",
        "screen shot",
        "screen_shot",
        "screen-shot",
        "screen recording",
        "screenrecord",
        "screen_recording",
        "ekran görüntüsü",
        "ekran goruntusu",
        "ekran_goruntusu",
        "ekran kaydı",
        "ekran kaydi",
        "bildschirmfoto",
        "capture d'écran",
        "captura de pantalla",
    ];
    if screenshot_words.iter().any(|w| name.contains(w))
        || in_dir("screenshot")
        || in_dir("ekran görüntü")
        || in_dir("screen recording")
    {
        return App::Screenshots;
    }
    let wa_name = |prefix: &str| {
        name.strip_prefix(prefix)
            .map(|rest| rest.len() > 11 && rest[..8].bytes().all(|b| b.is_ascii_digit()) && rest[8..].starts_with("-wa"))
            .unwrap_or(false)
    };
    if wa_name("img-")
        || wa_name("vid-")
        || wa_name("ptt-")
        || name.starts_with("whatsapp image")
        || name.starts_with("whatsapp video")
        || in_dir("whatsapp")
    {
        return App::WhatsApp;
    }
    if in_dir("telegram") {
        return App::Telegram;
    }
    if name.starts_with("signal-") || in_dir("signal") {
        return App::Signal;
    }
    App::Camera
}

pub fn group_key(file_name: &str) -> String {
    let mut s = file_name.to_lowercase();
    for suffix in [".json", ".supplemental-metadata", ".suppl"] {
        if let Some(rest) = s.strip_suffix(suffix) {
            s = rest.to_string();
        }
    }
    if let Some(pos) = s.find(".supplemental") {
        s.truncate(pos);
    }
    if let Some((stem, ext)) = s.rsplit_once('.') {
        if kind_of(&format!("x.{}", ext)) != Kind::Other {
            s = stem.to_string();
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(kind_of("IMG_1.HEIC"), Kind::Photo);
        assert_eq!(kind_of("a.Jpeg"), Kind::Photo);
        assert_eq!(kind_of("DSC_1.NEF"), Kind::Raw);
        assert_eq!(kind_of("clip.MOV"), Kind::Video);
        assert_eq!(kind_of("IMG_1.AAE"), Kind::Sidecar);
        assert_eq!(kind_of("notes.txt"), Kind::Other);
        assert_eq!(kind_of("noextension"), Kind::Other);
    }

    #[test]
    fn apps() {
        assert_eq!(app_of("", "Screenshot_20240512-143000.png"), App::Screenshots);
        assert_eq!(app_of("", "Ekran Görüntüsü 2024-05-12.png"), App::Screenshots);
        assert_eq!(app_of("Pictures/Screenshots", "a.png"), App::Screenshots);
        assert_eq!(app_of("", "IMG-20240512-WA0003.jpg"), App::WhatsApp);
        assert_eq!(app_of("", "VID-20240512-WA0001.mp4"), App::WhatsApp);
        assert_eq!(app_of("", "WhatsApp Image 2024-05-12 at 14.30.00.jpeg"), App::WhatsApp);
        assert_eq!(app_of("WhatsApp/Media/WhatsApp Images", "x.jpg"), App::WhatsApp);
        assert_eq!(app_of("Telegram Images", "x.jpg"), App::Telegram);
        assert_eq!(app_of("", "signal-2024-05-12-143000.jpg"), App::Signal);
        assert_eq!(app_of("DCIM/Camera", "IMG_20240512_143000.jpg"), App::Camera);
        assert_eq!(app_of("", "IMG-2024.jpg"), App::Camera);
    }

    #[test]
    fn group_keys() {
        assert_eq!(group_key("IMG_1234.HEIC"), "img_1234");
        assert_eq!(group_key("IMG_1234.MOV"), "img_1234");
        assert_eq!(group_key("IMG_1234.AAE"), "img_1234");
        assert_eq!(group_key("IMG_1234.HEIC.json"), "img_1234");
        assert_eq!(group_key("IMG_1234.jpg.supplemental-metadata.json"), "img_1234");
        assert_eq!(group_key("IMG_1234.jpg.supplemental-metadat.json"), "img_1234");
        assert_eq!(group_key("DSC_0001.NEF"), "dsc_0001");
        assert_eq!(group_key("trip.2024.jpg"), "trip.2024");
    }
}
