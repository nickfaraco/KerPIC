<script lang="ts">
  import { store } from '../lib/state.svelte';

  const n = $derived(store.selection.size);
  const inInbox = $derived(store.selectedInInbox.length);
</script>

<div class="bar" role="toolbar" aria-label="Selected photos">
  <button class="btn icon" onclick={() => store.clearSelection()} title="Clear the selection (Esc)" aria-label="Clear the selection">✕</button>
  <span class="count" role="status">{n === 0 ? 'Choose photos' : `${n} selected`}</span>
  <button class="btn" onclick={() => store.selectAll()} title="Select every photo that matches the filter (Ctrl/⌘+A)"><span class="wide">Select all</span><span class="narrow">All</span></button>
  <button class="btn keep" disabled={n === 0} onclick={() => store.setState('keep')} title="Keep (K)">Keep</button>
  <button class="btn reject" disabled={n === 0} onclick={() => store.setState('reject')} title="Reject (X)">Reject</button>
  <button class="btn" disabled={n === 0} onclick={() => store.setState('undecided')} title="Back to undecided (U)">Undecided</button>
  <button
    class="btn"
    disabled={inInbox === 0 || store.busy !== null}
    onclick={() => store.removeFromInbox()}
    title="Imported by mistake: move to the trash now, without applying other decisions (Del)"
  >
    <span>Remove<span class="wide">&nbsp;from inbox</span></span>{#if inInbox > 0 && inInbox < n}&nbsp;({inInbox}){/if}
  </button>
</div>

<style>
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 6px;
    max-width: calc(100vw - 16px);
    padding: 8px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
    box-shadow: var(--shadow);
    pointer-events: auto;
  }
  .count {
    min-width: 6.5em;
    padding: 0 4px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .icon {
    width: 40px;
    padding: 0;
  }
  .narrow {
    display: none;
  }
  @media (max-width: 640px) {
    .wide {
      display: none;
    }
    .narrow {
      display: inline;
    }
    .btn {
      min-height: 44px;
    }
  }
</style>
