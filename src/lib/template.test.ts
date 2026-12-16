import { describe, expect, it } from "vitest";
import type { FileEntry } from "./api";
import { plan, renderFolder, type NamingContext, type PlanOptions } from "./template";

const shoot = new Date(2026, 2, 7, 9, 5).getTime(); // 7 Mar 2026 09:05 local

function file(rel: string, extra: Partial<FileEntry> = {}): FileEntry {
  const name = rel.split("/").pop()!;
  return {
    path: `/Volumes/CARD/${rel}`,
    rel,
    name,
    ext: name.split(".").pop()!.toLowerCase(),
    size: 1000,
    mtime: shoot,
    kind: "video",
    ingested: false,
    copies: 0,
    sidecars: [],
    sidecar_bytes: 0,
    pair: null,
    ...extra,
  };
}

const ctx: NamingContext = { project: "Wedding_Hansen", card: "A001", camera: "", now: new Date(2026, 11, 16) };
const opts: PlanOptions = { folderTemplate: "{date}_{project}/{card}", keepStructure: true, renameTemplate: "", includeSidecars: true };

describe("renderFolder", () => {
  it("fills tokens, using the ingest day for {date} and capture day for {shootdate}", () => {
    expect(renderFolder("{date}/{shootdate}/{yyyy}-{mm}-{dd}", ctx, file("C0001.MP4"))).toBe("2026-12-16/2026-03-07/2026-03-07");
  });

  it("falls back to the card name for {camera} and sorts by {type}", () => {
    expect(renderFolder("{camera}/{type}", ctx, file("C0001.MP4"))).toBe("A001/Video");
    expect(renderFolder("{type}", ctx, file("IMG.CR3", { kind: "raw" }))).toBe("Photos");
  });

  it("drops empty segments and characters that are invalid in folder names", () => {
    expect(renderFolder("{project}/x:y?/{camera}", { ...ctx, project: "", card: "B" }, file("a.mp4"))).toBe("x_y/B");
  });

  it("formats {date:…} and {shootdate:…} with a pattern", () => {
    const f = file("C0001.MP4");
    expect(renderFolder("{shootdate:dd.mm.yyyy}", ctx, f)).toBe("07.03.2026");
    expect(renderFolder("{date:YYYY-MM-DD}", ctx, f)).toBe("2026-12-16");
    expect(renderFolder("{shootdate:yyyy/mm}/{camera}", ctx, f)).toBe("2026/03/A001");
    // a pattern on a token that isn't a date stays as typed (":" is then made safe)
    expect(renderFolder("{camera:x}", ctx, f)).toBe("{camera_x}");
  });

  it("leaves unknown tokens as typed", () => {
    expect(renderFolder("{nope}", ctx, file("a.mp4"))).toBe("{nope}");
  });
});

describe("plan", () => {
  it("keeps the card's folder structure under the rendered folder", () => {
    const p = plan([file("PRIVATE/M4ROOT/CLIP/C0001.MP4")], ctx, opts, "/Volumes/CARD");
    expect(p.files[0].rel).toBe("2026-12-16_Wedding_Hansen/A001/PRIVATE/M4ROOT/CLIP/C0001.MP4");
    expect(p.reportRel).toBe("2026-12-16_Wedding_Hansen/A001");
  });

  it("flattens when keepStructure is off", () => {
    const p = plan([file("DCIM/100CANON/IMG_0001.CR3")], ctx, { ...opts, keepStructure: false }, "/Volumes/CARD");
    expect(p.files[0].rel).toBe("2026-12-16_Wedding_Hansen/A001/IMG_0001.CR3");
  });

  it("brings sidecars along at their own relative path and does not record them in history", () => {
    const f = file("PRIVATE/M4ROOT/CLIP/C0001.MP4", { sidecars: ["/Volumes/CARD/PRIVATE/M4ROOT/CLIP/C0001M01.XML"] });
    const p = plan([f], ctx, opts, "/Volumes/CARD");
    expect(p.files).toHaveLength(2);
    expect(p.files[1]).toEqual({
      src: "/Volumes/CARD/PRIVATE/M4ROOT/CLIP/C0001M01.XML",
      rel: "2026-12-16_Wedding_Hansen/A001/PRIVATE/M4ROOT/CLIP/C0001M01.XML",
      record: false,
    });
  });

  it("leaves sidecars out when includeSidecars is off", () => {
    const f = file("C0001.MP4", { sidecars: ["/Volumes/CARD/C0001M01.XML"] });
    expect(plan([f], ctx, { ...opts, includeSidecars: false }, "/Volumes/CARD").files).toHaveLength(1);
  });

  it("renames with a sequence number and renames sidecars to match", () => {
    const files = [
      file("DCIM/100/DSC0001.ARW", { kind: "raw", sidecars: ["/Volumes/CARD/DCIM/100/DSC0001.xmp"] }),
      file("DCIM/100/DSC0002.ARW", { kind: "raw" }),
    ];
    const p = plan(files, ctx, { ...opts, keepStructure: false, renameTemplate: "{project}_{seq}" }, "/Volumes/CARD");
    expect(p.files.map((f) => f.rel)).toEqual([
      "2026-12-16_Wedding_Hansen/A001/Wedding_Hansen_0001.ARW",
      "2026-12-16_Wedding_Hansen/A001/Wedding_Hansen_0001.xmp",
      "2026-12-16_Wedding_Hansen/A001/Wedding_Hansen_0002.ARW",
    ]);
  });

  it("puts reports in the folder shared by every file", () => {
    const files = [file("a.mp4", { mtime: shoot }), file("b.mp4", { mtime: new Date(2026, 3, 1).getTime() })];
    const p = plan(files, ctx, { ...opts, folderTemplate: "{project}/{shootdate}" }, "/Volumes/CARD");
    expect(p.reportRel).toBe("Wedding_Hansen");
  });
});
