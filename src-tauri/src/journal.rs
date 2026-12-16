//! Job journal: every running ingest is written to `<app data>/jobs/<id>.json` when it starts
//! and removed when it ends normally. A journal left behind means the app crashed or was quit
//! mid-ingest; the UI then offers to resume it (re-run with skip-existing, so verified files
//! are not copied again) or discard it (remove that job's partial files).

use crate::ingest::{self, IngestRequest};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn init(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let _ = DIR.set(dir);
}

fn path(job_id: &str) -> Option<PathBuf> {
    // job ids come from the UI; keep them to a safe file name
    let safe: String = job_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    if safe.is_empty() {
        return None;
    }
    DIR.get().map(|d| d.join(format!("{safe}.json")))
}

pub fn save(req: &IngestRequest) {
    if let (Some(p), Ok(json)) = (path(&req.job_id), serde_json::to_vec_pretty(req)) {
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

pub fn remove(job_id: &str) {
    if let Some(p) = path(job_id) {
        let _ = std::fs::remove_file(p);
    }
}

pub fn load(job_id: &str) -> Option<IngestRequest> {
    let p = path(job_id)?;
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// Interrupted jobs (journals without a running job), oldest first.
pub fn pending() -> Vec<IngestRequest> {
    let Some(dir) = DIR.get() else { return vec![] };
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<(std::time::SystemTime, IngestRequest)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let t = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            let r: IngestRequest = serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?;
            Some((t, r))
        })
        .filter(|(_, r)| !ingest::is_running(&r.job_id))
        .collect();
    out.sort_by_key(|(t, _)| *t);
    out.into_iter().map(|(_, r)| r).collect()
}

/// Forget an interrupted job and delete the partial files it may have left behind.
/// Returns how many partial files were removed.
pub fn discard(job_id: &str) -> usize {
    let mut removed = 0;
    if let Some(req) = load(job_id) {
        for d in &req.destinations {
            for f in &req.files {
                let part = ingest::part_path(&ingest::join_rel(d, &f.rel));
                if std::fs::remove_file(&part).is_ok() {
                    removed += 1;
                }
            }
        }
    }
    remove(job_id);
    removed
}

/// A leftover partial file found on a destination.
#[derive(serde::Serialize)]
pub struct Partial {
    pub path: String,
    pub size: u64,
}

pub fn is_partial_name(name: &str) -> bool {
    name.starts_with('.') && name.ends_with(".ingestrpart")
}

/// Walk the given destination folders for leftover `.name.ingestrpart` files.
pub fn find_partials(roots: &[String]) -> Vec<Partial> {
    let mut out = Vec::new();
    for r in roots {
        let mut it = walkdir::WalkDir::new(r).follow_links(false).max_depth(32).into_iter();
        while let Some(e) = it.next() {
            let Ok(e) = e else { continue };
            let name = e.file_name().to_string_lossy();
            if e.file_type().is_dir() && e.depth() > 0 && (name == ".Trashes" || name == ".Spotlight-V100" || name == ".fseventsd") {
                it.skip_current_dir();
                continue;
            }
            if e.file_type().is_file() && is_partial_name(&name) {
                out.push(Partial { path: e.path().to_string_lossy().to_string(), size: e.metadata().map(|m| m.len()).unwrap_or(0) });
            }
        }
    }
    out
}

/// Delete the given partial files. Only files named like Ingestr's partial files are touched.
pub fn remove_partials(paths: &[String]) -> usize {
    paths
        .iter()
        .filter(|p| Path::new(p).file_name().is_some_and(|n| is_partial_name(&n.to_string_lossy())))
        .filter(|p| std::fs::remove_file(p).is_ok())
        .count()
}
