//! kerpic-media: everything that reads image/video bytes.
//!
//! Format detection, metadata, decoding, thumbnails and hashing live here so that
//! `kerpic-core` stays free of heavy native dependencies.
//!
//! Cargo features: `heic` (HEIC/HEIF/AVIF via system libheif) and `raw` (camera RAW
//! previews via rawler). Both are on by default.

use std::path::PathBuf;

pub mod analysis;
pub mod decode;
pub mod hash;
pub mod meta;
pub mod probe;
pub mod render;
pub mod thumb;

pub use decode::{Decoded, PreviewSource};
pub use hash::Hash;
pub use meta::{CaptureTime, Metadata};
pub use probe::{PreviewInfo, Probe, Timings, probe};
pub use render::{Loaded, Rendered, read_and_hash, render, render_full};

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
    pub fn from_path(path: &std::path::Path) -> Option<Format> {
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

    /// The Cargo feature this format needs, if that feature is disabled in this build.
    pub fn missing_feature(self) -> Option<&'static str> {
        match self {
            Format::Heif | Format::Avif if !cfg!(feature = "heic") => Some("heic"),
            Format::Raw if !cfg!(feature = "raw") => Some("raw"),
            _ => None,
        }
    }
}

impl std::fmt::Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("unsupported file type: {0}")]
    Unsupported(PathBuf),

    #[error("{format} files need the `{feature}` Cargo feature, which is disabled in this build")]
    FeatureDisabled {
        format: Format,
        feature: &'static str,
    },

    #[error("cannot decode: {0}")]
    Decode(String),

    #[error("no preview available: {0}")]
    NoPreview(String),

    #[error(transparent)]
    Image(#[from] image::ImageError),

    #[error("resize failed: {0}")]
    Resize(#[from] fast_image_resize::ResizeError),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Attach the offending path to `std::io::Error`s.
pub(crate) trait IoResultExt<T> {
    fn with_path(self, path: &std::path::Path) -> Result<T>;
}

impl<T> IoResultExt<T> for std::io::Result<T> {
    fn with_path(self, path: &std::path::Path) -> Result<T> {
        self.map_err(|source| Error::Io {
            path: path.to_owned(),
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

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
