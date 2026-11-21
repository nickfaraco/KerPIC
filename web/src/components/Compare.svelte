<script lang="ts">
  import { imageSize, store } from '../lib/state.svelte';
  import { gestures, type GestureHandlers } from '../lib/gestures';
  import { fullUrl, previewUrl, thumbUrl, type GroupMember } from '../lib/api';
  import { FIT, layout, needsFullResolution, pan, toggleActualSize, zoomAt } from '../lib/zoom';
  import { plural } from '../lib/format';

  const c = $derived(store.compare!);
  const members = $derived(c.group.members);
  const shown = $derived(store.compareCandidates);

  /** The members in the panes: the page of `panes` that contains the focus. */
  const visible = $derived.by(() => {
    const at = Math.max(0, shown.indexOf(c.focus));
    const start = Math.floor(at / c.panes) * c.panes;
    return shown.slice(start, start + c.panes);
  });

  const pane = $derived(c.pane);


  const best = $derived(Math.max(0, ...members.map((m) => m.sharpness ?? 0)));
  const t0 = $derived(Math.min(...members.map((m) => m.taken_at ?? Infinity)));

  function sharpnessLabel(m: GroupMember): string | null {
    return m.sharpness && best > 0 ? `${Math.round((m.sharpness / best) * 100)} % sharp` : null;
  }
  function offsetLabel(m: GroupMember, index: number): string | null {
    if (m.taken_at === null || !Number.isFinite(t0)) return null;
    if (index === 0) return 'first';
    const s = (m.taken_at - t0) / 1000;
    return `+${s < 60 ? s.toFixed(1) + ' s' : (s / 60).toFixed(1) + ' min'}`;
  }

  // ---- synchronized zoom & pan: one view for every pane, laid out per image ----

  function onWheel(e: WheelEvent, m: GroupMember) {
    e.preventDefault();
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const factor = Math.exp(-e.deltaY * 0.0025);
    c.zoom = zoomAt(c.zoom, factor, { x: e.clientX - rect.left, y: e.clientY - rect.top }, pane, imageSize(m));
  }

  /** Gestures on a pane: pinch/pan move every pane; swipes move through the group. */
  function paneGestures(m: GroupMember, index: number): GestureHandlers {
    return {
      zoomed: () => c.zoom.scale > 1,
      tap: () => (c.focus = index),
      swipe: (direction) => {
        if (direction === 'left') store.compareMove(1);
        else if (direction === 'right') store.compareMove(-1);
      },
      doubleTap: (x, y) => (c.zoom = toggleActualSize(c.zoom, pane, imageSize(m), { x, y })),
      pinch: (factor, x, y) => (c.zoom = zoomAt(c.zoom, factor, { x, y }, pane, imageSize(m))),
      pan: (dx, dy) => (c.zoom = pan(c.zoom, dx, dy, pane, imageSize(m))),
    };
  }

  function onDoubleClick(e: MouseEvent, m: GroupMember) {
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    c.zoom = toggleActualSize(c.zoom, pane, imageSize(m), { x: e.clientX - rect.left, y: e.clientY - rect.top });
  }

  const lastOne = $derived(c.eliminate && shown.length === 1 ? members[shown[0]!] : null);
</script>

