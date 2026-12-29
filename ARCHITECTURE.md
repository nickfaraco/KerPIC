# kerpic — Architecture

kerpic is a lightweight, self-hosted photo **culling and organizing** tool.
Its main job: take everything that comes off a phone (or camera), let you decide
quickly — keyboard or touch — what to keep, and turn the keepers into a clean,
date-organized library folder that is then backed up.

## 1. Goals and non-goals

**Goals**

- Very fast triage: instant navigation, grouping of bursts/duplicates, side-by-side
  compare with synchronized zoom, "pick best, reject the rest" in one action.
- Fully keyboard-driven on a PC, fully usable by touch on phone/tablet.
- Light on resources: a single binary, SQLite, runs on a laptop or a small NAS / Raspberry Pi.
- **Never lose a photo by accident.** Nothing on disk changes until an explicit
  *Apply*; Apply is journaled and crash-safe; rejects go to a trash folder first.
- Phone formats today (JPEG, Motion Photos, Ultra HDR, HEIC, MP4), camera RAW tomorrow.

**Non-goals (for now)**

- Not a cloud/backup service — the `library/` folder is handed to an existing backup tool.
- Not a photo editor. Originals are never re-encoded or modified.
- No multi-user support. Single user, trusted network (localhost or Tailscale).

## 2. Workflow

```
Phone (DCIM, Pictures/Screenshots, …)
   │  import: copy + verify hash (never move/delete on the phone)
   ▼
inbox/                     ← everything, unsorted
   │  triage in kerpic      (decisions live only in SQLite)
   │  Apply:
   ├─► library/YYYY/YYYY-MM-DD/…   ← keepers, filed by capture date
   └─► trash/<apply-date>/…        ← rejects, until you empty the trash
                │
library/ ──► versioned backup (restic, rclone copy, NAS …)
```

- `library/` contains **exactly** the backup set, so any backup tool just points at a folder.
- Use a **versioned** backup, not a mirror: a mirror propagates accidental deletions.
- Clearing the phone is a manual step done after an import has been verified.

## 3. Deployment

One Rust binary, `kerpic`, contains the indexer, the thumbnailer, the HTTP API and the
web UI (embedded with `rust-embed`).

- **Local:** `kerpic serve` on any laptop → open `http://localhost:7777`.
- **Server/NAS:** run as a service, e.g. the `Dockerfile` image (home in `/data`, settings
  as `KERPIC_*` variables) behind a Tailscale sidecar; reach it from phone/iPad/PC over Tailscale.
- **Client:** a Svelte PWA, installable on any device. All state is server-side, so a
  session started on the PC can be continued on the tablet.
- **Auth:** none on `localhost`; for remote access rely on Tailscale first, add a
  token/passkey later if needed.

A pure in-browser mode (File System Access API) is deliberately **not** pursued: it only
works in desktop Chromium and cannot generate thumbnails fast enough. A future
**Tauri 2** wrapper (desktop + Android) can reuse the same Svelte UI and Rust core for
on-device triage.

## 4. kerpic home layout

Everything lives under one *home* directory (`--home` / `KERPIC_HOME`):

```
<home>/
  kerpic.db              SQLite: index, decisions, groups, journal
  cache/
    thumbs/ab/abcdef….jpg     ~320 px, keyed by content hash
    previews/ab/abcdef….jpg   ~2048 px long edge
  inbox/                 drop zone for imports
  library/               keepers, YYYY/YYYY-MM-DD/<original file name>
  trash/                 rejects, <apply-date>/<original relative path>
```

Keeping inbox, library and trash on **one filesystem** makes every Apply move an atomic
`rename`. Roots on other filesystems are supported later via copy → verify → delete.

## 5. Data model

Schema: [`crates/core/migrations/0001_init.sql`](crates/core/migrations/0001_init.sql).

| Table | Purpose |
|---|---|
| `roots` | Indexed folders and their role (`inbox`, `library`, `trash`). |
| `assets` | A *logical photo*: capture time, dimensions, camera, GPS, perceptual hash, blur score. |
| `files` | Physical files of an asset: path, size, mtime, BLAKE3 hash, role (`primary`, `raw`, `video`, `sidecar`). |
| `decisions` | One row per asset: `undecided / keep / reject`, `picked`, `rating`. |
| `decision_log` | Every decision change, grouped in batches → undo/redo. |
| `groups`, `group_members` | `duplicate`, `burst`, `similar` groups with a rank (suggested best first). |
| `ops` | Apply journal: every planned file move and its status. |

