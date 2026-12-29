//! Apply: turn decisions into file moves, safely (ARCHITECTURE.md §7).
//!
//! - **Plan** (pure): keepers in `inbox/` → `library/YYYY/YYYY-MM-DD/`, rejects →
//!   `trash/<apply date>/<root>/<path>`. Never overwrites; clashes get a `-N` suffix.
//! - **Execute**: every op is journaled as `planned` before anything moves, then moved
//!   (rename, or copy → fsync → verify → delete across filesystems) and marked `done`
//!   together with the `files` row update.
//! - **Recover**: after a crash, `planned` ops are finished or rolled back by looking at
//!   the disk.
//! - **Undo**: the reverse moves of the last apply, journaled the same way.
//! - **Remove**: chosen inbox photos go to the trash without a decision (imported by
//!   mistake). It is an apply of its own, so recovery and undo cover it too.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate};
use rusqlite::{Connection, OptionalExtension, params};

use crate::model::{AssetId, ContentHash, DecisionState, FileId, RootId, RootKind};
use crate::store::{self, ApplyAsset, ApplyFile, now_ms};
use crate::{Error, Result};

/// The three roots of a kerpic home.
#[derive(Debug, Clone)]
pub struct Roots {
    by_id: HashMap<RootId, (RootKind, PathBuf)>,
    by_kind: HashMap<RootKind, RootId>,
}

impl Roots {
    pub fn load(conn: &Connection) -> Result<Self> {
        let mut roots = Roots {
            by_id: HashMap::new(),
            by_kind: HashMap::new(),
        };
        for root in store::roots(conn)? {
            roots.by_kind.insert(root.kind, root.id);
            roots.by_id.insert(root.id, (root.kind, root.path));
        }
        for &kind in RootKind::ALL {
            if !roots.by_kind.contains_key(&kind) {
                return Err(Error::Invalid(format!(
                    "no {kind} root registered; run `kerpic init`"
                )));
            }
        }
        Ok(roots)
    }

    pub fn id(&self, kind: RootKind) -> RootId {
        self.by_kind[&kind]
    }

    pub fn kind(&self, root: RootId) -> RootKind {
        self.by_id[&root].0
    }

    pub fn path(&self, root: RootId) -> &Path {
        &self.by_id[&root].1
    }

    pub fn abs(&self, root: RootId, rel_path: &str) -> PathBuf {
        self.path(root).join(rel_path)
    }
}

/// One file move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedOp {
    pub asset: AssetId,
    pub file: FileId,
    pub hash: ContentHash,
    pub size: u64,
    pub src_root: RootId,
    pub src_rel: String,
    pub dst_root: RootId,
    pub dst_rel: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub ops: Vec<PlannedOp>,
    pub keep_assets: usize,
    pub keep_bytes: u64,
    pub reject_assets: usize,
    pub reject_bytes: u64,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
}

/// Plan the moves for `assets`. `exists(root, rel_path)` tells whether a destination is
/// already taken on disk; `today` names the trash folder.
pub fn plan(
    assets: &[ApplyAsset],
    roots: &Roots,
    today: NaiveDate,
    exists: impl Fn(RootId, &str) -> bool,
) -> Plan {
    let mut plan = Plan::default();
    let mut taken: HashSet<(RootId, String)> = HashSet::new();
    let library = roots.id(RootKind::Library);
    let trash = roots.id(RootKind::Trash);

    for asset in assets {
        let (dst_root, moving, base_dsts): (RootId, Vec<&ApplyFile>, Vec<String>) =
            match asset.state {
                DecisionState::Undecided => continue,
                DecisionState::Keep => {
                    let moving: Vec<&ApplyFile> = asset
                        .files
                        .iter()
                        .filter(|f| f.root_kind == RootKind::Inbox)
                        .collect();
                    let folder = keep_folder(asset.taken_at_ms, asset.tz_offset_min);
                    let dsts = moving
                        .iter()
                        .map(|f| format!("{folder}/{}", file_name(&f.rel_path)))
                        .collect();
                    (library, moving, dsts)
                }
                DecisionState::Reject => {
                    let moving: Vec<&ApplyFile> = asset
                        .files
                        .iter()
                        .filter(|f| f.root_kind != RootKind::Trash)
                        .collect();
                    let dsts = moving
                        .iter()
                        .map(|f| format!("{today}/{}/{}", f.root_kind, f.rel_path))
                        .collect();
                    (trash, moving, dsts)
                }
            };
        if moving.is_empty() {
            continue;
        }

        // The same suffix for every file of the asset, so pairs keep matching names.
        let free = |n: usize| {
            base_dsts.iter().all(|d| {
                let candidate = with_suffix(d, n);
                !taken.contains(&(dst_root, candidate.clone())) && !exists(dst_root, &candidate)
            })
        };
        let n = (0..)
            .find(|&n| free(n))
            .expect("some suffix is always free");

        for (file, base) in moving.iter().zip(&base_dsts) {
            let dst_rel = with_suffix(base, n);
            taken.insert((dst_root, dst_rel.clone()));
            plan.ops.push(PlannedOp {
                asset: asset.asset,
                file: file.file,
                hash: file.hash,
                size: file.size,
                src_root: file.root,
                src_rel: file.rel_path.clone(),
                dst_root,
                dst_rel,
            });
        }
        let bytes: u64 = moving.iter().map(|f| f.size).sum();
        if dst_root == library {
            plan.keep_assets += 1;
            plan.keep_bytes += bytes;
        } else {
            plan.reject_assets += 1;
            plan.reject_bytes += bytes;
        }
    }
    plan
}

