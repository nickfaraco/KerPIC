import { describe, expect, it } from 'vitest';
import type { Asset } from './api';
import { rangeIds, survivor, tileIds, tileSelection } from './selection';
import type { Tile } from './stacks';

const assets = [10, 11, 12, 13, 14].map((id) => ({ id }) as Asset);
// 10, a stack of 11 + 13, 12, 14
const tiles: Tile[] = [
  { kind: 'photo', index: 0 },
  { kind: 'stack', index: 3, group: { id: 1, kind: 'burst', size: 3, rank: 0 }, members: [1, 3] },
  { kind: 'photo', index: 2 },
  { kind: 'photo', index: 4 },
];

describe('selection', () => {
  it('treats a stack as its loaded members', () => {
    expect(tileIds(tiles[0]!, assets)).toEqual([10]);
    expect(tileIds(tiles[1]!, assets)).toEqual([11, 13]);
    expect(tileSelection(tiles[1]!, assets, new Set())).toBe('none');
    expect(tileSelection(tiles[1]!, assets, new Set([13, 10]))).toBe('some');
    expect(tileSelection(tiles[1]!, assets, new Set([11, 13]))).toBe('all');
  });

  it('selects ranges of tiles in both directions', () => {
    expect(rangeIds(tiles, assets, 0, 2)).toEqual([10, 11, 13, 12]);
    expect(rangeIds(tiles, assets, 2, 0)).toEqual([10, 11, 13, 12]);
    expect(rangeIds(tiles, assets, 3, 3)).toEqual([14]);
  });

  it('lands on the next photo that stays, else the previous one', () => {
    expect(survivor(assets, 1, new Set([11, 12]))).toBe(13);
    expect(survivor(assets, 1, new Set([10]))).toBe(11);
    expect(survivor(assets, 4, new Set([14, 13]))).toBe(12);
    expect(survivor(assets, 0, new Set([10, 11, 12, 13, 14]))).toBeNull();
  });
});
