import { describe, expect, it } from 'vitest';
import { classify, isDoubleTap } from './gestures';

const at = (x: number, y: number, t = 0) => ({ x, y, t });

describe('gesture classifier', () => {
  it('recognises taps', () => {
    expect(classify(at(100, 100, 0), at(104, 102, 120))).toEqual({ kind: 'tap', x: 104, y: 102 });
    // Held too long: not a tap.
    expect(classify(at(100, 100, 0), at(102, 100, 900)).kind).toBe('none');
  });

  it('recognises swipes in all four directions', () => {
    expect(classify(at(300, 200, 0), at(150, 210, 300))).toEqual({ kind: 'swipe', direction: 'left' });
    expect(classify(at(100, 200, 0), at(250, 190, 300))).toEqual({ kind: 'swipe', direction: 'right' });
    expect(classify(at(200, 400, 0), at(195, 250, 300))).toEqual({ kind: 'swipe', direction: 'up' });
    expect(classify(at(200, 100, 0), at(210, 250, 300))).toEqual({ kind: 'swipe', direction: 'down' });
  });

  it('accepts a short fast flick but not a short slow drag', () => {
    expect(classify(at(200, 200, 0), at(160, 200, 40))).toEqual({ kind: 'swipe', direction: 'left' });
    expect(classify(at(200, 200, 0), at(160, 200, 600)).kind).toBe('none');
  });

  it('ignores diagonal strokes', () => {
    expect(classify(at(100, 100, 0), at(200, 190, 200)).kind).toBe('none');
  });

  it('detects double taps by time and distance', () => {
    expect(isDoubleTap(at(100, 100, 0), at(110, 105, 250))).toBe(true);
    expect(isDoubleTap(at(100, 100, 0), at(110, 105, 500))).toBe(false);
    expect(isDoubleTap(at(100, 100, 0), at(200, 100, 100))).toBe(false);
    expect(isDoubleTap(null, at(100, 100, 100))).toBe(false);
  });
});
