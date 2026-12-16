//! Remembers what has been ingested, so cards re-inserted later show exactly which files are
//! new, how many verified copies exist, and where they are. Append-only TSV in the app data
//! folder, one row per ingest of a file:
//!
//!   name  size  mtime_s  hash  destinations  ingested_at  fingerprint  copies  verify
//!
//! `copies` lists the exact paths written (or found identical) for this file, separated by
//! U+001F; `verify` is "hash" when they were checked against the source by checksum.
//! Rows from older versions stop after `fingerprint` (or before it): their destinations are
//! the drive folders only, and are trusted as verified copies.
//!
//! A file counts as ingested when name and size match and the modification time matches
//! (allowing FAT's 2-second precision and whole-hour shifts from time zone / daylight
//! saving changes), *and* a content fingerprint (xxh3 of the first and last 64 KiB) matches.
//! The fingerprint stops a new file being mistaken for an old one, which can otherwise
//! happen with fixed-size formats (uncompressed RAW, fixed-length audio) on a camera
//! whose clock was never set. Rows written before fingerprints existed fall back to an
//! exact name + size + time match.

use parking_lot::Mutex;
use serde::Serialize;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const FP_CHUNK: u64 = 64 * 1024;
const PATH_SEP: char = '\u{1f}';

/// One copy of a file on a destination.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredCopy {
    pub path: String,
    /// checked against the source by checksum when it was made (or found identical)
    pub verified: bool,
    /// false for rows from older versions, where only the destination folder is known
    pub exact: bool,
}

#[derive(Clone)]
struct Seen {
    mtime: i64,
    fp: Option<String>,
    hash: String,
    at: String,
    copies: Vec<StoredCopy>,
}

impl Seen {
    fn add(&mut self, c: StoredCopy) {
        match self.copies.iter_mut().find(|x| x.path == c.path) {
            Some(x) => x.verified |= c.verified,
            None => self.copies.push(c),
        }
    }
}

/// What to record for one ingested file.
#[derive(Debug, Clone)]
pub struct Row {
    pub name: String,
    pub size: u64,
    pub mtime: i64,
    pub hash: String,
    /// destination folders of the ingest (kept for older readers of the file)
    pub destinations: String,
    pub fingerprint: Option<String>,
    /// exact paths now holding this file, and whether each was verified by checksum
    pub copies: Vec<(String, bool)>,
}

/// A copy as shown to the user, with whether it can be found right now.
#[derive(Debug, Clone, Serialize)]
pub struct CopyInfo {
    pub path: String,
    pub verified: bool,
    /// "present" (file there, right size) | "missing" (drive there, file gone) |
    /// "changed" (file there, other size) | "offline" (drive not connected)
    pub state: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub name: String,
    pub size: u64,
    /// capture time (file modification time), seconds
    pub mtime: i64,
    pub hash: String,
    /// when it was last ingested
    pub ingested_at: String,
    pub copies: Vec<CopyInfo>,
}

pub struct History {
    /// (name, size) -> every distinct file with that name and size, with its copies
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

/// Where a copy stands right now. A copy whose drive isn't connected is "offline", not lost.
pub fn copy_state(c: &StoredCopy, size: u64) -> &'static str {
    let p = Path::new(&c.path);
    if !c.exact {
        return if p.is_dir() { "present" } else { "offline" };
    }
    match std::fs::metadata(p) {
        Ok(m) if m.len() == size => "present",
        Ok(_) => "changed",
        Err(_) if p.parent().is_some_and(|d| d.is_dir()) => "missing",
        // the folder is gone too: the drive is unplugged, or (drive there) the folder was removed
        Err(_) if drive_connected(p) => "missing",
        Err(_) => "offline",
    }
}

/// Whether the volume a path lives on is connected (macOS/Linux mount points, Windows drives).
fn drive_connected(p: &Path) -> bool {
    if cfg!(windows) {
        // C:\… or \\server\share\…: the drive/share root
        return p.components().take(2).collect::<PathBuf>().is_dir();
    }
    // /Volumes/NAME, /mnt/NAME, /media/USER/NAME, /run/media/USER/NAME: the mount point
    let parts: Vec<String> = p.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    let depth = match parts.get(1).map(String::as_str) {
        Some("Volumes") | Some("mnt") => 3,
        Some("media") => 4,
        Some("run") if parts.get(2).map(String::as_str) == Some("media") => 5,
        _ => return true, // on the system drive, which is always there
    };
    parts.iter().take(depth).collect::<PathBuf>().is_dir()
}

