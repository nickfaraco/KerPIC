//! First half of a scan: bring `files`/`assets` in line with what is on disk.
//! Everything is committed in one transaction.

use std::collections::{BTreeSet, HashMap};

use kerpic_core::model::{AssetId, ContentHash, FileRole, FileState, RootId};
use kerpic_core::rusqlite::{Connection, Transaction};
use kerpic_core::scan::{self, GroupPlan, KnownFile, Member, SeenFile};
use kerpic_core::store::{self, NewFile};
use kerpic_media::{Format, hash};
use rayon::ThreadPool;
use rayon::prelude::*;

use crate::walk::Walked;
use crate::{Progress, Result, ScanReport};

type Key<'a> = (RootId, &'a str);

fn key(file: &SeenFile) -> Key<'_> {
    (file.root, file.rel_path.as_str())
}

pub(crate) fn update(
    conn: &mut Connection,
    pool: &ThreadPool,
    walked: &Walked,
    report: &mut ScanReport,
    progress: &mut impl FnMut(Progress),
) -> Result<()> {
    // Only files of roots that could be walked take part.
    let known: Vec<KnownFile> = store::known_files(conn)?
        .into_iter()
        .filter(|k| walked.root_paths.contains_key(&k.root))
        .collect();
    let c = scan::classify(&known, &walked.seen);

    let to_hash: Vec<&SeenFile> = c
        .new
        .iter()
        .copied()
        .chain(c.changed.iter().map(|(s, _)| *s))
        .collect();
    let hashes = hash_all(pool, walked, &to_hash, report, progress);

    let new_hashed: Vec<(&SeenFile, ContentHash)> = c
        .new
        .iter()
        .filter_map(|s| hashes.get(&key(s)).map(|h| (*s, *h)))
        .collect();
    let moves = scan::match_moves(
        c.vanished.iter().chain(&c.still_missing).copied(),
        new_hashed,
    );

    let tx = conn.transaction()?;

    report.unchanged += c.unchanged.len();
    for (s, k) in &c.changed {
        let Some(hash) = hashes.get(&key(s)) else {
            continue;
        }; // unreadable: reported already
        if *hash == k.hash {
            // Only touched (mtime changed): record the new stat, keep everything else.
            store::move_file(&tx, k.id, s.root, &s.rel_path, s.size, s.mtime_ns)?;
            report.unchanged += 1;
        } else {
            store::update_file_content(&tx, k.id, s.size, s.mtime_ns, hash)?;
            report.changed += 1;
        }
    }
    for (_, k) in &c.reappeared {
        store::set_file_state(&tx, k.id, FileState::Present)?;
    }
    report.reappeared = c.reappeared.len();
    for m in &moves.moves {
        store::move_file(
            &tx,
            m.from.id,
            m.to.root,
            &m.to.rel_path,
            m.to.size,
            m.to.mtime_ns,
        )?;
    }
    report.moved = moves.moves.len();
    for k in moves.gone.iter().filter(|k| k.state == FileState::Present) {
        store::set_file_state(&tx, k.id, FileState::Missing)?;
        report.missing += 1;
    }

    // Where already-indexed files are now, for pairing new files with them.
    let mut existing: HashMap<Key<'_>, &KnownFile> = HashMap::new();
    for (s, k) in c.unchanged.iter().chain(&c.changed).chain(&c.reappeared) {
        existing.insert(key(s), k);
    }
    for m in &moves.moves {
        existing.insert(key(m.to), m.from);
    }

    add_new_files(&tx, walked, &moves.new, &existing, report)?;
    tx.commit()?;
    Ok(())
}

fn hash_all<'a>(
    pool: &ThreadPool,
    walked: &Walked,
    files: &[&'a SeenFile],
    report: &mut ScanReport,
    progress: &mut impl FnMut(Progress),
) -> HashMap<Key<'a>, ContentHash> {
    let mut hashes = HashMap::new();
    let mut done = 0;
    // Chunks keep progress reporting on this thread while still hashing in parallel.
    for chunk in files.chunks(64) {
        let results: Vec<_> = pool.install(|| {
            chunk
                .par_iter()
                .map(|s| (*s, hash::hash_file(&walked.abs_path(s))))
                .collect()
        });
        for (s, result) in results {
            match result {
                Ok(h) => {
                    hashes.insert(key(s), h);
                }
                Err(e) => report.errors.push((walked.abs_path(s), e.to_string())),
            }
        }
        done += chunk.len();
        progress(Progress::Hashing {
            done,
            total: files.len(),
        });
    }
    hashes
}

