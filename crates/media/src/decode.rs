//! Turning a file into pixels for previews. Originals are never modified.

use std::path::Path;

use image::DynamicImage;
use image::metadata::Orientation;

use crate::meta::Metadata;
use crate::{Error, Format, Result};

#[cfg(feature = "heic")]
mod heif;
#[cfg(feature = "raw")]
mod raw;
mod video;

/// Where the preview pixels came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewSource {
    /// The image itself, fully decoded.
    Decoded,
    /// HEIF/AVIF primary image, decoded by libheif.
    HeifPrimary,
    /// Full-size JPEG embedded in a RAW file.
    RawEmbeddedFull,
    /// Smaller preview JPEG embedded in a RAW file.
    RawEmbeddedPreview,
    /// A frame grabbed from a video with ffmpeg.
    VideoFrame,
}

impl PreviewSource {
    pub fn describe(self) -> &'static str {
        match self {
            PreviewSource::Decoded => "decoded",
            PreviewSource::HeifPrimary => "libheif primary image",
            PreviewSource::RawEmbeddedFull => "RAW embedded full-size JPEG",
            PreviewSource::RawEmbeddedPreview => "RAW embedded preview",
            PreviewSource::VideoFrame => "video frame (ffmpeg)",
        }
    }
}

/// Upright pixels ready to be resized.
#[derive(Debug)]
pub struct Decoded {
    pub image: DynamicImage,
    pub source: PreviewSource,
}

/// Decode a still image held in memory. `meta` provides the EXIF orientation.
pub fn decode_image(bytes: &[u8], format: Format, meta: &Metadata) -> Result<Decoded> {
    if let Some(feature) = format.missing_feature() {
        return Err(Error::FeatureDisabled { format, feature });
    }
    match format {
        Format::Jpeg | Format::Png | Format::Webp => {
            let image_format = match format {
                Format::Jpeg => image::ImageFormat::Jpeg,
                Format::Png => image::ImageFormat::Png,
                _ => image::ImageFormat::WebP,
            };
            let mut image = image::load_from_memory_with_format(bytes, image_format)?;
            orient(&mut image, meta.orientation);
            Ok(Decoded {
                image,
                source: PreviewSource::Decoded,
            })
        }
        // libheif applies the HEIF rotation/mirror transforms itself.
        #[cfg(feature = "heic")]
        Format::Heif | Format::Avif => Ok(Decoded {
            image: heif::decode(bytes)?,
            source: PreviewSource::HeifPrimary,
        }),
        #[cfg(feature = "raw")]
        Format::Raw => raw::decode(bytes, meta.orientation),
        _ => Err(Error::Decode(format!("{format} is not a still image"))),
    }
}

/// Grab a representative frame from a video file.
pub fn decode_video_frame(path: &Path, meta: &Metadata) -> Result<Decoded> {
    Ok(Decoded {
        image: video::frame(path, meta.duration_ms)?,
        source: PreviewSource::VideoFrame,
    })
}

/// Rotate/flip according to the EXIF orientation (1–8).
pub(crate) fn orient(image: &mut DynamicImage, exif_orientation: Option<u8>) {
    if let Some(orientation) = exif_orientation.and_then(Orientation::from_exif) {
        image.apply_orientation(orientation);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbImage};
    use std::io::Cursor;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        RgbImage::new(width, height)
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn applies_exif_orientation() {
        let meta = Metadata {
            orientation: Some(6),
            ..Metadata::default()
        };
        let decoded = decode_image(&png(2, 1), Format::Png, &meta).unwrap();
        assert_eq!((decoded.image.width(), decoded.image.height()), (1, 2));
    }

    #[test]
    fn corrupt_data_is_an_error() {
        assert!(decode_image(b"not a jpeg", Format::Jpeg, &Metadata::default()).is_err());
    }

    #[cfg(not(feature = "heic"))]
    #[test]
    fn heif_without_feature_is_reported() {
        let err = decode_image(b"", Format::Heif, &Metadata::default()).unwrap_err();
        assert!(matches!(
            err,
            Error::FeatureDisabled {
                feature: "heic",
                ..
            }
        ));
    }
}
