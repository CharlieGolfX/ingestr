//! After-ingest steps: proxy paths, real proxy encodes (when ffmpeg is installed) and the
//! hand-off script environment.

use ingestr_lib::ingest::Emit;
use ingestr_lib::postprocess::{self, HandOff, ProxyRequest};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("ingestr-post-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn proxies_mirror_the_ingest_folder() {
    let p = postprocess::proxy_path("/dest", "2026-12-16_Job/A001", "2026-12-16_Job/A001/PRIVATE/M4ROOT/CLIP/C0001.MP4", "h264");
    assert_eq!(p, PathBuf::from("/dest/2026-12-16_Job/A001/Proxies/PRIVATE/M4ROOT/CLIP/C0001.mp4"));
    let p = postprocess::proxy_path("/dest", "", "A001/C0001.MXF", "prores");
    assert_eq!(p, PathBuf::from("/dest/Proxies/A001/C0001.mov"));
}

#[test]
fn makes_real_proxies_with_ffmpeg() {
    let Some(ff) = ingestr_lib::tools::ffmpeg() else {
        eprintln!("ffmpeg not installed: skipping");
        return;
    };
    let d = tmp("proxy");
    std::fs::create_dir_all(d.join("Job/CLIP")).unwrap();
    // A 1-second 4K test clip.
    let st = std::process::Command::new(ff)
        .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=3840x2160:rate=25:duration=1", "-c:v", "mpeg4"])
        .arg(d.join("Job/CLIP/C0001.MOV"))
        .status()
        .unwrap();
    assert!(st.success());
    std::fs::write(d.join("Job/CLIP/broken.MP4"), b"not a video").unwrap();

    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let emit: Emit = Arc::new(move |name: &str, v: serde_json::Value| {
        if name == "proxy-done" {
            let _ = tx.lock().unwrap().send(v);
        }
    });
    postprocess::start_proxies(
        emit,
        ProxyRequest {
            task_id: "t1".into(),
            dest_root: d.to_string_lossy().into(),
            folder_rel: "Job".into(),
            rels: vec!["Job/CLIP/C0001.MOV".into(), "Job/CLIP/broken.MP4".into()],
            format: "h264".into(),
        },
    )
    .unwrap();
    let done = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(done["ok"], 1, "{done}");
    assert_eq!(done["failed"], 1, "a file ffmpeg can't read is reported, not fatal");
    let out = d.join("Job/Proxies/CLIP/C0001.mp4");
    assert!(out.metadata().unwrap().len() > 1000);
    let probe = std::process::Command::new(ingestr_lib::tools::ffprobe().unwrap())
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=height", "-of", "csv=p=0"])
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "1080", "scaled down to 1080 lines");
    let _ = std::fs::remove_dir_all(&d);
}

#[cfg(unix)]
#[test]
fn hand_off_script_gets_the_ingest_folder() {
    let d = tmp("script");
    let out = d.join("env.txt");
    let errors = postprocess::hand_off(&HandOff {
        folders: vec![d.to_string_lossy().into(), "/other".into()],
        reports: vec!["/r.csv".into()],
        label: "Wedding_A001".into(),
        files: 12,
        reveal: false,
        open_with: String::new(),
        script: format!("echo \"$INGESTR_FOLDER|$INGESTR_LABEL|$INGESTR_FILES|$PWD\" > '{}'", out.display()),
    });
    assert!(errors.is_empty(), "{errors:?}");
    let t0 = Instant::now();
    while !out.exists() && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(100));
    let got = std::fs::read_to_string(&out).unwrap();
    let real = d.canonicalize().unwrap();
    assert!(got.starts_with(&format!("{}|Wedding_A001|12|", d.display())), "{got}");
    assert!(got.trim().ends_with(&real.display().to_string()) || got.trim().ends_with(&d.display().to_string()), "runs in the folder: {got}");
    let _ = std::fs::remove_dir_all(&d);
}
