//! Pure decision logic for `kerpic scan`: what changed on disk since the last scan, which
//! new files are really moved old ones, and which files belong together in one asset.
//!
//! Nothing here touches the disk or the database, so every rule is unit-tested.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::model::{AssetId, ContentHash, FileId, FileRole, FileState, MediaKind, RootId};

/// A file found on disk by the walker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenFile {
    pub root: RootId,
    /// Relative to the root, '/'-separated.
    pub rel_path: String,
    pub size: u64,
    pub mtime_ns: i64,
    pub kind: MediaKind,
}

/// A file as recorded in the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownFile {
    pub id: FileId,
    pub asset: AssetId,
    pub root: RootId,
    pub rel_path: String,
    pub size: u64,
    pub mtime_ns: i64,
    pub hash: ContentHash,
    pub role: FileRole,
    pub state: FileState,
}

impl SeenFile {
    fn same_stat(&self, known: &KnownFile) -> bool {
        self.size == known.size && self.mtime_ns == known.mtime_ns
    }
}

/// Result of comparing the disk with the database, path by path.
#[derive(Debug, Default)]
pub struct Classification<'a> {
    /// Present before and now, same size and mtime: nothing to do.
    pub unchanged: Vec<(&'a SeenFile, &'a KnownFile)>,
    /// Was missing, is back at the same path with the same size and mtime.
    pub reappeared: Vec<(&'a SeenFile, &'a KnownFile)>,
    /// Same path, different size or mtime: must be re-hashed.
    pub changed: Vec<(&'a SeenFile, &'a KnownFile)>,
    /// Path not in the database.
    pub new: Vec<&'a SeenFile>,
    /// Was present, is gone now.
    pub vanished: Vec<&'a KnownFile>,
    /// Was already missing and is still gone.
    pub still_missing: Vec<&'a KnownFile>,
}

pub fn classify<'a>(known: &'a [KnownFile], seen: &'a [SeenFile]) -> Classification<'a> {
    let by_path: HashMap<(RootId, &str), &KnownFile> = known
        .iter()
        .map(|k| ((k.root, k.rel_path.as_str()), k))
        .collect();
    let mut matched: HashSet<FileId> = HashSet::new();
    let mut out = Classification::default();

    for s in seen {
        match by_path.get(&(s.root, s.rel_path.as_str())) {
            None => out.new.push(s),
            Some(&k) => {
                matched.insert(k.id);
                match (k.state, s.same_stat(k)) {
                    (FileState::Present, true) => out.unchanged.push((s, k)),
                    (FileState::Missing, true) => out.reappeared.push((s, k)),
                    (_, false) => out.changed.push((s, k)),
                }
            }
        }
    }
    for k in known.iter().filter(|k| !matched.contains(&k.id)) {
        match k.state {
            FileState::Present => out.vanished.push(k),
            FileState::Missing => out.still_missing.push(k),
        }
    }
    out
}

/// A known file found again at a different path.
#[derive(Debug, PartialEq, Eq)]
pub struct Move<'a> {
    pub from: &'a KnownFile,
    pub to: &'a SeenFile,
}

#[derive(Debug, Default)]
pub struct MoveMatch<'a> {
    pub moves: Vec<Move<'a>>,
    /// New files that are genuinely new content.
    pub new: Vec<(&'a SeenFile, ContentHash)>,
    /// Gone files that were not found elsewhere.
    pub gone: Vec<&'a KnownFile>,
}

