<script lang="ts">
  import { untrack } from 'svelte';
  import { store } from '../lib/state.svelte';
  import { setGridColumns } from '../lib/keys';
  import { thumbUrl } from '../lib/api';
  import { isVideo, takenAt } from '../lib/format';
  import { gridGeometry, visibleRows } from '../lib/virtual';
  import { tileSelection } from '../lib/selection';

  // ---- virtual scrolling: only the rows on screen (plus a margin) are in the DOM ----
  let container = $state<HTMLElement>();
  let sentinel = $state<HTMLElement>();
  let width = $state(0);
  let scrollY = $state(0);
  let innerHeight = $state(800);
  let innerWidth = $state(1024);
  /** Document offset of the grid's top edge. */
  let top = $state(0);

  const geometry = $derived(gridGeometry(width, innerWidth <= 640));
  const rows = $derived(Math.ceil(store.tiles.length / geometry.columns));
  const range = $derived(visibleRows(scrollY - top, innerHeight, geometry.rowHeight, rows));
  const first = $derived(range.first * geometry.columns);
  const visible = $derived(store.tiles.slice(first, range.last * geometry.columns));

  $effect(() => setGridColumns(geometry.columns));

  // The grid's offset changes with the header height and the empty-state message.
  $effect(() => {
    void scrollY;
    void width;
    void store.tiles.length;
    if (container) top = container.getBoundingClientRect().top + window.scrollY;
  });

  // Load the next page when the end of the grid comes into view.
  $effect(() => {
    if (!sentinel) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) void store.loadMore();
      },
      { rootMargin: '800px' },
    );
    observer.observe(sentinel);
    return () => observer.disconnect();
  });

  // Keep the selection visible while moving with the keyboard (rows may not exist in the
  // DOM yet, so scroll by computed offsets).
  $effect(() => {
    const t = store.tileIndex;
    if (store.view !== 'grid') return;
    untrack(() => {
      const header = document.querySelector('header')?.getBoundingClientRect().bottom ?? 0;
      const y = top + Math.floor(t / geometry.columns) * geometry.rowHeight;
      if (y < window.scrollY + header) window.scrollTo({ top: y - header - 8 });
      else if (y + geometry.cell > window.scrollY + window.innerHeight)
        window.scrollTo({ top: y + geometry.cell - window.innerHeight + 8 });
    });
  });

  function onClick(e: MouseEvent, t: number) {
    if (e.shiftKey) store.selectTo(t);
    else if (store.selecting || e.ctrlKey || e.metaKey) store.toggleTile(t);
    // Click selects; clicking the selected tile again (or a double click) opens it.
    else if (t === store.tileIndex) store.openTile(t);
    else store.select(store.tiles[t]!.index);
  }

  const emptyText = $derived(
    store.stateFilter === 'undecided'
      ? 'Nothing left to decide here.'
      : store.stateFilter === 'all' && store.locationFilter === 'active'
        ? 'No photos yet. Copy them into inbox/ and press Rescan.'
        : 'No photos match this filter.',
  );
</script>

<svelte:window bind:scrollY bind:innerHeight bind:innerWidth />

