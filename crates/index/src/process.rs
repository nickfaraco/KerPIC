//! Second half of a scan: read metadata and render previews for pending assets, and
//! re-render previews that are missing from the cache. Workers run in parallel; all
//! database writes happen on the calling thread, in batches.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use kerpic_core::layout::Layout;
use kerpic_core::model::{AssetId, ContentHash, FileId};
use kerpic_core::rusqlite::Connection;
use kerpic_core::store::{self, AssetMeta, PrimaryFile};
use kerpic_media::{Format, Rendered, analysis, meta, read_and_hash, render};
use rayon::ThreadPool;
use rayon::prelude::*;

use crate::{Progress, Result, ScanReport, time};

const BATCH_SIZE: usize = 100;
const BATCH_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobKind {
    /// Read metadata (and render if needed); marks the asset indexed.
    Index,
    /// Only rebuild the missing preview/thumbnail.
    Render,
    /// Only compute phash + sharpness, from the cached preview (backfill).
    Analyze,
}

struct Job {
    primary: PrimaryFile,
    kind: JobKind,
}

struct Outcome {
    asset: AssetId,
    file: FileId,
    path: PathBuf,
    meta: Option<AssetMeta>,
    /// (phash, sharpness), when computed.
    analysis: Option<(u64, f32)>,
    rendered: bool,
    error: Option<String>,
}

/// Carried between jobs with identical content, so only the first one does the work.
#[derive(Default)]
struct Shared {
    decoded: Option<(u32, u32)>,
    analysis: Option<(u64, f32)>,
}

pub(crate) fn run(
    conn: &mut Connection,
    layout: &Layout,
    pool: &ThreadPool,
    report: &mut ScanReport,
    progress: &mut impl FnMut(Progress),
) -> Result<()> {
    let pending = store::pending_assets(conn)?;
    let pending_ids: HashSet<AssetId> = pending.iter().map(|p| p.asset).collect();
    let mut jobs: Vec<Job> = pending
        .into_iter()
        .map(|primary| Job {
            primary,
            kind: JobKind::Index,
        })
        .collect();
    // Previews deleted from the cache (or never written). Files that failed before are not
    // retried until their content changes. Identical copies share one cache entry, so
    // one job per hash is enough here.
    let mut queued: HashSet<ContentHash> = jobs.iter().map(|j| j.primary.hash).collect();
    for primary in store::present_primaries(conn)? {
        if !pending_ids.contains(&primary.asset)
            && primary.error.is_none()
            && !cache_complete(layout, &primary.hash)
            && queued.insert(primary.hash)
        {
            jobs.push(Job {
                primary,
                kind: JobKind::Render,
            });
        }
    }
    // Assets indexed before analysis existed (or whose analysis was reset).
    let queued_assets: HashSet<AssetId> = jobs.iter().map(|j| j.primary.asset).collect();
    for primary in store::missing_analysis(conn)? {
        if !queued_assets.contains(&primary.asset) && cache_complete(layout, &primary.hash) {
            jobs.push(Job {
                primary,
                kind: JobKind::Analyze,
            });
        }
    }
    if jobs.is_empty() {
        return Ok(());
    }

    let total = jobs.len();
    // Jobs with the same content go to one worker, which renders once for all of them.
    let mut by_hash: Vec<Vec<Job>> = Vec::new();
    let mut slot: HashMap<ContentHash, usize> = HashMap::new();
    for job in jobs {
        let i = *slot.entry(job.primary.hash).or_insert_with(|| {
            by_hash.push(Vec::new());
            by_hash.len() - 1
        });
        by_hash[i].push(job);
    }

    let (sender, receiver) = mpsc::channel::<Outcome>();
    let mut result = Ok(());

    std::thread::scope(|scope| {
        let by_hash = &by_hash;
        scope.spawn(move || {
            pool.install(|| {
                by_hash
                    .par_iter()
                    .for_each_with(sender, |sender, same_content| {
                        let mut shared = Shared::default();
                        for job in same_content {
                            // The receiver only goes away if this thread's scope is unwinding.
                            let _ = sender.send(process(layout, job, &mut shared));
                        }
                    });
            });
        });

        let mut batch = Vec::with_capacity(BATCH_SIZE);
        let mut last_flush = Instant::now();
        // Ends when every worker is done (all senders dropped).
        for (done, outcome) in receiver.iter().enumerate() {
            progress(Progress::Rendering {
                done: done + 1,
                total,
            });
            batch.push(outcome);
            if batch.len() >= BATCH_SIZE || last_flush.elapsed() >= BATCH_INTERVAL {
                flush(conn, &mut batch, report, &mut result);
                last_flush = Instant::now();
            }
        }
        flush(conn, &mut batch, report, &mut result);
    });
    result
}

/// Write a batch in one transaction. After a database error, later batches are dropped
/// (their assets stay pending and are redone by the next scan).
fn flush(
    conn: &mut Connection,
    batch: &mut Vec<Outcome>,
    report: &mut ScanReport,
    result: &mut Result<()>,
) {
    if result.is_ok() && !batch.is_empty() {
        *result = write(conn, batch, report);
    }
    batch.clear();
}

