import { listen } from "@tauri-apps/api/event";
import { SvelteMap, SvelteSet } from "svelte/reactivity";
import { api, type DoneEvent, type FileEntry, type FileEvent, type IngestRequest, type Kind, type PathInfo, type Progress, type ScanResult, type Volume } from "./api";
import { bytes, speed } from "./format";
import { plan } from "./template";

// ------------------------------------------------------------------ settings (persisted)

export interface Destination {
  id: string;
  path: string;
  label: string;
  enabled: boolean;
}

/** Settings a preset stores: where and how to ingest, not what (project/camera are per shoot). */
export const PRESET_KEYS = [
  "destinations",
  "folderTemplate",
  "keepStructure",
  "renameTemplate",
  "verify",
  "hash",
  "parallel",
  "skipExisting",
  "mhl",
  "mhlFormat",
  "includeSidecars",
] as const;
export type PresetKey = (typeof PRESET_KEYS)[number];

export interface Preset {
  id: string;
  name: string;
  values: Partial<Pick<Settings, PresetKey>>;
}

export interface Settings {
  destinations: Destination[];
  project: string;
  camera: string;
  folderTemplate: string;
  keepStructure: boolean;
  renameTemplate: string;
  verify: "none" | "size" | "hash";
  hash: "xxh64" | "xxh3" | "md5" | "sha1";
  parallel: number;
  skipExisting: boolean;
  mhl: boolean;
  mhlFormat: "asc" | "classic" | "both";
  includeSidecars: boolean;
  autoIngest: boolean;
  autoEject: boolean;
  autoOpenCards: boolean;
  selectNewOnOpen: boolean;
  notifyOnFinish: boolean;
  writeRatingsXmp: boolean;
  afterReveal: boolean;
  afterOpenWith: string;
  afterScript: string;
  proxies: boolean;
  proxyFormat: "h264" | "prores";
  presets: Preset[];
  activePreset: string | null;
  /** last folder open in each drive/location (folder-by-folder sources) */
  lastFolders: Record<string, string>;
  /** drives/folders the user asked to treat like camera cards (scan whole, select new, auto-ingest) */
  cardSources: string[];
  /** size limit of the thumbnail/preview cache, bytes */
  cacheLimit: number;
  /** ffmpeg chosen in Settings; "" = find it automatically */
  ffmpegPath: string;
  sources: string[];
  tile: number;
  view: "grid" | "list";
}

const DEFAULTS: Settings = {
  destinations: [],
  project: "",
  camera: "",
  folderTemplate: "{date}_{project}/{card}",
  keepStructure: true,
  renameTemplate: "",
  verify: "hash",
  hash: "xxh64",
  parallel: 2,
  skipExisting: true,
  mhl: true,
  mhlFormat: "asc",
  includeSidecars: true,
  autoIngest: false,
  autoEject: false,
  autoOpenCards: true,
  selectNewOnOpen: true,
  notifyOnFinish: true,
  writeRatingsXmp: true,
  afterReveal: false,
  afterOpenWith: "",
  afterScript: "",
  proxies: false,
  proxyFormat: "h264",
  presets: [],
  activePreset: null,
  lastFolders: {},
  cardSources: [],
  cacheLimit: 2_000_000_000,
  ffmpegPath: "",
  sources: [],
  tile: 176,
  view: "grid",
};

function load(): Settings {
  try {
    return { ...DEFAULTS, ...JSON.parse(localStorage.getItem("ingestr.settings") || "{}") };
  } catch {
    return { ...DEFAULTS };
  }
}

export const settings: Settings = $state(load());

$effect.root(() => {
  $effect(() => {
    localStorage.setItem("ingestr.settings", JSON.stringify(settings));
  });
});

// ------------------------------------------------------------------ app state

export type Filter = "media" | "photo" | "video" | "audio" | "other";
export type FlagFilter = "all" | "picks" | "norejects" | "rated";
export type SortKey = "name" | "date" | "size" | "type";

