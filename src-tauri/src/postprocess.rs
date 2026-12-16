//! After a successful ingest: hand the ingest folder to another app or a script, and make
//! lightweight edit proxies of the copied video with ffmpeg.

use crate::ingest::{join_rel, Emit};
use crate::tools;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, OnceLock};

// ------------------------------------------------------------------ hand-off

#[derive(Debug, Clone, Deserialize)]
pub struct HandOff {
    /// ingest folder on each destination
    pub folders: Vec<String>,
    pub reports: Vec<String>,
    pub label: String,
    pub files: usize,
    /// show the first ingest folder in Finder / Explorer / the file manager
    pub reveal: bool,
    /// app to open the first ingest folder with (macOS .app bundle, Windows/Linux executable)
    pub open_with: String,
    /// shell command; gets INGESTR_* environment variables
    pub script: String,
}

/// Run the configured hand-off steps. Returns problems to show the user (empty when fine).
pub fn hand_off(h: &HandOff) -> Vec<String> {
    let mut errors = Vec::new();
    let Some(first) = h.folders.first() else { return errors };
    if h.reveal {
        let r = if cfg!(target_os = "macos") {
            Command::new("/usr/bin/open").arg(first).spawn()
        } else if cfg!(windows) {
            Command::new("explorer").arg(first).spawn()
        } else {
            Command::new("xdg-open").arg(first).spawn()
        };
        if let Err(e) = r {
            errors.push(format!("Couldn't show the folder: {e}"));
        }
    }
    if !h.open_with.trim().is_empty() {
        let app = h.open_with.trim();
        let r = if cfg!(target_os = "macos") {
            Command::new("/usr/bin/open").args(["-a", app, first]).spawn()
        } else {
            Command::new(app).arg(first).spawn()
        };
        if let Err(e) = r {
            errors.push(format!("Couldn't open {app}: {e}"));
        }
    }
    if !h.script.trim().is_empty() {
        let mut c = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/C", h.script.trim()]);
            c
        } else {
            let mut c = Command::new("/bin/sh");
            c.args(["-c", h.script.trim()]);
            c
        };
        let sep = if cfg!(windows) { ";" } else { ":" };
        c.current_dir(first)
            .env("INGESTR_FOLDER", first)
            .env("INGESTR_FOLDERS", h.folders.join(sep))
            .env("INGESTR_REPORTS", h.reports.join(sep))
            .env("INGESTR_LABEL", &h.label)
            .env("INGESTR_FILES", h.files.to_string());
        // Don't wait: the script may run for a long time. Its output goes nowhere.
        if let Err(e) = tools::quiet(&mut c).stdout(std::process::Stdio::null()).spawn() {
            errors.push(format!("Couldn't run the script: {e}"));
        }
    }
    errors
}

// ------------------------------------------------------------------ proxies

