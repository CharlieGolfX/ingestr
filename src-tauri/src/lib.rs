pub mod avmeta;
pub mod cache;
pub mod devices;
pub mod hashing;
pub mod history;
pub mod ingest;
pub mod journal;
pub mod media;
pub mod mhl;
pub mod postprocess;
mod menu;
pub mod preview;
pub mod ratings;
pub mod raw;
pub mod scan;
pub mod shot;
pub mod source;
pub mod tools;
mod updates;
pub mod volumes;

use serde::Serialize;
use std::fs::File;
use std::path::Path;
use std::time::Duration;
use tauri::http::Response;
use tauri::{Emitter, Manager};

pub fn human(b: u64) -> String {
    let u = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1000.0 && i < u.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    format!("{v:.1} {}", u[i])
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())
}

// ------------------------------------------------------------------ commands

#[tauri::command]
async fn list_volumes() -> Result<Vec<volumes::Volume>, String> {
    blocking(volumes::list).await
}

#[tauri::command]
async fn scan_path(path: String, rel: Option<String>, recursive: bool) -> Result<scan::ScanResult, String> {
    blocking(move || scan::scan(&path, rel.as_deref().unwrap_or(""), recursive)).await?
}

/// Largest file on a phone/camera that is copied over just to show its details.
const DEVICE_DETAIL_LIMIT: u64 = 400 * 1024 * 1024;

/// A real file for `path`: the path itself, or for a file on a device a local copy (kept in the
/// preview cache). None when it is on a device and bigger than `max`.
fn local_file(path: &str, max: u64) -> Result<Option<String>, String> {
    if !source::is_device(path) {
        return Ok(Some(path.to_string()));
    }
    let (size, _) = source::meta(path).ok_or("The file is no longer on the device.")?;
    if size > max {
        return Ok(None);
    }
    devices::local_copy(path).map(|p| Some(p.to_string_lossy().to_string()))
}

#[tauri::command]
async fn photo_meta(path: String) -> Result<raw::PhotoMeta, String> {
    blocking(move || {
        let Some(path) = local_file(&path, DEVICE_DETAIL_LIMIT)? else { return Ok(raw::PhotoMeta::default()) };
        let ext = media::ext_of(&path);
        let f = File::open(&path).map_err(|e| e.to_string())?;
        let ex = raw::extract(&f, &ext);
        let mut m = ex.meta;
        if m.width.is_none() {
            if let Some(c) = ex.candidates.last() {
                if c.w > 0 {
                    m.width = Some(c.w);
                    m.height = Some(c.h);
                }
            }
        }
        Ok(m)
    })
    .await?
}

#[tauri::command]
async fn av_meta(path: String) -> Result<avmeta::AvMeta, String> {
    blocking(move || {
        let Some(path) = local_file(&path, DEVICE_DETAIL_LIMIT)? else { return Ok(avmeta::AvMeta::default()) };
        let ext = media::ext_of(&path);
        let f = File::open(&path).map_err(|e| e.to_string())?;
        if matches!(ext.as_str(), "wav" | "bwf" | "rf64") {
            let mut m = avmeta::AvMeta::default();
            if avmeta::wav_parse(&f, &mut m).is_some() {
                return Ok(m);
            }
        }
        if matches!(ext.as_str(), "mp4" | "mov" | "m4v" | "m4a" | "lrv" | "insv" | "3gp" | "crm") {
            if let Some(mut m) = avmeta::mp4_meta(&f) {
                if m.codec.is_some() || m.audio_codec.is_some() {
                    if m.timecode.is_none() {
                        if let Some(p) = avmeta::ffprobe_meta(&path) {
                            m.timecode = p.timecode;
                        }
                    }
                    return Ok(m);
                }
            }
        }
        Ok(avmeta::ffprobe_meta(&path).unwrap_or_default())
    })
    .await?
}

