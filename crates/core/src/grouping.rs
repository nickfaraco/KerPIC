//! Grouping of assets for comparison (ARCHITECTURE.md §9): exact duplicates, bursts and
//! visually similar photos, with the sharpest shot of each burst/similar group ranked first.
//! Groups are derived data: [`rebuild`] recomputes them from scratch after every scan.

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::Connection;

use crate::Result;
use crate::model::{AssetId, ContentHash, GroupKind, RootKind, TimeSource};
use crate::store;

/// Shots further apart than this start a new burst.
pub const DEFAULT_BURST_GAP_MS: i64 = 2_000;
/// "Similar" photos must be taken at most this far apart.
pub const DEFAULT_SIMILAR_WINDOW_MS: i64 = 10 * 60_000;
/// Maximum perceptual-hash distance (bits out of 64) for "similar".
pub const DEFAULT_SIMILAR_MAX_DISTANCE: u32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupOptions {
    pub burst_gap_ms: i64,
    pub similar_window_ms: i64,
    pub similar_max_distance: u32,
}

impl Default for GroupOptions {
    fn default() -> Self {
        GroupOptions {
            burst_gap_ms: DEFAULT_BURST_GAP_MS,
            similar_window_ms: DEFAULT_SIMILAR_WINDOW_MS,
            similar_max_distance: DEFAULT_SIMILAR_MAX_DISTANCE,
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
    pub similar_groups: usize,
    pub similar_assets: usize,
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

/// A photo as seen by "similar" detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub asset: AssetId,
    pub taken_at_ms: i64,
    pub phash: u64,
}

/// Clusters of photos that look alike: taken at most `window_ms` apart and with
/// perceptual hashes at most `max_distance` bits apart, chained transitively (A~B and B~C
/// put A, B and C together). Only clusters of two or more are returned, each in time order,
/// the clusters themselves ordered by their first photo.
pub fn similar(items: &[Look], window_ms: i64, max_distance: u32) -> Vec<Vec<AssetId>> {
    let mut sorted = items.to_vec();
    sorted.sort_by_key(|l| (l.taken_at_ms, l.asset));

    // Union-find over indices into `sorted`.
    let mut parent: Vec<usize> = (0..sorted.len()).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]]; // path halving
            i = parent[i];
        }
        i
    }
    for i in 0..sorted.len() {
        for j in i + 1..sorted.len() {
            if sorted[j].taken_at_ms - sorted[i].taken_at_ms > window_ms {
                break; // sorted by time: nothing further can be in the window
            }
            if (sorted[i].phash ^ sorted[j].phash).count_ones() <= max_distance {
                let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                parent[a.max(b)] = a.min(b);
            }
        }
    }

    let mut clusters: BTreeMap<usize, Vec<AssetId>> = BTreeMap::new();
    for (i, look) in sorted.iter().enumerate() {
        let root = find(&mut parent, i);
        clusters.entry(root).or_default().push(look.asset);
    }
    // Roots are the smallest index of each cluster, so BTreeMap order is time order.
    clusters.into_values().filter(|c| c.len() >= 2).collect()
}