/// Insert genuinely new files, pairing them by name with their neighbours
/// (`kerpic_core::scan::stem_groups` / `plan_group`).
fn add_new_files(
    tx: &Transaction<'_>,
    walked: &Walked,
    new: &[(&SeenFile, ContentHash)],
    existing: &HashMap<Key<'_>, &KnownFile>,
    report: &mut ScanReport,
) -> Result<()> {
    let new_hashes: HashMap<Key<'_>, &ContentHash> = new.iter().map(|(s, h)| (key(s), h)).collect();

    // Seen files grouped by folder, for the folders that received new files.
    let folder = |s: &SeenFile| {
        (
            s.root,
            s.rel_path
                .rsplit_once('/')
                .map_or("", |(dir, _)| dir)
                .to_owned(),
        )
    };
    let touched: BTreeSet<(RootId, String)> = new.iter().map(|(s, _)| folder(s)).collect();
    let mut by_folder: HashMap<(RootId, String), Vec<&SeenFile>> = HashMap::new();
    for s in &walked.seen {
        let f = folder(s);
        if touched.contains(&f) {
            by_folder.entry(f).or_default().push(s);
        }
    }

    for dir in &touched {
        // Files that are new or already indexed (e.g. not a lone sidecar or an unreadable file).
        let files: Vec<&SeenFile> = by_folder[dir]
            .iter()
            .copied()
            .filter(|s| new_hashes.contains_key(&key(s)) || existing.contains_key(&key(s)))
            .collect();
        let members: Vec<Member<'_>> = files
            .iter()
            .enumerate()
            .map(|(id, s)| Member {
                id,
                name: file_name(&s.rel_path),
                kind: s.kind,
            })
            .collect();

        for group in scan::stem_groups(&members) {
            let is_new = |id: usize| new_hashes.contains_key(&key(files[id]));
            if !group.iter().any(|m| is_new(m.id)) {
                continue;
            }
            let separate: Vec<usize> = match scan::plan_group(&group) {
                GroupPlan::Separate(ids) => ids,
                GroupPlan::Paired(roles) => {
                    let assets: BTreeSet<AssetId> = roles
                        .iter()
                        .filter_map(|(id, _)| existing.get(&key(files[*id])).map(|k| k.asset))
                        .collect();
                    if assets.len() <= 1 {
                        add_to_asset(
                            tx,
                            &files,
                            &roles,
                            assets.first().copied(),
                            &new_hashes,
                            existing,
                            report,
                        )?;
                        continue;
                    }
                    // New files next to two different existing assets: don't guess.
                    roles
                        .iter()
                        .filter(|(_, role)| *role != FileRole::Sidecar)
                        .map(|(id, _)| *id)
                        .collect()
                }
            };
            for id in separate.into_iter().filter(|&id| is_new(id)) {
                let asset = store::insert_asset(tx)?;
                report.assets_created += 1;
                insert(
                    tx,
                    asset,
                    files[id],
                    new_hashes[&key(files[id])],
                    FileRole::Primary,
                )?;
                report.new += 1;
            }
        }
    }
    Ok(())
}

/// Put the new members of a paired group into `asset` (created if `None`) and update the
/// roles of members that were already indexed.
fn add_to_asset(
    tx: &Transaction<'_>,
    files: &[&SeenFile],
    roles: &[(usize, FileRole)],
    asset: Option<AssetId>,
    new_hashes: &HashMap<Key<'_>, &ContentHash>,
    existing: &HashMap<Key<'_>, &KnownFile>,
    report: &mut ScanReport,
) -> Result<()> {
    let (asset, created) = match asset {
        Some(asset) => (asset, false),
        None => {
            report.assets_created += 1;
            (store::insert_asset(tx)?, true)
        }
    };
    let mut primary_changed = false;
    for &(id, role) in roles {
        let file = files[id];
        if let Some(hash) = new_hashes.get(&key(file)) {
            insert(tx, asset, file, hash, role)?;
            report.new += 1;
            primary_changed |= role == FileRole::Primary;
        } else if let Some(known) = existing.get(&key(file))
            && known.role != role
        {
            // E.g. a JPEG arrived next to a RAW-only asset: the RAW stops being primary.
            store::set_file_role(tx, known.id, role)?;
            primary_changed |= role == FileRole::Primary;
        }
    }
    if primary_changed && !created {
        store::mark_asset_pending(tx, asset)?;
    }
    Ok(())
}

fn insert(
    tx: &Transaction<'_>,
    asset: AssetId,
    s: &SeenFile,
    hash: &ContentHash,
    role: FileRole,
) -> Result<()> {
    let format =
        Format::from_path(std::path::Path::new(&s.rel_path)).map_or("unknown", Format::as_str);
    store::insert_file(
        tx,
        &NewFile {
            asset,
            root: s.root,
            rel_path: &s.rel_path,
            size: s.size,
            mtime_ns: s.mtime_ns,
            hash,
            format,
            role,
        },
    )?;
    Ok(())
}

fn file_name(rel_path: &str) -> &str {
    rel_path.rsplit_once('/').map_or(rel_path, |(_, name)| name)
}
