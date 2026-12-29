# kerpic

Fast, keyboard- and touch-friendly photo culling: dump your phone's photos into an
inbox, compare bursts and near-duplicates, keep the good ones, and get a clean
date-organized `library/` ready to back up.

Design and roadmap: [ARCHITECTURE.md](ARCHITECTURE.md).

## Status

- Phase 0: `kerpic probe` works (metadata, hash, preview/thumbnail build, timings).
- Phase 1: done. `kerpic init`, `kerpic scan` (index, pairing, previews) and
  `kerpic groups` (duplicates, bursts) work.
- Phase 2: done. `kerpic serve` runs the web UI (grid, loupe, keep/reject, undo, apply), backed
  by the HTTP API and the crash-safe `kerpic apply`.
- Phase 3: done.
  - Sharpness and look-alike analysis, with "similar" groups and suggested best shots.
  - Stacks, a synchronized compare view and eliminate mode.
  - Full-resolution zoom, touch gestures, an installable app (PWA) and a virtualized grid.
- Phase 4: started.
  - Uploads from the browser (phone or PC) into the inbox.
  - Selecting several photos at once, removing accidental imports, emptying the trash.

## Development

```bash
cargo build
cargo test
cargo run -- --home dev-home init
```

### Indexing a library

```bash
cargo run --release -- --home ~/Photos init      # creates inbox/, library/, trash/, cache/, kerpic.db
cp -R /path/to/phone/DCIM/Camera ~/Photos/inbox/
cargo run --release -- --home ~/Photos scan      # re-run any time; only changes are processed
```

Or, with `kerpic serve` running, press **Upload** in the UI (or drop files on the page).
Uploads go to `inbox/uploads/<date>/`; files kerpic already has are skipped, and a rescan
follows. From a phone's photo picker you may not get exact originals: iOS can convert
HEIC to JPEG and leaves out the video part of Live Photos, and Android's picker can remove
GPS. To move a whole camera roll losslessly, copy or sync the folder into `inbox/`.

`--jobs N` limits worker threads (default: one per CPU). `KERPIC_HOME` can replace `--home`.

Each scan also rebuilds duplicate, burst and similar groups, and ranks each burst/similar
group by sharpness (★ = suggested best). To look at them:

```bash
cargo run --release -- --home ~/Photos groups                    # both kinds, 20 groups each
cargo run --release -- --home ~/Photos groups --kind burst --limit 50
cargo run --release -- --home ~/Photos groups --kind similar           # same scene, minutes apart
```

### Using the web UI

```bash
(cd web && npm install && npm run build)                  # once, and after UI changes
cargo build --release                                     # embeds web/dist in the binary
./target/release/kerpic --home ~/Photos serve             # open http://127.0.0.1:7777
```

Press `?` in the UI for the keyboard shortcuts. Without a UI build, `serve` shows a page
explaining how to build it, and the API still works.

UI development with hot reload: run `kerpic serve` and, in `web/`, `npm run dev`. Vite
forwards `/api` to port 7777. Type-check with `npm run check`, unit-test with `npm test`.

Bursts and similar photos appear as stacks in the grid. Open one (Enter, or tap it twice)
to compare its photos side by side with synchronized zoom, or press `E` to eliminate
until one is left.

To decide many photos at once, press **Select** and tap them, or use Shift+click,
Ctrl/⌘+click or Ctrl/⌘+A. Keep, Reject and the rating keys then act on all of them, as one
undo step.

**Imported something by mistake?** Select it and press **Remove from inbox** (or `Del`). It
goes to `trash/` right away, without applying your other decisions, and can be undone. To
free the space, choose **Trash** in the location menu and press **Empty trash**. That is the
only thing in kerpic that deletes photos, and it can't be undone.

### Using it on your phone or iPad

