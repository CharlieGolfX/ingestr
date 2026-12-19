// Destination path templates. Everything here is pure so the inspector can show a
// live example path while typing.

import type { FileEntry } from "./api";
import { hhmm } from "./format";

/** How dates and numbers are written in folder and file names (Settings). */
export interface NameStyle {
  /** {mm} as a folder: 12, Dec, December or 12 December */
  month: "mm" | "mmm" | "mmmm" | "mm mmmm";
  /** {dd} as a folder: 19, 19 Sat, or the whole date */
  day: "dd" | "dd ddd" | "date";
  /** pattern of {shootdate} and {date} */
  date: string;
  /** language of month and weekday names */
  language: string;
  /** hour a new day starts in folders, so a night out isn't split at midnight */
  dayStart: number;
  /** digits of {seq} */
  digits: number;
}
export const DEFAULT_STYLE: NameStyle = { month: "mm", day: "dd", date: "yyyy-mm-dd", language: "en", dayStart: 0, digits: 4 };

export const DATE_PATTERNS = ["yyyy-mm-dd", "yyyymmdd", "yymmdd", "dd.mm.yyyy", "dd-mm-yyyy", "dd mmm yyyy"];
export const LANGUAGES: { value: string; label: string }[] = [
  { value: "en", label: "English" },
  { value: "da", label: "Dansk" },
  { value: "de", label: "Deutsch" },
  { value: "es", label: "Español" },
  { value: "fr", label: "Français" },
  { value: "it", label: "Italiano" },
  { value: "nl", label: "Nederlands" },
  { value: "nb", label: "Norsk" },
  { value: "pl", label: "Polski" },
  { value: "pt", label: "Português" },
  { value: "fi", label: "Suomi" },
  { value: "sv", label: "Svenska" },
];

export interface NamingContext {
  style?: NameStyle;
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

/** Month or weekday name, capitalised and without the dot some languages shorten with. */
function dateWord(d: Date, what: Intl.DateTimeFormatOptions, language: string): string {
  const w = new Intl.DateTimeFormat(language, what).format(d).replace(/\.$/, "").normalize("NFC");
  return w.charAt(0).toLocaleUpperCase(language) + w.slice(1);
}

/**
 * Format a date with a pattern of yyyy, yy, mmmm (December), mmm (Dec), mm, dddd (Saturday),
 * ddd (Sat), dd (any case) and any separators, e.g. "dd.mm.yyyy" → 16.12.2026,
 * "yyyy/mm" → 2026/12 (a slash makes a subfolder).
 */
export function formatDate(d: Date, pattern: string, language = "en"): string {
  const part = (m: string): string => {
    switch (m.toLowerCase()) {
      case "yyyy":
        return String(d.getFullYear());
      case "yy":
        return String(d.getFullYear()).slice(2);
      case "mmmm":
        return dateWord(d, { month: "long" }, language);
      case "mmm":
        return dateWord(d, { month: "short" }, language);
      case "mm":
        return String(d.getMonth() + 1).padStart(2, "0");
      case "dddd":
        return dateWord(d, { weekday: "long" }, language);
      case "ddd":
        return dateWord(d, { weekday: "short" }, language);
      default:
        return String(d.getDate()).padStart(2, "0");
    }
  };
  return pattern.replace(/yyyy|yy|mmmm|mmm|mm|dddd|ddd|dd/gi, part);
}

/** Fill in one folder level, or a file name (`folder` false: plain numbers and the real date). */
function fill(tpl: string, ctx: NamingContext, f: FileEntry, seq: number, folder: boolean): string {
  const style = ctx.style ?? DEFAULT_STYLE;
  const shoot = new Date(ctx.shot?.(f) || f.mtime || ctx.now.getTime());
  const day = new Date(shoot);
  if (folder && style.dayStart) day.setHours(day.getHours() - style.dayStart);
  const write = (d: Date, pattern: string) => formatDate(d, pattern, style.language);
  // {yyyy}-{mm}-{dd} in one name is a date: styled parts would garble it
  const styled = folder && !(tpl.includes("{mm}") && tpl.includes("{dd}"));
  const dated: Record<string, Date> = { date: ctx.now, shootdate: day };
  const map: Record<string, string> = {
    date: write(ctx.now, style.date),
    time: hhmm(shoot),
    shootdate: write(day, style.date),
    yyyy: write(day, "yyyy"),
    yy: write(day, "yy"),
    mm: write(day, styled ? style.month : "mm"),
    dd: write(day, !styled ? "dd" : style.day === "date" ? style.date : style.day),
    project: ctx.project.trim(),
    shoot: (ctx.shoot ?? "").trim(),
    card: ctx.card.trim(),
    camera: (ctx.camera || ctx.card).trim(),
    type: TYPE_FOLDER[f.kind] ?? "Other",
    ext: f.ext.toUpperCase(),
    name: stem(f.name),
    seq: String(seq).padStart(style.digits, "0"),
  };
  return tpl.replace(/\{(\w+)(?::([^{}]+))?\}/g, (m, k: string, pattern?: string) => {
    if (pattern !== undefined) return k in dated ? write(dated[k], pattern) : m;
    return k in map ? map[k] : m;
  });
}

export function renderFolder(tpl: string, ctx: NamingContext, f: FileEntry): string {
  return splitLevels(tpl)
    .map((l) => fill(l, ctx, f, 0, true))
    .join("/")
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
    const wanted = o.renameTemplate.trim() ? sanitizeSegment(fill(o.renameTemplate, ctx, f, i + 1, false)) || stem(f.name) : stem(f.name);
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
