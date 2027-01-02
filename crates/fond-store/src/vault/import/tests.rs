use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

use super::super::journal::MAX_JOURNAL_TEXT_BYTES;
use super::super::{MAX_IMPORT_PHOTO_BYTES, MAX_IMPORT_PHOTOS, MAX_PHOTO_BYTES, OutboxEntry};
use super::*;

const UID: &str = "9F3C2A1E-5B7D-4C8E-A1F2-3D4E5F6A7B8C";
const OWNER: &str = "0190e000-0000-7000-8000-0000000000aa";
const TEXT: &str = "---\ntitle: Chicken Adobo\nservings: 4\n---\n\n\
    Simmer @chicken thighs{1%kg} with @soy sauce{1/2%cup} and @cane vinegar{1/3%cup}.\n";
const NOTE: &str = "Use cane vinegar.\nDouble the garlic next time.";

fn vault() -> Vault {
    Vault::open_in_memory_for_tests()
}

/// A vault at `ms` whose owner is [`OWNER`], as on a device of that library.
fn vault_of_owner(ms: u64) -> (Vault, Arc<AtomicU64>) {
    let mut v = vault();
    let now = Arc::new(AtomicU64::new(ms));
    let cell = Arc::clone(&now);
    v.set_clock(Arc::new(move || cell.load(Ordering::SeqCst)));
    let owner = Uuid::parse_str(OWNER).unwrap();
    Batch::begin_as(&v, owner, "Me").unwrap().commit().unwrap();
    (v, now)
}

fn key() -> SourceKey {
    SourceKey::paprika(UID).unwrap()
}

