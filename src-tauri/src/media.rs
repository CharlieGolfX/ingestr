//! File classification: which extensions are camera media, and what kind.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Raw,
    Photo,
    Video,
    Audio,
    Sidecar,
    Other,
}

/// Still-image RAW formats (embedded JPEG previews are extracted from these).
pub const RAW_EXT: &[&str] = &[
    "3fr", "ari", "arw", "bay", "cr2", "cr3", "crw", "dcr", "dng", "erf", "fff", "gpr", "iiq",
    "k25", "kdc", "mef", "mos", "mrw", "nef", "nrw", "orf", "ori", "pef", "ptx", "raf", "raw",
    "rw2", "rwl", "sr2", "srf", "srw", "x3f",
];

pub const PHOTO_EXT: &[&str] = &[
    "jpg", "jpeg", "jpe", "heic", "heif", "hif", "avif", "png", "tif", "tiff", "webp", "gif",
    "bmp", "jxl", "insp",
];

/// Video formats produced by cameras, drones, action cams, cinema cameras.
pub const VIDEO_EXT: &[&str] = &[
    "mp4", "mov", "m4v", "mxf", "mts", "m2ts", "m2t", "avi", "mkv", "mpg", "mpeg", "3gp", "wmv",
    "webm", "lrv", "insv", "360", "braw", "r3d", "crm", "mlv", "vrw", "dv", "hevc", "h264", "ts",
];

pub const AUDIO_EXT: &[&str] = &[
    "wav", "bwf", "rf64", "w64", "mp3", "m4a", "aac", "aif", "aiff", "flac", "ogg", "opus", "wma",
    "caf",
];

/// Files that belong to a media file (same stem) and should travel with it.
pub const SIDECAR_EXT: &[&str] = &[
    "xmp", "thm", "xml", "srt", "lrf", "bim", "cpi", "mpl", "ppn", "rmd", "rtc", "sav", "dat",
    "pp3", "dop", "cos", "cif", "glv", "aae", "ixml", "lrv_meta", "sidecar",
];

pub fn ext_of(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i + 1 < name.len() => name[i + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

pub fn stem_of(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    }
}

pub fn classify(ext: &str) -> Kind {
    if RAW_EXT.contains(&ext) {
        Kind::Raw
    } else if VIDEO_EXT.contains(&ext) {
        // GoPro low-res proxies are sidecars of their MP4.
        if ext == "lrv" {
            Kind::Sidecar
        } else {
            Kind::Video
        }
    } else if PHOTO_EXT.contains(&ext) {
        Kind::Photo
    } else if AUDIO_EXT.contains(&ext) {
        Kind::Audio
    } else if SIDECAR_EXT.contains(&ext) {
        Kind::Sidecar
    } else {
        Kind::Other
    }
}

/// Names never worth showing or copying (OS litter on cards).
pub fn is_junk(name: &str) -> bool {
    name.starts_with("._")
        || matches!(
            name,
            ".DS_Store"
                | ".Spotlight-V100"
                | ".fseventsd"
                | ".Trashes"
                | ".TemporaryItems"
                | "System Volume Information"
                | "$RECYCLE.BIN"
                | ".DocumentRevisions-V100"
                | "Thumbs.db"
                | "desktop.ini"
        )
}

/// Formats the webview (WebKit/WebView2/WebKitGTK) can play directly.
pub fn video_direct_playable(ext: &str) -> bool {
    matches!(ext, "mp4" | "mov" | "m4v")
}
