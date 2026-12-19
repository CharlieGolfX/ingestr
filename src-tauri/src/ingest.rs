//! The ingest engine.
//!
//! Per file:   source ──read once──► [hasher] ──┐
//!                         │                    ├─► results
//!                         ├──► [writer dest 1] ─► verifier 1 (re-read, uncached, hash compare)
//!                         └──► [writer dest 2] ─► verifier 2
//!
//! * The card is read exactly once regardless of the number of destinations.
//! * Reading, hashing and each destination write run concurrently (bounded queues,
//!   recycled 8 MiB buffers), so throughput = slowest device, not the sum.
//! * Verification of file N overlaps copying of file N+1.
//! * Files are written as hidden `.name.ingestrpart` and only renamed into place after
//!   they verify, so a destination never contains a partial or corrupt file.
//! * Network hiccups are retried with backoff; one failing destination never stops
//!   the others.

use crate::hashing::Hasher;
use crate::history;
use crate::mhl;
use crate::journal;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
/// Event sink: (event name, payload). The app forwards to the webview; tools/tests print.
pub type Emit = Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>;

fn send<T: Serialize>(e: &Emit, name: &str, v: T) {
    if let Ok(j) = serde_json::to_value(v) {
        e(name, j);
    }
}

const CHUNK: usize = 8 * 1024 * 1024;
const QUEUE_DEPTH: usize = 6;
const RETRIES: usize = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestFile {
    pub src: String,
    /// destination path relative to each destination root, '/'-separated
    pub rel: String,
    #[serde(default = "yes")]
    pub record: bool,
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestRequest {
    pub job_id: String,
    pub label: String,
    /// source folder/card the files come from (shown when offering to resume)
    #[serde(default)]
    pub source_root: String,
    pub files: Vec<IngestFile>,
    pub destinations: Vec<String>,
    /// "none" | "size" | "hash"
    pub verify: String,
    /// "xxh64" | "xxh3" | "md5" | "sha1"
    pub hash: String,
    pub parallel: usize,
    pub skip_existing: bool,
    /// with skip_existing: read files already at the destination and compare them with the
    /// source by checksum instead of trusting size + date (finds silent damage; slower)
    #[serde(default)]
    pub check_existing: bool,
    pub mhl: bool,
    /// "asc" (ASC MHL v2) | "classic" (MHL v1.1) | "both"
    #[serde(default = "default_mhl_format")]
    pub mhl_format: String,
    /// folder (relative to each destination) where reports are written
    pub report_rel: String,
    /// XMP sidecars carrying ratings, created next to RAW files at each destination
    #[serde(default)]
    pub xmp: Vec<XmpRating>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct XmpRating {
    /// path of the .xmp relative to each destination root
    pub rel: String,
    /// 0-5 stars, -1 = rejected
    pub rating: i32,
    pub label: Option<String>,
}

/// Minimal XMP packet with xmp:Rating (and xmp:Label), as Lightroom, Bridge and Capture One read.
pub fn xmp_packet(x: &XmpRating) -> String {
    let label = x.label.as_deref().map(|l| format!(" xmp:Label=\"{}\"", l.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;"))).unwrap_or_default();
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Ingestr {}\">\n <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  <rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmp:Rating=\"{}\"{label}/>\n </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>\n",
        env!("CARGO_PKG_VERSION"),
        x.rating.clamp(-1, 5)
    )
}

/// Write the ratings into XMP sidecars next to the files at each destination. A sidecar that
/// is already there (copied from the card, or from an earlier ingest) keeps everything it says
/// except xmp:Rating / xmp:Label; its report row is updated so the MHL matches what's on disk.
fn write_rating_sidecars(req: &IngestRequest, report: &Mutex<Vec<ReportRow>>) {
    for (di, root) in req.destinations.iter().enumerate() {
        for x in &req.xmp {
            let p = join_rel(root, &x.rel);
            if !p.parent().is_some_and(|d| d.is_dir()) {
                continue;
            }
            if p.exists() {
                let Ok(doc) = std::fs::read_to_string(&p) else { continue };
                let Some(new) = crate::ratings::merge_xmp(&doc, x.rating, x.label.as_deref()) else { continue };
                if std::fs::write(&p, new).is_err() {
                    continue;
                }
                if let Some(row) = report.lock().iter_mut().find(|r| r.dest_root == di && r.path == p) {
                    if let Ok(md) = std::fs::metadata(&p) {
                        row.size = md.len();
                    }
                    if let Ok(h) = crate::hashing::hash_file(&p, &req.hash, |_| true) {
                        row.hash = h;
                    }
                }
            } else if x.rating != 0 || x.label.is_some() {
                let _ = std::fs::write(&p, xmp_packet(x));
            }
        }
    }
}

fn default_mhl_format() -> String {
    "asc".into()
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Progress {
    pub job_id: String,
    pub copied: u64,
    pub verified: u64,
    pub total: u64,
    pub verify_total: u64,
    pub files_done: usize,
    pub files_total: usize,
    pub failed: usize,
    pub skipped: usize,
    pub speed: f64,
    pub eta: f64,
    pub current: Vec<String>,
    pub paused: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileEvent {
    pub job_id: String,
    pub index: usize,
    pub src: String,
    /// "done" | "skipped" | "failed"
    pub status: String,
    pub hash: String,
    pub error: Option<String>,
    pub dests: Vec<String>,
    /// things the user should know that aren't failures: a damaged earlier copy that was
    /// replaced, or a different file of the same name that was kept (new copy saved as _1)
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoneEvent {
    pub job_id: String,
    pub ok: usize,
    pub skipped: usize,
    pub failed: usize,
    pub bytes: u64,
    pub seconds: f64,
    pub cancelled: bool,
    pub reports: Vec<String>,
    pub errors: Vec<String>,
}

struct Shared {
    cancel: AtomicBool,
    pause: AtomicBool,
    copied: AtomicU64,
    verified: AtomicU64,
    files_done: AtomicUsize,
    failed: AtomicUsize,
    skipped: AtomicUsize,
    current: Mutex<Vec<String>>,
    made_dirs: Mutex<HashSet<PathBuf>>,
    /// bytes this job will write per destination volume, and the source bytes it reads in
    /// total; used so a new job also accounts for what running jobs still have to write
    reserved: Vec<(String, u64)>,
    total: u64,
}

impl Shared {
    /// Bytes this job still has to write to the given volume (estimated from its progress).
    fn outstanding_on(&self, volume: &str) -> u64 {
        let left = if self.total == 0 { 0.0 } else { 1.0 - (self.copied.load(Relaxed) as f64 / self.total as f64).min(1.0) };
        self.reserved.iter().filter(|(v, _)| v == volume).map(|(_, b)| (*b as f64 * left) as u64).sum()
    }
}

/// Number of ingests still running (used to warn before quitting).
pub fn running_jobs() -> usize {
    jobs().lock().len()
}

pub fn is_running(job_id: &str) -> bool {
    jobs().lock().contains_key(job_id)
}

/// Set when the app quits mid-ingest: cancelled jobs then keep their journal so they can be
/// resumed on the next launch.
static QUITTING: AtomicBool = AtomicBool::new(false);

/// Cancel every running ingest (used when the user quits anyway).
pub fn cancel_all() {
    QUITTING.store(true, SeqCst);
    for s in jobs().lock().values() {
        s.cancel.store(true, SeqCst);
        s.pause.store(false, SeqCst);
    }
}

/// Keeps the computer from idle-sleeping while any ingest runs. On macOS this holds a
/// `caffeinate -i` process (tied to our pid, so it also ends if Ingestr crashes).
/// Other platforms: not implemented yet.
fn update_keep_awake() {
    static AWAKE: OnceLock<Mutex<Option<std::process::Child>>> = OnceLock::new();
    let mut slot = AWAKE.get_or_init(|| Mutex::new(None)).lock();
    let busy = running_jobs() > 0;
    if busy && slot.is_none() {
        #[cfg(target_os = "macos")]
        {
            *slot = std::process::Command::new("/usr/bin/caffeinate")
                .args(["-i", "-w", &std::process::id().to_string()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok();
        }
    } else if !busy {
        if let Some(mut c) = slot.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Space left free on a destination after an ingest, for reports and the file system itself.
const HEADROOM: u64 = 250_000_000;

/// Identifies the volume a path lives on, so destinations on the same drive are added up.
fn volume_key(p: &Path) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(m) = std::fs::metadata(p) {
            return format!("dev:{}", m.dev());
        }
    }
    p.components().next().map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn jobs() -> &'static Mutex<HashMap<String, Arc<Shared>>> {
    static J: OnceLock<Mutex<HashMap<String, Arc<Shared>>>> = OnceLock::new();
    J.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn cancel(job: &str) {
    if let Some(s) = jobs().lock().get(job) {
        s.cancel.store(true, SeqCst);
        s.pause.store(false, SeqCst);
    }
}

pub fn pause(job: &str, p: bool) {
    if let Some(s) = jobs().lock().get(job) {
        s.pause.store(p, SeqCst);
    }
}

// ------------------------------------------------------------------ hashing

// ------------------------------------------------------------------ OS-level I/O helpers

#[allow(unused_variables)]
fn no_cache(f: &File) {
    #[cfg(target_os = "macos")]
    unsafe {
        use std::os::unix::io::AsRawFd;
        libc::fcntl(f.as_raw_fd(), libc::F_NOCACHE, 1);
    }
}

#[allow(unused_variables)]
fn sequential_hint(f: &File) {
    #[cfg(target_os = "linux")]
    unsafe {
        use std::os::unix::io::AsRawFd;
        libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_SEQUENTIAL);
    }
    #[cfg(target_os = "macos")]
    unsafe {
        use std::os::unix::io::AsRawFd;
        libc::fcntl(f.as_raw_fd(), libc::F_RDAHEAD, 1);
    }
}

/// Flush to stable storage and evict from the page cache so verification reads
/// really come from the destination medium (or the file server), not RAM.
fn durable(f: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let fd = f.as_raw_fd();
        if unsafe { libc::fsync(fd) } != 0 {
            return Err(io::Error::last_os_error());
        }
        #[cfg(target_os = "linux")]
        unsafe {
            libc::posix_fadvise(fd, 0, 0, libc::POSIX_FADV_DONTNEED);
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        f.sync_all()
    }
}

fn read_full(f: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

fn open_read(p: &Path) -> io::Result<File> {
    let f = File::open(p)?;
    no_cache(&f);
    sequential_hint(&f);
    Ok(f)
}

/// A source file on a card/drive (read without filling the page cache) or on a device.
fn open_source(p: &Path) -> io::Result<(crate::source::Reader, u64)> {
    let s = p.to_string_lossy();
    if crate::source::is_device(&s) {
        return crate::source::open(&s);
    }
    let f = open_read(p)?;
    let n = f.metadata()?.len();
    Ok((crate::source::Reader::File(f), n))
}

fn create_write(p: &Path) -> io::Result<File> {
    let f = OpenOptions::new().write(true).create(true).truncate(true).open(p)?;
    no_cache(&f);
    Ok(f)
}

pub(crate) fn part_path(final_path: &Path) -> PathBuf {
    let name = final_path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    final_path.with_file_name(format!(".{name}.ingestrpart"))
}

pub(crate) fn join_rel(root: &str, rel: &str) -> PathBuf {
    let mut p = PathBuf::from(root);
    for c in rel.split('/') {
        if c.is_empty() || c == "." || c == ".." {
            continue;
        }
        p.push(sanitize(c));
    }
    p
}

pub fn sanitize(c: &str) -> String {
    let s: String = c
        .chars()
        .map(|ch| if matches!(ch, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*') || ch.is_control() { '_' } else { ch })
        .collect();
    s.trim_end_matches(['.', ' ']).to_string()
}

fn wait_if_paused(sh: &Shared) {
    while sh.pause.load(Relaxed) && !sh.cancel.load(Relaxed) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn ensure_dir(sh: &Shared, d: &Path) -> io::Result<()> {
    if sh.made_dirs.lock().contains(d) {
        return Ok(());
    }
    std::fs::create_dir_all(d)?;
    sh.made_dirs.lock().insert(d.to_path_buf());
    Ok(())
}

// ------------------------------------------------------------------ copy core

/// Copy `src` to all `targets` (part files), reading the source once. Returns the
/// source hash and a per-target result.
fn copy_fanout(sh: &Shared, src: &Path, targets: &[PathBuf], alg: &str) -> Result<(String, Vec<Result<(), String>>), String> {
    let (mut f, size) = open_source(src).map_err(|e| format!("read {}: {e}", src.display()))?;

    // Small files: one read, one write per destination. No threads.
    if size as usize <= CHUNK {
        let mut buf = vec![0u8; size as usize];
        let n = read_full(&mut f, &mut buf).map_err(|e| format!("read: {e}"))?;
        buf.truncate(n);
        let mut h = Hasher::new(alg);
        h.update(&buf);
        sh.copied.fetch_add(n as u64, Relaxed);
        let res = targets
            .iter()
            .map(|t| {
                let mut w = create_write(t).map_err(|e| format!("create {}: {e}", t.display()))?;
                w.write_all(&buf).map_err(|e| format!("write {}: {e}", t.display()))?;
                durable(&w).map_err(|e| format!("sync {}: {e}", t.display()))
            })
            .collect();
        return Ok((h.hex(), res));
    }

    let read_err: Mutex<Option<String>> = Mutex::new(None);
    let (hash, results) = std::thread::scope(|s| {
        let (htx, hrx) = crossbeam_channel::bounded::<Arc<Vec<u8>>>(QUEUE_DEPTH);
        let hasher = s.spawn(move || {
            let mut h = Hasher::new(alg);
            for c in hrx {
                h.update(&c);
            }
            h.hex()
        });
        let mut txs = Vec::new();
        let mut writers = Vec::new();
        for t in targets {
            let (tx, rx) = crossbeam_channel::bounded::<Arc<Vec<u8>>>(QUEUE_DEPTH);
            txs.push(Some(tx));
            writers.push(s.spawn(move || -> Result<(), String> {
                let mut w = create_write(t).map_err(|e| format!("create {}: {e}", t.display()))?;
                let mut err = None;
                for c in rx {
                    if err.is_none() {
                        if let Err(e) = w.write_all(&c) {
                            err = Some(format!("write {}: {e}", t.display()));
                            break; // dropping rx tells the reader to stop feeding us
                        }
                    }
                }
                if let Some(e) = err {
                    return Err(e);
                }
                durable(&w).map_err(|e| format!("sync {}: {e}", t.display()))
            }));
        }

        let mut inflight: VecDeque<Arc<Vec<u8>>> = VecDeque::new();
        loop {
            wait_if_paused(sh);
            if sh.cancel.load(Relaxed) {
                *read_err.lock() = Some("cancelled".into());
                break;
            }
            // Recycle a buffer every consumer is done with; otherwise allocate.
            let mut buf = match inflight.front() {
                Some(a) if Arc::strong_count(a) == 1 => {
                    let a = inflight.pop_front().unwrap();
                    let mut v = Arc::try_unwrap(a).unwrap_or_else(|a| (*a).clone());
                    v.resize(CHUNK, 0);
                    v
                }
                _ => vec![0u8; CHUNK],
            };
            let n = match read_full(&mut f, &mut buf) {
                Ok(n) => n,
                Err(e) => {
                    *read_err.lock() = Some(format!("read {}: {e}", src.display()));
                    break;
                }
            };
            if n == 0 {
                break;
            }
            buf.truncate(n);
            let a = Arc::new(buf);
            let _ = htx.send(a.clone());
            let mut alive = 0;
            for tx in txs.iter_mut() {
                if let Some(t) = tx {
                    if t.send(a.clone()).is_err() {
                        *tx = None;
                    } else {
                        alive += 1;
                    }
                }
            }
            sh.copied.fetch_add(n as u64, Relaxed);
            inflight.push_back(a);
            if inflight.len() > QUEUE_DEPTH * 2 + 2 {
                inflight.pop_front();
            }
            if alive == 0 {
                break;
            }
            if n < CHUNK {
                break;
            }
        }
        drop(htx);
        drop(txs);
        let hash = hasher.join().unwrap_or_default();
        let results: Vec<Result<(), String>> = writers.into_iter().map(|w| w.join().unwrap_or_else(|_| Err("writer panicked".into()))).collect();
        (hash, results)
    });
    if let Some(e) = read_err.into_inner() {
        for t in targets {
            let _ = std::fs::remove_file(t);
        }
        return Err(e);
    }
    Ok((hash, results))
}

fn hash_file(sh: &Shared, p: &Path, alg: &str) -> io::Result<String> {
    let mut f = open_read(p)?;
    let mut h = Hasher::new(alg);
    let mut buf = vec![0u8; CHUNK];
    loop {
        if sh.cancel.load(Relaxed) {
            return Err(io::Error::other("cancelled"));
        }
        let n = read_full(&mut f, &mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        sh.verified.fetch_add(n as u64, Relaxed);
        if n < CHUNK {
            break;
        }
    }
    Ok(h.hex())
}

// ------------------------------------------------------------------ job orchestration

struct FileState {
    pending: AtomicUsize,
    hash: Mutex<String>,
    errors: Mutex<Vec<String>>,
    dests: Mutex<Vec<String>>,
    skipped_all: AtomicBool,
    notes: Mutex<Vec<String>>,
    /// where this file now is on each destination, and whether that copy is checksum-verified
    placed: Mutex<Vec<(String, bool)>>,
}

struct VerifyTask {
    index: usize,
    part: PathBuf,
    fin: PathBuf,
    expected: String,
    size: u64,
    mtime: std::time::SystemTime,
}

#[derive(Clone)]
struct ReportRow {
    dest_root: usize,
    path: PathBuf,
    size: u64,
    mtime: i64,
    hash: String,
    status: String,
}

pub fn start(app: Emit, req: IngestRequest) -> Result<(), String> {
    if req.files.is_empty() {
        return Err("Nothing selected".into());
    }
    if req.destinations.is_empty() {
        return Err("Add a destination first".into());
    }
    // Source sizes (and mtimes, to tell which files are already at a destination).
    let mut total: u64 = 0;
    let mut sizes = Vec::with_capacity(req.files.len());
    let mut mtimes = Vec::with_capacity(req.files.len());
    for f in &req.files {
        let m = crate::source::meta(&f.src);
        let s = m.map(|m| m.0).unwrap_or(0);
        sizes.push(s);
        mtimes.push(m.map(|m| secs(m.1)).unwrap_or(0));
        total += s;
    }
    let reserved = check_space(&req, &sizes, &mtimes)?;
    let sh = Arc::new(Shared {
        cancel: AtomicBool::new(false),
        pause: AtomicBool::new(false),
        copied: AtomicU64::new(0),
        verified: AtomicU64::new(0),
        files_done: AtomicUsize::new(0),
        failed: AtomicUsize::new(0),
        skipped: AtomicUsize::new(0),
        current: Mutex::new(Vec::new()),
        made_dirs: Mutex::new(HashSet::new()),
        reserved,
        total,
    });
    let id = req.job_id.clone();
    jobs().lock().insert(id.clone(), sh.clone());
    journal::save(&req);
    update_keep_awake();
    if let Err(e) = std::thread::Builder::new().name(format!("ingest-{id}")).spawn(move || run(app, req, sh, sizes, total)) {
        // Don't leave a job registered that never runs (it would block quitting).
        jobs().lock().remove(&id);
        journal::remove(&id);
        update_keep_awake();
        return Err(e.to_string());
    }
    Ok(())
}

/// Makes sure every destination volume can hold what this ingest will actually write:
/// files already there are left out when "skip existing" is on, destinations on the same
/// drive are added up, and what other running ingests still have to write there is counted.
/// Returns the bytes this job will write per volume.
fn check_space(req: &IngestRequest, sizes: &[u64], mtimes: &[i64]) -> Result<Vec<(String, u64)>, String> {
    let mut need: Vec<(String, u64, Vec<&str>)> = Vec::new(); // volume, bytes, destination names
    for d in &req.destinations {
        let p = Path::new(d);
        if !p.is_dir() {
            return Err(format!("Destination not available: {d}"));
        }
        let mut bytes = 0u64;
        for (i, f) in req.files.iter().enumerate() {
            if req.skip_existing {
                if let Ok(m) = std::fs::metadata(join_rel(d, &f.rel)) {
                    let mt = m.modified().map(secs).unwrap_or(0);
                    if m.len() == sizes[i] && (mt - mtimes[i]).abs() <= 2 {
                        continue; // identical file already there: will be skipped
                    }
                }
            }
            bytes += sizes[i];
        }
        let key = volume_key(p);
        match need.iter_mut().find(|(k, _, _)| *k == key) {
            Some(e) => {
                e.1 += bytes;
                e.2.push(d);
            }
            None => need.push((key, bytes, vec![d])),
        }
    }

    for (key, bytes, dests) in &need {
        if *bytes == 0 {
            continue;
        }
        let Ok(free) = fs4::available_space(Path::new(dests[0])) else { continue };
        let busy: u64 = jobs().lock().values().map(|j| j.outstanding_on(key)).sum();
        let usable = free.saturating_sub(busy).saturating_sub(HEADROOM);
        if *bytes > usable {
            let name = Path::new(dests[0]).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| dests[0].to_string());
            let mut msg = format!("Not enough space on {name}: this ingest needs {}", crate::human(*bytes));
            if dests.len() > 1 {
                msg.push_str(&format!(" ({} destinations on this drive)", dests.len()));
            }
            msg.push_str(&format!(", but only {} can be used. {} is free", crate::human(usable), crate::human(free)));
            if busy > 0 {
                msg.push_str(&format!(", running ingests still need {} of it", crate::human(busy)));
            }
            msg.push_str(&format!(", and {} is kept free as a safety margin.", crate::human(HEADROOM)));
            return Err(msg);
        }
    }
    Ok(need.into_iter().map(|(k, b, _)| (k, b)).collect())
}

fn run(app: Emit, req: IngestRequest, sh: Arc<Shared>, sizes: Vec<u64>, total: u64) {
    let t0 = Instant::now();
    let n = req.files.len();
    let ndest = req.destinations.len();
    let hash_verify = req.verify == "hash";
    let verify_total = if hash_verify { total * ndest as u64 } else { 0 };
    let states: Arc<Vec<FileState>> = Arc::new(
        (0..n)
            .map(|_| FileState {
                pending: AtomicUsize::new(ndest),
                hash: Mutex::new(String::new()),
                errors: Mutex::new(vec![]),
                dests: Mutex::new(vec![]),
                skipped_all: AtomicBool::new(true),
                notes: Mutex::new(Vec::new()),
                placed: Mutex::new(Vec::new()),
            })
            .collect(),
    );
    let report: Arc<Mutex<Vec<ReportRow>>> = Arc::new(Mutex::new(Vec::new()));
    let history_rows: Arc<Mutex<Vec<history::Row>>> = Arc::new(Mutex::new(Vec::new()));
    let req = Arc::new(req);

    // --- progress ticker
    let ticker_stop = Arc::new(AtomicBool::new(false));
    let ticker = {
        let (app, sh, stop, job) = (app.clone(), sh.clone(), ticker_stop.clone(), req.job_id.clone());
        std::thread::spawn(move || {
            let mut last = (Instant::now(), 0u64);
            let mut speed = 0f64;
            loop {
                let stopped = stop.load(Relaxed);
                let c = sh.copied.load(Relaxed);
                let v = sh.verified.load(Relaxed);
                let dt = last.0.elapsed().as_secs_f64();
                if dt > 0.0 {
                    let inst = (c - last.1) as f64 / dt;
                    speed = if speed == 0.0 { inst } else { speed * 0.7 + inst * 0.3 };
                }
                last = (Instant::now(), c);
                let remain = total.saturating_sub(c) as f64 + verify_total.saturating_sub(v) as f64 / ndest.max(1) as f64;
                send(&app, "ingest-progress",
                    Progress {
                        job_id: job.clone(),
                        copied: c,
                        verified: v,
                        total,
                        verify_total,
                        files_done: sh.files_done.load(Relaxed),
                        files_total: n,
                        failed: sh.failed.load(Relaxed),
                        skipped: sh.skipped.load(Relaxed),
                        speed,
                        eta: if speed > 1.0 { remain / speed } else { 0.0 },
                        current: sh.current.lock().clone(),
                        paused: sh.pause.load(Relaxed),
                    },
                );
                if stopped {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        })
    };

    // --- completion handling shared by copy + verify stages
    let finish_dest = {
        let (app, sh, states, req, hist) = (app.clone(), sh.clone(), states.clone(), req.clone(), history_rows.clone());
        Arc::new(move |index: usize, result: Result<Option<String>, String>| {
            let st = &states[index];
            match result {
                Ok(Some(dest)) => {
                    st.skipped_all.store(false, Relaxed);
                    st.dests.lock().push(dest);
                }
                Ok(None) => {}
                Err(e) => {
                    st.skipped_all.store(false, Relaxed);
                    st.errors.lock().push(e);
                }
            }
            if st.pending.fetch_sub(1, AcqRel) == 1 {
                let errors = st.errors.lock().clone();
                let hash = st.hash.lock().clone();
                let status = if !errors.is_empty() {
                    sh.failed.fetch_add(1, Relaxed);
                    "failed"
                } else if st.skipped_all.load(Relaxed) {
                    sh.skipped.fetch_add(1, Relaxed);
                    "skipped"
                } else {
                    "done"
                };
                sh.files_done.fetch_add(1, Relaxed);
                let f = &req.files[index];
                if status != "failed" && f.record {
                    if let Some((size, modified)) = crate::source::meta(&f.src) {
                        let mt = modified.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
                        let name = Path::new(&f.src).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        hist.lock().push(history::Row {
                            name,
                            size,
                            mtime: mt,
                            hash: hash.clone(),
                            destinations: req.destinations.join(" | "),
                            fingerprint: history::fingerprint(Path::new(&f.src)),
                            copies: st.placed.lock().clone(),
                        });
                    }
                }
                send(&app, "ingest-file",
                    FileEvent {
                        job_id: req.job_id.clone(),
                        index,
                        src: f.src.clone(),
                        status: status.into(),
                        hash,
                        error: errors.first().cloned(),
                        dests: st.dests.lock().clone(),
                        notes: st.notes.lock().clone(),
                    },
                );
            }
        })
    };

    // --- verifiers (one per destination so they never contend on one disk)
    let mut vtx = Vec::new();
    let mut vthreads = Vec::new();
    for di in 0..ndest {
        let (tx, rx) = crossbeam_channel::unbounded::<VerifyTask>();
        vtx.push(tx);
        let (sh, req, fin, rep, states) = (sh.clone(), req.clone(), finish_dest.clone(), report.clone(), states.clone());
        vthreads.push(std::thread::spawn(move || {
            for t in rx {
                let r = if sh.cancel.load(Relaxed) {
                    let _ = std::fs::remove_file(&t.part);
                    Err("cancelled".to_string())
                } else {
                    match hash_file(&sh, &t.part, &req.hash) {
                        Ok(h) if h == t.expected => place(&t.part, &t.fin, t.mtime, &t.expected, &req),
                        Ok(h) => {
                            let _ = std::fs::remove_file(&t.part);
                            Err(format!("VERIFY FAILED {}: source {} ≠ copy {}", t.fin.display(), t.expected, h))
                        }
                        Err(e) => {
                            let _ = std::fs::remove_file(&t.part);
                            Err(format!("verify {}: {e}", t.fin.display()))
                        }
                    }
                };
                let r = settle(&states[t.index], r, &t.fin, true);
                if !matches!(r, Ok(None)) {
                    rep.lock().push(ReportRow {
                        dest_root: di,
                        path: r.as_ref().ok().and_then(|o| o.as_deref()).map(PathBuf::from).unwrap_or_else(|| t.fin.clone()),
                        size: t.size,
                        mtime: secs(t.mtime),
                        hash: t.expected.clone(),
                        status: if r.is_ok() { "verified".into() } else { "failed".into() },
                    });
                }
                fin(t.index, r);
            }
        }));
    }

    // --- copy workers
    let queue: Arc<Mutex<VecDeque<usize>>> = Arc::new(Mutex::new((0..n).collect()));
    let workers = req.parallel.clamp(1, 16);
    let mut wthreads = Vec::new();
    for _ in 0..workers {
        let (sh, req, queue, states, fin, vtx, rep, sizes) = (sh.clone(), req.clone(), queue.clone(), states.clone(), finish_dest.clone(), vtx.clone(), report.clone(), sizes.clone());
        wthreads.push(std::thread::spawn(move || loop {
            let Some(i) = queue.lock().pop_front() else { break };
            let f = &req.files[i];
            let src = Path::new(&f.src);
            let name = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if sh.cancel.load(Relaxed) {
                for _ in 0..req.destinations.len() {
                    fin(i, Err("cancelled".into()));
                }
                continue;
            }
            sh.current.lock().push(name.clone());
            let (ssize, smtime) = crate::source::meta(&f.src).unwrap_or((sizes[i], std::time::UNIX_EPOCH));

            // Resolve each destination: skip identical existing files, avoid clobbering others.
            let mut active: Vec<(usize, PathBuf, PathBuf)> = Vec::new();
            for (di, root) in req.destinations.iter().enumerate() {
                let fin_path = join_rel(root, &f.rel);
                if let Ok(m) = std::fs::metadata(&fin_path) {
                    let same = m.len() == ssize && (secs(m.modified().unwrap_or(std::time::UNIX_EPOCH)) - secs(smtime)).abs() <= 2;
                    if same && req.skip_existing {
                        // Trust size + date, or (check_existing) prove it by checksum. A copy
                        // that fails the check is replaced below like any damaged copy.
                        let proven = if req.check_existing {
                            let src_hash = states[i].hash.lock().clone();
                            let src_hash = if src_hash.is_empty() {
                                let h = open_source(src).and_then(|(r, _)| crate::hashing::hash_reader(r, &req.hash, |_| !sh.cancel.load(Relaxed))).unwrap_or_default();
                                *states[i].hash.lock() = h.clone();
                                h
                            } else {
                                src_hash
                            };
                            let dst_hash = crate::hashing::hash_file(&fin_path, &req.hash, |_| !sh.cancel.load(Relaxed)).unwrap_or_default();
                            Some(!src_hash.is_empty() && src_hash == dst_hash)
                        } else {
                            None
                        };
                        if proven != Some(false) {
                            states[i].placed.lock().push((fin_path.to_string_lossy().to_string(), proven == Some(true)));
                            fin(i, Ok(None));
                            continue;
                        }
                    }
                    // Something else is there under this name. Copy and verify first; once the
                    // new copy is known good, `place` compares and decides whether to replace it
                    // (a damaged or unfinished copy of this file) or keep it (a different file).
                }
                if let Some(parent) = fin_path.parent() {
                    if let Err(e) = ensure_dir(&sh, parent) {
                        fin(i, Err(format!("mkdir {}: {e}", parent.display())));
                        continue;
                    }
                }
                let part = part_path(&fin_path);
                active.push((di, fin_path, part));
            }
            if active.is_empty() {
                sh.copied.fetch_add(ssize, Relaxed);
                if req.verify == "hash" {
                    sh.verified.fetch_add(ssize * req.destinations.len() as u64, Relaxed);
                }
                sh.current.lock().retain(|x| x != &name);
                continue;
            }
            if active.len() < req.destinations.len() && req.verify == "hash" {
                sh.verified.fetch_add(ssize * (req.destinations.len() - active.len()) as u64, Relaxed);
            }

            // Copy with retries (network shares drop out; cards hiccup).
            let mut attempt = 0;
            let mut remaining = active;
            loop {
                attempt += 1;
                let copied_before = sh.copied.load(Relaxed);
                let parts: Vec<PathBuf> = remaining.iter().map(|a| a.2.clone()).collect();
                match copy_fanout(&sh, src, &parts, &req.hash) {
                    Ok((hash, results)) => {
                        *states[i].hash.lock() = hash.clone();
                        let mut failed = Vec::new();
                        for ((di, fin_path, part), r) in remaining.into_iter().zip(results) {
                            match r {
                                Ok(()) => {
                                    if req.verify == "hash" {
                                        let _ = vtx[di].send(VerifyTask { index: i, part, fin: fin_path, expected: hash.clone(), size: ssize, mtime: smtime });
                                    } else {
                                        let r = if req.verify == "size" {
                                            match std::fs::metadata(&part) {
                                                Ok(m) if m.len() == ssize => place(&part, &fin_path, smtime, &hash, &req),
                                                Ok(m) => Err(format!("size mismatch {}: {} ≠ {}", fin_path.display(), m.len(), ssize)),
                                                Err(e) => Err(e.to_string()),
                                            }
                                        } else {
                                            place(&part, &fin_path, smtime, &hash, &req)
                                        };
                                        let r = settle(&states[i], r, &fin_path, false);
                                        if !matches!(r, Ok(None)) {
                                            let path = r.as_ref().ok().and_then(|o| o.as_deref()).map(PathBuf::from).unwrap_or_else(|| fin_path.clone());
                                            rep.lock().push(ReportRow { dest_root: di, path, size: ssize, mtime: secs(smtime), hash: hash.clone(), status: if r.is_ok() { "copied".into() } else { "failed".into() } });
                                        }
                                        fin(i, r);
                                    }
                                }
                                Err(e) => {
                                    let _ = std::fs::remove_file(&part);
                                    failed.push((di, fin_path, part, e));
                                }
                            }
                        }
                        if failed.is_empty() {
                            break;
                        }
                        if attempt >= RETRIES || sh.cancel.load(Relaxed) || crate::source::gone(&f.src) {
                            for (_, _, _, e) in failed {
                                fin(i, Err(e));
                            }
                            break;
                        }
                        // re-read source for the failed destinations only; don't double count
                        sh.copied.fetch_sub(sh.copied.load(Relaxed).saturating_sub(copied_before).min(ssize), Relaxed);
                        std::thread::sleep(Duration::from_secs(attempt as u64 * 2));
                        remaining = failed.into_iter().map(|(a, b, c, _)| (a, b, c)).collect();
                    }
                    Err(e) => {
                        let undo = sh.copied.load(Relaxed).saturating_sub(copied_before);
                        sh.copied.fetch_sub(undo, Relaxed);
                        if attempt >= RETRIES || sh.cancel.load(Relaxed) || e == "cancelled" || crate::source::gone(&f.src) {
                            for _ in &remaining {
                                fin(i, Err(e.clone()));
                            }
                            break;
                        }
                        std::thread::sleep(Duration::from_secs(attempt as u64 * 2));
                    }
                }
            }
            sh.current.lock().retain(|x| x != &name);
        }));
    }
    for w in wthreads {
        let _ = w.join();
    }
    drop(vtx);
    for v in vthreads {
        let _ = v.join();
    }

    // --- history + reports
    history::get().record(&history_rows.lock());
    let cancelled = sh.cancel.load(Relaxed);
    if !cancelled {
        write_rating_sidecars(&req, &report);
    }
    let mut reports = Vec::new();
    // The "Write MHL + CSV report" switch controls both files.
    if !cancelled && req.mhl {
        let rows = report.lock().clone();
        for (di, root) in req.destinations.iter().enumerate() {
            let dir = join_rel(root, &req.report_rel);
            let mine: Vec<&ReportRow> = rows.iter().filter(|r| r.dest_root == di).collect();
            if mine.is_empty() {
                continue;
            }
            if let Ok(p) = write_reports(&dir, &req, &mine, t0) {
                reports.extend(p);
            }
        }
    }

    ticker_stop.store(true, Relaxed);
    let _ = ticker.join();
    let errors: Vec<String> = states.iter().flat_map(|s| s.errors.lock().clone()).filter(|e| e != "cancelled").take(50).collect();
    let failed = sh.failed.load(Relaxed);
    let skipped = sh.skipped.load(Relaxed);
    // Done with this job: drop its journal before announcing it, so nothing sees a finished
    // job as interrupted. Kept only when the app is quitting mid-ingest, so it can resume.
    if !(cancelled && QUITTING.load(SeqCst)) {
        journal::remove(&req.job_id);
    }
    send(&app, "ingest-done",
        DoneEvent {
            job_id: req.job_id.clone(),
            ok: sh.files_done.load(Relaxed) - failed - skipped,
            skipped,
            failed,
            bytes: sh.copied.load(Relaxed),
            seconds: t0.elapsed().as_secs_f64(),
            cancelled,
            reports,
            errors,
        },
    );
    jobs().lock().remove(&req.job_id);
    update_keep_awake();
}

fn secs(t: std::time::SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn commit(part: &Path, fin: &Path, mtime: std::time::SystemTime) -> Result<(), String> {
    if let Ok(f) = OpenOptions::new().write(true).open(part) {
        let _ = f.set_times(std::fs::FileTimes::new().set_modified(mtime).set_accessed(mtime));
    }
    std::fs::rename(part, fin).map_err(|e| {
        let _ = std::fs::remove_file(part);
        format!("rename {}: {e}", fin.display())
    })
}

/// What happened when a verified copy was put in place.
#[derive(Debug, PartialEq)]
pub enum Placed {
    /// nothing was there
    New,
    /// an earlier copy of this same file was damaged (same size, different content) or
    /// unfinished (the start of this file): it was replaced
    Replaced(&'static str),
    /// the file already there has the same content: left alone (skip-existing on)
    Identical,
    /// a different file of the same name was there: kept, new copy saved under this name
    Renamed(PathBuf),
}

/// Put a verified `part` at `fin`. If a file is already at `fin`, compare it with the new copy:
/// the same content is kept, a damaged or unfinished copy of the same file is replaced, and a
/// different file (different size, not a cut-off copy) is never overwritten.
pub fn place_verified(part: &Path, fin: &Path, mtime: std::time::SystemTime, hash: &str, alg: &str, skip_existing: bool) -> Result<Placed, String> {
    let Ok(old) = std::fs::metadata(fin) else {
        commit(part, fin, mtime)?;
        return Ok(Placed::New);
    };
    let new_len = std::fs::metadata(part).map(|m| m.len()).map_err(|e| e.to_string())?;
    let outcome = if old.len() == new_len {
        let same = if hash.is_empty() {
            same_bytes(fin, part, new_len)
        } else {
            crate::hashing::hash_file(fin, alg, |_| true).map(|h| h == hash).unwrap_or(false)
        };
        if same {
            Placed::Identical
        } else if different_shots(fin, part) {
            // uncompressed raws all have the same size: another photo, not a damaged copy
            Placed::Renamed(unique(fin))
        } else {
            Placed::Replaced("a damaged copy (same size, different content)")
        }
    } else if old.len() < new_len && same_bytes(fin, part, old.len()) {
        Placed::Replaced("an unfinished copy")
    } else {
        Placed::Renamed(unique(fin))
    };
    match outcome {
        Placed::Identical if skip_existing => {
            let _ = std::fs::remove_file(part);
            // match the source date so the next ingest skips it without reading it
            if let Ok(f) = OpenOptions::new().write(true).open(fin) {
                let _ = f.set_times(std::fs::FileTimes::new().set_modified(mtime).set_accessed(mtime));
            }
            Ok(Placed::Identical)
        }
        Placed::Identical => commit(part, fin, mtime).map(|_| Placed::New),
        Placed::Replaced(why) => commit(part, fin, mtime).map(|_| Placed::Replaced(why)), // rename is atomic
        Placed::Renamed(to) => commit(part, &to, mtime).map(|_| Placed::Renamed(to)),
        Placed::New => unreachable!(),
    }
}

fn place(part: &Path, fin: &Path, mtime: std::time::SystemTime, hash: &str, req: &IngestRequest) -> Result<Placed, String> {
    place_verified(part, fin, mtime, hash, &req.hash, req.skip_existing)
}

/// Turn a placing outcome into what the completion handler expects (the final path, or None
/// for "left as it was"), noting replacements and renames for the user.
/// `checksummed`: the new copy was verified against the source by checksum.
fn settle(st: &FileState, r: Result<Placed, String>, fin: &Path, checksummed: bool) -> Result<Option<String>, String> {
    let shown = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let at = |p: &Path, verified: bool| st.placed.lock().push((p.to_string_lossy().to_string(), verified));
    match r? {
        Placed::New => {
            at(fin, checksummed);
            Ok(Some(fin.to_string_lossy().to_string()))
        }
        Placed::Identical => {
            at(fin, true); // compared with the new, source-matching copy
            Ok(None)
        }
        Placed::Replaced(why) => {
            st.notes.lock().push(format!("Replaced {why} at {}", fin.display()));
            at(fin, checksummed);
            Ok(Some(fin.to_string_lossy().to_string()))
        }
        Placed::Renamed(to) => {
            at(&to, checksummed);
            st.notes.lock().push(format!("A different file named {} was already at {}; it was kept and this one saved as {}", shown(fin), fin.parent().map(|p| p.display().to_string()).unwrap_or_default(), shown(&to)));
            Ok(Some(to.to_string_lossy().to_string()))
        }
    }
}

/// Whether both files are photos that say they were taken at different times.
fn different_shots(a: &Path, b: &Path) -> bool {
    let shot = |p: &Path| crate::shot::read(&p.to_string_lossy());
    matches!((shot(a), shot(b)), (Some(x), Some(y)) if x != y)
}

/// Whether the first `len` bytes of two files are the same.
fn same_bytes(a: &Path, b: &Path, len: u64) -> bool {
    use std::io::Read;
    let (Ok(fa), Ok(fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    let (mut fa, mut fb) = (fa.take(len), fb.take(len));
    let (mut ba, mut bb) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let na = match fa.read(&mut ba) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if na == 0 {
            return true;
        }
        if fb.read_exact(&mut bb[..na]).is_err() || ba[..na] != bb[..na] {
            return false;
        }
    }
}

fn unique(p: &Path) -> PathBuf {
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default();
    for k in 1..10_000 {
        let c = p.with_file_name(format!("{stem}_{k}{ext}"));
        if !c.exists() {
            return c;
        }
    }
    p.to_path_buf()
}

fn write_reports(dir: &Path, req: &IngestRequest, rows: &[&ReportRow], t0: Instant) -> io::Result<Vec<String>> {
    std::fs::create_dir_all(dir)?;
    let stamp = chrono::Utc::now();
    let base = format!("{}_{}", sanitize(&req.label).replace(' ', "_"), chrono::Local::now().format("%Y%m%d_%H%M%S"));
    let mut out = Vec::new();

    // CSV
    let mut csv = String::from("status,file,size,modified,hash_algorithm,hash\n");
    for r in rows {
        let rel = r.path.strip_prefix(dir).unwrap_or(&r.path).to_string_lossy().replace('\\', "/");
        csv.push_str(&format!("{},\"{}\",{},{},{},{}\n", r.status, rel.replace('"', "\"\""), r.size, r.mtime, req.hash, r.hash));
    }
    let p = dir.join(format!("{base}.csv"));
    std::fs::write(&p, csv)?;
    out.push(p.to_string_lossy().to_string());

    // Hash lists. ASC MHL v2 (the current standard; any of our checksums) and/or classic
    // MHL v1.1 (older tools; MD5, SHA-1 and xxHash64 only).
    let listed: Vec<mhl::Row> = rows
        .iter()
        .filter(|r| r.status != "failed" && !r.hash.is_empty())
        .map(|r| mhl::Row {
            rel: r.path.strip_prefix(dir).unwrap_or(&r.path).to_string_lossy().replace('\\', "/"),
            size: r.size,
            mtime: r.mtime,
            hash: r.hash.clone(),
        })
        .collect();
    let creator = mhl::Creator { start: stamp - chrono::Duration::milliseconds(t0.elapsed().as_millis() as i64), finish: stamp };
    if !listed.is_empty() && matches!(req.mhl_format.as_str(), "asc" | "both") {
        if let Some(p) = mhl::write_asc(dir, &listed, &req.hash, &creator)? {
            out.push(p.to_string_lossy().to_string());
        }
    }
    if !listed.is_empty() && matches!(req.mhl_format.as_str(), "classic" | "both") {
        if let Some(x) = mhl::classic(&listed, &req.hash, &creator) {
            let p = dir.join(format!("{base}.mhl"));
            std::fs::write(&p, x)?;
            out.push(p.to_string_lossy().to_string());
        }
    }
    Ok(out)
}
