<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "./Icon.svelte";
  import { api, type HistoryHit } from "./api";
  import { bytes, dateTime } from "./format";
  import { settings, ui } from "./store.svelte";

  // "Where is this clip?": search everything Ingestr has copied, and see where the copies are
  // and whether they are still there.
  let query = $state(ui.history.query);
  let hits = $state<HistoryHit[]>([]);
  let searching = $state(false);
  let error = $state("");
  let input: HTMLInputElement | undefined = $state();

  const LIMIT = 200;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let seq = 0;

  async function search(q: string) {
    const mine = ++seq;
    searching = true;
    error = "";
    try {
      const r = await api.searchHistory(q, LIMIT);
      if (mine === seq) hits = r;
    } catch (e) {
      if (mine === seq) error = String(e);
    } finally {
      if (mine === seq) searching = false;
    }
  }

  $effect(() => {
    const q = query;
    clearTimeout(timer);
    timer = setTimeout(() => search(q), 180);
  });

  onMount(() => input?.focus());

  function close() {
    ui.history = { open: false, query: "" };
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    }
  }

  const STATE: Record<string, { label: string; cls: string; tip: string }> = {
    present: { label: "There", cls: "ok", tip: "Found at this path with the right size" },
    offline: { label: "Drive not connected", cls: "off", tip: "The drive or share isn't connected right now; the copy should still be on it" },
    missing: { label: "Missing", cls: "bad", tip: "The drive is connected but the file isn't there any more (deleted, moved or renamed)" },
    changed: { label: "Changed", cls: "bad", tip: "A file is there, but with a different size: not the copy that was made" },
  };

  const safe = (h: HistoryHit) => h.copies.filter((c) => c.verified && (c.state === "present" || c.state === "offline")).length;
  // History times are local "YYYY-MM-DDTHH:MM:SS"
  const when = (s: string) => (s ? dateTime(new Date(s).getTime()) : "—");
</script>

<svelte:window onkeydown={onKey} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="scrim" onclick={close}>
  <div class="modal" onclick={(e) => e.stopPropagation()} role="dialog" tabindex="-1" aria-modal="true" aria-label="Find in ingest history">
    <h2><Icon name="search" size={17} /> Where is this clip?</h2>
    <p class="muted">Everything Ingestr has copied, and where the copies are. Copies on drives that aren't connected are listed too.</p>

    <div class="search">
      <Icon name="search" size={14} />
      <input bind:this={input} type="search" placeholder="File name, e.g. C0042 or IMG_1234" bind:value={query} spellcheck="false" aria-label="File name" />
      {#if searching}<span class="spin" aria-hidden="true"></span>{/if}
    </div>

    {#if error}
      <p class="err"><Icon name="warn" size={13} /> {error}</p>
    {:else if !hits.length && !searching}
      <p class="note">{query.trim() ? `Nothing named like "${query.trim()}" has been ingested.` : "Nothing has been ingested yet."}</p>
    {/if}

    <ul class="hits">
      {#each hits as h, i (h.name + h.size + h.mtime + i)}
        {@const n = safe(h)}
        <li>
          <div class="head">
            <span class="name" title={h.name}>{h.name}</span>
            <span class="meta">{bytes(h.size)} · shot {dateTime(h.mtime * 1000)} · ingested {when(h.ingested_at)}</span>
            <span class="count" class:short={n < settings.safeCopies} title="Verified copies still in place (or on a drive that isn't connected)">{n} verified</span>
          </div>
          <ul class="copies">
            {#each h.copies as c (c.path)}
              {@const st = STATE[c.state] ?? STATE.offline}
              <li>
                <span class="state {st.cls}" title={st.tip}>{st.label}</span>
                <!-- truncated from the left; the mark keeps the leading "/" where it belongs -->
                <span class="path" title={c.path}>{"\u200e" + c.path + "\u200e"}</span>
                {#if !c.verified}<span class="unv" title="This copy wasn't checked against the card by checksum">not verified</span>{/if}
                {#if c.state === "present"}
                  <button class="btn ghost icon" title="Show in {ui.tools.platform === 'macos' ? 'Finder' : 'file manager'}" aria-label="Show {c.path}" onclick={() => api.reveal(c.path)}><Icon name="reveal" size={13} /></button>
                {/if}
              </li>
            {:else}
              <li class="note">No copy paths recorded.</li>
            {/each}
          </ul>
        </li>
      {/each}
    </ul>
    {#if hits.length === LIMIT}<p class="note">Showing the {LIMIT} most recent matches. Type more of the name to narrow it down.</p>{/if}

    <div class="foot">
      <button class="btn" onclick={close}>Close</button>
    </div>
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
    width: 720px;
    max-width: calc(100vw - 40px);
    height: min(640px, calc(100vh - 40px));
    display: flex;
    flex-direction: column;
    background: var(--panel);
    border: 1px solid var(--line-2);
    border-radius: 12px;
    padding: 20px 22px 16px;
    box-shadow: 0 30px 80px var(--shadow);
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
    margin: 6px 0 14px;
  }
  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    border-radius: 7px;
    padding: 0 10px;
    color: var(--muted);
  }
  .search input {
    border: 0;
    background: transparent;
    padding: 8px 0;
    box-shadow: none;
  }
  .spin {
    width: 12px;
    height: 12px;
    border: 2px solid var(--line-2);
    border-top-color: var(--accent);
    border-radius: 50%;
    animation: r 0.8s linear infinite;
    flex: none;
  }
  @keyframes r {
    to {
      transform: rotate(360deg);
    }
  }
  .hits {
    list-style: none;
    margin: 12px 0 0;
    padding: 0;
    overflow-y: auto;
    flex: 1;
    min-height: 0;
  }
  .hits > li {
    padding: 10px 2px;
    border-bottom: 1px solid var(--line);
  }
  .head {
    display: flex;
    align-items: baseline;
    gap: 10px;
    min-width: 0;
  }
  .name {
    font-weight: 650;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    user-select: text;
  }
  .meta {
    font-size: 11.5px;
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    flex: 1;
  }
  .count {
    font-size: 11px;
    font-weight: 600;
    color: var(--ok);
    white-space: nowrap;
  }
  .count.short {
    color: var(--accent);
  }
  .copies {
    list-style: none;
    margin: 6px 0 0;
    padding: 0;
  }
  .copies li {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    min-height: 24px;
  }
  .state {
    flex: none;
    width: 118px;
    font-size: 10.5px;
    font-weight: 600;
  }
  .state.ok {
    color: var(--ok);
  }
  .state.off {
    color: var(--muted);
  }
  .state.bad {
    color: var(--err);
  }
  .path {
    flex: 1;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    direction: rtl;
    text-align: left;
    color: var(--text-2);
    user-select: text;
  }
  .unv {
    font-size: 10.5px;
    color: var(--accent);
    white-space: nowrap;
  }
  .note {
    font-size: 12px;
    color: var(--muted);
  }
  .err {
    color: var(--err);
    font-size: 12.5px;
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .foot {
    display: flex;
    justify-content: flex-end;
    padding-top: 12px;
  }
</style>
