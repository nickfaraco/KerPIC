// Typed client for the kerpic HTTP API (ARCHITECTURE.md §11).

import type { UploadOutcome } from './upload';

export type DecisionState = 'undecided' | 'keep' | 'reject';
export type RootKind = 'inbox' | 'library' | 'trash';
export type GroupKind = 'duplicate' | 'burst' | 'similar';
export type TimeSource = 'metadata' | 'filename' | 'mtime';
export type StateFilter = DecisionState | 'all';
export type LocationFilter = 'active' | RootKind | 'all';

export interface GroupRef {
  id: number;
  kind: GroupKind;
  size: number;
  /** 0 = suggested best (burst/similar) or copy to keep (duplicate). */
  rank: number;
}

export interface Asset {
  id: number;
  taken_at: number | null;
  tz_offset_min: number | null;
  taken_at_source: TimeSource | null;
  width: number | null;
  height: number | null;
  camera: string | null;
  location: RootKind;
  path: string;
  format: string;
  hash: string;
  state: DecisionState;
  picked: boolean;
  rating: number | null;
  motion_photo: boolean;
  ultra_hdr: boolean;
  duration_ms: number | null;
  error: string | null;
  files: number;
  groups: GroupRef[];
  /** Comparable only within a group; higher = sharper. */
  sharpness: number | null;
  /** The sharpest photo of a burst/similar group it belongs to. */
  suggested: boolean;
}

export interface GroupMember extends Asset {
  rank: number;
  /** Perceptual-hash distance (0–64 bits) to the suggested photo. */
  distance: number | null;
}

export interface GroupDetail {
  id: number;
  kind: GroupKind;
  suggested: number | null;
  /** In capture-time order. */
  members: GroupMember[];
}

export interface FileInfo {
  id: number;
  role: 'primary' | 'raw' | 'video' | 'sidecar';
  location: RootKind;
  path: string;
  size: number;
  format: string;
  state: 'present' | 'missing';
  error: string | null;
}

export interface AssetDetail extends Asset {
  lat: number | null;
  lon: number | null;
  file_list: FileInfo[];
}

export interface Page {
  items: Asset[];
  next: string | null;
}

/** What emptying the trash would delete; sent back to confirm exactly that. */
export interface TrashContents {
  photos: number;
  files: number;
  bytes: number;
}

/** The last apply or removal that can be undone. */
export interface Undoable {
  id: number;
  /** Files that would go back. */
  files: number;
}

export interface PendingApply {
  keep_assets: number;
  keep_bytes: number;
  reject_assets: number;
  reject_bytes: number;
}

export interface Summary {
  undecided: number;
  keep: number;
  reject: number;
  inbox: number;
  library: number;
  trash: number;
  duplicate_groups: number;
  burst_groups: number;
  pending: PendingApply;
  undoable_apply: Undoable | null;
}

export interface Decision {
  asset: number;
  state: DecisionState;
  picked: boolean;
  rating: number | null;
}

export interface BatchResponse {
  batch: number | null;
  decisions: Decision[];
}

export interface Change {
  asset: number;
  state?: DecisionState;
  picked?: boolean;
  /** 1–5, or 0 to clear. */
  rating?: number;
}

export interface PlanView extends PendingApply {
  ops: { asset: number; from: string; to: string }[];
  undoable_apply: Undoable | null;
}

export interface ApplyResult {
  apply_id: number;
  done: number;
  failed: { path: string; error: string }[];
}

export interface ScanResult {
  files_seen: number;
  new: number;
  changed: number;
  moved: number;
  missing: number;
  rendered: number;
  errors: { path: string; error: string }[];
  elapsed_ms: number;
}

