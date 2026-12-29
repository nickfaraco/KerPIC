//! JSON API handlers (ARCHITECTURE.md §11).

use std::sync::Arc;

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use kerpic_core::decisions::{self, Batch, Change};
use kerpic_core::grouping::{self, GroupOptions};
use kerpic_core::model::{AssetId, DecisionState, GroupKind};
use kerpic_core::query::{self, AssetFilter, Location};
use kerpic_core::rusqlite::Connection;
use kerpic_core::{apply, db, trash};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use super::AppState;

type Shared = State<Arc<AppState>>;
type ApiResult<T> = Result<Json<T>, ApiError>;

/// An error as JSON: `{"error": "…"}`.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    pub(crate) fn new(status: StatusCode, message: impl Into<String>) -> Self {
        ApiError {
            status,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

impl From<kerpic_core::Error> for ApiError {
    fn from(e: kerpic_core::Error) -> Self {
        use kerpic_core::Error::*;
        let status = match &e {
            NotFound(_) => StatusCode::NOT_FOUND,
            Invalid(_) | Parse { .. } => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        ApiError::new(status, e.to_string())
    }
}

impl From<kerpic_index::Error> for ApiError {
    fn from(e: kerpic_index::Error) -> Self {
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    }
}

/// Run blocking database work on the shared connection, off the async threads.
pub(crate) async fn with_db<T, F>(state: &Arc<AppState>, f: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&mut Connection) -> kerpic_core::Result<T> + Send + 'static,
{
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        let mut conn = state
            .db
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut conn)
    })
    .await
    .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(ApiError::from)
}

/// Run a long job (scan, apply) with its own connection, one job at a time.
async fn exclusive_job<T, F>(state: &Arc<AppState>, f: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&mut Connection, &kerpic_core::layout::Layout) -> Result<T, ApiError>
        + Send
        + 'static,
{
    let Ok(_guard) = state.jobs.try_lock() else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "a scan or apply is already running",
        ));
    };
    let layout = state.layout.clone();
    tokio::task::spawn_blocking(move || {
        let mut conn = db::open(&layout.db())?;
        f(&mut conn, &layout)
    })
    .await
    .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// Liveness check for monitors: answers without touching the database.
pub async fn health() -> Json<serde_json::Value> {
    Json(json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") }))
}

pub async fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "no such API endpoint")
}

pub async fn summary(State(state): Shared) -> ApiResult<query::Summary> {
    with_db(&state, |conn| query::summary(conn)).await.map(Json)
}

#[derive(Debug, Deserialize)]
pub struct ListParams {
    /// `undecided`, `keep`, `reject` or `all` (default).
    state: Option<String>,
    /// `active` (default: inbox + library), `inbox`, `library`, `trash`, `all`.
    location: Option<String>,
    after: Option<String>,
    limit: Option<usize>,
}

pub async fn list_assets(
    State(state): Shared,
    Query(p): Query<ListParams>,
) -> ApiResult<query::Page> {
    let filter = AssetFilter {
        state: match p.state.as_deref() {
            None | Some("all") => None,
            Some(s) => Some(s.parse::<DecisionState>()?),
        },
        location: p
            .location
            .as_deref()
            .map(str::parse::<Location>)
            .transpose()?
            .unwrap_or_default(),
        after: p.after.as_deref().map(str::parse).transpose()?,
        limit: p.limit.unwrap_or(0),
    };
    with_db(&state, move |conn| query::list_assets(conn, &filter))
        .await
        .map(Json)
}

pub async fn asset_detail(
    State(state): Shared,
    Path(id): Path<i64>,
) -> ApiResult<query::AssetDetail> {
    with_db(&state, move |conn| query::asset_detail(conn, AssetId(id)))
        .await
        .map(Json)
}

/// The original file for formats browsers can show (with range requests, for video);
/// otherwise a redirect to the 2048 px preview.
pub async fn original(
    State(state): Shared,
    Path(id): Path<i64>,
    request: Request,
) -> Result<Response, ApiError> {
    let primary = with_db(&state, move |conn| query::primary_file(conn, AssetId(id))).await?;
    let viewable = matches!(
        primary.format.as_str(),
        "jpeg" | "png" | "webp" | "mp4" | "mov"
    );
    if !viewable {
        return Ok(Redirect::temporary(&format!("/api/preview/{}", primary.hash)).into_response());
    }
    let response = ServeFile::new(&primary.path)
        .oneshot(request)
        .await
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(response.map(Body::new))
}

