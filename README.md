# Ingestr

Fast, verified camera-media ingest for macOS, Windows and Linux. Insert a card and
it opens by itself with the new files already selected. One click (or none, with
auto-ingest) copies them to one or more destinations, local or network, with every
copy checksum-verified before it gets its final name.

Built with **Tauri 2** (Rust core, native webview UI in Svelte 5). The app bundle is
about 8 MB.

![Ingestr with a card open: new files selected, destinations and folders on the right](docs/browse.jpg)

> **Alpha.** Ingestr is early software. Keep your cards until you have checked the copies.

## Download

**macOS 12 or later, Apple silicon and Intel:** get the `.dmg` from
[Releases](https://github.com/CharlieGolfX/ingestr/releases), open it and drag Ingestr to
Applications.

The alpha isn't notarized by Apple, so macOS blocks it the first time. Open it once, then go to
System Settings → Privacy & Security and click **Open Anyway**.

From 0.1.0-alpha.2 on, Ingestr tells you when a new version is out and installs it when you say
so. It asks GitHub at startup and once a day; switch that off in Settings → General. From
0.1.0-alpha.1, download the new version by hand once.

There are no Windows or Linux downloads yet; you can [build it yourself](#develop).

## Screenshots

| Copying and verifying | Full-size preview |
|---|---|
| ![An ingest running, with copy and verify progress](docs/ingest.jpg) | ![A photo in the viewer with rating and exposure details](docs/viewer.jpg) |

| How folders and dates are written |
|---|
| ![Settings for month, day and date folders](docs/settings.jpg) |

The photos, cards and drives shown are generated examples.

## Layout

| Left | Center | Right |
|---|---|---|
| Cards & devices (auto-detected, with camera brand/format), network shares, folders, folder tree with media counts | Virtualized thumbnail grid / list, filters (photos/video/audio/other, *new only*), search, sort, marquee + keyboard selection, Quick Look viewer | Selection summary, destinations with free space, naming templates with live example, verification, automation, the Ingest button |

Keyboard: `Space` preview · `←→↑↓` move (`⇧` extends) · `N` select new · `⌘A` all ·
`⌘↩` ingest · `1–5` filters · `+/−` thumbnail size · viewer: `S` select, `Z` 100 %,
`J K L` shuttle, `, .` frame step.

## Speed

Measured on an M-series MacBook SSD with a 3.2 GB file:

| | time | throughput |
|---|---|---|
| `cp` | 1.35 s | 2.4 GB/s |
| Ingestr, no verify | 1.01 s | **3.2 GB/s** |
| Ingestr, full xxHash64 verify (uncached re-read) | 1.52 s | 2.1 GB/s |
| Ingestr, 2 destinations + verify | 2.03 s | 1.6 GB/s source (3.2 GB/s written) |

How:

- **Read once, write many.** The source is read once; hashing and every destination
  writer run on their own threads, fed through bounded queues of recycled 8 MiB
  buffers. Throughput is set by the slowest device, not the sum of all of them.
- **Verification overlaps copying.** Each destination has its own verifier, so file N
  is verified while file N+1 copies.
- **Verification that means something.** Copies are `fsync`ed, then re-read with
  `F_NOCACHE` (macOS) or after `POSIX_FADV_DONTNEED` (Linux), so the check reads the
  disk or file server, not RAM.
- **Atomic placement.** Files are written as `.name.ingestrpart` and renamed only after
  they verify. A destination never holds a partial or corrupt file under a real name.
- **Small files** skip the pipeline entirely (one read, one write), and several files
  are copied in parallel, which hides network latency.
- **Previews never demosaic.** RAW thumbnails come from the JPEG previews the camera
  already embedded (TIFF IFDs, CR3 boxes, RAF header, or a marker scan), decoded with
  DCT-domain downscaling. A Sony ARW takes about 5 ms. Thumbnails are produced
  newest-request-first, so what you are looking at renders first, and are cached on
  disk so a re-inserted card is instant.

## Safety & automation

- Checksums: xxHash64 (default), XXH3, MD5, SHA-1. Hash lists are written next to the
  ingested media: ASC MHL (an `ascmhl` folder whose generations are sealed with C4 IDs),
  classic MHL v1.1, or both, plus a CSV report.
- **Verify Backup** (File menu) re-reads a copy and checks it against an ASC MHL, classic
  MHL (from Ingestr or other tools) or Ingestr CSV, listing changed and missing files.
- An ingest history (name + size + time, confirmed by a content fingerprint) marks files
  as *ingested before* on any card, any day. *Select new* only picks what is missing.
- **Safe to format**: a card shows *Safe to format* once every photo, video and audio file
  has enough checksum-verified copies (2 by default, Settings → Cards & automation) that are
  still in place. A copy on a drive that isn't connected still counts; a deleted or changed
  one doesn't. Ejecting a card that isn't safe asks first.
- **Where is this clip?** (File → Find in Ingest History…, ⇧⌘F, or the button under a single
  selected file) lists every copy of a file, verified or not, and whether it is there,
  missing, changed, or on a drive that isn't connected.
- *…but check them by checksum* (under *Skip files already at destination*) compares files
  already at the destination with the card instead of trusting size and date, and replaces
  copies damaged without either changing.
- Interrupted ingests (crash or quit) can be resumed or discarded on the next launch.
- Existing identical files are skipped; different files with the same name are never
  overwritten (`_1` suffix).
- Free space, read-only and disconnected destinations are checked before starting.
- Network failures are retried with backoff (3 attempts). One failing destination
  never stops the others.
- Presets save destinations, naming, verification and report options under a name.
- Select by file type: buttons for the types that are on the card (CR3, JPG, MP4…) add a type to
  the selection or take it out, e.g. to leave out the JPEGs of RAW + JPEG shots.
- Cull before ingest: 0–5 stars, P pick, X reject, U clear; filter by flag and select only
  picks. Ratings set **in the camera** are read and shown (marked ◉) and kept: files are
  copied byte for byte with the rating inside, and RAW files also get it in their XMP sidecar
  (Lightroom, Bridge, Capture One). An XMP from the card keeps everything else it holds.
  Ratings given in Ingestr are remembered for the same files when a card comes back.
- After ingest: show the folder, open it with an app of your choice, or run a command
  (with `INGESTR_*` variables); optional 1080p proxies (H.264 or ProRes Proxy) via ffmpeg.
- **Folders by shoot date**: *Sort into → Year / month / day* sorts photos into `2026/12/17`, from the date
  in the photo itself (EXIF), not the file's date. Photos without one, and videos, use the
  file's date. *Custom* gives every folder level any name, tokens, or both (`{mm} - Oslo`).
- **Shoot types** (Streetphoto, Weddings…) each have their own folders inside the same
  destination: choose *Streetphoto* and photos go to `Streetphoto/2026/12/17`.
- Photos with the same name in one folder are kept apart (`_1`); RAW+JPEG pairs stay together.
- Settings → *Folders & names*: months as `12`, `Dec`, `December` or `12 December` (12 languages),
  days with the weekday or whole date, the full date format, the hour a new day starts (so a
  late night stays in one folder), and the digits in file numbers.
- Folder tokens `{date:dd.mm.yyyy}` / `{shootdate:yyyy/mm}` take any pattern of yyyy, yy, mmmm,
  mmm, mm, dddd, ddd and dd.
- The preview cache has a size limit (Settings → Tools & data), least recently used first.
- Light and dark appearance (follows the system by default); keyboard focus is always visible and the file list is labelled for screen readers.
- Re-ingesting repairs backups: an earlier copy that is damaged (same size, different content) or unfinished (cut off) is replaced once the new copy is verified; a different file with the same name is never overwritten (the new one is saved as `_1`). Both are listed in Activity.
- Several cards can ingest at once; each card row has an *Ingest new* button.
- Automation: open cards on insert, pre-select new files, **auto-ingest** on insert,
  eject after success, plus a system notification when done.

## Phones and cameras over USB (MTP / PTP)

Devices that don't mount as a drive (Android phones in *File transfer* or *PTP* mode,
iPhones and iPads, cameras set to MTP/PTP USB mode) show up under *Cards & devices* like a
card: thumbnails, previews, ratings, *Select new*, *Safe to clear* (every file has enough
verified copies) and verified ingest all work the same way.

- macOS: through ImageCaptureCore, the framework Image Capture and Photos use. Unlock the
  phone and tap *Trust*/*Allow* when asked. If Photos or Image Capture opens the device
  first, quit it. iPhones give their original files (HEIC, ProRAW, Live Photo videos).
  With iCloud Photos and *Optimize iPhone Storage* on, an iPhone only offers the originals
  stored on it over USB (often a small part of the library); Ingestr says so on the device.
  Choose *Download and Keep Originals* on the phone to make everything available.
- `INGESTR_DEVICE_DIAG=1` logs what a device reports (counts, folders, iCloud) to stderr.
- Linux: GNOME/KDE mount these devices as folders (gvfs); they are listed the same way.
- Windows: not yet (devices that appear as a drive letter work as before).
- Files are read in large chunks straight into the destinations and checksummed on the way;
  the copies are verified against that checksum. Thumbnails come from the device itself;
  opening the large preview or playing a clip fetches a local copy into the preview cache.
- *Disconnect* lets go of the device so another app can use it; unplug it afterwards.
- To try it without a phone: `INGESTR_FAKE_DEVICE="Test phone=/path/to/folder"` makes a
  folder appear as a connected device.

## Network storage

Any mounted share works as a destination (SMB, NFS, AFP, SSHFS, rclone mounts, Windows
UNC paths). *Connect server* mounts `smb://host/share` with the OS keychain. Mounted
shares appear under **Network** in the sidebar, with a one-click "use as destination".
Data flows card → this computer → share, pipelined with parallel files to keep the
link busy.

## Format support

| | Preview | Metadata |
|---|---|---|
| RAW: CR2, CR3, CRW, NEF, NRW, ARW, SR2, SRF, DNG, RAF, ORF, RW2, PEF, SRW, IIQ, 3FR, FFF, ERF, MEF, MOS, MRW, X3F, RWL, GPR, KDC, DCR… | Embedded JPEG (full size where the camera stores one) | Camera, lens, exposure, ISO, date |
| JPEG, HEIC/HIF, PNG, TIFF, WebP, AVIF | Native / decoded | EXIF |
| MP4, MOV, M4V (H.264, HEVC, ProRes) | Direct playback | Codec, resolution, fps, duration, timecode |
| MXF, MTS/M2TS, AVI, MKV, MPG, LRV, INSV, 360, CRM… | Proxy made on the fly (lossless remux for H.264/HEVC; hardware transcode otherwise) | via ffprobe |
| WAV/BWF/RF64, MP3, AAC/M4A, AIFF, FLAC, CAF | Player + waveform | Sample rate, bit depth, channels, iXML scene/take/tape, bext note |

Sidecars (XMP, THM, Sony XML/THMNL, GoPro LRV, SRT…) are attached to their media file
and travel with it. RAW+JPEG pairs are flagged.

**ffmpeg** is optional but recommended: it is used for video thumbnails without a
camera sidecar, MXF/MTS playback, compressed-audio waveforms and proxies. The app uses the
one chosen in Settings → Tools & data, or finds it next to its executable, on `PATH`, in
Homebrew locations, or via `INGESTR_FFMPEG`. Bundling it is possible (see RELEASING.md for
the size and licensing trade-offs). BRAW and R3D
are ingested and verified normally, but previewing them needs the vendors' SDKs
(on macOS, QuickLook plugins are used when installed).

## Develop

```bash
brew install rust ffmpeg     # or rustup; Linux needs the Tauri webkit2gtk deps
npm install
npm run tauri dev
```

Build a release bundle (`.app`/`.dmg`, `.msi`/`.exe`, `.deb`/`.AppImage` on each OS):

```bash
npm run tauri build
```

Headless engine harness and benchmark:

```bash
cd src-tauri
cargo run --release --example ingestr-tool -- scan /Volumes/CARD
cargo run --release --example ingestr-tool -- thumbs /Volumes/CARD /tmp/thumbs
cargo run --release --example ingestr-tool -- ingest /Volumes/CARD /Volumes/NAS/dest /Volumes/Backup --verify hash
```

## Tests

```bash
npm test             # naming templates and date/size formatting (Vitest)
npm run test:rust    # engine: card scans, copy + verify, reports, journal, history, ratings, devices
```

The engine tests build fake card layouts (Sony XAVC, Canon RAW+JPEG) in a temp folder and
run real ingests into temp destinations.

## Code map

- `src-tauri/src/ingest.rs`: copy/verify engine, retries, MHL/CSV reports
- `src-tauri/src/raw.rs`: TIFF/CR3/RAF parsing, embedded-JPEG discovery, EXIF
- `src-tauri/src/preview.rs`: thumbnail queue and cache, large previews, video proxies, waveform tiles
- `src-tauri/src/avmeta.rs`: MP4/MOV box parser, WAV/BWF/iXML parser, ffprobe fallback
- `src-tauri/src/volumes.rs`: mount discovery, camera recognition, eject, server connect
- `src-tauri/src/scan.rs`: card scan, sidecar attachment, RAW+JPEG pairing, folder tree
- `src-tauri/src/cache.rs`: preview cache size limit and clearing
- `src-tauri/src/postprocess.rs`: hand-off to apps/scripts and proxy generation
- `src-tauri/src/mhl.rs`: ASC MHL and classic MHL writing, reading, and backup re-checks
- `src-tauri/src/hashing.rs`: checksums and C4 IDs
- `src-tauri/src/journal.rs`: job journal for resuming interrupted ingests, partial-file cleanup
- `src-tauri/src/history.rs`: which files were ingested before (with content fingerprints), every copy and where it is
- `src-tauri/src/devices/`: phones and cameras over USB (MTP/PTP); `mac.rs` is the ImageCaptureCore backend
- `src-tauri/src/source.rs`: reading sources whether they are files or on a device
- `src-tauri/src/shot.rs`: when a photo was taken (EXIF)
- `src-tauri/src/ratings.rs`: in-camera ratings (XMP, EXIF/TIFF, CR3) and merging ratings into XMP sidecars
- `src-tauri/src/updates.rs`, `src/lib/updates.svelte.ts`: looking for and installing new versions
- `src-tauri/src/menu.rs`: native menus and the quit-while-ingesting prompt
- `src/lib/*.svelte`: UI; `store.svelte.ts` holds state, events and automation; `template.ts` handles destination naming
