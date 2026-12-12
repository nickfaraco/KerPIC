// Application state (Svelte 5 runes). One store, shared by all components.

import {
  api,
  previewUrl,
  uploadFile,
  type Asset,
  type BatchResponse,
  type Change,
  type DecisionState,
  type GroupDetail,
  type LocationFilter,
  type StateFilter,
  type Summary,
} from './api';
import { buildTiles, tileOf } from './stacks';
import { emptyProgress, isSupported, runQueue, type Progress } from './upload';
import { FIT, toggleActualSize, zoomAt, type Size, type ZoomView } from './zoom';
import { stackGroup } from './stacks';

export type View = 'grid' | 'loupe' | 'apply' | 'compare';

export interface CompareState {
  group: GroupDetail;
  /** Index into `group.members` of the focused photo. */
  focus: number;
  panes: 2 | 4;
  /** Eliminate mode: rejected members drop out of the panes. */
  eliminate: boolean;
  zoom: ZoomView;
  /** Size of one pane (all panes are equal), measured by the view. */
  pane: Size;
  /** Where to go back to. */
  from: View;
}

export interface UploadRun {
  /** checking: asking which files kerpic already has; sending; then done or cancelled. */
  phase: 'checking' | 'sending' | 'done' | 'cancelled';
  progress: Progress;
  /** Not sent: already in kerpic under the same name and size. */
  skipped: number;
  /** Not sent: not a photo or video format kerpic reads. */
  unsupported: number;
}

const PAGE_SIZE = 200;

class Store {
  view = $state<View>('grid');
  stateFilter = $state<StateFilter>('undecided');
  locationFilter = $state<LocationFilter>('active');

  assets = $state<Asset[]>([]);
  next = $state<string | null>(null);
  loading = $state(false);
  /** Index of the selected asset in `assets`. */
  index = $state(0);
  /** Collapse burst/similar groups into one grid tile. */
  stacked = $state(true);
  /** Zoom of the loupe (reset when the photo changes) and the size of its stage. */
  loupeZoom = $state<ZoomView>(FIT);
  loupePane = $state<Size>({ width: 1, height: 1 });
  compare = $state<CompareState | null>(null);

  summary = $state<Summary | null>(null);
  helpOpen = $state(false);
  /** A long-running action in progress ("Scanning…"). */
  busy = $state<string | null>(null);
  message = $state<{ text: string; error: boolean } | null>(null);
  /** The current or last upload (null once dismissed). */
  upload = $state<UploadRun | null>(null);
  #uploadAbort: AbortController | null = null;

  current = $derived(this.assets[this.index] ?? null);
  tiles = $derived(buildTiles(this.assets, this.stacked));
  /** Position of the selected asset's tile in the grid. */
  tileIndex = $derived(tileOf(this.tiles, this.index));

  #loadToken = 0;
  #messageTimer: ReturnType<typeof setTimeout> | undefined;

