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
    let cipher = info
        .cipher_version
        .as_deref()
        .expect("SQLCipher must be linked");
    assert!(
        version(cipher) >= vec![4, 20, 0],
        "SQLCipher {cipher} is affected by CVE-2026-119375 (#219)"
    );
    assert!(
        version(&info.sqlite_version) >= vec![3, 54, 0],
        "SQLCipher's SQLite {} is affected by CVE-2026-119375 (#219)",
        info.sqlite_version
    );
    let provider = info
        .cipher_provider
        .expect("keyed connection reports a provider");
    if cfg!(target_vendor = "apple") {
        assert_eq!(provider, "commoncrypto");
    }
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

// ── Cross-build compatibility (#219, spec 002 FR-008) ───────────────

const COMPAT_PASS: &str = "a long kitchen passphrase for compat";

fn compat_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(
        std::env::var("FOND_COMPAT_DIR")
            .expect("set FOND_COMPAT_DIR to a folder outside the repository"),
    )
}

/// Every authored value the fixture holds, as text, for exact comparison.
fn compat_dump(v: &fond_store::Vault, recipe: uuid::Uuid) -> String {
    let view = v.recipe(recipe).unwrap().expect("the recipe");
    let photos: Vec<(uuid::Uuid, Vec<u8>)> = v
        .photos_for_recipe(recipe)
        .unwrap()
        .into_iter()
        .map(|p| (p.id, v.photo_bytes(p.id).unwrap().expect("photo bytes")))
        .collect();
    let journal = v.recipe_journal(recipe).unwrap().expect("the journal");
    let pantry: Vec<_> = v
        .pantry_items(true)
        .unwrap()
        .into_iter()
        .map(|p| {
            (
                p.id, p.name, p.present, p.qty, p.unit, p.par, p.expiry, p.deleted,
            )
        })
        .collect();
    format!(
        "text={:?}\nslug={}\nphotos={photos:?}\nnotes={:?}\nrating={:?}\ncooks={:?}\npantry={pantry:?}\n",
        view.text, view.slug, journal.notes, journal.rating, journal.cooks
    )
}

/// Run on the old build: a vault, a snapshot, and the expected dump.
#[test]
#[ignore = "writes the compatibility fixture; run with FOND_COMPAT_DIR"]
fn compat_fixture_write() {
    use fond_store::vault::{CookLogInput, PantryEdit, TextEdit};
    let dir = compat_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let v = fond_store::Vault::open_keyed(&dir.join("vault.db"), &key(0x2b)).unwrap();
    let recipe = v
        .create_recipe(
            "---\ntitle: Compat Adobo\nservings: 4\n---\nSimmer @chicken thighs{1%kg} with @soy sauce{1/2%cup}.\n",
            None,
        )
        .unwrap();
    v.attach_photo(recipe, &[0xff, 0xd8, 0xff, 0xe0, 1, 2, 3, 4, 5])
        .unwrap();
    v.add_note(recipe, "Brown the chicken first.").unwrap();
    v.set_rating(recipe, Some(4)).unwrap();
    v.log_cook(
        uuid::Uuid::now_v7(),
        recipe,
        &CookLogInput {
            started: "2026-12-16T10:00:00Z".into(),
            finished: "2026-12-16T11:00:00Z".into(),
            steps_done: Some(1),
            steps_total: Some(1),
            notes: Some("Good.".into()),
        },
    )
    .unwrap();
    let soy = v.pantry_add("Soy sauce").unwrap().id;
    v.pantry_edit(
        soy,
        &PantryEdit {
            qty: TextEdit::Set("1/2".into()),
            unit: TextEdit::Set("bottle".into()),
            par: TextEdit::Set("1".into()),
            expiry: TextEdit::Set("2027-01-31".into()),
            ..PantryEdit::default()
        },
    )
    .unwrap();
    let rice = v.pantry_add("Rice").unwrap().id;
    v.pantry_set_present(rice, false).unwrap();
    v.pantry_delete(v.pantry_add("Saffron").unwrap().id)
        .unwrap();

    let mut snapshot = std::fs::File::create(dir.join("library.fondbackup")).unwrap();
    v.write_snapshot(&mut snapshot, COMPAT_PASS, "compat", &|| false)
        .unwrap();
    std::fs::write(dir.join("recipe-id"), recipe.to_string()).unwrap();
    std::fs::write(dir.join("expected.txt"), compat_dump(&v, recipe)).unwrap();
    std::fs::write(
        dir.join("engine.txt"),
        format!("{:?}", probe_engine().unwrap()),
    )
    .unwrap();
}

/// Run on the new build: the old vault and its snapshot read back exactly.
#[test]
#[ignore = "reads the compatibility fixture; run with FOND_COMPAT_DIR"]
fn compat_fixture_read() {
    let dir = compat_dir();
    let expected = std::fs::read_to_string(dir.join("expected.txt")).unwrap();
    let recipe: uuid::Uuid = std::fs::read_to_string(dir.join("recipe-id"))
        .unwrap()
        .parse()
        .unwrap();

    // Work on copies so the fixture can be read again.
    let work = tempfile::tempdir().unwrap();
    for name in ["vault.db", "vault.db-wal", "vault.db-shm"] {
        if dir.join(name).exists() {
            std::fs::copy(dir.join(name), work.path().join(name)).unwrap();
        }
    }
    let old = fond_store::Vault::open_keyed(&work.path().join("vault.db"), &key(0x2b)).unwrap();
    assert_eq!(
        compat_dump(&old, recipe),
        expected,
        "the old vault reads back unchanged"
    );

    let target =
        fond_store::Vault::open_keyed(&work.path().join("restored.db"), &key(0x3c)).unwrap();
    let mut snapshot = std::fs::File::open(dir.join("library.fondbackup")).unwrap();
    target
        .restore_snapshot(&mut snapshot, COMPAT_PASS, &|| false)
        .unwrap();
    assert_eq!(
        compat_dump(&target, recipe),
        expected,
        "the old snapshot restores unchanged"
    );
}
