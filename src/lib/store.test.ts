import { beforeEach, describe, expect, it } from "vitest";
import type { FileEntry } from "./api";
import {
  adoptScan,
  applyPreset,
  cameraRatings,
  forgetRatings,
  fileTypes,
  flag,
  presetMatches,
  rate,
  ratingOf,
  ratings,
  ratingSidecars,
  savePreset,
  scans,
  selection,
  settings,
  toggleType,
  ui,
  updatePreset,
  visibleFiles,
} from "./store.svelte";

function file(name: string, extra: Partial<FileEntry> = {}): FileEntry {
  return {
    path: `/Volumes/CARD/DCIM/${name}`,
    rel: `DCIM/${name}`,
    name,
    ext: name.split(".").pop()!.toLowerCase(),
    size: 1,
    mtime: 0,
    kind: "raw",
    ingested: false,
    copies: 0,
    sidecars: [],
    sidecar_bytes: 0,
    pair: null,
    ...extra,
  };
}

beforeEach(() => {
  forgetRatings();
  cameraRatings.clear();
  settings.presets = [];
  settings.activePreset = null;
  ui.flagFilter = "all";
});

describe("presets", () => {
  it("save, detect changes, update and re-apply", () => {
    settings.folderTemplate = "{date}_{project}";
    settings.verify = "hash";
    const p = savePreset("  Wedding ");
    expect(p.name).toBe("Wedding");
    expect(settings.activePreset).toBe(p.id);
    expect(presetMatches(p)).toBe(true);

    settings.verify = "size";
    expect(presetMatches(p)).toBe(false);
    applyPreset(p.id);
    expect(settings.verify).toBe("hash");

    settings.folderTemplate = "{shootdate}";
    updatePreset(p.id);
    settings.folderTemplate = "x";
    applyPreset(p.id);
    expect(settings.folderTemplate).toBe("{shootdate}");
  });

  it("does not store project or camera, which change per shoot", () => {
    const p = savePreset("Studio");
    expect(Object.keys(p.values)).not.toContain("project");
    expect(Object.keys(p.values)).not.toContain("camera");
  });

  it("applies a copy, so later edits don't change the preset", () => {
    settings.destinations = [{ id: "a", path: "/Volumes/NAS", label: "NAS", enabled: true }];
    const p = savePreset("NAS");
    applyPreset(p.id);
    settings.destinations[0].enabled = false;
    expect(p.values.destinations![0].enabled).toBe(true);
  });
});

