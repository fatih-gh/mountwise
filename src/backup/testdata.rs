use std::path::{Path, PathBuf};

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(label: &str) -> TempDir {
        let p = std::env::temp_dir().join(format!("mountwise-test-{}-{}", label, crate::paths::random_token()));
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn file(&self, rel: &str, data: &[u8]) -> PathBuf {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, data).unwrap();
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn jpeg_with_exif_salted(when: &str, salt: u8) -> Vec<u8> {
    assert_eq!(when.len(), 19);
    let mut tiff: Vec<u8> = Vec::new();
    tiff.extend_from_slice(b"MM\x00\x2a\x00\x00\x00\x08");
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&[0x87, 0x69, 0x00, 0x04, 0, 0, 0, 1]);
    tiff.extend_from_slice(&26u32.to_be_bytes());
    tiff.extend_from_slice(&0u32.to_be_bytes());
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&[0x90, 0x03, 0x00, 0x02, 0, 0, 0, 20]);
    tiff.extend_from_slice(&44u32.to_be_bytes());
    tiff.extend_from_slice(&0u32.to_be_bytes());
    tiff.extend_from_slice(when.as_bytes());
    tiff.push(0);
    let mut app1 = b"Exif\x00\x00".to_vec();
    app1.extend_from_slice(&tiff);
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
    jpeg.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(&app1);
    jpeg.extend_from_slice(&[0xFF, 0xFE, 0x00, 0x03, salt]);
    jpeg.extend_from_slice(&[0xFF, 0xD9]);
    jpeg
}

pub fn jpeg_with_exif_date(when: &str) -> Vec<u8> {
    jpeg_with_exif_salted(when, 0)
}

pub fn jpeg_without_exif() -> Vec<u8> {
    let mut j = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
    j.extend_from_slice(b"JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00");
    j.extend_from_slice(&[0xFF, 0xD9]);
    j
}

pub fn atom(kind: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut out = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

fn mvhd(secs_since_1904: u32) -> Vec<u8> {
    let mut payload = vec![0u8; 100];
    payload[4..8].copy_from_slice(&secs_since_1904.to_be_bytes());
    atom(b"mvhd", &payload)
}

fn movie(moov_children: &[Vec<u8>]) -> Vec<u8> {
    let mut out = atom(b"ftyp", b"isom\x00\x00\x02\x00");
    out.extend(atom(b"moov", &moov_children.concat()));
    out
}

pub fn mp4_with_creation(secs_since_1904: u32) -> Vec<u8> {
    movie(&[mvhd(secs_since_1904)])
}

pub fn mov_with_apple_creation(secs_since_1904: u32, local: &str) -> Vec<u8> {
    let mut keys = vec![0u8; 4];
    keys.extend_from_slice(&2u32.to_be_bytes());
    keys.extend(atom(b"mdta", b"com.apple.quicktime.make"));
    keys.extend(atom(b"mdta", b"com.apple.quicktime.creationdate"));
    let data = |v: &str| {
        let mut d = 1u32.to_be_bytes().to_vec();
        d.extend_from_slice(&[0; 4]);
        d.extend_from_slice(v.as_bytes());
        atom(b"data", &d)
    };
    let mut ilst = atom(&1u32.to_be_bytes(), &data("Apple"));
    ilst.extend(atom(&2u32.to_be_bytes(), &data(local)));
    let meta = [atom(b"hdlr", &[0u8; 25]), atom(b"keys", &keys), atom(b"ilst", &ilst)].concat();
    movie(&[mvhd(secs_since_1904), atom(b"meta", &meta)])
}

pub fn mp4_with_day(secs_since_1904: u32, text: &str) -> Vec<u8> {
    let mut p = (text.len() as u16).to_be_bytes().to_vec();
    p.extend_from_slice(&[0x15, 0xC7]);
    p.extend_from_slice(text.as_bytes());
    movie(&[mvhd(secs_since_1904), atom(b"udta", &atom(&[0xA9, b'd', b'a', b'y'], &p))])
}
