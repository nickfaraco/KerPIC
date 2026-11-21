# kerpic

Fast, keyboard- and touch-friendly photo culling: dump your phone's photos into an
inbox, compare bursts and near-duplicates, keep the good ones, and get a clean
date-organized `library/` ready to back up.

Design and roadmap: [ARCHITECTURE.md](ARCHITECTURE.md).

## Status

Phase 1 skeleton: workspace, SQLite schema and `kerpic init`. Everything else is a stub.

## Development

```bash
cargo build
cargo test
cargo run -- --home dev-home init
cargo run -- --home dev-home probe path/to/photo.jpg
```

Optional system libraries for later phases: `libheif` (HEIC), `ffmpeg` (video thumbnails).

## Layout

| Path | What |
|---|---|
| `crates/core` | domain model, schema/migrations, grouping, Apply journal |
| `crates/media` | format detection, EXIF, decoding, thumbnails |
| `crates/server` | the `kerpic` binary: CLI now, HTTP server + embedded UI in Phase 2 |
| `web/` | Svelte PWA (Phase 2) |
