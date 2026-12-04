//! The vault on a real SQLCipher file (#177). Run with `--features sqlcipher`;
//! on Apple hosts source `apple/scripts/sqlcipher-env.sh` first.
#![cfg(feature = "sqlcipher")]

use std::path::{Path, PathBuf};

use fond_store::vault::{SaveOutcome, SourceKey};
use fond_store::{DbKey, FondDb, StoreError, Vault};

const TEXT_MARKER: &str = "FOND-RECIPE-MARKER-c41b";
const PHOTO_MARKER: &str = "FOND-PHOTO-MARKER-9e07";
const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";

fn key(byte: u8) -> DbKey {
    DbKey::from_bytes([byte; 32])
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w == needle.as_bytes())
}

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut p = db.as_os_str().to_owned();
    p.push(suffix);
    p.into()
}

/// N-04 corpus: the domain fixtures plus files that stress comments, unknown
/// metadata, line endings, whitespace, a BOM, and non-ASCII text.
fn corpus() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fond-domain/tests/fixtures");
    let mut out: Vec<(String, String)> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "cook"))
        .map(|p| {
            (
                p.file_stem().unwrap().to_string_lossy().into_owned(),
                std::fs::read_to_string(&p).unwrap(),
            )
        })
        .collect();
    out.sort();
    assert!(out.len() >= 10, "domain fixtures are present");
    let extra: [(&str, &str); 9] = [
        (
            "comments",
            "-- a line comment\nMix @flour{200%g} [- block\ncomment -] and @water{120%ml}.\n",
        ),
        (
            "unknown-meta",
            "---\ntitle: Odd Meta\nx-unknown: keep me\nnested:\n  deep: [1, 2]\n---\n\
             >> legacy: value\n\nStir.\n",
        ),
        (
            "crlf",
            "---\r\ntitle: CRLF\r\n---\r\nBoil @water{1%l}.\r\n\r\nServe.\r\n",
        ),
        ("mixed-endings", "One\r\nTwo\nThree\rFour\n"),
        (
            "whitespace",
            "Trailing   \n\tTabbed @salt{}.\t\n\n\n\nEnd.   ",
        ),
        ("bom", "\u{feff}BOM first: @sugar{1%tbsp}.\n"),
        ("unicode", "Crème brûlée — 焦糖布丁 🍮\n"),
        ("no-final-newline", "No trailing newline"),
        ("blank", "\n\n  \n"),
    ];
    out.extend(
        extra
            .iter()
            .map(|(n, t)| ((*n).to_string(), (*t).to_string())),
    );
    out
}

#[test]
fn cooklang_bytes_survive_create_reopen_and_rebuild() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    let corpus = corpus();
    let mut ids = Vec::new();
    {
        let vault = Vault::open_keyed(&path, &key(7)).unwrap();
        for (name, text) in &corpus {
            ids.push(vault.create_recipe(text, Some(name)).unwrap());
        }
        let key = SourceKey::cook_file(corpus[0].1.as_bytes());
        vault
            .import_recipe(&key, &corpus[0].1, Some("imported"), None)
            .unwrap();
    }

    let vault = Vault::open_keyed(&path, &key(7)).unwrap();
    let outbox = vault.outbox().unwrap();
    let report = vault.rebuild_projections(&|| false).unwrap();
    assert_eq!(report.projected, corpus.len() + 1);
    assert_eq!(vault.outbox().unwrap(), outbox, "rebuild writes no ops");
    for ((name, text), id) in corpus.iter().zip(&ids) {
        let view = vault.recipe(*id).unwrap().unwrap();
        assert_eq!(view.text.as_bytes(), text.as_bytes(), "{name}");
        assert_eq!(view.slug, *name);
        assert_eq!(
            fond_domain::CookDocument::parse(text).emit(),
            *text,
            "{name}: lossless edit layer"
        );
        assert_eq!(
            vault
                .save_recipe_text(*id, view.displayed_rev, text)
                .unwrap(),
            SaveOutcome::NoChange,
            "{name}"
        );
    }
    assert_eq!(vault.count_recipes().unwrap() as usize, corpus.len() + 1);
}

#[test]
fn recipe_text_and_photos_are_ciphertext_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    let vault = Vault::open_keyed(&path, &key(3)).unwrap();
    let id = vault
        .create_recipe(&format!("Note: {TEXT_MARKER}\n"), Some("secret"))
        .unwrap();
    let mut photo = vec![0u8; 64 * 1024];
    photo[1000..1000 + PHOTO_MARKER.len()].copy_from_slice(PHOTO_MARKER.as_bytes());
    vault.attach_photo(id, &photo).unwrap();

    // The writes are in the live WAL; nothing readable there.
    let wal = std::fs::read(sidecar(&path, "-wal")).unwrap();
    assert!(wal.len() > 4096);
    assert!(!contains(&wal, TEXT_MARKER) && !contains(&wal, PHOTO_MARKER));
    drop(vault);

    let bytes = std::fs::read(&path).unwrap();
    assert_ne!(&bytes[..16], SQLITE_HEADER, "header must be encrypted");
    assert!(!contains(&bytes, TEXT_MARKER) && !contains(&bytes, PHOTO_MARKER));
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            ["vault.db", "vault.db-wal", "vault.db-shm"].contains(&name.as_str()),
            "unexpected file {name}"
        );
    }

    let vault = Vault::open_keyed(&path, &key(3)).unwrap();
    assert!(
        vault
            .recipe(id)
            .unwrap()
            .unwrap()
            .text
            .contains(TEXT_MARKER)
    );
    let photos = vault.photos_for_recipe(id).unwrap();
    assert_eq!(vault.photo_bytes(photos[0].id).unwrap().unwrap(), photo);
}

#[test]
fn wrong_key_plaintext_and_foreign_formats_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    drop(Vault::open_keyed(&path, &key(1)).unwrap());
    assert!(matches!(
        Vault::open_keyed(&path, &key(2)),
        Err(StoreError::WrongKey)
    ));
    // A vault is never migrated as a CLI database.
    assert!(matches!(
        FondDb::open_keyed(&path, &key(1)),
        Err(StoreError::NotAVault)
    ));
    assert!(Vault::open_keyed(&path, &key(1)).is_ok());

    // A keyed CLI-schema database is not a vault, and is left as it was.
    let cli = dir.path().join("cli.db");
    drop(FondDb::open_keyed(&cli, &key(1)).unwrap());
    let before = std::fs::read(&cli).unwrap();
    assert!(matches!(
        Vault::open_keyed(&cli, &key(1)),
        Err(StoreError::NotAVault)
    ));
    assert_eq!(std::fs::read(&cli).unwrap(), before);

    // A plaintext database never opens as a vault.
    let plain = dir.path().join("plain.db");
    drop(FondDb::open(&plain).unwrap());
    assert!(matches!(
        Vault::open_keyed(&plain, &key(1)),
        Err(StoreError::WrongKey)
    ));
}
