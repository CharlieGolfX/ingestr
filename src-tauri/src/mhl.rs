//! Hash lists: writing classic MHL v1.1 and ASC MHL v2, reading them (and Ingestr's CSV
//! reports) back, and re-checking a backup against them.
//!
//! ASC MHL keeps an `ascmhl/` folder at the root of the copied folder. Each ingest into that
//! folder adds a numbered generation (`0001_<folder>_<date>Z.mhl`), and `ascmhl_chain.xml`
//! seals every generation with its C4 ID so later edits to the history are detectable.

use crate::hashing;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::Instant;

/// One copied file to list, with its path relative to the folder the list describes.
pub struct Row {
    pub rel: String,
    pub size: u64,
    pub mtime: i64,
    pub hash: String,
}

pub struct Creator {
    pub start: chrono::DateTime<chrono::Utc>,
    pub finish: chrono::DateTime<chrono::Utc>,
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn unesc(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn iso(t: chrono::DateTime<chrono::Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}

fn iso_secs(s: i64) -> String {
    chrono::DateTime::from_timestamp(s, 0).map(iso).unwrap_or_default()
}

fn who() -> (String, String) {
    let host = sysinfo::System::host_name().unwrap_or_default();
    let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
    (host, user)
}

// ------------------------------------------------------------------ classic MHL v1.1

/// Tag for an algorithm in MHL v1.1, which only knows MD5, SHA-1 and xxHash.
pub fn classic_tag(alg: &str) -> Option<&'static str> {
    match alg {
        "md5" => Some("md5"),
        "sha1" => Some("sha1"),
        "xxh64" => Some("xxhash64be"),
        _ => None,
    }
}

/// Classic MHL v1.1 (Silverstack, ShotPut, Hedge, YoYotta, mhl-tool). None if the
/// algorithm can't be expressed in this format.
pub fn classic(rows: &[Row], alg: &str, c: &Creator) -> Option<String> {
    let tag = classic_tag(alg)?;
    let (host, user) = who();
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<hashlist version=\"1.1\">\n  <creatorinfo>\n");
    x.push_str(&format!("    <username>{}</username>\n    <hostname>{}</hostname>\n", esc(&user), esc(&host)));
    x.push_str(&format!("    <tool>Ingestr {}</tool>\n", env!("CARGO_PKG_VERSION")));
    x.push_str(&format!(
        "    <startdate>{}</startdate>\n    <finishdate>{}</finishdate>\n",
        c.start.format("%Y-%m-%dT%H:%M:%SZ"),
        c.finish.format("%Y-%m-%dT%H:%M:%SZ")
    ));
    x.push_str("  </creatorinfo>\n");
    for r in rows {
        let md = chrono::DateTime::from_timestamp(r.mtime, 0).map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string()).unwrap_or_default();
        x.push_str(&format!(
            "  <hash>\n    <file>{}</file>\n    <size>{}</size>\n    <lastmodificationdate>{md}</lastmodificationdate>\n    <{tag}>{}</{tag}>\n    <hashdate>{}</hashdate>\n  </hash>\n",
            esc(&r.rel),
            r.size,
            r.hash,
            c.finish.format("%Y-%m-%dT%H:%M:%SZ")
        ));
    }
    x.push_str("</hashlist>\n");
    Some(x)
}

// ------------------------------------------------------------------ ASC MHL v2

/// Tag for an algorithm in ASC MHL v2.
pub fn asc_tag(alg: &str) -> Option<&'static str> {
    match alg {
        "md5" => Some("md5"),
        "sha1" => Some("sha1"),
        "xxh64" => Some("xxh64"),
        "xxh3" => Some("xxh3"),
        "xxh128" => Some("xxh128"),
        "c4" => Some("c4"),
        _ => None,
    }
}

