//! Emptying the trash: the only place where kerpic deletes photos (ARCHITECTURE.md §7).
//!
//! Only files kerpic moved there are deleted, and only while they still look the way it
//! left them; anything else found in `trash/` is not kerpic's to delete. There is no
//! journal because there is nothing to undo: after a crash, emptying again picks up
//! where it stopped.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::apply::{Roots, prune_empty_dirs};
use crate::layout::Layout;
use crate::model::{ContentHash, FileId, FileState, RootKind};
use crate::store;

/// What emptying the trash would delete.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contents {
    pub photos: usize,
    /// A photo can have several files (RAW, sidecar…).
    pub files: usize,
    pub bytes: u64,
}

#[derive(Debug, Default)]
pub struct EmptyReport {
    /// Files deleted.
    pub deleted: usize,
    pub bytes: u64,
    /// (path, reason) for files that were left alone.
    pub failed: Vec<(PathBuf, String)>,
}

struct TrashFile {
    id: FileId,
    asset: i64,
    path: PathBuf,
    size: u64,
    hash: ContentHash,
}

/// The files recorded in the trash, ordered by asset.
fn recorded(conn: &Connection, roots: &Roots) -> Result<Vec<TrashFile>> {
    let trash = roots.id(RootKind::Trash);
    let mut stmt = conn.prepare(
        "SELECT id, asset_id, rel_path, size, content_hash FROM files
         WHERE root_id = ?1 AND state = 'present' ORDER BY asset_id, id",
    )?;
    let rows = stmt.query_map([trash.0], |r| {
        Ok(TrashFile {
            id: FileId(r.get(0)?),
            asset: r.get(1)?,
            path: roots.abs(trash, &r.get::<_, String>(2)?),
            size: r.get::<_, i64>(3)? as u64,
            hash: store::hash_column(r, 4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

enum OnDisk {
    AsRecorded,
    Gone,
    Different,
}

fn look(file: &TrashFile) -> io::Result<OnDisk> {
    match fs::symlink_metadata(&file.path) {
        Ok(m) if m.is_file() && m.len() == file.size => Ok(OnDisk::AsRecorded),
        Ok(_) => Ok(OnDisk::Different),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(OnDisk::Gone),
        Err(e) => Err(e),
    }
}

/// What is in the trash now. The trash isn't scanned, so this looks at the disk: files
/// already deleted by hand don't count.
pub fn contents(conn: &Connection) -> Result<Contents> {
    let roots = Roots::load(conn)?;
    let mut c = Contents::default();
    let mut last_asset = None;
    for file in recorded(conn, &roots)? {
        if matches!(look(&file), Ok(OnDisk::AsRecorded)) {
            c.files += 1;
            c.bytes += file.size;
            if last_asset.replace(file.asset) != Some(file.asset) {
                c.photos += 1;
            }
        }
    }
    Ok(c)
}

/// Delete the files in the trash for good, along with their cached previews.
///
/// The rows stay in the index as `missing`, like those of any deleted file.
pub fn empty(conn: &mut Connection, layout: &Layout) -> Result<EmptyReport> {
    let roots = Roots::load(conn)?;
    let mut report = EmptyReport::default();
    for file in recorded(conn, &roots)? {
        let gone = match look(&file) {
            Ok(OnDisk::AsRecorded) => fs::remove_file(&file.path)
                .map(|()| {
                    report.deleted += 1;
                    report.bytes += file.size;
                })
                .map_err(|e| e.to_string()),
            Ok(OnDisk::Gone) => Ok(()),
            Ok(OnDisk::Different) => {
                Err("changed since kerpic moved it here; delete it by hand".into())
            }
            Err(e) => Err(e.to_string()),
        };
        match gone {
            Ok(()) => {
                store::set_file_state(conn, file.id, FileState::Missing)?;
                remove_previews(conn, layout, &file.hash)?;
                prune_empty_dirs(&file.path, &roots);
            }
            Err(reason) => report.failed.push((file.path, reason)),
        }
    }
    Ok(report)
}

/// Delete the cached images of content that no present file has any more.
fn remove_previews(conn: &Connection, layout: &Layout, hash: &ContentHash) -> Result<()> {
    let in_use: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM files WHERE content_hash = ?1 AND state = 'present')",
        params![&hash[..]],
        |r| r.get(0),
    )?;
    if !in_use {
        let remove = |path: &Path| {
            let _ = fs::remove_file(path); // only a cache; often there is none
        };
        remove(&layout.thumb_path(hash));
        remove(&layout.preview_path(hash));
        remove(&layout.full_path(hash));
    }
    Ok(())
}
