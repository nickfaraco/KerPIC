// Application state (Svelte 5 runes). One store, shared by all components.

import { SvelteSet } from 'svelte/reactivity';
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
  type TrashContents,
} from './api';
import { bytes, plural } from './format';
import { rangeIds, survivor, tileIds } from './selection';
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

export interface Message {
  text: string;
  error: boolean;
  /** Offered as a button; Undo (Ctrl/⌘+Z) runs it too while the message shows. */
  undo?: () => Promise<void>;
}

const PAGE_SIZE = 200;
/** The largest page the server gives. */
const MAX_PAGE = 1000;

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
  message = $state<Message | null>(null);

  /** Ids of the photos selected in the grid; empty = actions apply to the current photo. */
  selection = new SvelteSet<number>();
  /** Select mode: a plain click or tap selects even while nothing is selected yet. */
  selectMode = $state(false);
  selecting = $derived(this.selectMode || this.selection.size > 0);
  /** Selected photos that are in the inbox (the ones that can be removed from it). */
  selectedInInbox = $derived(
    this.selection.size === 0
      ? []
      : this.assets.filter((a) => a.location === 'inbox' && this.selection.has(a.id)).map((a) => a.id),
  );
  /** Assets at both ends of the last range; `end` is null when the last click was a toggle. */
  #anchor: number | null = null;
  #rangeEnd: number | null = null;

  /** The current or last upload (null once dismissed). */
  upload = $state<UploadRun | null>(null);
  #uploadAbort: AbortController | null = null;

  current = $derived(this.assets[this.index] ?? null);
  tiles = $derived(buildTiles(this.assets, this.stacked));
  /** Position of the selected asset's tile in the grid. */
  tileIndex = $derived(tileOf(this.tiles, this.index));

  #loadToken = 0;
  #loadingMore: Promise<boolean> | null = null;
  #messageTimer: ReturnType<typeof setTimeout> | undefined;

  /**
   * Reload the list from the start (filters changed, or after apply/scan). To stay in
   * place, `at` asks for at least `count` photos and selects the photo `id`.
   */
  async reload(at: { count: number; id: number | null } = { count: 0, id: null }) {
    const token = ++this.#loadToken;
    this.clearSelection();
    this.loading = true;
    try {
      const items: Asset[] = [];
      let next: string | null = null;
      do {
        const limit = Math.min(MAX_PAGE, Math.max(PAGE_SIZE, at.count - items.length));
        const page = await api.assets(this.stateFilter, this.locationFilter, next, limit);
        if (token !== this.#loadToken) return;
        items.push(...page.items);
        next = page.next;
      } while (next && items.length < at.count);
      this.assets = items;
      this.next = next;
      const i = at.id === null ? -1 : items.findIndex((a) => a.id === at.id);
      this.index = i >= 0 ? i : Math.min(this.index, Math.max(0, items.length - 1));
    } catch (e) {
      this.notify(e, true);
    } finally {
      if (token === this.#loadToken) this.loading = false;
    }
    void this.refreshSummary();
  }

  async loadMore() {
    if (!this.next || this.loading) return;
    await (this.#loadingMore = this.fetchMore(this.next, PAGE_SIZE));
  }

  /** Append the page after `next`. False if it failed or the list was reloaded meanwhile. */
  private async fetchMore(next: string, limit: number): Promise<boolean> {
    const token = this.#loadToken;
    this.loading = true;
    try {
      const page = await api.assets(this.stateFilter, this.locationFilter, next, limit);
      if (token !== this.#loadToken) return false;
      this.assets.push(...page.items);
      this.next = page.next;
      return true;
    } catch (e) {
      this.notify(e, true);
      return false;
    } finally {
      if (token === this.#loadToken) this.loading = false;
    }
  }

  /** Load the rest of the list. False if that didn't work out. */
  private async loadAll(): Promise<boolean> {
    const token = this.#loadToken;
    await this.#loadingMore;
    while (token === this.#loadToken && this.next) {
      if (!(await (this.#loadingMore = this.fetchMore(this.next, MAX_PAGE)))) return false;
    }
    return token === this.#loadToken;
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

  // ---- selecting several photos in the grid ----

  toggleSelectMode() {
    if (this.selecting) this.clearSelection();
    else this.selectMode = true;
  }

  clearSelection() {
    this.selection.clear();
    this.selectMode = false;
    this.#anchor = this.#rangeEnd = null;
  }

  /** Select or deselect a tile (a partly selected stack becomes fully selected). */
  toggleTile(t = this.tileIndex) {
    const tile = this.tiles[t];
    if (!tile) return;
    const ids = tileIds(tile, this.assets);
    const on = !ids.every((id) => this.selection.has(id));
    for (const id of ids) {
      if (on) this.selection.add(id);
      else this.selection.delete(id);
    }
    this.#anchor = this.assets[tile.index]!.id;
    this.#rangeEnd = null;
    this.select(tile.index);
  }

  /** Select from the last toggled (else the current) tile to tile `t`, replacing the last range. */
  selectTo(t: number) {
    const tile = this.tiles[Math.max(0, Math.min(this.tiles.length - 1, t))];
    if (!tile) return;
    const tileOfId = (id: number | null) => {
      const i = id === null ? -1 : this.assets.findIndex((a) => a.id === id);
      return i < 0 ? null : tileOf(this.tiles, i);
    };
    const from = tileOfId(this.#anchor) ?? this.tileIndex;
    const previous = tileOfId(this.#rangeEnd);
    if (previous !== null) for (const id of rangeIds(this.tiles, this.assets, from, previous)) this.selection.delete(id);
    for (const id of rangeIds(this.tiles, this.assets, from, this.tiles.indexOf(tile))) this.selection.add(id);
    this.#anchor = this.assets[this.tiles[from]!.index]!.id;
    this.#rangeEnd = this.assets[tile.index]!.id;
    this.select(tile.index);
  }

  /** Select every photo that matches the filter, loading the rest of the list first. */
  async selectAll() {
    if (this.next && !this.busy) this.busy = 'Loading all photos…';
    const loaded = await this.loadAll();
    if (this.busy === 'Loading all photos…') this.busy = null;
    if (!loaded) return;
    // Photos decided a moment ago still show, but no longer match.
    const matching = this.assets.filter((a) => this.stateFilter === 'all' || a.state === this.stateFilter);
    for (const a of matching) this.selection.add(a.id);
  }

  /** The selected photos when an action should apply to all of them, else null. */
  private get bulk(): number[] | null {
    return this.view === 'grid' && this.selection.size > 0 ? [...this.selection] : null;
  }

  /**
   * Photos imported by mistake: move the selection (or the current photo) from the inbox
   * to the trash right away. Decisions stay as they are and nothing else is applied.
   */
  async removeFromInbox() {
    if (this.busy) return;
    const bulk = this.bulk !== null;
    const ids = bulk ? this.selectedInInbox : this.current?.location === 'inbox' ? [this.current.id] : [];
    if (ids.length === 0) {
      if (bulk || this.current) this.notify('Only photos in the inbox can be removed. Reject the others instead.');
      return;
    }
    const at = { count: this.assets.length, id: survivor(this.assets, this.index, new Set(ids)) };
    this.busy = 'Moving to the trash…';
    try {
      const r = await api.removeFromInbox(ids);
      if (r.failed.length > 0)
        this.notify(`${plural(r.failed.length, 'file')} could not be moved: ${r.failed[0]!.error}`, true);
      else
        this.notify(`${plural(ids.length, 'photo')} moved to the trash`, false, () =>
          this.undoRemoval(r.apply_id, ids[0]!),
        );
    } catch (e) {
      this.notify(e, true); // e.g. a scan is running: keep the selection to try again
      return;
    } finally {
      this.busy = null;
    }
    await this.reload(at);
    if (!this.current && this.view === 'loupe') this.view = 'grid';
  }

  private async undoRemoval(applyId: number, show: number) {
    if (this.busy) return;
    this.busy = 'Putting photos back…';
    try {
      const r = await api.undoApply(applyId);
      if (r?.failed.length) this.notify(`${plural(r.failed.length, 'file')} could not go back: ${r.failed[0]!.error}`, true);
      else this.notify('Back in the inbox');
    } catch (e) {
      this.notify(e, true);
    } finally {
      this.busy = null;
    }
    await this.reload({ count: this.assets.length, id: show });
  }

  /** Delete the trash for good, if it still holds what the user confirmed. */
  async emptyTrash(confirmed: TrashContents) {
    if (this.busy) return;
    this.busy = 'Deleting…';
    try {
      const r = await api.emptyTrash(confirmed);
      const deleted = `${plural(r.deleted, 'file')} deleted, ${bytes(r.bytes)} freed`;
      if (r.failed.length > 0)
        this.notify(`${deleted}; ${plural(r.failed.length, 'file')} left: ${r.failed[0]!.error}`, true);
      else this.notify(deleted);
    } catch (e) {
      this.notify(e, true);
    } finally {
      this.busy = null;
    }
    await this.reload();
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

  /** Every loaded copy of the given assets: the grid list and the compare group. */
  private copies(ids: Iterable<number>): Map<number, Asset[]> {
    const map = new Map<number, Asset[]>();
    for (const id of ids) map.set(id, []);
    for (const a of this.assets) map.get(a.id)?.push(a);
    for (const m of this.compare?.group.members ?? []) map.get(m.id)?.push(m);
    return map;
  }

  /** After a new decision, Undo is about that and no longer about the last removal. */
  private dropUndoOffer() {
    if (this.message?.undo) this.message = null;
  }

  /**
   * Change decisions, updating the list immediately and rolling back if the server
   * refuses. Photos stay in the list even if they no longer match the filter, so
   * nothing jumps under the cursor.
   */
  async decide(changes: Change[], advance = false) {
    this.dropUndoOffer();
    const copies = this.copies(changes.map((c) => c.asset));
    const before = new Map<Asset, Pick<Asset, 'state' | 'picked' | 'rating'>>();
    for (const c of changes) {
      for (const a of copies.get(c.asset) ?? []) {
        before.set(a, { state: a.state, picked: a.picked, rating: a.rating });
        if (c.state) a.state = c.state;
        if (c.picked !== undefined) a.picked = c.picked;
        if (c.rating !== undefined) a.rating = c.rating === 0 ? null : c.rating;
      }
    }
    if (advance) this.move(1);
    try {
      this.applyBatch(await api.decide(changes));
    } catch (e) {
      for (const [a, old] of before) Object.assign(a, old);
      this.notify(e, true);
    }
    void this.refreshSummary();
  }

  setState(state: DecisionState, advance = true) {
    if (this.view === 'compare') return this.compareSet(state);
    const bulk = this.bulk;
    if (bulk) {
      this.clearSelection();
      this.notify(`${plural(bulk.length, 'photo')} marked ${state}`);
      void this.decide(bulk.map((asset) => ({ asset, state })));
      return;
    }
    const a = this.current;
    if (!a) return;
    void this.decide([{ asset: a.id, state }], advance);
  }

  rate(rating: number) {
    const bulk = this.bulk;
    if (bulk) {
      const all = this.assets.every((a) => !this.selection.has(a.id) || a.rating === rating);
      void this.decide(bulk.map((asset) => ({ asset, rating: all ? 0 : rating })));
      return;
    }
    const a = this.view === 'compare' ? this.compareCurrent : this.current;
    if (!a) return;
    void this.decide([{ asset: a.id, rating: a.rating === rating ? 0 : rating }]);
  }

  /** Keep the current photo and reject the rest of its group. */
  async pick() {
    if (this.view === 'compare') return this.comparePick();
    if (this.bulk) {
      this.notify('Pick works on one photo. Clear the selection first (Esc).');
      return;
    }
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
    const offered = this.message?.undo;
    if (offered) {
      this.message = null;
      return offered();
    }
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
    const copies = this.copies(batch.decisions.map((d) => d.asset));
    for (const d of batch.decisions) {
      for (const a of copies.get(d.asset) ?? []) {
        a.state = d.state;
        a.picked = d.picked;
        a.rating = d.rating;
      }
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

  notify(what: unknown, error = false, undo?: () => Promise<void>) {
    const text = what instanceof Error ? what.message : String(what);
    this.message = { text, error, undo };
    clearTimeout(this.#messageTimer);
    this.#messageTimer = setTimeout(() => (this.message = null), undo ? 10_000 : error ? 6000 : 2500);
  }
}

/** Display size of an asset for zoom layout (preview size if unknown). */
export function imageSize(a: Asset): Size {
  return { width: a.width ?? 2048, height: a.height ?? 2048 };
}

export const store = new Store();