fn import<'a>(source: SourceKey, slug: &'a str, photos: &[&'a [u8]]) -> NewImport<'a> {
    NewImport {
        source,
        title: "Chicken Adobo",
        slug,
        text: TEXT,
        photos: photos.to_vec(),
        rating: Some(4),
        note: Some(NOTE),
        label: None,
    }
}

fn probe(source: SourceKey, slug: &str) -> ImportProbe {
    ImportProbe {
        source,
        slug: slug.into(),
        text_json_len: 100,
    }
}

fn count(v: &Vault, table: &str) -> i64 {
    v.conn()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn txns(v: &Vault) -> usize {
    v.outbox().unwrap().len()
}

/// Row counts of every table an import writes, and of the op log.
fn written(v: &Vault) -> Vec<i64> {
    [
        "recipes",
        "recipe_revisions",
        "sources",
        "photos",
        "photo_assets",
        "ratings",
        "notes",
        "ops",
        "outbox",
    ]
    .iter()
    .map(|t| count(v, t))
    .collect()
}

fn entities(entry: &OutboxEntry) -> Vec<String> {
    entry
        .ops
        .iter()
        .map(|o| format!("{} {}", o.entity, o.op))
        .collect()
}

/// A source row as a remote op from another device would leave it.
fn insert_remote_source(v: &Vault, source: &SourceKey) {
    v.conn()
        .execute(
            "INSERT INTO sources (id, recipe, namespace, key, imported, deleted, created_at, \
             updated_at) VALUES (?1, ?2, ?3, ?4, '2027-01-01T00:00:00Z', 0, \
             '2027-01-01T00:00:00Z', '2027-01-01T00:00:00Z')",
            params![
                uuid_text(source.source_id()),
                uuid_text(source.recipe_id()),
                source.namespace().as_str(),
                source.key()
            ],
        )
        .unwrap();
}

// ── T016: classify, import, queue (FR-002–FR-004, FR-010, FR-013, FR-014) ──

#[test]
fn classify_gives_every_status_in_order() {
    let v = vault();
    let library = v.create_recipe("Soup.\n", Some("soup")).unwrap();
    let imported = SourceKey::paprika("IMPORTED").unwrap();
    let ImportWrite::Created { recipe, .. } = v
        .import_with_extras(&import(imported.clone(), "adobo", &[]), false)
        .unwrap()
    else {
        panic!("created");
    };
    let waiting = SourceKey::paprika("WAITING").unwrap();
    let DraftWrite::Added { draft } = v
        .add_import_draft(&import(waiting.clone(), "stew", &[]), &[], false)
        .unwrap()
    else {
        panic!("added");
    };
    let p = |uid: &str, slug: &str| probe(SourceKey::paprika(uid).unwrap(), slug);
    let long = |uid: &str, slug: &str, len: usize| ImportProbe {
        text_json_len: len as u64,
        ..p(uid, slug)
    };
    let probes = [
        p("NEW", "bread"),
        probe(imported.clone(), "soup"),
        // Imported before beats too long.
        ImportProbe {
            text_json_len: u64::MAX,
            ..probe(imported, "adobo")
        },
        long("LONG", "long", MAX_IMPORT_TEXT_JSON_LEN + 1),
        long("FITS", "fits", MAX_IMPORT_TEXT_JSON_LEN),
        probe(waiting, "stew"),
        // A waiting recipe's name is not in the library.
        p("STEW-2", "stew"),
        p("SOUP-2", "soup"),
        // A later recipe in the file with an earlier new recipe's name.
        p("BREAD-2", "bread"),
        // Only a new probe claims its slug.
        p("LONG-2", "long"),
    ];
    assert_eq!(
        v.classify_imports(&probes).unwrap(),
        [
            ImportStatus::New,
            ImportStatus::Imported {
                recipe,
                visible: true
            },
            ImportStatus::Imported {
                recipe,
                visible: true
            },
            ImportStatus::TooLong,
            ImportStatus::New,
            ImportStatus::WaitingForReview { draft },
            ImportStatus::New,
            ImportStatus::SameName {
                recipe: Some(library)
            },
            ImportStatus::SameName { recipe: None },
            ImportStatus::New,
        ]
    );
    assert!(v.classify_imports(&[]).unwrap().is_empty());
}

#[test]
fn an_import_writes_recipe_source_photos_rating_and_note_as_one_change() {
    let v = vault();
    let photos: [&[u8]; 2] = [b"cover", b"second"];
    let ImportWrite::Created { recipe, photos: 2 } = v
        .import_with_extras(&import(key(), "chicken-adobo", &photos), false)
        .unwrap()
    else {
        panic!("created");
    };
    assert_eq!(recipe, key().recipe_id());
    let outbox = v.outbox().unwrap();
    assert_eq!(outbox.len(), 1, "one change");
    assert_eq!(
        entities(&outbox[0]),
        [
            "user put",
            "recipe put",
            "recipe rev",
            "source put",
            "photo put",
            "photo put",
            "rating put",
            "note put"
        ]
    );
    let view = v.recipe(recipe).unwrap().unwrap();
    assert_eq!(view.text, TEXT, "stored byte for byte");
    assert_eq!(view.slug, "chicken-adobo");
    let got: Vec<_> = v
        .photos_for_recipe(recipe)
        .unwrap()
        .iter()
        .map(|p| (p.pos, v.photo_bytes(p.id).unwrap().unwrap()))
        .collect();
    assert_eq!(got, [(0, b"cover".to_vec()), (1, b"second".to_vec())]);
    let journal = v.recipe_journal(recipe).unwrap().unwrap();
    assert_eq!(journal.rating, Some(4));
    assert_eq!(journal.notes.len(), 1);
    assert_eq!(journal.notes[0].body, NOTE);
    let owner = v.owner().unwrap().unwrap();
    assert_eq!(journal.notes[0].id, key().note_source_id(owner));
    let source = v.find_source(&key()).unwrap().unwrap();
    assert_eq!((source.recipe, source.key.as_str()), (recipe, UID));
    assert_eq!(source.label, None);
    // Listed like any recipe (FR-018).
    assert_eq!(v.list_recipes(None).unwrap().len(), 1);

    // Without a rating or note, neither entity is written.
    let plain = SourceKey::paprika("PLAIN").unwrap();
    let bare = NewImport {
        rating: None,
        note: None,
        label: Some("My book"),
        ..import(plain.clone(), "plain", &[])
    };
    let ImportWrite::Created { recipe, photos: 0 } = v.import_with_extras(&bare, false).unwrap()
    else {
        panic!("created");
    };
    let last = v.outbox().unwrap().pop().unwrap();
    assert_eq!(entities(&last), ["recipe put", "recipe rev", "source put"]);
    assert_eq!(
        v.recipe_journal(recipe).unwrap().unwrap(),
        Default::default()
    );
    assert_eq!(
        v.find_source(&plain).unwrap().unwrap().label.as_deref(),
        Some("My book")
    );
}

#[test]
fn a_taken_slug_writes_nothing_unless_a_copy_is_allowed() {
    let v = vault();
    let soup = v.create_recipe("Soup.\n", Some("chicken-adobo")).unwrap();
    let before = written(&v);
    assert_eq!(
        v.import_with_extras(&import(key(), "chicken-adobo", &[b"x"]), false)
            .unwrap(),
        ImportWrite::SameName { recipe: soup }
    );
    assert_eq!(written(&v), before);
    let ImportWrite::Created { recipe, .. } = v
        .import_with_extras(&import(key(), "chicken-adobo", &[b"x"]), true)
        .unwrap()
    else {
        panic!("a copy is allowed");
    };
    assert_ne!(recipe, soup);
    // Imported now, whatever the name.
    assert_eq!(
        v.import_with_extras(&import(key(), "other", &[]), true)
            .unwrap(),
        ImportWrite::Existing { recipe }
    );
}

#[test]
fn limits_refuse_before_anything_is_written() {
    let v = vault();
    let big = vec![7u8; MAX_PHOTO_BYTES];
    let over = vec![7u8; MAX_PHOTO_BYTES + 1];
    let nine: Vec<&[u8]> = vec![b"x"; MAX_IMPORT_PHOTOS + 1];
    let three_big: Vec<&[u8]> = vec![&big, &big, &big];
    const { assert!(3 * MAX_PHOTO_BYTES > MAX_IMPORT_PHOTO_BYTES) };
    let long = "a".repeat(MAX_IMPORT_TEXT_JSON_LEN);
    let cases: Vec<(&str, NewImport<'_>)> = vec![
        ("too many photos", import(key(), "adobo", &nine)),
        (
            "photos too large together",
            import(key(), "adobo", &three_big),
        ),
        ("one photo too large", import(key(), "adobo", &[&over])),
        ("an empty photo", import(key(), "adobo", &[b""])),
        (
            "rating 0",
            NewImport {
                rating: Some(0),
                ..import(key(), "adobo", &[])
            },
        ),
        (
            "rating 6",
            NewImport {
                rating: Some(6),
                ..import(key(), "adobo", &[])
            },
        ),
        (
            "a blank note",
            NewImport {
                note: Some(" \n"),
                ..import(key(), "adobo", &[])
            },
        ),
        ("a bad slug", import(key(), "Adobo!", &[])),
        (
            "text too long",
            NewImport {
                text: &long,
                ..import(key(), "adobo", &[])
            },
        ),
    ];
    for (what, case) in &cases {
        assert!(v.import_with_extras(case, false).is_err(), "{what}");
        assert!(v.add_import_draft(case, &[], false).is_err(), "{what}");
    }
    assert!(matches!(
        v.import_with_extras(&cases[1].1, false),
        Err(StoreError::TooLarge { .. })
    ));
    assert_eq!(written(&v), vec![0; 9]);
    assert_eq!(v.import_draft_count().unwrap(), 0);
    assert!(!v.is_populated().unwrap());
}

#[test]
fn a_failure_part_way_writes_nothing() {
    // Text that fits alone, but with a long note the change is too large: it
    // fails at commit, after the recipe, photo, rating, and note were written.
    let v = vault();
    let text = "a".repeat(MAX_IMPORT_TEXT_JSON_LEN - 2);
    let note = "n".repeat(MAX_JOURNAL_TEXT_BYTES);
    let case = NewImport {
        text: &text,
        note: Some(&note),
        ..import(key(), "adobo", &[b"cover"])
    };
    assert!(matches!(
        v.import_with_extras(&case, false),
        Err(StoreError::TooLarge { .. })
    ));
    assert_eq!(written(&v), vec![0; 9]);
    assert_eq!(count(&v, "users"), 0);
    assert_eq!(
        v.classify_imports(&[probe(key(), "adobo")]).unwrap(),
        [ImportStatus::New]
    );
}

#[test]
fn drafts_are_one_per_source_keep_their_choice_and_write_no_ops() {
    let v = vault();
    let warnings = vec!["An ingredient line couldn't be read.".to_string()];
    let photos: [&[u8]; 2] = [b"cover", b"second"];
    let DraftWrite::Added { draft } = v
        .add_import_draft(&import(key(), "chicken-adobo", &photos), &warnings, true)
        .unwrap()
    else {
        panic!("added");
    };
    assert_eq!(
        v.add_import_draft(&import(key(), "chicken-adobo", &[]), &[], false)
            .unwrap(),
        DraftWrite::AlreadyWaiting { draft }
    );
    let got = v.import_draft(draft).unwrap().unwrap();
    assert!(got.allow_same_name);
    assert_eq!(got.warnings, warnings);
    assert_eq!(got.photos, [b"cover".to_vec(), b"second".to_vec()]);
    // Device-local: no op, no entity.
    assert_eq!(txns(&v), 0);
    assert!(!v.is_populated().unwrap());
    assert_eq!(v.owner().unwrap(), None);

    // A source already imported is not queued.
    let other = SourceKey::paprika("OTHER").unwrap();
    let ImportWrite::Created { recipe, .. } = v
        .import_with_extras(&import(other.clone(), "other", &[]), false)
        .unwrap()
    else {
        panic!("created");
    };
    assert_eq!(
        v.add_import_draft(&import(other, "other", &[]), &warnings, false)
            .unwrap(),
        DraftWrite::Existing { recipe }
    );
    assert_eq!(v.import_draft_count().unwrap(), 1);
}

// ── T019: the API writes the fixture ops (FR-004) ─────────────────────

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!(
            "../../../tests/fixtures/import-ops/",
            $name,
            ".json"
        ))
    };
}

