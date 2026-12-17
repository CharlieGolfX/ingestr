//! Ratings set in the camera (or by another app before the card got here), so they show up in
//! Ingestr and are carried into the XMP sidecars written at the destination.
//!
//! Looked for, cheapest first, without decoding any image:
//! - an `.xmp` sidecar next to the file on the card (takes precedence: it is what editors read)
//! - an XMP packet in the file: `xmp:Rating` (Adobe, Fujifilm, Nikon, Canon CR3/HEIF, video
//!   with XMP), or `MicrosoftPhoto:Rating` as a percentage
//! - the EXIF/TIFF `Rating` tag (0x4746) or `RatingPercent` (0x4749) in IFD0: JPEG (APP1),
//!   TIFF-based raws (ARW, CR2, NEF, DNG, ORF, RW2, PEF), Canon CR3 (`CMT1` box) and the
//!   embedded JPEG of Fujifilm RAF
//!
//! Only the first and (for video, whose metadata often sits at the end) last 256 KiB are read.
//! -1 means rejected, 0 unrated, 1-5 stars.

use std::path::{Path, PathBuf};

const CHUNK: u64 = 256 * 1024;
const DEVICE_CHUNK: u64 = 64 * 1024;

/// The rating of a file on a card or device, if one was set: sidecar first, then the file itself.
pub fn read(path: &Path) -> Option<i32> {
    let p = path.to_string_lossy();
    if let Some(r) = sidecar_of(&p).and_then(|s| crate::source::meta(&s).map(|m| (s, m.0))).and_then(|(s, n)| crate::source::read_at(&s, 0, n.min(4 << 20) as usize)).and_then(|b| from_xmp(&b)) {
        return Some(r);
    }
    embedded_of(&p)
}

/// `.xmp` next to the file: `NAME.xmp` (Adobe, any case) or `NAME.EXT.xmp` (darktable, others).
pub fn sidecar(path: &Path) -> Option<PathBuf> {
    sidecar_of(&path.to_string_lossy()).map(PathBuf::from)
}

fn sidecar_of(path: &str) -> Option<String> {
    let full = crate::source::file_name(path);
    let stem = Path::new(&full).file_stem()?.to_string_lossy().to_lowercase();
    let want = [format!("{stem}.xmp"), format!("{}.xmp", full.to_lowercase())];
    crate::source::siblings(path)
        .into_iter()
        .find(|n| *n != full && want.contains(&n.to_lowercase()))
        .map(|n| crate::source::sibling(path, &n))
}

/// Rating stored in the file itself.
pub fn embedded(path: &Path) -> Option<i32> {
    embedded_of(&path.to_string_lossy())
}

fn embedded_of(path: &str) -> Option<i32> {
    let (len, _) = crate::source::meta(path)?;
    // Over USB from a phone/camera every byte counts: the start of the file holds EXIF and
    // the XMP of photos, which is where cameras put ratings.
    let device = crate::source::is_device(path);
    let head = crate::source::read_at(path, 0, (if device { DEVICE_CHUNK } else { CHUNK }).min(len) as usize)?;
    if let Some(r) = from_xmp(&head).or_else(|| from_tiffs(&head)) {
        return Some(r);
    }
    if device {
        return None;
    }
    // Video (MP4/MOV) keeps its metadata in the moov box, which cameras usually write last.
    if len > CHUNK {
        let start = len.saturating_sub(CHUNK).max(CHUNK);
        let tail = crate::source::read_at(path, start, (len - start) as usize)?;
        return from_xmp(&tail);
    }
    None
}

/// `xmp:Rating="3"`, `<xmp:Rating>3</xmp:Rating>` or `MicrosoftPhoto:Rating` (1-99 %) in an XMP packet.
pub fn from_xmp(b: &[u8]) -> Option<i32> {
    if let Some(v) = value_after(b, b"xmp:Rating") {
        let n = v.parse::<f32>().ok()?.round() as i32;
        return Some(n.clamp(-1, 5));
    }
    value_after(b, b"MicrosoftPhoto:Rating").and_then(|v| v.parse::<f32>().ok()).map(|p| percent(p as i32))
}

fn percent(p: i32) -> i32 {
    match p {
        i32::MIN..=0 => 0,
        1..=12 => 1,
        13..=37 => 2,
        38..=62 => 3,
        63..=87 => 4,
        _ => 5,
    }
}

/// The text value of an XMP property given as attribute (`name="v"`) or element (`<name>v<`).
fn value_after(b: &[u8], name: &[u8]) -> Option<String> {
    let mut from = 0;
    while let Some(i) = find(&b[from..], name).map(|i| i + from) {
        from = i + name.len();
        // skip e.g. "xmp:RatingPercent"
        let rest = &b[from..];
        let v = match rest.first()? {
            b'=' => {
                let q = *rest.get(1)?;
                if q != b'"' && q != b'\'' {
                    continue;
                }
                let end = rest[2..].iter().position(|&c| c == q)?;
                &rest[2..2 + end]
            }
            b'>' => {
                let end = rest[1..].iter().position(|&c| c == b'<')?;
                &rest[1..1 + end]
            }
            _ => continue,
        };
        let s = String::from_utf8_lossy(v).trim().to_string();
        if !s.is_empty() {
            return Some(s);
        }
    }
    None
}

