<script lang="ts">
  import Icon from "./Icon.svelte";
  import { api } from "./api";
  import { bytes, eta, speed } from "./format";
  import { discardPending, resumePending, ui } from "./store.svelte";

  let open = $state(true);
  let expanded = $state<string | null>(null);

  const running = $derived(ui.jobs.filter((j) => j.status === "running"));
  const totalSpeed = $derived(running.reduce((a, j) => a + (j.progress?.speed ?? 0), 0));

  function dismiss(id: string) {
    const i = ui.jobs.findIndex((j) => j.id === id);
    if (i >= 0) ui.jobs.splice(i, 1);
  }
  /** Best hash list of a finished ingest to check against: ASC MHL, then classic MHL, then CSV. */
  function verifyList(reports: string[]): string {
    return reports.find((r) => /[\\/]ascmhl[\\/]/.test(r)) ?? reports.find((r) => r.endsWith(".mhl")) ?? reports[0];
  }

  function noteSummary(notes: string[]): string {
    const replaced = notes.filter((n) => n.startsWith("Replaced")).length;
    const kept = notes.length - replaced;
    const parts = [];
    if (replaced) parts.push(`Replaced ${replaced} damaged or unfinished earlier ${replaced === 1 ? "copy" : "copies"}`);
    if (kept) parts.push(`${kept} different same-name ${kept === 1 ? "file" : "files"} kept; new ${kept === 1 ? "copy" : "copies"} saved as _1`);
    return parts.join(" · ");
  }

  function clearDone() {
    ui.jobs = ui.jobs.filter((j) => j.status === "running");
    ui.tasks = ui.tasks.filter((t) => t.status === "running");
  }
</script>