export interface Job {
  id: string;
  label: string;
  sourceRoot: string;
  mount: string | null;
  fileCount: number;
  bytes: number;
  destinations: string[];
  status: "running" | "done" | "failed" | "cancelled";
  progress: Progress | null;
  done: DoneEvent | null;
  failures: FileEvent[];
  /** replacements of damaged copies and same-name conflicts, shown in Activity */
  notes: string[];
  started: number;
  auto: boolean;
  /** ingest folder relative to each destination (where reports go) */
  folderRel?: string;
  /** copied video files relative to each destination, for proxies */
  videoRels?: string[];
}

/** Background work after an ingest (proxy generation), shown in Activity. */
export interface Task {
  id: string;
  label: string;
  done: number;
  total: number;
  current: string;
  status: "running" | "done" | "failed" | "cancelled";
  errors: string[];
  folder: string;
}

export interface Toast {
  id: number;
  text: string;
  kind: "info" | "ok" | "error";
}

export const ui = $state({
  volumes: [] as Volume[],
  source: null as string | null,
  scanning: false,
  scanError: "",
  folder: "",
  filter: "media" as Filter,
  onlyNew: false,
  /** show the selected files from every visited folder instead of the current folder */
  showSelected: false,
  /** set to ask Settings to check for updates right away (menu item) */
  checkUpdates: 0,
  /** folder history of the current source for back/forward */
  back: [] as string[],
  forward: [] as string[],
  flagFilter: "all" as FlagFilter,
  search: "",
  sort: "name" as SortKey,
  sortDesc: false,
  focus: null as string | null,
  anchor: -1,
  viewer: null as string | null,
  jobs: [] as Job[],
  tasks: [] as Task[],
  /** ingests interrupted in an earlier session (crash or quit), offered for resume */
  pending: [] as IngestRequest[],
  toasts: [] as Toast[],
  destInfo: {} as Record<string, PathInfo>,
  tools: { ffmpeg: null as string | null, ffprobe: null as string | null, platform: "", updates: false },
  showSettings: false,
  /** "Verify Backup" dialog: open, with an optional hash list to check right away */
  verify: { open: false, path: "" },
});

/**
 * Scan results. Camera cards are scanned as a whole and keyed by their path. Every other
 * source (system drives, external disks, shares, folders) is listed one folder at a time
 * and keyed by `folderKey(source, rel)`, so opening a big drive never walks the whole disk.
 */
export const scans: Record<string, ScanResult> = $state({});
export const selection = new SvelteSet<string>();

// ------------------------------------------------------------------ ratings / picks (culling)

export interface Rating {
  stars: number; // 0-5
  flag: "pick" | "reject" | null;
}
/** Star ratings and pick/reject flags given before ingest, by file path (this session). */
export const ratings = new SvelteMap<string, Rating>();

export function ratingOf(path: string): Rating {
  return ratings.get(path) ?? { stars: 0, flag: null };
}

function setRating(paths: string[], change: Partial<Rating>) {
  for (const p of paths) {
    const r = { ...ratingOf(p), ...change };
    if (!r.stars && !r.flag) ratings.delete(p);
    else ratings.set(p, r);
  }
}
export const rate = (paths: string[], stars: number) => setRating(paths, { stars });
export const flag = (paths: string[], f: Rating["flag"]) => setRating(paths, { flag: f });

function matchesFlag(f: FileEntry): boolean {
  const r = ratingOf(f.path);
  switch (ui.flagFilter) {
    case "picks":
      return r.flag === "pick";
    case "norejects":
      return r.flag !== "reject";
    case "rated":
      return r.stars > 0;
    default:
      return true;
  }
}

// ------------------------------------------------------------------ presets

function snapshot(): Preset["values"] {
  const v: Record<string, unknown> = {};
  for (const k of PRESET_KEYS) v[k] = JSON.parse(JSON.stringify(settings[k]));
  return v as Preset["values"];
}

export function savePreset(name: string): Preset {
  const p: Preset = { id: crypto.randomUUID(), name: name.trim() || "Preset", values: snapshot() };
  settings.presets.push(p);
  settings.activePreset = p.id;
  return p;
}

export function updatePreset(id: string) {
  const p = settings.presets.find((x) => x.id === id);
  if (p) p.values = snapshot();
}

