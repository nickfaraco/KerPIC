import { describe, expect, it } from 'vitest';
import type { Asset, GroupRef } from './api';
import { buildTiles, stackGroup, tileOf } from './stacks';

function asset(id: number, groups: GroupRef[] = []): Asset {
  return {
    id,
    taken_at: id,
    tz_offset_min: null,
    taken_at_source: 'metadata',
    width: 10,
    height: 10,
    camera: null,
    location: 'inbox',
    path: `${id}.jpg`,
    format: 'jpeg',
    hash: String(id),
    state: 'undecided',
    picked: false,
    rating: null,
    motion_photo: false,
    ultra_hdr: false,
    duration_ms: null,
    error: null,
    files: 1,
    groups,
    sharpness: null,
    suggested: false,
  };
}
const burst = (id: number, rank: number, size = 3): GroupRef => ({ id, kind: 'burst', size, rank });
const similar = (id: number, rank: number, size = 5): GroupRef => ({ id, kind: 'similar', size, rank });

describe('stacks', () => {
  it('prefers similar over burst and ignores duplicates', () => {
    expect(stackGroup(asset(1, [burst(1, 0), similar(2, 3)]))?.id).toBe(2);
    expect(stackGroup(asset(1, [{ id: 3, kind: 'duplicate', size: 2, rank: 0 }]))).toBeNull();
  });

  it('collapses group members into one tile with the suggested photo as cover', () => {
    const assets = [asset(1), asset(2, [burst(7, 1)]), asset(3), asset(4, [burst(7, 0)]), asset(5, [burst(7, 2)])];
    const tiles = buildTiles(assets, true);
    expect(tiles.map((t) => t.kind)).toEqual(['photo', 'stack', 'photo']);
    const stack = tiles[1];
    expect(stack?.kind === 'stack' && stack.members).toEqual([1, 3, 4]);
    expect(stack?.index).toBe(3); // the rank-0 member
    expect(tileOf(tiles, 4)).toBe(1);
    expect(tileOf(tiles, 2)).toBe(2);
  });

  it('shows every photo when stacking is off', () => {
    const assets = [asset(1, [burst(7, 0)]), asset(2, [burst(7, 1)])];
    expect(buildTiles(assets, false)).toEqual([
      { kind: 'photo', index: 0 },
      { kind: 'photo', index: 1 },
    ]);
  });
});
