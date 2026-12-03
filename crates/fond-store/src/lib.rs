//! SQLite persistence, migrations, and FTS5 search for fond.
//!
//! The database is a derived index — `.cook` recipe files on disk
//! are the source of truth, and `fond reindex` rebuilds the DB
//! from those files. The database is disposable; the files are sacred.

pub mod backup;
mod cipher;
mod cook_log;
pub mod crypto;
mod db;
mod error;
mod grocery;
mod import_review;
mod meal_plan;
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
pub use write::*;
