//! `kerpic serve`: the HTTP API and the embedded web UI.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{any, get, post};
use kerpic_core::layout::Layout;
use kerpic_core::rusqlite::Connection;
use tower_http::compression::CompressionLayer;

mod api;
#[cfg(test)]
mod tests;
mod upload;
mod web;

pub struct AppState {
    pub layout: Layout,
    /// Connection for API reads and decisions. Scans and applies open their own.
    pub db: Mutex<Connection>,
    /// Held while a scan or apply runs: one at a time.
    pub jobs: tokio::sync::Mutex<()>,
    /// Size limit of `cache/full/` (full-resolution zoom renders), in bytes.
    pub full_cache_bytes: u64,
    /// Worker threads for scans started from the API; `None` = one per CPU.
    pub scan_jobs: Option<usize>,
}

/// Settings of `kerpic serve`.
pub struct Options {
    pub addr: String,
    pub full_cache_mb: u64,
    pub scan_jobs: Option<usize>,
    /// Don't warn about a non-loopback address: something in front restricts access.
    pub trusted_network: bool,
}

pub fn router(state: Arc<AppState>) -> Router {
    // One request can name every photo of a large library (axum's default limit is 2 MB).
    let bulk = DefaultBodyLimit::max(32 * 1024 * 1024);
    Router::new()
        .route("/api/health", get(api::health))
        .route("/api/summary", get(api::summary))
        .route("/api/assets", get(api::list_assets))
        .route("/api/assets/{id}", get(api::asset_detail))
        .route("/api/assets/{id}/original", get(api::original))
        .route("/api/assets/{id}/full", get(api::full))
        .route("/api/thumb/{hash}", get(api::thumb))
        .route("/api/preview/{hash}", get(api::preview))
        .route("/api/groups", get(api::groups))
        .route("/api/groups/{id}", get(api::group_detail))
        .route("/api/groups/{id}/pick", post(api::pick))
        .route("/api/decisions", post(api::decisions).layer(bulk))
        .route("/api/undo", post(api::undo))
        .route("/api/redo", post(api::redo))
        .route("/api/apply/plan", get(api::apply_plan))
        .route("/api/apply", post(api::run_apply))
        .route("/api/apply/undo", post(api::undo_apply))
        .route("/api/inbox/remove", post(api::remove_from_inbox).layer(bulk))
        .route("/api/trash", get(api::trash_contents))
        .route("/api/trash/empty", post(api::empty_trash))
        .route("/api/scan", post(api::scan))
        .route("/api/upload", post(upload::upload))
        .route("/api/upload/check", post(upload::check))
        .route("/api/{*rest}", any(api::not_found))
        .fallback(web::static_handler)
        .layer(CompressionLayer::new())
        .with_state(state)
}

pub fn run(layout: Layout, opts: &Options) -> Result<()> {
    let addr: SocketAddr = opts
        .addr
        .parse()
        .with_context(|| format!("invalid address {:?}", opts.addr))?;
    let db = layout.db();
    let mut conn =
        kerpic_core::db::open(&db).with_context(|| format!("opening {}", db.display()))?;
    let recovered = kerpic_core::apply::recover(&mut conn)?;
    if !recovered.is_empty() {
        println!(
            "Recovered an interrupted apply: {} finished, {} rolled back, {} failed.",
            recovered.finished, recovered.rolled_back, recovered.failed
        );
    }
    upload::clear_leftovers(&layout.root(kerpic_core::model::RootKind::Inbox));
    let state = Arc::new(AppState {
        layout,
        db: Mutex::new(conn),
        jobs: tokio::sync::Mutex::new(()),
        full_cache_bytes: opts.full_cache_mb * 1024 * 1024,
        scan_jobs: opts.scan_jobs,
    });

    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async move {
        let listener =
            tokio::net::TcpListener::bind(addr).await.with_context(|| format!("cannot listen on {addr}"))?;
        if addr.ip().is_unspecified() {
            println!("kerpic is running on port {} of every network interface (Ctrl-C to stop)", addr.port());
            println!("  this machine: http://localhost:{}", addr.port());
        } else {
            println!("kerpic is running at http://{addr} (Ctrl-C to stop)");
        }
        if !addr.ip().is_loopback() && !opts.trusted_network {
            eprintln!(
                "warning: there is no login yet. Anyone who can reach this address can see your photos \
                 and change your decisions. Use it only on a network you trust (e.g. Tailscale)."
            );
        }
        axum::serve(listener, router(state))
            .with_graceful_shutdown(shutdown_signal())
            .await?;
        Ok(())
    })
}

/// Ctrl-C, or SIGTERM (`docker stop`; as PID 1, kerpic would otherwise ignore it).
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = term => {}
    }
    println!("Shutting down: finishing requests in progress");
}
