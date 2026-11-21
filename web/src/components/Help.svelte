<script lang="ts">
  import { store } from '../lib/state.svelte';
  import { bindings, keyLabel } from '../lib/keys';
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={() => (store.helpOpen = false)}>
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
  <div class="panel" role="dialog" aria-label="Keyboard shortcuts" tabindex="-1" onclick={(e) => e.stopPropagation()}>
    <h2>Keyboard shortcuts</h2>
    <table>
      <tbody>
        {#each bindings as b (b.label)}
          <tr>
            <td class="keys">
              {#each b.keys as k, i (k)}{#if i > 0}<span class="muted"> / </span>{/if}<kbd>{keyLabel(k)}</kbd>{/each}
            </td>
            <td>{b.label}</td>
          </tr>
        {/each}
      </tbody>
    </table>
    <p class="muted">Touch: tap a photo to select it, tap it again to open it.</p>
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
