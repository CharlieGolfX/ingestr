// Destination path templates. Everything here is pure so the inspector can show a
// live example path while typing.

import type { FileEntry } from "./api";
import { hhmm, ymd } from "./format";

export interface NamingContext {
  project: string;
  card: string;
  camera: string;
  now: Date;
}

export const FOLDER_TOKENS = ["{date}", "{shootdate}", "{shootdate:dd.mm.yyyy}", "{project}", "{card}", "{camera}", "{type}", "{yyyy}", "{mm}", "{dd}"];
export const NAME_TOKENS = ["{name}", "{camera}", "{shootdate}", "{time}", "{seq}", "{project}", "{card}"];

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
  const shoot = new Date(f.mtime || ctx.now.getTime());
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
  files.forEach((f, i) => {
    const folder = renderFolder(o.folderTemplate, ctx, f);
    const sub = o.keepStructure ? dirname(f.rel) : "";
    const base = [folder, sub].filter(Boolean).join("/");
    const newStem = o.renameTemplate.trim() ? sanitizeSegment(fill(o.renameTemplate, ctx, f, i + 1)) || stem(f.name) : stem(f.name);
    const newName = newStem + f.name.slice(stem(f.name).length);
    out.push({ src: f.path, rel: base ? `${base}/${newName}` : newName, record: true });
    dirs.push(folder);
    if (o.includeSidecars) {
      for (const s of f.sidecars) {
        const sname = s.split(/[\\/]/).pop()!;
        const srel = s.startsWith(root) ? s.slice(root.length).replace(/\\/g, "/").replace(/^\//, "") : sname;
        let rel: string;
        if (o.renameTemplate.trim()) {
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
