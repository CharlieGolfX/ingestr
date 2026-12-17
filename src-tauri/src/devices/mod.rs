//! Phones and cameras connected over USB that don't mount as a drive (MTP / PTP): Android
//! phones in "File transfer" or "PTP" mode, iPhones, and cameras set to MTP/PTP USB mode.
//!
//! A device shows up as a source like a card. Its files get virtual paths
//! `mtp://<device id>/<path on the device>`, which the scanner, thumbnails, previews, ratings,
//! history and the copy engine all understand (through [`crate::source`]), so browsing and
//! ingesting work the same way as from a card.
//!
//! Backends:
//! - macOS: ImageCaptureCore (the framework Image Capture and Photos use), see `mac.rs`
//! - Linux: GNOME/KDE mount MTP devices as folders (gvfs/kio-fuse); those are listed as volumes
//!   by `volumes.rs` and need nothing from here
//! - a folder pretending to be a device, for tests and for trying the UI without a phone
//!   (`INGESTR_FAKE_DEVICE="Name=/path/to/folder"`)

#[cfg(target_os = "macos")]
pub mod mac;

use parking_lot::{Mutex, RwLock};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const SCHEME: &str = "mtp://";

/// A connected device.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Device {
    /// path-safe id, unique while connected
    pub id: String,
    pub name: String,
    /// e.g. "iPhone", "Android phone", "Camera"
    pub product: Option<String>,
    pub ejectable: bool,
    /// capacity of its storage if the device tells (0 = unknown)
    pub total: u64,
    pub free: u64,
    /// shown with the device, e.g. that iCloud keeps most originals off the phone
    pub note: Option<String>,
}

/// A file on a device.
#[derive(Debug, Clone, PartialEq)]
pub struct DevFile {
    /// '/'-separated path on the device
    pub rel: String,
    pub size: u64,
    /// modification (capture) time, ms since epoch
    pub mtime: i64,
}

/// What a device backend provides. Calls may block (the scan waits for the device to list its
/// contents); they are made from worker threads, never the UI thread.
pub trait Backend: Send + Sync {
    fn devices(&self) -> Vec<Device>;
    fn files(&self, id: &str) -> Result<Vec<DevFile>, String>;
    fn read(&self, id: &str, rel: &str, offset: u64, len: usize) -> Result<Vec<u8>, String>;
    /// A small preview the device makes itself (JPEG), if it can.
    fn thumbnail(&self, id: &str, rel: &str) -> Option<Vec<u8>>;
    /// Eject the device's media, or let go of the device so other apps can use it.
    fn eject(&self, id: &str) -> Result<(), String>;
}

fn backends() -> &'static RwLock<Vec<Arc<dyn Backend>>> {
    static B: OnceLock<RwLock<Vec<Arc<dyn Backend>>>> = OnceLock::new();
    B.get_or_init(|| {
        let mut v: Vec<Arc<dyn Backend>> = Vec::new();
        if let Ok(spec) = std::env::var("INGESTR_FAKE_DEVICE") {
            if let Some((name, dir)) = spec.split_once('=') {
                v.push(Arc::new(FolderDevice::new(name, Path::new(dir))));
            }
        }
        RwLock::new(v)
    })
}

/// Add a backend (the platform's, or a folder device in tests).
pub fn register(b: Arc<dyn Backend>) {
    backends().write().push(b);
}

/// Remove every folder device (tests).
pub fn unregister_all() {
    backends().write().clear();
    catalogs().lock().clear();
}

pub fn is_device_path(p: &str) -> bool {
    p.starts_with(SCHEME)
}

pub fn root_of(id: &str) -> String {
    format!("{SCHEME}{id}")
}

/// `mtp://id/a/b.jpg` -> ("id", "a/b.jpg")
pub fn split(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix(SCHEME)?;
    Some(match rest.split_once('/') {
        Some((id, rel)) => (id, rel.trim_matches('/')),
        None => (rest, ""),
    })
}

/// Every connected device, from all backends.
pub fn list() -> Vec<Device> {
    let bs: Vec<Arc<dyn Backend>> = backends().read().clone();
    bs.iter().flat_map(|b| b.devices()).collect()
}

fn backend_for(id: &str) -> Option<Arc<dyn Backend>> {
    let bs: Vec<Arc<dyn Backend>> = backends().read().clone();
    bs.into_iter().find(|b| b.devices().iter().any(|d| d.id == id))
}

// ------------------------------------------------------------------ file catalog

struct Catalog {
    at: Instant,
    files: Arc<Vec<DevFile>>,
    by_rel: Arc<HashMap<String, usize>>,
}