export function applyPreset(id: string) {
  const p = settings.presets.find((x) => x.id === id);
  if (!p) return;
  const target = settings as unknown as Record<string, unknown>;
  for (const k of PRESET_KEYS) if (k in p.values) target[k] = JSON.parse(JSON.stringify(p.values[k]));
  settings.activePreset = id;
  refreshDestInfo();
}

export function deletePreset(id: string) {
  settings.presets = settings.presets.filter((x) => x.id !== id);
  if (settings.activePreset === id) settings.activePreset = null;
}

/** Whether the current settings still equal what a preset stores. */
export function presetMatches(p: Preset): boolean {
  return PRESET_KEYS.every((k) => JSON.stringify(settings[k]) === JSON.stringify(p.values[k]));
}

const SEP = "\u0000";
export const folderKey = (source: string, rel: string) => source + SEP + rel;

/** Whether a source is scanned as a whole tree (camera cards) or folder by folder. */
/** A recognised camera card, or a drive/folder the user marked "Treat as card". */
export function isCard(v: Volume): boolean {
  return v.kind === "camera" || settings.cardSources.includes(v.mount);
}

export function isRecursive(path: string | null): boolean {
  if (!path) return false;
  return settings.cardSources.includes(path) || ui.volumes.some((v) => v.mount === path && v.kind === "camera");
}

/** Switch a drive/folder between folder-by-folder browsing and whole-card scanning. */
export async function setTreatAsCard(path: string, on: boolean) {
  settings.cardSources = on ? [...new Set([...settings.cardSources, path])] : settings.cardSources.filter((p) => p !== path);
  for (const k of Object.keys(scans)) if (k === path || k.startsWith(path + SEP)) delete scans[k];
  selection.clear();
  ui.folder = on ? "" : (settings.lastFolders[path] ?? "");
  ui.back = [];
  ui.forward = [];
  await loadCurrent(true);
}

function scanKey(source: string): string {
  return isRecursive(source) ? source : folderKey(source, ui.folder);
}

/** Every loaded scan belonging to a source (one for cards, one per visited folder otherwise). */
export function sourceScans(source: string): ScanResult[] {
  return Object.entries(scans)
    .filter(([k]) => k === source || k.startsWith(source + SEP))
    .map(([, v]) => v);
}

// ------------------------------------------------------------------ derived helpers

export function currentScan(): ScanResult | null {
  return ui.source ? (scans[scanKey(ui.source)] ?? null) : null;
}

export function currentVolume(): Volume | null {
  return ui.volumes.find((v) => v.mount === ui.source) ?? null;
}

