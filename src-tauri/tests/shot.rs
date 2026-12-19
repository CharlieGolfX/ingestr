//! Capture dates read from the photos themselves.

use ingestr_lib::{ingest, shot};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

struct Tmp(PathBuf);
impl Tmp {
    fn new(name: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!("ingestr-shot-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// TIFF with IFD0 -> Exif IFD (at `exif_at`) -> one date tag.
fn tiff(le: bool, tag: u16, date: &str, exif_at: u32) -> Vec<u8> {
    let w16 = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    let w32 = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    let entry = |tag: u16, typ: u16, n: u32, v: u32| [&w16(tag)[..], &w16(typ), &w32(n), &w32(v)].concat();
    let mut t = [if le { &b"II"[..] } else { b"MM" }, &w16(42), &w32(8), &w16(1), &entry(0x8769, 4, 1, exif_at), &w32(0)].concat();
    t.resize(exif_at as usize, 0);
    t.extend([&w16(1)[..], &entry(tag, 2, 20, exif_at + 18), &w32(0)].concat());
    t.extend(date.as_bytes());
    t.push(0);
    t
}

const DATE: &str = "2026:12:17 14:48:37";

fn read(p: &Path) -> Option<String> {
    shot::read(&p.to_string_lossy())
}

#[test]
fn reads_the_capture_date_from_every_container() {
    let t = Tmp::new("containers");
    let want = Some("2026-12-17T14:48:37".to_string());
    let jpeg = [&b"\xff\xd8\xff\xe1\x00\x80Exif\0\0"[..], &tiff(false, 0x9003, DATE, 26)].concat();
    assert_eq!(read(&t.file("a.JPG", &jpeg)), want);
    assert_eq!(read(&t.file("a.ARW", &tiff(true, 0x9003, DATE, 26))), want);
    // Exif IFD far behind the first read
    assert_eq!(read(&t.file("far.NEF", &tiff(true, 0x9003, DATE, 5_000_000))), want);
    // HEIC: an "Exif" item name first, the data itself behind a big preview
    let heic = [&b"....ftypheic infe Exif\0\0mime"[..], &vec![7u8; 900_000], b"\0\0\0\x06Exif\0\0", &tiff(false, 0x9003, DATE, 26)].concat();
    assert_eq!(read(&t.file("a.HEIC", &heic)), want);
    // only a digitized date
    assert_eq!(read(&t.file("scan.tif", &tiff(true, 0x9004, DATE, 26))), want);
}

#[test]
fn canon_cr3_has_the_date_in_its_own_box() {
    let t = Tmp::new("cr3");
    // CMT2 holds the Exif IFD as the first IFD
    let mut b = b"\0\0\0\x18ftypcrx ........CMT2".to_vec();
    b.extend(b"II\x2a\0\x08\0\0\0\x01\0\x03\x90\x02\0\x14\0\0\0\x1a\0\0\0\0\0\0\0");
    b.extend(DATE.as_bytes());
    b.push(0);
    assert_eq!(read(&t.file("a.CR3", &b)).as_deref(), Some("2026-12-17T14:48:37"));
}

#[test]
fn no_date_rather_than_a_wrong_one() {
    let t = Tmp::new("none");
    for (n, d) in [("zero", "0000:00:00 00:00:00"), ("blank", "    :  :     :  :  "), ("bad", "2026:13:45 10:00:00")] {
        assert_eq!(read(&t.file(n, &tiff(true, 0x9003, d, 26))), None, "{n}");
    }
    assert_eq!(read(&t.file("text.jpg", b"not a photo")), None);
    assert_eq!(read(&t.file("cut.arw", &tiff(true, 0x9003, DATE, 26)[..50])), None);
    assert_eq!(read(&t.0.join("missing.jpg")), None);
}

#[test]
fn another_photo_of_the_same_size_is_never_replaced() {
    let t = Tmp::new("same-size");
    let old = tiff(true, 0x9003, "2026:12:17 09:00:00", 26);
    let new = tiff(true, 0x9003, DATE, 26);
    assert_eq!(old.len(), new.len());
    let fin = t.file("DSC0001.ARW", &old);
    let part = t.file("new.part", &new);
    let mtime = SystemTime::UNIX_EPOCH + Duration::from_secs(1_797_000_000);
    let r = ingest::place_verified(&part, &fin, mtime, "", "xxh64", true).unwrap();
    assert!(matches!(r, ingest::Placed::Renamed(_)));
    assert_eq!(std::fs::read(&fin).unwrap(), old);
    assert_eq!(std::fs::read(t.0.join("DSC0001_1.ARW")).unwrap(), new);

    // the same shot with other content is still a damaged copy, and repaired
    let mut damaged = new.clone();
    *damaged.last_mut().unwrap() = 9;
    let fin = t.file("DSC0002.ARW", &damaged);
    let part = t.file("new2.part", &new);
    let r = ingest::place_verified(&part, &fin, mtime, "", "xxh64", true).unwrap();
    assert!(matches!(r, ingest::Placed::Replaced(_)));
    assert_eq!(std::fs::read(&fin).unwrap(), new);
}
