<script lang="ts">
  import { onMount } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import Icon from "./Icon.svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import { thumbUrl, type FileEntry } from "./api";
  import { bytes, dateTime, shortDateTime } from "./format";
  import { cameraRatings, cardSafety, counts, safeLabel, ratings, currentScan, currentVolume, flag, goBack, goForward, goUp, isRecursive, matchesFilter, openFolder as showFolder, openSource, rate, ratingOf, rescan, selectedFiles, selectionFolders, selection, setTreatAsCard, settings, sourceName, startIngest, ui, visibleFiles, type Filter } from "./store.svelte";

  const files = $derived(visibleFiles());
  const scan = $derived(currentScan());
  const vol = $derived(currentVolume());
  const failed = new SvelteSet<string>();
  const loaded = new SvelteSet<string>();

  // ---- layout / virtualization
  let el = $state<HTMLDivElement | undefined>();
  let width = $state(800);
  let height = $state(600);
  let scrollTop = $state(0);
  const PAD = 14;
  const GAP = 10;
  const CAP = 44;
  const LIST_ROW = 30;

  const cols = $derived(Math.max(1, Math.floor((width - PAD * 2 + GAP) / (settings.tile + GAP))));
  const tileW = $derived((width - PAD * 2 - GAP * (cols - 1)) / cols);
  const thumbH = $derived(Math.round((tileW * 2) / 3));
  const rowH = $derived(settings.view === "grid" ? thumbH + CAP + GAP : LIST_ROW);
  const rows = $derived(settings.view === "grid" ? Math.ceil(files.length / cols) : files.length);
  const totalH = $derived(rows * rowH + PAD * 2);
  const perRow = $derived(settings.view === "grid" ? cols : 1);
  // Subfolders shown above the files when browsing folder by folder; fh = their height,
  // which shifts the virtualized file grid down.
  const folderTiles = $derived(scan && !scan.recursive && !ui.showSelected && !ui.search.trim() ? scan.folders : []);
  let fh = $state(0);
  const firstRow = $derived(Math.max(0, Math.floor((scrollTop - fh - PAD) / rowH) - 2));
  const lastRow = $derived(Math.min(rows, Math.ceil((scrollTop - fh + height) / rowH) + 2));
  const slice = $derived(files.slice(firstRow * perRow, lastRow * perRow).map((f, k) => ({ f, i: firstRow * perRow + k })));

  onMount(() => {
    const ro = new ResizeObserver(() => {
      if (!el) return;
      width = el.clientWidth;
      height = el.clientHeight;
    });
    if (el) ro.observe(el);
    return () => ro.disconnect();
  });

  // reset scroll when the list identity changes
  $effect(() => {
    void ui.source;
    void ui.folder;
    void ui.filter;
    void ui.showSelected;
    if (el) el.scrollTop = 0;
  });

  $effect(() => {
    if (!folderTiles.length) fh = 0;
  });

  function pos(i: number) {
    if (settings.view === "list") return { x: 0, y: PAD + i * LIST_ROW };
    const r = Math.floor(i / cols);
    const c = i % cols;
    return { x: PAD + c * (tileW + GAP), y: PAD + r * rowH };
  }

  function ensureVisible(i: number) {
    if (!el) return;
    const y = pos(i).y + fh;
    const h = settings.view === "grid" ? thumbH + CAP : LIST_ROW;
    if (y < el.scrollTop + PAD) el.scrollTop = y - PAD;
    else if (y + h > el.scrollTop + el.clientHeight - PAD) el.scrollTop = y + h - el.clientHeight + PAD;
  }

  // ---- screen readers
  const focusIndex = $derived(ui.focus ? files.findIndex((f) => f.path === ui.focus) : -1);
  const KIND_NAME: Record<string, string> = { raw: "raw photo", photo: "photo", video: "video", audio: "audio", sidecar: "sidecar", other: "file" };
  function describe(f: (typeof files)[number]): string {
    const r = ratingOf(f.path);
    return [
      f.name,
      KIND_NAME[f.kind] ?? "file",
      bytes(f.size),
      f.ingested ? `already ingested, ${copiesText(f.copies)}` : "new",
      r.stars ? `${r.stars} star${r.stars > 1 ? "s" : ""}${fromCam(f.path) ? " (set in camera)" : ""}` : "",
      r.flag === "pick" ? "pick" : r.flag === "reject" ? "rejected" : "",
    ]
      .filter(Boolean)
      .join(", ");
  }

  // ---- selection
  function clickItem(e: MouseEvent, f: FileEntry, i: number) {
    if (e.shiftKey && ui.anchor >= 0) {
      const [a, b] = [Math.min(ui.anchor, i), Math.max(ui.anchor, i)];
      if (!(e.metaKey || e.ctrlKey)) selection.clear();
      for (let k = a; k <= b; k++) selection.add(files[k].path);
    } else if (e.metaKey || e.ctrlKey) {
      if (selection.has(f.path)) selection.delete(f.path);
      else selection.add(f.path);
      ui.anchor = i;
    } else {
      selection.clear();
      selection.add(f.path);
      ui.anchor = i;
    }
    ui.focus = f.path;
  }

  function toggle(e: MouseEvent, f: FileEntry, i: number) {
    e.stopPropagation();
    if (selection.has(f.path)) selection.delete(f.path);
    else selection.add(f.path);
    ui.anchor = i;
    ui.focus = f.path;
  }

  function move(delta: number, extend: boolean) {
    if (!files.length) return;
    let i = files.findIndex((f) => f.path === ui.focus);
    i = i < 0 ? 0 : Math.max(0, Math.min(files.length - 1, i + delta));
    const f = files[i];
    if (extend) {
      if (ui.anchor < 0) ui.anchor = i;
      selection.clear();
      const [a, b] = [Math.min(ui.anchor, i), Math.max(ui.anchor, i)];
      for (let k = a; k <= b; k++) selection.add(files[k].path);
    } else {
      selection.clear();
      selection.add(f.path);
      ui.anchor = i;
    }
    ui.focus = f.path;
    ensureVisible(i);
  }

  export function selectAll() {
    for (const f of files) selection.add(f.path);
  }
  export function selectNew() {
    selection.clear();
    for (const f of files) if (!f.ingested) selection.add(f.path);
  }

  /** Ratings apply to the selection when the focused file is part of it, else to the focused file. */
  function rateTargets(): string[] {
    if (ui.focus && selection.has(ui.focus)) return [...selection];
    return ui.focus ? [ui.focus] : [...selection];
  }

  function onKey(e: KeyboardEvent) {
    const t = e.target as HTMLElement;
    if (t && (t.tagName === "INPUT" || t.tagName === "SELECT" || t.tagName === "TEXTAREA")) return;
    // A focused button (reached with Tab) gets its own Space/Enter.
    if (t && t.tagName === "BUTTON" && (e.key === " " || e.key === "Enter")) return;
    const mod = e.metaKey || e.ctrlKey;
    if (ui.viewer) return; // viewer handles its own keys
    if (ui.showSettings || ui.verify.open || ui.history.open || ui.whatsNew.length) return; // a dialog is open
    // ⌥1-5 / Alt+1-5: type filters. Checked by physical key: Alt changes e.key on macOS.
    if (e.altKey && !mod && /^Digit[1-5]$/.test(e.code)) {
      ui.filter = (["media", "photo", "video", "audio", "other"] as Filter[])[+e.code.slice(5) - 1];
      e.preventDefault();
      return;
    }
    // ⌘[ back, ⌘] forward, ⌘↑ enclosing folder (Finder conventions)
    if (mod && (e.key === "[" || e.key === "]" || e.key === "ArrowUp")) {
      if (e.key === "[") goBack();
      else if (e.key === "]") goForward();
      else goUp();
      e.preventDefault();
      return;
    }
    switch (e.key) {
      case "ArrowRight":
        move(1, e.shiftKey);
        break;
      case "ArrowLeft":
        move(-1, e.shiftKey);
        break;
      case "ArrowDown":
        move(settings.view === "grid" ? cols : 1, e.shiftKey);
        break;
      case "ArrowUp":
        move(settings.view === "grid" ? -cols : -1, e.shiftKey);
        break;
      case " ":
        if (ui.focus) ui.viewer = ui.focus;
        else if (files[0]) ui.viewer = ui.focus = files[0].path;
        break;
      case "Enter":
        if (mod) startIngest();
        else if (ui.focus) ui.viewer = ui.focus;
        break;
      case "a":
        if (mod && e.shiftKey) selection.clear();
        else if (mod) selectAll();
        else return;
        break;
      case "n":
        if (!mod) selectNew();
        else return;
        break;
      case "Escape":
        selection.clear();
        break;
      case "=":
      case "+":
        settings.tile = Math.min(420, settings.tile + 24);
        break;
      case "-":
        settings.tile = Math.max(110, settings.tile - 24);
        break;
      case "0":
      case "1":
      case "2":
      case "3":
      case "4":
      case "5":
        if (mod) return;
        rate(rateTargets(), +e.key);
        break;
      case "p":
      case "x":
      case "u":
        if (mod) return;
        flag(rateTargets(), e.key === "p" ? "pick" : e.key === "x" ? "reject" : null);
        break;
      default:
        return;
    }
    e.preventDefault();
  }

  // ---- marquee (rubber-band) selection in grid view
  let marquee: { x0: number; y0: number; x1: number; y1: number; base: Set<string> } | null = $state(null);
  function onBgDown(e: MouseEvent) {
    if (e.button !== 0 || settings.view !== "grid" || !el) return;
    if ((e.target as HTMLElement).closest(".tile")) return;
    const r = el.getBoundingClientRect();
    const x = e.clientX - r.left;
    const y = e.clientY - r.top + el.scrollTop - fh;
    if (!(e.metaKey || e.ctrlKey || e.shiftKey)) selection.clear();
    marquee = { x0: x, y0: y, x1: x, y1: y, base: new Set(selection) };
    const mv = (ev: MouseEvent) => {
      if (!marquee || !el) return;
      marquee.x1 = ev.clientX - r.left;
      marquee.y1 = ev.clientY - r.top + el.scrollTop - fh;
      if (ev.clientY > r.bottom - 20) el.scrollTop += 18;
      if (ev.clientY < r.top + 20) el.scrollTop -= 18;
      const [ax, bx] = [Math.min(marquee.x0, marquee.x1), Math.max(marquee.x0, marquee.x1)];
      const [ay, by] = [Math.min(marquee.y0, marquee.y1), Math.max(marquee.y0, marquee.y1)];
      const r0 = Math.max(0, Math.floor((ay - PAD) / rowH));
      const r1 = Math.min(rows - 1, Math.floor((by - PAD) / rowH));
      selection.clear();
      for (const p of marquee.base) selection.add(p);
      for (let rr = r0; rr <= r1; rr++) {
        for (let c = 0; c < cols; c++) {
          const i = rr * cols + c;
          if (i >= files.length) break;
          const p = pos(i);
          if (p.x + tileW >= ax && p.x <= bx && p.y + thumbH + CAP >= ay && p.y <= by) selection.add(files[i].path);
        }
      }
    };
    const up = () => {
      marquee = null;
      window.removeEventListener("mousemove", mv);
      window.removeEventListener("mouseup", up);
    };
    window.addEventListener("mousemove", mv);
    window.addEventListener("mouseup", up);
  }

  // ---- toolbar data
  const all = $derived(scan?.files ?? []);
  const filterCounts = $derived({
    media: all.filter((f) => matchesFilter(f, "media")).length,
    photo: all.filter((f) => matchesFilter(f, "photo")).length,
    video: all.filter((f) => matchesFilter(f, "video")).length,
    audio: all.filter((f) => matchesFilter(f, "audio")).length,
    other: all.filter((f) => matchesFilter(f, "other")).length,
  });
  const sel = $derived(counts(selectedFiles()));
  const safety = $derived(ui.source && isRecursive(ui.source) ? cardSafety(ui.source) : null);
  /** the rating shown is the one from the camera (not changed here) */
  const fromCam = (p: string) => cameraRatings.has(p) && !ratings.has(p);
  const copiesText = (n: number) => (n === 1 ? "1 verified copy" : `${n} verified copies`);
  const selFolders = $derived(selectionFolders().length);
  /** Breadcrumb for folder-by-folder browsing: [{ name, rel }] from the source root down. */
  const crumbs = $derived(
    ui.folder ? ui.folder.split("/").map((name, i, parts) => ({ name, rel: parts.slice(0, i + 1).join("/") })) : [],
  );
  const fresh = $derived(files.filter((f) => !f.ingested).length);

  const FILTERS: { k: Filter; label: string; icon: string }[] = [
    { k: "media", label: "All media", icon: "sparkle" },
    { k: "photo", label: "Photos", icon: "photo" },
    { k: "video", label: "Video", icon: "video" },
    { k: "audio", label: "Audio", icon: "audio" },
    { k: "other", label: "Other", icon: "file" },
  ];

  const kindIcon = (k: string) => (k === "raw" || k === "photo" ? "photo" : k === "video" ? "video" : k === "audio" ? "audio" : "file");

  async function openFolder() {
    const p = await open({ directory: true, multiple: false });
    if (typeof p === "string") {
      if (!settings.sources.includes(p)) settings.sources.push(p);
      openSource(p);
    }
  }
