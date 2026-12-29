//! SQL used by the scan and grouping. Every function takes a `&Connection`, so it works the same inside
//! a transaction (`Transaction` derefs to `Connection`).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Params, Row, Statement, params};

use crate::Result;
use crate::model::{
    AssetId, ContentHash, FileId, FileRole, FileState, GroupKind, RootId, RootKind, TimeSource,
};
use crate::scan::KnownFile;

/// An indexed folder.
#[derive(Debug, Clone)]
pub struct Root {
    pub id: RootId,
    pub kind: RootKind,
    pub path: PathBuf,
}

pub fn roots(conn: &Connection) -> Result<Vec<Root>> {
    let mut stmt = conn.prepare("SELECT id, kind, path FROM roots ORDER BY id")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    rows.map(|row| {
        let (id, kind, path) = row?;
        Ok(Root {
            id: RootId(id),
            kind: kind.parse()?,
            path: path.into(),
        })
    })
    .collect()
}

/// All files ever indexed (present and missing).
pub fn known_files(conn: &Connection) -> Result<Vec<KnownFile>> {
    let mut stmt = conn.prepare(
        "SELECT id, asset_id, root_id, rel_path, size, mtime_ns, content_hash, role, state FROM files",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            KnownFile {
                id: FileId(r.get(0)?),
                asset: AssetId(r.get(1)?),
                root: RootId(r.get(2)?),
                rel_path: r.get(3)?,
                size: r.get::<_, i64>(4)? as u64,
                mtime_ns: r.get(5)?,
                hash: hash_column(r, 6)?,
                role: FileRole::Primary,
                state: FileState::Present,
            },
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
        ))
    })?;
    rows.map(|row| {
        let (mut file, role, state) = row?;
        file.role = role.parse()?;
        file.state = state.parse()?;
        Ok(file)
    })
    .collect()
}

/// Create an asset (pending indexing) and its `undecided` decision row.
pub fn insert_asset(conn: &Connection) -> Result<AssetId> {
    let now = now_ms();
    conn.execute("INSERT INTO assets (created_at) VALUES (?1)", [now])?;
    let id = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO decisions (asset_id, updated_at) VALUES (?1, ?2)",
        [id, now],
    )?;
    Ok(AssetId(id))
}

/// A file row to insert.
#[derive(Debug, Clone)]
pub struct NewFile<'a> {
    pub asset: AssetId,
    pub root: RootId,
    pub rel_path: &'a str,
    pub size: u64,
    pub mtime_ns: i64,
    pub hash: &'a ContentHash,
    /// `kerpic_media::Format::as_str()`.
    pub format: &'a str,
    pub role: FileRole,
}

pub fn insert_file(conn: &Connection, f: &NewFile<'_>) -> Result<FileId> {
    conn.execute(
        "INSERT INTO files (asset_id, root_id, rel_path, size, mtime_ns, content_hash, format, role)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![f.asset.0, f.root.0, f.rel_path, f.size as i64, f.mtime_ns, &f.hash[..], f.format, f.role.as_str()],
    )?;
    Ok(FileId(conn.last_insert_rowid()))
}

/// The file is now at a new place (same content).
pub fn move_file(
    conn: &Connection,
    id: FileId,
    root: RootId,
    rel_path: &str,
    size: u64,
    mtime_ns: i64,
) -> Result<()> {
    conn.execute(
        "UPDATE files SET root_id = ?2, rel_path = ?3, size = ?4, mtime_ns = ?5, state = 'present' WHERE id = ?1",
        params![id.0, root.0, rel_path, size as i64, mtime_ns],
    )?;
    Ok(())
}

/// The file at the same path has new content. Its asset is queued for re-indexing.
pub fn update_file_content(
    conn: &Connection,
    id: FileId,
    size: u64,
    mtime_ns: i64,
    hash: &ContentHash,
) -> Result<()> {
    conn.execute(
        "UPDATE files SET size = ?2, mtime_ns = ?3, content_hash = ?4, state = 'present', error = NULL WHERE id = ?1",
        params![id.0, size as i64, mtime_ns, &hash[..]],
    )?;
    conn.execute(
        "UPDATE assets SET indexed_at = NULL, phash = NULL, blur_score = NULL
         WHERE id = (SELECT asset_id FROM files WHERE id = ?1)",
        [id.0],
    )?;
    Ok(())
}

pub fn set_file_role(conn: &Connection, id: FileId, role: FileRole) -> Result<()> {
    conn.execute(
        "UPDATE files SET role = ?2 WHERE id = ?1",
        params![id.0, role.as_str()],
    )?;
    Ok(())
}

