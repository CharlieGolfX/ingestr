//! Scan of a card/folder into media entries with sidecars attached.
//!
//! Camera cards are scanned recursively in one go. Everything else (system drives, big
//! external disks, shares, folders) is listed one folder at a time so opening a drive with
//! millions of files stays cheap.

use crate::history;
use crate::media::{self, Kind};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize)]
pub struct FileEntry {
    pub path: String,
    /// path relative to the scan root, '/'-separated
    pub rel: String,
    pub name: String,
    pub ext: String,
    pub size: u64,
    /// modification time, ms since epoch (cameras set it to capture time)
    pub mtime: i64,
    pub kind: Kind,
    pub ingested: bool,
    /// verified copies known from the ingest history that are still there (or on a drive
    /// that isn't connected): what "safe to format" counts
    pub copies: u32,
    /// sidecar files (absolute paths) that travel with this file
    pub sidecars: Vec<String>,
    pub sidecar_bytes: u64,
    /// RAW+JPEG pair partner name, if any
    pub pair: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Folder {
    pub rel: String,
    pub name: String,
    pub depth: usize,
    pub media: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanResult {
    pub root: String,
    /// folder that was listed, relative to `root` ('' = root)
    pub rel: String,
    /// true: `files`/`folders` cover the whole tree; false: only the direct contents of `rel`
    pub recursive: bool,
    pub files: Vec<FileEntry>,
    pub folders: Vec<Folder>,
    pub millis: u64,
}

pub fn scan(root: &str, rel: &str, recursive: bool) -> Result<ScanResult, String> {
    let t0 = std::time::Instant::now();
    let rootp = Path::new(root);
    let rel = rel.trim_matches('/');
    if rel.split('/').any(|c| c == "..") {
        return Err(format!("invalid folder {rel}"));
    }
    let hist = history::get();
    let mut all: Vec<FileEntry> = Vec::new();
    let mut subdirs: Vec<Folder> = Vec::new();

    // A phone or camera connected over USB: listed whole, like a card.
    if crate::devices::is_device_path(root) {
        let (id, _) = crate::devices::split(root).ok_or("invalid device")?;
        let root = crate::devices::root_of(id);
        for f in crate::devices::files(id)?.iter() {
            if !rel.is_empty() && !f.rel.starts_with(&format!("{rel}/")) {
                continue;
            }
            let name = f.rel.rsplit('/').next().unwrap_or("").to_string();
            if name.starts_with('.') || f.rel.split('/').any(|c| media::is_junk(c) || c.starts_with('.')) {
                continue;
            }
            let path = format!("{root}/{}", f.rel);
            let parent = parent_rel(&f.rel);
            let ext = media::ext_of(&name);
            let kind = kind_for(&ext, parent.rsplit('/').next().unwrap_or(""));
            let known = hist.lookup(Path::new(&path), &name, f.size, f.mtime / 1000);
            all.push(FileEntry {
                ingested: known.is_some(),
                copies: known.map(|c| history::safe_copies(&c, f.size)).unwrap_or(0),
                path,
                rel: f.rel.clone(),
                name,
                ext,
                size: f.size,
                mtime: f.mtime,
                kind,
                sidecars: vec![],
                sidecar_bytes: 0,
                pair: None,
            });
        }
        return Ok(finish(root, rel.to_string(), true, all, subdirs, t0));
    }

    let dir = if rel.is_empty() { rootp.to_path_buf() } else { rootp.join(rel) };
    if !dir.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }

    let walker = walkdir::WalkDir::new(&dir).follow_links(false).max_depth(if recursive { 16 } else { 1 });
    let mut it = walker.into_iter();
    while let Some(e) = it.next() {
        let Ok(e) = e else { continue };
        let name = e.file_name().to_string_lossy().to_string();
        if e.depth() > 0 && (media::is_junk(&name) || (name.starts_with('.') && e.file_type().is_dir())) {
            if e.file_type().is_dir() {
                it.skip_current_dir();
            }
            continue;
        }
        if !recursive && e.depth() == 1 && e.file_type().is_dir() {
            let r = e.path().strip_prefix(rootp).unwrap_or(e.path()).to_string_lossy().replace('\\', "/");
            subdirs.push(Folder { rel: r, name, depth: 1, media: 0, bytes: 0 });
            continue;
        }
        if !e.file_type().is_file() || name.starts_with('.') {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        let ext = media::ext_of(&name);
        let parent = e.path().parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let kind = kind_for(&ext, &parent);
        let mtime = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
        let rel = e.path().strip_prefix(rootp).unwrap_or(e.path()).to_string_lossy().replace('\\', "/");
        let known = hist.lookup(e.path(), &name, md.len(), mtime / 1000);
        let ingested = known.is_some();
        let copies = known.map(|c| history::safe_copies(&c, md.len())).unwrap_or(0);
        all.push(FileEntry {
            path: e.path().to_string_lossy().to_string(),
            rel,
            name,
            ext,
            size: md.len(),
            mtime,
            kind,
            ingested,
            copies,
            sidecars: vec![],
            sidecar_bytes: 0,
            pair: None,
        });
    }

    Ok(finish(root.to_string(), rel.to_string(), recursive, all, subdirs, t0))
}

/// Media kind of a file, given the name of the folder it's in.
fn kind_for(ext: &str, parent: &str) -> Kind {
    let kind = media::classify(ext);
    // Clip thumbnails the camera keeps for its own playback (Sony XAVC/XDCAM "THMBNL",
    // some models "THMNL") travel with their clip instead of showing up as photos.
    if kind == Kind::Photo && (parent.eq_ignore_ascii_case("THMBNL") || parent.eq_ignore_ascii_case("THMNL")) {
        return Kind::Sidecar;
    }
    kind
}

/// Sidecars, RAW+JPEG pairs, sorting and the folder tree.
fn finish(root: String, rel: String, recursive: bool, mut all: Vec<FileEntry>, mut subdirs: Vec<Folder>, t0: std::time::Instant) -> ScanResult {
    // Attach sidecars to primaries: same dir + same stem, or Sony "C0001M01.XML" style.
    let mut by_key: HashMap<(String, String), usize> = HashMap::new();
    for (i, f) in all.iter().enumerate() {
        if matches!(f.kind, Kind::Raw | Kind::Photo | Kind::Video | Kind::Audio) {
            by_key.entry((parent_rel(&f.rel), media::stem_of(&f.name).to_ascii_uppercase())).or_insert(i);
        }
    }
    let mut attach: Vec<(usize, usize)> = Vec::new();
    for (i, f) in all.iter().enumerate() {
        if f.kind != Kind::Sidecar {
            continue;
        }
        let dir = parent_rel(&f.rel);
        let stem = media::stem_of(&f.name).to_ascii_uppercase();
        let mut target = by_key.get(&(dir.clone(), stem.clone())).copied();
        if target.is_none() {
            // DSC0001.ARW.xmp
            target = by_key.get(&(dir.clone(), media::stem_of(&stem).to_string())).copied();
        }
        if target.is_none() && stem.len() > 3 && (stem.ends_with("M01") || stem.ends_with("T01")) {
            let base = &stem[..stem.len() - 3];
            target = by_key.get(&(dir.clone(), base.to_string())).copied();
            if target.is_none() {
                // Sony thumbnails live in a sibling THMBNL folder (…/M4ROOT/THMBNL/C0001T01.JPG)
                let sib = Path::new(&dir).parent().map(|p| p.join("CLIP").to_string_lossy().replace('\\', "/")).unwrap_or_default();
                target = by_key.get(&(sib, base.to_string())).copied();
            }
        }
        if target.is_none() && f.ext == "lrv" {
            // GoPro: GL010123.LRV -> GX010123.MP4 / GH010123.MP4
            for p in ["GX", "GH"] {
                if stem.len() > 2 {
                    if let Some(t) = by_key.get(&(dir.clone(), format!("{p}{}", &stem[2..]))) {
                        target = Some(*t);
                        break;
                    }
                }
            }
        }
        if let Some(t) = target {
            attach.push((t, i));
        }
    }
    let mut is_sidecar = vec![false; all.len()];
    for (t, i) in attach {
        let (p, s) = (all[i].path.clone(), all[i].size);
        all[t].sidecars.push(p);
        all[t].sidecar_bytes += s;
        is_sidecar[i] = true;
    }

    // RAW+JPEG pairs
    let mut stems: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (i, f) in all.iter().enumerate() {
        if matches!(f.kind, Kind::Raw | Kind::Photo) {
            stems.entry((parent_rel(&f.rel), media::stem_of(&f.name).to_ascii_uppercase())).or_default().push(i);
        }
    }
    for v in stems.values() {
        if v.len() == 2 {
            let (a, b) = (v[0], v[1]);
            if all[a].kind != all[b].kind {
                all[a].pair = Some(all[b].name.clone());
                all[b].pair = Some(all[a].name.clone());
            }
        }
    }

    let mut files: Vec<FileEntry> = all.into_iter().zip(is_sidecar).filter(|(_, s)| !s).map(|(f, _)| f).collect();
    files.sort_by(|a, b| a.rel.to_ascii_lowercase().cmp(&b.rel.to_ascii_lowercase()));

    if !recursive {
        subdirs.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        return ScanResult { root, rel, recursive, files, folders: subdirs, millis: t0.elapsed().as_millis() as u64 };
    }

    // Folder tree with media counts
    let mut fmap: HashMap<String, (usize, u64)> = HashMap::new();
    for f in &files {
        if !matches!(f.kind, Kind::Raw | Kind::Photo | Kind::Video | Kind::Audio) {
            continue;
        }
        let mut d = parent_rel(&f.rel);
        loop {
            let e = fmap.entry(d.clone()).or_default();
            e.0 += 1;
            e.1 += f.size;
            if d.is_empty() {
                break;
            }
            d = match d.rfind('/') {
                Some(i) => d[..i].to_string(),
                None => String::new(),
            };
        }
    }
    let mut folders: Vec<Folder> = fmap
        .into_iter()
        .map(|(rel, (media, bytes))| Folder {
            name: rel.rsplit('/').next().unwrap_or("").to_string(),
            depth: if rel.is_empty() { 0 } else { rel.matches('/').count() + 1 },
            rel,
            media,
            bytes,
        })
        .collect();
    folders.sort_by(|a, b| a.rel.to_ascii_lowercase().cmp(&b.rel.to_ascii_lowercase()));

    ScanResult { root, rel, recursive, files, folders, millis: t0.elapsed().as_millis() as u64 }
}

fn parent_rel(rel: &str) -> String {
    match rel.rfind('/') {
        Some(i) => rel[..i].to_string(),
        None => String::new(),
    }
}
