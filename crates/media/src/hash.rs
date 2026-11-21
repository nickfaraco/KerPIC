//! Content hashing (BLAKE3). The hash identifies a file's content independently of
//! its path, so decisions and cached thumbnails survive moves and renames.

use std::fs::File;
use std::path::Path;

use crate::{IoResultExt, Result};

/// A 32-byte BLAKE3 digest, as stored in `files.content_hash`.
pub type Hash = [u8; 32];

pub fn hash_bytes(bytes: &[u8]) -> Hash {
    *blake3::hash(bytes).as_bytes()
}

/// Hash a file without loading it into memory (used for videos).
pub fn hash_file(path: &Path) -> Result<Hash> {
    let file = File::open(path).with_path(path)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(file).with_path(path)?;
    Ok(*hasher.finalize().as_bytes())
}

pub fn to_hex(hash: &Hash) -> String {
    blake3::Hash::from_bytes(*hash).to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_and_bytes_hashes_agree() {
        let path = std::env::temp_dir().join(format!("kerpic-hash-{}", std::process::id()));
        std::fs::write(&path, b"kerpic").unwrap();
        assert_eq!(hash_file(&path).unwrap(), hash_bytes(b"kerpic"));
        assert_eq!(to_hex(&hash_bytes(b"kerpic")).len(), 64);
        std::fs::remove_file(&path).unwrap();
    }
}
