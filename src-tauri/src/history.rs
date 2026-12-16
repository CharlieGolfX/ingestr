//! Remembers what has been ingested, so cards re-inserted later show exactly which files are
//! new. Append-only TSV in the app data folder:
//!
//!   name  size  mtime_s  hash  destinations  ingested_at  [fingerprint]
//!
//! A file counts as ingested when name and size match and the modification time matches
//! (allowing FAT's 2-second precision and whole-hour shifts from time zone / daylight
//! saving changes), *and* a content fingerprint (xxh3 of the first and last 64 KiB) matches.
//! The fingerprint stops a new file being mistaken for an old one, which can otherwise
//! happen with fixed-size formats (uncompressed RAW, fixed-length audio) on a camera
//! whose clock was never set. Rows written before fingerprints existed fall back to an
//! exact name + size + time match.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const FP_CHUNK: u64 = 64 * 1024;

#[derive(Clone)]
struct Seen {
    mtime: i64,
    fp: Option<String>,
}

pub struct History {
    /// (name, size) -> every ingest of a file with that name and size
    map: Mutex<HashMap<(String, u64), Vec<Seen>>>,
    file: PathBuf,
}

static H: OnceLock<History> = OnceLock::new();

pub fn init(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("ingested.tsv");
    let _ = H.set(History::open(file));
}

pub fn get() -> &'static History {
    H.get().expect("history::init")
}

/// Content fingerprint: xxh3 over the first and last 64 KiB plus the size.
pub fn fingerprint(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    h.update(&size.to_le_bytes());
    let mut buf = vec![0u8; FP_CHUNK as usize];
    let n = read_up_to(&mut f, &mut buf)?;
    h.update(&buf[..n]);
    if size > FP_CHUNK * 2 {
        f.seek(SeekFrom::Start(size - FP_CHUNK)).ok()?;
        let n = read_up_to(&mut f, &mut buf)?;
        h.update(&buf[..n]);
    } else if size > FP_CHUNK {
        let n = read_up_to(&mut f, &mut buf)?;
        h.update(&buf[..n]);
    }
    Some(format!("{:016x}", h.digest()))
}

fn read_up_to(f: &mut File, buf: &mut [u8]) -> Option<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    Some(n)
}

/// Same capture time, allowing FAT's 2 s precision and whole-hour time zone/DST shifts.
fn same_time(a: i64, b: i64, exact_only: bool) -> bool {
    let d = (a - b).abs();
    if exact_only {
        return d == 0;
    }
    if d <= 2 {
        return true;
    }
    let off = d % 3600;
    d <= 14 * 3600 && (off <= 2 || off >= 3598)
}

impl History {
    pub fn open(file: PathBuf) -> History {
        let mut map: HashMap<(String, u64), Vec<Seen>> = HashMap::new();
        if let Ok(s) = std::fs::read_to_string(&file) {
            for l in s.lines() {
                let c: Vec<&str> = l.split('\t').collect();
                if c.len() < 3 {
                    continue;
                }
                if let (Ok(sz), Ok(mt)) = (c[1].parse(), c[2].parse()) {
                    let fp = c.get(6).filter(|s| !s.is_empty()).map(|s| s.to_string());
                    map.entry((c[0].to_string(), sz)).or_default().push(Seen { mtime: mt, fp });
                }
            }
        }
        History { map: Mutex::new(map), file }
    }

    /// Whether this file has been ingested before. `path` is only read (two 64 KiB chunks)
    /// when name, size and time already match a previous ingest.
    pub fn contains(&self, path: &Path, name: &str, size: u64, mtime_s: i64) -> bool {
        let seen = match self.map.lock().get(&(name.to_string(), size)) {
            Some(v) => v.clone(),
            None => return false,
        };
        // Old rows without a fingerprint: exact match only, as before.
        if seen.iter().any(|s| s.fp.is_none() && same_time(s.mtime, mtime_s, true)) {
            return true;
        }
        let candidates: Vec<&String> = seen.iter().filter(|s| same_time(s.mtime, mtime_s, false)).filter_map(|s| s.fp.as_ref()).collect();
        if candidates.is_empty() {
            return false;
        }
        match fingerprint(path) {
            Some(fp) => candidates.iter().any(|c| **c == fp),
            None => false,
        }
    }

    /// rows: (name, size, mtime_s, hash, destinations, fingerprint)
    pub fn record(&self, rows: &[(String, u64, i64, String, String, Option<String>)]) {
        if rows.is_empty() {
            return;
        }
        let mut map = self.map.lock();
        let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.file) else { return };
        let now = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
        let mut buf = String::new();
        for (n, s, m, h, d, fp) in rows {
            let e = map.entry((n.clone(), *s)).or_default();
            if e.iter().any(|x| x.mtime == *m && x.fp == *fp) {
                continue;
            }
            e.push(Seen { mtime: *m, fp: fp.clone() });
            buf.push_str(&format!("{n}\t{s}\t{m}\t{h}\t{d}\t{now}\t{}\n", fp.as_deref().unwrap_or("")));
        }
        let _ = f.write_all(buf.as_bytes());
    }

    pub fn clear(&self) {
        self.map.lock().clear();
        let _ = std::fs::remove_file(&self.file);
    }
}
