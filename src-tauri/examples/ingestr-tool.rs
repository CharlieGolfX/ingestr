//! Headless harness for the engine: scanning, previews and ingest benchmarks.
//!
//!   cargo run --release --example ingestr-tool -- scan <dir>
//!   cargo run --release --example ingestr-tool -- thumbs <dir> <outdir>
//!   cargo run --release --example ingestr-tool -- ingest <src> <dest> [dest2 ...] [--verify none|size|hash] [--hash xxh64|xxh3|md5|sha1] [--parallel N] [--check-existing]
//!   cargo run --release --example ingestr-tool -- ratings <dir>       (in-camera ratings)
//!   cargo run --release --example ingestr-tool -- where <name>        (copies from the history)

use ingestr_lib::{history, ingest, media, mhl, preview, ratings, raw, scan, volumes};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let tmp = std::env::temp_dir().join("ingestr-tool");
    history::init(tmp.join("data"));
    preview::init(tmp.join("cache"));
    match args.first().map(String::as_str) {
        Some("scan") => {
            let r = scan::scan(&args[1], "", true).unwrap();
            for f in &r.files {
                println!("{:8?} {:>12} {:<40} sidecars={} pair={:?} ingested={} copies={}", f.kind, f.size, f.rel, f.sidecars.len(), f.pair, f.ingested, f.copies);
            }
            for d in &r.folders {
                println!("folder {:<30} media={} bytes={}", d.rel, d.media, d.bytes);
            }
            println!("{} files in {} ms", r.files.len(), r.millis);
        }
        Some("volumes") => {
            for v in volumes::list() {
                println!("{:<10} {:<20} {:<28} fs={:<6} ejectable={} hint={:?}", v.kind, v.name, v.mount, v.fs, v.ejectable, v.hint);
            }
        }
        Some("verify") => {
            let r = mhl::verify(std::path::Path::new(&args[1]), |_| {}).unwrap();
            println!(
                "{} ({}): {} files, ok={} changed={} missing={} unsupported={}",
                r.list,
                r.kind,
                r.files_total,
                r.ok,
                r.changed.len(),
                r.missing.len(),
                r.unsupported
            );
            for c in &r.changed {
                println!("CHANGED {c:?}");
            }
            for m in &r.missing {
                println!("MISSING {m:?}");
            }
            if !r.changed.is_empty() || !r.missing.is_empty() {
                std::process::exit(2);
            }
        }
        Some("thumbs") => {
            let r = scan::scan(&args[1], "", true).unwrap();
            let out = std::path::PathBuf::from(&args[2]);
            std::fs::create_dir_all(&out).unwrap();
            let _ = std::fs::remove_dir_all(tmp.join("cache/thumbs"));
            std::fs::create_dir_all(tmp.join("cache/thumbs")).unwrap();
            for f in r.files.iter().filter(|f| f.kind != media::Kind::Other) {
                let t = Instant::now();
                let (tx, rx) = mpsc::channel();
                preview::get().request(f.path.clone(), Box::new(move |b| tx.send(b).unwrap()));
                let b = rx.recv().unwrap();
                let ms = t.elapsed().as_millis();
                let meta = if matches!(f.kind, media::Kind::Raw | media::Kind::Photo) {
                    let file = std::fs::File::open(&f.path).unwrap();
                    let ex = raw::extract(&file, &f.ext);
                    format!("{:?} {:?} o={} {:?} cands={:?}", ex.meta.make, ex.meta.model, ex.meta.orientation, ex.meta.exposure, ex.candidates.iter().map(|c| (c.w, c.h)).collect::<Vec<_>>())
                } else {
                    String::new()
                };
                match b {
                    Some(b) => {
                        std::fs::write(out.join(format!("{}.jpg", f.name)), b.as_slice()).unwrap();
                        println!("OK   {:>5} ms {:>7} B  {}  {}", ms, b.len(), f.name, meta);
                    }
                    None => println!("FAIL {:>5} ms           {}  {}", ms, f.name, meta),
                }
            }
        }
        Some("ingest") => {
            let src = args[1].clone();
            let mut dests = Vec::new();
            let (mut verify, mut hash, mut parallel) = ("hash".to_string(), "xxh64".to_string(), 2usize);
            let mut check_existing = false;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--verify" => {
                        verify = args[i + 1].clone();
                        i += 1
                    }
                    "--hash" => {
                        hash = args[i + 1].clone();
                        i += 1
                    }
                    "--check-existing" => check_existing = true,
                    "--parallel" => {
                        parallel = args[i + 1].parse().unwrap();
                        i += 1
                    }
                    d => dests.push(d.to_string()),
                }
                i += 1;
            }
            let r = scan::scan(&src, "", true).unwrap();
            let mut files = Vec::new();
            for f in &r.files {
                files.push(ingest::IngestFile { src: f.path.clone(), rel: format!("job/{}", f.rel), record: true });
                for s in &f.sidecars {
                    let rel = std::path::Path::new(s).strip_prefix(&src).unwrap().to_string_lossy().to_string();
                    files.push(ingest::IngestFile { src: s.clone(), rel: format!("job/{rel}"), record: false });
                }
            }
            let total: u64 = files.iter().map(|f| std::fs::metadata(&f.src).unwrap().len()).sum();
            let (tx, rx) = mpsc::channel::<serde_json::Value>();
            let tx = std::sync::Mutex::new(tx);
            let emit: ingest::Emit = Arc::new(move |name: &str, v: serde_json::Value| {
                match name {
                    "ingest-done" => tx.lock().unwrap().send(v).unwrap(),
                    "ingest-file" if v["status"] != "done" && v["status"] != "skipped" => eprintln!("file: {v}"),
                    "ingest-progress" => eprint!(
                        "\r{:>6.0} MB/s  copied {:>6} MB  verified {:>6} MB   ",
                        v["speed"].as_f64().unwrap_or(0.0) / 1e6,
                        v["copied"].as_u64().unwrap_or(0) / 1_000_000,
                        v["verified"].as_u64().unwrap_or(0) / 1_000_000
                    ),
                    _ => {}
                }
            });
            let t = Instant::now();
            ingest::start(
                emit,
                ingest::IngestRequest {
                    job_id: "bench".into(),
                    label: "bench".into(),
                    source_root: src.clone(),
                    files,
                    destinations: dests.clone(),
                    verify,
                    hash,
                    parallel,
                    skip_existing: true,
                    check_existing,
                    mhl: true,
                    mhl_format: "asc".into(),
                    xmp: vec![],
                    report_rel: "job".into(),
                },
            )
            .unwrap();
            let done = rx.recv().unwrap();
            let s = t.elapsed().as_secs_f64();
            eprintln!();
            println!("{done}");
            println!("{:.2} GB to {} destination(s) in {:.2}s = {:.0} MB/s source throughput", total as f64 / 1e9, dests.len(), s, total as f64 / 1e6 / s);
        }
        Some("ratings") => {
            let r = scan::scan(&args[1], "", true).unwrap();
            for f in &r.files {
                println!("{:<40} {:?}", f.rel, ratings::read(std::path::Path::new(&f.path)));
            }
        }
        Some("where") => {
            for h in history::get().search(&args[1], 50) {
                println!("{} ({} bytes, ingested {})", h.name, h.size, h.ingested_at);
                for c in &h.copies {
                    println!("  {:<8} verified={:<5} {}", c.state, c.verified, c.path);
                }
            }
        }
        _ => eprintln!("usage: ingestr-tool scan|volumes|verify|thumbs|ingest|ratings|where ..."),
    }
}
