//! API tests against a real temporary home (scanned generated JPEGs).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use image::{Rgb, RgbImage};
use kerpic_core::layout::Layout;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::{AppState, router};

static HOMES: AtomicUsize = AtomicUsize::new(0);

struct Home {
    dir: PathBuf,
    app: Router,
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A scanned home with one JPEG per name (names may repeat content via `copies`).
fn home(names: &[&str], copies: &[(&str, &str)]) -> Home {
    let n = HOMES.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("kerpic-api-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let layout = Layout::new(&dir);
    layout.init().unwrap();
    for (i, name) in names.iter().enumerate() {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        RgbImage::from_fn(40 + i as u32, 30, |x, _| Rgb([i as u8 * 40, x as u8, 0]))
            .save(&path)
            .unwrap();
    }
    for (from, to) in copies {
        let to = dir.join(to);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(dir.join(from), to).unwrap();
    }
    let mut conn = kerpic_core::db::open(&layout.db()).unwrap();
    kerpic_index::scan(
        &mut conn,
        &layout,
        &kerpic_index::ScanOptions { jobs: Some(1) },
        |_| {},
    )
    .unwrap();
    let state = Arc::new(AppState {
        layout,
        db: Mutex::new(conn),
        jobs: tokio::sync::Mutex::new(()),
        full_cache_bytes: 64 * 1024 * 1024,
        scan_jobs: Some(2),
    });
    Home {
        dir,
        app: router(state),
    }
}

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("not JSON ({e}): {}", String::from_utf8_lossy(&self.body)))
    }
    fn header(&self, name: header::HeaderName) -> &str {
        self.headers.get(name).map_or("", |v| v.to_str().unwrap())
    }
}

async fn call(h: &Home, method: Method, uri: &str, body: Option<Value>) -> Reply {
    let mut request = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(json) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(json.to_string())
        }
        None => Body::empty(),
    };
    let response = h
        .app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    Reply {
        status,
        headers,
        body,
    }
}

async fn get(h: &Home, uri: &str) -> Reply {
    call(h, Method::GET, uri, None).await
}

async fn post(h: &Home, uri: &str, body: Value) -> Reply {
    call(h, Method::POST, uri, Some(body)).await
}

fn ids(page: &Value) -> Vec<i64> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_i64().unwrap())
        .collect()
}

#[tokio::test]
async fn health_answers() {
    let h = home(&[], &[]);
    let r = get(&h, "/api/health").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["ok"], true);
}

