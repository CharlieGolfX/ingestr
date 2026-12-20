// Writes latest.json, the file installed apps read to find a new version, from the
// repository's published releases (pre-releases included, drafts not).
// Usage: node scripts/update-feed.mjs owner/repo out.json      (GITHUB_TOKEN optional)
import { writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

/** update package per platform, by the end of its file name; each needs a .sig next to it */
const PACKAGES = [
  [".app.tar.gz", ["darwin-aarch64", "darwin-x86_64"]], // universal app
  ["-setup.exe", ["windows-x86_64"]],
  [".AppImage", ["linux-x86_64"]],
];

/** semver order: 0.1.0-alpha.2 < 0.1.0-alpha.10 < 0.1.0 */
export function compareVersions(a, b) {
  const split = (v) => {
    const [core, ...pre] = v.replace(/^v/, "").split("+")[0].split("-");
    return [core.split(".").map(Number), pre.length ? pre.join("-").split(".") : null];
  };
  const [ca, pa] = split(a), [cb, pb] = split(b);
  for (let i = 0; i < 3; i++) if (ca[i] !== cb[i]) return ca[i] - cb[i];
  if (!pa || !pb) return pa ? -1 : pb ? 1 : 0;
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    if (pa[i] === pb[i]) continue;
    if (pa[i] === undefined) return -1;
    if (pb[i] === undefined) return 1;
    const na = /^\d+$/.test(pa[i]), nb = /^\d+$/.test(pb[i]);
    if (na && nb) return pa[i] - pb[i];
    if (na !== nb) return na ? -1 : 1;
    return pa[i] < pb[i] ? -1 : 1;
  }
  return 0;
}

/** The newest release that has signed update packages, or null. readText fetches a .sig. */
export async function buildFeed(releases, readText) {
  const usable = releases
    .filter((r) => !r.draft && /^v\d+\.\d+\.\d+(-|\+|$)/.test(r.tag_name))
    .sort((a, b) => compareVersions(b.tag_name, a.tag_name));
  for (const r of usable) {
    const platforms = {};
    for (const [end, targets] of PACKAGES) {
      const file = r.assets.find((a) => a.name.endsWith(end));
      const sig = file && r.assets.find((a) => a.name === `${file.name}.sig`);
      if (!sig) continue;
      const signature = (await readText(sig)).trim();
      for (const t of targets) platforms[t] = { signature, url: file.browser_download_url };
    }
    if (Object.keys(platforms).length) return { version: r.tag_name.slice(1), notes: r.body ?? "", pub_date: r.published_at, platforms };
  }
  return null;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [repo, out] = process.argv.slice(2);
  const headers = process.env.GITHUB_TOKEN ? { authorization: `Bearer ${process.env.GITHUB_TOKEN}` } : {};
  const get = async (url, h = {}) => {
    const r = await fetch(url, { headers: { ...headers, ...h } });
    if (!r.ok) throw new Error(`${url}: ${r.status}`);
    return r;
  };
  const releases = await (await get(`https://api.github.com/repos/${repo}/releases?per_page=100`)).json();
  const feed = await buildFeed(releases, async (a) => (await get(a.url, { accept: "application/octet-stream" })).text());
  if (feed) {
    writeFileSync(out, JSON.stringify(feed, null, 2) + "\n");
    console.log(`latest.json: ${feed.version} (${Object.keys(feed.platforms).join(", ")})`);
  } else console.log("No published release has signed update packages yet; nothing written.");
}
