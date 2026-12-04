//! Library lifecycle through the FFI (#175, #177): keyed vault open, wrong
//! key, close (relock) during a long operation, and use after close.

use std::fs;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use fond_ffi::{FondClient, FondError, FondVault};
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
    let err = FondVault::open(dir.path().to_string_lossy().into_owned(), vec![1; 16])
        .err()
        .unwrap();
    assert!(matches!(err, FondError::InvalidArgument { .. }));
    assert!(!dir.path().join("vault.db").exists());
}

#[cfg(not(feature = "sqlcipher"))]
#[test]
fn vault_open_needs_sqlcipher_and_writes_nothing() {
    let dir = TempDir::new().unwrap();
    let err = FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32])
        .err()
        .unwrap();
    assert!(matches!(err, FondError::EncryptionUnavailable { .. }));
    assert!(!dir.path().join("vault.db").exists());
}

#[cfg(feature = "sqlcipher")]
mod encrypted {
    use super::*;
    use fond_ffi::VaultSaveOutcomeDto;

    const ADOBO: &str = "---\ntitle: Chicken Adobo\r\n---\nSimmer @chicken{1%kg}.\n";

    #[test]
    fn keyed_open_round_trips_exact_text_and_a_wrong_key_fails() {
        let dir = TempDir::new().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();
        let id = {
            let vault = FondVault::open(data_dir.clone(), vec![7; 32]).unwrap();
            assert!(!vault.is_populated().unwrap());
            assert_eq!(vault.sync_opt_in().unwrap(), None);
            vault.set_sync_opt_in(true).unwrap();
            assert!(
                !vault.is_populated().unwrap(),
                "a choice is not authored data"
            );
            let id = vault.create_recipe(ADOBO.into(), None).unwrap();
            let photo = vault.attach_photo(id.clone(), vec![1, 2, 3]).unwrap();
            assert_eq!(vault.photo_bytes(photo).unwrap().unwrap(), [1, 2, 3]);
            vault.close();
            id
        };

        let err = FondVault::open(data_dir.clone(), vec![8; 32])
            .err()
            .unwrap();
        assert!(matches!(err, FondError::WrongKey));

        let vault = FondVault::open(data_dir, vec![7; 32]).unwrap();
        assert_eq!(vault.count_recipes().unwrap(), 1);
        assert_eq!(vault.sync_opt_in().unwrap(), Some(true));
        let recipe = vault.get_recipe(id.clone()).unwrap().unwrap();
        assert_eq!(recipe.text, ADOBO);
        assert_eq!(recipe.slug, "chicken-adobo");
        assert!(matches!(
            vault
                .save_recipe_text(id.clone(), recipe.displayed_rev.clone(), ADOBO.into())
                .unwrap(),
            VaultSaveOutcomeDto::NoChange
        ));
        assert_eq!(vault.search("chicken".into()).unwrap()[0].id, id);
        assert!(matches!(
            vault.get_recipe("NOT-A-UUID".into()),
            Err(FondError::InvalidArgument { .. })
        ));
        assert!(matches!(
            vault.rename_recipe(uuid_v7(), "x".into()),
            Err(FondError::RecordNotFound { .. })
        ));
        assert!(matches!(
            vault.attach_photo(id, vec![0; 10 * 1024 * 1024 + 1]),
            Err(FondError::TooLarge { .. })
        ));
    }

    fn uuid_v7() -> String {
        // A syntactically valid ID that names nothing.
        "01938a6e-7c01-7000-8000-000000000010".into()
    }

    #[test]
    fn a_vault_never_opens_as_the_legacy_index_and_vice_versa() {
        let dir = TempDir::new().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();
        FondVault::open(data_dir.clone(), vec![7; 32])
            .unwrap()
            .close();
        // Put the vault where the plaintext constructor looks for its index.
        fs::copy(dir.path().join("vault.db"), dir.path().join("fond.db")).unwrap();
        assert!(FondClient::new(data_dir).is_err());

        let dir = TempDir::new().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();
        FondClient::new(data_dir.clone()).unwrap().close();
        fs::copy(dir.path().join("fond.db"), dir.path().join("vault.db")).unwrap();
        let err = FondVault::open(data_dir, vec![7; 32]).err().unwrap();
        assert!(matches!(err, FondError::WrongKey));
    }

    #[test]
    fn relock_during_rebuild_never_leaves_a_partial_projection() {
        let dir = TempDir::new().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();
        {
            let vault = FondVault::open(data_dir.clone(), vec![7; 32]).unwrap();
            for i in 0..400 {
                vault
                    .create_recipe(
                        format!("---\ntitle: Recipe {i}\n---\nBoil @water{{1%l}}.\n"),
                        None,
                    )
                    .unwrap();
            }
        }
        let vault = FondVault::open(data_dir.clone(), vec![7; 32]).unwrap();
        let runner = {
            let vault = Arc::clone(&vault);
            thread::spawn(move || vault.rebuild_projections())
        };
        thread::sleep(Duration::from_millis(5));
        vault.close();
        match runner.join().unwrap() {
            Ok(report) => assert_eq!(report.projected, 400),
            Err(FondError::Cancelled) => {}
            Err(other) => panic!("expected success or Cancelled, got {other}"),
        }
        assert!(matches!(vault.count_recipes(), Err(FondError::Closed)));

        let reopened = FondVault::open(data_dir, vec![7; 32]).unwrap();
        assert_eq!(reopened.count_recipes().unwrap(), 400);
        assert_eq!(reopened.list_recipes().unwrap().len(), 400);
    }
}
