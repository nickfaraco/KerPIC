<script lang="ts">
  import { store } from '../lib/state.svelte';
  import { setGridColumns } from '../lib/keys';
  import { thumbUrl } from '../lib/api';
  import { isVideo, takenAt } from '../lib/format';

  let grid = $state<HTMLElement>();
  let sentinel = $state<HTMLElement>();

  // Columns follow the window width; the keymap needs them for ↑/↓.
  $effect(() => {
    if (!grid) return;
    const el = grid;
    const update = () => setGridColumns(getComputedStyle(el).gridTemplateColumns.split(' ').length);
    const observer = new ResizeObserver(update);
    observer.observe(el);
    return () => observer.disconnect();
  });

  // Load the next page when the end of the grid comes into view.
  $effect(() => {
    if (!sentinel) return;
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) void store.loadMore();
    }, { rootMargin: '800px' });
    observer.observe(sentinel);
    return () => observer.disconnect();
  });

  // Keep the selection visible while moving with the keyboard (and after the loupe).
  $effect(() => {
    const t = store.tileIndex;
    if (store.view !== 'grid' || !grid) return;
    grid.children[t]?.scrollIntoView({ block: 'nearest' });
  });

  function onClick(t: number) {
    // Click selects; clicking the selected tile again (or a double click) opens it.
    if (t === store.tileIndex) store.openTile(t);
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

{#if store.assets.length === 0 && !store.loading}
  <p class="empty">{emptyText}</p>
{/if}

<div class="grid" bind:this={grid}>
  {#each store.tiles as tile, t (tile.kind === 'stack' ? `g${tile.group.id}` : store.assets[tile.index]!.id)}
    {@const a = store.assets[tile.index]!}
    {@const stack = tile.kind === 'stack' ? tile : null}
    <button
      class="cell"
      class:stack={stack !== null}
      class:selected={t === store.tileIndex}
      class:keep={!stack && a.state === 'keep'}
      class:reject={!stack && a.state === 'reject'}
      onclick={() => onClick(t)}
      ondblclick={() => store.openTile(t)}
      title={stack ? `${stack.group.kind} group of ${stack.group.size}: open to compare` : `${a.path} · ${takenAt(a)}`}
      aria-label={stack ? `${stack.group.kind} group of ${stack.group.size}` : `${a.path}, ${a.state}`}
    >
      <img src={thumbUrl(a)} alt="" loading="lazy" decoding="async" />
      {#if stack}
        {@const decided = stack.members.filter((i) => store.assets[i]!.state !== 'undecided').length}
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
<div bind:this={sentinel} class="sentinel">
  {#if store.loading}<span class="muted">Loading…</span>{/if}
</div>

<style>
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
    gap: 6px;
  }
  @media (max-width: 640px) {
    .grid {
      grid-template-columns: repeat(auto-fill, minmax(100px, 1fr));
      gap: 3px;
    }
  }
  .cell {
    position: relative;
    aspect-ratio: 1;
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
    transition: opacity 0.12s;
  }
  .cell.reject img {
    opacity: 0.4;
  }
  .cell.selected {
    outline: 3px solid var(--focus);
  }
  /* A stack looks like a pile of photos. */
  .cell.stack {
    overflow: visible;
    box-shadow:
      4px -4px 0 -1px var(--surface-2),
      4px -4px 0 0 var(--border),
      8px -8px 0 -2px var(--surface-2),
      8px -8px 0 -1px var(--border);
    margin: 8px 8px 0 0;
  }
  .cell.stack img {
    border-radius: 6px;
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
  .cell.keep {
    box-shadow: inset 0 0 0 3px var(--keep);
  }
  .badge {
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
  .keep .badge.state {
    background: var(--keep);
  }
  .reject .badge.state {
    background: var(--reject);
  }
  .badges {
    position: absolute;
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
