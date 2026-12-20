import { expect, it } from "vitest";
// @ts-expect-error plain JavaScript build script
import { buildFeed, compareVersions } from "../../scripts/update-feed.mjs";

const rel = (tag: string, extra = {}, signed = true) => ({
  tag_name: tag, draft: false, body: "notes", published_at: "2026-12-20T00:00:00Z",
  assets: ["Ingestr.app.tar.gz", ...(signed ? ["Ingestr.app.tar.gz.sig"] : []), "Ingestr.dmg"].map((name) => ({ name, browser_download_url: `https://x/${tag}/${name}` })),
  ...extra,
});

it("orders alphas before the finished version", () => {
  const v = ["v0.1.0", "v0.1.0-alpha.10", "v0.2.0-alpha.1", "v0.1.0-alpha.2", "v0.1.0-beta.1"];
  expect(v.sort(compareVersions)).toEqual(["v0.1.0-alpha.2", "v0.1.0-alpha.10", "v0.1.0-beta.1", "v0.1.0", "v0.2.0-alpha.1"]);
});
it("offers the newest published, signed release to both Mac types", async () => {
  const f = await buildFeed([rel("v0.1.0-alpha.2"), rel("v0.1.0-alpha.3"), rel("v0.9.0", { draft: true }), rel("v0.8.0", {}, false)], async () => "SIG\n");
  expect(f.version).toBe("0.1.0-alpha.3");
  expect(f.platforms["darwin-aarch64"]).toEqual({ signature: "SIG", url: "https://x/v0.1.0-alpha.3/Ingestr.app.tar.gz" });
  expect(Object.keys(f.platforms)).toEqual(["darwin-aarch64", "darwin-x86_64"]);
  expect(await buildFeed([rel("v0.1.0-alpha.1", {}, false)], async () => "")).toBeNull();
});
