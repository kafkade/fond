//! The app's encrypted vault (ADR-024 D-04, D-05, D-09): format v1.
//!
//! One SQLCipher database per device holds every authored entity. Each recipe
//! is a durable UUID with its exact Cooklang bytes, a revision graph, and
//! deletes; photos are bounded blobs; every entity carries its scope and, when
//! personal, its owner. Every mutation writes its ops (ADR-025 §6.2) and one
//! outbox row in the same transaction. Structured recipe rows and full-text
//! search are projections that [`Vault::rebuild_projections`] recreates without
//! touching authored rows. The format is specified in
//! `docs/vault-format-v1.md`.
//!
//! A vault opens only with a key through SQLCipher; there is no plaintext
//! constructor. The CLI's file-based home ([`crate::FondDb`]) never opens a
//! vault, and a vault never opens a CLI database.

mod edit;
mod entity;
mod export;
mod grocery;
mod hlc;
mod ids;
mod import;
mod jcs;
mod join;
mod journal;
mod ops;
mod pantry;
mod photo;
mod plan;
mod projection;
mod recipe;
mod schema;
mod snapshot;
mod sync;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use kafkade_store::{Migration, MigrationSet};
use rusqlite::{Connection, InterruptHandle, OptionalExtension};
use uuid::Uuid;

pub use edit::{
    DeletedRecipe, EditOutcome, HeadInfo, KeepOutcome, MAX_EDIT_PHOTO_BYTES, MAX_EDIT_PHOTOS,
    PHOTO_RETENTION_DAYS, PhotoEdits, PhotoSlot, PhotoSnapshot, RestoreOutcome,
};
pub use entity::FieldValue;
pub use export::{DirFiles, ExportFiles, ExportImportReport, ExportReport};
pub use grocery::{
    GroceryClear, GroceryEdit, GroceryNew, GroceryRow, GroceryView, RestockCandidate,
};
pub use hlc::Hlc;
pub use ids::{SourceKey, SourceNamespace, derive_eid, normalized_name};
pub use import::{
    Draft, DraftSave, DraftSummary, DraftWrite, ImportProbe, ImportStatus, ImportWrite, NewImport,
};
pub use jcs::Json;
pub use journal::{
    CookLogInput, CookLogRow, MAX_JOURNAL_TEXT_BYTES, NoteRow, RecipeJournal, TextEdit,
    time_text_of,
};
pub use ops::{MAX_BATCH_BODY, OpRecord, OutboxEntry};
pub use pantry::{
    PantryAdd, PantryAddOutcome, PantryChange, PantryEdit, PantryRename, PantryRow, PantryUpdate,
};
pub use photo::{MAX_PHOTO_BYTES, MAX_THUMBNAIL_BYTES, PhotoInfo, StoredThumbnail, Thumbnail};
pub use plan::{
    PlanGroceries, PlanGroceriesResult, PlanGroceryItem, PlanRow, PlanSlot, PlanView, PlannedRecipe,
};
pub use projection::{
    PROJECTION_VERSION, ProjectedRecipe, ProjectionStatus, RebuildReport, RefreshStep, TagCount,
};
pub use recipe::{
    CookImportOutcome, CookImportStatus, ImportOutcome, MAX_IMPORT_PHOTO_BYTES, MAX_IMPORT_PHOTOS,
    MAX_IMPORT_TEXT_JSON_LEN, RecipeDocument, RecipeView, SaveOutcome, SourceInfo,
};
pub use schema::{EntityKind, FieldSpec, FieldType, Identity, Scope};
pub use snapshot::{
    ChunkReader, ChunkWriter, DEFAULT_CHUNK_SIZE, HEADER_LEN, KDF_PROFILE, MIN_PASSPHRASE_CHARS,
    PAYLOAD_KEY_CONTEXT, SNAPSHOT_MAGIC, SnapshotHeader, SnapshotParams, SnapshotSummary,
    normalize_passphrase, payload_key, read_snapshot_header,
};

use crate::{DbKey, StoreError};

