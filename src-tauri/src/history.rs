//! Remembers what has been ingested (name + size + mtime), so cards re-inserted later
//! show exactly which files are new. Append-only TSV, loaded into a HashSet at startup.

use parking_lot::Mutex;
use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;

pub struct History {
    set: Mutex<HashSet<(String, u64, i64)>>,
    file: PathBuf,
}

static H: OnceLock<History> = OnceLock::new();

pub fn init(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("ingested.tsv");
    let mut set = HashSet::new();
    if let Ok(s) = std::fs::read_to_string(&file) {
        for l in s.lines() {
            let mut it = l.split('\t');
            if let (Some(n), Some(sz), Some(mt)) = (it.next(), it.next(), it.next()) {
                if let (Ok(sz), Ok(mt)) = (sz.parse(), mt.parse()) {
                    set.insert((n.to_string(), sz, mt));
                }
            }
        }
    }
    let _ = H.set(History { set: Mutex::new(set), file });
}

pub fn get() -> &'static History {
    H.get().expect("history::init")
}

impl History {
    pub fn contains(&self, name: &str, size: u64, mtime_s: i64) -> bool {
        self.set.lock().contains(&(name.to_string(), size, mtime_s))
    }

    /// rows: (name, size, mtime_s, hash, destination)
    pub fn record(&self, rows: &[(String, u64, i64, String, String)]) {
        if rows.is_empty() {
            return;
        }
        let mut set = self.set.lock();
        let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.file) else { return };
        let now = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
        let mut buf = String::new();
        for (n, s, m, h, d) in rows {
            if set.insert((n.clone(), *s, *m)) {
                buf.push_str(&format!("{n}\t{s}\t{m}\t{h}\t{d}\t{now}\n"));
            }
        }
        let _ = f.write_all(buf.as_bytes());
    }

    pub fn clear(&self) {
        self.set.lock().clear();
        let _ = std::fs::remove_file(&self.file);
    }
}