/// Plan against the current database and disk.
pub fn plan_now(conn: &Connection) -> Result<(Roots, Plan)> {
    let roots = Roots::load(conn)?;
    let assets = store::apply_candidates(conn)?;
    let today = Local::now().date_naive();
    let plan = plan(&assets, &roots, today, |root, rel| {
        roots.abs(root, rel).symlink_metadata().is_ok()
    });
    Ok((roots, plan))
}

/// Plan moving `assets` from the inbox to the trash, whatever their decisions (which stay
/// as they are, so undo restores everything). Assets that aren't entirely in the inbox are
/// left out: photos in the library go through a reject.
pub fn removal_plan(conn: &Connection, assets: &[AssetId]) -> Result<(Roots, Plan)> {
    let roots = Roots::load(conn)?;
    let mut removed = Vec::new();
    for &id in &assets.iter().copied().collect::<BTreeSet<_>>() {
        if let Some(mut asset) = store::apply_asset(conn, id)?
            && asset.files.iter().all(|f| f.root_kind == RootKind::Inbox)
        {
            asset.state = DecisionState::Reject; // same moves as a reject
            removed.push(asset);
        }
    }
    let plan = plan(&removed, &roots, Local::now().date_naive(), |root, rel| {
        roots.abs(root, rel).symlink_metadata().is_ok()
    });
    Ok((roots, plan))
}

/// `YYYY/YYYY-MM-DD` of the capture date as wall-clock time, or `undated`.
fn keep_folder(taken_at_ms: Option<i64>, tz_offset_min: Option<i32>) -> String {
    taken_at_ms
        .map(|ms| ms + i64::from(tz_offset_min.unwrap_or(0)) * 60_000)
        .and_then(DateTime::from_timestamp_millis)
        .map_or_else(
            || "undated".to_owned(),
            |t| t.format("%Y/%Y-%m-%d").to_string(),
        )
}

fn file_name(rel_path: &str) -> &str {
    rel_path.rsplit_once('/').map_or(rel_path, |(_, name)| name)
}

/// The no-overwrite name rule, also used by uploads: `dir/IMG_1.DNG.xmp` with n = 2 →
/// `dir/IMG_1-2.DNG.xmp`; n = 0 leaves it unchanged.
pub fn with_suffix(rel_path: &str, n: usize) -> String {
    if n == 0 {
        return rel_path.to_owned();
    }
    let (dir, name) = match rel_path.rsplit_once('/') {
        Some((dir, name)) => (format!("{dir}/"), name),
        None => (String::new(), rel_path),
    };
    match name.find('.') {
        Some(i) if i > 0 => format!("{dir}{}-{n}{}", &name[..i], &name[i..]),
        _ => format!("{dir}{name}-{n}"),
    }
}

/// Points at which tests can simulate a crash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Journaled, nothing moved yet.
    BeforeMove,
    /// Cross-filesystem only: the copy is in place, the source not yet deleted.
    AfterCopy,
    /// Moved on disk, journal and `files` not yet updated.
    AfterMove,
}

#[derive(Debug, Default)]
pub struct ApplyReport {
    pub apply_id: i64,
    pub done: usize,
    /// (source path, error) for ops that failed; the rest of the apply continued.
    pub failed: Vec<(PathBuf, String)>,
}

