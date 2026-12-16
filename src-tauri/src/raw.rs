//! Embedded-preview extraction and lightweight EXIF parsing for RAW and JPEG files.
//!
//! Every major RAW format stores one or more ready-made JPEG previews. Pulling those
//! out is 10-100x faster than demosaicing, and only touches a few hundred KB of a card.
//! Strategy, fastest first:
//!   1. Format-specific pointers (TIFF IFD tags, RAF header, CR3 boxes).
//!   2. A marker scan of the first few MB that finds complete JPEG streams.

use serde::Serialize;
use std::collections::HashSet;
use std::fs::File;
use std::io;

pub fn read_at(f: &File, buf: &mut [u8], off: u64) -> io::Result<usize> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        let mut done = 0;
        while done < buf.len() {
            let n = f.read_at(&mut buf[done..], off + done as u64)?;
            if n == 0 {
                break;
            }
            done += n;
        }
        Ok(done)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut done = 0;
        while done < buf.len() {
            let n = f.seek_read(&mut buf[done..], off + done as u64)?;
            if n == 0 {
                break;
            }
            done += n;
        }
        Ok(done)
    }
}

pub fn read_vec(f: &File, off: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut v = vec![0u8; len];
    let n = read_at(f, &mut v, off)?;
    v.truncate(n);
    Ok(v)
}

#[derive(Debug, Clone, Copy)]
pub struct Candidate {
    pub off: u64,
    pub len: u64,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct PhotoMeta {
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens: Option<String>,
    pub date: Option<String>,
    pub iso: Option<u32>,
    pub exposure: Option<String>,
    pub fnumber: Option<f64>,
    pub focal: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub orientation: u16,
}

#[derive(Default)]
pub struct Extracted {
    pub candidates: Vec<Candidate>,
    pub meta: PhotoMeta,
    /// Bytes already read during a marker scan (offset, data) so we don't read twice.
    pub scan_buf: Option<(u64, Vec<u8>)>,
}

// ---------------------------------------------------------------- JPEG stream parsing

/// Parse a JPEG stream starting at `start` (must be at FFD8). Returns (end_exclusive, w, h, sof).
pub fn jpeg_extent(b: &[u8], start: usize) -> Option<(usize, u32, u32, u8)> {
    if b.len() < start + 4 || b[start] != 0xFF || b[start + 1] != 0xD8 {
        return None;
    }
    let mut p = start + 2;
    let (mut w, mut h, mut sof) = (0u32, 0u32, 0u8);
    loop {
        // find marker
        if p + 1 >= b.len() {
            return None;
        }
        if b[p] != 0xFF {
            return None;
        }
        while p < b.len() && b[p] == 0xFF {
            p += 1;
        }
        if p >= b.len() {
            return None;
        }
        let m = b[p];
        p += 1;
        match m {
            0xD8 | 0x01 | 0xD0..=0xD7 => continue,
            0xD9 => return Some((p, w, h, sof)),
            _ => {}
        }
        if p + 2 > b.len() {
            return None;
        }
        let len = u16::from_be_bytes([b[p], b[p + 1]]) as usize;
        if len < 2 {
            return None;
        }
        if matches!(m, 0xC0..=0xCF) && !matches!(m, 0xC4 | 0xC8 | 0xCC) && p + 7 <= b.len() {
            h = u16::from_be_bytes([b[p + 3], b[p + 4]]) as u32;
            w = u16::from_be_bytes([b[p + 5], b[p + 6]]) as u32;
            sof = m;
        }
        p += len;
        if m == 0xDA {
            // entropy-coded segment: run to next real marker
            loop {
                let rest = b.get(p..)?;
                let i = rest.iter().position(|&x| x == 0xFF)?;
                p += i;
                let nx = *b.get(p + 1)?;
                if nx == 0x00 || (0xD0..=0xD7).contains(&nx) || nx == 0xFF {
                    p += if nx == 0xFF { 1 } else { 2 };
                    continue;
                }
                if nx == 0xD9 {
                    return Some((p + 2, w, h, sof));
                }
                break; // another marker (progressive: DHT/SOS ...)
            }
        }
    }
}

/// Find all complete, decodable (baseline/extended/progressive) JPEGs in a buffer.
pub fn scan_jpegs(b: &[u8], base: u64) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 3 < b.len() {
        let Some(j) = memchr_ffd8(&b[i..]) else { break };
        i += j;
        if b.get(i + 2) == Some(&0xFF) {
            if let Some((end, w, h, sof)) = jpeg_extent(b, i) {
                if matches!(sof, 0xC0 | 0xC1 | 0xC2) && w > 0 && h > 0 {
                    out.push(Candidate { off: base + i as u64, len: (end - i) as u64, w, h });
                    i = end;
                    continue;
                }
            }
        }
        i += 2;
    }
    out
}

