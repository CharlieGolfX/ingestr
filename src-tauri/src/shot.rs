//! When a photo was taken, from its EXIF data. The file's own date is only a stand-in: it
//! changes when a photo is edited or copied before it gets here.
//!
//! Reads `DateTimeOriginal` (0x9003), else `DateTimeDigitized` (0x9004), from JPEG, HEIC/HEIF,
//! PNG, TIFF-based raws (ARW, CR2, NEF, DNG, ORF, RW2, PEF), Canon CR3 and Fujifilm RAF,
//! without decoding anything. EXIF dates are the camera's clock with no time zone, which is
//! what folders by shoot date should use.

use crate::source;

const FIRST: u64 = 64 * 1024;
/// HEIC and some raws keep EXIF behind previews.
const MORE: u64 = 2 * 1024 * 1024;

struct Src<'a> {
    path: &'a str,
    len: u64,
    head: Vec<u8>,
}

impl Src<'_> {
    fn get(&self, off: u64, n: usize) -> Option<Vec<u8>> {
        let end = off.checked_add(n as u64)?;
        if end > self.len {
            return None;
        }
        if end <= self.head.len() as u64 {
            return Some(self.head[off as usize..end as usize].to_vec());
        }
        source::read_at(self.path, off, n).filter(|b| b.len() == n)
    }
}

/// Capture time as `YYYY-MM-DDTHH:MM:SS` (camera clock), if the file says.
pub fn read(path: &str) -> Option<String> {
    let (len, _) = source::meta(path)?;
    let mut src = Src { path, len, head: source::read_at(path, 0, FIRST.min(len) as usize)? };
    if let Some(d) = search(&src) {
        return Some(d);
    }
    if len <= FIRST {
        return None;
    }
    src.head = source::read_at(path, 0, MORE.min(len) as usize)?;
    search(&src)
}

fn search(s: &Src) -> Option<String> {
    if let Some(d) = tiff(s, 0) {
        return Some(d);
    }
    // JPEG/HEIC/RAF, PNG, and Canon CR3's box that holds the Exif IFD
    for (marker, skip) in [(&b"Exif\0\0"[..], 6), (&b"eXIf"[..], 4), (&b"CMT2"[..], 4)] {
        let mut from = 0;
        while let Some(i) = s.head[from..].windows(marker.len()).position(|w| w == marker) {
            let at = from + i;
            if let Some(d) = tiff(s, (at + skip) as u64) {
                return Some(d);
            }
            from = at + marker.len();
        }
    }
    None
}

/// The capture time in the TIFF structure at `base`.
fn tiff(s: &Src, base: u64) -> Option<String> {
    let h = s.get(base, 8)?;
    let le = match &h[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_of = |b: &[u8]| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) };
    let u32_of = |b: &[u8]| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) };
    // 42 for TIFF/DNG/ARW/NEF/CR2, 0x55 Panasonic RW2, 0x4f52/0x5352 Olympus ORF
    if !matches!(u16_of(&h[2..]), 42 | 0x55 | 0x4f52 | 0x5352) {
        return None;
    }
    // tag -> value/offset field, for the tags that matter
    let ifd = |off: u32| -> Option<[Option<u32>; 3]> {
        let n = u16_of(&s.get(base + off as u64, 2)?) as usize;
        if n == 0 || n > 1000 {
            return None;
        }
        let d = s.get(base + off as u64 + 2, n * 12)?;
        let mut found = [None; 3];
        for e in d.chunks_exact(12) {
            let v = Some(u32_of(&e[8..]));
            match u16_of(e) {
                0x9003 => found[0] = v,
                0x9004 => found[1] = v,
                0x8769 => found[2] = v,
                _ => {}
            }
        }
        Some(found)
    };
    let date = |off: Option<u32>| s.get(base + off? as u64, 19).and_then(|b| parse(&b));
    let root = ifd(u32_of(&h[4..]))?;
    let exif = root[2].and_then(ifd).unwrap_or_default();
    date(exif[0]).or_else(|| date(root[0])).or_else(|| date(exif[1])).or_else(|| date(root[1]))
}

/// `2026:12:17 14:48:37` → `2026-12-17T14:48:37`; None for blank or impossible dates.
fn parse(b: &[u8]) -> Option<String> {
    let t = chrono::NaiveDateTime::parse_from_str(std::str::from_utf8(b).ok()?.trim(), "%Y:%m:%d %H:%M:%S").ok()?;
    use chrono::Datelike;
    (t.year() >= 1900).then(|| t.format("%Y-%m-%dT%H:%M:%S").to_string())
}

/// Capture times of many files. Files on a drive are read a few at a time; a device answers
/// one request at a time anyway.
pub fn read_all(paths: Vec<String>) -> std::collections::HashMap<String, String> {
    let workers = if paths.iter().any(|p| source::is_device(p)) { 1 } else { 4 };
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|sc| {
        let hs: Vec<_> = (0..workers)
            .map(|_| {
                sc.spawn(|| {
                    let mut out = Vec::new();
                    while let Some(p) = paths.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        if let Some(d) = read(p) {
                            out.push((p.clone(), d));
                        }
                    }
                    out
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    })
}