/// Full-resolution pixels for zooming: the original for formats browsers can show, a
/// cached full-size JPEG render for HEIC/AVIF/RAW. Videos have none.
pub async fn full(
    State(state): Shared,
    Path(id): Path<i64>,
    request: Request,
) -> Result<Response, ApiError> {
    let primary = with_db(&state, move |conn| query::primary_file(conn, AssetId(id))).await?;
    match primary.format.as_str() {
        "jpeg" | "png" | "webp" => {
            let response = ServeFile::new(&primary.path)
                .oneshot(request)
                .await
                .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            Ok(response.map(Body::new))
        }
        "mp4" | "mov" => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "videos have no full-resolution still",
        )),
        _ => {
            let hash = parse_hash(&primary.hash).ok_or_else(|| {
                ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "bad hash in database")
            })?;
            let layout = state.layout.clone();
            let limit = state.full_cache_bytes;
            let bytes = tokio::task::spawn_blocking(move || {
                full_render(&layout, &primary.path, &hash, limit)
            })
            .await
            .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
            Ok((
                [
                    (header::CONTENT_TYPE, "image/jpeg"),
                    (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
                ],
                bytes,
            )
                .into_response())
        }
    }
}

/// The cached full-resolution JPEG, rendered on first use (atomic write), then the
/// cache is pruned to `limit` bytes, least recently used first.
fn full_render(
    layout: &kerpic_core::layout::Layout,
    original: &std::path::Path,
    hash: &[u8; 32],
    limit: u64,
) -> Result<Vec<u8>, ApiError> {
    use std::fs;
    let internal =
        |e: &dyn std::fmt::Display| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    let path = layout.full_path(hash);
    if let Ok(bytes) = fs::read(&path) {
        // Mark as recently used.
        if let Ok(file) = fs::File::options().append(true).open(&path) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
        return Ok(bytes);
    }

    let format = kerpic_media::Format::from_path(original)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "unsupported file type"))?;
    let bytes = fs::read(original).map_err(|e| internal(&e))?;
    let meta = kerpic_media::meta::read_metadata_with_bytes(original, format, Some(&bytes));
    let jpeg = kerpic_media::render_full(&bytes, format, &meta).map_err(|e| internal(&e))?;

    let dir = path.parent().expect("cache paths have a parent");
    fs::create_dir_all(dir).map_err(|e| internal(&e))?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, &jpeg).map_err(|e| internal(&e))?;
    fs::rename(&tmp, &path).map_err(|e| internal(&e))?;
    prune_full_cache(&layout.cache().join("full"), limit, &path);
    Ok(jpeg)
}

/// Delete the least recently used renders until the cache is under 90 % of `limit`.
/// `keep` (the render just made) is never deleted.
fn prune_full_cache(dir: &std::path::Path, limit: u64, keep: &std::path::Path) {
    let mut files: Vec<(std::time::SystemTime, u64, std::path::PathBuf)> = Vec::new();
    for shard in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        for entry in std::fs::read_dir(shard.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            if let Ok(meta) = entry.metadata()
                && meta.is_file()
            {
                let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                files.push((modified, meta.len(), entry.path()));
            }
        }
    }
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= limit {
        return;
    }
    files.sort();
    for (_, size, path) in files {
        if total <= limit / 10 * 9 {
            break;
        }
        if path != keep && std::fs::remove_file(&path).is_ok() {
            total -= size;
        }
    }
}

pub async fn thumb(State(state): Shared, Path(hash): Path<String>) -> Result<Response, ApiError> {
    cached(&state, &hash, false).await
}

pub async fn preview(State(state): Shared, Path(hash): Path<String>) -> Result<Response, ApiError> {
    cached(&state, &hash, true).await
}