fn memchr_ffd8(b: &[u8]) -> Option<usize> {
    let mut i = 0;
    while i + 1 < b.len() {
        match b[i..].iter().position(|&x| x == 0xFF) {
            Some(k) => {
                i += k;
                if b.get(i + 1) == Some(&0xD8) {
                    return Some(i);
                }
                i += 1;
            }
            None => return None,
        }
    }
    None
}

/// Check the SOF of a candidate whose location came from a TIFF tag.
fn sof_info(head: &[u8]) -> Option<(u32, u32, u8)> {
    if head.len() < 4 || head[0] != 0xFF || head[1] != 0xD8 {
        return None;
    }
    let mut p = 2;
    while p + 9 < head.len() {
        if head[p] != 0xFF {
            return None;
        }
        let m = head[p + 1];
        if m == 0xFF {
            p += 1;
            continue;
        }
        let len = u16::from_be_bytes([head[p + 2], head[p + 3]]) as usize;
        if matches!(m, 0xC0..=0xCF) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            let h = u16::from_be_bytes([head[p + 5], head[p + 6]]) as u32;
            let w = u16::from_be_bytes([head[p + 7], head[p + 8]]) as u32;
            return Some((w, h, m));
        }
        if m == 0xDA {
            return None;
        }
        p += 2 + len;
    }
    None
}

// ---------------------------------------------------------------- TIFF parsing

struct Tiff<'a> {
    f: &'a File,
    base: u64,
    le: bool,
    flen: u64,
    seen: HashSet<u64>,
}

#[derive(Clone, Copy)]
struct Entry {
    tag: u16,
    typ: u16,
    count: u32,
    raw: [u8; 4],
}

impl<'a> Tiff<'a> {
    fn u16(&self, b: &[u8]) -> u16 {
        if self.le {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        }
    }
    fn u32(&self, b: &[u8]) -> u32 {
        if self.le {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        }
    }
    fn type_size(t: u16) -> usize {
        match t {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => 1,
        }
    }
    fn data(&self, e: &Entry) -> Option<Vec<u8>> {
        let n = Self::type_size(e.typ).checked_mul(e.count as usize)?;
        if n <= 4 {
            return Some(e.raw[..n].to_vec());
        }
        if n > 1 << 20 {
            return None;
        }
        let off = self.base + self.u32(&e.raw) as u64;
        if off + n as u64 > self.flen {
            return None;
        }
        read_vec(self.f, off, n).ok()
    }
    fn uint(&self, e: &Entry) -> Option<u32> {
        match e.typ {
            3 | 8 => Some(self.u16(&e.raw) as u32),
            4 | 9 | 13 => Some(self.u32(&e.raw)),
            1 | 7 => Some(e.raw[0] as u32),
            _ => None,
        }
    }
    fn uints(&self, e: &Entry) -> Vec<u32> {
        let Some(d) = self.data(e) else { return vec![] };
        match e.typ {
            3 | 8 => d.chunks_exact(2).map(|c| self.u16(c) as u32).collect(),
            4 | 9 | 13 => d.chunks_exact(4).map(|c| self.u32(c)).collect(),
            _ => vec![],
        }
    }
    fn rational(&self, e: &Entry) -> Option<(u32, u32)> {
        if !(e.typ == 5 || e.typ == 10) {
            return None;
        }
        let d = self.data(e)?;
        if d.len() < 8 {
            return None;
        }
        Some((self.u32(&d[0..4]), self.u32(&d[4..8])))
    }
    fn string(&self, e: &Entry) -> Option<String> {
        if e.typ != 2 && e.typ != 7 {
            return None;
        }
        let d = self.data(e)?;
        let s: String = String::from_utf8_lossy(&d).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
        let s = s.split('\0').next().unwrap_or("").trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }

