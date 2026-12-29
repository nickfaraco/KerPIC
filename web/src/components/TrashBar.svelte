<script lang="ts">
  import { store } from '../lib/state.svelte';
  import { api, type TrashContents } from '../lib/api';
  import { bytes, plural } from '../lib/format';

  let contents = $state<TrashContents | null>(null);
  let confirm = $state<HTMLDialogElement>();

  const inTrash = $derived(store.summary?.trash);

  async function load() {
    try {
      contents = await api.trash();
    } catch (e) {
      store.notify(e, true);
    }
  }
  $effect(() => {
    void inTrash; // look again when photos came or went
    void load();
  });

  async function ask() {
    await load(); // the question must show what is there now
    if (contents && contents.files > 0) confirm?.showModal();
  }

  async function empty() {
    confirm?.close();
    if (contents) await store.emptyTrash(contents);
    await load();
  }
</script>

<div class="bar">
  {#if contents}
    <span>
      {#if contents.files === 0}
        The trash is empty.
      {:else}
        {plural(contents.photos, 'photo')} in the trash, using {bytes(contents.bytes)}.
      {/if}
    </span>
    {#if contents.files > 0}
      <button class="btn reject" disabled={store.busy !== null} onclick={ask}>Empty trash…</button>
    {/if}
  {/if}
</div>

<dialog bind:this={confirm}>
  {#if contents}
    <h2>Delete {plural(contents.photos, 'photo')} for good?</h2>
    <p>
      This deletes {plural(contents.files, 'file')} ({bytes(contents.bytes)}) from the disk, including photos the current
      filter hides. It can't be undone.
    </p>
    <div class="buttons">
      <!-- svelte-ignore a11y_autofocus -->
      <button class="btn" autofocus onclick={() => confirm?.close()}>Cancel</button>
      <button class="btn reject on" onclick={empty}>Delete for good</button>
    </div>
  {/if}
</dialog>

<style>
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px 12px;
    min-height: 40px;
    margin-bottom: 12px;
  }
  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
</style>
