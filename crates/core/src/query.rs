//! Read models for the UI / HTTP API. Everything here is read-only and serializable.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

use crate::apply;
use crate::model::{
    AssetId, ContentHash, DecisionState, FileId, FileRole, FileState, GroupKind, RootKind,
    TimeSource, hash_hex,
};
use crate::{Error, Result};

/// Which roots to list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Location {
    /// `inbox` and `library` (what is still being worked on or kept).
    #[default]
    Active,
    Inbox,
    Library,
    Trash,
    All,
}

impl FromStr for Location {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        Ok(match s {
            "active" => Location::Active,
            "inbox" => Location::Inbox,
            "library" => Location::Library,
            "trash" => Location::Trash,
            "all" => Location::All,
            _ => {
                return Err(Error::Parse {
                    what: "location",
                    value: s.to_owned(),
                });
            }
        })
    }
}

impl Location {
    fn as_sql(self) -> &'static str {
        match self {
            Location::Active => "active",
            Location::Inbox => "inbox",
            Location::Library => "library",
            Location::Trash => "trash",
            Location::All => "all",
        }
    }
}

/// Position in the time-ordered asset list (`<sort key>.<id>`). Undated assets sort last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    key: i64,
    id: i64,
}

impl fmt::Display for Cursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.key, self.id)
    }
}

