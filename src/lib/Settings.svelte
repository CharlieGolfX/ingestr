<script lang="ts">
  import { untrack } from "svelte";
  import { currentVersion, releases } from "./changelog";
  import { checkForUpdate, installUpdate, update } from "./updates.svelte";
  import Icon from "./Icon.svelte";
  import { api, type FileEntry } from "./api";
  import { DATE_FORMATS, display } from "./display.svelte";
  import { bytes, dateTime } from "./format";
  import Help from "./Help.svelte";
  import { BY_DATE, DATE_PATTERNS, DEFAULT_STYLE, formatDate, LANGUAGES, renderFolder, type NameStyle } from "./template";
  import { askUser, forgetRatings, settings, toast, ui } from "./store.svelte";

  type Tab = "general" | "names" | "cards" | "after" | "tools";
  let tab = $state<Tab>("general");
  const TABS: { k: Tab; label: string; icon: string }[] = [
    { k: "general", label: "General", icon: "gear" },
    { k: "names", label: "Folders & names", icon: "folder" },
    { k: "cards", label: "Cards & automation", icon: "card" },
    { k: "after", label: "After ingest", icon: "bolt" },
    { k: "tools", label: "Tools & data", icon: "shield" },
  ];

  // A fixed sample moment so the preview is easy to read in every format.
  const sample = new Date(2026, 11, 31, 14, 5).getTime();

  // ---- folder and file names
  const style = $derived(settings.nameStyle);
  const written = (pattern: string) => formatDate(new Date(sample), pattern, style.language);
  const MONTHS: NameStyle["month"][] = ["mm", "mmm", "mmmm", "mm mmmm"];
  const DAYS: NameStyle["day"][] = ["dd", "dd ddd", "date"];
  const namedMonth = $derived(style.month === "mmm" || style.month === "mmmm");
  const usesWords = $derived(style.month !== "mm" || style.day === "dd ddd" || /mmm|ddd/.test(style.date));
  const sampleFolder = $derived(
    renderFolder(BY_DATE, { project: "", card: "", camera: "", now: new Date(sample), style: { ...style, dayStart: 0 } }, { mtime: sample, name: "IMG_0001.JPG", ext: "jpg", kind: "photo" } as FileEntry).replaceAll("/", " / "),
  );
  const isDefault = $derived(JSON.stringify({ ...DEFAULT_STYLE, ...style }) === JSON.stringify(DEFAULT_STYLE));

  function close() {
    ui.showSettings = false;
  }

  // ---- preview cache
  const CACHE_LIMITS = [500_000_000, 1_000_000_000, 2_000_000_000, 5_000_000_000, 10_000_000_000, 20_000_000_000];
  let cacheUse = $state<{ thumbs: number; proxies: number; files: number } | null>(null);
  async function loadCache() {
    cacheUse = await api.cacheUsage().catch(() => null);
  }
  $effect(() => {
    if (tab === "tools") loadCache();
  });
  async function setLimit(n: number) {
    settings.cacheLimit = n;
    await api.setCacheLimit(n);
    setTimeout(loadCache, 500);
  }
  async function clearCache() {
    const freed = await api.clearCache();
    toast(`Cleared ${bytes(freed)} of cached previews`, "ok");
    loadCache();
  }

  // ---- updates
  $effect(() => {
    if (ui.checkUpdates) {
      tab = "general";
      ui.checkUpdates = 0;
      untrack(() => checkForUpdate());
    }
  });

  // ---- ffmpeg
  async function chooseFfmpeg() {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const p = await open({ multiple: false, directory: false, title: "Choose the ffmpeg program" });
    if (typeof p !== "string") return;
    try {
      ui.tools = await api.setFfmpeg(p);
      settings.ffmpegPath = p;
      toast("Using this ffmpeg from now on", "ok");
    } catch (e) {
      toast(String(e), "error", 8000);
    }
  }
  async function autoFfmpeg() {
    ui.tools = await api.setFfmpeg(null);
    settings.ffmpegPath = "";
  }

  async function clearHistory() {
    if (!(await askUser("Forget which files have been ingested? Every file will show as new again, and no card will show as safe to format until it's ingested again.", { ok: "Clear History", warning: true }))) return;
    await api.clearHistory();
    toast("Ingest history cleared", "ok");
  }

  // ---- leftover partial files on destinations
  let partials = $state<{ path: string; size: number }[] | null>(null);
  let searching = $state(false);
  const partialBytes = $derived((partials ?? []).reduce((a, p) => a + p.size, 0));

  async function findPartials() {
    const roots = settings.destinations.map((d) => d.path);
    if (!roots.length) {
      toast("Add a destination first", "error");
      return;
    }
    searching = true;
    try {
      partials = await api.findPartials(roots);
    } catch (e) {
      toast(String(e), "error", 7000);
    } finally {
      searching = false;
    }
  }

  async function removePartials() {
    if (!partials?.length) return;
    if (!(await askUser(`Delete ${partials.length} unfinished file(s) (${bytes(partialBytes)})? They are incomplete copies and can't be used.`, { ok: "Delete", warning: true }))) return;
    try {
      const n = await api.removePartials(partials.map((p) => p.path));
      toast(`Removed ${n} unfinished file${n === 1 ? "" : "s"}`, "ok");
      partials = null;
    } catch (e) {
      toast(String(e), "error", 7000);
    }
  }

  async function chooseApp() {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const mac = ui.tools.platform === "macos";
    const p = await open({
      multiple: false,
      directory: false,
      title: "Choose the app to open the ingest folder with",
      defaultPath: mac ? "/Applications" : undefined,
      filters: mac ? [{ name: "Applications", extensions: ["app"] }] : ui.tools.platform === "windows" ? [{ name: "Programs", extensions: ["exe"] }] : undefined,
    });
    if (typeof p === "string") settings.afterOpenWith = p;
  }
  const appName = $derived(settings.afterOpenWith.split(/[\\/]/).filter(Boolean).pop()?.replace(/\.app$/, "") ?? "");

  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.stopPropagation();
      close();
    }
  }
