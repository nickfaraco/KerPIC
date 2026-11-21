//! `kerpic groups`: print the duplicate and burst groups stored by the last scan.

use anyhow::{Context, Result};
use chrono::DateTime;
use kerpic_core::grouping::{self, GroupOptions};
use kerpic_core::layout::Layout;
use kerpic_core::model::GroupKind;
use kerpic_core::store::{self, GroupListing, GroupMember};

use crate::probe_cmd::size;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum KindArg {
    Duplicate,
    Burst,
    Similar,
}

impl From<KindArg> for GroupKind {
    fn from(kind: KindArg) -> Self {
        match kind {
            KindArg::Duplicate => GroupKind::Duplicate,
            KindArg::Burst => GroupKind::Burst,
            KindArg::Similar => GroupKind::Similar,
        }
    }
}

pub fn run(layout: &Layout, kind: Option<KindArg>, limit: usize, rebuild: bool) -> Result<()> {
    let db = layout.db();
    let mut conn =
        kerpic_core::db::open(&db).with_context(|| format!("opening {}", db.display()))?;
    if rebuild {
        grouping::rebuild(&mut conn, &GroupOptions::default())?;
    }

    let kinds = match kind {
        Some(kind) => vec![kind.into()],
        None => vec![GroupKind::Duplicate, GroupKind::Burst, GroupKind::Similar],
    };
    for (i, kind) in kinds.into_iter().enumerate() {
        if i > 0 {
            println!();
        }
        let groups = store::list_groups(&conn, Some(kind))?;
        match kind {
            GroupKind::Duplicate => print_duplicates(&groups, limit),
            GroupKind::Burst => print_timed("Bursts", &groups, limit),
            GroupKind::Similar => print_timed("Similar", &groups, limit),
        }
    }
    Ok(())
}

fn print_duplicates(groups: &[GroupListing], limit: usize) {
    if groups.is_empty() {
        println!("Duplicates — none");
        return;
    }
    let extra: usize = groups.iter().map(|g| g.members.len() - 1).sum();
    let extra_bytes: u64 = groups
        .iter()
        .flat_map(|g| &g.members[1..])
        .map(|m| m.size)
        .sum();
    println!(
        "Duplicates — {}, {} ({})",
        count(groups.len(), "group", "groups"),
        count(extra, "extra copy", "extra copies"),
        size(extra_bytes)
    );
    for group in groups.iter().take(limit) {
        println!(
            "  {} copies · {} each",
            group.members.len(),
            size(group.members[0].size)
        );
        for (rank, member) in group.members.iter().enumerate() {
            // ★ = suggested copy to keep.
            println!(
                "    {} {}",
                if rank == 0 { "★" } else { " " },
                location(member)
            );
        }
    }
    more(groups.len(), limit);
}

/// Bursts and similar groups: members in time order, ★ on the suggested (sharpest) one.
fn print_timed(title: &str, groups: &[GroupListing], limit: usize) {
    if groups.is_empty() {
        println!("{title} — none");
        return;
    }
    let photos: usize = groups.iter().map(|g| g.members.len()).sum();
    println!(
        "{title} — {}, {}",
        count(groups.len(), "group", "groups"),
        count(photos, "photo", "photos")
    );
    for group in groups.iter().take(limit) {
        // Members are stored in rank order: the first is the suggested best.
        let best = group.members[0].asset;
        let mut members: Vec<&GroupMember> = group.members.iter().collect();
        members.sort_by_key(|m| (m.taken_at_ms.unwrap_or(i64::MAX), m.asset));
        let (first, last) = (members[0], members[members.len() - 1]);
        let span = match (first.taken_at_ms, last.taken_at_ms) {
            (Some(a), Some(b)) => format!(" ({:.1} s)", (b - a) as f64 / 1000.0),
            _ => String::new(),
        };
        let camera = first
            .camera
            .as_deref()
            .map_or_else(String::new, |c| format!(" · {c}"));
        println!(
            "  {} → {}{span} · {} shots{camera}",
            local_time(first, "%Y-%m-%d %H:%M:%S"),
            local_time(last, "%H:%M:%S"),
            members.len()
        );
        for member in members {
            // ★ = suggested best (sharpest).
            println!(
                "    {} {}",
                if member.asset == best { "★" } else { " " },
                location(member)
            );
        }
    }
    more(groups.len(), limit);
}

fn more(total: usize, limit: usize) {
    if total > limit {
        println!("  … and {} more (use --limit)", total - limit);
    }
}

pub(crate) fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn location(member: &GroupMember) -> String {
    format!("{}/{}", member.root_kind, member.rel_path)
}

/// Capture time as wall-clock time where the photo was taken.
fn local_time(member: &GroupMember, format: &str) -> String {
    let Some(ms) = member.taken_at_ms else {
        return "?".into();
    };
    // With an offset, `ms` is a UTC instant; without, it already is wall-clock time.
    let wall = ms + i64::from(member.tz_offset_min.unwrap_or(0)) * 60_000;
    DateTime::from_timestamp_millis(wall)
        .map_or_else(|| "?".into(), |t| t.format(format).to_string())
}
