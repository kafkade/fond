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
            assert_eq!(vault.photo_bytes(photo).unwrap().unwrap().bytes, [1, 2, 3]);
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
        assert_eq!(vault.search("chicken".into(), None).unwrap()[0].id, id);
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
        assert_eq!(reopened.list_recipes(None).unwrap().len(), 400);
    }

    const SAMPLE: &str = "---\ntitle: Toast\nservings: 2\ntags: [quick, breakfast]\n---\n\
        Toast @bread{2%slices} for ~{3%minutes}. Spread @butter{1%tbsp} and a pinch of @salt{}.\n";

    #[test]
    fn browse_scale_cook_and_import_on_the_vault() {
        let dir = TempDir::new().unwrap();
        let vault =
            FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32]).unwrap();

        let first = vault
            .import_cook_file("Toast & Jam.cook".into(), SAMPLE.as_bytes().to_vec())
            .unwrap();
        assert!(first.created);
        let ops = vault.is_populated().unwrap();
        let again = vault
            .import_cook_file("Toast & Jam.cook".into(), SAMPLE.as_bytes().to_vec())
            .unwrap();
        assert!(!again.created, "the same bytes import once");
        assert_eq!(again.recipe_id, first.recipe_id);
        assert!(ops);
        assert!(matches!(
            vault.import_cook_file("bad.cook".into(), vec![0xff, 0xfe]),
            Err(FondError::InvalidArgument { .. })
        ));

        let id = first.recipe_id;
        let rows = vault.list_recipes(Some("quick".into())).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].slug, "toast-jam");
        assert_eq!(rows[0].servings, "2");
        assert!(
            vault
                .list_recipes(Some("dinner".into()))
                .unwrap()
                .is_empty()
        );
        let tags = vault.list_tags().unwrap();
        assert_eq!(tags.len(), 2);
        assert_eq!(
            vault
                .search("butter".into(), Some("breakfast".into()))
                .unwrap()
                .len(),
            1
        );

        let detail = vault.get_recipe_detail(id.clone()).unwrap().unwrap();
        assert_eq!(detail.recipe.text, SAMPLE);
        assert_eq!(detail.parsed.as_ref().unwrap().title, "Toast");
        assert!(detail.photos.is_empty());

        let doubled = vault
            .scale_recipe(
                id.clone(),
                fond_ffi::ScaleFactorDto::Multiplier { value: 2.0 },
                false,
            )
            .unwrap();
        assert!(!doubled.rules_applied);
        assert_eq!(doubled.ingredients[0].scaled_quantity.as_deref(), Some("4"));
        let ruled = vault
            .scale_recipe(
                id.clone(),
                fond_ffi::ScaleFactorDto::ToServings { servings: 6 },
                true,
            )
            .unwrap();
        assert!(ruled.rules_applied);
        assert!(!vault.build_timeline(id.clone()).unwrap().nodes.is_empty());
        let scheduled = vault
            .schedule_timeline(id.clone(), "2026-12-04T19:00".into())
            .unwrap();
        assert!(!scheduled.nodes.is_empty());

        // Photos and thumbnails follow the recipe's visibility.
        let photo = vault.attach_photo(id.clone(), vec![1, 2, 3]).unwrap();
        let rows = vault.list_recipes(None).unwrap();
        assert_eq!(rows[0].cover_photo_id.as_deref(), Some(photo.as_str()));
        let asset = vault.photos(id.clone()).unwrap()[0].asset_id.clone();
        assert_eq!(rows[0].cover_asset_id.as_deref(), Some(asset.as_str()));
        assert!(
            vault
                .set_photo_thumbnail(photo.clone(), asset.clone(), vec![9; 8], 4, 2)
                .unwrap()
        );
        let thumb = vault.photo_thumbnail(photo.clone()).unwrap().unwrap();
        assert_eq!((thumb.asset_id.as_str(), thumb.width), (asset.as_str(), 4));

        vault.delete_recipe(id.clone()).unwrap();
        assert!(vault.get_recipe_detail(id.clone()).unwrap().is_none());
        assert!(vault.photo_bytes(photo.clone()).unwrap().is_none());
        assert!(vault.photo_thumbnail(photo).unwrap().is_none());
        assert!(matches!(
            vault.scale_recipe(
                id.clone(),
                fond_ffi::ScaleFactorDto::Multiplier { value: 2.0 },
                false
            ),
            Err(FondError::RecordNotFound { .. })
        ));
        assert!(matches!(
            vault.build_timeline(id),
            Err(FondError::RecordNotFound { .. })
        ));
    }

    // Folder reading needs descriptor-relative opens (unix only).
    #[cfg(unix)]
    #[test]
    fn a_cook_folder_previews_then_imports_with_photos_once() {
        use fond_ffi::{
            CookFileProbeDto, CookFileStatusDto, CookFolder, CookImportResultDto, ScanCancel,
        };

        let home = TempDir::new().unwrap();
        fs::create_dir_all(home.path().join("recipes/sides")).unwrap();
        fs::create_dir_all(home.path().join("photos/ab")).unwrap();
        let toast = "---\ntitle: Toast\nimage: photos/ab/cd.jpg\n---\nToast @bread{2%slices}.\n";
        fs::write(home.path().join("recipes/toast.cook"), toast).unwrap();
        fs::write(home.path().join("photos/ab/cd.jpg"), b"jpeg").unwrap();
        fs::write(
            home.path().join("recipes/sides/toast.cook"),
            "Other toast.\n",
        )
        .unwrap();
        fs::write(home.path().join("recipes/soup.cook"), SAMPLE).unwrap();

        let dir = TempDir::new().unwrap();
        let vault =
            FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32]).unwrap();
        // soup.cook holds the sample's bytes, already in the library.
        vault
            .import_cook_file("Toast & Jam.cook".into(), SAMPLE.as_bytes().to_vec())
            .unwrap();

        let folder = CookFolder::open(home.path().to_string_lossy().into_owned()).unwrap();
        let scan = folder.scan(ScanCancel::new()).unwrap();
        let paths: Vec<_> = scan
            .recipes
            .iter()
            .map(|r| r.display_path.as_str())
            .collect();
        assert_eq!(paths, ["soup.cook", "toast.cook", "sides/toast.cook"]);
        let probes = scan
            .recipes
            .iter()
            .map(|r| CookFileProbeDto {
                digest: r.digest.clone(),
                slug: r.slug.clone(),
                text_json_len: r.text_json_len,
            })
            .collect();
        let status = vault.classify_cook_files(probes).unwrap();
        assert!(matches!(status[0], CookFileStatusDto::Imported { .. }));
        assert_eq!(status[1], CookFileStatusDto::New);
        assert_eq!(status[2], CookFileStatusDto::SameName { recipe_id: None });
        // Too long beats same name: it can't be selected as a copy.
        let oversized = vault
            .classify_cook_files(vec![CookFileProbeDto {
                digest: scan.recipes[2].digest.clone(),
                slug: "toast-jam".into(),
                text_json_len: 10 * 1024 * 1024,
            }])
            .unwrap();
        assert_eq!(oversized, [CookFileStatusDto::TooLarge]);

        let r = &scan.recipes[1];
        let import = || {
            let bytes = folder.read_recipe(r.path.clone()).unwrap();
            let photos = r
                .photos
                .iter()
                .map(|p| folder.read_photo(p.path.clone()).unwrap())
                .collect();
            vault
                .import_cook_recipe(r.file_name.clone(), bytes, photos, r.digest.clone(), false)
                .unwrap()
        };
        let CookImportResultDto::Created {
            recipe_id,
            photos: 1,
        } = import()
        else {
            panic!("first import creates the recipe and its photo");
        };
        assert_eq!(
            import(),
            CookImportResultDto::Existing {
                recipe_id: recipe_id.clone()
            }
        );
        assert_eq!(vault.photos(recipe_id.clone()).unwrap().len(), 1);

        // The second toast.cook now has a taken name: skipped unless allowed.
        let side = &scan.recipes[2];
        let bytes = folder.read_recipe(side.path.clone()).unwrap();
        assert_eq!(
            vault
                .import_cook_recipe(
                    side.file_name.clone(),
                    bytes.clone(),
                    vec![],
                    side.digest.clone(),
                    false
                )
                .unwrap(),
            CookImportResultDto::SameName { recipe_id }
        );
        // Bytes that changed after the preview are refused.
        assert_eq!(
            vault
                .import_cook_recipe(
                    side.file_name.clone(),
                    b"edited\n".to_vec(),
                    vec![],
                    side.digest.clone(),
                    true
                )
                .unwrap(),
            CookImportResultDto::ChangedSincePreview
        );
        assert!(matches!(
            vault
                .import_cook_recipe(
                    side.file_name.clone(),
                    bytes,
                    vec![],
                    side.digest.clone(),
                    true
                )
                .unwrap(),
            CookImportResultDto::Created { photos: 0, .. }
        ));
        assert_eq!(vault.count_recipes().unwrap(), 3);
    }

    #[test]
    fn editing_round_trip_on_the_vault() {
        use fond_ffi::{
            KeepVersionOutcomeDto, PhotoEditsDto, PhotoSlotDto, PhotoSnapshotDto,
            RecipeEditOutcomeDto,
        };

        let dir = TempDir::new().unwrap();
        let vault =
            FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32]).unwrap();
        let id = vault
            .create_recipe_with_photos(SAMPLE.into(), vec![b"one".to_vec(), b"two".to_vec()])
            .unwrap();
        let rows = vault.list_recipes(None).unwrap();
        assert_eq!(rows[0].slug, "toast");
        let recipe = vault.get_recipe(id.clone()).unwrap().unwrap();
        let photos = vault.photos(id.clone()).unwrap();
        let expected: Vec<PhotoSnapshotDto> = photos.iter().map(Into::into).collect();

        let edits = PhotoEditsDto {
            expected,
            added: vec![b"three".to_vec()],
            replaced: vec![],
            removed: vec![photos[0].id.clone()],
            order: vec![
                PhotoSlotDto::New { index: 0 },
                PhotoSlotDto::Existing {
                    photo_id: photos[1].id.clone(),
                },
            ],
        };
        let out = vault
            .save_recipe_edit(
                id.clone(),
                recipe.displayed_rev.clone(),
                Some(SAMPLE.replace("2%slices", "3%slices")),
                Some(edits),
            )
            .unwrap();
        assert!(matches!(
            out,
            RecipeEditOutcomeDto::Saved {
                rev: Some(_),
                in_conflict: false
            }
        ));
        let now = vault.photos(id.clone()).unwrap();
        assert_eq!(now.len(), 2);
        assert_eq!(
            vault.photo_bytes(now[0].id.clone()).unwrap().unwrap().bytes,
            b"three"
        );

        // A conditional replace of a stale image does nothing.
        assert_eq!(
            vault
                .replace_photo_if(now[0].id.clone(), photos[0].asset_id.clone(), b"x".to_vec())
                .unwrap(),
            None
        );

        // Two versions, compared and resolved.
        let base = vault.get_recipe(id.clone()).unwrap().unwrap().displayed_rev;
        vault
            .save_recipe_text(id.clone(), base.clone(), "mine\n".into())
            .unwrap();
        vault
            .save_recipe_text(id.clone(), base, "theirs\n".into())
            .unwrap();
        let heads = vault.recipe_heads(id.clone()).unwrap();
        let reviewed: Vec<String> = heads.iter().map(|h| h.rev.clone()).collect();
        let keep = heads
            .iter()
            .find(|h| h.text == "mine\n")
            .unwrap()
            .rev
            .clone();
        assert!(matches!(
            vault
                .keep_recipe_version(id.clone(), keep, None, reviewed)
                .unwrap(),
            KeepVersionOutcomeDto::Resolved { copy_id: None, .. }
        ));

        // Delete, Recently Deleted, restore with photos.
        assert!(vault.delete_recipe(id.clone()).unwrap());
        let deleted = vault.list_deleted_recipes().unwrap();
        assert_eq!(deleted[0].id, id);
        let back = vault.restore_recipe_with_photos(id.clone()).unwrap();
        assert_eq!((back.photos_restored, back.photos_missing), (2, 0));
        assert!(vault.list_deleted_recipes().unwrap().is_empty());
        assert_eq!(vault.purge_removed_photo_bytes().unwrap(), 0);
    }

    #[test]
    fn cook_plans_are_tied_to_the_revision_they_were_read_from() {
        use fond_ffi::{CookPlanOutcomeDto, CookServeDto, ScaleFactorDto};

        let dir = TempDir::new().unwrap();
        let vault =
            FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32]).unwrap();
        let id = vault
            .create_recipe_with_photos(SAMPLE.into(), vec![])
            .unwrap();
        let plan = |expected: Option<String>| {
            vault
                .cook_plan(
                    id.clone(),
                    expected,
                    CookServeDto::Asap { now: 1_800_000_000 },
                    Some(ScaleFactorDto::ToServings { servings: 4 }),
                    false,
                )
                .unwrap()
        };
        let CookPlanOutcomeDto::Plan { plan: first } = plan(None) else {
            panic!("expected a plan");
        };
        assert_eq!(first.title, "Toast");
        assert_eq!(first.servings.as_deref(), Some("4"));
        assert_eq!(first.start_at, 1_800_000_000);
        assert_eq!(first.serve_at, 1_800_000_000 + 180);
        assert_eq!(first.steps[0].ingredients[0].quantity.as_deref(), Some("4"));
        assert!(matches!(
            plan(Some(first.revision.clone())),
            CookPlanOutcomeDto::Plan { .. }
        ));

        // An edit, even one that no longer parses, is reported as a change.
        vault
            .save_recipe_text(id.clone(), first.revision.clone(), "[- unclosed\n".into())
            .unwrap();
        assert!(matches!(
            plan(Some(first.revision.clone())),
            CookPlanOutcomeDto::Changed
        ));

        assert!(vault.delete_recipe(id.clone()).unwrap());
        assert!(matches!(
            plan(Some(first.revision)),
            CookPlanOutcomeDto::Missing
        ));
        // The vault still answers after every outcome.
        assert!(vault.list_recipes(None).unwrap().is_empty());
    }

    #[test]
    fn notes_ratings_and_cooks_round_trip_through_the_ffi() {
        use fond_ffi::{CookLogInputDto, NoteChangeDto, new_record_id};

        let dir = TempDir::new().unwrap();
        let vault =
            FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32]).unwrap();
        let id = vault
            .create_recipe_with_photos(SAMPLE.into(), vec![])
            .unwrap();
        let note = vault.add_note(id.clone(), "Crispier bread".into()).unwrap();
        assert!(vault.set_rating(id.clone(), Some(4)).unwrap());
        let log = new_record_id();
        let input = CookLogInputDto {
            started: 1_800_000_000,
            finished: 1_800_000_600,
            steps_done: Some(1),
            steps_total: Some(1),
            notes: None,
        };
        assert!(
            vault
                .log_cook(log.clone(), id.clone(), input.clone())
                .unwrap()
        );
        assert!(
            !vault.log_cook(log.clone(), id.clone(), input).unwrap(),
            "a retry is a no-op"
        );
        assert!(
            vault
                .edit_cook_log(
                    log.clone(),
                    None,
                    NoteChangeDto::Set {
                        text: "Good".into()
                    }
                )
                .unwrap()
        );

        let journal = vault.recipe_journal(id.clone()).unwrap().unwrap();
        assert_eq!(journal.notes[0].id, note);
        assert_eq!(journal.rating, Some(4));
        assert_eq!(journal.cooks[0].finished, 1_800_000_600);
        assert_eq!(journal.cooks[0].notes.as_deref(), Some("Good"));
        let row = &vault.list_recipes(None).unwrap()[0];
        assert_eq!(
            (row.rating, row.last_cooked),
            (Some(4), Some(1_800_000_600))
        );

        assert!(vault.delete_note(note.clone()).unwrap());
        assert!(vault.restore_note(note).unwrap());
        assert!(vault.delete_recipe(id.clone()).unwrap());
        assert!(vault.recipe_journal(id).unwrap().is_none());
    }

    /// #189 (FR-017, SC-008): relock while pantry writes are in flight. Every
    /// add that returned `Ok` is in the reopened vault and nothing else is: no
    /// partial change survives, and the rest fail with `Closed` or
    /// `Cancelled`.
    #[test]
    fn relock_during_pantry_writes_keeps_exactly_the_finished_changes() {
        let dir = TempDir::new().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();
        let vault = FondVault::open(data_dir.clone(), vec![7; 32]).unwrap();
        let writer = {
            let vault = Arc::clone(&vault);
            thread::spawn(move || {
                let mut done = Vec::new();
                for i in 0..2000 {
                    match vault.pantry_add(format!("item {i}")) {
                        Ok(added) => done.push(added.id),
                        Err(FondError::Closed | FondError::Cancelled) => break,
                        Err(other) => panic!("unexpected error: {other}"),
                    }
                }
                done
            })
        };
        thread::sleep(Duration::from_millis(20));
        vault.close();
        let done = writer.join().unwrap();
        assert!(matches!(vault.pantry_items(true), Err(FondError::Closed)));

        let reopened = FondVault::open(data_dir, vec![7; 32]).unwrap();
        let mut stored: Vec<String> = reopened
            .pantry_items(true)
            .unwrap()
            .into_iter()
            .map(|i| i.id)
            .collect();
        let mut done = done;
        stored.sort();
        done.sort();
        assert_eq!(stored, done);
    }

    /// #189 (SC-008): coverage requests racing a relock end in a result or
    /// `Closed`/`Cancelled`, never a crash.
    #[test]
    fn relock_during_coverage_ends_cleanly() {
        let dir = TempDir::new().unwrap();
        let vault =
            FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32]).unwrap();
        let recipe = vault
            .create_recipe("Whisk @eggs{3} with @milk{} and @salt{}.\n".into(), None)
            .unwrap();
        for name in ["eggs", "milk"] {
            vault.pantry_add(name.into()).unwrap();
        }
        let reader = {
            let vault = Arc::clone(&vault);
            thread::spawn(move || {
                loop {
                    match vault.pantry_coverage(recipe.clone(), None) {
                        Ok(_) => {}
                        Err(FondError::Closed | FondError::Cancelled) => return,
                        Err(other) => panic!("unexpected error: {other}"),
                    }
                }
            })
        };
        thread::sleep(Duration::from_millis(20));
        vault.close();
        reader.join().unwrap();
    }

    /// #189 (FR-017): vault migrations run inside `Vault::open_keyed`, which
    /// `FondVault::open` calls through `DbHandle::open` before it returns a
    /// handle, so no pantry call can run while a migration is in progress. A
    /// vault created by this open (every migration applied) takes a pantry
    /// change as its first call, and a reopen (migrations checked again)
    /// keeps it.
    #[test]
    fn pantry_calls_start_only_after_open_has_migrated_the_vault() {
        let dir = TempDir::new().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();
        let vault = FondVault::open(data_dir.clone(), vec![7; 32]).unwrap();
        let id = vault.pantry_add("Eggs".into()).unwrap().id;
        vault.close();
        let reopened = FondVault::open(data_dir, vec![7; 32]).unwrap();
        assert_eq!(reopened.pantry_items(false).unwrap()[0].id, id);
    }

    fn grocery(name: String) -> fond_ffi::GroceryNewDto {
        fond_ffi::GroceryNewDto {
            name,
            qty: None,
            unit: None,
        }
    }

    /// #190 (FR-018, SC-009): relock while recipes' items are added and
    /// cleared with a restock. Each add is five items, and each clear removes
    /// them and restocks the pantry item together, so a partial change would
    /// show.
    #[test]
    fn relock_during_grocery_writes_leaves_no_partial_change() {
        let dir = TempDir::new().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();
        let vault = FondVault::open(data_dir.clone(), vec![7; 32]).unwrap();
        let recipe = vault
            .create_recipe("Boil @water{1%l}.\n".into(), None)
            .unwrap();
        let salt = vault.pantry_add("salt".into()).unwrap().id;
        let writer = {
            let (vault, salt) = (Arc::clone(&vault), salt.clone());
            thread::spawn(move || {
                let step = || -> Result<(), FondError> {
                    vault.pantry_set_present(salt.clone(), false)?;
                    let rows = (0..5).map(|i| grocery(format!("salt {i}"))).collect();
                    let ids = vault.grocery_add_from_recipe(recipe.clone(), rows)?;
                    vault.grocery_set_checked(ids.clone(), true)?;
                    vault.grocery_clear_checked(ids, vec![salt.clone()])?;
                    Ok(())
                };
                loop {
                    match step() {
                        Ok(()) => {}
                        Err(FondError::Closed | FondError::Cancelled) => return,
                        Err(other) => panic!("unexpected error: {other}"),
                    }
                }
            })
        };
        thread::sleep(Duration::from_millis(30));
        vault.close();
        writer.join().unwrap();
        assert!(matches!(vault.grocery_list(), Err(FondError::Closed)));

        let reopened = FondVault::open(data_dir, vec![7; 32]).unwrap();
        let list = reopened.grocery_list().unwrap();
        let to_buy: usize = list.to_buy.iter().map(|a| a.lines.len()).sum();
        let state = (to_buy, list.in_cart.len());
        assert!([(0, 0), (5, 0), (0, 5)].contains(&state), "{state:?}");
        if state != (0, 0) {
            assert!(!reopened.pantry_items(false).unwrap()[0].present);
        }
    }

    /// #190 (SC-009): reviews racing a relock end in a result or
    /// `Closed`/`Cancelled`, never a crash.
    #[test]
    fn relock_during_a_grocery_review_ends_cleanly() {
        let dir = TempDir::new().unwrap();
        let vault =
            FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32]).unwrap();
        let recipe = vault
            .create_recipe("Whisk @eggs{3} with @milk{} and @salt{}.\n".into(), None)
            .unwrap();
        vault.pantry_add("eggs".into()).unwrap();
        let reader = {
            let vault = Arc::clone(&vault);
            thread::spawn(move || {
                loop {
                    match vault.grocery_review(recipe.clone(), None, None, false) {
                        Ok(_) => {}
                        Err(FondError::Closed | FondError::Cancelled) => return,
                        Err(other) => panic!("unexpected error: {other}"),
                    }
                }
            })
        };
        thread::sleep(Duration::from_millis(20));
        vault.close();
        reader.join().unwrap();
    }

    /// #191 (FR-020, SC-010): relock while meals are planned, moved, shopped
    /// for, and removed. Each Add to Groceries is five items in one change,
    /// so a partial change would show as a count that isn't a multiple of
    /// five; at most the last added meal is still planned.
    #[test]
    fn relock_during_plan_actions_leaves_no_partial_change() {
        let dir = TempDir::new().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();
        let vault = FondVault::open(data_dir.clone(), vec![7; 32]).unwrap();
        let recipe = vault
            .create_recipe(
                "Mix @flour{1%cup}, @sugar{2%tbsp}, @eggs{2}, @milk{1%cup}, and @salt{1%pinch}.\n"
                    .into(),
                None,
            )
            .unwrap();
        let writer = {
            let vault = Arc::clone(&vault);
            thread::spawn(move || {
                let step = || -> Result<(), FondError> {
                    let id = vault.plan_add(
                        recipe.clone(),
                        "2027-01-04".into(),
                        fond_ffi::MealDto::Lunch,
                    )?;
                    vault.plan_move(id.clone(), "2027-01-05".into(), fond_ffi::MealDto::Dinner)?;
                    let review = vault.plan_grocery_review(
                        "2027-01-04".into(),
                        "2027-01-10".into(),
                        vec![fond_ffi::PlanChoiceDto {
                            recipe: recipe.clone(),
                            included: Some(true),
                            servings: None,
                        }],
                    )?;
                    let keys = review.lines.iter().map(|l| l.key.clone()).collect();
                    vault.plan_add_to_groceries(review, keys)?;
                    vault.plan_remove(vec![id])?;
                    Ok(())
                };
                loop {
                    match step() {
                        Ok(()) => {}
                        Err(FondError::Closed | FondError::Cancelled) => return,
                        Err(other) => panic!("unexpected error: {other}"),
                    }
                }
            })
        };
        thread::sleep(Duration::from_millis(30));
        vault.close();
        writer.join().unwrap();
        assert!(matches!(
            vault.plan_week("2027-01-04".into(), 2),
            Err(FondError::Closed)
        ));

        let reopened = FondVault::open(data_dir, vec![7; 32]).unwrap();
        let items: usize = reopened
            .grocery_list()
            .unwrap()
            .to_buy
            .iter()
            .flat_map(|a| a.lines.iter())
            .map(|l| l.items.len())
            .sum();
        assert_eq!(items % 5, 0, "{items} items");
        let week = reopened.plan_week("2027-01-04".into(), 2).unwrap();
        let planned: usize = week
            .days
            .iter()
            .flat_map(|d| d.meals.iter())
            .map(|m| m.entries.len())
            .sum();
        assert!(planned <= 1, "{planned} planned");
    }

    /// #191 (SC-010): week reviews racing a relock end in a result or
    /// `Closed`/`Cancelled`, never a crash.
    #[test]
    fn relock_during_a_week_review_ends_cleanly() {
        let dir = TempDir::new().unwrap();
        let vault =
            FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32]).unwrap();
        let recipe = vault
            .create_recipe("Whisk @eggs{3} with @milk{} and @salt{}.\n".into(), None)
            .unwrap();
        vault.pantry_add("eggs".into()).unwrap();
        for day in ["2027-01-04", "2027-01-06"] {
            vault
                .plan_add(recipe.clone(), day.into(), fond_ffi::MealDto::Dinner)
                .unwrap();
        }
        let reader = {
            let vault = Arc::clone(&vault);
            thread::spawn(move || {
                loop {
                    match vault.plan_grocery_review(
                        "2027-01-04".into(),
                        "2027-01-10".into(),
                        vec![],
                    ) {
                        Ok(_) => {}
                        Err(FondError::Closed | FondError::Cancelled) => return,
                        Err(other) => panic!("unexpected error: {other}"),
                    }
                }
            })
        };
        thread::sleep(Duration::from_millis(20));
        vault.close();
        reader.join().unwrap();
    }

    fn paprika(i: usize) -> fond_ffi::PaprikaRecipeDto {
        fond_ffi::PaprikaRecipeDto {
            uid: format!("UID-{i}"),
            fingerprint: fond_ffi::PaprikaFingerprintDto {
                crc32: 0,
                compressed_size: 0,
                uncompressed_size: 0,
            },
            title: format!("Recipe {i}"),
            slug: format!("recipe-{i}"),
            text: format!("---\ntitle: Recipe {i}\n---\nMix @flour{{{i}%g}}.\n"),
            warnings: vec![],
            rating: Some(4),
            note: Some(format!("Note {i}")),
            photos: vec![vec![1, 2, 3, i as u8], vec![4, 5, 6, i as u8]],
        }
    }

    /// The recipe IDs of every import in `reopened`, each checked whole: its
    /// two photos, rating, and note came with it.
    fn whole_imports(reopened: &FondVault) -> Vec<String> {
        let mut ids: Vec<String> = reopened
            .list_recipes(None)
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        for id in &ids {
            assert_eq!(reopened.photos(id.clone()).unwrap().len(), 2);
            let journal = reopened.recipe_journal(id.clone()).unwrap().unwrap();
            assert_eq!((journal.rating, journal.notes.len()), (Some(4), 1));
        }
        ids.sort();
        ids
    }

    /// Spec 007 (T042, FR-014): previews racing a relock end in a result or
    /// `Closed`/`Cancelled`, never a crash.
    #[test]
    fn relock_during_a_paprika_classify_ends_cleanly() {
        let dir = TempDir::new().unwrap();
        let vault =
            FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32]).unwrap();
        vault
            .import_paprika_recipe(paprika(0), vec![], false)
            .unwrap();
        let probes: Vec<_> = (0..200)
            .map(|i| fond_ffi::PaprikaProbeDto {
                uid: format!("UID-{i}"),
                slug: format!("recipe-{i}"),
                text_json_len: 64,
            })
            .collect();
        let reader = {
            let vault = Arc::clone(&vault);
            thread::spawn(move || {
                loop {
                    match vault.classify_paprika(probes.clone()) {
                        Ok(statuses) => assert_eq!(statuses.len(), 200),
                        Err(FondError::Closed | FondError::Cancelled) => return,
                        Err(other) => panic!("unexpected error: {other}"),
                    }
                }
            })
        };
        thread::sleep(Duration::from_millis(20));
        vault.close();
        reader.join().unwrap();
    }

    /// Spec 007 (T042, FR-014): relock while Paprika recipes are imported.
    /// Every import that returned `Created` is in the reopened vault with its
    /// photos, rating, and note, and nothing else is.
    #[test]
    fn relock_during_paprika_imports_leaves_no_partial_import() {
        let dir = TempDir::new().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();
        let vault = FondVault::open(data_dir.clone(), vec![7; 32]).unwrap();
        let writer = {
            let vault = Arc::clone(&vault);
            thread::spawn(move || {
                let mut done = Vec::new();
                for i in 0..2000 {
                    match vault.import_paprika_recipe(paprika(i), vec![], false) {
                        Ok(fond_ffi::PaprikaImportResultDto::Created { recipe_id, .. }) => {
                            done.push(recipe_id)
                        }
                        Ok(other) => panic!("unexpected result: {other:?}"),
                        Err(FondError::Closed | FondError::Cancelled) => break,
                        Err(other) => panic!("unexpected error: {other}"),
                    }
                }
                done
            })
        };
        thread::sleep(Duration::from_millis(30));
        vault.close();
        let mut done = writer.join().unwrap();
        assert!(matches!(vault.import_draft_count(), Err(FondError::Closed)));

        let reopened = FondVault::open(data_dir, vec![7; 32]).unwrap();
        done.sort();
        assert_eq!(whole_imports(&reopened), done);
    }

    /// Spec 007 (T042, FR-014): relock while queued drafts are saved. Each
    /// save imports the recipe and removes its draft together, so a saved
    /// recipe is whole and its draft is gone, and every other draft stays.
    #[test]
    fn relock_during_draft_saves_leaves_no_partial_change() {
        const DRAFTS: usize = 300;
        let dir = TempDir::new().unwrap();
        let data_dir = dir.path().to_string_lossy().into_owned();
        let vault = FondVault::open(data_dir.clone(), vec![7; 32]).unwrap();
        let drafts: Vec<String> = (0..DRAFTS)
            .map(|i| {
                match vault
                    .import_paprika_recipe(paprika(i), vec!["needs review".into()], false)
                    .unwrap()
                {
                    fond_ffi::PaprikaImportResultDto::Queued { draft_id } => draft_id,
                    other => panic!("unexpected result: {other:?}"),
                }
            })
            .collect();
        let writer = {
            let vault = Arc::clone(&vault);
            thread::spawn(move || {
                let mut saved = Vec::new();
                for (i, draft) in drafts.into_iter().enumerate() {
                    let text = format!("---\ntitle: Recipe {i}\n---\nEdited.\n");
                    match vault.save_import_draft(draft, text) {
                        Ok(fond_ffi::DraftSaveDto::Saved { recipe_id }) => saved.push(recipe_id),
                        Ok(other) => panic!("unexpected result: {other:?}"),
                        Err(FondError::Closed | FondError::Cancelled) => break,
                        Err(other) => panic!("unexpected error: {other}"),
                    }
                }
                saved
            })
        };
        thread::sleep(Duration::from_millis(20));
        vault.close();
        let mut saved = writer.join().unwrap();
        assert!(matches!(vault.import_drafts(), Err(FondError::Closed)));

        let reopened = FondVault::open(data_dir, vec![7; 32]).unwrap();
        saved.sort();
        assert_eq!(whole_imports(&reopened), saved);
        assert_eq!(
            reopened.import_draft_count().unwrap() as usize,
            DRAFTS - saved.len()
        );
    }
}
