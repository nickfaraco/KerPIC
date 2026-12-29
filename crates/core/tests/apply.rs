//! Apply on a real temporary home: moves, journal, crash recovery and undo.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use kerpic_core::apply::{self, Roots, Stage};
use kerpic_core::layout::Layout;
use kerpic_core::model::{AssetId, DecisionState, FileRole, RootKind};
use kerpic_core::rusqlite::Connection;
use kerpic_core::store::{self, AssetMeta, NewFile};
use kerpic_core::{Error, db, trash};
use proptest::prelude::*;

static HOMES: AtomicUsize = AtomicUsize::new(0);
const DAY: i64 = 86_400_000;
const NOV_2_2026: i64 = 1_793_577_600_000; // 00:00 UTC

struct Home {
    dir: PathBuf,
    conn: Connection,
    roots: Roots,
}

impl Home {
    fn new() -> Self {
        let n = HOMES.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("kerpic-apply-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let layout = Layout::new(&dir);
        layout.init().unwrap();
        let conn = db::open(&layout.db()).unwrap();
        let roots = Roots::load(&conn).unwrap();
        Home { dir, conn, roots }
    }

    /// Create an asset whose files (first one primary) live in `root`, with unique content.
    fn add(
        &self,
        root: RootKind,
        rel_paths: &[&str],
        state: DecisionState,
        taken: Option<i64>,
    ) -> AssetId {
        let root_id = self.roots.id(root);
        let asset = store::insert_asset(&self.conn).unwrap();
        for (i, rel) in rel_paths.iter().enumerate() {
            let path = self.roots.abs(root_id, rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, format!("{} of asset {}", rel, asset.0)).unwrap();
            let hash = apply::hash_file(&path).unwrap();
            let file = NewFile {
                asset,
                root: root_id,
                rel_path: rel,
                size: fs::metadata(&path).unwrap().len(),
                mtime_ns: 1,
                hash: &hash,
                format: "jpeg",
                role: if i == 0 {
                    FileRole::Primary
                } else {
                    FileRole::Raw
                },
            };
            store::insert_file(&self.conn, &file).unwrap();
        }
        let meta = AssetMeta {
            taken_at_ms: taken,
            ..Default::default()
        };
        store::update_asset_metadata(&self.conn, asset, &meta).unwrap();
        self.conn
            .execute(
                "UPDATE decisions SET state = ?2 WHERE asset_id = ?1",
                (asset.0, state.as_str()),
            )
            .unwrap();
        asset
    }

    fn apply(&mut self) -> apply::ApplyReport {
        let (roots, plan) = apply::plan_now(&self.conn).unwrap();
        apply::execute(&mut self.conn, &roots, &plan).unwrap()
    }

    /// (root kind, rel path) of every present file of an asset.
    fn files_of(&self, asset: AssetId) -> Vec<(String, String)> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT r.kind, f.rel_path FROM files f JOIN roots r ON r.id = f.root_id
                 WHERE f.asset_id = ?1 AND f.state = 'present' ORDER BY f.id",
            )
            .unwrap();
        stmt.query_map([asset.0], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn root_kind_of(&self, asset: AssetId) -> Vec<String> {
        self.files_of(asset).into_iter().map(|(k, _)| k).collect()
    }

    /// Every file on disk under the three roots, by content hash.
    fn disk(&self) -> HashMap<[u8; 32], Vec<PathBuf>> {
        let mut out: HashMap<[u8; 32], Vec<PathBuf>> = HashMap::new();
        for kind in [RootKind::Inbox, RootKind::Library, RootKind::Trash] {
            walk(self.roots.path(self.roots.id(kind)), &mut |p| {
                out.entry(apply::hash_file(p).unwrap())
                    .or_default()
                    .push(p.to_owned());
            });
        }
        out
    }

    /// Database and disk agree: each indexed file exists exactly once, where its row says,
    /// with the right content, and no temp files are left over.
    fn assert_consistent(&self) {
        let disk = self.disk();
        let mut stmt = self
            .conn
            .prepare("SELECT root_id, rel_path, content_hash FROM files WHERE state = 'present'")
            .unwrap();
        let rows: Vec<(i64, String, Vec<u8>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            rows.len(),
            disk.values().map(Vec::len).sum::<usize>(),
            "files on disk vs rows: {disk:#?}"
        );
        for (root, rel, hash) in rows {
            let hash: [u8; 32] = hash.try_into().unwrap();
            let path = self.roots.abs(kerpic_core::model::RootId(root), &rel);
            assert_eq!(
                disk.get(&hash),
                Some(&vec![path.clone()]),
                "content of {rel} must exist once, at {path:?}"
            );
        }
        for paths in disk.values() {
            assert!(
                paths
                    .iter()
                    .all(|p| !p.to_string_lossy().ends_with(".kerpic-tmp"))
            );
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn walk(dir: &Path, f: &mut dyn FnMut(&Path)) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(&path, f)
        } else {
            f(&path)
        }
    }
}

fn interrupt_at(op: usize, stage: Stage) -> impl FnMut(usize, Stage) -> kerpic_core::Result<()> {
    move |i, s| {
        if i == op && s == stage {
            Err(Error::Interrupted)
        } else {
            Ok(())
        }
    }
}

#[test]
fn apply_files_keepers_and_trashes_rejects() {
    use DecisionState::*;
    let mut h = Home::new();
    let pair = h.add(
        RootKind::Inbox,
        &["camera/IMG_1.jpg", "camera/IMG_1.dng"],
        Keep,
        Some(NOV_2_2026 + 3_600_000),
    );
    let bad = h.add(RootKind::Inbox, &["bad.jpg"], Reject, None);
    let later = h.add(RootKind::Inbox, &["later.jpg"], Undecided, None);

    let report = h.apply();
    assert_eq!((report.done, report.failed.len()), (3, 0));
    assert_eq!(
        h.files_of(pair),
        [
            ("library".into(), "2026/2026-11-02/IMG_1.jpg".into()),
            ("library".into(), "2026/2026-11-02/IMG_1.dng".into())
        ]
    );
    assert_eq!(h.root_kind_of(bad), ["trash"]);
    assert_eq!(h.files_of(later), [("inbox".into(), "later.jpg".into())]);
    assert!(
        h.roots.abs(h.roots.id(RootKind::Inbox), "camera").is_dir(),
        "inbox folders are left alone"
    );
    h.assert_consistent();

    let (_, again) = apply::plan_now(&h.conn).unwrap();
    assert!(
        again.is_empty(),
        "a second apply has nothing to do: {again:?}"
    );
}

#[test]
fn an_existing_destination_is_never_overwritten() {
    let mut h = Home::new();
    let asset = h.add(RootKind::Inbox, &["x.jpg"], DecisionState::Keep, None);
    let (roots, plan) = apply::plan_now(&h.conn).unwrap();
    // Something appears at the destination between planning and executing.
    let dst = roots.abs(roots.id(RootKind::Library), "undated/x.jpg");
    fs::create_dir_all(dst.parent().unwrap()).unwrap();
    fs::write(&dst, "someone else's file").unwrap();

    let report = apply::execute(&mut h.conn, &roots, &plan).unwrap();
    assert_eq!((report.done, report.failed.len()), (0, 1));
    assert_eq!(fs::read_to_string(&dst).unwrap(), "someone else's file");
    assert_eq!(h.root_kind_of(asset), ["inbox"]);
}

#[test]
fn recovery_rolls_back_ops_that_never_ran() {
    let mut h = Home::new();
    h.add(RootKind::Inbox, &["a.jpg"], DecisionState::Keep, None);
    h.add(RootKind::Inbox, &["b.jpg"], DecisionState::Reject, None);
    let (roots, plan) = apply::plan_now(&h.conn).unwrap();
    let crashed = apply::execute_with_hooks(
        &mut h.conn,
        &roots,
        &plan.ops,
        None,
        false,
        &mut interrupt_at(0, Stage::BeforeMove),
    );
    assert!(matches!(crashed, Err(Error::Interrupted)));

    let r = apply::recover(&mut h.conn).unwrap();
    assert_eq!((r.finished, r.rolled_back, r.failed), (0, 2, 0));
    h.assert_consistent();
    assert_eq!(h.apply().done, 2, "the apply can simply be run again");
    h.assert_consistent();
}

#[test]
fn recovery_finishes_a_move_that_happened_but_was_not_recorded() {
    let mut h = Home::new();
    let a = h.add(RootKind::Inbox, &["a.jpg"], DecisionState::Keep, None);
    h.add(RootKind::Inbox, &["b.jpg"], DecisionState::Keep, None);
    let (roots, plan) = apply::plan_now(&h.conn).unwrap();
    let _ = apply::execute_with_hooks(
        &mut h.conn,
        &roots,
        &plan.ops,
        None,
        false,
        &mut interrupt_at(0, Stage::AfterMove),
    );

    let r = apply::recover(&mut h.conn).unwrap();
    assert_eq!((r.finished, r.rolled_back, r.failed), (1, 1, 0));
    assert_eq!(h.root_kind_of(a), ["library"]);
    h.assert_consistent();
}

#[test]
fn recovery_completes_an_interrupted_copy() {
    let mut h = Home::new();
    let a = h.add(RootKind::Inbox, &["a.jpg"], DecisionState::Keep, None);
    let (roots, plan) = apply::plan_now(&h.conn).unwrap();
    let _ = apply::execute_with_hooks(
        &mut h.conn,
        &roots,
        &plan.ops,
        None,
        true,
        &mut interrupt_at(0, Stage::AfterCopy),
    );
    assert_eq!(
        h.disk().values().map(Vec::len).sum::<usize>(),
        2,
        "copy and source both on disk"
    );

    let r = apply::recover(&mut h.conn).unwrap();
    assert_eq!(r.finished, 1);
    assert_eq!(h.root_kind_of(a), ["library"]);
    h.assert_consistent();
}

#[test]
fn recovery_marks_vanished_files_failed() {
    let mut h = Home::new();
    h.add(RootKind::Inbox, &["a.jpg"], DecisionState::Keep, None);
    let (roots, plan) = apply::plan_now(&h.conn).unwrap();
    let _ = apply::execute_with_hooks(
        &mut h.conn,
        &roots,
        &plan.ops,
        None,
        false,
        &mut interrupt_at(0, Stage::BeforeMove),
    );
    fs::remove_file(roots.abs(roots.id(RootKind::Inbox), "a.jpg")).unwrap();

    let r = apply::recover(&mut h.conn).unwrap();
    assert_eq!((r.finished, r.rolled_back, r.failed), (0, 0, 1));
    assert!(
        apply::recover(&mut h.conn).unwrap().is_empty(),
        "nothing left to recover"
    );
}

#[test]
fn undo_puts_everything_back_once() {
    use DecisionState::*;
    let mut h = Home::new();
    let keep = h.add(
        RootKind::Inbox,
        &["camera/IMG_1.jpg", "camera/IMG_1.dng"],
        Keep,
        Some(NOV_2_2026),
    );
    let reject = h.add(RootKind::Library, &["2020/old.jpg"], Reject, None);
    let before = (h.files_of(keep), h.files_of(reject));
    h.apply();

    let undo = apply::undo_last(&mut h.conn)
        .unwrap()
        .expect("something to undo");
    assert_eq!((undo.done, undo.failed.len()), (3, 0));
    assert_eq!((h.files_of(keep), h.files_of(reject)), before);
    h.assert_consistent();
    let library = h.roots.path(h.roots.id(RootKind::Library));
    assert!(
        !library.join("2026").exists(),
        "emptied date folders are removed"
    );
    assert!(library.join("2020").is_dir());

    assert!(
        apply::undo_last(&mut h.conn).unwrap().is_none(),
        "an apply is undone only once"
    );
}

/// Reject `asset` and apply.
fn reject(h: &mut Home, asset: AssetId) {
    h.conn
        .execute(
            "UPDATE decisions SET state = 'reject' WHERE asset_id = ?1",
            [asset.0],
        )
        .unwrap();
    assert_eq!(h.apply().failed.len(), 0);
}

fn trash_dir(h: &Home) -> PathBuf {
    h.roots.path(h.roots.id(RootKind::Trash)).to_owned()
}

#[test]
fn a_path_still_recorded_for_a_deleted_file_can_be_used_again() {
    let mut h = Home::new();
    let old = h.add(RootKind::Inbox, &["a.jpg"], DecisionState::Reject, None);
    h.apply();
    // The trash was emptied by hand; the index still has the file there.
    for entry in fs::read_dir(trash_dir(&h)).unwrap() {
        fs::remove_dir_all(entry.unwrap().path()).unwrap();
    }

    let new = h.add(RootKind::Inbox, &["a.jpg"], DecisionState::Reject, None);
    let report = h.apply();
    assert_eq!((report.done, report.failed.len()), (1, 0));
    assert_eq!(h.root_kind_of(new), ["trash"]);
    assert!(h.files_of(old).is_empty(), "the outdated row gave way");
    h.assert_consistent();
}

#[test]
fn removing_from_the_inbox_moves_only_the_chosen_photos_and_keeps_decisions() {
    use DecisionState::*;
    let mut h = Home::new();
    let pair = h.add(RootKind::Inbox, &["cam/1.jpg", "cam/1.dng"], Keep, None);
    let undecided = h.add(RootKind::Inbox, &["2.jpg"], Undecided, None);
    let pending = h.add(RootKind::Inbox, &["3.jpg"], Reject, None);
    let filed = h.add(RootKind::Library, &["2020/4.jpg"], Undecided, None);

    // Ids may repeat or be unknown; library photos are left out.
    let ids = [pair, undecided, undecided, filed, AssetId(999)];
    let (roots, plan) = apply::removal_plan(&h.conn, &ids).unwrap();
    assert_eq!(plan.reject_assets, 2);
    let report = apply::execute(&mut h.conn, &roots, &plan).unwrap();
    assert_eq!((report.done, report.failed.len()), (3, 0));
    assert_eq!(h.root_kind_of(pair), ["trash", "trash"]);
    assert_eq!(h.root_kind_of(undecided), ["trash"]);
    assert_eq!(h.root_kind_of(pending), ["inbox"], "not applied");
    assert_eq!(h.root_kind_of(filed), ["library"]);
    let state = |h: &Home, a| store::decision_state(&h.conn, a).unwrap().unwrap();
    assert_eq!((state(&h, pair), state(&h, undecided)), ("keep".into(), "undecided".into()));
    h.assert_consistent();
    // A removed keeper must not be applied from the trash.
    let (_, next) = apply::plan_now(&h.conn).unwrap();
    assert_eq!((next.keep_assets, next.reject_assets), (0, 1));

    assert_eq!(apply::undo_last(&mut h.conn).unwrap().unwrap().done, 3);
    assert_eq!(
        h.files_of(pair),
        [("inbox".into(), "cam/1.jpg".into()), ("inbox".into(), "cam/1.dng".into())]
    );
    h.assert_consistent();
}

#[test]
fn emptying_the_trash_deletes_only_what_kerpic_put_there() {
    let mut h = Home::new();
    let layout = Layout::new(&h.dir);
    let pair = h.add(RootKind::Inbox, &["cam/1.jpg", "cam/1.dng"], DecisionState::Reject, None);
    let edited = h.add(RootKind::Inbox, &["2.jpg"], DecisionState::Reject, None);
    let kept = h.add(RootKind::Inbox, &["3.jpg"], DecisionState::Keep, None);
    h.apply();
    let bytes = |paths: &[(String, String)]| -> u64 {
        paths.iter().map(|(k, p)| fs::metadata(h.dir.join(k).join(p)).unwrap().len()).sum()
    };
    let pair_bytes = bytes(&h.files_of(pair));
    let edited_path = h.dir.join("trash").join(&h.files_of(edited)[0].1);
    fs::write(&edited_path, "edited by the user since then").unwrap();
    let foreign = trash_dir(&h).join("notes.txt");
    fs::write(&foreign, "not from kerpic").unwrap();
    // Cached previews: one of a trashed photo, one of a kept photo.
    let hash_of = |h: &Home, a: AssetId| {
        let (kind, rel) = h.files_of(a)[0].clone();
        apply::hash_file(&h.dir.join(kind).join(rel)).unwrap()
    };
    let (gone_thumb, kept_thumb) =
        (layout.thumb_path(&hash_of(&h, pair)), layout.thumb_path(&hash_of(&h, kept)));
    for path in [&gone_thumb, &kept_thumb] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "jpeg").unwrap();
    }

    let contents = trash::contents(&h.conn).unwrap();
    assert_eq!((contents.photos, contents.files, contents.bytes), (1, 2, pair_bytes));

    let report = trash::empty(&mut h.conn, &layout).unwrap();
    assert_eq!((report.deleted, report.bytes), (2, pair_bytes));
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, fs::canonicalize(&edited_path).unwrap());
    assert!(edited_path.is_file() && foreign.is_file(), "left alone");
    assert!(h.files_of(pair).is_empty());
    assert_eq!(
        store::decision_state(&h.conn, pair).unwrap().as_deref(),
        Some("reject"),
        "the decision outlives the file"
    );
    assert!(!gone_thumb.exists() && kept_thumb.is_file());
    assert_eq!(h.root_kind_of(kept), ["library"]);

    let again = trash::empty(&mut h.conn, &layout).unwrap();
    assert_eq!((again.deleted, again.failed.len()), (0, 1));
}