</script>

<svelte:window onkeydown={onKey} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="scrim" onclick={close}>
  <div class="modal" onclick={(e) => e.stopPropagation()} role="dialog" tabindex="-1" aria-modal="true" aria-label="Settings">
    <nav>
      <h2>Settings</h2>
      {#each TABS as t (t.k)}
        <button class:on={tab === t.k} onclick={() => (tab = t.k)}><Icon name={t.icon} size={14} /> {t.label}</button>
      {/each}
    </nav>

    <div class="body">
      {#if tab === "general"}
        <section>
          <h3>Appearance</h3>
          <div class="seg full" role="radiogroup" aria-label="Appearance">
            {#each [["system", "Match system"], ["light", "Light"], ["dark", "Dark"]] as [v, label] (v)}
              <button role="radio" aria-checked={display.theme === v} class:on={display.theme === v} onclick={() => (display.theme = v as typeof display.theme)}>{label}</button>
            {/each}
          </div>
        </section>
        <section>
          <h3>Updates</h3>
          {#if !ui.tools.updates}
            <p class="note">This build of Ingestr doesn't update itself.</p>
          {:else}
            <label class="toggle">
              <button class="switch" role="switch" aria-checked={settings.updateCheck} class:on={settings.updateCheck} onclick={() => (settings.updateCheck = !settings.updateCheck)} aria-label="Check for updates automatically"></button>
              <span>Check for updates automatically</span>
            </label>
            <div class="row">
              <button class="btn" onclick={() => checkForUpdate()} disabled={!!update.busy}>{update.busy === "checking" ? "Checking…" : "Check now"}</button>
              {#if update.version}
                <button class="btn primary" onclick={installUpdate} disabled={!!update.busy}>{update.busy === "installing" ? "Installing…" : `Install ${update.version} and restart`}</button>
              {:else if update.checked}
                <span class="note">Ingestr {update.current} is up to date.</span>
              {/if}
            </div>
            {#if update.version && update.notes}<p class="note notes">{update.notes}</p>{/if}
            <p class="note">Looks for new versions on GitHub at startup and once a day. Nothing is installed until you choose to.</p>
          {/if}
          {#if update.error}<p class="note bad">{update.error}</p>{/if}
          <p class="note">Version {currentVersion}. <button class="btn ghost" onclick={() => (ui.whatsNew = releases.filter((r) => r.version === currentVersion))}>New in this version</button></p>
        </section>
        <section>
          <h3>Date & time</h3>
          <div class="field two">
            <label>
              Date format
              <select bind:value={display.date}>
                {#each DATE_FORMATS as f (f.value)}<option value={f.value}>{f.label}</option>{/each}
              </select>
            </label>
            <label>
              Time format
              <select bind:value={display.time}>
                <option value="24">24-hour (14:05)</option>
                <option value="12">12-hour (2:05 PM)</option>
              </select>
            </label>
          </div>
          <p class="example">Example: <b>{dateTime(sample)}</b></p>
          <p class="note">How dates are shown in the app. Dates in folder and file names are set under Folders & names.</p>
        </section>
        <section>
          <h3>Sizes</h3>
          <div class="seg full">
            <button class:on={display.units === "si"} onclick={() => (display.units = "si")}>Decimal (GB)</button>
            <button class:on={display.units === "iec"} onclick={() => (display.units = "iec")}>Binary (GiB)</button>
          </div>
          <p class="note">A 64 GB card shows as {bytes(64e9)}. Decimal matches what card makers and macOS Finder show.</p>
        </section>
        <section>
          <h3>Ratings</h3>
          <label class="toggle">
            <button class="switch" role="switch" aria-checked={settings.writeRatingsXmp} class:on={settings.writeRatingsXmp} onclick={() => (settings.writeRatingsXmp = !settings.writeRatingsXmp)} aria-label="Write XMP"></button>
            <span>Save star ratings and picks with RAW files as XMP sidecars</span>
          </label>
          <p class="note">
            Rate with 0–5 and flag with P (pick), X (reject) and U (clear) while browsing. Ratings set in the camera show up too (marked ◉) and are kept: photos and videos are copied byte for byte with the rating inside them,
            and RAW files also get it in their XMP, which Lightroom, Bridge and Capture One read. An XMP that came from the card keeps everything else it holds; only the rating and label are updated.
            Rejects are saved as rating −1, picks as the label "Pick". Videos you rate here get an XMP sidecar too.
          </p>
          <div class="row">
            <span class="note">Ratings you give are remembered for the same files when a card is inserted again.</span>
            <button class="btn" onclick={async () => (await askUser("Forget every rating and pick given in Ingestr? Ratings set in the camera stay.", { ok: "Forget" })) && forgetRatings()}>Forget ratings</button>
          </div>
        </section>
        <section>
          <h3>Notifications</h3>
          <label class="toggle">
            <button class="switch" role="switch" aria-checked={settings.notifyOnFinish} class:on={settings.notifyOnFinish} onclick={() => (settings.notifyOnFinish = !settings.notifyOnFinish)} aria-label="Notify"></button>
            <span>Notify me when an ingest finishes or fails</span>
          </label>
        </section>
      {:else if tab === "names"}
        <section>
          <h3>Dates in folders</h3>
          <div class="field two">
            <div class="col">
              <span class="t">Month folders <Help about="Month folders">How the month is written when it has its own folder, for example in Year / month / day.</Help></span>
              <select bind:value={style.month} aria-label="Month folders">
                {#each MONTHS as m (m)}<option value={m}>{written(m)}</option>{/each}
              </select>
            </div>
            <div class="col">
              <span class="t">Day folders <Help about="Day folders">How the day is written when it has its own folder: just the number, with the weekday, or the whole date.</Help></span>
              <select bind:value={style.day} aria-label="Day folders">
                {#each DAYS as d (d)}<option value={d}>{written(d === "date" ? style.date : d)}</option>{/each}
              </select>
            </div>
          </div>
          <div class="field two">
            <div class="col">
              <span class="t">Full date <Help about="Full date">Used for One folder per day, Project / card, and wherever a name contains the shoot date or ingest date.</Help></span>
              <select bind:value={style.date} aria-label="Full date">
                {#each DATE_PATTERNS as p (p)}<option value={p}>{written(p)}</option>{/each}
              </select>
            </div>
            <div class="col">
              <span class="t">Language <Help about="Language">The language of month and weekday names in folder and file names.</Help></span>
              <select bind:value={style.language} disabled={!usesWords} aria-label="Language">
                {#each LANGUAGES as l (l.value)}<option value={l.value}>{l.label}</option>{/each}
              </select>
            </div>
          </div>
          <p class="example">Year / month / day: <b>{sampleFolder}</b></p>
          {#if namedMonth}<p class="note">Month names sort alphabetically, so {written(style.month)} won't come last in the year. Choose {written("mm mmmm")} to keep the months in order.</p>{/if}
          <p class="note">Applies to new ingests. Folders you already have aren't renamed, so a month you've started can end up in two folders.</p>
        </section>
        <section>
          <h3>Late nights</h3>
          <div class="field">
            <span class="t">A new day starts at <Help about="A new day starts at">Photos taken after midnight but before this time go in the previous day's folder, so one evening stays together. The photos and their dates aren't changed.</Help></span>
            <select bind:value={style.dayStart} aria-label="A new day starts at">
              {#each [0, 2, 3, 4, 5, 6] as h (h)}<option value={h}>{h ? (display.time === "12" ? `${h}:00 AM` : `0${h}:00`) : "Midnight"}</option>{/each}
            </select>
          </div>
        </section>
        <section>
          <h3>File names</h3>
          <div class="field">
            <span class="t">Digits in numbers <Help about="Digits in numbers">How long the number is when file names contain one, such as Project + number.</Help></span>
            <select bind:value={style.digits} aria-label="Digits in numbers">
              {#each [3, 4, 5, 6] as n (n)}<option value={n}>{"1".padStart(n, "0")}</option>{/each}
            </select>
          </div>
          {#if !isDefault}<button class="btn ghost reset" onclick={() => (settings.nameStyle = { ...DEFAULT_STYLE })}>Reset to defaults</button>{/if}
        </section>
      {:else if tab === "cards"}
        <section>
          <h3>When a card is inserted</h3>
          <label class="toggle">
            <button class="switch" role="switch" aria-checked={settings.autoOpenCards} class:on={settings.autoOpenCards} onclick={() => (settings.autoOpenCards = !settings.autoOpenCards)} aria-label="Open"></button>
            <span>Open the card automatically</span>
          </label>
          <label class="toggle">
            <button class="switch" role="switch" aria-checked={settings.selectNewOnOpen} class:on={settings.selectNewOnOpen} onclick={() => (settings.selectNewOnOpen = !settings.selectNewOnOpen)} aria-label="Select new"></button>
            <span>Pre-select files that have not been ingested before</span>
          </label>
          <label class="toggle">
            <button class="switch" role="switch" aria-checked={settings.autoIngest} class:on={settings.autoIngest} onclick={() => (settings.autoIngest = !settings.autoIngest)} aria-label="Auto"></button>
            <span><b>Auto-ingest</b> new files to the enabled destinations</span>
          </label>
          <label class="toggle">
            <button class="switch" role="switch" aria-checked={settings.autoEject} class:on={settings.autoEject} onclick={() => (settings.autoEject = !settings.autoEject)} aria-label="Eject"></button>
            <span>Eject the card after a successful ingest</span>
          </label>
          <p class="note">These apply to recognised camera cards. Other drives and folders are browsed folder by folder and never ingested automatically.</p>
        </section>
        <section>
          <h3>Safe to format</h3>
          <div class="row">
            <label class="inline">
              A card is safe to format when every file has
              <select bind:value={settings.safeCopies}>
                {#each [1, 2, 3, 4] as n (n)}<option value={n}>{n}</option>{/each}
              </select>
              verified {settings.safeCopies === 1 ? "copy" : "copies"}
            </label>
          </div>
          <p class="note">
            Counts copies checked against the card by checksum, on different drives or folders, that are still in place. A copy on a drive that isn't connected still counts; one that was deleted or changed doesn't.
            Ejecting a card that isn't safe asks first. Ingests made before this version count as verified.
          </p>
        </section>
      {:else if tab === "after"}
        <section>
          <h3>Hand-off</h3>
          <p class="note">Runs when an ingest finishes without errors. "Ingest folder" is the folder this ingest created on the first destination.</p>
          <label class="toggle">
            <button class="switch" role="switch" aria-checked={settings.afterReveal} class:on={settings.afterReveal} onclick={() => (settings.afterReveal = !settings.afterReveal)} aria-label="Reveal"></button>
            <span>Show the ingest folder in {ui.tools.platform === "macos" ? "Finder" : ui.tools.platform === "windows" ? "Explorer" : "the file manager"}</span>
          </label>
          <div class="app-row">
            <span>Open the ingest folder with</span>
            {#if settings.afterOpenWith}
              <code title={settings.afterOpenWith}>{appName}</code>
              <button class="btn ghost" onclick={() => (settings.afterOpenWith = "")}>Clear</button>
            {:else}
              <button class="btn" onclick={chooseApp}>Choose app…</button>
            {/if}
          </div>
          <label class="field">
            Run a command
            <input type="text" class="mono" bind:value={settings.afterScript} placeholder={ui.tools.platform === "windows" ? "e.g. C:\\tools\\backup.bat" : "e.g. ~/bin/notify-team.sh"} spellcheck="false" />
          </label>
          <p class="note">Runs in the ingest folder with <code>INGESTR_FOLDER</code>, <code>INGESTR_FOLDERS</code> (every destination), <code>INGESTR_REPORTS</code>, <code>INGESTR_LABEL</code> and <code>INGESTR_FILES</code> set. Ingestr doesn't wait for it to finish.</p>
        </section>
        <section>
          <h3>Proxies</h3>
          <label class="toggle">
            <button class="switch" role="switch" aria-checked={settings.proxies} class:on={settings.proxies} onclick={() => (settings.proxies = !settings.proxies)} aria-label="Proxies"></button>
            <span>Make edit proxies of the video after each ingest</span>
          </label>
          {#if settings.proxies}
            <div class="seg full">
              <button class:on={settings.proxyFormat === "h264"} onclick={() => (settings.proxyFormat = "h264")}>H.264 MP4 (small)</button>
              <button class:on={settings.proxyFormat === "prores"} onclick={() => (settings.proxyFormat = "prores")}>ProRes Proxy MOV (smooth editing)</button>
            </div>
          {/if}
          <p class="note">
            Proxies are 1080p, keep the timecode and audio, and go into a <code>Proxies</code> folder inside the ingest folder on the first destination, mirroring the clips' folders. They're made one clip at a time after the copy is verified.
            {#if !ui.tools.ffmpeg}<b class="bad">Needs ffmpeg, which wasn't found.</b>{/if}
          </p>
        </section>
      {:else}
        <section>
          <h3>Helper tools</h3>
          <div class="kv">
            <span>ffmpeg</span>
            <span class={ui.tools.ffmpeg ? "ok" : "bad"}>{ui.tools.ffmpeg ?? "not found: video thumbnails and MXF/MTS playback are limited"}</span>
          </div>
          <div class="kv">
            <span>ffprobe</span>
            <span class={ui.tools.ffprobe ? "ok" : "bad"}>{ui.tools.ffprobe ?? "not found"}</span>
          </div>
          <div class="kv"><span>Platform</span><span>{ui.tools.platform}</span></div>
          <div class="row">
            <button class="btn" onclick={chooseFfmpeg}>Choose ffmpeg…</button>
            {#if settings.ffmpegPath}<button class="btn ghost" onclick={autoFfmpeg}>Find automatically</button>{/if}
          </div>
          <p class="note">
            ffmpeg makes video thumbnails, plays formats the system can't (MXF, MTS, ProRes RAW on some systems) and makes proxies.
            {#if ui.tools.platform === "macos"}Install it with Homebrew (<code>brew install ffmpeg</code>) or{:else if ui.tools.platform === "windows"}Install it with <code>winget install ffmpeg</code> or{:else}Install it from your package manager or{/if}
            choose any ffmpeg program here; ffprobe is used from the same folder.
          </p>
        </section>
        <section>
          <h3>Verify a backup</h3>
          <p class="note">Re-read a copy and check it against its MHL or CSV report, for example before wiping a card or months after a shoot.</p>
          <button class="btn" onclick={() => ((ui.showSettings = false), (ui.verify = { open: true, path: "" }))}><Icon name="shield" size={13} /> Verify backup…</button>
        </section>
        <section>
          <h3>Unfinished files</h3>
          <p class="note">An ingest that was interrupted can leave hidden <code>.name.ingestrpart</code> files on a destination. They are incomplete and safe to delete.</p>
          <div class="row">
            <button class="btn" onclick={findPartials} disabled={searching}><Icon name="search" size={13} /> {searching ? "Searching…" : "Find on destinations"}</button>
            {#if partials}
              {#if partials.length}
                <span class="found">{partials.length} found · {bytes(partialBytes)}</span>
                <button class="btn" onclick={removePartials}><Icon name="trash" size={13} /> Remove</button>
              {:else}
                <span class="found ok">None found</span>
              {/if}
            {/if}
          </div>
        </section>
        <section>
          <h3>Preview cache</h3>
          <p class="note">
            Thumbnails and playback copies of formats the viewer can't play directly. They're made again when needed; the least recently used are removed when the cache is full.
            {#if cacheUse}<br />Now using <b>{bytes(cacheUse.thumbs + cacheUse.proxies)}</b> ({bytes(cacheUse.thumbs)} thumbnails, {bytes(cacheUse.proxies)} playback copies).{/if}
          </p>
          <div class="row">
            <label class="inline">
              Keep at most
              <select value={settings.cacheLimit} onchange={(e) => setLimit(Number(e.currentTarget.value))}>
                {#each CACHE_LIMITS as n (n)}<option value={n}>{bytes(n)}</option>{/each}
              </select>
            </label>
            <button class="btn" onclick={clearCache}><Icon name="trash" size={13} /> Clear previews</button>
          </div>
        </section>
        <section>
          <h3>Ingest history</h3>
          <p class="note">Ingestr remembers every file it has copied (name, size and date) so they can be marked as already ingested next time.</p>
          <button class="btn" onclick={clearHistory}><Icon name="trash" size={13} /> Clear ingest history</button>
        </section>
      {/if}
    </div>

    <footer>
      <button class="btn primary" onclick={close}>Done</button>
    </footer>
  </div>
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    background: var(--scrim);
    display: grid;
    place-items: center;
    z-index: 90;
  }
  .modal {
    width: 680px;
    max-width: calc(100vw - 40px);
    height: 460px;
    max-height: calc(100vh - 40px);
    display: grid;
    grid-template-columns: 190px 1fr;
    grid-template-rows: 1fr auto;
    background: var(--panel);
    border: 1px solid var(--line-2);
    border-radius: 12px;
    box-shadow: 0 30px 80px var(--shadow);
    overflow: hidden;
  }
  nav {
    grid-row: 1 / 3;
    background: var(--bg);
    border-right: 1px solid var(--line);
    padding: 18px 10px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  nav h2 {
    margin: 0 8px 12px;
    font-size: 16px;
  }
  nav button {
    display: flex;
    align-items: center;
    gap: 8px;
    text-align: left;
    padding: 7px 8px;
    border-radius: 6px;
    color: var(--text-2);
    font-size: 12.5px;
  }
  nav button:hover {
    background: var(--panel-2);
  }
  nav button.on {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .body {
    overflow-y: auto;
    padding: 18px 22px 8px;
  }
  section + section {
    margin-top: 18px;
    padding-top: 14px;
    border-top: 1px solid var(--line);
  }
  h3 {
    margin: 0 0 10px;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
  }
  .field.two {
    display: flex;
    flex-direction: row;
    gap: 10px;
  }
  .field.two label {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 11.5px;
    color: var(--text-2);
  }
  .t {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .col {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  select:disabled {
    opacity: 0.5;
  }
  .reset {
    margin-top: 10px;
  }
  .seg.full {
    display: flex;
  }
  .seg.full button {
    flex: 1;
  }
  .toggle {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    margin: 9px 0;
    color: var(--text-2);
    font-size: 12.5px;
  }
  .toggle .switch {
    margin-top: 1px;
    flex: none;
  }
  .toggle b {
    color: var(--text);
    font-weight: 600;
  }
  .example {
    margin: 10px 0 4px;
    font-size: 12px;
    color: var(--text-2);
  }
  .example b {
    color: var(--accent);
    font-weight: 600;
  }
  .note {
    font-size: 11.5px;
    color: var(--muted);
    line-height: 1.45;
    margin: 8px 0;
  }
  .note code {
    font-size: 11px;
    color: var(--text-2);
  }
  .kv {
    display: grid;
    grid-template-columns: 80px 1fr;
    gap: 10px;
    font-size: 12px;
    padding: 6px 0;
    border-top: 1px solid var(--line);
  }
  .kv span:last-child {
    word-break: break-all;
    user-select: text;
  }
  .ok {
    color: var(--ok);
  }
  .bad {
    color: var(--err);
  }
  .inline {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
    color: var(--text-2);
  }
  .app-row {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 10px 0;
    font-size: 12.5px;
    color: var(--text-2);
  }
  .app-row code {
    color: var(--accent);
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 11.5px;
    color: var(--text-2);
    margin-top: 6px;
  }
  .mono {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 12px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .found {
    font-size: 12px;
    color: var(--text-2);
  }
  footer {
    display: flex;
    justify-content: flex-end;
    padding: 12px 22px 16px;
    border-top: 1px solid var(--line);
  }
  .notes {
    white-space: pre-line;
    max-height: 120px;
    overflow: auto;
  }
</style>
