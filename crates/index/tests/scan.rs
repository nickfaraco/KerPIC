//! End-to-end scans of a temporary kerpic home with generated images.

use std::fs;
use std::path::PathBuf;

use image::{Rgb, RgbImage};
use kerpic_core::db;
use kerpic_core::layout::Layout;
use kerpic_core::rusqlite::Connection;
use kerpic_index::{ScanOptions, ScanReport};

struct Home {
    dir: PathBuf,
    layout: Layout,
    conn: Connection,
}

impl Home {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("kerpic-scan-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let layout = Layout::new(&dir);
        layout.init().unwrap();
        let conn = db::open(&layout.db()).unwrap();
        Home { dir, layout, conn }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    /// Write a small JPEG whose content (and size) depends on `seed`.
    fn jpeg(&self, rel: &str, seed: u8) {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let (w, h) = (64 + u32::from(seed), 48);
        RgbImage::from_fn(w, h, |x, y| Rgb([seed, (x * 4) as u8, (y * 5) as u8]))
            .save(&path)
            .unwrap();
    }

    fn write(&self, rel: &str, bytes: &[u8]) {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn scan(&mut self) -> ScanReport {
        kerpic_index::scan(
            &mut self.conn,
            &self.layout,
            &ScanOptions { jobs: Some(2) },
            |_| {},
        )
        .unwrap()
    }

    fn int(&self, sql: &str) -> i64 {
        self.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn text(&self, sql: &str) -> Option<String> {
        self.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// Asset id of the file whose relative path ends with `name`.
    fn asset_of(&self, name: &str) -> i64 {
        self.conn
            .query_row(
                "SELECT asset_id FROM files WHERE rel_path LIKE '%' || ?1",
                [name],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn cache_complete(&self, file: &str) -> bool {
        let hash: Vec<u8> = self
            .conn
            .query_row(
                "SELECT content_hash FROM files WHERE rel_path LIKE '%' || ?1",
                [file],
                |r| r.get(0),
            )
            .unwrap();
        let hash: [u8; 32] = hash.try_into().unwrap();
        self.layout.preview_path(&hash).is_file() && self.layout.thumb_path(&hash).is_file()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn no_errors(report: &ScanReport) {
    assert!(
        report.errors.is_empty(),
        "unexpected errors: {:?}",
        report.errors
    );
}

#[test]
fn first_scan_indexes_and_renders_then_rescan_does_nothing() {
    let mut h = Home::new("first");
    h.jpeg("inbox/IMG_20261102_111500.jpg", 1);
    h.jpeg("inbox/holiday.jpg", 2);
    h.jpeg("library/2026/old.jpg", 3);

    let r = h.scan();
    no_errors(&r);
    assert_eq!(
        (r.files_seen, r.new, r.assets_created, r.indexed, r.rendered),
        (3, 3, 3, 3, 3)
    );
    assert_eq!(
        h.int("SELECT COUNT(*) FROM decisions WHERE state = 'undecided'"),
        3
    );
    assert_eq!(
        h.int("SELECT COUNT(*) FROM assets WHERE indexed_at IS NULL"),
        0
    );
    assert!(h.cache_complete("holiday.jpg"));
    assert_eq!(h.int("SELECT width FROM assets WHERE id = (SELECT asset_id FROM files WHERE rel_path LIKE '%holiday.jpg')"), 66);

    // Capture time fallbacks: the dated name, then the mtime.
    let source = |name: &str| {
        h.text(&format!(
            "SELECT taken_at_source FROM assets WHERE id = (SELECT asset_id FROM files WHERE rel_path LIKE '%{name}')"
        ))
    };
    assert_eq!(
        source("IMG_20261102_111500.jpg").as_deref(),
        Some("filename")
    );
    assert_eq!(source("holiday.jpg").as_deref(), Some("mtime"));

    let r = h.scan();
    no_errors(&r);
    assert_eq!((r.unchanged, r.new, r.indexed, r.rendered), (3, 0, 0, 0));
}

#[test]
fn moved_file_keeps_its_asset_and_decision() {
    let mut h = Home::new("move");
    h.jpeg("inbox/a.jpg", 1);
    h.scan();
    let asset = h.asset_of("a.jpg");
    h.conn
        .execute(
            "UPDATE decisions SET state = 'keep' WHERE asset_id = ?1",
            [asset],
        )
        .unwrap();

    fs::create_dir_all(h.path("library/2026/11")).unwrap();
    fs::rename(h.path("inbox/a.jpg"), h.path("library/2026/11/renamed.jpg")).unwrap();
    let r = h.scan();
    no_errors(&r);
    assert_eq!((r.moved, r.new, r.missing, r.rendered), (1, 0, 0, 0));
    assert_eq!(h.asset_of("renamed.jpg"), asset);
    assert_eq!(
        h.text("SELECT state FROM decisions").as_deref(),
        Some("keep")
    );
    assert_eq!(
        h.text("SELECT r.kind FROM files f JOIN roots r ON r.id = f.root_id")
            .as_deref(),
        Some("library")
    );
}

#[test]
fn deleted_file_goes_missing_and_is_reattached_when_it_comes_back() {
    let mut h = Home::new("missing");
    h.jpeg("inbox/a.jpg", 1);
    h.scan();
    let bytes = fs::read(h.path("inbox/a.jpg")).unwrap();
    let asset = h.asset_of("a.jpg");

    fs::remove_file(h.path("inbox/a.jpg")).unwrap();
    let r = h.scan();
    assert_eq!(r.missing, 1);
    assert_eq!(
        h.text("SELECT state FROM files").as_deref(),
        Some("missing")
    );

    h.write("inbox/restored/a-copy.jpg", &bytes);
    let r = h.scan();
    assert_eq!((r.moved, r.new), (1, 0));
    assert_eq!(h.asset_of("a-copy.jpg"), asset);
    assert_eq!(
        h.text("SELECT state FROM files").as_deref(),
        Some("present")
    );
}

#[test]
fn changed_content_is_rehashed_and_rerendered() {
    let mut h = Home::new("changed");
    h.jpeg("inbox/a.jpg", 1);
    h.scan();
    let asset = h.asset_of("a.jpg");

    h.jpeg("inbox/a.jpg", 9);
    let r = h.scan();
    no_errors(&r);
    assert_eq!((r.changed, r.indexed, r.rendered), (1, 1, 1));
    assert_eq!(h.asset_of("a.jpg"), asset);
    assert!(h.cache_complete("a.jpg"));
}

#[test]
fn raw_jpeg_and_sidecar_become_one_asset() {
    let mut h = Home::new("pair");
    h.jpeg("inbox/IMG_0001.JPG", 1);
    h.write("inbox/IMG_0001.DNG", b"not really a raw file");
    h.write("inbox/IMG_0001.xmp", b"<x:xmpmeta/>");
    h.write("inbox/lonely.xmp", b"<x:xmpmeta/>");

    let r = h.scan();
    no_errors(&r);
    assert_eq!((r.assets_created, r.new, r.rendered), (1, 3, 1));
    let roles = |name: &str| {
        h.text(&format!(
            "SELECT role FROM files WHERE rel_path = 'IMG_0001.{name}'"
        ))
    };
    assert_eq!(roles("JPG").as_deref(), Some("primary"));
    assert_eq!(roles("DNG").as_deref(), Some("raw"));
    assert_eq!(roles("xmp").as_deref(), Some("sidecar"));
    assert_eq!(
        h.int("SELECT COUNT(*) FROM files WHERE rel_path = 'lonely.xmp'"),
        0
    );
}

#[test]
fn jpeg_arriving_next_to_raw_only_asset_becomes_primary() {
    let mut h = Home::new("late-jpeg");
    h.write("inbox/IMG_0002.DNG", b"not really a raw file");
    let r = h.scan();
    assert_eq!(r.assets_created, 1);
    assert_eq!(r.errors.len(), 1, "the fake RAW cannot be rendered");
    let asset = h.asset_of("IMG_0002.DNG");

    h.jpeg("inbox/IMG_0002.jpg", 2);
    let r = h.scan();
    no_errors(&r);
    assert_eq!(
        (r.assets_created, r.new, r.indexed, r.rendered),
        (0, 1, 1, 1)
    );
    assert_eq!(h.asset_of("IMG_0002.jpg"), asset);
    assert_eq!(
        h.text("SELECT role FROM files WHERE rel_path = 'IMG_0002.DNG'")
            .as_deref(),
        Some("raw")
    );
    assert_eq!(
        h.text("SELECT role FROM files WHERE rel_path = 'IMG_0002.jpg'")
            .as_deref(),
        Some("primary")
    );
}

#[test]
fn corrupt_file_is_indexed_with_an_error_and_not_retried() {
    let mut h = Home::new("corrupt");
    h.write("inbox/broken.jpg", b"\xFF\xD8 definitely not a whole JPEG");

    let r = h.scan();
    assert_eq!(
        (r.assets_created, r.indexed, r.rendered, r.errors.len()),
        (1, 1, 0, 1)
    );
    assert!(h.text("SELECT error FROM files").is_some());

    let r = h.scan();
    no_errors(&r);
    assert_eq!(r.rendered, 0);
}

#[test]
fn interrupted_indexing_resumes() {
    let mut h = Home::new("resume");
    h.jpeg("inbox/a.jpg", 1);
    h.jpeg("inbox/b.jpg", 2);
    h.scan();
    h.conn
        .execute("UPDATE assets SET indexed_at = NULL", [])
        .unwrap();
    fs::remove_dir_all(h.layout.cache().join("thumbs")).unwrap();

    let r = h.scan();
    no_errors(&r);
    assert_eq!((r.new, r.indexed, r.rendered), (0, 2, 2));
    assert!(h.cache_complete("a.jpg"));
}

#[test]
fn hidden_and_unknown_files_are_ignored() {
    let mut h = Home::new("ignored");
    h.jpeg("inbox/a.jpg", 1);
    h.jpeg("inbox/.trashed-1700000000-b.jpg", 2);
    h.jpeg("inbox/.thumbnails/c.jpg", 3);
    h.write("inbox/notes.txt", b"hi");

    let r = h.scan();
    no_errors(&r);
    assert_eq!(r.files_seen, 1);
}

#[test]
fn missing_root_folder_does_not_mark_its_files_missing() {
    let mut h = Home::new("unplugged");
    h.jpeg("inbox/a.jpg", 1);
    h.jpeg("library/b.jpg", 2);
    h.scan();

    let library = h.path("library");
    let parked = h.dir.join("parked");
    fs::rename(&library, &parked).unwrap();
    let r = h.scan();
    assert_eq!(r.missing, 0);
    assert_eq!(r.errors.len(), 1);
    assert_eq!(
        r.errors[0].0,
        fs::canonicalize(&h.dir).unwrap().join("library")
    );
    assert_eq!(
        h.int("SELECT COUNT(*) FROM files WHERE state = 'present'"),
        2
    );

    fs::rename(&parked, &library).unwrap();
    let r = h.scan();
    no_errors(&r);
    assert_eq!(r.unchanged, 2);
}

#[test]
fn identical_copies_form_a_duplicate_group_with_the_library_copy_first() {
    let mut h = Home::new("duplicates");
    h.jpeg("inbox/IMG_1.jpg", 1);
    let bytes = fs::read(h.path("inbox/IMG_1.jpg")).unwrap();
    h.write("library/2026/IMG_1.jpg", &bytes);
    h.jpeg("inbox/other.jpg", 2);

    let r = h.scan();
    no_errors(&r);
    assert_eq!(
        (r.groups.duplicate_groups, r.groups.duplicate_extra_copies),
        (1, 1)
    );
    assert_eq!(r.rendered, 2, "identical content is rendered once");

    // (The two generated pictures also look alike, so a "similar" group exists too.)
    let groups =
        kerpic_core::store::list_groups(&h.conn, Some(kerpic_core::model::GroupKind::Duplicate))
            .unwrap();
    assert_eq!(groups.len(), 1);
    let paths: Vec<&str> = groups[0]
        .members
        .iter()
        .map(|m| m.rel_path.as_str())
        .collect();
    assert_eq!(paths, ["2026/IMG_1.jpg", "IMG_1.jpg"]);

    // Deleting the extra copy dissolves the group on the next scan.
    fs::remove_file(h.path("inbox/IMG_1.jpg")).unwrap();
    let r = h.scan();
    assert_eq!(r.groups.duplicate_groups, 0);
}

/// A detailed scene (stripes over a gradient), optionally blurred.
fn scene(h: &Home, rel: &str, blur: f32) {
    let path = h.path(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let img = RgbImage::from_fn(320, 240, |x, y| {
        let stripe = if ((x + y) / 5) % 2 == 0 { 90 } else { 0 };
        Rgb([(x / 2 + stripe) as u8, (y / 2) as u8, stripe as u8])
    });
    let img = if blur > 0.0 {
        image::imageops::blur(&img, blur)
    } else {
        img
    };
    img.save(&path).unwrap();
}

#[test]
fn bursts_suggest_the_sharpest_shot() {
    let mut h = Home::new("sharpest");
    scene(&h, "inbox/IMG_20261102_120000.jpg", 2.5); // blurred, first in time
    scene(&h, "inbox/IMG_20261102_120001.jpg", 0.0); // sharp

    let r = h.scan();
    no_errors(&r);
    assert_eq!((r.groups.burst_groups, r.analyzed), (1, 2));
    let sharp = h.asset_of("IMG_20261102_120001.jpg");
    let groups = kerpic_core::query::groups(&h.conn, None).unwrap();
    assert_eq!(groups[0].suggested.map(|a| a.0), Some(sharp));
    assert_eq!(groups[0].assets.len(), 2);
    assert_eq!(
        groups[0].assets[0].0,
        h.asset_of("IMG_20261102_120000.jpg"),
        "listed in time order"
    );
}

#[test]
fn missing_analysis_is_backfilled_from_cached_previews() {
    let mut h = Home::new("backfill");
    h.jpeg("inbox/a.jpg", 1);
    h.jpeg("inbox/b.jpg", 2);
    h.scan();
    h.conn
        .execute("UPDATE assets SET phash = NULL, blur_score = NULL", [])
        .unwrap();

    let r = h.scan();
    no_errors(&r);
    assert_eq!((r.analyzed, r.rendered, r.indexed), (2, 0, 0));
    assert_eq!(
        h.int("SELECT COUNT(*) FROM assets WHERE phash IS NOT NULL AND blur_score > 0"),
        2
    );

    let r = h.scan();
    assert_eq!(r.analyzed, 0, "nothing left to backfill");
}
