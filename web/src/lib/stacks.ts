// Collapsing burst / similar groups into one grid tile ("stacks").

import type { Asset, GroupRef } from './api';

export type Tile =
  | { kind: 'photo'; index: number }
  /** `index` is the cover (suggested best when loaded); `members` are indices into the asset list. */
  | { kind: 'stack'; index: number; group: GroupRef; members: number[] };

/** The group an asset is stacked by: similar (usually the larger) first, then burst. */
export function stackGroup(a: Asset): GroupRef | null {
  return (
    a.groups.find((g) => g.kind === 'similar' && g.size > 1) ??
    a.groups.find((g) => g.kind === 'burst' && g.size > 1) ??
    null
  );
}

/**
 * Tiles for the grid. Without stacking, one tile per asset. With stacking, all loaded
 * members of a group share the tile at the position of the first one; its cover is the
 * suggested best (rank 0) if it is loaded.
 */
export function buildTiles(assets: Asset[], stacked: boolean): Tile[] {
  if (!stacked) return assets.map((_, index) => ({ kind: 'photo', index }));
  const tiles: Tile[] = [];
  const byGroup = new Map<number, Extract<Tile, { kind: 'stack' }>>();
  assets.forEach((a, index) => {
    const group = stackGroup(a);
    if (!group) {
      tiles.push({ kind: 'photo', index });
      return;
    }
    const tile = byGroup.get(group.id);
    if (tile) {
      tile.members.push(index);
      if (group.rank === 0) tile.index = index;
      return;
    }
    const created = { kind: 'stack' as const, index, group, members: [index] };
    byGroup.set(group.id, created);
    tiles.push(created);
  });
  return tiles;
}

/** Position of the tile showing asset `index` (its own tile or its stack). */
export function tileOf(tiles: Tile[], index: number): number {
  const i = tiles.findIndex((t) => (t.kind === 'photo' ? t.index === index : t.members.includes(index)));
  return Math.max(0, i);
}
