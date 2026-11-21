//! Image analysis for comparing photos: a perceptual hash (are these the same scene?)
//! and a sharpness score (which of these is in focus?). See ARCHITECTURE.md §9.

use image::imageops::{self, FilterType};
use image::{GrayImage, ImageFormat, RgbImage};

use crate::{Result, thumb};

/// Sharpness is measured at this long edge, so photos of different sizes compare fairly.
pub const SHARPNESS_EDGE: u32 = 1024;

/// 64-bit difference hash: shrink to 9×8 grayscale and record, for each of the 8×8 pixel
/// pairs, whether brightness falls from left to right. Similar pictures get hashes a few
/// bits apart (see [`hamming`]), whatever their size or compression.
pub fn dhash(image: &RgbImage) -> u64 {
    let gray = imageops::grayscale(image);
    let small = imageops::resize(&gray, 9, 8, FilterType::Triangle);
    let mut bits = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            bits <<= 1;
            if small.get_pixel(x, y)[0] > small.get_pixel(x + 1, y)[0] {
                bits |= 1;
            }
        }
    }
    bits
}

/// Number of differing bits between two hashes (0 = identical, 64 = opposite).
pub fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Variance of the Laplacian (edge strength) at [`SHARPNESS_EDGE`]: higher = sharper.
/// Only meaningful between photos of the same scene, which is how groups use it.
pub fn sharpness(image: &RgbImage) -> f32 {
    let mut gray = imageops::grayscale(image);
    let (w, h) = thumb::fit_long_edge(gray.width(), gray.height(), SHARPNESS_EDGE);
    if (w, h) != gray.dimensions() {
        gray = imageops::resize(&gray, w, h, FilterType::Triangle);
    }
    laplacian_variance(&gray)
}

fn laplacian_variance(g: &GrayImage) -> f32 {
    let (w, h) = (g.width() as usize, g.height() as usize);
    if w < 3 || h < 3 {
        return 0.0;
    }
    let px = g.as_raw();
    let (mut sum, mut sum_sq, mut n) = (0f64, 0f64, 0f64);
    for y in 1..h - 1 {
        let row = y * w;
        for x in 1..w - 1 {
            let i = row + x;
            let lap = 4.0 * f64::from(px[i])
                - f64::from(px[i - 1])
                - f64::from(px[i + 1])
                - f64::from(px[i - w])
                - f64::from(px[i + w]);
            sum += lap;
            sum_sq += lap * lap;
            n += 1.0;
        }
    }
    let mean = sum / n;
    (sum_sq / n - mean * mean) as f32
}

/// Hash and sharpness of an already-rendered preview JPEG (used to backfill the analysis
/// without decoding the original again).
pub fn analyze_jpeg(jpeg: &[u8]) -> Result<(u64, f32)> {
    let image = image::load_from_memory_with_format(jpeg, ImageFormat::Jpeg)?.to_rgb8();
    Ok((dhash(&image), sharpness(&image)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A detailed test scene: diagonal stripes over a gradient.
    fn scene(w: u32, h: u32, shift: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            let stripe = if ((x + y + shift) / 6).is_multiple_of(2) {
                70
            } else {
                0
            };
            let v = (x * 180 / w + stripe) as u8;
            Rgb([v, (y * 200 / h) as u8, v / 2])
        })
    }

    #[test]
    fn identical_and_resized_images_hash_alike() {
        let a = scene(400, 300, 0);
        assert_eq!(hamming(dhash(&a), dhash(&a)), 0);
        let smaller = imageops::resize(&a, 200, 150, FilterType::Triangle);
        assert!(hamming(dhash(&a), dhash(&smaller)) <= 4);
    }

    #[test]
    fn small_changes_stay_close_and_different_scenes_do_not() {
        let a = scene(400, 300, 0);
        let mut touched = a.clone();
        for x in 100..120 {
            touched.put_pixel(x, 150, Rgb([255, 255, 255]));
        }
        assert!(hamming(dhash(&a), dhash(&touched)) <= 4);

        let mirrored = imageops::flip_horizontal(&a);
        assert!(hamming(dhash(&a), dhash(&mirrored)) > 20);
    }

    #[test]
    fn blur_lowers_sharpness() {
        let sharp = scene(800, 600, 0);
        let blurred = imageops::blur(&sharp, 3.0);
        let (s, b) = (sharpness(&sharp), sharpness(&blurred));
        assert!(s > 3.0 * b, "sharp {s} vs blurred {b}");
        assert_eq!(sharpness(&RgbImage::new(2, 2)), 0.0);
    }

    #[test]
    fn analyze_jpeg_matches_direct_analysis() {
        let image = scene(400, 300, 0);
        let jpeg = thumb::encode_jpeg(&image, 95).unwrap();
        let (hash, sharp) = analyze_jpeg(&jpeg).unwrap();
        assert!(hamming(hash, dhash(&image)) <= 2);
        assert!(sharp > 0.0);
    }
}
