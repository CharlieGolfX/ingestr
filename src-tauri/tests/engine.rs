//! End-to-end tests for the engine: scanning card layouts, copying with verification,
//! reports, skip-existing, the job journal and the ingest history.
//!
//! Run with `cargo test` in src-tauri.

use ingestr_lib::history::{self, History};
use ingestr_lib::ingest::{self, IngestFile, IngestRequest};
use ingestr_lib::{journal, scan};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, Once};
use std::time::Duration;

// ------------------------------------------------------------------ helpers

static INIT: Once = Once::new();
static N: AtomicUsize = AtomicUsize::new(0);

/// A fresh, empty temp folder for one test (removed when dropped).
struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!("ingestr-test-{}-{}-{}", std::process::id(), tag, N.fetch_add(1, Ordering::SeqCst)));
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

/// History and journal are process-wide; point them at a temp folder once.
fn init() {
    INIT.call_once(|| {
        let d = std::env::temp_dir().join("ingestr-test-state");
        let _ = std::fs::remove_dir_all(&d);
        history::init(d.join("data"));
        journal::init(d.join("jobs"));
    });
}

/// Write a file with content that differs per `seed`, so copies can be compared.
fn write(p: &Path, len: usize, seed: u8) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let data: Vec<u8> = (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect();
    std::fs::write(p, data).unwrap();
}

fn req(id: &str, src_root: &Tmp, files: &[&str], dests: &[&Tmp]) -> IngestRequest {
    IngestRequest {
        job_id: id.into(),
        label: id.into(),
        source_root: src_root.s(),
        files: files
            .iter()
            .map(|r| IngestFile { src: src_root.path(r).to_string_lossy().to_string(), rel: format!("job/{r}"), record: true })
            .collect(),
        destinations: dests.iter().map(|d| d.s()).collect(),
        verify: "hash".into(),
        hash: "xxh64".into(),
        parallel: 2,
        skip_existing: true,
        check_existing: false,
        mhl: true,
        mhl_format: "both".into(),
        xmp: vec![],
        report_rel: "job".into(),
    }
}

/// Run an ingest to completion and return its "ingest-done" event.
fn run(r: IngestRequest) -> serde_json::Value {
    init();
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

fn files_named(root: &Path, suffix: &str) -> Vec<PathBuf> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file() && e.file_name().to_string_lossy().ends_with(suffix))
        .map(|e| e.path().to_path_buf())
        .collect()
}

// ------------------------------------------------------------------ scanning

#[test]
fn sony_card_attaches_xml_and_thumbnail_to_clip() {
    init();
    let card = Tmp::new("sony");
    write(&card.path("PRIVATE/M4ROOT/CLIP/C0001.MP4"), 4000, 1);
    write(&card.path("PRIVATE/M4ROOT/CLIP/C0001M01.XML"), 300, 2);
    // Real Sony cards name the folder THMBNL; some older models THMNL.
    write(&card.path("PRIVATE/M4ROOT/THMBNL/C0001T01.JPG"), 200, 3);
    write(&card.path("PRIVATE/M4ROOT/CLIP/C0002.MP4"), 4000, 4);
    write(&card.path("PRIVATE/M4ROOT/THMNL/C0002T01.JPG"), 100, 5);

    let r = scan::scan(&card.s(), "", true).unwrap();
    let names: Vec<&str> = r.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["C0001.MP4", "C0002.MP4"], "XML and thumbnails travel with their clip, not as photos");
    assert_eq!(r.files[0].sidecars.len(), 2);
    assert_eq!(r.files[0].sidecar_bytes, 500);
    assert_eq!(r.files[1].sidecars.len(), 1);
}