fn write(conn: &mut Connection, batch: &[Outcome], report: &mut ScanReport) -> Result<()> {
    let tx = conn.transaction()?;
    for outcome in batch {
        if let Some(meta) = &outcome.meta {
            store::update_asset_metadata(&tx, outcome.asset, meta)?;
            report.indexed += 1;
        } else if let Some((phash, sharpness)) = outcome.analysis {
            store::set_analysis(&tx, outcome.asset, phash, sharpness)?;
        }
        report.analyzed += usize::from(outcome.analysis.is_some());
        store::set_file_error(&tx, outcome.file, outcome.error.as_deref())?;
        report.rendered += usize::from(outcome.rendered);
        if let Some(error) = &outcome.error {
            report.errors.push((outcome.path.clone(), error.clone()));
        }
    }
    tx.commit()?;
    Ok(())
}

fn cache_complete(layout: &Layout, hash: &ContentHash) -> bool {
    layout.preview_path(hash).is_file() && layout.thumb_path(hash).is_file()
}

/// Analysis of the cached preview (no need to decode the original).
fn analyze_cached(layout: &Layout, hash: &ContentHash) -> Option<(u64, f32)> {
    let jpeg = fs::read(layout.preview_path(hash)).ok()?;
    analysis::analyze_jpeg(&jpeg).ok()
}

/// Runs on a worker thread: no database access here.
fn process(layout: &Layout, job: &Job, shared: &mut Shared) -> Outcome {
    let p = &job.primary;
    let mut out = Outcome {
        asset: p.asset,
        file: p.file,
        path: p.path.clone(),
        meta: None,
        analysis: None,
        rendered: false,
        error: None,
    };

    if job.kind == JobKind::Analyze {
        // A failure leaves the analysis empty; it is retried by the next scan.
        out.analysis = shared.analysis.or_else(|| analyze_cached(layout, &p.hash));
        shared.analysis = out.analysis;
        return out;
    }

    let Some(format) = Format::from_path(&p.path) else {
        out.error = Some("unsupported file type".into());
        return out;
    };
    let loaded = match read_and_hash(&p.path, format) {
        Ok(loaded) => loaded,
        Err(e) => {
            out.error = Some(e.to_string());
            return out;
        }
    };
    if loaded.hash != p.hash {
        out.error = Some("file changed during the scan; the next scan will pick it up".into());
        return out;
    }

    let metadata = meta::read_metadata_with_bytes(&p.path, format, loaded.bytes.as_deref());
    let index = job.kind == JobKind::Index;
    let mut dimensions = metadata.display_dimensions().or(shared.decoded);
    // Render when the cache lacks it, or when only decoding can tell the dimensions.
    let need_render = !cache_complete(layout, &p.hash) || (index && dimensions.is_none());
    if need_render {
        let rendered = render(&p.path, loaded.bytes.as_deref(), format, &metadata)
            .map_err(|e| e.to_string())
            .and_then(|r| write_cache(layout, &p.hash, &r, p.asset).map(|()| r));
        match rendered {
            Ok(r) => {
                out.rendered = true;
                dimensions = Some(r.decoded);
                shared.decoded = Some(r.decoded);
                shared.analysis = Some((r.dhash, r.sharpness));
                out.analysis = shared.analysis;
            }
            Err(e) => out.error = Some(e),
        }
    }

    if index {
        if out.analysis.is_none() && out.error.is_none() {
            out.analysis = shared.analysis.or_else(|| analyze_cached(layout, &p.hash));
            shared.analysis = out.analysis;
        }
        let file_name = p.path.file_name().unwrap_or_default().to_string_lossy();
        let taken = time::resolve(&metadata, &file_name, p.mtime_ns);
        out.meta = Some(AssetMeta {
            taken_at_ms: taken.ms,
            tz_offset_min: taken.offset_min,
            taken_at_source: taken.source,
            width: dimensions.map(|d| d.0),
            height: dimensions.map(|d| d.1),
            camera: metadata.camera.clone(),
            gps: metadata.gps,
            duration_ms: metadata.duration_ms,
            motion_photo: metadata.motion_photo,
            ultra_hdr: metadata.ultra_hdr,
            phash: out.analysis.map(|a| a.0),
            sharpness: out.analysis.map(|a| a.1),
        });
    }
    out
}

/// Write preview and thumbnail atomically (temp file + rename). Two assets with identical
/// content can render the same hash concurrently, so temp names include the asset id.
fn write_cache(
    layout: &Layout,
    hash: &ContentHash,
    r: &Rendered,
    asset: AssetId,
) -> Result<(), String> {
    for (path, bytes) in [
        (layout.preview_path(hash), &r.preview_jpeg),
        (layout.thumb_path(hash), &r.thumb_jpeg),
    ] {
        let dir = path.parent().expect("cache paths have a parent");
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tmp = path.with_extension(format!("{}.tmp", asset.0));
        fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
        fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}
