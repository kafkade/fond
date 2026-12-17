//! The plaintext guard (#171) in the default build, where rusqlite links plain
//! SQLite: a keyed open must refuse instead of writing an unencrypted vault.
#![cfg(not(feature = "sqlcipher"))]

use fond_store::{DbKey, FondDb, StoreError, ensure_sqlcipher, probe_engine};

#[test]
fn keyed_open_refuses_plain_sqlite() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");

    match FondDb::open_keyed(&path, &DbKey::from_bytes([9; 32])) {
        Err(StoreError::EncryptionUnavailable { message }) => {
            assert!(message.contains("SQLCipher is not active"))
        }
        Err(other) => panic!("expected the SQLCipher guard, got {other}"),
        Ok(_) => panic!("plain SQLite must not open a keyed vault"),
    }
    assert!(!path.exists(), "nothing may be created on disk");
}

#[test]
fn guard_and_probe_report_plain_sqlite() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    assert!(ensure_sqlcipher(&conn).is_err());

    let info = probe_engine().unwrap();
    assert!(
        version(&info.sqlite_version) >= vec![3, 54, 0],
        "SQLite {} is affected by CVE-2026-119375 (#219)",
        info.sqlite_version
    );
    assert_eq!(info.cipher_version, None);
    assert_eq!(info.cipher_provider, None);
}

/// `"3.54.1"` or `"4.20.0 community"` as numbers, for version floors (#219).
fn version(text: &str) -> Vec<u32> {
    text.split_whitespace()
        .next()
        .unwrap_or("")
        .split('.')
        .map(|part| part.parse().expect("a numeric version"))
        .collect()
}