/// Ops without `id`, `hlc`, and photo asset IDs, with photo IDs named by
/// first use; derived IDs stay exact.
fn shapes(ops: Vec<Value>) -> Vec<Value> {
    let mut aliases: HashMap<String, String> = HashMap::new();
    ops.into_iter()
        .filter(|op| op["entity"] != "user")
        .map(|mut op| {
            let o = op.as_object_mut().unwrap();
            o.remove("id");
            o.remove("hlc");
            if o["entity"] == "photo" {
                let n = aliases.len();
                let eid = o["eid"].as_str().unwrap().to_owned();
                o["eid"] = Value::String(aliases.entry(eid).or_insert(format!("#{n}")).clone());
                let set = o["set"].as_object_mut().unwrap();
                let len = set["asset"]["len"].clone();
                set["asset"] = serde_json::json!({ "len": len });
            }
            op
        })
        .collect()
}

fn api_ops(v: &Vault) -> Vec<Value> {
    let outbox = v.outbox().unwrap();
    let last = outbox.last().unwrap();
    last.ops
        .iter()
        .map(|op| serde_json::from_slice(&op.draft).unwrap())
        .collect()
}

fn batch_ms(batch: &Value) -> u64 {
    batch["ops"][0]["hlc"]["w"].as_u64().unwrap()
}

