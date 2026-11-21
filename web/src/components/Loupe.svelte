<script lang="ts">
  import { store } from '../lib/state.svelte';
  import { api, fullUrl, originalUrl, previewUrl, thumbUrl, type AssetDetail } from '../lib/api';
  import { imageSize } from '../lib/state.svelte';
  import { gestures, type GestureHandlers } from '../lib/gestures';
  import { layout, needsFullResolution, pan, toggleActualSize, zoomAt } from '../lib/zoom';
  import { bytes, isVideo, plural, takenAt, timeSourceNote } from '../lib/format';

  const a = $derived(store.current!);
  let detail = $state<AssetDetail | null>(null);
  let showInfo = $state(true);
  /** The full preview has loaded; until then a blurred thumbnail stands in. */
  let loaded = $state(false);

  // Warm the cache for the neighbours, and load the file list of the current photo.
  $effect(() => {
    const id = a.id;
    store.prefetch();
    detail = null;
    loaded = false;
    api
      .asset(id)
      .then((d) => {
        if (store.current?.id === id) detail = d;
      })
      .catch(() => {});
  });

  // ---- zoom & gestures ----
  const view = () => ({ pane: store.loupePane, image: imageSize(a) });
  let fling = $state<'up' | 'down' | null>(null);

  /** Swipe up = reject, down = keep: the photo flies off, then the next one comes in. */
  function flingDecide(direction: 'up' | 'down') {
    if (fling) return;
    fling = direction;
    setTimeout(() => {
      fling = null;
      store.setState(direction === 'up' ? 'reject' : 'keep');
    }, 170);
  }

  const handlers: GestureHandlers = {
    zoomed: () => store.loupeZoom.scale > 1,
    swipe: (direction) => {
      if (direction === 'left') store.move(1);
      else if (direction === 'right') store.move(-1);
      else flingDecide(direction);
    },
    doubleTap: (x, y) => {
      const { pane, image } = view();
      store.loupeZoom = toggleActualSize(store.loupeZoom, pane, image, { x, y });
    },
    pinch: (factor, x, y) => {
      const { pane, image } = view();
      store.loupeZoom = zoomAt(store.loupeZoom, factor, { x, y }, pane, image);
    },
    pan: (dx, dy) => {
      const { pane, image } = view();
      store.loupeZoom = pan(store.loupeZoom, dx, dy, pane, image);
    },
  };

  function onWheel(e: WheelEvent) {
    if (isVideo(a)) return;
    e.preventDefault();
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const { pane, image } = view();
    store.loupeZoom = zoomAt(store.loupeZoom, Math.exp(-e.deltaY * 0.0025), { x: e.clientX - r.left, y: e.clientY - r.top }, pane, image);
  }

  function onDoubleClick(e: MouseEvent) {
    if (isVideo(a)) return;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    handlers.doubleTap?.(e.clientX - r.left, e.clientY - r.top);
  }

  const position = $derived(`${store.index + 1} / ${store.assets.length}${store.next ? '+' : ''}`);
  const note = $derived(timeSourceNote(a));
</script>