fn catalogs() -> &'static Mutex<HashMap<String, Catalog>> {
    static C: OnceLock<Mutex<HashMap<String, Catalog>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// How long a listing is trusted for file lookups (a rescan always lists again).
const CATALOG_TTL: Duration = Duration::from_secs(600);

/// List the files on a device (fresh).
pub fn files(id: &str) -> Result<Arc<Vec<DevFile>>, String> {
    let b = backend_for(id).ok_or_else(|| "The device was disconnected.".to_string())?;
    let mut v = b.files(id)?;
    v.sort_by(|a, b| a.rel.cmp(&b.rel));
    v.dedup_by(|a, b| a.rel == b.rel); // one entry per path, whatever the device reports
    let files = Arc::new(v);
    let by_rel = Arc::new(files.iter().enumerate().map(|(i, f)| (f.rel.clone(), i)).collect());
    catalogs().lock().insert(id.to_string(), Catalog { at: Instant::now(), files: files.clone(), by_rel });
    Ok(files)
}

/// The last listing of a device if it's recent, otherwise a fresh one.
pub fn files_cached(id: &str) -> Result<Arc<Vec<DevFile>>, String> {
    if let Some(c) = catalogs().lock().get(id).filter(|c| c.at.elapsed() < CATALOG_TTL) {
        return Ok(c.files.clone());
    }
    files(id)
}

/// Size and time of a file on a device, from the last listing (listing again if it's old).
pub fn stat(path: &str) -> Option<DevFile> {
    let (id, rel) = split(path)?;
    let lookup = |c: &Catalog| c.by_rel.get(rel).map(|&i| c.files[i].clone());
    {
        let cats = catalogs().lock();
        if let Some(c) = cats.get(id).filter(|c| c.at.elapsed() < CATALOG_TTL) {
            return lookup(c);
        }
    }
    files(id).ok()?;
    catalogs().lock().get(id).and_then(lookup)
}

pub fn mtime_of(f: &DevFile) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(f.mtime.max(0) as u64)
}

/// Read part of a file on a device.
pub fn read_at(path: &str, offset: u64, len: usize) -> Result<Vec<u8>, String> {
    let (id, rel) = split(path).ok_or("not a device path")?;
    let b = backend_for(id).ok_or("The device was disconnected.")?;
    b.read(id, rel, offset, len)
}

pub fn thumbnail(path: &str) -> Option<Vec<u8>> {
    let (id, rel) = split(path)?;
    backend_for(id)?.thumbnail(id, rel)
}

pub fn eject(id: &str) -> Result<(), String> {
    let r = backend_for(id).ok_or("The device was disconnected.")?.eject(id);
    catalogs().lock().remove(id);
    r
}

// ------------------------------------------------------------------ streaming reads

/// Chunk size for reads from a device: large, since every request has a round trip.
pub const READ_CHUNK: usize = 8 * 1024 * 1024;

