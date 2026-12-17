//! Reading source files, whether they are on a card or drive (a real path) or on a connected
//! phone/camera (`mtp://…`, see [`crate::devices`]). Everything that reads from a source to
//! scan, fingerprint, rate or copy goes through here.

use crate::devices;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::SystemTime;

pub fn is_device(path: &str) -> bool {
    devices::is_device_path(path)
}

/// Size and modification time.
pub fn meta(path: &str) -> Option<(u64, SystemTime)> {
    if is_device(path) {
        let f = devices::stat(path)?;
        return Some((f.size, devices::mtime_of(&f)));
    }
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)))
}

/// The source isn't there any more (card pulled out, device unplugged): retrying won't help.
pub fn gone(path: &str) -> bool {
    match devices::split(path) {
        Some((id, _)) => !devices::list().iter().any(|d| d.id == id),
        None => !Path::new(path).exists(),
    }
}

/// Up to `len` bytes from `offset` (fewer at the end of the file).
pub fn read_at(path: &str, offset: u64, len: usize) -> Option<Vec<u8>> {
    if is_device(path) {
        return devices::read_at(path, offset, len).ok();
    }
    let mut f = File::open(path).ok()?;
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = Vec::with_capacity(len);
    f.take(len as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// A sequential reader and the file's size.
pub enum Reader {
    File(File),
    Device(devices::Reader),
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Reader::File(f) => f.read(buf),
            Reader::Device(d) => d.read(buf),
        }
    }
}

pub fn open(path: &str) -> io::Result<(Reader, u64)> {
    if is_device(path) {
        let (r, n) = devices::Reader::open(path)?;
        return Ok((Reader::Device(r), n));
    }
    let f = File::open(Path::new(path))?;
    let n = f.metadata()?.len();
    Ok((Reader::File(f), n))
}

/// File name of a source path ('/'-separated for devices).
pub fn file_name(path: &str) -> String {
    if is_device(path) {
        return path.rsplit('/').next().unwrap_or("").to_string();
    }
    Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// Files in the same folder as `path` (names only); for finding sidecars.
pub fn siblings(path: &str) -> Vec<String> {
    if is_device(path) {
        let Some((id, rel)) = devices::split(path) else { return vec![] };
        let dir = rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let Ok(files) = devices::files_cached(id) else { return vec![] };
        return files
            .iter()
            .filter(|f| f.rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("") == dir)
            .map(|f| f.rel.rsplit('/').next().unwrap_or("").to_string())
            .collect();
    }
    let Some(dir) = Path::new(path).parent() else { return vec![] };
    std::fs::read_dir(dir).map(|it| it.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default()
}

/// Path of a file next to `path` with another name.
pub fn sibling(path: &str, name: &str) -> String {
    if is_device(path) {
        return match path.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{name}"),
            None => name.to_string(),
        };
    }
    Path::new(path).with_file_name(name).to_string_lossy().to_string()
}
