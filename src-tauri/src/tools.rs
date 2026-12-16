//! Locating optional helper binaries (ffmpeg/ffprobe) and platform utilities.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use parking_lot::RwLock;

/// Folder the user picked in Settings (where ffmpeg and ffprobe live); searched first.
static CHOSEN: RwLock<Option<PathBuf>> = RwLock::new(None);
/// Cached lookups: None = not looked up yet.
static FOUND: RwLock<Option<(Option<PathBuf>, Option<PathBuf>)>> = RwLock::new(None);

fn exe_name(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

fn find_bin(name: &str) -> Option<PathBuf> {
    let exe = exe_name(name);
    if let Some(dir) = CHOSEN.read().as_ref() {
        let p = dir.join(&exe);
        if p.is_file() {
            return Some(p);
        }
    }
    // 1. Explicit override
    if let Ok(p) = std::env::var(format!("INGESTR_{}", name.to_uppercase())) {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    // 2. Bundled next to the executable (Tauri sidecar / resources)
    if let Ok(me) = std::env::current_exe() {
        if let Some(dir) = me.parent() {
            for cand in [dir.join(&exe), dir.join("../Resources").join(&exe), dir.join("bin").join(&exe)] {
                if cand.exists() {
                    return Some(cand);
                }
            }
        }
    }
    // 3. PATH + common install locations (GUI apps on macOS don't inherit shell PATH)
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/opt/local/bin", "/snap/bin", "C:\\ffmpeg\\bin"] {
        dirs.push(PathBuf::from(d));
    }
    dirs.into_iter().map(|d| d.join(&exe)).find(|p| p.is_file())
}

fn found() -> (Option<PathBuf>, Option<PathBuf>) {
    if let Some(f) = FOUND.read().as_ref() {
        return f.clone();
    }
    let f = (find_bin("ffmpeg"), find_bin("ffprobe"));
    *FOUND.write() = Some(f.clone());
    f
}

pub fn ffmpeg() -> Option<PathBuf> {
    found().0
}

pub fn ffprobe() -> Option<PathBuf> {
    found().1
}

/// Use the ffmpeg at `path` (the ffmpeg program itself; ffprobe is looked for next to it), or go
/// back to searching the usual places with None. Checks that it actually runs.
pub fn choose_ffmpeg(path: Option<&str>) -> Result<(), String> {
    let dir = match path {
        Some(p) => {
            let p = PathBuf::from(p);
            let dir = if p.is_dir() { p.clone() } else { p.parent().map(PathBuf::from).unwrap_or_default() };
            let bin = dir.join(exe_name("ffmpeg"));
            let ok = quiet(&mut Command::new(&bin)).arg("-version").stdout(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
            if !ok {
                return Err(format!("{} isn't a working ffmpeg.", bin.display()));
            }
            Some(dir)
        }
        None => None,
    };
    *CHOSEN.write() = dir;
    *FOUND.write() = None;
    Ok(())
}

pub fn quiet(cmd: &mut Command) -> &mut Command {
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// Run a helper program with a time limit. A helper that hangs (QuickLook on a damaged raw
/// file, ffmpeg on a truncated clip, a stalled network file) is killed together with any
/// child processes it started, instead of blocking a thumbnail worker forever.
/// Returns None if it couldn't start or ran out of time. stdout is captured; stdin/stderr
/// are as set by [`quiet`].
pub fn output_within(cmd: &mut Command, limit: std::time::Duration) -> Option<std::process::Output> {
    use std::io::Read;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0); // own group, so the whole tree can be killed
    }
    let mut child = quiet(cmd).stdout(Stdio::piped()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
        buf
    });
    let t0 = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if t0.elapsed() < limit => std::thread::sleep(std::time::Duration::from_millis(15)),
            _ => break None,
        }
    };
    let Some(status) = status else {
        kill_tree(&mut child);
        let _ = reader.join();
        return None;
    };
    let stdout = reader.join().unwrap_or_default();
    Some(std::process::Output { status, stdout, stderr: Vec::new() })
}

fn kill_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}
