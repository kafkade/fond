/// Store-level errors for fond persistence.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Database connection or query error.
    #[error("database error: {message}")]
    Database { message: String },

    /// Migration error.
    #[error("migration error: {message}")]
    Migration { message: String },

    /// I/O error (file reading during reindex).
    #[error("io error: {source}")]
    Io { source: std::io::Error },

    /// Domain-level parse error during reindex.
    #[error("parse error for {file}: {message}")]
    Parse { file: String, message: String },

    /// Encryption/decryption error for the sealed overlay bundle (issue #103).
    #[error("crypto error: {message}")]
    Crypto { message: String },

    /// The key did not open the database: wrong key, or the file is not an
    /// encrypted fond database.
    #[error("wrong key, or not an encrypted fond database")]
    WrongKey,

    /// SQLCipher is not the linked SQLite, so a keyed open is refused.
    #[error("encryption unavailable: {message}")]
    EncryptionUnavailable { message: String },

    /// The operation was cancelled before it finished; nothing was committed.
    #[error("operation cancelled")]
    Cancelled,

    /// The file is not a fond vault (for a vault open), or is a vault (for a
    /// CLI-schema open).
    #[error("not a fond vault, or a vault opened as a CLI database")]
    NotAVault,

    /// The vault was written by a newer fond.
    #[error("vault format {found} is newer than this build supports")]
    UnsupportedVaultFormat { found: String },

    /// A vault record does not exist. `what` names the kind and ID, never
    /// content.
    #[error("not found: {what}")]
    NotFound { what: String },

    /// A vault mutation was rejected by validation. Messages name fields and
    /// rules, never values or recipe text.
    #[error("invalid: {message}")]
    Invalid { message: String },

    /// A value exceeds a size limit.
    #[error("{what} is too large (limit {limit} bytes)")]
    TooLarge { what: String, limit: u64 },

    /// The hybrid logical clock cannot advance until the wall clock catches up;
    /// retry shortly. Nothing was written.
    #[error("the clock is behind the last recorded write; try again shortly")]
    ClockBehind,
}

impl StoreError {
    /// Map a refusal or failure of kafkade-core's migration runner for a file opened as `kind`
    /// (spec 005, contracts/open-and-migrate.md "Errors"). Messages name the set, step and step
    /// name only.
    pub(crate) fn from_runner(kind: crate::migration::Kind, e: kafkade_store::StoreError) -> Self {
        use kafkade_store::StoreError as Runner;
        match e {
            Runner::AnotherSet | Runner::UnmarkedNumbered { .. } | Runner::UnmarkedNotEmpty => {
                Self::NotAVault
            }
            Runner::Ahead { found, .. } if kind == crate::migration::Kind::Vault => {
                Self::UnsupportedVaultFormat {
                    found: format!("step {found}"),
                }
            }
            Runner::ReadOnly => Self::Database {
                message: e.to_string(),
            },
            Runner::Database(cause) => Self::from(cause),
            other => Self::Migration {
                message: other.to_string(),
            },
        }
    }
}

impl From<std::io::Error> for StoreError {
    fn from(source: std::io::Error) -> Self {
        Self::Io { source }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Database {
            message: e.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::StoreError;
    use std::error::Error;

    #[test]
    fn io_conversion_preserves_display_and_source() {
        let error = StoreError::from(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "permission denied",
        ));

        assert_eq!(error.to_string(), "io error: permission denied");
        let source = error
            .source()
            .and_then(|source| source.downcast_ref::<std::io::Error>())
            .expect("I/O error remains available in the source chain");
        assert_eq!(source.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(source.to_string(), "permission denied");
    }
}
