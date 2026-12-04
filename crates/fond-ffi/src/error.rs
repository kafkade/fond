//! Error type surfaced across the FFI boundary.
//!
//! Internal crate errors (`StoreError`, `DomainError`, `ScaleError`) are
//! flattened into a single [`FondError`] enum so foreign callers get a
//! stable, exhaustive set of cases.

use fond_core::scale::ScaleError;
use fond_domain::DomainError;
use fond_store::StoreError;

/// Errors returned by [`crate::FondClient`] methods.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FondError {
    /// The SQLite index could not be opened, migrated, or queried.
    #[error("database error: {message}")]
    Database { message: String },

    /// A schema migration failed.
    #[error("migration error: {message}")]
    Migration { message: String },

    /// A filesystem error occurred (reading `.cook` files, copying data).
    #[error("io error: {message}")]
    Io { message: String },

    /// A `.cook` file could not be parsed.
    #[error("parse error: {message}")]
    Parse { message: String },

    /// A requested recipe slug does not exist in the index.
    #[error("recipe not found: {slug}")]
    NotFound { slug: String },

    /// A caller-supplied argument was invalid (bad scale factor, unparseable
    /// timestamp, etc).
    #[error("invalid argument: {message}")]
    InvalidArgument { message: String },

    /// The recipe changed on disk since it was loaded (optimistic-concurrency
    /// guard). The caller should reload and retry.
    #[error("conflict: {message}")]
    Conflict { message: String },

    /// A recipe already exists at the target slug/file (e.g. a rename would
    /// clobber another recipe).
    #[error("a recipe already exists with slug: {slug}")]
    AlreadyExists { slug: String },

    /// The key did not open the library: wrong key, or not an encrypted fond
    /// database.
    #[error("wrong key, or not an encrypted fond database")]
    WrongKey,

    /// This build cannot open encrypted libraries (SQLCipher is not linked).
    #[error("encryption unavailable: {message}")]
    EncryptionUnavailable { message: String },

    /// The library handle is closed (locked); open a new one to continue.
    #[error("the library is closed")]
    Closed,

    /// The operation was cancelled because the library was closed; nothing
    /// was committed.
    #[error("operation cancelled")]
    Cancelled,

    /// An earlier operation failed unexpectedly; close the library and open it
    /// again.
    #[error("the library handle is unusable after an internal error; close and reopen it")]
    Poisoned,

    /// An unexpected internal failure (a caught panic). Never carries recipe
    /// content.
    #[error("internal error: {message}")]
    Internal { message: String },

    /// The file is not a fond vault (or a vault was opened as a legacy index).
    #[error("not a fond vault")]
    NotAVault,

    /// The vault was written by a newer fond; update the app.
    #[error("vault format {found} is newer than this app supports")]
    UnsupportedVaultFormat { found: String },

    /// A vault record does not exist. `what` names the kind and ID only.
    #[error("not found: {what}")]
    RecordNotFound { what: String },

    /// A value exceeds a size limit (photo, thumbnail, or one change).
    #[error("{what} is too large (limit {limit} bytes)")]
    TooLarge { what: String, limit: u64 },

    /// The device clock is behind the last write; retry shortly.
    #[error("the clock is behind the last recorded write; try again shortly")]
    ClockBehind,
}

impl From<StoreError> for FondError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::Database { message } => FondError::Database { message },
            StoreError::Migration { message } => FondError::Migration { message },
            StoreError::Io { source } => FondError::Io {
                message: source.to_string(),
            },
            StoreError::Parse { file, message } => FondError::Parse {
                message: format!("{file}: {message}"),
            },
            StoreError::Crypto { message } => FondError::InvalidArgument {
                message: format!("crypto error: {message}"),
            },
            StoreError::WrongKey => FondError::WrongKey,
            StoreError::EncryptionUnavailable { message } => {
                FondError::EncryptionUnavailable { message }
            }
            StoreError::Cancelled => FondError::Cancelled,
            StoreError::NotAVault => FondError::NotAVault,
            StoreError::UnsupportedVaultFormat { found } => {
                FondError::UnsupportedVaultFormat { found }
            }
            StoreError::NotFound { what } => FondError::RecordNotFound { what },
            StoreError::Invalid { message } => FondError::InvalidArgument { message },
            StoreError::TooLarge { what, limit } => FondError::TooLarge { what, limit },
            StoreError::ClockBehind => FondError::ClockBehind,
        }
    }
}

impl From<DomainError> for FondError {
    fn from(e: DomainError) -> Self {
        FondError::Parse {
            message: e.to_string(),
        }
    }
}

impl From<ScaleError> for FondError {
    fn from(e: ScaleError) -> Self {
        FondError::InvalidArgument {
            message: e.to_string(),
        }
    }
}

impl From<std::io::Error> for FondError {
    fn from(e: std::io::Error) -> Self {
        FondError::Io {
            message: e.to_string(),
        }
    }
}