/// Copies that count towards "safe to format": verified, distinct, and not known to be
/// missing or changed (an unplugged backup drive still counts).
pub fn safe_copies(copies: &[StoredCopy], size: u64) -> u32 {
    copies.iter().filter(|c| c.verified && matches!(copy_state(c, size), "present" | "offline")).count() as u32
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
                let (Ok(size), Ok(mtime)) = (c[1].parse::<u64>(), c[2].parse::<i64>()) else { continue };
                let fp = c.get(6).filter(|s| !s.is_empty()).map(|s| s.to_string());
                let copies: Vec<StoredCopy> = match c.get(7).filter(|s| !s.is_empty()) {
                    Some(paths) => {
                        let verified = c.get(8).is_some_and(|v| *v == "hash");
                        paths.split(PATH_SEP).map(|p| StoredCopy { path: p.to_string(), verified, exact: true }).collect()
                    }
                    // older rows: the destination folders, trusted as verified
                    None => c.get(4).map(|d| d.split(" | ").filter(|x| !x.is_empty()).map(|p| StoredCopy { path: p.to_string(), verified: true, exact: false }).collect()).unwrap_or_default(),
                };
                let seen = Seen { mtime, fp, hash: c.get(3).unwrap_or(&"").to_string(), at: c.get(5).unwrap_or(&"").to_string(), copies: vec![] };
                merge(map.entry((c[0].to_string(), size)).or_default(), seen, copies);
            }
        }
        History { map: Mutex::new(map), file }
    }

    /// The copies of this file, if it has been ingested before. `path` is only read (two
    /// 64 KiB chunks) when name, size and time already match a previous ingest.
    pub fn lookup(&self, path: &Path, name: &str, size: u64, mtime_s: i64) -> Option<Vec<StoredCopy>> {
        let seen = self.map.lock().get(&(name.to_string(), size))?.clone();
        // Old rows without a fingerprint: exact match only, as before.
        let mut hits: Vec<&Seen> = seen.iter().filter(|s| s.fp.is_none() && same_time(s.mtime, mtime_s, true)).collect();
        let candidates: Vec<&Seen> = seen.iter().filter(|s| s.fp.is_some() && same_time(s.mtime, mtime_s, false)).collect();
        if !candidates.is_empty() {
            if let Some(fp) = fingerprint(path) {
                hits.extend(candidates.into_iter().filter(|s| s.fp.as_deref() == Some(fp.as_str())));
            }
        }
        if hits.is_empty() {
            return None;
        }
        let mut out: Vec<StoredCopy> = Vec::new();
        for s in hits {
            for c in &s.copies {
                match out.iter_mut().find(|x| x.path == c.path) {
                    Some(x) => x.verified |= c.verified,
                    None => out.push(c.clone()),
                }
            }
        }
        Some(out)
    }

    /// Whether this file has been ingested before.
    pub fn contains(&self, path: &Path, name: &str, size: u64, mtime_s: i64) -> bool {
        self.lookup(path, name, size, mtime_s).is_some()
    }

    pub fn record(&self, rows: &[Row]) {
        if rows.is_empty() {
            return;
        }
        let mut map = self.map.lock();
        let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.file) else { return };
        let now = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        let mut buf = String::new();
        for r in rows {
            let copies: Vec<StoredCopy> = r.copies.iter().map(|(p, v)| StoredCopy { path: p.clone(), verified: *v, exact: true }).collect();
            let seen = Seen { mtime: r.mtime, fp: r.fingerprint.clone(), hash: r.hash.clone(), at: now.clone(), copies: vec![] };
            merge(map.entry((r.name.clone(), r.size)).or_default(), seen, copies);
            // one line per verification state, so each copy keeps its flag
            let verified: Vec<&str> = r.copies.iter().filter(|c| c.1).map(|c| c.0.as_str()).collect();
            let unverified: Vec<&str> = r.copies.iter().filter(|c| !c.1).map(|c| c.0.as_str()).collect();
            if !verified.is_empty() {
                buf.push_str(&line(r, &now, &verified, "hash"));
            }
            if !unverified.is_empty() || verified.is_empty() {
                buf.push_str(&line(r, &now, &unverified, ""));
            }
        }
        let _ = f.write_all(buf.as_bytes());
    }

    /// Files whose name contains `query` (any case), most recently ingested first.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let q = query.trim().to_lowercase();
        let map = self.map.lock();
        let mut found: Vec<(String, u64, Seen)> = Vec::new();
        for ((name, size), seen) in map.iter() {
            if q.is_empty() || name.to_lowercase().contains(&q) {
                found.extend(seen.iter().map(|s| (name.clone(), *size, s.clone())));
            }
        }
        drop(map);
        found.sort_by(|a, b| b.2.at.cmp(&a.2.at).then_with(|| a.0.cmp(&b.0)));
        found.truncate(limit);
        // only the drives of what is shown are checked
        found
            .into_iter()
            .map(|(name, size, s)| Hit {
                copies: s.copies.iter().map(|c| CopyInfo { path: c.path.clone(), verified: c.verified, state: copy_state(c, size) }).collect(),
                name,
                size,
                mtime: s.mtime,
                hash: s.hash,
                ingested_at: s.at,
            })
            .collect()
    }

    pub fn clear(&self) {
        self.map.lock().clear();
        let _ = std::fs::remove_file(&self.file);
    }
}

fn line(r: &Row, now: &str, paths: &[&str], verify: &str) -> String {
    let clean = |s: &str| s.replace(['\t', '\n'], " ");
    format!(
        "{}\t{}\t{}\t{}\t{}\t{now}\t{}\t{}\t{verify}\n",
        clean(&r.name),
        r.size,
        r.mtime,
        r.hash,
        clean(&r.destinations),
        r.fingerprint.as_deref().unwrap_or(""),
        paths.iter().map(|p| clean(p)).collect::<Vec<_>>().join(&PATH_SEP.to_string())
    )
}

/// Add an ingest of a file to what is known: the same file (time + fingerprint) gains copies,
/// a different file of the same name and size gets an entry of its own.
fn merge(list: &mut Vec<Seen>, seen: Seen, copies: Vec<StoredCopy>) {
    let idx = match list.iter().position(|x| x.mtime == seen.mtime && x.fp == seen.fp) {
        Some(i) => {
            if !seen.at.is_empty() {
                list[i].at = seen.at.clone();
            }
            if list[i].hash.is_empty() {
                list[i].hash = seen.hash.clone();
            }
            i
        }
        None => {
            list.push(seen);
            list.len() - 1
        }
    };
    for c in copies {
        list[idx].add(c);
    }
}
