//! HEIC/HEIF/AVIF decoding through the system libheif.

use image::{DynamicImage, RgbImage};
use libheif_rs::{ColorSpace, HeifContext, LibHeif, RgbChroma};

use crate::{Error, Result};

pub fn decode(bytes: &[u8]) -> Result<DynamicImage> {
    let err = |e: libheif_rs::HeifError| Error::Decode(format!("libheif: {e}"));

    let context = HeifContext::read_from_bytes(bytes).map_err(err)?;
    let handle = context.primary_image_handle().map_err(err)?;
    // Asking for 8-bit interleaved RGB makes libheif convert 10-bit HDR images too.
    let image = LibHeif::new()
        .decode(&handle, ColorSpace::Rgb(RgbChroma::Rgb), None)
        .map_err(err)?;

    let planes = image.planes();
    let plane = planes
        .interleaved
        .ok_or_else(|| Error::Decode("libheif returned no interleaved RGB plane".into()))?;
    if plane.storage_bits_per_pixel != 24 {
        return Err(Error::Decode(format!(
            "unexpected HEIF pixel layout: {} bits per pixel",
            plane.storage_bits_per_pixel
        )));
    }

    // Rows may be padded: copy `width * 3` bytes out of every `stride`.
    let row = plane.width as usize * 3;
    let mut pixels = Vec::with_capacity(row * plane.height as usize);
    for line in plane.data.chunks(plane.stride).take(plane.height as usize) {
        pixels.extend_from_slice(&line[..row]);
    }
    RgbImage::from_raw(plane.width, plane.height, pixels)
        .map(DynamicImage::ImageRgb8)
        .ok_or_else(|| Error::Decode("HEIF plane size mismatch".into()))
}
