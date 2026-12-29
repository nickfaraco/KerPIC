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
  import SelectionBar from './components/SelectionBar.svelte';
  import TrashBar from './components/TrashBar.svelte';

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
<main class:with-bar={store.selecting}>
  {#if store.view === 'apply'}
    <ApplyView />
  {:else}
    <!-- The grid stays mounted under the loupe, so its scroll position survives. -->
    {#if store.locationFilter === 'trash'}
      <TrashBar />
    {/if}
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

<div class="bottom" class:raised={store.upload !== null}>
  {#if store.busy}
    <div class="toast" role="status">{store.busy}</div>
  {:else if store.message}
    <div class="toast" class:error={store.message.error} role="status">
      {store.message.text}
      {#if store.message.undo}<button class="undo" onclick={() => store.undo()}>Undo</button>{/if}
    </div>
  {/if}
  {#if store.selecting && store.view === 'grid'}
    <SelectionBar />
  {/if}
</div>

<style>
  main {
    padding: 12px;
    padding-bottom: calc(12px + env(safe-area-inset-bottom));
  }
  /* Room to scroll the last row above the selection bar. */
  main.with-bar {
    padding-bottom: calc(150px + env(safe-area-inset-bottom));
  }
  /* Messages, and below them the selection bar. */
  .bottom {
    position: fixed;
    z-index: 50;
    left: 0;
    right: 0;
    bottom: calc(16px + env(safe-area-inset-bottom));
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    pointer-events: none;
  }
  .toast {
    pointer-events: auto;
    max-width: min(90vw, 36rem);
    padding: 0.6em 1em;
    border-radius: 999px;
    background: var(--text);
    color: var(--bg);
    box-shadow: var(--shadow);
    font-size: 0.93rem;
    text-align: center;
  }
  .undo {
    margin-left: 0.6em;
    padding: 0.2em 0.8em;
    border: 1px solid currentColor;
    border-radius: 999px;
    background: none;
  }
  .toast.error {
    background: var(--reject);
    color: #fff;
  }
  /* Above the upload panel. */
  .bottom.raised {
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
