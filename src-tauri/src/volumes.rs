//! Mounted volume discovery: camera cards, removable drives, network shares.

use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Volume {
    pub id: String,
    pub name: String,
    pub mount: String,
    pub total: u64,
    pub free: u64,
    pub fs: String,
    /// "camera" | "removable" | "network" | "internal"
    pub kind: String,
    /// e.g. "Sony XAVC", "Canon", "GoPro", "Blackmagic RAW"
    pub hint: Option<String>,
    pub ejectable: bool,
    /// something the user should know about this source (e.g. why a phone shows few photos)
    pub note: Option<String>,
}

const NETWORK_FS: &[&str] = &["smbfs", "nfs", "nfs4", "afpfs", "webdav", "cifs", "smb3", "smb2", "fuse.sshfs", "sshfs", "9p", "ncpfs", "fuse.rclone", "macfuse", "osxfuse"];

pub fn is_network_fs(fs: &str) -> bool {
    let f = fs.to_ascii_lowercase();
    NETWORK_FS.iter().any(|n| f == *n) || f.contains("smb") || f.contains("nfs")
}

#[cfg(target_os = "macos")]
pub fn fs_type(path: &Path) -> String {
    use std::ffi::{CStr, CString};
    let Ok(c) = CString::new(path.to_string_lossy().as_bytes()) else { return String::new() };
    unsafe {
        let mut s: libc::statfs = std::mem::zeroed();
        if libc::statfs(c.as_ptr(), &mut s) == 0 {
            return CStr::from_ptr(s.f_fstypename.as_ptr()).to_string_lossy().into_owned();
        }
    }
    String::new()
}

#[cfg(target_os = "linux")]
pub fn fs_type(path: &Path) -> String {
    // Use /proc/self/mounts: longest mount prefix wins.
    let p = path.to_string_lossy();
    let mut best = (0usize, String::new());
    if let Ok(m) = std::fs::read_to_string("/proc/self/mounts") {
        for line in m.lines() {
            let mut it = line.split_whitespace();
            let (_, Some(mp), Some(fs)) = (it.next(), it.next(), it.next()) else { continue };
            let mp = mp.replace("\\040", " ");
            if p.starts_with(&mp) && mp.len() >= best.0 {
                best = (mp.len(), fs.to_string());
            }
        }
    }
    best.1
}

#[cfg(windows)]
pub fn fs_type(path: &Path) -> String {
    let s = path.to_string_lossy();
    if s.starts_with("\\\\") {
        "smb".into()
    } else {
        String::new()
    }
}

/// Recognise what wrote to a card from its root layout.
pub fn camera_hint(root: &Path) -> Option<String> {
    let names: HashSet<String> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .take(200)
        .map(|e| e.file_name().to_string_lossy().to_ascii_uppercase())
        .collect();
    let has = |n: &str| names.contains(n);
    if has("PRIVATE") {
        let p = root.join("PRIVATE");
        if p.join("M4ROOT").exists() {
            return Some("Sony XAVC".into());
        }
        if p.join("AVCHD").exists() {
            return Some("AVCHD".into());
        }
        if p.join("XAVC").exists() {
            return Some("Sony XAVC".into());
        }
    }
    if has("XDROOT") {
        return Some("Sony XDCAM".into());
    }
    if has("CONTENTS") {
        let c = root.join("CONTENTS");
        if c.join("CLIPS001").exists() {
            return Some("Canon XF".into());
        }
        if c.join("VIDEO").exists() {
            return Some("Panasonic P2".into());
        }
    }
    if has("DCIM") {
        let sub: Vec<String> = std::fs::read_dir(root.join("DCIM"))
            .map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().to_ascii_uppercase()).collect())
            .unwrap_or_default();
        let any = |s: &str| sub.iter().any(|n| n.contains(s));
        let brand = if any("CANON") || any("EOS") {
            "Canon"
        } else if any("NIKON") || any("NCZ") || any("ND") && any("100") {
            "Nikon"
        } else if any("MSDCF") || any("SONY") {
            "Sony"
        } else if any("_FUJI") {
            "Fujifilm"
        } else if any("OLYMP") || any("OMSYS") {
            "OM System"
        } else if any("_PANA") || any("LUMIX") {
            "Panasonic"
        } else if any("GOPRO") {
            "GoPro"
        } else if any("MEDIA") && (has("MISC") || has("DJI")) {
            "DJI"
        } else if any("LEICA") {
            "Leica"
        } else if any("HASBL") || any("HASSELBLAD") {
            "Hasselblad"
        } else if any("RICOH") || any("PENTX") || any("_PENT") {
            "Pentax/Ricoh"
        } else if any("CAMERA0") {
            "Insta360"
        } else {
            "Camera"
        };
        return Some(brand.into());
    }
    if names.iter().any(|n| n.ends_with(".RDM") || n.ends_with(".RDC") || n.ends_with(".R3D")) {
        return Some("RED".into());
    }
    if names.iter().any(|n| n.ends_with(".BRAW")) || has("BLACKMAGIC") {
        return Some("Blackmagic".into());
    }
    if names.iter().any(|n| n.ends_with(".CRM")) {
        return Some("Canon Cinema RAW".into());
    }
    if has("ZOOM") || names.iter().any(|n| n.starts_with("ZOOM") && n.ends_with(".WAV")) {
        return Some("Zoom recorder".into());
    }
    if names.iter().any(|n| n.ends_with(".WAV") || n.ends_with(".BWF")) || has("SOUND_DEV") {
        return Some("Audio recorder".into());
    }
    if names.iter().any(|n| n.ends_with(".MOV") || n.ends_with(".MXF") || n.ends_with(".MP4")) {
        return Some("Video".into());
    }
    // ARRI / generic cinema: clip folders like A001C003_...
    if names.iter().any(|n| n.len() >= 8 && n.as_bytes()[0].is_ascii_alphabetic() && n[1..4].chars().all(|c| c.is_ascii_digit()) && &n[4..5] == "R") {
        return Some("Cinema".into());
    }
    None
}