/// Cache JPEGs are named by content hash, so they never change: cache them forever.
async fn cached(state: &AppState, hex: &str, preview: bool) -> Result<Response, ApiError> {
    let hash =
        parse_hash(hex).ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "invalid hash"))?;
    let path = if preview {
        state.layout.preview_path(&hash)
    } else {
        state.layout.thumb_path(&hash)
    };
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| ApiError::new(StatusCode::NOT_FOUND, "no cached image for this hash"))?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        bytes,
    )
        .into_response())
}

fn parse_hash(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut hash = [0u8; 32];
    for (i, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(hash)
}

#[derive(Debug, Deserialize)]
pub struct GroupParams {
    kind: Option<GroupKind>,
}

pub async fn groups(
    State(state): Shared,
    Query(p): Query<GroupParams>,
) -> ApiResult<Vec<query::GroupInfo>> {
    with_db(&state, move |conn| query::groups(conn, p.kind))
        .await
        .map(Json)
}

pub async fn group_detail(
    State(state): Shared,
    Path(id): Path<i64>,
) -> ApiResult<query::GroupDetail> {
    with_db(&state, move |conn| query::group_detail(conn, id))
        .await
        .map(Json)
}

/// The decisions touched by an action, after it.
#[derive(Debug, Serialize)]
pub struct BatchResponse {
    /// `null` when nothing changed (or nothing to undo/redo).
    batch: Option<i64>,
    decisions: Vec<DecisionView>,
}

#[derive(Debug, Serialize)]
struct DecisionView {
    asset: AssetId,
    state: DecisionState,
    picked: bool,
    rating: Option<u8>,
}

impl From<Option<Batch>> for BatchResponse {
    fn from(batch: Option<Batch>) -> Self {
        match batch {
            None => BatchResponse {
                batch: None,
                decisions: Vec::new(),
            },
            Some(b) => BatchResponse {
                batch: (b.id != 0).then_some(b.id),
                decisions: b
                    .decisions
                    .into_iter()
                    .map(|(asset, d)| DecisionView {
                        asset,
                        state: d.state,
                        picked: d.picked,
                        rating: d.rating,
                    })
                    .collect(),
            },
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct ChangeRequest {
    asset: AssetId,
    state: Option<DecisionState>,
    picked: Option<bool>,
    /// 1–5, or 0 to clear.
    rating: Option<u8>,
}

#[derive(Debug, Deserialize)]
pub struct ChangesRequest {
    changes: Vec<ChangeRequest>,
}

pub async fn decisions(
    State(state): Shared,
    Json(req): Json<ChangesRequest>,
) -> ApiResult<BatchResponse> {
    let changes: Vec<Change> = req
        .changes
        .into_iter()
        .map(|c| Change {
            asset: c.asset,
            state: c.state,
            picked: c.picked,
            rating: c.rating.map(|r| (r != 0).then_some(r)),
        })
        .collect();
    with_db(&state, move |conn| decisions::change(conn, &changes))
        .await
        .map(|b| Json(b.into()))
}

#[derive(Debug, Deserialize)]
pub struct PickRequest {
    asset: AssetId,
}

pub async fn pick(
    State(state): Shared,
    Path(group): Path<i64>,
    Json(req): Json<PickRequest>,
) -> ApiResult<BatchResponse> {
    with_db(&state, move |conn| decisions::pick(conn, group, req.asset))
        .await
        .map(|b| Json(Some(b).into()))
}

pub async fn undo(State(state): Shared) -> ApiResult<BatchResponse> {
    with_db(&state, decisions::undo)
        .await
        .map(|b| Json(b.into()))
}

pub async fn redo(State(state): Shared) -> ApiResult<BatchResponse> {
    with_db(&state, decisions::redo)
        .await
        .map(|b| Json(b.into()))
}

pub async fn apply_plan(State(state): Shared) -> ApiResult<query::PlanView> {
    with_db(&state, |conn| query::plan_view(conn))
        .await
        .map(Json)
}

#[derive(Debug, Serialize)]
pub struct ApplyResult {
    apply_id: i64,
    done: usize,
    failed: Vec<FailedOp>,
}

#[derive(Debug, Serialize)]
struct FailedOp {
    path: String,
    error: String,
}

impl From<apply::ApplyReport> for ApplyResult {
    fn from(r: apply::ApplyReport) -> Self {
        ApplyResult {
            apply_id: r.apply_id,
            done: r.done,
            failed: failed_ops(r.failed),
        }
    }
}

fn failed_ops(failed: Vec<(std::path::PathBuf, String)>) -> Vec<FailedOp> {
    failed
        .into_iter()
        .map(|(path, error)| FailedOp {
            path: path.display().to_string(),
            error,
        })
        .collect()
}

pub async fn run_apply(State(state): Shared) -> ApiResult<ApplyResult> {
    exclusive_job(&state, |conn, _| {
        apply::recover(conn)?;
        let (roots, plan) = apply::plan_now(conn)?;
        let report = apply::execute(conn, &roots, &plan)?;
        grouping::rebuild(conn, &GroupOptions::default())?;
        Ok(report.into())
    })
    .await
    .map(Json)
}

#[derive(Debug, Deserialize)]
pub struct RemoveRequest {
    assets: Vec<AssetId>,
}

/// Move photos imported by mistake from the inbox to the trash, without a decision and
/// without applying anything else.
pub async fn remove_from_inbox(
    State(state): Shared,
    Json(req): Json<RemoveRequest>,
) -> ApiResult<ApplyResult> {
    exclusive_job(&state, move |conn, _| {
        apply::recover(conn)?;
        let (roots, plan) = apply::removal_plan(conn, &req.assets)?;
        if plan.is_empty() {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "none of these photos are in the inbox",
            ));
        }
        let report = apply::execute(conn, &roots, &plan)?;
        grouping::rebuild(conn, &GroupOptions::default())?;
        Ok(report.into())
    })
    .await
    .map(Json)
}

pub async fn trash_contents(State(state): Shared) -> ApiResult<trash::Contents> {
    with_db(&state, |conn| trash::contents(conn))
        .await
        .map(Json)
}

/// Delete the trash for good. The body is what the user was shown and confirmed
/// (`GET /api/trash`); if the trash holds something else by now, nothing is deleted.
pub async fn empty_trash(
    State(state): Shared,
    Json(confirmed): Json<trash::Contents>,
) -> ApiResult<serde_json::Value> {
    exclusive_job(&state, move |conn, layout| {
        apply::recover(conn)?;
        if trash::contents(conn)? != confirmed {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "the trash changed in the meantime; nothing was deleted",
            ));
        }
        let r = trash::empty(conn, layout)?;
        Ok(json!({
            "deleted": r.deleted,
            "bytes": r.bytes,
            "failed": failed_ops(r.failed),
        }))
    })
    .await
    .map(Json)
}

