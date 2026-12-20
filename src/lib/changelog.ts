import { version } from "../../package.json";
import text from "../../CHANGELOG.md?raw";

export interface Release {
  version: string;
  /** each item as plain and bold pieces */
  items: { text: string; bold: boolean }[][];
}

const bits = (s: string) => s.split("**").map((text, i) => ({ text, bold: i % 2 === 1 })).filter((b) => b.text);

/** Reads "## version" headings with "- " items; an item can continue on indented lines. */
export function parseChangelog(md: string): Release[] {
  return md.split(/^## /m).slice(1).map((part) => {
    const [head, ...lines] = part.split(/\r?\n/);
    const items: string[] = [];
    for (const l of lines) {
      if (l.startsWith("- ")) items.push(l.slice(2).trim());
      else if (/^\s+\S/.test(l) && items.length) items[items.length - 1] += ` ${l.trim()}`;
    }
    return { version: head.trim(), items: items.map(bits) };
  });
}

/**
 * What to show when `current` starts and `last` was the version used before (null = unknown,
 * from before this was remembered): every version in between, newest first. Nothing when the
 * version is the same or older.
 */
export function newSince(releases: Release[], current: string, last: string | null): Release[] {
  if (current === last) return [];
  const from = releases.findIndex((r) => r.version === current);
  if (from < 0) return [];
  const to = last === null ? -1 : releases.findIndex((r) => r.version === last);
  if (to >= 0 && to < from) return [];
  return releases.slice(from, to < 0 ? from + 1 : to);
}

export const currentVersion = version;
export const releases = parseChangelog(text);

const KEY = "ingestr.lastVersion";
export const markSeen = () => localStorage.setItem(KEY, version);

/** Notes to show at this start. A fresh install has nothing to catch up on. */
export function newsAtStart(firstRun: boolean): Release[] {
  const news = firstRun ? [] : newSince(releases, version, localStorage.getItem(KEY));
  if (!news.length) markSeen();
  return news;
}
