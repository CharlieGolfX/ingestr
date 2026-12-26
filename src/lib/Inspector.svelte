<script lang="ts">
  import { tick } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import Help from "./Help.svelte";
  import Icon from "./Icon.svelte";
  import { api, type FileEntry } from "./api";
  import { bytes, middleTruncate } from "./format";
  import { FOLDER_LAYOUTS, folderLayoutOf, FOLDER_TOKENS, layoutTemplate, nameLayoutOf, NAME_LAYOUTS, NAME_TOKENS, splitLevels } from "./template";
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
    usesToken,
    buildPlan,
    counts,
    currentScan,
    enabledDestinations,
    fileTypes,
    matchesFilter,
    refreshDestInfo,
    removeDestination,
    selectedFiles,
    selection,
    settings,
    startIngest,
    toast,
    toggleType,
    ui,
  } from "./store.svelte";

  const sel = $derived(selectedFiles());
  const c = $derived(counts(sel));
  const scan = $derived(currentScan());
  const types = $derived(scan ? fileTypes(scan.files) : []);
  const dests = $derived(enabledDestinations());
  // Without a selection the result is shown for a made-up photo, so the choices still make sense.
  const SAMPLE: FileEntry = { path: "", rel: "DCIM/100CANON/IMG_0001.JPG", name: "IMG_0001.JPG", ext: "jpg", size: 0, mtime: Date.now(), kind: "photo", ingested: false, copies: 0, sidecars: [], sidecar_bytes: 0, pair: null };
  const example = $derived(buildPlan([sel[0] ?? SAMPLE]).files[0]?.rel.split("/") ?? []);
  // the example shows the real shoot date of the first selected photo
  $effect(() => {
    if (sel.length && needsShotDates()) ensureShotDates([sel[0]]).catch(() => {});
  });

  // ---- shoot types and folder levels
  const shoot = $derived(currentShootType());
  const levels = $derived(splitLevels(layout().folderTemplate));
  const tokens = $derived(FOLDER_TOKENS.filter((t) => t.token !== "{shoot}" || shoot));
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
  // Ready-made choices; "Custom" opens the editor and comes back to what was there before.
  let customFolders = $state(false);
  let customNames = $state(false);
  const folderMode = $derived(customFolders ? "custom" : folderLayoutOf(layout().folderTemplate, !!shoot));
  const nameMode = $derived(customNames ? "custom" : nameLayoutOf(settings.renameTemplate));
  const before: Record<string, string> = {};

  function chooseFolders(id: string) {
    const l = layout();
    const key = shoot?.id ?? "";
    if (folderLayoutOf(l.folderTemplate, !!shoot) === "custom") before[key] = l.folderTemplate;
    const ready = FOLDER_LAYOUTS.find((x) => x.id === id);
    customFolders = !ready;
    level = -1;
    if (ready) {
      l.folderTemplate = layoutTemplate(ready.tpl, !!shoot);
      l.keepStructure = ready.keep;
    } else if (before[key]) l.folderTemplate = before[key];
  }
  function chooseNames(id: string) {
    if (nameLayoutOf(settings.renameTemplate) === "custom") before.names = settings.renameTemplate;
    const ready = NAME_LAYOUTS.find((x) => x.id === id);
    customNames = !ready;
    if (ready) settings.renameTemplate = ready.tpl;
    else if (before.names) settings.renameTemplate = before.names;
  }
  function chooseShoot(e: Event & { currentTarget: HTMLSelectElement }) {
    const id = e.currentTarget.value;
    if (id === "new") return openShootForm("new");
    settings.shootType = id || null;
    customFolders = false;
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
    else {
      addShootType(name);
      customFolders = false;
    }
    shootForm = "";
    level = -1;
  }
  async function removeShoot() {
    if (shoot && (await askUser(`Delete the shoot type "${shoot.name}"? Photos already ingested stay where they are.`, { ok: "Delete" }))) {
      deleteShootType(shoot.id);
      shootForm = "";
      customFolders = false;
    }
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
      <h3>
        <span class="t">Preset <Help about="Preset">Saves everything below (destinations, folders, file names and verification) under a name, so you can switch setups in one step.</Help></span>
        {#if modified}<small class="mod" title="Settings differ from the saved preset">modified</small>{/if}
      </h3>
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
        {#if types.length > 1}
          <div class="types-label" id="types-label">
            File types <Help about="File types"><p>The file types found here. Click one to add it to the selection or take it out.</p><p>If you shoot RAW + JPEG and only want the RAW files, click <b>JPG</b> to leave the JPEGs out. Files that were ingested before aren't added again, unless there is nothing new of that type.</p></Help>
          </div>
          <div class="row-btns" role="group" aria-labelledby="types-label">
            {#each types as t (t.type)}
              <button
                class="btn type"
                class:on={t.on}
                class:part={!t.on && t.selected > 0}
                aria-pressed={t.on ? "true" : t.selected ? "mixed" : "false"}
                title={t.on ? `Take the ${t.type} files out of the selection` : `Add the ${t.type} files to the selection`}
                onclick={() => scan && toggleType(scan.files, t.type)}
              >
                {t.type} <small>{t.selected && t.selected < t.total ? `${t.selected} of ${t.total}` : t.total}</small>
              </button>
            {/each}
          </div>
        {/if}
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
        <span class="t">Destinations <Help about="Destinations"><p>Where files are copied. With more than one switched on, each file is read once and written to all of them at the same time.</p><p><b>Connect server</b> mounts a network share (SMB, NFS, AFP), which you can then add as a destination.</p></Help></span>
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
      {/if}
    </section>

    <!-- organize -->
    <section>
      <h3>Folders &amp; names</h3>

      <div class="field">
        <span class="t">Shoot type <Help about="Shoot type"><p>A kind of shoot, like Streetphoto or Weddings, with its own folder inside your destination.</p><p>Pick one before you ingest and the files go into that folder. Each type remembers its own folder setup.</p></Help></span>
        {#if shootForm}
          <form class="preset-row" onsubmit={(e) => (e.preventDefault(), saveShoot())}>
            <!-- svelte-ignore a11y_autofocus -->
            <input type="text" bind:value={shootName} placeholder="e.g. Streetphoto" aria-label="Shoot type name" spellcheck="false" autofocus />
            <button class="btn primary" type="submit" disabled={!shootName.trim()}>{shootForm === "new" ? "Add" : "Save"}</button>
            {#if shootForm === "rename"}<button class="btn ghost icon" type="button" title="Delete this shoot type" aria-label="Delete shoot type" onclick={removeShoot}><Icon name="trash" size={13} /></button>{/if}
            <button class="btn ghost icon" type="button" title="Cancel" aria-label="Cancel" onclick={() => (shootForm = "")}><Icon name="x" size={13} /></button>
          </form>
        {:else}
          <div class="preset-row">
            <select value={settings.shootType ?? ""} onchange={chooseShoot} aria-label="Shoot type">
              <option value="">None</option>
              {#each settings.shootTypes as t (t.id)}<option value={t.id}>{t.name}</option>{/each}
              <option value="new">New shoot type…</option>
            </select>
            {#if shoot}<button class="btn ghost" title="Rename or delete this shoot type" onclick={() => openShootForm("rename")}>Edit</button>{/if}
          </div>
        {/if}
      </div>

      <div class="field">
        <span class="t">Sort into <Help about="Sort into"><p>The folders made inside your destination{shoot ? `, in the ${shoot.name} folder` : ""}. Dates are when the photo was taken; videos use the file's date.</p><p><b>Project / card</b> makes one folder per ingest, named by date and project. <b>Custom</b> lets you name every folder yourself.</p><p>Choose how months and days are written (12, Dec, December) in Settings.</p></Help></span>
        <select value={folderMode} onchange={(e) => chooseFolders(e.currentTarget.value)} aria-label="Sort into">
          {#each FOLDER_LAYOUTS as l (l.id)}<option value={l.id}>{l.label}</option>{/each}
          <option value="custom">Custom…</option>
        </select>
      </div>
      {#if folderMode === "custom"}
        <div class="editor">
          <span class="t">Folder levels <Help about="Folder levels"><p>One row per folder, each inside the one above. Type any name, or click a button below to insert something that is filled in for each file.</p><p>You can mix them: <b>{"{mm}"} - Oslo</b> becomes <b>12 - Oslo</b>. For other date styles, type <b>{"{shootdate:dd.mm.yyyy}"}</b>.</p></Help></span>
          {#each levels as l, i (i)}
            <div class="level" style="padding-left:{Math.min(i, 5) * 10}px">
              <Icon name="folder" size={13} />
              <input
                type="text"
                class="mono-in"
                bind:this={levelInputs[i]}
                value={l}
                oninput={(e) => setLevels(levels.map((x, k) => (k === i ? e.currentTarget.value : x)))}
                onfocus={() => (level = i)}
                placeholder="Folder name"
                aria-label="Folder level {i + 1}"
                spellcheck="false"
              />
              <button class="btn ghost icon" title="Add a folder inside this one" aria-label="Add a folder inside level {i + 1}" onclick={() => addLevel(i)}><Icon name="plus" size={12} /></button>
              <button class="btn ghost icon" title="Remove this folder" aria-label="Remove folder level {i + 1}" disabled={levels.length === 1 && !l} onclick={() => removeLevel(i)}><Icon name="x" size={12} /></button>
            </div>
          {/each}
          <div class="tokens">
            {#each tokens as t (t.token)}<button title="Inserts {t.token}" onclick={() => insertFolderToken(t.token)}>{t.label}</button>{/each}
          </div>
        </div>
      {/if}

      <div class="field">
        <span class="t">File names <Help about="File names"><p>Files keep the names the camera gave them unless you choose something else here.</p><p><b>Number</b> counts up within each ingest. RAW sidecar files are renamed to match.</p></Help></span>
        <select value={nameMode} onchange={(e) => chooseNames(e.currentTarget.value)} aria-label="File names">
          {#each NAME_LAYOUTS as l (l.id)}<option value={l.id}>{l.label}</option>{/each}
          <option value="custom">Custom…</option>
        </select>
      </div>
      {#if nameMode === "custom"}
        <div class="editor">
          <input type="text" class="mono-in" bind:this={nameInput} bind:value={settings.renameTemplate} placeholder="Type a name, or insert parts below" aria-label="Custom file name" spellcheck="false" />
          <div class="tokens">
            {#each NAME_TOKENS as t (t.token)}<button title="Inserts {t.token}" onclick={() => insertNameToken(nameInput, t.token)}>{t.label}</button>{/each}
          </div>
        </div>
      {/if}

      {#if usesToken("project") || usesToken("camera")}
        <div class="field two">
          {#if usesToken("project")}
            <div class="col">
              <span class="t">Project <Help about="Project">Fills in the project part of your folders or file names, and names the ingest report.</Help></span>
              <input type="text" bind:value={settings.project} placeholder="e.g. Wedding_Hansen" aria-label="Project" spellcheck="false" />
            </div>
          {/if}
          {#if usesToken("camera")}
            <div class="col">
              <span class="t">Camera <Help about="Camera">Fills in the camera part of your folders or file names. Left empty, the card's name is used.</Help></span>
              <input type="text" bind:value={settings.camera} placeholder="card name" aria-label="Camera" spellcheck="false" />
            </div>
          {/if}
        </div>
      {/if}

      <div class="toggle">
        <button class="switch" role="switch" aria-checked={layout().keepStructure} class:on={layout().keepStructure} onclick={() => (layout().keepStructure = !layout().keepStructure)} aria-label="Keep the card's folders"></button>
        <span class="t">Keep the card's folders <Help about="Keep the card's folders"><p>Also recreates the card's own folders, such as DCIM/100CANON, inside the folders above.</p><p>Leave it off for photos. Turn it on for video cards whose clips depend on their folders (XAVC, P2, AVCHD).</p></Help></span>
      </div>

      <div class="example">
        <span class="muted">{sel.length ? "The first selected file goes to" : "For example, a photo taken today goes to"}</span>
        <code>{dests[0]?.label ?? "Destination"}{#each example as part}<wbr /><i>/</i>{part}{/each}</code>
      </div>
    </section>

    <!-- safety -->
    <section>
      <h3><span class="t">Verification <Help about="Verification"><p><b>Checksum</b> reads every copy back and compares it with the original. Safest, and recommended.</p><p><b>Size</b> only compares file sizes. <b>Off</b> doesn't check.</p></Help></span></h3>
      <div class="seg full">
        <button class:on={settings.verify === "none"} onclick={() => (settings.verify = "none")}>Off</button>
        <button class:on={settings.verify === "size"} onclick={() => (settings.verify = "size")}>Size</button>
        <button class:on={settings.verify === "hash"} onclick={() => (settings.verify = "hash")}><Icon name="shield" size={12} /> Checksum</button>
      </div>
      <details class="adv">
        <summary>Advanced</summary>
        <div class="toggle">
          <button class="switch" role="switch" aria-checked={settings.skipExisting} class:on={settings.skipExisting} onclick={() => (settings.skipExisting = !settings.skipExisting)} aria-label="Skip files already there"></button>
          <span class="t">Skip files already there <Help about="Skip files already there">Files that are already at the destination, with the same name, size and date, aren't copied again.</Help></span>
        </div>
        {#if settings.skipExisting}
          <div class="toggle sub-opt">
            <button class="switch" role="switch" aria-checked={settings.checkExisting} class:on={settings.checkExisting} onclick={() => (settings.checkExisting = !settings.checkExisting)} aria-label="Check them by checksum"></button>
            <span class="t">Check them by checksum <Help about="Check them by checksum">Reads the files already there and compares their contents with the card. Finds and repairs damaged copies, but takes longer.</Help></span>
          </div>
        {/if}
        <div class="toggle">
          <button class="switch" role="switch" aria-checked={settings.includeSidecars} class:on={settings.includeSidecars} onclick={() => (settings.includeSidecars = !settings.includeSidecars)} aria-label="Include sidecar files"></button>
          <span class="t">Include sidecar files <Help about="Include sidecar files">Also copies the small files that belong to a photo or clip: edits and ratings (XMP), clip info (XML), thumbnails (THM) and low-resolution previews (LRV).</Help></span>
        </div>
        <div class="toggle">
          <button class="switch" role="switch" aria-checked={settings.mhl} class:on={settings.mhl} onclick={() => (settings.mhl = !settings.mhl)} aria-label="Write a report"></button>
          <span class="t">Write a report (MHL + CSV) <Help about="Write a report">Saves a list of every file and its checksum next to the copies, so you or others can prove later that nothing has changed.</Help></span>
        </div>
        {#if settings.mhl}
          <div class="field sub-opt">
            <span class="t">Report format <Help about="Report format"><b>ASC MHL</b> is the current industry standard. Choose <b>Classic</b> only if an older program asks for it.</Help></span>
            <select bind:value={settings.mhlFormat} aria-label="Report format">
              <option value="asc">ASC MHL</option>
              <option value="classic">Classic MHL v1.1</option>
              <option value="both">Both</option>
            </select>
          </div>
          {#if settings.mhlFormat === "classic" && settings.hash === "xxh3"}
            <p class="note">Classic MHL can't hold XXH3 checksums, so only the CSV is written. Choose ASC MHL or another checksum to get an MHL.</p>
          {/if}
        {/if}
        <div class="field two">
          <div class="col">
            <span class="t">Checksum type <Help about="Checksum type">How contents are compared. xxHash64 is fast and widely supported. Use MD5 or SHA-1 only if someone asks for it.</Help></span>
            <select bind:value={settings.hash} aria-label="Checksum type">
              <option value="xxh64">xxHash64</option>
              <option value="xxh3">XXH3 (fastest)</option>
              <option value="md5">MD5</option>
              <option value="sha1">SHA-1</option>
            </select>
          </div>
          <div class="col">
            <span class="t">Files at once <Help about="Files at once">How many files are copied at the same time. 2 suits most cards. Higher can help with fast SSDs and slow down hard drives.</Help></span>
            <select bind:value={settings.parallel} aria-label="Files at once">
              {#each [1, 2, 3, 4, 6, 8] as n (n)}<option value={n}>{n}</option>{/each}
            </select>
          </div>
        </div>
      </details>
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
  .types-label {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 12px 0 6px;
    font-size: 12px;
    color: var(--text-2);
  }
  .type small {
    color: var(--muted);
    font-size: 11px;
  }
  .type.on {
    border-color: var(--accent);
    color: var(--accent);
  }
  .type.part {
    border-style: dashed;
    border-color: var(--accent);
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
  .mono-in {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 12px;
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
  .editor {
    display: flex;
    flex-direction: column;
    gap: 5px;
    font-size: 11.5px;
    color: var(--text-2);
    margin: -2px 0 12px;
    padding-left: 10px;
    border-left: 2px solid var(--line-2);
  }
  .editor .tokens {
    margin: 2px 0 0;
  }
  .adv summary {
    font-size: 12px;
    color: var(--text-2);
    padding: 8px 0 4px;
    width: max-content;
  }
  .adv summary:hover {
    color: var(--text);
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
    font-size: 11px;
    padding: 2px 7px;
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
  .toggle.sub-opt {
    margin-left: 18px;
  }
  .toggle .switch {
    margin-top: 1px;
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
  .example i {
    color: var(--muted);
    font-style: normal;
    margin: 0 1px;
  }
  .example code {
    font-size: 11px;
    color: var(--accent);
    overflow-wrap: anywhere;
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
