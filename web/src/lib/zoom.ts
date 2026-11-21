// Zoom and pan shared by all compare panes: one view in normalized image coordinates,
// laid out per pane. Pure functions, so the math is unit-tested.

export interface Size {
  width: number;
  height: number;
}

export interface Point {
  x: number;
  y: number;
}

/**
 * `scale` is relative to "fit" (1 = the whole image fits the pane). `cx`, `cy` are the
 * image point (0–1) shown at the pane's center.
 */
export interface ZoomView {
  scale: number;
  cx: number;
  cy: number;
}

export const FIT: ZoomView = { scale: 1, cx: 0.5, cy: 0.5 };

export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** Scale factor that fits `image` into `pane`. */
export function fitFactor(pane: Size, image: Size): number {
  return Math.min(pane.width / image.width, pane.height / image.height);
}

/** Largest useful zoom: 4× the pixel size, and never less than 2× fit. */
export function maxScale(pane: Size, image: Size): number {
  return Math.max(2, 4 / fitFactor(pane, image));
}

/** Scale at which one image pixel is one CSS pixel. */
export function actualSizeScale(pane: Size, image: Size): number {
  return 1 / fitFactor(pane, image);
}

/** Where the image goes in the pane. Edges never leave a gap once zoomed past the pane. */
export function layout(view: ZoomView, pane: Size, image: Size): Box {
  const f = fitFactor(pane, image);
  const width = image.width * f * view.scale;
  const height = image.height * f * view.scale;
  const place = (paneLen: number, len: number, c: number) =>
    len <= paneLen ? (paneLen - len) / 2 : Math.min(0, Math.max(paneLen - len, paneLen / 2 - c * len));
  return { left: place(pane.width, width, view.cx), top: place(pane.height, height, view.cy), width, height };
}

/** Keep the view inside sensible bounds (scale range, center that keeps edges in place). */
export function clamp(view: ZoomView, pane: Size, image: Size): ZoomView {
  const scale = Math.min(maxScale(pane, image), Math.max(1, view.scale));
  const box = layout({ ...view, scale }, pane, image);
  // Recover the center actually shown after edge clamping.
  return {
    scale,
    cx: (pane.width / 2 - box.left) / box.width,
    cy: (pane.height / 2 - box.top) / box.height,
  };
}

/** Zoom by `factor` keeping the image point under `at` (pane pixels) where it is. */
export function zoomAt(view: ZoomView, factor: number, at: Point, pane: Size, image: Size): ZoomView {
  const before = layout(view, pane, image);
  const u = (at.x - before.left) / before.width;
  const v = (at.y - before.top) / before.height;
  const scale = Math.min(maxScale(pane, image), Math.max(1, view.scale * factor));
  const width = before.width * (scale / view.scale);
  const height = before.height * (scale / view.scale);
  const left = at.x - u * width;
  const top = at.y - v * height;
  return clamp({ scale, cx: (pane.width / 2 - left) / width, cy: (pane.height / 2 - top) / height }, pane, image);
}

/** Move the image by `dx`, `dy` pane pixels. */
export function pan(view: ZoomView, dx: number, dy: number, pane: Size, image: Size): ZoomView {
  const box = layout(view, pane, image);
  return clamp({ ...view, cx: view.cx - dx / box.width, cy: view.cy - dy / box.height }, pane, image);
}

/** Fit ↔ 100 % (at `at`, or the center). */
export function toggleActualSize(view: ZoomView, pane: Size, image: Size, at?: Point): ZoomView {
  if (view.scale > 1.01) return FIT;
  const target = actualSizeScale(pane, image);
  const point = at ?? { x: pane.width / 2, y: pane.height / 2 };
  return zoomAt(view, Math.max(target, 1.5) / view.scale, point, pane, image);
}

/** Whether the displayed size exceeds what a `previewEdge`-pixel preview can show sharply. */
export function needsFullResolution(view: ZoomView, pane: Size, image: Size, previewEdge = 2048): boolean {
  const box = layout(view, pane, image);
  const previewScale = Math.min(1, previewEdge / Math.max(image.width, image.height));
  const ratio = typeof devicePixelRatio === 'number' ? devicePixelRatio : 1;
  return box.width * ratio > image.width * previewScale * 1.05;
}
