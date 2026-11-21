//! SQL used by the scan. Every function takes a `&Connection`, so it works the same inside
//! a transaction (`Transaction` derefs to `Connection`).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::Result;
use crate::model::{
    AssetId, ContentHash, FileId, FileRole, FileState, RootId, RootKind, TimeSource,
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
        "UPDATE assets SET indexed_at = NULL WHERE id = (SELECT asset_id FROM files WHERE id = ?1)",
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
    conn.execute("UPDATE assets SET indexed_at = NULL WHERE id = ?1", [id.0])?;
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
}

/// Store metadata and mark the asset as indexed.
pub fn update_asset_metadata(conn: &Connection, id: AssetId, m: &AssetMeta) -> Result<()> {
    conn.execute(
        "UPDATE assets SET taken_at = ?2, tz_offset_min = ?3, taken_at_source = ?4, width = ?5,
             height = ?6, camera = ?7, lat = ?8, lon = ?9, duration_ms = ?10, motion_photo = ?11,
             ultra_hdr = ?12, indexed_at = ?13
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
        ],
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

fn hash_column(r: &Row<'_>, idx: usize) -> rusqlite::Result<ContentHash> {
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
