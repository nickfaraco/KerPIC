//! Metadata extraction (EXIF for images, track info for videos) via `nom-exif`.
//!
//! Missing or unreadable metadata is **not** an error: screenshots and messaging-app
//! images often have no EXIF at all. Problems are collected in `Metadata::warnings`.

use std::fmt;
use std::path::Path;

use crate::Format;
use chrono::{DateTime, Datelike, FixedOffset, NaiveDateTime, TimeZone};
use nom_exif::{
    EntryValue, Exif, ExifDateTime, ExifTag, GPSInfo, MediaKind, MediaParser, MediaSource,
    TrackInfo, TrackInfoTag,
};

#[derive(Debug, Clone, Default)]
pub struct Metadata {
    pub taken_at: Option<CaptureTime>,
    /// "Make Model", e.g. "Google Pixel 8".
    pub camera: Option<String>,
    /// Dimensions as recorded in the metadata (before orientation is applied).
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// EXIF orientation, 1–8.
    pub orientation: Option<u8>,
    /// (latitude, longitude) in decimal degrees.
    pub gps: Option<(f64, f64)>,
    /// Videos only.
    pub duration_ms: Option<u64>,
    /// JPEG with an embedded video (Google/Samsung Motion Photo).
    pub motion_photo: bool,
    /// JPEG with an HDR gain map (Ultra HDR).
    pub ultra_hdr: bool,
    pub warnings: Vec<String>,
}

impl Metadata {
    /// Width × height as displayed, i.e. swapped for EXIF orientations 5–8 (90° turns).
    pub fn display_dimensions(&self) -> Option<(u32, u32)> {
        let (w, h) = (self.width?, self.height?);
        Some(if matches!(self.orientation, Some(5..=8)) {
            (h, w)
        } else {
            (w, h)
        })
    }
}

/// When a photo was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureTime {
    /// The file recorded its UTC offset, so the exact instant is known.
    Aware(DateTime<FixedOffset>),
    /// Wall-clock time only (no offset recorded).
    Local(NaiveDateTime),
}

impl CaptureTime {
    /// Unix milliseconds, if the instant is known.
    pub fn unix_ms(&self) -> Option<i64> {
        match self {
            CaptureTime::Aware(dt) => Some(dt.timestamp_millis()),
            CaptureTime::Local(_) => None,
        }
    }

    /// Wall-clock time where the photo was taken.
    pub fn local(&self) -> NaiveDateTime {
        match self {
            CaptureTime::Aware(dt) => dt.naive_local(),
            CaptureTime::Local(dt) => *dt,
        }
    }

    pub fn utc_offset_minutes(&self) -> Option<i32> {
        match self {
            CaptureTime::Aware(dt) => Some(dt.offset().local_minus_utc() / 60),
            CaptureTime::Local(_) => None,
        }
    }
}

impl fmt::Display for CaptureTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CaptureTime::Aware(dt) => write!(f, "{}", dt.format("%Y-%m-%d %H:%M:%S%.3f %:z")),
            CaptureTime::Local(dt) => {
                write!(f, "{} (no UTC offset)", dt.format("%Y-%m-%d %H:%M:%S%.3f"))
            }
        }
    }
}

/// Read metadata from an image or video file. Never fails; see `Metadata::warnings`.
pub fn read_metadata(path: &Path) -> Metadata {
    let mut meta = Metadata::default();
    let mut parser = MediaParser::new();

    let source = match MediaSource::open(path) {
        Ok(source) => source,
        Err(e) => {
            meta.warnings.push(format!("metadata: {e}"));
            return meta;
        }
    };

    match source.kind() {
        MediaKind::Image => match parser.parse_exif(source) {
            Ok(iter) => fill_from_exif(&mut meta, &iter.into()),
            Err(e) => meta.warnings.push(format!("EXIF: {e}")),
        },
        MediaKind::Track => match parser.parse_track(source) {
            Ok(track) => fill_from_track(&mut meta, &track),
            Err(e) => meta.warnings.push(format!("track info: {e}")),
        },
    }
    meta
}

/// [`read_metadata`] plus checks that need the file's bytes (Ultra HDR for JPEG).
pub fn read_metadata_with_bytes(path: &Path, format: Format, bytes: Option<&[u8]>) -> Metadata {
    let mut meta = read_metadata(path);
    if let (Format::Jpeg, Some(bytes)) = (format, bytes) {
        meta.ultra_hdr = is_ultra_hdr(bytes);
    }
    meta
}