{#if ui.jobs.length || ui.pending.length || ui.tasks.length}
  <div class="activity" class:open>
    <button class="bar" onclick={() => (open = !open)}>
      <span class="chev" class:rot={open}><Icon name="chevron" size={13} /></span>
      <span class="title">Activity</span>
      {#if ui.pending.length && !running.length}
        <span class="warn-t">{ui.pending.length} interrupted</span>
      {:else if running.length}
        <span class="live"><span class="dot"></span>{running.length} running · {speed(totalSpeed)}</span>
      {:else}
        <span class="muted">{ui.jobs.length} finished</span>
      {/if}
      <span class="spacer"></span>
      {#if ui.jobs.some((j) => j.status !== "running") || ui.tasks.some((t) => t.status !== "running")}
        <span
          class="clear"
          role="button"
          tabindex="0"
          onclick={(e) => {
            e.stopPropagation();
            clearDone();
          }}
          onkeydown={() => {}}>Clear finished</span
        >
      {/if}
    </button>
    {#if open}
      <div class="jobs">
        {#each ui.pending as r (r.job_id)}
          <div class="job interrupted">
            <div class="line1">
              <span class="st"><span class="bad"><Icon name="warn" size={14} /></span></span>
              <span class="label">{r.label.replace(/_/g, " · ")}</span>
              <span class="tag">interrupted</span>
              <span class="to">→ {r.destinations.map((d) => d.split(/[\\/]/).filter(Boolean).pop()).join(" + ")}</span>
              <span class="spacer"></span>
              <button class="btn" onclick={() => resumePending(r)}><Icon name="play" size={12} /> Resume</button>
              <button class="btn ghost" title="Forget this ingest and remove its unfinished files" onclick={() => discardPending(r)}>Discard</button>
            </div>
            <div class="line2">
              Stopped before finishing ({r.files.filter((f) => f.record).length} files{r.source_root ? ` from ${r.source_root}` : ""}). Resume copies only what is missing.
            </div>
          </div>
        {/each}
        {#each ui.tasks as t (t.id)}
          <div class="job {t.status}">
            <div class="line1">
              <span class="st">
                {#if t.status === "running"}<span class="spin"></span>
                {:else if t.status === "done"}<span class="ok"><Icon name="check" size={14} stroke={2.4} /></span>
                {:else if t.status === "failed"}<span class="bad"><Icon name="warn" size={14} /></span>
                {:else}<Icon name="stop" size={12} />{/if}
              </span>
              <span class="label">{t.label}</span>
              <span class="spacer"></span>
              {#if t.status === "running"}
                <span class="num">{t.done} / {t.total}</span>
                <button class="btn ghost icon danger" title="Stop making proxies" onclick={() => api.cancelProxies(t.id)}><Icon name="x" size={14} /></button>
              {:else}
                {#if t.folder}<button class="btn ghost" onclick={() => api.reveal(t.folder)}><Icon name="reveal" size={13} /> Show</button>{/if}
                <button class="btn ghost icon" title="Dismiss" onclick={() => (ui.tasks = ui.tasks.filter((x) => x.id !== t.id))}><Icon name="x" size={13} /></button>
              {/if}
            </div>
            {#if t.status === "running"}
              <div class="prog"><i class="copy" style="width:{t.total ? (t.done / t.total) * 100 : 0}%"></i></div>
              {#if t.current}<div class="line2"><span class="cur">{t.current}</span></div>{/if}
            {:else if t.errors.length}
              <ul class="errors">{#each t.errors as e, i (i)}<li>{e}</li>{/each}</ul>
            {/if}
          </div>
        {/each}
        {#each ui.jobs as j (j.id)}
          {@const p = j.progress}
          {@const copyPct = p && p.total ? (p.copied / p.total) * 100 : 0}
          {@const verPct = p && p.verify_total ? (p.verified / p.verify_total) * 100 : 0}
          <div class="job {j.status}">
            <div class="line1">
              <span class="st">
                {#if j.status === "running"}
                  {#if p?.paused}<Icon name="pause" size={13} />{:else}<span class="spin"></span>{/if}
                {:else if j.status === "done"}<span class="ok"><Icon name="check" size={14} stroke={2.4} /></span>
                {:else if j.status === "failed"}<span class="bad"><Icon name="warn" size={14} /></span>
                {:else}<Icon name="stop" size={12} />{/if}
              </span>
              <span class="label">{j.label}</span>
              {#if j.auto}<span class="tag">auto</span>{/if}
              <span class="to">→ {j.destinations.map((d) => d.split(/[\\/]/).filter(Boolean).pop()).join(" + ")}</span>
              <span class="spacer"></span>
              {#if j.status === "running"}
                <span class="num">{speed(p?.speed ?? 0)}</span>
                <span class="num muted">{eta(p?.eta ?? 0)}</span>
                <button class="btn ghost icon" title={p?.paused ? "Resume" : "Pause"} onclick={() => api.pauseIngest(j.id, !p?.paused)}>
                  <Icon name={p?.paused ? "play" : "pause"} size={13} />
                </button>
                <button class="btn ghost icon danger" title="Cancel" onclick={() => api.cancelIngest(j.id)}><Icon name="x" size={14} /></button>
              {:else}
                {#if j.done?.reports.length}
                  <button class="btn ghost" title="Re-read the copies and check them against this ingest's hash list" onclick={() => (ui.verify = { open: true, path: verifyList(j.done!.reports) })}><Icon name="shield" size={13} /> Verify</button>
                  <button class="btn ghost" onclick={() => api.reveal(j.done!.reports[0])}><Icon name="reveal" size={13} /> Report</button>
                {/if}
                <button class="btn ghost icon" title="Dismiss" onclick={() => dismiss(j.id)}><Icon name="x" size={13} /></button>
              {/if}
            </div>
            {#if j.status === "running"}
              <div class="prog">
                <i class="copy" style="width:{copyPct}%"></i>
                {#if p?.verify_total}<i class="ver" style="width:{verPct}%"></i>{/if}
              </div>
              <div class="line2">
                <span>{p?.files_done ?? 0} / {j.fileCount + 0} files</span>
                <span>· copied {bytes(p?.copied ?? 0)} of {bytes(j.bytes)}</span>
                {#if p?.verify_total}<span class="ver-t">· verified {Math.floor(verPct)}%</span>{/if}
                {#if p?.current.length}<span class="cur">· {p.current.join(", ")}</span>{/if}
              </div>
            {:else if j.done}
              <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
              <div class="line2" onclick={() => (expanded = expanded === j.id ? null : j.id)}>
                {#if j.status === "cancelled"}
                  Cancelled · {j.done.ok} completed before stopping
                {:else}
                  {j.done.ok} copied{j.done.skipped ? ` · ${j.done.skipped} skipped (already there)` : ""}{j.done.failed ? ` · ${j.done.failed} failed` : ""}
                  · {bytes(j.done.bytes)} in {j.done.seconds.toFixed(1)}s · avg {speed(j.done.seconds ? j.done.bytes / j.done.seconds : 0)}
                {/if}
                {#if j.done.errors.length || j.notes.length}<span class="more">{expanded === j.id ? "hide" : "details"}</span>{/if}
              </div>
              {#if j.notes.length}
                <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
                <div class="line2 notice" onclick={() => (expanded = expanded === j.id ? null : j.id)}>
                  {noteSummary(j.notes)}
                </div>
              {/if}
              {#if expanded === j.id && j.notes.length}
                <ul class="notes">
                  {#each j.notes as n, i (i)}<li>{n}</li>{/each}
                </ul>
              {/if}
              {#if expanded === j.id && j.done.errors.length}
                <ul class="errors">
                  {#each j.done.errors as e, i (i)}<li>{e}</li>{/each}
                </ul>
              {/if}
            {/if}
          </div>
        {/each}
      </div>
    {/if}
  </div>
{/if}

<style>
  .warn-t {
    color: var(--accent);
    font-size: 12px;
  }
  .activity {
    flex: none;
    border-top: 1px solid var(--line);
    background: var(--panel);
    max-height: 40%;
    display: flex;
    flex-direction: column;
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 30px;
    padding: 0 12px;
    font-size: 12px;
    width: 100%;
    text-align: left;
    flex: none;
  }
  .chev {
    display: inline-flex;
    transition: transform 0.15s;
    color: var(--muted);
  }
  .chev.rot {
    transform: rotate(90deg);
  }
  .title {
    font-weight: 650;
  }
  .live {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--accent);
  }
  .live .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
    animation: pulse 1.2s infinite;
  }
  @keyframes pulse {
    50% {
      opacity: 0.3;
    }
  }
  .muted {
    color: var(--muted);
  }
  .spacer {
    flex: 1;
  }
  .clear {
    color: var(--muted);
    font-size: 11.5px;
  }
  .clear:hover {
    color: var(--text);
  }
  .jobs {
    overflow-y: auto;
    padding: 0 12px 10px;
  }
  .job {
    padding: 9px 10px;
    border-radius: 8px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    margin-bottom: 6px;
  }
  .job.failed {
    border-color: rgba(255, 90, 79, 0.4);
  }
  .line1 {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .line1 .btn {
    height: 24px;
    font-size: 12px;
  }
  .line1 .btn.icon {
    width: 24px;
  }
  .st {
    display: inline-flex;
    width: 16px;
    justify-content: center;
  }
  .ok {
    color: var(--ok);
    display: inline-flex;
  }
  .bad {
    color: var(--err);
    display: inline-flex;
  }
  .spin {
    width: 12px;
    height: 12px;
    border-radius: 50%;
    border: 2px solid var(--line-2);
    border-top-color: var(--accent);
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .label {
    font-weight: 600;
    white-space: nowrap;
  }
  .tag {
    font-size: 10px;
    padding: 0 5px;
    border-radius: 4px;
    background: var(--accent-soft);
    color: var(--accent);
  }
  .to {
    color: var(--muted);
    font-size: 12px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .num {
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .prog {
    position: relative;
    height: 5px;
    border-radius: 3px;
    background: var(--line);
    overflow: hidden;
    margin: 8px 0 6px;
  }
  .prog i {
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    border-radius: 3px;
    transition: width 0.25s linear;
  }
  .prog .copy {
    background: var(--accent);
  }
  .prog .ver {
    background: var(--ok);
  }
  .line2 {
    font-size: 11.5px;
    color: var(--muted);
    display: flex;
    gap: 4px;
    flex-wrap: wrap;
    margin-top: 3px;
  }
  .ver-t {
    color: var(--ok);
  }
  .cur {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 300px;
  }
  .more {
    color: var(--info);
    margin-left: 6px;
  }
  .notice {
    color: var(--accent);
  }
  .notes {
    margin: 6px 0 0;
    padding-left: 18px;
    font-size: 11.5px;
    color: var(--text-2);
    max-height: 120px;
    overflow: auto;
    user-select: text;
  }
  .errors {
    margin: 6px 0 0;
    padding-left: 18px;
    font-size: 11.5px;
    color: var(--err);
    max-height: 120px;
    overflow: auto;
    user-select: text;
  }
</style>
