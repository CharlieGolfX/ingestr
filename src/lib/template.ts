// Destination path templates. Everything here is pure so the inspector can show a
// live example path while typing.

import type { FileEntry } from "./api";
import { hhmm, ymd } from "./format";

export interface NamingContext {
  project: string;
  card: string;
  camera: string;
  now: Date;
  /** name of the shoot type, for {shoot} */
  shoot?: string;
  /** when a photo was taken, if it says so (ms); the file's date is used otherwise */
  shot?: (f: FileEntry) => number | null;
}

export interface Token {
  token: string;
  label: string;
}
export const FOLDER_TOKENS: Token[] = [
  { token: "{shoot}", label: "Shoot type" },
  { token: "{yyyy}", label: "Year" },
  { token: "{mm}", label: "Month" },
  { token: "{dd}", label: "Day" },
  { token: "{shootdate}", label: "Shoot date" },
  { token: "{date}", label: "Ingest date" },
  { token: "{project}", label: "Project" },
  { token: "{card}", label: "Card" },
  { token: "{camera}", label: "Camera" },
  { token: "{type}", label: "Photos / Video" },
];
export const NAME_TOKENS: Token[] = [
  { token: "{name}", label: "Original name" },
  { token: "{shootdate}", label: "Shoot date" },
  { token: "{time}", label: "Time" },
  { token: "{seq}", label: "Number" },
  { token: "{project}", label: "Project" },
  { token: "{camera}", label: "Camera" },
  { token: "{card}", label: "Card" },
];

/** Year / month / day folders from the date each photo was taken. */
export const BY_DATE = "{yyyy}/{mm}/{dd}";

/** The folder levels of a template. A slash inside a token ({shootdate:yyyy/mm}) doesn't split. */
export function splitLevels(tpl: string): string[] {
  const out = [""];
  let depth = 0;
  for (const ch of tpl) {
    if (ch === "{") depth++;
    else if (ch === "}") depth = Math.max(0, depth - 1);
    if (ch === "/" && !depth) out.push("");
    else out[out.length - 1] += ch;
  }
  return out;
}

/** Ready-made folder layouts. With a shoot type they go inside its folder. */
export const FOLDER_LAYOUTS = [
  { id: "ymd", label: "Year / month / day", tpl: BY_DATE, keep: false },
  { id: "day", label: "One folder per day", tpl: "{shootdate}", keep: false },
  { id: "project", label: "Project / card", tpl: "{date}_{project}/{card}", keep: true },
  { id: "none", label: "No subfolders", tpl: "", keep: false },
];
export const NAME_LAYOUTS = [
  { id: "keep", label: "Keep original names", tpl: "" },
  { id: "date", label: "Shoot date + original name", tpl: "{shootdate}_{name}" },
  { id: "project", label: "Project + number", tpl: "{project}_{seq}" },
];

export function layoutTemplate(tpl: string, shoot: boolean): string {
  return shoot ? ["{shoot}", tpl].filter(Boolean).join("/") : tpl;
}

/** The ready-made layout a template is, or "custom". */
export function folderLayoutOf(tpl: string, shoot: boolean): string {
  return FOLDER_LAYOUTS.find((l) => layoutTemplate(l.tpl, shoot) === tpl)?.id ?? "custom";
}
export function nameLayoutOf(tpl: string): string {
  return NAME_LAYOUTS.find((l) => l.tpl === tpl.trim())?.id ?? "custom";
}

/** Whether a template needs to know when files were shot. */
export const usesShootDate = (tpl: string) => /\{(shootdate|yyyy|yy|mm|dd|time)(:[^{}]*)?\}/.test(tpl);

const TYPE_FOLDER: Record<string, string> = {
  raw: "Photos",
  photo: "Photos",
  video: "Video",
  audio: "Audio",
  sidecar: "Other",
  other: "Other",
};

