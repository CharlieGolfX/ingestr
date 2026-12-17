<script lang="ts">
  import { untrack } from "svelte";
  import Icon from "./Icon.svelte";
  import { api, fileUrl, previewUrl, thumbUrl, type AvMeta, type FileEntry, type PhotoMeta } from "./api";
  import { bytes, dateTime, duration, resolution } from "./format";
  import { cameraRatings, flag, rate, ratingOf, ratings, selection, ui, visibleFiles } from "./store.svelte";

  const files = $derived(visibleFiles());
  const idx = $derived(files.findIndex((f) => f.path === ui.viewer));
  const file: FileEntry | undefined = $derived(files[idx]);

  let photo = $state<PhotoMeta | null>(null);
  let av = $state<AvMeta | null>(null);
  let fullLoaded = $state(false);
  // zoom: the image keeps its fitted size and is scaled/panned with a transform
  let scale = $state(1);
  let tx = $state(0);
  let ty = $state(0);
  let anim = $state(false);
  let dragging = $state(false);
  let imgEl = $state<HTMLImageElement | undefined>();
  let stageEl = $state<HTMLDivElement | undefined>();
  const zoomed = $derived(scale > 1.001);
  let videoSrc = $state<string | null>(null);
  let proxyBusy = $state(false);
  let mediaError = $state("");
  let peaks = $state<number[]>([]);
  let audioEl = $state<HTMLAudioElement | undefined>();
  let videoEl = $state<HTMLVideoElement | undefined>();
  let playhead = $state(0);
  let stageW = $state(800);
  let stageH = $state(600);

  const isImage = $derived(file && (file.kind === "raw" || file.kind === "photo"));
  const isVideo = $derived(file?.kind === "video");
  const isAudio = $derived(file?.kind === "audio");
  const rot = $derived(file?.kind === "raw" && photo ? ({ 3: 180, 6: 90, 8: 270 } as Record<number, number>)[photo.orientation] ?? 0 : 0);

  let token = 0;
  // Reset only when a different file is shown. The list is rebuilt on rescans and rating
  // changes (new objects for the same file); that must not reset zoom or the loaded preview.
  const path = $derived(file?.path);
  $effect(() => {
    if (!path) return;
    untrack(() => show(path));
  });

  function show(p: string) {
    const f = file;
    if (!f || f.path !== p) return;
    const my = ++token;
    photo = null;
    av = null;
    fullLoaded = false;
    resetZoom(false);
    videoSrc = null;
    mediaError = "";
    peaks = [];
    playhead = 0;
    if (f.kind === "raw" || f.kind === "photo") {
      api.photoMeta(f.path).then((m) => my === token && (photo = m)).catch(() => {});
      // warm neighbours
      for (const d of [1, -1, 2]) {
        const n = files[idx + d];
        if (n && (n.kind === "raw" || n.kind === "photo")) new Image().src = previewUrl(n.path);
      }
    } else if (f.kind === "video") {
      api.avMeta(f.path).then((m) => my === token && (av = m)).catch(() => {});
      loadVideo(f, false, my);
    } else if (f.kind === "audio") {
      api.avMeta(f.path).then((m) => my === token && (av = m)).catch(() => {});
      api.peaks(f.path, 900).then((p) => my === token && (peaks = p)).catch(() => {});
    }
  }

  function resetZoom(animate = true) {
    if (animate && zoomed) animateNext();
    scale = 1;
    tx = 0;
    ty = 0;
  }

  let animTimer: ReturnType<typeof setTimeout> | undefined;
  function animateNext() {
    anim = true;
    clearTimeout(animTimer);
    animTimer = setTimeout(() => (anim = false), 220);
  }

  /** scale at which one image pixel is one screen pixel (or 2× for small previews) */
  function pixelScale() {
    if (!imgEl || !imgEl.clientWidth) return 2;
    const n = imgEl.naturalWidth / imgEl.clientWidth;
    return n > 1.25 ? n : 2;
  }

  function maxScale() {
    return Math.max(4, pixelScale() * 2);
  }

  /** keep the image covering the stage where it is bigger than it */
  function clampPan() {
    if (!imgEl) return;
    const sideways = rot === 90 || rot === 270;
    const w = (sideways ? imgEl.clientHeight : imgEl.clientWidth) * scale;
    const h = (sideways ? imgEl.clientWidth : imgEl.clientHeight) * scale;
    const mx = Math.max(0, (w - stageW) / 2);
    const my = Math.max(0, (h - stageH) / 2);
    tx = Math.min(mx, Math.max(-mx, tx));
    ty = Math.min(my, Math.max(-my, ty));
  }

  /** zoom to `next`, keeping the image point under (cx, cy) where it is */
  function zoomAt(next: number, cx?: number, cy?: number) {
    if (!stageEl) return;
    const r = stageEl.getBoundingClientRect();
    const qx = (cx ?? r.left + r.width / 2) - (r.left + r.width / 2);
    const qy = (cy ?? r.top + r.height / 2) - (r.top + r.height / 2);
    next = Math.min(maxScale(), Math.max(1, next));
    tx = qx - (next * (qx - tx)) / scale;
    ty = qy - (next * (qy - ty)) / scale;
    scale = next;
    if (scale <= 1.001) resetZoom(false);
    else clampPan();
  }

  function toggleZoom(cx?: number, cy?: number) {
    animateNext();
    if (zoomed) resetZoom(false);
    else zoomAt(pixelScale(), cx, cy);
  }

  // click toggles, drag pans; a drag must not count as a click
  let down: { x: number; y: number; tx: number; ty: number; moved: boolean } | null = null;
  function onImgDown(e: PointerEvent) {
    if (e.button !== 0) return;
    down = { x: e.clientX, y: e.clientY, tx, ty, moved: false };
    if (zoomed) {
      dragging = true;
      (e.currentTarget as Element).setPointerCapture(e.pointerId);
    }
  }
  function onImgMove(e: PointerEvent) {
    if (!down) return;
    const dx = e.clientX - down.x;
    const dy = e.clientY - down.y;
    if (Math.abs(dx) + Math.abs(dy) > 4) down.moved = true;
    if (dragging) {
      tx = down.tx + dx;
      ty = down.ty + dy;
      clampPan();
    }
  }
  function onImgUp(e: PointerEvent) {
    const d = down;
    down = null;
    dragging = false;
    if (d && !d.moved && e.button === 0) toggleZoom(e.clientX, e.clientY);
  }

  // trackpad: pinch (WebKit gesture events, or ctrl+wheel elsewhere) zooms, two-finger scroll pans
  $effect(() => {
    const el = stageEl;
    if (!el) return;
    const wheel = (e: WheelEvent) => {
      if (!imgEl || !(file?.kind === "raw" || file?.kind === "photo")) return;
      const k = e.deltaMode === 1 ? 16 : 1;
      if (e.ctrlKey) {
        e.preventDefault();
        zoomAt(scale * Math.exp(-e.deltaY * k * 0.01), e.clientX, e.clientY);
      } else if (zoomed) {
        e.preventDefault();
        tx -= e.deltaX * k;
        ty -= e.deltaY * k;
        clampPan();
      }
    };
    let base = 1;
    type Gesture = Event & { scale: number; clientX: number; clientY: number };
    const gStart = (e: Event) => {
      e.preventDefault();
      base = scale;
    };
    const gChange = (e: Event) => {
      e.preventDefault();
      const g = e as Gesture;
      if (imgEl) zoomAt(base * g.scale, g.clientX, g.clientY);
    };
    const gEnd = (e: Event) => e.preventDefault();
    el.addEventListener("wheel", wheel, { passive: false });
    el.addEventListener("gesturestart", gStart);
    el.addEventListener("gesturechange", gChange);
    el.addEventListener("gestureend", gEnd);
    return () => {
      el.removeEventListener("wheel", wheel);
      el.removeEventListener("gesturestart", gStart);
      el.removeEventListener("gesturechange", gChange);
      el.removeEventListener("gestureend", gEnd);
    };
  });

  // keep the pan valid when the window is resized
  $effect(() => {
    void stageW;
    void stageH;
    if (zoomed) clampPan();
  });

  async function loadVideo(f: FileEntry, force: boolean, my: number) {
    proxyBusy = force || !["mp4", "mov", "m4v"].includes(f.ext);
    try {
      const s = await api.videoSource(f.path, force);
      if (my !== token) return;
      videoSrc = fileUrl(s.path);
      mediaError = "";
    } catch (e) {
      if (my === token) mediaError = String(e);
    } finally {
      if (my === token) proxyBusy = false;
    }
  }

  function onVideoError() {
    if (!file || proxyBusy) return;
    if (videoSrc && !videoSrc.includes("proxies")) loadVideo(file, true, token);
    else mediaError = "This clip can't be played here.";
  }

  function go(d: number) {
    const n = files[idx + d];
    if (n) ui.viewer = ui.focus = n.path;
  }

  function close() {
    ui.viewer = null;
  }

  function toggleSel() {
    if (!file) return;
    if (selection.has(file.path)) selection.delete(file.path);
    else selection.add(file.path);
  }

  function onKey(e: KeyboardEvent) {
    if (!ui.viewer) return;
    const t = e.target as HTMLElement;
    if (t && t.tagName === "INPUT") return;
    const media = videoEl ?? audioEl;
    switch (e.key) {
      case "Escape":
        if (zoomed) {
          resetZoom();
          break;
        }
        close();
        break;
      case " ":
        if (e.key === " " && media && e.shiftKey) {
          media.paused ? media.play() : media.pause();
          break;
        }
        close();
        break;
      case "ArrowRight":
        go(1);
        break;
      case "ArrowLeft":
        go(-1);
        break;
      case "s":
        toggleSel();
        break;
      case "0":
      case "1":
      case "2":
      case "3":
      case "4":
      case "5":
        if (file && !e.metaKey && !e.ctrlKey && !e.altKey) rate([file.path], +e.key);
        else return;
        break;
      case "p":
      case "x":
      case "u":
        if (file) flag([file.path], e.key === "p" ? "pick" : e.key === "x" ? "reject" : null);
        break;
      case "z":
        if (isImage) toggleZoom();
        break;
      case "k":
        media?.pause();
        break;
      case "l":
        if (media) {
          media.playbackRate = media.paused ? 1 : Math.min(8, media.playbackRate * 2);
          media.play();
        }
        break;
      case "j":
        if (media) media.currentTime = Math.max(0, media.currentTime - 5);
        break;
      case ".":
        if (videoEl) {
          videoEl.pause();
          videoEl.currentTime += 1 / (av?.fps || 25);
        }
        break;
      case ",":
        if (videoEl) {
          videoEl.pause();
          videoEl.currentTime -= 1 / (av?.fps || 25);
        }
        break;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
  }

  function seekAudio(e: MouseEvent) {
    if (!audioEl || !audioEl.duration) return;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    audioEl.currentTime = ((e.clientX - r.left) / r.width) * audioEl.duration;
    audioEl.play();
  }

  const details = $derived.by(() => {
    if (!file) return [] as [string, string][];
    const d: [string, string][] = [];
    if (photo) {
      const cam = [photo.make, photo.model].filter(Boolean).join(" ").replace(/^(\w+) \1/i, "$1");
      if (cam) d.push(["Camera", cam]);
      if (photo.lens) d.push(["Lens", photo.lens]);
      const exp = [photo.exposure, photo.fnumber ? `ƒ/${photo.fnumber}` : "", photo.iso ? `ISO ${photo.iso}` : "", photo.focal ? `${photo.focal} mm` : ""].filter(Boolean).join("  ");
      if (exp) d.push(["Exposure", exp]);
      if (photo.width) d.push(["Size", resolution(photo.width, photo.height)]);
      if (photo.date) d.push(["Captured", photo.date.replace(/^(\d+):(\d+):(\d+)/, "$1-$2-$3")]);
    }
    if (av) {
      if (av.codec) d.push(["Codec", av.codec]);
      if (av.width) d.push(["Frame", resolution(av.width, av.height)]);
      if (av.fps) d.push(["Rate", `${av.fps} fps`]);
      if (av.duration) d.push(["Duration", duration(av.duration)]);
      if (av.timecode) d.push(["Timecode", av.timecode]);
      if (av.sample_rate) d.push(["Audio", `${(av.sample_rate / 1000).toFixed(1)} kHz${av.bits ? ` · ${av.bits}-bit` : ""}${av.channels ? ` · ${av.channels} ch` : ""}${av.audio_codec ? ` · ${av.audio_codec}` : ""}`]);
      if (av.scene || av.take) d.push(["Scene / Take", `${av.scene ?? "–"} / ${av.take ?? "–"}`]);
      if (av.tape) d.push(["Tape", av.tape]);
      if (av.note) d.push(["Note", av.note]);
    }
    d.push(["File size", bytes(file.size)]);
    d.push(["Modified", dateTime(file.mtime)]);
    if (file.sidecars.length) d.push(["Sidecars", file.sidecars.map((s) => s.split(/[\\/]/).pop()).join(", ")]);
    return d;
  });
</script>

<svelte:window onkeydowncapture={onKey} />

{#if file}
  <div class="viewer">
    <div class="top">
      <div class="nm">
        <span class="name">{file.name}</span>
        <span class="pos">{idx + 1} / {files.length}</span>
        {#if file.ingested}<span class="ing">✓ Ingested</span>{/if}
        {#if ratingOf(file.path).flag === "pick"}<span class="fl pick">⚑ Pick</span>{:else if ratingOf(file.path).flag === "reject"}<span class="fl reject">✕ Rejected</span>{/if}
        <span class="rate" role="group" aria-label="Rating" title={cameraRatings.has(file.path) && !ratings.has(file.path) ? "Rating set in the camera" : undefined}>
          {#each [1, 2, 3, 4, 5] as n (n)}
            <button class:on={ratingOf(file.path).stars >= n} title="{n} star{n === 1 ? '' : 's'} ({n})" aria-label="{n} stars" onclick={() => rate([file!.path], ratingOf(file!.path).stars === n ? 0 : n)}>★</button>
          {/each}
        </span>
      </div>
      <div class="actions">
        <button class="btn" class:primary={selection.has(file.path)} onclick={toggleSel} title="Toggle selection (S)">
          <Icon name="check" size={14} />
          {selection.has(file.path) ? "Selected" : "Select"}
        </button>
        <button class="btn ghost icon" onclick={() => api.reveal(file!.path)} title="Show in file manager"><Icon name="reveal" size={15} /></button>
        <button class="btn ghost icon" onclick={close} title="Close (Space / Esc)"><Icon name="x" size={16} /></button>
      </div>
    </div>

    <div class="stage" class:zoomed bind:this={stageEl} bind:clientWidth={stageW} bind:clientHeight={stageH}>
      <button class="nav l" onclick={() => go(-1)} disabled={idx <= 0} aria-label="Previous"><Icon name="chevronLeft" size={22} /></button>
      <button class="nav r" onclick={() => go(1)} disabled={idx >= files.length - 1} aria-label="Next"><Icon name="chevron" size={22} /></button>

      {#if isImage}
        {@const sideways = rot === 90 || rot === 270}
        {#if !fullLoaded}
          <img class="ph" src={thumbUrl(file.path)} alt="" draggable="false" />
        {/if}
        <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
        <img
          bind:this={imgEl}
          class="full"
          class:show={fullLoaded}
          class:anim
          class:drag={dragging}
          src={previewUrl(file.path)}
          alt=""
          draggable="false"
          onload={() => (fullLoaded = true)}
          onpointerdown={onImgDown}
          onpointermove={onImgMove}
          onpointerup={onImgUp}
          onpointercancel={() => ((down = null), (dragging = false))}
          ondblclick={(e) => e.preventDefault()}
          style={`${sideways ? `max-width:${stageH - 24}px;max-height:${stageW - 24}px` : "max-width:calc(100% - 24px);max-height:calc(100% - 24px)"};transform:translate(${tx}px, ${ty}px) scale(${scale}) rotate(${rot}deg)`}
        />
      {:else if isVideo}
        {#if videoSrc}
          <!-- svelte-ignore a11y_media_has_caption -->
          <video bind:this={videoEl} src={videoSrc} controls autoplay playsinline onerror={onVideoError}></video>
        {/if}
        {#if proxyBusy}
          <div class="busy"><div class="spinner"></div><span>Preparing a playable preview…</span></div>
        {/if}
      {:else if isAudio}
        <div class="audio">
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
          <div class="wave" onclick={seekAudio}>
            <svg viewBox="0 0 {peaks.length || 1} 100" preserveAspectRatio="none">
              {#each peaks as p, i (i)}
                <rect x={i + 0.15} width="0.7" y={50 - Math.max(1, Math.sqrt(p) * 50)} height={Math.max(2, Math.sqrt(p) * 100)} class:past={i / peaks.length < playhead} />
              {/each}
            </svg>
          </div>
          <audio bind:this={audioEl} src={fileUrl(file.path)} controls autoplay ontimeupdate={() => audioEl && audioEl.duration && (playhead = audioEl.currentTime / audioEl.duration)}></audio>
        </div>
      {:else}
        <div class="busy"><Icon name="file" size={48} stroke={1.1} /><span>No preview for .{file.ext} files</span></div>
      {/if}
      {#if mediaError}
        <div class="err"><Icon name="warn" size={16} /> {mediaError}</div>
      {/if}
    </div>

    <div class="info">
      {#each details as [k, v] (k)}
        <div class="kv"><span class="k">{k}</span><span class="v">{v}</span></div>
      {/each}
      <div class="keys">
        <span class="kbd">←</span><span class="kbd">→</span> browse <span class="kbd">S</span> select <span class="kbd">0</span>–<span class="kbd">5</span> rate <span class="kbd">P</span>/<span class="kbd">X</span>/<span class="kbd">U</span> pick/reject/clear
        {#if isImage}<span class="kbd">Z</span> zoom{/if}
        {#if isVideo || isAudio}<span class="kbd">J</span><span class="kbd">K</span><span class="kbd">L</span> shuttle{/if}
        {#if isVideo}<span class="kbd">,</span><span class="kbd">.</span> frame{/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .viewer {
    position: absolute;
    inset: 0;
    z-index: 20;
    background: #0b0b0d;
    display: flex;
    flex-direction: column;
    animation: fade 0.12s ease-out;
  }
  @keyframes fade {
    from {
      opacity: 0;
      transform: scale(0.995);
    }
  }
  .top {
    height: var(--titlebar);
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 10px 0 16px;
    border-bottom: 1px solid var(--line);
    flex: none;
  }
  .rate button {
    background: none;
    border: 0;
    padding: 0 1px;
    font-size: 14px;
    color: var(--panel-3);
    cursor: pointer;
  }
  .rate button.on {
    color: var(--accent);
  }
  .fl {
    font-size: 11.5px;
  }
  .fl.pick {
    color: var(--ok);
  }
  .fl.reject {
    color: var(--err);
  }
  .nm {
    display: flex;
    gap: 10px;
    align-items: baseline;
    min-width: 0;
  }
  .name {
    font-weight: 650;
    font-size: 14px;
  }
  .pos {
    color: var(--muted);
    font-size: 12px;
  }
  .ing {
    color: var(--ok);
    font-size: 12px;
  }
  .actions {
    display: flex;
    gap: 6px;
  }
  .stage {
    flex: 1;
    position: relative;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: minmax(0, 1fr);
    place-items: center;
    overflow: hidden;
    min-height: 0;
  }
  .stage > img {
    grid-area: 1 / 1;
  }
  .ph {
    max-width: calc(100% - 24px);
    max-height: calc(100% - 24px);
    filter: blur(0.5px);
    object-fit: contain;
    width: 100%;
    height: 100%;
  }
  .full {
    opacity: 0;
    cursor: zoom-in;
    transition: opacity 0.12s;
    touch-action: none;
    user-select: none;
    -webkit-user-select: none;
  }
  .full.anim {
    transition:
      opacity 0.12s,
      transform 0.2s ease;
  }
  .full.show {
    opacity: 1;
  }
  .zoomed .full {
    cursor: grab;
  }
  .zoomed .full.drag {
    cursor: grabbing;
  }
  video {
    max-width: calc(100% - 24px);
    max-height: calc(100% - 24px);
    background: #000;
    border-radius: 4px;
    outline: none;
  }
  .nav {
    position: absolute;
    top: 50%;
    transform: translateY(-50%);
    width: 40px;
    height: 64px;
    border-radius: 8px;
    display: grid;
    place-items: center;
    color: var(--text-2);
    background: rgba(30, 30, 34, 0.6);
    z-index: 3;
    opacity: 0;
    transition: opacity 0.15s;
  }
  .stage:hover .nav:not(:disabled) {
    opacity: 1;
  }
  .nav.l {
    left: 10px;
  }
  .nav.r {
    right: 10px;
  }
  .busy {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    color: var(--muted);
  }
  .spinner {
    width: 26px;
    height: 26px;
    border-radius: 50%;
    border: 2.5px solid var(--line-2);
    border-top-color: var(--accent);
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .err {
    position: absolute;
    bottom: 14px;
    left: 50%;
    transform: translateX(-50%);
    display: flex;
    gap: 8px;
    align-items: center;
    background: var(--err-soft);
    color: var(--err);
    padding: 8px 12px;
    border-radius: 8px;
  }
  .audio {
    width: min(900px, calc(100% - 120px));
    justify-self: center;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }
  .wave {
    height: 180px;
    display: flex;
    align-items: center;
    gap: 1px;
    cursor: pointer;
  }
  .wave svg {
    width: 100%;
    height: 100%;
  }
  .wave rect {
    fill: #3c5b50;
  }
  .wave rect.past {
    fill: var(--aud);
  }
  audio {
    width: 100%;
  }
  .info {
    flex: none;
    display: flex;
    flex-wrap: wrap;
    gap: 6px 26px;
    padding: 10px 16px 12px;
    border-top: 1px solid var(--line);
    font-size: 12px;
    align-items: center;
  }
  .kv {
    display: flex;
    flex-direction: column;
  }
  .k {
    font-size: 10.5px;
    color: var(--muted);
    text-transform: uppercase;
    letter-spacing: 0.05em;
  }
  .v {
    color: var(--text);
  }
  .keys {
    margin-left: auto;
    display: flex;
    gap: 4px;
    align-items: center;
    color: var(--muted);
    font-size: 11px;
  }
</style>