    fn read_ifd(&mut self, off: u64) -> Option<(Vec<Entry>, u64)> {
        let abs = self.base + off;
        if off == 0 || abs + 2 > self.flen || !self.seen.insert(abs) || self.seen.len() > 64 {
            return None;
        }
        let hdr = read_vec(self.f, abs, 2).ok()?;
        if hdr.len() < 2 {
            return None;
        }
        let n = self.u16(&hdr) as usize;
        if n == 0 || n > 1000 {
            return None;
        }
        let d = read_vec(self.f, abs + 2, n * 12 + 4).ok()?;
        if d.len() < n * 12 {
            return None;
        }
        let mut v = Vec::with_capacity(n);
        for i in 0..n {
            let c = &d[i * 12..i * 12 + 12];
            v.push(Entry {
                tag: self.u16(&c[0..2]),
                typ: self.u16(&c[2..4]),
                count: self.u32(&c[4..8]),
                raw: [c[8], c[9], c[10], c[11]],
            });
        }
        let next = if d.len() >= n * 12 + 4 { self.u32(&d[n * 12..n * 12 + 4]) as u64 } else { 0 };
        Some((v, next))
    }

    fn walk(&mut self, off: u64, depth: u32, ifd0: bool, out: &mut Extracted) {
        if depth > 4 {
            return;
        }
        let Some((entries, next)) = self.read_ifd(off) else { return };
        let get = |t: u16| entries.iter().find(|e| e.tag == t).copied();
        let m = &mut out.meta;

        if ifd0 {
            if let Some(e) = get(0x0112) {
                m.orientation = self.uint(&e).unwrap_or(1) as u16;
            }
            if m.make.is_none() {
                m.make = get(0x010F).and_then(|e| self.string(&e));
            }
            if m.model.is_none() {
                m.model = get(0x0110).and_then(|e| self.string(&e));
            }
        }
        if m.date.is_none() {
            m.date = get(0x9003).and_then(|e| self.string(&e));
        }
        if let Some(e) = get(0x8827) {
            m.iso = m.iso.or(self.uint(&e));
        }
        if let Some((n, d)) = get(0x829A).and_then(|e| self.rational(&e)) {
            if d != 0 && n != 0 {
                m.exposure = Some(if n >= d {
                    format!("{}s", (n as f64 / d as f64 * 10.0).round() / 10.0)
                } else {
                    format!("1/{}", (d as f64 / n as f64).round())
                });
            }
        }
        if let Some((n, d)) = get(0x829D).and_then(|e| self.rational(&e)) {
            if d != 0 {
                m.fnumber = Some((n as f64 / d as f64 * 10.0).round() / 10.0);
            }
        }
        if let Some((n, d)) = get(0x920A).and_then(|e| self.rational(&e)) {
            if d != 0 {
                m.focal = Some((n as f64 / d as f64 * 10.0).round() / 10.0);
            }
        }
        if m.lens.is_none() {
            m.lens = get(0xA434).and_then(|e| self.string(&e));
        }
        if let (Some(w), Some(h)) = (get(0xA002).and_then(|e| self.uint(&e)), get(0xA003).and_then(|e| self.uint(&e))) {
            if m.width.unwrap_or(0) < w {
                m.width = Some(w);
                m.height = Some(h);
            }
        }

        // ---- preview candidates
        let photometric = get(0x0106).and_then(|e| self.uint(&e)).unwrap_or(0);
        let compression = get(0x0103).and_then(|e| self.uint(&e)).unwrap_or(0);
        let mut push = |o: u64, l: u64| {
            if l > 512 && o + l <= self.flen {
                out.candidates.push(Candidate { off: o, len: l, w: 0, h: 0 });
            }
        };
        if let (Some(o), Some(l)) = (get(0x0201).and_then(|e| self.uint(&e)), get(0x0202).and_then(|e| self.uint(&e))) {
            push(self.base + o as u64, l as u64);
        }
        if matches!(compression, 6 | 7 | 99) && !matches!(photometric, 32803 | 34892) {
            if let (Some(so), Some(sl)) = (get(0x0111), get(0x0117)) {
                let (o, l) = (self.uints(&so), self.uints(&sl));
                if o.len() == 1 && l.len() == 1 {
                    push(self.base + o[0] as u64, l[0] as u64);
                }
            }
        }
        // Panasonic RW2 JpgFromRaw
        if let Some(e) = get(0x002E) {
            if e.typ == 7 && e.count > 512 {
                push(self.base + self.u32(&e.raw) as u64, e.count as u64);
            }
        }

        // ---- descend
        if let Some(e) = get(0x014A) {
            for o in self.uints(&e) {
                self.walk(o as u64, depth + 1, false, out);
            }
        }
        if let Some(e) = get(0x8769).and_then(|e| self.uint(&e)) {
            self.walk(e as u64, depth + 1, false, out);
        }
        if ifd0 || depth == 0 {
            self.walk(next, depth + 1, false, out);
        } else if next != 0 && depth < 2 {
            self.walk(next, depth + 1, false, out);
        }
    }
}