/// Run a plan.
pub fn execute(conn: &mut Connection, roots: &Roots, plan: &Plan) -> Result<ApplyReport> {
    execute_with_hooks(conn, roots, &plan.ops, None, false, &mut |_, _| Ok(()))
}

/// [`execute`] with knobs for tests: `undoes` records an undo run, `force_copy` takes the
/// cross-filesystem path, and `hook` may return [`Error::Interrupted`] to simulate a crash
/// (execution stops immediately, leaving disk and journal as they are).
#[doc(hidden)]
pub fn execute_with_hooks(
    conn: &mut Connection,
    roots: &Roots,
    ops: &[PlannedOp],
    undoes: Option<i64>,
    force_copy: bool,
    hook: &mut dyn FnMut(usize, Stage) -> Result<()>,
) -> Result<ApplyReport> {
    // 1. Journal everything before touching the disk.
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO applies (undoes, created_at) VALUES (?1, ?2)",
        params![undoes, now_ms()],
    )?;
    let apply_id = tx.last_insert_rowid();
    let mut journaled = Vec::with_capacity(ops.len());
    for op in ops {
        let src = roots.abs(op.src_root, &op.src_rel);
        let dst = roots.abs(op.dst_root, &op.dst_rel);
        let kind = if !force_copy && same_filesystem(&src, roots.path(op.dst_root)) {
            MoveKind::Rename
        } else {
            MoveKind::Copy
        };
        tx.execute(
            "INSERT INTO ops (apply_id, file_id, kind, src, dst, content_hash, planned_at,
                              src_root_id, src_rel_path, dst_root_id, dst_rel_path)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                apply_id,
                op.file.0,
                kind.as_str(),
                src.to_string_lossy(),
                dst.to_string_lossy(),
                &op.hash[..],
                now_ms(),
                op.src_root.0,
                op.src_rel,
                op.dst_root.0,
                op.dst_rel
            ],
        )?;
        journaled.push((tx.last_insert_rowid(), kind, src, dst));
    }
    tx.commit()?;

    // 2. Move, one op at a time.
    let mut report = ApplyReport {
        apply_id,
        ..ApplyReport::default()
    };
    for (i, (op, (op_id, kind, src, dst))) in ops.iter().zip(&journaled).enumerate() {
        hook(i, Stage::BeforeMove)?;
        match move_file(src, dst, *kind, &op.hash, &mut |stage| hook(i, stage)) {
            Ok(()) => {
                hook(i, Stage::AfterMove)?;
                finish_op(conn, *op_id, op.file, op.dst_root, &op.dst_rel)?;
                prune_empty_dirs(src, roots);
                report.done += 1;
            }
            Err(MoveError::Interrupted) => return Err(Error::Interrupted),
            Err(MoveError::Failed(message)) => {
                conn.execute(
                    "UPDATE ops SET status = 'failed', error = ?2 WHERE id = ?1",
                    params![op_id, message],
                )?;
                report.failed.push((src.clone(), message));
            }
        }
    }
    conn.execute(
        "UPDATE applies SET finished_at = ?2 WHERE id = ?1",
        params![apply_id, now_ms()],
    )?;
    Ok(report)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MoveKind {
    Rename,
    Copy,
}

impl MoveKind {
    fn as_str(self) -> &'static str {
        match self {
            MoveKind::Rename => "rename",
            MoveKind::Copy => "copy_verify_delete",
        }
    }
}

enum MoveError {
    Interrupted,
    Failed(String),
}

impl From<io::Error> for MoveError {
    fn from(e: io::Error) -> Self {
        MoveError::Failed(e.to_string())
    }
}

fn move_file(
    src: &Path,
    dst: &Path,
    kind: MoveKind,
    hash: &ContentHash,
    hook: &mut dyn FnMut(Stage) -> Result<()>,
) -> Result<(), MoveError> {
    if dst.symlink_metadata().is_ok() {
        return Err(MoveError::Failed(format!(
            "{} already exists; not overwriting",
            dst.display()
        )));
    }
    if !src.is_file() {
        return Err(MoveError::Failed(
            "source file is missing; rescan first".into(),
        ));
    }
    fs::create_dir_all(dst.parent().expect("destinations are inside a root"))?;

    match kind {
        MoveKind::Rename => fs::rename(src, dst)?,
        MoveKind::Copy => {
            let tmp = tmp_path(dst);
            fs::copy(src, &tmp)?;
            File::open(&tmp)?.sync_all()?;
            if hash_file(&tmp)? != *hash {
                let _ = fs::remove_file(&tmp);
                return Err(MoveError::Failed(
                    "file changed since the last scan; rescan first".into(),
                ));
            }
            fs::rename(&tmp, dst)?;
            hook(Stage::AfterCopy).map_err(|_| MoveError::Interrupted)?;
            fs::remove_file(src)?;
        }
    }
    Ok(())
}