<div class="compare" role="dialog" aria-label="Compare {c.group.kind} group">
  <header class="bar">
    <button class="btn" onclick={() => store.closeCompare()} title="Back (Esc)">Back</button>
    <span class="title">
      {c.group.kind === 'duplicate' ? 'Identical copies' : c.group.kind === 'burst' ? 'Burst' : 'Similar photos'}
      · {plural(members.length, 'photo')}{c.eliminate ? ` · ${shown.length} left` : ''}
    </span>
    <span class="spacer"></span>
    <button class="btn" onclick={() => (c.panes = c.panes === 2 ? 4 : 2)} title="2 or 4 side by side (C)">
      {c.panes === 2 ? '2-up' : '4-up'}
    </button>
    <button class="btn" class:on={c.eliminate} onclick={() => (c.eliminate = !c.eliminate)} title="Eliminate until one is left (E)">
      Eliminate
    </button>
    <button class="btn" onclick={() => store.zoomKey('toggle')} title="Fit / 100 % (Z or Space)">
      {c.zoom.scale > 1.01 ? 'Fit' : '100 %'}
    </button>
  </header>

  <div class="panes" class:four={c.panes === 4}>
    {#each visible as index, slot (slot)}
      {@const m = members[index]!}
      {@const box = layout(c.zoom, pane, imageSize(m))}
      {@const sharp = c.zoom !== FIT && needsFullResolution(c.zoom, pane, imageSize(m))}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class="pane"
        class:focused={index === c.focus}
        class:zoomed={c.zoom.scale > 1}
        bind:clientWidth={c.pane.width}
        bind:clientHeight={c.pane.height}
        onwheel={(e) => onWheel(e, m)}
        ondblclick={(e) => onDoubleClick(e, m)}
        use:gestures={paneGestures(m, index)}
      >
        {#key m.id}
          {@const style = `left:${box.left}px;top:${box.top}px;width:${box.width}px;height:${box.height}px`}
          <img src={previewUrl(m)} alt={m.path} draggable="false" {style} />
          {#if sharp}
            <!-- Full resolution on top of the preview: no blank flash while it loads. -->
            <img src={fullUrl(m)} alt="" draggable="false" {style} />
          {/if}
        {/key}
        <div class="labels">
          {#if m.state !== 'undecided'}
            <span class="tag" class:keep={m.state === 'keep'} class:reject={m.state === 'reject'}>
              {m.state === 'keep' ? 'Keep' : 'Reject'}{m.picked ? ' ★' : ''}
            </span>
          {/if}
          {#if m.id === c.group.suggested}<span class="tag best" title="Sharpest of the group">✦ suggested</span>{/if}
        </div>
        <div class="meta">
          {#if sharpnessLabel(m)}<span>{sharpnessLabel(m)}</span>{/if}
          {#if offsetLabel(m, index)}<span>{offsetLabel(m, index)}</span>{/if}
          {#if m.distance !== null && m.id !== c.group.suggested}<span title="Visual difference to the suggested photo (0–64)">Δ{m.distance}</span>{/if}
        </div>
      </div>
    {/each}
  </div>

  {#if lastOne}
    <div class="last">
      One left: <strong>{lastOne.path}</strong>
      <button class="btn primary" onclick={() => store.comparePick()}>Keep this one <kbd>Enter</kbd></button>
    </div>
  {/if}

  <nav class="strip" aria-label="Group members">
    {#each members as m, index (m.id)}
      <button
        class="thumb"
        class:focused={index === c.focus}
        class:keep={m.state === 'keep'}
        class:reject={m.state === 'reject'}
        onclick={() => (c.focus = index)}
        title={m.path}
      >
        <img src={thumbUrl(m)} alt="" loading="lazy" />
        {#if m.id === c.group.suggested}<span class="mark">✦</span>{/if}
      </button>
    {/each}
  </nav>

  <nav class="toolbar" aria-label="Decide the focused photo">
    <button class="btn" onclick={() => store.compareMove(-1)} aria-label="Previous (←)">‹</button>
    <button class="btn reject" class:on={store.compareCurrent?.state === 'reject'} onclick={() => store.compareSet('reject')} title="Reject (X)">✕ Reject</button>
    <button class="btn" onclick={() => store.comparePick()} title="Keep this one, reject the others (P)">Pick</button>
    <button class="btn keep" class:on={store.compareCurrent?.state === 'keep'} onclick={() => store.compareSet('keep')} title="Keep (K)">✓ Keep</button>
    <button class="btn" onclick={() => store.compareMove(1)} aria-label="Next (→)">›</button>
    <button class="btn" onclick={() => store.undo()} title="Undo (Ctrl/⌘+Z)" aria-label="Undo">↶</button>
  </nav>
</div>

<style>
  .compare {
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
    grid-template-rows: auto 1fr auto auto auto;
    background: var(--stage);
    color: var(--text);
  }
  .bar,
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    background: #1b1b1a;
  }
  .bar {
    padding-top: calc(8px + env(safe-area-inset-top));
    border-bottom: 1px solid #2c2c2a;
  }
  .toolbar {
    justify-content: center;
    padding-bottom: calc(8px + env(safe-area-inset-bottom));
    border-top: 1px solid #2c2c2a;
  }
  .toolbar .btn {
    min-width: 48px;
    min-height: 46px;
  }
  .title {
    color: var(--muted);
  }
  .spacer {
    flex: 1;
  }
  .btn.on {
    background: var(--text);
    color: #111;
  }
  .panes {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    grid-auto-rows: 1fr;
    gap: 4px;
    min-height: 0;
    padding: 4px;
  }
  .panes.four {
    grid-template-rows: repeat(2, 1fr);
  }
  @media (max-width: 700px) {
    .panes,
    .panes.four {
      grid-template-columns: 1fr;
      grid-template-rows: none;
    }
  }
  .pane {
    position: relative;
    overflow: hidden;
    min-height: 0;
    border-radius: 4px;
    outline: 2px solid transparent;
    outline-offset: -2px;
    cursor: pointer;
    touch-action: none;
  }
  .pane.zoomed {
    cursor: grab;
  }
  .pane.focused {
    outline-color: var(--focus);
  }
  .pane img {
    position: absolute;
    max-width: none;
    user-select: none;
    pointer-events: none;
  }
  .labels {
    position: absolute;
    top: 8px;
    left: 8px;
    display: flex;
    gap: 6px;
  }
  .tag {
    padding: 0.15em 0.7em;
    border-radius: 999px;
    background: rgb(0 0 0 / 0.65);
    font-size: 0.85rem;
    font-weight: 600;
  }
  .tag.keep {
    background: var(--keep);
  }
  .tag.reject {
    background: var(--reject);
  }
  .tag.best {
    color: #f0b93b;
  }
  .meta {
    position: absolute;
    right: 8px;
    bottom: 8px;
    display: flex;
    gap: 8px;
    padding: 0.15em 0.6em;
    border-radius: 6px;
    background: rgb(0 0 0 / 0.6);
    font-size: 0.8rem;
    font-variant-numeric: tabular-nums;
  }
  .meta:empty {
    display: none;
  }
  .last {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    align-items: center;
    justify-content: center;
    padding: 8px;
    background: #23331f;
  }
  .strip {
    display: flex;
    gap: 4px;
    padding: 6px 10px;
    overflow-x: auto;
    background: #151514;
  }
  .thumb {
    position: relative;
    flex: none;
    width: 64px;
    height: 64px;
    padding: 0;
    border: 0;
    border-radius: 4px;
    overflow: hidden;
    outline: 2px solid transparent;
    outline-offset: -2px;
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .thumb.focused {
    outline-color: var(--focus);
  }
  .thumb.keep {
    box-shadow: inset 0 0 0 3px var(--keep);
  }
  .thumb.reject img {
    opacity: 0.35;
  }
  .mark {
    position: absolute;
    top: 2px;
    right: 4px;
    color: #f0b93b;
    text-shadow: 0 0 3px #000;
  }
  kbd {
    background: rgb(255 255 255 / 0.2);
    border-color: rgb(255 255 255 / 0.3);
    color: inherit;
  }
</style>