#[tauri::command]
async fn audio_peaks(path: String, buckets: usize) -> Result<Vec<f32>, String> {
    blocking(move || {
        // long recordings on a device get their waveform after ingest
        let Some(path) = local_file(&path, DEVICE_DETAIL_LIMIT).ok().flatten() else { return Vec::new() };
        let ext = media::ext_of(&path);
        if matches!(ext.as_str(), "wav" | "bwf" | "rf64") {
            if let Ok(f) = File::open(&path) {
                let mut m = avmeta::AvMeta::default();
                if let Some(w) = avmeta::wav_parse(&f, &mut m) {
                    if w.format == 1 || w.format == 3 {
                        return avmeta::wav_peaks(&f, &w, buckets);
                    }
                }
            }
        }
        avmeta::ffmpeg_peaks(&path, buckets)
    })
    .await
}

#[derive(Serialize)]
struct VideoSource {
    path: String,
    proxy: bool,
}

/// Returns a path the webview can play: the original when possible, a cached proxy otherwise.
#[tauri::command]
async fn video_source(path: String, force_proxy: bool) -> Result<VideoSource, String> {
    // a clip on a phone/camera is played from a local copy (fetched once, then cached)
    let path = if source::is_device(&path) { blocking(move || devices::local_copy(&path)).await??.to_string_lossy().to_string() } else { path };
    let ext = media::ext_of(&path);
    if !force_proxy && media::video_direct_playable(&ext) {
        return Ok(VideoSource { path, proxy: false });
    }
    let p = blocking(move || preview::video_proxy(&path)).await??;
    Ok(VideoSource { path: p, proxy: true })
}

#[tauri::command]
fn prefetch_thumbs(paths: Vec<String>) {
    preview::get().prefetch(paths);
}

#[tauri::command]
fn clear_prefetch() {
    preview::get().clear_prefetch();
}

#[tauri::command]
async fn start_ingest(app: tauri::AppHandle, req: ingest::IngestRequest) -> Result<(), String> {
    // off the async threads: sizes come from the source, which may be a slow device
    blocking(move || launch_ingest(app, req)).await?
}

fn launch_ingest(app: tauri::AppHandle, req: ingest::IngestRequest) -> Result<(), String> {
    let emit: ingest::Emit = std::sync::Arc::new(move |name: &str, v: serde_json::Value| {
        let _ = app.emit(name, v);
    });
    ingest::start(emit, req)
}

/// Interrupted ingests from an earlier session (crash or quit mid-ingest).
#[tauri::command]
async fn pending_jobs() -> Result<Vec<ingest::IngestRequest>, String> {
    blocking(journal::pending).await
}

/// Re-run an interrupted ingest. Files that are already verified at the destination are
/// skipped, so only what was missing gets copied.
#[tauri::command]
async fn resume_job(app: tauri::AppHandle, job_id: String) -> Result<ingest::IngestRequest, String> {
    blocking(move || resume(app, job_id)).await?
}

fn resume(app: tauri::AppHandle, job_id: String) -> Result<ingest::IngestRequest, String> {
    let mut req = journal::load(&job_id).ok_or("This interrupted ingest can no longer be found")?;
    if let Some(missing) = req.files.iter().find(|f| source::meta(&f.src).is_none()) {
        let src = if req.source_root.is_empty() { missing.src.clone() } else { req.source_root.clone() };
        return Err(format!("Can't resume yet: {src} is not available. Insert the card or connect the drive, then try again."));
    }
    req.skip_existing = true;
    let out = req.clone();
    launch_ingest(app, req)?;
    Ok(out)
}

#[tauri::command]
async fn discard_job(job_id: String) -> Result<usize, String> {
    blocking(move || journal::discard(&job_id)).await
}

#[tauri::command]
async fn find_partials(roots: Vec<String>) -> Result<Vec<journal::Partial>, String> {
    if ingest::running_jobs() > 0 {
        return Err("Wait until running ingests finish: their unfinished files are in use.".into());
    }
    blocking(move || journal::find_partials(&roots)).await
}

#[tauri::command]
async fn remove_partials(paths: Vec<String>) -> Result<usize, String> {
    if ingest::running_jobs() > 0 {
        return Err("Wait until running ingests finish: their unfinished files are in use.".into());
    }
    blocking(move || journal::remove_partials(&paths)).await
}