**Identity rules**

- An asset groups files that must be kept or deleted **together**: RAW+JPEG pairs, a photo
  plus its XMP sidecar. (Android Motion Photos embed the video in the JPEG → a single file.)
- Byte-identical copies in different places are **separate assets** placed in a
  `duplicate` group, so you choose which copy survives.
- Decisions are attached to the asset, not to a path. When a rescan finds a path gone and a
  new path with the same content hash, the file row is moved, and the decision stays.
- Change detection uses `(size, mtime)`; the hash is only recomputed when they change.
  A file whose mtime changed but whose content did not is just "touched".
- Files deleted from disk are marked `missing`, never deleted from the index (unless
  Apply later puts another file at that very path, which then takes over the row's place), so their
  decisions survive; if the same content shows up again anywhere it is reattached.
  A root folder that can't be found (unplugged drive) is skipped entirely.

**Pairing** (same folder, same name stem, case-insensitive; `kerpic_core::scan`)

- `IMG_1.JPG` + `IMG_1.DNG` + `IMG_1.xmp` (or `IMG_1.DNG.xmp`) form one asset.
- Primary = the still image if there is exactly one, else the first RAW, else the video.
  Other files get the role `raw`, `video` or `sidecar`. A JPEG that arrives next to a
  RAW-only asset becomes its primary.
- Two stills with the same stem (`IMG_1.jpg` + `IMG_1.heic`) are ambiguous: nothing is
  paired. An XMP with no media partner is not indexed.
- Known gaps: two *existing* assets that later end up side by side are not merged, and
  Pixel RAW names (`….RAW-01.MP.COVER.jpg` / `….RAW-02.ORIGINAL.dng`) don't share a stem.

**Capture time** (`assets.taken_at`, `taken_at_source`)

- Source, in order: file metadata (EXIF / video) → date in the file name (Android patterns
  such as `IMG_20261102_111500`, `Screenshot_2026-11-02-11-15-00`, `IMG-20261102-WA0001`)
  → file mtime. `taken_at_source` records which one, so the UI can flag guesses.
- Stored as the true UTC instant (ms) when the offset is known (`tz_offset_min` set: EXIF
  offset, video UTC dates, mtime + this machine's timezone); otherwise wall-clock time
  stored as if it were UTC, with `tz_offset_min` NULL.

**Scan pipeline** (`kerpic-index`): walk → classify against the DB → hash new/changed
files in parallel → match moves by hash → pair → commit structure (one transaction) →
read metadata + render previews in parallel for assets with `indexed_at IS NULL`, plus any
preview missing from the cache → batched commits. Interrupted scans resume where they
stopped; files whose preview failed keep `files.error` and are not retried until they change.

## 6. Decisions and undo

- Every UI action produces a **batch** (e.g. "pick #3" = picked #3 + reject 5 siblings).
- Each batch writes its old and new values to `decision_log`; undo replays the newest
  batch backwards, redo replays the oldest undone one forwards, and any new action
  discards the redo history (`kerpic_core::decisions`).
- Changes that change nothing are not logged; ratings are 1–5 (or cleared).
- Decisions are cheap and reversible because they touch only the database. Undoing a
  decision never moves files; undoing an **apply** does (§7).

## 7. Apply (crash-safe file operations)

Apply turns decisions into file moves (`kerpic_core::apply`, `kerpic apply`):

- `keep` assets in `inbox/` → `library/YYYY/YYYY-MM-DD/<name>`, by capture date as
  wall-clock time (offset applied); no date → `library/undated/`. Keepers already in
  `library/` stay where they are.
- `reject` assets in `inbox/` or `library/` → `trash/<apply date>/<root>/<relative path>`.
- `undecided` assets are left alone. All files of an asset (RAW, sidecar) move together.
- Nothing is ever overwritten: a clash adds `-1`, `-2`… after the part of the name before
  the first `.`, the same for every file of the asset (`IMG_1.jpg` + `IMG_1.DNG.xmp` →
  `IMG_1-1.jpg` + `IMG_1-1.DNG.xmp`).
- Folders emptied in `library/` and `trash/` are removed; the inbox's folders are left alone.
- The trash is not scanned and not grouped.

**Remove from inbox** (`apply::removal_plan`) is for photos imported by mistake: the chosen
assets go from `inbox/` to the trash right away, as an apply of their own (same journal,
recovery and undo). Decisions are neither needed nor changed, and other pending decisions
are not applied. Only assets entirely in the inbox take part; library photos go through a
reject.

**Empty trash** (`kerpic_core::trash`) is the only place where kerpic deletes photos:

- It deletes files the index records in `trash/` that still have the recorded size. Files
  that changed since are reported and left alone, as is anything kerpic didn't put there.
- The rows become `missing` (decisions stay), and cached images no present file shares are
  deleted too.
- It can't be undone, so the client sends back the totals the user confirmed; if the trash
  holds something else by then, nothing is deleted (409).
- No journal: after a crash, emptying again continues. Applies with no files left where
  they put them are no longer offered for undo.

Protocol (write-ahead journal: `applies` + `ops`, which store root + relative path of both ends):

1. **Plan** (pure): `kerpic apply --dry-run` stops here and prints it.
2. **Journal**: one transaction inserts the `applies` row and every op as `planned`.
3. **Execute** each op: same filesystem → `rename`; otherwise copy to `<dst>.kerpic-tmp`
   → fsync → re-hash and compare → rename into place → delete the source. Then one
   transaction marks the op `done` and updates `files.root_id/rel_path`. A failing op is
   marked `failed` and the rest continue.
4. **Recovery** (`apply::recover`, run before every apply and scan): for each `planned` op,
   - destination present with the right hash, source gone → finish;
   - both present and destination verified → delete the source, finish;
   - source present, destination absent → `rolled_back` (just apply again);
   - neither, or a destination with other content → `failed`, files left alone.
5. **Undo** (`kerpic apply --undo-last`): a new apply (`applies.undoes`) made of the
   reverse moves of the newest not-yet-undone apply, so it is journaled and crash-safe too.
   Decisions are kept, so applying again repeats the same moves.

Tests: planning rules, each recovery state, undo, and a `proptest` that crashes at random
ops and stages (including mid-copy), recovers and applies again. It checks that every file
exists exactly once, where its row says, and that each asset ends where its decision says.

## 8. Media pipeline

| Format | Metadata | Preview strategy |
|---|---|---|
| JPEG (incl. Motion Photo, Ultra HDR) | EXIF | decode + resize (originals untouched, so the gain map / video are preserved) |
| HEIC/HEIF, AVIF | EXIF | `libheif-rs` (Cargo feature `heic`) |
| PNG, WebP | — / EXIF | `image` crate |
| DNG, CR3, NEF, ARW, RAF, ORF, RW2 | EXIF | extract the **embedded JPEG preview** (`rawler`), decode RAW only if missing (feature `raw`) |
| MP4, MOV | container metadata | `ffmpeg` frame grab if installed (optional) |

- Capture times keep the recorded UTC offset when present (`OffsetTimeOriginal`);
  without one they are wall-clock only. Container "zero" dates (MP4's 1904) count as unknown.
- Thumbnails (~320 px) and previews (~2048 px) are generated once, in parallel (`rayon`),
  stored as JPEG in `cache/`, and keyed by content hash (a moved file keeps its cache).
- The original file is served only for 1:1 zoom.
- Also computed per asset from the 2048 px preview (`kerpic_media::analysis`): a 64-bit
  difference hash (`phash`: 9×8 grayscale, brightness falling left→right) and a sharpness
  score (`blur_score`: variance of the Laplacian at a 1024 px long edge, higher = sharper,
  only meaningful within a group). Assets indexed earlier are backfilled from their cached
  preview (~20 ms each), and changed content resets both.
- Full-resolution zoom: `/api/assets/{id}/full` serves JPEG/PNG/WebP originals directly and
  renders HEIC/AVIF/RAW to a full-size JPEG (q 90) on first request (~1 s for 36 MP). The
  renders go to `cache/full/`, which is pruned least-recently-used to `serve --full-cache-mb`
  (default 2048).

## 9. Grouping

From cheapest to most expensive:

1. **Duplicates** — assets whose present primary files have the same BLAKE3 hash. The
   suggested copy to keep (rank 0) is the one in `library/`, then the shortest path.
2. **Bursts** — consecutive shots with a gap ≤ 2 s (`DEFAULT_BURST_GAP_MS`), detected per
   camera so two devices at one event stay apart. Only stills/RAWs with a trustworthy time
   take part: `metadata`, or a file-name time with a time of day (not date-only names, not
   mtimes, since copying a folder gives every file almost the same mtime). Each duplicate
   group takes part once, through its rank-0 copy.
3. **Similar** — same scene, not necessarily a burst: per camera, photos taken ≤ 10 min
   apart whose perceptual hashes differ by ≤ 10 of 64 bits, chained transitively
   (union-find). Any capture-time source counts here (the pictures must match anyway).
   Comparing only within the time window avoids comparing every pair in the library.
   Clusters that are exactly one burst are dropped as redundant; duplicate extra copies
   and videos never take part.
4. *(later)* CLIP embeddings for semantic similarity, as an optional background job.

All groups are derived data: `kerpic_core::grouping::rebuild` recomputes them from scratch
at the end of every scan (decisions live on assets, so nothing is lost; group ids are not
stable). `kerpic groups [--kind duplicate|burst|similar]` prints them.

**Ranking:** in burst and similar groups, rank 0, the **suggested best**, is the sharpest
photo (highest `blur_score`). Photos without a score rank last; ties go by time. The API
lists members in time order and marks the suggested one (`suggested`). For duplicates,
rank 0 is the copy to keep (library first, then the shortest path).

## 10. UI (Svelte)

`web/`: Svelte 5 (runes) + Vite + TypeScript, no UI framework. It is built to `web/dist`
and embedded in the `kerpic` binary. All state lives in one store (`src/lib/state.svelte.ts`).
One keymap table (`src/lib/keys.ts`) drives both the key handler and the `?` overlay.

**Views (Phase 2)**

- **Grid**: thumbnails in capture order, lazy-loaded, paged as you scroll. Header tabs
  filter by decision (with counts), a select filters by location (inbox + library / inbox /
  library / trash). Badges: keep ✓ / reject ✕ (dimmed), picked ★, rating, video ▶, extra
  files (+1 for RAW/XMP), duplicate ⧉ and burst ❏ groups with their size.
- **Loupe**: the 2048 px preview (a blurred thumbnail until it loads; videos play).
  A details panel shows date and its source, camera, size, path, Motion Photo / Ultra HDR,
  rating stars, groups with "Pick this one", and the files of RAW+JPEG pairs. A toolbar
  has Grid, ‹, Reject, Keep, ›, Undo and details. The next and previous previews are
  prefetched. It is always dark. On narrow screens the details become a sheet above the toolbar.
- **Apply**: totals, moves grouped by destination folder, a confirm dialog, the result,
  and Undo last apply.
- **Upload** (Phase 4): the header's Upload button (a file picker) or dropping files on the
  page. Unsupported extensions are left out, files already in kerpic under the same name
  and size are skipped (`/api/upload/check`), and the rest go three at a time over
  XMLHttpRequest (for byte progress), each with its `lastModified` as mtime. A panel shows
  progress, counts and errors and can cancel; a screen wake lock keeps phones awake, and
  leaving the page asks first. A rescan follows when anything was added (`src/lib/upload.ts`).
  - Phone pickers don't always give originals: `accept` lists HEIC so iOS doesn't convert
    to JPEG, but Live Photos arrive without their video, and Android's photo picker can
    strip GPS. A file sync into `inbox/` stays the lossless route for whole camera rolls.
- **Stacks** (Phase 3): the grid collapses each similar group (or else burst group) into
  one tile, using the suggested best as cover. A "❏ 6" badge shows the size and a
  "decided/loaded" counter shows progress. `S` or the header button toggles stacks.
  Opening a stack opens Compare. Stacking happens on the client over the loaded pages
  (`src/lib/stacks.ts`).
- **Compare** (Phase 3): a group in 2 or 4 panes (one column on phones), plus a filmstrip
  of all members. Each pane shows its decision, the "✦ suggested" (sharpest) marker,
  sharpness relative to the group's best, the time offset from the first shot, and Δ, the
  hash distance to the suggested photo.
  - Zoom and pan are **synchronized**: one view (scale + center in normalized image
    coordinates, `src/lib/zoom.ts`) is laid out per pane. Wheel zooms at the cursor,
    dragging pans, double-click toggles fit ↔ 100 %. Panes switch from the preview to
    `/full` once the preview's pixels run out.
  - Decisions apply to the focused pane.
- **Eliminate** (Phase 3, `E` in Compare): rejected photos drop out and the next one moves
  in. When one is left, Enter keeps it (pick). Every step is undoable.

- **Selection** (Phase 4): the grid can select several photos, by click after the header's
  Select button, Shift+click, Ctrl/⌘+click or the keyboard. A stack stands for its loaded
  members. Select all loads the rest of the list first, and leaves out photos that no
  longer match the filter. A bar at the bottom has Keep, Reject, Undecided and Remove from
  inbox. An action on a selection is one undo step, and any reload clears the selection
  (`src/lib/selection.ts`).
- **Remove from inbox**: after a removal, a message offers Undo for 10 s, and Ctrl/⌘+Z
  means that too until the next decision. Later, Apply → Undo last move does it.
- **Trash**: choosing the Trash location shows its size and Empty trash, which asks first.

Keep/reject/undecided advance to the next photo. Changes show immediately and roll back
if the server refuses. A photo that no longer matches the filter stays in place until the
list is reloaded, so nothing jumps under the cursor.

**Keyboard**

| Key | Action |
|---|---|
| `←` `→` / `h` `l` | previous / next photo (grid: tile; compare: group member) |
| `↑` `↓` | row above / below (grid) |
| `Enter` / `Esc` | open (photo → loupe, stack → compare) / back |
| `S` | stacks on / off (grid) |
| `C` | compare this photo's group (loupe); 2 ↔ 4 panes (compare) |
| `Z` / `Space`, `+` `-` | zoom fit ↔ 100 %, zoom in / out (compare) |
| `E` | eliminate mode (compare); `Enter` keeps the last one |
| `K` / `X` / `U` | keep / reject / undecided |
| `P` | pick this one, reject the rest of its group |
| `1`–`5` | rating (same key again clears it) |
| `V`, `Shift+arrows`, `Ctrl/⌘+A`, `Esc` | select one, extend, select all, clear (grid); the keys above then act on all selected |
| `Del` / `⌫` | remove from the inbox, to the trash now (grid, loupe) |
| `Ctrl/⌘+Z`, `Ctrl/⌘+Shift+Z` (`Ctrl/⌘+Y`) | undo / redo |
| `?` | shortcut help |

**Touch**: tap selects, tapping the selected photo opens it. All actions have buttons of
at least 44 px, and hover styles apply only to devices that can hover. Gestures
(`src/lib/gestures.ts`: a pure classifier plus a `use:gestures` action on pointer events):

| Where | Gesture | Action |
|---|---|---|
| Photo (loupe) | swipe ← / → | next / previous photo |
| Photo | swipe ↑ / ↓ | reject / keep (the photo flies off, then the next comes in) |
| Photo, compare | pinch | zoom at the fingers (synchronized in compare) |
| Photo, compare | double tap | fit ↔ 100 % at that point |
| Photo, compare | one finger while zoomed | pan (swipes are off while zoomed) |
| Compare | swipe ← / → | next / previous in the group; tap a pane to focus it |

A swipe travels ≥ 60 px or is a fast flick (≥ 0.6 px/ms over ≥ 25 px), along an axis that
dominates the other by 1.5×; diagonal strokes are ignored. The mouse never swipes (it
drags to pan when zoomed). `touch-action: none` is set on the photo stages only.
The loupe also zooms with the wheel, double-click and `Z`/`Space`/`+`/`-`, using the same
`zoom.ts` layout as compare, and layers `/full` over the preview once zoomed past it.

**Virtualized grid** (`src/lib/virtual.ts`): square tiles in fixed rows. Only the rows in view
± 3 are in the DOM (~50–70 tiles), inside a container with the full virtual height. Keyboard
selection scrolls by computed offsets. Pages still load as you scroll. In a 3000-photo test
library, the DOM held 45–65 tiles whatever the scroll position.

**Installable app (PWA)**: `manifest.webmanifest` (standalone, theme colors, 192/512/maskable
icons, Apple touch icon) and a hand-written `sw.js`, registered only in secure contexts
(HTTPS or localhost). Strategies:
- the page: network-first, so an upgraded kerpic shows at once;
- `/assets/*` and `/api/thumb|preview/*`: cache-first, since they are named by content and
  never change; images are capped at 2000 entries;
- icons and manifest: stale-while-revalidate;
- the rest of `/api`: network only.

This is not an offline mode: decisions always need the server.

Pure TypeScript helpers (stacks, zoom, gestures, grid geometry) have vitest tests
(`npm test` in `web/`).

## 11. HTTP API

`kerpic serve [--addr 127.0.0.1:7777]` serves the API and the embedded UI (axum; DB work
runs on blocking threads; JSON is gzip-compressed). Errors are `{"error": "…"}` with a
404 / 400 / 409 / 500 status. Read models live in `kerpic_core::query`.

| Method | Path | Returns |
|---|---|---|
| GET | `/api/health` | `{ok, version}` without touching the database, for monitors |
| GET | `/api/summary` | decision and location counts, group counts, pending apply totals, `undoable_apply` |
| GET | `/api/assets?state=&location=&after=&limit=` | `{items, next}`: assets in capture-time order (undated last). `state`: `undecided`/`keep`/`reject`/`all`; `location`: `active` (default: inbox + library), `inbox`, `library`, `trash`, `all`; `after` = the previous page's `next` |
| GET | `/api/assets/{id}` | the summary plus GPS and `file_list` |
| GET | `/api/assets/{id}/original` | the primary file (JPEG/PNG/WebP/MP4/MOV, with range requests), otherwise a 307 to its preview |
| GET | `/api/thumb/{hash}`, `/api/preview/{hash}` | cache JPEGs, `Cache-Control: immutable` |
| GET | `/api/assets/{id}/full` | full resolution for zooming: original JPEG/PNG/WebP, or a cached full-size JPEG render of HEIC/AVIF/RAW (404 for videos) |
| GET | `/api/groups?kind=` | `[{id, kind, assets, suggested}]`, members in time order |
| GET | `/api/groups/{id}` | the group with full member summaries plus `rank`, `distance` (phash bits to the suggested photo) and `sharpness` |
| POST | `/api/decisions` | `{changes: [{asset, state?, picked?, rating? (0 clears)}]}` → `{batch, decisions}` |
| POST | `/api/groups/{id}/pick` | `{asset}` → `{batch, decisions}` (keep + pick it, reject the others) |
| POST | `/api/undo`, `/api/redo` | `{batch, decisions}` (`batch: null` when there is nothing to do) |
| GET | `/api/apply/plan` | totals, `ops: [{asset, from, to}]`, `undoable_apply: {id, files}` or `null` |
| POST | `/api/apply`, `/api/apply/undo?id=` | `{apply_id, done, failed}` (undo: `null` when nothing to undo; `409` if `id` is given and is no longer the one to undo) |
| POST | `/api/inbox/remove` | `{assets: [id]}` → `{apply_id, done, failed}`: inbox photos to the trash, without a decision (`400` if none are in the inbox) |
| GET | `/api/trash` | `{photos, files, bytes}` that emptying would delete |
| POST | `/api/trash/empty` | the `/api/trash` answer the user confirmed → `{deleted, bytes, failed}` (`409` if the trash changed) |
| POST | `/api/scan` | scan summary |
| POST | `/api/upload?name=&mtime=` | raw file body → `201 {status: "added", path}` or `200 {status: "duplicate", path}` (`415` unsupported format, `400` bad name or empty) |
| POST | `/api/upload/check` | `{files: [{name, size}]}` → `{known: [bool]}`: already in inbox/library under that name and size |

Uploads (`serve/upload.rs`) stream into `inbox/.uploads-tmp/` (hidden, so scans skip it;
emptied at startup) while hashing, then are hard-linked into `inbox/uploads/<upload date>/`
under the first free name (Apply's `-1`, `-2` rule): no partial files, no overwrites.
Content already present in the inbox or library is a duplicate and isn't stored, nor is a
re-sent file found at its own name before the next scan. Nothing is indexed until a scan.

Scan and apply run on their own connection, one at a time (`409` if one is already running).
Without authentication, `--addr` other than loopback prints a warning. Later: SSE progress
(`/api/events`) and a login.

## 12. Code layout

```
kerpic/
  crates/core/    kerpic-core   domain types, SQLite schema & queries, grouping, Apply journal
                                (no HTTP, no image decoding → easy to test, reusable by Tauri)
  crates/media/   kerpic-media  format detection, EXIF, decoding, thumbnails, hashes
                                (features: heic, raw)
  crates/index/   kerpic-index  the scan pipeline: walk, reconcile, pair, parallel
                                hashing and rendering (core + media + rayon)
  crates/server/  kerpic        the binary: CLI (clap) + axum server (`serve/`) + embedded UI
  web/                          Svelte 5 + Vite + TypeScript UI, built into web/dist and
                                embedded in the binary
```

Planned crates: `axum`, `tokio`, `tower-http`, `rusqlite` (bundled), `rusqlite_migration`,
`clap`, `thiserror`, `anyhow`, `walkdir`, `notify`, `nom-exif`, `image`, `zune-jpeg`,
`fast_image_resize`, `libheif-rs`, `rawler`, `blake3`, `image_hasher`, `rayon`,
`rust-embed`, `proptest`. Dependencies are added when the phase that needs them starts.

## 13. Roadmap

### Phase 0 — safety & spike
- [ ] One-off raw copy of the phone's DCIM to an external disk (there is no backup yet).
- [x] `kerpic probe <files|dirs> [--out DIR]`: detect format, read metadata, hash, build
      preview + thumbnail, print timings. Verified on generated JPEG/PNG/HEIC/MP4/MOV
      samples and an EXIF-rotated JPEG.
- [ ] Run it on real phone files (normal photo, Motion Photo, Ultra HDR, portrait shot,
      screenshot, video) and, once available, a camera RAW.

### Phase 1 — CLI indexer (no UI)
- [x] Workspace, schema, `kerpic init`.
- [x] `kerpic scan`: walk roots, hash, metadata → `assets`/`files`; reconcile moved,
      changed and missing files; RAW+JPEG/XMP pairing; capture-time fallbacks.
- [x] Thumbnails and previews in parallel into `cache/`.
- [ ] Prune cache entries whose content is no longer indexed.
- [x] Duplicate and burst grouping, rebuilt after every scan.
- [x] `kerpic groups [--kind duplicate|burst] [--limit N] [--rebuild]`: print groups for a
      first look at the clutter.

### Phase 2 — server + minimal UI
- [x] Decisions with undo/redo and pick; axum HTTP API (`kerpic serve`) with the UI embedded.
- [x] Svelte app: grid + loupe, keep/reject/pick/rating/undo, apply view, keyboard + touch buttons.
- [x] Apply with journal, recovery, `--dry-run` and `--undo-last`; `proptest` crash tests.

### Phase 3 — comparison
- [x] Stacks, pick-best, 2-up/4-up synchronized zoom (full resolution when zoomed), eliminate mode.
- [x] Perceptual hash + sharpness at scan time (with backfill), "similar" groups, sharpest-first
      ranking, full-resolution zoom renders for HEIC/RAW.
- [x] Touch gestures (swipe/pinch/double tap/pan), loupe zoom, PWA manifest + service worker,
      virtualized grid, preview prefetching.

### Phase 4 — organizing & import
- [x] Upload from the browser (phone or PC) straight into `inbox/`, skipping what kerpic has.
- [x] Multi-select in the grid with bulk decisions, Remove from inbox, Empty trash.
- [ ] Watch `inbox/` (`notify`) so new files are scanned without pressing Rescan.
- [ ] Tags/albums, map view, XMP sidecar export (reject = rating −1).
- [ ] Backup hooks (restic / rclone).

### Later
- Tauri 2 app (desktop + Android, on-device triage), CLIP similarity, faces.
