import { display } from "./display.svelte";

/** Size with decimal (1 KB = 1000 B) or binary (1 KiB = 1024 B) units, per the display setting. */
export function bytes(n: number, digits = 1): string {
  if (!isFinite(n) || n <= 0) return "0 B";
  const iec = display.units === "iec";
  const base = iec ? 1024 : 1000;
  const u = iec ? ["B", "KiB", "MiB", "GiB", "TiB", "PiB"] : ["B", "KB", "MB", "GB", "TB", "PB"];
  let i = 0;
  while (n >= base && i < u.length - 1) {
    n /= base;
    i++;
  }
  return `${n.toFixed(i === 0 ? 0 : n >= 100 ? 0 : digits)} ${u[i]}`;
}

export function speed(bps: number): string {
  return bps > 0 ? `${bytes(bps)}/s` : "—";
}

export function duration(s?: number | null): string {
  if (s == null || !isFinite(s)) return "";
  const t = Math.round(s);
  const h = Math.floor(t / 3600);
  const m = Math.floor((t % 3600) / 60);
  const sec = t % 60;
  const mm = h ? String(m).padStart(2, "0") : String(m);
  return `${h ? h + ":" : ""}${mm}:${String(sec).padStart(2, "0")}`;
}

export function eta(s: number): string {
  if (!s || !isFinite(s)) return "";
  if (s < 60) return `${Math.ceil(s)}s left`;
  if (s < 3600) return `${Math.ceil(s / 60)} min left`;
  return `${Math.floor(s / 3600)}h ${Math.ceil((s % 3600) / 60)}m left`;
}

const pad = (n: number) => String(n).padStart(2, "0");

export function ymd(d: Date): string {
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** Date in the user's chosen format. Folder/file name tokens keep yyyy-mm-dd so they sort. */
export function date(d: Date, withYear = true): string {
  const [y, m, dd] = [d.getFullYear(), pad(d.getMonth() + 1), pad(d.getDate())];
  switch (display.date) {
    case "dmy-dot":
      return withYear ? `${dd}.${m}.${y}` : `${dd}.${m}.`;
    case "dmy-slash":
      return withYear ? `${dd}/${m}/${y}` : `${dd}/${m}`;
    case "mdy-slash":
      return withYear ? `${m}/${dd}/${y}` : `${m}/${dd}`;
    case "dmy-long":
      return `${d.getDate()} ${MONTHS[d.getMonth()]}${withYear ? ` ${y}` : ""}`;
    default:
      return withYear ? ymd(d) : `${m}-${dd}`;
  }
}

/** Time in the user's chosen 24- or 12-hour format. */
export function time(d: Date): string {
  if (display.time === "12") {
    const h = d.getHours() % 12 || 12;
    return `${h}:${pad(d.getMinutes())} ${d.getHours() < 12 ? "AM" : "PM"}`;
  }
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function dateTime(ms: number): string {
  const d = new Date(ms);
  return `${date(d)} ${time(d)}`;
}

/** Compact date + time without the year, for thumbnail captions. */
export function shortDateTime(ms: number): string {
  const d = new Date(ms);
  return `${date(d, false)} ${time(d)}`;
}

export function hhmm(d: Date): string {
  return `${pad(d.getHours())}${pad(d.getMinutes())}`;
}

export function middleTruncate(s: string, max = 42): string {
  if (s.length <= max) return s;
  const k = Math.floor((max - 1) / 2);
  return s.slice(0, k) + "…" + s.slice(s.length - k);
}

export function resolution(w?: number, h?: number): string {
  if (!w || !h) return "";
  const named: Record<number, string> = { 7680: "8K", 6144: "6K", 5760: "6K", 4096: "4K DCI", 3840: "UHD", 2048: "2K", 1920: "HD", 1280: "720p" };
  const tag = named[w] && h <= w ? ` · ${named[w]}` : "";
  return `${w}×${h}${tag}`;
}