/// Sequential reader for a file on a device. The next chunk is fetched while the current one
/// is being written, so the USB link stays busy.
pub struct Reader {
    rx: mpsc::Receiver<Result<Vec<u8>, String>>,
    buf: Vec<u8>,
    pos: usize,
    done: bool,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl Reader {
    pub fn open(path: &str) -> io::Result<(Reader, u64)> {
        let f = stat(path).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{path} is no longer on the device")))?;
        let size = f.size;
        let (tx, rx) = mpsc::sync_channel::<Result<Vec<u8>, String>>(2);
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (p, st) = (path.to_string(), stop.clone());
        std::thread::Builder::new()
            .name("device-read".into())
            .spawn(move || {
                let mut off = 0u64;
                while off < size && !st.load(std::sync::atomic::Ordering::Relaxed) {
                    let len = (size - off).min(READ_CHUNK as u64) as usize;
                    // a read that fails is tried again once (USB links hiccup), unless the device is gone
                    let r = read_at(&p, off, len).or_else(|e| {
                        if crate::source::gone(&p) {
                            return Err(e);
                        }
                        std::thread::sleep(Duration::from_millis(500));
                        read_at(&p, off, len)
                    });
                    let r = match r {
                        Ok(b) if b.is_empty() => Err(format!("the device returned no data at {off} of {size} bytes")),
                        r => r,
                    };
                    let failed = r.is_err();
                    if let Ok(b) = &r {
                        off += b.len() as u64;
                    }
                    if tx.send(r).is_err() || failed {
                        break;
                    }
                }
            })
            .map_err(io::Error::other)?;
        Ok((Reader { rx, buf: Vec::new(), pos: 0, done: size == 0, stop }, size))
    }
}

impl Read for Reader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.buf.len() {
            if self.done {
                return Ok(0);
            }
            match self.rx.recv() {
                Ok(Ok(b)) => {
                    self.buf = b;
                    self.pos = 0;
                }
                Ok(Err(e)) => return Err(io::Error::other(e)),
                Err(_) => {
                    self.done = true;
                    return Ok(0);
                }
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

// ------------------------------------------------------------------ local copies

/// Folder where files from devices are copied for viewing (previews, playback, metadata).
static MATERIALIZE_DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn init(cache_dir: PathBuf) {
    let _ = MATERIALIZE_DIR.set(cache_dir.join("devices"));
}

/// A local copy of a file on a device, for things that need a real file (the large preview,
/// video playback, ffprobe). Kept in the preview cache, so it counts towards its size limit.
pub fn local_copy(path: &str) -> Result<PathBuf, String> {
    if !is_device_path(path) {
        return Ok(PathBuf::from(path));
    }
    let f = stat(path).ok_or("The file is no longer on the device.")?;
    let dir = MATERIALIZE_DIR.get().cloned().unwrap_or_else(|| std::env::temp_dir().join("ingestr-devices"));
    let name = Path::new(&f.rel).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let key = xxhash_rust::xxh3::xxh3_64(format!("{path}|{}|{}", f.size, f.mtime).as_bytes());
    let out = dir.join(format!("{key:016x}")).join(&name);
    if std::fs::metadata(&out).map(|m| m.len() == f.size).unwrap_or(false) {
        crate::cache::touch(&out);
        return Ok(out);
    }
    std::fs::create_dir_all(out.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = out.with_extension("part");
    let (mut r, _) = Reader::open(path).map_err(|e| e.to_string())?;
    let mut w = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let copied = io::copy(&mut r, &mut w).map_err(|e| e.to_string());
    drop(w);
    match copied {
        Ok(n) if n == f.size => {
            let _ = filetime_set(&tmp, mtime_of(&f));
            std::fs::rename(&tmp, &out).map_err(|e| e.to_string())?;
            Ok(out)
        }
        Ok(n) => {
            let _ = std::fs::remove_file(&tmp);
            Err(format!("only {n} of {} bytes came from the device", f.size))
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn filetime_set(p: &Path, t: SystemTime) -> io::Result<()> {
    std::fs::File::options().write(true).open(p)?.set_modified(t)
}

// ------------------------------------------------------------------ folder device

/// A folder that behaves like a connected device: for tests, and to try device sources
/// without a phone. Reads go through the same paths as a real device.
pub struct FolderDevice {
    pub id: String,
    name: String,
    dir: PathBuf,
}

impl FolderDevice {
    pub fn new(name: &str, dir: &Path) -> FolderDevice {
        let id = format!("folder-{:08x}", xxhash_rust::xxh3::xxh3_64(dir.to_string_lossy().as_bytes()) as u32);
        FolderDevice { id, name: name.to_string(), dir: dir.to_path_buf() }
    }
    fn file(&self, rel: &str) -> Result<PathBuf, String> {
        if rel.split('/').any(|c| c == "..") {
            return Err("invalid path".into());
        }
        Ok(self.dir.join(rel))
    }
}

impl Backend for FolderDevice {
    fn devices(&self) -> Vec<Device> {
        if !self.dir.is_dir() {
            return vec![];
        }
        vec![Device { id: self.id.clone(), name: self.name.clone(), product: Some("Test device".into()), ejectable: false, total: 0, free: 0, note: None }]
    }
    fn files(&self, id: &str) -> Result<Vec<DevFile>, String> {
        if id != self.id {
            return Err("unknown device".into());
        }
        let mut out = Vec::new();
        for e in walkdir::WalkDir::new(&self.dir).into_iter().flatten() {
            if !e.file_type().is_file() {
                continue;
            }
            let Ok(md) = e.metadata() else { continue };
            let rel = e.path().strip_prefix(&self.dir).unwrap_or(e.path()).to_string_lossy().replace('\\', "/");
            let mtime = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
            out.push(DevFile { rel, size: md.len(), mtime });
        }
        Ok(out)
    }
    fn read(&self, _id: &str, rel: &str, offset: u64, len: usize) -> Result<Vec<u8>, String> {
        use std::io::{Seek, SeekFrom};
        let mut f = std::fs::File::open(self.file(rel)?).map_err(|e| e.to_string())?;
        f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
        let mut buf = Vec::with_capacity(len);
        f.take(len as u64).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        Ok(buf)
    }
    fn thumbnail(&self, _id: &str, _rel: &str) -> Option<Vec<u8>> {
        None // like a device without thumbnails: the app makes its own
    }
    fn eject(&self, _id: &str) -> Result<(), String> {
        Ok(())
    }
}