fn asc_generation(rows: &[Row], alg: &str, c: &Creator) -> Option<String> {
    let tag = asc_tag(alg)?;
    let (host, user) = who();
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<hashlist version=\"2.0\" xmlns=\"urn:ASC:MHL:v2.0\">\n");
    x.push_str("  <creatorinfo>\n");
    x.push_str(&format!("    <creationdate>{}</creationdate>\n", iso(c.finish)));
    x.push_str(&format!("    <hostname>{}</hostname>\n", esc(&host)));
    x.push_str(&format!("    <tool version=\"{}\">Ingestr</tool>\n", env!("CARGO_PKG_VERSION")));
    if !user.is_empty() {
        x.push_str(&format!("    <author>\n      <name>{}</name>\n    </author>\n", esc(&user)));
    }
    x.push_str("  </creatorinfo>\n");
    x.push_str("  <processinfo>\n    <process>transfer</process>\n    <ignore>\n");
    for p in [".DS_Store", "ascmhl", "ascmhl/"] {
        x.push_str(&format!("      <pattern>{p}</pattern>\n"));
    }
    x.push_str("    </ignore>\n  </processinfo>\n  <hashes>\n");
    for r in rows {
        x.push_str(&format!(
            "    <hash>\n      <path size=\"{}\" lastmodificationdate=\"{}\">{}</path>\n      <{tag} action=\"original\" hashdate=\"{}\">{}</{tag}>\n    </hash>\n",
            r.size,
            iso_secs(r.mtime),
            esc(&r.rel),
            iso(c.finish),
            r.hash
        ));
    }
    x.push_str("  </hashes>\n</hashlist>\n");
    Some(x)
}

/// Add a generation to `<root>/ascmhl/` and re-seal the chain. Returns the new file.
pub fn write_asc(root: &Path, rows: &[Row], alg: &str, c: &Creator) -> std::io::Result<Option<PathBuf>> {
    let Some(xml) = asc_generation(rows, alg, c) else { return Ok(None) };
    let dir = root.join("ascmhl");
    std::fs::create_dir_all(&dir)?;
    let mut chain = read_chain(&dir);
    let seq = chain.iter().map(|e| e.0).max().unwrap_or(0).max(highest_generation(&dir)) + 1;
    let folder = root.file_name().map(|n| crate::ingest::sanitize(&n.to_string_lossy()).replace(' ', "_")).unwrap_or_else(|| "root".into());
    let name = format!("{seq:04}_{folder}_{}.mhl", c.finish.format("%Y-%m-%d_%H%M%SZ"));
    let file = dir.join(&name);
    std::fs::write(&file, &xml)?;
    chain.push((seq, name, hashing::c4_of(xml.as_bytes())));
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ascmhldirectory xmlns=\"urn:ASC:MHL:DIRECTORY:v2.0\">\n");
    for (seq, path, c4) in &chain {
        x.push_str(&format!("  <hashlist sequencenr=\"{seq}\">\n    <path>{}</path>\n    <c4>{c4}</c4>\n  </hashlist>\n", esc(path)));
    }
    x.push_str("</ascmhldirectory>\n");
    let tmp = dir.join("ascmhl_chain.xml.tmp");
    std::fs::write(&tmp, x)?;
    std::fs::rename(&tmp, dir.join("ascmhl_chain.xml"))?;
    Ok(Some(file))
}

fn highest_generation(dir: &Path) -> u32 {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter_map(|e| e.file_name().to_string_lossy().get(..4).and_then(|n| n.parse::<u32>().ok())).max().unwrap_or(0))
        .unwrap_or(0)
}

fn read_chain(dir: &Path) -> Vec<(u32, String, String)> {
    let Ok(s) = std::fs::read_to_string(dir.join("ascmhl_chain.xml")) else { return vec![] };
    elements(&s, "hashlist")
        .into_iter()
        .filter_map(|(attrs, body)| {
            let seq = attr(attrs, "sequencenr")?.parse().ok()?;
            let path = element(body, "path")?.1;
            let c4 = element(body, "c4")?.1;
            Some((seq, unesc(path.trim()), c4.trim().to_string()))
        })
        .collect()
}

// ------------------------------------------------------------------ minimal XML reading

/// All `<tag …>body</tag>` occurrences as (attributes, body).
fn elements<'a>(s: &'a str, tag: &str) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
    let mut rest = s;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        // must be exactly this tag, not a longer name sharing the prefix
        if !after.starts_with(['>', ' ', '\t', '\n', '\r', '/']) {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        let attrs = &after[..gt];
        if attrs.ends_with('/') {
            out.push((attrs.trim_end_matches('/'), ""));
            rest = &after[gt + 1..];
            continue;
        }
        let body_start = &after[gt + 1..];
        let Some(end) = body_start.find(&close) else { break };
        out.push((attrs, &body_start[..end]));
        rest = &body_start[end + close.len()..];
    }
    out
}

