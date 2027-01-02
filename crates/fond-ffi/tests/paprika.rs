//! Paprika import through the FFI (spec 007): reading an export, importing
//! clean recipes, the review queue, and re-import, on a keyed vault. Every
//! export is generated here (JSON → gzip → ZIP); there are no binary fixtures.

#![cfg(feature = "sqlcipher")]

use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flate2::Compression;
use flate2::write::GzEncoder;
use fond_ffi::{
    DraftSaveDto, FondError, FondVault, ImportSourceKindDto, ImportStatusDto, PaprikaExport,
    PaprikaFingerprintDto, PaprikaImportResultDto, PaprikaProbeDto, PaprikaProblemDto,
    PaprikaReadDto, PaprikaRecipeDto, PaprikaScanDto, PaprikaScanItemDto, ScanCancel,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;

/// Appears in recipe text; no error may carry it.
const MARKER: &str = "MARKER-7731";

// ─────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn zip_of(entries: Vec<(&str, Vec<u8>)>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let deflated =
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in entries {
        zip.start_file(name, deflated).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn export(recipes: &[(&str, Value)]) -> Vec<u8> {
    zip_of(
        recipes
            .iter()
            .map(|(name, json)| (*name, gzip(json.to_string().as_bytes())))
            .collect(),
    )
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> String {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

fn open_vault() -> (TempDir, Arc<FondVault>) {
    let dir = TempDir::new().unwrap();
    let vault = FondVault::open(dir.path().to_string_lossy().into_owned(), vec![9; 32]).unwrap();
    (dir, vault)
}

fn scan(file: &PaprikaExport) -> PaprikaScanDto {
    file.scan(ScanCancel::new()).unwrap()
}

fn read(file: &PaprikaExport, item: &PaprikaScanItemDto) -> PaprikaRecipeDto {
    match file.read(item.index, item.fingerprint).unwrap() {
        PaprikaReadDto::Recipe { recipe } => recipe,
        PaprikaReadDto::ChangedSincePreview => panic!("the entry changed"),
    }
}

fn probe(item: &PaprikaScanItemDto) -> PaprikaProbeDto {
    PaprikaProbeDto {
        uid: item.uid.clone().unwrap(),
        slug: item.slug.clone(),
        text_json_len: item.text_json_len,
    }
}

fn probes(scan: &PaprikaScanDto) -> Vec<PaprikaProbeDto> {
    scan.items.iter().map(probe).collect()
}

/// Tiny stand-in image bytes, distinct per seed.
fn image(seed: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend((0..64).map(|i: u8| seed.wrapping_add(i)));
    bytes
}

/// A recipe that converts without warnings.
fn clean(uid: &str, name: &str) -> Value {
    json!({
        "uid": uid,
        "name": name,
        "ingredients": "2 cups flour\n1 tsp salt",
        "directions": "Mix everything.\n\nBake for a while.",
    })
}

/// A clean recipe with two photos, a rating, and a note.
fn with_extras(uid: &str, name: &str) -> Value {
    let mut value = clean(uid, name);
    value["rating"] = json!(4);
    value["notes"] = json!("Use less salt next time.");
    value["photo_data"] = json!(STANDARD.encode(image(1)));
    value["photos"] = json!([{ "data": STANDARD.encode(image(2)) }]);
    value
}

/// A recipe the converter warns about: it has no ingredients.
fn warned(uid: &str, name: &str) -> Value {
    json!({
        "uid": uid,
        "name": name,
        "directions": "Toast the bread.",
        "rating": 3,
        "notes": "Good with butter.",
        "photo_data": STANDARD.encode(image(7)),
    })
}

/// A recipe built directly, without an export.
fn dto(uid: &str, title: &str, slug: &str) -> PaprikaRecipeDto {
    PaprikaRecipeDto {
        uid: uid.into(),
        fingerprint: PaprikaFingerprintDto {
            crc32: 0,
            compressed_size: 0,
            uncompressed_size: 0,
        },
        title: title.into(),
        slug: slug.into(),
        text: format!("---\ntitle: {title}\n---\nMix @flour{{2%cups}}.\n"),
        warnings: vec![],
        rating: None,
        note: None,
        photos: vec![],
    }
}

fn assert_no_marker(err: &FondError) {
    let shown = format!("{err} {err:?}");
    assert!(!shown.contains(MARKER), "{shown}");
}

fn created(result: PaprikaImportResultDto) -> (String, u32) {
    match result {
        PaprikaImportResultDto::Created { recipe_id, photos } => (recipe_id, photos),
        other => panic!("expected Created, got {other:?}"),
    }
}

fn queued(result: PaprikaImportResultDto) -> String {
    match result {
        PaprikaImportResultDto::Queued { draft_id } => draft_id,
        other => panic!("expected Queued, got {other:?}"),
    }
}

// ─────────────────────────────────────────────────────────────────
// T021: reading an export
// ─────────────────────────────────────────────────────────────────

#[test]
fn scan_groups_new_needs_review_and_cant_import() {
    let tmp = TempDir::new().unwrap();
    let mut no_uid = clean("x", "No UID");
    no_uid.as_object_mut().unwrap().remove("uid");
    let mut long_note = clean("UID-N", "Long note");
    long_note["notes"] = json!("n".repeat(32 * 1024 + 1));
    let mut entries: Vec<(&str, Vec<u8>)> = [
        ("A.paprikarecipe", with_extras("UID-A", "Apple Pie")),
        ("B.paprikarecipe", warned("UID-B", "Toast")),
        ("A2.paprikarecipe", clean("UID-A", "Apple Pie Again")),
        ("none.paprikarecipe", no_uid),
        ("long.paprikarecipe", long_note),
    ]
    .into_iter()
    .map(|(name, json)| (name, gzip(json.to_string().as_bytes())))
    .collect();
    entries.push(("broken.paprikarecipe", b"not gzip at all".to_vec()));
    entries.push(("readme.txt", b"hello".to_vec()));
    let path = write(tmp.path(), "export.paprikarecipes", &zip_of(entries));

    let scan = scan(&PaprikaExport::open(path).unwrap());
    assert_eq!(scan.skipped_files, 1);
    assert!(!scan.truncated);
    let got: Vec<_> = scan
        .items
        .iter()
        .map(|i| {
            (
                i.entry_name.as_str(),
                i.uid.as_deref(),
                i.warnings.is_empty(),
                i.problem,
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("A.paprikarecipe", Some("UID-A"), true, None),
            ("B.paprikarecipe", Some("UID-B"), false, None),
            (
                "A2.paprikarecipe",
                Some("UID-A"),
                true,
                Some(PaprikaProblemDto::DuplicateUid)
            ),
            (
                "none.paprikarecipe",
                None,
                true,
                Some(PaprikaProblemDto::NoUid)
            ),
            (
                "long.paprikarecipe",
                Some("UID-N"),
                true,
                Some(PaprikaProblemDto::TooLarge)
            ),
            (
                "broken.paprikarecipe",
                None,
                true,
                Some(PaprikaProblemDto::Corrupt)
            ),
        ]
    );
    let a = &scan.items[0];
    assert_eq!(
        (a.title.as_str(), a.slug.as_str()),
        ("Apple Pie", "apple-pie")
    );
    assert_eq!(a.photo_count, 2);
    assert!(a.text_json_len > 0);
}

#[test]
fn errors_never_carry_recipe_text() {
    let tmp = TempDir::new().unwrap();
    let not_export = write(tmp.path(), "notes.paprikarecipes", MARKER.as_bytes());
    let err = PaprikaExport::open(not_export).unwrap_err();
    assert!(matches!(err, FondError::InvalidArgument { .. }), "{err:?}");
    assert_no_marker(&err);

    let missing = tmp.path().join("missing.paprikarecipes");
    let err = PaprikaExport::open(missing.to_string_lossy().into_owned()).unwrap_err();
    assert!(matches!(err, FondError::Io { .. }), "{err:?}");

    let mut no_uid = clean("x", MARKER);
    no_uid.as_object_mut().unwrap().remove("uid");
    let path = write(
        tmp.path(),
        "export.paprikarecipes",
        &zip_of(vec![
            (
                "broken.paprikarecipe",
                gzip(format!("{{\"name\": \"{MARKER}\"").as_bytes()),
            ),
            ("none.paprikarecipe", gzip(no_uid.to_string().as_bytes())),
        ]),
    );
    let file = PaprikaExport::open(path).unwrap();
    let items = scan(&file).items;
    for item in &items {
        let err = file.read(item.index, item.fingerprint).unwrap_err();
        assert!(matches!(err, FondError::InvalidArgument { .. }), "{err:?}");
        assert_no_marker(&err);
    }
    let err = file.read(99, items[0].fingerprint).unwrap_err();
    assert!(matches!(err, FondError::InvalidArgument { .. }), "{err:?}");

    let (_dir, vault) = open_vault();
    let mut long_note = dto("UID-1", "Long note", "long-note");
    long_note.note = Some(format!("{MARKER} {}", "n".repeat(32 * 1024)));
    let mut long_text = dto("UID-2", "Long text", "long-text");
    long_text.text = format!("{MARKER}\n").repeat(64 * 1024);
    let mut bad_rating = dto("UID-3", "Bad rating", "bad-rating");
    bad_rating.rating = Some(6);
    bad_rating.text.push_str(MARKER);
    for (recipe, warnings) in [
        (long_note.clone(), vec![]),
        (long_note, vec!["needs review".to_string()]),
        (long_text, vec![]),
        (bad_rating, vec![]),
    ] {
        let err = vault
            .import_paprika_recipe(recipe, warnings, false)
            .unwrap_err();
        assert!(
            matches!(
                err,
                FondError::InvalidArgument { .. } | FondError::TooLarge { .. }
            ),
            "{err:?}"
        );
        assert_no_marker(&err);
    }
    assert_eq!(vault.count_recipes().unwrap(), 0);
    assert_eq!(vault.import_draft_count().unwrap(), 0);

    let draft = queued(
        vault
            .import_paprika_recipe(dto("UID-4", "Draft", "draft"), vec!["x".into()], false)
            .unwrap(),
    );
    let err = vault
        .save_import_draft(draft.clone(), format!("{MARKER}\n").repeat(64 * 1024))
        .unwrap_err();
    assert!(matches!(err, FondError::TooLarge { .. }), "{err:?}");
    assert_no_marker(&err);
    assert_eq!(vault.import_draft_count().unwrap(), 1);
    let err = vault
        .save_import_draft(draft.to_uppercase(), "Mix.\n".into())
        .unwrap_err();
    assert!(matches!(err, FondError::InvalidArgument { .. }), "{err:?}");
}

#[test]
fn cancel_stops_the_scan_and_the_export_stays_usable() {
    let tmp = TempDir::new().unwrap();
    let path = write(
        tmp.path(),
        "export.paprikarecipes",
        &export(&[("A.paprikarecipe", clean("UID-A", "A"))]),
    );
    let file = PaprikaExport::open(path).unwrap();
    let cancel = ScanCancel::new();
    cancel.cancel();
    assert!(matches!(file.scan(cancel), Err(FondError::Cancelled)));
    assert_eq!(scan(&file).items.len(), 1);
}

#[test]
fn a_rewritten_export_is_changed_since_preview() {
    let tmp = TempDir::new().unwrap();
    let name = "export.paprikarecipes";
    let path = write(
        tmp.path(),
        name,
        &export(&[
            ("A.paprikarecipe", clean("UID-A", "A")),
            ("B.paprikarecipe", clean("UID-B", "B")),
        ]),
    );
    let preview = scan(&PaprikaExport::open(path.clone()).unwrap());
    write(
        tmp.path(),
        name,
        &export(&[
            ("A.paprikarecipe", clean("UID-A", "A")),
            ("B.paprikarecipe", clean("UID-B", "B, edited in Paprika")),
        ]),
    );
    let file = PaprikaExport::open(path).unwrap();
    let [a, b] = [&preview.items[0], &preview.items[1]];
    assert_eq!(read(&file, a).uid, "UID-A");
    assert_eq!(
        file.read(b.index, b.fingerprint).unwrap(),
        PaprikaReadDto::ChangedSincePreview
    );
}

#[test]
fn a_single_recipe_file_reads_as_entry_zero() {
    let tmp = TempDir::new().unwrap();
    let path = write(
        tmp.path(),
        "pie.paprikarecipe",
        &gzip(clean("UID-S", "Single").to_string().as_bytes()),
    );
    let file = PaprikaExport::open(path).unwrap();
    let items = scan(&file).items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].index, 0);
    let recipe = read(&file, &items[0]);
    assert_eq!(
        (recipe.uid.as_str(), recipe.title.as_str()),
        ("UID-S", "Single")
    );
}

// ─────────────────────────────────────────────────────────────────
// T022: classify and import
// ─────────────────────────────────────────────────────────────────

#[test]
fn a_clean_recipe_imports_with_photos_rating_and_note() {
    let tmp = TempDir::new().unwrap();
    let path = write(
        tmp.path(),
        "export.paprikarecipes",
        &export(&[("A.paprikarecipe", with_extras("UID-A", "Apple Pie"))]),
    );
    let file = PaprikaExport::open(path).unwrap();
    let scan = scan(&file);
    let (_dir, vault) = open_vault();
    assert_eq!(
        vault.classify_paprika(probes(&scan)).unwrap(),
        [ImportStatusDto::New]
    );

    let recipe = read(&file, &scan.items[0]);
    assert!(recipe.warnings.is_empty());
    let text = recipe.text.clone();
    let (id, photos) = created(vault.import_paprika_recipe(recipe, vec![], false).unwrap());
    assert_eq!(photos, 2);

    let stored = vault.get_recipe(id.clone()).unwrap().unwrap();
    assert_eq!(stored.text, text);
    assert_eq!(stored.slug, "apple-pie");
    let photos = vault.photos(id.clone()).unwrap();
    assert_eq!(photos.len(), 2);
    let main = vault.photo_bytes(photos[0].id.clone()).unwrap().unwrap();
    assert_eq!(main.bytes, image(1));
    let journal = vault.recipe_journal(id.clone()).unwrap().unwrap();
    assert_eq!(journal.rating, Some(4));
    let notes: Vec<_> = journal.notes.iter().map(|n| n.body.as_str()).collect();
    assert_eq!(notes, ["Use less salt next time."]);
    assert_eq!(vault.import_draft_count().unwrap(), 0);

    assert_eq!(
        vault.classify_paprika(probes(&scan)).unwrap(),
        [ImportStatusDto::Imported { recipe_id: id }]
    );
}

#[test]
fn a_warned_recipe_is_queued_for_review() {
    let tmp = TempDir::new().unwrap();
    let path = write(
        tmp.path(),
        "export.paprikarecipes",
        &export(&[
            ("B.paprikarecipe", warned("UID-B", "Toast")),
            ("C.paprikarecipe", clean("UID-C", "Cake")),
        ]),
    );
    let file = PaprikaExport::open(path).unwrap();
    let scan = scan(&file);
    let (_dir, vault) = open_vault();

    let toast = read(&file, &scan.items[0]);
    assert!(!toast.warnings.is_empty());
    let draft_b = queued(
        vault
            .import_paprika_recipe(toast.clone(), vec![], false)
            .unwrap(),
    );
    // A photo the app left out is a warning too.
    let cake = read(&file, &scan.items[1]);
    assert!(cake.warnings.is_empty());
    let left_out = "Photo 2 couldn't be stored, so it was left out.".to_string();
    let draft_c = queued(
        vault
            .import_paprika_recipe(cake, vec![left_out.clone()], false)
            .unwrap(),
    );
    assert_eq!(vault.count_recipes().unwrap(), 0);
    assert!(
        vault
            .import_draft(draft_c.clone())
            .unwrap()
            .unwrap()
            .warnings
            .contains(&left_out)
    );

    assert_eq!(
        vault.classify_paprika(probes(&scan)).unwrap(),
        [
            ImportStatusDto::WaitingForReview {
                draft_id: draft_b.clone()
            },
            ImportStatusDto::WaitingForReview { draft_id: draft_c },
        ]
    );
    assert_eq!(
        vault.import_paprika_recipe(toast, vec![], false).unwrap(),
        PaprikaImportResultDto::AlreadyWaiting { draft_id: draft_b }
    );
    assert_eq!(vault.import_draft_count().unwrap(), 2);
}

#[test]
fn a_taken_name_is_skipped_unless_a_copy_is_allowed() {
    let (_dir, vault) = open_vault();
    let existing = vault
        .create_recipe("---\ntitle: Pie\n---\nBake.\n".into(), Some("pie".into()))
        .unwrap();
    let probe = |uid: &str, slug: &str| PaprikaProbeDto {
        uid: uid.into(),
        slug: slug.into(),
        text_json_len: 10,
    };
    assert_eq!(
        vault
            .classify_paprika(vec![
                probe("UID-1", "pie"),
                probe("UID-2", "cake"),
                probe("UID-3", "cake"),
            ])
            .unwrap(),
        [
            ImportStatusDto::SameName {
                recipe_id: Some(existing.clone())
            },
            ImportStatusDto::New,
            ImportStatusDto::SameName { recipe_id: None },
        ]
    );
    let huge = PaprikaProbeDto {
        text_json_len: 1 << 30,
        ..probe("UID-4", "huge")
    };
    assert_eq!(
        vault.classify_paprika(vec![huge]).unwrap(),
        [ImportStatusDto::TooLong]
    );

    assert_eq!(
        vault
            .import_paprika_recipe(dto("UID-1", "Pie", "pie"), vec![], false)
            .unwrap(),
        PaprikaImportResultDto::SameName {
            recipe_id: existing.clone()
        }
    );
    assert_eq!(vault.count_recipes().unwrap(), 1);
    let (copy, _) = created(
        vault
            .import_paprika_recipe(dto("UID-1", "Pie", "pie"), vec![], true)
            .unwrap(),
    );
    assert_ne!(copy, existing);
    assert_eq!(vault.count_recipes().unwrap(), 2);
}

#[test]
fn a_blank_uid_is_refused() {
    let (_dir, vault) = open_vault();
    let err = vault
        .import_paprika_recipe(dto("", "Pie", "pie"), vec![], false)
        .unwrap_err();
    assert!(matches!(err, FondError::InvalidArgument { .. }), "{err:?}");
    let err = vault
        .classify_paprika(vec![PaprikaProbeDto {
            uid: String::new(),
            slug: "pie".into(),
            text_json_len: 1,
        }])
        .unwrap_err();
    assert!(matches!(err, FondError::InvalidArgument { .. }), "{err:?}");
}

// ─────────────────────────────────────────────────────────────────
// T031: the review queue
// ─────────────────────────────────────────────────────────────────

#[test]
fn drafts_list_open_save_and_discard() {
    let tmp = TempDir::new().unwrap();
    let path = write(
        tmp.path(),
        "export.paprikarecipes",
        &export(&[
            ("B.paprikarecipe", warned("UID-B", "Toast")),
            ("D.paprikarecipe", warned("UID-D", "Dip")),
        ]),
    );
    let file = PaprikaExport::open(path).unwrap();
    let scan = scan(&file);
    let (_dir, vault) = open_vault();
    let toast = read(&file, &scan.items[0]);
    let toast_text = toast.text.clone();
    let toast_warnings = toast.warnings.clone();
    let b = queued(vault.import_paprika_recipe(toast, vec![], false).unwrap());
    let d = queued(
        vault
            .import_paprika_recipe(read(&file, &scan.items[1]), vec![], false)
            .unwrap(),
    );
    assert_eq!(vault.import_draft_count().unwrap(), 2);

    let list = vault.import_drafts().unwrap();
    let got: Vec<_> = list
        .iter()
        .map(|s| {
            (
                s.id.as_str(),
                s.title.as_str(),
                s.source,
                s.warning_count,
                s.photo_count,
            )
        })
        .collect();
    let warnings = u32::try_from(toast_warnings.len()).unwrap();
    assert_eq!(
        got,
        [
            (
                b.as_str(),
                "Toast",
                ImportSourceKindDto::Paprika,
                warnings,
                1
            ),
            (d.as_str(), "Dip", ImportSourceKindDto::Paprika, warnings, 1),
        ]
    );
    assert!(list[0].created > 0);

    let draft = vault.import_draft(b.clone()).unwrap().unwrap();
    assert_eq!(draft.id, b);
    assert_eq!(draft.source, ImportSourceKindDto::Paprika);
    assert_eq!(
        (draft.title.as_str(), draft.slug.as_str()),
        ("Toast", "toast")
    );
    assert!(!draft.allow_same_name);
    assert_eq!(draft.text, toast_text);
    assert_eq!(draft.warnings, toast_warnings);
    assert_eq!(draft.rating, Some(3));
    assert_eq!(draft.note.as_deref(), Some("Good with butter."));
    assert_eq!(draft.label, None);
    assert_eq!(draft.photos, [image(7)]);

    let edited = format!("{toast_text}\nSpread @butter{{}}.\n");
    let DraftSaveDto::Saved { recipe_id } =
        vault.save_import_draft(b.clone(), edited.clone()).unwrap()
    else {
        panic!("expected Saved");
    };
    assert_eq!(
        vault.get_recipe(recipe_id.clone()).unwrap().unwrap().text,
        edited
    );
    assert_eq!(vault.photos(recipe_id.clone()).unwrap().len(), 1);
    let journal = vault.recipe_journal(recipe_id.clone()).unwrap().unwrap();
    assert_eq!(journal.rating, Some(3));
    assert_eq!(journal.notes.len(), 1);
    assert_eq!(vault.import_draft_count().unwrap(), 1);
    assert!(vault.import_draft(b.clone()).unwrap().is_none());
    assert_eq!(
        vault.save_import_draft(b, edited).unwrap(),
        DraftSaveDto::Missing
    );
    assert_eq!(
        vault.classify_paprika(vec![probe(&scan.items[0])]).unwrap(),
        [ImportStatusDto::Imported { recipe_id }]
    );

    assert_eq!(vault.discard_import_drafts(vec![d.clone()]).unwrap(), 1);
    assert_eq!(vault.discard_import_drafts(vec![d.clone()]).unwrap(), 0);
    assert!(vault.import_draft(d).unwrap().is_none());
    assert_eq!(vault.import_draft_count().unwrap(), 0);
    assert!(vault.import_drafts().unwrap().is_empty());
}

#[test]
fn saving_a_draft_imported_meanwhile_removes_it_and_writes_nothing() {
    let (_dir, vault) = open_vault();
    let draft = queued(
        vault
            .import_paprika_recipe(dto("UID-1", "Pie", "pie"), vec!["x".into()], false)
            .unwrap(),
    );
    // Another device's import of the same UID, synced here.
    let (recipe_id, _) = created(
        vault
            .import_paprika_recipe(dto("UID-1", "Pie", "pie"), vec![], false)
            .unwrap(),
    );
    let text = vault.get_recipe(recipe_id.clone()).unwrap().unwrap();

    assert_eq!(
        vault
            .save_import_draft(draft.clone(), "Edited.\n".into())
            .unwrap(),
        DraftSaveDto::Existing {
            recipe_id: recipe_id.clone()
        }
    );
    assert_eq!(vault.import_draft_count().unwrap(), 0);
    assert_eq!(vault.count_recipes().unwrap(), 1);
    let after = vault.get_recipe(recipe_id).unwrap().unwrap();
    assert_eq!((after.text, after.heads), (text.text, text.heads));
}

#[test]
fn saving_a_draft_whose_name_was_taken_keeps_it() {
    let (_dir, vault) = open_vault();
    let draft = queued(
        vault
            .import_paprika_recipe(dto("UID-1", "Pie", "pie"), vec!["x".into()], false)
            .unwrap(),
    );
    let existing = vault
        .create_recipe("---\ntitle: Pie\n---\nBake.\n".into(), Some("pie".into()))
        .unwrap();
    assert_eq!(
        vault
            .save_import_draft(draft.clone(), "Mix.\n".into())
            .unwrap(),
        DraftSaveDto::SameName {
            recipe_id: existing
        }
    );
    assert_eq!(vault.count_recipes().unwrap(), 1);
    assert!(vault.import_draft(draft).unwrap().is_some());
}

// ─────────────────────────────────────────────────────────────────
// T038: importing the same export again
// ─────────────────────────────────────────────────────────────────

#[test]
fn reimport_recognizes_imported_and_deleted_recipes_and_writes_nothing() {
    let tmp = TempDir::new().unwrap();
    let path = write(
        tmp.path(),
        "export.paprikarecipes",
        &export(&[
            ("A.paprikarecipe", with_extras("UID-A", "Apple Pie")),
            ("C.paprikarecipe", clean("UID-C", "Cake")),
            ("B.paprikarecipe", warned("UID-B", "Toast")),
        ]),
    );
    let (_dir, vault) = open_vault();
    let first = PaprikaExport::open(path.clone()).unwrap();
    let first_scan = scan(&first);
    let (a, _) = created(
        vault
            .import_paprika_recipe(read(&first, &first_scan.items[0]), vec![], false)
            .unwrap(),
    );
    let (c, _) = created(
        vault
            .import_paprika_recipe(read(&first, &first_scan.items[1]), vec![], false)
            .unwrap(),
    );
    let b = queued(
        vault
            .import_paprika_recipe(read(&first, &first_scan.items[2]), vec![], false)
            .unwrap(),
    );
    let text = vault.import_draft(b.clone()).unwrap().unwrap().text;
    let DraftSaveDto::Saved { recipe_id: b } = vault.save_import_draft(b, text).unwrap() else {
        panic!("expected Saved");
    };
    assert!(vault.delete_recipe(c.clone()).unwrap());
    let before = vault.get_recipe(a.clone()).unwrap().unwrap();

    let again = PaprikaExport::open(path).unwrap();
    let second_scan = scan(&again);
    assert_eq!(
        vault.classify_paprika(probes(&second_scan)).unwrap(),
        [
            ImportStatusDto::Imported {
                recipe_id: a.clone()
            },
            ImportStatusDto::ImportedThenDeleted {
                recipe_id: c.clone()
            },
            ImportStatusDto::Imported {
                recipe_id: b.clone()
            },
        ]
    );
    for (item, id) in second_scan.items.iter().zip([&a, &c, &b]) {
        assert_eq!(
            vault
                .import_paprika_recipe(read(&again, item), vec![], true)
                .unwrap(),
            PaprikaImportResultDto::Existing {
                recipe_id: id.clone()
            }
        );
    }

    assert_eq!(vault.count_recipes().unwrap(), 2);
    assert_eq!(vault.import_draft_count().unwrap(), 0);
    assert!(!vault.get_recipe(c).unwrap().unwrap().visible);
    let after = vault.get_recipe(a.clone()).unwrap().unwrap();
    assert_eq!(after.heads, before.heads);
    assert_eq!(vault.photos(a.clone()).unwrap().len(), 2);
    assert_eq!(vault.recipe_journal(a).unwrap().unwrap().notes.len(), 1);
}
