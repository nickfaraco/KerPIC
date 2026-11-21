//! kerpic-core: domain model, storage and logic.
//!
//! This crate deliberately knows nothing about HTTP or image decoding, so it is
//! easy to unit-test and can be reused by other front-ends (CLI, server, Tauri).

pub mod db;
pub mod error;
pub mod grouping;
pub mod layout;
pub mod model;

pub use error::{Error, Result};
