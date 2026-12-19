<script lang="ts">
  import { tick } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import { api } from "./api";
  import { bytes, middleTruncate } from "./format";
  import { FOLDER_TOKENS, NAME_TOKENS, splitLevels, withDateFolders } from "./template";
  import {
    addDestination,
    addShootType,
    currentShootType,
    deleteShootType,
    ensureShotDates,
    layout,
    needsShotDates,
    applyPreset,
    askUser,
    deletePreset,
    presetMatches,
    ratingOf,
    savePreset,
    updatePreset,
    buildPlan,
    counts,
    currentScan,
    enabledDestinations,
    matchesFilter,
    refreshDestInfo,
    removeDestination,
    selectedFiles,
    selection,
    settings,
    startIngest,
    toast,
    ui,
  } from "./store.svelte";

  const sel = $derived(selectedFiles());
  const c = $derived(counts(sel));
  const scan = $derived(currentScan());
  const dests = $derived(enabledDestinations());
  const example = $derived.by(() => {
    if (!sel.length) return "";
    const p = buildPlan([sel[0]]);
    return p.files[0]?.rel ?? "";
  });
  // the example shows the real shoot date of the first selected photo
  $effect(() => {
    if (sel.length && needsShotDates()) ensureShotDates([sel[0]]).catch(() => {});
  });

  // ---- shoot types and folder levels
  const shoot = $derived(currentShootType());
  const levels = $derived(splitLevels(layout().folderTemplate));
  const tokens = $derived(FOLDER_TOKENS.filter((t) => t !== "{shoot}" || shoot));
  let levelInputs = $state<(HTMLInputElement | undefined)[]>([]);
  let level = $state(-1); // last edited level; tokens go there
  let shootForm = $state<"" | "new" | "rename">("");
  let shootName = $state("");

  function setLevels(l: string[]) {
    layout().folderTemplate = l.join("/");
  }
  function focusLevel(i: number, caret?: number) {
    level = i;
    tick().then(() => {
      levelInputs[i]?.focus();
      if (caret !== undefined) levelInputs[i]?.setSelectionRange(caret, caret);
    });
  }
  function addLevel(after: number) {
    setLevels([...levels.slice(0, after + 1), "", ...levels.slice(after + 1)]);
    focusLevel(after + 1);
  }
  function removeLevel(i: number) {
    setLevels(levels.filter((_, k) => k !== i));
    level = -1;
  }
  function insertFolderToken(tok: string) {
    const i = level >= 0 && level < levels.length ? level : levels.length - 1;
    const v = levels[i];
    const pos = Math.min(levelInputs[i]?.selectionStart ?? v.length, v.length);
    const ins = pos > 0 && !/[_\-. ]$/.test(v.slice(0, pos)) ? "_" + tok : tok;
    setLevels(levels.map((x, k) => (k === i ? v.slice(0, pos) + ins + v.slice(pos) : x)));
    focusLevel(i, pos + ins.length);
  }
  function byShootDate() {
    const l = layout();
    l.folderTemplate = withDateFolders(l.folderTemplate, !!shoot);
    l.keepStructure = false;
    level = -1;
  }
  function openShootForm(how: "new" | "rename") {
    shootName = how === "rename" ? (shoot?.name ?? "") : "";
    shootForm = how;
  }
  function saveShoot() {
    const name = shootName.trim();
    if (!name) return;
    if (settings.shootTypes.some((t) => t.name.toLowerCase() === name.toLowerCase() && !(shootForm === "rename" && t.id === shoot?.id))) {
      toast(`There is already a shoot type called ${name}`, "error");
      return;
    }
    if (shootForm === "rename" && shoot) shoot.name = name;
    else addShootType(name);
    shootForm = "";
    level = -1;
  }
  async function removeShoot() {
    if (shoot && (await askUser(`Delete the shoot type "${shoot.name}"? Photos already ingested stay where they are.`, { ok: "Delete" }))) deleteShootType(shoot.id);
  }

  const problems = $derived.by(() => {
    const out: string[] = [];
    for (const d of dests) {
      const info = ui.destInfo[d.path];
      if (!info) continue;
      if (!info.exists) out.push(`${d.label} is not connected`);
      else if (!info.writable) out.push(`${d.label} is read-only`);
    }
    return out;
  });

  // Space is only a hint here: files already at the destination are skipped, so the engine
  // makes the final call (it also counts other running ingests) when the ingest starts.
  const spaceWarnings = $derived.by(() => {
    const out: string[] = [];
    for (const d of dests) {
      const info = ui.destInfo[d.path];
      if (info?.exists && info.writable && info.free < c.size) out.push(`${d.label} may need ${bytes(c.size - info.free)} more space`);
    }
    return out;
  });

  const canIngest = $derived(sel.length > 0 && dests.length > 0 && problems.length === 0);
  const running = $derived(ui.jobs.filter((j) => j.status === "running").length);

  let serverUrl = $state("");
  let showServer = $state(false);
  let nameInput = $state<HTMLInputElement | undefined>();

  async function pickDest() {
    const p = await open({ directory: true, multiple: false, title: "Choose a destination folder" });
    if (typeof p === "string") addDestination(p);
  }

  async function connect() {
    try {
      await api.connectServer(serverUrl.trim());
      toast("Connecting… the share appears under Network once mounted", "info");
      showServer = false;
    } catch (e) {
      toast(String(e), "error");
    }
  }

  function insertNameToken(input: HTMLInputElement | undefined, tok: string) {
    const v = settings.renameTemplate;
    const pos = input?.selectionStart ?? v.length;
    const ins = pos > 0 && !/[_\- ]$/.test(v.slice(0, pos)) ? "_" + tok : tok;
    settings.renameTemplate = v.slice(0, pos) + ins + v.slice(pos);
    queueMicrotask(() => {
      input?.focus();
      input?.setSelectionRange(pos + ins.length, pos + ins.length);
    });
  }

  function selectNew() {
    if (!scan) return;
    selection.clear();
    for (const f of scan.files) if (!f.ingested && matchesFilter(f, "media")) selection.add(f.path);
  }
  function selectAllMedia() {
    if (!scan) return;
    for (const f of scan.files) if (matchesFilter(f, "media")) selection.add(f.path);
  }
  // exactly one file selected: offer to look up its copies
  const one = $derived.by(() => {
    if (selection.size !== 1) return null;
    const [p] = selection;
    return currentScan()?.files.find((f) => f.path === p) ?? null;
  });

  function selectPicks() {
    if (!scan) return;
    selection.clear();
    for (const f of scan.files) if (ratingOf(f.path).flag === "pick") selection.add(f.path);
    if (!selection.size) toast("No picks here yet. Press P on a file to pick it.", "info");
  }

  // ---- presets
  const active = $derived(settings.presets.find((p) => p.id === settings.activePreset) ?? null);
  const modified = $derived(active ? !presetMatches(active) : false);
  let naming = $state(false);
  let presetName = $state("");

  function onPresetChange(e: Event) {
    const id = (e.currentTarget as HTMLSelectElement).value;
    if (id) applyPreset(id);
    else settings.activePreset = null;
  }

  function confirmSave() {
    if (!presetName.trim()) return;
    savePreset(presetName);
    toast(`Saved preset "${presetName.trim()}"`, "ok");
    presetName = "";
    naming = false;
  }

  async function removeActive() {
    if (active && (await askUser(`Delete the preset "${active.name}"? Your current settings stay as they are.`, { ok: "Delete" }))) deletePreset(active.id);
  }

  function selectEverything() {
    if (!scan) return;
    for (const f of scan.files) selection.add(f.path);
  }
