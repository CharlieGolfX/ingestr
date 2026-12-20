import { beforeEach, expect, it } from "vitest";
import tauri from "../../src-tauri/tauri.conf.json";
import { currentVersion, markSeen, newsAtStart, newSince, parseChangelog, releases } from "./changelog";

const list = parseChangelog("# Log\nintro\n\n## 3\n\n- **Big.** thing\n  goes on\n- b\n\n## 2\n- c\n\n## 1\n- d\n");
const shown = (current: string, last: string | null) => newSince(list, current, last).map((r) => r.version);
beforeEach(() => localStorage.removeItem("ingestr.lastVersion"));

it("reads versions, items and bold text", () => {
  expect(list.map((r) => r.version)).toEqual(["3", "2", "1"]);
  expect(list[0].items).toEqual([[{ text: "Big.", bold: true }, { text: " thing goes on", bold: false }], [{ text: "b", bold: false }]]);
});
it("shows every version since the one used before, and nothing when going back", () => {
  expect(shown("3", "2")).toEqual(["3"]);
  expect(shown("3", "1")).toEqual(["3", "2"]);
  expect(shown("3", null)).toEqual(["3"]);
  expect(shown("3", "3")).toEqual([]);
  expect(shown("2", "3")).toEqual([]);
});
it("shows once after an update, never on a fresh install", () => {
  expect(newsAtStart(false).map((r) => r.version)).toEqual([currentVersion]);
  markSeen();
  expect(newsAtStart(false)).toEqual([]);
  localStorage.removeItem("ingestr.lastVersion");
  expect(newsAtStart(true)).toEqual([]);
  expect(newsAtStart(false)).toEqual([]);
});
it("has notes for the version being built", () => {
  expect(tauri.version).toBe(currentVersion);
  expect(releases.find((r) => r.version === currentVersion)?.items.length).toBeGreaterThan(0);
});
