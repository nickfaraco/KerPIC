<script lang="ts">
  import { store, type UploadRun } from '../lib/state.svelte';
  import { bytes, plural } from '../lib/format';
  import { finished } from '../lib/upload';

  const { run }: { run: UploadRun } = $props();

  const p = $derived(run.progress);
  const active = $derived(run.phase === 'checking' || run.phase === 'sending');
  const percent = $derived(p.bytesTotal > 0 ? Math.round((p.bytesSent / p.bytesTotal) * 100) : 0);

  const title = $derived.by(() => {
    switch (run.phase) {
      case 'checking':
        return 'Checking what kerpic already has…';
      case 'sending':
        return `Uploading ${Math.min(finished(p) + 1, p.total)} of ${p.total}`;
      case 'cancelled':
        return 'Upload cancelled';
      default:
        return p.failed > 0 ? 'Upload finished with errors' : 'Upload finished';
    }
  });

  const counts = $derived(
    [
      p.added > 0 && `${p.added} added`,
      p.duplicate + run.skipped > 0 && `${p.duplicate + run.skipped} already in kerpic`,
      p.failed > 0 && `${p.failed} failed`,
      run.unsupported > 0 && `${plural(run.unsupported, 'file')} not supported`,
    ].filter(Boolean),
  );
</script>

<section class="panel" role="status" aria-live="polite">
  <div class="head">
    <strong>{title}</strong>
    {#if active}
      <button class="btn" onclick={() => store.cancelUpload()}>Cancel</button>
    {:else}
      <button class="btn icon" onclick={() => store.dismissUpload()} aria-label="Close">✕</button>
    {/if}
  </div>

  {#if run.phase === 'sending' || p.bytesSent > 0}
    <div class="bar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={percent}>
      <div class="fill" style:width="{percent}%"></div>
    </div>
    <div class="muted">{bytes(p.bytesSent)} of {bytes(p.bytesTotal)}</div>
  {/if}

  {#if counts.length > 0}
    <div>{counts.join(' · ')}</div>
  {/if}
  {#if active}
    <div class="muted">Keep this page open until it's done.</div>
  {/if}

  {#if p.errors.length > 0}
    <details>
      <summary>Errors</summary>
      <ul>
        {#each p.errors.slice(0, 20) as e, i (i)}
          <li><code>{e.name}</code>: {e.error}</li>
        {/each}
        {#if p.errors.length > 20}<li>…and {p.errors.length - 20} more</li>{/if}
      </ul>
    </details>
  {/if}
</section>

<style>
  .panel {
    position: fixed;
    z-index: 45;
    right: 16px;
    bottom: calc(16px + env(safe-area-inset-bottom));
    width: min(24rem, calc(100vw - 32px));
    display: grid;
    gap: 8px;
    padding: 12px 14px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
    box-shadow: var(--shadow);
    font-size: 0.93rem;
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .bar {
    height: 8px;
    border-radius: 999px;
    background: var(--surface-2);
    overflow: hidden;
  }
  .fill {
    height: 100%;
    background: var(--accent);
    transition: width 0.2s;
  }
  .muted {
    color: var(--muted);
  }
  ul {
    margin: 6px 0 0;
    padding-left: 1.2em;
    max-height: 10rem;
    overflow: auto;
  }
  code {
    word-break: break-all;
  }
  @media (max-width: 600px) {
    .panel {
      right: 8px;
      left: 8px;
      width: auto;
    }
  }
</style>
