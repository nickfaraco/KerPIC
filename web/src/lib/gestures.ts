// Touch gestures: a pure classifier (unit-tested) and a Svelte action that feeds it
// pointer events. Mouse input only pans; swipes and taps come from touch and pen.

export interface Sample {
  x: number;
  y: number;
  /** Milliseconds. */
  t: number;
}

export type Direction = 'left' | 'right' | 'up' | 'down';

export type Gesture = { kind: 'tap'; x: number; y: number } | { kind: 'swipe'; direction: Direction } | { kind: 'none' };

export const THRESHOLDS = {
  /** A swipe travels at least this far… */
  minDistance: 60,
  /** …or is a flick: this fast (px/ms) over at least `flickDistance`. */
  flickVelocity: 0.6,
  flickDistance: 25,
  /** The main axis must dominate the other by this factor. */
  axisRatio: 1.5,
  /** A tap moves less than this and is quicker than `tapTime`. */
  tapDistance: 10,
  tapTime: 300,
  /** Two taps within this time and distance make a double tap. */
  doubleTapTime: 300,
  doubleTapDistance: 30,
};

/** What a single-finger stroke from `start` to `end` was. */
export function classify(start: Sample, end: Sample, th = THRESHOLDS): Gesture {
  const dx = end.x - start.x;
  const dy = end.y - start.y;
  const dt = Math.max(1, end.t - start.t);
  const distance = Math.hypot(dx, dy);

  if (distance < th.tapDistance && dt <= th.tapTime) return { kind: 'tap', x: end.x, y: end.y };

  const horizontal = Math.abs(dx) >= th.axisRatio * Math.abs(dy);
  const vertical = Math.abs(dy) >= th.axisRatio * Math.abs(dx);
  if (!horizontal && !vertical) return { kind: 'none' }; // diagonal: ambiguous

  const flick = distance / dt >= th.flickVelocity && distance >= th.flickDistance;
  if (distance < th.minDistance && !flick) return { kind: 'none' };

  const direction: Direction = horizontal ? (dx < 0 ? 'left' : 'right') : dy < 0 ? 'up' : 'down';
  return { kind: 'swipe', direction };
}

/** Whether `tap` completes a double tap started by `previous`. */
export function isDoubleTap(previous: Sample | null, tap: Sample, th = THRESHOLDS): boolean {
  return (
    previous !== null &&
    tap.t - previous.t <= th.doubleTapTime &&
    Math.hypot(tap.x - previous.x, tap.y - previous.y) <= th.doubleTapDistance
  );
}

export interface GestureHandlers {
  /** Whether the content is zoomed in (one finger then pans instead of swiping). */
  zoomed: () => boolean;
  swipe?: (direction: Direction) => void;
  tap?: (x: number, y: number) => void;
  doubleTap?: (x: number, y: number) => void;
  /** Incremental pinch: multiply the zoom by `factor` around `x`, `y` (element pixels). */
  pinch?: (factor: number, x: number, y: number) => void;
  /** Incremental pan by `dx`, `dy` pixels. */
  pan?: (dx: number, dy: number) => void;
}

/**
 * `use:gestures={handlers}`. Coordinates passed to handlers are relative to the element.
 * The element should have `touch-action: none`.
 */
export function gestures(node: HTMLElement, initial: GestureHandlers) {
  let h = initial;
  const pointers = new Map<number, Sample>();
  let start: (Sample & { type: string }) | null = null;
  let lastTap: Sample | null = null;
  let panned = false;
  let pinchDistance = 0;

  const local = (e: PointerEvent): Sample => {
    const r = node.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top, t: e.timeStamp };
  };
  const twoFingers = () => {
    const [a, b] = [...pointers.values()];
    return a && b ? { distance: Math.hypot(a.x - b.x, a.y - b.y), x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 } : null;
  };

  function down(e: PointerEvent) {
    // Leave video controls and buttons alone.
    if ((e.target as Element | null)?.closest('video, button, a, input')) return;
    try {
      node.setPointerCapture(e.pointerId);
    } catch {
      // Synthetic or already-released pointers can't be captured; gestures still work.
    }
    pointers.set(e.pointerId, local(e));
    if (pointers.size === 1) {
      start = { ...local(e), type: e.pointerType };
      panned = false;
    } else if (pointers.size === 2) {
      start = null; // a pinch is never a swipe or tap
      pinchDistance = twoFingers()?.distance ?? 0;
    }
  }

  function move(e: PointerEvent) {
    const previous = pointers.get(e.pointerId);
    if (!previous) return;
    const now = local(e);
    pointers.set(e.pointerId, now);
    if (pointers.size >= 2) {
      const f = twoFingers();
      if (f && pinchDistance > 0 && h.pinch) h.pinch(f.distance / pinchDistance, f.x, f.y);
      if (f) pinchDistance = f.distance;
    } else if (h.zoomed() || start?.type === 'mouse') {
      if (h.zoomed() && h.pan) {
        h.pan(now.x - previous.x, now.y - previous.y);
        panned = true;
      }
    }
  }

  function up(e: PointerEvent) {
    const end = local(e);
    pointers.delete(e.pointerId);
    if (pointers.size > 0 || !start) {
      if (pointers.size === 0) start = null;
      return;
    }
    const begin = start;
    start = null;
    if (panned) return;
    const g = classify(begin, end);
    if (g.kind === 'tap') {
      if (begin.type !== 'mouse' && isDoubleTap(lastTap, end)) {
        lastTap = null;
        h.doubleTap?.(g.x, g.y);
      } else {
        lastTap = end;
        h.tap?.(g.x, g.y);
      }
    } else if (g.kind === 'swipe' && begin.type !== 'mouse' && !h.zoomed()) {
      h.swipe?.(g.direction);
    }
  }

  function cancel(e: PointerEvent) {
    pointers.delete(e.pointerId);
    start = null;
  }

  node.addEventListener('pointerdown', down);
  node.addEventListener('pointermove', move);
  node.addEventListener('pointerup', up);
  node.addEventListener('pointercancel', cancel);
  return {
    update(next: GestureHandlers) {
      h = next;
    },
    destroy() {
      node.removeEventListener('pointerdown', down);
      node.removeEventListener('pointermove', move);
      node.removeEventListener('pointerup', up);
      node.removeEventListener('pointercancel', cancel);
    },
  };
}
