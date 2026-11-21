//! Choosing an asset's capture time: metadata, then file name, then mtime.
//! Convention (ARCHITECTURE.md §5): the true UTC instant when the offset is known,
//! otherwise wall-clock time stored as if it were UTC with no offset.

use chrono::{DateTime, Local};
use kerpic_core::model::TimeSource;
use kerpic_media::meta::{self, Metadata};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Taken {
    pub ms: Option<i64>,
    pub offset_min: Option<i32>,
    pub source: Option<TimeSource>,
}

pub(crate) fn resolve(metadata: &Metadata, file_name: &str, mtime_ns: i64) -> Taken {
    if let Some(t) = metadata.taken_at {
        let ms = t
            .unix_ms()
            .unwrap_or_else(|| t.local().and_utc().timestamp_millis());
        return Taken {
            ms: Some(ms),
            offset_min: t.utc_offset_minutes(),
            source: Some(TimeSource::Metadata),
        };
    }
    if let Some(local) = meta::time_from_filename(file_name) {
        return Taken {
            ms: Some(local.and_utc().timestamp_millis()),
            offset_min: None,
            source: Some(TimeSource::Filename),
        };
    }
    if mtime_ns > 0 {
        let ms = mtime_ns / 1_000_000;
        // The mtime is an exact instant; record the offset of this machine at that time.
        let offset_min = DateTime::from_timestamp_millis(ms)
            .map(|utc| utc.with_timezone(&Local).offset().local_minus_utc() / 60);
        return Taken {
            ms: Some(ms),
            offset_min,
            source: Some(TimeSource::Mtime),
        };
    }
    Taken::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDateTime;
    use kerpic_media::CaptureTime;

    fn naive(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    #[test]
    fn metadata_wins() {
        let aware = DateTime::parse_from_rfc3339("2026-11-02T11:15:00+01:00").unwrap();
        let meta = Metadata {
            taken_at: Some(CaptureTime::Aware(aware)),
            ..Default::default()
        };
        let t = resolve(&meta, "IMG_20200101_000000.jpg", 1);
        assert_eq!(
            t,
            Taken {
                ms: Some(aware.timestamp_millis()),
                offset_min: Some(60),
                source: Some(TimeSource::Metadata)
            }
        );
    }

    #[test]
    fn local_metadata_is_stored_as_wall_clock() {
        let meta = Metadata {
            taken_at: Some(CaptureTime::Local(naive("2026-11-02 11:15:00"))),
            ..Default::default()
        };
        let t = resolve(&meta, "x.jpg", 1);
        assert_eq!(
            t.ms,
            Some(naive("2026-11-02 11:15:00").and_utc().timestamp_millis())
        );
        assert_eq!(t.offset_min, None);
    }

    #[test]
    fn falls_back_to_file_name_then_mtime() {
        let none = Metadata::default();
        let t = resolve(&none, "Screenshot_2026-11-02-11-15-00.png", 1);
        assert_eq!(t.source, Some(TimeSource::Filename));
        assert_eq!(
            t.ms,
            Some(naive("2026-11-02 11:15:00").and_utc().timestamp_millis())
        );

        let t = resolve(&none, "holiday.png", 1_793_614_500_000_000_000);
        assert_eq!(
            (t.ms, t.source),
            (Some(1_793_614_500_000), Some(TimeSource::Mtime))
        );
        assert!(t.offset_min.is_some());

        assert_eq!(resolve(&none, "holiday.png", 0), Taken::default());
    }
}