#[test]
fn raw_and_jpeg_are_paired_and_xmp_attached() {
    init();
    let card = Tmp::new("canon");
    write(&card.path("DCIM/100CANON/IMG_0001.CR3"), 5000, 1);
    write(&card.path("DCIM/100CANON/IMG_0001.JPG"), 1000, 2);
    write(&card.path("DCIM/100CANON/IMG_0001.xmp"), 100, 3);
    write(&card.path("DCIM/100CANON/IMG_0002.CR3"), 5000, 4);

    let r = scan::scan(&card.s(), "", true).unwrap();
    let names: Vec<&str> = r.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["IMG_0001.CR3", "IMG_0001.JPG", "IMG_0002.CR3"]);
    assert_eq!(r.files[0].pair.as_deref(), Some("IMG_0001.JPG"));
    assert_eq!(r.files[1].pair.as_deref(), Some("IMG_0001.CR3"));
    assert!(r.files[2].pair.is_none());
    assert_eq!(r.files.iter().map(|f| f.sidecars.len()).sum::<usize>(), 1, "the XMP is attached once");
    assert!(r.folders.iter().any(|f| f.rel == "DCIM/100CANON" && f.media == 3));
}

#[test]
fn folder_by_folder_scan_lists_only_one_level() {
    init();
    let drive = Tmp::new("drive");
    write(&drive.path("top.jpg"), 100, 1);
    write(&drive.path("Photos/a.jpg"), 100, 2);
    write(&drive.path("Photos/2026/b.jpg"), 100, 3);
    write(&drive.path(".hidden/c.jpg"), 100, 4);

    let root = scan::scan(&drive.s(), "", false).unwrap();
    assert!(!root.recursive);
    assert_eq!(root.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["top.jpg"]);
    assert_eq!(root.folders.iter().map(|f| f.rel.as_str()).collect::<Vec<_>>(), ["Photos"], "hidden folders are left out");

    let photos = scan::scan(&drive.s(), "Photos", false).unwrap();
    assert_eq!(photos.files.len(), 1);
    assert_eq!(photos.files[0].rel, "Photos/a.jpg", "paths stay relative to the source root");
    assert_eq!(photos.folders[0].rel, "Photos/2026");

    assert!(scan::scan(&drive.s(), "../etc", false).is_err(), "can't escape the source");
}

// ------------------------------------------------------------------ copying

#[test]
fn copies_to_two_destinations_verified_with_reports() {
    let src = Tmp::new("src");
    let (d1, d2) = (Tmp::new("d1"), Tmp::new("d2"));
    write(&src.path("A001.MP4"), 3_000_000, 1);
    write(&src.path("A002.MP4"), 20_000_000, 2); // larger than one 8 MiB chunk
    write(&src.path("sub/B001.WAV"), 10, 3);

    let done = run(req("two-dests", &src, &["A001.MP4", "A002.MP4", "sub/B001.WAV"], &[&d1, &d2]));
    assert_eq!(done["ok"], 3, "{done}");
    assert_eq!(done["failed"], 0);
    for d in [&d1, &d2] {
        for f in ["A001.MP4", "A002.MP4", "sub/B001.WAV"] {
            assert_eq!(std::fs::read(d.path(&format!("job/{f}"))).unwrap(), std::fs::read(src.path(f)).unwrap(), "{f} differs");
        }
        assert!(files_named(&d.0, ".ingestrpart").is_empty(), "no partial files left");
        assert_eq!(files_named(&d.path("job"), ".csv").len(), 1);
        assert_eq!(files_named(&d.path("job"), ".mhl").len(), 2, "classic MHL + one ASC MHL generation");
        assert!(d.path("job/ascmhl/ascmhl_chain.xml").exists());
    }
    let classic = files_named(&d1.path("job"), ".mhl").into_iter().find(|p| !p.to_string_lossy().contains("ascmhl")).unwrap();
    let mhl = std::fs::read_to_string(classic).unwrap();
    assert!(mhl.contains("<xxhash64be>") && mhl.contains("<file>A002.MP4</file>"), "{mhl}");
}

