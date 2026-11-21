//! Phase 0 spike: run the whole per-file pipeline once and time every step.
//! Phase 1's indexer reuses the same building blocks.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::decode::{self, PreviewSource};
use crate::hash::{self, Hash};
use crate::meta::{self, Metadata};
use crate::thumb::{self, PREVIEW_EDGE, PREVIEW_QUALITY, THUMB_EDGE, THUMB_QUALITY};
use crate::{Error, Format, IoResultExt, Result};

/// Everything learned about one file.
#[derive(Debug)]
pub struct Probe {
    pub path: PathBuf,
    pub format: Format,
    pub file_size: u64,
    pub hash: Hash,
    pub metadata: Metadata,
    /// Building the preview can fail (corrupt file, no ffmpeg, RAW without an embedded
    /// JPEG) while metadata and hash are still useful.
    pub preview: Result<PreviewInfo>,
    pub timings: Timings,
}

#[derive(Debug)]
pub struct PreviewInfo {
    pub source: PreviewSource,
    /// Dimensions of the decoded, upright image.
    pub decoded: (u32, u32),
    pub preview: (u32, u32),
    pub thumb: (u32, u32),
    pub preview_bytes: usize,
    pub thumb_bytes: usize,
    /// (preview, thumbnail) paths, when an output directory was given.
    pub written: Option<(PathBuf, PathBuf)>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Timings {
    pub read: Duration,
    pub hash: Duration,
    pub metadata: Duration,
    pub decode: Duration,
    pub resize: Duration,
    pub encode: Duration,
    pub total: Duration,
}

/// Probe one file. If `out` is given, the preview and thumbnail are written there as
/// `<file name>.preview.jpg` and `<file name>.thumb.jpg`.
pub fn probe(path: &Path, out: Option<&Path>) -> Result<Probe> {
    let start = Instant::now();
    let mut timings = Timings::default();

    let format = Format::from_path(path)
        .filter(|f| *f != Format::Xmp)
        .ok_or_else(|| Error::Unsupported(path.to_owned()))?;
    if let Some(feature) = format.missing_feature() {
        return Err(Error::FeatureDisabled { format, feature });
    }
    let file_size = fs::metadata(path).with_path(path)?.len();

    // Stills are read into memory once (hash + decode); videos are streamed.
    let (bytes, hash) = if format.is_video() {
        let (hash, t) = timed(|| hash::hash_file(path));
        timings.hash = t;
        (None, hash?)
    } else {
        let (bytes, t) = timed(|| fs::read(path).with_path(path));
        timings.read = t;
        let bytes = bytes?;
        let (hash, t) = timed(|| hash::hash_bytes(&bytes));
        timings.hash = t;
        (Some(bytes), hash)
    };

    let (mut metadata, t) = timed(|| meta::read_metadata(path));
    if let (Format::Jpeg, Some(bytes)) = (format, &bytes) {
        metadata.ultra_hdr = meta::is_ultra_hdr(bytes);
    }
    timings.metadata = t;

    let preview = build_preview(path, bytes.as_deref(), format, &metadata, out, &mut timings);
    timings.total = start.elapsed();

    Ok(Probe {
        path: path.to_owned(),
        format,
        file_size,
        hash,
        metadata,
        preview,
        timings,
    })
}

fn build_preview(
    path: &Path,
    bytes: Option<&[u8]>,
    format: Format,
    metadata: &Metadata,
    out: Option<&Path>,
    timings: &mut Timings,
) -> Result<PreviewInfo> {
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

    let written = match out {
        Some(dir) => {
            fs::create_dir_all(dir).with_path(dir)?;
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let preview_path = dir.join(format!("{name}.preview.jpg"));
            let thumb_path = dir.join(format!("{name}.thumb.jpg"));
            fs::write(&preview_path, &preview_jpeg).with_path(&preview_path)?;
            fs::write(&thumb_path, &thumb_jpeg).with_path(&thumb_path)?;
            Some((preview_path, thumb_path))
        }
        None => None,
    };

    Ok(PreviewInfo {
        source: decoded.source,
        decoded: (decoded.image.width(), decoded.image.height()),
        preview: preview.dimensions(),
        thumb: small.dimensions(),
        preview_bytes: preview_jpeg.len(),
        thumb_bytes: thumb_jpeg.len(),
        written,
    })
}

fn timed<T>(f: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let value = f();
    (value, start.elapsed())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kerpic-probe-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn probes_a_jpeg_end_to_end() {
        let dir = temp_dir("jpeg");
        let path = dir.join("IMG_0001.jpg");
        RgbImage::from_fn(3000, 2000, |x, y| {
            Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        })
        .save(&path)
        .unwrap();

        let out = dir.join("out");
        let probe = probe(&path, Some(&out)).unwrap();

        assert_eq!(probe.format, Format::Jpeg);
        assert_eq!(probe.hash, hash::hash_bytes(&fs::read(&path).unwrap()));
        assert!(probe.metadata.taken_at.is_none(), "no EXIF is fine");
        assert!(!probe.metadata.motion_photo && !probe.metadata.ultra_hdr);

        let preview = probe.preview.unwrap();
        assert_eq!(preview.source, PreviewSource::Decoded);
        assert_eq!(preview.decoded, (3000, 2000));
        assert_eq!(preview.preview, (2048, 1365));
        assert_eq!(preview.thumb, (320, 213));
        let (preview_path, thumb_path) = preview.written.unwrap();
        assert!(preview_path.is_file() && thumb_path.is_file());
        assert!(probe.timings.total >= probe.timings.decode);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn corrupt_image_keeps_hash_but_fails_preview() {
        let dir = temp_dir("corrupt");
        let path = dir.join("broken.jpg");
        let data = b"\xFF\xD8 definitely not a whole JPEG";
        fs::write(&path, data).unwrap();

        let probe = probe(&path, None).unwrap();
        assert!(probe.preview.is_err());
        assert_eq!(probe.file_size, data.len() as u64);
        assert_eq!(probe.hash, hash::hash_bytes(data));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unknown_extension_is_unsupported() {
        assert!(matches!(
            probe(Path::new("notes.txt"), None),
            Err(Error::Unsupported(_))
        ));
    }
}
