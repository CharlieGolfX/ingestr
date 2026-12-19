import { invoke, convertFileSrc } from "@tauri-apps/api/core";

export type Kind = "raw" | "photo" | "video" | "audio" | "sidecar" | "other";

export interface Volume {
  id: string;
  name: string;
  mount: string;
  total: number;
  free: number;
  fs: string;
  kind: "camera" | "removable" | "network" | "internal";
  hint: string | null;
  ejectable: boolean;
  /** something to know about this source, e.g. why a phone offers few photos */
  note?: string | null;
}

export interface FileEntry {
  path: string;
  rel: string;
  name: string;
  ext: string;
  size: number;
  mtime: number;
  kind: Kind;
  ingested: boolean;
  /** verified copies from the ingest history that are still there (or on an unplugged drive) */
  copies: number;
  sidecars: string[];
  sidecar_bytes: number;
  pair: string | null;
}

export interface Folder {
  rel: string;
  name: string;
  depth: number;
  media: number;
  bytes: number;
}

export interface ScanResult {
  root: string;
  /** folder that was listed, relative to root ("" = root) */
  rel: string;
  /** true: the whole tree; false: only the direct contents of rel, folders = its subfolders */
  recursive: boolean;
  files: FileEntry[];
  folders: Folder[];
  millis: number;
}

export interface PhotoMeta {
  make?: string;
  model?: string;
  lens?: string;
  date?: string;
  iso?: number;
  exposure?: string;
  fnumber?: number;
  focal?: number;
  width?: number;
  height?: number;
  orientation: number;
}

export interface AvMeta {
  duration?: number;
  width?: number;
  height?: number;
  fps?: number;
  codec?: string;
  audio_codec?: string;
  sample_rate?: number;
  channels?: number;
  bits?: number;
  scene?: string;
  take?: string;
  tape?: string;
  note?: string;
  timecode?: string;
}

export interface PathInfo {
  exists: boolean;
  total: number;
  free: number;
  fs: string;
  network: boolean;
  writable: boolean;
}

export interface Progress {
  job_id: string;
  copied: number;
  verified: number;
  total: number;
  verify_total: number;
  files_done: number;
  files_total: number;
  failed: number;
  skipped: number;
  speed: number;
  eta: number;
  current: string[];
  paused: boolean;
}

export interface FileEvent {
  job_id: string;
  index: number;
  src: string;
  status: "done" | "skipped" | "failed";
  hash: string;
  error: string | null;
  dests: string[];
  /** a damaged earlier copy replaced, or a different same-named file kept (new one saved as _1) */
  notes?: string[];
}

export interface HistoryHit {
  name: string;
  size: number;
  /** capture time, seconds */
  mtime: number;
  hash: string;
  ingested_at: string;
  copies: { path: string; verified: boolean; state: "present" | "missing" | "changed" | "offline" }[];
}

export interface DoneEvent {
  job_id: string;
  ok: number;
  skipped: number;
  failed: number;
  bytes: number;
  seconds: number;
  cancelled: boolean;
  reports: string[];
  errors: string[];
}

export interface IngestRequest {
  job_id: string;
  label: string;
  /** source card/folder, shown when offering to resume an interrupted ingest */
  source_root: string;
  files: { src: string; rel: string; record: boolean }[];
  destinations: string[];
  verify: "none" | "size" | "hash";
  hash: "xxh64" | "xxh3" | "md5" | "sha1";
  parallel: number;
  skip_existing: boolean;
  /** compare files already at the destination by checksum instead of size + date */
  check_existing?: boolean;
  mhl: boolean;
  mhl_format: "asc" | "classic" | "both";
  report_rel: string;
  /** XMP sidecars with ratings/picks to create next to RAW files at each destination */
  xmp?: { rel: string; rating: number; label: string | null }[];
}

export interface VerifyProgress {
  files_done: number;
  files_total: number;
  bytes_done: number;
  bytes_total: number;
  current: string;
}

export interface VerifyResult {
  list: string;
  kind: string;
  base: string;
  files_total: number;
  ok: number;
  changed: { path: string; reason: string }[];
  missing: string[];
  unsupported: number;
  cancelled: boolean;
  seconds: number;
}