#[test]
fn the_api_writes_the_fixture_ops() {
    // 01: two photos, a rating, and a note.
    let f: Value = serde_json::from_str(fixture!("01-import-with-extras")).unwrap();
    let batch = &f["batches"][0];
    let (v, _) = vault_of_owner(batch_ms(batch));
    let photos = [vec![1u8; 48213], vec![2u8; 20480]];
    let refs: Vec<&[u8]> = photos.iter().map(Vec::as_slice).collect();
    v.import_with_extras(&import(key(), "chicken-adobo", &refs), false)
        .unwrap();
    assert_eq!(
        shapes(api_ops(&v)),
        shapes(batch["ops"].as_array().unwrap().clone()),
        "fixture 01"
    );

    // 05: neither rating nor note, on each device.
    let f: Value = serde_json::from_str(fixture!("05-no-rating-or-note")).unwrap();
    for batch in f["batches"].as_array().unwrap() {
        let (v, _) = vault_of_owner(batch_ms(batch));
        let bare = NewImport {
            rating: None,
            note: None,
            ..import(key(), "chicken-adobo", &[])
        };
        v.import_with_extras(&bare, false).unwrap();
        assert_eq!(
            shapes(api_ops(&v)),
            shapes(batch["ops"].as_array().unwrap().clone()),
            "fixture 05"
        );
    }
}

