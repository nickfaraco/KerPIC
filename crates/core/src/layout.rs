//! The on-disk layout of a kerpic home directory (ARCHITECTURE.md §4).

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::IoResultExt;
use crate::model::{ContentHash, RootKind, hash_hex};
use crate::{Result, db};

/// Paths inside a kerpic home directory.
#[derive(Debug, Clone)]
pub struct Layout {
    pub home: PathBuf,
}

impl Layout {
    pub fn new(home: impl Into<PathBuf>) -> Self {
        Self { home: home.into() }
    }

    pub fn db(&self) -> PathBuf {
        self.home.join("kerpic.db")
    }
    pub fn cache(&self) -> PathBuf {
        self.home.join("cache")
    }
    pub fn root(&self, kind: RootKind) -> PathBuf {
        self.home.join(kind.as_str())
    }

    /// `cache/thumbs/ab/abcdef….jpg` (~320 px), keyed by the content hash.
    pub fn thumb_path(&self, hash: &ContentHash) -> PathBuf {
        self.cache_file("thumbs", hash)
    }

    /// `cache/previews/ab/abcdef….jpg` (~2048 px), keyed by the content hash.
    pub fn preview_path(&self, hash: &ContentHash) -> PathBuf {
        self.cache_file("previews", hash)
    }

    /// `cache/full/ab/abcdef….jpg`: full-resolution renders for zooming into formats
    /// browsers can't show (HEIC, RAW). Created on demand, pruned by size.
    pub fn full_path(&self, hash: &ContentHash) -> PathBuf {
        self.cache_file("full", hash)
    }

    fn cache_file(&self, kind: &str, hash: &ContentHash) -> PathBuf {
        let hex = hash_hex(hash);
        self.cache()
            .join(kind)
            .join(&hex[..2])
            .join(format!("{hex}.jpg"))
    }

    /// Create the directory structure and the database, and register the default
    /// roots. Safe to run on an existing home: nothing is overwritten.
    pub fn init(&self) -> Result<()> {
        fs::create_dir_all(&self.home).with_path(&self.home)?;
        let home = fs::canonicalize(&self.home).with_path(&self.home)?;
        let this = Layout::new(home);

        for dir in [this.cache().join("thumbs"), this.cache().join("previews")] {
            fs::create_dir_all(&dir).with_path(&dir)?;
        }

        let conn = db::open(&this.db())?;
        for &kind in RootKind::ALL {
            let dir = this.root(kind);
            fs::create_dir_all(&dir).with_path(&dir)?;
            conn.execute(
                "INSERT OR IGNORE INTO roots (kind, path) VALUES (?1, ?2)",
                (kind.as_str(), dir.to_string_lossy()),
            )?;
        }
        Ok(())
    }

    /// True if `home` looks like an initialized kerpic home.
    pub fn exists(home: &Path) -> bool {
        Layout::new(home).db().is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_is_idempotent() {
        let home = std::env::temp_dir().join(format!("kerpic-test-{}", std::process::id()));
        let layout = Layout::new(&home);
        layout.init().unwrap();
        layout.init().unwrap();

        assert!(Layout::exists(&home));
        for &kind in RootKind::ALL {
            assert!(layout.root(kind).is_dir());
        }
        let conn = db::open(&layout.db()).unwrap();
        let roots: i64 = conn
            .query_row("SELECT COUNT(*) FROM roots", [], |r| r.get(0))
            .unwrap();
        assert_eq!(roots, RootKind::ALL.len() as i64);

        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn cache_paths_are_sharded_by_hash_prefix() {
        let layout = Layout::new("/h");
        let mut hash = [0u8; 32];
        hash[0] = 0xab;
        let thumb = layout.thumb_path(&hash);
        assert!(thumb.starts_with("/h/cache/thumbs/ab"));
        assert_eq!(thumb.file_name().unwrap().len(), 64 + 4);
        assert!(
            layout
                .preview_path(&hash)
                .starts_with("/h/cache/previews/ab")
        );
    }
}
