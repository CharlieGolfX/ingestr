//! macOS: phones and cameras over USB through ImageCaptureCore, the framework behind Image
//! Capture and Photos. It speaks PTP and MTP (Android phones in "File transfer" or "PTP"
//! mode, cameras in PTP/MTP USB mode) and the iPhone/iPad protocol.
//!
//! ImageCaptureCore wants to be driven from the main thread, so every call is sent there
//! (`on_main`). Its completion blocks run on its own queues and hand results back over
//! channels; the worker threads asking (scan, thumbnails, copy) wait on those.

use super::{Backend, DevFile, Device};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, MainThreadMarker, Message};
use objc2_core_graphics::CGImage;
use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSNumber, NSString};
use objc2_image_capture_core::{
    ICCameraDevice, ICCameraDeviceDelegate, ICCameraFile, ICCameraFolder, ICCameraItem, ICDevice, ICDeviceBrowser, ICDeviceBrowserDelegate, ICDeviceDelegate,
    ICDeviceLocationTypeMask, ICDeviceTypeMask, ICImageSourceThumbnailMaxPixelSize, ICMediaPresentation,
};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::{Duration, Instant};

/// Runs a closure on the main thread (Tauri's event loop).
pub type Runner = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

/// An Objective-C object handed between threads. Only ever used on the main thread.
struct Obj<T: Message>(Retained<T>);
unsafe impl<T: Message> Send for Obj<T> {}
unsafe impl<T: Message> Sync for Obj<T> {}

struct Dev {
    id: String,
    name: String,
    product: Option<String>,
    camera: Obj<ICCameraDevice>,
    session: AtomicBool,
    /// iCloud Photos is on: only originals stored on the phone are offered over USB
    icloud: AtomicBool,
    /// path on the device -> file object, from the last listing
    files: Mutex<HashMap<String, Obj<ICCameraFile>>>,
}

struct State {
    run: Runner,
    devices: Mutex<Vec<Arc<Dev>>>,
    _keep: Mutex<Vec<Box<dyn Send + Sync>>>,
}

static STATE: OnceLock<State> = OnceLock::new();

fn state() -> Option<&'static State> {
    STATE.get()
}

/// Run `f` on the main thread and wait for its result.
fn on_main<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    if MainThreadMarker::new().is_some() {
        return Some(f());
    }
    let st = state()?;
    let (tx, rx) = mpsc::sync_channel(1);
    (st.run)(Box::new(move || {
        let _ = tx.send(f());
    }));
    rx.recv_timeout(Duration::from_secs(60)).ok()
}

fn err_text(e: *mut NSError) -> Option<String> {
    if e.is_null() {
        return None;
    }
    Some(unsafe { (*e).localizedDescription() }.to_string())
}

/// Start watching for devices. Call once, on the main thread, at startup.
pub fn start(run: Runner) {
    if STATE.set(State { run, devices: Mutex::new(Vec::new()), _keep: Mutex::new(Vec::new()) }).is_err() {
        return;
    }
    let Some(_mtm) = MainThreadMarker::new() else { return };
    let delegate = Delegate::new();
    let browser = unsafe { ICDeviceBrowser::new() };
    unsafe {
        browser.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // cameras and phones connected locally (USB); not network or Bluetooth ones
        browser.setBrowsedDeviceTypeMask(ICDeviceTypeMask(ICDeviceTypeMask::Camera.0 | ICDeviceLocationTypeMask::Local.0));
        browser.start();
    }
    let st = state().unwrap();
    st._keep.lock().push(Box::new(Obj(delegate)));
    st._keep.lock().push(Box::new(Obj(browser)));
    super::register(Arc::new(MacBackend));
}

fn safe_id(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
}

fn added(device: &ICDevice) {
    let Some(st) = state() else { return };
    let any: &AnyObject = device;
    let Some(cam) = any.downcast_ref::<ICCameraDevice>() else { return };
    let (uuid, name, product) = unsafe { (device.UUIDString(), device.name(), device.productKind()) };
    let name = name.map(|n| n.to_string()).unwrap_or_else(|| "Device".into());
    let id = match uuid {
        Some(u) => safe_id(&u.to_string()),
        None => format!("dev{:x}", xxhash_rust::xxh3::xxh3_64(name.as_bytes())),
    };
    let mut list = st.devices.lock();
    if list.iter().any(|d| d.id == id) {
        return;
    }
    eprintln!("[devices] connected: {name} ({id})");
    list.push(Arc::new(Dev {
        id,
        name,
        product: product.map(|p| p.to_string()).filter(|p| !p.is_empty()),
        camera: Obj(cam.retain()),
        session: AtomicBool::new(false),
        icloud: AtomicBool::new(false),
        files: Mutex::new(HashMap::new()),
    }));
}

