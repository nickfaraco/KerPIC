//! Grouping of assets for comparison (ARCHITECTURE.md §9): exact duplicates and bursts.
//! Groups are derived data: [`rebuild`] recomputes them from scratch after every scan.

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::Connection;

use crate::Result;
use crate::model::{AssetId, ContentHash, GroupKind, RootKind, TimeSource};
use crate::store;

/// Shots further apart than this start a new burst.
pub const DEFAULT_BURST_GAP_MS: i64 = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupOptions {
    pub burst_gap_ms: i64,
}

impl Default for GroupOptions {
    fn default() -> Self {
        GroupOptions {
            burst_gap_ms: DEFAULT_BURST_GAP_MS,
        }
    }
}

/// What [`rebuild`] produced.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GroupCounts {
    pub duplicate_groups: usize,
    /// Copies beyond the first in every duplicate group (what could be deleted).
    pub duplicate_extra_copies: usize,
    pub burst_groups: usize,
    pub burst_assets: usize,
}

/// The minimal information about a photo needed for time-based grouping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shot {
    pub asset: AssetId,
    /// Capture time, Unix milliseconds.
    pub taken_at_ms: i64,
}

/// Split shots into bursts: maximal runs where each shot was taken at most
/// `max_gap_ms` after the previous one.
///
/// - `shots` may be in any order.
/// - Only bursts with **two or more** shots are returned (a single photo is not a group).
/// - Bursts are returned in chronological order, and each burst's assets too
///   (shots taken at the same instant are ordered by asset id).
pub fn bursts(shots: &[Shot], max_gap_ms: i64) -> Vec<Vec<AssetId>> {
    let mut sorted = shots.to_vec();
    sorted.sort_by_key(|s| (s.taken_at_ms, s.asset));

    let mut out = Vec::new();
    let mut run: Vec<AssetId> = Vec::new();
    let mut previous: Option<i64> = None;
    for shot in sorted {
        if previous.is_some_and(|t| shot.taken_at_ms - t > max_gap_ms) {
            if run.len() >= 2 {
                out.push(std::mem::take(&mut run));
            } else {
                run.clear();
            }
        }
        run.push(shot.asset);
        previous = Some(shot.taken_at_ms);
    }
    if run.len() >= 2 {
        out.push(run);
    }
    out
}

/// One asset's primary file, as seen by duplicate detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DupCandidate<'a> {
    pub asset: AssetId,
    pub hash: ContentHash,
    pub in_library: bool,
    pub rel_path: &'a str,
}

