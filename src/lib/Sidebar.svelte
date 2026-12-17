<script lang="ts">
  import { open } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import { bytes } from "./format";
  import type { Volume } from "./api";
  import { addDestination, cardSafety, currentScan, ejectVolume, enabledDestinations, ingestNew, isCard, isDevice, safeLabel, openFolder, openSource, scans, settings, ui } from "./store.svelte";

  const cards = $derived(ui.volumes.filter((v) => v.kind === "camera" || v.kind === "removable"));
  const network = $derived(ui.volumes.filter((v) => v.kind === "network"));
  const internal = $derived(ui.volumes.filter((v) => v.kind === "internal"));
  const scan = $derived(currentScan());
  const busy = (mount: string) => ui.jobs.some((j) => j.status === "running" && j.sourceRoot === mount);

  async function addFolder() {
    const p = await open({ directory: true, multiple: false, title: "Open a folder as source" });
    if (typeof p === "string") {
      if (!settings.sources.includes(p)) settings.sources.push(p);
      openSource(p);
    }
  }

  function removeSource(p: string) {
    settings.sources = settings.sources.filter((s) => s !== p);
  }

  function used(v: Volume) {
    return v.total ? Math.min(100, ((v.total - v.free) / v.total) * 100) : 0;
  }

  /** Parent of the current folder when browsing folder by folder ("" = source root). */
  const parent = $derived(ui.folder.includes("/") ? ui.folder.slice(0, ui.folder.lastIndexOf("/")) : "");

  function newCount(mount: string) {
    const s = scans[mount];
    return s ? s.files.filter((f) => !f.ingested && f.kind !== "other" && f.kind !== "sidecar").length : null;
  }
</script>