impl FromStr for Cursor {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        let parse = || {
            let (key, id) = s.split_once('.')?;
            Some(Cursor {
                key: key.parse().ok()?,
                id: id.parse().ok()?,
            })
        };
        parse().ok_or_else(|| Error::Parse {
            what: "cursor",
            value: s.to_owned(),
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct AssetFilter {
    pub state: Option<DecisionState>,
    pub location: Location,
    pub after: Option<Cursor>,
    /// Page size; clamped to 1..=1000 (default 200 when 0).
    pub limit: usize,
}

/// One asset as shown in the grid.
#[derive(Debug, Clone, Serialize)]
pub struct AssetSummary {
    pub id: AssetId,
    /// See ARCHITECTURE.md §5 for the convention.
    pub taken_at: Option<i64>,
    pub tz_offset_min: Option<i32>,
    pub taken_at_source: Option<TimeSource>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub camera: Option<String>,
    /// Root of the primary file.
    pub location: RootKind,
    /// Primary file, relative to its root.
    pub path: String,
    pub format: String,
    /// Content hash of the primary file: the key of `/api/thumb/…` and `/api/preview/…`.
    pub hash: String,
    pub state: DecisionState,
    pub picked: bool,
    pub rating: Option<u8>,
    pub motion_photo: bool,
    pub ultra_hdr: bool,
    pub duration_ms: Option<i64>,
    /// Processing error of the primary file (e.g. corrupt), if any.
    pub error: Option<String>,
    /// Present files in the asset (RAW, sidecar… included).
    pub files: i64,
    pub groups: Vec<GroupRef>,
    /// Sharpness of the preview: only comparable within a group (higher = sharper).
    pub sharpness: Option<f32>,
    /// The suggested best (sharpest) photo of a burst or similar group it belongs to.
    pub suggested: bool,
    /// Perceptual hash, for distances in the compare view.
    #[serde(skip)]
    pub phash: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GroupRef {
    pub id: i64,
    pub kind: GroupKind,
    pub size: i64,
    /// 0 = the suggested best (or the copy to keep, for duplicates).
    pub rank: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Page {
    pub items: Vec<AssetSummary>,
    /// Pass as `after` to get the next page; `None` at the end.
    pub next: Option<String>,
}

const SORT_KEY: &str = "COALESCE(a.taken_at, 9223372036854775807)";

const SUMMARY_SELECT: &str =
    "SELECT a.id, a.taken_at, a.tz_offset_min, a.taken_at_source, a.width, a.height, a.camera,
        r.kind, f.rel_path, f.format, f.content_hash, d.state, d.picked, d.rating, a.motion_photo,
        a.ultra_hdr, a.duration_ms, f.error,
        (SELECT COUNT(*) FROM files f2 WHERE f2.asset_id = a.id AND f2.state = 'present'),
        COALESCE(a.taken_at, 9223372036854775807), a.phash, a.blur_score
     FROM assets a
     JOIN files f ON f.asset_id = a.id AND f.role = 'primary' AND f.state = 'present'
     JOIN roots r ON r.id = f.root_id
     JOIN decisions d ON d.asset_id = a.id";

fn summary_row(r: &Row<'_>) -> rusqlite::Result<(AssetSummary, i64)> {
    let kind: String = r.get(7)?;
    let state: String = r.get(11)?;
    let source: Option<String> = r.get(3)?;
    let hash: Vec<u8> = r.get(10)?;
    let conversion = |idx: usize, e: Error| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, Box::new(e))
    };
    Ok((
        AssetSummary {
            id: AssetId(r.get(0)?),
            taken_at: r.get(1)?,
            tz_offset_min: r.get(2)?,
            taken_at_source: source
                .map(|s| s.parse())
                .transpose()
                .map_err(|e| conversion(3, e))?,
            width: r.get(4)?,
            height: r.get(5)?,
            camera: r.get(6)?,
            location: kind.parse().map_err(|e| conversion(7, e))?,
            path: r.get(8)?,
            format: r.get(9)?,
            hash: hash
                .try_into()
                .map(|h: [u8; 32]| hash_hex(&h))
                .unwrap_or_default(),
            state: state.parse().map_err(|e| conversion(11, e))?,
            picked: r.get(12)?,
            rating: r.get(13)?,
            motion_photo: r.get(14)?,
            ultra_hdr: r.get(15)?,
            duration_ms: r.get(16)?,
            error: r.get(17)?,
            files: r.get(18)?,
            groups: Vec::new(),
            sharpness: r.get(21)?,
            suggested: false,
            phash: r.get::<_, Option<i64>>(20)?.map(|h| h as u64),
        },
        r.get(19)?,
    ))
}

/// Assets in capture-time order (undated last), one page at a time.
pub fn list_assets(conn: &Connection, filter: &AssetFilter) -> Result<Page> {
    let limit = match filter.limit {
        0 => 200,
        n => n.min(1000),
    };
    let sql = format!(
        "{SUMMARY_SELECT}
         WHERE (?1 IS NULL OR d.state = ?1)
           AND (CASE ?2 WHEN 'active' THEN r.kind != 'trash' WHEN 'all' THEN 1 ELSE r.kind = ?2 END)
           AND (?3 IS NULL OR {SORT_KEY} > ?3 OR ({SORT_KEY} = ?3 AND a.id > ?4))
         ORDER BY {SORT_KEY}, a.id
         LIMIT ?5"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![
            filter.state.map(DecisionState::as_str),
            filter.location.as_sql(),
            filter.after.map(|c| c.key),
            filter.after.map(|c| c.id),
            (limit + 1) as i64
        ],
        summary_row,
    )?;
    let mut items: Vec<(AssetSummary, i64)> = rows.collect::<rusqlite::Result<_>>()?;

    let next = if items.len() > limit {
        items.truncate(limit);
        items.last().map(|(a, key)| {
            Cursor {
                key: *key,
                id: a.id.0,
            }
            .to_string()
        })
    } else {
        None
    };
    let mut items: Vec<AssetSummary> = items.into_iter().map(|(a, _)| a).collect();
    attach_groups(conn, &mut items)?;
    Ok(Page { items, next })
}

fn attach_groups(conn: &Connection, items: &mut [AssetSummary]) -> Result<()> {
    let mut stmt = conn.prepare(
        "SELECT g.id, g.kind, (SELECT COUNT(*) FROM group_members m WHERE m.group_id = g.id), gm.rank
         FROM group_members gm JOIN groups g ON g.id = gm.group_id
         WHERE gm.asset_id = ?1 ORDER BY g.id",
    )?;
    for item in items {
        let rows = stmt.query_map([item.id.0], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get(2)?,
                r.get(3)?,
            ))
        })?;
        for row in rows {
            let (id, kind, size, rank) = row?;
            let kind: GroupKind = kind.parse()?;
            item.suggested |= rank == 0 && kind != GroupKind::Duplicate;
            item.groups.push(GroupRef {
                id,
                kind,
                size,
                rank,
            });
        }
    }
    Ok(())
}

