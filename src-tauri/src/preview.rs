//! Thumbnails and full previews.
//!
//! * Thumbnails are produced by a small worker pool fed by a LIFO queue: whatever the
//!   user scrolled to most recently is rendered first; background prefetch goes to
//!   the back of the line.
//! * Results are cached in memory and on disk (keyed by path + size + mtime), so a
//!   re-inserted card is instant.

use crate::avmeta;
use crate::media::{self, Kind};
use crate::raw;
use crate::tools;
use image::{imageops, DynamicImage, RgbImage};
use parking_lot::{Condvar, Mutex};
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use xxhash_rust::xxh3::xxh3_64;

pub const THUMB_SIZE: u32 = 400;

type Reply = Box<dyn FnOnce(Option<Arc<Vec<u8>>>) + Send>;

struct Job {
    path: String,
    reply: Option<Reply>,
}

struct Queue {
    jobs: Mutex<VecDeque<Job>>,
    cv: Condvar,
}

pub struct Thumbs {
    q: Arc<Queue>,
    mem: Arc<Mutex<MemCache>>,
    pub cache_dir: PathBuf,
}

struct MemCache {
    map: HashMap<String, Arc<Vec<u8>>>,
    order: VecDeque<String>,
    bytes: usize,
}

impl MemCache {
    fn get(&self, k: &str) -> Option<Arc<Vec<u8>>> {
        self.map.get(k).cloned()
    }
    fn put(&mut self, k: String, v: Arc<Vec<u8>>) {
        self.bytes += v.len();
        if self.map.insert(k.clone(), v).is_none() {
            self.order.push_back(k);
        }
        while self.bytes > 256 * 1024 * 1024 {
            let Some(old) = self.order.pop_front() else { break };
            if let Some(v) = self.map.remove(&old) {
                self.bytes -= v.len();
            }
        }
    }
}

static THUMBS: OnceLock<Thumbs> = OnceLock::new();

pub fn init(cache_dir: PathBuf) {
    let _ = std::fs::create_dir_all(cache_dir.join("thumbs"));
    let _ = std::fs::create_dir_all(cache_dir.join("proxies"));
    let q = Arc::new(Queue { jobs: Mutex::new(VecDeque::new()), cv: Condvar::new() });
    let mem = Arc::new(Mutex::new(MemCache { map: HashMap::new(), order: VecDeque::new(), bytes: 0 }));
    let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(3, 8);
    for _ in 0..workers {
        let q = q.clone();
        let mem = mem.clone();
        let dir = cache_dir.clone();
        std::thread::Builder::new()
            .name("thumb".into())
            .spawn(move || loop {
                let job = {
                    let mut g = q.jobs.lock();
                    while g.is_empty() {
                        q.cv.wait(&mut g);
                    }
                    g.pop_back().unwrap()
                };
                let res = cached_or_make(&job.path, &mem, &dir);
                if let Some(r) = job.reply {
                    r(res);
                }
            })
            .ok();
    }
    let _ = THUMBS.set(Thumbs { q, mem, cache_dir });
}

pub fn get() -> &'static Thumbs {
    THUMBS.get().expect("preview::init not called")
}

/// Longest a thumbnail helper (QuickLook, sips, ffmpeg) may take before it's given up on.
const HELPER_LIMIT: std::time::Duration = std::time::Duration::from_secs(20);

fn cache_key(path: &str) -> Option<String> {
    let (size, modified) = crate::source::meta(path)?;
    let mt = modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    // device paths name the device, which changes per connection: key them by name instead
    let who = match crate::devices::split(path) {
        Some((_, rel)) => format!("device:{rel}"),
        None => path.to_string(),
    };
    Some(format!("{:016x}", xxh3_64(format!("{who}|{size}|{mt}|v2").as_bytes())))
}

/// Photos up to this size are fetched whole from a device that can't make a thumbnail itself.
const DEVICE_FETCH_LIMIT: u64 = 80 * 1024 * 1024;

