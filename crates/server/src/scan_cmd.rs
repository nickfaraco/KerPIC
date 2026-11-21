//! `kerpic scan`: run the indexer and print a summary.

use std::io::{IsTerminal, Write};

use anyhow::{Context, Result};
use kerpic_core::layout::Layout;
use kerpic_index::{Progress, ScanOptions, ScanReport};

use crate::groups_cmd::count;

pub fn run(layout: &Layout, jobs: Option<usize>) -> Result<()> {
    let db = layout.db();
    let mut conn =
        kerpic_core::db::open(&db).with_context(|| format!("opening {}", db.display()))?;

    let live = std::io::stderr().is_terminal();
    let report = kerpic_index::scan(&mut conn, layout, &ScanOptions { jobs }, |p| {
        if live {
            // Overwrite one status line.
            eprint!("\r\x1b[2K{}", describe(p));
            let _ = std::io::stderr().flush();
        }
    })?;
    if live {
        eprint!("\r\x1b[2K");
    }
    print_report(&report);
    Ok(())
}

fn describe(p: Progress) -> String {
    match p {
        Progress::Walked { files } => format!("found {files} files…"),
        Progress::Hashing { done, total } => format!("hashing {done}/{total}…"),
        Progress::Rendering { done, total } => {
            format!("reading metadata, rendering previews {done}/{total}…")
        }
    }
}

fn print_report(r: &ScanReport) {
    if !r.recovered.is_empty() {
        let rec = &r.recovered;
        println!(
            "Recovered an interrupted apply: {} finished, {} rolled back, {} failed.",
            rec.finished, rec.rolled_back, rec.failed
        );
    }
    println!(
        "Scanned {} — {} files in {:.1} s",
        r.roots.join(", "),
        r.files_seen,
        r.elapsed.as_secs_f64()
    );
    println!(
        "  unchanged {} · new {} · changed {} · moved {} · missing {} · reappeared {}",
        r.unchanged, r.new, r.changed, r.moved, r.missing, r.reappeared
    );
    println!(
        "  assets created {} · metadata read {} · previews rendered {} · analysed {} · errors {}",
        r.assets_created,
        r.indexed,
        r.rendered,
        r.analyzed,
        r.errors.len()
    );
    let g = &r.groups;
    println!(
        "  duplicates {} ({}) · bursts {} ({}) · similar {} ({}) — see `kerpic groups`",
        g.duplicate_groups,
        count(g.duplicate_extra_copies, "extra copy", "extra copies"),
        g.burst_groups,
        count(g.burst_assets, "photo", "photos"),
        g.similar_groups,
        count(g.similar_assets, "photo", "photos"),
    );
    for (path, message) in &r.errors {
        println!("    {}: {message}", path.display());
    }
}