#[derive(Debug, Deserialize)]
pub struct UndoApplyParams {
    /// Undo only if this is still the apply that would be undone.
    id: Option<i64>,
}

pub async fn undo_apply(
    State(state): Shared,
    Query(p): Query<UndoApplyParams>,
) -> ApiResult<Option<ApplyResult>> {
    exclusive_job(&state, move |conn, _| {
        apply::recover(conn)?;
        if p.id.is_some() && p.id != apply::last_undoable(conn)?.map(|u| u.id) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "files were moved again since; nothing was undone",
            ));
        }
        let report = apply::undo_last(conn)?;
        grouping::rebuild(conn, &GroupOptions::default())?;
        Ok(report.map(Into::into))
    })
    .await
    .map(Json)
}

pub async fn scan(State(state): Shared) -> ApiResult<serde_json::Value> {
    let opts = kerpic_index::ScanOptions {
        jobs: state.scan_jobs,
    };
    exclusive_job(&state, move |conn, layout| {
        let r = kerpic_index::scan(conn, layout, &opts, |_| {})?;
        Ok(json!({
            "files_seen": r.files_seen,
            "unchanged": r.unchanged,
            "new": r.new,
            "changed": r.changed,
            "moved": r.moved,
            "missing": r.missing,
            "reappeared": r.reappeared,
            "assets_created": r.assets_created,
            "rendered": r.rendered,
            "duplicate_groups": r.groups.duplicate_groups,
            "burst_groups": r.groups.burst_groups,
            "errors": r.errors.iter().map(|(p, e)| json!({ "path": p.display().to_string(), "error": e })).collect::<Vec<_>>(),
            "elapsed_ms": r.elapsed.as_millis() as u64,
        }))
    })
    .await
    .map(Json)
}