fn space(path: &Path) -> (u64, u64) {
    (fs4::total_space(path).unwrap_or(0), fs4::available_space(path).unwrap_or(0))
}

pub fn list() -> Vec<Volume> {
    let mut out: Vec<Volume> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    let disks = sysinfo::Disks::new_with_refreshed_list().ok();
    for d in disks.iter().flat_map(|d| d.into_iter()) {
        let mount = d.mount_point().to_path_buf();
        let ms = mount.to_string_lossy().to_string();
        if !seen.insert(mount.clone()) {
            continue;
        }
        if skip_mount(&ms) {
            continue;
        }
        let fs = d.file_system().to_string_lossy().to_string();
        let mut name = d.name().to_string_lossy().to_string();
        if cfg!(not(windows)) || name.is_empty() {
            name = mount.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| ms.clone());
        }
        if ms == "/" {
            name = "Macintosh HD".into();
            if cfg!(target_os = "linux") {
                name = "File System".into();
            }
        }
        let network = is_network_fs(&fs);
        let removable = d.is_removable() || (cfg!(target_os = "macos") && ms.starts_with("/Volumes/") && !network && !is_internal_mac(&ms));
        let hint = if removable || cfg!(windows) { camera_hint(&mount) } else { None };
        let kind = if network {
            "network"
        } else if hint.is_some() && (removable || cfg!(windows)) {
            "camera"
        } else if removable {
            "removable"
        } else {
            "internal"
        };
        out.push(Volume {
            id: ms.clone(),
            name: if name.is_empty() { ms.clone() } else { name },
            mount: ms,
            total: d.total_space(),
            free: d.available_space(),
            fs,
            kind: kind.into(),
            hint,
            ejectable: removable || network,
            note: None,
        });
    }

    // Network shares sysinfo may not list.
    #[cfg(target_os = "macos")]
    if let Ok(rd) = std::fs::read_dir("/Volumes") {
        for e in rd.flatten() {
            let p = e.path();
            if seen.contains(&p) || !p.is_dir() {
                continue;
            }
            let fs = fs_type(&p);
            if !is_network_fs(&fs) {
                continue;
            }
            seen.insert(p.clone());
            let (total, free) = space(&p);
            out.push(Volume {
                id: p.to_string_lossy().into(),
                name: e.file_name().to_string_lossy().into(),
                mount: p.to_string_lossy().into(),
                total,
                free,
                fs,
                kind: "network".into(),
                hint: None,
                ejectable: true,
                note: None,
            });
        }
    }
    #[cfg(target_os = "linux")]
    if let Ok(m) = std::fs::read_to_string("/proc/self/mounts") {
        for line in m.lines() {
            let mut it = line.split_whitespace();
            let (Some(_), Some(mp), Some(fs)) = (it.next(), it.next(), it.next()) else { continue };
            if !is_network_fs(fs) {
                continue;
            }
            let p = PathBuf::from(mp.replace("\\040", " "));
            if !seen.insert(p.clone()) {
                continue;
            }
            let (total, free) = space(&p);
            out.push(Volume {
                id: p.to_string_lossy().into(),
                name: p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                mount: p.to_string_lossy().into(),
                total,
                free,
                fs: fs.into(),
                kind: "network".into(),
                hint: None,
                ejectable: true,
                note: None,
            });
        }
    }

    // Linux: phones and cameras that GNOME (gvfs) mounts as folders over MTP/PTP
    #[cfg(target_os = "linux")]
    {
        let gvfs = PathBuf::from(format!("/run/user/{}/gvfs", unsafe { libc::getuid() }));
        for e in std::fs::read_dir(&gvfs).into_iter().flatten().flatten() {
            let raw = e.file_name().to_string_lossy().to_string();
            let Some(host) = raw.strip_prefix("mtp:host=").or_else(|| raw.strip_prefix("gphoto2:host=")) else { continue };
            let p = e.path();
            if !seen.insert(p.clone()) {
                continue;
            }
            out.push(Volume {
                id: p.to_string_lossy().into(),
                name: host.replace(['_', '%'], " ").trim().to_string(),
                mount: p.to_string_lossy().into(),
                total: 0,
                free: 0,
                fs: if raw.starts_with("mtp") { "mtp".into() } else { "ptp".into() },
                kind: "camera".into(),
                hint: Some("Phone or camera".into()),
                ejectable: true,
                note: None,
            });
        }
    }

    // Phones and cameras connected over USB without a drive (MTP / PTP)
    for d in crate::devices::list() {
        let root = crate::devices::root_of(&d.id);
        out.push(Volume {
            id: root.clone(),
            name: d.name,
            mount: root,
            total: d.total,
            free: d.free,
            fs: "mtp".into(),
            kind: "camera".into(),
            hint: Some(d.product.unwrap_or_else(|| "Phone or camera".into())),
            ejectable: true,
            note: d.note,
        });
    }

    out.sort_by(|a, b| rank(&a.kind).cmp(&rank(&b.kind)).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

fn rank(k: &str) -> u8 {
    match k {
        "camera" => 0,
        "removable" => 1,
        "network" => 2,
        _ => 3,
    }
}

fn skip_mount(m: &str) -> bool {
    m.starts_with("/System/Volumes")
        || m.starts_with("/private/var")
        || m.starts_with("/Library/Developer")
        || m.starts_with("/boot")
        || m.starts_with("/snap/")
        || m.starts_with("/var/")
        || m.starts_with("/run/user") && !m.contains("gvfs")
        || m.starts_with("/dev")
        || m.starts_with("/proc")
        || m.starts_with("/sys")
        || m.contains("/.timemachine")
        || m.contains("com.apple.TimeMachine")
}

#[cfg(target_os = "macos")]
fn is_internal_mac(_m: &str) -> bool {
    false
}
#[cfg(not(target_os = "macos"))]
#[allow(dead_code)]
fn is_internal_mac(_m: &str) -> bool {
    false
}

pub fn eject(mount: &str) -> Result<(), String> {
    use std::process::Command;
    if let Some((id, _)) = crate::devices::split(mount) {
        return crate::devices::eject(id);
    }
    let status = if cfg!(target_os = "macos") {
        Command::new("/usr/sbin/diskutil").args(["eject", mount]).output()
    } else if cfg!(target_os = "linux") {
        Command::new("gio").args(["mount", "-e", mount]).output().or_else(|_| Command::new("umount").arg(mount).output())
    } else {
        let drive = mount.trim_end_matches('\\');
        Command::new("powershell")
            .args(["-NoProfile", "-Command", &format!("(New-Object -comObject Shell.Application).Namespace(17).ParseName('{drive}').InvokeVerb('Eject')")])
            .output()
    };
    match status {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_string().chars().take(300).collect()),
        Err(e) => Err(e.to_string()),
    }
}

/// Mount a network share (smb://, nfs://, afp://) using the platform's own UI/keychain.
pub fn connect_server(url: &str) -> Result<(), String> {
    use std::process::Command;
    if !(url.starts_with("smb://") || url.starts_with("nfs://") || url.starts_with("afp://") || url.starts_with("sftp://") || url.starts_with("\\\\")) {
        return Err("Use an address like smb://server/share".into());
    }
    let r = if cfg!(target_os = "macos") {
        Command::new("/usr/bin/open").arg(url).status()
    } else if cfg!(target_os = "linux") {
        Command::new("gio").args(["mount", url]).status()
    } else {
        Command::new("explorer").arg(url.replace("smb://", "\\\\").replace('/', "\\")).status()
    };
    r.map(|_| ()).map_err(|e| e.to_string())
}
