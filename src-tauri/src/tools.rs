//! Locating optional helper binaries (ffmpeg/ffprobe) and platform utilities.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

fn find_bin(name: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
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

pub fn ffmpeg() -> Option<&'static PathBuf> {
    static P: OnceLock<Option<PathBuf>> = OnceLock::new();
    P.get_or_init(|| find_bin("ffmpeg")).as_ref()
}

pub fn ffprobe() -> Option<&'static PathBuf> {
    static P: OnceLock<Option<PathBuf>> = OnceLock::new();
    P.get_or_init(|| find_bin("ffprobe")).as_ref()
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
