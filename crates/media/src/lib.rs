//! kerpic-media: everything that reads image/video bytes.
//!
//! Format detection, EXIF, decoding, thumbnails and hashing live here so that
//! `kerpic-core` stays free of heavy native dependencies.

use std::path::Path;
use std::time::Duration;

/// File formats kerpic understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Jpeg,
    Heif,
    Avif,
    Png,
    Webp,
    /// Camera RAW (DNG, CR2/CR3, NEF, ARW, RAF, ORF, RW2, …).
    Raw,
    Mp4,
    Mov,
    /// XMP sidecar.
    Xmp,
}

impl Format {
    /// Detect the format from the file extension (case-insensitive).
    /// Content sniffing can come later if extensions turn out to be unreliable.
    pub fn from_path(path: &Path) -> Option<Format> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "jpg" | "jpeg" => Format::Jpeg,
            "heic" | "heif" => Format::Heif,
            "avif" => Format::Avif,
            "png" => Format::Png,
            "webp" => Format::Webp,
            "dng" | "cr2" | "cr3" | "nef" | "arw" | "raf" | "orf" | "rw2" | "pef" | "srw" => {
                Format::Raw
            }
            "mp4" => Format::Mp4,
            "mov" => Format::Mov,
            "xmp" => Format::Xmp,
            _ => return None,
        })
    }

    /// Value stored in `files.format`.
    pub fn as_str(self) -> &'static str {
        match self {
            Format::Jpeg => "jpeg",
            Format::Heif => "heif",
            Format::Avif => "avif",
            Format::Png => "png",
            Format::Webp => "webp",
            Format::Raw => "raw",
            Format::Mp4 => "mp4",
            Format::Mov => "mov",
            Format::Xmp => "xmp",
        }
    }

    pub fn is_video(self) -> bool {
        matches!(self, Format::Mp4 | Format::Mov)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("unsupported file type: {0}")]
    Unsupported(String),
    #[error("not implemented yet: {0}")]
    NotImplemented(&'static str),
}

/// What `probe` learns about a single file (Phase 0 spike).
#[derive(Debug)]
pub struct Probe {
    pub format: Format,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// EXIF DateTimeOriginal, as Unix ms, if present.
    pub taken_at_ms: Option<i64>,
    pub camera: Option<String>,
    pub timings: Timings,
}

#[derive(Debug, Default)]
pub struct Timings {
    pub exif: Duration,
    pub decode: Duration,
    pub resize: Duration,
    pub hash: Duration,
}

/// Phase 0 spike: read metadata, decode, build a thumbnail and hash one file,
/// timing each step.
///
/// 🦀 Phase 0 exercise. Suggested crates: `nom-exif` (EXIF for JPEG/HEIC/MP4),
///    `image` (decode), `fast_image_resize` (resize), `blake3` (hash),
///    `libheif-rs` (HEIC, behind a `heic` feature), `rawler` (RAW previews).
pub fn probe(path: &Path) -> Result<Probe, Error> {
    let _format =
        Format::from_path(path).ok_or_else(|| Error::Unsupported(path.display().to_string()))?;
    Err(Error::NotImplemented("kerpic_media::probe (Phase 0)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_formats_case_insensitively() {
        assert_eq!(
            Format::from_path(Path::new("PXL_2026.MP.jpg")),
            Some(Format::Jpeg)
        );
        assert_eq!(
            Format::from_path(Path::new("IMG_1.HEIC")),
            Some(Format::Heif)
        );
        assert_eq!(Format::from_path(Path::new("DSC_1.NEF")), Some(Format::Raw));
        assert_eq!(Format::from_path(Path::new("notes.txt")), None);
        assert_eq!(Format::from_path(Path::new("no_extension")), None);
    }
}
