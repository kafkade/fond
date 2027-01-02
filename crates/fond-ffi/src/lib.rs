//! UniFFI bindings exposing fond's read + cook-mode functionality to Swift.
//!
//! This crate is a thin boundary layer. It wraps the pure-Rust core
//! (`fond-core`, `fond-domain`, `fond-timeline`) and `fond-store` behind two
//! interface objects and a set of plain data-transfer records:
//! [`FondVault`], the encrypted vault that the app is moving to (ADR-024), and
//! [`FondClient`], today's plaintext legacy index over `.cook` files.
//! Foreign-language callers (the SwiftUI apps) never see internal types
//! directly, so the FFI ABI stays decoupled from internal refactors.
//!
//! `FondClient` covers read, cook mode, and editing that writes `.cook` files.
//! `FondVault` covers keyed open and close, recipes (exact text, revisions,
//! conflicts, rename, delete, restore), photos, search, and projection rebuild.
//! [`CookFolder`] reads a picked folder of `.cook` files for import, and
//! [`PaprikaExport`] a Paprika export file.

mod backup;
mod client;
mod cook;
mod dto;
mod editing;
mod error;
mod folder;
mod grocery;
mod handle;
mod import;
mod journal;
mod pantry;
mod paprika;
mod plan;
mod switch;
mod sync;
mod vault;

pub use backup::*;
pub use client::FondClient;
pub use cook::*;
pub use dto::*;
pub use editing::*;
pub use error::FondError;
pub use folder::*;
pub use grocery::*;
pub use import::*;
pub use journal::*;
pub use pantry::*;
pub use paprika::*;
pub use plan::*;
pub use switch::*;
pub use sync::*;
pub use vault::*;

/// Report the SQLite library linked into this binary.
///
/// A diagnostic for apps and tests: an Apple build must report a SQLCipher
/// version and the `commoncrypto` provider. It opens a scratch in-memory
/// database only; it never touches a data directory.
#[uniffi::export]
pub fn storage_engine() -> Result<StorageEngineDto, FondError> {
    Ok(fond_store::probe_engine()?.into())
}

uniffi::setup_scaffolding!();