fn finish_op(
    conn: &mut Connection,
    op_id: i64,
    file: FileId,
    dst_root: RootId,
    dst_rel: &str,
) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE ops SET status = 'done', done_at = ?2 WHERE id = ?1",
        params![op_id, now_ms()],
    )?;
    store::relocate_file(&tx, file, dst_root, dst_rel)?;
    tx.commit()?;
    Ok(())
}

/// Remove folders emptied by a move, inside `library/` and `trash/` only (the inbox's
/// folder structure is the user's).
pub(crate) fn prune_empty_dirs(moved_from: &Path, roots: &Roots) {
    for kind in [RootKind::Library, RootKind::Trash] {
        let root = roots.path(roots.id(kind));
        if !moved_from.starts_with(root) {
            continue;
        }
        let mut dir = moved_from.parent();
        while let Some(d) = dir {
            if d == root || fs::remove_dir(d).is_err() {
                break; // not empty (or the root itself)
            }
            dir = d.parent();
        }
    }
}

fn tmp_path(dst: &Path) -> PathBuf {
    let mut name = dst.file_name().unwrap_or_default().to_os_string();
    name.push(".kerpic-tmp");
    dst.with_file_name(name)
}

#[cfg(unix)]
fn same_filesystem(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev(),
        _ => true,
    }
}

#[cfg(not(unix))]
fn same_filesystem(_: &Path, _: &Path) -> bool {
    true
}

