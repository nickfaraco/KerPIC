//! Loading a file and turning it into preview + thumbnail JPEGs. Shared by `probe` and
//! the indexer.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::analysis;
use crate::decode::{self, PreviewSource};
use crate::hash::{self, Hash};
use crate::meta::Metadata;
use crate::thumb::{self, PREVIEW_EDGE, PREVIEW_QUALITY, THUMB_EDGE, THUMB_QUALITY};
use crate::{Format, IoResultExt, Result};

/// A file's content hash, plus its bytes for still images.
#[derive(Debug)]
pub struct Loaded {
    /// Whole file for stills (needed for decoding); `None` for videos, which are streamed.
    pub bytes: Option<Vec<u8>>,
    pub hash: Hash,
    pub read_time: Duration,
    pub hash_time: Duration,
}

pub fn read_and_hash(path: &Path, format: Format) -> Result<Loaded> {
    if format.is_video() {
        let (hash, hash_time) = timed(|| hash::hash_file(path));
        return Ok(Loaded {
            bytes: None,
            hash: hash?,
            read_time: Duration::ZERO,
            hash_time,
        });
    }
    let (bytes, read_time) = timed(|| fs::read(path).with_path(path));
    let bytes = bytes?;
    let (hash, hash_time) = timed(|| hash::hash_bytes(&bytes));
    Ok(Loaded {
        bytes: Some(bytes),
        hash,
        read_time,
        hash_time,
    })
}

/// Encoded preview (~2048 px) and thumbnail (~320 px).
#[derive(Debug)]
pub struct Rendered {
    pub source: PreviewSource,
    /// Dimensions of the decoded, upright image.
    pub decoded: (u32, u32),
    pub preview_jpeg: Vec<u8>,
    pub preview: (u32, u32),
    pub thumb_jpeg: Vec<u8>,
    pub thumb: (u32, u32),
    /// Perceptual hash of the preview (see [`crate::analysis::dhash`]).
    pub dhash: u64,
    /// Sharpness of the preview (see [`crate::analysis::sharpness`]).
    pub sharpness: f32,
    pub timings: RenderTimings,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RenderTimings {
    pub decode: Duration,
    pub resize: Duration,
    pub encode: Duration,
}

/// Decode `bytes` (stills) or grab a frame from `path` (videos when `bytes` is `None`),
/// then build the preview and thumbnail JPEGs.
pub fn render(
    path: &Path,
    bytes: Option<&[u8]>,
    format: Format,
    metadata: &Metadata,
) -> Result<Rendered> {
    let mut timings = RenderTimings::default();

    let (decoded, t) = timed(|| match bytes {
        Some(bytes) => decode::decode_image(bytes, format, metadata),
        None => decode::decode_video_frame(path, metadata),
    });
    timings.decode = t;
    let decoded = decoded?;

    // The thumbnail is made from the preview: much cheaper than from the original.
    let (resized, t) = timed(|| -> Result<_> {
        let preview = thumb::resize(&decoded.image, PREVIEW_EDGE)?;
        let small = thumb::resize_rgb(&preview, THUMB_EDGE)?;
        Ok((preview, small))
    });
    timings.resize = t;
    let (preview, small) = resized?;

    let (encoded, t) = timed(|| -> Result<_> {
        Ok((
            thumb::encode_jpeg(&preview, PREVIEW_QUALITY)?,
            thumb::encode_jpeg(&small, THUMB_QUALITY)?,
        ))
    });
    timings.encode = t;
    let (preview_jpeg, thumb_jpeg) = encoded?;

    Ok(Rendered {
        source: decoded.source,
        decoded: (decoded.image.width(), decoded.image.height()),
        preview: preview.dimensions(),
        preview_jpeg,
        thumb: small.dimensions(),
        thumb_jpeg,
        dhash: analysis::dhash(&preview),
        sharpness: analysis::sharpness(&preview),
        timings,
    })
}

/// Full-resolution, upright JPEG of a still image: used to zoom into formats browsers
/// can't show (HEIC, AVIF, RAW).
pub fn render_full(bytes: &[u8], format: Format, metadata: &Metadata) -> Result<Vec<u8>> {
    let decoded = decode::decode_image(bytes, format, metadata)?;
    let rgb = decoded.image.to_rgb8();
    thumb::encode_jpeg(&rgb, FULL_QUALITY)
}

/// JPEG quality of full-resolution zoom renders.
pub const FULL_QUALITY: u8 = 90;

pub(crate) fn timed<T>(f: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let value = f();
    (value, start.elapsed())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbImage};
    use std::io::Cursor;

    #[test]
    fn full_render_keeps_size_and_applies_orientation() {
        let mut png = Vec::new();
        RgbImage::new(30, 20)
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let meta = Metadata {
            orientation: Some(6),
            ..Metadata::default()
        };
        let jpeg = render_full(&png, Format::Png, &meta).unwrap();
        let back = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((back.width(), back.height()), (20, 30));
    }
}
