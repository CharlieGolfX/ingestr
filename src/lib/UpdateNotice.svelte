<script lang="ts">
  import { ui } from "./store.svelte";
  import { installUpdate, update } from "./updates.svelte";

  const busyIngest = $derived(ui.preparing > 0 || ui.jobs.some((j) => j.status === "running"));
  const pct = $derived(update.total ? Math.min(100, Math.round((update.got / update.total) * 100)) : 0);
</script>

{#if update.version && update.later !== update.version}
  <div class="notice" role="status">
    <strong>Ingestr {update.version} is available</strong>
    {#if update.busy === "installing"}
      <p>Downloading{pct ? ` ${pct}%` : "…"} Ingestr restarts when it's done.</p>
    {:else}
      <p>{busyIngest ? "You can install it when the running ingest is finished." : "Ingestr restarts to install it."}</p>
      {#if update.error}<p class="bad">{update.error}</p>{/if}
      <div class="row">
        <button class="btn primary" onclick={installUpdate} disabled={busyIngest || !!update.busy}>Install and restart</button>
        <button class="btn" onclick={() => (update.later = update.version ?? "")}>Later</button>
      </div>
    {/if}
  </div>
{/if}

<style>
  .notice {
    position: fixed;
    left: 12px;
    bottom: 12px;
    width: 226px;
    padding: 12px;
    background: var(--toast-bg);
    border: 1px solid var(--line-2);
    border-radius: 10px;
    box-shadow: 0 10px 30px var(--shadow);
    font-size: 12.5px;
    z-index: 80;
  }
  p {
    margin: 4px 0 0;
    overflow-wrap: anywhere;
  }
  .bad {
    color: var(--err-text);
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 10px;
  }
</style>