/// Ultra HDR JPEGs declare their gain map in XMP with the `hdrgm` namespace.
pub fn is_ultra_hdr(jpeg: &[u8]) -> bool {
    memchr::memmem::find(jpeg, b"hdrgm:Version").is_some()
}

fn fill_from_exif(meta: &mut Metadata, exif: &Exif) {
    let datetime = exif
        .get(ExifTag::DateTimeOriginal)
        .or_else(|| exif.get(ExifTag::CreateDate))
        .and_then(EntryValue::as_datetime);
    if let Some(datetime) = datetime {
        let offset = text(exif.get(ExifTag::OffsetTimeOriginal))
            .or_else(|| text(exif.get(ExifTag::OffsetTime)));
        let subsec = text(exif.get(ExifTag::SubSecTimeOriginal));
        meta.taken_at =
            Some(capture_time(datetime, offset.as_deref(), subsec.as_deref())).filter(is_plausible);
    }

    meta.camera = camera(
        text(exif.get(ExifTag::Make)),
        text(exif.get(ExifTag::Model)),
    );
    meta.width =
        number(exif.get(ExifTag::ExifImageWidth)).or_else(|| number(exif.get(ExifTag::ImageWidth)));
    meta.height = number(exif.get(ExifTag::ExifImageHeight))
        .or_else(|| number(exif.get(ExifTag::ImageHeight)));
    meta.orientation = number(exif.get(ExifTag::Orientation))
        .and_then(|o| u8::try_from(o).ok())
        .filter(|o| (1..=8).contains(o));
    meta.gps = exif.gps_info().and_then(coordinates);
    meta.motion_photo = exif.has_embedded_track();
}

fn fill_from_track(meta: &mut Metadata, track: &TrackInfo) {
    meta.taken_at = track
        .get(TrackInfoTag::CreateDate)
        .and_then(EntryValue::as_datetime)
        .map(|dt| capture_time(dt, None, None))
        .filter(is_plausible);
    meta.camera = camera(
        text(track.get(TrackInfoTag::Make)),
        text(track.get(TrackInfoTag::Model)),
    );
    meta.width = number(track.get(TrackInfoTag::Width));
    meta.height = number(track.get(TrackInfoTag::Height));
    meta.duration_ms = track
        .get(TrackInfoTag::DurationMs)
        .and_then(EntryValue::as_u64);
    meta.gps = track.gps_info().and_then(coordinates);
}

/// Combine an EXIF datetime with the separate offset ("+01:00") and sub-second ("123")
/// tags, when the parser has not already done so.
fn capture_time(datetime: ExifDateTime, offset: Option<&str>, subsec: Option<&str>) -> CaptureTime {
    let mut time = match datetime {
        ExifDateTime::Aware(dt) => CaptureTime::Aware(dt),
        ExifDateTime::Naive(naive) => match offset
            .and_then(parse_offset)
            .and_then(|tz| tz.from_local_datetime(&naive).single())
        {
            Some(dt) => CaptureTime::Aware(dt),
            None => CaptureTime::Local(naive),
        },
    };

    if let Some(millis) = subsec.and_then(parse_subsec_millis) {
        let add = chrono::Duration::milliseconds(millis);
        let has_fraction = time.local().and_utc().timestamp_subsec_nanos() != 0;
        if !has_fraction {
            time = match time {
                CaptureTime::Aware(dt) => CaptureTime::Aware(dt + add),
                CaptureTime::Local(dt) => CaptureTime::Local(dt + add),
            };
        }
    }
    time
}

