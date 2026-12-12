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
  import UploadPanel from './components/UploadPanel.svelte';

  onMount(() => {
    void store.reload();
  });

  const uploading = $derived(store.upload?.phase === 'checking' || store.upload?.phase === 'sending');
  let dropping = $state(false);

  const hasFiles = (e: DragEvent) => e.dataTransfer?.types.includes('Files') ?? false;

  function onDragOver(e: DragEvent) {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dropping = true;
  }

  function onDrop(e: DragEvent) {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dropping = false;
    // Dropped folders come through as entries without a supported extension and are left out.
    const files = Array.from(e.dataTransfer?.files ?? []);
    if (files.length > 0) void store.uploadFiles(files);
  }

  function onBeforeUnload(e: BeforeUnloadEvent) {
    if (uploading) e.preventDefault();
  }
</script>

<svelte:window
  onkeydown={handleKey}
  ondragover={onDragOver}
  ondragleave={(e) => {
    if (e.relatedTarget === null) dropping = false;
  }}
  ondrop={onDrop}
  onbeforeunload={onBeforeUnload}
/>

{#if dropping}
  <div class="dropzone" aria-hidden="true">Drop photos and videos to upload them to the inbox</div>
{/if}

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

{#if store.upload}
  <UploadPanel run={store.upload} />
{/if}

{#if store.busy}
  <div class="toast" class:raised={store.upload !== null} role="status">{store.busy}</div>
{:else if store.message}
  <div class="toast" class:raised={store.upload !== null} class:error={store.message.error} role="status">
    {store.message.text}
  </div>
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
  /* Above the upload panel. */
  .toast.raised {
    bottom: calc(200px + env(safe-area-inset-bottom));
  }
  .dropzone {
    position: fixed;
    z-index: 60;
    inset: 12px;
    display: grid;
    place-items: center;
    border: 3px dashed var(--accent);
    border-radius: var(--radius);
    background: color-mix(in srgb, var(--bg) 85%, transparent);
    color: var(--accent);
    font-size: 1.2rem;
    font-weight: 600;
    pointer-events: none;
  }
</style>
