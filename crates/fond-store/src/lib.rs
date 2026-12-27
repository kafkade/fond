//! SQLite persistence, migrations, and FTS5 search for fond.
//!
//! Two storage models live here:
//!
//! - [`vault`]: the app's encrypted vault (ADR-024). It is authoritative: it
//!   holds each recipe's exact Cooklang bytes, revisions, photos, and every
//!   other authored entity, and opens only with a key through SQLCipher.
//! - [`FondDb`]: the CLI developer tool's file-based home (ADR-002). `.cook`
//!   files on disk are the source of truth and `fond reindex` rebuilds the
//!   derived tables of `fond.db` from them.

pub mod backup;
mod cipher;
mod cook_log;
pub mod crypto;
mod db;
mod error;
mod grocery;
mod import_review;
mod legacy;
mod meal_plan;
mod migration;
mod note;
mod nutrition;
pub mod overlay;
mod pantry;
mod paths;
mod rating;
pub mod reindex;
mod repo;
mod scoreboard;
mod user;
pub mod vault;
mod write;

pub use cipher::{CipherInfo, DB_KEY_LEN, DbKey, cipher_version, ensure_sqlcipher, probe_engine};
pub use cook_log::*;
pub use db::*;
pub use error::*;
pub use grocery::*;
pub use import_review::*;
pub use meal_plan::*;
pub use note::*;
pub use nutrition::*;
pub use pantry::*;
pub use paths::*;
pub use rating::*;
pub use reindex::{ReindexReport, reindex, reindex_cancellable};
pub use repo::*;
pub use scoreboard::*;
pub use user::*;
pub use vault::{VAULT_MIGRATIONS, Vault};
pub use write::*;
