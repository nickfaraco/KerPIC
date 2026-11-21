//! `kerpic probe`: human-readable report of `kerpic_media::probe`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use kerpic_media::{Format, Probe, hash};

/// Probe every file (directories are expanded one level), print a report per file and,
/// for several files, a summary. Fails if any file could not be fully processed.
pub fn run(inputs: &[PathBuf], out: Option<&Path>) -> Result<()> {
    let files = expand(inputs)?;
    let mut totals = Vec::new();
    let mut failures = 0;

    for file in &files {
        match kerpic_media::probe(file, out) {
            Ok(probe) => {
                print_probe(&probe);
                if probe.preview.is_err() {
                    failures += 1;
                }
                totals.push(probe.timings.total);
            }
            Err(e) => {
                println!("{}\n  error     {e}\n", file.display());
                failures += 1;
            }
        }
    }

    if files.len() > 1 && !totals.is_empty() {
        let sum: Duration = totals.iter().sum();
        let max = totals.iter().max().copied().unwrap_or_default();
        println!(
            "{} files, {} failed · mean {} · max {} · total {}",
            files.len(),
            failures,
            ms(sum / totals.len() as u32),
            ms(max),
            ms(sum),
        );
    }
    if failures > 0 {
        bail!(
            "{failures} of {} files could not be fully probed",
            files.len()
        );
    }
    Ok(())
}

/// Files are taken as given; directories contribute their files with a known
/// extension (not recursive), sorted by name.
fn expand(inputs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for input in inputs {
        if input.is_dir() {
            let mut entries: Vec<PathBuf> = fs::read_dir(input)
                .with_context(|| format!("reading {}", input.display()))?
                .filter_map(|entry| entry.ok().map(|e| e.path()))
                .filter(|p| p.is_file() && Format::from_path(p).is_some_and(|f| f != Format::Xmp))
                .collect();
            entries.sort();
            files.extend(entries);
        } else {
            files.push(input.clone());
        }
    }
    Ok(files)
}

fn print_probe(p: &Probe) {
    let m = &p.metadata;
    let hex = hash::to_hex(&p.hash);
    println!(
        "{}   {}   {}   blake3 {}…{}",
        p.path.display(),
        p.format,
        size(p.file_size),
        &hex[..8],
        &hex[60..]
    );

    let taken = m.taken_at.map_or_else(|| "—".to_owned(), |t| t.to_string());
    println!("  taken     {taken}");
    if let Some(camera) = &m.camera {
        println!("  camera    {camera}");
    }

    let mut line = Vec::new();
    if let (Some(w), Some(h)) = (m.width, m.height) {
        line.push(format!("{w}×{h}"));
    }
    if let Some(o) = m.orientation.filter(|&o| o != 1) {
        line.push(format!("orientation {o}"));
    }
    if let Some(d) = m.duration_ms {
        line.push(format!("duration {:.1} s", d as f64 / 1000.0));
    }
    if let Some((lat, lon)) = m.gps {
        line.push(format!("gps {lat:.5}, {lon:.5}"));
    }
    if !line.is_empty() {
        println!("  info      {}", line.join(" · "));
    }

    let flags: Vec<&str> = [(m.motion_photo, "motion-photo"), (m.ultra_hdr, "ultra-hdr")]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
    if !flags.is_empty() {
        println!("  flags     {}", flags.join(" "));
    }
    for warning in &m.warnings {
        println!("  warning   {warning}");
    }

    match &p.preview {
        Ok(v) => {
            println!(
                "  preview   {} {}×{} → preview {}×{} ({}), thumb {}×{} ({})",
                v.source.describe(),
                v.decoded.0,
                v.decoded.1,
                v.preview.0,
                v.preview.1,
                size(v.preview_bytes as u64),
                v.thumb.0,
                v.thumb.1,
                size(v.thumb_bytes as u64),
            );
            if let Some((preview, thumb)) = &v.written {
                let thumb_name = thumb.file_name().unwrap_or_default().to_string_lossy();
                println!("  written   {}, {thumb_name}", preview.display());
            }
        }
        Err(e) => println!("  preview   FAILED: {e}"),
    }

    let t = &p.timings;
    println!(
        "  timings   read {} · hash {} · meta {} · decode {} · resize {} · encode {} · total {}\n",
        ms(t.read),
        ms(t.hash),
        ms(t.metadata),
        ms(t.decode),
        ms(t.resize),
        ms(t.encode),
        ms(t.total),
    );
}

fn ms(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1000.0;
    if ms < 10.0 {
        format!("{ms:.1} ms")
    } else {
        format!("{ms:.0} ms")
    }
}

pub(crate) fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes_and_durations() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(3_984_588), "3.8 MB");
        assert_eq!(ms(Duration::from_micros(2_345)), "2.3 ms");
        assert_eq!(ms(Duration::from_millis(81)), "81 ms");
    }
}