#[test]
fn second_run_skips_files_already_there() {
    let src = Tmp::new("src");
    let d = Tmp::new("d");
    write(&src.path("C001.MP4"), 100_000, 1);
    assert_eq!(run(req("skip-1", &src, &["C001.MP4"], &[&d]))["ok"], 1);
    let again = run(req("skip-2", &src, &["C001.MP4"], &[&d]));
    assert_eq!(again["skipped"], 1, "{again}");
    assert_eq!(again["ok"], 0);
}

/// Like `run`, but also returns the notes attached to file events (replacements, renames).
fn run_noted(r: IngestRequest) -> (serde_json::Value, Vec<String>) {
    init();
    let (tx, rx) = mpsc::channel::<serde_json::Value>();
    let notes = Arc::new(Mutex::new(Vec::<String>::new()));
    let (tx, n2) = (Mutex::new(tx), notes.clone());
    let emit: ingest::Emit = Arc::new(move |name: &str, v: serde_json::Value| match name {
        "ingest-done" => {
            let _ = tx.lock().unwrap().send(v);
        }
        "ingest-file" => {
            for n in v["notes"].as_array().into_iter().flatten() {
                n2.lock().unwrap().push(n.as_str().unwrap_or_default().to_string());
            }
        }
        _ => {}
    });
    ingest::start(emit, r).expect("ingest should start");
    let done = rx.recv_timeout(Duration::from_secs(60)).expect("ingest should finish");
    let notes = notes.lock().unwrap().clone();
    (done, notes)
}

#[test]
fn damaged_earlier_copy_is_replaced() {
    for verify in ["hash", "size", "off"] {
        let src = Tmp::new("src");
        let d = Tmp::new("d");
        write(&src.path("C001.MP4"), 300_000, 1);
        age(&src.path("C001.MP4"));
        assert_eq!(run(req("dmg-1", &src, &["C001.MP4"], &[&d]))["ok"], 1);
        // flip one byte in the backup: same size, different content (and a new date)
        let mut b = std::fs::read(d.path("job/C001.MP4")).unwrap();
        b[123_456] ^= 0xff;
        std::fs::write(d.path("job/C001.MP4"), b).unwrap();

        let mut r = req("dmg-2", &src, &["C001.MP4"], &[&d]);
        r.verify = verify.into();
        let (done, notes) = run_noted(r);
        assert_eq!((done["ok"].as_u64(), done["failed"].as_u64()), (Some(1), Some(0)), "{verify}: {done}");
        assert_eq!(std::fs::read(d.path("job/C001.MP4")).unwrap(), std::fs::read(src.path("C001.MP4")).unwrap(), "{verify}: repaired in place");
        assert!(!d.path("job/C001_1.MP4").exists(), "{verify}: no second copy");
        assert!(notes.len() == 1 && notes[0].contains("Replaced a damaged copy"), "{verify}: {notes:?}");
        assert!(files_named(&d.0, ".ingestrpart").is_empty());
    }
}

#[test]
fn unfinished_earlier_copy_is_replaced() {
    let src = Tmp::new("src");
    let d = Tmp::new("d");
    write(&src.path("C001.MP4"), 300_000, 1);
    // e.g. a Finder copy that was interrupted: the start of the file only
    let whole = std::fs::read(src.path("C001.MP4")).unwrap();
    std::fs::create_dir_all(d.path("job")).unwrap();
    std::fs::write(d.path("job/C001.MP4"), &whole[..120_000]).unwrap();

    let (done, notes) = run_noted(req("cut", &src, &["C001.MP4"], &[&d]));
    assert_eq!(done["ok"], 1, "{done}");
    assert_eq!(std::fs::read(d.path("job/C001.MP4")).unwrap(), whole);
    assert!(!d.path("job/C001_1.MP4").exists());
    assert!(notes[0].contains("unfinished copy"), "{notes:?}");
}