pub fn set_file_state(conn: &Connection, id: FileId, state: FileState) -> Result<()> {
    conn.execute(
        "UPDATE files SET state = ?2 WHERE id = ?1",
        params![id.0, state.as_str()],
    )?;
    Ok(())
}

pub fn set_file_error(conn: &Connection, id: FileId, error: Option<&str>) -> Result<()> {
    conn.execute(
        "UPDATE files SET error = ?2 WHERE id = ?1",
        params![id.0, error],
    )?;
    Ok(())
}

/// Queue an asset for metadata + preview (re)generation.
pub fn mark_asset_pending(conn: &Connection, id: AssetId) -> Result<()> {
    conn.execute(
        "UPDATE assets SET indexed_at = NULL, phash = NULL, blur_score = NULL WHERE id = ?1",
        [id.0],
    )?;
    Ok(())
}

/// The present primary file of an asset, with everything needed to process it.
#[derive(Debug, Clone)]
pub struct PrimaryFile {
    pub asset: AssetId,
    pub file: FileId,
    /// Absolute path (root path + relative path).
    pub path: PathBuf,
    pub mtime_ns: i64,
    pub hash: ContentHash,
    /// Last processing error, if any.
    pub error: Option<String>,
}

const PRIMARY_SELECT: &str =
    "SELECT a.id, f.id, r.path, f.rel_path, f.mtime_ns, f.content_hash, f.error
     FROM assets a
     JOIN files f ON f.asset_id = a.id AND f.role = 'primary' AND f.state = 'present'
     JOIN roots r ON r.id = f.root_id";

fn primary_row(r: &Row<'_>) -> rusqlite::Result<PrimaryFile> {
    let root: String = r.get(2)?;
    let rel: String = r.get(3)?;
    Ok(PrimaryFile {
        asset: AssetId(r.get(0)?),
        file: FileId(r.get(1)?),
        path: PathBuf::from(root).join(rel),
        mtime_ns: r.get(4)?,
        hash: hash_column(r, 5)?,
        error: r.get(6)?,
    })
}

/// Assets still waiting for metadata and previews.
pub fn pending_assets(conn: &Connection) -> Result<Vec<PrimaryFile>> {
    let sql = format!("{PRIMARY_SELECT} WHERE a.indexed_at IS NULL ORDER BY a.id");
    let mut stmt = conn.prepare(&sql)?;
    Ok(stmt
        .query_map([], primary_row)?
        .collect::<rusqlite::Result<_>>()?)
}

/// Indexed assets whose analysis (phash, sharpness) is missing, e.g. scanned before it
/// existed. Files that failed to render are skipped.
pub fn missing_analysis(conn: &Connection) -> Result<Vec<PrimaryFile>> {
    let sql = format!(
        "{PRIMARY_SELECT} WHERE a.phash IS NULL AND a.indexed_at IS NOT NULL AND f.error IS NULL ORDER BY a.id"
    );
    let mut stmt = conn.prepare(&sql)?;
    Ok(stmt
        .query_map([], primary_row)?
        .collect::<rusqlite::Result<_>>()?)
}

/// Every asset's present primary file (used to find missing cache files).
pub fn present_primaries(conn: &Connection) -> Result<Vec<PrimaryFile>> {
    let sql = format!("{PRIMARY_SELECT} ORDER BY a.id");
    let mut stmt = conn.prepare(&sql)?;
    Ok(stmt
        .query_map([], primary_row)?
        .collect::<rusqlite::Result<_>>()?)
}

/// Metadata stored on an asset, in plain types.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AssetMeta {
    /// See ARCHITECTURE.md §5 for the convention.
    pub taken_at_ms: Option<i64>,
    pub tz_offset_min: Option<i32>,
    pub taken_at_source: Option<TimeSource>,
    /// Display dimensions (orientation applied).
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub camera: Option<String>,
    pub gps: Option<(f64, f64)>,
    pub duration_ms: Option<u64>,
    pub motion_photo: bool,
    pub ultra_hdr: bool,
    /// Perceptual hash of the preview. `None` keeps what is stored.
    pub phash: Option<u64>,
    /// Sharpness of the preview (`assets.blur_score`). `None` keeps what is stored.
    pub sharpness: Option<f32>,
}

