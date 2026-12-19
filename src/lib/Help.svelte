<script lang="ts">
  // "?" next to a field: hover or focus shows the help, a click keeps it open.
  import { tick, type Snippet } from "svelte";
  let { about, children }: { about: string; children: Snippet } = $props();

  let btn = $state<HTMLButtonElement | undefined>();
  let pop = $state<HTMLDivElement | undefined>();
  let hover = $state(false);
  let pinned = $state(false);
  let pos = $state({ left: 0, top: 0 });
  const open = $derived(hover || pinned);
  const id = $props.id();

  $effect(() => {
    if (!open) return;
    tick().then(() => {
      if (!btn || !pop) return;
      const b = btn.getBoundingClientRect();
      const p = pop.getBoundingClientRect();
      const below = b.bottom + 6;
      pos = {
        left: Math.max(8, Math.min(b.left - 20, innerWidth - p.width - 8)),
        top: below + p.height > innerHeight - 8 ? Math.max(8, b.top - p.height - 6) : below,
      };
    });
    const close = (e: Event) => {
      if (e instanceof KeyboardEvent) {
        if (e.key !== "Escape") return;
        e.stopPropagation();
      } else if (e.type === "pointerdown" && (btn?.contains(e.target as Node) || pop?.contains(e.target as Node))) return;
      hover = pinned = false;
    };
    addEventListener("keydown", close, true);
    addEventListener("pointerdown", close, true);
    addEventListener("scroll", close, true);
    addEventListener("resize", close);
    return () => {
      removeEventListener("keydown", close, true);
      removeEventListener("pointerdown", close, true);
      removeEventListener("scroll", close, true);
      removeEventListener("resize", close);
    };
  });
</script>

<button
  bind:this={btn}
  type="button"
  class="q"
  class:on={open}
  aria-label="Help: {about}"
  aria-expanded={open}
  aria-describedby={open ? id : undefined}
  onmouseenter={() => (hover = true)}
  onmouseleave={() => (hover = false)}
  onfocus={(e) => (hover = e.currentTarget.matches(":focus-visible"))}
  onblur={() => (hover = false)}
  onclick={() => ((pinned = !pinned), (hover = pinned))}>?</button>
{#if open}
  <div bind:this={pop} {id} class="pop" role="tooltip" style="left:{pos.left}px;top:{pos.top}px">{@render children()}</div>
{/if}

<style>
  .q {
    flex: none;
    width: 15px;
    height: 15px;
    border-radius: 50%;
    border: 1px solid var(--line-2);
    color: var(--muted);
    font-size: 10px;
    font-weight: 650;
    line-height: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    position: relative;
  }
  /* easier to hit than it looks */
  .q::after {
    content: "";
    position: absolute;
    inset: -5px;
  }
  .q.on,
  .q:hover {
    color: var(--accent);
    border-color: var(--accent);
  }
  .pop {
    position: fixed;
    z-index: 200;
    width: 250px;
    padding: 9px 11px;
    border-radius: 8px;
    background: var(--toast-bg);
    border: 1px solid var(--line-2);
    box-shadow: 0 8px 24px var(--shadow);
    color: var(--text-2);
    font-size: 12px;
    font-weight: 400;
    line-height: 1.45;
    letter-spacing: 0;
    text-transform: none;
    white-space: normal;
  }
  .pop :global(b) {
    color: var(--text);
    font-weight: 600;
  }
  .pop :global(p) {
    margin: 0 0 6px;
  }
  .pop :global(p:last-child) {
    margin-bottom: 0;
  }
</style>
