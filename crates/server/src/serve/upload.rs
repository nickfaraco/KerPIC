//! Uploads from the browser into `inbox/uploads/<upload date>/` (ARCHITECTURE.md §11).
//!
//! The body is streamed to a hidden temp file (the scan skips hidden entries), hashed on
//! the way, and only then linked into place, so a scan never sees half a file and nothing
//! is ever overwritten. Content already in the inbox or library is not added twice.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use axum::Json;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use http_body_util::BodyExt;
use kerpic_core::apply::with_suffix;
use kerpic_core::model::RootKind;
use kerpic_core::query;
use kerpic_media::Format;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

use super::AppState;
use super::api::{ApiError, with_db};

/// Under `inbox/`. Hidden, so scans skip it; emptied when the server starts.
pub const TMP_DIR: &str = ".uploads-tmp";
/// Under `inbox/`: uploads land in `uploads/YYYY-MM-DD/` (the upload date).
pub const UPLOAD_DIR: &str = "uploads";

#[derive(Deserialize)]
pub struct UploadQuery {
    /// The file's name on the client (any folder part is dropped).
    name: String,
    /// The file's modification time on the client, in ms since the epoch. Kept as the
    /// file's mtime: kerpic falls back to it when a file has no date in its metadata.
    mtime: Option<i64>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UploadResult {
    /// Stored at `path` (`inbox/uploads/…`); a rescan indexes it.
    Added { path: String },
    /// Not stored: the same content is already at `path`.
    Duplicate { path: String },
}

/// `POST /api/upload?name=&mtime=` with the file as the raw body.
pub async fn upload(
    State(state): State<Arc<AppState>>,
    Query(q): Query<UploadQuery>,
    body: Body,
) -> Result<(StatusCode, Json<UploadResult>), ApiError> {
    let name = clean_name(&q.name)?;
    if Format::from_path(Path::new(&name)).is_none() {
        return Err(ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            format!("{name}: not a photo or video format kerpic knows"),
        ));
    }
    let inbox = state.layout.root(RootKind::Inbox);
    let tmp = TempFile::new(&inbox).await?;
    let (size, hash) = receive(body, &tmp.path, q.mtime).await?;
    if size == 0 {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, format!("{name}: empty file")));
    }

    if let Some(known) = with_db(&state, move |conn| query::find_by_hash(conn, &hash)).await? {
        return Ok((StatusCode::OK, Json(UploadResult::Duplicate { path: known.path })));
    }

    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let result = tokio::task::spawn_blocking(move || place(&inbox, &day, &name, tmp, size, &hash))
        .await
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    let status = match result {
        UploadResult::Added { .. } => StatusCode::CREATED,
        UploadResult::Duplicate { .. } => StatusCode::OK,
    };
    Ok((status, Json(result)))
}

#[derive(Deserialize)]
pub struct CheckRequest {
    files: Vec<CheckFile>,
}

#[derive(Deserialize)]
struct CheckFile {
    name: String,
    size: u64,
}

#[derive(Serialize)]
pub struct CheckResponse {
    /// Per file, in order: an inbox/library file already has this name and size.
    known: Vec<bool>,
}

/// `POST /api/upload/check`: which files can be skipped before uploading them.
pub async fn check(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CheckRequest>,
) -> Result<Json<CheckResponse>, ApiError> {
    let files: Vec<(String, u64)> = req
        .files
        .into_iter()
        .map(|f| (clean_name(&f.name).unwrap_or(f.name), f.size))
        .collect();
    let known = with_db(&state, move |conn| query::known_names(conn, &files)).await?;
    Ok(Json(CheckResponse { known }))
}

/// Remove temp files left by uploads that were cut off when the server stopped.
pub fn clear_leftovers(inbox: &Path) {
    let _ = std::fs::remove_dir_all(inbox.join(TMP_DIR));
}

/// The last path component of a client-supplied name, if it is a usable file name.
fn clean_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let bad = |why: &str| Err(ApiError::new(StatusCode::BAD_REQUEST, format!("{raw:?}: {why}")));
    if name.is_empty() {
        return bad("no file name");
    }
    if name.starts_with('.') {
        return bad("hidden file names are not accepted");
    }
    if name.chars().any(char::is_control) || name.len() > 200 {
        return bad("unusable file name");
    }
    Ok(name.to_owned())
}