/// The vault's migration steps, in order. Released steps never change: the fingerprint test in
/// `tests/migration_sets.rs` fails if one does. A new step is a new file and a new entry.
pub(crate) static VAULT_STEPS: &[Migration] = &[
    Migration {
        step: 1,
        name: "vault_format_v1",
        sql: include_str!("../../vault-migrations/V001__vault_format_v1.sql"),
    },
    Migration {
        step: 2,
        name: "sync_outbox_inbox",
        sql: include_str!("../../vault-migrations/V002__sync_outbox_inbox.sql"),
    },
    Migration {
        step: 3,
        name: "sync_join",
        sql: include_str!("../../vault-migrations/V003__sync_join.sql"),
    },
    Migration {
        step: 4,
        name: "import_drafts",
        sql: include_str!("../../vault-migrations/V004__import_drafts.sql"),
    },
];

/// The vault's migration set (`fond-vault`), run by kafkade-core's runner. The name marks every
/// vault and never changes.
pub static VAULT_MIGRATIONS: MigrationSet = MigrationSet::new("fond-vault", VAULT_STEPS);
/// Value of `vault_meta.format`.
const FORMAT: &str = "fond-vault";
/// `vault_meta` key of the device-local sync choice.
const SYNC_OPT_IN: &str = "sync_opt_in";
/// `vault_meta` key of the device-local enrollment state (#186): the pinned
/// library and any create or join intent, which can hold the library root
/// before it reaches the Keychain. Never an op; never in snapshots or exports.
const SYNC_ENROLLMENT: &str = "sync_enrollment";
/// The newest vault format this build reads and writes.
pub const FORMAT_VERSION: u32 = 1;

/// A source of Unix milliseconds. Injectable so tests control the HLC.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

fn system_clock() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// An open vault.
pub struct Vault {
    conn: Connection,
    clock: Clock,
    /// The projection authorizer's mode: `true` only while a projection
    /// rebuild holds the guard (ADR-026).
    projection_only: Arc<AtomicBool>,
}

impl Vault {
    /// Open (or create) the SQLCipher vault at `path` with a raw 256-bit key
    /// and migrate it.
    ///
    /// Fails without creating the file when SQLCipher is not linked or `path`
    /// is not a plain file path; with [`StoreError::WrongKey`] for a wrong key
    /// or a plaintext file; with [`StoreError::NotAVault`] for a keyed database
    /// that is not a vault (for example a CLI-schema database); and with
    /// [`StoreError::UnsupportedVaultFormat`] for a newer vault. Until the
    /// format is accepted, closing never checkpoints a pending WAL into the
    /// file. Opening an existing vault writes no ops.
    pub fn open_keyed(path: &Path, key: &DbKey) -> Result<Self, StoreError> {
        let mut conn = crate::db::open_keyed_connection(path, key)?;
        init(&mut conn)?;
        let projection_only = projection::install_authorizer(&mut conn)?;
        Ok(Self {
            conn,
            clock: Arc::new(system_clock),
            projection_only,
        })
    }

    /// An in-memory, **unencrypted** vault for in-crate unit tests only.
    #[cfg(test)]
    pub(crate) fn open_in_memory_for_tests() -> Self {
        let mut conn = Connection::open_in_memory().expect("in-memory database");
        init(&mut conn).expect("vault migrations");
        let projection_only =
            projection::install_authorizer(&mut conn).expect("projection authorizer");
        Self {
            conn,
            clock: Arc::new(system_clock),
            projection_only,
        }
    }

