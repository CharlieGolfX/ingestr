//! Hash lists: C4 IDs, ASC MHL generations and chain, and re-checking backups.

use ingestr_lib::hashing;
use ingestr_lib::mhl::{self, Creator, Row};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!("ingestr-mhl-{}-{}-{}", std::process::id(), tag, N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(p: &Path, len: usize, seed: u8) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, (0..len).map(|i| (i as u8).wrapping_mul(7).wrapping_add(seed)).collect::<Vec<u8>>()).unwrap();
}

fn hash(p: &Path, alg: &str) -> String {
    hashing::hash_file(p, alg, |_| true).unwrap()
}

/// A copied folder with two clips and hash lists in the given algorithm.
fn backup(alg: &str) -> (Tmp, Vec<Row>) {
    let t = Tmp::new(alg);
    write(&t.path("CLIP/C0001.MP4"), 300_000, 1);
    write(&t.path("CLIP/C0002.MP4"), 5_000, 2);
    let rows = ["CLIP/C0001.MP4", "CLIP/C0002.MP4"]
        .iter()
        .map(|r| Row { rel: r.to_string(), size: std::fs::metadata(t.path(r)).unwrap().len(), mtime: 1_700_000_000, hash: hash(&t.path(r), alg) })
        .collect();
    (t, rows)
}

fn creator() -> Creator {
    let now = chrono::Utc::now();
    Creator { start: now, finish: now }
}

fn check(p: &Path) -> mhl::VerifyResult {
    mhl::verify(p, |_| {}).unwrap()
}

#[test]
fn c4_ids_match_the_reference_implementation() {
    // Computed independently: base58(sha512(data)) left-padded with '1' to 88, prefixed "c4".
    assert_eq!(hashing::c4_of(b""), "c459dsjfscH38cYeXXYogktxf4Cd9ibshE3BHUo6a58hBXmRQdZrAkZzsWcbWtDg5oQstpDuni4Hirj75GEmTc1sFT");
    assert_eq!(hashing::c4_of(b"foo"), "c45xZeXwMSpqXjpDumcHMA6mhoAmGHkUo7r9WmN2UgSEQzj9KjgseaQdkEJ11fGb5S1WEENcV3q8RFWwEeVpC7Fjk2");
}

#[test]
fn asc_mhl_adds_generations_and_seals_them_in_the_chain() {
    let (t, rows) = backup("xxh64");
    let g1 = mhl::write_asc(&t.0, &rows[..1], "xxh64", &creator()).unwrap().unwrap();
    let g2 = mhl::write_asc(&t.0, &rows[1..], "xxh64", &creator()).unwrap().unwrap();
    let n1 = g1.file_name().unwrap().to_string_lossy().to_string();
    let n2 = g2.file_name().unwrap().to_string_lossy().to_string();
    assert!(n1.starts_with("0001_") && n2.starts_with("0002_"), "{n1} {n2}");

    let chain = std::fs::read_to_string(t.path("ascmhl/ascmhl_chain.xml")).unwrap();
    for (seq, g, name) in [(1, &g1, &n1), (2, &g2, &n2)] {
        let c4 = hashing::c4_of(&std::fs::read(g).unwrap());
        assert!(chain.contains(&format!("<hashlist sequencenr=\"{seq}\">\n    <path>{name}</path>\n    <c4>{c4}</c4>")), "{chain}");
    }
    let gen = std::fs::read_to_string(&g1).unwrap();
    assert!(gen.contains("xmlns=\"urn:ASC:MHL:v2.0\"") && gen.contains("<xxh64 action=\"original\""), "{gen}");

    // Reading the folder combines every generation.
    let r = check(&t.path("ascmhl"));
    assert_eq!((r.files_total, r.ok), (2, 2), "{r:?}");
    assert_eq!(check(&t.0).ok, 2, "the copied folder itself works too");
    assert_eq!(check(&g2).ok, 2, "a single generation file opens its whole folder");
}

#[test]
fn recheck_finds_changed_resized_and_missing_files() {
    let (t, rows) = backup("xxh3");
    mhl::write_asc(&t.0, &rows, "xxh3", &creator()).unwrap();
    // Same size, different content: only a checksum catches this.
    let mut bytes = std::fs::read(t.path("CLIP/C0001.MP4")).unwrap();
    bytes[1000] ^= 0xff;
    std::fs::write(t.path("CLIP/C0001.MP4"), bytes).unwrap();
    std::fs::remove_file(t.path("CLIP/C0002.MP4")).unwrap();

    let r = check(&t.path("ascmhl"));
    assert_eq!(r.ok, 0);
    assert_eq!(r.missing, ["CLIP/C0002.MP4"]);
    assert_eq!(r.changed.len(), 1);
    assert_eq!(r.changed[0].path, "CLIP/C0001.MP4");
    assert!(r.changed[0].reason.contains("XXH3"), "{:?}", r.changed);

    write(&t.path("CLIP/C0002.MP4"), 10, 2);
    let r = check(&t.path("ascmhl"));
    assert!(r.changed.iter().any(|p| p.path == "CLIP/C0002.MP4" && p.reason.contains("size")), "{:?}", r.changed);
}

#[test]
fn rechecks_classic_mhl_including_other_xxhash_encodings() {
    let (t, rows) = backup("md5");
    std::fs::write(t.path("job.mhl"), mhl::classic(&rows, "md5", &creator()).unwrap()).unwrap();
    assert_eq!(check(&t.path("job.mhl")).ok, 2);

    // Another tool's MHL with xxhash64 written little-endian.
    let be = hash(&t.path("CLIP/C0001.MP4"), "xxh64");
    let le: String = (0..8).rev().map(|i| &be[i * 2..i * 2 + 2]).collect();
    let xml = format!("<?xml version=\"1.0\"?><hashlist version=\"1.1\"><hash><file>CLIP/C0001.MP4</file><size>300000</size><xxhash64>{le}</xxhash64></hash></hashlist>");
    std::fs::write(t.path("other.mhl"), xml).unwrap();
    let r = check(&t.path("other.mhl"));
    assert_eq!((r.files_total, r.ok), (1, 1), "{r:?}");
}

#[test]
fn rechecks_ingestr_csv_reports_and_skips_failed_rows() {
    let (t, rows) = backup("sha1");
    let mut csv = String::from("status,file,size,modified,hash_algorithm,hash\n");
    for r in &rows {
        csv.push_str(&format!("copied,\"{}\",{},{},sha1,{}\n", r.rel, r.size, r.mtime, r.hash));
    }
    csv.push_str("failed,\"CLIP/C0003.MP4\",1,1,sha1,\n");
    std::fs::write(t.path("report.csv"), csv).unwrap();
    let r = check(&t.path("report.csv"));
    assert_eq!((r.files_total, r.ok), (2, 2), "{r:?}");
}

#[test]
fn unreadable_lists_are_refused() {
    let t = Tmp::new("bad");
    std::fs::write(t.path("notes.txt"), "hello").unwrap();
    assert!(mhl::verify(&t.path("notes.txt"), |_| {}).is_err());
    assert!(mhl::verify(&t.0, |_| {}).is_err(), "a folder without ascmhl");
}
