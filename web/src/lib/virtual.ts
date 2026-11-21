// Geometry of the virtualized grid (pure, unit-tested).

export interface GridGeometry {
  columns: number;
  /** Width and height of a (square) tile, in px. */
  cell: number;
  gap: number;
  /** Tile height plus gap. */
  rowHeight: number;
}

/** As many columns as fit tiles of at least 150 px (100 px on phones). */
export function gridGeometry(width: number, narrow: boolean): GridGeometry {
  const gap = narrow ? 3 : 6;
  const min = narrow ? 100 : 150;
  const columns = Math.max(1, Math.floor((Math.max(width, min) + gap) / (min + gap)));
  const cell = Math.max(1, (width - gap * (columns - 1)) / columns);
  return { columns, cell, gap, rowHeight: cell + gap };
}

/**
 * Rows to render for a viewport `height` px tall whose top is `offset` px below the
 * grid's top (negative while the grid starts below the viewport top), with `overscan`
 * extra rows on both sides.
 */
export function visibleRows(offset: number, height: number, rowHeight: number, rows: number, overscan = 3) {
  const first = Math.max(0, Math.floor(offset / rowHeight) - overscan);
  const last = Math.min(rows, Math.ceil((offset + height) / rowHeight) + overscan);
  return { first: Math.min(first, rows), last: Math.max(last, 0) };
}
