<script lang="ts">
  import { store } from '../lib/state.svelte';
  import type { LocationFilter, StateFilter } from '../lib/api';
  import { ACCEPT } from '../lib/upload';

  let picker = $state<HTMLInputElement>();

  function onPicked() {
    if (!picker) return;
    const files = Array.from(picker.files ?? []);
    picker.value = ''; // picking the same files again must fire change again
    if (files.length > 0) void store.uploadFiles(files);
  }

  const tabs: { value: StateFilter; label: string }[] = [
    { value: 'undecided', label: 'Undecided' },
    { value: 'keep', label: 'Keep' },
    { value: 'reject', label: 'Reject' },
    { value: 'all', label: 'All' },
  ];

  function count(value: StateFilter): number | null {
    const s = store.summary;
    if (!s) return null;
    return value === 'all' ? s.undecided + s.keep + s.reject : s[value];
  }

  const pending = $derived(store.summary ? store.summary.pending.keep_assets + store.summary.pending.reject_assets : 0);

  function onLocation(e: Event) {
    const location = (e.currentTarget as HTMLSelectElement).value as LocationFilter;
    // The trash is mostly rejects, which the Undecided filter would hide.
    store.setFilter(location === 'trash' ? 'all' : store.stateFilter, location);
  }
</script>

<header>
  <button class="brand" onclick={() => (store.view = 'grid')} title="Back to the grid">kerpic</button>

  <nav class="tabs" aria-label="Filter by decision">
    {#each tabs as tab (tab.value)}
      <button
        class="tab"
        class:active={store.stateFilter === tab.value}
        aria-pressed={store.stateFilter === tab.value}
        onclick={() => {
          store.view = 'grid';
          store.setFilter(tab.value);
        }}
      >
        {tab.label}
        {#if count(tab.value) !== null}<span class="count">{count(tab.value)}</span>{/if}
      </button>
    {/each}
  </nav>

  <select aria-label="Location" value={store.locationFilter} onchange={onLocation}>
    <option value="active">Inbox + library</option>
    <option value="inbox">Inbox</option>
    <option value="library">Library</option>
    <option value="trash">Trash</option>
  </select>

  <button
    class="btn stacks"
    class:on={store.stacked}
    aria-pressed={store.stacked}
    onclick={() => store.toggleStacks()}
    title="Collapse bursts and similar photos into stacks (S)"
  >❏ Stacks</button>
  <button
    class="btn stacks"
    class:on={store.selecting}
    aria-pressed={store.selecting}
    onclick={() => {
      store.view = 'grid';
      store.toggleSelectMode();
    }}
    title="Select several photos (V, Shift+click or Ctrl/⌘+click)"
  >✓ Select</button>

  <div class="actions">
    <button class="btn icon" onclick={() => store.undo()} title="Undo (Ctrl/⌘+Z)" aria-label="Undo">↶</button>
    <button class="btn icon" onclick={() => store.redo()} title="Redo (Ctrl/⌘+Shift+Z)" aria-label="Redo">↷</button>
    <input bind:this={picker} type="file" multiple accept={ACCEPT} onchange={onPicked} hidden />
    <button
      class="btn"
      onclick={() => picker?.click()}
      disabled={store.upload?.phase === 'checking' || store.upload?.phase === 'sending'}
      title="Upload photos and videos into the inbox (or drop files on the page)"
    >
      Upload
    </button>
    <button class="btn" onclick={() => store.scan()} disabled={store.busy !== null} title="Look for new, changed and moved files">
      Rescan
    </button>
    <button
      class="btn"
      class:primary={pending > 0}
      onclick={() => (store.view = 'apply')}
      title="Move keepers to the library and rejects to the trash"
    >
      Apply{#if pending > 0}&nbsp;<span class="count">{pending}</span>{/if}
    </button>
    <button class="btn icon" onclick={() => (store.helpOpen = true)} title="Keyboard shortcuts (?)" aria-label="Help">?</button>
  </div>
</header>

<style>
  header {
    position: sticky;
    top: 0;
    z-index: 20;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
    min-height: var(--header-h);
    padding: 8px 12px;
    padding-top: calc(8px + env(safe-area-inset-top));
    background: color-mix(in srgb, var(--bg) 88%, transparent);
    backdrop-filter: blur(10px);
    border-bottom: 1px solid var(--border);
  }
  .brand {
    border: 0;
    background: none;
    padding: 0 4px;
    font-weight: 700;
    font-size: 1.1rem;
    letter-spacing: 0.02em;
    color: var(--accent);
  }
  .tabs {
    display: flex;
    padding: 3px;
    border-radius: 9px;
    background: var(--surface-2);
    overflow-x: auto;
  }
  .tab {
    display: inline-flex;
    gap: 0.4em;
    align-items: center;
    min-height: 34px;
    padding: 0 0.8em;
    border: 0;
    border-radius: 7px;
    background: none;
    color: var(--muted);
    white-space: nowrap;
  }
  .tab.active {
    background: var(--surface);
    color: var(--text);
    box-shadow: 0 1px 3px rgb(0 0 0 / 0.12);
  }
  .count {
    font-size: 0.8em;
    font-variant-numeric: tabular-nums;
    opacity: 0.75;
  }
  select {
    min-height: 40px;
    padding: 0 0.6em;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--surface);
    color: var(--text);
    font: inherit;
  }
  .stacks.on {
    background: var(--surface-2);
    border-color: var(--accent);
    color: var(--accent);
  }
  .actions {
    display: flex;
    gap: 6px;
    margin-left: auto;
  }
  .icon {
    width: 40px;
    padding: 0;
    font-size: 1.1rem;
  }
  @media (max-width: 640px) {
    .actions {
      flex-wrap: wrap;
      gap: 4px;
    }
    .actions .btn:not(.icon) {
      padding: 0 0.5em;
    }
    .tabs {
      order: 3;
      width: 100%;
    }
    .tab {
      flex: 1;
      justify-content: center;
    }
    select {
      order: 4;
      flex: 1;
    }
  }
</style>