pub fn hash_file(path: &Path) -> io::Result<ContentHash> {
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(File::open(path)?)?;
    Ok(*hasher.finalize().as_bytes())
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryReport {
    /// Ops that had happened on disk and are now recorded as done.
    pub finished: usize,
    /// Ops that never happened; their apply can simply be run again.
    pub rolled_back: usize,
    /// Ops whose files are in an unexpected state (left alone, marked failed).
    pub failed: usize,
}

impl RecoveryReport {
    pub fn is_empty(&self) -> bool {
        *self == RecoveryReport::default()
    }
}

/// An op still `planned` in the journal.
struct PendingOp {
    id: i64,
    file: Option<i64>,
    src_root: RootId,
    src_rel: String,
    dst_root: RootId,
    dst_rel: String,
    hash: Vec<u8>,
}

/// Settle every op left `planned` by an interrupted apply. Safe to call at any time.
pub fn recover(conn: &mut Connection) -> Result<RecoveryReport> {
    let mut report = RecoveryReport::default();
    let pending: Vec<PendingOp> = {
        let mut stmt = conn.prepare(
            "SELECT id, file_id, src_root_id, src_rel_path, dst_root_id, dst_rel_path, content_hash
             FROM ops WHERE status = 'planned' ORDER BY id",
        )?;
        stmt.query_map([], |r| {
            Ok(PendingOp {
                id: r.get(0)?,
                file: r.get(1)?,
                src_root: RootId(r.get(2)?),
                src_rel: r.get(3)?,
                dst_root: RootId(r.get(4)?),
                dst_rel: r.get(5)?,
                hash: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    if pending.is_empty() {
        return Ok(report);
    }
    let roots = Roots::load(conn)?;

    for PendingOp {
        id: op_id,
        file: file_id,
        src_root,
        src_rel,
        dst_root,
        dst_rel,
        hash,
    } in pending
    {
        let src = roots.abs(src_root, &src_rel);
        let dst = roots.abs(dst_root, &dst_rel);
        let _ = fs::remove_file(tmp_path(&dst)); // a copy that never completed
        let dst_ok = || hash_file(&dst).is_ok_and(|h| h[..] == hash[..]);

        let outcome = match (src.is_file(), dst.is_file()) {
            (false, true) if dst_ok() => Ok(()),
            (true, true) if dst_ok() => fs::remove_file(&src).map_err(|e| e.to_string()),
            (true, false) => {
                conn.execute(
                    "UPDATE ops SET status = 'rolled_back' WHERE id = ?1",
                    [op_id],
                )?;
                report.rolled_back += 1;
                continue;
            }
            (_, true) => Err("destination exists with different content".into()),
            (false, false) => Err("file vanished".into()),
        };
        match (outcome, file_id) {
            (Ok(()), Some(file)) => {
                finish_op(conn, op_id, FileId(file), dst_root, &dst_rel)?;
                report.finished += 1;
            }
            (Ok(()), None) => {
                conn.execute(
                    "UPDATE ops SET status = 'done', done_at = ?2 WHERE id = ?1",
                    params![op_id, now_ms()],
                )?;
                report.finished += 1;
            }
            (Err(message), _) => {
                conn.execute(
                    "UPDATE ops SET status = 'failed', error = ?2 WHERE id = ?1",
                    params![op_id, message],
                )?;
                report.failed += 1;
            }
        }
    }
    conn.execute(
        "UPDATE applies SET finished_at = ?1
         WHERE finished_at IS NULL
           AND NOT EXISTS (SELECT 1 FROM ops WHERE ops.apply_id = applies.id AND ops.status = 'planned')",
        [now_ms()],
    )?;
    Ok(report)
}

/// An apply that can be undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Undoable {
    pub id: i64,
    /// Files that would go back.
    pub files: i64,
}

/// The most recent finished apply that has not been undone and still has files where it
/// put them (none are left once the trash it filled is emptied).
pub fn last_undoable(conn: &Connection) -> Result<Option<Undoable>> {
    Ok(conn
        .query_row(
            "SELECT id, files FROM (
                 SELECT a.id AS id,
                        (SELECT COUNT(*) FROM ops o
                         JOIN files f ON f.id = o.file_id AND f.root_id = o.dst_root_id
                                     AND f.rel_path = o.dst_rel_path AND f.state = 'present'
                         WHERE o.apply_id = a.id AND o.status = 'done') AS files
                 FROM applies a
                 WHERE a.undoes IS NULL AND a.finished_at IS NOT NULL
                   AND NOT EXISTS (SELECT 1 FROM applies u WHERE u.undoes = a.id))
             WHERE files > 0
             ORDER BY id DESC LIMIT 1",
            [],
            |r| {
                Ok(Undoable {
                    id: r.get(0)?,
                    files: r.get(1)?,
                })
            },
        )
        .optional()?)
}

/// The reverse moves of apply `apply_id`, for files still where that apply put them.
pub fn undo_plan(conn: &Connection, apply_id: i64) -> Result<Vec<PlannedOp>> {
    let mut stmt = conn.prepare(
        "SELECT f.asset_id, f.id, f.size, f.content_hash, o.src_root_id, o.src_rel_path, o.dst_root_id, o.dst_rel_path
         FROM ops o
         JOIN files f ON f.id = o.file_id
                     AND f.root_id = o.dst_root_id AND f.rel_path = o.dst_rel_path AND f.state = 'present'
         WHERE o.apply_id = ?1 AND o.status = 'done'
         ORDER BY o.id DESC",
    )?;
    let rows = stmt.query_map([apply_id], |r| {
        let hash: Vec<u8> = r.get(3)?;
        Ok(PlannedOp {
            asset: AssetId(r.get(0)?),
            file: FileId(r.get(1)?),
            size: r.get::<_, i64>(2)? as u64,
            hash: hash.try_into().unwrap_or([0; 32]),
            // Reverse direction: from where the apply put it, back to where it was.
            src_root: RootId(r.get(6)?),
            src_rel: r.get(7)?,
            dst_root: RootId(r.get(4)?),
            dst_rel: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Undo the most recent apply. `None` if there is nothing to undo.
pub fn undo_last(conn: &mut Connection) -> Result<Option<ApplyReport>> {
    let Some(Undoable { id: apply_id, .. }) = last_undoable(conn)? else {
        return Ok(None);
    };
    let roots = Roots::load(conn)?;
    let ops = undo_plan(conn, apply_id)?;
    execute_with_hooks(
        conn,
        &roots,
        &ops,
        Some(apply_id),
        false,
        &mut |_, _| Ok(()),
    )
    .map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn roots() -> (Connection, Roots) {
        let conn = db::open_in_memory().unwrap();
        conn.execute(
            "INSERT INTO roots (id, kind, path) VALUES (1, 'inbox', '/h/inbox'), (2, 'library', '/h/library'), (3, 'trash', '/h/trash')",
            [],
        )
        .unwrap();
        let roots = Roots::load(&conn).unwrap();
        (conn, roots)
    }

    fn file(id: i64, root: i64, kind: RootKind, rel: &str) -> ApplyFile {
        ApplyFile {
            file: FileId(id),
            root: RootId(root),
            root_kind: kind,
            rel_path: rel.into(),
            size: 10,
            hash: [id as u8; 32],
        }
    }

    fn asset(
        id: i64,
        state: DecisionState,
        taken: Option<i64>,
        files: Vec<ApplyFile>,
    ) -> ApplyAsset {
        ApplyAsset {
            asset: AssetId(id),
            state,
            taken_at_ms: taken,
            tz_offset_min: None,
            files,
        }
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 21).unwrap()
    }

    fn dsts(plan: &Plan) -> Vec<(i64, &str)> {
        plan.ops
            .iter()
            .map(|o| (o.dst_root.0, o.dst_rel.as_str()))
            .collect()
    }

    // 2026-11-02 23:30 UTC
    const LATE_EVENING_UTC: i64 = 1_793_662_200_000;

    #[test]
    fn keepers_are_filed_by_date_and_rejects_go_to_trash() {
        use DecisionState::*;
        use RootKind::*;
        let (_c, roots) = roots();
        let assets = [
            asset(
                1,
                Keep,
                Some(LATE_EVENING_UTC),
                vec![
                    file(1, 1, Inbox, "camera/IMG_1.jpg"),
                    file(2, 1, Inbox, "camera/IMG_1.dng"),
                ],
            ),
            asset(2, Keep, None, vec![file(3, 1, Inbox, "x.png")]),
            asset(3, Keep, Some(0), vec![file(4, 2, Library, "2020/old.jpg")]),
            asset(4, Reject, None, vec![file(5, 1, Inbox, "a/b.jpg")]),
            asset(5, Reject, None, vec![file(6, 2, Library, "2020/bad.jpg")]),
            asset(6, Undecided, None, vec![file(7, 1, Inbox, "later.jpg")]),
        ];
        let plan = plan(&assets, &roots, today(), |_, _| false);
        assert_eq!(
            dsts(&plan),
            [
                (2, "2026/2026-11-02/IMG_1.jpg"),
                (2, "2026/2026-11-02/IMG_1.dng"),
                (2, "undated/x.png"),
                (3, "2026-11-21/inbox/a/b.jpg"),
                (3, "2026-11-21/library/2020/bad.jpg"),
            ]
        );
        assert_eq!(
            (
                plan.keep_assets,
                plan.keep_bytes,
                plan.reject_assets,
                plan.reject_bytes
            ),
            (2, 30, 2, 20)
        );
    }

    #[test]
    fn capture_offset_decides_the_day() {
        let (_c, roots) = roots();
        let mut a = asset(
            1,
            DecisionState::Keep,
            Some(LATE_EVENING_UTC),
            vec![file(1, 1, RootKind::Inbox, "a.jpg")],
        );
        a.tz_offset_min = Some(60); // 00:30 the next day where it was taken
        let plan = plan(&[a], &roots, today(), |_, _| false);
        assert_eq!(plan.ops[0].dst_rel, "2026/2026-11-03/a.jpg");
    }

    #[test]
    fn clashes_get_the_same_suffix_for_the_whole_asset() {
        use RootKind::*;
        let (_c, roots) = roots();
        let keep = |id, files| asset(id, DecisionState::Keep, None, files);
        let assets = [
            keep(
                1,
                vec![
                    file(1, 1, Inbox, "IMG_1.jpg"),
                    file(2, 1, Inbox, "IMG_1.DNG.xmp"),
                ],
            ),
            keep(
                2,
                vec![
                    file(3, 1, Inbox, "other/IMG_1.jpg"),
                    file(4, 1, Inbox, "other/IMG_1.DNG.xmp"),
                ],
            ),
        ];
        // `undated/IMG_1-1.jpg` is already on disk, so the second asset needs `-2`.
        let on_disk = |_: RootId, rel: &str| rel == "undated/IMG_1-1.jpg";
        let plan = plan(&assets, &roots, today(), on_disk);
        assert_eq!(
            dsts(&plan),
            [
                (2, "undated/IMG_1.jpg"),
                (2, "undated/IMG_1.DNG.xmp"),
                (2, "undated/IMG_1-2.jpg"),
                (2, "undated/IMG_1-2.DNG.xmp"),
            ]
        );
    }

    #[test]
    fn suffix_rules() {
        assert_eq!(with_suffix("a/IMG_1.MP.jpg", 3), "a/IMG_1-3.MP.jpg");
        assert_eq!(with_suffix("noext", 1), "noext-1");
        assert_eq!(with_suffix(".hidden", 1), ".hidden-1");
        assert_eq!(with_suffix("x.jpg", 0), "x.jpg");
    }
}