/// Store metadata and mark the asset as indexed.
pub fn update_asset_metadata(conn: &Connection, id: AssetId, m: &AssetMeta) -> Result<()> {
    conn.execute(
        "UPDATE assets SET taken_at = ?2, tz_offset_min = ?3, taken_at_source = ?4, width = ?5,
             height = ?6, camera = ?7, lat = ?8, lon = ?9, duration_ms = ?10, motion_photo = ?11,
             ultra_hdr = ?12, indexed_at = ?13,
             phash = COALESCE(?14, phash), blur_score = COALESCE(?15, blur_score)
         WHERE id = ?1",
        params![
            id.0,
            m.taken_at_ms,
            m.tz_offset_min,
            m.taken_at_source.map(TimeSource::as_str),
            m.width,
            m.height,
            m.camera,
            m.gps.map(|g| g.0),
            m.gps.map(|g| g.1),
            m.duration_ms.map(|d| d as i64),
            m.motion_photo,
            m.ultra_hdr,
            now_ms(),
            m.phash.map(|h| h as i64),
            m.sharpness,
        ],
    )?;
    Ok(())
}

/// Store the perceptual hash and sharpness of an asset (backfill).
pub fn set_analysis(conn: &Connection, id: AssetId, phash: u64, sharpness: f32) -> Result<()> {
    conn.execute(
        "UPDATE assets SET phash = ?2, blur_score = ?3 WHERE id = ?1",
        params![id.0, phash as i64, sharpness],
    )?;
    Ok(())
}

/// Look up an asset's decision state (used by tests and later by the API).
pub fn decision_state(conn: &Connection, id: AssetId) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT state FROM decisions WHERE asset_id = ?1",
            [id.0],
            |r| r.get(0),
        )
        .optional()?)
}

/// Point a file row at a new location (after Apply moved it).
///
/// The file is really there now, so another row claiming that path is out of date: its
/// file was deleted (emptied trash, or by hand). That row is dropped, since a path can
/// be recorded only once.
pub fn relocate_file(conn: &Connection, id: FileId, root: RootId, rel_path: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM files WHERE root_id = ?2 AND rel_path = ?3 AND id != ?1",
        params![id.0, root.0, rel_path],
    )?;
    conn.execute(
        "UPDATE files SET root_id = ?2, rel_path = ?3 WHERE id = ?1",
        params![id.0, root.0, rel_path],
    )?;
    Ok(())
}

/// A present file of an asset that has a decision, as input to Apply planning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyFile {
    pub file: FileId,
    pub root: RootId,
    pub root_kind: RootKind,
    pub rel_path: String,
    pub size: u64,
    pub hash: ContentHash,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyAsset {
    pub asset: AssetId,
    pub state: crate::model::DecisionState,
    pub taken_at_ms: Option<i64>,
    pub tz_offset_min: Option<i32>,
    pub files: Vec<ApplyFile>,
}

const APPLY_SELECT: &str =
    "SELECT a.id, d.state, a.taken_at, a.tz_offset_min, f.id, f.root_id, r.kind, f.rel_path, f.size, f.content_hash
     FROM assets a
     JOIN decisions d ON d.asset_id = a.id
     JOIN files f ON f.asset_id = a.id AND f.state = 'present'
     JOIN roots r ON r.id = f.root_id";

/// Assets marked keep or reject, with their present files.
pub fn apply_candidates(conn: &Connection) -> Result<Vec<ApplyAsset>> {
    let mut stmt = conn.prepare(&format!(
        "{APPLY_SELECT} WHERE d.state != 'undecided' ORDER BY a.id, f.id"
    ))?;
    apply_assets(&mut stmt, [])
}

/// One asset with its present files, whatever its decision. `None` if it has no files.
pub fn apply_asset(conn: &Connection, id: AssetId) -> Result<Option<ApplyAsset>> {
    let mut stmt =
        conn.prepare_cached(&format!("{APPLY_SELECT} WHERE a.id = ?1 ORDER BY f.id"))?;
    Ok(apply_assets(&mut stmt, [id.0])?.pop())
}

fn apply_assets(stmt: &mut Statement<'_>, params: impl Params) -> Result<Vec<ApplyAsset>> {
    let rows = stmt.query_map(params, |r| {
        Ok((
            AssetId(r.get(0)?),
            r.get::<_, String>(1)?,
            r.get::<_, Option<i64>>(2)?,
            r.get::<_, Option<i32>>(3)?,
            FileId(r.get(4)?),
            RootId(r.get(5)?),
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, i64>(8)?,
            hash_column(r, 9)?,
        ))
    })?;
    let mut out: Vec<ApplyAsset> = Vec::new();
    for row in rows {
        let (asset, state, taken_at_ms, tz_offset_min, file, root, root_kind, rel_path, size, hash) =
            row?;
        let file = ApplyFile {
            file,
            root,
            root_kind: root_kind.parse()?,
            rel_path,
            size: size as u64,
            hash,
        };
        match out.last_mut() {
            Some(last) if last.asset == asset => last.files.push(file),
            _ => out.push(ApplyAsset {
                asset,
                state: state.parse()?,
                taken_at_ms,
                tz_offset_min,
                files: vec![file],
            }),
        }
    }
    Ok(out)
}