fn element<'a>(s: &'a str, tag: &str) -> Option<(&'a str, &'a str)> {
    elements(s, tag).into_iter().next()
}

fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let i = attrs.find(&key)? + key.len();
    let j = attrs[i..].find('"')?;
    Some(&attrs[i..i + j])
}

// ------------------------------------------------------------------ reading hash lists

/// One file listed in a hash list.
#[derive(Debug, Clone)]
pub struct Entry {
    pub rel: String,
    pub size: Option<u64>,
    /// Ingestr algorithm name ("xxh64", "md5", …) or the unknown tag as found
    pub alg: String,
    /// classic MHL "xxhash"/"xxhash64" may be written in other encodings; compared leniently
    pub lenient: bool,
    pub hash: String,
}

/// A hash list ready to check: the folder its paths are relative to, and its entries.
pub struct HashList {
    pub base: PathBuf,
    pub kind: &'static str,
    pub entries: Vec<Entry>,
}

const CLASSIC_TAGS: &[(&str, &str, bool)] = &[
    ("xxhash64be", "xxh64", false),
    ("xxhash64", "xxh64", true),
    ("xxhash", "xxh32", true),
    ("xxh3", "xxh3", false),
    ("md5", "md5", false),
    ("sha1", "sha1", false),
];
const ASC_TAGS: &[&str] = &["xxh64", "xxh3", "xxh128", "md5", "sha1", "c4", "xxh32"];

/// Open what the user picked: an ASC MHL generation file or `ascmhl` folder (all
/// generations are read, newest hash wins), the folder containing `ascmhl`, a classic
/// `.mhl`, or an Ingestr `.csv` report.
pub fn load(path: &Path) -> Result<HashList, String> {
    if path.is_dir() {
        let dir = if path.file_name().is_some_and(|n| n == "ascmhl") { path.to_path_buf() } else { path.join("ascmhl") };
        if dir.is_dir() {
            return load_asc_dir(&dir);
        }
        return Err("This folder has no ascmhl history. Choose a .mhl or .csv file, or a folder with an ascmhl folder inside.".into());
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("Can't read {}: {e}", path.display()))?;
    let parent = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if ext == "csv" {
        return Ok(HashList { base: parent, kind: "Ingestr CSV report", entries: parse_csv(&text) });
    }
    if text.contains("urn:ASC:MHL:v2.0") {
        if parent.file_name().is_some_and(|n| n == "ascmhl") {
            return load_asc_dir(&parent);
        }
        return Ok(HashList { base: parent, kind: "ASC MHL", entries: parse_asc(&text) });
    }
    if text.contains("<hashlist") {
        return Ok(HashList { base: parent, kind: "MHL", entries: parse_classic(&text) });
    }
    Err("Not a hash list Ingestr can read (MHL, ASC MHL or Ingestr CSV).".into())
}

fn load_asc_dir(dir: &Path) -> Result<HashList, String> {
    let mut gens: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "mhl"))
        .collect();
    if gens.is_empty() {
        return Err("The ascmhl folder has no hash lists.".into());
    }
    gens.sort();
    let mut latest: std::collections::BTreeMap<String, Entry> = std::collections::BTreeMap::new();
    for g in gens {
        if let Ok(t) = std::fs::read_to_string(&g) {
            for e in parse_asc(&t) {
                latest.insert(e.rel.clone(), e);
            }
        }
    }
    Ok(HashList { base: dir.parent().unwrap_or(dir).to_path_buf(), kind: "ASC MHL", entries: latest.into_values().collect() })
}

fn parse_asc(text: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    for (_, body) in elements(text, "hash") {
        let Some((pattrs, p)) = element(body, "path") else { continue };
        let size = attr(pattrs, "size").and_then(|s| s.parse().ok());
        for tag in ASC_TAGS {
            if let Some((_, h)) = element(body, tag) {
                out.push(Entry { rel: unesc(p.trim()), size, alg: tag.to_string(), lenient: false, hash: h.trim().to_string() });
                break;
            }
        }
    }
    out
}

fn parse_classic(text: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    for (_, body) in elements(text, "hash") {
        let Some((_, file)) = element(body, "file") else { continue };
        let size = element(body, "size").and_then(|(_, s)| s.trim().parse().ok());
        for (tag, alg, lenient) in CLASSIC_TAGS {
            if let Some((_, h)) = element(body, tag) {
                out.push(Entry { rel: unesc(file.trim()), size, alg: alg.to_string(), lenient: *lenient, hash: h.trim().to_string() });
                break;
            }
        }
    }
    out
}