  /** Reload the list from the start (filters changed, or after apply/scan). */
  async reload() {
    const token = ++this.#loadToken;
    this.loading = true;
    try {
      const page = await api.assets(this.stateFilter, this.locationFilter, null, PAGE_SIZE);
      if (token !== this.#loadToken) return;
      this.assets = page.items;
      this.next = page.next;
      this.index = Math.min(this.index, Math.max(0, this.assets.length - 1));
    } catch (e) {
      this.notify(e, true);
    } finally {
      if (token === this.#loadToken) this.loading = false;
    }
    void this.refreshSummary();
  }

  async loadMore() {
    if (!this.next || this.loading) return;
    const token = this.#loadToken;
    this.loading = true;
    try {
      const page = await api.assets(this.stateFilter, this.locationFilter, this.next, PAGE_SIZE);
      if (token !== this.#loadToken) return;
      this.assets.push(...page.items);
      this.next = page.next;
    } catch (e) {
      this.notify(e, true);
    } finally {
      this.loading = false;
    }
  }

  async refreshSummary() {
    try {
      this.summary = await api.summary();
    } catch (e) {
      this.notify(e, true);
    }
  }

  setFilter(state: StateFilter, location: LocationFilter = this.locationFilter) {
    this.stateFilter = state;
    this.locationFilter = location;
    this.index = 0;
    void this.reload();
  }

  select(i: number) {
    if (this.assets.length === 0) return;
    const next = Math.max(0, Math.min(this.assets.length - 1, i));
    if (next !== this.index) this.loupeZoom = FIT;
    this.index = next;
    // Keep a page ahead loaded while moving through the list.
    if (this.assets.length - this.index < 30) void this.loadMore();
  }

  move(delta: number) {
    this.select(this.index + delta);
  }

  open(i = this.index) {
    this.select(i);
    if (this.current) this.view = 'loupe';
  }

  /** Move through grid tiles (a stack counts as one). */
  moveTile(delta: number) {
    const tiles = this.tiles;
    if (tiles.length === 0) return;
    const t = Math.max(0, Math.min(tiles.length - 1, this.tileIndex + delta));
    this.select(tiles[t]!.index);
  }

  /** Open the selected tile: a stack opens Compare, a photo the loupe. */
  openTile(t = this.tileIndex) {
    const tile = this.tiles[t];
    if (!tile) return;
    if (tile.kind === 'stack') void this.openCompare(tile.group.id, this.assets[tile.index]?.id);
    else this.open(tile.index);
  }

  toggleStacks() {
    this.stacked = !this.stacked;
  }

  async openCompare(groupId: number, focusAsset?: number) {
    try {
      const group = await api.group(groupId);
      const focus = Math.max(0, group.members.findIndex((m) => m.id === (focusAsset ?? group.suggested)));
      this.compare = {
        group,
        focus,
        panes: group.members.length > 2 ? 4 : 2,
        eliminate: false,
        zoom: FIT,
        pane: { width: 1, height: 1 },
        from: this.view === 'compare' ? 'grid' : this.view,
      };
      this.view = 'compare';
    } catch (e) {
      this.notify(e, true);
    }
  }

  /** Compare the group of the photo in the loupe (similar, burst or duplicate). */
  compareCurrentGroup() {
    const a = this.current;
    const group = a && (stackGroup(a) ?? a.groups.find((g) => g.size > 1));
    if (a && group) void this.openCompare(group.id, a.id);
    else this.notify('This photo is not in a group');
  }

  /** Keyboard zoom around the center, in the loupe or compare (sized by the focused photo). */
  zoomKey(kind: 'toggle' | 'in' | 'out') {
    const c = this.compare;
    const inCompare = this.view === 'compare' && c;
    const a = inCompare ? this.compareCurrent : this.current;
    const pane = inCompare ? c.pane : this.loupePane;
    const view = inCompare ? c.zoom : this.loupeZoom;
    if (!a) return;
    const image = imageSize(a);
    const center = { x: pane.width / 2, y: pane.height / 2 };
    const next =
      kind === 'toggle'
        ? toggleActualSize(view, pane, image)
        : zoomAt(view, kind === 'in' ? 1.5 : 1 / 1.5, center, pane, image);
    if (inCompare) c.zoom = next;
    else this.loupeZoom = next;
  }

  /** In eliminate mode with one photo left: keep it (and reject the rest). */
  compareConfirmLast() {
    const c = this.compare;
    if (c?.eliminate && this.compareCandidates.length === 1) void this.comparePick();
  }

  closeCompare() {
    const back = this.compare?.from ?? 'grid';
    // Show where we were in the grid/loupe: select the focused photo if it is loaded.
    const focused = this.compareCurrent;
    const i = focused ? this.assets.findIndex((a) => a.id === focused.id) : -1;
    if (i >= 0) this.index = i;
    this.compare = null;
    this.view = back === 'compare' ? 'grid' : back;
  }

  /** Members shown in compare: all, or in eliminate mode the ones not rejected. */
  get compareCandidates(): number[] {
    const c = this.compare;
    if (!c) return [];
    const all = c.group.members.map((_, i) => i);
    return c.eliminate ? all.filter((i) => c.group.members[i]!.state !== 'reject') : all;
  }

  get compareCurrent() {
    const c = this.compare;
    return c ? (c.group.members[c.focus] ?? null) : null;
  }

  /** Move the compare focus through the shown members. */
  compareMove(delta: number) {
    const c = this.compare;
    if (!c) return;
    const shown = this.compareCandidates;
    if (shown.length === 0) return;
    const at = Math.max(0, shown.indexOf(c.focus));
    c.focus = shown[Math.max(0, Math.min(shown.length - 1, at + delta))]!;
  }

  /** Decide the focused compare photo. In eliminate mode a rejection lets the next one move in. */
  compareSet(state: DecisionState) {
    const c = this.compare;
    const m = this.compareCurrent;
    if (!c || !m) return;
    const shown = this.compareCandidates;
    const at = shown.indexOf(c.focus);
    void this.decide([{ asset: m.id, state }]);
    if (c.eliminate && state === 'reject') {
      const remaining = shown.filter((i) => i !== c.focus);
      c.focus = remaining[Math.min(at, remaining.length - 1)] ?? c.focus;
    } else if (!c.eliminate) {
      this.compareMove(1);
    }
  }

  async comparePick() {
    const c = this.compare;
    const m = this.compareCurrent;
    if (!c || !m) return;
    try {
      const batch = await api.pick(c.group.id, m.id);
      this.applyBatch(batch);
      const others = c.group.members.length - 1;
      this.notify(`Kept this one; the other ${others === 1 ? 'photo is' : `${others} are`} rejected`);
    } catch (e) {
      this.notify(e, true);
    }
    void this.refreshSummary();
  }

  /** Every loaded copy of an asset: the grid list and the compare group. */
  private eachCopy(id: number, f: (a: Asset) => void) {
    for (const a of this.assets) if (a.id === id) f(a);
    for (const m of this.compare?.group.members ?? []) if (m.id === id) f(m);
  }

  /**
   * Change decisions, updating the list immediately and rolling back if the server
   * refuses. Photos stay in the list even if they no longer match the filter, so
   * nothing jumps under the cursor.
   */
  async decide(changes: Change[], advance = false) {
    const before = new Map<number, Pick<Asset, 'state' | 'picked' | 'rating'>>();
    for (const c of changes) {
      this.eachCopy(c.asset, (a) => {
        before.set(a.id, { state: a.state, picked: a.picked, rating: a.rating });
        if (c.state) a.state = c.state;
        if (c.picked !== undefined) a.picked = c.picked;
        if (c.rating !== undefined) a.rating = c.rating === 0 ? null : c.rating;
      });
    }
    if (advance) this.move(1);
    try {
      this.applyBatch(await api.decide(changes));
    } catch (e) {
      for (const [id, old] of before) this.eachCopy(id, (a) => Object.assign(a, old));
      this.notify(e, true);
    }
    void this.refreshSummary();
  }

  setState(state: DecisionState, advance = true) {
    if (this.view === 'compare') return this.compareSet(state);
    const a = this.current;
    if (!a) return;
    void this.decide([{ asset: a.id, state }], advance);
  }

  rate(rating: number) {
    const a = this.view === 'compare' ? this.compareCurrent : this.current;
    if (!a) return;
    void this.decide([{ asset: a.id, rating: a.rating === rating ? 0 : rating }]);
  }

  /** Keep the current photo and reject the rest of its group. */
  async pick() {
    if (this.view === 'compare') return this.comparePick();
    const a = this.current;
    const group = a?.groups.find((g) => g.kind === 'burst') ?? a?.groups[0];
    if (!a || !group) {
      this.notify('This photo is not in a group');
      return;
    }
    try {
      const batch = await api.pick(group.id, a.id);
      this.applyBatch(batch);
      this.notify(`Kept this one, rejected ${batch.decisions.length - 1} in the ${group.kind} group`);
    } catch (e) {
      this.notify(e, true);
    }
    void this.refreshSummary();
  }

  async undo() {
    await this.replay(api.undo, 'Nothing to undo', 'Undone');
  }

  async redo() {
    await this.replay(api.redo, 'Nothing to redo', 'Redone');
  }

  private async replay(call: () => Promise<BatchResponse>, nothing: string, done: string) {
    try {
      const batch = await call();
      if (batch.batch === null) {
        this.notify(nothing);
        return;
      }
      this.applyBatch(batch);
      // Jump to the first photo the undo/redo touched, if it is shown.
      const first = batch.decisions[0];
      if (first && this.compare) {
        const m = this.compare.group.members.findIndex((a) => a.id === first.asset);
        if (m >= 0) this.compare.focus = m;
      }
      const i = first ? this.assets.findIndex((a) => a.id === first.asset) : -1;
      if (i >= 0) this.index = i;
      this.notify(`${done} (${batch.decisions.length} ${batch.decisions.length === 1 ? 'photo' : 'photos'})`);
    } catch (e) {
      this.notify(e, true);
    }
    void this.refreshSummary();
  }

  private applyBatch(batch: BatchResponse) {
    for (const d of batch.decisions) {
      this.eachCopy(d.asset, (a) => {
        a.state = d.state;
        a.picked = d.picked;
        a.rating = d.rating;
      });
    }
  }

  async scan() {
    if (this.busy) return;
    this.busy = 'Scanning…';
    try {
      const r = await api.scan();
      const changes = r.new + r.changed + r.moved + r.missing;
      this.notify(
        changes === 0
          ? `No changes (${r.files_seen} files)`
          : `${r.new} new, ${r.changed} changed, ${r.moved} moved, ${r.missing} missing` +
              (r.errors.length ? ` · ${r.errors.length} errors` : ''),
        r.errors.length > 0,
      );
    } catch (e) {
      this.notify(e, true);
    } finally {
      this.busy = null;
    }
    await this.reload();
  }

  /**
   * Upload files into the inbox: drop unsupported ones, skip those already in kerpic
   * (same name and size), send the rest, then rescan so they show up.
   */
  async uploadFiles(list: File[]) {
    if (this.upload && (this.upload.phase === 'checking' || this.upload.phase === 'sending')) {
      this.notify('An upload is already running', true);
      return;
    }
    const supported = list.filter((f) => isSupported(f.name));
    const run: UploadRun = {
      phase: 'checking',
      progress: emptyProgress(supported),
      skipped: 0,
      unsupported: list.length - supported.length,
    };
    this.upload = run;
    const abort = new AbortController();
    this.#uploadAbort = abort;

    let toSend = supported;
    try {
      const known: boolean[] = [];
      for (let i = 0; i < supported.length; i += 1000) {
        const chunk = supported.slice(i, i + 1000);
        known.push(...(await api.uploadCheck(chunk.map((f) => ({ name: f.name, size: f.size })))));
      }
      toSend = supported.filter((_, i) => !known[i]);
    } catch {
      // Can't check: send everything; the server still refuses content it already has.
    }
    if (abort.signal.aborted) {
      this.upload = { ...run, phase: 'cancelled' };
      return;
    }

    const wakeLock = await navigator.wakeLock?.request('screen').catch(() => null);
    this.upload = { ...run, phase: 'sending', skipped: supported.length - toSend.length, progress: emptyProgress(toSend) };
    const progress = await runQueue(toSend, uploadFile, {
      concurrency: 3,
      signal: abort.signal,
      onProgress: (p) => {
        if (this.upload) this.upload = { ...this.upload, progress: p };
      },
    });
    void wakeLock?.release().catch(() => {});
    this.#uploadAbort = null;
    this.upload = { ...this.upload!, progress, phase: abort.signal.aborted ? 'cancelled' : 'done' };

    if (progress.added > 0) {
      if (this.busy) this.notify(`${progress.added} uploaded. Rescan when ${this.busy.toLowerCase()} is done.`);
      else await this.scan();
    }
  }

  cancelUpload() {
    this.#uploadAbort?.abort();
  }

  /** Hide a finished upload's summary. */
  dismissUpload() {
    if (this.upload && this.upload.phase !== 'checking' && this.upload.phase !== 'sending') this.upload = null;
  }

  /** Warm the browser cache with the previews around the selection. */
  prefetch() {
    for (const offset of [1, 2, -1]) {
      const a = this.assets[this.index + offset];
      if (a) new Image().src = previewUrl(a);
    }
  }

  notify(what: unknown, error = false) {
    const text = what instanceof Error ? what.message : String(what);
    this.message = { text, error };
    clearTimeout(this.#messageTimer);
    this.#messageTimer = setTimeout(() => (this.message = null), error ? 6000 : 2500);
  }
}

/** Display size of an asset for zoom layout (preview size if unknown). */
export function imageSize(a: Asset): Size {
  return { width: a.width ?? 2048, height: a.height ?? 2048 };
}

export const store = new Store();
