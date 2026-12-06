//! Backups and exports through the FFI (#184): older `FONDBKP1` archives,
//! and (with SQLCipher) encrypted snapshots and the open export.

use std::fs;

use fond_ffi::{FondError, LegacyBackupKindDto, legacy_backup_kind, open_legacy_backup};
use fond_store::backup::{BackupFile, BackupMode, EntryKind, encode_archive};
use fond_store::crypto::KeyMaterial;
use tempfile::TempDir;

const PASS: &str = "correct horse battery";

fn archive_files() -> Vec<BackupFile> {
    let file = |path: &str, kind, data: &[u8]| BackupFile {
        path: path.into(),
        kind,
        data: data.to_vec(),
    };
    vec![
        file(
            "recipes/adobo.cook",
            EntryKind::Recipe,
            b"---\ntitle: Chicken Adobo\nimage: adobo-photo.jpg\n---\nSimmer @chicken{1%kg}.\n",
        ),
        file(
            "recipes/adobo-photo.jpg",
            EntryKind::Photo,
            b"\xff\xd8adobo",
        ),
        file(
            "recipes/bread.cook",
            EntryKind::Recipe,
            b"---\ntitle: Bread\n---\nKnead @flour{500%g}.\n",
        ),
        file("recipes/bread.png", EntryKind::Photo, b"\x89PNGbread"),
        file("overlay/notes.json", EntryKind::Overlay, b"[]"),
        // Points its image at an overlay entry: never attached.
        file(
            "recipes/rice.cook",
            EntryKind::Recipe,
            b"---\ntitle: Rice\nimage: ../overlay/notes.json\n---\nRinse @rice{1%cup}.\n",
        ),
        file("recipes/sneaky.png", EntryKind::Overlay, b"not a photo"),
        file(
            "recipes/sneaky.cook",
            EntryKind::Recipe,
            b"---\ntitle: Sneaky\n---\nStir.\n",
        ),
    ]
}

