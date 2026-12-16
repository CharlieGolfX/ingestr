import { beforeEach, describe, expect, it, vi } from "vitest";
import type { FileEntry, IngestRequest, ScanResult, Volume } from "./api";

// Backend stand-in: scans answer after a delay so two cards really overlap.
const started: IngestRequest[] = [];
vi.mock("./api", async (orig) => {
  const real = await orig<typeof import("./api")>();
  return {
    ...real,
    api: {
      ...real.api,
      scan: (path: string): Promise<ScanResult> =>
        new Promise((res) =>
          setTimeout(
            () => res({ root: path, rel: "", recursive: true, files: [file(path, "C0001.MP4"), file(path, "C0002.MP4", true)], folders: [], millis: 0 }),
            path.endsWith("A") ? 30 : 5,
          ),
        ),
      startIngest: async (r: IngestRequest) => void started.push(r),
      pathInfo: async () => ({ exists: true, total: 1e12, free: 1e12, fs: "apfs", network: false, writable: true }),
    },
  };
});

function file(root: string, name: string, ingested = false): FileEntry {
  return { path: `${root}/${name}`, rel: name, name, ext: "mp4", size: 10, mtime: 0, kind: "video", ingested, copies: ingested ? 1 : 0, sidecars: [], sidecar_bytes: 0, pair: null };
}

const vol = (name: string): Volume => ({ id: `/Volumes/${name}`, name, mount: `/Volumes/${name}`, total: 1, free: 1, fs: "exfat", kind: "camera", hint: null, ejectable: true });

describe("several cards at once", () => {
  beforeEach(() => void (started.length = 0));

  it("ingests each card's own new files, even when started together", async () => {
    const { ingestNew, settings, ui } = await import("./store.svelte");
    settings.destinations = [{ id: "d", path: "/Volumes/NAS", label: "NAS", enabled: true }];
    settings.project = "";
    const [a, b] = [vol("CARD_A"), vol("CARD_B")];
    ui.volumes = [a, b];
    ui.source = "/somewhere/else"; // what's on screen must not matter

    await Promise.all([ingestNew(a, { auto: true }), ingestNew(b, { auto: true })]);

    expect(started).toHaveLength(2);
    for (const [v, r] of [[a, started.find((r) => r.source_root === a.mount)!], [b, started.find((r) => r.source_root === b.mount)!]] as const) {
      expect(r.label).toBe(v.name);
      expect(r.files.map((f) => f.src)).toEqual([`${v.mount}/C0001.MP4`]); // C0002 was ingested before
    }
    expect(ui.jobs.map((j) => j.sourceRoot).sort()).toEqual([a.mount, b.mount]);
    expect(ui.source).toBe("/somewhere/else");
  });
});