#[test]
fn identical_copy_with_another_date_is_left_alone() {
    let src = Tmp::new("src");
    let d = Tmp::new("d");
    write(&src.path("C001.MP4"), 300_000, 1);
    age(&src.path("C001.MP4"));
    write(&d.path("job/C001.MP4"), 300_000, 1); // same bytes, but today's date
    let before = std::fs::metadata(d.path("job/C001.MP4")).unwrap().ino_or_len();

    let (done, notes) = run_noted(req("same", &src, &["C001.MP4"], &[&d]));
    assert_eq!((done["skipped"].as_u64(), done["ok"].as_u64()), (Some(1), Some(0)), "{done}");
    assert!(notes.is_empty(), "{notes:?}");
    assert!(!d.path("job/C001_1.MP4").exists());
    assert_eq!(std::fs::metadata(d.path("job/C001.MP4")).unwrap().ino_or_len(), before, "not rewritten");
    assert_eq!(mtime(&d.path("job/C001.MP4")), mtime(&src.path("C001.MP4")), "date matched, so the next run skips it without reading");
    let again = run(req("same-2", &src, &["C001.MP4"], &[&d]));
    assert_eq!(again["skipped"], 1);
}

trait InoOrLen {
    fn ino_or_len(&self) -> u64;
}
impl InoOrLen for std::fs::Metadata {
    #[cfg(unix)]
    fn ino_or_len(&self) -> u64 {
        std::os::unix::fs::MetadataExt::ino(self)
    }
    #[cfg(not(unix))]
    fn ino_or_len(&self) -> u64 {
        self.len()
    }
}

#[test]
fn changed_file_with_same_name_is_kept_alongside() {
    let src = Tmp::new("src");
    let d = Tmp::new("d");
    write(&d.path("job/C001.MP4"), 50, 9); // a different file already at the destination
    write(&src.path("C001.MP4"), 100_000, 1);
    let (done, notes) = run_noted(req("unique", &src, &["C001.MP4"], &[&d]));
    assert_eq!(done["ok"], 1);
    assert!(notes[0].contains("was kept and this one saved as C001_1.MP4"), "{notes:?}");
    assert_eq!(std::fs::read(d.path("job/C001.MP4")).unwrap().len(), 50, "existing file untouched");
    assert_eq!(std::fs::read(d.path("job/C001_1.MP4")).unwrap(), std::fs::read(src.path("C001.MP4")).unwrap());
}

#[test]
fn report_switch_off_writes_no_reports() {
    let src = Tmp::new("src");
    let d = Tmp::new("d");
    write(&src.path("D001.MP4"), 1000, 1);
    let mut r = req("no-reports", &src, &["D001.MP4"], &[&d]);
    r.mhl = false;
    assert_eq!(run(r)["ok"], 1);
    assert!(files_named(&d.0, ".csv").is_empty() && files_named(&d.0, ".mhl").is_empty());
}

#[test]
fn xxh3_writes_csv_but_no_mhl() {
    let src = Tmp::new("src");
    let d = Tmp::new("d");
    write(&src.path("E001.MP4"), 1000, 1);
    let mut r = req("xxh3", &src, &["E001.MP4"], &[&d]);
    r.hash = "xxh3".into();
    assert_eq!(run(r)["ok"], 1);
    assert_eq!(files_named(&d.0, ".csv").len(), 1);
    let mhls = files_named(&d.0, ".mhl");
    assert_eq!(mhls.len(), 1, "only ASC MHL: classic MHL v1.1 can't hold XXH3");
    assert!(std::fs::read_to_string(&mhls[0]).unwrap().contains("<xxh3 action=\"original\""));
}

#[test]
fn refuses_missing_destination() {
    init();
    let src = Tmp::new("src");
    write(&src.path("F001.MP4"), 10, 1);
    let mut r = req("missing-dest", &src, &["F001.MP4"], &[]);
    r.destinations = vec![src.path("does-not-exist").to_string_lossy().to_string()];
    let emit: ingest::Emit = Arc::new(|_: &str, _: serde_json::Value| {});
    assert!(ingest::start(emit, r).unwrap_err().contains("not available"));
}

// ------------------------------------------------------------------ journal