/// Stream the body into `path`, returning its size and BLAKE3 hash.
async fn receive(body: Body, path: &Path, mtime_ms: Option<i64>) -> Result<(u64, [u8; 32]), ApiError> {
    let io = |e: std::io::Error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("writing the upload: {e}"));
    let mut file = tokio::fs::File::create(path).await.map_err(io)?;
    let mut hasher = blake3::Hasher::new();
    let mut size = 0u64;
    let mut body = body;
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, format!("upload interrupted: {e}")))?;
        if let Ok(data) = frame.into_data() {
            hasher.update(&data);
            file.write_all(&data).await.map_err(io)?;
            size += data.len() as u64;
        }
    }
    file.flush().await.map_err(io)?;
    let file = file.into_std().await;
    if let Some(ms) = mtime_ms.filter(|ms| *ms > 0) {
        let time = SystemTime::UNIX_EPOCH + Duration::from_millis(ms as u64);
        // Best effort: an mtime that can't be set only weakens a fallback.
        let _ = file.set_modified(time);
    }
    tokio::task::spawn_blocking(move || file.sync_all())
        .await
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(io)?;
    Ok((size, *hasher.finalize().as_bytes()))
}

/// Link the temp file into `inbox/uploads/<day>/` under the first free name
/// (`IMG_1.jpg`, `IMG_1-1.jpg`, …). A name taken by the same content means it was
/// already uploaded (and not scanned yet): a duplicate, not a new copy.
fn place(
    inbox: &Path,
    day: &str,
    name: &str,
    tmp: TempFile,
    size: u64,
    hash: &[u8; 32],
) -> Result<UploadResult, ApiError> {
    let io = |e: std::io::Error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("storing the upload: {e}"));
    let rel_dir = format!("{UPLOAD_DIR}/{day}");
    std::fs::create_dir_all(inbox.join(&rel_dir)).map_err(io)?;
    for n in 0..1000 {
        let rel = format!("{rel_dir}/{}", with_suffix(name, n));
        let dest = inbox.join(&rel);
        // A hard link fails if the name is taken: no check-then-rename race between
        // two uploads of the same name.
        let linked = match std::fs::hard_link(&tmp.path, &dest) {
            Ok(()) => true,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => false,
            // A filesystem without hard links: rename (not atomic against a clash).
            Err(_) if !dest.exists() => {
                std::fs::rename(&tmp.path, &dest).map_err(io)?;
                true
            }
            Err(e) => return Err(io(e)),
        };
        if linked {
            return Ok(UploadResult::Added { path: format!("inbox/{rel}") });
        }
        if same_content(&dest, size, hash) {
            return Ok(UploadResult::Duplicate { path: format!("inbox/{rel}") });
        }
    }
    Err(ApiError::new(StatusCode::CONFLICT, format!("{name}: too many files with this name")))
}

fn same_content(path: &Path, size: u64, hash: &[u8; 32]) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() == size)
        && kerpic_media::hash::hash_file(path).is_ok_and(|h| &h == hash)
}

/// A temp file in `inbox/.uploads-tmp/`, removed when dropped (an upload that failed,
/// was cut off or turned out to be a duplicate; after a link it is just the extra name).
struct TempFile {
    path: PathBuf,
}

impl TempFile {
    async fn new(inbox: &Path) -> Result<TempFile, ApiError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = inbox.join(TMP_DIR);
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("{}: {e}", dir.display())))?;
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        Ok(TempFile {
            path: dir.join(format!("{}-{n}.part", std::process::id())),
        })
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_names_are_cleaned() {
        assert_eq!(clean_name("IMG_1.jpg").unwrap(), "IMG_1.jpg");
        assert_eq!(clean_name("../../etc/IMG_1.jpg").unwrap(), "IMG_1.jpg");
        assert_eq!(clean_name("C:\\DCIM\\IMG_1.jpg").unwrap(), "IMG_1.jpg");
        assert!(clean_name("photos/").is_err());
        assert!(clean_name(".hidden.jpg").is_err());
        assert!(clean_name("..").is_err());
        assert!(clean_name("a\nb.jpg").is_err());
    }
}
