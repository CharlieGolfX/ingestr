import { beforeEach, describe, expect, it, vi } from "vitest";
import type { FileEntry, ScanResult, Volume } from "./api";

// Backend stand-in: volume events are sent by hand, and scans answer when told to.
let sendVolumes: (v: Volume[]) => void = () => {};
let scan: (path: string, rel: string) => Promise<ScanResult>;
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, cb: (e: { payload: unknown }) => void) => {
    if (name === "volumes") sendVolumes = (v) => cb({ payload: v });
    return () => {};
  },
}));
vi.mock("./api", async (orig) => {
  const real = await orig<typeof import("./api")>();
  const api = new Proxy({} as Record<string, unknown>, {
    get: (_, k) => (k === "scan" ? (p: string, rel: string) => scan(p, rel) : k === "listVolumes" || k === "pendingJobs" ? async () => [] : k === "readRatings" ? async () => ({}) : async () => undefined),
  });
  return { ...real, api };
});

const store = await import("./store.svelte");
const { ui, scans, selection, settings } = store;

const vol = (mount: string, kind: Volume["kind"] = "camera"): Volume => ({ id: mount, name: mount, mount, total: 1, free: 1, fs: "exfat", kind, hint: null, ejectable: true });
const listing = (root: string, rel = ""): ScanResult => {
  const f: FileEntry = { path: `${root}/a.jpg`, rel: "a.jpg", name: "a.jpg", ext: "jpg", size: 1, mtime: 0, kind: "photo", ingested: false, copies: 0, sidecars: [], sidecar_bytes: 0, pair: null };
  return { root, rel, recursive: true, files: [f], folders: [], millis: 0 };
};
const startView = () => {
  expect(ui.source).toBeNull();
  expect(ui.scanning).toBe(false);
  expect(ui.scanError).toBe("");
  expect(ui.viewer).toBeNull();
  expect(selection.size).toBe(0);
};

await store.boot();

beforeEach(() => {
  settings.autoOpenCards = false;
  settings.autoIngest = false;
  sendVolumes([]);
  ui.source = null;
  scan = async (p, rel) => listing(p, rel);
});

describe("disconnecting the source on screen", () => {
  it("closes a phone that could not be opened (locked)", async () => {
    sendVolumes([vol("mtp://phone")]);
    scan = async () => Promise.reject("Please unlock");
    await store.openSource("mtp://phone");
    expect(ui.scanError).toContain("unlock");
    sendVolumes([]);
    startView();
  });

  it("closes a card with a photo open and files selected", async () => {
    sendVolumes([vol("/Volumes/CARD")]);
    await store.openSource("/Volumes/CARD");
    ui.viewer = "/Volumes/CARD/a.jpg";
    selection.add("/Volumes/CARD/a.jpg");
    sendVolumes([]);
    startView();
    expect(Object.keys(scans)).toEqual([]);
  });

  it("closes a drive browsed by folder, and a saved folder on it", async () => {
    for (const src of ["/Volumes/SSD", "/Volumes/SSD/Photos"]) {
      sendVolumes([vol("/Volumes/SSD", "removable")]);
      await store.openSource(src);
      expect(ui.source).toBe(src);
      sendVolumes([]);
      startView();
      expect(Object.keys(scans)).toEqual([]);
    }
  });

  it("drops a listing that finishes after the disconnect", async () => {
    sendVolumes([vol("mtp://phone")]);
    let finish: (r: ScanResult) => void = () => {};
    scan = () => new Promise((res) => (finish = res));
    const opening = store.openSource("mtp://phone");
    expect(ui.scanning).toBe(true);
    sendVolumes([]);
    startView();
    finish(listing("mtp://phone"));
    await opening;
    startView();
    expect(Object.keys(scans)).toEqual([]);
  });

  it("leaves other sources alone", async () => {
    sendVolumes([vol("/Volumes/CARD"), vol("/Volumes/CARD 2")]);
    await store.openSource("/Volumes/CARD 2");
    sendVolumes([vol("/Volumes/CARD 2")]);
    expect(ui.source).toBe("/Volumes/CARD 2");
    expect(store.currentScan()?.files).toHaveLength(1);
  });

  it("recognises folders on a volume", () => {
    expect(store.isOnVolume("E:\\DCIM", "E:\\")).toBe(true);
    expect(store.isOnVolume("/Volumes/CARD2", "/Volumes/CARD")).toBe(false);
    expect(store.isOnVolume("/Users/me", "/")).toBe(false);
  });
});