fn removed(device: &ICDevice) {
    let Some(st) = state() else { return };
    let ptr = device as *const ICDevice as *const AnyObject;
    eprintln!("[devices] disconnected: {}", unsafe { device.name() }.map(|n| n.to_string()).unwrap_or_default());
    st.devices.lock().retain(|d| {
        let mine = &*d.camera.0 as *const ICCameraDevice as *const AnyObject;
        mine != ptr
    });
}

fn find(id: &str) -> Result<Arc<Dev>, String> {
    state().and_then(|s| s.devices.lock().iter().find(|d| d.id == id).cloned()).ok_or_else(|| "The device was disconnected.".to_string())
}

/// Open a session (once) and wait until the device has listed its contents.
fn ready(dev: &Arc<Dev>) -> Result<(), String> {
    if !dev.session.load(Relaxed) {
        let (tx, rx) = mpsc::channel::<Option<String>>();
        let d = dev.clone();
        on_main(move || unsafe {
            let cam = &d.camera.0;
            cam.setDelegate(Some(ProtocolObject::from_ref(&*delegate_for_devices())));
            // originals (HEIC, RAW, …) rather than converted JPEGs from iPhones
            cam.setMediaPresentation(ICMediaPresentation::OriginalAssets);
            let block = RcBlock::new(move |e: *mut NSError| {
                let _ = tx.send(err_text(e));
            });
            cam.requestOpenSessionWithOptions_completion(None, &block);
        })
        .ok_or("The device didn't respond.")?;
        if let Some(e) = rx.recv_timeout(Duration::from_secs(60)).map_err(|_| "The device didn't open (no answer in a minute). Unplug it and plug it in again.".to_string())? {
            return Err(format!("Couldn't open the device: {e}"));
        }
        dev.session.store(true, Relaxed);
    }
    // the device lists its contents in the background after the session opens
    let t0 = Instant::now();
    loop {
        let d = dev.clone();
        let (pct, locked) = on_main(move || unsafe { (d.camera.0.contentCatalogPercentCompleted(), d.camera.0.isAccessRestrictedAppleDevice()) }).ok_or("The device didn't respond.")?;
        if locked {
            return Err("Unlock the device and tap Trust (or Allow) on it, then open it again.".into());
        }
        if pct >= 100 {
            return Ok(());
        }
        if t0.elapsed() > Duration::from_secs(15 * 60) {
            return Err("The device is taking too long to list its files.".into());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Every file on the device, by path; sidecars Apple keeps under their main file included.
fn walk(items: &NSArray<ICCameraItem>, prefix: &str, out: &mut Vec<DevFile>, objs: &mut HashMap<String, Obj<ICCameraFile>>) {
    for item in items.iter() {
        let name = unsafe { item.name() }.map(|n| n.to_string()).unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        let any: &AnyObject = &item;
        if let Some(folder) = any.downcast_ref::<ICCameraFolder>() {
            if let Some(c) = unsafe { folder.contents() } {
                walk(&c, &rel, out, objs);
            }
        } else if let Some(file) = any.downcast_ref::<ICCameraFile>() {
            add_file(file, &rel, out, objs);
            if let Some(side) = unsafe { file.sidecarFiles() } {
                for s in side.iter() {
                    let any: &AnyObject = &s;
                    let (Some(sf), Some(sn)) = (any.downcast_ref::<ICCameraFile>(), unsafe { s.name() }) else { continue };
                    let srel = if prefix.is_empty() { sn.to_string() } else { format!("{prefix}/{sn}") };
                    add_file(sf, &srel, out, objs);
                }
            }
        }
    }
}

/// '/'-separated folder of an item on the device, from its parent folders.
fn folder_path(item: &ICCameraItem) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut cur = unsafe { item.parentFolder() };
    while let Some(f) = cur {
        if parts.len() > 32 {
            break;
        }
        if let Some(n) = unsafe { f.name() }.map(|n| n.to_string()).filter(|n| !n.is_empty()) {
            parts.push(n);
        }
        cur = unsafe { f.parentFolder() };
    }
    parts.reverse();
    parts.join("/")
}

fn add_file(file: &ICCameraFile, rel: &str, out: &mut Vec<DevFile>, objs: &mut HashMap<String, Obj<ICCameraFile>>) {
    // A Live Photo's video is listed on its own and as a sidecar of the photo: once is enough.
    if objs.contains_key(rel) {
        return;
    }
    let size = unsafe { file.fileSize() }.max(0) as u64;
    let date = unsafe { file.fileModificationDate().or_else(|| file.exifCreationDate()).or_else(|| file.modificationDate()).or_else(|| file.creationDate()) };
    let mtime = date.map(|d| (d.timeIntervalSince1970() * 1000.0) as i64).unwrap_or(0);
    out.push(DevFile { rel: rel.to_string(), size, mtime });
    objs.insert(rel.to_string(), Obj(file.retain()));
}

fn file_obj(dev: &Arc<Dev>, rel: &str) -> Result<Arc<Obj<ICCameraFile>>, String> {
    if dev.files.lock().is_empty() {
        MacBackend.files(&dev.id)?;
    }
    let files = dev.files.lock();
    let f = files.get(rel).ok_or_else(|| format!("{rel} is no longer on the device"))?;
    Ok(Arc::new(Obj(f.0.clone())))
}

struct MacBackend;

impl Backend for MacBackend {
    fn devices(&self) -> Vec<Device> {
        let Some(st) = state() else { return vec![] };
        st.devices
            .lock()
            .iter()
            .map(|d| Device {
                id: d.id.clone(),
                name: d.name.clone(),
                product: d.product.clone(),
                ejectable: true,
                total: 0,
                free: 0,
                note: d.icloud.load(Relaxed).then(|| {
                    "iCloud Photos is on for this device, so it only offers the photos and videos whose originals are stored on it. With “Optimize iPhone Storage” most originals stay in iCloud. To ingest everything, choose “Download and Keep Originals” on the phone (Settings › Photos › iCloud) and wait for it to download, or export from Photos on this Mac.".to_string()
                }),
            })
            .collect()
    }

    fn files(&self, id: &str) -> Result<Vec<DevFile>, String> {
        let dev = find(id)?;
        let t0 = Instant::now();
        if let Err(e) = ready(&dev) {
            eprintln!("[devices] {} not ready: {e}", dev.name);
            return Err(e);
        }
        let d = dev.clone();
        let (files, objs, icloud) = on_main(move || {
            let mut out = Vec::new();
            let mut objs = HashMap::new();
            let icloud = unsafe { d.camera.0.iCloudPhotosEnabled() };
            if let Some(c) = unsafe { d.camera.0.contents() } {
                walk(&c, "", &mut out, &mut objs);
            }
            // Some cameras (e.g. Ricoh) leave the folder tree empty and only list their media
            // as a flat list: take those too, placed in their folder from the parent chain.
            if let Some(media) = unsafe { d.camera.0.mediaFiles() } {
                for item in media.iter() {
                    let any: &AnyObject = &item;
                    let Some(file) = any.downcast_ref::<ICCameraFile>() else { continue };
                    let Some(name) = (unsafe { item.name() }).map(|n| n.to_string()).filter(|n| !n.is_empty()) else { continue };
                    let dir = folder_path(&item);
                    let rel = if dir.is_empty() { name } else { format!("{dir}/{name}") };
                    add_file(file, &rel, &mut out, &mut objs);
                    if let Some(side) = unsafe { file.sidecarFiles() } {
                        for sc in side.iter() {
                            let any: &AnyObject = &sc;
                            let (Some(sf), Some(sn)) = (any.downcast_ref::<ICCameraFile>(), unsafe { sc.name() }) else { continue };
                            let srel = if dir.is_empty() { sn.to_string() } else { format!("{dir}/{sn}") };
                            add_file(sf, &srel, &mut out, &mut objs);
                        }
                    }
                }
            }
            (out, objs, icloud)
        })
        .ok_or("The device didn't respond.")?;
        *dev.files.lock() = objs;
        dev.icloud.store(icloud, Relaxed);
        eprintln!("[devices] {}: {} files listed in {:.1}s", dev.name, files.len(), t0.elapsed().as_secs_f64());
        if std::env::var_os("INGESTR_DEVICE_DIAG").is_some() {
            let d = dev.clone();
            let info = on_main(move || unsafe {
                let c = &d.camera.0;
                format!(
                    "catalog {}%, mediaFiles {}, top-level items {}, iCloudPhotos {}, presentation {}, restricted {}",
                    c.contentCatalogPercentCompleted(),
                    c.mediaFiles().map(|m| m.count()).unwrap_or(0),
                    c.contents().map(|m| m.count()).unwrap_or(0),
                    c.iCloudPhotosEnabled(),
                    c.mediaPresentation().0,
                    c.isAccessRestrictedAppleDevice()
                )
            });
            eprintln!("[devices] diag: {}", info.unwrap_or_default());
            let mut per: std::collections::BTreeMap<String, usize> = Default::default();
            for f in &files {
                *per.entry(f.rel.rsplit_once('/').map(|x| x.0).unwrap_or("").to_string()).or_default() += 1;
            }
            for (k, v) in per {
                eprintln!("[devices] diag folder {k}: {v}");
            }
            for f in files.iter().take(8) {
                eprintln!("[devices] diag file {} {} bytes, mtime {}", f.rel, f.size, f.mtime);
            }
            if let Some(f) = files.first() {
                let t = Instant::now();
                match self.read(id, &f.rel, 0, 8 * 1024 * 1024) {
                    Ok(b) => eprintln!("[devices] diag read {}: {} bytes in {:.2}s, starts {:02x?}", f.rel, b.len(), t.elapsed().as_secs_f64(), &b[..b.len().min(4)]),
                    Err(e) => eprintln!("[devices] diag read {} failed: {e}", f.rel),
                }
                let t = Instant::now();
                let th = self.thumbnail(id, &f.rel);
                eprintln!("[devices] diag thumbnail: {:?} bytes in {:.2}s", th.map(|b| b.len()), t.elapsed().as_secs_f64());
            }
        }
        Ok(files)
    }

    fn read(&self, id: &str, rel: &str, offset: u64, len: usize) -> Result<Vec<u8>, String> {
        let dev = find(id)?;
        let file = file_obj(&dev, rel)?;
        let (tx, rx) = mpsc::channel::<Result<Vec<u8>, String>>();
        on_main(move || unsafe {
            let block = RcBlock::new(move |data: *mut NSData, e: *mut NSError| {
                let r = match err_text(e) {
                    Some(e) => Err(e),
                    None if data.is_null() => Ok(Vec::new()),
                    None => Ok((*data).to_vec()),
                };
                let _ = tx.send(r);
            });
            file.0.requestReadDataAtOffset_length_completion(offset as libc::off_t, len as libc::off_t, &block);
        })
        .ok_or("The device didn't respond.")?;
        let r = rx.recv_timeout(Duration::from_secs(120)).map_err(|_| "The device stopped sending data.".to_string()).and_then(|r| r);
        if let Err(e) = &r {
            eprintln!("[devices] read {rel} @{offset}+{len}: {e}");
        }
        r
    }

    fn thumbnail(&self, id: &str, rel: &str) -> Option<Vec<u8>> {
        let dev = find(id).ok()?;
        let file = file_obj(&dev, rel).ok()?;
        let (tx, rx) = mpsc::channel::<Option<Vec<u8>>>();
        on_main(move || unsafe {
            let size = NSNumber::new_u32(480);
            let opts = NSDictionary::<NSString, AnyObject>::from_slices(&[ICImageSourceThumbnailMaxPixelSize], &[&*size as &AnyObject]);
            let block = RcBlock::new(move |data: *mut NSData, e: *mut NSError| {
                let r = if e.is_null() && !data.is_null() { Some((*data).to_vec()).filter(|b| !b.is_empty()) } else { None };
                let _ = tx.send(r);
            });
            file.0.requestThumbnailDataWithOptions_completion(Some(&opts), &block);
        })?;
        let r = rx.recv_timeout(Duration::from_secs(30)).ok().flatten();
        if r.is_none() {
            eprintln!("[devices] no thumbnail from the device for {rel}");
        }
        r
    }

    fn eject(&self, id: &str) -> Result<(), String> {
        let dev = find(id)?;
        let (tx, rx) = mpsc::channel::<Option<String>>();
        let d = dev.clone();
        on_main(move || unsafe {
            let cam = &d.camera.0;
            let block = RcBlock::new(move |e: *mut NSError| {
                let _ = tx.send(err_text(e));
            });
            if cam.isEjectable() {
                cam.requestEjectWithCompletion(&block);
            } else {
                // a phone: let go of it, so it can be unplugged or used by another app
                cam.requestCloseSessionWithOptions_completion(None, &block);
            }
        })
        .ok_or("The device didn't respond.")?;
        dev.session.store(false, Relaxed);
        dev.files.lock().clear();
        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(Some(e)) => Err(e),
            _ => Ok(()),
        }
    }
}

// ------------------------------------------------------------------ delegate

define_class!(
    // One object handles both the browser's and the devices' callbacks.
    #[unsafe(super(NSObject))]
    #[name = "IngestrImageCaptureDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl ICDeviceBrowserDelegate for Delegate {
        #[unsafe(method(deviceBrowser:didAddDevice:moreComing:))]
        fn did_add(&self, _browser: &ICDeviceBrowser, device: &ICDevice, _more: bool) {
            added(device);
        }

        #[unsafe(method(deviceBrowser:didRemoveDevice:moreGoing:))]
        fn did_remove(&self, _browser: &ICDeviceBrowser, device: &ICDevice, _more: bool) {
            removed(device);
        }
    }

    unsafe impl ICDeviceDelegate for Delegate {
        #[unsafe(method(device:didCloseSessionWithError:))]
        fn closed(&self, _device: &ICDevice, _error: Option<&NSError>) {}

        #[unsafe(method(didRemoveDevice:))]
        fn device_removed(&self, device: &ICDevice) {
            removed(device);
        }

        #[unsafe(method(device:didOpenSessionWithError:))]
        fn opened(&self, _device: &ICDevice, _error: Option<&NSError>) {}
    }

    unsafe impl ICCameraDeviceDelegate for Delegate {
        #[unsafe(method(cameraDevice:didAddItems:))]
        fn items_added(&self, _camera: &ICCameraDevice, _items: &NSArray<ICCameraItem>) {}

        #[unsafe(method(cameraDevice:didRemoveItems:))]
        fn items_removed(&self, _camera: &ICCameraDevice, _items: &NSArray<ICCameraItem>) {}

        #[unsafe(method(cameraDevice:didReceiveThumbnail:forItem:error:))]
        fn thumbnail_received(&self, _camera: &ICCameraDevice, _thumbnail: Option<&CGImage>, _item: &ICCameraItem, _error: Option<&NSError>) {}

        #[unsafe(method(cameraDevice:didReceiveMetadata:forItem:error:))]
        fn metadata_received(&self, _camera: &ICCameraDevice, _metadata: Option<&NSDictionary>, _item: &ICCameraItem, _error: Option<&NSError>) {}

        #[unsafe(method(cameraDevice:didRenameItems:))]
        fn items_renamed(&self, _camera: &ICCameraDevice, _items: &NSArray<ICCameraItem>) {}

        #[unsafe(method(cameraDeviceDidChangeCapability:))]
        fn capability_changed(&self, _camera: &ICCameraDevice) {}

        #[unsafe(method(cameraDevice:didReceivePTPEvent:))]
        fn ptp_event(&self, _camera: &ICCameraDevice, _event: &NSData) {}

        #[unsafe(method(deviceDidBecomeReadyWithCompleteContentCatalog:))]
        fn catalog_ready(&self, _device: &ICCameraDevice) {}

        #[unsafe(method(cameraDeviceDidRemoveAccessRestriction:))]
        fn unlocked(&self, _device: &ICDevice) {}

        #[unsafe(method(cameraDeviceDidEnableAccessRestriction:))]
        fn locked(&self, _device: &ICDevice) {}
    }
);

impl Delegate {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

/// The delegate devices report to (the same object as the browser's).
fn delegate_for_devices() -> Retained<Delegate> {
    static D: OnceLock<Obj<Delegate>> = OnceLock::new();
    D.get_or_init(|| Obj(Delegate::new())).0.clone()
}