/// An asset with a present primary file, as input to grouping.
#[derive(Debug, Clone)]
pub struct GroupCandidate {
    pub asset: AssetId,
    pub hash: ContentHash,
    pub root_kind: RootKind,
    pub rel_path: String,
    pub format: String,
    pub taken_at_ms: Option<i64>,
    pub taken_at_source: Option<TimeSource>,
    pub camera: Option<String>,
    pub phash: Option<u64>,
    pub sharpness: Option<f32>,
}

pub fn group_candidates(conn: &Connection) -> Result<Vec<GroupCandidate>> {
    let mut stmt = conn.prepare(
        "SELECT a.id, f.content_hash, r.kind, f.rel_path, f.format, a.taken_at, a.taken_at_source, a.camera,
                a.phash, a.blur_score
         FROM assets a
         JOIN files f ON f.asset_id = a.id AND f.role = 'primary' AND f.state = 'present'
         JOIN roots r ON r.id = f.root_id AND r.kind != 'trash'
         ORDER BY a.id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            AssetId(r.get(0)?),
            hash_column(r, 1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<i64>>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, Option<i64>>(8)?,
            r.get::<_, Option<f32>>(9)?,
        ))
    })?;
    rows.map(|row| {
        let (
            asset,
            hash,
            root_kind,
            rel_path,
            format,
            taken_at_ms,
            source,
            camera,
            phash,
            sharpness,
        ) = row?;
        Ok(GroupCandidate {
            asset,
            hash,
            root_kind: root_kind.parse()?,
            rel_path,
            format,
            taken_at_ms,
            taken_at_source: source.map(|s| s.parse()).transpose()?,
            camera,
            phash: phash.map(|h| h as u64),
            sharpness,
        })
    })
    .collect()
}

/// Delete all groups of `kinds` and insert `groups` (members in rank order).
pub fn replace_groups(
    conn: &Connection,
    kinds: &[GroupKind],
    groups: &[(GroupKind, Vec<AssetId>)],
) -> Result<()> {
    for kind in kinds {
        conn.execute("DELETE FROM groups WHERE kind = ?1", [kind.as_str()])?;
    }
    let now = now_ms();
    let mut insert_group = conn.prepare("INSERT INTO groups (kind, created_at) VALUES (?1, ?2)")?;
    let mut insert_member =
        conn.prepare("INSERT INTO group_members (group_id, asset_id, rank) VALUES (?1, ?2, ?3)")?;
    for (kind, members) in groups {
        insert_group.execute(params![kind.as_str(), now])?;
        let group_id = conn.last_insert_rowid();
        for (rank, asset) in members.iter().enumerate() {
            insert_member.execute(params![group_id, asset.0, rank as i64])?;
        }
    }
    Ok(())
}

/// A stored group with its members in rank order.
#[derive(Debug, Clone)]
pub struct GroupListing {
    pub id: i64,
    pub kind: GroupKind,
    pub members: Vec<GroupMember>,
}

#[derive(Debug, Clone)]
pub struct GroupMember {
    pub asset: AssetId,
    pub root_kind: RootKind,
    pub rel_path: String,
    pub size: u64,
    pub taken_at_ms: Option<i64>,
    pub tz_offset_min: Option<i32>,
    pub camera: Option<String>,
}

/// Stored groups (optionally of one kind), in creation order.
pub fn list_groups(conn: &Connection, kind: Option<GroupKind>) -> Result<Vec<GroupListing>> {
    let mut stmt = conn.prepare(
        "SELECT g.id, g.kind, a.id, r.kind, f.rel_path, f.size, a.taken_at, a.tz_offset_min, a.camera
         FROM groups g
         JOIN group_members gm ON gm.group_id = g.id
         JOIN assets a ON a.id = gm.asset_id
         JOIN files f ON f.asset_id = a.id AND f.role = 'primary' AND f.state = 'present'
         JOIN roots r ON r.id = f.root_id
         WHERE ?1 IS NULL OR g.kind = ?1
         ORDER BY g.id, gm.rank",
    )?;
    let rows = stmt.query_map([kind.map(GroupKind::as_str)], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            AssetId(r.get(2)?),
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, Option<i64>>(6)?,
            r.get::<_, Option<i32>>(7)?,
            r.get::<_, Option<String>>(8)?,
        ))
    })?;

    let mut out: Vec<GroupListing> = Vec::new();
    for row in rows {
        let (id, kind, asset, root_kind, rel_path, size, taken_at_ms, tz_offset_min, camera) = row?;
        let member = GroupMember {
            asset,
            root_kind: root_kind.parse()?,
            rel_path,
            size: size as u64,
            taken_at_ms,
            tz_offset_min,
            camera,
        };
        match out.last_mut() {
            Some(group) if group.id == id => group.members.push(member),
            _ => out.push(GroupListing {
                id,
                kind: kind.parse()?,
                members: vec![member],
            }),
        }
    }
    Ok(out)
}