    /// Replace the clock used for HLC ticks and timestamps.
    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
    }

    pub(crate) fn now_ms(&self) -> u64 {
        (self.clock)()
    }

    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    /// A handle that interrupts the statement running on this vault from
    /// another thread.
    pub fn interrupt_handle(&self) -> InterruptHandle {
        self.conn.get_interrupt_handle()
    }

    /// The local user that personal records belong to, once the first
    /// mutation has created it.
    pub fn owner(&self) -> Result<Option<Uuid>, StoreError> {
        meta_get(&self.conn, "owner_user")?
            .map(|s| {
                ids::parse_uuid(&s).ok_or_else(|| StoreError::Database {
                    message: "vault owner is not a canonical UUID".into(),
                })
            })
            .transpose()
    }

    /// Whether any authored entity exists, tombstones included (the
    /// populated-vault check of ADR-025 §7.3). Opening a vault never makes it
    /// populated; the first mutation does.
    pub fn is_populated(&self) -> Result<bool, StoreError> {
        for kind in EntityKind::ALL {
            let sql = format!("SELECT EXISTS (SELECT 1 FROM {})", kind.table());
            if self.conn.query_row(&sql, [], |r| r.get::<_, bool>(0))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The persisted hybrid logical clock.
    pub fn hlc(&self) -> Result<Hlc, StoreError> {
        hlc::load(&self.conn)
    }

    /// Whether the owner chose to sync this vault (`None` until they decide).
    ///
    /// A device-local setting in `vault_meta`, never an op: it is recorded on
    /// this device by the owner (onboarding or Settings), and enrollment (#186)
    /// starts only when it is `Some(true)` (ADR-025 §7.3, R-18).
    pub fn sync_opt_in(&self) -> Result<Option<bool>, StoreError> {
        Ok(match meta_get(&self.conn, SYNC_OPT_IN)?.as_deref() {
            Some("1") => Some(true),
            Some("0") => Some(false),
            _ => None,
        })
    }

    /// The stored enrollment state (`None` when there is none).
    pub fn sync_enrollment(&self) -> Result<Option<zeroize::Zeroizing<String>>, StoreError> {
        Ok(meta_get(&self.conn, SYNC_ENROLLMENT)?.map(zeroize::Zeroizing::new))
    }

    /// Replace the enrollment state (`None` removes it) and, when given, the
    /// sync choice, in one transaction.
    pub fn commit_sync_enrollment(
        &self,
        state: Option<&str>,
        opt_in: Option<bool>,
    ) -> Result<(), StoreError> {
        // Enrollment authorizes CloudKit and Keychain writes: durable commits.
        self.durably(|conn| {
            let tx = conn.unchecked_transaction()?;
            match state {
                Some(text) => tx.execute(
                    "INSERT INTO vault_meta (key, value) VALUES (?1, ?2) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    [SYNC_ENROLLMENT, text],
                )?,
                None => {
                    // Forgetting the library drops its upload and inbox state too.
                    sync::clear_sync_tables(&tx)?;
                    tx.execute("DELETE FROM vault_meta WHERE key = ?1", [SYNC_ENROLLMENT])?
                }
            };
            if let Some(enabled) = opt_in {
                tx.execute(
                    "INSERT INTO vault_meta (key, value) VALUES (?1, ?2) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    [SYNC_OPT_IN, if enabled { "1" } else { "0" }],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Record the owner's sync choice on this device.
    pub fn set_sync_opt_in(&self, enabled: bool) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO vault_meta (key, value) VALUES (?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [SYNC_OPT_IN, if enabled { "1" } else { "0" }],
        )?;
        Ok(())
    }
}

/// Refuse a vault whose `vault_meta` names another format or a newer version. Reads only.
pub(crate) fn check_meta(conn: &Connection) -> Result<(), StoreError> {
    let has_meta: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'vault_meta')",
        [],
        |r| r.get(0),
    )?;
    if !has_meta {
        return Ok(());
    }
    if meta_get(conn, "format")?.as_deref() != Some(FORMAT) {
        return Err(StoreError::NotAVault);
    }
    let version = meta_get(conn, "format_version")?.unwrap_or_default();
    match version.parse::<u32>() {
        Ok(v) if v <= FORMAT_VERSION => Ok(()),
        _ => Err(StoreError::UnsupportedVaultFormat { found: version }),
    }
}

/// Accept the file as a vault and migrate it (spec 005, `contracts/open-and-migrate.md`): a CLI
/// home, another app's file or a newer vault is refused before anything is written.
pub(crate) fn init(conn: &mut Connection) -> Result<(), StoreError> {
    crate::migration::open_and_migrate(conn, crate::migration::Kind::Vault)?;
    crate::migration::set_wal(conn)?;
    // WAL keeps the vault consistent across crashes; NORMAL may lose only the
    // most recent commits on power loss (spike 005, decision 5).
    conn.execute_batch("PRAGMA synchronous = NORMAL;")?;
    Ok(())
}

fn meta_get(conn: &Connection, key: &str) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row("SELECT value FROM vault_meta WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()?)
}

pub(crate) fn not_found(kind: &str, id: impl std::fmt::Display) -> StoreError {
    StoreError::NotFound {
        what: format!("{kind} {id}"),
    }
}

pub(crate) fn invalid(message: impl Into<String>) -> StoreError {
    StoreError::Invalid {
        message: message.into(),
    }
}

/// UTC RFC 3339 with seconds and `Z` (ADR-025 `time`).
pub(crate) fn time_text(ms: u64) -> String {
    let secs = i64::try_from(ms / 1000).unwrap_or(i64::MAX);
    chrono::DateTime::from_timestamp(secs, 0)
        .unwrap_or_default()
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod tests;
