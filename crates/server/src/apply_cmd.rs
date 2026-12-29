//! `kerpic apply`: move keepers into library/ and rejects into trash/ (or undo that).

use std::io::{BufRead, IsTerminal, Write};

use anyhow::{Context, Result, bail};
use kerpic_core::apply::{self, ApplyReport, PlannedOp, Roots};
use kerpic_core::grouping::{self, GroupOptions};
use kerpic_core::layout::Layout;
use kerpic_core::rusqlite::Connection;

use crate::groups_cmd::count;
use crate::probe_cmd::size;

/// Moves listed before "… and N more".
const SHOWN_OPS: usize = 12;

pub fn run(layout: &Layout, dry_run: bool, undo_last: bool, yes: bool) -> Result<()> {
    let db = layout.db();
    let mut conn =
        kerpic_core::db::open(&db).with_context(|| format!("opening {}", db.display()))?;

    let recovered = apply::recover(&mut conn)?;
    if !recovered.is_empty() {
        println!(
            "Recovered an interrupted apply: {} finished, {} rolled back, {} failed.",
            recovered.finished, recovered.rolled_back, recovered.failed
        );
    }
    if undo_last {
        return undo(&mut conn, dry_run, yes);
    }

    let (roots, plan) = apply::plan_now(&conn)?;
    if plan.is_empty() {
        println!("Nothing to apply: no keep or reject decisions are waiting.");
        return Ok(());
    }
    if plan.keep_assets > 0 {
        println!(
            "keep   {} ({}) → library/",
            count(plan.keep_assets, "photo", "photos"),
            size(plan.keep_bytes)
        );
    }
    if plan.reject_assets > 0 {
        println!(
            "reject {} ({}) → trash/",
            count(plan.reject_assets, "photo", "photos"),
            size(plan.reject_bytes)
        );
    }
    print_ops(&roots, &plan.ops);

    if dry_run {
        println!("Dry run: nothing was moved.");
        return Ok(());
    }
    if !yes && !confirm(&format!("Move {}?", count(plan.ops.len(), "file", "files")))? {
        println!("Cancelled.");
        return Ok(());
    }
    let report = apply::execute(&mut conn, &roots, &plan)?;
    grouping::rebuild(&mut conn, &GroupOptions::default())?;
    print_report(&report);
    if report.done > 0 {
        println!("Undo with `kerpic apply --undo-last`.");
    }
    Ok(())
}

fn undo(conn: &mut Connection, dry_run: bool, yes: bool) -> Result<()> {
    let Some(apply::Undoable { id: apply_id, .. }) = apply::last_undoable(conn)? else {
        println!("Nothing to undo.");
        return Ok(());
    };
    let roots = Roots::load(conn)?;
    let ops = apply::undo_plan(conn, apply_id)?;
    println!(
        "Undo apply #{apply_id}: {} back where they were.",
        count(ops.len(), "file goes", "files go")
    );
    print_ops(&roots, &ops);
    if dry_run {
        println!("Dry run: nothing was moved.");
        return Ok(());
    }
    if !yes && !confirm("Undo?")? {
        println!("Cancelled.");
        return Ok(());
    }
    if let Some(report) = apply::undo_last(conn)? {
        grouping::rebuild(conn, &GroupOptions::default())?;
        print_report(&report);
    }
    Ok(())
}

fn print_ops(roots: &Roots, ops: &[PlannedOp]) {
    for op in ops.iter().take(SHOWN_OPS) {
        println!(
            "  {}/{} → {}/{}",
            roots.kind(op.src_root),
            op.src_rel,
            roots.kind(op.dst_root),
            op.dst_rel
        );
    }
    if ops.len() > SHOWN_OPS {
        println!("  … and {} more", ops.len() - SHOWN_OPS);
    }
}

fn print_report(report: &ApplyReport) {
    println!(
        "Moved {} (apply #{}), {} failed.",
        count(report.done, "file", "files"),
        report.apply_id,
        report.failed.len()
    );
    for (path, error) in &report.failed {
        println!("  {}: {error}", path.display());
    }
}

/// Ask on the terminal; refuse to guess when there is no terminal.
fn confirm(question: &str) -> Result<bool> {
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        bail!("not a terminal: pass --yes to confirm");
    }
    print!("{question} [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    stdin.lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}
