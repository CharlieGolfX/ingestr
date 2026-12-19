import { beforeEach, describe, expect, it, vi } from "vitest";
import type { FileEntry, IngestRequest } from "./api";

const started: IngestRequest[] = [];
const asked: string[][] = [];
let shotDates: (paths: string[]) => Promise<Record<string, string>>;
vi.mock("./api", async (orig) => {
  const real = await orig<typeof import("./api")>();
  return {
    ...real,
    api: {
      ...real.api,
      startIngest: async (r: IngestRequest) => void started.push(r),
      shotDates: (p: string[]) => (asked.push(p), shotDates(p)),
      readRatings: async () => ({}),
      pathInfo: async () => ({ exists: true, total: 1e12, free: 1e12, fs: "apfs", network: false, writable: true }),
    },
  };
});

const store = await import("./store.svelte");
const { settings, ui } = store;

const CARD = "/Volumes/CARD";
let n = 0;
const photo = (name: string, extra: Partial<FileEntry> = {}): FileEntry => {
  const rel = `DCIM/100RICOH/${++n}_${name}`;
  return { path: `${CARD}/${rel}`, rel, name: rel.split("/").pop()!, ext: "jpg", size: 10, mtime: new Date(2026, 11, 19).getTime(), kind: "photo", ingested: false, copies: 0, sidecars: [], sidecar_bytes: 0, pair: null, ...extra };
};

beforeEach(() => {
  started.length = asked.length = 0;
  settings.shootTypes = [];
  settings.shootType = null;
  settings.presets = [];
  settings.folderTemplate = "{date}_{project}/{card}";
  settings.destinations = [{ id: "d", path: "/Volumes/Share/raw", label: "raw", enabled: true }];
  shotDates = async (p) => Object.fromEntries(p.map((x) => [x, "2026-12-17T14:48:37"]));
});

describe("shoot types", () => {
  it("sends photos to the type's folder by the date they were taken, same destination", async () => {
    store.addShootType("Streetphoto");
    const files = [photo("a.jpg"), photo("clip.mp4", { kind: "video" })];
    expect(await store.ingestFiles(CARD, files)).toBe(true);
    expect(started[0].destinations).toEqual(["/Volumes/Share/raw"]);
    expect(started[0].files.map((f) => f.rel)).toEqual([`Streetphoto/2026/12/17/${files[0].name}`, `Streetphoto/2026/12/19/${files[1].name}`]);
    expect(asked).toEqual([[files[0].path]]); // only photos are read
    await store.ingestFiles(CARD, files);
    expect(asked).toHaveLength(1); // and only once
  });

  it("keeps each type's folders apart from the general ones, and follows a rename", async () => {
    const street = store.addShootType("Street");
    store.layout().folderTemplate = "Personal/{shoot}/{yyyy}";
    const wedding = store.addShootType("Weddings");
    expect(store.layout().folderTemplate).toBe("{shoot}/{yyyy}/{mm}/{dd}");
    expect(wedding.id).not.toBe(street.id);
    settings.shootType = street.id;
    store.currentShootType()!.name = "Streetphoto";
    const f = photo("a.jpg");
    await store.ingestFiles(CARD, [f]);
    expect(started[0].files[0].rel).toBe(`Personal/Streetphoto/2026/${f.name}`);
    settings.shootType = null;
    expect(store.layout().folderTemplate).toBe("{date}_{project}/{card}");
  });

  it("does not redirect an ingest when the type is changed while dates are read", async () => {
    store.addShootType("Streetphoto");
    let answer: () => void = () => {};
    shotDates = () => new Promise((r) => (answer = () => r({})));
    const going = store.ingestFiles(CARD, [photo("a.jpg")]);
    expect(ui.preparing).toBe(1);
    store.addShootType("Weddings");
    answer();
    await going;
    expect(ui.preparing).toBe(0);
    expect(started[0].files[0].rel).toMatch(/^Streetphoto\/2026\/12\/19\//);
  });

  it("doesn't start with wrong folders when dates can't be read", async () => {
    store.addShootType("Streetphoto");
    shotDates = async () => Promise.reject("card gone");
    expect(await store.ingestFiles(CARD, [photo("a.jpg")])).toBe(false);
    expect(started).toHaveLength(0);
    expect(ui.preparing).toBe(0);
  });

  it("is remembered by presets, including ones saved before shoot types", () => {
    const t = store.addShootType("Streetphoto");
    const p = store.savePreset("Street");
    settings.shootType = null;
    store.applyPreset(p.id);
    expect(settings.shootType).toBe(t.id);
    const old = store.savePreset("Old");
    delete old.values.shootType;
    settings.presets = [p, old];
    store.applyPreset(old.id);
    expect(settings.shootType).toBeNull();
    expect(store.presetMatches(old)).toBe(true);
    store.deleteShootType(t.id);
    store.applyPreset(p.id);
    expect(settings.shootType).toBeNull();
  });
});