fn write(dir: &TempDir, name: &str, bytes: &[u8]) -> String {
    let path = dir.path().join(name);
    fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn older_backups_are_classified_and_opened_by_kind() {
    let dir = TempDir::new().unwrap();
    let files = archive_files();
    let plain = write(
        &dir,
        "plain.fondbak",
        &encode_archive(&files, BackupMode::Plaintext, None).unwrap(),
    );
    let pass = write(
        &dir,
        "pass.fondbak",
        &encode_archive(
            &files,
            BackupMode::Encrypted,
            Some(&KeyMaterial::Passphrase(PASS.into())),
        )
        .unwrap(),
    );
    let keychain = write(
        &dir,
        "key.fondbak",
        &encode_archive(
            &files,
            BackupMode::Encrypted,
            Some(&KeyMaterial::Raw([9; 32])),
        )
        .unwrap(),
    );

    assert_eq!(
        legacy_backup_kind(plain.clone()).unwrap(),
        LegacyBackupKindDto::Plaintext
    );
    assert_eq!(
        legacy_backup_kind(pass.clone()).unwrap(),
        LegacyBackupKindDto::Passphrase
    );
    assert_eq!(
        legacy_backup_kind(keychain.clone()).unwrap(),
        LegacyBackupKindDto::Keychain
    );

    assert_eq!(open_legacy_backup(plain, None).unwrap().recipe_count(), 4);
    assert_eq!(
        open_legacy_backup(pass.clone(), Some(PASS.into()))
            .unwrap()
            .recipe_count(),
        4
    );
    for wrong in [None, Some("not the passphrase".to_string())] {
        assert!(matches!(
            open_legacy_backup(pass.clone(), wrong),
            Err(FondError::InvalidArgument { .. })
        ));
    }
    assert!(open_legacy_backup(keychain, None).is_err());
}

#[test]
fn damaged_foreign_or_oversized_files_are_refused() {
    let dir = TempDir::new().unwrap();
    let mut bytes = encode_archive(&archive_files(), BackupMode::Plaintext, None).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    let damaged = write(&dir, "damaged.fondbak", &bytes);
    assert!(open_legacy_backup(damaged, None).is_err());

    let foreign = write(&dir, "notes.txt", b"just some text");
    assert!(legacy_backup_kind(foreign.clone()).is_err());
    assert!(open_legacy_backup(foreign, None).is_err());

    let big = dir.path().join("big.fondbak");
    let f = fs::File::create(&big).unwrap();
    f.set_len(fond_ffi::MAX_LEGACY_BACKUP_BYTES + 1).unwrap();
    assert!(matches!(
        open_legacy_backup(big.to_string_lossy().into_owned(), None),
        Err(FondError::InvalidArgument { .. })
    ));
    assert!(
        open_legacy_backup(
            dir.path().join("missing").to_string_lossy().into_owned(),
            None
        )
        .is_err()
    );
}

#[cfg(feature = "sqlcipher")]
mod encrypted {
    use super::*;
    use fond_ffi::{FondVault, ScanCancel, check_snapshot_file};

    const SNAP_PASS: &str = "a long kitchen passphrase";

    fn open(dir: &TempDir) -> std::sync::Arc<FondVault> {
        FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32]).unwrap()
    }

    fn texts(vault: &FondVault) -> Vec<String> {
        let mut out: Vec<String> = vault
            .list_recipes(None)
            .unwrap()
            .into_iter()
            .map(|r| vault.get_recipe(r.id).unwrap().unwrap().text)
            .collect();
        out.sort();
        out
    }

    fn library() -> (TempDir, std::sync::Arc<FondVault>) {
        let dir = TempDir::new().unwrap();
        let vault = open(&dir);
        let id = vault
            .create_recipe(
                "---\ntitle: Adobo\r\n---\nSimmer @chicken{1%kg}.\n".into(),
                None,
            )
            .unwrap();
        vault.attach_photo(id, vec![0xff, 0xd8, 1, 2]).unwrap();
        vault
            .create_recipe(
                "---\ntitle: Bread\n---\nKnead @flour{500%g}.\n".into(),
                None,
            )
            .unwrap();
        (dir, vault)
    }

    #[test]
    fn a_snapshot_restores_into_a_new_library_and_only_there() {
        let (_src, vault) = library();
        let out = TempDir::new().unwrap();
        let path = out
            .path()
            .join("fond.fondbackup")
            .to_string_lossy()
            .into_owned();
        let summary = vault
            .write_snapshot(path.clone(), SNAP_PASS.into(), ScanCancel::new())
            .unwrap();
        assert_eq!((summary.recipes, summary.photos), (2, 1));
        check_snapshot_file(path.clone()).unwrap();

        // An existing file is never overwritten.
        assert!(
            vault
                .write_snapshot(path.clone(), SNAP_PASS.into(), ScanCancel::new())
                .is_err()
        );
        check_snapshot_file(path.clone()).unwrap();

        // A wrong passphrase writes nothing, so a retry on the same staged
        // library succeeds.
        let staged_dir = TempDir::new().unwrap();
        let staged = open(&staged_dir);
        assert!(
            staged
                .restore_snapshot(
                    path.clone(),
                    "the wrong passphrase".into(),
                    ScanCancel::new()
                )
                .is_err()
        );
        assert_eq!(staged.count_recipes().unwrap(), 0);
        let restored = staged
            .restore_snapshot(path.clone(), SNAP_PASS.into(), ScanCancel::new())
            .unwrap();
        assert_eq!(restored, summary);
        assert_eq!(texts(&staged), texts(&vault));
        assert_eq!(staged.sync_opt_in().unwrap(), Some(false));

        // A library that has anything in it never takes a restore.
        assert!(
            vault
                .restore_snapshot(path.clone(), SNAP_PASS.into(), ScanCancel::new())
                .is_err()
        );
        assert!(
            staged
                .restore_snapshot(path, SNAP_PASS.into(), ScanCancel::new())
                .is_err()
        );
    }

    #[test]
    fn a_cancelled_backup_leaves_no_file() {
        let (_src, vault) = library();
        let out = TempDir::new().unwrap();
        let path = out.path().join("cancelled.fondbackup");
        let cancel = ScanCancel::new();
        cancel.cancel();
        assert!(matches!(
            vault.write_snapshot(
                path.to_string_lossy().into_owned(),
                SNAP_PASS.into(),
                cancel
            ),
            Err(FondError::Cancelled)
        ));
        assert!(!path.exists());
    }

    #[test]
    fn an_open_export_comes_back_into_a_new_library() {
        let (_src, vault) = library();
        let out = TempDir::new().unwrap();
        let report = vault
            .write_open_export(out.path().to_string_lossy().into_owned(), ScanCancel::new())
            .unwrap();
        assert_eq!((report.recipes, report.photos), (2, 1));
        assert!(!report.folder.ends_with(".incomplete"));

        let staged_dir = TempDir::new().unwrap();
        let staged = open(&staged_dir);
        let imported = staged
            .import_open_export(report.folder.clone(), ScanCancel::new())
            .unwrap();
        assert_eq!(
            (imported.recipes, imported.photos, imported.changed_files),
            (2, 1, 0)
        );
        assert_eq!(texts(&staged), texts(&vault));
        assert!(matches!(
            staged.import_open_export(format!("{}.incomplete", report.folder), ScanCancel::new()),
            Err(FondError::InvalidArgument { .. })
        ));

        // A manifest naming a file outside the export's layout is refused
        // before anything is read or written.
        let manifest = std::path::Path::new(&report.folder).join("manifest.json");
        let mut json: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        let file = json["recipes"][0]["heads"][0]["file"]
            .as_str()
            .unwrap()
            .to_string();
        json["recipes"][0]["heads"][0]["file"] = format!("../{file}").into();
        fs::write(&manifest, serde_json::to_vec(&json).unwrap()).unwrap();
        let fresh_dir = TempDir::new().unwrap();
        let fresh = open(&fresh_dir);
        assert!(
            fresh
                .import_open_export(report.folder.clone(), ScanCancel::new())
                .is_err()
        );
        assert!(!fresh.is_populated().unwrap());
    }

    #[test]
    fn an_older_backup_imports_recipes_and_photos_once() {
        let dir = TempDir::new().unwrap();
        let vault = open(&dir);
        let archive = write(
            &dir,
            "old.fondbak",
            &encode_archive(&archive_files(), BackupMode::Plaintext, None).unwrap(),
        );
        let archive = open_legacy_backup(archive, None).unwrap();
        let first = vault.import_legacy_backup(archive.clone()).unwrap();
        // Only real photo entries are attached; an image pointing outside
        // the photos is reported, and an overlay entry is never a photo.
        assert_eq!((first.added, first.photos, first.overlay_files), (4, 2, 2));
        assert_eq!(first.photos_skipped, 1);
        let again = vault.import_legacy_backup(archive).unwrap();
        assert_eq!((again.added, again.already_there), (0, 4));
        assert_eq!(vault.count_recipes().unwrap(), 4);
    }

    #[test]
    fn an_invalidated_vault_refuses_work_and_still_closes() {
        let (_src, vault) = library();
        vault.invalidate();
        assert!(matches!(vault.count_recipes(), Err(FondError::Cancelled)));
        vault.close();
        assert!(matches!(vault.count_recipes(), Err(FondError::Closed)));
    }
}