// ── T029: the review queue (FR-010–FR-012) ────────────────────────────

#[test]
fn the_queue_lists_drafts_oldest_first_with_everything_in_them() {
    let (v, now) = vault_of_owner(1_798_848_100_000);
    let later = SourceKey::url("https://example.com/stew").unwrap();
    let DraftWrite::Added { draft: second } = v
        .add_import_draft(
            &NewImport {
                title: "Stew",
                label: Some("Example"),
                rating: None,
                note: None,
                ..import(later, "stew", &[])
            },
            &[],
            false,
        )
        .unwrap()
    else {
        panic!()
    };
    now.store(1_798_848_000_000, Ordering::SeqCst);
    let warnings = vec!["one".to_string(), "two".to_string()];
    let photos: [&[u8]; 1] = [b"cover"];
    let DraftWrite::Added { draft: first } = v
        .add_import_draft(&import(key(), "chicken-adobo", &photos), &warnings, false)
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        v.import_drafts().unwrap(),
        [
            DraftSummary {
                id: first,
                title: "Chicken Adobo".into(),
                namespace: SourceNamespace::Paprika,
                warning_count: 2,
                photo_count: 1,
                created_at: "2027-01-02T00:00:00Z".into(),
            },
            DraftSummary {
                id: second,
                title: "Stew".into(),
                namespace: SourceNamespace::Url,
                warning_count: 0,
                photo_count: 0,
                created_at: "2027-01-02T00:01:40Z".into(),
            },
        ]
    );
    assert_eq!(v.import_draft_count().unwrap(), 2);
    assert_eq!(
        v.import_draft(first).unwrap().unwrap(),
        Draft {
            id: first,
            source: key(),
            title: "Chicken Adobo".into(),
            slug: "chicken-adobo".into(),
            allow_same_name: false,
            text: TEXT.into(),
            warnings,
            rating: Some(4),
            note: Some(NOTE.into()),
            label: None,
            photos: vec![b"cover".to_vec()],
            created_at: "2027-01-02T00:00:00Z".into(),
        }
    );
    assert_eq!(
        v.import_draft(second).unwrap().unwrap().label.as_deref(),
        Some("Example")
    );
    assert_eq!(v.import_draft(Uuid::now_v7()).unwrap(), None);
}

#[test]
fn saving_a_draft_imports_the_edited_text_and_removes_the_draft_in_one_change() {
    let v = vault();
    let photos: [&[u8]; 2] = [b"cover", b"second"];
    let DraftWrite::Added { draft } = v
        .add_import_draft(&import(key(), "chicken-adobo", &photos), &[], false)
        .unwrap()
    else {
        panic!()
    };
    let edited = format!("{TEXT}Serve with rice.\n");
    let DraftSave::Saved { recipe } = v.save_import_draft(draft, &edited).unwrap() else {
        panic!("saved");
    };
    assert_eq!(recipe, key().recipe_id());
    let outbox = v.outbox().unwrap();
    assert_eq!(outbox.len(), 1);
    assert_eq!(
        entities(&outbox[0]),
        [
            "user put",
            "recipe put",
            "recipe rev",
            "source put",
            "photo put",
            "photo put",
            "rating put",
            "note put"
        ]
    );
    let view = v.recipe(recipe).unwrap().unwrap();
    assert_eq!(view.text, edited, "the edited text is the first revision");
    assert_eq!(view.heads.len(), 1);
    assert_eq!(v.photos_for_recipe(recipe).unwrap().len(), 2);
    let journal = v.recipe_journal(recipe).unwrap().unwrap();
    assert_eq!(
        (journal.rating, journal.notes[0].body.as_str()),
        (Some(4), NOTE)
    );
    assert_eq!(v.import_draft(draft).unwrap(), None);
    assert_eq!(count(&v, "import_draft_photos"), 0);
    assert_eq!(
        v.save_import_draft(draft, TEXT).unwrap(),
        DraftSave::Missing
    );
}

