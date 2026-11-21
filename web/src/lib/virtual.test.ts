import { describe, expect, it } from 'vitest';
import { gridGeometry, visibleRows } from './virtual';

describe('virtual grid', () => {
  it('fits as many columns as allowed by the minimum tile size', () => {
    const g = gridGeometry(1000, false);
    expect(g.columns).toBe(6); // (1000 + 6) / 156
    expect(g.cell * g.columns + g.gap * (g.columns - 1)).toBeCloseTo(1000);
    expect(gridGeometry(351, true).columns).toBe(3);
    expect(gridGeometry(0, false).columns).toBe(1);
  });

  it('renders only the rows in view plus overscan', () => {
    // 1000 rows of 100 px, viewport 800 px tall scrolled 5000 px into the grid.
    expect(visibleRows(5000, 800, 100, 1000)).toEqual({ first: 47, last: 61 });
    // Grid still below the top of the viewport.
    expect(visibleRows(-300, 800, 100, 1000)).toEqual({ first: 0, last: 8 });
    // Near the end.
    expect(visibleRows(99_500, 800, 100, 1000)).toEqual({ first: 992, last: 1000 });
  });
});