pub(crate) fn hash_column(r: &Row<'_>, idx: usize) -> rusqlite::Result<ContentHash> {
    let bytes: Vec<u8> = r.get(idx)?;
    bytes.try_into().map_err(|b: Vec<u8>| {
        rusqlite::Error::FromSqlConversionFailure(
            idx,
            rusqlite::types::Type::Blob,
            format!("content hash must be 32 bytes, got {}", b.len()).into(),
        )
    })
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn setup() -> (Connection, RootId) {
        let conn = db::open_in_memory().unwrap();
        conn.execute(
            "INSERT INTO roots (kind, path) VALUES ('inbox', '/home/inbox')",
            [],
        )
        .unwrap();
        let root = RootId(conn.last_insert_rowid());
        (conn, root)
    }

    fn add(conn: &Connection, root: RootId, path: &str, hash: u8) -> (AssetId, FileId) {
        let asset = insert_asset(conn).unwrap();
        let file = insert_file(
            conn,
            &NewFile {
                asset,
                root,
                rel_path: path,
                size: 10,
                mtime_ns: 5,
                hash: &[hash; 32],
                format: "jpeg",
                role: FileRole::Primary,
            },
        )
        .unwrap();
        (asset, file)
    }

    #[test]
    fn insert_and_read_back() {
        let (conn, root) = setup();
        let (asset, file) = add(&conn, root, "a.jpg", 1);

        assert_eq!(roots(&conn).unwrap()[0].kind, RootKind::Inbox);
        assert_eq!(
            decision_state(&conn, asset).unwrap().as_deref(),
            Some("undecided")
        );

        let known = known_files(&conn).unwrap();
        assert_eq!(known.len(), 1);
        assert_eq!(
            (known[0].id, known[0].asset, known[0].hash),
            (file, asset, [1; 32])
        );
        assert_eq!(
            (known[0].role, known[0].state),
            (FileRole::Primary, FileState::Present)
        );
    }

    #[test]
    fn pending_until_metadata_is_stored() {
        let (conn, root) = setup();
        let (asset, _) = add(&conn, root, "a.jpg", 1);

        let pending = pending_assets(&conn).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].path, PathBuf::from("/home/inbox/a.jpg"));

        let meta = AssetMeta {
            taken_at_ms: Some(1),
            taken_at_source: Some(TimeSource::Filename),
            ..Default::default()
        };
        update_asset_metadata(&conn, asset, &meta).unwrap();
        assert!(pending_assets(&conn).unwrap().is_empty());
        assert_eq!(present_primaries(&conn).unwrap().len(), 1);

        mark_asset_pending(&conn, asset).unwrap();
        assert_eq!(pending_assets(&conn).unwrap().len(), 1);
    }

    #[test]
    fn content_change_requeues_and_move_relocates() {
        let (conn, root) = setup();
        let (asset, file) = add(&conn, root, "a.jpg", 1);
        update_asset_metadata(&conn, asset, &AssetMeta::default()).unwrap();
        set_file_error(&conn, file, Some("boom")).unwrap();

        update_file_content(&conn, file, 20, 6, &[2; 32]).unwrap();
        assert_eq!(pending_assets(&conn).unwrap()[0].hash, [2; 32]);
        let error: Option<String> = conn
            .query_row("SELECT error FROM files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(error, None);

        set_file_state(&conn, file, FileState::Missing).unwrap();
        assert!(
            pending_assets(&conn).unwrap().is_empty(),
            "missing primaries are not processed"
        );
        move_file(&conn, file, root, "2026/a.jpg", 20, 6).unwrap();
        let known = &known_files(&conn).unwrap()[0];
        assert_eq!(
            (known.rel_path.as_str(), known.state),
            ("2026/a.jpg", FileState::Present)
        );
    }
}