#[test]
fn a_draft_whose_source_arrived_meanwhile_is_removed_and_nothing_is_written() {
    let v = vault();
    let DraftWrite::Added { draft } = v
        .add_import_draft(&import(key(), "chicken-adobo", &[b"x"]), &[], false)
        .unwrap()
    else {
        panic!()
    };
    // The same recipe, imported on another device, arrives by sync.
    insert_remote_source(&v, &key());
    let before = written(&v);
    assert_eq!(
        v.save_import_draft(draft, TEXT).unwrap(),
        DraftSave::Existing {
            recipe: key().recipe_id()
        }
    );
    assert_eq!(written(&v), before);
    assert_eq!(v.import_draft_count().unwrap(), 0);
    assert_eq!(count(&v, "import_draft_photos"), 0);
}

#[test]
fn a_draft_with_a_taken_slug_stays_unless_it_allows_a_copy() {
    let v = vault();
    let soup = v.create_recipe("Soup.\n", Some("chicken-adobo")).unwrap();
    let DraftWrite::Added { draft } = v
        .add_import_draft(&import(key(), "chicken-adobo", &[]), &[], false)
        .unwrap()
    else {
        panic!()
    };
    let before = written(&v);
    assert_eq!(
        v.save_import_draft(draft, TEXT).unwrap(),
        DraftSave::SameName { recipe: soup }
    );
    assert_eq!(written(&v), before);
    assert!(v.import_draft(draft).unwrap().is_some());

    let other = SourceKey::paprika("COPY").unwrap();
    let DraftWrite::Added { draft: copy } = v
        .add_import_draft(&import(other, "chicken-adobo", &[]), &[], true)
        .unwrap()
    else {
        panic!()
    };
    assert!(matches!(
        v.save_import_draft(copy, TEXT).unwrap(),
        DraftSave::Saved { .. }
    ));
}

#[test]
fn a_draft_that_fails_to_save_stays() {
    let v = vault();
    let DraftWrite::Added { draft } = v
        .add_import_draft(&import(key(), "chicken-adobo", &[]), &[], false)
        .unwrap()
    else {
        panic!()
    };
    let long = "a".repeat(MAX_IMPORT_TEXT_JSON_LEN);
    assert!(matches!(
        v.save_import_draft(draft, &long),
        Err(StoreError::TooLarge { .. })
    ));
    assert_eq!(written(&v), vec![0; 9]);
    assert_eq!(v.import_draft_count().unwrap(), 1);
}

#[test]
fn discarding_removes_drafts_and_their_photos() {
    let v = vault();
    let mut ids = Vec::new();
    for uid in ["A", "B", "C"] {
        let source = SourceKey::paprika(uid).unwrap();
        let DraftWrite::Added { draft } = v
            .add_import_draft(&import(source, "x", &[b"p", b"q"]), &[], false)
            .unwrap()
        else {
            panic!()
        };
        ids.push(draft);
    }
    assert_eq!(count(&v, "import_draft_photos"), 6);
    assert_eq!(
        v.discard_import_drafts(&[ids[0], ids[2], Uuid::now_v7()])
            .unwrap(),
        2
    );
    assert_eq!(v.discard_import_drafts(&[]).unwrap(), 0);
    assert_eq!(v.import_draft_count().unwrap(), 1);
    assert_eq!(count(&v, "import_draft_photos"), 2);
    assert_eq!(v.import_drafts().unwrap()[0].id, ids[1]);
    assert_eq!(txns(&v), 0);
}