/// Re-check a backup against a hash list (MHL, ASC MHL or Ingestr CSV). Progress is sent
/// as "verify-progress" events.
#[tauri::command]
async fn verify_backup(app: tauri::AppHandle, path: String) -> Result<mhl::VerifyResult, String> {
    blocking(move || mhl::verify(Path::new(&path), |p| {
        let _ = app.emit("verify-progress", p);
    }))
    .await?
}

#[tauri::command]
fn cancel_verify() {
    mhl::cancel_verify();
}

/// Hand a finished ingest to another app or a script. Returns problems to show.
#[tauri::command]
fn hand_off(h: postprocess::HandOff) -> Vec<String> {
    postprocess::hand_off(&h)
}

#[tauri::command]
fn make_proxies(app: tauri::AppHandle, req: postprocess::ProxyRequest) -> Result<(), String> {
    let emit: ingest::Emit = std::sync::Arc::new(move |name: &str, v: serde_json::Value| {
        let _ = app.emit(name, v);
    });
    postprocess::start_proxies(emit, req)
}

#[tauri::command]
fn cancel_proxies(task_id: String) {
    postprocess::cancel_proxies(&task_id);
}

#[tauri::command]
async fn cache_usage() -> Result<cache::Usage, String> {
    blocking(cache::usage).await
}

#[tauri::command]
fn set_cache_limit(bytes: u64) {
    cache::set_limit(bytes);
}

#[tauri::command]
async fn clear_cache() -> Result<u64, String> {
    blocking(cache::clear).await
}

#[tauri::command]
fn cancel_ingest(job_id: String) {
    ingest::cancel(&job_id);
}

#[tauri::command]
fn pause_ingest(job_id: String, paused: bool) {
    ingest::pause(&job_id, paused);
}

#[tauri::command]
async fn eject(mount: String) -> Result<(), String> {
    blocking(move || volumes::eject(&mount)).await?
}

#[tauri::command]
fn connect_server(url: String) -> Result<(), String> {
    volumes::connect_server(&url)
}

#[derive(Serialize)]
struct PathInfo {
    exists: bool,
    total: u64,
    free: u64,
    fs: String,
    network: bool,
    writable: bool,
}

#[tauri::command]
async fn path_info(path: String) -> Result<PathInfo, String> {
    blocking(move || {
        let p = Path::new(&path);
        let exists = p.is_dir();
        let fs = if exists { volumes::fs_type(p) } else { String::new() };
        let writable = exists && {
            let probe = p.join(format!(".ingestr-write-test-{}", std::process::id()));
            let ok = std::fs::write(&probe, b"x").is_ok();
            let _ = std::fs::remove_file(&probe);
            ok
        };
        PathInfo {
            exists,
            total: if exists { fs4::total_space(p).unwrap_or(0) } else { 0 },
            free: if exists { fs4::available_space(p).unwrap_or(0) } else { 0 },
            network: volumes::is_network_fs(&fs) || path.starts_with("\\\\"),
            fs,
            writable,
        }
    })
    .await
}

