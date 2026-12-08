//! Sync protocol v1 (ADR-025): the library root key, the recovery kit, the
//! record envelope, the library header, op batches and stream heads, and the
//! enrollment state machine.
//!
//! Pure Rust with no I/O: CloudKit and the Keychain are driven by the app,
//! which feeds results to [`enrollment::Engine`]. Every byte follows ADR-025
//! and is checked against `test-vectors/sync-v1/`.

pub mod batch;
pub mod enrollment;
pub mod envelope;
pub mod header;
pub mod json;
pub mod keys;
pub mod kit;

pub use keys::{
    CTX_BATCH, CTX_CHAIN, CTX_EID, CTX_HEAD, CTX_HEADER, CTX_KIT, CTX_NAME, DerivedKeys,
    GENERATION, PAYLOAD_LEN, RootKey, random_uuid, record_name,
};
pub use kit::{KitError, decode_kit, encode_kit};

/// The random generator failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the system random generator failed")]
pub struct RandomUnavailable;

/// Lowercase hex, as every byte string in JSON (ADR-025 §2).
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Lowercase hex only; uppercase and odd lengths are refused.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2)
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}