/// Rating from TIFF IFD0 structures in the buffer: at the start (TIFF raws), after an
/// `Exif\0\0` marker (JPEG, RAF's preview) or in a Canon CR3 `CMT1` box.
fn from_tiffs(b: &[u8]) -> Option<i32> {
    if let Some(r) = tiff_rating(b) {
        return Some(r);
    }
    for (marker, skip) in [(&b"Exif\0\0"[..], 6usize), (&b"CMT1"[..], 4)] {
        let mut from = 0;
        while let Some(i) = find(&b[from..], marker).map(|i| i + from) {
            if let Some(r) = tiff_rating(&b[i + skip..]) {
                return Some(r);
            }
            from = i + marker.len();
        }
    }
    None
}

/// Rating (0x4746) or RatingPercent (0x4749) from IFD0 of a TIFF structure starting at `t[0]`.
fn tiff_rating(t: &[u8]) -> Option<i32> {
    let le = match t.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |o: usize| -> Option<u16> {
        let s: [u8; 2] = t.get(o..o + 2)?.try_into().ok()?;
        Some(if le { u16::from_le_bytes(s) } else { u16::from_be_bytes(s) })
    };
    let u32_at = |o: usize| -> Option<u32> {
        let s: [u8; 4] = t.get(o..o + 4)?.try_into().ok()?;
        Some(if le { u32::from_le_bytes(s) } else { u32::from_be_bytes(s) })
    };
    // 42 for TIFF/DNG/ARW/NEF/CR2, 0x55 Panasonic RW2, 0x4f52/0x5352 Olympus ORF
    if !matches!(u16_at(2)?, 42 | 0x55 | 0x4f52 | 0x5352) {
        return None;
    }
    let ifd = u32_at(4)? as usize;
    let n = u16_at(ifd)? as usize;
    if n == 0 || n > 1000 {
        return None;
    }
    let mut percent_val = None;
    for k in 0..n {
        let e = ifd + 2 + k * 12;
        let tag = u16_at(e)?;
        let typ = u16_at(e + 2)?;
        // SHORT in the low bytes of the value field (or LONG)
        let v = match typ {
            3 => u16_at(e + 8)? as i32,
            4 => u32_at(e + 8)? as i32,
            8 => u16_at(e + 8)? as i16 as i32, // SSHORT
            9 => u32_at(e + 8)? as i32,        // SLONG
            _ => continue,
        };
        match tag {
            // 0xFFFF as SHORT: some cameras write -1 for rejected
            0x4746 => return Some(if v == 0xFFFF { -1 } else { v.clamp(-1, 5) }),
            0x4749 => percent_val = Some(percent(v)),
            _ => {}
        }
    }
    percent_val
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

// ------------------------------------------------------------------ writing

/// Set xmp:Rating (and xmp:Label when given) in an existing XMP document, keeping everything
/// else as it is. None when the document already says exactly that.
pub fn merge_xmp(doc: &str, rating: i32, label: Option<&str>) -> Option<String> {
    let mut out = doc.to_string();
    let mut changed = false;
    changed |= set_prop(&mut out, "xmp:Rating", &rating.clamp(-1, 5).to_string());
    if let Some(l) = label {
        changed |= set_prop(&mut out, "xmp:Label", &escape(l));
    }
    changed.then_some(out)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
}

/// Replace the value of `name` (attribute or element form), or add it as an attribute of the
/// first rdf:Description. Returns whether the document changed.
fn set_prop(doc: &mut String, name: &str, value: &str) -> bool {
    let b = doc.as_bytes();
    let mut from = 0;
    while let Some(i) = find(&b[from..], name.as_bytes()).map(|i| i + from) {
        let at = i + name.len();
        from = at;
        let (vs, ve) = match b.get(at) {
            Some(b'=') => {
                let q = match b.get(at + 1) {
                    Some(q @ (b'"' | b'\'')) => *q,
                    _ => continue,
                };
                let Some(end) = b[at + 2..].iter().position(|&c| c == q) else { continue };
                (at + 2, at + 2 + end)
            }
            Some(b'>') => {
                let Some(end) = b[at + 1..].iter().position(|&c| c == b'<') else { continue };
                (at + 1, at + 1 + end)
            }
            _ => continue,
        };
        if doc[vs..ve].trim() == value {
            return false;
        }
        doc.replace_range(vs..ve, value);
        return true;
    }
    // Not there: add it to the first rdf:Description, declaring the xmp namespace if needed.
    let Some(d) = doc.find("<rdf:Description") else { return false };
    let insert = d + "<rdf:Description".len();
    let ns = if doc.contains("xmlns:xmp=") { "" } else { " xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"" };
    doc.insert_str(insert, &format!("{ns} {name}=\"{value}\""));
    true
}
