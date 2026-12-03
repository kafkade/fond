//! SQLCipher support: engine detection, the plaintext guard, and keyed open.
//!
//! The `sqlcipher` cargo feature swaps rusqlite's bundled SQLite for a bundled
//! SQLCipher build (CommonCrypto on Apple targets). Everything in this module is
//! compiled in both configurations so the default build can prove that the
//! guard refuses to open a keyed database on plain SQLite.

use std::fmt;

use rusqlite::{Connection, OptionalExtension};
use zeroize::Zeroize;

use crate::StoreError;

/// Length of a raw SQLCipher database key in bytes.
pub const DB_KEY_LEN: usize = 32;

/// A raw 256-bit SQLCipher database key.
///
/// SQLCipher uses the bytes directly (no PBKDF2). The bytes are zeroized on
/// drop and never printed.
pub struct DbKey([u8; DB_KEY_LEN]);

impl DbKey {
    /// Wrap existing key bytes. The caller remains responsible for zeroizing
    /// its own copy.
    pub fn from_bytes(bytes: [u8; DB_KEY_LEN]) -> Self {
        Self(bytes)
    }

    /// Generate a fresh random key from the OS CSPRNG.
    pub fn generate() -> Result<Self, StoreError> {
        let bytes = crate::crypto::generate_key().map_err(|e| StoreError::Crypto {
            message: e.to_string(),
        })?;
        Ok(Self(bytes))
    }

    #[cfg(feature = "sqlcipher")]
    fn as_bytes(&self) -> &[u8; DB_KEY_LEN] {
        &self.0
    }
}

impl Drop for DbKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for DbKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DbKey(..)")
    }
}

/// What SQLite library is actually linked into the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CipherInfo {
    /// `sqlite_version()` of the linked library.
    pub sqlite_version: String,
    /// `PRAGMA cipher_version`; `None` on plain SQLite.
    pub cipher_version: Option<String>,
    /// `PRAGMA cipher_provider` of a keyed connection (e.g. `commoncrypto`).
    pub cipher_provider: Option<String>,
    /// `PRAGMA cipher_provider_version` of a keyed connection.
    pub cipher_provider_version: Option<String>,
}

/// `PRAGMA cipher_version`, or `None` when the linked SQLite is not SQLCipher.
pub fn cipher_version(conn: &Connection) -> Result<Option<String>, StoreError> {
    let version: Option<String> = conn
        .query_row("PRAGMA cipher_version", [], |row| row.get(0))
        .optional()
        .map_err(|e| StoreError::Crypto {
            message: format!("failed to query SQLCipher version: {e}"),
        })?;
    Ok(version.filter(|v| !v.is_empty()))
}

/// Fail unless SQLCipher is the SQLite library actually in use.
///
/// If another SQLite (for example the system `libsqlite3`) were linked ahead of
/// the bundled SQLCipher, `PRAGMA key` would be silently ignored and the
/// database written in plaintext. Plain SQLite returns no row for
/// `PRAGMA cipher_version`.
pub fn ensure_sqlcipher(conn: &Connection) -> Result<String, StoreError> {
    cipher_version(conn)?.ok_or_else(|| StoreError::EncryptionUnavailable {
        message: "SQLCipher is not active (another SQLite library is linked); refusing to open \
                  without encryption"
            .into(),
    })
}

/// Apply a raw key to a freshly opened connection. Must run before any
/// statement that reads the database.
///
/// Requires SQLCipher (guard), hands the key to `sqlite3_key_v2` in SQLCipher's
/// raw-key form (`x'<hex>'`, no PBKDF2) so it never passes through the SQL
/// parser, and confirms a codec is attached. Error messages never include the
/// key.
pub(crate) fn apply_key(conn: &Connection, key: &DbKey) -> Result<(), StoreError> {
    ensure_sqlcipher(conn)?;
    attach_key(conn, key)?;

    // SQLCipher answers `cipher_provider` only when a codec is attached.
    let provider: Option<String> = conn
        .query_row("PRAGMA cipher_provider", [], |row| row.get(0))
        .optional()
        .map_err(|_| StoreError::Crypto {
            message: "failed to confirm the database key".into(),
        })?;
    if provider.is_none_or(|p| p.is_empty()) {
        return Err(StoreError::Crypto {
            message: "SQLCipher did not attach the database key".into(),
        });
    }
    Ok(())
}