<aside class="sidebar">
  <div class="titlebar drag" data-tauri-drag-region></div>
  <div class="scroll">
    <div class="section">
      <div class="head">Cards & devices</div>
      {#each cards as v (v.id)}
        {@const n = newCount(v.mount)}
        {@const safe = isCard(v) && !busy(v.mount) ? cardSafety(v.mount) : null}
        <div
          class="vol"
          class:active={ui.source === v.mount}
          role="button"
          tabindex="0"
          onclick={() => openSource(v.mount)}
          onkeydown={(e) => e.key === "Enter" && openSource(v.mount)}
        >
          <span class="ico" class:cam={isCard(v)}><Icon name={isDevice(v) ? "phone" : isCard(v) ? "card" : "drive"} /></span>
          <div class="meta">
            <div class="name">
              <span class="label">{v.name}</span>
              {#if busy(v.mount)}<span class="pulse" title="Ingesting"></span>{/if}
              {#if n}<span class="badge">{n} new</span>{/if}
            </div>
            {#if isDevice(v)}
              <div class="sub" title="Connected over USB as a phone or camera (MTP/PTP), not as a drive">{v.hint ?? "Phone or camera"} · USB</div>
            {:else}
              <div class="sub">{v.hint ?? v.fs.toUpperCase()} · {bytes(v.total - v.free)} of {bytes(v.total)}</div>
              <div class="bar"><i style="width:{used(v)}%"></i></div>
            {/if}
            {#if safe?.ready}
              <div class="safety ok" title="Every photo, video and audio file has {safe.needed} or more checksum-verified copies">
                <Icon name="check" size={11} stroke={2.6} /> {safeLabel(v)}
              </div>
            {:else if safe && safe.files && safe.short < safe.files}
              <div class="safety warn" title="{safe.short} of {safe.files} files have fewer than {safe.needed} verified copies">
                Not backed up: {safe.short} of {safe.files} files
              </div>
            {/if}
          </div>
          {#if n && isCard(v) && !busy(v.mount) && enabledDestinations().length}
            <button
              class="eject go"
              title="Ingest the {n} new files from {v.name} now, without changing what's on screen"
              onclick={(e) => {
                e.stopPropagation();
                ingestNew(v);
              }}><Icon name="download" size={14} /></button
            >
          {/if}
          {#if v.ejectable}
            <button
              class="eject"
              title={isDevice(v) ? "Disconnect (lets other apps use the device; unplug afterwards)" : "Eject"}
              disabled={busy(v.mount)}
              onclick={(e) => {
                e.stopPropagation();
                ejectVolume(v);
              }}><Icon name="eject" size={14} /></button
            >
          {/if}
        </div>
      {:else}
        <div class="empty">
          <Icon name="card" size={20} />
          <span>Insert a card or connect a camera. It shows up here automatically.</span>
        </div>
      {/each}
    </div>

    {#if network.length}
      <div class="section">
        <div class="head">Network</div>
        {#each network as v (v.id)}
          <div class="vol small" class:active={ui.source === v.mount} role="button" tabindex="0" onclick={() => openSource(v.mount)} onkeydown={() => {}}>
            <span class="ico net"><Icon name="network" /></span>
            <div class="meta">
              <div class="name"><span class="label">{v.name}</span></div>
              <div class="sub">{v.fs} · {bytes(v.free)} free</div>
            </div>
            {#if !settings.destinations.some((d) => d.path === v.mount)}
              <button
                class="eject"
                title="Use as destination"
                onclick={(e) => {
                  e.stopPropagation();
                  addDestination(v.mount);
                }}><Icon name="plus" size={14} /></button
              >
            {/if}
          </div>
        {/each}
      </div>
    {/if}

    <div class="section">
      <div class="head">
        Locations
        <button class="add" title="Open a folder as source" onclick={addFolder}><Icon name="plus" size={13} /></button>
      </div>
      {#each settings.sources as p (p)}
        <div class="vol small" class:active={ui.source === p} role="button" tabindex="0" onclick={() => openSource(p)} onkeydown={() => {}}>
          <span class="ico"><Icon name="folder" /></span>
          <div class="meta">
            <div class="name"><span class="label">{p.split(/[\\/]/).filter(Boolean).pop()}</span></div>
            <div class="sub" title={p}>{p}</div>
          </div>
          <button
            class="eject"
            title="Remove from list"
            onclick={(e) => {
              e.stopPropagation();
              removeSource(p);
            }}><Icon name="x" size={12} /></button
          >
        </div>
      {/each}
      {#each internal as v (v.id)}
        <div class="vol small" class:active={ui.source === v.mount} role="button" tabindex="0" onclick={() => openSource(v.mount)} onkeydown={() => {}}>
          <span class="ico"><Icon name="drive" /></span>
          <div class="meta">
            <div class="name"><span class="label">{v.name}</span></div>
            <div class="sub">{bytes(v.free)} free</div>
          </div>
        </div>
      {/each}
    </div>

    {#if scan && !scan.recursive && (ui.folder || scan.folders.length)}
      <div class="section">
        <div class="head">Folders</div>
        {#if ui.folder}
          <button class="folder" onclick={() => openFolder(parent)} title="Up to {parent || 'the top level'}">
            <Icon name="folder" size={14} />
            <span class="label">.. (up one level)</span>
          </button>
        {/if}
        {#each scan.folders as f (f.rel)}
          <button class="folder" style="padding-left:22px" onclick={() => openFolder(f.rel)}>
            <Icon name="folder" size={14} />
            <span class="label">{f.name}</span>
          </button>
        {/each}
      </div>
    {:else if scan && scan.recursive && scan.folders.length > 1}
      <div class="section">
        <div class="head">Folders</div>
        {#each scan.folders as f (f.rel)}
          <button class="folder" class:active={ui.folder === f.rel} style="padding-left:{10 + f.depth * 12}px" onclick={() => openFolder(f.rel)}>
            <Icon name="folder" size={14} />
            <span class="label">{f.rel === "" ? "All media" : f.name}</span>
            <span class="count">{f.media}</span>
          </button>
        {/each}
      </div>
    {/if}
  </div>
</aside>

<style>
  .eject.go {
    color: var(--accent);
  }
  .sidebar {
    display: flex;
    flex-direction: column;
    background: var(--panel);
    border-right: 1px solid var(--line);
    min-width: 0;
    min-height: 0;
  }
  .titlebar {
    height: var(--titlebar);
    flex: none;
  }
  .scroll {
    overflow-y: auto;
    flex: 1;
    min-height: 0;
    overscroll-behavior: contain;
    padding: 0 8px 16px;
  }
  .section {
    margin-bottom: 14px;
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 11px;
    font-weight: 650;
    color: var(--muted);
    text-transform: uppercase;
    letter-spacing: 0.06em;
    padding: 6px 8px;
  }
  .add {
    color: var(--muted);
    border-radius: 4px;
    width: 20px;
    height: 20px;
    display: grid;
    place-items: center;
  }
  .add:hover {
    color: var(--text);
    background: var(--panel-3);
  }
  .vol {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px;
    border-radius: 8px;
    position: relative;
    outline: none;
  }
  .vol.small {
    padding: 6px 8px;
  }
  .vol:hover {
    background: var(--panel-2);
  }
  .vol.active {
    background: var(--panel-3);
    box-shadow: inset 0 0 0 1px var(--line-2);
  }
  .ico {
    width: 30px;
    height: 30px;
    border-radius: 7px;
    display: grid;
    place-items: center;
    background: var(--panel-3);
    color: var(--text-2);
    flex: none;
  }
  .small .ico {
    width: 24px;
    height: 24px;
    background: none;
  }
  .ico.cam {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .ico.net {
    color: var(--info);
  }
  .meta {
    flex: 1;
    min-width: 0;
  }
  .name {
    display: flex;
    align-items: center;
    gap: 6px;
    font-weight: 550;
  }
  .label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .safety {
    display: flex;
    align-items: center;
    gap: 4px;
    margin-top: 5px;
    font-size: 11px;
    font-weight: 600;
  }
  .safety.ok {
    color: var(--ok);
  }
  .safety.warn {
    color: var(--accent);
  }
  .sub {
    font-size: 11px;
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bar {
    height: 3px;
    border-radius: 2px;
    background: var(--line);
    margin-top: 5px;
    overflow: hidden;
  }
  .bar i {
    display: block;
    height: 100%;
    background: var(--text-2);
    opacity: 0.6;
  }
  .badge {
    font-size: 10px;
    font-weight: 650;
    color: var(--accent-ink);
    background: var(--accent);
    border-radius: 9px;
    padding: 0 6px;
    line-height: 16px;
    white-space: nowrap;
  }
  .pulse {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
    animation: pulse 1.2s infinite;
    flex: none;
  }
  @keyframes pulse {
    50% {
      opacity: 0.25;
    }
  }
  .eject {
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    border-radius: 6px;
    color: var(--muted);
    opacity: 0;
    flex: none;
  }
  .vol:hover .eject,
  .vol.active .eject {
    opacity: 1;
  }
  .eject:hover {
    background: var(--line-2);
    color: var(--text);
  }
  .eject:disabled {
    opacity: 0.3 !important;
  }
  .empty {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    color: var(--muted);
    font-size: 12px;
    padding: 10px 8px;
    border: 1px dashed var(--line-2);
    border-radius: 8px;
    margin: 0 2px;
  }
  .folder {
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    text-align: left;
    padding: 4px 10px;
    border-radius: 6px;
    color: var(--text-2);
    height: 26px;
  }
  .folder:hover {
    background: var(--panel-2);
  }
  .folder.active {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .folder .label {
    flex: 1;
  }
  .count {
    font-size: 11px;
    color: var(--muted);
  }
</style>