/// A plain (unencrypted) vault file, for reopening in a unit test.
fn open_file(path: &std::path::Path) -> Vault {
    let mut conn = rusqlite::Connection::open(path).unwrap();
    super::super::init(&mut conn).unwrap();
    let projection_only = projection::install_authorizer(&mut conn).unwrap();
    Vault {
        conn,
        clock: Arc::new(super::super::system_clock),
        projection_only,
    }
}

#[test]
fn drafts_survive_reopening_and_leaving_sync() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    let v = open_file(&path);
    let DraftWrite::Added { draft } = v
        .add_import_draft(
            &import(key(), "chicken-adobo", &[b"x"]),
            &["w".into()],
            false,
        )
        .unwrap()
    else {
        panic!()
    };
    let before = v.import_draft(draft).unwrap();
    assert!(before.is_some());
    drop(v);
    let v = open_file(&path);
    assert_eq!(v.import_draft(draft).unwrap(), before);
    assert!(!v.is_populated().unwrap());
    v.commit_sync_enrollment(None, Some(false)).unwrap();
    assert_eq!(v.import_draft(draft).unwrap(), before);
}

// ── T036: re-import (FR-005, SC-003) ──────────────────────────────────

#[test]
fn re_import_after_an_edit_or_a_delete_writes_nothing() {
    let v = vault();
    let ImportWrite::Created { recipe, .. } = v
        .import_with_extras(&import(key(), "chicken-adobo", &[b"x"]), false)
        .unwrap()
    else {
        panic!()
    };
    let base = v.recipe(recipe).unwrap().unwrap().displayed_rev;
    v.save_recipe_text(recipe, base, "edited\n").unwrap();
    v.set_rating(recipe, Some(2)).unwrap();
    let before = written(&v);
    // The recipe changed in Paprika too: still the same source.
    let changed = NewImport {
        text: "changed in Paprika\n",
        ..import(key(), "chicken-adobo", &[b"y"])
    };
    assert_eq!(
        v.classify_imports(&[probe(key(), "chicken-adobo")])
            .unwrap(),
        [ImportStatus::Imported {
            recipe,
            visible: true
        }]
    );
    assert_eq!(
        v.import_with_extras(&changed, true).unwrap(),
        ImportWrite::Existing { recipe }
    );
    assert_eq!(
        v.add_import_draft(&changed, &[], true).unwrap(),
        DraftWrite::Existing { recipe }
    );
    assert_eq!(written(&v), before, "no outbox entry, no rows");
    assert_eq!(v.recipe(recipe).unwrap().unwrap().text, "edited\n");
    assert_eq!(v.recipe_journal(recipe).unwrap().unwrap().rating, Some(2));

    v.delete_recipe(recipe).unwrap();
    let before = written(&v);
    assert_eq!(
        v.classify_imports(&[probe(key(), "chicken-adobo")])
            .unwrap(),
        [ImportStatus::Imported {
            recipe,
            visible: false
        }]
    );
    assert_eq!(
        v.import_with_extras(&changed, false).unwrap(),
        ImportWrite::Existing { recipe }
    );
    assert_eq!(written(&v), before);
    assert!(!v.recipe(recipe).unwrap().unwrap().visible);
}

#[test]
fn a_source_row_from_another_device_counts_as_imported() {
    let v = vault();
    insert_remote_source(&v, &key());
    let recipe = key().recipe_id();
    // Its recipe hasn't arrived yet, so it isn't visible.
    assert_eq!(
        v.classify_imports(&[probe(key(), "chicken-adobo")])
            .unwrap(),
        [ImportStatus::Imported {
            recipe,
            visible: false
        }]
    );
    assert_eq!(
        v.import_with_extras(&import(key(), "chicken-adobo", &[b"x"]), false)
            .unwrap(),
        ImportWrite::Existing { recipe }
    );
    assert_eq!(
        v.add_import_draft(&import(key(), "chicken-adobo", &[]), &[], false)
            .unwrap(),
        DraftWrite::Existing { recipe }
    );
    assert_eq!(txns(&v), 0);
    assert_eq!(v.import_draft_count().unwrap(), 0);
}