{#if store.assets.length === 0 && !store.loading}
  <p class="empty">{emptyText}</p>
{/if}

<div
  class="grid"
  bind:this={container}
  bind:clientWidth={width}
  style:height="{Math.max(0, rows * geometry.rowHeight - geometry.gap)}px"
>
  <div
    class="window"
    style:transform="translateY({range.first * geometry.rowHeight}px)"
    style:grid-template-columns="repeat({geometry.columns}, {geometry.cell}px)"
    style:gap="{geometry.gap}px"
  >
    {#each visible as tile, i (tile.kind === 'stack' ? `g${tile.group.id}` : store.assets[tile.index]!.id)}
      {@const t = first + i}
      {@const a = store.assets[tile.index]!}
      {@const stack = tile.kind === 'stack' ? tile : null}
      {@const chosen = store.selecting ? tileSelection(tile, store.assets, store.selection) : 'none'}
      <button
        class="cell"
        class:stack={stack !== null}
        class:selected={t === store.tileIndex}
        class:chosen={chosen !== 'none'}
        class:keep={!stack && a.state === 'keep'}
        class:reject={!stack && a.state === 'reject'}
        style:height="{geometry.cell}px"
        aria-pressed={store.selecting ? chosen === 'all' : undefined}
        onclick={(e) => onClick(e, t)}
        ondblclick={() => {
          if (!store.selecting) store.openTile(t);
        }}
        title={stack ? `${stack.group.kind} group of ${stack.group.size}: open to compare` : `${a.path} · ${takenAt(a)}`}
        aria-label={stack ? `${stack.group.kind} group of ${stack.group.size}` : `${a.path}, ${a.state}`}
      >
        <img src={thumbUrl(a)} alt="" loading="lazy" decoding="async" />
        {#if store.selecting}
          <span class="check" class:on={chosen !== 'none'}>{chosen === 'all' ? '✓' : chosen === 'some' ? '–' : ''}</span>
        {/if}
        {#if stack}
          {@const decided = stack.members.filter((m) => store.assets[m]!.state !== 'undecided').length}
          <span class="badge count">❏ {stack.group.size}</span>
          {#if decided > 0}<span class="badge state progress">{decided}/{stack.members.length}</span>{/if}
        {:else}
          {#if a.state !== 'undecided'}
            <span class="badge state">{a.state === 'keep' ? '✓' : '✕'}</span>
          {/if}
          <span class="badges">
            {#if a.picked}<span class="badge" title="Picked">★</span>{/if}
            {#if a.suggested && !a.picked}<span class="badge" title="Suggested: sharpest of its group">✦</span>{/if}
            {#if a.rating}<span class="badge">{a.rating}★</span>{/if}
            {#if isVideo(a)}<span class="badge">▶</span>{/if}
            {#if a.files > 1}<span class="badge" title="{a.files} files (RAW, sidecar…)">+{a.files - 1}</span>{/if}
            {#each a.groups as g (g.id)}
              <span class="badge" title="{g.kind} group of {g.size}">{g.kind === 'duplicate' ? '⧉' : '❏'}{g.size}</span>
            {/each}
          </span>
        {/if}
      </button>
    {/each}
  </div>
</div>
<div bind:this={sentinel} class="sentinel">
  {#if store.loading}<span class="muted">Loading…</span>{/if}
</div>

<style>
  .grid {
    position: relative;
  }
  .window {
    display: grid;
    will-change: transform;
  }
  .cell {
    position: relative;
    padding: 0;
    border: 0;
    border-radius: 6px;
    overflow: hidden;
    background: var(--surface-2);
    outline-offset: -3px;
  }
  .cell img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
    transition:
      opacity 0.12s,
      transform 0.12s;
  }
  .cell.chosen {
    background: color-mix(in srgb, var(--focus) 45%, var(--surface-2));
  }
  .cell.chosen img {
    transform: scale(0.88);
    border-radius: 6px;
  }
  .check {
    position: absolute;
    z-index: 3;
    top: 6px;
    left: 6px;
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    border: 2px solid #fff;
    border-radius: 50%;
    background: rgb(0 0 0 / 0.35);
    color: #fff;
    font-size: 0.85rem;
    font-weight: 700;
    line-height: 1;
  }
  .check.on {
    background: var(--focus);
  }
  .cell.reject img {
    opacity: 0.4;
  }
  .cell.selected {
    outline: 3px solid var(--focus);
  }
  .cell.keep {
    box-shadow: inset 0 0 0 3px var(--keep);
  }
  /* A stack looks like a pile of photos, inside the same square as any tile. */
  .cell.stack {
    overflow: visible;
    background: transparent;
  }
  .cell.stack::before,
  .cell.stack::after {
    content: '';
    position: absolute;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--surface-2);
  }
  .cell.stack::before {
    inset: 0 0 8px 8px;
  }
  .cell.stack::after {
    inset: 4px 4px 4px 4px;
  }
  .cell.stack img {
    position: absolute;
    z-index: 1;
    left: 0;
    bottom: 0;
    width: calc(100% - 8px);
    height: calc(100% - 8px);
    border-radius: 6px;
  }
  .badge {
    position: relative;
    z-index: 2;
    padding: 1px 6px;
    border-radius: 999px;
    background: rgb(0 0 0 / 0.6);
    color: #fff;
    font-size: 0.75rem;
    line-height: 1.5;
  }
  .badge.state {
    position: absolute;
    top: 6px;
    right: 6px;
    font-weight: 700;
  }
  .stack .badge.state {
    top: 14px;
    right: 14px;
  }
  .keep .badge.state {
    background: var(--keep);
  }
  .reject .badge.state {
    background: var(--reject);
  }
  .badge.count {
    position: absolute;
    left: 5px;
    bottom: 5px;
    font-weight: 600;
  }
  .badge.progress {
    background: rgb(0 0 0 / 0.6);
    font-weight: 500;
  }
  .badges {
    position: absolute;
    z-index: 2;
    left: 5px;
    bottom: 5px;
    display: flex;
    flex-wrap: wrap;
    gap: 3px;
  }
  .sentinel {
    min-height: 48px;
    display: grid;
    place-items: center;
  }
  .empty {
    margin: 4rem auto;
    text-align: center;
    color: var(--muted);
  }
</style>
