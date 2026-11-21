import { describe, expect, it } from 'vitest';
import { FIT, actualSizeScale, clamp, layout, needsFullResolution, pan, toggleActualSize, zoomAt } from './zoom';

const pane = { width: 800, height: 600 };
const image = { width: 4000, height: 3000 };

describe('zoom', () => {
  it('fits and centers', () => {
    expect(layout(FIT, pane, image)).toEqual({ left: 0, top: 0, width: 800, height: 600 });
    const tall = layout(FIT, pane, { width: 1000, height: 2000 });
    expect(tall).toEqual({ left: 250, top: 0, width: 300, height: 600 });
  });

  it('keeps the point under the cursor fixed while zooming', () => {
    const at = { x: 200, y: 150 };
    const before = layout(FIT, pane, image);
    const u = (at.x - before.left) / before.width;
    const view = zoomAt(FIT, 2, at, pane, image);
    const after = layout(view, pane, image);
    expect(view.scale).toBe(2);
    expect(after.left + u * after.width).toBeCloseTo(at.x);
  });

  it('never zooms out past fit and never shows a gap at the edges', () => {
    expect(clamp({ scale: 0.3, cx: 0.5, cy: 0.5 }, pane, image).scale).toBe(1);
    const view = pan(zoomAt(FIT, 3, { x: 400, y: 300 }, pane, image), 10_000, 10_000, pane, image);
    const box = layout(view, pane, image);
    expect(box.left).toBe(0);
    expect(box.top).toBe(0);
  });

  it('toggles between fit and actual pixels', () => {
    const actual = toggleActualSize(FIT, pane, image);
    expect(actual.scale).toBeCloseTo(actualSizeScale(pane, image)); // 5×
    expect(layout(actual, pane, image).width).toBeCloseTo(4000);
    expect(toggleActualSize(actual, pane, image)).toEqual(FIT);
  });

  it('asks for full resolution only beyond the preview size', () => {
    expect(needsFullResolution(FIT, pane, image)).toBe(false);
    expect(needsFullResolution({ scale: 3, cx: 0.5, cy: 0.5 }, pane, image)).toBe(true);
  });
});