/// Match gone files (vanished or still missing) to new files with the same content hash,
/// one to one. Ties between identical copies are broken by path, so the result is stable.
pub fn match_moves<'a>(
    gone: impl IntoIterator<Item = &'a KnownFile>,
    new: impl IntoIterator<Item = (&'a SeenFile, ContentHash)>,
) -> MoveMatch<'a> {
    let mut candidates: HashMap<ContentHash, Vec<&KnownFile>> = HashMap::new();
    for k in gone {
        candidates.entry(k.hash).or_default().push(k);
    }
    for list in candidates.values_mut() {
        // Reversed so `pop` yields the smallest path first.
        list.sort_by(|a, b| (b.root, &b.rel_path).cmp(&(a.root, &a.rel_path)));
    }

    let mut new: Vec<_> = new.into_iter().collect();
    new.sort_by(|(a, _), (b, _)| (a.root, &a.rel_path).cmp(&(b.root, &b.rel_path)));

    let mut out = MoveMatch::default();
    for (seen, hash) in new {
        match candidates.get_mut(&hash).and_then(Vec::pop) {
            Some(from) => out.moves.push(Move { from, to: seen }),
            None => out.new.push((seen, hash)),
        }
    }
    let mut gone: Vec<&KnownFile> = candidates.into_values().flatten().collect();
    gone.sort_by(|a, b| (a.root, &a.rel_path).cmp(&(b.root, &b.rel_path)));
    out.gone = gone;
    out
}

/// A file in one folder taking part in pairing. `id` is the caller's own index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member<'a> {
    pub id: usize,
    /// File name only (no folder).
    pub name: &'a str,
    pub kind: MediaKind,
}

/// Group the files of **one folder** by name stem, case-insensitively:
/// `IMG_1.JPG`, `IMG_1.dng`, `IMG_1.xmp` and `IMG_1.dng.xmp` all land in group `img_1`.
/// Groups and their members are sorted by name, so the result is deterministic.
pub fn stem_groups<'a>(members: &[Member<'a>]) -> Vec<Vec<Member<'a>>> {
    let lower = |m: &Member<'_>| m.name.to_lowercase();
    let strip_ext = |name: &str| match name.rfind('.') {
        Some(i) if i > 0 => name[..i].to_owned(),
        _ => name.to_owned(),
    };

    let mut groups: BTreeMap<String, Vec<Member<'a>>> = BTreeMap::new();
    let mut full_names: HashMap<String, String> = HashMap::new(); // full name → its stem
    for m in members.iter().filter(|m| m.kind != MediaKind::Sidecar) {
        let name = lower(m);
        let stem = strip_ext(&name);
        full_names.insert(name, stem.clone());
        groups.entry(stem).or_default().push(*m);
    }
    for m in members.iter().filter(|m| m.kind == MediaKind::Sidecar) {
        let base = strip_ext(&lower(m)); // drop ".xmp"
        // `X.DNG.xmp` names its media file exactly; `X.xmp` names the stem.
        let stem = full_names.get(&base).cloned().unwrap_or(base);
        groups.entry(stem).or_default().push(*m);
    }

    let mut out: Vec<Vec<Member<'a>>> = groups.into_values().collect();
    for group in &mut out {
        group.sort_by(|a, b| a.name.cmp(b.name));
    }
    out
}

/// How the files of one stem group become assets.
#[derive(Debug, PartialEq, Eq)]
pub enum GroupPlan {
    /// One asset: exactly one `Primary`, plus `Raw` / `Video` / `Sidecar` members.
    Paired(Vec<(usize, FileRole)>),
    /// Not paired: each listed file becomes its own asset (as `Primary`).
    /// Sidecars of such a group are not indexed.
    Separate(Vec<usize>),
}

