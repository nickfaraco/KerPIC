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
    const i = store.index;
    if (store.view !== 'grid' || !grid) return;
    grid.children[i]?.scrollIntoView({ block: 'nearest' });
  });

  function onClick(i: number) {
    // Click selects; clicking the selected photo again (or a double click) opens it.
    if (i === store.index) store.open(i);
    else store.select(i);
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
  {#each store.assets as a, i (a.id)}
    <button
      class="cell"
      class:selected={i === store.index}
      class:keep={a.state === 'keep'}
      class:reject={a.state === 'reject'}
      onclick={() => onClick(i)}
      ondblclick={() => store.open(i)}
      title="{a.path} · {takenAt(a)}"
      aria-label="{a.path}, {a.state}"
    >
      <img src={thumbUrl(a)} alt="" loading="lazy" decoding="async" />
      {#if a.state !== 'undecided'}
        <span class="badge state">{a.state === 'keep' ? '✓' : '✕'}</span>
      {/if}
      <span class="badges">
        {#if a.picked}<span class="badge">★</span>{/if}
        {#if a.rating}<span class="badge">{a.rating}★</span>{/if}
        {#if isVideo(a)}<span class="badge">▶</span>{/if}
        {#if a.files > 1}<span class="badge" title="{a.files} files (RAW, sidecar…)">+{a.files - 1}</span>{/if}
        {#each a.groups as g (g.id)}
          <span class="badge" title="{g.kind} group of {g.size}">{g.kind === 'duplicate' ? '⧉' : '❏'}{g.size}</span>
        {/each}
      </span>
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
