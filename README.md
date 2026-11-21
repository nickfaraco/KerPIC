# kerpic

Fast, keyboard- and touch-friendly photo culling: dump your phone's photos into an
inbox, compare bursts and near-duplicates, keep the good ones, and get a clean
date-organized `library/` ready to back up.

Design and roadmap: [ARCHITECTURE.md](ARCHITECTURE.md).

## Status

- Phase 0: `kerpic probe` works (metadata, hash, preview/thumbnail build, timings).
- Phase 1 skeleton: workspace, SQLite schema and `kerpic init`. `scan`, `groups`,
  `apply` and `serve` are stubs.

## Development

```bash
cargo build
cargo test
cargo run -- --home dev-home init
```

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
| `crates/server` | the `kerpic` binary: CLI now, HTTP server + embedded UI in Phase 2 |
| `web/` | Svelte PWA (Phase 2) |
