<script lang="ts">
  import { store } from '../lib/state.svelte';
  import { bindings, keyLabel } from '../lib/keys';
  import type { View } from '../lib/state.svelte';

  // Group the keymap by where it applies; bindings shared by several views go under "Everywhere".
  const titles: [string, (views: View[]) => boolean][] = [
    ['Grid', (v) => v.length === 1 && v[0] === 'grid'],
    ['Photo (loupe)', (v) => v.includes('loupe') && !v.includes('grid')],
    ['Compare', (v) => v.length === 1 && v[0] === 'compare'],
    ['Everywhere', (v) => v.includes('grid') && v.length > 1],
  ];
  const sections = titles.map(([title, match]) => ({ title, bindings: bindings.filter((b) => match(b.views)) }));
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={() => (store.helpOpen = false)}>
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
  <div class="panel" role="dialog" aria-label="Keyboard shortcuts" tabindex="-1" onclick={(e) => e.stopPropagation()}>
    <h2>Keyboard shortcuts</h2>
    {#each sections as section (section.title)}
    <h3>{section.title}</h3>
    <table>
      <tbody>
        {#each section.bindings as b (b.label + b.keys.join())}
          <tr>
            <td class="keys">
              {#each b.keys as k, i (k)}{#if i > 0}<span class="muted"> / </span>{/if}<kbd>{keyLabel(k)}</kbd>{/each}
            </td>
            <td>{b.label}</td>
          </tr>
        {/each}
      </tbody>
    </table>
    {/each}
    <p class="muted">Touch: tap a photo to select it, tap it again to open it. Tap Select first to choose several.</p>
    <button class="btn" onclick={() => (store.helpOpen = false)}>Close</button>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: grid;
    place-items: center;
    padding: 16px;
    background: rgb(0 0 0 / 0.5);
  }
  .panel {
    max-width: 34rem;
    max-height: 90vh;
    overflow-y: auto;
    padding: 18px 22px;
    border-radius: var(--radius);
    background: var(--surface);
    color: var(--text);
    box-shadow: var(--shadow);
  }
  h2 {
    margin: 0 0 10px;
    font-size: 1.15rem;
  }
  h3 {
    margin: 14px 0 4px;
    font-size: 0.8rem;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--muted);
  }
  table {
    border-collapse: collapse;
  }
  td {
    padding: 4px 0;
    vertical-align: top;
  }
  .keys {
    padding-right: 16px;
    white-space: nowrap;
  }
</style>