#[test]
fn only_what_still_exists_can_be_undone_after_emptying_the_trash() {
    let mut h = Home::new();
    let layout = Layout::new(&h.dir);
    let first = h.add(RootKind::Inbox, &["1.jpg"], DecisionState::Keep, None);
    h.apply();
    let first_apply = apply::last_undoable(&h.conn).unwrap().unwrap();
    let second = h.add(RootKind::Inbox, &["2.jpg"], DecisionState::Undecided, None);
    reject(&mut h, second);
    assert_ne!(apply::last_undoable(&h.conn).unwrap().unwrap().id, first_apply.id);

    trash::empty(&mut h.conn, &layout).unwrap();
    assert_eq!(fs::read_dir(trash_dir(&h)).unwrap().count(), 0, "no empty folders stay");
    assert_eq!(apply::last_undoable(&h.conn).unwrap(), Some(first_apply));
    assert_eq!(apply::undo_last(&mut h.conn).unwrap().unwrap().done, 1);
    assert_eq!(h.root_kind_of(first), ["inbox"]);
    h.assert_consistent();
}

/// One generated asset: decision, where it starts, how many files, capture day.
#[derive(Debug, Clone)]
struct GenAsset {
    state: DecisionState,
    in_library: bool,
    files: usize,
    day: Option<i64>,
    name: u8,
}