/// Capture time encoded in a file name, as Android cameras and apps write them:
///
/// | Example | Pattern |
/// |---|---|
/// | `IMG_20261102_111500.jpg`, `VID_20261102_111500.mp4` | `YYYYMMDD_HHMMSS` |
/// | `PXL_20261102_101500123.jpg` | `YYYYMMDD_HHMMSSmmm` |
/// | `Screenshot_2026-11-02-11-15-00-123_com.app.png` | `YYYY-MM-DD-HH-MM-SS[-mmm]` |
/// | `signal-2026-11-02-111500.jpg` | `YYYY-MM-DD-HHMMSS` |
/// | `20261102111500.jpg` | `YYYYMMDDHHMMSS` |
/// | `IMG-20261102-WA0001.jpg` | date only → midnight |
///
/// The result is wall-clock time with no offset. Years outside 1990–2100 are rejected.
pub fn time_from_filename(name: &str) -> Option<NaiveDateTime> {
    let runs: Vec<&str> = name
        .split(|c: char| !c.is_ascii_digit())
        .filter(|r| !r.is_empty())
        .collect();

    for (i, run) in runs.iter().enumerate() {
        let next = |k: usize| runs.get(i + k).copied();
        let found = match run.len() {
            // YYYYMMDD, then optionally HHMMSS[mmm]
            8 => {
                date(&run[..4], &run[4..6], &run[6..8]).map(|d| (d, next(1).and_then(compact_time)))
            }
            // YYYYMMDDHHMMSS[mmm] in one run
            14 | 17 => {
                date(&run[..4], &run[4..6], &run[6..8]).map(|d| (d, compact_time(&run[8..])))
            }
            // YYYY-MM-DD, then HH-MM-SS[-mmm] or HHMMSS[mmm]
            4 => match (next(1), next(2)) {
                (Some(m), Some(d)) if m.len() == 2 && d.len() == 2 => date(run, m, d).map(|day| {
                    let time = match (next(3), next(4), next(5)) {
                        (Some(h), Some(mi), Some(s)) if [h, mi, s].iter().all(|x| x.len() == 2) => {
                            let ms = next(6).filter(|x| x.len() == 3);
                            time(h, mi, s, ms)
                        }
                        (Some(hms), ..) => compact_time(hms),
                        _ => None,
                    };
                    (day, time)
                }),
                _ => None,
            },
            _ => None,
        };
        if let Some((day, time)) = found {
            return Some(day.and_time(time.unwrap_or_default()));
        }
    }
    None
}

fn date(y: &str, m: &str, d: &str) -> Option<chrono::NaiveDate> {
    let year: i32 = y.parse().ok()?;
    if !(1990..=2100).contains(&year) {
        return None;
    }
    chrono::NaiveDate::from_ymd_opt(year, m.parse().ok()?, d.parse().ok()?)
}

/// `HHMMSS` or `HHMMSSmmm`.
fn compact_time(s: &str) -> Option<chrono::NaiveTime> {
    match s.len() {
        6 => time(&s[..2], &s[2..4], &s[4..6], None),
        9 => time(&s[..2], &s[2..4], &s[4..6], Some(&s[6..9])),
        _ => None,
    }
}

fn time(h: &str, m: &str, s: &str, ms: Option<&str>) -> Option<chrono::NaiveTime> {
    let ms: u32 = ms.map_or(Some(0), |ms| ms.parse().ok())?;
    chrono::NaiveTime::from_hms_milli_opt(h.parse().ok()?, m.parse().ok()?, s.parse().ok()?, ms)
}

/// Files without a real date often carry a format's "zero" instead: 1904-01-01 for
/// MP4/MOV, 1970-01-01 for Unix-style timestamps. Treat those as unknown.
fn is_plausible(time: &CaptureTime) -> bool {
    time.local().year() > 1970
}

/// Parse "+01:00", "-05:30" or "Z".
fn parse_offset(s: &str) -> Option<FixedOffset> {
    let s = s.trim();
    if s == "Z" {
        return FixedOffset::east_opt(0);
    }
    let (sign, rest) = match s.as_bytes().first()? {
        b'+' => (1, &s[1..]),
        b'-' => (-1, &s[1..]),
        _ => return None,
    };
    let (h, m) = rest.split_once(':')?;
    let seconds = h.parse::<i32>().ok()? * 3600 + m.parse::<i32>().ok()? * 60;
    FixedOffset::east_opt(sign * seconds)
}

/// EXIF sub-seconds are the decimal digits after the point: "5" = 500 ms, "123" = 123 ms.
fn parse_subsec_millis(s: &str) -> Option<i64> {
    let digits: String = s
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .take(3)
        .collect();
    if digits.is_empty() {
        return None;
    }
    let padded = format!("{digits:0<3}");
    padded.parse().ok()
}

fn camera(make: Option<String>, model: Option<String>) -> Option<String> {
    match (make, model) {
        // Many cameras repeat the make in the model ("Canon" + "Canon EOS R6").
        (Some(make), Some(model)) if model.to_lowercase().starts_with(&make.to_lowercase()) => {
            Some(model)
        }
        (Some(make), Some(model)) => Some(format!("{make} {model}")),
        (make, model) => make.or(model),
    }
}

fn coordinates(gps: &GPSInfo) -> Option<(f64, f64)> {
    let lat = gps.latitude_decimal()?;
    let lon = gps.longitude_decimal()?;
    // Some phones write 0,0 when they have no fix.
    (lat != 0.0 || lon != 0.0).then_some((lat, lon))
}

fn text(value: Option<&EntryValue>) -> Option<String> {
    let s = value?
        .as_str()?
        .trim_matches(|c: char| c.is_whitespace() || c == '\0');
    (!s.is_empty()).then(|| s.to_owned())
}

