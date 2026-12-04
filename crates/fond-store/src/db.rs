use std::path::Path;

use refinery::embed_migrations;
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags};

embed_migrations!("migrations");

/// A fond SQLite database connection.
///
/// Wraps a `rusqlite::Connection` with migrations, WAL mode,
/// and foreign key enforcement. The database is a derived index —
/// `.cook` files are the source of truth.
pub struct FondDb {
    conn: Connection,
}

impl FondDb {
    /// Open (or create) a database file and run migrations.
    pub fn open(path: &Path) -> Result<Self, crate::StoreError> {
        let mut conn = Connection::open(path).map_err(|e| crate::StoreError::Database {
            message: format!("failed to open database: {e}"),
        })?;
        Self::init(&mut conn)?;
        Ok(Self { conn })
    }

    /// Open (or create) a SQLCipher-encrypted database file with a raw key and
    /// run migrations.
    ///
    /// Fails without creating the file when the linked SQLite is not SQLCipher
    /// or `path` is not a plain file path (URI, `:memory:`). Fails before
    /// migrations when the key is wrong or the file is a plaintext database;
    /// there is no plaintext fallback. When the key is rejected, closing the
    /// connection does not checkpoint a pending WAL into the database; SQLite
    /// may still update the WAL's shared-memory index (`-shm`) or recover a hot
    /// rollback journal, which restores the pre-crash bytes. Temporary tables
    /// and indices are kept in memory.
    ///
    /// An app vault (see [`crate::vault`]) is refused with
    /// [`crate::StoreError::NotAVault`] before anything is written: the CLI
    /// schema never migrates a vault.
    pub fn open_keyed(path: &Path, key: &crate::DbKey) -> Result<Self, crate::StoreError> {
        let mut conn = open_keyed_connection(path, key)?;
        crate::vault::claim_format(&conn, crate::vault::Format::Cli)?;
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
        Self::init(&mut conn)?;
        Ok(Self { conn })
    }

    /// Open an in-memory database for tests.
    pub fn open_memory() -> Result<Self, crate::StoreError> {
        let mut conn = Connection::open_in_memory().map_err(|e| crate::StoreError::Database {
            message: format!("failed to open in-memory database: {e}"),
        })?;
        Self::init(&mut conn)?;
        Ok(Self { conn })
    }

    fn init(conn: &mut Connection) -> Result<(), crate::StoreError> {
        crate::vault::claim_format(conn, crate::vault::Format::Cli)?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(|e| crate::StoreError::Database {
                message: format!("failed to enable foreign keys: {e}"),
            })?;

        let _: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(|e| crate::StoreError::Database {
                message: format!("failed to set WAL mode: {e}"),
            })?;

        migrations::runner()
            .run(conn)
            .map_err(|e| crate::StoreError::Migration {
                message: format!("{e}"),
            })?;

        Ok(())
    }

    /// Get a reference to the underlying connection.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }
}

/// Open `path` with SQLCipher and a raw key, and prove the key.
///
/// Fails without creating the file when the linked SQLite is not SQLCipher or
/// `path` is not a plain file path. Returns the connection with
/// `NO_CKPT_ON_CLOSE` still **on**: the caller checks the file's format first
/// and turns it off only once it accepts the file, so a rejected file's WAL is
/// never checkpointed into it. Temporary tables and indices stay in memory.
pub(crate) fn open_keyed_connection(
    path: &Path,
    key: &crate::DbKey,
) -> Result<Connection, crate::StoreError> {
    crate::cipher::ensure_vault_path(path)?;
    // Check the engine before touching `path`, so plain SQLite creates
    // nothing on disk.
    let probe = Connection::open_in_memory()?;
    crate::cipher::ensure_sqlcipher(&probe)?;
    drop(probe);

    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_PRIVATE_CACHE;
    let conn =
        Connection::open_with_flags(path, flags).map_err(|e| crate::StoreError::Database {
            message: format!("failed to open database: {e}"),
        })?;
    // Until the key is proven and the format accepted, closing must not
    // checkpoint a pending WAL into the database file.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    crate::cipher::apply_key(&conn, key)?;
    conn.pragma_update(None, "temp_store", "MEMORY")
        .map_err(|e| crate::StoreError::Database {
            message: format!("failed to set temp_store: {e}"),
        })?;
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
        .map_err(|_| crate::StoreError::WrongKey)?;
    Ok(conn)
}
