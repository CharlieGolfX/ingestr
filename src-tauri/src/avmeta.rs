//! Video and audio metadata: native MP4/MOV box parsing and WAV/BWF chunk parsing,
//! with ffprobe as a fallback for everything else (MXF, MTS, MKV, ...).

/// Longest ffprobe/ffmpeg may take to read metadata or a waveform.
const LIMIT: std::time::Duration = std::time::Duration::from_secs(20);

use crate::raw::{read_at, read_vec};
use crate::tools;
use serde::Serialize;
use std::fs::File;
use std::process::Command;

#[derive(Debug, Default, Clone, Serialize)]
pub struct AvMeta {
    pub duration: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub codec: Option<String>,
    pub audio_codec: Option<String>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u32>,
    pub bits: Option<u32>,
    pub scene: Option<String>,
    pub take: Option<String>,
    pub tape: Option<String>,
    pub note: Option<String>,
    pub timecode: Option<String>,
}

// ------------------------------------------------------------------ MP4 / MOV

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}
fn be64(b: &[u8]) -> u64 {
    u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// Iterate child boxes of [start, end): returns (type, payload_off, payload_end).
fn boxes(f: &File, start: u64, end: u64) -> Vec<([u8; 4], u64, u64)> {
    let mut v = Vec::new();
    let mut p = start;
    let mut hdr = [0u8; 16];
    while p + 8 <= end && v.len() < 4096 {
        if read_at(f, &mut hdr, p).unwrap_or(0) < 8 {
            break;
        }
        let mut size = be32(&hdr[0..4]) as u64;
        let typ = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let mut hl = 8;
        if size == 1 {
            size = be64(&hdr[8..16]);
            hl = 16;
        } else if size == 0 {
            size = end - p;
        }
        if size < hl || p + size > end + 8 {
            break;
        }
        v.push((typ, p + hl, (p + size).min(end)));
        p += size;
    }
    v
}

fn child(f: &File, s: u64, e: u64, t: &[u8; 4]) -> Option<(u64, u64)> {
    boxes(f, s, e).into_iter().find(|b| &b.0 == t).map(|b| (b.1, b.2))
}

pub fn mp4_meta(f: &File) -> Option<AvMeta> {
    let flen = f.metadata().ok()?.len();
    let (ms, me) = child(f, 0, flen, b"moov")?;
    let mut m = AvMeta::default();
    if let Some((s, _)) = child(f, ms, me, b"mvhd") {
        let d = read_vec(f, s, 32).ok()?;
        let (ts, dur) = if d[0] == 1 { (be32(&d[20..24]), be64(&d[24..32])) } else { (be32(&d[12..16]), be32(&d[16..20]) as u64) };
        if ts > 0 {
            m.duration = Some(dur as f64 / ts as f64);
        }
    }
    for (t, ts_, te) in boxes(f, ms, me) {
        if &t != b"trak" {
            continue;
        }
        let Some((ds, de)) = child(f, ts_, te, b"mdia") else { continue };
        let Some((hs, _)) = child(f, ds, de, b"hdlr") else { continue };
        let h = read_vec(f, hs, 12).ok()?;
        let handler = &h[8..12];
        let timescale = child(f, ds, de, b"mdhd").and_then(|(s, _)| {
            let d = read_vec(f, s, 24).ok()?;
            Some(if d[0] == 1 { be32(&d[20..24]) } else { be32(&d[12..16]) })
        });
        let stbl = child(f, ds, de, b"minf").and_then(|(s, e)| child(f, s, e, b"stbl"));
        let fourcc = stbl.and_then(|(s, e)| child(f, s, e, b"stsd")).and_then(|(s, _)| {
            let d = read_vec(f, s, 16).ok()?;
            Some(String::from_utf8_lossy(&d[12..16]).trim().to_string())
        });
        if handler == b"vide" && m.codec.is_none() {
            m.codec = fourcc.map(|c| codec_name(&c));
            if let Some((s, _)) = child(f, ts_, te, b"tkhd") {
                let d = read_vec(f, s, 92).ok()?;
                let o = if d[0] == 1 { 88 } else { 76 };
                if d.len() >= o + 8 {
                    m.width = Some(be32(&d[o..o + 4]) >> 16);
                    m.height = Some(be32(&d[o + 4..o + 8]) >> 16);
                }
            }
            if let (Some(ts), Some((s, e))) = (timescale, stbl) {
                if let Some((ss, _)) = child(f, s, e, b"stts") {
                    let d = read_vec(f, ss, 16).ok()?;
                    let delta = be32(&d[12..16]);
                    if delta > 0 {
                        m.fps = Some(((ts as f64 / delta as f64) * 1000.0).round() / 1000.0);
                    }
                }
            }
        } else if handler == b"soun" && m.audio_codec.is_none() {
            m.audio_codec = fourcc;
        }
    }
    Some(m)
}

fn codec_name(fourcc: &str) -> String {
    match fourcc {
        "avc1" | "avc3" => "H.264",
        "hvc1" | "hev1" => "HEVC",
        "apch" => "ProRes 422 HQ",
        "apcn" => "ProRes 422",
        "apcs" => "ProRes 422 LT",
        "apco" => "ProRes Proxy",
        "ap4h" => "ProRes 4444",
        "ap4x" => "ProRes 4444 XQ",
        "aprn" | "aprh" => "ProRes RAW",
        "av01" => "AV1",
        "mp4v" => "MPEG-4",
        "jpeg" | "mjpa" | "mjpg" => "MJPEG",
        "dvh1" | "dvhe" => "Dolby Vision",
        "brxq" | "brhq" | "brst" | "brlt" | "brpx" => "Blackmagic RAW",
        other => other,
    }
    .to_string()
}

// ------------------------------------------------------------------ WAV / BWF

pub struct WavFmt {
    pub format: u16,
    pub channels: u16,
    pub rate: u32,
    pub bits: u16,
    pub block_align: u16,
    pub data_off: u64,
    pub data_len: u64,
}

pub fn wav_parse(f: &File, m: &mut AvMeta) -> Option<WavFmt> {
    let flen = f.metadata().ok()?.len();
    let h = read_vec(f, 0, 12).ok()?;
    if h.len() < 12 || !(&h[0..4] == b"RIFF" || &h[0..4] == b"RF64" || &h[0..4] == b"BW64") || &h[8..12] != b"WAVE" {
        return None;
    }
    let mut p = 12u64;
    let mut fmt: Option<WavFmt> = None;
    let mut ds64_data: Option<u64> = None;
    let mut hdr = [0u8; 8];
    while p + 8 <= flen {
        if read_at(f, &mut hdr, p).ok()? < 8 {
            break;
        }
        let id = [hdr[0], hdr[1], hdr[2], hdr[3]];
        let mut size = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as u64;
        let body = p + 8;
        match &id {
            b"ds64" => {
                let d = read_vec(f, body, 24).ok()?;
                if d.len() >= 16 {
                    ds64_data = Some(u64::from_le_bytes(d[8..16].try_into().ok()?));
                }
            }
            b"fmt " => {
                let d = read_vec(f, body, 24).ok()?;
                if d.len() >= 16 {
                    let mut format = u16::from_le_bytes([d[0], d[1]]);
                    if format == 0xFFFE && d.len() >= 24 {
                        // WAVE_FORMAT_EXTENSIBLE: subformat lives later; assume PCM/float from bits
                        format = 1;
                    }
                    fmt = Some(WavFmt {
                        format,
                        channels: u16::from_le_bytes([d[2], d[3]]),
                        rate: u32::from_le_bytes([d[4], d[5], d[6], d[7]]),
                        block_align: u16::from_le_bytes([d[12], d[13]]),
                        bits: u16::from_le_bytes([d[14], d[15]]),
                        data_off: 0,
                        data_len: 0,
                    });
                }
            }
            b"data" => {
                if size == 0xFFFF_FFFF {
                    size = ds64_data.unwrap_or(flen - body);
                }
                if let Some(w) = fmt.as_mut() {
                    w.data_off = body;
                    w.data_len = size.min(flen - body);
                }
            }
            b"bext" => {
                if let Ok(d) = read_vec(f, body, 256) {
                    let s = String::from_utf8_lossy(&d).trim_matches('\0').trim().to_string();
                    let s = s.split('\0').next().unwrap_or("").trim().to_string();
                    if !s.is_empty() {
                        m.note = Some(s);
                    }
                }
            }
            b"iXML" if size < 512 * 1024 => {
                if let Ok(d) = read_vec(f, body, size as usize) {
                    let x = String::from_utf8_lossy(&d);
                    m.scene = xml_tag(&x, "SCENE");
                    m.take = xml_tag(&x, "TAKE");
                    m.tape = xml_tag(&x, "TAPE");
                    if m.note.is_none() {
                        m.note = xml_tag(&x, "NOTE");
                    }
                }
            }
            _ => {}
        }
        p = body + size + (size & 1);
    }
    let w = fmt?;
    m.sample_rate = Some(w.rate);
    m.channels = Some(w.channels as u32);
    m.bits = Some(w.bits as u32);
    m.audio_codec = Some(if w.format == 3 { "PCM float".into() } else { "PCM".into() });
    if w.block_align > 0 && w.rate > 0 {
        m.duration = Some(w.data_len as f64 / w.block_align as f64 / w.rate as f64);
    }
    Some(w)
}

fn xml_tag(x: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let s = x.find(&open)? + open.len();
    let e = x[s..].find(&close)? + s;
    let v = x[s..e].trim();
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}

/// Approximate waveform peaks by sampling small windows spread across the data
/// chunk. Reads ~buckets*8KB regardless of file size: instant even for 2 GB polywavs.
pub fn wav_peaks(f: &File, w: &WavFmt, buckets: usize) -> Vec<f32> {
    let bytes_per_sample = (w.bits / 8).max(1) as usize;
    let frame = (w.block_align as usize).max(bytes_per_sample * w.channels.max(1) as usize);
    if w.data_len == 0 || frame == 0 {
        return vec![];
    }
    let frames_total = w.data_len / frame as u64;
    let win_frames = ((8192 / frame).max(1) as u64).min(frames_total.max(1));
    let mut out = Vec::with_capacity(buckets);
    let mut buf = vec![0u8; win_frames as usize * frame];
    for i in 0..buckets {
        let start_frame = frames_total * i as u64 / buckets as u64;
        let off = w.data_off + start_frame * frame as u64;
        let n = read_at(f, &mut buf, off).unwrap_or(0);
        let mut peak = 0f32;
        for fr in buf[..n].chunks_exact(frame) {
            for c in 0..w.channels as usize {
                let s = &fr[c * bytes_per_sample..(c + 1) * bytes_per_sample];
                let v = match (bytes_per_sample, w.format) {
                    (2, _) => i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0,
                    (3, _) => (((s[2] as i32) << 24 | (s[1] as i32) << 16 | (s[0] as i32) << 8) >> 8) as f32 / 8_388_608.0,
                    (4, 3) => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                    (4, _) => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2_147_483_648.0,
                    (1, _) => (s[0] as f32 - 128.0) / 128.0,
                    _ => 0.0,
                };
                peak = peak.max(v.abs());
            }
        }
        out.push(peak.min(1.0));
    }
    out
}

/// Peaks for compressed audio via ffmpeg (decodes at 4 kHz mono: fast).
pub fn ffmpeg_peaks(path: &str, buckets: usize) -> Vec<f32> {
    let Some(ff) = tools::ffmpeg() else { return vec![] };
    let mut c = Command::new(ff);
    c.args(["-hide_banner", "-loglevel", "error", "-i", path, "-vn", "-ac", "1", "-ar", "4000", "-f", "s16le", "-"]);
    let Some(o) = tools::output_within(&mut c, LIMIT) else { return vec![] };
    let s: Vec<i16> = o.stdout.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    if s.is_empty() {
        return vec![];
    }
    let per = (s.len() / buckets).max(1);
    s.chunks(per)
        .take(buckets)
        .map(|c| c.iter().map(|v| (*v as f32 / 32768.0).abs()).fold(0f32, f32::max))
        .collect()
}

// ------------------------------------------------------------------ ffprobe

pub fn ffprobe_meta(path: &str) -> Option<AvMeta> {
    let fp = tools::ffprobe()?;
    let mut c = Command::new(fp);
    c.args([
        "-v", "error", "-print_format", "json", "-show_entries",
        "format=duration:format_tags=timecode:stream=codec_type,codec_name,profile,width,height,avg_frame_rate,r_frame_rate,sample_rate,channels,bits_per_raw_sample:stream_tags=timecode",
        path,
    ]);
    let o = tools::output_within(&mut c, LIMIT)?;
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).ok()?;
    let mut m = AvMeta::default();
    m.duration = v["format"]["duration"].as_str().and_then(|s| s.parse().ok());
    m.timecode = v["format"]["tags"]["timecode"].as_str().map(String::from);
    for s in v["streams"].as_array()? {
        match s["codec_type"].as_str() {
            Some("video") if m.codec.is_none() => {
                let name = s["codec_name"].as_str().unwrap_or("").to_string();
                let prof = s["profile"].as_str().unwrap_or("");
                m.codec = Some(match name.as_str() {
                    "h264" => "H.264".into(),
                    "hevc" => "HEVC".into(),
                    "prores" if !prof.is_empty() => format!("ProRes {prof}"),
                    "mpeg2video" => "MPEG-2".into(),
                    _ => name.to_uppercase(),
                });
                m.width = s["width"].as_u64().map(|x| x as u32);
                m.height = s["height"].as_u64().map(|x| x as u32);
                let fr = s["avg_frame_rate"].as_str().filter(|x| *x != "0/0").or(s["r_frame_rate"].as_str());
                if let Some((a, b)) = fr.and_then(|x| x.split_once('/')) {
                    if let (Ok(a), Ok(b)) = (a.parse::<f64>(), b.parse::<f64>()) {
                        if b > 0.0 {
                            m.fps = Some((a / b * 1000.0).round() / 1000.0);
                        }
                    }
                }
                if m.timecode.is_none() {
                    m.timecode = s["tags"]["timecode"].as_str().map(String::from);
                }
            }
            Some("audio") if m.audio_codec.is_none() => {
                m.audio_codec = s["codec_name"].as_str().map(|x| x.to_uppercase());
                m.sample_rate = s["sample_rate"].as_str().and_then(|x| x.parse().ok());
                m.channels = s["channels"].as_u64().map(|x| x as u32);
            }
            _ => {}
        }
    }
    Some(m)
}

pub fn video_codec_ffprobe(path: &str) -> Option<String> {
    let fp = tools::ffprobe()?;
    let mut c = Command::new(fp);
    c.args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name", "-of", "csv=p=0", path]);
    let o = tools::output_within(&mut c, LIMIT)?;
    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}
