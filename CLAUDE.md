# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

kerpic is a self-hosted photo culling tool: index an `inbox/`, decide keep/reject (keyboard or touch, in a web UI), then *Apply* moves keepers into `library/YYYY/YYYY-MM-DD/` and rejects into `trash/`. One Rust binary embeds the Svelte UI. `ARCHITECTURE.md` is the design doc and roadmap (data model, pipeline, grouping rules, UI, API table); keep it and the README's Status section in sync when behavior changes.

## Commands

Rust (workspace, edition 2024, rust 1.96):

```bash
cargo build                                  # dev build; deps are opt-level 3 even in dev
cargo test                                   # all crates
cargo test -p kerpic-core apply              # one crate, tests matching "apply"
cargo test -p kerpic serve::tests            # HTTP API tests
cargo clippy --all-targets
cargo build --no-default-features --features raw   # without libheif (no HEIC/AVIF)
cargo run -- --home dev-home init            # dev homes (dev-home*/) are gitignored
cargo run --release -- --home dev-home scan  # use --release for real timings
./target/release/kerpic --home dev-home serve    # http://127.0.0.1:7777
```

`KERPIC_HOME` can replace `--home`. Other subcommands: `probe`, `groups`, `apply [--dry-run|--undo-last|--yes]`.

Web UI (`web/`):

```bash
npm install && npm run build   # writes web/dist; rebuild kerpic afterwards to embed it
npm run dev                    # Vite hot reload; proxies /api to 127.0.0.1:7777 (run `kerpic serve`)
npm run check                  # svelte-check, fails on warnings
npm test                       # vitest (pure helpers in src/lib/*.test.ts)
npx vitest run src/lib/zoom.test.ts   # single test file
```

`crates/server/build.rs` writes a placeholder `web/dist/index.html` if the UI isn't built, so Rust builds never need Node. The UI is embedded via `rust-embed` at compile time — a UI change is only visible in the binary after `npm run build` + `cargo build`.

Container (also the way to build/test when `cargo`/`node` aren't on PATH, as on the owner's NixOS host):

```bash
docker build --target test .                                  # npm check + vitest, clippy -D warnings, cargo test
docker build -t kerpic:$(git describe --tags --always) .      # runtime image: /data home, :7777, user 1000:100
```

The image is built locally, not published to a registry (single user; tag by version for rollback). It runs from `/srv/homeserver/kerpic` behind a Tailscale sidecar; serve settings are `KERPIC_*` env vars (see README "Running it as a container").

The image's ffmpeg is a minimal build from source (Dockerfile `ffmpeg` stage: mov demuxer, H.264/HEVC/MPEG-4/AV1 decoders, PNG encoder, rotation filters) instead of Debian's ~440 MB package. If `crates/media/src/decode/video.rs` changes its ffmpeg arguments, or a new video format is supported, update the `--enable-*` flags there too.

System deps: `libheif` ≥ 1.17 for the default `heic` feature; `ffmpeg` on PATH at runtime for video thumbnails (optional).

## Architecture

Crate dependency direction: `kerpic-core` ← `kerpic-media` (independent) ← `kerpic-index` (core + media + rayon) ← `kerpic` (`crates/server`, binary).

- **`crates/core`**: domain model, SQLite (rusqlite bundled), grouping, decisions/undo, Apply journal, API read models (`query.rs`). No HTTP and no image decoding, by design (meant to be reusable by a future Tauri app). Migrations are `crates/core/migrations/*.sql`, listed in `db.rs`: **never edit a released migration — add a new numbered one** and register it in `MIGRATIONS`.
- **`crates/media`**: format detection, EXIF (`nom-exif`), decoding (features `heic` → libheif-rs, `raw` → rawler), thumbnails/previews, BLAKE3 hashing, `analysis.rs` (64-bit dHash `phash` + Laplacian-variance `blur_score`).
- **`crates/index`**: the scan pipeline — walk → classify vs. DB by `(size, mtime)` → parallel hash of new/changed files → match moves by hash → pair (same folder + stem: RAW+JPEG+XMP become one asset) → commit structure in one transaction → parallel metadata + preview render for assets with `indexed_at IS NULL` → batched commits. Scans are resumable and incremental.
- **`crates/server`**: clap CLI (`*_cmd.rs`) and the axum server in `serve/` (`api.rs` routes, `upload.rs` streaming uploads into `inbox/uploads/<date>/` via a hidden temp dir + hard link, `web.rs` embedded UI, `tests.rs` API tests against a real temp home with generated JPEGs). DB work runs on blocking threads; scan/apply run one at a time on their own connection (409 if busy).

Key invariants (see ARCHITECTURE.md §5–7 before touching these areas):

- **Nothing on disk changes except through Apply** (which "Remove from inbox" is too). The one exception is `trash::empty`, the only code that deletes photos: only files kerpic recorded in `trash/`, after a confirmation that is checked against the current contents. Decisions live only in SQLite and are attached to *assets*, not paths. Files that disappear are marked `missing`, never deleted from the index, so decisions survive and reattach by content hash.
- **Apply is a write-ahead journal** (`applies` + `ops` tables): plan (pure) → journal all ops as `planned` → execute (rename, or copy→fsync→verify hash→rename→delete across filesystems) → mark done. `apply::recover` runs before every apply and scan. Never overwrite: clashes get `-1`, `-2`… applied identically to all files of an asset. Undo of an apply is itself a new journaled apply. `crates/core/tests/apply.rs` has a proptest that crashes at random points and checks every file exists exactly once — keep it passing.
- **Decisions are batched** in `decision_log` for undo/redo; a new action discards the redo history; no-op changes aren't logged.
- **Groups are derived data**: `grouping::rebuild` recomputes duplicate/burst/similar groups from scratch after every scan; group ids are not stable. Rank 0 = suggested best (sharpest for burst/similar; library copy then shortest path for duplicates).
- Cache files (`cache/thumbs`, `cache/previews`) are keyed by content hash, so they are served `immutable` and cached cache-first by the service worker.

Web UI (`web/`, Svelte 5 runes + Vite + TS, no UI framework):

- All state in one store, `src/lib/state.svelte.ts`; `src/lib/api.ts` is the API client.
- One keymap table, `src/lib/keys.ts`, drives both the key handler and the `?` help overlay — add shortcuts there.
- Logic that can be pure lives in `src/lib/*.ts` with vitest tests: `stacks.ts` (client-side stacking over loaded pages), `zoom.ts` (one view in normalized image coords shared by synchronized compare panes and the loupe), `selection.ts` (multi-select over tiles), `gestures.ts` (swipe/pinch classifier + `use:gestures` action), `virtual.ts` (virtualized grid geometry), `upload.ts` (upload queue; its extension list must match `kerpic_media::Format::from_path`).
- Decisions are optimistic and roll back if the server refuses; a photo that stops matching the filter stays in place until reload.
- `public/sw.js` is a hand-written service worker; update its strategies when adding asset/API paths.

Workspace lints: `unsafe_code = "forbid"`, `clippy::dbg_macro = "warn"`.
