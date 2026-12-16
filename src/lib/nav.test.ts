import { beforeEach, describe, expect, it, vi } from "vitest";
import type { FileEntry, ScanResult } from "./api";

const scanned: { path: string; rel: string; recursive: boolean }[] = [];
vi.mock("./api", async (orig) => {
  const real = await orig<typeof import("./api")>();
  return {
    ...real,
    api: {
      ...real.api,
      scan: async (path: string, rel = "", recursive = true): Promise<ScanResult> => {
        scanned.push({ path, rel, recursive });
        const name = `${rel ? rel.split("/").pop() : "root"}.jpg`;
        const f: FileEntry = { path: `${path}/${rel ? rel + "/" : ""}${name}`, rel: `${rel ? rel + "/" : ""}${name}`, name, ext: "jpg", size: 1, mtime: 0, kind: "photo", ingested: false, copies: 0, sidecars: [], sidecar_bytes: 0, pair: null };
        return { root: path, rel, recursive, files: [f], folders: [], millis: 0 };
      },
      clearPrefetch: async () => {},
      prefetch: async () => {},
    },
  };
});

const store = await import("./store.svelte");
const { ui, settings, selection } = store;

beforeEach(async () => {
  scanned.length = 0;
  settings.lastFolders = {};
  settings.cardSources = [];
  ui.volumes = [];
  ui.source = null;
  await store.openSource("/Volumes/SSD");
});

describe("folder navigation", () => {
  it("goes back, forward and up like Finder", async () => {
    await store.openFolder("Photos");
    await store.openFolder("Photos/2026");
    expect(ui.folder).toBe("Photos/2026");
    await store.goBack();
    expect(ui.folder).toBe("Photos");
    await store.goForward();
    expect(ui.folder).toBe("Photos/2026");
    await store.goUp();
    expect(ui.folder).toBe("Photos");
    await store.goBack();
    expect(ui.folder).toBe("Photos/2026");
    expect(ui.forward).toEqual(["Photos"]);
  });

  it("reopens a drive in the folder it was left in", async () => {
    await store.openFolder("Clips/Day2");
    await store.openSource("/Volumes/OTHER");
    expect(ui.folder).toBe("");
    await store.openSource("/Volumes/SSD");
    expect(ui.folder).toBe("Clips/Day2");
  });

  it("shows a selection spread over several folders", async () => {
    await store.openFolder("A");
    selection.add("/Volumes/SSD/A/A.jpg");
    await store.openFolder("B");
    selection.add("/Volumes/SSD/B/B.jpg");
    expect(store.selectionFolders().sort()).toEqual(["A", "B"]);
    ui.showSelected = true;
    expect(store.visibleFiles().map((f) => f.rel)).toEqual(["A/A.jpg", "B/B.jpg"]);
  });
});

describe("treat as card", () => {
  it("switches a drive to one whole scan and back", async () => {
    expect(store.isRecursive("/Volumes/SSD")).toBe(false);
    await store.setTreatAsCard("/Volumes/SSD", true);
    expect(store.isRecursive("/Volumes/SSD")).toBe(true);
    expect(scanned.at(-1)).toEqual({ path: "/Volumes/SSD", rel: "", recursive: true });
    const v = { id: "x", name: "SSD", mount: "/Volumes/SSD", total: 1, free: 1, fs: "exfat", kind: "removable" as const, hint: null, ejectable: true };
    expect(store.isCard(v)).toBe(true);
    await store.setTreatAsCard("/Volumes/SSD", false);
    expect(store.isRecursive("/Volumes/SSD")).toBe(false);
    expect(scanned.at(-1)!.recursive).toBe(false);
  });
});