fn cached_or_make(path: &str, mem: &Mutex<MemCache>, dir: &Path) -> Option<Arc<Vec<u8>>> {
    let key = cache_key(path)?;
    if let Some(v) = mem.lock().get(&key) {
        return Some(v);
    }
    let disk = dir.join("thumbs").join(format!("{key}.jpg"));
    if let Ok(b) = std::fs::read(&disk) {
        crate::cache::touch(&disk);
        let v = Arc::new(b);
        mem.lock().put(key, v.clone());
        return Some(v);
    }
    let bytes = make_thumb(path)?;
    let v = Arc::new(bytes);
    let tmp = disk.with_extension("tmp");
    if std::fs::write(&tmp, v.as_slice()).is_ok() {
        let _ = std::fs::rename(&tmp, &disk);
    }
    mem.lock().put(key, v.clone());
    Some(v)
}

impl Thumbs {
    /// Request a thumbnail now (high priority).
    pub fn request(&self, path: String, reply: Reply) {
        // fast path: memory hit without touching the queue
        if let Some(k) = cache_key(&path) {
            if let Some(v) = self.mem.lock().get(&k) {
                reply(Some(v));
                return;
            }
        }
        self.q.jobs.lock().push_back(Job { path, reply: Some(reply) });
        self.q.cv.notify_one();
    }

    /// Warm the cache in the background (lowest priority).
    pub fn prefetch(&self, paths: Vec<String>) {
        let mut g = self.q.jobs.lock();
        for p in paths {
            g.push_front(Job { path: p, reply: None });
        }
        drop(g);
        self.q.cv.notify_all();
    }

    pub fn clear_prefetch(&self) {
        self.q.jobs.lock().retain(|j| j.reply.is_some());
    }
}

// ------------------------------------------------------------------ generation

fn make_thumb(path: &str) -> Option<Vec<u8>> {
    if crate::source::is_device(path) {
        return device_thumb(path);
    }
    let name = Path::new(path).file_name()?.to_string_lossy().to_string();
    let ext = media::ext_of(&name);
    match media::classify(&ext) {
        Kind::Raw | Kind::Photo => photo_thumb(path, &ext).or_else(|| os_thumb(path)),
        Kind::Video => video_thumb(path, &ext).or_else(|| os_thumb(path)),
        Kind::Audio => audio_thumb(path, &ext),
        _ => None,
    }
}

/// Thumbnail of a file on a phone/camera: the one the device makes (quick, and the only way
/// for video), else for photos made here from a local copy.
fn device_thumb(path: &str) -> Option<Vec<u8>> {
    if let Some(b) = crate::devices::thumbnail(path) {
        // normalise size and orientation like other thumbnails when it decodes
        if let Some(img) = image::load_from_memory(&b).ok().map(|i| i.to_rgb8()) {
            if let Some(out) = encode(img, 1) {
                return Some(out);
            }
        }
        return Some(b);
    }
    let ext = media::ext_of(&crate::source::file_name(path));
    let (size, _) = crate::source::meta(path)?;
    match media::classify(&ext) {
        Kind::Raw | Kind::Photo if size <= DEVICE_FETCH_LIMIT => {
            let local = crate::devices::local_copy(path).ok()?;
            make_thumb(&local.to_string_lossy())
        }
        _ => None,
    }
}

fn photo_thumb(path: &str, ext: &str) -> Option<Vec<u8>> {
    match ext {
        "png" | "tif" | "tiff" | "webp" | "gif" | "bmp" => {
            let img = image::open(path).ok()?;
            return encode(img.thumbnail(THUMB_SIZE, THUMB_SIZE).to_rgb8(), 1);
        }
        "heic" | "heif" | "hif" | "avif" | "jxl" => return None, // OS / ffmpeg fallback
        _ => {}
    }
    let f = File::open(path).ok()?;
    let ex = raw::extract(&f, ext);
    let c = raw::pick(&ex.candidates, THUMB_SIZE)?;
    let bytes = raw::read_candidate(&f, &ex, &c).ok()?;
    let img = decode_jpeg_scaled(&bytes, THUMB_SIZE as u16)?;
    let img = imageops::thumbnail(&img, fit(img.width(), img.height(), THUMB_SIZE).0, fit(img.width(), img.height(), THUMB_SIZE).1);
    encode(img, ex.meta.orientation)
}

fn fit(w: u32, h: u32, max: u32) -> (u32, u32) {
    if w <= max && h <= max {
        return (w.max(1), h.max(1));
    }
    if w >= h {
        (max, ((h as f64 * max as f64 / w as f64).round() as u32).max(1))
    } else {
        (((w as f64 * max as f64 / h as f64).round() as u32).max(1), max)
    }
}

