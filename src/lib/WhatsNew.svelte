<script lang="ts">
  import { onMount } from "svelte";
  import { currentVersion, markSeen } from "./changelog";
  import { ui } from "./store.svelte";

  let button: HTMLButtonElement | undefined = $state();
  onMount(() => button?.focus());

  function close() {
    markSeen();
    ui.whatsNew = [];
  }
  function onKey(e: KeyboardEvent) {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopImmediatePropagation(); // leave the window underneath (Settings) open
    close();
  }
</script>

<svelte:window onkeydowncapture={onKey} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="scrim" onclick={close}>
  <div class="modal" onclick={(e) => e.stopPropagation()} role="dialog" tabindex="-1" aria-modal="true" aria-labelledby="whats-new">
    <h2 id="whats-new">New in this version</h2>
    <p class="muted">You're now using Ingestr {currentVersion}.</p>
    <div class="list">
      {#each ui.whatsNew as r (r.version)}
        {#if ui.whatsNew.length > 1}<h3>{r.version}</h3>{/if}
        <ul>
          {#each r.items as item, i (i)}
            <li>{#each item as b, n (n)}{#if b.bold}<strong>{b.text}</strong>{:else}{b.text}{/if}{/each}</li>
          {/each}
        </ul>
      {/each}
    </div>
    <div class="foot"><button class="btn primary" bind:this={button} onclick={close}>Continue</button></div>
  </div>
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    background: var(--scrim);
    display: grid;
    place-items: center;
    z-index: 95;
  }
  .modal {
    width: 500px;
    max-width: calc(100vw - 40px);
    max-height: min(560px, calc(100vh - 40px));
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
  }
  h3 {
    margin: 14px 0 0;
    font-size: 12.5px;
    color: var(--muted);
  }
  .muted {
    margin: 4px 0 0;
    font-size: 12.5px;
    color: var(--muted);
  }
  .list {
    overflow-y: auto;
    min-height: 0;
    user-select: text;
  }
  ul {
    margin: 12px 0 0;
    padding-left: 18px;
  }
  li {
    margin-bottom: 10px;
    font-size: 13px;
    line-height: 1.5;
  }
  .foot {
    display: flex;
    justify-content: flex-end;
    padding-top: 12px;
  }
</style>