/// A file of an asset, for the detail view.
#[derive(Debug, Clone, Serialize)]
pub struct FileInfo {
    pub id: FileId,
    pub role: FileRole,
    pub location: RootKind,
    pub path: String,
    pub size: u64,
    pub format: String,
    pub state: FileState,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AssetDetail {
    #[serde(flatten)]
    pub summary: AssetSummary,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub file_list: Vec<FileInfo>,
}

pub fn asset_detail(conn: &Connection, id: AssetId) -> Result<AssetDetail> {
    let sql = format!("{SUMMARY_SELECT} WHERE a.id = ?1");
    let summary = conn.query_row(&sql, [id.0], summary_row).optional()?;
    let Some((summary, _)) = summary else {
        return Err(Error::NotFound(format!("asset {}", id.0)));
    };
    let mut items = [summary];
    attach_groups(conn, &mut items)?;
    let [summary] = items;

    let (lat, lon) = conn.query_row("SELECT lat, lon FROM assets WHERE id = ?1", [id.0], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?;
    let mut stmt = conn.prepare(
        "SELECT f.id, f.role, r.kind, f.rel_path, f.size, f.format, f.state, f.error
         FROM files f JOIN roots r ON r.id = f.root_id WHERE f.asset_id = ?1 ORDER BY f.role != 'primary', f.id",
    )?;
    let rows = stmt.query_map([id.0], |r| {
        Ok((
            FileId(r.get(0)?),
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, Option<String>>(7)?,
        ))
    })?;
    let mut file_list = Vec::new();
    for row in rows {
        let (id, role, location, path, size, format, state, error) = row?;
        file_list.push(FileInfo {
            id,
            role: role.parse()?,
            location: location.parse()?,
            path,
            size: size as u64,
            format,
            state: state.parse()?,
            error,
        });
    }
    Ok(AssetDetail {
        summary,
        lat,
        lon,
        file_list,
    })
}

/// An asset's present primary file on disk.
#[derive(Debug, Clone)]
pub struct PrimaryOnDisk {
    pub path: PathBuf,
    pub format: String,
    /// Hex content hash (preview key).
    pub hash: String,
}

pub fn primary_file(conn: &Connection, id: AssetId) -> Result<PrimaryOnDisk> {
    conn.query_row(
        "SELECT r.path, f.rel_path, f.format, f.content_hash FROM files f JOIN roots r ON r.id = f.root_id
         WHERE f.asset_id = ?1 AND f.role = 'primary' AND f.state = 'present'",
        [id.0],
        |r| {
            let hash: Vec<u8> = r.get(3)?;
            Ok(PrimaryOnDisk {
                path: PathBuf::from(r.get::<_, String>(0)?).join(r.get::<_, String>(1)?),
                format: r.get(2)?,
                hash: hash.try_into().map(|h: [u8; 32]| hash_hex(&h)).unwrap_or_default(),
            })
        },
    )
    .optional()?
    .ok_or_else(|| Error::NotFound(format!("asset {}", id.0)))
}

#[derive(Debug, Clone, Serialize)]
pub struct GroupInfo {
    pub id: i64,
    pub kind: GroupKind,
    /// Members in capture-time order (for display).
    pub assets: Vec<AssetId>,
    /// Rank 0: the sharpest photo (burst, similar) or the copy to keep (duplicate).
    pub suggested: Option<AssetId>,
}

pub fn groups(conn: &Connection, kind: Option<GroupKind>) -> Result<Vec<GroupInfo>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT g.id, g.kind, gm.asset_id, gm.rank
         FROM groups g
         JOIN group_members gm ON gm.group_id = g.id
         JOIN assets a ON a.id = gm.asset_id
         WHERE ?1 IS NULL OR g.kind = ?1
         ORDER BY g.id, {SORT_KEY}, a.id"
    ))?;
    let rows = stmt.query_map([kind.map(GroupKind::as_str)], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            AssetId(r.get(2)?),
            r.get::<_, i64>(3)?,
        ))
    })?;
    let mut out: Vec<GroupInfo> = Vec::new();
    for row in rows {
        let (id, kind, asset, rank) = row?;
        let group = match out.last_mut() {
            Some(g) if g.id == id => g,
            _ => {
                out.push(GroupInfo {
                    id,
                    kind: kind.parse()?,
                    assets: Vec::new(),
                    suggested: None,
                });
                out.last_mut().expect("just pushed")
            }
        };
        group.assets.push(asset);
        if rank == 0 {
            group.suggested = Some(asset);
        }
    }
    Ok(out)
}