<div class="loupe" role="dialog" aria-label="Photo {a.path}">
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="stage"
    class:zoomed={store.loupeZoom.scale > 1}
    class:fling-up={fling === 'up'}
    class:fling-down={fling === 'down'}
    bind:clientWidth={store.loupePane.width}
    bind:clientHeight={store.loupePane.height}
    onwheel={onWheel}
    ondblclick={onDoubleClick}
    use:gestures={handlers}
  >
    {#key a.id}
      {#if isVideo(a)}
        <!-- svelte-ignore a11y_media_has_caption -->
        <video src={originalUrl(a)} poster={previewUrl(a)} controls preload="none"></video>
      {:else}
        {@const box = layout(store.loupeZoom, store.loupePane, imageSize(a))}
        {@const style = `left:${box.left}px;top:${box.top}px;width:${box.width}px;height:${box.height}px`}
        {#if !loaded}<img class="placeholder" src={thumbUrl(a)} alt="" {style} draggable="false" />{/if}
        <img class="preview" src={previewUrl(a)} alt={a.path} {style} draggable="false" onload={() => (loaded = true)} />
        {#if needsFullResolution(store.loupeZoom, store.loupePane, imageSize(a))}
          <!-- Full resolution on top of the preview: no blank flash while it loads. -->
          <img class="full" src={fullUrl(a)} alt="" {style} draggable="false" />
        {/if}
      {/if}
    {/key}
    {#if a.state !== 'undecided'}
      <span class="stamp" class:keep={a.state === 'keep'} class:reject={a.state === 'reject'}>
        {a.state === 'keep' ? 'Keep' : 'Reject'}{a.picked ? ' ★' : ''}
      </span>
    {/if}
  </div>

  {#if showInfo}
    <aside class="info">
      <h2>{takenAt(a)}</h2>
      {#if note}<p class="muted">Date {note}</p>{/if}
      <dl>
        {#if a.camera}<dt>Camera</dt><dd>{a.camera}</dd>{/if}
        {#if a.width && a.height}<dt>Size</dt><dd>{a.width} × {a.height}</dd>{/if}
        <dt>File</dt>
        <dd class="path">{a.location}/{a.path}</dd>
        {#if a.duration_ms}<dt>Length</dt><dd>{(a.duration_ms / 1000).toFixed(1)} s</dd>{/if}
        {#if a.motion_photo || a.ultra_hdr}
          <dt>Type</dt>
          <dd>{[a.motion_photo && 'Motion photo', a.ultra_hdr && 'Ultra HDR'].filter(Boolean).join(', ')}</dd>
        {/if}
        <dt>Rating</dt>
        <dd class="stars">
          {#each [1, 2, 3, 4, 5] as n (n)}
            <button class:on={(a.rating ?? 0) >= n} onclick={() => store.rate(n)} aria-label="{n} stars">★</button>
          {/each}
        </dd>
      </dl>

      {#if a.groups.length}
        <h3>Groups</h3>
        <ul class="groups">
          {#each a.groups as g (g.id)}
            <li>
              {g.kind === 'duplicate' ? 'Identical copies' : g.kind === 'burst' ? 'Burst' : 'Similar'} · {plural(g.size, 'photo')}
              {#if g.rank === 0 && g.kind !== 'duplicate'}<span class="best">✦ sharpest</span>{/if}
            </li>
          {/each}
        </ul>
        <div class="group-actions">
          <button class="btn" onclick={() => store.compareCurrentGroup()}>Compare <kbd>C</kbd></button>
          <button class="btn" onclick={() => store.pick()}>Pick this one <kbd>P</kbd></button>
        </div>
      {/if}

      {#if detail && detail.file_list.length > 1}
        <h3>Files</h3>
        <ul class="files">
          {#each detail.file_list as f (f.id)}
            <li><span class="muted">{f.role}</span> {f.path.split('/').pop()} <span class="muted">{bytes(f.size)}</span></li>
          {/each}
        </ul>
      {/if}

      {#if a.error}<p class="error">⚠ {a.error}</p>{/if}
    </aside>
  {/if}

  <nav class="toolbar" aria-label="Photo actions">
    <button class="btn" onclick={() => (store.view = 'grid')} title="Back to the grid (Esc)">Grid</button>
    <button class="btn" onclick={() => store.move(-1)} disabled={store.index === 0} aria-label="Previous (←)">‹</button>
    <button class="btn reject" class:on={a.state === 'reject'} onclick={() => store.setState('reject')} title="Reject (X)">
      ✕ Reject
    </button>
    <button class="btn keep" class:on={a.state === 'keep'} onclick={() => store.setState('keep')} title="Keep (K)">
      ✓ Keep
    </button>
    <button class="btn" onclick={() => store.move(1)} disabled={store.index >= store.assets.length - 1} aria-label="Next (→)">›</button>
    <button class="btn" onclick={() => store.undo()} title="Undo (Ctrl/⌘+Z)" aria-label="Undo">↶</button>
    <button class="btn" onclick={() => (showInfo = !showInfo)} aria-pressed={showInfo} title="Show / hide details">ⓘ</button>
    <span class="position muted">{position}</span>
  </nav>
</div>

<style>
  .loupe {
    /* The loupe is always dark, whatever the page theme. */
    --surface: #2a2a27;
    --surface-2: #34342f;
    --border: #3a3a36;
    --text: #ececea;
    --muted: #a0a09a;
    --keep: #3fb26f;
    --reject: #e5604c;
    color-scheme: dark;
    position: fixed;
    inset: 0;
    z-index: 30;
    display: grid;
    grid-template-columns: 1fr auto;
    grid-template-rows: 1fr auto;
    background: var(--stage);
    color: #eee;
  }
  .stage {
    grid-area: 1 / 1;
    position: relative;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    /* Gestures are ours here; the page itself still scrolls elsewhere. */
    touch-action: none;
    cursor: zoom-in;
  }
  .stage.zoomed {
    cursor: grab;
  }
  .stage > img {
    position: absolute;
    max-width: none;
    user-select: none;
    -webkit-user-drag: none;
    transition:
      transform 0.17s ease-in,
      opacity 0.17s ease-in;
  }
  .stage > video {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
  .stage.fling-up > img {
    transform: translateY(-40%);
    opacity: 0;
  }
  .stage.fling-down > img {
    transform: translateY(40%);
    opacity: 0;
  }
  .placeholder {
    filter: blur(8px);
  }
  .stamp {
    position: absolute;
    top: calc(14px + env(safe-area-inset-top));
    left: 14px;
    padding: 0.25em 0.8em;
    border-radius: 999px;
    font-weight: 700;
    color: #fff;
  }
  .stamp.keep {
    background: var(--keep);
  }
  .stamp.reject {
    background: var(--reject);
  }
  .info {
    grid-area: 1 / 2;
    width: 300px;
    padding: 18px;
    padding-top: calc(18px + env(safe-area-inset-top));
    overflow-y: auto;
    background: #1b1b1a;
    border-left: 1px solid #2c2c2a;
    font-size: 0.92rem;
  }
  .info h2 {
    margin: 0 0 4px;
    font-size: 1.05rem;
  }
  .info h3 {
    margin: 18px 0 6px;
    font-size: 0.85rem;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: #a0a09a;
  }
  .info .muted {
    color: #a0a09a;
    margin: 0;
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 6px 12px;
    margin: 14px 0 0;
  }
  dt {
    color: #a0a09a;
  }
  dd {
    margin: 0;
    min-width: 0;
  }
  .path {
    overflow-wrap: anywhere;
  }
  .stars button {
    border: 0;
    background: none;
    padding: 0 2px;
    font-size: 1.15rem;
    color: #55554f;
  }
  .stars button.on {
    color: #f0b93b;
  }
  ul {
    margin: 0 0 10px;
    padding-left: 1.1em;
  }
  .group-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .best {
    color: #f0b93b;
    font-size: 0.85em;
  }
  .error {
    margin-top: 16px;
    color: #ff9b8a;
  }
  .toolbar {
    grid-row: 2;
    grid-column: 1 / -1;
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    align-items: center;
    gap: 8px;
    padding: 10px;
    padding-bottom: calc(10px + env(safe-area-inset-bottom));
    background: #1b1b1a;
    border-top: 1px solid #2c2c2a;
  }
  .toolbar .btn {
    min-width: 48px;
    min-height: 46px;
  }
  .position {
    min-width: 6em;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  /* Phones and portrait tablets: details become a sheet above the toolbar. */
  @media (max-width: 800px) {
    .loupe {
      grid-template-columns: 1fr;
      grid-template-rows: 1fr auto auto;
    }
    .info {
      grid-area: 2 / 1;
      width: auto;
      max-height: 32vh;
      border-left: 0;
      border-top: 1px solid #2c2c2a;
      padding-top: 14px;
    }
    .toolbar {
      grid-row: 3;
    }
    .position {
      display: none;
    }
  }
</style>
