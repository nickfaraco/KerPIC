//! Video frames via the `ffmpeg` command-line tool (optional at runtime).

use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use image::DynamicImage;

use crate::{Error, Result};

/// Grab one frame: 1 s in (skipping fade-ins/black first frames) unless the clip is shorter.
/// ffmpeg applies the video's rotation metadata itself.
pub fn frame(path: &Path, duration_ms: Option<u64>) -> Result<DynamicImage> {
    let seek = if duration_ms.is_some_and(|ms| ms >= 2_000) {
        "1"
    } else {
        "0"
    };
    let output = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-ss", seek, "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "image2pipe", "-vcodec", "png", "-"])
        .output();

    let output = match output {
        Ok(output) => output,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(Error::NoPreview("ffmpeg not found on PATH".into()));
        }
        Err(source) => {
            return Err(Error::Io {
                path: "ffmpeg".into(),
                source,
            });
        }
    };
    if !output.status.success() || output.stdout.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(Error::Decode(format!("ffmpeg: {}", stderr.trim())));
    }
    Ok(image::load_from_memory_with_format(
        &output.stdout,
        image::ImageFormat::Png,
    )?)
}