/// Order a burst/similar group for ranking: sharpest first (the suggested best), photos
/// without a score last, ties by time.
fn rank_by_sharpness(
    members: &[AssetId],
    info: &HashMap<AssetId, (i64, Option<f32>)>,
) -> Vec<AssetId> {
    let mut ranked = members.to_vec();
    ranked.sort_by(|a, b| {
        let (ta, sa) = info[a];
        let (tb, sb) = info[b];
        let by_sharpness = match (sa, sb) {
            (Some(x), Some(y)) => y.total_cmp(&x),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
        by_sharpness.then(ta.cmp(&tb)).then(a.cmp(b))
    });
    ranked
}

/// Values of `files.format` that are videos (see `kerpic_media::Format::as_str`).
fn is_video_format(format: &str) -> bool {
    matches!(format, "mp4" | "mov")
}

/// Recompute duplicate, burst and similar groups from the current index, replacing the
/// old ones.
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
    // Copies other than the suggested keeper must not form groups with each other.
    let extra_copies: HashSet<AssetId> = duplicate_groups
        .iter()
        .flat_map(|g| g[1..].iter().copied())
        .collect();

    // Bursts and similar photos are detected per camera, so two devices at one event stay apart.
    let mut shots: BTreeMap<Option<&str>, Vec<Shot>> = BTreeMap::new();
    let mut looks: BTreeMap<Option<&str>, Vec<Look>> = BTreeMap::new();
    let mut info: HashMap<AssetId, (i64, Option<f32>)> = HashMap::new();
    for c in &candidates {
        let Some(taken_at_ms) = c.taken_at_ms else {
            continue;
        };
        if extra_copies.contains(&c.asset) || is_video_format(&c.format) {
            continue;
        }
        info.insert(c.asset, (taken_at_ms, c.sharpness));
        let camera = c.camera.as_deref();
        if is_trusted_for_bursts(c.taken_at_source, taken_at_ms) {
            shots.entry(camera).or_default().push(Shot {
                asset: c.asset,
                taken_at_ms,
            });
        }
        // Any time source is fine here: the pictures themselves have to match.
        if let Some(phash) = c.phash {
            looks.entry(camera).or_default().push(Look {
                asset: c.asset,
                taken_at_ms,
                phash,
            });
        }
    }

    let mut burst_groups: Vec<Vec<AssetId>> = shots
        .values()
        .flat_map(|s| bursts(s, options.burst_gap_ms))
        .collect();
    burst_groups.sort_by_key(|g| (info[&g[0]].0, g[0]));

    // A similar cluster that is just a burst adds nothing.
    let burst_of: HashMap<AssetId, usize> = burst_groups
        .iter()
        .enumerate()
        .flat_map(|(i, g)| g.iter().map(move |a| (*a, i)))
        .collect();
    let mut similar_groups: Vec<Vec<AssetId>> = looks
        .values()
        .flat_map(|l| similar(l, options.similar_window_ms, options.similar_max_distance))
        .filter(|cluster| {
            let first = burst_of.get(&cluster[0]);
            first.is_none() || !cluster.iter().all(|a| burst_of.get(a) == first)
        })
        .collect();
    similar_groups.sort_by_key(|g| (info[&g[0]].0, g[0]));

    let counts = GroupCounts {
        duplicate_groups: duplicate_groups.len(),
        duplicate_extra_copies: extra_copies.len(),
        burst_groups: burst_groups.len(),
        burst_assets: burst_groups.iter().map(Vec::len).sum(),
        similar_groups: similar_groups.len(),
        similar_assets: similar_groups.iter().map(Vec::len).sum(),
    };

    let groups: Vec<(GroupKind, Vec<AssetId>)> = duplicate_groups
        .into_iter()
        .map(|g| (GroupKind::Duplicate, g))
        .chain(
            burst_groups
                .iter()
                .map(|g| (GroupKind::Burst, rank_by_sharpness(g, &info))),
        )
        .chain(
            similar_groups
                .iter()
                .map(|g| (GroupKind::Similar, rank_by_sharpness(g, &info))),
        )
        .collect();
    let tx = conn.transaction()?;
    store::replace_groups(
        &tx,
        &[GroupKind::Duplicate, GroupKind::Burst, GroupKind::Similar],
        &groups,
    )?;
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
                    burst_assets: 2,
                    ..GroupCounts::default()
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

        /// Set phash and sharpness directly.
        fn analyse(f: &Fixture, asset: i64, phash: u64, sharpness: f32) {
            store::set_analysis(&f.conn, AssetId(asset), phash, sharpness).unwrap();
        }

        #[test]
        fn similar_groups_rank_the_sharpest_first_and_skip_plain_bursts() {
            use TimeSource::*;
            let mut f = Fixture::new();
            let inbox = f.inbox;
            // A burst (1 s apart) that is also visually similar: only the burst is kept.
            let b1 = f.add(inbox, "b1.jpg", 1, "jpeg", 0, Metadata, "A");
            let b2 = f.add(inbox, "b2.jpg", 2, "jpeg", 1_000, Metadata, "A");
            // Same scene 3 and 5 minutes later (one with an mtime-only date): similar.
            let s1 = f.add(inbox, "s1.jpg", 3, "jpeg", 180_000, Metadata, "A");
            let s2 = f.add(inbox, "s2.jpg", 4, "jpeg", 300_000, Mtime, "A");
            // Same picture but a different camera, and a different picture: neither joins.
            let other_camera = f.add(inbox, "c.jpg", 5, "jpeg", 200_000, Metadata, "B");
            let different = f.add(inbox, "d.jpg", 6, "jpeg", 240_000, Metadata, "A");
            for (asset, phash, sharp) in [
                (b1, 0, 10.0),
                (b2, 1, 50.0),
                (s1, 0xF0, 5.0),
                (s2, 0xF1, 80.0),
                (other_camera, 0xF0, 99.0),
                (different, u64::MAX, 1.0),
            ] {
                analyse(&f, asset, phash, sharp);
            }

            let counts = rebuild(&mut f.conn, &GroupOptions::default()).unwrap();
            assert_eq!(
                (
                    counts.burst_groups,
                    counts.similar_groups,
                    counts.similar_assets
                ),
                (1, 1, 4)
            );

            let ranked = |kind| {
                store::list_groups(&f.conn, Some(kind)).unwrap()[0]
                    .members
                    .iter()
                    .map(|m| m.asset.0)
                    .collect::<Vec<_>>()
            };
            assert_eq!(ranked(GroupKind::Burst), [b2, b1], "sharpest first");
            assert_eq!(
                ranked(GroupKind::Similar),
                [s2, b2, b1, s1],
                "burst + later shots of the same scene"
            );
        }
    }

    fn look(id: i64, t: i64, phash: u64) -> Look {
        Look {
            asset: AssetId(id),
            taken_at_ms: t,
            phash,
        }
    }

    #[test]
    fn similar_clusters_by_hash_distance_within_the_window() {
        let window = DEFAULT_SIMILAR_WINDOW_MS;
        let items = [
            look(1, 0, 0b0000),
            look(2, 60_000, 0b0111),              // 3 bits from 1
            look(3, 120_000, 0b1_1111_1111_1111), // far from 1 and 2…
            look(4, 130_000, 0b1_1111_1111_1110), // …but close to 3
            look(5, 200_000 + window, 0b0000),    // same as 1, but outside every window: alone
        ];
        assert_eq!(
            ids(similar(&items, window, 4)),
            vec![vec![1, 2], vec![3, 4]]
        );
        assert!(
            similar(&items, window, 2).len() == 1,
            "a tighter threshold drops 1~2"
        );
    }

    #[test]
    fn similar_chains_transitively() {
        // 1~2 and 2~3 are close; 1 and 3 are 6 bits apart.
        let items = [look(1, 0, 0), look(2, 10, 0b111), look(3, 20, 0b11_1111)];
        assert_eq!(ids(similar(&items, 1_000, 3)), vec![vec![1, 2, 3]]);
    }

    #[test]
    fn ranking_puts_unscored_photos_last() {
        let info: HashMap<AssetId, (i64, Option<f32>)> = [
            (AssetId(1), (0, None)),
            (AssetId(2), (1, Some(3.0))),
            (AssetId(3), (2, Some(9.0))),
        ]
        .into();
        let ranked = rank_by_sharpness(&[AssetId(1), AssetId(2), AssetId(3)], &info);
        assert_eq!(ranked, [AssetId(3), AssetId(2), AssetId(1)]);
    }

    #[test]
    fn input_order_does_not_matter() {
        let shots = [shot(6, 30_100), shot(2, 500), shot(5, 30_000), shot(1, 0)];
        assert_eq!(ids(bursts(&shots, 2_000)), vec![vec![1, 2], vec![5, 6]]);
    }
}