export const api = {
  listVolumes: () => invoke<Volume[]>("list_volumes"),
  scan: (path: string, rel = "", recursive = true) => invoke<ScanResult>("scan_path", { path, rel, recursive }),
  photoMeta: (path: string) => invoke<PhotoMeta>("photo_meta", { path }),
  avMeta: (path: string) => invoke<AvMeta>("av_meta", { path }),
  peaks: (path: string, buckets: number) => invoke<number[]>("audio_peaks", { path, buckets }),
  videoSource: (path: string, forceProxy = false) =>
    invoke<{ path: string; proxy: boolean }>("video_source", { path, forceProxy }),
  prefetch: (paths: string[]) => invoke<void>("prefetch_thumbs", { paths }),
  clearPrefetch: () => invoke<void>("clear_prefetch"),
  startIngest: (req: IngestRequest) => invoke<void>("start_ingest", { req }),
  pendingJobs: () => invoke<IngestRequest[]>("pending_jobs"),
  resumeJob: (jobId: string) => invoke<IngestRequest>("resume_job", { jobId }),
  discardJob: (jobId: string) => invoke<number>("discard_job", { jobId }),
  findPartials: (roots: string[]) => invoke<{ path: string; size: number }[]>("find_partials", { roots }),
  removePartials: (paths: string[]) => invoke<number>("remove_partials", { paths }),
  verifyBackup: (path: string) => invoke<VerifyResult>("verify_backup", { path }),
  cancelVerify: () => invoke<void>("cancel_verify"),
  handOff: (h: { folders: string[]; reports: string[]; label: string; files: number; reveal: boolean; open_with: string; script: string }) =>
    invoke<string[]>("hand_off", { h }),
  makeProxies: (req: { task_id: string; dest_root: string; folder_rel: string; rels: string[]; format: "h264" | "prores" }) =>
    invoke<void>("make_proxies", { req }),
  cancelProxies: (taskId: string) => invoke<void>("cancel_proxies", { taskId }),
  cacheUsage: () => invoke<{ thumbs: number; proxies: number; files: number; limit: number }>("cache_usage"),
  setCacheLimit: (bytes: number) => invoke<void>("set_cache_limit", { bytes }),
  clearCache: () => invoke<number>("clear_cache"),
  checkUpdate: () => invoke<{ enabled: boolean; current: string; version: string | null; notes: string | null }>("check_update"),
  installUpdate: () => invoke<void>("install_update"),
  setFfmpeg: (path: string | null) =>
    invoke<{ ffmpeg: string | null; ffprobe: string | null; platform: string; updates: boolean }>("set_ffmpeg", { path }),
  readRatings: (paths: string[]) => invoke<Record<string, number>>("read_ratings", { paths }),
  /** capture times (camera clock, `YYYY-MM-DDTHH:MM:SS`) of the photos that have one */
  shotDates: (paths: string[]) => invoke<Record<string, string>>("shot_dates", { paths }),
  searchHistory: (query: string, limit?: number) => invoke<HistoryHit[]>("search_history", { query, limit }),
  cancelIngest: (jobId: string) => invoke<void>("cancel_ingest", { jobId }),
  pauseIngest: (jobId: string, paused: boolean) => invoke<void>("pause_ingest", { jobId, paused }),
  eject: (mount: string) => invoke<void>("eject", { mount }),
  connectServer: (url: string) => invoke<void>("connect_server", { url }),
  pathInfo: (path: string) => invoke<PathInfo>("path_info", { path }),
  reveal: (path: string) => invoke<void>("reveal", { path }),
  toolStatus: () => invoke<{ ffmpeg: string | null; ffprobe: string | null; platform: string; updates: boolean }>("tool_status"),
  clearHistory: () => invoke<void>("clear_history"),
};

export const thumbUrl = (path: string) => convertFileSrc(path, "thumb");
export const previewUrl = (path: string) => convertFileSrc(path, "preview");
export const fileUrl = (path: string) => convertFileSrc(path);