#[test]
fn finished_ingest_leaves_no_journal() {
    let src = Tmp::new("src");
    let d = Tmp::new("d");
    write(&src.path("G001.MP4"), 100, 1);
    run(req("journal-done", &src, &["G001.MP4"], &[&d]));
    assert!(journal::load("journal-done").is_none());
}

#[test]
fn discarding_an_interrupted_job_removes_its_partial_files() {
    init();
    let src = Tmp::new("src");
    let d = Tmp::new("d");
    let r = req("interrupted", &src, &["H001.MP4", "sub/H002.MP4"], &[&d]);
    journal::save(&r);
    write(&d.path("job/.H001.MP4.ingestrpart"), 10, 1);
    write(&d.path("job/sub/.H002.MP4.ingestrpart"), 10, 2);
    write(&d.path("job/keep.MP4"), 10, 3);

    assert!(journal::pending().iter().any(|p| p.job_id == "interrupted"));
    assert_eq!(journal::discard("interrupted"), 2);
    assert!(!journal::pending().iter().any(|p| p.job_id == "interrupted"));
    assert!(d.path("job/keep.MP4").exists());
}

#[test]
fn partial_cleanup_only_touches_partial_files() {
    let d = Tmp::new("d");
    write(&d.path("a/.X.MP4.ingestrpart"), 10, 1);
    write(&d.path("a/X.MP4"), 10, 2);
    let found = journal::find_partials(&[d.s()]);
    assert_eq!(found.len(), 1);
    let mut paths: Vec<String> = found.into_iter().map(|p| p.path).collect();
    paths.push(d.path("a/X.MP4").to_string_lossy().to_string()); // must be refused
    assert_eq!(journal::remove_partials(&paths), 1);
    assert!(d.path("a/X.MP4").exists());
}

// ------------------------------------------------------------------ history

/// Give a file a date in the past, like footage shot days before the ingest.
fn age(p: &Path) {
    let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
    f.set_modified(std::time::SystemTime::now() - Duration::from_secs(3 * 86_400)).unwrap();
}

