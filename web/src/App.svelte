<script lang="ts">
  import { onMount } from 'svelte';
  import { store } from './lib/state.svelte';
  import { handleKey } from './lib/keys';
  import Header from './components/Header.svelte';
  import Grid from './components/Grid.svelte';
  import Loupe from './components/Loupe.svelte';
  import Compare from './components/Compare.svelte';
  import ApplyView from './components/ApplyView.svelte';
  import Help from './components/Help.svelte';

  onMount(() => {
    void store.reload();
  });
</script>

<svelte:window onkeydown={handleKey} />

<Header />
<main>
  {#if store.view === 'apply'}
    <ApplyView />
  {:else}
    <!-- The grid stays mounted under the loupe, so its scroll position survives. -->
    <Grid />
    {#if store.view === 'loupe' && store.current}
      <Loupe />
    {:else if store.view === 'compare' && store.compare}
      <Compare />
    {/if}
  {/if}
</main>

{#if store.helpOpen}
  <Help />
{/if}

{#if store.busy}
  <div class="toast" role="status">{store.busy}</div>
{:else if store.message}
  <div class="toast" class:error={store.message.error} role="status">{store.message.text}</div>
{/if}

<style>
  main {
    padding: 12px;
    padding-bottom: calc(12px + env(safe-area-inset-bottom));
  }
  .toast {
    position: fixed;
    z-index: 50;
    left: 50%;
    bottom: calc(24px + env(safe-area-inset-bottom));
    transform: translateX(-50%);
    max-width: min(90vw, 36rem);
    padding: 0.6em 1em;
    border-radius: 999px;
    background: var(--text);
    color: var(--bg);
    box-shadow: var(--shadow);
    font-size: 0.93rem;
    text-align: center;
  }
  .toast.error {
    background: var(--reject);
    color: #fff;
  }
</style>