/// A group with everything the compare view needs.
#[derive(Debug, Clone, Serialize)]
pub struct GroupDetail {
    pub id: i64,
    pub kind: GroupKind,
    pub suggested: Option<AssetId>,
    /// In capture-time order.
    pub members: Vec<GroupMemberView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GroupMemberView {
    #[serde(flatten)]
    pub asset: AssetSummary,
    pub rank: i64,
    /// Perceptual-hash distance to the suggested photo (0–64), when both are analysed.
    pub distance: Option<u32>,
}

pub fn group_detail(conn: &Connection, id: i64) -> Result<GroupDetail> {
    let kind: Option<String> = conn
        .query_row("SELECT kind FROM groups WHERE id = ?1", [id], |r| r.get(0))
        .optional()?;
    let kind: GroupKind = kind
        .ok_or_else(|| Error::NotFound(format!("group {id}")))?
        .parse()?;

    let sql = format!(
        "{SUMMARY_SELECT}
         JOIN group_members gm ON gm.asset_id = a.id AND gm.group_id = ?1
         ORDER BY {SORT_KEY}, a.id"
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut assets: Vec<AssetSummary> = stmt
        .query_map([id], summary_row)?
        .map(|r| r.map(|(a, _)| a))
        .collect::<rusqlite::Result<_>>()?;
    attach_groups(conn, &mut assets)?;

    let rank_in_group = |a: &AssetSummary| {
        a.groups
            .iter()
            .find(|g| g.id == id)
            .map_or(i64::MAX, |g| g.rank)
    };
    let suggested = assets.iter().find(|a| rank_in_group(a) == 0);
    let suggested_hash = suggested.and_then(|a| a.phash);
    let suggested = suggested.map(|a| a.id);
    let members = assets
        .into_iter()
        .map(|asset| GroupMemberView {
            rank: rank_in_group(&asset),
            distance: suggested_hash
                .zip(asset.phash)
                .map(|(a, b)| (a ^ b).count_ones()),
            asset,
        })
        .collect();
    Ok(GroupDetail {
        id,
        kind,
        suggested,
        members,
    })
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Summary {
    /// Decisions of assets in inbox/ and library/.
    pub undecided: i64,
    pub keep: i64,
    pub reject: i64,
    /// Assets by the root of their primary file.
    pub inbox: i64,
    pub library: i64,
    pub trash: i64,
    pub duplicate_groups: i64,
    pub burst_groups: i64,
    /// What `POST /api/apply` would do now.
    pub pending: PendingApply,
    /// The apply that `POST /api/apply/undo` would undo.
    pub undoable_apply: Option<apply::Undoable>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PendingApply {
    pub keep_assets: usize,
    pub keep_bytes: u64,
    pub reject_assets: usize,
    pub reject_bytes: u64,
}

pub fn summary(conn: &Connection) -> Result<Summary> {
    let mut s = Summary::default();
    let mut stmt = conn.prepare(
        "SELECT r.kind, d.state, COUNT(*) FROM assets a
         JOIN files f ON f.asset_id = a.id AND f.role = 'primary' AND f.state = 'present'
         JOIN roots r ON r.id = f.root_id
         JOIN decisions d ON d.asset_id = a.id
         GROUP BY r.kind, d.state",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (kind, state, n) = row?;
        match kind.parse::<RootKind>()? {
            RootKind::Inbox => s.inbox += n,
            RootKind::Library => s.library += n,
            RootKind::Trash => {
                s.trash += n;
                continue;
            }
        }
        match state.parse::<DecisionState>()? {
            DecisionState::Undecided => s.undecided += n,
            DecisionState::Keep => s.keep += n,
            DecisionState::Reject => s.reject += n,
        }
    }
    let count = |kind: GroupKind| -> Result<i64> {
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM groups WHERE kind = ?1",
            [kind.as_str()],
            |r| r.get(0),
        )?)
    };
    s.duplicate_groups = count(GroupKind::Duplicate)?;
    s.burst_groups = count(GroupKind::Burst)?;

    let (_, plan) = apply::plan_now(conn)?;
    s.pending = PendingApply {
        keep_assets: plan.keep_assets,
        keep_bytes: plan.keep_bytes,
        reject_assets: plan.reject_assets,
        reject_bytes: plan.reject_bytes,
    };
    s.undoable_apply = apply::last_undoable(conn)?;
    Ok(s)
}

/// The Apply plan as the UI shows it.
#[derive(Debug, Clone, Serialize)]
pub struct PlanView {
    #[serde(flatten)]
    pub totals: PendingApply,
    pub ops: Vec<OpView>,
    pub undoable_apply: Option<apply::Undoable>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OpView {
    pub asset: AssetId,
    /// `<root>/<relative path>`.
    pub from: String,
    pub to: String,
}

pub fn plan_view(conn: &Connection) -> Result<PlanView> {
    let (roots, plan) = apply::plan_now(conn)?;
    Ok(PlanView {
        totals: PendingApply {
            keep_assets: plan.keep_assets,
            keep_bytes: plan.keep_bytes,
            reject_assets: plan.reject_assets,
            reject_bytes: plan.reject_bytes,
        },
        ops: plan
            .ops
            .iter()
            .map(|op| OpView {
                asset: op.asset,
                from: format!("{}/{}", roots.kind(op.src_root), op.src_rel),
                to: format!("{}/{}", roots.kind(op.dst_root), op.dst_rel),
            })
            .collect(),
        undoable_apply: apply::last_undoable(conn)?,
    })
}

/// A present file in `inbox/` or `library/` (what uploads are checked against; the trash
/// isn't scanned, so its rows may be stale).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KnownFile {
    pub asset: AssetId,
    /// `inbox/…` or `library/…`.
    pub path: String,
}

const ACTIVE_FILES: &str = "FROM files f JOIN roots r ON r.id = f.root_id
     WHERE f.state = 'present' AND r.kind IN ('inbox', 'library')";

/// A present inbox/library file with exactly this content, if any.
pub fn find_by_hash(conn: &Connection, hash: &ContentHash) -> Result<Option<KnownFile>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT f.asset_id, r.kind, f.rel_path {ACTIVE_FILES} AND f.content_hash = ?1
                 ORDER BY r.kind = 'library' DESC, f.id LIMIT 1"
            ),
            params![&hash[..]],
            |row| {
                Ok(KnownFile {
                    asset: AssetId(row.get(0)?),
                    path: format!("{}/{}", row.get::<_, String>(1)?, row.get::<_, String>(2)?),
                })
            },
        )
        .optional()?)
}