fn mtime(p: &Path) -> i64 {
    std::fs::metadata(p).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

#[test]
fn history_needs_matching_content_not_just_name_size_and_time() {
    let t = Tmp::new("hist");
    let h = History::open(t.path("ingested.tsv"));
    let a = t.path("card1/DSC0001.ARW");
    let b = t.path("card2/DSC0001.ARW");
    write(&a, 200_000, 1);
    write(&b, 200_000, 2); // same name and size (fixed-size RAW), different picture
    let mt = mtime(&a);
    h.record(&[history::Row {
        name: "DSC0001.ARW".into(),
        size: 200_000,
        mtime: mt,
        hash: "h".into(),
        destinations: "d".into(),
        fingerprint: history::fingerprint(&a),
        copies: vec![],
    }]);

    assert!(h.contains(&a, "DSC0001.ARW", 200_000, mt));
    assert!(h.contains(&a, "DSC0001.ARW", 200_000, mt + 3600), "daylight-saving shift is tolerated");
    assert!(h.contains(&a, "DSC0001.ARW", 200_000, mt + 1), "FAT 2 s precision is tolerated");
    assert!(!h.contains(&b, "DSC0001.ARW", 200_000, mt), "different content is new");
    assert!(!h.contains(&a, "DSC0001.ARW", 200_000, mt + 600), "a different time is new");

    // Reloaded from disk it behaves the same.
    let h2 = History::open(t.path("ingested.tsv"));
    assert!(h2.contains(&a, "DSC0001.ARW", 200_000, mt));
    assert!(!h2.contains(&b, "DSC0001.ARW", 200_000, mt));
}

#[test]
fn old_history_rows_without_fingerprint_match_exactly() {
    let t = Tmp::new("hist-old");
    std::fs::write(t.path("ingested.tsv"), "C0001.MP4\t1000\t1700000000\thash\t/dest\t2026-01-01T00:00:00\n").unwrap();
    let h = History::open(t.path("ingested.tsv"));
    let p = t.path("C0001.MP4");
    assert!(h.contains(&p, "C0001.MP4", 1000, 1_700_000_000));
    assert!(!h.contains(&p, "C0001.MP4", 1000, 1_700_003_600));
}

// ------------------------------------------------------------------ ratings

#[test]
fn ratings_become_xmp_sidecars_without_overwriting_existing_ones() {
    let src = Tmp::new("src");
    let d = Tmp::new("d");
    write(&src.path("DSC0001.ARW"), 1000, 1);
    write(&src.path("DSC0002.ARW"), 1000, 2);
    write(&d.path("job/DSC0002.xmp"), 5, 9); // already there: keep it
    let mut r = req("xmp", &src, &["DSC0001.ARW", "DSC0002.ARW"], &[&d]);
    r.xmp = vec![
        ingest::XmpRating { rel: "job/DSC0001.xmp".into(), rating: 4, label: Some("Pick".into()) },
        ingest::XmpRating { rel: "job/DSC0002.xmp".into(), rating: -1, label: None },
    ];
    assert_eq!(run(r)["ok"], 2);
    let x = std::fs::read_to_string(d.path("job/DSC0001.xmp")).unwrap();
    assert!(x.contains("xmp:Rating=\"4\"") && x.contains("xmp:Label=\"Pick\""), "{x}");
    assert_eq!(std::fs::read(d.path("job/DSC0002.xmp")).unwrap().len(), 5);
}

// ------------------------------------------------------------------ ratings

#[test]
fn ratings_are_merged_into_copied_sidecars_and_reports_stay_valid() {
    let card = Tmp::new("rate-card");
    let dest = Tmp::new("rate-dest");
    write(&card.path("DCIM/100/DSC1.ARW"), 50_000, 1);
    write(&card.path("DCIM/100/DSC2.ARW"), 50_000, 2);
    // DSC1 has a sidecar from the camera/another app with develop settings and 2 stars
    let side = r#"<x:xmpmeta><rdf:RDF><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="2" crs:Temperature="5200"/></rdf:RDF></x:xmpmeta>"#;
    std::fs::write(card.path("DCIM/100/DSC1.xmp"), side).unwrap();

    let mut r = req("rate", &card, &["DCIM/100/DSC1.ARW", "DCIM/100/DSC1.xmp", "DCIM/100/DSC2.ARW"], &[&dest]);
    r.files[1].record = false;
    r.xmp = vec![
        ingest::XmpRating { rel: "job/DCIM/100/DSC1.xmp".into(), rating: 5, label: None },
        ingest::XmpRating { rel: "job/DCIM/100/DSC2.xmp".into(), rating: -1, label: None },
    ];
    let done = run(r);
    assert_eq!(done["failed"], 0);

    let d1 = std::fs::read_to_string(dest.path("job/DCIM/100/DSC1.xmp")).unwrap();
    assert!(d1.contains(r#"xmp:Rating="5""#), "rating updated: {d1}");
    assert!(d1.contains(r#"crs:Temperature="5200""#), "develop settings kept");
    let d2 = std::fs::read_to_string(dest.path("job/DCIM/100/DSC2.xmp")).unwrap();
    assert!(d2.contains(r#"xmp:Rating="-1""#));
    // the card's own sidecar is never touched
    assert_eq!(std::fs::read_to_string(card.path("DCIM/100/DSC1.xmp")).unwrap(), side);

    // the hash lists describe the updated sidecar, so Verify Backup still passes
    for list in files_named(&dest.0, ".mhl").into_iter().chain(files_named(&dest.0, ".csv")) {
        let v = ingestr_lib::mhl::verify(&list, |_| {}).unwrap();
        assert!(v.changed.is_empty() && v.missing.is_empty(), "{}: {:?} {:?}", list.display(), v.changed, v.missing);
    }
}

#[test]
fn history_knows_every_copy_and_whether_it_was_verified() {
    let card = Tmp::new("copies-card");
    let a = Tmp::new("copies-a");
    let b = Tmp::new("copies-b");
    write(&card.path("DCIM/C9001.MP4"), 70_000, 9);
    let src = card.path("DCIM/C9001.MP4");
    let mt = mtime(&src);

    run(req("copies1", &card, &["DCIM/C9001.MP4"], &[&a]));
    let h = history::get();
    let c = h.lookup(&src, "C9001.MP4", 70_000, mt).unwrap();
    assert_eq!(c.len(), 1);
    assert!(c[0].verified && c[0].path.ends_with("C9001.MP4"));
    assert_eq!(history::safe_copies(&c, 70_000), 1);

    // A second ingest to another drive adds a copy (the first one is skipped but still counted).
    let mut r = req("copies2", &card, &["DCIM/C9001.MP4"], &[&a, &b]);
    r.verify = "size".into();
    run(r);
    let c = h.lookup(&src, "C9001.MP4", 70_000, mt).unwrap();
    assert_eq!(c.len(), 2, "{c:?}");
    assert_eq!(history::safe_copies(&c, 70_000), 1, "the size-only copy doesn't count as verified");

    // Search finds both, and notices when one is deleted.
    std::fs::remove_file(a.path("job/DCIM/C9001.MP4")).unwrap();
    let hit = h.search("c9001", 10).into_iter().find(|x| x.name == "C9001.MP4").unwrap();
    let states: Vec<&str> = hit.copies.iter().map(|c| c.state).collect();
    assert!(states.contains(&"missing") && states.contains(&"present"), "{states:?}");
    assert_eq!(history::safe_copies(&h.lookup(&src, "C9001.MP4", 70_000, mt).unwrap(), 70_000), 0);

    // Survives a reload from disk.
    let again = History::open(std::env::temp_dir().join("ingestr-test-state/data/ingested.tsv"));
    assert_eq!(again.lookup(&src, "C9001.MP4", 70_000, mt).unwrap().len(), 2);
}

#[test]
fn check_existing_finds_damage_that_keeps_size_and_date() {
    let card = Tmp::new("chk-card");
    let dest = Tmp::new("chk-dest");
    write(&card.path("DCIM/IMG_5000.CR3"), 90_000, 4);
    age(&card.path("DCIM/IMG_5000.CR3"));
    run(req("chk1", &card, &["DCIM/IMG_5000.CR3"], &[&dest]));
    let copy = dest.path("job/DCIM/IMG_5000.CR3");

    // Flip a byte in the copy without changing its size or date.
    let t = std::fs::metadata(&copy).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(&copy).unwrap();
    bytes[40_000] ^= 0xFF;
    std::fs::write(&copy, &bytes).unwrap();
    std::fs::File::options().write(true).open(&copy).unwrap().set_modified(t).unwrap();

    // Trusting size + date leaves it alone…
    let d = run(req("chk2", &card, &["DCIM/IMG_5000.CR3"], &[&dest]));
    assert_eq!(d["skipped"], 1);
    assert_ne!(std::fs::read(&copy).unwrap(), std::fs::read(card.path("DCIM/IMG_5000.CR3")).unwrap());

    // …the full check replaces it in place, and then skips it once it's right.
    let mut r = req("chk3", &card, &["DCIM/IMG_5000.CR3"], &[&dest]);
    r.check_existing = true;
    let (d, notes) = run_noted(r);
    assert_eq!(d["failed"], 0);
    assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(card.path("DCIM/IMG_5000.CR3")).unwrap());
    assert!(notes.iter().any(|n| n.contains("damaged")), "{notes:?}");
    assert_eq!(files_named(&dest.0, ".CR3").len(), 1, "no _1 copy");

    let mut r = req("chk4", &card, &["DCIM/IMG_5000.CR3"], &[&dest]);
    r.check_existing = true;
    assert_eq!(run(r)["skipped"], 1);
}