/// Ingestr CSV: status,file,size,modified,hash_algorithm,hash (failed rows are skipped).
fn parse_csv(text: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        let cols = csv_split(line);
        if cols.len() < 6 || cols[0] == "failed" || cols[5].is_empty() {
            continue;
        }
        out.push(Entry { rel: cols[1].clone(), size: cols[2].parse().ok(), alg: cols[4].clone(), lenient: false, hash: cols[5].clone() });
    }
    out
}

fn csv_split(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

// ------------------------------------------------------------------ re-checking a backup

#[derive(Debug, Clone, Serialize)]
pub struct Problem {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct VerifyProgress {
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VerifyResult {
    pub list: String,
    pub kind: String,
    pub base: String,
    pub files_total: usize,
    pub ok: usize,
    pub changed: Vec<Problem>,
    pub missing: Vec<String>,
    pub unsupported: usize,
    pub cancelled: bool,
    pub seconds: f64,
}

static CANCEL: AtomicBool = AtomicBool::new(false);

pub fn cancel_verify() {
    CANCEL.store(true, SeqCst);
}

fn matches(e: &Entry, computed_hex: &str) -> bool {
    let want = e.hash.trim().to_ascii_lowercase();
    if want == computed_hex {
        return true;
    }
    if !e.lenient {
        return false;
    }
    // Some tools wrote xxHash little-endian or as a decimal number.
    let le: String = (0..computed_hex.len() / 2).rev().map(|i| &computed_hex[i * 2..i * 2 + 2]).collect();
    let dec = u64::from_str_radix(computed_hex, 16).map(|v| v.to_string()).unwrap_or_default();
    want == le || want == dec
}

/// Re-read every listed file under `list.base` and compare it with the list.
pub fn verify(path: &Path, mut progress: impl FnMut(&VerifyProgress)) -> Result<VerifyResult, String> {
    CANCEL.store(false, SeqCst);
    let t0 = Instant::now();
    let list = load(path)?;
    let mut res = VerifyResult {
        list: path.to_string_lossy().to_string(),
        kind: list.kind.to_string(),
        base: list.base.to_string_lossy().to_string(),
        files_total: list.entries.len(),
        ok: 0,
        changed: vec![],
        missing: vec![],
        unsupported: 0,
        cancelled: false,
        seconds: 0.0,
    };
    let mut p = VerifyProgress {
        files_total: list.entries.len(),
        bytes_total: list.entries.iter().map(|e| e.size.unwrap_or(0)).sum(),
        ..Default::default()
    };
    let mut last = Instant::now();
    for e in &list.entries {
        if CANCEL.load(SeqCst) {
            res.cancelled = true;
            break;
        }
        let full = crate::ingest::join_rel(&list.base.to_string_lossy(), &e.rel);
        p.current = e.rel.clone();
        progress(&p);
        match std::fs::metadata(&full) {
            Err(_) => res.missing.push(e.rel.clone()),
            Ok(m) if e.size.is_some_and(|s| s != m.len()) => res.changed.push(Problem {
                path: e.rel.clone(),
                reason: format!("size is {} bytes, the list says {}", m.len(), e.size.unwrap_or(0)),
            }),
            Ok(_) if !hashing::supported(&e.alg) => res.unsupported += 1,
            Ok(_) => {
                let r = hashing::hash_file(&full, &e.alg, |n| {
                    p.bytes_done += n;
                    if last.elapsed().as_millis() > 200 {
                        progress(&p);
                        last = Instant::now();
                    }
                    !CANCEL.load(SeqCst)
                });
                match r {
                    Ok(h) if matches(e, &h) => res.ok += 1,
                    Ok(_) => res.changed.push(Problem { path: e.rel.clone(), reason: format!("{} checksum differs", e.alg.to_uppercase()) }),
                    Err(err) if err.to_string() == "cancelled" => {
                        res.cancelled = true;
                        break;
                    }
                    Err(err) => res.changed.push(Problem { path: e.rel.clone(), reason: format!("can't read: {err}") }),
                }
            }
        }
        p.files_done += 1;
    }
    progress(&p);
    res.seconds = t0.elapsed().as_secs_f64();
    Ok(res)
}