/// Decide roles inside a stem group (see [`stem_groups`]).
///
/// Primary is the single still image if there is one, else the first RAW, else the first
/// video. Two or more stills with the same stem (e.g. `IMG_1.jpg` + `IMG_1.heic`) are
/// ambiguous, so nothing is paired. A sidecar with no media partner is not indexed.
pub fn plan_group(group: &[Member<'_>]) -> GroupPlan {
    let of = |kind| group.iter().filter(move |m| m.kind == kind).map(|m| m.id);
    let stills: Vec<usize> = of(MediaKind::Still).collect();
    let raws: Vec<usize> = of(MediaKind::Raw).collect();
    let videos: Vec<usize> = of(MediaKind::Video).collect();
    let sidecars: Vec<usize> = of(MediaKind::Sidecar).collect();

    if stills.len() > 1 {
        let mut ids: Vec<usize> = stills.into_iter().chain(raws).chain(videos).collect();
        ids.sort_unstable();
        return GroupPlan::Separate(ids);
    }
    let Some(primary) = stills.first().or(raws.first()).or(videos.first()).copied() else {
        return GroupPlan::Separate(Vec::new()); // only sidecars
    };

    let mut roles = vec![(primary, FileRole::Primary)];
    roles.extend(
        raws.into_iter()
            .filter(|&id| id != primary)
            .map(|id| (id, FileRole::Raw)),
    );
    roles.extend(
        videos
            .into_iter()
            .filter(|&id| id != primary)
            .map(|id| (id, FileRole::Video)),
    );
    roles.extend(sidecars.into_iter().map(|id| (id, FileRole::Sidecar)));
    GroupPlan::Paired(roles)
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: RootId = RootId(1);

    fn seen(path: &str, size: u64, mtime: i64) -> SeenFile {
        SeenFile {
            root: R,
            rel_path: path.into(),
            size,
            mtime_ns: mtime,
            kind: MediaKind::Still,
        }
    }

    fn known(id: i64, path: &str, size: u64, mtime: i64, hash: u8, state: FileState) -> KnownFile {
        KnownFile {
            id: FileId(id),
            asset: AssetId(id),
            root: R,
            rel_path: path.into(),
            size,
            mtime_ns: mtime,
            hash: [hash; 32],
            role: FileRole::Primary,
            state,
        }
    }

    fn paths<'a>(files: impl IntoIterator<Item = &'a SeenFile>) -> Vec<&'a str> {
        files.into_iter().map(|s| s.rel_path.as_str()).collect()
    }

    #[test]
    fn classifies_every_case() {
        use FileState::*;
        let known = [
            known(1, "same.jpg", 10, 1, 1, Present),
            known(2, "edited.jpg", 10, 1, 2, Present),
            known(3, "deleted.jpg", 10, 1, 3, Present),
            known(4, "back.jpg", 10, 1, 4, Missing),
            known(5, "long-gone.jpg", 10, 1, 5, Missing),
        ];
        let seen = [
            seen("same.jpg", 10, 1),
            seen("edited.jpg", 12, 2),
            seen("back.jpg", 10, 1),
            seen("brand-new.jpg", 10, 1),
        ];
        let c = classify(&known, &seen);
        assert_eq!(paths(c.unchanged.iter().map(|(s, _)| *s)), ["same.jpg"]);
        assert_eq!(paths(c.changed.iter().map(|(s, _)| *s)), ["edited.jpg"]);
        assert_eq!(paths(c.reappeared.iter().map(|(s, _)| *s)), ["back.jpg"]);
        assert_eq!(paths(c.new.iter().copied()), ["brand-new.jpg"]);
        assert_eq!(
            c.vanished.iter().map(|k| k.id).collect::<Vec<_>>(),
            [FileId(3)]
        );
        assert_eq!(
            c.still_missing.iter().map(|k| k.id).collect::<Vec<_>>(),
            [FileId(5)]
        );
    }

    #[test]
    fn same_path_in_another_root_is_new() {
        let known = [known(1, "a.jpg", 1, 1, 1, FileState::Present)];
        let other = SeenFile {
            root: RootId(2),
            ..seen("a.jpg", 1, 1)
        };
        let c = classify(&known, std::slice::from_ref(&other));
        assert_eq!(c.new.len(), 1);
        assert_eq!(c.vanished.len(), 1);
    }

    #[test]
    fn moves_are_matched_by_hash() {
        let gone = [
            known(1, "inbox/a.jpg", 1, 1, 0xa, FileState::Present),
            known(2, "inbox/b.jpg", 1, 1, 0xb, FileState::Missing),
            known(3, "inbox/c.jpg", 1, 1, 0xc, FileState::Present),
        ];
        let new_a = seen("library/2026/a.jpg", 1, 1);
        let new_b = seen("library/b-renamed.jpg", 1, 1);
        let fresh = seen("inbox/new.jpg", 1, 1);
        let m = match_moves(
            &gone,
            [
                (&new_a, [0xa; 32]),
                (&new_b, [0xb; 32]),
                (&fresh, [0xf; 32]),
            ],
        );

        let moved: Vec<(i64, &str)> = m
            .moves
            .iter()
            .map(|mv| (mv.from.id.0, mv.to.rel_path.as_str()))
            .collect();
        assert_eq!(
            moved,
            [(1, "library/2026/a.jpg"), (2, "library/b-renamed.jpg")],
            "sorted by new path"
        );
        assert_eq!(paths(m.new.iter().map(|(s, _)| *s)), ["inbox/new.jpg"]);
        assert_eq!(m.gone.iter().map(|k| k.id.0).collect::<Vec<_>>(), [3]);
    }

    #[test]
    fn identical_copies_are_matched_one_to_one() {
        let gone = [known(1, "x/copy1.jpg", 1, 1, 7, FileState::Present)];
        let a = seen("y/copy1.jpg", 1, 1);
        let b = seen("y/copy2.jpg", 1, 1);
        let m = match_moves(&gone, [(&b, [7; 32]), (&a, [7; 32])]);
        assert_eq!(m.moves.len(), 1);
        assert_eq!(m.moves[0].to.rel_path, "y/copy1.jpg");
        assert_eq!(paths(m.new.iter().map(|(s, _)| *s)), ["y/copy2.jpg"]);
    }

    fn member(id: usize, name: &str, kind: MediaKind) -> Member<'_> {
        Member { id, name, kind }
    }

    fn group_names(groups: &[Vec<Member<'_>>]) -> Vec<Vec<String>> {
        groups
            .iter()
            .map(|g| g.iter().map(|m| m.name.to_owned()).collect())
            .collect()
    }

    #[test]
    fn groups_by_stem_including_both_sidecar_styles() {
        use MediaKind::*;
        let members = [
            member(0, "IMG_1.JPG", Still),
            member(1, "IMG_1.dng", Raw),
            member(2, "IMG_1.xmp", Sidecar),
            member(3, "IMG_2.DNG", Raw),
            member(4, "IMG_2.DNG.xmp", Sidecar),
            member(5, "other.png", Still),
        ];
        assert_eq!(
            group_names(&stem_groups(&members)),
            [
                vec!["IMG_1.JPG", "IMG_1.dng", "IMG_1.xmp"],
                vec!["IMG_2.DNG", "IMG_2.DNG.xmp"],
                vec!["other.png"],
            ]
        );
    }

    #[test]
    fn plans_roles() {
        use FileRole as F;
        use MediaKind::*;
        let plan = |members: &[Member<'_>]| plan_group(members);

        // RAW + JPEG + sidecar: the JPEG is primary.
        assert_eq!(
            plan(&[
                member(0, "a.dng", Raw),
                member(1, "a.jpg", Still),
                member(2, "a.xmp", Sidecar)
            ]),
            GroupPlan::Paired(vec![(1, F::Primary), (0, F::Raw), (2, F::Sidecar)])
        );
        // RAW only.
        assert_eq!(
            plan(&[member(0, "a.dng", Raw)]),
            GroupPlan::Paired(vec![(0, F::Primary)])
        );
        // Image + video with the same name (live-photo style).
        assert_eq!(
            plan(&[member(0, "a.jpg", Still), member(1, "a.mp4", Video)]),
            GroupPlan::Paired(vec![(0, F::Primary), (1, F::Video)])
        );
        // Two stills: ambiguous, each its own asset; the sidecar is dropped.
        assert_eq!(
            plan(&[
                member(0, "a.heic", Still),
                member(1, "a.jpg", Still),
                member(2, "a.xmp", Sidecar)
            ]),
            GroupPlan::Separate(vec![0, 1])
        );
        // A lone sidecar is not indexed.
        assert_eq!(
            plan(&[member(0, "a.xmp", Sidecar)]),
            GroupPlan::Separate(vec![])
        );
    }
}
