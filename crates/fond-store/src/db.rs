use std::path::Path;

use kafkade_store::{Migration, MigrationSet};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags};

use crate::migration::Kind;

/// The CLI home's migration steps, in order. Released steps never change: the fingerprint test
/// in `tests/migration_sets.rs` fails if one does. A new step is a new file and a new entry.
pub(crate) static CLI_STEPS: &[Migration] = &[
    Migration {
        step: 1,
        name: "initial_schema",
        sql: include_str!("../migrations/V001__initial_schema.sql"),
    },
    Migration {
        step: 2,
        name: "add_total_time_minutes",
        sql: include_str!("../migrations/V002__add_total_time_minutes.sql"),
    },
    Migration {
        step: 3,
        name: "pantry_items",
        sql: include_str!("../migrations/V003__pantry_items.sql"),
    },
    Migration {
        step: 4,
        name: "cook_logs",
        sql: include_str!("../migrations/V004__cook_logs.sql"),
    },
    Migration {
        step: 5,
        name: "notes_ratings",
        sql: include_str!("../migrations/V005__notes_ratings.sql"),
    },
    Migration {
        step: 6,
        name: "user_profiles",
        sql: include_str!("../migrations/V006__user_profiles.sql"),
    },
    Migration {
        step: 7,
        name: "meal_plans",
        sql: include_str!("../migrations/V007__meal_plans.sql"),
    },
    Migration {
        step: 8,
        name: "nutrition_facts",
        sql: include_str!("../migrations/V008__nutrition_facts.sql"),
    },
    Migration {
        step: 9,
        name: "import_review_queue",
        sql: include_str!("../migrations/V009__import_review_queue.sql"),
    },
    Migration {
        step: 10,
        name: "overlay_slug_uuid_identity",
        sql: include_str!("../migrations/V010__overlay_slug_uuid_identity.sql"),
    },
];

/// The CLI home's migration set (`fond-cli`), run by kafkade-core's runner. The name marks every
/// file the set has touched and never changes.
pub static CLI_MIGRATIONS: MigrationSet = MigrationSet::new("fond-cli", CLI_STEPS);

/// A fond SQLite database connection.
///
/// Wraps a `rusqlite::Connection` with migrations ([`CLI_MIGRATIONS`]), WAL mode,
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

    /// Accept the file as a CLI home and migrate it (spec 005,
    /// `contracts/open-and-migrate.md`): a vault, another app's file or a
    /// newer home is refused before anything is written; a home made by a
    /// build that migrated with `refinery` is carried over once.
    fn init(conn: &mut Connection) -> Result<(), crate::StoreError> {
        crate::migration::open_and_migrate(conn, Kind::Cli)?;
        let _: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(|e| crate::StoreError::Database {
                message: format!("failed to set WAL mode: {e}"),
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
