<script lang="ts">
  import { onMount } from "svelte";
  import Activity from "./lib/Activity.svelte";
  import Browser from "./lib/Browser.svelte";
  import Inspector from "./lib/Inspector.svelte";
  import Settings from "./lib/Settings.svelte";
  import Sidebar from "./lib/Sidebar.svelte";
  import VerifyDialog from "./lib/VerifyDialog.svelte";
  import HistoryDialog from "./lib/HistoryDialog.svelte";
  import Viewer from "./lib/Viewer.svelte";
  import UpdateNotice from "./lib/UpdateNotice.svelte";
  import { boot, firstRun, toast, ui } from "./lib/store.svelte";
  import WhatsNew from "./lib/WhatsNew.svelte";
  import { newsAtStart } from "./lib/changelog";
  import { startUpdateChecks } from "./lib/updates.svelte";

  onMount(() => {
    ui.whatsNew = newsAtStart(firstRun);
    boot().then(startUpdateChecks).catch((e) => toast(String(e), "error"));
  });

</script>

<div class="app">
  <Sidebar />
  <main class="center">
    <Browser />
    <Activity />
    {#if ui.viewer}<Viewer />{/if}
  </main>
  <Inspector />
</div>

<UpdateNotice />
{#if ui.showSettings}<Settings />{/if}
{#if ui.verify.open}<VerifyDialog />{/if}
{#if ui.history.open}<HistoryDialog />{/if}
{#if ui.whatsNew.length}<WhatsNew />{/if}

<div class="toasts">
  {#each ui.toasts as t (t.id)}
    <div class="toast {t.kind}">{t.text}</div>
  {/each}
</div>

<style>
  .app {
    display: grid;
    grid-template-columns: 250px minmax(0, 1fr) 330px;
    /* One row exactly as tall as the window, so each column scrolls on its own
       instead of growing to fit its content (an "auto" row would). */
    grid-template-rows: minmax(0, 1fr);
    height: 100%;
  }
  .center {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  .center > :global(.browser) {
    flex: 1;
  }
  .toasts {
    position: fixed;
    bottom: 16px;
    left: 50%;
    transform: translateX(-50%);
    display: flex;
    flex-direction: column;
    gap: 8px;
    z-index: 100;
    pointer-events: none;
    align-items: center;
  }
  .toast {
    background: var(--toast-bg);
    border: 1px solid var(--line-2);
    padding: 9px 14px;
    border-radius: 9px;
    box-shadow: 0 10px 30px var(--shadow);
    max-width: 560px;
    font-size: 12.5px;
    animation: up 0.18s ease-out;
  }
  .toast.ok {
    border-color: rgba(60, 207, 110, 0.5);
  }
  .toast.error {
    border-color: rgba(255, 90, 79, 0.6);
    color: var(--err-text);
  }
  @keyframes up {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }
</style>
