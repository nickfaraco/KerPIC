use std::path::PathBuf;

/// Errors produced by kerpic-core.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),

    #[error(transparent)]
    Migration(#[from] rusqlite_migration::Error),

    #[error("invalid value {value:?} for {what}")]
    Parse { what: &'static str, value: String },

    #[error("{0}")]
    Invalid(String),

    #[error("{0} not found")]
    NotFound(String),

    /// A simulated crash (fault-injection hooks in tests).
    #[error("interrupted")]
    Interrupted,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Extension trait to attach the offending path to `std::io::Error`s:
/// `fs::create_dir_all(&p).with_path(&p)?`
pub trait IoResultExt<T> {
    fn with_path(self, path: impl Into<PathBuf>) -> Result<T>;
}

impl<T> IoResultExt<T> for std::io::Result<T> {
    fn with_path(self, path: impl Into<PathBuf>) -> Result<T> {
        self.map_err(|source| Error::Io {
            path: path.into(),
            source,
        })
    }
}
