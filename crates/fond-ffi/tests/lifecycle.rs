//! Library lifecycle through the FFI (#175): keyed open, wrong key, close
//! (relock) during a long operation, and use after close.

use std::fs;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use fond_ffi::{FondClient, FondError};
use tempfile::TempDir;

fn seed_recipes(dir: &std::path::Path, n: usize) {
    let recipes = dir.join("recipes");
    fs::create_dir_all(&recipes).unwrap();
    for i in 0..n {
        fs::write(
            recipes.join(format!("r{i:04}.cook")),
            format!("---\ntitle: Recipe {i}\ntags:\n  - t{}\n---\n\nBoil @water{{1%l}} for ~{{10%minutes}}.\n", i % 7),
        )
        .unwrap();
    }
}

#[test]
fn close_is_idempotent_and_later_calls_fail_with_closed() {
    let dir = TempDir::new().unwrap();
    let client = FondClient::new(dir.path().to_string_lossy().into_owned()).unwrap();
    assert!(client.is_open());
    client.close();
    client.close();
    assert!(!client.is_open());
    assert!(matches!(client.count_recipes(), Err(FondError::Closed)));
    assert!(matches!(client.reindex(), Err(FondError::Closed)));
}

#[test]
fn relock_during_reindex_never_leaves_a_partial_index() {
    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().to_string_lossy().into_owned();
    seed_recipes(dir.path(), 5);
    {
        let client = FondClient::new(data_dir.clone()).unwrap();
        assert_eq!(client.reindex().unwrap().indexed, 5);
    }

    seed_recipes(dir.path(), 1500);
    let client = FondClient::new(data_dir.clone()).unwrap();
    let runner = {
        let client = Arc::clone(&client);
        thread::spawn(move || client.reindex())
    };
    thread::sleep(Duration::from_millis(5));
    client.close();

    match runner.join().unwrap() {
        Ok(report) => assert_eq!(report.indexed, 1500),
        Err(FondError::Cancelled) => {}
        Err(other) => panic!("expected success or Cancelled, got {other}"),
    }
    assert!(matches!(client.count_recipes(), Err(FondError::Closed)));

    let reopened = FondClient::new(data_dir).unwrap();
    let count = reopened.count_recipes().unwrap();
    assert!(count == 5 || count == 1500, "partial index: {count}");
}

#[test]
fn bad_key_length_is_rejected() {
    let dir = TempDir::new().unwrap();
    let err = FondClient::open_encrypted(dir.path().to_string_lossy().into_owned(), vec![1; 16])
        .err()
        .unwrap();
    assert!(matches!(err, FondError::InvalidArgument { .. }));
    assert!(!dir.path().join("vault.db").exists());
}

#[cfg(not(feature = "sqlcipher"))]
#[test]
fn encrypted_open_needs_sqlcipher_and_writes_nothing() {
    let dir = TempDir::new().unwrap();
    let err = FondClient::open_encrypted(dir.path().to_string_lossy().into_owned(), vec![7; 32])
        .err()
        .unwrap();
    assert!(matches!(err, FondError::EncryptionUnavailable { .. }));
    assert!(!dir.path().join("vault.db").exists());
}

#[cfg(feature = "sqlcipher")]
mod encrypted {
    use super::*;

    #[test]
    fn keyed_open_round_trips_and_a_wrong_key_fails() {
        let dir = TempDir::new().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();
        seed_recipes(dir.path(), 3);
        {
            let client = FondClient::open_encrypted(data_dir.clone(), vec![7; 32]).unwrap();
            assert_eq!(client.reindex().unwrap().indexed, 3);
            client.close();
        }

        let err = FondClient::open_encrypted(data_dir.clone(), vec![8; 32])
            .err()
            .unwrap();
        assert!(matches!(err, FondError::WrongKey));

        let client = FondClient::open_encrypted(data_dir, vec![7; 32]).unwrap();
        assert_eq!(client.count_recipes().unwrap(), 3);
    }

    #[test]
    fn an_encrypted_library_never_opens_without_its_key() {
        let dir = TempDir::new().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();
        FondClient::open_encrypted(data_dir.clone(), vec![7; 32])
            .unwrap()
            .close();
        // Put the vault where the plaintext constructor looks for its index.
        fs::copy(dir.path().join("vault.db"), dir.path().join("fond.db")).unwrap();
        assert!(FondClient::new(data_dir).is_err());
    }

    #[test]
    fn a_plaintext_library_is_not_opened_as_encrypted() {
        let dir = TempDir::new().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();
        FondClient::new(data_dir.clone()).unwrap().close();
        fs::copy(dir.path().join("fond.db"), dir.path().join("vault.db")).unwrap();
        let err = FondClient::open_encrypted(data_dir, vec![7; 32])
            .err()
            .unwrap();
        assert!(matches!(err, FondError::WrongKey));
    }
}
