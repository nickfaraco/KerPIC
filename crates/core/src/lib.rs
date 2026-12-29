//! kerpic-core: domain model, storage and logic.
//!
//! This crate deliberately knows nothing about HTTP or image decoding, so it is
//! easy to unit-test and can be reused by other front-ends (CLI, server, Tauri).

pub mod apply;
pub mod db;
pub mod decisions;
pub mod error;
pub mod grouping;
pub mod layout;
pub mod model;
pub mod query;
pub mod scan;
pub mod store;
pub mod trash;

pub use error::{Error, Result};
/// Re-exported so every crate uses the same SQLite bindings.
pub use rusqlite;
