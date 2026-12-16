//! Ratings set in the camera: reading them from the files and sidecars on a card, and keeping
//! them (plus changes made in Ingestr) in the XMP sidecars at the destination.

use ingestr_lib::ratings;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

struct Tmp(PathBuf);
impl Tmp {
    fn new() -> Tmp {
        let p = std::env::temp_dir().join(format!("ingestr-rating-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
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

/// A TIFF structure with one IFD0 entry: tag (SHORT) = value.
fn tiff(le: bool, tag: u16, value: u16) -> Vec<u8> {
    let w16 = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    let w32 = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    let mut t = Vec::new();
    t.extend_from_slice(if le { b"II" } else { b"MM" });
    t.extend_from_slice(&w16(42));
    t.extend_from_slice(&w32(8));
    t.extend_from_slice(&w16(2)); // two entries
    // an unrelated tag first (Make, ASCII, offset 0)
    t.extend_from_slice(&w16(0x010f));
    t.extend_from_slice(&w16(2));
    t.extend_from_slice(&w32(4));
    t.extend_from_slice(&w32(0));
    t.extend_from_slice(&w16(tag));
    t.extend_from_slice(&w16(3));
    t.extend_from_slice(&w32(1));
    t.extend_from_slice(&w16(value));
    t.extend_from_slice(&[0, 0]);
    t.extend_from_slice(&w32(0)); // no next IFD
    t
}

fn jpeg_with_exif(tag: u16, value: u16) -> Vec<u8> {
    let t = tiff(true, tag, value);
    let mut j = vec![0xFF, 0xD8, 0xFF, 0xE1];
    j.extend_from_slice(&((t.len() + 8) as u16).to_be_bytes());
    j.extend_from_slice(b"Exif\0\0");
    j.extend_from_slice(&t);
    j.extend_from_slice(&[0xFF, 0xD9]);
    j
}

#[test]
fn reads_exif_rating_from_jpeg_and_tiff_raws() {
    let t = Tmp::new();
    assert_eq!(ratings::read(&t.file("DSC1.JPG", &jpeg_with_exif(0x4746, 4))), Some(4));
    // big-endian TIFF raw (e.g. NEF/PEF) with padding after it
    let mut raw = tiff(false, 0x4746, 2);
    raw.resize(400_000, 7);
    assert_eq!(ratings::read(&t.file("DSC2.NEF", &raw)), Some(2));
    // 0xFFFF as SHORT = rejected
    assert_eq!(ratings::read(&t.file("DSC3.ARW", &tiff(true, 0x4746, 0xFFFF))), Some(-1));
    // RatingPercent only
    assert_eq!(ratings::read(&t.file("DSC4.JPG", &jpeg_with_exif(0x4749, 75))), Some(4));
    // unrated
    assert_eq!(ratings::read(&t.file("DSC5.JPG", &jpeg_with_exif(0x4746, 0))), Some(0));
    assert_eq!(ratings::read(&t.file("DSC6.JPG", &jpeg_with_exif(0x0112, 1))), None, "no rating tag");
}

#[test]
fn reads_canon_cr3_cmt1_rating() {
    let t = Tmp::new();
    let mut f = Vec::new();
    f.extend_from_slice(&[0, 0, 0, 0x18]);
    f.extend_from_slice(b"ftypcrx \0\0\0\x01crx isom");
    let cmt = tiff(true, 0x4746, 5);
    f.extend_from_slice(&((cmt.len() + 8) as u32).to_be_bytes());
    f.extend_from_slice(b"CMT1");
    f.extend_from_slice(&cmt);
    f.resize(100_000, 0);
    assert_eq!(ratings::read(&t.file("IMG_0001.CR3", &f)), Some(5));
}

#[test]
fn reads_xmp_in_video_tail_and_ignores_rating_percent_name() {
    let t = Tmp::new();
    let mut v = vec![0u8; 900_000];
    v.extend_from_slice(b"<x:xmpmeta><rdf:Description xmp:RatingPercent=\"20\"><xmp:Rating>3</xmp:Rating></rdf:Description></x:xmpmeta>");
    assert_eq!(ratings::read(&t.file("C0001.MP4", &v)), Some(3));
    assert_eq!(ratings::from_xmp(br#"<rdf:Description MicrosoftPhoto:Rating="99"/>"#), Some(5));
    assert_eq!(ratings::from_xmp(br#"<rdf:Description xmp:Rating="-1"/>"#), Some(-1));
    assert_eq!(ratings::from_xmp(br#"<rdf:Description xmp:Rating="2.0"/>"#), Some(2));
    assert_eq!(ratings::from_xmp(b"no rating here"), None);
}

#[test]
fn sidecar_on_the_card_wins_over_the_file() {
    let t = Tmp::new();
    let p = t.file("DSC7.ARW", &tiff(true, 0x4746, 1));
    t.file("DSC7.xmp", br#"<x:xmpmeta><rdf:RDF><rdf:Description xmp:Rating="4"/></rdf:RDF></x:xmpmeta>"#);
    assert_eq!(ratings::read(&p), Some(4));
    assert_eq!(ratings::sidecar(&p).unwrap().file_name().unwrap(), "DSC7.xmp");
    // darktable style NAME.EXT.xmp
    let q = t.file("DSC8.ARW", &tiff(true, 0x4746, 1));
    t.file("DSC8.ARW.xmp", br#"<rdf:Description xmp:Rating="2"/>"#);
    assert_eq!(ratings::read(&q), Some(2));
}

#[test]
fn merging_keeps_the_rest_of_an_xmp() {
    let attr = r#"<x:xmpmeta><rdf:RDF><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="2" crs:Exposure2012="+0.5"/></rdf:RDF></x:xmpmeta>"#;
    let m = ratings::merge_xmp(attr, 4, None).unwrap();
    assert!(m.contains(r#"xmp:Rating="4""#) && m.contains(r#"crs:Exposure2012="+0.5""#));
    assert_eq!(ratings::merge_xmp(&m, 4, None), None, "nothing to change");

    let elem = "<rdf:Description><xmp:Rating>1</xmp:Rating><dc:title>x</dc:title></rdf:Description>";
    let m = ratings::merge_xmp(elem, -1, Some("Pick")).unwrap();
    assert!(m.contains("<xmp:Rating>-1</xmp:Rating>") && m.contains("<dc:title>x</dc:title>"));
    assert!(m.contains(r#"xmp:Label="Pick""#) && m.contains("xmlns:xmp="), "added with its namespace");

    let none = r#"<rdf:Description rdf:about="" xmlns:tiff="http://ns.adobe.com/tiff/1.0/" tiff:Make="SONY"/>"#;
    let m = ratings::merge_xmp(none, 3, None).unwrap();
    assert!(m.contains(r#"xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="3""#) && m.contains("tiff:Make"));
    assert_eq!(ratings::from_xmp(m.as_bytes()), Some(3));
}

#[test]
fn reads_nothing_from_files_too_small_or_odd() {
    let t = Tmp::new();
    assert_eq!(ratings::read(&t.file("empty.JPG", b"")), None);
    assert_eq!(ratings::read(&t.file("junk.ARW", b"II*\0\xff\xff\xff\xff")), None);
    assert_eq!(ratings::read(Path::new("/nonexistent/file.JPG")), None);
}