async function request<T>(method: 'GET' | 'POST', path: string, body?: unknown): Promise<T> {
  const response = await fetch(path, {
    method,
    headers: body === undefined ? undefined : { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await response.text();
  const data: unknown = text ? JSON.parse(text) : null;
  if (!response.ok) {
    const message =
      data && typeof data === 'object' && 'error' in data ? String(data.error) : `${response.status} ${response.statusText}`;
    throw new Error(message);
  }
  return data as T;
}

export const api = {
  summary: () => request<Summary>('GET', '/api/summary'),
  assets: (state: StateFilter, location: LocationFilter, after: string | null, limit = 200) => {
    const q = new URLSearchParams({ state, location, limit: String(limit) });
    if (after) q.set('after', after);
    return request<Page>('GET', `/api/assets?${q}`);
  },
  asset: (id: number) => request<AssetDetail>('GET', `/api/assets/${id}`),
  group: (id: number) => request<GroupDetail>('GET', `/api/groups/${id}`),
  decide: (changes: Change[]) => request<BatchResponse>('POST', '/api/decisions', { changes }),
  pick: (group: number, asset: number) => request<BatchResponse>('POST', `/api/groups/${group}/pick`, { asset }),
  undo: () => request<BatchResponse>('POST', '/api/undo', {}),
  redo: () => request<BatchResponse>('POST', '/api/redo', {}),
  plan: () => request<PlanView>('GET', '/api/apply/plan'),
  apply: () => request<ApplyResult>('POST', '/api/apply', {}),
  /** Refused if `id` is no longer the apply that would be undone. */
  undoApply: (id: number) => request<ApplyResult | null>('POST', `/api/apply/undo?id=${id}`, {}),
  /** Move inbox photos to the trash without a decision (undo with `undoApply`). */
  removeFromInbox: (assets: number[]) => request<ApplyResult>('POST', '/api/inbox/remove', { assets }),
  trash: () => request<TrashContents>('GET', '/api/trash'),
  /** Delete the trash for good; refused unless it still holds `confirmed`. */
  emptyTrash: (confirmed: TrashContents) =>
    request<{ deleted: number; bytes: number; failed: { path: string; error: string }[] }>(
      'POST',
      '/api/trash/empty',
      confirmed,
    ),
  scan: () => request<ScanResult>('POST', '/api/scan', {}),
  /** Per file: already in the inbox/library under this name and size (skip it). */
  uploadCheck: (files: { name: string; size: number }[]) =>
    request<{ known: boolean[] }>('POST', '/api/upload/check', { files }).then((r) => r.known),
};

/**
 * Upload one file into the inbox. XMLHttpRequest rather than fetch: fetch can't report
 * upload progress. The file's mtime goes along (kerpic's last-resort capture time).
 */
export function uploadFile(file: File, onProgress: (sent: number) => void, signal: AbortSignal): Promise<UploadOutcome> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) return reject(new DOMException('aborted', 'AbortError'));
    const xhr = new XMLHttpRequest();
    const q = new URLSearchParams({ name: file.name, mtime: String(file.lastModified) });
    xhr.open('POST', `/api/upload?${q}`);
    xhr.setRequestHeader('content-type', 'application/octet-stream');
    xhr.upload.onprogress = (e) => onProgress(e.loaded);
    xhr.onload = () => {
      let data: unknown = null;
      try {
        data = JSON.parse(xhr.responseText);
      } catch {
        // not JSON: reported by status below
      }
      if (xhr.status >= 200 && xhr.status < 300 && data) resolve(data as UploadOutcome);
      else
        reject(
          new Error(
            data && typeof data === 'object' && 'error' in data ? String(data.error) : `${xhr.status} ${xhr.statusText}`,
          ),
        );
    };
    xhr.onerror = () => reject(new Error('connection lost'));
    xhr.onabort = () => reject(new DOMException('aborted', 'AbortError'));
    signal.addEventListener('abort', () => xhr.abort(), { once: true });
    xhr.send(file);
  });
}

export const thumbUrl = (a: Asset) => `/api/thumb/${a.hash}`;
export const previewUrl = (a: Asset) => `/api/preview/${a.hash}`;
export const originalUrl = (a: Asset) => `/api/assets/${a.id}/original`;
/** Full resolution for zooming (original, or a cached render for HEIC/RAW). */
export const fullUrl = (a: Asset) => `/api/assets/${a.id}/full`;
