//! kerpic-index: the `kerpic scan` pipeline.
//!
//! ```text
//! walk roots → classify vs. DB → hash new/changed (parallel) → detect moves → pair by
//! name → commit structure → metadata + previews for pending assets (parallel) → commit
//! → rebuild duplicate/burst groups
//! ```
//!
//! Every step is idempotent: an interrupted scan simply resumes on the next run.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use kerpic_core::grouping::{self, GroupCounts, GroupOptions};
use kerpic_core::layout::Layout;
use kerpic_core::model::RootKind;
use kerpic_core::rusqlite::Connection;
use kerpic_core::store;

mod process;
mod structure;
mod time;
mod walk;

/// Errors that abort a scan. Problems with individual files are not errors: they are
/// collected in [`ScanReport::errors`].
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Core(#[from] kerpic_core::Error),
    #[error(transparent)]
    Sqlite(#[from] kerpic_core::rusqlite::Error),
    #[error("cannot start worker threads: {0}")]
    Pool(#[from] rayon::ThreadPoolBuildError),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Clone, Default)]
pub struct ScanOptions {
    /// Worker threads for hashing and rendering; `None` = one per CPU.
    pub jobs: Option<usize>,
}

/// Progress events, delivered on the calling thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Walked { files: usize },
    Hashing { done: usize, total: usize },
    Rendering { done: usize, total: usize },
}

/// What a scan did.
#[derive(Debug, Default)]
pub struct ScanReport {
    /// Names of the roots that were scanned.
    pub roots: Vec<String>,
    pub files_seen: usize,
    pub unchanged: usize,
    pub new: usize,
    /// Same path, new content.
    pub changed: usize,
    pub moved: usize,
    /// Present at the last scan, gone now.
    pub missing: usize,
    /// Missing before, back at the same path.
    pub reappeared: usize,
    pub assets_created: usize,
    /// Assets whose metadata was (re)read.
    pub indexed: usize,
    /// Assets whose preview + thumbnail were (re)generated.
    pub rendered: usize,
    /// Assets whose perceptual hash and sharpness were computed.
    pub analyzed: usize,
    /// Ops settled from an apply that was interrupted earlier.
    pub recovered: kerpic_core::apply::RecoveryReport,
    /// Duplicate and burst groups after the scan (rebuilt every time).
    pub groups: GroupCounts,
    /// Per-file problems: (path, message).
    pub errors: Vec<(PathBuf, String)>,
    pub elapsed: Duration,
}

/// Scan the `inbox` and `library` roots of the kerpic home `layout`, whose database is `conn`.
pub fn scan(
    conn: &mut Connection,
    layout: &Layout,
    options: &ScanOptions,
    mut progress: impl FnMut(Progress),
) -> Result<ScanReport> {
    let start = Instant::now();
    // Settle an interrupted apply first, so its half-done moves aren't seen as file moves.
    let mut report = ScanReport {
        recovered: kerpic_core::apply::recover(conn)?,
        ..ScanReport::default()
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(options.jobs.unwrap_or(0))
        .build()?;

    let roots: Vec<_> = store::roots(conn)?
        .into_iter()
        .filter(|r| matches!(r.kind, RootKind::Inbox | RootKind::Library))
        .collect();

    let walked = walk::walk_roots(&roots, &mut report);
    progress(Progress::Walked {
        files: walked.seen.len(),
    });

    structure::update(conn, &pool, &walked, &mut report, &mut progress)?;
    process::run(conn, layout, &pool, &mut report, &mut progress)?;
    report.groups = grouping::rebuild(conn, &GroupOptions::default())?;

    report.elapsed = start.elapsed();
    Ok(report)
}