/// Decode a JPEG using DCT-domain downscaling (1/2, 1/4, 1/8): an 8K preview
/// decodes at ~1/40th of the cost of a full decode.
pub fn decode_jpeg_scaled(bytes: &[u8], target: u16) -> Option<RgbImage> {
    let mut d = jpeg_decoder::Decoder::new(bytes);
    d.read_info().ok()?;
    let _ = d.scale(target, target);
    let px = d.decode().ok()?;
    let info = d.info()?;
    let (w, h) = (info.width as u32, info.height as u32);
    match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => RgbImage::from_raw(w, h, px),
        jpeg_decoder::PixelFormat::L8 => {
            let rgb: Vec<u8> = px.iter().flat_map(|&v| [v, v, v]).collect();
            RgbImage::from_raw(w, h, rgb)
        }
        jpeg_decoder::PixelFormat::L16 => {
            let rgb: Vec<u8> = px.chunks_exact(2).flat_map(|v| [v[0], v[0], v[0]]).collect();
            RgbImage::from_raw(w, h, rgb)
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            let rgb: Vec<u8> = px
                .chunks_exact(4)
                .flat_map(|p| {
                    let k = p[3] as u32;
                    [(p[0] as u32 * k / 255) as u8, (p[1] as u32 * k / 255) as u8, (p[2] as u32 * k / 255) as u8]
                })
                .collect();
            RgbImage::from_raw(w, h, rgb)
        }
    }
}

fn orient(img: RgbImage, o: u16) -> RgbImage {
    match o {
        2 => imageops::flip_horizontal(&img),
        3 => imageops::rotate180(&img),
        4 => imageops::flip_vertical(&img),
        5 => imageops::flip_horizontal(&imageops::rotate90(&img)),
        6 => imageops::rotate90(&img),
        7 => imageops::flip_horizontal(&imageops::rotate270(&img)),
        8 => imageops::rotate270(&img),
        _ => img,
    }
}

fn encode(img: RgbImage, orientation: u16) -> Option<Vec<u8>> {
    let img = orient(img, orientation);
    let mut out = Vec::with_capacity(48 * 1024);
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80);
    DynamicImage::ImageRgb8(img).write_with_encoder(enc).ok()?;
    Some(out)
}

/// Thumbnail images that cameras already wrote next to the clip.
pub fn sidecar_thumb(path: &str) -> Option<PathBuf> {
    let p = Path::new(path);
    let dir = p.parent()?;
    let name = p.file_name()?.to_string_lossy().to_string();
    let stem = media::stem_of(&name);
    // GoPro / Canon: same stem .THM (a JPEG)
    for e in ["THM", "thm"] {
        let c = dir.join(format!("{stem}.{e}"));
        if c.is_file() {
            return Some(c);
        }
    }
    // Sony XAVC: M4ROOT/CLIP/C0001.MP4 -> M4ROOT/THMNL/C0001T01.JPG
    if dir.file_name().map(|n| n.eq_ignore_ascii_case("CLIP")).unwrap_or(false) {
        let c = dir.parent()?.join("THMNL").join(format!("{stem}T01.JPG"));
        if c.is_file() {
            return Some(c);
        }
    }
    None
}

