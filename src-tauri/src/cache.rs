//! Keeps the on-disk preview cache (thumbnails and playback proxies) under a size limit.
//! Files are dropped least-recently-used first; using a cached preview marks it as used.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

static DIR: OnceLock<PathBuf> = OnceLock::new();
static LIMIT: AtomicU64 = AtomicU64::new(2_000_000_000);

const SUBDIRS: [&str; 2] = ["thumbs", "proxies"];

pub fn init(dir: PathBuf) {
    let _ = DIR.set(dir);
    // Check now and then in the background; cheap (one directory listing).
    let _ = std::thread::Builder::new().name("cache-prune".into()).spawn(|| loop {
        prune();
        std::thread::sleep(Duration::from_secs(600));
    });
}

/// Mark a cached file as just used, so pruning keeps it.
pub fn touch(p: &Path) {
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(p) {
        let now = SystemTime::now();
        let _ = f.set_times(std::fs::FileTimes::new().set_modified(now).set_accessed(now));
    }
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Usage {
    pub thumbs: u64,
    pub proxies: u64,
    pub files: usize,
    pub limit: u64,
}

fn entries(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut out = Vec::new();
    for sub in SUBDIRS {
        let Ok(rd) = std::fs::read_dir(dir.join(sub)) else { continue };
        for e in rd.flatten() {
            if let Ok(m) = e.metadata() {
                if m.is_file() {
                    out.push((e.path(), m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
                }
            }
        }
    }
    out
}

pub fn usage() -> Usage {
    let mut u = Usage { limit: LIMIT.load(Relaxed), ..Default::default() };
    let Some(dir) = DIR.get() else { return u };
    for (p, size, _) in entries(dir) {
        u.files += 1;
        if p.parent().is_some_and(|d| d.ends_with("proxies")) {
            u.proxies += size;
        } else {
            u.thumbs += size;
        }
    }
    u
}

pub fn set_limit(bytes: u64) {
    LIMIT.store(bytes.max(50_000_000), Relaxed);
    std::thread::spawn(prune);
}

/// Remove least-recently-used files until the cache fits the limit. Returns bytes freed.
pub fn prune() -> u64 {
    match DIR.get() {
        Some(dir) => prune_dir(dir, LIMIT.load(Relaxed)),
        None => 0,
    }
}

pub fn prune_dir(dir: &Path, limit: u64) -> u64 {
    let mut all = entries(dir);
    let mut total: u64 = all.iter().map(|e| e.1).sum();
    if total <= limit {
        return 0;
    }
    all.sort_by_key(|e| e.2); // oldest use first
    let mut freed = 0;
    for (p, size, _) in all {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total -= size;
            freed += size;
        }
    }
    freed
}

/// Delete every cached preview. They are made again when needed.
pub fn clear() -> u64 {
    let Some(dir) = DIR.get() else { return 0 };
    let mut freed = 0;
    for (p, size, _) in entries(dir) {
        if std::fs::remove_file(&p).is_ok() {
            freed += size;
        }
    }
    freed
}
