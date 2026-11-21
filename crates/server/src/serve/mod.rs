//! `kerpic serve`: the HTTP API and the embedded web UI.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use axum::Router;
use axum::routing::{any, get, post};
use kerpic_core::layout::Layout;
use kerpic_core::rusqlite::Connection;
use tower_http::compression::CompressionLayer;

mod api;
#[cfg(test)]
mod tests;
mod web;

pub struct AppState {
    pub layout: Layout,
    /// Connection for API reads and decisions. Scans and applies open their own.
    pub db: Mutex<Connection>,
    /// Held while a scan or apply runs: one at a time.
    pub jobs: tokio::sync::Mutex<()>,
    /// Size limit of `cache/full/` (full-resolution zoom renders), in bytes.
    pub full_cache_bytes: u64,
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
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
        .route("/api/decisions", post(api::decisions))
        .route("/api/undo", post(api::undo))
        .route("/api/redo", post(api::redo))
        .route("/api/apply/plan", get(api::apply_plan))
        .route("/api/apply", post(api::run_apply))
        .route("/api/apply/undo", post(api::undo_apply))
        .route("/api/scan", post(api::scan))
        .route("/api/{*rest}", any(api::not_found))
        .fallback(web::static_handler)
        .layer(CompressionLayer::new())
        .with_state(state)
}

pub fn run(layout: Layout, addr: &str, full_cache_mb: u64) -> Result<()> {
    let addr: SocketAddr = addr
        .parse()
        .with_context(|| format!("invalid address {addr:?}"))?;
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
    let state = Arc::new(AppState {
        layout,
        db: Mutex::new(conn),
        jobs: tokio::sync::Mutex::new(()),
        full_cache_bytes: full_cache_mb * 1024 * 1024,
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
        if !addr.ip().is_loopback() {
            eprintln!(
                "warning: there is no login yet. Anyone who can reach this address can see your photos \
                 and change your decisions. Use it only on a network you trust (e.g. Tailscale)."
            );
        }
        axum::serve(listener, router(state))
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await?;
        Ok(())
    })
}