</script>

<svelte:window onkeydown={onKey} />

<section class="browser">
  <header class="toolbar drag" data-tauri-drag-region>
    <div class="title" data-tauri-drag-region>
      {#if ui.source}
        {#if !isRecursive(ui.source)}
          <span class="nav nodrag">
            <button class="btn ghost icon" title="Back (⌘[)" disabled={!ui.back.length} onclick={() => goBack()} aria-label="Back">‹</button>
            <button class="btn ghost icon" title="Forward (⌘])" disabled={!ui.forward.length} onclick={() => goForward()} aria-label="Forward">›</button>
          </span>
        {/if}
        {#if scan && !scan.recursive && crumbs.length}
          <button class="crumb nodrag" onclick={() => showFolder("")}>{sourceName(ui.source)}</button>
          {#each crumbs as c, k (c.rel)}
            <span class="crumb-sep">›</span>
            {#if k === crumbs.length - 1}<span class="src">{c.name}</span>{:else}<button class="crumb nodrag" onclick={() => showFolder(c.rel)}>{c.name}</button>{/if}
          {/each}
        {:else}
          <span class="src">{sourceName(ui.source)}</span>
        {/if}
        {#if vol?.hint}<span class="hint">{vol.hint}</span>{/if}
        {#if safety && safety.files}
          {#if safety.ready}
            <span class="safe ok" title="Every photo, video and audio file here has {safety.needed} or more checksum-verified copies that are still in place (or on a drive that isn't connected)."><Icon name="check" size={11} stroke={2.6} /> {safeLabel(vol)}</span>
          {:else}
            <span class="safe warn" title="Needs {safety.needed} verified {safety.needed === 1 ? 'copy' : 'copies'} of every media file (Settings › Cards & automation). {safety.fresh} not ingested yet.">{safety.short} of {safety.files} not backed up</span>
          {/if}
        {/if}
        {#if vol?.kind !== "camera"}
          <label class="card-toggle nodrag" title="Scan everything at once and treat it like a camera card: new files are pre-selected and it can auto-ingest. Use for camera SSDs and recorders, not big drives.">
            <button class="switch" role="switch" aria-checked={isRecursive(ui.source)} class:on={isRecursive(ui.source)} onclick={() => ui.source && setTreatAsCard(ui.source, !isRecursive(ui.source))} aria-label="Treat as card"></button>
            <span class="lbl">Treat as card</span>
          </label>
        {/if}
        <button class="btn ghost icon nodrag" title="Rescan" onclick={() => rescan()}>
          <span class:spin={ui.scanning}><Icon name="refresh" size={14} /></span>
        </button>
      {:else}
        <span class="src muted">No source</span>
      {/if}
    </div>
    <div class="spacer" data-tauri-drag-region></div>
    <div class="search nodrag">
      <Icon name="search" size={14} />
      <input type="search" placeholder="Filter by name" bind:value={ui.search} spellcheck="false" />
    </div>
    <div class="seg nodrag">
      <button class:on={settings.view === "grid"} title="Grid" onclick={() => (settings.view = "grid")}><Icon name="grid" size={14} /></button>
      <button class:on={settings.view === "list"} title="List" onclick={() => (settings.view = "list")}><Icon name="list" size={14} /></button>
    </div>
  </header>

  {#if scan}
    <div class="filters">
      <div class="seg">
        {#each FILTERS as f (f.k)}
          <button class:on={ui.filter === f.k} onclick={() => (ui.filter = f.k)} disabled={f.k !== "media" && !filterCounts[f.k]} title={f.label} aria-label="{f.label}, {filterCounts[f.k]}">
            <Icon name={f.icon} size={13} />
            <span class="lbl">{f.label}</span>
            <span class="n">{filterCounts[f.k]}</span>
          </button>
        {/each}
      </div>
      <label class="chk" title="Show only files that have not been ingested before">
        <button class="switch" role="switch" aria-checked={ui.onlyNew} class:on={ui.onlyNew} onclick={() => (ui.onlyNew = !ui.onlyNew)} aria-label="Only new"></button>
        <span class="lbl">New only</span>
      </label>
      <select bind:value={ui.flagFilter} class="sort" title="Filter by pick/reject and rating">
        <option value="all">All flags</option>
        <option value="picks">Picks only</option>
        <option value="norejects">Hide rejects</option>
        <option value="rated">Rated only</option>
      </select>
      <div class="right">
      <select bind:value={ui.sort} class="sort" title="Sort by">
        <option value="name">Name</option>
        <option value="date">Date</option>
        <option value="size">Size</option>
        <option value="type">Type</option>
      </select>
      <button class="btn ghost icon" title="Reverse order" onclick={() => (ui.sortDesc = !ui.sortDesc)}>{ui.sortDesc ? "↓" : "↑"}</button>
      {#if settings.view === "grid"}
        <input class="zoom" type="range" min="110" max="420" step="2" bind:value={settings.tile} title="Thumbnail size (+/−)" aria-label="Thumbnail size" />
      {/if}
      </div>
    </div>
  {/if}

  {#if vol?.note}
    <div class="source-note" role="note"><Icon name="warn" size={14} /><span>{vol.note}</span></div>
  {/if}
  <div class="viewport" bind:this={el} onscroll={() => el && (scrollTop = el.scrollTop)} onmousedown={onBgDown} role="listbox" tabindex="0" aria-multiselectable="true" aria-label="Files" aria-activedescendant={focusIndex >= 0 ? `item-${focusIndex}` : undefined}>
    {#if !ui.source}
      <div class="placeholder">
        <div class="hero"><Icon name="card" size={44} stroke={1.2} /></div>
        <h2>Insert a card to begin</h2>
        <p>SD, CFexpress, CFast, SSDs and cameras are detected automatically and opened here.<br />New files are pre-selected, so you can ingest with one click.</p>
        <button class="btn" onclick={openFolder}><Icon name="folder" size={14} /> Open a folder…</button>
      </div>
    {:else if ui.scanning && !scan}
      <div class="placeholder"><div class="spinner"></div><p>Reading storage media…</p></div>
    {:else if ui.scanError}
      <div class="placeholder"><Icon name="warn" size={28} /><p>{ui.scanError}</p></div>
    {:else if scan && !files.length && !folderTiles.length}
      <div class="placeholder">
        <p>
          {#if ui.showSelected}Nothing is selected.
          {:else if ui.onlyNew}Everything here has already been ingested.
          {:else}No files match.{/if}
        </p>
      </div>
    {:else}
      {#if folderTiles.length}
        <nav class="folders" bind:clientHeight={fh} aria-label="Folders">
          {#each folderTiles as d (d.rel)}
            <button class="folder-tile" onclick={() => showFolder(d.rel)} title="Open {d.name}">
              <Icon name="folder" size={18} />
              <span>{d.name}</span>
            </button>
          {/each}
        </nav>
      {/if}
      {#if settings.view === "list"}
        <div class="list-head" style="top:0">
          <span class="c-name">Name</span><span class="c-type">Type</span><span class="c-size">Size</span><span class="c-date">Date</span><span class="c-dir">Folder</span><span class="c-st">Status</span>
        </div>
      {/if}
      <div class="canvas" style="height:{totalH}px">
        {#each slice as { f, i } (f.path)}
          {@const p = pos(i)}
          {#if settings.view === "grid"}
            <div
              class="tile"
              class:rejected={ratingOf(f.path).flag === "reject"}
              class:sel={selection.has(f.path)}
              class:focus={ui.focus === f.path}
              style="transform:translate({p.x}px,{p.y}px);width:{tileW}px"
              onclick={(e) => clickItem(e, f, i)}
              ondblclick={() => (ui.viewer = ui.focus = f.path)}
              role="option"
              id="item-{i}"
              aria-label={describe(f)}
              aria-selected={selection.has(f.path)}
              tabindex="-1"
              onkeydown={() => {}}
            >
              <div class="thumb" style="height:{thumbH}px">
                {#if f.kind !== "other" && f.kind !== "sidecar" && !failed.has(f.path)}
                  <img
                    src={thumbUrl(f.path)}
                    alt=""
                    decoding="async"
                    draggable="false"
                    class:loaded={loaded.has(f.path)}
                    onload={() => loaded.add(f.path)}
                    onerror={() => failed.add(f.path)}
                  />
                {:else}
                  <div class="kind-ico"><Icon name={kindIcon(f.kind)} size={34} stroke={1.2} /></div>
                {/if}
                <span class="ext {f.kind}">{f.ext.toUpperCase() || "—"}</span>
                {#if f.pair}<span class="pair" title="Paired with {f.pair}">+{f.pair.split(".").pop()?.toUpperCase()}</span>{/if}
                {#if f.ingested}<span class="done" class:safe-copies={f.copies >= settings.safeCopies} title="Ingested before · {copiesText(f.copies)}"><Icon name="download" size={10} stroke={2.4} />{#if tileW >= 150}Ingested{/if}</span>{/if}
                {#if ratingOf(f.path).flag === "reject"}<span class="flag reject" title="Rejected (X)">✕</span>{:else if ratingOf(f.path).flag === "pick"}<span class="flag pick" title="Pick (P)">⚑</span>{/if}
                {#if ratingOf(f.path).stars}<span class="stars" class:cam={fromCam(f.path)} title="{ratingOf(f.path).stars} stars{fromCam(f.path) ? ', set in the camera' : ''}">{"★".repeat(ratingOf(f.path).stars)}</span>{/if}
                <button class="check" onclick={(e) => toggle(e, f, i)} aria-label="Toggle selection" tabindex="-1">
                  {#if selection.has(f.path)}<Icon name="check" size={12} stroke={2.6} />{/if}
                </button>
              </div>
              <div class="cap">
                <div class="fname" title={f.rel}>{f.name}</div>
                <div class="fmeta">{bytes(f.size)} · {shortDateTime(f.mtime)}</div>
              </div>
            </div>
          {:else}
            <div
              class="row"
              class:sel={selection.has(f.path)}
              class:focus={ui.focus === f.path}
              class:odd={i % 2 === 1}
              style="transform:translateY({p.y}px)"
              onclick={(e) => clickItem(e, f, i)}
              ondblclick={() => (ui.viewer = ui.focus = f.path)}
              role="option"
              id="item-{i}"
              aria-label={describe(f)}
              aria-selected={selection.has(f.path)}
              tabindex="-1"
              onkeydown={() => {}}
            >
              <span class="c-name">
                <button class="check small" onclick={(e) => toggle(e, f, i)} aria-label="Toggle selection" tabindex="-1">
                  {#if selection.has(f.path)}<Icon name="check" size={10} stroke={2.6} />{/if}
                </button>
                <span class="kind {f.kind}"><Icon name={kindIcon(f.kind)} size={13} /></span>
                <span class="nm">{f.name}</span>
                {#if ratingOf(f.path).flag === "pick"}<span class="flag-l pick">⚑</span>{:else if ratingOf(f.path).flag === "reject"}<span class="flag-l reject">✕</span>{/if}
                {#if ratingOf(f.path).stars}<span class="stars-l" title={fromCam(f.path) ? "Set in the camera" : undefined}>{"★".repeat(ratingOf(f.path).stars)}</span>{/if}
                {#if f.sidecars.length}<span class="side" title={f.sidecars.map((s) => s.split(/[\\/]/).pop()).join(", ")}>+{f.sidecars.length}</span>{/if}
              </span>
              <span class="c-type">{f.ext.toUpperCase()}</span>
              <span class="c-size">{bytes(f.size)}</span>
              <span class="c-date">{dateTime(f.mtime)}</span>
              <span class="c-dir">{f.rel.includes("/") ? f.rel.slice(0, f.rel.lastIndexOf("/")) : "/"}</span>
              <span class="c-st">{#if f.ingested}<span class={f.copies >= settings.safeCopies ? "ok" : "short"} title={copiesText(f.copies)}>✓ {f.copies} {f.copies === 1 ? "copy" : "copies"}</span>{:else}<span class="new">New</span>{/if}</span>
            </div>
          {/if}
        {/each}
        {#if marquee}
          <div
            class="marquee"
            style="left:{Math.min(marquee.x0, marquee.x1)}px;top:{Math.min(marquee.y0, marquee.y1)}px;width:{Math.abs(marquee.x1 - marquee.x0)}px;height:{Math.abs(marquee.y1 - marquee.y0)}px"
          ></div>
        {/if}
      </div>
    {/if}
  </div>

  {#if scan}
    <footer class="status">
      <span>{files.length} items</span>
      {#if fresh && fresh !== files.length}<span class="dot">·</span><span class="new-n">{fresh} new</span>{/if}
      <span class="dot">·</span>
      <span class:hl={sel.total > 0}>{sel.total} selected{sel.total ? ` (${bytes(sel.size)})` : ""}</span>
      {#if selFolders > 1 || ui.showSelected}
        <span class="dot">·</span>
        <button class="link" onclick={() => (ui.showSelected = !ui.showSelected)} title="List every selected file, wherever it is">
          {ui.showSelected ? "Back to folder" : `in ${selFolders} folders · show`}
        </button>
      {/if}
      <div class="spacer"></div>
      <span class="hints">
        <span class="kbd">Space</span> preview <span class="kbd">0</span>–<span class="kbd">5</span> rate <span class="kbd">P</span> pick <span class="kbd">X</span> reject <span class="kbd">N</span> select new <span class="kbd">⌘↩</span> ingest
      </span>
    </footer>
  {/if}
</section>

<style>
  .browser {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    /* Never paint over the inspector; children size themselves against this width. */
    overflow: hidden;
    container-type: inline-size;
    background: var(--bg);
  }
  .toolbar {
    height: var(--titlebar);
    flex: none;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 12px 0 14px;
    border-bottom: 1px solid var(--line);
  }
  .nodrag,
  .toolbar button,
  .toolbar input {
    -webkit-app-region: no-drag;
  }
  .title {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .src {
    font-weight: 650;
    font-size: 14px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .flag,
  .stars {
    position: absolute;
    font-size: 11px;
    line-height: 1;
    padding: 3px 5px;
    border-radius: 4px;
    background: rgba(0, 0, 0, 0.6);
  }
  .flag {
    top: 6px;
    left: 50%;
    transform: translateX(-50%);
  }
  .flag.pick {
    color: var(--ok);
  }
  .flag.reject {
    color: var(--err);
  }
  .stars {
    bottom: 6px;
    left: 6px;
    color: var(--accent);
    letter-spacing: 1px;
  }
  .pair ~ .stars {
    bottom: 24px;
  }
  .tile.rejected .thumb {
    opacity: 0.45;
  }
  .flag-l,
  .stars-l {
    font-size: 11px;
    margin-left: 6px;
  }
  .flag-l.pick {
    color: var(--ok);
  }
  .flag-l.reject {
    color: var(--err);
  }
  .stars-l {
    color: var(--accent);
  }
  .source-note {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    margin: 8px 14px 0;
    padding: 8px 12px;
    border-radius: 8px;
    background: var(--accent-soft);
    color: var(--text-2);
    font-size: 12px;
    line-height: 1.45;
  }
  .source-note :global(svg) {
    flex: none;
    margin-top: 1px;
    color: var(--accent);
  }
  .safe {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 11px;
    font-weight: 600;
    padding: 1px 8px;
    border-radius: 9px;
    white-space: nowrap;
  }
  .safe.ok {
    color: var(--ok);
    background: var(--ok-soft);
  }
  .safe.warn {
    color: var(--accent);
    background: var(--accent-soft);
  }
  .stars.cam::after {
    content: " ◉";
    font-size: 8px;
    vertical-align: 2px;
    opacity: 0.8;
  }
  .c-st .short {
    color: var(--accent);
  }
  .nav {
    display: inline-flex;
    gap: 2px;
  }
  .nav .btn {
    font-size: 18px;
    line-height: 1;
    width: 24px;
  }
  .card-toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 11.5px;
    color: var(--muted);
    white-space: nowrap;
  }
  .folders {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    padding: 14px 14px 4px;
  }
  .folder-tile {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    max-width: 260px;
    padding: 8px 12px;
    border-radius: 8px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    color: var(--text-2);
    font-size: 12.5px;
  }
  .folder-tile span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .folder-tile:hover {
    border-color: var(--accent);
    color: var(--text);
  }
  .link {
    background: none;
    border: 0;
    padding: 0;
    font: inherit;
    color: var(--accent);
    cursor: pointer;
  }
  .crumb {
    background: none;
    border: 0;
    padding: 0;
    font: inherit;
    font-size: 14px;
    color: var(--muted);
    cursor: pointer;
    white-space: nowrap;
  }
  .crumb:hover {
    color: inherit;
    text-decoration: underline;
  }
  .crumb-sep {
    color: var(--muted);
    margin: 0 -3px;
  }
  .muted {
    color: var(--muted);
    font-weight: 500;
  }
  .hint {
    font-size: 11px;
    color: var(--accent);
    background: var(--accent-soft);
    padding: 1px 7px;
    border-radius: 9px;
    white-space: nowrap;
  }
  .spin {
    display: inline-flex;
    animation: spin 0.9s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .spacer {
    flex: 1;
    align-self: stretch;
  }
  .search {
    display: flex;
    align-items: center;
    gap: 6px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: 6px;
    padding: 0 8px;
    color: var(--muted);
    flex: 0 1 200px;
    min-width: 110px;
  }
  .search input {
    border: 0;
    background: transparent;
    padding: 5px 0;
    box-shadow: none;
  }
  .filters {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 12px;
    padding: 8px 14px;
    border-bottom: 1px solid var(--line);
    flex: none;
  }
  .filters .n {
    font-size: 10.5px;
    color: var(--muted);
    margin-left: 2px;
  }
  .filters button:disabled {
    opacity: 0.35;
  }
  .chk {
    display: flex;
    align-items: center;
    gap: 7px;
    color: var(--text-2);
    white-space: nowrap;
  }
  .sort {
    width: auto;
    padding: 3px 6px;
  }
  .zoom {
    width: 90px;
    accent-color: var(--accent);
  }
  .filters .right {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
  }
  .filters > * {
    flex: none;
  }
  /* Narrow windows: icons + counts only (names stay in the tooltip and for screen readers). */
  @container (max-width: 980px) {
    .filters .seg .lbl {
      display: none;
    }
    .filters .seg button {
      padding: 0 7px;
    }
  }
  @container (max-width: 760px) {
    .card-toggle .lbl,
    .safe,
    .hint {
      display: none;
    }
    .zoom {
      width: 64px;
    }
  }
  .viewport {
    flex: 1;
    overflow-y: auto;
    overflow-x: hidden;
    position: relative;
    outline: none;
    min-height: 0;
  }
  .canvas {
    position: relative;
  }
  .tile {
    position: absolute;
    top: 0;
    left: 0;
    border-radius: var(--radius);
    padding: 0;
    will-change: transform;
    contain: layout paint;
  }
  .thumb {
    position: relative;
    border-radius: var(--radius);
    background: var(--thumb-bg);
    overflow: hidden;
    display: grid;
    place-items: center;
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.04);
  }
  .thumb img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
    opacity: 0;
    transition: opacity 0.18s;
  }
  .thumb img.loaded {
    opacity: 1;
  }
  .kind-ico {
    color: var(--thumb-ico);
  }
  .tile.sel .thumb {
    box-shadow: 0 0 0 2px var(--accent);
  }
  .tile.focus .thumb {
    box-shadow: 0 0 0 2px var(--accent), 0 0 0 5px var(--accent-soft);
  }
  .tile:not(.sel).focus .thumb {
    box-shadow: 0 0 0 2px var(--line-2);
  }
  .ext {
    position: absolute;
    left: 6px;
    top: 6px;
    font-size: 9.5px;
    font-weight: 750;
    letter-spacing: 0.04em;
    padding: 1px 5px;
    border-radius: 4px;
    background: rgba(0, 0, 0, 0.62);
    color: #ddd;
    backdrop-filter: blur(6px);
  }
  .ext.raw {
    color: var(--raw);
  }
  .ext.video {
    color: var(--vid);
  }
  .ext.audio {
    color: var(--aud);
  }
  .pair {
    position: absolute;
    left: 6px;
    bottom: 6px;
    font-size: 9px;
    font-weight: 700;
    padding: 1px 4px;
    border-radius: 4px;
    background: rgba(0, 0, 0, 0.6);
    color: var(--muted);
  }
  /* A label, not a round tick: that would look like a second selection mark. */
  .done {
    position: absolute;
    right: 6px;
    bottom: 6px;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-size: 9.5px;
    font-weight: 650;
    padding: 2px 5px;
    border-radius: 4px;
    background: rgba(0, 0, 0, 0.62);
    color: #ddd;
    backdrop-filter: blur(6px);
  }
  .done.safe-copies {
    color: #5fdc8a;
  }
  .check {
    position: absolute;
    right: 6px;
    top: 6px;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    border: 1.5px solid rgba(255, 255, 255, 0.7);
    background: rgba(0, 0, 0, 0.35);
    display: grid;
    place-items: center;
    opacity: 0;
    transition: opacity 0.1s;
    color: var(--accent-ink);
  }
  .tile:hover .check,
  .tile.sel .check {
    opacity: 1;
  }
  .tile.sel .check,
  .row.sel .check {
    background: var(--accent);
    border-color: var(--accent);
  }
  .check.small {
    position: static;
    width: 15px;
    height: 15px;
    opacity: 1;
    border-color: var(--line-2);
    flex: none;
  }
  .cap {
    padding: 6px 2px 0;
    height: 44px;
  }
  .fname {
    font-size: 12px;
    font-weight: 550;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tile.sel .fname {
    color: var(--accent);
  }
  .fmeta {
    font-size: 11px;
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
  }
  .marquee {
    position: absolute;
    border: 1px solid var(--accent);
    background: rgba(245, 166, 35, 0.1);
    border-radius: 3px;
    pointer-events: none;
  }

  /* list */
  .list-head,
  .row {
    display: grid;
    grid-template-columns: minmax(200px, 3fr) 70px 90px 140px minmax(100px, 2fr) 100px;
    align-items: center;
    gap: 10px;
    padding: 0 16px;
  }
  .list-head {
    position: sticky;
    z-index: 2;
    height: 28px;
    background: var(--bg);
    border-bottom: 1px solid var(--line);
    font-size: 11px;
    color: var(--muted);
    font-weight: 600;
  }
  .row {
    position: absolute;
    left: 0;
    right: 0;
    top: 0;
    height: 30px;
    font-size: 12px;
    color: var(--text-2);
  }
  .row.odd {
    background: var(--row-odd);
  }
  .row.sel {
    background: var(--accent-soft);
    color: var(--text);
  }
  .row.focus {
    box-shadow: inset 2px 0 0 var(--accent);
  }
  /* Keyboard focus in the file list: ring the current item, not the whole list. */
  .viewport:focus-visible {
    outline: none;
    box-shadow: inset 0 0 0 1px var(--focus);
  }
  .viewport:focus-visible .tile.focus .thumb {
    outline: 2px solid var(--focus);
    outline-offset: 2px;
  }
  .viewport:focus-visible .row.focus {
    outline: 2px solid var(--focus);
    outline-offset: -2px;
  }
  .row span {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .c-name {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .c-name .nm {
    color: var(--text);
  }
  .kind {
    display: inline-flex;
    color: var(--muted);
  }
  .kind.raw,
  .kind.photo {
    color: var(--raw);
  }
  .kind.video {
    color: var(--vid);
  }
  .kind.audio {
    color: var(--aud);
  }
  .side {
    font-size: 10px;
    color: var(--muted);
    border: 1px solid var(--line-2);
    border-radius: 4px;
    padding: 0 4px;
  }
  .c-size,
  .c-date {
    font-variant-numeric: tabular-nums;
  }
  .ok {
    color: var(--ok);
  }
  .new {
    color: var(--accent);
  }

  .placeholder {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    color: var(--muted);
    text-align: center;
    padding: 40px;
  }
  .placeholder h2 {
    margin: 6px 0 0;
    color: var(--text);
    font-size: 20px;
    font-weight: 650;
  }
  .placeholder p {
    margin: 0 0 8px;
    max-width: 440px;
  }
  .hero {
    width: 88px;
    height: 88px;
    border-radius: 22px;
    display: grid;
    place-items: center;
    color: var(--accent);
    background: radial-gradient(circle at 30% 20%, rgba(245, 166, 35, 0.22), rgba(245, 166, 35, 0.05));
    box-shadow: inset 0 0 0 1px rgba(245, 166, 35, 0.25);
  }
  .spinner {
    width: 26px;
    height: 26px;
    border-radius: 50%;
    border: 2.5px solid var(--line-2);
    border-top-color: var(--accent);
    animation: spin 0.8s linear infinite;
  }
  .status {
    flex: none;
    height: 28px;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 14px;
    border-top: 1px solid var(--line);
    font-size: 11.5px;
    color: var(--muted);
  }
  .status .hl {
    color: var(--text);
    font-weight: 550;
  }
  .new-n {
    color: var(--accent);
  }
  .hints {
    display: flex;
    gap: 5px;
    align-items: center;
  }
  .hints .kbd {
    margin-left: 6px;
  }
</style>