fn video_thumb(path: &str, _ext: &str) -> Option<Vec<u8>> {
    if let Some(sc) = sidecar_thumb(path) {
        if let Ok(b) = std::fs::read(&sc) {
            if let Some(img) = decode_jpeg_scaled(&b, THUMB_SIZE as u16) {
                let (w, h) = fit(img.width(), img.height(), THUMB_SIZE);
                if img.width() >= 160 {
                    return encode(imageops::thumbnail(&img, w, h), 1);
                }
            }
        }
    }
    let ff = tools::ffmpeg()?;
    let dur = avmeta::mp4_meta(&File::open(path).ok()?).and_then(|m| m.duration).unwrap_or(10.0);
    let t = (dur * 0.1).clamp(0.0, 2.0);
    let mut c = Command::new(ff);
    c.args(["-hide_banner", "-loglevel", "error", "-skip_frame", "nokey", "-ss"])
        .arg(format!("{t:.2}"))
        .args(["-i", path, "-frames:v", "1", "-vf"])
        .arg(format!("scale='min({s},iw)':'min({s},ih)':force_original_aspect_ratio=decrease", s = THUMB_SIZE))
        .args(["-q:v", "5", "-f", "image2pipe", "-vcodec", "mjpeg", "pipe:1"]);
    let o = tools::output_within(&mut c, HELPER_LIMIT)?;
    if o.stdout.len() > 100 {
        Some(o.stdout)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn os_render(path: &str, size: u32) -> Option<Vec<u8>> {
    let tmp = std::env::temp_dir().join(format!("ingestr-sips-{:016x}.jpg", xxh3_64(path.as_bytes())));
    let mut c = Command::new("/usr/bin/sips");
    c.args(["-s", "format", "jpeg", "-s", "formatOptions", "85", "-Z", &size.to_string(), path, "--out"]).arg(&tmp);
    let ok = tools::output_within(&mut c, HELPER_LIMIT).is_some_and(|o| o.status.success());
    let r = if ok { std::fs::read(&tmp).ok() } else { None };
    let _ = std::fs::remove_file(&tmp);
    r
}

/// Last resort: ask the OS (QuickLook on macOS knows HEIF, BRAW with plugin, etc.).
fn os_thumb(path: &str) -> Option<Vec<u8>> {
    #[cfg(target_os = "macos")]
    {
        let tmp = std::env::temp_dir().join(format!("ingestr-ql-{:016x}", xxh3_64(path.as_bytes())));
        let _ = std::fs::create_dir_all(&tmp);
        let mut c = Command::new("/usr/bin/qlmanage");
        c.args(["-t", "-s", &THUMB_SIZE.to_string(), "-o"]).arg(&tmp).arg(path);
        // QuickLook can hang for good on a damaged file: give it a fixed time.
        let _ = tools::output_within(&mut c, HELPER_LIMIT);
        let name = Path::new(path).file_name()?.to_string_lossy().to_string();
        let png = tmp.join(format!("{name}.png"));
        let r = image::open(&png).ok().and_then(|i| encode(i.to_rgb8(), 1));
        let _ = std::fs::remove_dir_all(&tmp);
        if r.is_some() {
            return r;
        }
    }
    // ffmpeg can decode HEIF/AVIF/JXL stills in recent builds
    let ff = tools::ffmpeg()?;
    let mut c = Command::new(ff);
    c.args(["-hide_banner", "-loglevel", "error", "-i", path, "-frames:v", "1", "-vf"])
        .arg(format!("scale='min({s},iw)':'min({s},ih)':force_original_aspect_ratio=decrease", s = THUMB_SIZE))
        .args(["-q:v", "5", "-f", "image2pipe", "-vcodec", "mjpeg", "pipe:1"]);
    let o = tools::output_within(&mut c, HELPER_LIMIT)?;
    (o.stdout.len() > 100).then_some(o.stdout)
}

/// Audio gets a waveform tile instead of an icon: recognisable at a glance.
fn audio_thumb(path: &str, ext: &str) -> Option<Vec<u8>> {
    let (w, h) = (THUMB_SIZE, THUMB_SIZE * 9 / 16);
    let peaks = {
        let mut p = Vec::new();
        if matches!(ext, "wav" | "bwf" | "rf64") {
            if let Ok(f) = File::open(path) {
                let mut m = avmeta::AvMeta::default();
                if let Some(fmt) = avmeta::wav_parse(&f, &mut m) {
                    if fmt.format == 1 || fmt.format == 3 {
                        p = avmeta::wav_peaks(&f, &fmt, (w / 3) as usize);
                    }
                }
            }
        }
        if p.is_empty() {
            p = avmeta::ffmpeg_peaks(path, (w / 3) as usize);
        }
        p
    };
    if peaks.is_empty() {
        return None;
    }
    let max = peaks.iter().cloned().fold(0.05f32, f32::max);
    let mut img = RgbImage::from_pixel(w, h, image::Rgb([30, 33, 40]));
    let mid = h as f32 / 2.0;
    for (i, p) in peaks.iter().enumerate() {
        let amp = (p / max).sqrt() * (h as f32 * 0.42);
        let x0 = i as u32 * 3;
        for x in x0..(x0 + 2).min(w) {
            let (y0, y1) = ((mid - amp).max(0.0) as u32, (mid + amp).min(h as f32 - 1.0) as u32);
            for y in y0..=y1.max(y0) {
                img.put_pixel(x, y, image::Rgb([94, 200, 160]));
            }
        }
    }
    encode(img, 1)
}

// ------------------------------------------------------------------ large previews

/// Largest embedded JPEG (served as-is: no decode, no re-encode). Returns (bytes, orientation).
pub fn large_preview(path: &str) -> Option<(Vec<u8>, &'static str)> {
    let name = Path::new(path).file_name()?.to_string_lossy().to_string();
    let ext = media::ext_of(&name);
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" => {
            let mime = match ext.as_str() {
                "png" => "image/png",
                "gif" => "image/gif",
                "webp" => "image/webp",
                "bmp" => "image/bmp",
                _ => "image/jpeg",
            };
            return std::fs::read(path).ok().map(|b| (b, mime));
        }
        #[cfg(target_os = "macos")]
        "heic" | "heif" | "hif" | "avif" => return std::fs::read(path).ok().map(|b| (b, "image/heic")),
        _ => {}
    }
    if media::classify(&ext) == Kind::Raw {
        let f = File::open(path).ok()?;
        let ex = raw::extract(&f, &ext);
        if let Some(c) = ex.candidates.last().filter(|c| c.w.max(c.h) >= 1200) {
            let bytes = raw::read_candidate(&f, &ex, c).ok()?;
            return Some((bytes, "image/jpeg"));
        }
        // Tiny or no embedded preview (some DNGs): let the OS raw engine render one.
        #[cfg(target_os = "macos")]
        if let Some(b) = os_render(path, 2400) {
            return Some((b, "image/jpeg"));
        }
        let c = ex.candidates.last()?;
        return raw::read_candidate(&f, &ex, c).ok().map(|b| (b, "image/jpeg"));
    }
    // TIFF / HEIF elsewhere / others: render a big JPEG
    let img = image::open(path).ok()?;
    let img = img.thumbnail(3000, 3000).to_rgb8();
    let mut out = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88);
    DynamicImage::ImageRgb8(img).write_with_encoder(enc).ok()?;
    Some((out, "image/jpeg"))
}