fn gen_asset() -> impl Strategy<Value = GenAsset> {
    (
        prop_oneof![
            Just(DecisionState::Undecided),
            Just(DecisionState::Keep),
            Just(DecisionState::Reject)
        ],
        any::<bool>(),
        1usize..=3,
        prop::option::of(0i64..3),
        0u8..3,
    )
        .prop_map(|(state, in_library, files, day, name)| GenAsset {
            state,
            in_library,
            files,
            day,
            name,
        })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    /// Crash anywhere, recover, apply again: nothing is lost or duplicated, and every asset
    /// ends up where its decision says.
    #[test]
    fn crash_anywhere_then_recover(
        assets in prop::collection::vec(gen_asset(), 1..8),
        crash_op in 0usize..12,
        crash_stage in prop_oneof![Just(Stage::BeforeMove), Just(Stage::AfterCopy), Just(Stage::AfterMove)],
        force_copy in any::<bool>(),
    ) {
        let mut h = Home::new();
        let exts = ["jpg", "dng", "dng.xmp"];
        let ids: Vec<(AssetId, GenAsset)> = assets
            .iter()
            .enumerate()
            .map(|(i, a)| {
                // Unique source folders; shared names so destinations clash.
                let paths: Vec<String> = exts[..a.files].iter().map(|e| format!("a{i}/IMG_{}.{e}", a.name)).collect();
                let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
                let root = if a.in_library { RootKind::Library } else { RootKind::Inbox };
                (h.add(root, &refs, a.state, a.day.map(|d| NOV_2_2026 + d * DAY)), a.clone())
            })
            .collect();

        let (roots, plan) = apply::plan_now(&h.conn).unwrap();
        let _ = apply::execute_with_hooks(&mut h.conn, &roots, &plan.ops, None, force_copy, &mut interrupt_at(crash_op, crash_stage));
        apply::recover(&mut h.conn).unwrap();
        h.assert_consistent();

        h.apply();
        h.assert_consistent();
        for (asset, spec) in &ids {
            let expected = match (spec.state, spec.in_library) {
                (DecisionState::Keep, _) | (DecisionState::Undecided, true) => "library",
                (DecisionState::Reject, _) => "trash",
                (DecisionState::Undecided, false) => "inbox",
            };
            for kind in h.root_kind_of(*asset) {
                prop_assert_eq!(kind.as_str(), expected, "asset {:?} {:?}", asset, spec);
            }
        }
    }
}