#[tokio::test]
async fn lists_and_pages_assets() {
    let h = home(&["inbox/a.jpg", "inbox/b.jpg", "inbox/c.jpg"], &[]);
    let all = get(&h, "/api/assets").await;
    assert_eq!(all.status, StatusCode::OK);
    let all = all.json();
    assert_eq!(ids(&all).len(), 3);
    assert_eq!(all["items"][0]["state"], "undecided");
    assert_eq!(all["items"][0]["location"], "inbox");
    assert_eq!(all["items"][0]["hash"].as_str().unwrap().len(), 64);

    let first = get(&h, "/api/assets?limit=2").await.json();
    let next = first["next"].as_str().unwrap();
    let second = get(&h, &format!("/api/assets?limit=2&after={next}"))
        .await
        .json();
    assert_eq!([ids(&first), ids(&second)].concat(), ids(&all));
    assert!(second["next"].is_null());

    assert_eq!(
        ids(&get(&h, "/api/assets?state=keep").await.json()),
        Vec::<i64>::new()
    );
    assert_eq!(
        get(&h, "/api/assets?state=maybe").await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&h, "/api/assets?after=nonsense").await.status,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn decisions_undo_and_redo() {
    let h = home(&["inbox/a.jpg", "inbox/b.jpg"], &[]);
    let id = ids(&get(&h, "/api/assets").await.json())[0];

    let r = post(
        &h,
        "/api/decisions",
        json!({ "changes": [{ "asset": id, "state": "keep", "rating": 4 }] }),
    )
    .await
    .json();
    assert_eq!(
        r["decisions"][0],
        json!({ "asset": id, "state": "keep", "picked": false, "rating": 4 })
    );
    assert!(r["batch"].is_i64());
    assert_eq!(
        get(&h, &format!("/api/assets/{id}")).await.json()["state"],
        "keep"
    );

    let undone = post(&h, "/api/undo", json!({})).await.json();
    assert_eq!(undone["decisions"][0]["state"], "undecided");
    assert!(post(&h, "/api/undo", json!({})).await.json()["batch"].is_null());
    let redone = post(&h, "/api/redo", json!({})).await.json();
    assert_eq!(redone["decisions"][0]["state"], "keep");

    let clear = post(
        &h,
        "/api/decisions",
        json!({ "changes": [{ "asset": id, "rating": 0 }] }),
    )
    .await
    .json();
    assert_eq!(clear["decisions"][0]["rating"], Value::Null);

    let bad = post(
        &h,
        "/api/decisions",
        json!({ "changes": [{ "asset": id, "rating": 9 }] }),
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert!(bad.json()["error"].as_str().unwrap().contains("rating"));
    let unknown = post(
        &h,
        "/api/decisions",
        json!({ "changes": [{ "asset": 999, "state": "keep" }] }),
    )
    .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn serves_previews_thumbnails_and_originals() {
    let h = home(&["inbox/a.jpg"], &[]);
    let asset = &get(&h, "/api/assets").await.json()["items"][0];
    let hash = asset["hash"].as_str().unwrap();

    for kind in ["thumb", "preview"] {
        let r = get(&h, &format!("/api/{kind}/{hash}")).await;
        assert_eq!(r.status, StatusCode::OK);
        assert_eq!(r.header(header::CONTENT_TYPE), "image/jpeg");
        assert!(r.header(header::CACHE_CONTROL).contains("immutable"));
        assert_eq!(&r.body[..2], &[0xFF, 0xD8]);
    }
    assert_eq!(
        get(&h, "/api/thumb/not-a-hash").await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&h, &format!("/api/thumb/{}", "0".repeat(64)))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    let original = get(&h, &format!("/api/assets/{}/original", asset["id"])).await;
    assert_eq!(original.status, StatusCode::OK);
    assert_eq!(original.body, fs::read(h.dir.join("inbox/a.jpg")).unwrap());
    assert_eq!(
        get(&h, "/api/assets/999/original").await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn pick_in_a_duplicate_group() {
    let h = home(&["inbox/a.jpg"], &[("inbox/a.jpg", "library/2026/a.jpg")]);
    let groups = get(&h, "/api/groups?kind=duplicate").await.json();
    let group = &groups[0];
    let (keeper, copy) = (
        group["assets"][0].as_i64().unwrap(),
        group["assets"][1].as_i64().unwrap(),
    );

    let r = post(
        &h,
        &format!("/api/groups/{}/pick", group["id"]),
        json!({ "asset": copy }),
    )
    .await
    .json();
    let state_of = |id: i64| {
        r["decisions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["asset"] == id)
            .unwrap()["state"]
            .clone()
    };
    assert_eq!(
        (state_of(copy), state_of(keeper)),
        (json!("keep"), json!("reject"))
    );

    let wrong = post(
        &h,
        &format!("/api/groups/{}/pick", group["id"]),
        json!({ "asset": 999 }),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn apply_and_undo_through_the_api() {
    let h = home(
        &[
            "inbox/IMG_20261102_111500.jpg",
            "inbox/bad.jpg",
            "inbox/later.jpg",
        ],
        &[],
    );
    let page = get(&h, "/api/assets").await.json();
    let id_of = |name: &str| {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["path"] == name)
            .unwrap()["id"]
            .clone()
    };
    post(
        &h,
        "/api/decisions",
        json!({ "changes": [
            { "asset": id_of("IMG_20261102_111500.jpg"), "state": "keep" },
            { "asset": id_of("bad.jpg"), "state": "reject" },
        ]}),
    )
    .await;

    let plan = get(&h, "/api/apply/plan").await.json();
    assert_eq!(
        (plan["keep_assets"].as_u64(), plan["reject_assets"].as_u64()),
        (Some(1), Some(1))
    );
    let op = plan["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["from"] == "inbox/IMG_20261102_111500.jpg")
        .unwrap();
    assert_eq!(op["to"], "library/2026/2026-11-02/IMG_20261102_111500.jpg");

    let applied = post(&h, "/api/apply", json!({})).await.json();
    assert_eq!(
        (
            applied["done"].as_u64(),
            applied["failed"].as_array().unwrap().len()
        ),
        (Some(2), 0)
    );
    assert!(
        h.dir
            .join("library/2026/2026-11-02/IMG_20261102_111500.jpg")
            .is_file()
    );

    let summary = get(&h, "/api/summary").await.json();
    assert_eq!(
        (
            summary["inbox"].as_i64(),
            summary["library"].as_i64(),
            summary["trash"].as_i64()
        ),
        (Some(1), Some(1), Some(1))
    );
    assert_eq!(summary["undoable_apply"],
        json!({ "id": applied["apply_id"], "files": 2 })
    );
    assert_eq!(
        ids(&get(&h, "/api/assets?location=trash").await.json()),
        [id_of("bad.jpg").as_i64().unwrap()]
    );

    let undone = post(&h, "/api/apply/undo", json!({})).await.json();
    assert_eq!(undone["done"].as_u64(), Some(2));
    assert!(h.dir.join("inbox/bad.jpg").is_file());
    assert!(
        post(&h, "/api/apply/undo", json!({}))
            .await
            .json()
            .is_null()
    );

    let rescan = post(&h, "/api/scan", json!({})).await.json();
    assert_eq!(
        (rescan["unchanged"].as_u64(), rescan["new"].as_u64()),
        (Some(3), Some(0))
    );
}

#[tokio::test]
async fn unknown_api_paths_are_json_404_and_other_paths_get_the_ui() {
    let h = home(&[], &[]);
    let r = get(&h, "/api/nope").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert!(r.json()["error"].is_string());

    let ui = get(&h, "/some/client/route").await;
    assert_eq!(ui.status, StatusCode::OK);
    assert!(ui.header(header::CONTENT_TYPE).starts_with("text/html"));
}

#[tokio::test]
async fn full_resolution_and_group_detail() {
    let h = home(&["inbox/a.jpg"], &[("inbox/a.jpg", "library/2026/a.jpg")]);
    let asset = &get(&h, "/api/assets").await.json()["items"][0];

    let full = get(&h, &format!("/api/assets/{}/full", asset["id"])).await;
    assert_eq!(full.status, StatusCode::OK);
    assert_eq!(full.body, fs::read(h.dir.join("inbox/a.jpg")).unwrap());
    assert_eq!(
        get(&h, "/api/assets/999/full").await.status,
        StatusCode::NOT_FOUND
    );

    let group_id = get(&h, "/api/groups?kind=duplicate").await.json()[0]["id"].clone();
    let detail = get(&h, &format!("/api/groups/{group_id}")).await.json();
    assert_eq!(detail["kind"], "duplicate");
    let members = detail["members"].as_array().unwrap();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0]["distance"], 0, "identical copies");
    assert!(members[0]["sharpness"].as_f64().unwrap() > 0.0);
    assert!(members.iter().any(|m| m["rank"] == 0));
    assert_eq!(
        get(&h, "/api/groups/999").await.status,
        StatusCode::NOT_FOUND
    );
}

async fn upload(h: &Home, name: &str, mtime: Option<i64>, bytes: Vec<u8>) -> Reply {
    let mut uri = format!("/api/upload?name={name}");
    if let Some(ms) = mtime {
        uri.push_str(&format!("&mtime={ms}"));
    }
    let request = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(bytes))
        .unwrap();
    let response = h.app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.into_body().collect().await.unwrap().to_bytes().to_vec();
    Reply { status, headers, body }
}

fn jpeg(h: &Home, seed: u8) -> Vec<u8> {
    let path = h.dir.join(format!("gen-{seed}.jpg"));
    RgbImage::from_fn(50, 40, |x, y| Rgb([seed, x as u8, y as u8])).save(&path).unwrap();
    let bytes = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    bytes
}

#[tokio::test]
async fn uploads_land_in_the_inbox_once() {
    let h = home(&["inbox/IMG_1.jpg"], &[]);
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();

    // Content kerpic already has is not stored again, whatever its name.
    let r = upload(&h, "copy.jpg", None, fs::read(h.dir.join("inbox/IMG_1.jpg")).unwrap()).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json(), json!({"status": "duplicate", "path": "inbox/IMG_1.jpg"}));

    // New content lands in uploads/<today>/ with the client's mtime.
    let photo = jpeg(&h, 9);
    let r = upload(&h, "DCIM/Camera/IMG_9.jpg", Some(1_700_000_000_000), photo.clone()).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", String::from_utf8_lossy(&r.body));
    let path = format!("inbox/uploads/{day}/IMG_9.jpg");
    assert_eq!(r.json(), json!({"status": "added", "path": path}));
    let stored = h.dir.join(&path);
    assert_eq!(fs::read(&stored).unwrap(), photo);
    let mtime = fs::metadata(&stored).unwrap().modified().unwrap();
    assert_eq!(mtime.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis(), 1_700_000_000_000);

    // Sent again before a scan: the file already there is recognized.
    let r = upload(&h, "IMG_9.jpg", None, photo.clone()).await;
    assert_eq!(r.json(), json!({"status": "duplicate", "path": path}));
    // Same name, other content: nothing is overwritten.
    let r = upload(&h, "IMG_9.jpg", None, jpeg(&h, 10)).await;
    assert_eq!(r.json()["path"], format!("inbox/uploads/{day}/IMG_9-1.jpg"));

    // No temp files are left, and the scan skips their folder anyway.
    let tmp = h.dir.join("inbox").join(super::upload::TMP_DIR);
    assert_eq!(fs::read_dir(&tmp).unwrap().count(), 0);
    let r = post(&h, "/api/scan", json!({})).await;
    assert_eq!(r.json()["new"], 2);

    let r = post(
        &h,
        "/api/upload/check",
        json!({"files": [
            {"name": "IMG_9.jpg", "size": photo.len()},
            {"name": "IMG_9.jpg", "size": 1},
            {"name": "IMG_404.jpg", "size": photo.len()},
        ]}),
    )
    .await;
    assert_eq!(r.json(), json!({"known": [true, false, false]}));
}

#[tokio::test]
async fn uploads_are_refused_when_unusable() {
    let h = home(&[], &[]);
    let r = upload(&h, "notes.txt", None, b"hello".to_vec()).await;
    assert_eq!(r.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let r = upload(&h, ".hidden.jpg", None, jpeg(&h, 1)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = upload(&h, "empty.jpg", None, Vec::new()).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(!h.dir.join("inbox/uploads").exists());
}

#[tokio::test]
async fn removing_from_the_inbox_and_undoing_it() {
    let h = home(&["inbox/a.jpg", "inbox/b.jpg", "library/2026/c.jpg"], &[]);
    let page = get(&h, "/api/assets").await.json();
    let id_of = |name: &str| {
        let items = page["items"].as_array().unwrap();
        items.iter().find(|a| a["path"] == name).unwrap()["id"].as_i64().unwrap()
    };
    let (a, b, c) = (id_of("a.jpg"), id_of("b.jpg"), id_of("2026/c.jpg"));
    post(&h, "/api/decisions", json!({"changes": [{"asset": b, "state": "reject"}]})).await;

    let none = post(&h, "/api/inbox/remove", json!({"assets": [c]})).await;
    assert_eq!(none.status, StatusCode::BAD_REQUEST);

    let r = post(&h, "/api/inbox/remove", json!({"assets": [a, c]})).await;
    assert_eq!(r.status, StatusCode::OK);
    let removal = r.json();
    assert_eq!(removal["done"], 1);
    assert!(!h.dir.join("inbox/a.jpg").exists());
    assert!(h.dir.join("inbox/b.jpg").is_file(), "pending decisions are not applied");
    assert!(h.dir.join("library/2026/c.jpg").is_file());
    assert_eq!(ids(&get(&h, "/api/assets?location=trash").await.json()), [a]);
    // A rescan doesn't bring it back.
    let scan = post(&h, "/api/scan", json!({})).await.json();
    assert_eq!((scan["new"].as_u64(), scan["missing"].as_u64()), (Some(0), Some(0)));

    let id = removal["apply_id"].as_i64().unwrap();
    let stale = post(&h, &format!("/api/apply/undo?id={}", id + 1), json!({})).await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    let undone = post(&h, &format!("/api/apply/undo?id={id}"), json!({})).await;
    assert_eq!(undone.json()["done"], 1);
    assert!(h.dir.join("inbox/a.jpg").is_file());
}

#[tokio::test]
async fn emptying_the_trash_needs_an_up_to_date_confirmation() {
    let h = home(&["inbox/a.jpg", "inbox/b.jpg"], &[]);
    let page = get(&h, "/api/assets").await.json();
    let all = ids(&page);
    let hash = page["items"][0]["hash"].as_str().unwrap().to_owned();
    post(&h, "/api/inbox/remove", json!({"assets": [all[0]]})).await;
    let shown = get(&h, "/api/trash").await.json();
    assert_eq!((shown["photos"].as_u64(), shown["files"].as_u64()), (Some(1), Some(1)));

    // Something else reaches the trash after the user was asked.
    post(&h, "/api/inbox/remove", json!({"assets": [all[1]]})).await;
    let r = post(&h, "/api/trash/empty", shown).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    let shown = get(&h, "/api/trash").await.json();
    assert_eq!(shown["photos"], 2, "nothing was deleted");
    assert!(post(&h, "/api/trash/empty", json!({})).await.status.is_client_error());

    let r = post(&h, "/api/trash/empty", shown.clone()).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!((&r.json()["deleted"], &r.json()["bytes"]), (&json!(2), &shown["bytes"]));
    assert_eq!(fs::read_dir(h.dir.join("trash")).unwrap().count(), 0);
    let summary = get(&h, "/api/summary").await.json();
    assert_eq!((&summary["trash"], &summary["undoable_apply"]), (&json!(0), &Value::Null));
    assert_eq!(get(&h, &format!("/api/thumb/{hash}")).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn bulk_decisions_can_be_larger_than_the_default_body_limit() {
    let h = home(&["inbox/a.jpg"], &[]);
    let id = ids(&get(&h, "/api/assets").await.json())[0];
    let changes: Vec<Value> = vec![json!({"asset": id, "state": "keep"}); 80_000];
    let r = post(&h, "/api/decisions", json!({ "changes": changes })).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["decisions"].as_array().unwrap().len(), 1);
}
