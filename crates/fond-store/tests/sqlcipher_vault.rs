//! SQLCipher keyed-open tests (#171). Run with `--features sqlcipher`; on Apple
//! hosts source `apple/scripts/sqlcipher-env.sh` first.
#![cfg(feature = "sqlcipher")]

use std::path::Path;

use fond_store::{DbKey, FondDb, StoreError, ensure_sqlcipher, probe_engine};

const MARKER: &str = "FOND-PLAINTEXT-MARKER-7f3a9c";
const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";

fn key(byte: u8) -> DbKey {
    DbKey::from_bytes([byte; 32])
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w == needle.as_bytes())
}

fn wal_path(db: &Path) -> std::path::PathBuf {
    let mut p = db.as_os_str().to_owned();
    p.push("-wal");
    p.into()
}

fn insert_marker(db: &FondDb) {
    db.conn()
        .execute_batch(&format!(
            "CREATE TABLE spike(t TEXT); INSERT INTO spike VALUES ('{MARKER}');"
        ))
        .unwrap();
}

fn read_marker(db: &FondDb) -> String {
    db.conn()
        .query_row("SELECT t FROM spike", [], |r| r.get(0))
        .unwrap()
}

fn assert_crypto_err(result: Result<FondDb, StoreError>) {
    match result {
        Err(StoreError::Crypto { .. }) => {}
        Err(other) => panic!("expected a crypto error, got {other}"),
        Ok(_) => panic!("expected the open to fail"),
    }
}

fn assert_wrong_key(result: Result<FondDb, StoreError>) {
    match result {
        Err(StoreError::WrongKey) => {}
        Err(other) => panic!("expected WrongKey, got {other}"),
        Ok(_) => panic!("expected the open to fail"),
    }
}

#[test]
fn engine_is_sqlcipher_on_the_shipped_provider() {
    let info = probe_engine().unwrap();
    assert!(info.cipher_version.is_some(), "SQLCipher must be linked");
    let provider = info
        .cipher_provider
        .expect("keyed connection reports a provider");
    if cfg!(target_vendor = "apple") {
        assert_eq!(provider, "commoncrypto");
    }
}

fn wal_len(path: &Path) -> u64 {
    std::fs::metadata(wal_path(path)).map_or(0, |m| m.len())
}

#[test]
fn keyed_vault_round_trips_and_stays_ciphertext() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");

    let db = FondDb::open_keyed(&path, &key(7)).unwrap();
    ensure_sqlcipher(db.conn()).unwrap();
    let mode: String = db
        .conn()
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    let temp_store: i64 = db
        .conn()
        .query_row("PRAGMA temp_store", [], |r| r.get(0))
        .unwrap();
    assert_eq!(temp_store, 2, "temp tables must stay in memory");

    // Keep the marker's frames in the live WAL until we have scanned them.
    db.conn()
        .execute_batch("PRAGMA wal_autocheckpoint = 0;")
        .unwrap();
    let before = wal_len(&path);
    insert_marker(&db);
    assert!(
        wal_len(&path) > before,
        "the marker transaction must append WAL frames"
    );
    let wal = std::fs::read(wal_path(&path)).unwrap();
    assert!(!contains(&wal, MARKER), "WAL leaked plaintext");

    db.conn()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    drop(db);

    let bytes = std::fs::read(&path).unwrap();
    assert!(
        bytes.len() > 4096,
        "checkpoint must write pages to the db file"
    );
    assert_ne!(&bytes[..16], SQLITE_HEADER, "header must be encrypted");
    assert!(!contains(&bytes, MARKER), "database file leaked plaintext");

    let reopened = FondDb::open_keyed(&path, &key(7)).unwrap();
    assert_eq!(read_marker(&reopened), MARKER);
}

#[test]
fn plaintext_positive_control_finds_the_marker() {
    // Proves the scans above can see the marker, in the live WAL and in the
    // database file, when it is not encrypted.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plain.db");
    let db = FondDb::open(&path).unwrap();
    db.conn()
        .execute_batch("PRAGMA wal_autocheckpoint = 0;")
        .unwrap();
    insert_marker(&db);
    assert!(contains(&std::fs::read(wal_path(&path)).unwrap(), MARKER));
    db.conn()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    drop(db);

    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[..16], SQLITE_HEADER);
    assert!(contains(&bytes, MARKER));
}

#[test]
fn uri_and_memory_paths_are_refused_before_touching_disk() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("vault.db");
    let uri = format!("file:{}?cache=shared", target.display());

    assert_crypto_err(FondDb::open_keyed(Path::new(&uri), &key(5)));
    assert_crypto_err(FondDb::open_keyed(Path::new(":memory:"), &key(5)));
    assert!(!target.exists());
}

#[test]
fn wrong_key_fails_cleanly_and_leaves_the_file_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    {
        let db = FondDb::open_keyed(&path, &key(1)).unwrap();
        insert_marker(&db);
    }
    let before = std::fs::read(&path).unwrap();

    assert_wrong_key(FondDb::open_keyed(&path, &key(2)));

    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(
        read_marker(&FondDb::open_keyed(&path, &key(1)).unwrap()),
        MARKER
    );
}

#[test]
fn wrong_key_does_not_checkpoint_a_pending_wal() {
    // Snapshot a vault mid-write, as if the writer was killed: committed
    // frames are still only in the WAL.
    let dir = tempfile::tempdir().unwrap();
    let live = dir.path().join("live.db");
    let db = FondDb::open_keyed(&live, &key(6)).unwrap();
    db.conn()
        .execute_batch("PRAGMA wal_autocheckpoint = 0;")
        .unwrap();
    insert_marker(&db);
    let crashed = dir.path().join("crashed.db");
    std::fs::copy(&live, &crashed).unwrap();
    std::fs::copy(wal_path(&live), wal_path(&crashed)).unwrap();
    drop(db);

    let db_before = std::fs::read(&crashed).unwrap();
    let wal_before = std::fs::read(wal_path(&crashed)).unwrap();
    assert!(!wal_before.is_empty());

    assert_wrong_key(FondDb::open_keyed(&crashed, &key(9)));

    assert_eq!(std::fs::read(&crashed).unwrap(), db_before);
    assert_eq!(std::fs::read(wal_path(&crashed)).unwrap(), wal_before);
    // The right key still recovers the committed marker from the WAL.
    assert_eq!(
        read_marker(&FondDb::open_keyed(&crashed, &key(6)).unwrap()),
        MARKER
    );
}

#[test]
fn encrypted_vault_never_opens_without_a_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    drop(FondDb::open_keyed(&path, &key(3)).unwrap());
    let before = std::fs::read(&path).unwrap();

    assert!(FondDb::open(&path).is_err(), "no plaintext fallback");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn a_plaintext_database_is_not_opened_as_a_vault() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plain.db");
    {
        let db = FondDb::open(&path).unwrap();
        insert_marker(&db);
        db.conn()
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
    }
    let before = std::fs::read(&path).unwrap();

    assert_wrong_key(FondDb::open_keyed(&path, &key(4)));

    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn key_debug_output_is_redacted() {
    assert_eq!(format!("{:?}", key(0xab)), "DbKey(..)");
}
