//! UniFFI bindings exposing fond's read + cook-mode functionality to Swift.
//!
//! This crate is a thin boundary layer. It wraps the pure-Rust core
//! (`fond-core`, `fond-domain`, `fond-timeline`) and the SQLite index
//! (`fond-store`) behind a single [`FondClient`] interface object and a set of
//! plain data-transfer records. Foreign-language callers (the SwiftUI apps)
//! never see internal types directly, so the FFI ABI stays decoupled from
//! internal refactors.
//!
//! Scope covers read, cook mode, **and editing**: browse/search/view/scale/
//! timeline plus create, edit (metadata + steps), photo attach, and delete —
//! all writing back to the canonical `.cook` files with a lossless Cooklang
//! round-trip.

mod client;
mod dto;
mod error;
mod handle;

pub use client::FondClient;
pub use dto::*;
pub use error::FondError;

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