kerpic stays on your computer and listens only on localhost. [Tailscale Serve](https://tailscale.com/kb/1312/serve)
gives it a private HTTPS address on all your devices. HTTPS is what lets the browser install
kerpic as an app.

1. In the Tailscale admin console, enable **MagicDNS** and **HTTPS certificates**.
2. On the computer that runs kerpic:

   ```bash
   ./target/release/kerpic --home ~/Photos serve      # stays on 127.0.0.1:7777
   tailscale serve --bg 7777                           # https://<machine>.<tailnet>.ts.net
   ```

3. On the phone or iPad (signed in to the same tailnet), open that address. Install it with
   **Share → Add to Home Screen** (iOS/iPadOS) or **Install app** (Android Chrome).

Only your own tailnet devices can reach it. Stop sharing with `tailscale serve --https=443 off`.

**Gestures:**
- **Photo:** swipe ←/→ to move, ↑ to reject, ↓ to keep; pinch or double-tap to zoom, drag to pan when zoomed.
- **Compare:** pinch to zoom all panes together, swipe ←/→ through the group.

### Running it as a container

The `Dockerfile` builds the UI and the binary and ships them with libheif (HEIC/AVIF)
and a minimal ffmpeg built for video thumbnails (MP4/MOV), so the host needs only Docker. No registry is involved: build where you run it,
tagged by version so you can go back to a previous one.

```bash
docker build -t kerpic:$(git describe --tags --always) .
docker build --target test .                       # web checks, clippy and all tests
```

The image serves on `0.0.0.0:7777` with its home in `/data`, created on first start. Mount
the whole home as one volume: inbox, library and trash must share a filesystem for Apply's
atomic moves. Run it as the user that should own the photos, and publish the port on
loopback only.

```bash
docker run -d --name kerpic --user 1000:100 -v ~/Photos:/data \
  -p 127.0.0.1:7777:7777 -e KERPIC_JOBS=4 kerpic:<tag>
docker exec kerpic kerpic scan                     # or use Rescan in the UI
```

Settings are environment variables (each is also a `serve` flag):

| Variable | Default (image) | Meaning |
|---|---|---|
| `KERPIC_HOME` | `/data` | the kerpic home |
| `KERPIC_ADDR` | `0.0.0.0:7777` | listen address |
| `KERPIC_INIT` | `true` | create the home if missing |
| `KERPIC_JOBS` | one per CPU | worker threads for scans started from the UI |
| `KERPIC_FULL_CACHE_MB` | `2048` | disk budget for full-resolution zoom renders |
| `KERPIC_TRUSTED_NETWORK` | `false` | `true` hides the "no login" warning when a proxy (e.g. a Tailscale sidecar) restricts access |

`GET /api/health` answers `{"ok": true, "version": …}` for monitors. `docker stop` shuts
it down cleanly once requests in progress finish. Docker kills it after 10 s, so allow
more for long applies (`stop_grace_period: 2m` in compose). A killed apply is still
recovered on the next start.

### Serving the API

```bash
cargo run --release -- --home ~/Photos serve                       # http://127.0.0.1:7777
cargo run --release -- --home ~/Photos serve --addr 0.0.0.0:7777   # other devices too (no login yet!)
```

Endpoints are listed in ARCHITECTURE.md §11. For example, to keep an asset:

```bash
curl -X POST localhost:7777/api/decisions -H 'content-type: application/json' \
  -d '{"changes":[{"asset":1,"state":"keep"}]}'
```

### Applying decisions

Decisions come from the API (or the UI, once it exists).

```bash
cargo run --release -- --home ~/Photos apply --dry-run   # show the moves
cargo run --release -- --home ~/Photos apply             # asks before moving (--yes to skip)
cargo run --release -- --home ~/Photos apply --undo-last # put the last apply back
```

Keepers go to `library/YYYY/YYYY-MM-DD/`, rejects to `trash/<date>/`. Nothing is overwritten,
every move is journaled, and an interrupted apply is finished or rolled back automatically.

### Probing files (Phase 0)

```bash
cargo run --release -- probe ~/phone-dump/DCIM/Camera --out /tmp/kerpic-previews
```

Prints capture time, camera, dimensions, GPS, Motion Photo / Ultra HDR flags, where the
preview came from and a timing breakdown per file. Directories are expanded one level.
With `--out`, writes `<name>.preview.jpg` (2048 px) and `<name>.thumb.jpg` (320 px).
Use `--release` for meaningful timings.

### System dependencies

| Library | Needed for | Without it |
|---|---|---|
| `libheif` ≥ 1.17 (`brew install libheif`) | HEIC/HEIF/AVIF (Cargo feature `heic`, on by default) | build with `--no-default-features --features raw` |
| `ffmpeg` on `PATH` | video thumbnails (runtime only) | videos get metadata but no preview |

The `raw` feature (camera RAW previews via `rawler`, LGPL-2.1) is pure Rust and on by default.

## Layout

| Path | What |
|---|---|
| `crates/core` | domain model, schema/migrations, grouping, Apply journal |
| `crates/media` | format detection, EXIF, decoding, thumbnails |
| `crates/index` | the scan pipeline (walk, reconcile, pair, parallel hashing/rendering) |
| `crates/server` | the `kerpic` binary: CLI now, HTTP server + embedded UI in Phase 2 |
| `web/` | Svelte 5 + Vite UI (`src/lib`: API client, state, keymap; `src/components`: views) |
