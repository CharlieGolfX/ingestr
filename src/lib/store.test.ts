import { beforeEach, describe, expect, it } from "vitest";
import type { FileEntry } from "./api";
import {
  applyPreset,
  flag,
  presetMatches,
  rate,
  ratingOf,
  ratings,
  ratingSidecars,
  savePreset,
  scans,
  settings,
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
    sidecars: [],
    sidecar_bytes: 0,
    pair: null,
    ...extra,
  };
}

beforeEach(() => {
  ratings.clear();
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

  it("plans XMP sidecars only for rated RAW files without an XMP of their own", () => {
    const raw = file("A.ARW");
    const rejected = file("B.ARW");
    const jpeg = file("C.JPG", { kind: "photo" });
    const hasXmp = file("D.ARW", { sidecars: ["/Volumes/CARD/DCIM/D.XMP"] });
    rate([raw.path, jpeg.path, hasXmp.path], 4);
    flag([raw.path], "pick");
    flag([rejected.path], "reject");
    const planned = [raw, rejected, jpeg, hasXmp].map((f) => ({ src: f.path, rel: `job/${f.name}` }));
    expect(ratingSidecars([raw, rejected, jpeg, hasXmp], planned)).toEqual([
      { rel: "job/A.xmp", rating: 4, label: "Pick" },
      { rel: "job/B.xmp", rating: -1, label: null },
    ]);
  });
});