#[derive(Debug, Clone, Deserialize)]
pub struct ProxyRequest {
    pub task_id: String,
    /// destination the proxies are made from and written to
    pub dest_root: String,
    /// ingest folder, relative to dest_root; proxies go to <folder>/Proxies/…
    pub folder_rel: String,
    /// copied video files, relative to dest_root
    pub rels: Vec<String>,
    /// "h264" (MP4, small, plays everywhere) | "prores" (ProRes Proxy MOV, edits smoothly)
    pub format: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProxyProgress {
    pub task_id: String,
    pub done: usize,
    pub total: usize,
    pub current: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProxyDone {
    pub task_id: String,
    pub ok: usize,
    pub failed: usize,
    pub errors: Vec<String>,
    pub cancelled: bool,
    pub folder: String,
}

fn cancels() -> &'static Mutex<HashMap<String, Arc<AtomicBool>>> {
    static C: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn cancel_proxies(task_id: &str) {
    if let Some(c) = cancels().lock().get(task_id) {
        c.store(true, SeqCst);
    }
}

/// Where the proxy of `rel` goes: <folder>/Proxies/<path inside folder>.<mp4|mov>
pub fn proxy_path(dest_root: &str, folder_rel: &str, rel: &str, format: &str) -> PathBuf {
    let inside = rel.strip_prefix(folder_rel).map(|r| r.trim_start_matches('/')).filter(|r| !r.is_empty()).unwrap_or(rel);
    let ext = if format == "prores" { "mov" } else { "mp4" };
    let stem = match inside.rfind('.') {
        Some(i) if i > inside.rfind('/').map(|j| j + 1).unwrap_or(0) => &inside[..i],
        _ => inside,
    };
    join_rel(dest_root, &format!("{}/Proxies/{stem}.{ext}", folder_rel.trim_matches('/')))
}

fn make_one(ff: &Path, input: &Path, out: &Path, format: &str) -> Result<(), String> {
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    }
    let name = out.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let tmp = out.with_file_name(format!(".{name}.ingestrpart"));
    let mut c = Command::new(ff);
    c.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"]).arg(input);
    c.args(["-map", "0:v:0", "-map", "0:a?", "-map_metadata", "0", "-vf", "scale=-2:'min(1080,ih)'"]);
    if format == "prores" {
        c.args(["-c:v", "prores_ks", "-profile:v", "0", "-pix_fmt", "yuv422p10le", "-c:a", "pcm_s16le", "-f", "mov"]);
    } else {
        if cfg!(target_os = "macos") {
            c.args(["-c:v", "h264_videotoolbox", "-b:v", "8M"]);
        } else {
            c.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "23"]);
        }
        c.args(["-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart", "-f", "mp4"]);
    }
    c.arg(&tmp);
    let st = tools::quiet(&mut c).stdout(std::process::Stdio::null()).status().map_err(|e| e.to_string())?;
    if !st.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err("ffmpeg couldn't convert it".into());
    }
    std::fs::rename(&tmp, out).map_err(|e| e.to_string())
}

/// Make proxies one file at a time in the background, reporting "proxy-progress" and
/// "proxy-done". Existing proxies are kept.
pub fn start_proxies(emit: Emit, req: ProxyRequest) -> Result<(), String> {
    let ff = tools::ffmpeg().ok_or("ffmpeg is needed to make proxies. Install it (e.g. brew install ffmpeg) or choose it in Settings > Tools & data.")?;
    let cancel = Arc::new(AtomicBool::new(false));
    cancels().lock().insert(req.task_id.clone(), cancel.clone());
    std::thread::Builder::new()
        .name(format!("proxies-{}", req.task_id))
        .spawn(move || {
            let total = req.rels.len();
            let (mut ok, mut errors) = (0, Vec::new());
            for (i, rel) in req.rels.iter().enumerate() {
                if cancel.load(SeqCst) {
                    break;
                }
                let send = |v: &ProxyProgress| emit("proxy-progress", serde_json::to_value(v).unwrap_or_default());
                send(&ProxyProgress { task_id: req.task_id.clone(), done: i, total, current: rel.clone() });
                let input = join_rel(&req.dest_root, rel);
                let out = proxy_path(&req.dest_root, &req.folder_rel, rel, &req.format);
                if out.exists() {
                    ok += 1;
                    continue;
                }
                match make_one(&ff, &input, &out, &req.format) {
                    Ok(()) => ok += 1,
                    Err(e) => errors.push(format!("{rel}: {e}")),
                }
            }
            let cancelled = cancel.load(SeqCst);
            cancels().lock().remove(&req.task_id);
            let done = ProxyDone {
                task_id: req.task_id.clone(),
                ok,
                failed: errors.len(),
                errors,
                cancelled,
                folder: join_rel(&req.dest_root, &format!("{}/Proxies", req.folder_rel.trim_matches('/'))).to_string_lossy().to_string(),
            };
            emit("proxy-done", serde_json::to_value(&done).unwrap_or_default());
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}