// ------------------------------------------------------------------ video proxies

/// Produce something the webview can play. Remux when the codec is already H.264/HEVC
/// (seconds, lossless), otherwise transcode with the hardware encoder when available.
pub fn video_proxy(path: &str) -> Result<String, String> {
    let ff = tools::ffmpeg().ok_or("ffmpeg not found: install ffmpeg to preview this format")?;
    let key = cache_key(path).ok_or("cannot stat file")?;
    let out = get().cache_dir.join("proxies").join(format!("{key}.mp4"));
    if out.is_file() {
        crate::cache::touch(&out);
        return Ok(out.to_string_lossy().into());
    }
    let tmp = out.with_extension("part.mp4");
    let codec = avmeta::video_codec_ffprobe(path).unwrap_or_default();
    let mut c = Command::new(ff);
    c.args(["-hide_banner", "-loglevel", "error", "-y", "-i", path, "-map", "0:v:0", "-map", "0:a:0?"]);
    match codec.as_str() {
        "h264" => {
            c.args(["-c:v", "copy"]);
        }
        "hevc" => {
            c.args(["-c:v", "copy", "-tag:v", "hvc1"]);
        }
        _ => {
            if cfg!(target_os = "macos") {
                c.args(["-c:v", "h264_videotoolbox", "-b:v", "12M", "-pix_fmt", "yuv420p"]);
            } else {
                c.args(["-c:v", "libx264", "-preset", "ultrafast", "-crf", "23", "-pix_fmt", "yuv420p"]);
            }
            c.args(["-vf", "scale=-2:'min(1080,ih)'"]);
        }
    }
    c.args(["-c:a", "aac", "-b:a", "160k", "-ac", "2", "-movflags", "+faststart", "-f", "mp4"]).arg(&tmp);
    let st = tools::quiet(&mut c).status().map_err(|e| e.to_string())?;
    if !st.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("ffmpeg could not read this {codec} file"));
    }
    std::fs::rename(&tmp, &out).map_err(|e| e.to_string())?;
    Ok(out.to_string_lossy().into())
}
