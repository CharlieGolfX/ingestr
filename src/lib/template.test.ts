import { describe, expect, it } from "vitest";
import type { FileEntry } from "./api";
import { DEFAULT_STYLE, FOLDER_LAYOUTS, LANGUAGES, folderLayoutOf, layoutTemplate, nameLayoutOf, plan, renderFolder, splitLevels, usesShootDate, type NamingContext, type PlanOptions } from "./template";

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

describe("folders by shoot type and date", () => {
  const street = { ...ctx, shoot: "Streetphoto" };
  const tpl = "{shoot}/{yyyy}/{mm}/{dd}";

  it("uses the date in the photo, and the file's date when it has none", () => {
    const taken = new Date(2025, 11, 31, 23, 59).getTime();
    const f = file("DCIM/100RICOH/R0000001.JPG", { kind: "photo" });
    expect(renderFolder(tpl, { ...street, shot: () => taken }, f)).toBe("Streetphoto/2025/12/31");
    expect(renderFolder(tpl, { ...street, shot: () => null }, f)).toBe("Streetphoto/2026/03/07");
  });

  it("mixes own names and tokens at every level", () => {
    expect(renderFolder("Photos/{yyyy} Street/{mm} - Oslo/{dd}", ctx, file("a.jpg"))).toBe("Photos/2026 Street/03 - Oslo/07");
  });

  it("splits into levels, but not inside a date pattern", () => {
    expect(splitLevels("A/{shootdate:yyyy/mm}/{dd}")).toEqual(["A", "{shootdate:yyyy/mm}", "{dd}"]);
    expect(splitLevels("")).toEqual([""]);
    expect(splitLevels("A/")).toEqual(["A", ""]);
  });

  it("recognises ready-made layouts, with and without a shoot type", () => {
    for (const shoot of [true, false]) for (const l of FOLDER_LAYOUTS) expect(folderLayoutOf(layoutTemplate(l.tpl, shoot), shoot)).toBe(l.id);
    expect(layoutTemplate("{yyyy}/{mm}/{dd}", true)).toBe(tpl);
    expect(layoutTemplate("", true)).toBe("{shoot}");
    // a shoot type without its own folder, or with extra ones, is shown as custom
    expect(folderLayoutOf("{yyyy}/{mm}/{dd}", true)).toBe("custom");
    expect(folderLayoutOf("{shoot}/Oslo/{yyyy}", true)).toBe("custom");
    expect(nameLayoutOf(" ")).toBe("keep");
    expect(nameLayoutOf("{camera}_{seq}")).toBe("custom");
  });

  it("knows which templates need the shoot date", () => {
    expect(usesShootDate("{date}_{project}/{card}")).toBe(false);
    expect(usesShootDate("{date:yyyy/mm}")).toBe(false);
    for (const t of ["{dd}", "{shootdate:yyyy}", "{time}"]) expect(usesShootDate(t)).toBe(true);
  });

  it("keeps different photos with the same name apart, and RAW+JPEG pairs together", () => {
    const files = [
      file("DCIM/100/IMG_0001.CR3", { kind: "raw" }),
      file("DCIM/100/IMG_0001.JPG", { kind: "photo" }),
      file("DCIM/101/IMG_0001.CR3", { kind: "raw", sidecars: ["/Volumes/CARD/DCIM/101/IMG_0001.xmp"] }),
      file("DCIM/101/img_0001.JPG", { kind: "photo" }),
      file("DCIM/102/IMG_0001.JPG", { kind: "photo", mtime: new Date(2026, 2, 8).getTime() }),
    ];
    const p = plan(files, street, { ...opts, folderTemplate: tpl, keepStructure: false }, "/Volumes/CARD");
    const rels = p.files.map((f) => f.rel.replace("Streetphoto/2026/03/", ""));
    expect(rels.slice(0, 4)).toEqual(["07/IMG_0001.CR3", "07/IMG_0001.JPG", "07/IMG_0001_1.CR3", "07/IMG_0001_1.xmp"]);
    expect(rels.at(-1)).toBe("08/IMG_0001.JPG");
    expect(new Set(rels.map((r) => r.toLowerCase())).size).toBe(rels.length);
    expect(p.reportRel).toBe("Streetphoto/2026/03");
  });
});

describe("date and number styles", () => {
  const f = file("IMG_0001.JPG", { kind: "photo", mtime: new Date(2026, 11, 19, 1, 30).getTime() }); // Sat 19 Dec, 01:30
  const at = (style: Partial<typeof DEFAULT_STYLE>, tpl = "{yyyy}/{mm}/{dd}") => renderFolder(tpl, { ...ctx, style: { ...DEFAULT_STYLE, ...style } }, f);

  it("writes months and days the chosen way", () => {
    expect(at({})).toBe("2026/12/19");
    expect(at({ month: "mmm" })).toBe("2026/Dec/19");
    expect(at({ month: "mmmm" })).toBe("2026/December/19");
    expect(at({ month: "mm mmmm", day: "dd ddd" })).toBe("2026/12 December/19 Sat");
    expect(at({ day: "date", date: "dd.mm.yyyy" })).toBe("2026/12/19.12.2026");
  });

  it("writes names in other languages, capitalised and without dots", () => {
    expect(at({ month: "mmmm", language: "nb" })).toBe("2026/Desember/19");
    expect(at({ month: "mmm", language: "nb" })).toBe("2026/Des/19");
    for (const l of LANGUAGES) {
      const names = Array.from({ length: 12 }, (_, m) => renderFolder("{mm}", { ...ctx, style: { ...DEFAULT_STYLE, month: "mmm", language: l.value } }, { ...f, mtime: new Date(2026, m, 5, 12).getTime() }));
      expect(new Set(names).size, l.label).toBe(12);
      for (const n of names) expect(n, l.label).toMatch(/^\p{Lu}\p{L}+$/u);
    }
  });

  it("keeps a date written in one name as numbers", () => {
    expect(at({ month: "mmmm", day: "dd ddd" }, "{yyyy}/{yyyy}-{mm}-{dd}")).toBe("2026/2026-12-19");
    expect(at({ month: "mmmm" }, "{mm} {yyyy}")).toBe("December 2026");
  });

  it("uses the full date format for shoot and ingest dates", () => {
    expect(at({ date: "yyyymmdd" }, "{shootdate}/{date}")).toBe("20261219/20261216");
    expect(at({}, "{shootdate:dd mmmm yyyy}")).toBe("19 December 2026");
  });

  it("puts photos from after midnight in the previous day's folder, but names them by the real date", () => {
    expect(at({ dayStart: 4 })).toBe("2026/12/18");
    expect(at({ dayStart: 4 }, "{shootdate:yyyy-mm-dd}")).toBe("2026-12-18");
    expect(at({ dayStart: 1 })).toBe("2026/12/19"); // 01:30 is past the start
    const newYear = { ...f, mtime: new Date(2027, 0, 1, 2).getTime() };
    expect(renderFolder("{yyyy}/{mm}/{dd}", { ...ctx, style: { ...DEFAULT_STYLE, dayStart: 4 } }, newYear)).toBe("2026/12/31");
    const p = plan([f], { ...ctx, style: { ...DEFAULT_STYLE, dayStart: 4, digits: 3 } }, { ...opts, folderTemplate: "{dd}", keepStructure: false, renameTemplate: "{shootdate}_{time}_{seq}" }, "/Volumes/CARD");
    expect(p.files[0].rel).toMatch(/^18\/2026-12-19_.*_001\.JPG$/);
  });
});
