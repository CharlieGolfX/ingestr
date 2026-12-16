<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import { api, type VerifyProgress, type VerifyResult } from "./api";
  import { bytes } from "./format";
  import { ui } from "./store.svelte";

  let running = $state(false);
  let progress = $state<VerifyProgress | null>(null);
  let result = $state<VerifyResult | null>(null);
  let error = $state("");

  const pct = $derived(progress && progress.bytes_total ? Math.min(100, (progress.bytes_done / progress.bytes_total) * 100) : 0);
  const problems = $derived(result ? result.changed.length + result.missing.length : 0);

  onMount(() => {
    const un = listen<VerifyProgress>("verify-progress", (e) => {
      if (running) progress = e.payload;
    });
    if (ui.verify.path) start(ui.verify.path);
    return () => {
      un.then((f) => f());
      if (running) api.cancelVerify();
    };
  });

  async function pickFile() {
    const p = await open({
      multiple: false,
      title: "Choose a hash list to check against",
      filters: [{ name: "Hash lists", extensions: ["mhl", "csv"] }],
    });
    if (typeof p === "string") start(p);
  }

  async function pickFolder() {
    const p = await open({ directory: true, multiple: false, title: "Choose a copied folder (with an ascmhl folder inside)" });
    if (typeof p === "string") start(p);
  }

  async function start(path: string) {
    running = true;
    error = "";
    result = null;
    progress = null;
    try {
      result = await api.verifyBackup(path);
    } catch (e) {
      error = String(e);
    } finally {
      running = false;
    }
  }

  function close() {
    if (running) api.cancelVerify();
    ui.verify = { open: false, path: "" };
  }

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
  <div class="modal" onclick={(e) => e.stopPropagation()} role="dialog" tabindex="-1" aria-modal="true" aria-label="Verify backup">
    <h2><Icon name="shield" size={17} /> Verify backup</h2>
    <p class="muted">Re-reads every file listed in a hash list and checks it still matches. Use it on a backup weeks or months later, or on a copy someone sent you.</p>

    {#if !running && !result}
      <div class="pick">
        <button class="btn primary" onclick={pickFile}><Icon name="file" size={13} /> Choose MHL or CSV…</button>
        <button class="btn" onclick={pickFolder}><Icon name="folder" size={13} /> Choose copied folder…</button>
      </div>
      <p class="note">Works with ASC MHL (the <code>ascmhl</code> folder), classic MHL files from Ingestr, Silverstack, ShotPut, Hedge and others, and Ingestr's CSV reports.</p>
    {/if}

    {#if error}
      <p class="err"><Icon name="warn" size={13} /> {error}</p>
    {/if}

    {#if running}
      <div class="prog" role="progressbar" aria-valuenow={Math.round(pct)} aria-valuemin={0} aria-valuemax={100}><i style="width:{pct}%"></i></div>
      <p class="line">
        {progress?.files_done ?? 0} / {progress?.files_total ?? "…"} files · {bytes(progress?.bytes_done ?? 0)} of {bytes(progress?.bytes_total ?? 0)}
      </p>
      {#if progress?.current}<p class="cur" title={progress.current}>{progress.current}</p>{/if}
    {/if}

    {#if result}
      <div class="summary" class:good={!problems && !result.cancelled} class:bad={problems > 0}>
        {#if result.cancelled}
          <Icon name="stop" size={15} /> Stopped after {result.ok + problems} of {result.files_total} files
        {:else if problems}
          <Icon name="warn" size={15} /> {problems} of {result.files_total} files don't match
        {:else}
          <Icon name="check" size={15} stroke={2.4} /> All {result.ok} files match
        {/if}
      </div>
      <div class="kv"><span>Checked</span><span>{result.base}</span></div>
      <div class="kv"><span>List</span><span>{result.kind} · {result.list.split(/[\\/]/).pop()}</span></div>
      <div class="kv"><span>Result</span><span>{result.ok} match · {result.changed.length} changed · {result.missing.length} missing{result.unsupported ? ` · ${result.unsupported} with an unknown checksum type` : ""} · {result.seconds.toFixed(1)}s</span></div>
      {#if problems}
        <ul class="problems">
          {#each result.missing as m (m)}<li><b>Missing</b> {m}</li>{/each}
          {#each result.changed as c (c.path)}<li><b>Changed</b> {c.path} <small>({c.reason})</small></li>{/each}
        </ul>
      {/if}
    {/if}

    <footer>
      {#if result || error}<button class="btn" onclick={() => ((result = null), (error = ""))}>Check another…</button>{/if}
      <span class="spacer"></span>
      {#if running}
        <button class="btn" onclick={() => api.cancelVerify()}>Stop</button>
      {:else}
        <button class="btn primary" onclick={close}>Done</button>
      {/if}
    </footer>
  </div>
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.5);
    display: grid;
    place-items: center;
    z-index: 90;
  }
  .modal {
    width: 560px;
    max-width: calc(100vw - 40px);
    max-height: calc(100vh - 40px);
    overflow-y: auto;
    background: var(--panel);
    border: 1px solid var(--line-2);
    border-radius: 12px;
    padding: 20px 22px 16px;
    box-shadow: 0 30px 80px rgba(0, 0, 0, 0.6);
  }
  h2 {
    margin: 0;
    font-size: 17px;
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .muted {
    color: var(--muted);
    font-size: 12.5px;
    line-height: 1.45;
    margin: 6px 0 16px;
  }
  .pick {
    display: flex;
    gap: 10px;
  }
  .note {
    font-size: 11.5px;
    color: var(--muted);
    line-height: 1.45;
  }
  .note code {
    color: var(--text-2);
  }
  .err {
    color: var(--err);
    font-size: 12.5px;
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .prog {
    height: 6px;
    background: var(--panel-3);
    border-radius: 3px;
    overflow: hidden;
  }
  .prog i {
    display: block;
    height: 100%;
    background: var(--ok);
    transition: width 0.2s;
  }
  .line {
    font-size: 12px;
    color: var(--text-2);
    margin: 8px 0 2px;
  }
  .cur {
    font-size: 11px;
    color: var(--muted);
    margin: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .summary {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 600;
    font-size: 14px;
    padding: 10px 12px;
    border-radius: 8px;
    background: var(--panel-2);
    margin-bottom: 10px;
  }
  .summary.good {
    color: var(--ok);
    background: var(--ok-soft);
  }
  .summary.bad {
    color: var(--err);
    background: var(--err-soft);
  }
  .kv {
    display: grid;
    grid-template-columns: 70px 1fr;
    gap: 10px;
    font-size: 12px;
    padding: 5px 0;
    border-top: 1px solid var(--line);
  }
  .kv span:last-child {
    word-break: break-all;
    user-select: text;
  }
  .problems {
    margin: 10px 0 0;
    padding: 8px 10px 8px 26px;
    max-height: 180px;
    overflow-y: auto;
    background: var(--bg);
    border-radius: 6px;
    font-size: 11.5px;
    user-select: text;
  }
  .problems b {
    color: var(--err);
    font-weight: 600;
  }
  .problems small {
    color: var(--muted);
  }
  footer {
    display: flex;
    gap: 8px;
    margin-top: 18px;
  }
  .spacer {
    flex: 1;
  }
</style>
