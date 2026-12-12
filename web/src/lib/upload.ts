// Uploading files into the inbox: which files to send, and a queue that sends a few at a
// time with byte-level progress. The transport is injected, so this stays testable.

/** Extensions the server accepts (`kerpic_media::Format::from_path`); keep in sync. */
const EXTENSIONS = [
  'jpg', 'jpeg', 'heic', 'heif', 'avif', 'png', 'webp',
  'dng', 'cr2', 'cr3', 'nef', 'arw', 'raf', 'orf', 'rw2', 'pef', 'srw',
  'mp4', 'mov', 'xmp',
];
const SUPPORTED = new Set(EXTENSIONS);

/**
 * For `<input type="file" accept>`. Naming HEIC/HEIF explicitly asks iOS to hand over the
 * originals instead of JPEG conversions (it converts when the page doesn't list them).
 */
export const ACCEPT = ['image/*', 'video/*', 'image/heic', 'image/heif', ...EXTENSIONS.map((e) => `.${e}`)].join(',');

export function isSupported(name: string): boolean {
  const dot = name.lastIndexOf('.');
  return dot > 0 && SUPPORTED.has(name.slice(dot + 1).toLowerCase());
}

export interface UploadOutcome {
  status: 'added' | 'duplicate';
  path: string;
}

/** Sends one file, reporting bytes sent so far; rejects with an `AbortError` when aborted. */
export type Sender = (file: File, onProgress: (sent: number) => void, signal: AbortSignal) => Promise<UploadOutcome>;

export interface Progress {
  /** Files to send (after skipping unsupported and already-known ones). */
  total: number;
  added: number;
  /** Sent, but the server already had the content. */
  duplicate: number;
  failed: number;
  bytesTotal: number;
  bytesSent: number;
  errors: { name: string; error: string }[];
}

export function emptyProgress(files: File[]): Progress {
  return {
    total: files.length,
    added: 0,
    duplicate: 0,
    failed: 0,
    bytesTotal: files.reduce((sum, f) => sum + f.size, 0),
    bytesSent: 0,
    errors: [],
  };
}

export const finished = (p: Progress) => p.added + p.duplicate + p.failed;

/**
 * Send `files` with at most `concurrency` in flight. Failures are recorded and the rest go
 * on; aborting stops everything (files not finished count neither as sent nor as failed).
 */
export async function runQueue(
  files: File[],
  send: Sender,
  opts: { concurrency?: number; signal: AbortSignal; onProgress: (p: Progress) => void },
): Promise<Progress> {
  const progress = emptyProgress(files);
  const inFlight = new Map<number, number>();
  let completedBytes = 0;
  let next = 0;

  const report = () => {
    let sent = completedBytes;
    for (const bytes of inFlight.values()) sent += bytes;
    progress.bytesSent = sent;
    opts.onProgress({ ...progress, errors: [...progress.errors] });
  };

  const worker = async () => {
    while (next < files.length && !opts.signal.aborted) {
      const i = next++;
      const file = files[i];
      if (!file) break;
      inFlight.set(i, 0);
      try {
        const outcome = await send(
          file,
          (sent) => {
            inFlight.set(i, Math.min(sent, file.size));
            report();
          },
          opts.signal,
        );
        if (outcome.status === 'added') progress.added += 1;
        else progress.duplicate += 1;
        completedBytes += file.size;
      } catch (e) {
        if (opts.signal.aborted) break;
        progress.failed += 1;
        progress.errors.push({ name: file.name, error: e instanceof Error ? e.message : String(e) });
        completedBytes += file.size;
      } finally {
        inFlight.delete(i);
      }
      report();
    }
  };

  report();
  await Promise.all(Array.from({ length: Math.max(1, opts.concurrency ?? 3) }, worker));
  inFlight.clear();
  report();
  return progress;
}