</script>

<aside class="inspector">
  <div class="titlebar drag" data-tauri-drag-region>
    <button class="btn ghost icon nodrag" title="Settings" onclick={() => (ui.showSettings = !ui.showSettings)}><Icon name="gear" size={15} /></button>
  </div>

  <div class="scroll">
    <!-- presets -->
    <section class="presets">
      <h3>Preset {#if modified}<small class="mod" title="Settings differ from the saved preset">modified</small>{/if}</h3>
      {#if naming}
        <form class="preset-row" onsubmit={(e) => (e.preventDefault(), confirmSave())}>
          <!-- svelte-ignore a11y_autofocus -->
          <input type="text" bind:value={presetName} placeholder="Name, e.g. Wedding" spellcheck="false" autofocus />
          <button class="btn primary" type="submit" disabled={!presetName.trim()}>Save</button>
          <button class="btn ghost" type="button" onclick={() => (naming = false)}>Cancel</button>
        </form>
      {:else}
        <div class="preset-row">
          <select value={settings.activePreset ?? ""} onchange={onPresetChange} aria-label="Preset">
            <option value="">{settings.presets.length ? "No preset" : "No presets yet"}</option>
            {#each settings.presets as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
          </select>
          {#if active && modified}<button class="btn" title="Save the current settings into {active.name}" onclick={() => updatePreset(active.id)}>Update</button>{/if}
          <button class="btn ghost icon" title="Save current destinations, naming and verification as a new preset" onclick={() => (naming = true)}><Icon name="plus" size={14} /></button>
          {#if active}<button class="btn ghost icon" title="Delete this preset" onclick={removeActive}><Icon name="trash" size={13} /></button>{/if}
        </div>
      {/if}
    </section>

    <!-- selection -->
    <section>
      <h3>Selection</h3>
      {#if scan}
        <div class="sum">
          <div class="big">{c.total} <small>files</small></div>
          <div class="big">{bytes(c.size)}</div>
        </div>
        <div class="chips">
          {#if c.photo}<span class="chip raw"><Icon name="photo" size={12} />{c.photo}</span>{/if}
          {#if c.video}<span class="chip vid"><Icon name="video" size={12} />{c.video}</span>{/if}
          {#if c.audio}<span class="chip aud"><Icon name="audio" size={12} />{c.audio}</span>{/if}
          {#if c.other}<span class="chip"><Icon name="file" size={12} />{c.other}</span>{/if}
          {#if c.total && c.total - c.fresh > 0}<span class="chip ok" title="Already ingested before">✓ {c.total - c.fresh} ingested before</span>{/if}
        </div>
        <div class="row-btns">
          <button class="btn" onclick={selectNew} title="N">New</button>
          <button class="btn" onclick={selectAllMedia} title="⌘A">All media</button>
          <button class="btn" onclick={selectPicks} title="Only files marked as picks (P)">Picks</button>
          <button class="btn" onclick={selectEverything} title="Every file, including non-media files">Everything</button>
          <button class="btn ghost" onclick={() => selection.clear()}>None</button>
        </div>
        {#if one?.ingested}
          <button class="btn ghost find" onclick={() => (ui.history = { open: true, query: one.name })} title="See where the copies of {one.name} are and whether they're still there">
            <Icon name="search" size={13} /> Where are the copies of {one.name}?
          </button>
        {/if}
      {:else}
        <p class="muted">Pick a drive, card or folder on the left.</p>
      {/if}
    </section>

    <!-- destinations -->
    <section>
      <h3>
        Destinations
        <span class="h-actions">
          <button class="btn ghost icon" title="Refresh" onclick={refreshDestInfo}><Icon name="refresh" size={13} /></button>
        </span>
      </h3>
      {#each settings.destinations as d (d.id)}
        {@const info = ui.destInfo[d.path]}
        <div class="dest" class:off={!d.enabled} class:bad={info && (!info.exists || !info.writable)}>
          <button class="switch" role="switch" aria-checked={d.enabled} class:on={d.enabled} onclick={() => (d.enabled = !d.enabled)} aria-label="Enable destination"></button>
          <div class="dmeta">
            <div class="dname">
              {#if info?.network}<span class="net" title="Network storage ({info.fs})"><Icon name="network" size={12} /></span>{/if}
              <input class="label-in" bind:value={d.label} spellcheck="false" />
            </div>
            <div class="dpath" title={d.path}>{middleTruncate(d.path, 40)}</div>
            {#if info}
              {#if !info.exists}
                <div class="dwarn">Not connected</div>
              {:else}
                <div class="dbar">
                  <i style="width:{info.total ? ((info.total - info.free) / info.total) * 100 : 0}%"></i>
                  {#if d.enabled && c.size}<b style="width:{info.total ? Math.min(100, (c.size / info.total) * 100) : 0}%"></b>{/if}
                </div>
                <div class="dfree">{bytes(info.free)} free{info.network ? " · network" : ""}</div>
              {/if}
            {/if}
          </div>
          <button class="btn ghost icon danger" title="Remove" onclick={() => removeDestination(d.id)}><Icon name="x" size={13} /></button>
        </div>
      {/each}
      <div class="row-btns">
        <button class="btn" onclick={pickDest}><Icon name="plus" size={13} /> Add folder</button>
        <button class="btn" onclick={() => (showServer = !showServer)}><Icon name="network" size={13} /> Connect server</button>
      </div>
      {#if showServer}
        <form
          class="server"
          onsubmit={(e) => {
            e.preventDefault();
            connect();
          }}
        >
          <input type="text" placeholder="smb://nas.local/footage" bind:value={serverUrl} spellcheck="false" />
          <button class="btn primary" type="submit">Connect</button>
        </form>
        <p class="note">Mounts SMB/NFS/AFP shares with your system's keychain. Mounted shares appear under Network and can be added as destinations. Copies stream through this computer.</p>
      {/if}
      {#if settings.destinations.length > 1}
        <p class="note">The source is read once and written to every enabled destination in parallel.</p>
      {/if}
    </section>

    <!-- organize -->
    <section>
      <h3>Organize</h3>
      <div class="field">
        <span>Shoot type</span>
        {#if shootForm}
          <form class="preset-row" onsubmit={(e) => (e.preventDefault(), saveShoot())}>
            <!-- svelte-ignore a11y_autofocus -->
            <input type="text" bind:value={shootName} placeholder="e.g. Streetphoto" aria-label="Shoot type name" spellcheck="false" autofocus />
            <button class="btn primary" type="submit" disabled={!shootName.trim()}>{shootForm === "new" ? "Add" : "Rename"}</button>
            <button class="btn ghost" type="button" onclick={() => (shootForm = "")}>Cancel</button>
          </form>
        {:else}
          <div class="preset-row">
            <select value={settings.shootType ?? ""} onchange={(e) => ((settings.shootType = e.currentTarget.value || null), (level = -1))} aria-label="Shoot type">
              <option value="">{settings.shootTypes.length ? "No shoot type" : "No shoot types yet"}</option>
              {#each settings.shootTypes as t (t.id)}<option value={t.id}>{t.name}</option>{/each}
            </select>
            {#if shoot}<button class="btn ghost" onclick={() => openShootForm("rename")}>Rename</button>{/if}
            <button class="btn ghost icon" title="New shoot type with its own folders" aria-label="New shoot type" onclick={() => openShootForm("new")}><Icon name="plus" size={14} /></button>
            {#if shoot}<button class="btn ghost icon" title="Delete this shoot type" aria-label="Delete shoot type" onclick={removeShoot}><Icon name="trash" size={13} /></button>{/if}
          </div>
        {/if}
      </div>
      <div class="field two">
        <label>Project <input type="text" bind:value={settings.project} placeholder="e.g. Wedding_Hansen" spellcheck="false" /></label>
        <label>Camera <input type="text" bind:value={settings.camera} placeholder="volume name" spellcheck="false" /></label>
      </div>
      <div class="field">
        <span class="folders-head">
          {shoot ? `Folders for ${shoot.name}` : "Folders"}
          <button class="by-date" title="Use year, month and day folders from the date each photo was taken" onclick={byShootDate}>Year / month / day</button>
        </span>
        {#each levels as l, i (i)}
          <div class="level" style="padding-left:{Math.min(i, 5) * 12}px">
            <Icon name="folder" size={13} />
            <input
              type="text"
              class="mono-in"
              bind:this={levelInputs[i]}
              value={l}
              oninput={(e) => setLevels(levels.map((x, k) => (k === i ? e.currentTarget.value : x)))}
              onfocus={() => (level = i)}
              placeholder="folder name or {'{token}'}"
              aria-label="Folder level {i + 1}"
              spellcheck="false"
            />
            <button class="btn ghost icon" title="Add a subfolder in this one" aria-label="Add a subfolder in level {i + 1}" onclick={() => addLevel(i)}><Icon name="plus" size={12} /></button>
            <button class="btn ghost icon" title="Remove this folder level" aria-label="Remove folder level {i + 1}" disabled={levels.length === 1 && !l} onclick={() => removeLevel(i)}><Icon name="x" size={12} /></button>
          </div>
        {/each}
      </div>
      <div class="tokens">
        {#each tokens as t (t)}<button onclick={() => insertFolderToken(t)}>{t}</button>{/each}
      </div>
      <label class="toggle">
        <button class="switch" role="switch" aria-checked={layout().keepStructure} class:on={layout().keepStructure} onclick={() => (layout().keepStructure = !layout().keepStructure)} aria-label="Keep structure"></button>
        <span>Keep source folder structure <small>(recommended for video: XAVC, P2, AVCHD)</small></span>
      </label>
      <label class="field">
        Rename files <small class="muted">(optional)</small>
        <input type="text" class="mono-in" bind:this={nameInput} bind:value={settings.renameTemplate} placeholder="keep original names" spellcheck="false" />
      </label>
      <div class="tokens">
        {#each NAME_TOKENS as t (t)}<button onclick={() => insertNameToken(nameInput, t)}>{t}</button>{/each}
      </div>
      {#if example}
        <div class="example">
          <span class="muted">Example</span>
          <code>{dests[0]?.label ?? "Destination"}/{example}</code>
        </div>
      {/if}
    </section>

    <!-- safety -->
    <section>
      <h3>Verification</h3>
      <div class="seg full">
        <button class:on={settings.verify === "none"} onclick={() => (settings.verify = "none")}>Off</button>
        <button class:on={settings.verify === "size"} onclick={() => (settings.verify = "size")}>Size</button>
        <button class:on={settings.verify === "hash"} onclick={() => (settings.verify = "hash")}><Icon name="shield" size={12} /> Checksum</button>
      </div>
      {#if settings.verify === "hash"}
        <p class="note">Every copy is flushed, re-read from the destination bypassing caches, and compared with the source checksum before it is given its final name.</p>
      {/if}
      <div class="field two">
        <label>
          Checksum
          <select bind:value={settings.hash}>
            <option value="xxh64">xxHash64 (fast, MHL)</option>
            <option value="xxh3">XXH3 (fastest)</option>
            <option value="md5">MD5 (compatible)</option>
            <option value="sha1">SHA-1</option>
          </select>
        </label>
        <label>
          Parallel files
          <select bind:value={settings.parallel}>
            {#each [1, 2, 3, 4, 6, 8] as n (n)}<option value={n}>{n}{n === 2 ? " (default)" : ""}</option>{/each}
          </select>
        </label>
      </div>
      <label class="toggle">
        <button class="switch" role="switch" aria-checked={settings.mhl} class:on={settings.mhl} onclick={() => (settings.mhl = !settings.mhl)} aria-label="MHL"></button>
        <span>Write MHL + CSV report</span>
      </label>
      {#if settings.mhl}
        <label class="field">
          MHL format
          <select bind:value={settings.mhlFormat}>
            <option value="asc">ASC MHL (current standard)</option>
            <option value="classic">Classic MHL v1.1 (older tools)</option>
            <option value="both">Both</option>
          </select>
        </label>
        {#if settings.mhlFormat === "classic" && settings.hash === "xxh3"}
          <p class="note">Classic MHL can't hold XXH3 checksums, so only the CSV is written. Choose ASC MHL or another checksum to get an MHL.</p>
        {/if}
      {/if}
      <label class="toggle">
        <button class="switch" role="switch" aria-checked={settings.skipExisting} class:on={settings.skipExisting} onclick={() => (settings.skipExisting = !settings.skipExisting)} aria-label="Skip"></button>
        <span>Skip files already at destination</span>
      </label>
      {#if settings.skipExisting}
        <label class="toggle sub-opt" title="Read files already at the destination and compare them with the card by checksum, instead of trusting name, size and date. Finds and repairs copies damaged without their size or date changing. Slower: reads every file twice.">
          <button class="switch" role="switch" aria-checked={settings.checkExisting} class:on={settings.checkExisting} onclick={() => (settings.checkExisting = !settings.checkExisting)} aria-label="Check existing"></button>
          <span>…but check them by checksum <span class="muted">(slower)</span></span>
        </label>
      {/if}
      <label class="toggle">
        <button class="switch" role="switch" aria-checked={settings.includeSidecars} class:on={settings.includeSidecars} onclick={() => (settings.includeSidecars = !settings.includeSidecars)} aria-label="Sidecars"></button>
        <span>Include sidecars <small>(XMP, XML, THM, LRV…)</small></span>
      </label>
    </section>
  </div>

  <footer class="go">
    {#if problems.length}
      <div class="problem"><Icon name="warn" size={13} /> {problems[0]}</div>
    {:else if spaceWarnings.length}
      <div class="problem warn" title="Files already at the destination are skipped and don't need space"><Icon name="warn" size={13} /> {spaceWarnings[0]}</div>
    {/if}
    <button class="btn primary ingest" disabled={!canIngest || ui.preparing > 0} onclick={() => startIngest()}>
      <Icon name="download" size={16} stroke={2} />
      {#if ui.preparing}
        Preparing…
      {:else if !dests.length}
        Add a destination
      {:else if !sel.length}
        Select files to ingest
      {:else}
        Ingest {c.total} file{c.total === 1 ? "" : "s"} · {bytes(c.size)}
      {/if}
    </button>
    <div class="sub">
      {#if dests.length}to {dests.map((d) => d.label).join(" + ")}{shoot ? ` · ${shoot.name}` : ""}{/if}
      {#if running}<span> · {running} running</span>{/if}
    </div>
  </footer>
</aside>

<style>
  .find {
    margin-top: 8px;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sub-opt {
    margin-left: 18px;
  }
  .inspector {
    display: flex;
    flex-direction: column;
    background: var(--panel);
    border-left: 1px solid var(--line);
    min-width: 0;
    min-height: 0;
  }
  .titlebar {
    height: var(--titlebar);
    flex: none;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    padding: 0 8px;
    border-bottom: 1px solid var(--line);
  }
  .nodrag {
    -webkit-app-region: no-drag;
  }
  .scroll {
    flex: 1;
    overflow-y: auto;
    min-height: 0;
  }
  section {
    padding: 14px 16px;
    border-bottom: 1px solid var(--line);
  }
  .presets {
    padding-bottom: 12px;
  }
  .preset-row {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .preset-row select,
  .preset-row input {
    flex: 1;
    min-width: 0;
  }
  .mod {
    font-size: 10px;
    text-transform: none;
    letter-spacing: 0;
    color: var(--accent);
    font-weight: 500;
  }
  h3 {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: 0 0 10px;
    font-size: 11px;
    font-weight: 650;
    color: var(--muted);
    text-transform: uppercase;
    letter-spacing: 0.06em;
    height: 20px;
  }
  .sum {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
  }
  .big {
    font-size: 22px;
    font-weight: 650;
    letter-spacing: -0.01em;
  }
  .big small {
    font-size: 12px;
    color: var(--muted);
    font-weight: 500;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    margin: 8px 0 10px;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 11px;
    padding: 2px 7px;
    border-radius: 10px;
    background: var(--panel-3);
    color: var(--text-2);
  }
  .chip.raw {
    color: var(--raw);
  }
  .chip.vid {
    color: var(--vid);
  }
  .chip.aud {
    color: var(--aud);
  }
  .chip.ok {
    color: var(--ok);
  }
  .row-btns {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .row-btns .btn {
    height: 26px;
    font-size: 12px;
  }
  .muted {
    color: var(--muted);
  }
  .dest {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    padding: 10px;
    border-radius: 8px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    margin-bottom: 8px;
  }
  .dest .switch {
    margin-top: 3px;
  }
  .dest.off {
    opacity: 0.55;
  }
  .dest.bad {
    border-color: rgba(255, 90, 79, 0.4);
  }
  .dmeta {
    flex: 1;
    min-width: 0;
  }
  .dname {
    display: flex;
    align-items: center;
    gap: 5px;
  }
  .label-in {
    border: 0 !important;
    background: transparent !important;
    padding: 0 !important;
    font-weight: 600;
    box-shadow: none !important;
  }
  .net {
    color: var(--info);
    display: inline-flex;
  }
  .dpath {
    font-size: 11px;
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
  }
  .dbar {
    position: relative;
    height: 4px;
    border-radius: 3px;
    background: var(--line);
    margin: 7px 0 3px;
    overflow: hidden;
    display: flex;
  }
  .dbar i {
    display: block;
    height: 100%;
    background: var(--bar-used);
  }
  .dbar b {
    display: block;
    height: 100%;
    background: var(--accent);
  }
  .dfree {
    font-size: 11px;
    color: var(--muted);
  }
  .dwarn {
    font-size: 11px;
    color: var(--err);
    margin-top: 4px;
  }
  .server {
    display: flex;
    gap: 6px;
    margin-top: 8px;
  }
  .note {
    font-size: 11.5px;
    color: var(--muted);
    margin: 8px 0 0;
    line-height: 1.45;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 11.5px;
    color: var(--text-2);
    margin-bottom: 8px;
  }
  .field.two {
    flex-direction: row;
    gap: 8px;
  }
  .field.two label {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  .mono-in {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 12px;
  }
  .folders-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .by-date {
    font-size: 11px;
    color: var(--accent);
    white-space: nowrap;
  }
  .by-date:hover {
    text-decoration: underline;
  }
  .level {
    display: flex;
    align-items: center;
    gap: 4px;
    color: var(--muted);
  }
  .level input {
    flex: 1;
    min-width: 0;
  }
  .tokens {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin: -2px 0 10px;
  }
  .tokens button {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 10.5px;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--panel-3);
    color: var(--text-2);
  }
  .tokens button:hover {
    color: var(--accent);
    background: var(--accent-soft);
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
  }
  .toggle small {
    color: var(--muted);
  }
  .example {
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-size: 11px;
    background: var(--bg);
    border: 1px solid var(--line);
    padding: 8px;
    border-radius: 6px;
  }
  .example code {
    font-size: 11px;
    color: var(--accent);
    word-break: break-all;
    user-select: text;
  }
  .seg.full {
    display: flex;
    margin-bottom: 4px;
  }
  .seg.full button {
    flex: 1;
    justify-content: center;
  }
  .go {
    flex: none;
    padding: 12px 16px 14px;
    border-top: 1px solid var(--line);
    background: var(--panel);
  }
  .ingest {
    width: 100%;
    height: 40px;
    font-size: 14px;
    border-radius: 8px;
  }
  .sub {
    font-size: 11px;
    color: var(--muted);
    text-align: center;
    margin-top: 6px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .problem {
    display: flex;
    gap: 6px;
    align-items: center;
    color: var(--err);
    font-size: 12px;
    margin-bottom: 8px;
  }
  .problem.warn {
    color: var(--accent);
  }
</style>
