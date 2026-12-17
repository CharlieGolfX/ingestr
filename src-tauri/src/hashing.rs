//! Checksums used for verification and hash lists, plus the C4 ID used by ASC MHL.

use std::io::{self, Read};
use std::path::Path;

pub enum Hasher {
    X32(xxhash_rust::xxh32::Xxh32),
    X64(xxhash_rust::xxh64::Xxh64),
    X3(Box<xxhash_rust::xxh3::Xxh3>),
    X128(Box<xxhash_rust::xxh3::Xxh3>),
    Md5(md5::Md5),
    Sha1(sha1::Sha1),
    C4(sha2::Sha512),
}

/// Algorithms Ingestr can compute: its own names ("xxh64", "xxh3", "md5", "sha1") plus
/// those found in hash lists from other tools ("xxh32", "xxh128", "c4").
pub fn supported(alg: &str) -> bool {
    matches!(alg, "xxh32" | "xxh64" | "xxh3" | "xxh128" | "md5" | "sha1" | "c4")
}

impl Hasher {
    pub fn new(alg: &str) -> Self {
        use md5::Digest;
        match alg {
            "xxh32" => Hasher::X32(xxhash_rust::xxh32::Xxh32::new(0)),
            "xxh3" => Hasher::X3(Box::new(xxhash_rust::xxh3::Xxh3::new())),
            "xxh128" => Hasher::X128(Box::new(xxhash_rust::xxh3::Xxh3::new())),
            "md5" => Hasher::Md5(md5::Md5::new()),
            "sha1" => Hasher::Sha1(sha1::Sha1::new()),
            "c4" => Hasher::C4(sha2::Sha512::new()),
            _ => Hasher::X64(xxhash_rust::xxh64::Xxh64::new(0)),
        }
    }

    pub fn update(&mut self, b: &[u8]) {
        use md5::Digest;
        match self {
            Hasher::X32(h) => h.update(b),
            Hasher::X64(h) => h.update(b),
            Hasher::X3(h) | Hasher::X128(h) => h.update(b),
            Hasher::Md5(h) => h.update(b),
            Hasher::Sha1(h) => h.update(b),
            Hasher::C4(h) => h.update(b),
        }
    }

    /// Lower-case hex (xxHash values big-endian, as hash lists write them); C4 as its ID.
    pub fn hex(self) -> String {
        use md5::Digest;
        match self {
            Hasher::X32(h) => format!("{:08x}", h.digest()),
            Hasher::X64(h) => format!("{:016x}", h.digest()),
            Hasher::X3(h) => format!("{:016x}", h.digest()),
            Hasher::X128(h) => format!("{:032x}", h.digest128()),
            Hasher::Md5(h) => h.finalize().iter().map(|b| format!("{b:02x}")).collect(),
            Hasher::Sha1(h) => h.finalize().iter().map(|b| format!("{b:02x}")).collect(),
            Hasher::C4(h) => c4_from_digest(&h.finalize()),
        }
    }
}

/// Hash a whole file; `progress` gets the byte count of each chunk read.
pub fn hash_file(path: &Path, alg: &str, progress: impl FnMut(u64) -> bool) -> io::Result<String> {
    hash_reader(std::fs::File::open(path)?, alg, progress)
}

/// Hash everything a reader gives (a file, or a file on a connected device).
pub fn hash_reader(mut f: impl Read, alg: &str, mut progress: impl FnMut(u64) -> bool) -> io::Result<String> {
    let mut h = Hasher::new(alg);
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    loop {
        let n = match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        h.update(&buf[..n]);
        if !progress(n as u64) {
            return Err(io::Error::other("cancelled"));
        }
    }
    Ok(h.hex())
}

const B58: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// C4 ID (SMPTE ST 2114): "c4" + the SHA-512 digest in base58, left-padded with '1' to 88.
pub fn c4_from_digest(digest: &[u8]) -> String {
    let mut n: Vec<u8> = digest.to_vec(); // big-endian number, divided by 58 repeatedly
    let mut out = Vec::with_capacity(88);
    while n.iter().any(|&b| b != 0) {
        let mut rem = 0u32;
        for b in n.iter_mut() {
            let cur = (rem << 8) | *b as u32;
            *b = (cur / 58) as u8;
            rem = cur % 58;
        }
        out.push(B58[rem as usize]);
    }
    while out.len() < 88 {
        out.push(b'1');
    }
    out.reverse();
    format!("c4{}", String::from_utf8(out).unwrap_or_default())
}

pub fn c4_of(bytes: &[u8]) -> String {
    use sha2::Digest;
    c4_from_digest(&sha2::Sha512::digest(bytes))
}
