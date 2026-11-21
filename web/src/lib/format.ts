import type { Asset } from './api';

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

/** Capture time as wall-clock time where the photo was taken (see ARCHITECTURE.md §5). */
export function takenAt(a: Asset, withTime = true): string {
  if (a.taken_at === null) return 'No date';
  const d = new Date(a.taken_at + (a.tz_offset_min ?? 0) * 60_000);
  const date = `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]} ${d.getUTCFullYear()}`;
  if (!withTime) return date;
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${date}, ${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}:${pad(d.getUTCSeconds())}`;
}

export function timeSourceNote(a: Asset): string | null {
  switch (a.taken_at_source) {
    case 'filename':
      return 'guessed from the file name';
    case 'mtime':
      return 'guessed from the file date';
    default:
      return null;
  }
}

export function bytes(n: number): string {
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let value = n;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${n} B` : `${value.toFixed(1)} ${units[unit]}`;
}

export function plural(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}

export function isVideo(a: Asset): boolean {
  return a.format === 'mp4' || a.format === 'mov';
}
