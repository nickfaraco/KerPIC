//! Finding media files under the roots.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use kerpic_core::model::{MediaKind, RootId};
use kerpic_core::scan::SeenFile;
use kerpic_core::store::Root;
use kerpic_media::Format;
use walkdir::{DirEntry, WalkDir};

use crate::ScanReport;

pub(crate) struct Walked {
    pub seen: Vec<SeenFile>,
    /// Absolute path of every root that could be walked. Files of other roots are left
    /// untouched (an unplugged drive must not mark everything missing).
    pub root_paths: HashMap<RootId, PathBuf>,
}

impl Walked {
    pub fn abs_path(&self, file: &SeenFile) -> PathBuf {
        self.root_paths[&file.root].join(&file.rel_path)
    }
}

pub(crate) fn kind(format: Format) -> MediaKind {
    match format {
        Format::Raw => MediaKind::Raw,
        Format::Mp4 | Format::Mov => MediaKind::Video,
        Format::Xmp => MediaKind::Sidecar,
        Format::Jpeg | Format::Heif | Format::Avif | Format::Png | Format::Webp => MediaKind::Still,
    }
}

pub(crate) fn walk_roots(roots: &[Root], report: &mut ScanReport) -> Walked {
    let mut walked = Walked {
        seen: Vec::new(),
        root_paths: HashMap::new(),
    };
    for root in roots {
        if !root.path.is_dir() {
            report
                .errors
                .push((root.path.clone(), "root folder not found; skipped".into()));
            continue;
        }
        report.roots.push(root.kind.to_string());
        walked.root_paths.insert(root.id, root.path.clone());
        walk_root(root, &mut walked.seen, report);
    }
    walked
        .seen
        .sort_by(|a, b| (a.root, &a.rel_path).cmp(&(b.root, &b.rel_path)));
    report.files_seen = walked.seen.len();
    walked
}

/// Hidden entries are skipped: `.DS_Store`, Android's `.thumbnails` and `.trashed-*` files.
fn is_hidden(entry: &DirEntry) -> bool {
    entry.depth() > 0 && entry.file_name().to_string_lossy().starts_with('.')
}

fn walk_root(root: &Root, seen: &mut Vec<SeenFile>, report: &mut ScanReport) {
    for entry in WalkDir::new(&root.path)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| !is_hidden(e))
    {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                let path = e.path().map_or_else(|| root.path.clone(), Path::to_owned);
                report.errors.push((path, e.to_string()));
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let Some(format) = Format::from_path(entry.path()) else {
            continue;
        };

        match seen_file(root, &entry, format) {
            Ok(file) => seen.push(file),
            Err(message) => report.errors.push((entry.path().to_owned(), message)),
        }
    }
}

fn seen_file(root: &Root, entry: &DirEntry, format: Format) -> Result<SeenFile, String> {
    let rel = entry
        .path()
        .strip_prefix(&root.path)
        .map_err(|e| e.to_string())?;
    let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    let rel_path = parts
        .ok_or("file name is not valid UTF-8; skipped")?
        .join("/");

    let meta = entry.metadata().map_err(|e| e.to_string())?;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as i64);

    Ok(SeenFile {
        root: root.id,
        rel_path,
        size: meta.len(),
        mtime_ns,
        kind: kind(format),
    })
}