/// Parse a TIFF structure located at `base` in the file.
fn parse_tiff_at(f: &File, base: u64, flen: u64, out: &mut Extracted) -> bool {
    let Ok(h) = read_vec(f, base, 8) else { return false };
    if h.len() < 8 {
        return false;
    }
    let le = match &h[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return false,
    };
    let mut t = Tiff { f, base, le, flen, seen: HashSet::new() };
    let magic = t.u16(&h[2..4]);
    // 42 = TIFF, 0x4F52/0x5352 = Olympus ORF, 0x55 = Panasonic RW2
    if !matches!(magic, 42 | 0x4F52 | 0x5352 | 0x55) {
        return false;
    }
    let ifd0 = t.u32(&h[4..8]) as u64;
    t.walk(ifd0, 0, true, out);
    true
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Inspect a still image file and return metadata + embedded JPEG candidates.
pub fn extract(f: &File, ext: &str) -> Extracted {
    let mut out = Extracted::default();
    out.meta.orientation = 1;
    let flen = f.metadata().map(|m| m.len()).unwrap_or(0);

    match ext {
        "raf" => {
            if let Ok(h) = read_vec(f, 0, 100) {
                if h.len() >= 100 && h.starts_with(b"FUJIFILMCCD-RAW") {
                    let o = u32::from_be_bytes([h[84], h[85], h[86], h[87]]) as u64;
                    let l = u32::from_be_bytes([h[88], h[89], h[90], h[91]]) as u64;
                    if o + l <= flen && l > 0 {
                        out.candidates.push(Candidate { off: o, len: l, w: 0, h: 0 });
                        // The preview JPEG carries the EXIF (APP1) block.
                        if let Ok(head) = read_vec(f, o, 64 * 1024) {
                            exif_from_jpeg_head(f, &head, o, flen, &mut out);
                        }
                    }
                }
            }
        }
        "cr3" | "crm" => {
            if let Ok(head) = read_vec(f, 0, 512 * 1024) {
                // CMT1 = IFD0 TIFF, CMT2 = EXIF IFD TIFF, CMT3 = makernote
                for tag in [&b"CMT1"[..], &b"CMT2"[..]] {
                    if let Some(i) = find(&head, tag) {
                        parse_tiff_at(f, (i + 4) as u64, flen, &mut out);
                    }
                }
                if let Some(i) = find(&head, b"PRVW") {
                    // PRVW box: 4 size + 'PRVW' + 4 unk + 2 w? ... then JPEG; locate FFD8 nearby
                    let s = i + 4;
                    if let Some(k) = head[s..(s + 64).min(head.len())].windows(2).position(|w| w == [0xFF, 0xD8]) {
                        let joff = (s + k) as u64;
                        if let Ok(j) = read_vec(f, joff, 4 * 1024 * 1024) {
                            if let Some((end, w, h, _)) = jpeg_extent(&j, 0) {
                                out.candidates.push(Candidate { off: joff, len: end as u64, w, h });
                            }
                        }
                    }
                }
                if let Some(i) = find(&head, b"THMB") {
                    let s = i + 4;
                    if let Some(k) = head[s..(s + 64).min(head.len())].windows(2).position(|w| w == [0xFF, 0xD8]) {
                        if let Some((end, w, h, _)) = jpeg_extent(&head, s + k) {
                            out.candidates.push(Candidate { off: (s + k) as u64, len: (end - s - k) as u64, w, h });
                        }
                    }
                }
            }
        }
        "jpg" | "jpeg" | "jpe" | "insp" => {
            if let Ok(head) = read_vec(f, 0, 128 * 1024) {
                exif_from_jpeg_head(f, &head, 0, flen, &mut out);
                if let Some((w, h, _)) = sof_info_anywhere(&head) {
                    out.meta.width = Some(w);
                    out.meta.height = Some(h);
                }
            }
            // The file itself is the best "preview".
            out.candidates.clear();
            out.candidates.push(Candidate { off: 0, len: flen, w: out.meta.width.unwrap_or(0), h: out.meta.height.unwrap_or(0) });
            return out;
        }
        _ => {
            parse_tiff_at(f, 0, flen, &mut out);
        }
    }

    // Validate and size TIFF-pointer candidates by peeking at their SOF.
    let mut good = Vec::new();
    for c in out.candidates.drain(..) {
        if c.w > 0 {
            good.push(c);
            continue;
        }
        if let Ok(head) = read_vec(f, c.off, 64 * 1024) {
            if let Some((w, h, sof)) = sof_info(&head) {
                if matches!(sof, 0xC0 | 0xC1 | 0xC2) {
                    good.push(Candidate { w, h, ..c });
                }
            }
        }
    }
    out.candidates = good;

    // Fallback: marker scan (ORF/PEF/X3F/IIQ/CRW/... previews live in maker notes).
    if out.candidates.iter().all(|c| c.w < 640) {
        let n = flen.min(16 * 1024 * 1024) as usize;
        if let Ok(buf) = read_vec(f, 0, n) {
            let mut found = scan_jpegs(&buf, 0);
            out.candidates.append(&mut found);
            if out.meta.make.is_none() {
                for c in out.candidates.clone() {
                    let s = c.off as usize;
                    if s + 2 < buf.len() {
                        let end = (s + 64 * 1024).min(buf.len());
                        exif_from_jpeg_head(f, &buf[s..end], c.off, flen, &mut out);
                        if out.meta.make.is_some() {
                            break;
                        }
                    }
                }
            }
            out.scan_buf = Some((0, buf));
        }
    }
    out.candidates.sort_by_key(|c| (c.w as u64 * c.h as u64, c.len));
    out.candidates.dedup_by_key(|c| c.off);
    out
}

fn sof_info_anywhere(head: &[u8]) -> Option<(u32, u32, u8)> {
    // walk segments from SOI
    let mut p = 2;
    while p + 9 < head.len() {
        if head[p] != 0xFF {
            return None;
        }
        let m = head[p + 1];
        if m == 0xFF {
            p += 1;
            continue;
        }
        let len = u16::from_be_bytes([head[p + 2], head[p + 3]]) as usize;
        if matches!(m, 0xC0..=0xCF) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            let h = u16::from_be_bytes([head[p + 5], head[p + 6]]) as u32;
            let w = u16::from_be_bytes([head[p + 7], head[p + 8]]) as u32;
            return Some((w, h, m));
        }
        if m == 0xDA {
            return None;
        }
        p += 2 + len;
    }
    None
}