fn number(value: Option<&EntryValue>) -> Option<u32> {
    let value = value?;
    value
        .as_u32()
        .or_else(|| value.as_u16().map(u32::from))
        .or_else(|| value.as_u64().and_then(|v| u32::try_from(v).ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    #[test]
    fn composes_offset_and_subseconds() {
        let t = capture_time(
            ExifDateTime::Naive(naive("2026-11-02 11:15:00")),
            Some("+01:00"),
            Some("12"),
        );
        assert_eq!(t.to_string(), "2026-11-02 11:15:00.120 +01:00");
        assert_eq!(t.utc_offset_minutes(), Some(60));
        assert_eq!(t.unix_ms(), Some(1_793_614_500_120));
    }

    #[test]
    fn without_offset_time_is_local() {
        let t = capture_time(
            ExifDateTime::Naive(naive("2026-11-02 11:15:00")),
            None,
            None,
        );
        assert_eq!(t.unix_ms(), None);
        assert_eq!(t.local(), naive("2026-11-02 11:15:00"));
    }

    #[test]
    fn container_zero_dates_are_unknown() {
        let epoch_1904 = capture_time(
            ExifDateTime::Naive(naive("1904-01-01 00:00:00")),
            Some("+00:00"),
            None,
        );
        assert!(!is_plausible(&epoch_1904));
        assert!(is_plausible(&capture_time(
            ExifDateTime::Naive(naive("2026-11-02 11:15:00")),
            None,
            None
        )));
    }

    #[test]
    fn parses_offsets() {
        assert_eq!(
            parse_offset("-05:30").unwrap().local_minus_utc(),
            -(5 * 3600 + 30 * 60)
        );
        assert_eq!(parse_offset("Z").unwrap().local_minus_utc(), 0);
        assert!(parse_offset("garbage").is_none());
    }

    #[test]
    fn camera_name_avoids_repeating_make() {
        let s = |v: &str| Some(v.to_owned());
        assert_eq!(
            camera(s("Canon"), s("Canon EOS R6")).as_deref(),
            Some("Canon EOS R6")
        );
        assert_eq!(
            camera(s("Google"), s("Pixel 8")).as_deref(),
            Some("Google Pixel 8")
        );
        assert_eq!(camera(None, s("Pixel 8")).as_deref(), Some("Pixel 8"));
    }

    #[test]
    fn dates_from_android_file_names() {
        let t = |name: &str| {
            time_from_filename(name).map(|t| t.format("%Y-%m-%d %H:%M:%S%.3f").to_string())
        };
        assert_eq!(
            t("IMG_20261102_111500.jpg").as_deref(),
            Some("2026-11-02 11:15:00.000")
        );
        assert_eq!(
            t("VID_20261102_111500.mp4").as_deref(),
            Some("2026-11-02 11:15:00.000")
        );
        assert_eq!(
            t("PXL_20261102_101500123.MP.jpg").as_deref(),
            Some("2026-11-02 10:15:00.123")
        );
        assert_eq!(
            t("Screenshot_2026-11-02-11-15-00-123_com.app.png").as_deref(),
            Some("2026-11-02 11:15:00.123")
        );
        assert_eq!(
            t("Screenshot_2026-11-02-11-15-00_com.app.png").as_deref(),
            Some("2026-11-02 11:15:00.000")
        );
        assert_eq!(
            t("signal-2026-11-02-111500.jpg").as_deref(),
            Some("2026-11-02 11:15:00.000")
        );
        assert_eq!(
            t("20261102111500.jpg").as_deref(),
            Some("2026-11-02 11:15:00.000")
        );
        assert_eq!(
            t("IMG-20261102-WA0001.jpg").as_deref(),
            Some("2026-11-02 00:00:00.000")
        );
        assert_eq!(t("DSC_0001.JPG"), None);
        assert_eq!(t("IMG_99991340_000000.jpg"), None, "invalid date");
        assert_eq!(t("holiday.jpg"), None);
    }

    #[test]
    fn display_dimensions_follow_orientation() {
        let meta = |o| Metadata {
            width: Some(4000),
            height: Some(3000),
            orientation: Some(o),
            ..Default::default()
        };
        assert_eq!(meta(1).display_dimensions(), Some((4000, 3000)));
        assert_eq!(meta(6).display_dimensions(), Some((3000, 4000)));
    }

    #[test]
    fn missing_file_gives_warning_not_error() {
        let meta = read_metadata(Path::new("/definitely/not/here.jpg"));
        assert!(meta.taken_at.is_none());
        assert_eq!(meta.warnings.len(), 1);
    }
}