/// For each `(file name, size)`, whether a present inbox/library file has that name (in
/// any folder, ignoring case) and size. Lets a client skip uploading what is already here.
pub fn known_names(conn: &Connection, files: &[(String, u64)]) -> Result<Vec<bool>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT 1 {ACTIVE_FILES} AND f.size = ?2
           AND (lower(f.rel_path) = lower(?1)
                OR lower(substr(f.rel_path, -length(?1) - 1)) = '/' || lower(?1))
         LIMIT 1"
    ))?;
    files
        .iter()
        .map(|(name, size)| {
            let size = i64::try_from(*size).unwrap_or(i64::MAX);
            Ok(stmt.exists(params![name, size])?)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::model::RootId;
    use crate::store::{self, AssetMeta, NewFile};

    fn setup() -> Connection {
        let conn = db::open_in_memory().unwrap();
        conn.execute(
            "INSERT INTO roots (id, kind, path) VALUES (1, 'inbox', '/h/inbox'), (2, 'library', '/h/library'), (3, 'trash', '/h/trash')",
            [],
        )
        .unwrap();
        conn
    }

    fn add(conn: &Connection, root: i64, path: &str, taken: Option<i64>) -> AssetId {
        let asset = store::insert_asset(conn).unwrap();
        let file = NewFile {
            asset,
            root: RootId(root),
            rel_path: path,
            size: 1,
            mtime_ns: 1,
            hash: &[asset.0 as u8; 32],
            format: "jpeg",
            role: FileRole::Primary,
        };
        store::insert_file(conn, &file).unwrap();
        store::update_asset_metadata(
            conn,
            asset,
            &AssetMeta {
                taken_at_ms: taken,
                ..Default::default()
            },
        )
        .unwrap();
        asset
    }

    fn ids(page: &Page) -> Vec<i64> {
        page.items.iter().map(|a| a.id.0).collect()
    }

    #[test]
    fn lists_in_time_order_with_undated_last_and_pages() {
        let conn = setup();
        let late = add(&conn, 1, "late.jpg", Some(300));
        let undated = add(&conn, 1, "undated.jpg", None);
        let early = add(&conn, 2, "early.jpg", Some(100));
        let same_time = add(&conn, 1, "same.jpg", Some(300));
        add(&conn, 3, "trashed.jpg", Some(50));

        let all = list_assets(&conn, &AssetFilter::default()).unwrap();
        assert_eq!(
            ids(&all),
            [early.0, late.0, same_time.0, undated.0],
            "trash is not active"
        );
        assert!(all.next.is_none());

        let mut filter = AssetFilter {
            limit: 2,
            ..AssetFilter::default()
        };
        let first = list_assets(&conn, &filter).unwrap();
        assert_eq!(ids(&first), [early.0, late.0]);
        filter.after = Some(first.next.unwrap().parse().unwrap());
        let second = list_assets(&conn, &filter).unwrap();
        assert_eq!(ids(&second), [same_time.0, undated.0]);
        assert!(second.next.is_none());

        let inbox = list_assets(
            &conn,
            &AssetFilter {
                location: Location::Inbox,
                ..AssetFilter::default()
            },
        )
        .unwrap();
        assert_eq!(inbox.items.len(), 3);
        let trash = list_assets(
            &conn,
            &AssetFilter {
                location: Location::Trash,
                ..AssetFilter::default()
            },
        )
        .unwrap();
        assert_eq!(trash.items[0].path, "trashed.jpg");
        assert_eq!(trash.items[0].hash.len(), 64);
    }

    #[test]
    fn filters_by_decision_and_reports_groups_and_summary() {
        let mut conn = setup();
        let a = add(&conn, 1, "a.jpg", Some(1));
        let b = add(&conn, 1, "b.jpg", Some(2));
        store::replace_groups(
            &conn,
            &[GroupKind::Burst],
            &[(GroupKind::Burst, vec![a, b])],
        )
        .unwrap();
        crate::decisions::change(
            &mut conn,
            &[crate::decisions::Change {
                asset: a,
                state: Some(DecisionState::Keep),
                ..Default::default()
            }],
        )
        .unwrap();

        let keep = AssetFilter {
            state: Some(DecisionState::Keep),
            ..AssetFilter::default()
        };
        let page = list_assets(&conn, &keep).unwrap();
        assert_eq!(ids(&page), [a.0]);
        assert_eq!(
            page.items[0].groups,
            [GroupRef {
                id: 1,
                kind: GroupKind::Burst,
                size: 2,
                rank: 0
            }]
        );

        let detail = asset_detail(&conn, b).unwrap();
        assert_eq!(detail.file_list.len(), 1);
        assert!(matches!(
            asset_detail(&conn, AssetId(99)),
            Err(Error::NotFound(_))
        ));

        let groups = groups(&conn, None).unwrap();
        assert_eq!(groups[0].assets, [a, b]);
        assert_eq!(groups[0].suggested, Some(a));

        let detail = group_detail(&conn, groups[0].id).unwrap();
        assert_eq!(
            detail
                .members
                .iter()
                .map(|m| (m.asset.id, m.rank))
                .collect::<Vec<_>>(),
            [(a, 0), (b, 1)]
        );
        assert!(detail.members[0].asset.suggested);
        assert!(matches!(group_detail(&conn, 999), Err(Error::NotFound(_))));

        let s = summary(&conn).unwrap();
        assert_eq!((s.undecided, s.keep, s.inbox, s.burst_groups), (1, 1, 2, 1));
        assert_eq!(s.pending.keep_assets, 1);
    }

    #[test]
    fn cursors_round_trip() {
        let c: Cursor = "123.45".parse().unwrap();
        assert_eq!(c.to_string(), "123.45");
        assert!("nope".parse::<Cursor>().is_err());
        assert_eq!("library".parse::<Location>().unwrap(), Location::Library);
    }

    #[test]
    fn known_files_for_uploads() {
        let conn = setup();
        let a = add(&conn, 1, "DCIM/IMG_1.jpg", None);
        let b = add(&conn, 2, "2026/2026-12-01/IMG_2.JPG", None);
        let t = add(&conn, 3, "2026-12-02/inbox/IMG_3.jpg", None);
        let gone = add(&conn, 1, "IMG_4.jpg", None);
        conn.execute("UPDATE files SET state = 'missing' WHERE asset_id = ?1", [gone.0])
            .unwrap();

        let found = find_by_hash(&conn, &[b.0 as u8; 32]).unwrap().unwrap();
        assert_eq!(found, KnownFile { asset: b, path: "library/2026/2026-12-01/IMG_2.JPG".into() });
        assert_eq!(find_by_hash(&conn, &[a.0 as u8; 32]).unwrap().unwrap().path, "inbox/DCIM/IMG_1.jpg");
        // Trash and missing files don't count.
        assert_eq!(find_by_hash(&conn, &[t.0 as u8; 32]).unwrap(), None);
        assert_eq!(find_by_hash(&conn, &[gone.0 as u8; 32]).unwrap(), None);

        let names = |v: &[(&str, u64)]| {
            known_names(&conn, &v.iter().map(|(n, s)| (n.to_string(), *s)).collect::<Vec<_>>()).unwrap()
        };
        assert_eq!(
            names(&[
                ("img_1.jpg", 1),  // other case, in a folder
                ("IMG_2.jpg", 1),  // library
                ("IMG_1.jpg", 2),  // other size
                ("MG_1.jpg", 1),   // only a suffix of the name
                ("IMG_3.jpg", 1),  // trash
                ("IMG_4.jpg", 1),  // missing
                ("%.jpg", 1),      // no LIKE wildcards
            ]),
            [true, true, false, false, false, false, false]
        );
    }
}
