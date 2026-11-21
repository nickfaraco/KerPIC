<script lang="ts">
  import { onMount } from 'svelte';
  import { store } from '../lib/state.svelte';
  import { api, type ApplyResult, type PlanView } from '../lib/api';
  import { bytes, plural } from '../lib/format';

  let plan = $state<PlanView | null>(null);
  let result = $state<{ title: string; report: ApplyResult } | null>(null);
  let confirm = $state<HTMLDialogElement>();

  async function load() {
    try {
      plan = await api.plan();
    } catch (e) {
      store.notify(e, true);
    }
  }
  onMount(load);

  /** Moves grouped by destination folder, e.g. `library/2026/2026-11-02`. */
  const folders = $derived.by(() => {
    const map = new Map<string, { from: string; to: string }[]>();
    for (const op of plan?.ops ?? []) {
      const folder = op.to.slice(0, op.to.lastIndexOf('/'));
      map.set(folder, [...(map.get(folder) ?? []), op]);
    }
    return [...map.entries()].sort(([a], [b]) => a.localeCompare(b));
  });

  async function run(kind: 'apply' | 'undo') {
    confirm?.close();
    store.busy = kind === 'apply' ? 'Moving files…' : 'Putting files back…';
    try {
      const report = kind === 'apply' ? await api.apply() : await api.undoApply();
      if (report) {
        result = { title: kind === 'apply' ? 'Applied' : 'Undone', report };
      } else {
        store.notify('Nothing to undo');
      }
    } catch (e) {
      store.notify(e, true);
    } finally {
      store.busy = null;
    }
    await Promise.all([load(), store.reload()]);
  }
</script>

<section>
  <h1>Apply decisions</h1>
  <p class="muted">
    Keepers in the inbox move to <code>library/YEAR/DATE/</code>; rejects move to <code>trash/</code>. Nothing is deleted
    or overwritten, and you can undo the whole apply.
  </p>

  {#if result}
    <div class="result" class:failed={result.report.failed.length > 0}>
      <strong>{result.title}:</strong>
      {plural(result.report.done, 'file')} moved{#if result.report.failed.length}, {result.report.failed.length} failed{/if}.
      {#each result.report.failed as f (f.path)}
        <div class="muted">{f.path}: {f.error}</div>
      {/each}
    </div>
  {/if}

  {#if !plan}
    <p class="muted">Loading…</p>
  {:else}
    <div class="totals">
      <div class="card keep">
        <span class="big">{plan.keep_assets}</span>
        {plan.keep_assets === 1 ? 'photo' : 'photos'} to keep
        <span class="muted">{bytes(plan.keep_bytes)} → library/</span>
      </div>
      <div class="card reject">
        <span class="big">{plan.reject_assets}</span>
        {plan.reject_assets === 1 ? 'photo' : 'photos'} to reject
        <span class="muted">{bytes(plan.reject_bytes)} → trash/</span>
      </div>
    </div>

    <div class="buttons">
      <button class="btn primary" disabled={plan.ops.length === 0 || store.busy !== null} onclick={() => confirm?.showModal()}>
        Apply {plural(plan.ops.length, 'move')}
      </button>
      {#if plan.undoable_apply !== null}
        <button class="btn" disabled={store.busy !== null} onclick={() => run('undo')}>Undo last apply</button>
      {/if}
      <button class="btn" onclick={() => (store.view = 'grid')}>Back</button>
    </div>

    {#if plan.ops.length === 0}
      <p class="muted">Nothing to apply. Mark photos with Keep or Reject first.</p>
    {/if}

    {#each folders as [folder, ops] (folder)}
      <details>
        <summary><span class="folder">{folder}/</span> <span class="muted">{plural(ops.length, 'file')}</span></summary>
        <ul>
          {#each ops as op (op.from)}
            <li><span class="muted">{op.from}</span> → {op.to.slice(folder.length + 1)}</li>
          {/each}
        </ul>
      </details>
    {/each}
  {/if}
</section>

<dialog bind:this={confirm}>
  {#if plan}
    <h2>Move {plural(plan.ops.length, 'file')}?</h2>
    <p>
      {plural(plan.keep_assets, 'photo')} into the library and {plural(plan.reject_assets, 'photo')} into the trash. You
      can undo this afterwards.
    </p>
    <div class="buttons">
      <button class="btn primary" onclick={() => run('apply')}>Apply</button>
      <button class="btn" onclick={() => confirm?.close()}>Cancel</button>
    </div>
  {/if}
</dialog>

<style>
  section {
    max-width: 52rem;
    margin: 0 auto;
  }
  h1 {
    margin: 8px 0 4px;
    font-size: 1.4rem;
  }
  code {
    font-size: 0.9em;
  }
  .totals {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(14rem, 1fr));
    gap: 10px;
    margin: 18px 0;
  }
  .card {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 14px 16px;
    border: 1px solid var(--border);
    border-left-width: 5px;
    border-radius: var(--radius);
    background: var(--surface);
  }
  .card.keep {
    border-left-color: var(--keep);
  }
  .card.reject {
    border-left-color: var(--reject);
  }
  .big {
    font-size: 1.8rem;
    font-weight: 700;
    line-height: 1.1;
  }
  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 18px;
  }
  details {
    border-top: 1px solid var(--border);
    padding: 8px 0;
  }
  summary {
    cursor: pointer;
  }
  .folder {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 0.92em;
  }
  ul {
    margin: 8px 0 0;
    padding-left: 1.2em;
    font-size: 0.9rem;
    overflow-wrap: anywhere;
  }
  .result {
    margin: 14px 0;
    padding: 10px 14px;
    border-radius: var(--radius);
    background: color-mix(in srgb, var(--keep) 15%, var(--surface));
  }
  .result.failed {
    background: color-mix(in srgb, var(--reject) 15%, var(--surface));
  }
  dialog {
    max-width: min(28rem, 92vw);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
    color: var(--text);
    box-shadow: var(--shadow);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0.45);
  }
  dialog h2 {
    margin-top: 0;
    font-size: 1.15rem;
  }
</style>
