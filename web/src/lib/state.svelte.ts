// Application state (Svelte 5 runes). One store, shared by all components.

import {
  api,
  previewUrl,
  type Asset,
  type BatchResponse,
  type Change,
  type DecisionState,
  type LocationFilter,
  type StateFilter,
  type Summary,
} from './api';

export type View = 'grid' | 'loupe' | 'apply';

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

  summary = $state<Summary | null>(null);
  helpOpen = $state(false);
  /** A long-running action in progress ("Scanning…"). */
  busy = $state<string | null>(null);
  message = $state<{ text: string; error: boolean } | null>(null);

  current = $derived(this.assets[this.index] ?? null);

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
    this.index = Math.max(0, Math.min(this.assets.length - 1, i));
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

  /**
   * Change decisions, updating the list immediately and rolling back if the server
   * refuses. Photos stay in the list even if they no longer match the filter, so
   * nothing jumps under the cursor.
   */
  async decide(changes: Change[], advance = false) {
    const before = new Map(this.assets.filter((a) => changes.some((c) => c.asset === a.id)).map((a) => [a.id, { ...a }]));
    for (const c of changes) {
      const a = this.assets.find((x) => x.id === c.asset);
      if (!a) continue;
      if (c.state) a.state = c.state;
      if (c.picked !== undefined) a.picked = c.picked;
      if (c.rating !== undefined) a.rating = c.rating === 0 ? null : c.rating;
    }
    if (advance) this.move(1);
    try {
      this.applyBatch(await api.decide(changes));
    } catch (e) {
      for (const a of this.assets) {
        const old = before.get(a.id);
        if (old) Object.assign(a, old);
      }
      this.notify(e, true);
    }
    void this.refreshSummary();
  }

  setState(state: DecisionState, advance = true) {
    const a = this.current;
    if (!a) return;
    void this.decide([{ asset: a.id, state }], advance);
  }

  rate(rating: number) {
    const a = this.current;
    if (!a) return;
    void this.decide([{ asset: a.id, rating: a.rating === rating ? 0 : rating }]);
  }

  /** Keep the current photo and reject the rest of its group. */
  async pick() {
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
      // Jump to the first photo the undo/redo touched, if it is in the list.
      const first = batch.decisions[0];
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
      const a = this.assets.find((x) => x.id === d.asset);
      if (a) {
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

export const store = new Store();
