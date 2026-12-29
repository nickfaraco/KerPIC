// The keymap: one table drives both the key handler and the help overlay.

import { store, type View } from './state.svelte';

export interface Binding {
  /** Normalized keys: lowercase `e.key`, with `Mod+` for Ctrl/⌘ and `Shift+` where relevant. */
  keys: string[];
  label: string;
  views: View[];
  /** Called with the normalized key that matched. */
  run: (key: string) => void;
}

const browse: View[] = ['grid', 'loupe'];
const deciding: View[] = ['grid', 'loupe', 'compare'];

export const bindings: Binding[] = [
  // Grid
  { keys: ['arrowright', 'l'], label: 'Next photo / stack', views: ['grid'], run: () => store.moveTile(1) },
  { keys: ['arrowleft', 'h'], label: 'Previous photo / stack', views: ['grid'], run: () => store.moveTile(-1) },
  { keys: ['arrowdown'], label: 'Row below', views: ['grid'], run: () => store.moveTile(gridColumns()) },
  { keys: ['arrowup'], label: 'Row above', views: ['grid'], run: () => store.moveTile(-gridColumns()) },
  { keys: ['enter'], label: 'Open photo (loupe) or stack (compare)', views: ['grid'], run: () => store.openTile() },
  { keys: ['s'], label: 'Stack groups on / off', views: ['grid'], run: () => store.toggleStacks() },
  // Grid: several photos at once
  { keys: ['v'], label: 'Select / deselect (then K, X, U, 1–5 or Del act on all selected)', views: ['grid'], run: () => store.toggleTile() },
  {
    keys: ['shift+arrowright', 'shift+arrowleft', 'shift+arrowdown', 'shift+arrowup'],
    label: 'Extend the selection (also Shift+click; Ctrl/⌘+click for one)',
    views: ['grid'],
    run: (k) => {
      const step = { right: 1, left: -1, down: gridColumns(), up: -gridColumns() }[k.slice('shift+arrow'.length)] ?? 0;
      store.selectTo(store.tileIndex + step);
    },
  },
  { keys: ['mod+a'], label: 'Select all that match the filter', views: ['grid'], run: () => void store.selectAll() },
  { keys: ['escape'], label: 'Clear the selection', views: ['grid'], run: () => store.clearSelection() },
  // Loupe
  { keys: ['arrowright', 'l'], label: 'Next photo', views: ['loupe'], run: () => store.move(1) },
  { keys: ['arrowleft', 'h'], label: 'Previous photo', views: ['loupe'], run: () => store.move(-1) },
  { keys: ['c'], label: 'Compare this photo\'s group', views: ['loupe'], run: () => store.compareCurrentGroup() },
  { keys: ['escape'], label: 'Back', views: ['loupe', 'apply'], run: () => (store.view = 'grid') },
  // Compare
  { keys: ['arrowright', 'l'], label: 'Next in the group', views: ['compare'], run: () => store.compareMove(1) },
  { keys: ['arrowleft', 'h'], label: 'Previous in the group', views: ['compare'], run: () => store.compareMove(-1) },
  { keys: ['z', ' '], label: 'Zoom: fit ↔ 100 %', views: ['loupe', 'compare'], run: () => store.zoomKey('toggle') },
  { keys: ['+', '='], label: 'Zoom in', views: ['loupe', 'compare'], run: () => store.zoomKey('in') },
  { keys: ['-'], label: 'Zoom out', views: ['loupe', 'compare'], run: () => store.zoomKey('out') },
  {
    keys: ['c'],
    label: '2 or 4 side by side',
    views: ['compare'],
    run: () => store.compare && (store.compare.panes = store.compare.panes === 2 ? 4 : 2),
  },
  {
    keys: ['e'],
    label: 'Eliminate mode: reject until one is left',
    views: ['compare'],
    run: () => store.compare && (store.compare.eliminate = !store.compare.eliminate),
  },
  { keys: ['enter'], label: 'Keep the last one (eliminate mode)', views: ['compare'], run: () => store.compareConfirmLast() },
  { keys: ['escape'], label: 'Back', views: ['compare'], run: () => store.closeCompare() },
  // Deciding (grid, loupe, compare)
  { keys: ['k'], label: 'Keep', views: deciding, run: () => store.setState('keep') },
  { keys: ['x'], label: 'Reject', views: deciding, run: () => store.setState('reject') },
  { keys: ['u'], label: 'Back to undecided', views: deciding, run: () => store.setState('undecided') },
  { keys: ['p'], label: 'Pick: keep this one, reject the rest of its group', views: deciding, run: () => void store.pick() },
  { keys: ['1', '2', '3', '4', '5'], label: 'Rating (same key again clears it)', views: deciding, run: (k) => store.rate(Number(k)) },
  {
    keys: ['delete', 'backspace'],
    label: 'Remove from the inbox (imported by mistake): to the trash now',
    views: browse,
    run: () => void store.removeFromInbox(),
  },
  { keys: ['mod+z'], label: 'Undo', views: deciding, run: () => void store.undo() },
  { keys: ['mod+shift+z', 'mod+y'], label: 'Redo', views: deciding, run: () => void store.redo() },
  { keys: ['?'], label: 'Show / hide this help', views: ['grid', 'loupe', 'apply', 'compare'], run: () => (store.helpOpen = !store.helpOpen) },
];

/** How many thumbnails fit in a grid row (set by the grid). */
let columns = 1;
export function setGridColumns(n: number) {
  columns = Math.max(1, n);
}
function gridColumns() {
  return columns;
}

export function normalize(e: KeyboardEvent): string {
  // Some layouts and tools report Shift+/ instead of "?".
  if (e.key === '/' && e.shiftKey && !e.ctrlKey && !e.metaKey) return '?';
  const parts: string[] = [];
  if (e.ctrlKey || e.metaKey) parts.push('mod');
  if (e.shiftKey && e.key.length > 1) parts.push('shift'); // "Shift+ArrowUp", not "Shift+K"
  if (e.shiftKey && (e.ctrlKey || e.metaKey)) parts.push('shift');
  parts.push(e.key.toLowerCase());
  return [...new Set(parts)].join('+');
}

export function handleKey(e: KeyboardEvent) {
  const target = e.target as HTMLElement | null;
  if (target && (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName))) return;
  if (e.altKey || document.querySelector('dialog[open]')) return;
  const key = normalize(e);
  if (store.helpOpen && key === 'escape') {
    store.helpOpen = false;
    e.preventDefault();
    return;
  }
  const binding = bindings.find((b) => b.views.includes(store.view) && b.keys.includes(key));
  if (binding) {
    e.preventDefault();
    binding.run(key);
  }
}

/** Human-readable key names for the help overlay. */
export function keyLabel(key: string): string {
  const mac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);
  return key
    .split('+')
    .map((k) =>
      ({
        mod: mac ? '⌘' : 'Ctrl',
        shift: '⇧',
        arrowright: '→',
        arrowleft: '←',
        arrowup: '↑',
        arrowdown: '↓',
        enter: 'Enter',
        escape: 'Esc',
        delete: 'Del',
        backspace: '⌫',
        ' ': 'Space',
      })[k] ?? k.toUpperCase(),
    )
    .join(mac ? '' : '+');
}