describe("ratings", () => {
  it("sets stars and flags independently and forgets cleared files", () => {
    rate(["/a"], 3);
    flag(["/a"], "pick");
    expect(ratingOf("/a")).toEqual({ stars: 3, flag: "pick" });
    rate(["/a"], 0);
    flag(["/a"], null);
    expect(ratings.has("/a")).toBe(false);
  });

  it("filters the browser by flag", () => {
    const files = [file("A.ARW"), file("B.ARW"), file("C.ARW")];
    scans["/Volumes/CARD"] = { root: "/Volumes/CARD", rel: "", recursive: true, files, folders: [], millis: 0 };
    ui.volumes = [{ id: "/Volumes/CARD", name: "CARD", mount: "/Volumes/CARD", total: 1, free: 1, fs: "exfat", kind: "camera", hint: null, ejectable: true }];
    ui.source = "/Volumes/CARD";
    ui.folder = "";
    ui.filter = "media";
    flag([files[0].path], "pick");
    flag([files[1].path], "reject");
    rate([files[2].path], 2);
    const names = () => visibleFiles().map((f) => f.name);
    ui.flagFilter = "picks";
    expect(names()).toEqual(["A.ARW"]);
    ui.flagFilter = "norejects";
    expect(names()).toEqual(["A.ARW", "C.ARW"]);
    ui.flagFilter = "rated";
    expect(names()).toEqual(["C.ARW"]);
  });

  it("plans XMP sidecars for rated RAW (merged into one from the card) and videos rated here", () => {
    const raw = file("A.ARW");
    const rejected = file("B.ARW");
    const jpeg = file("C.JPG", { kind: "photo" });
    const hasXmp = file("D.ARW", { sidecars: ["/Volumes/CARD/DCIM/D.XMP"] });
    const unrated = file("E.ARW");
    const clip = file("C0001.MP4", { kind: "video" });
    rate([raw.path, jpeg.path, hasXmp.path, clip.path], 4);
    flag([raw.path], "pick");
    flag([rejected.path], "reject");
    const all = [raw, rejected, jpeg, hasXmp, unrated, clip];
    const planned = all.map((f) => ({ src: f.path, rel: `job/${f.name}` }));
    expect(ratingSidecars(all, planned)).toEqual([
      { rel: "job/A.xmp", rating: 4, label: "Pick" },
      { rel: "job/B.xmp", rating: -1, label: null },
      { rel: "job/D.xmp", rating: 4, label: null },
      { rel: "job/C0001.xmp", rating: 4, label: null },
    ]);
  });

  it("uses in-camera ratings until changed here, and writes them for RAW", () => {
    const raw = file("F.ARW");
    const clip = file("C0002.MP4", { kind: "video" });
    cameraRatings.set(raw.path, 3);
    cameraRatings.set(clip.path, -1);
    expect(ratingOf(raw.path)).toEqual({ stars: 3, flag: null });
    expect(ratingOf(clip.path)).toEqual({ stars: 0, flag: "reject" });
    const planned = [raw, clip].map((f) => ({ src: f.path, rel: `job/${f.name}` }));
    // the video keeps its own embedded rating; the RAW gets a sidecar carrying it
    expect(ratingSidecars([raw, clip], planned)).toEqual([{ rel: "job/F.xmp", rating: 3, label: null }]);

    // clearing a camera rating is a change of its own, and is written out
    rate([raw.path], 0);
    expect(ratingOf(raw.path)).toEqual({ stars: 0, flag: null });
    expect(ratings.has(raw.path)).toBe(true);
    expect(ratingSidecars([raw], planned)).toEqual([{ rel: "job/F.xmp", rating: 0, label: null }]);
    // and setting it back to what the camera said is no change at all
    rate([raw.path], 3);
    expect(ratings.has(raw.path)).toBe(false);
  });

  it("remembers ratings given here for the same file on a re-inserted card", async () => {
    const a = file("G.ARW", { size: 123, mtime: 1_700_000_000_000 });
    adoptScan([a]);
    rate([a.path], 5);
    await new Promise((r) => setTimeout(r, 500)); // saved after a short pause
    ratings.clear();
    // same file, card mounted under another name
    const again = { ...a, path: "/Volumes/CARD 1/DCIM/G.ARW" };
    adoptScan([again]);
    expect(ratingOf(again.path).stars).toBe(5);
    // a different file with the same name is not
    const other = { ...a, path: "/Volumes/X/G.ARW", size: 124 };
    adoptScan([other]);
    expect(ratingOf(other.path).stars).toBe(0);
  });
});

describe("file types", () => {
  const files = [
    file("A.JPG", { kind: "photo", pair: "A.CR3" }),
    file("A.CR3", { pair: "A.JPG" }),
    file("B.JPEG", { kind: "photo", ingested: true }),
    file("B.CR3"),
    file("C.CR3", { ingested: true }),
    file("D.MP4", { kind: "video", ingested: true }),
    file("INDEX.CTG", { kind: "other" }),
    file("D.XML", { kind: "sidecar" }),
  ];
  const names = () => [...selection].map((p) => p.split("/").pop()).sort();
  const states = () => fileTypes(files).map((t) => `${t.type} ${t.selected}/${t.total}${t.on ? " on" : ""}`);
  beforeEach(() => selection.clear());

  it("lists only the media types that are there, RAW first, JPG and JPEG together", () => {
    expect(states()).toEqual(["CR3 0/3", "JPG 0/2", "MP4 0/1"]);
    expect(fileTypes([])).toEqual([]);
  });
  it("leaves the JPEGs out of a RAW + JPEG selection, and puts back only the new ones", () => {
    for (const f of files) if (!f.ingested && f.kind !== "other" && f.kind !== "sidecar") selection.add(f.path);
    expect(states()).toEqual(["CR3 2/3 on", "JPG 1/2 on", "MP4 0/1"]);
    toggleType(files, "JPG");
    expect(names()).toEqual(["A.CR3", "B.CR3"]);
    toggleType(files, "JPG");
    expect(names()).toEqual(["A.CR3", "A.JPG", "B.CR3"]);
  });
  it("completes a partly selected type before taking it out, ingested files included", () => {
    selection.add(files[1].path);
    toggleType(files, "CR3");
    expect(names()).toEqual(["A.CR3", "B.CR3"]);
    selection.add(files[4].path);
    toggleType(files, "CR3");
    expect(names()).toEqual([]);
  });
  it("selects files ingested before when a type has nothing new", () => {
    toggleType(files, "MP4");
    expect(names()).toEqual(["D.MP4"]);
  });
});
