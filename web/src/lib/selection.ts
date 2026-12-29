// Selecting several grid tiles. The selection is a set of asset ids; a stack stands for
// its loaded members.

import type { Asset } from './api';
import type { Tile } from './stacks';

/** Ids of the assets a tile stands for. */
export function tileIds(tile: Tile, assets: Asset[]): number[] {
  return (tile.kind === 'stack' ? tile.members : [tile.index]).map((i) => assets[i]!.id);
}

/** Ids of all assets from tile `a` to tile `b`, both included, in either direction. */
export function rangeIds(tiles: Tile[], assets: Asset[], a: number, b: number): number[] {
  return tiles.slice(Math.min(a, b), Math.max(a, b) + 1).flatMap((t) => tileIds(t, assets));
}

/** Whether all, some or none of a tile's assets are selected. */
export function tileSelection(tile: Tile, assets: Asset[], selected: ReadonlySet<number>): 'all' | 'some' | 'none' {
  const ids = tileIds(tile, assets);
  const n = ids.filter((id) => selected.has(id)).length;
  return n === 0 ? 'none' : n === ids.length ? 'all' : 'some';
}

/**
 * The asset to land on once `removed` are gone: the next one that stays after `index`,
 * or else the closest before it.
 */
export function survivor(assets: Asset[], index: number, removed: ReadonlySet<number>): number | null {
  const stays = (a: Asset) => !removed.has(a.id);
  return (assets.slice(index).find(stays) ?? assets.slice(0, index).reverse().find(stays))?.id ?? null;
}
