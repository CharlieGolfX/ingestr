//! Phones and cameras connected over USB (MTP/PTP): a folder registered as a device goes
//! through the same code as a real one (virtual `mtp://` paths, chunked reads, no real file
//! paths), so scanning, ratings, history and verified ingest are tested end to end.

use ingestr_lib::devices::{self, FolderDevice};
use ingestr_lib::ingest::{self, IngestFile, IngestRequest};
use ingestr_lib::{history, journal, ratings, scan, source};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, Once};
use std::time::Duration;

static INIT: Once = Once::new();
static N: AtomicUsize = AtomicUsize::new(0);

fn init() {
    INIT.call_once(|| {
        let d = std::env::temp_dir().join(format!("ingestr-devtest-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        history::init(d.join("data"));
        journal::init(d.join("jobs"));
        devices::init(d.join("cache"));
    });
}

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!("ingestr-dev-{}-{tag}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
    fn s(&self) -> String {
        self.0.to_string_lossy().to_string()
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(p: &Path, len: usize, seed: u8) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let data: Vec<u8> = (0..len).map(|i| ((i * 7 + i / 251) as u8).wrapping_add(seed)).collect();
    std::fs::write(p, data).unwrap();
    // a capture time in the past, as on a real phone
    std::fs::File::options().write(true).open(p).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(86_400)).unwrap();
}

/// A phone-like folder registered as a connected device; returns it and its root path.
fn phone(tag: &str) -> (Tmp, String) {
    init();
    let t = Tmp::new(tag);
    write(&t.path("DCIM/Camera/IMG_0001.JPG"), 300_000, 1);
    write(&t.path("DCIM/Camera/IMG_0002.DNG"), 900_000, 2);
    write(&t.path("DCIM/Camera/IMG_0002.JPG"), 200_000, 3);
    // bigger than one device read, so the copy takes several chunks
    write(&t.path("DCIM/Camera/VID_0003.MP4"), devices::READ_CHUNK * 2 + 12_345, 4);
    std::fs::write(t.path("DCIM/Camera/IMG_0002.xmp"), r#"<x:xmpmeta><rdf:RDF><rdf:Description xmp:Rating="4"/></rdf:RDF></x:xmpmeta>"#).unwrap();
    write(&t.path("Android/data/app.cache"), 1000, 9);
    let dev = FolderDevice::new(&format!("Pixel {tag}"), &t.0);
    let root = devices::root_of(&dev.id);
    devices::register(Arc::new(dev));
    (t, root)
}

fn run(r: IngestRequest) -> serde_json::Value {
    let (tx, rx) = mpsc::channel::<serde_json::Value>();
    let tx = Mutex::new(tx);
    let emit: ingest::Emit = Arc::new(move |name: &str, v: serde_json::Value| {
        if name == "ingest-done" {
            let _ = tx.lock().unwrap().send(v);
        }
    });
    ingest::start(emit, r).expect("ingest should start");
    rx.recv_timeout(Duration::from_secs(60)).expect("ingest should finish")
}

fn request(id: &str, root: &str, files: &[&scan::FileEntry], dests: &[&Tmp]) -> IngestRequest {
    let mut list = Vec::new();
    for f in files {
        list.push(IngestFile { src: f.path.clone(), rel: format!("job/{}", f.rel), record: true });
        for s in &f.sidecars {
            let rel = s.strip_prefix(&format!("{root}/")).unwrap().to_string();
            list.push(IngestFile { src: s.clone(), rel: format!("job/{rel}"), record: false });
        }
    }
    IngestRequest {
        job_id: id.into(),
        label: id.into(),
        source_root: root.into(),
        files: list,
        destinations: dests.iter().map(|d| d.s()).collect(),
        verify: "hash".into(),
        hash: "xxh64".into(),
        parallel: 2,
        skip_existing: true,
        check_existing: false,
        mhl: true,
        mhl_format: "both".into(),
        report_rel: "job".into(),
        xmp: vec![],
    }
}

#[test]
fn a_device_is_listed_and_scanned_like_a_card() {
    let (_t, root) = phone("scan");
    let (id, _) = devices::split(&root).unwrap();
    assert!(devices::list().iter().any(|d| d.id == id));
    let vols = ingestr_lib::volumes::list();
    let v = vols.iter().find(|v| v.mount == root).expect("device shows up as a source");
    assert_eq!(v.kind, "camera");

    let r = scan::scan(&root, "", true).unwrap();
    let names: Vec<&str> = r.files.iter().map(|f| f.name.as_str()).collect();
    assert!(names.contains(&"IMG_0001.JPG") && names.contains(&"VID_0003.MP4"));
    assert!(!names.iter().any(|n| n.ends_with(".xmp")), "sidecars travel with their photo: {names:?}");
    let dng = r.files.iter().find(|f| f.name == "IMG_0002.DNG").unwrap();
    assert_eq!(dng.pair.as_deref(), Some("IMG_0002.JPG"), "RAW+JPEG pair");
    assert_eq!(dng.sidecars.len(), 1);
    assert!(dng.path.starts_with("mtp://") && dng.sidecars[0].starts_with("mtp://"));
    assert_eq!(dng.rel, "DCIM/Camera/IMG_0002.DNG");
    assert!(dng.mtime > 0);
    assert!(r.folders.iter().any(|f| f.rel == "DCIM/Camera" && f.media == 4));

    // ratings: from the sidecar on the device
    assert_eq!(ratings::read(Path::new(&dng.path)), Some(4));
}

#[test]
fn reads_from_a_device_match_the_file() {
    let (t, root) = phone("read");
    let p = format!("{root}/DCIM/Camera/VID_0003.MP4");
    let local = std::fs::read(t.path("DCIM/Camera/VID_0003.MP4")).unwrap();
    let (size, _) = source::meta(&p).unwrap();
    assert_eq!(size as usize, local.len());
    assert_eq!(source::read_at(&p, 5, 10).unwrap(), &local[5..15]);
    let (mut r, n) = source::open(&p).unwrap();
    let mut all = Vec::new();
    std::io::Read::read_to_end(&mut r, &mut all).unwrap();
    assert_eq!(n as usize, all.len());
    assert!(all == local, "streamed copy differs");
    assert_eq!(history::fingerprint_of(&p), history::fingerprint(&t.path("DCIM/Camera/VID_0003.MP4")), "same fingerprint as the file");

    // a local copy for previews and playback
    let c = devices::local_copy(&p).unwrap();
    assert_eq!(std::fs::read(&c).unwrap(), local);
}

#[test]
fn ingest_from_a_device_is_verified_and_remembered() {
    let (t, root) = phone("ingest");
    let a = Tmp::new("a");
    let b = Tmp::new("b");
    let r = scan::scan(&root, "", true).unwrap();
    let media: Vec<&scan::FileEntry> = r.files.iter().filter(|f| f.rel.starts_with("DCIM/")).collect();
    let done = run(request("dev1", &root, &media, &[&a, &b]));
    assert_eq!(done["failed"], 0, "{done}");
    assert_eq!(done["ok"], 5, "4 media + 1 sidecar: {done}");

    for d in [&a, &b] {
        for rel in ["DCIM/Camera/IMG_0001.JPG", "DCIM/Camera/IMG_0002.DNG", "DCIM/Camera/IMG_0002.xmp", "DCIM/Camera/VID_0003.MP4"] {
            let copy = d.path(&format!("job/{rel}"));
            assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(t.path(rel)).unwrap(), "{rel}");
            let mt = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
            assert!(mt(&copy).abs_diff(mt(&t.path(rel))) <= 1, "capture time kept on {rel}");
        }
        // the hash lists verify
        let mhl = walkdir::WalkDir::new(&d.0).into_iter().flatten().find(|e| e.file_name().to_string_lossy().ends_with(".csv")).unwrap();
        let v = ingestr_lib::mhl::verify(mhl.path(), |_| {}).unwrap();
        assert!(v.changed.is_empty() && v.missing.is_empty() && v.ok >= 5, "{v:?}");
    }

    // Next time the phone is connected, everything shows as ingested with 2 verified copies.
    let again = scan::scan(&root, "", true).unwrap();
    for f in again.files.iter().filter(|f| f.rel.starts_with("DCIM/")) {
        assert!(f.ingested, "{}", f.name);
        assert_eq!(f.copies, 2, "{}", f.name);
    }
    // And a second ingest skips it all.
    let media: Vec<&scan::FileEntry> = again.files.iter().filter(|f| f.rel.starts_with("DCIM/")).collect();
    let d2 = run(request("dev2", &root, &media, &[&a, &b]));
    assert_eq!(d2["skipped"], 5, "{d2}");

    // The full check reads the device again and finds a silently damaged copy.
    let copy = a.path("job/DCIM/Camera/VID_0003.MP4");
    let when = std::fs::metadata(&copy).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(&copy).unwrap();
    bytes[devices::READ_CHUNK + 3] ^= 0x55;
    std::fs::write(&copy, &bytes).unwrap();
    std::fs::File::options().write(true).open(&copy).unwrap().set_modified(when).unwrap();
    let mut req = request("dev3", &root, &media, &[&a]);
    req.check_existing = true;
    let d3 = run(req);
    assert_eq!(d3["failed"], 0, "{d3}");
    assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(t.path("DCIM/Camera/VID_0003.MP4")).unwrap(), "repaired from the device");
}

#[test]
fn a_device_unplugged_during_ingest_fails_cleanly() {
    let (t, root) = phone("unplug");
    let a = Tmp::new("ua");
    let r = scan::scan(&root, "", true).unwrap();
    let media: Vec<&scan::FileEntry> = r.files.iter().filter(|f| f.rel.starts_with("DCIM/")).collect();
    let req = request("unplug", &root, &media, &[&a]);
    std::fs::remove_dir_all(&t.0).unwrap(); // pulled out after the scan
    let done = run(req);
    assert!(done["failed"].as_u64().unwrap() >= 1, "{done}");
    let leftovers: Vec<_> = walkdir::WalkDir::new(&a.0).into_iter().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".ingestrpart")).collect();
    assert!(leftovers.is_empty(), "no partial files left: {leftovers:?}");
    assert!(!devices::list().iter().any(|d| root.ends_with(&d.id)), "gone from the list");
}