function sanitizeSegment(s: string): string {
  return s
    .replace(/[<>:"\\|?*\u0000-\u001f]/g, "_")
    .replace(/^[\s_\-.]+|[\s_\-.]+$/g, "")
    .replace(/__+/g, "_");
}

function stem(name: string): string {
  const i = name.lastIndexOf(".");
  return i > 0 ? name.slice(0, i) : name;
}

function dirname(rel: string): string {
  const i = rel.lastIndexOf("/");
  return i >= 0 ? rel.slice(0, i) : "";
}

/**
 * Format a date with a pattern of yyyy, yy, mm, dd (any case) and any separators, e.g.
 * "dd.mm.yyyy" → 16.12.2026, "yyyy/mm" → 2026/12 (a slash makes a subfolder).
 */
export function formatDate(d: Date, pattern: string): string {
  const parts: Record<string, string> = {
    yyyy: String(d.getFullYear()),
    yy: String(d.getFullYear()).slice(2),
    mm: String(d.getMonth() + 1).padStart(2, "0"),
    dd: String(d.getDate()).padStart(2, "0"),
  };
  return pattern.replace(/yyyy|yy|mm|dd/gi, (m) => parts[m.toLowerCase()]);
}

function fill(tpl: string, ctx: NamingContext, f: FileEntry, seq: number): string {
  const shoot = new Date(ctx.shot?.(f) || f.mtime || ctx.now.getTime());
  const dated: Record<string, Date> = { date: ctx.now, shootdate: shoot };
  const map: Record<string, string> = {
    date: ymd(ctx.now),
    time: hhmm(shoot),
    shootdate: ymd(shoot),
    yyyy: String(shoot.getFullYear()),
    yy: String(shoot.getFullYear()).slice(2),
    mm: String(shoot.getMonth() + 1).padStart(2, "0"),
    dd: String(shoot.getDate()).padStart(2, "0"),
    project: ctx.project.trim(),
    shoot: (ctx.shoot ?? "").trim(),
    card: ctx.card.trim(),
    camera: (ctx.camera || ctx.card).trim(),
    type: TYPE_FOLDER[f.kind] ?? "Other",
    ext: f.ext.toUpperCase(),
    name: stem(f.name),
    seq: String(seq).padStart(4, "0"),
  };
  return tpl.replace(/\{(\w+)(?::([^{}]+))?\}/g, (m, k: string, pattern?: string) => {
    if (pattern !== undefined) return k in dated ? formatDate(dated[k], pattern) : m;
    return k in map ? map[k] : m;
  });
}

export function renderFolder(tpl: string, ctx: NamingContext, f: FileEntry): string {
  return fill(tpl, ctx, f, 0)
    .split("/")
    .map(sanitizeSegment)
    .filter(Boolean)
    .join("/");
}

export interface PlanOptions {
  folderTemplate: string;
  keepStructure: boolean;
  renameTemplate: string;
  includeSidecars: boolean;
}

export interface PlannedFile {
  src: string;
  rel: string;
  record: boolean;
}

/** Turn a selection into concrete relative destination paths. */
export function plan(files: FileEntry[], ctx: NamingContext, o: PlanOptions, root: string): { files: PlannedFile[]; reportRel: string } {
  const out: PlannedFile[] = [];
  const dirs: string[] = [];
  // Different files can end up with the same name in one folder (DCIM/100…/IMG_0001 and
  // DCIM/101…/IMG_0001 shot the same day): the later ones get _1, _2… A RAW and its JPEG
  // (same folder and name on the card) stay together.
  const owners = new Map<string, string>();
  const distinct = (base: string, name: string, owner: string): string => {
    for (let n = 0; ; n++) {
      const candidate = n ? `${name}_${n}` : name;
      const key = `${base}/${candidate}`.toLowerCase();
      const taken = owners.get(key);
      if (taken === undefined) owners.set(key, owner);
      if (taken === undefined || taken === owner) return candidate;
    }
  };
  files.forEach((f, i) => {
    const folder = renderFolder(o.folderTemplate, ctx, f);
    const sub = o.keepStructure ? dirname(f.rel) : "";
    const base = [folder, sub].filter(Boolean).join("/");
    const wanted = o.renameTemplate.trim() ? sanitizeSegment(fill(o.renameTemplate, ctx, f, i + 1)) || stem(f.name) : stem(f.name);
    const newStem = distinct(base, wanted, `${dirname(f.rel)}/${stem(f.name)}`);
    const newName = newStem + f.name.slice(stem(f.name).length);
    out.push({ src: f.path, rel: base ? `${base}/${newName}` : newName, record: true });
    dirs.push(folder);
    if (o.includeSidecars) {
      for (const s of f.sidecars) {
        const sname = s.split(/[\\/]/).pop()!;
        const srel = s.startsWith(root) ? s.slice(root.length).replace(/\\/g, "/").replace(/^\//, "") : sname;
        let rel: string;
        if (o.renameTemplate.trim() || newStem !== wanted) {
          const origStem = stem(f.name);
          const suffix = sname.toUpperCase().startsWith(origStem.toUpperCase()) ? sname.slice(origStem.length) : "_" + sname;
          rel = `${base ? base + "/" : ""}${newStem}${suffix}`;
        } else if (o.keepStructure) {
          rel = [folder, srel].filter(Boolean).join("/");
        } else {
          rel = `${base ? base + "/" : ""}${sname}`;
        }
        out.push({ src: s, rel, record: false });
      }
    }
  });
  return { files: out, reportRel: commonPrefix(dirs) };
}

function commonPrefix(dirs: string[]): string {
  if (!dirs.length) return "";
  let parts = dirs[0].split("/");
  for (const d of dirs.slice(1)) {
    const p = d.split("/");
    let i = 0;
    while (i < parts.length && i < p.length && parts[i] === p[i]) i++;
    parts = parts.slice(0, i);
  }
  return parts.join("/");
}