#[tauri::command]
fn reveal(path: String) -> Result<(), String> {
    use std::process::Command;
    if source::is_device(&path) {
        return Err("Files on a connected phone or camera can't be shown in the file manager. Ingest them first.".into());
    }
    let r = if cfg!(target_os = "macos") {
        Command::new("/usr/bin/open").args(["-R", &path]).status()
    } else if cfg!(windows) {
        Command::new("explorer").arg(format!("/select,{path}")).status()
    } else {
        let dir = Path::new(&path).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or(path.clone());
        Command::new("xdg-open").arg(dir).status()
    };
    r.map(|_| ()).map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct ToolStatus {
    ffmpeg: Option<String>,
    ffprobe: Option<String>,
    platform: &'static str,
    /// this build can update itself (cargo feature "updater")
    updates: bool,
}

#[cfg(feature = "updater")]
fn updater_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry, tauri_plugin_updater::Config> {
    tauri_plugin_updater::Builder::new().build()
}

/// Placeholder so the builder chain is the same with and without the "updater" feature.
#[cfg(not(feature = "updater"))]
fn updater_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry, ()> {
    tauri::plugin::Builder::new("no-updater").build()
}

/// Use a specific ffmpeg (None = find it automatically again).
#[tauri::command]
fn set_ffmpeg(path: Option<String>) -> Result<ToolStatus, String> {
    tools::choose_ffmpeg(path.as_deref())?;
    Ok(tool_status())
}

#[tauri::command]
fn tool_status() -> ToolStatus {
    ToolStatus {
        ffmpeg: tools::ffmpeg().map(|p| p.to_string_lossy().into()),
        ffprobe: tools::ffprobe().map(|p| p.to_string_lossy().into()),
        platform: std::env::consts::OS,
        updates: cfg!(feature = "updater"),
    }
}

/// Ratings set in the camera (or in a sidecar on the card), for the files that have one.
#[tauri::command]
async fn read_ratings(paths: Vec<String>) -> Result<std::collections::HashMap<String, i32>, String> {
    blocking(move || paths.into_iter().filter_map(|p| ratings::read(Path::new(&p)).filter(|r| *r != 0).map(|r| (p, r))).collect()).await
}

/// When photos were taken (EXIF), for the ones that say.
#[tauri::command]
async fn shot_dates(paths: Vec<String>) -> Result<std::collections::HashMap<String, String>, String> {
    blocking(move || shot::read_all(paths)).await
}

/// "Where is this clip?": ingested files whose name contains `query`, with their copies.
#[tauri::command]
async fn search_history(query: String, limit: Option<usize>) -> Result<Vec<history::Hit>, String> {
    blocking(move || history::get().search(&query, limit.unwrap_or(200))).await
}

#[tauri::command]
fn clear_history() {
    history::get().clear();
}

// ------------------------------------------------------------------ protocols

fn uri_path(uri: &tauri::http::Uri) -> String {
    let p = uri.path().trim_start_matches('/');
    percent_encoding::percent_decode_str(p).decode_utf8_lossy().to_string()
}

fn not_found() -> Response<Vec<u8>> {
    Response::builder().status(404).header("Access-Control-Allow-Origin", "*").body(Vec::new()).unwrap()
}

fn image_response(bytes: Vec<u8>, mime: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(200)
        .header("Content-Type", mime)
        .header("Cache-Control", "max-age=31536000, immutable")
        .header("Access-Control-Allow-Origin", "*")
        .body(bytes)
        .unwrap()
}

// ------------------------------------------------------------------ app

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(updater_plugin())
        .menu(menu::build)
        .on_menu_event(|app, event| menu::on_event(app, event.id().as_ref()))
        .register_asynchronous_uri_scheme_protocol("thumb", |_ctx, request, responder| {
            let path = uri_path(request.uri());
            preview::get().request(
                path,
                Box::new(move |res| {
                    responder.respond(match res {
                        Some(b) => image_response(b.as_ref().clone(), "image/jpeg"),
                        None => not_found(),
                    })
                }),
            );
        })
        .register_asynchronous_uri_scheme_protocol("preview", |_ctx, request, responder| {
            let path = uri_path(request.uri());
            std::thread::spawn(move || {
                let path = local_file(&path, u64::MAX).ok().flatten().unwrap_or(path);
                responder.respond(match preview::large_preview(&path) {
                    Some((b, mime)) => image_response(b, mime),
                    None => not_found(),
                })
            });
        })
        .setup(|app| {
            let cache = app.path().app_cache_dir().unwrap_or_else(|_| std::env::temp_dir().join("ingestr"));
            let data = app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir().join("ingestr"));
            preview::init(cache.clone());
            devices::init(cache.clone());
            #[cfg(target_os = "macos")]
            {
                let h = app.handle().clone();
                devices::mac::start(std::sync::Arc::new(move |f: Box<dyn FnOnce() + Send>| {
                    let _ = h.run_on_main_thread(f);
                }));
                // diagnostics: list every device a few seconds after startup
                if std::env::var_os("INGESTR_DEVICE_DIAG").is_some() {
                    std::thread::spawn(|| {
                        for _ in 0..if std::env::var_os("INGESTR_DEVICE_DIAG_INGEST").is_some() { 1 } else { 3 } {
                            std::thread::sleep(std::time::Duration::from_secs(5));
                            for d in devices::list() {
                                let files = devices::files(&d.id).unwrap_or_default();
                                // debug builds: a verified test ingest of a few files into a folder
                                #[cfg(debug_assertions)]
                                if let Some(dest) = std::env::var_os("INGESTR_DEVICE_DIAG_INGEST") {
                                    let req = ingest::IngestRequest {
                                        job_id: format!("diag-{}", d.id),
                                        label: "diag".into(),
                                        source_root: devices::root_of(&d.id),
                                        files: files.iter().take(3).map(|f| ingest::IngestFile { src: format!("{}/{}", devices::root_of(&d.id), f.rel), rel: f.rel.clone(), record: false }).collect(),
                                        destinations: vec![dest.to_string_lossy().to_string()],
                                        verify: "hash".into(),
                                        hash: "xxh64".into(),
                                        parallel: 2,
                                        skip_existing: true,
                                        check_existing: false,
                                        mhl: true,
                                        mhl_format: "asc".into(),
                                        report_rel: "".into(),
                                        xmp: vec![],
                                    };
                                    let emit: ingest::Emit = std::sync::Arc::new(|name: &str, v: serde_json::Value| {
                                        if name == "ingest-done" || (name == "ingest-file" && v["status"] != "done") {
                                            eprintln!("[devices] diag ingest {name}: {v}");
                                        }
                                    });
                                    if let Err(e) = ingest::start(emit, req) {
                                        eprintln!("[devices] diag ingest failed to start: {e}");
                                    }
                                }
                                let _ = files;
                            }
                        }
                    });
                }
            }
            cache::init(cache);
            journal::init(data.join("jobs"));
            history::init(data);

            // Volume watcher: emits whenever cards/shares come or go (+ periodic free-space refresh).
            let handle = app.handle().clone();
            std::thread::Builder::new().name("volumes".into()).spawn(move || {
                let mut last_sig = String::new();
                let mut ticks = 0u32;
                loop {
                    let v = volumes::list();
                    let sig: String = v.iter().map(|x| format!("{}|{}|{};", x.id, x.kind, x.name)).collect();
                    if sig != last_sig || ticks % 10 == 0 {
                        let _ = handle.emit("volumes", &v);
                        last_sig = sig;
                    }
                    ticks = ticks.wrapping_add(1);
                    std::thread::sleep(Duration::from_millis(1000));
                }
            })?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_volumes,
            scan_path,
            photo_meta,
            av_meta,
            audio_peaks,
            video_source,
            prefetch_thumbs,
            clear_prefetch,
            start_ingest,
            cancel_ingest,
            pause_ingest,
            pending_jobs,
            resume_job,
            discard_job,
            find_partials,
            remove_partials,
            verify_backup,
            cancel_verify,
            hand_off,
            search_history,
            read_ratings,
            shot_dates,
            set_ffmpeg,
            updates::check_update,
            updates::install_update,
            cache_usage,
            set_cache_limit,
            clear_cache,
            make_proxies,
            cancel_proxies,
            eject,
            connect_server,
            path_info,
            reveal,
            tool_status,
            clear_history
        ])
        .build(tauri::generate_context!())
        .expect("error while building Ingestr")
        .run(|app, event| match event {
            // ⌘Q, File › Quit, or the last window closing while an ingest runs: ask first.
            tauri::RunEvent::ExitRequested { api, .. } if menu::should_block_quit() => {
                api.prevent_exit();
                menu::confirm_quit(app);
            }
            tauri::RunEvent::WindowEvent { event: tauri::WindowEvent::CloseRequested { api, .. }, .. } if menu::should_block_quit() => {
                api.prevent_close();
                menu::confirm_quit(app);
            }
            _ => {}
        });
}