/// Groups of assets with byte-identical primary files. Within a group the suggested copy
/// to keep comes first: the one in `library/`, then the shortest path, then the lowest id.
/// Groups are ordered by the path of that first copy.
pub fn duplicates(items: &[DupCandidate<'_>]) -> Vec<Vec<AssetId>> {
    let mut by_hash: HashMap<ContentHash, Vec<&DupCandidate<'_>>> = HashMap::new();
    for item in items {
        by_hash.entry(item.hash).or_default().push(item);
    }
    let mut groups: Vec<Vec<&DupCandidate<'_>>> =
        by_hash.into_values().filter(|g| g.len() >= 2).collect();
    for group in &mut groups {
        group.sort_by_key(|c| (!c.in_library, c.rel_path.len(), c.rel_path, c.asset));
    }
    groups.sort_by_key(|g| (g[0].rel_path, g[0].asset));
    groups
        .into_iter()
        .map(|g| g.into_iter().map(|c| c.asset).collect())
        .collect()
}

/// Whether a capture time is precise enough for burst detection: metadata times are;
/// file-name times only when the name carried a time of day (date-only names such as
/// WhatsApp's `IMG-20261102-WA0001` are stored at midnight); mtimes never (copying a folder
/// gives every file almost the same mtime).
pub fn is_trusted_for_bursts(source: Option<TimeSource>, taken_at_ms: i64) -> bool {
    match source {
        Some(TimeSource::Metadata) => true,
        Some(TimeSource::Filename) => taken_at_ms.rem_euclid(86_400_000) != 0,
        Some(TimeSource::Mtime) | None => false,
    }
}

/// Values of `files.format` that are videos (see `kerpic_media::Format::as_str`).
fn is_video_format(format: &str) -> bool {
    matches!(format, "mp4" | "mov")
}

/// Recompute duplicate and burst groups from the current index, replacing the old ones.
pub fn rebuild(conn: &mut Connection, options: &GroupOptions) -> Result<GroupCounts> {
    let candidates = store::group_candidates(conn)?;

    let dup_items: Vec<DupCandidate<'_>> = candidates
        .iter()
        .map(|c| DupCandidate {
            asset: c.asset,
            hash: c.hash,
            in_library: c.root_kind == RootKind::Library,
            rel_path: &c.rel_path,
        })
        .collect();
    let duplicate_groups = duplicates(&dup_items);
    // Copies other than the suggested keeper must not form bursts with each other.
    let extra_copies: HashSet<AssetId> = duplicate_groups
        .iter()
        .flat_map(|g| g[1..].iter().copied())
        .collect();

    // Bursts are detected per camera, so two devices at one event stay apart.
    let mut by_camera: BTreeMap<Option<&str>, Vec<Shot>> = BTreeMap::new();
    let mut taken: HashMap<AssetId, i64> = HashMap::new();
    for c in &candidates {
        let Some(taken_at_ms) = c.taken_at_ms else {
            continue;
        };
        if extra_copies.contains(&c.asset)
            || is_video_format(&c.format)
            || !is_trusted_for_bursts(c.taken_at_source, taken_at_ms)
        {
            continue;
        }
        taken.insert(c.asset, taken_at_ms);
        by_camera
            .entry(c.camera.as_deref())
            .or_default()
            .push(Shot {
                asset: c.asset,
                taken_at_ms,
            });
    }
    let mut burst_groups: Vec<Vec<AssetId>> = by_camera
        .values()
        .flat_map(|shots| bursts(shots, options.burst_gap_ms))
        .collect();
    burst_groups.sort_by_key(|g| (taken[&g[0]], g[0]));

    let counts = GroupCounts {
        duplicate_groups: duplicate_groups.len(),
        duplicate_extra_copies: extra_copies.len(),
        burst_groups: burst_groups.len(),
        burst_assets: burst_groups.iter().map(Vec::len).sum(),
    };

    let groups: Vec<(GroupKind, Vec<AssetId>)> = duplicate_groups
        .into_iter()
        .map(|g| (GroupKind::Duplicate, g))
        .chain(burst_groups.into_iter().map(|g| (GroupKind::Burst, g)))
        .collect();
    let tx = conn.transaction()?;
    store::replace_groups(&tx, &[GroupKind::Duplicate, GroupKind::Burst], &groups)?;
    tx.commit()?;
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(id: i64, t: i64) -> Shot {
        Shot {
            asset: AssetId(id),
            taken_at_ms: t,
        }
    }

    fn ids(groups: Vec<Vec<AssetId>>) -> Vec<Vec<i64>> {
        groups
            .into_iter()
            .map(|g| g.into_iter().map(|a| a.0).collect())
            .collect()
    }

    #[test]
    fn empty_input_gives_no_bursts() {
        assert!(bursts(&[], 2_000).is_empty());
    }

    #[test]
    fn single_shots_are_not_bursts() {
        let shots = [shot(1, 0), shot(2, 10_000), shot(3, 20_000)];
        assert!(bursts(&shots, 2_000).is_empty());
    }

    #[test]
    fn splits_on_gaps_larger_than_threshold() {
        let shots = [
            shot(1, 0),
            shot(2, 500),
            shot(3, 2_500), // gap 2000 → same burst (inclusive)
            shot(4, 10_000),
            shot(5, 30_000),
            shot(6, 30_100),
        ];
        assert_eq!(ids(bursts(&shots, 2_000)), vec![vec![1, 2, 3], vec![5, 6]]);
    }

    #[test]
    fn simultaneous_shots_are_ordered_by_asset() {
        let shots = [shot(9, 100), shot(3, 100), shot(5, 100)];
        assert_eq!(ids(bursts(&shots, 0)), vec![vec![3, 5, 9]]);
    }

    #[test]
    fn duplicates_prefer_the_library_copy_then_the_shortest_path() {
        let c = |id, hash: u8, in_library, rel_path| DupCandidate {
            asset: AssetId(id),
            hash: [hash; 32],
            in_library,
            rel_path,
        };
        let items = [
            c(1, 1, false, "a.jpg"),
            c(2, 1, true, "2026/11/a.jpg"),
            c(3, 2, false, "b/long/path/b.jpg"),
            c(4, 2, false, "b.jpg"),
            c(5, 3, false, "unique.jpg"),
        ];
        assert_eq!(ids(duplicates(&items)), vec![vec![2, 1], vec![4, 3]]);
    }

    #[test]
    fn only_precise_times_are_trusted_for_bursts() {
        let noon = 12 * 3_600_000;
        assert!(is_trusted_for_bursts(Some(TimeSource::Metadata), 0));
        assert!(is_trusted_for_bursts(Some(TimeSource::Filename), noon));
        assert!(
            !is_trusted_for_bursts(Some(TimeSource::Filename), 86_400_000 * 20_000),
            "date-only name"
        );
        assert!(!is_trusted_for_bursts(Some(TimeSource::Mtime), noon));
        assert!(!is_trusted_for_bursts(None, noon));
    }

    mod rebuild {
        use super::*;
        use crate::db;
        use crate::model::{FileRole, FileState, RootId};
        use crate::store::{self, AssetMeta, NewFile};

        struct Fixture {
            conn: Connection,
            inbox: RootId,
            library: RootId,
        }

        impl Fixture {
            fn new() -> Self {
                let conn = db::open_in_memory().unwrap();
                conn.execute("INSERT INTO roots (kind, path) VALUES ('inbox', '/h/inbox'), ('library', '/h/library')", [])
                    .unwrap();
                Fixture {
                    conn,
                    inbox: RootId(1),
                    library: RootId(2),
                }
            }

            #[allow(clippy::too_many_arguments)]
            fn add(
                &self,
                root: RootId,
                path: &str,
                hash: u8,
                format: &str,
                taken: i64,
                source: TimeSource,
                camera: &str,
            ) -> i64 {
                let asset = store::insert_asset(&self.conn).unwrap();
                let file = NewFile {
                    asset,
                    root,
                    rel_path: path,
                    size: 1,
                    mtime_ns: 1,
                    hash: &[hash; 32],
                    format,
                    role: FileRole::Primary,
                };
                store::insert_file(&self.conn, &file).unwrap();
                let meta = AssetMeta {
                    taken_at_ms: Some(taken),
                    taken_at_source: Some(source),
                    camera: Some(camera.to_owned()),
                    ..Default::default()
                };
                store::update_asset_metadata(&self.conn, asset, &meta).unwrap();
                asset.0
            }
        }

        #[test]
        fn builds_duplicate_and_burst_groups() {
            use TimeSource::*;
            let mut f = Fixture::new();
            let (inbox, library) = (f.inbox, f.library);
            let copy_in_inbox = f.add(inbox, "x.jpg", 1, "jpeg", 1_000, Metadata, "A");
            let copy_in_library = f.add(library, "2026/x.jpg", 1, "jpeg", 1_000, Metadata, "A");
            let next_shot = f.add(inbox, "y.jpg", 2, "jpeg", 2_000, Metadata, "A");
            f.add(inbox, "other-camera.jpg", 3, "jpeg", 2_500, Metadata, "B");
            f.add(inbox, "clip.mp4", 4, "mp4", 2_600, Metadata, "A");
            f.add(inbox, "copied.jpg", 5, "jpeg", 3_000, Mtime, "A");
            let gone = f.add(inbox, "gone.jpg", 6, "jpeg", 3_500, Metadata, "A");
            f.conn
                .execute(
                    "UPDATE files SET state = ?1 WHERE asset_id = ?2",
                    (FileState::Missing.as_str(), gone),
                )
                .unwrap();

            let counts = rebuild(&mut f.conn, &GroupOptions::default()).unwrap();
            assert_eq!(
                counts,
                GroupCounts {
                    duplicate_groups: 1,
                    duplicate_extra_copies: 1,
                    burst_groups: 1,
                    burst_assets: 2
                }
            );

            let listed = store::list_groups(&f.conn, None).unwrap();
            let members = |i: usize| {
                listed[i]
                    .members
                    .iter()
                    .map(|m| m.asset.0)
                    .collect::<Vec<_>>()
            };
            assert_eq!(listed[0].kind, GroupKind::Duplicate);
            assert_eq!(members(0), [copy_in_library, copy_in_inbox]);
            assert_eq!(listed[1].kind, GroupKind::Burst);
            assert_eq!(members(1), [copy_in_library, next_shot]);
            assert_eq!(listed[1].members[0].rel_path, "2026/x.jpg");

            // Rebuilding replaces instead of adding.
            rebuild(&mut f.conn, &GroupOptions::default()).unwrap();
            let groups: i64 = f
                .conn
                .query_row("SELECT COUNT(*) FROM groups", [], |r| r.get(0))
                .unwrap();
            assert_eq!(groups, 2);
            assert_eq!(
                store::list_groups(&f.conn, Some(GroupKind::Burst))
                    .unwrap()
                    .len(),
                1
            );
        }
    }

    #[test]
    fn input_order_does_not_matter() {
        let shots = [shot(6, 30_100), shot(2, 500), shot(5, 30_000), shot(1, 0)];
        assert_eq!(ids(bursts(&shots, 2_000)), vec![vec![1, 2], vec![5, 6]]);
    }
}