export function sourceName(path: string | null): string {
  if (!path) return "";
  const v = ui.volumes.find((v) => v.mount === path);
  if (v) return v.name;
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

const KIND_ORDER: Record<Kind, number> = { raw: 0, photo: 1, video: 2, audio: 3, sidecar: 4, other: 5 };

export function matchesFilter(f: FileEntry, filter: Filter): boolean {
  switch (filter) {
    case "media":
      return f.kind === "raw" || f.kind === "photo" || f.kind === "video" || f.kind === "audio";
    case "photo":
      return f.kind === "raw" || f.kind === "photo";
    case "video":
      return f.kind === "video";
    case "audio":
      return f.kind === "audio";
    case "other":
      return f.kind === "other" || f.kind === "sidecar";
  }
}

export function visibleFiles(): FileEntry[] {
  if (ui.showSelected) {
    const sel = selectedFiles();
    return sel.sort((a, b) => a.rel.localeCompare(b.rel, undefined, { numeric: true }));
  }
  const s = currentScan();
  if (!s) return [];
  const folder = ui.folder;
  const q = ui.search.trim().toLowerCase();
  let out = s.files.filter(
    (f) =>
      matchesFilter(f, ui.filter) &&
      (!folder || f.rel.startsWith(folder + "/")) &&
      (!ui.onlyNew || !f.ingested) &&
      matchesFlag(f) &&
      (!q || f.name.toLowerCase().includes(q)),
  );
  const dir = ui.sortDesc ? -1 : 1;
  const cmp: Record<SortKey, (a: FileEntry, b: FileEntry) => number> = {
    name: (a, b) => a.rel.localeCompare(b.rel, undefined, { numeric: true }),
    date: (a, b) => a.mtime - b.mtime || a.name.localeCompare(b.name),
    size: (a, b) => a.size - b.size,
    type: (a, b) => KIND_ORDER[a.kind] - KIND_ORDER[b.kind] || a.ext.localeCompare(b.ext) || a.name.localeCompare(b.name),
  };
  out.sort((a, b) => dir * cmp[ui.sort](a, b));
  return out;
}

export function selectedFiles(): FileEntry[] {
  if (!ui.source) return [];
  // Selection can span several folders when browsing folder by folder.
  return sourceScans(ui.source).flatMap((s) => s.files.filter((f) => selection.has(f.path)));
}

export function counts(files: FileEntry[]) {
  let photo = 0, video = 0, audio = 0, other = 0, size = 0, fresh = 0;
  for (const f of files) {
    size += f.size + (settings.includeSidecars ? f.sidecar_bytes : 0);
    if (!f.ingested) fresh++;
    if (f.kind === "raw" || f.kind === "photo") photo++;
    else if (f.kind === "video") video++;
    else if (f.kind === "audio") audio++;
    else other++;
  }
  return { photo, video, audio, other, size, fresh, total: files.length };
}

export function enabledDestinations(): Destination[] {
  return settings.destinations.filter((d) => d.enabled);
}

// ------------------------------------------------------------------ actions

export function toast(text: string, kind: Toast["kind"] = "info", ms = 4200) {
  const id = Date.now() + Math.random();
  ui.toasts.push({ id, text, kind });
  setTimeout(() => {
    const i = ui.toasts.findIndex((t) => t.id === id);
    if (i >= 0) ui.toasts.splice(i, 1);
  }, ms);
}

export async function openSource(path: string, opts: { rescan?: boolean } = {}) {
  if (ui.source !== path) {
    selection.clear();
    // Folder-by-folder sources reopen where you left them.
    const last = settings.lastFolders[path];
    ui.folder = !isRecursive(path) && last ? last : "";
    ui.focus = null;
    ui.anchor = -1;
    ui.viewer = null;
    ui.back = [];
    ui.forward = [];
    ui.showSelected = false;
  }
  ui.source = path;
  await loadCurrent(opts.rescan);
}

/** Show a folder of the current source; non-card sources load just that folder's contents. */
export async function openFolder(rel: string, how: "go" | "back" | "forward" = "go") {
  if (ui.folder === rel && !ui.showSelected) return;
  if (how === "go" && ui.folder !== rel) {
    ui.back.push(ui.folder);
    ui.forward = [];
  }
  ui.folder = rel;
  ui.focus = null;
  ui.anchor = -1;
  ui.showSelected = false;
  if (ui.source && !isRecursive(ui.source)) {
    settings.lastFolders[ui.source] = rel;
    await loadCurrent(false);
  }
}

export function goBack() {
  const rel = ui.back.pop();
  if (rel === undefined) return;
  ui.forward.push(ui.folder);
  return openFolder(rel, "back");
}

export function goForward() {
  const rel = ui.forward.pop();
  if (rel === undefined) return;
  ui.back.push(ui.folder);
  return openFolder(rel, "forward");
}

export function goUp() {
  if (!ui.folder) return;
  return openFolder(ui.folder.includes("/") ? ui.folder.slice(0, ui.folder.lastIndexOf("/")) : "");
}

/** Folders the current selection lives in (relative to the source). */
export function selectionFolders(): string[] {
  const dirs = new Set<string>();
  for (const f of selectedFiles()) dirs.add(f.rel.includes("/") ? f.rel.slice(0, f.rel.lastIndexOf("/")) : "");
  return [...dirs];
}

/** Rescan what is on screen: the whole card, or the current folder. */
export function rescan() {
  if (ui.source) return loadCurrent(true);
}

async function loadCurrent(rescan = false) {
  const path = ui.source;
  if (!path) return;
  const recursive = isRecursive(path);
  const rel = recursive ? "" : ui.folder;
  const key = scanKey(path);
  const stillHere = () => ui.source === path && scanKey(path) === key;
  ui.scanError = "";
  if (scans[key] && !rescan) {
    prefetchThumbs(scans[key]);
    return;
  }
  ui.scanning = true;
  try {
    const r = await api.scan(path, rel, recursive);
    scans[key] = r;
    // Only whole cards get "new" pre-selected; browsing a drive should not select anything.
    if (recursive && stillHere() && settings.selectNewOnOpen && selection.size === 0) {
      for (const f of r.files) if (!f.ingested && matchesFilter(f, "media")) selection.add(f.path);
    }
    if (stillHere()) prefetchThumbs(r);
  } catch (e) {
    if (stillHere()) ui.scanError = String(e);
  } finally {
    if (stillHere()) ui.scanning = false;
  }
}

/** Warm thumbnails for what is on screen only (media first); drops earlier folders' queue. */
function prefetchThumbs(r: ScanResult) {
  api.clearPrefetch().catch(() => {});
  api.prefetch(r.files.filter((f) => f.kind !== "other" && f.kind !== "sidecar").map((f) => f.path).reverse()).catch(() => {});
}

/** Ask for a folder and open it as a source (also kept under Locations). */
export async function pickFolder() {
  const { open } = await import("@tauri-apps/plugin-dialog");
  const p = await open({ directory: true, multiple: false, title: "Open a folder as source" });
  if (typeof p === "string") {
    if (!settings.sources.includes(p)) settings.sources.push(p);
    openSource(p);
  }
}

export function closeSource(path: string) {
  for (const k of Object.keys(scans)) if (k === path || k.startsWith(path + SEP)) delete scans[k];
  if (ui.source === path) {
    ui.source = null;
    selection.clear();
  }
}

export async function refreshDestInfo() {
  for (const d of settings.destinations) {
    try {
      ui.destInfo[d.path] = await api.pathInfo(d.path);
    } catch {
      /* ignore */
    }
  }
}

export function addDestination(path: string) {
  if (settings.destinations.some((d) => d.path === path)) return;
  const label = path.split(/[\\/]/).filter(Boolean).pop() ?? path;
  settings.destinations.push({ id: crypto.randomUUID(), path, label, enabled: true });
  refreshDestInfo();
}

export function removeDestination(id: string) {
  const i = settings.destinations.findIndex((d) => d.id === id);
  if (i >= 0) settings.destinations.splice(i, 1);
}

function cardLabel(source: string | null = ui.source): string {
  const v = ui.volumes.find((v) => v.mount === source);
  return v?.name ?? sourceName(source);
}

export function buildPlan(files: FileEntry[], source: string | null = ui.source) {
  const root = source ?? "";
  return plan(
    files,
    { project: settings.project, card: cardLabel(source), camera: settings.camera, now: new Date() },
    {
      folderTemplate: settings.folderTemplate,
      keepStructure: settings.keepStructure,
      renameTemplate: settings.renameTemplate,
      includeSidecars: settings.includeSidecars,
    },
    root,
  );
}

export async function startIngest(opts: { auto?: boolean } = {}): Promise<boolean> {
  if (!ui.source) {
    toast("Select files to ingest", "error");
    return false;
  }
  return ingestFiles(ui.source, selectedFiles(), opts);
}

/**
 * Start an ingest of `files` from `source`. Doesn't depend on what is on screen, so several
 * cards can be ingested at once (and auto-ingest can't mix up two cards inserted together).
 */
export async function ingestFiles(source: string, files: FileEntry[], opts: { auto?: boolean } = {}): Promise<boolean> {
  const dests = enabledDestinations().map((d) => d.path);
  if (!files.length) {
    toast("Select files to ingest", "error");
    return false;
  }
  if (!dests.length) {
    toast("Add a destination in the right panel", "error");
    return false;
  }
  const p = buildPlan(files, source);
  const xmp = settings.writeRatingsXmp ? ratingSidecars(files, p.files) : [];
  const id = crypto.randomUUID().slice(0, 8);
  const card = cardLabel(source);
  const label = [settings.project, card].filter(Boolean).join(" · ") || "Ingest";
  const total = files.reduce((a, f) => a + f.size + (settings.includeSidecars ? f.sidecar_bytes : 0), 0);
  const vol = ui.volumes.find((v) => v.mount === source);
  try {
    await api.startIngest({
      job_id: id,
      label: [settings.project, card].filter(Boolean).join("_") || "ingest",
      source_root: source,
      files: p.files,
      destinations: dests,
      verify: settings.verify,
      hash: settings.hash,
      parallel: settings.parallel,
      skip_existing: settings.skipExisting,
      mhl: settings.mhl,
      mhl_format: settings.mhlFormat,
      report_rel: p.reportRel,
      xmp,
    });
  } catch (e) {
    toast(String(e), "error", 10000);
    // Nobody may be watching an auto-ingest, so tell them through a system notification too.
    if (opts.auto) notify("Auto-ingest did not start", String(e));
    return false;
  }
  const videos = new Set(files.filter((f) => f.kind === "video").map((f) => f.path));
  ui.jobs.unshift({
    id,
    label,
    sourceRoot: source,
    mount: vol && vol.ejectable ? vol.mount : null,
    fileCount: files.length,
    bytes: total,
    destinations: dests,
    status: "running",
    progress: null,
    done: null,
    failures: [],
    notes: [],
    started: Date.now(),
    auto: !!opts.auto,
    folderRel: p.reportRel,
    videoRels: p.files.filter((f) => videos.has(f.src)).map((f) => f.rel),
  });
  return true;
}

/** Ingest a card's new media without opening it (sidebar button and auto-ingest). */
export async function ingestNew(v: Volume, opts: { auto?: boolean } = {}) {
  let s = scans[v.mount];
  try {
    if (!s || opts.auto) s = scans[v.mount] = await api.scan(v.mount, "", true);
  } catch (e) {
    toast(`${v.name}: ${e}`, "error");
    return;
  }
  const fresh = s.files.filter((f) => !f.ingested && matchesFilter(f, "media"));
  if (!fresh.length) {
    toast(`${v.name}: nothing new to ingest`, "info");
    if (opts.auto && settings.autoEject) ejectVolume(v);
    return;
  }
  if (await ingestFiles(v.mount, fresh, opts)) toast(`${opts.auto ? "Auto-ingesting" : "Ingesting"} ${fresh.length} new files from ${v.name}`, "info");
}

// ------------------------------------------------------------------ after ingest

const joinPath = (root: string, rel: string) => (rel ? `${root.replace(/[\\/]+$/, "")}/${rel}` : root);

/** Hand-off (reveal / open with / script) and proxies, once an ingest has finished cleanly. */
async function afterIngest(j: Job, d: DoneEvent) {
  const folders = j.destinations.map((dest) => joinPath(dest, j.folderRel ?? ""));
  if (settings.afterReveal || settings.afterOpenWith.trim() || settings.afterScript.trim()) {
    const problems = await api
      .handOff({
        folders,
        reports: d.reports,
        label: j.label,
        files: d.ok + d.skipped,
        reveal: settings.afterReveal,
        open_with: settings.afterOpenWith,
        script: settings.afterScript,
      })
      .catch((e) => [String(e)]);
    for (const p of problems) toast(p, "error", 8000);
  }
  if (settings.proxies && j.videoRels?.length) {
    const id = `px-${j.id}`;
    try {
      await api.makeProxies({ task_id: id, dest_root: j.destinations[0], folder_rel: j.folderRel ?? "", rels: j.videoRels, format: settings.proxyFormat });
      ui.tasks.unshift({ id, label: `Proxies · ${j.label}`, done: 0, total: j.videoRels.length, current: "", status: "running", errors: [], folder: "" });
    } catch (e) {
      toast(String(e), "error", 9000);
    }
  }
}

/** Re-run an interrupted ingest; already verified files are skipped. */
export async function resumePending(req: IngestRequest) {
  try {
    const r = await api.resumeJob(req.job_id);
    ui.pending = ui.pending.filter((p) => p.job_id !== req.job_id);
    const vol = ui.volumes.find((v) => v.mount === r.source_root);
    ui.jobs.unshift({
      id: r.job_id,
      label: r.label.replace(/_/g, " · "),
      sourceRoot: r.source_root,
      mount: vol && vol.ejectable ? vol.mount : null,
      fileCount: r.files.filter((f) => f.record).length,
      bytes: 0,
      destinations: r.destinations,
      status: "running",
      progress: null,
      done: null,
      failures: [],
      notes: [],
      started: Date.now(),
      auto: false,
    });
    toast(`Resuming ${r.label}: files already copied are skipped`, "info");
  } catch (e) {
    toast(String(e), "error", 9000);
  }
}

/** Forget an interrupted ingest and remove the unfinished files it left behind. */
export async function discardPending(req: IngestRequest) {
  try {
    const n = await api.discardJob(req.job_id);
    ui.pending = ui.pending.filter((p) => p.job_id !== req.job_id);
    toast(n ? `Discarded. Removed ${n} unfinished file${n === 1 ? "" : "s"}.` : "Discarded", "ok");
  } catch (e) {
    toast(String(e), "error");
  }
}

/**
 * XMP sidecars carrying ratings for rated/flagged RAW files (what Lightroom, Bridge and
 * Capture One read). Files that already have an XMP on the card keep it untouched.
 * Rejects are written as rating -1 (Lightroom/Bridge convention), picks as the label "Pick".
 */
export function ratingSidecars(files: FileEntry[], planned: { src: string; rel: string }[]) {
  const out: { rel: string; rating: number; label: string | null }[] = [];
  for (const f of files) {
    const r = ratings.get(f.path);
    if (!r || f.kind !== "raw" || f.sidecars.some((s) => s.toLowerCase().endsWith(".xmp"))) continue;
    const dest = planned.find((x) => x.src === f.path);
    if (!dest) continue;
    const dot = dest.rel.lastIndexOf(".");
    out.push({
      rel: (dot > dest.rel.lastIndexOf("/") ? dest.rel.slice(0, dot) : dest.rel) + ".xmp",
      rating: r.flag === "reject" ? -1 : r.stars,
      label: r.flag === "pick" ? "Pick" : null,
    });
  }
  return out;
}

export async function ejectVolume(v: Volume) {
  try {
    await api.eject(v.mount);
    closeSource(v.mount);
    toast(`${v.name} ejected — safe to remove`, "ok");
  } catch (e) {
    toast(`Could not eject ${v.name}: ${e}`, "error", 7000);
  }
}

async function notify(title: string, body: string) {
  if (!settings.notifyOnFinish) return;
  try {
    const n = await import("@tauri-apps/plugin-notification");
    let ok = await n.isPermissionGranted();
    if (!ok) ok = (await n.requestPermission()) === "granted";
    if (ok) n.sendNotification({ title, body });
  } catch {
    /* notifications unavailable */
  }
}

// ------------------------------------------------------------------ event wiring

let started = false;
export async function boot() {
  api.setCacheLimit(settings.cacheLimit).catch(() => {});
  if (started) return;
  started = true;
  if (settings.ffmpegPath) {
    // Fall back to the automatic search if the chosen ffmpeg has gone away.
    await api.setFfmpeg(settings.ffmpegPath).catch((e) => toast(`${e} Looking for ffmpeg in the usual places instead.`, "error", 9000));
  }
  ui.tools = await api.toolStatus().catch(() => ui.tools);
  refreshDestInfo();
  setInterval(refreshDestInfo, 15000);

  const known = new Set<string>();
  const kinds = new Map<string, string>();
  let first = true;
  const onVolumes = (vols: Volume[]) => {
    // A volume counts as new when it appears, or when it is first recognised as a camera card
    // (cards can mount before their contents are readable).
    const fresh = vols.filter((v) => !known.has(v.id) || (v.kind === "camera" && kinds.get(v.id) !== "camera"));
    for (const v of vols) kinds.set(v.id, v.kind);
    const gone = [...known].filter((id) => !vols.some((v) => v.id === id));
    ui.volumes = vols;
    for (const v of vols) known.add(v.id);
    for (const id of gone) {
      known.delete(id);
      if (scans[id]) closeSource(id);
    }
    if (gone.length) refreshDestInfo();
    if (first) {
      first = false;
      const cam = vols.find((v) => isCard(v));
      if (cam && !ui.source && settings.autoOpenCards) openSource(cam.mount);
      return;
    }
    for (const v of fresh) {
      if (v.kind === "network") {
        refreshDestInfo();
        continue;
      }
      if (v.kind !== "camera" && v.kind !== "removable") continue;
      toast(`${v.name} connected${v.hint ? ` · ${v.hint}` : ""}`, "info");
      if (isCard(v) && settings.autoIngest && enabledDestinations().length) {
        autoIngest(v);
        if (settings.autoOpenCards && !ui.source) openSource(v.mount);
      } else if (settings.autoOpenCards && isCard(v)) {
        openSource(v.mount);
      }
    }
  };
  // Native menu (Ingestr menu on macOS, File/View menus on Windows/Linux).
  await listen<string>("menu", (e) => {
    switch (e.payload) {
      case "settings":
        ui.showSettings = true;
        break;
      case "check-updates":
        ui.showSettings = true;
        ui.checkUpdates = Date.now();
        break;
      case "open-folder":
        pickFolder();
        break;
      case "verify":
        ui.verify = { open: true, path: "" };
        break;
      case "view-grid":
        settings.view = "grid";
        break;
      case "view-list":
        settings.view = "list";
        break;
    }
  });

  onVolumes(await api.listVolumes().catch(() => []));
  ui.pending = await api.pendingJobs().catch(() => []);
  await listen<Volume[]>("volumes", (e) => onVolumes(e.payload));

  await listen<Progress>("ingest-progress", (e) => {
    const j = ui.jobs.find((j) => j.id === e.payload.job_id);
    if (j) j.progress = e.payload;
  });

  await listen<FileEvent>("ingest-file", (e) => {
    const j = ui.jobs.find((j) => j.id === e.payload.job_id);
    if (!j) return;
    if (e.payload.notes?.length) j.notes.push(...e.payload.notes);
    if (e.payload.status === "failed") {
      j.failures.push(e.payload);
      return;
    }
    for (const s of sourceScans(j.sourceRoot)) {
      const f = s.files.find((f) => f.path === e.payload.src);
      if (f) f.ingested = true;
    }
  });

  await listen<{ task_id: string; done: number; total: number; current: string }>("proxy-progress", (e) => {
    const t = ui.tasks.find((t) => t.id === e.payload.task_id);
    if (t) Object.assign(t, { done: e.payload.done, total: e.payload.total, current: e.payload.current });
  });
  await listen<{ task_id: string; ok: number; failed: number; errors: string[]; cancelled: boolean; folder: string }>("proxy-done", (e) => {
    const t = ui.tasks.find((t) => t.id === e.payload.task_id);
    if (!t) return;
    Object.assign(t, { done: e.payload.ok + e.payload.failed, current: "", errors: e.payload.errors, folder: e.payload.folder });
    t.status = e.payload.cancelled ? "cancelled" : e.payload.failed ? "failed" : "done";
    if (t.status === "done") toast(`✓ ${e.payload.ok} proxies ready`, "ok");
    else if (t.status === "failed") toast(`${e.payload.failed} proxies failed — see Activity`, "error", 8000);
  });

  await listen<DoneEvent>("ingest-done", async (e) => {
    const d = e.payload;
    const j = ui.jobs.find((j) => j.id === d.job_id);
    if (!j) return;
    j.done = d;
    j.status = d.cancelled ? "cancelled" : d.failed ? "failed" : "done";
    refreshDestInfo();
    const rate = d.seconds > 0 ? speed(d.bytes / d.seconds) : "";
    if (j.status === "done") {
      const msg = `${d.ok} files${d.skipped ? `, ${d.skipped} already there` : ""} · ${bytes(d.bytes)} · ${rate}`;
      toast(`✓ ${j.label}: ${msg}`, "ok", 7000);
      notify("Ingest complete", `${j.label}: ${msg}`);
      afterIngest(j, d);
      if (settings.autoEject && j.mount && !ui.jobs.some((o) => o.status === "running" && o.mount === j.mount)) {
        const v = ui.volumes.find((v) => v.mount === j.mount);
        if (v) ejectVolume(v);
      }
    } else if (j.status === "failed") {
      toast(`${j.label}: ${d.failed} file(s) failed — see Activity`, "error", 10000);
      notify("Ingest finished with errors", `${d.failed} file(s) failed. The storage media was not ejected.`);
    }
  });
}

function autoIngest(v: Volume) {
  return ingestNew(v, { auto: true });
}
