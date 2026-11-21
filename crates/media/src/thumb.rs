//! Resizing and JPEG encoding for previews and thumbnails (ARCHITECTURE.md §8).

use std::borrow::Cow;
use std::io::Cursor;

use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, RgbImage};

use crate::Result;

/// Long edge of the loupe/compare preview.
pub const PREVIEW_EDGE: u32 = 2048;
/// Long edge of grid thumbnails.
pub const THUMB_EDGE: u32 = 320;
pub const PREVIEW_QUALITY: u8 = 85;
pub const THUMB_QUALITY: u8 = 80;

/// Dimensions that fit `width × height` inside a `max × max` box, keeping the aspect
/// ratio. Never upscales.
pub fn fit_long_edge(width: u32, height: u32, max: u32) -> (u32, u32) {
    let long = width.max(height);
    if long <= max {
        return (width, height);
    }
    let scale = |short: u32| -> u32 {
        let scaled = (u64::from(short) * u64::from(max) + u64::from(long) / 2) / u64::from(long);
        (scaled as u32).max(1)
    };
    if width >= height {
        (max, scale(height))
    } else {
        (scale(width), max)
    }
}

/// Resize so the long edge is at most `max_edge` (8-bit RGB output, alpha dropped).
pub fn resize(image: &DynamicImage, max_edge: u32) -> Result<RgbImage> {
    let src: Cow<'_, RgbImage> = match image {
        DynamicImage::ImageRgb8(rgb) => Cow::Borrowed(rgb),
        other => Cow::Owned(other.to_rgb8()),
    };
    resize_rgb(&src, max_edge)
}

/// Like [`resize`], for an image that is already 8-bit RGB.
pub fn resize_rgb(src: &RgbImage, max_edge: u32) -> Result<RgbImage> {
    let (width, height) = fit_long_edge(src.width(), src.height(), max_edge);
    if (width, height) == src.dimensions() {
        return Ok(src.clone());
    }

    let mut dst = RgbImage::new(width, height);
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    Resizer::new().resize(src, &mut dst, &options)?;
    Ok(dst)
}

pub fn encode_jpeg(image: &RgbImage, quality: u8) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(Cursor::new(&mut bytes), quality).encode_image(image)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_long_edge() {
        assert_eq!(fit_long_edge(4080, 3072, 2048), (2048, 1542));
        assert_eq!(fit_long_edge(3072, 4080, 2048), (1542, 2048));
        assert_eq!(fit_long_edge(4000, 4000, 320), (320, 320));
        assert_eq!(fit_long_edge(100, 50, 320), (100, 50), "never upscales");
        assert_eq!(
            fit_long_edge(10_000, 1, 320),
            (320, 1),
            "never collapses to 0"
        );
    }

    #[test]
    fn resizes_and_encodes() {
        let image = DynamicImage::ImageRgb8(RgbImage::new(1000, 500));
        let small = resize(&image, 320).unwrap();
        assert_eq!(small.dimensions(), (320, 160));
        let jpeg = encode_jpeg(&small, THUMB_QUALITY).unwrap();
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8], "JPEG magic");
    }
}