#[cfg(feature = "sqlcipher")]
fn attach_key(conn: &Connection, key: &DbKey) -> Result<(), StoreError> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut raw = zeroize::Zeroizing::new(Vec::with_capacity(3 + DB_KEY_LEN * 2));
    raw.extend_from_slice(b"x'");
    for byte in key.as_bytes() {
        raw.push(HEX[usize::from(byte >> 4)]);
        raw.push(HEX[usize::from(byte & 0x0f)]);
    }
    raw.push(b'\'');

    // SAFETY: `conn.handle()` is a live connection owned by `conn` for the
    // duration of the call; `raw` outlives the call and `len` is its length.
    // SQLCipher copies the key into its codec context.
    let rc = unsafe {
        rusqlite::ffi::sqlite3_key_v2(
            conn.handle(),
            c"main".as_ptr(),
            raw.as_ptr().cast(),
            raw.len() as std::ffi::c_int,
        )
    };
    if rc != rusqlite::ffi::SQLITE_OK {
        return Err(StoreError::Crypto {
            message: "failed to apply the database key".into(),
        });
    }
    Ok(())
}

#[cfg(not(feature = "sqlcipher"))]
fn attach_key(_conn: &Connection, _key: &DbKey) -> Result<(), StoreError> {
    // Unreachable in practice: `ensure_sqlcipher` fails first on plain SQLite.
    Err(StoreError::Crypto {
        message: "this build does not link SQLCipher".into(),
    })
}

/// Fail unless `path` is a plain filesystem path to a database file.
///
/// SQLite is built with URI filenames enabled, so a `file:` path could carry
/// its own `key` or `cache=shared` and override the key passed to
/// [`crate::FondDb::open_keyed`]. In-memory and temporary databases are not
/// vaults either.
pub(crate) fn ensure_vault_path(path: &std::path::Path) -> Result<(), StoreError> {
    let text = path.to_string_lossy();
    let rejected = text.is_empty()
        || text == ":memory:"
        || text
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("file:"));
    if rejected {
        return Err(StoreError::Crypto {
            message: "a vault must be opened from a plain file path".into(),
        });
    }
    Ok(())
}

/// Report the linked SQLite library and, when it is SQLCipher, the crypto
/// provider it uses.
///
/// SQLCipher reports its provider only on a keyed connection, so this keys a
/// scratch in-memory database with a throwaway random key and round-trips a
/// row before asking.
pub fn probe_engine() -> Result<CipherInfo, StoreError> {
    let conn = Connection::open_in_memory()?;
    let sqlite_version: String = conn.query_row("SELECT sqlite_version()", [], |row| row.get(0))?;
    let cipher_version = cipher_version(&conn)?;

    let mut info = CipherInfo {
        sqlite_version,
        cipher_version,
        cipher_provider: None,
        cipher_provider_version: None,
    };
    if info.cipher_version.is_none() {
        return Ok(info);
    }

    let key = DbKey::generate()?;
    apply_key(&conn, &key)?;
    conn.execute_batch("CREATE TABLE probe(x TEXT); INSERT INTO probe VALUES ('fond');")?;
    let _: String = conn.query_row("SELECT x FROM probe", [], |row| row.get(0))?;

    info.cipher_provider = conn
        .query_row("PRAGMA cipher_provider", [], |row| row.get(0))
        .optional()?;
    info.cipher_provider_version = conn
        .query_row("PRAGMA cipher_provider_version", [], |row| row.get(0))
        .optional()?;
    Ok(info)
}