/// Parse an APP1/Exif segment in a JPEG header to fill metadata.
fn exif_from_jpeg_head(f: &File, head: &[u8], file_off: u64, flen: u64, out: &mut Extracted) {
    if head.len() < 4 || head[0] != 0xFF || head[1] != 0xD8 {
        return;
    }
    let mut p = 2;
    while p + 4 < head.len() {
        if head[p] != 0xFF {
            return;
        }
        let m = head[p + 1];
        let len = u16::from_be_bytes([head[p + 2], head[p + 3]]) as usize;
        if m == 0xE1 && p + 10 < head.len() && &head[p + 4..p + 10] == b"Exif\0\0" {
            let tiff = file_off + (p + 10) as u64;
            let saved = out.candidates.len();
            parse_tiff_at(f, tiff, flen, out);
            // thumbnails inside EXIF of a JPEG preview aren't useful; drop them
            out.candidates.truncate(saved);
            return;
        }
        if m == 0xDA {
            return;
        }
        p += 2 + len;
    }
}

/// Pick a candidate: the smallest one at least `min_w` wide, or the largest available.
pub fn pick(c: &[Candidate], min_w: u32) -> Option<Candidate> {
    if c.is_empty() {
        return None;
    }
    c.iter()
        .find(|c| c.w.max(c.h) >= min_w)
        .copied()
        .or_else(|| c.last().copied())
}

pub fn read_candidate(f: &File, ex: &Extracted, c: &Candidate) -> io::Result<Vec<u8>> {
    if let Some((base, buf)) = &ex.scan_buf {
        let s = (c.off - base) as usize;
        let e = s + c.len as usize;
        if c.off >= *base && e <= buf.len() {
            return Ok(buf[s..e].to_vec());
        }
    }
    read_vec(f, c.off, c.len as usize)
}
