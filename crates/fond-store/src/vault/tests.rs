use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::types::Value as SqlValue;
use serde_json::Value;
use uuid::Uuid;

use super::ids::uuid_text;
use super::*;

const MARKER: &str = "FOND-VAULT-MARKER-5d1e";

fn vault() -> Vault {
    Vault::open_in_memory_for_tests()
}

/// A vault whose clock reads from the returned cell.
fn vault_at(ms: u64) -> (Vault, Arc<AtomicU64>) {
    let mut v = vault();
    let now = Arc::new(AtomicU64::new(ms));
    let cell = Arc::clone(&now);
    v.set_clock(Arc::new(move || cell.load(Ordering::SeqCst)));
    (v, now)
}

fn drafts(v: &Vault) -> Vec<Value> {
    v.outbox()
        .unwrap()
        .into_iter()
        .flat_map(|e| e.ops)
        .map(|op| {
            let json: Value = serde_json::from_slice(&op.draft).unwrap();
            // Every draft is canonical.
            assert_eq!(
                Json::from_value(&json).unwrap().to_canonical(),
                op.draft,
                "draft is not canonical"
            );
            json
        })
        .collect()
}

fn count(v: &Vault, table: &str) -> i64 {
    v.conn()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// BLAKE3 over every non-projection table, row by row.
fn authored_fingerprint(v: &Vault) -> String {
    let conn = v.conn();
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'proj_%' \
             AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(tables.len() > 20, "fingerprint covers the authored tables");
    let mut hasher = blake3::Hasher::new();
    for table in tables {
        hasher.update(table.as_bytes());
        let mut stmt = conn
            .prepare(&format!("SELECT * FROM \"{table}\" ORDER BY 1"))
            .unwrap();
        let n = stmt.column_count();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            for i in 0..n {
                let v: SqlValue = row.get(i).unwrap();
                hasher.update(format!("{v:?}|").as_bytes());
            }
        }
    }
    hasher.finalize().to_hex().to_string()
}

fn projection_dump(v: &Vault) -> Vec<String> {
    let conn = v.conn();
    let mut out = Vec::new();
    for sql in [
        "SELECT recipe, slug, title, description, total_time_minutes, displayed_rev, heads, \
         in_conflict, parse_error FROM proj_recipes ORDER BY recipe",
        "SELECT p.recipe, i.sort_order, i.name, i.quantity, i.unit FROM proj_ingredients i \
         JOIN proj_recipes p USING (pid) ORDER BY 1, 2",
        "SELECT p.recipe, s.sort_order, s.body FROM proj_steps s JOIN proj_recipes p USING (pid) \
         ORDER BY 1, 2, 3",
        "SELECT p.recipe, t.name FROM proj_tags t JOIN proj_recipes p USING (pid) ORDER BY 1, 2",
        "SELECT p.recipe, f.title, f.tags_text FROM proj_fts f JOIN proj_recipes p \
         ON p.pid = f.rowid ORDER BY 1",
    ] {
        let mut stmt = conn.prepare(sql).unwrap();
        let n = stmt.column_count();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let cols: Vec<String> = (0..n)
                .map(|i| format!("{:?}", row.get::<_, SqlValue>(i).unwrap()))
                .collect();
            out.push(cols.join("|"));
        }
    }
    out
}

const ADOBO: &str = "---\ntitle: Chicken Adobo\ntags: [filipino, braise]\n---\n\
Combine @chicken thighs{1%kg} with @soy sauce{120%ml} and @vinegar{80%ml}.\n\n\
Simmer for ~{40%minutes}.\n";

/// Cooklang byte fixtures (N-04): comments, unknown metadata, line endings,
/// whitespace, BOM, and non-ASCII.
fn fixtures() -> Vec<String> {
    vec![
        "-- a line comment\nMix @flour{200%g} [- block\ncomment -] and @water{120%ml}.\n".into(),
        "---\ntitle: Odd Meta\nx-unknown: keep me\nnested:\n  deep: [1, 2]\n---\n\
         >> legacy: value\n>> another-unknown: 3\n\nStir.\n"
            .into(),
        "---\r\ntitle: CRLF\r\n---\r\nBoil @water{1%l}.\r\n\r\nServe.\r\n".into(),
        "Line one\r\nLine two\nLine three\rLine four\n".into(),
        "Trailing spaces   \n\tTabbed step with @salt{}.\t\n\n\n\nExtra blank lines.   ".into(),
        "\u{feff}BOM first: @sugar{1%tbsp}.\n".into(),
        "Crème brûlée — 焦糖布丁 with @crème fraîche{100%g} 🍮\n".into(),
        "No trailing newline".into(),
        "\n\n  \n".into(),
        format!("Quote \" backslash \\ control \u{1} DEL \u{7f} {MARKER}\n"),
    ]
}

// ── opening and identity ────────────────────────────────────────────

#[test]
fn a_fresh_vault_is_empty_and_unpopulated_until_the_first_mutation() {
    let v = vault();
    assert!(!v.is_populated().unwrap());
    assert!(v.owner().unwrap().is_none());
    assert!(v.outbox().unwrap().is_empty());

    let id = v.create_recipe(ADOBO, None).unwrap();
    assert!(v.is_populated().unwrap());
    let owner = v.owner().unwrap().expect("owner created");
    assert_eq!(owner.get_version_num(), 7);
    assert_eq!(id.get_version_num(), 7);

    // The first transaction creates the owner, then the recipe.
    let outbox = v.outbox().unwrap();
    assert_eq!(outbox.len(), 1);
    let ops: Vec<(&str, &str)> = outbox[0]
        .ops
        .iter()
        .map(|o| (o.entity.as_str(), o.op.as_str()))
        .collect();
    assert_eq!(ops, [("user", "put"), ("recipe", "put"), ("recipe", "rev")]);
    let user = v.entity(EntityKind::User, owner).unwrap().unwrap();
    assert_eq!(user["name"], FieldValue::Text("Me".into()));
}

#[test]
fn op_drafts_follow_the_protocol_shape() {
    let v = vault();
    let id = v.create_recipe(ADOBO, Some("adobo")).unwrap();
    let all = drafts(&v);
    let put = &all[1];
    assert_eq!(put["entity"], "recipe");
    assert_eq!(put["eid"], id.to_string());
    assert_eq!(put["op"], "put");
    assert_eq!(put["schema"], 1);
    assert_eq!(put["scope"], "household");
    assert!(put.get("owner").is_none());
    assert_eq!(put["set"], serde_json::json!({"slug": "adobo"}));
    let rev = &all[2];
    assert_eq!(rev["op"], "rev");
    assert_eq!(rev["parents"], serde_json::json!([]));
    assert_eq!(rev["text"], ADOBO);
    // The revision ID is the op ID.
    let view = v.recipe(id).unwrap().unwrap();
    assert_eq!(rev["id"], view.displayed_rev.to_string());
    let ids: std::collections::HashSet<_> = all.iter().map(|d| d["id"].clone()).collect();
    assert_eq!(ids.len(), all.len());
}

// ── exact bytes ─────────────────────────────────────────────────────

#[test]
fn recipe_text_is_stored_and_carried_byte_for_byte() {
    let v = vault();
    for (i, text) in fixtures().iter().enumerate() {
        let id = v
            .create_recipe(text, Some(&format!("fixture-{i}")))
            .unwrap();
        let view = v.recipe(id).unwrap().unwrap();
        assert_eq!(view.text.as_bytes(), text.as_bytes(), "fixture {i}");
        assert!(!view.text.contains(&id.to_string()));
        let stored: Vec<u8> = v
            .conn()
            .query_row(
                "SELECT text FROM recipe_revisions WHERE id = ?1",
                [view.displayed_rev.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, text.as_bytes());
        assert_eq!(
            fond_domain::CookDocument::parse(text).emit(),
            *text,
            "edit layer round-trips fixture {i}"
        );
        assert_eq!(
            v.save_recipe_text(id, view.displayed_rev, text).unwrap(),
            SaveOutcome::NoChange
        );
    }
    let revs: Vec<String> = drafts(&v)
        .into_iter()
        .filter(|d| d["op"] == "rev")
        .map(|d| d["text"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(revs, fixtures());
}

// ── revisions, conflicts, delete, restore ───────────────────────────

#[test]
fn a_stale_save_adds_a_head_and_never_overwrites() {
    let v = vault();
    let id = v.create_recipe("v1\n", Some("r")).unwrap();
    let base = v.recipe(id).unwrap().unwrap().displayed_rev;

    let SaveOutcome::Saved {
        rev: a,
        in_conflict: false,
    } = v.save_recipe_text(id, base, "v2-a\n").unwrap()
    else {
        panic!("first save is not a conflict");
    };
    // A second editor still holds `base`.
    let SaveOutcome::Saved {
        rev: b,
        in_conflict: true,
    } = v.save_recipe_text(id, base, "v2-b\n").unwrap()
    else {
        panic!("stale save conflicts");
    };
    let view = v.recipe(id).unwrap().unwrap();
    assert!(view.in_conflict && view.visible);
    assert_eq!(view.heads.len(), 2);
    assert!(view.heads.contains(&a) && view.heads.contains(&b));
    assert_eq!(v.revision_text(id, a).unwrap().unwrap(), "v2-a\n");
    assert_eq!(v.revision_text(id, b).unwrap().unwrap(), "v2-b\n");
    assert!(v.list_recipes(None).unwrap()[0].in_conflict);

    // A resolution names the heads it supersedes; a third edit that lands
    // first (based on `a`) stays a head.
    let SaveOutcome::Saved { rev: c, .. } = v.save_recipe_text(id, a, "v3-c\n").unwrap() else {
        panic!()
    };
    assert!(
        v.resolve_recipe_conflict(id, &[a, b], "merged\n").is_err(),
        "a is no longer a head"
    );
    let r = v.resolve_recipe_conflict(id, &[b], "merged\n").unwrap();
    let view = v.recipe(id).unwrap().unwrap();
    assert_eq!(view.heads.len(), 2);
    assert!(view.heads.contains(&c) && view.heads.contains(&r));
    let resolved = v.resolve_recipe_conflict(id, &[c, r], "final\n").unwrap();
    let view = v.recipe(id).unwrap().unwrap();
    assert_eq!(view.heads, vec![resolved]);
    assert!(!view.in_conflict);
    assert_eq!(view.text, "final\n");

    let rev_draft = drafts(&v)
        .into_iter()
        .find(|d| d["id"] == resolved.to_string())
        .unwrap();
    let mut expected = vec![c.to_string(), r.to_string()];
    expected.sort();
    assert_eq!(rev_draft["parents"], serde_json::json!(expected));
    assert!(v.save_recipe_text(id, Uuid::now_v7(), "x").is_err());
}

#[test]
fn byte_identical_heads_are_not_a_conflict() {
    let v = vault();
    let id = v.create_recipe("v1\n", Some("r")).unwrap();
    let base = v.recipe(id).unwrap().unwrap().displayed_rev;
    v.save_recipe_text(id, base, "same\n").unwrap();
    let out = v.save_recipe_text(id, base, "same\n").unwrap();
    assert!(matches!(
        out,
        SaveOutcome::Saved {
            in_conflict: false,
            ..
        }
    ));
    assert_eq!(v.recipe(id).unwrap().unwrap().heads.len(), 2);
}

#[test]
fn delete_covers_heads_and_photos_in_one_transaction_and_restore_brings_text_back() {
    let v = vault();
    let id = v.create_recipe(ADOBO, Some("adobo")).unwrap();
    let base = v.recipe(id).unwrap().unwrap().displayed_rev;
    v.save_recipe_text(id, base, "edit a\n").unwrap();
    v.save_recipe_text(id, base, "edit b\n").unwrap();
    let p1 = v.attach_photo(id, b"photo-one").unwrap();
    let p2 = v.attach_photo(id, b"photo-two").unwrap();
    let removed = v.attach_photo(id, b"photo-three").unwrap();
    v.remove_photo(removed).unwrap();
    let heads = v.recipe(id).unwrap().unwrap().heads;

    assert!(v.delete_recipe(id).unwrap());
    assert!(!v.delete_recipe(id).unwrap(), "second delete is a no-op");
    let last = v.outbox().unwrap().pop().unwrap();
    let kinds: Vec<_> = last
        .ops
        .iter()
        .map(|o| (o.entity.as_str(), o.op.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [("recipe", "del"), ("photo", "put"), ("photo", "put")]
    );
    let del: Value = serde_json::from_slice(&last.ops[0].draft).unwrap();
    let mut covers: Vec<String> = heads.iter().map(Uuid::to_string).collect();
    covers.sort();
    assert_eq!(del["covers"], serde_json::json!(covers));
    for op in &last.ops[1..] {
        let d: Value = serde_json::from_slice(&op.draft).unwrap();
        assert_eq!(d["set"], serde_json::json!({"deleted": true}));
    }

    let view = v.recipe(id).unwrap().unwrap();
    assert!(!view.visible);
    assert!(view.heads.is_empty());
    assert_eq!(view.covered_heads, heads);
    assert_eq!(v.count_recipes().unwrap(), 0);
    assert!(v.photos_for_recipe(id).unwrap().is_empty());
    assert!(v.photo(p1).unwrap().unwrap().deleted);
    assert!(v.save_recipe_text(id, heads[0], "nope\n").is_err());
    assert!(v.attach_photo(id, b"x").is_err());

    let old_asset = v.photo(p2).unwrap().unwrap().asset;
    let outcome = v.restore_recipe_with_photos(id).unwrap();
    assert_eq!((outcome.photos_restored, outcome.photos_missing), (2, 0));
    let restored = outcome.rev;
    let view = v.recipe(id).unwrap().unwrap();
    assert!(view.visible);
    assert_eq!(view.heads, vec![restored]);
    // The highest-ordered covered head's exact bytes.
    assert_eq!(view.text, v.revision_text(id, heads[0]).unwrap().unwrap());
    let all = drafts(&v);
    let rev = all.iter().rev().find(|d| d["op"] == "rev").unwrap();
    assert_eq!(rev["parents"], serde_json::json!(covers));
    // The photos the delete removed come back, each with a fresh asset (§9)
    // in the same put as `deleted: false`; the one removed earlier stays gone.
    let back = v.photo(p2).unwrap().unwrap();
    assert!(!back.deleted);
    assert_ne!(back.asset, old_asset);
    assert_eq!(v.photo_bytes(p2).unwrap().unwrap(), b"photo-two");
    assert!(!v.photo(p1).unwrap().unwrap().deleted);
    assert!(
        v.photo(removed).unwrap().unwrap().deleted,
        "removed on its own"
    );
    let undelete = all
        .iter()
        .rev()
        .find(|d| d["entity"] == "photo" && d["eid"] == p2.to_string())
        .unwrap();
    let mut keys: Vec<_> = undelete["set"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    keys.sort();
    assert_eq!(keys, ["asset", "deleted"]);
    assert_eq!(
        v.outbox().unwrap().last().unwrap().ops.len(),
        3,
        "rev + two photos in one change"
    );
    assert!(v.restore_recipe(id).is_err(), "not deleted");
}

#[test]
fn rename_keeps_ids_and_display_slugs_resolve_collisions_by_id() {
    let v = vault();
    let a = v.create_recipe("a\n", Some("soup")).unwrap();
    let b = v.create_recipe("b\n", Some("soup")).unwrap();
    let taken = v.create_recipe("c\n", Some("soup-2")).unwrap();
    let slug_of = |id| {
        v.list_recipes(None)
            .unwrap()
            .into_iter()
            .find(|r| r.id == id)
            .unwrap()
            .slug
    };
    let (low, high) = if a.to_string() < b.to_string() {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(slug_of(low), "soup");
    assert_eq!(slug_of(taken), "soup-2");
    assert_eq!(slug_of(high), "soup-3");

    let note = v
        .put(
            EntityKind::Note,
            None,
            &[
                ("recipe", FieldValue::Text(high.to_string())),
                ("body", FieldValue::Text("salt more".into())),
            ],
            &[],
        )
        .unwrap();
    assert!(v.rename_recipe(high, "stew").unwrap());
    assert!(!v.rename_recipe(high, "stew").unwrap());
    assert_eq!(slug_of(high), "stew");
    assert_eq!(v.recipe_id_by_slug("stew").unwrap(), Some(high));
    let n = v.entity(EntityKind::Note, note).unwrap().unwrap();
    assert_eq!(n["recipe"], FieldValue::Text(high.to_string()));
    let expected = if high == a { "a\n" } else { "b\n" };
    assert_eq!(v.recipe(high).unwrap().unwrap().text, expected);
    for bad in ["", "Has Caps", "white space", "ünï"] {
        assert!(v.rename_recipe(high, bad).is_err());
    }

    v.delete_recipe(low).unwrap();
    assert_eq!(slug_of(taken), "soup-2");
    assert_eq!(v.recipe_id_by_slug("soup").unwrap(), None);
}

// ── import provenance ───────────────────────────────────────────────

#[test]
fn import_is_idempotent_and_ids_converge_across_devices() {
    let key = SourceKey::paprika("A1B2C3D4-E5F6-4711-8899-AABBCCDDEEFF").unwrap();
    let phone = vault();
    let mac = vault();
    let ImportOutcome::Created { recipe, source } =
        phone.import_recipe(&key, ADOBO, None, None).unwrap()
    else {
        panic!("first import creates");
    };
    let ImportOutcome::Created {
        recipe: recipe2,
        source: source2,
    } = mac.import_recipe(&key, ADOBO, None, None).unwrap()
    else {
        panic!();
    };
    assert_eq!((recipe, source), (recipe2, source2));
    assert_eq!(recipe, key.recipe_id());
    assert_eq!(source.to_string(), "018379f8-adf7-84f8-b11a-d6981676964d");

    // Edit, then re-import: nothing is overwritten.
    let base = phone.recipe(recipe).unwrap().unwrap().displayed_rev;
    phone.save_recipe_text(recipe, base, "edited\n").unwrap();
    let before = phone.outbox().unwrap().len();
    assert_eq!(
        phone.import_recipe(&key, ADOBO, None, None).unwrap(),
        ImportOutcome::Existing { recipe, source }
    );
    assert_eq!(phone.outbox().unwrap().len(), before);
    assert_eq!(phone.recipe(recipe).unwrap().unwrap().text, "edited\n");
    assert_eq!(phone.list_recipes(None).unwrap()[0].slug, "chicken-adobo");

    let info = phone.find_source(&key).unwrap().unwrap();
    assert_eq!(info.namespace, "paprika");
    assert_eq!(info.key, "A1B2C3D4-E5F6-4711-8899-AABBCCDDEEFF");
    assert!(!info.deleted);
    let d = drafts(&phone)
        .into_iter()
        .find(|d| d["entity"] == "source")
        .unwrap();
    assert_eq!(d["set"]["recipe"], recipe.to_string());
    assert!(d["set"]["imported"].as_str().unwrap().ends_with('Z'));

    let capture = SourceKey::capture("pasted text");
    phone
        .import_recipe(&capture, "pasted text\n", Some("pasted"), Some("My Book"))
        .unwrap();
    assert_eq!(
        phone
            .find_source(&capture)
            .unwrap()
            .unwrap()
            .label
            .as_deref(),
        Some("My Book")
    );
}

#[test]
fn a_cook_import_writes_the_recipe_and_its_photos_in_one_change_once() {
    let v = vault();
    let key = SourceKey::cook_file(ADOBO.as_bytes());
    assert_eq!(
        SourceKey::cook_digest(&blake3::hash(ADOBO.as_bytes()).to_hex()).unwrap(),
        key
    );
    assert!(SourceKey::cook_digest("ABC").is_err());
    assert_eq!(
        v.classify_cook_import(&key, "chicken-adobo").unwrap(),
        CookImportStatus::New
    );

    let photos: [&[u8]; 2] = [b"cover", b"second"];
    let CookImportOutcome::Created { recipe, photos: 2 } = v
        .import_cook_with_photos(&key, ADOBO, "chicken-adobo", &photos, false)
        .unwrap()
    else {
        panic!("first import creates");
    };
    let outbox = v.outbox().unwrap();
    assert_eq!(outbox.len(), 1, "recipe, source, and photos are one change");
    assert_eq!(
        outbox[0].ops.iter().filter(|o| o.entity == "photo").count(),
        2
    );
    let got: Vec<_> = v
        .photos_for_recipe(recipe)
        .unwrap()
        .iter()
        .map(|p| (p.pos, v.photo_bytes(p.id).unwrap().unwrap()))
        .collect();
    assert_eq!(got, [(0, b"cover".to_vec()), (1, b"second".to_vec())]);

    // Again: nothing is written, photos included.
    assert_eq!(
        v.import_cook_with_photos(&key, ADOBO, "chicken-adobo", &photos, false)
            .unwrap(),
        CookImportOutcome::Existing { recipe }
    );
    assert_eq!(v.outbox().unwrap().len(), 1);
    assert_eq!(count(&v, "photos"), 2);
    assert_eq!(
        v.classify_cook_import(&key, "chicken-adobo").unwrap(),
        CookImportStatus::Imported {
            recipe,
            visible: true
        }
    );

    // Different bytes, same slug: refused unless allowed, then a second recipe.
    let edited = format!("{ADOBO}Serve with rice.\n");
    let other = SourceKey::cook_file(edited.as_bytes());
    assert_eq!(
        v.classify_cook_import(&other, "chicken-adobo").unwrap(),
        CookImportStatus::SameName { recipe }
    );
    assert_eq!(
        v.import_cook_with_photos(&other, &edited, "chicken-adobo", &[], false)
            .unwrap(),
        CookImportOutcome::SameName { recipe }
    );
    assert_eq!(v.outbox().unwrap().len(), 1);
    let CookImportOutcome::Created { recipe: copy, .. } = v
        .import_cook_with_photos(&other, &edited, "chicken-adobo", &[], true)
        .unwrap()
    else {
        panic!("allowed copy is created");
    };
    assert_ne!(copy, recipe);
    assert_eq!(v.recipe(copy).unwrap().unwrap().text, edited);

    // A deleted import is reported, and importing again doesn't revive it.
    v.delete_recipe(recipe).unwrap();
    assert_eq!(
        v.classify_cook_import(&key, "chicken-adobo").unwrap(),
        CookImportStatus::Imported {
            recipe,
            visible: false
        }
    );
    assert_eq!(
        v.import_cook_with_photos(&key, ADOBO, "chicken-adobo", &photos, false)
            .unwrap(),
        CookImportOutcome::Existing { recipe }
    );
    assert!(!v.recipe(recipe).unwrap().unwrap().visible);
}

#[test]
fn a_cook_import_that_fails_late_writes_nothing() {
    let v = vault();
    let key = SourceKey::cook_file(b"Soup.\n");
    // Each photo is under its own limit, but together they make the change
    // too large: the recipe and the first photo roll back too.
    let big = vec![7u8; MAX_PHOTO_BYTES];
    let photos: Vec<&[u8]> = vec![&big, &big, &big];
    assert!(matches!(
        v.import_cook_with_photos(&key, "Soup.\n", "soup", &photos, false),
        Err(StoreError::TooLarge { .. })
    ));
    let long = "a".repeat(MAX_IMPORT_TEXT_JSON_LEN + 64 * 1024);
    let long_key = SourceKey::cook_file(long.as_bytes());
    assert!(matches!(
        v.import_cook_with_photos(&long_key, &long, "long", &[b"x"], false),
        Err(StoreError::TooLarge { .. })
    ));
    assert_eq!(count(&v, "recipes"), 0);
    assert_eq!(count(&v, "photos"), 0);
    assert_eq!(count(&v, "photo_assets"), 0);
    assert_eq!(count(&v, "sources"), 0);
    assert!(v.outbox().unwrap().is_empty());
}

// ── editing (#181) ──────────────────────────────────────────────────

fn snapshots(v: &Vault, recipe: Uuid) -> Vec<PhotoSnapshot> {
    v.photos_for_recipe(recipe)
        .unwrap()
        .into_iter()
        .map(|p| PhotoSnapshot {
            photo: p.id,
            asset: p.asset,
            pos: p.pos,
        })
        .collect()
}

#[test]
fn an_edit_saves_text_and_photo_changes_as_one_change() {
    let v = vault();
    let id = v
        .create_recipe_with_photos(ADOBO, "adobo", &[b"one", b"two", b"three"])
        .unwrap();
    assert_eq!(
        v.outbox().unwrap().len(),
        1,
        "created with photos in one change"
    );
    let base = v.recipe(id).unwrap().unwrap().displayed_rev;
    let loaded = snapshots(&v, id);
    let (one, two, three) = (loaded[0].photo, loaded[1].photo, loaded[2].photo);
    let before = v.outbox().unwrap().len();

    // Remove "two", replace "three", add one, and put "three" first.
    let edits = PhotoEdits {
        expected: loaded.clone(),
        added: vec![b"four"],
        replaced: vec![(three, b"three-b")],
        removed: vec![two],
        order: vec![
            PhotoSlot::Existing(three),
            PhotoSlot::Existing(one),
            PhotoSlot::New(0),
        ],
    };
    let EditOutcome::Saved {
        rev: Some(_),
        in_conflict: false,
    } = v
        .save_recipe_edit(id, base, Some("edited\n"), Some(&edits))
        .unwrap()
    else {
        panic!("saved");
    };
    let outbox = v.outbox().unwrap();
    assert_eq!(outbox.len(), before + 1, "one change");
    let after: Vec<(Vec<u8>, u16)> = v
        .photos_for_recipe(id)
        .unwrap()
        .iter()
        .map(|p| (v.photo_bytes(p.id).unwrap().unwrap(), p.pos))
        .collect();
    assert_eq!(
        after,
        [
            (b"three-b".to_vec(), 0),
            (b"one".to_vec(), 1),
            (b"four".to_vec(), 2)
        ]
    );
    // Only changed fields are written: a reorder writes `pos` alone and a
    // replacement `asset` (and `pos`, since "three" also moved) alone.
    let change = &outbox.last().unwrap().ops;
    let sets: Vec<(String, Vec<String>)> = change
        .iter()
        .filter(|o| o.entity == "photo")
        .map(|o| {
            let d: Value = serde_json::from_slice(&o.draft).unwrap();
            let mut keys: Vec<String> = d["set"].as_object().unwrap().keys().cloned().collect();
            keys.sort();
            (d["eid"].as_str().unwrap().to_string(), keys)
        })
        .collect();
    assert!(sets.contains(&(two.to_string(), vec!["deleted".into()])));
    assert!(sets.contains(&(one.to_string(), vec!["pos".into()])));
    assert!(
        sets.iter()
            .filter(|(e, _)| *e == three.to_string())
            .all(|(_, k)| k == &["asset"] || k == &["pos"])
    );

    // A text-only save sends no photo ops; the same text writes nothing.
    let base = v.recipe(id).unwrap().unwrap().displayed_rev;
    assert_eq!(
        v.save_recipe_edit(id, base, Some("edited\n"), None)
            .unwrap(),
        EditOutcome::NoChange
    );
    let EditOutcome::Saved { .. } = v.save_recipe_edit(id, base, Some("again\n"), None).unwrap()
    else {
        panic!("saved");
    };
    assert!(
        v.outbox()
            .unwrap()
            .last()
            .unwrap()
            .ops
            .iter()
            .all(|o| o.entity == "recipe")
    );
}

#[test]
fn a_stale_or_inconsistent_photo_edit_writes_nothing() {
    let v = vault();
    let id = v
        .create_recipe_with_photos(ADOBO, "adobo", &[b"one", b"two"])
        .unwrap();
    let base = v.recipe(id).unwrap().unwrap().displayed_rev;
    let loaded = snapshots(&v, id);
    // Another window replaces a photo after this editor loaded.
    v.replace_photo(loaded[0].photo, b"elsewhere").unwrap();
    let before = v.outbox().unwrap().len();
    let reorder = PhotoEdits {
        expected: loaded.clone(),
        order: vec![
            PhotoSlot::Existing(loaded[1].photo),
            PhotoSlot::Existing(loaded[0].photo),
        ],
        ..PhotoEdits::default()
    };
    assert_eq!(
        v.save_recipe_edit(id, base, Some("new text\n"), Some(&reorder))
            .unwrap(),
        EditOutcome::StalePhotos
    );
    assert_eq!(v.outbox().unwrap().len(), before, "text not saved either");

    let fresh = snapshots(&v, id);
    let bad = |edits: PhotoEdits<'_>| v.save_recipe_edit(id, base, None, Some(&edits)).is_err();
    // A photo listed twice, a foreign photo, or one left out of the order.
    assert!(bad(PhotoEdits {
        expected: fresh.clone(),
        order: vec![
            PhotoSlot::Existing(fresh[0].photo),
            PhotoSlot::Existing(fresh[0].photo)
        ],
        ..PhotoEdits::default()
    }));
    assert!(bad(PhotoEdits {
        expected: fresh.clone(),
        removed: vec![Uuid::now_v7()],
        order: vec![
            PhotoSlot::Existing(fresh[0].photo),
            PhotoSlot::Existing(fresh[1].photo)
        ],
        ..PhotoEdits::default()
    }));
    assert!(bad(PhotoEdits {
        expected: fresh.clone(),
        order: vec![PhotoSlot::Existing(fresh[0].photo)],
        ..PhotoEdits::default()
    }));
    assert_eq!(v.outbox().unwrap().len(), before);
}

#[test]
fn a_late_failure_rolls_back_text_and_photos() {
    let v = vault();
    let id = v.create_recipe(ADOBO, Some("adobo")).unwrap();
    let base = v.recipe(id).unwrap().unwrap().displayed_rev;
    let before = (v.outbox().unwrap().len(), count(&v, "photo_assets"));
    // Text this long can't fit one change, so the commit refuses it after
    // the photo was written.
    let long = "a".repeat(MAX_BATCH_BODY);
    let edits = PhotoEdits {
        added: vec![b"pic"],
        order: vec![PhotoSlot::New(0)],
        ..PhotoEdits::default()
    };
    assert!(matches!(
        v.save_recipe_edit(id, base, Some(&long), Some(&edits)),
        Err(StoreError::TooLarge { .. })
    ));
    assert_eq!(
        (v.outbox().unwrap().len(), count(&v, "photo_assets")),
        before
    );
}

#[test]
fn recently_deleted_lists_by_time_and_restore_skips_photos_whose_bytes_are_gone() {
    let (v, now) = vault_at(1_700_000_000_000);
    let a = v
        .create_recipe_with_photos("---\ntitle: Soup\n---\nSimmer.\n", "soup", &[b"p"])
        .unwrap();
    let b = v.create_recipe("Toast.\n", Some("toast")).unwrap();
    v.delete_recipe(a).unwrap();
    now.fetch_add(60_000, Ordering::SeqCst);
    v.delete_recipe(b).unwrap();
    let list = v.list_deleted_recipes().unwrap();
    assert_eq!(list.iter().map(|d| d.id).collect::<Vec<_>>(), [b, a]);
    assert_eq!(list[1].title, "Soup");
    assert_eq!(list[0].title, "Toast");

    // The photo's bytes are gone (purged or never downloaded).
    v.conn()
        .execute("DELETE FROM photo_asset_bytes", [])
        .unwrap();
    let out = v.restore_recipe_with_photos(a).unwrap();
    assert_eq!((out.photos_restored, out.photos_missing), (0, 1));
    assert_eq!(v.list_deleted_recipes().unwrap().len(), 1);
}

#[test]
fn a_restore_too_large_for_one_change_can_come_back_in_steps() {
    let v = vault();
    // Text near the limit, then photos added in later changes.
    let text = "a".repeat(MAX_IMPORT_TEXT_JSON_LEN - 1024);
    let id = v.create_recipe(&text, Some("long")).unwrap();
    for i in 0..40u8 {
        v.attach_photo(id, &[i, 1, 2]).unwrap();
    }
    v.delete_recipe(id).unwrap();
    let before = v.outbox().unwrap().len();
    assert!(matches!(
        v.restore_recipe_with_photos(id),
        Err(StoreError::TooLarge { .. })
    ));
    assert_eq!(v.outbox().unwrap().len(), before, "atomic: nothing written");

    v.restore_recipe_text(id).unwrap();
    assert!(v.recipe(id).unwrap().unwrap().visible);
    assert_eq!(v.restorable_photos(id).unwrap(), (40, 0));
    // Interrupted after a few: what's left can still be restored later.
    assert_eq!(v.restore_removed_photos(id, 3).unwrap(), 3);
    assert_eq!(v.restorable_photos(id).unwrap(), (37, 0));
    while v.restore_removed_photos(id, 1).unwrap() > 0 {}
    assert_eq!(v.photos_for_recipe(id).unwrap().len(), 40);
    assert_eq!(v.restorable_photos(id).unwrap(), (0, 0));
    // A photo removed on its own isn't offered.
    let solo = v.photos_for_recipe(id).unwrap()[0].id;
    v.remove_photo(solo).unwrap();
    assert_eq!(v.restorable_photos(id).unwrap(), (0, 0));
}

#[test]
fn removed_photo_bytes_are_purged_only_after_30_days_and_publication() {
    let day = 24 * 60 * 60 * 1000;
    let (v, now) = vault_at(1_700_000_000_000);
    let id = v
        .create_recipe_with_photos(ADOBO, "adobo", &[b"keep", b"drop"])
        .unwrap();
    let photos = snapshots(&v, id);
    let drop = photos[1].photo;
    v.set_photo_thumbnail(
        drop,
        &Thumbnail {
            bytes: vec![1],
            width: 1,
            height: 1,
        },
    )
    .unwrap();
    assert_eq!(count(&v, "photo_thumbnails"), 1);
    v.remove_photo(drop).unwrap();
    now.fetch_add(31 * day, Ordering::SeqCst);
    // Every change is still unpublished: nothing may go.
    assert_eq!(v.purge_removed_photo_bytes().unwrap(), 0);

    // Publish (as #187 will): the outbox empties.
    v.conn().execute("UPDATE ops SET txn = NULL", []).unwrap();
    v.conn().execute("DELETE FROM outbox", []).unwrap();
    assert_eq!(v.purge_removed_photo_bytes().unwrap(), 1);
    assert_eq!(v.purge_removed_photo_bytes().unwrap(), 0, "idempotent");
    assert!(
        v.photo_bytes(photos[0].photo).unwrap().is_some(),
        "live photo kept"
    );
    assert!(v.photo(drop).unwrap().unwrap().deleted, "tombstone kept");
    assert_eq!(count(&v, "photo_assets"), 2, "metadata kept");
    assert_eq!(count(&v, "photo_thumbnails"), 0);

    // A photo removed recently stays.
    let recent = v.attach_photo(id, b"recent").unwrap();
    v.remove_photo(recent).unwrap();
    v.conn().execute("UPDATE ops SET txn = NULL", []).unwrap();
    v.conn().execute("DELETE FROM outbox", []).unwrap();
    now.fetch_add(29 * day, Ordering::SeqCst);
    assert_eq!(v.purge_removed_photo_bytes().unwrap(), 0);
}

#[test]
fn keeping_a_version_names_only_the_versions_compared() {
    let v = vault();
    let id = v.create_recipe("base\n", Some("soup")).unwrap();
    v.attach_photo(id, b"pic").unwrap();
    let base = v.recipe(id).unwrap().unwrap().displayed_rev;
    v.save_recipe_text(id, base, "mine\n").unwrap();
    v.save_recipe_text(id, base, "theirs\n").unwrap();
    let heads = v.recipe_heads(id).unwrap();
    assert_eq!(heads.len(), 2);
    let reviewed: Vec<Uuid> = heads.iter().map(|h| h.rev).collect();
    let mine = heads.iter().find(|h| h.text == "mine\n").unwrap().rev;
    let theirs = heads.iter().find(|h| h.text == "theirs\n").unwrap().rev;

    // A third version arrives after the owner compared two: stale.
    v.save_recipe_text(id, base, "third\n").unwrap();
    let before = v.outbox().unwrap().len();
    assert_eq!(
        v.keep_recipe_version(id, mine, None, &reviewed).unwrap(),
        KeepOutcome::Stale
    );
    assert_eq!(v.outbox().unwrap().len(), before);

    let reviewed: Vec<Uuid> = v.recipe_heads(id).unwrap().iter().map(|h| h.rev).collect();
    let KeepOutcome::Resolved {
        rev,
        copy: Some(copy),
    } = v
        .keep_recipe_version(id, mine, Some(theirs), &reviewed)
        .unwrap()
    else {
        panic!("resolved with a copy");
    };
    assert_eq!(v.outbox().unwrap().len(), before + 1, "one change");
    let view = v.recipe(id).unwrap().unwrap();
    assert_eq!(view.heads, vec![rev]);
    assert_eq!(view.text, "mine\n");
    assert!(!view.in_conflict);
    assert_eq!(v.recipe(copy).unwrap().unwrap().text, "theirs\n");
    assert!(
        v.photos_for_recipe(copy).unwrap().is_empty(),
        "photos stay with the original"
    );
    assert_eq!(v.photos_for_recipe(id).unwrap().len(), 1);
    assert!(v.keep_recipe_version(id, mine, None, &[mine]).is_err());
}

#[test]
fn a_conditional_photo_replace_only_replaces_the_expected_image() {
    let v = vault();
    let id = v
        .create_recipe_with_photos(ADOBO, "adobo", &[b"gps"])
        .unwrap();
    let p = snapshots(&v, id)[0];
    let new = v
        .replace_photo_if(p.photo, p.asset, b"no-gps")
        .unwrap()
        .unwrap();
    assert_eq!(v.photo(p.photo).unwrap().unwrap().asset, new);
    // The old asset is no longer current: refused, nothing written.
    let before = v.outbox().unwrap().len();
    assert_eq!(
        v.replace_photo_if(p.photo, p.asset, b"again").unwrap(),
        None
    );
    assert_eq!(v.outbox().unwrap().len(), before);
}

#[test]
fn a_title_edit_keeps_the_slug_and_id() {
    let v = vault();
    let id = v
        .create_recipe("---\ntitle: Soup\n---\nSimmer.\n", Some("soup"))
        .unwrap();
    let base = v.recipe(id).unwrap().unwrap().displayed_rev;
    v.save_recipe_edit(
        id,
        base,
        Some("---\ntitle: Winter Soup\n---\nSimmer.\n"),
        None,
    )
    .unwrap();
    let view = v.recipe(id).unwrap().unwrap();
    assert_eq!((view.id, view.slug.as_str()), (id, "soup"));
    assert_eq!(v.recipe_id_by_slug("soup").unwrap(), Some(id));
}

// ── generic put ─────────────────────────────────────────────────────

#[test]
fn every_structured_entity_round_trips_through_put_with_scope_and_owner() {
    let v = vault();
    let recipe = v.create_recipe(ADOBO, None).unwrap();
    let r = || FieldValue::Text(recipe.to_string());
    let t = |s: &str| FieldValue::Text(s.into());
    let owner = v.owner().unwrap().unwrap();

    let note = v
        .put(
            EntityKind::Note,
            None,
            &[("recipe", r()), ("body", t("good"))],
            &[],
        )
        .unwrap();
    let rating = v
        .put(
            EntityKind::Rating,
            None,
            &[("recipe", r()), ("score", FieldValue::Int(4))],
            &[],
        )
        .unwrap();
    let rating2 = v
        .put(
            EntityKind::Rating,
            None,
            &[("recipe", r()), ("score", FieldValue::Int(5))],
            &[],
        )
        .unwrap();
    assert_eq!(rating, rating2, "one rating slot per recipe and user");
    assert_eq!(
        rating,
        derive_eid(&["rating", &recipe.to_string(), &owner.to_string()])
    );
    let log = v
        .put(
            EntityKind::CookLog,
            None,
            &[
                ("recipe", r()),
                ("started", t("2026-12-01T18:00:00Z")),
                ("finished", t("2026-12-01T18:45:00Z")),
                ("steps_done", FieldValue::Int(3)),
                ("notes", t("crispy")),
            ],
            &[],
        )
        .unwrap();
    v.put(EntityKind::CookLog, Some(log), &[], &["notes"])
        .unwrap();
    let diet = v
        .put(
            EntityKind::Diet,
            None,
            &[("kind", t("allergen")), ("value", t("sesame"))],
            &[],
        )
        .unwrap();
    let milk = v
        .put(
            EntityKind::PantryItem,
            None,
            &[("name", t("Milk")), ("present", FieldValue::Bool(true))],
            &[],
        )
        .unwrap();
    let milk2 = v
        .put(
            EntityKind::PantryItem,
            None,
            &[
                ("name", t(" milk\u{a0}")),
                ("present", FieldValue::Bool(false)),
            ],
            &[],
        )
        .unwrap();
    assert_eq!(milk, milk2);
    assert_eq!(milk, derive_eid(&["pantry", "milk"]));
    let list = v
        .put(
            EntityKind::GroceryList,
            None,
            &[("name", t("Saturday"))],
            &[],
        )
        .unwrap();
    let item = v
        .put(
            EntityKind::GroceryItem,
            None,
            &[
                ("list", t(&list.to_string())),
                ("name", t("eggs")),
                ("checked", FieldValue::Bool(false)),
                ("recipe", r()),
            ],
            &[],
        )
        .unwrap();
    v.put(
        EntityKind::GroceryItem,
        Some(item),
        &[("checked", FieldValue::Bool(true))],
        &[],
    )
    .unwrap();
    let plan = v
        .put(
            EntityKind::MealPlan,
            None,
            &[("name", t("Week 49")), ("start", t("2026-11-30"))],
            &[],
        )
        .unwrap();
    let entry = v
        .put(
            EntityKind::MealEntry,
            None,
            &[
                ("plan", t(&plan.to_string())),
                ("date", t("2026-12-02")),
                ("meal", t("dinner")),
                ("recipe", r()),
            ],
            &[],
        )
        .unwrap();
    v.put(EntityKind::User, Some(owner), &[("name", t("Javier"))], &[])
        .unwrap();

    let get = |k, id| v.entity(k, id).unwrap().unwrap();
    assert_eq!(get(EntityKind::Note, note)["owner"], t(&owner.to_string()));
    assert_eq!(get(EntityKind::Note, note)["scope"], t("personal"));
    assert_eq!(get(EntityKind::Rating, rating)["score"], FieldValue::Int(5));
    assert!(!get(EntityKind::CookLog, log).contains_key("notes"));
    assert_eq!(get(EntityKind::Diet, diet)["value"], t("sesame"));
    let m = get(EntityKind::PantryItem, milk);
    assert_eq!(m["name"], t(" milk\u{a0}"));
    assert_eq!(m["present"], FieldValue::Bool(false));
    assert_eq!(m["scope"], t("household"));
    assert!(!m.contains_key("owner"));
    assert_eq!(
        get(EntityKind::GroceryItem, item)["checked"],
        FieldValue::Bool(true)
    );
    assert_eq!(get(EntityKind::MealEntry, entry)["meal"], t("dinner"));
    assert_eq!(get(EntityKind::User, owner)["name"], t("Javier"));

    // Ops carry scope and owner; creating puts set deleted:false, updates never do.
    for d in drafts(&v).iter().filter(|d| d["op"] == "put") {
        let personal =
            ["note", "rating", "cook_log", "diet"].contains(&d["entity"].as_str().unwrap());
        assert_eq!(d["scope"], if personal { "personal" } else { "household" });
        assert_eq!(d.get("owner").is_some(), personal);
        if personal {
            assert_eq!(d["owner"], owner.to_string());
        }
    }
    let ops_of = |id: Uuid| -> Vec<Value> {
        drafts(&v)
            .into_iter()
            .filter(|d| d["eid"] == id.to_string())
            .collect()
    };
    let item_ops = ops_of(item);
    assert_eq!(item_ops[0]["set"]["deleted"], false);
    assert!(item_ops[1]["set"].get("deleted").is_none());
    assert_eq!(ops_of(log)[1]["unset"], serde_json::json!(["notes"]));

    // Delete and restore are explicit tombstone puts.
    assert!(v.delete_entity(EntityKind::Note, note).unwrap());
    assert!(!v.delete_entity(EntityKind::Note, note).unwrap());
    assert!(
        v.put(EntityKind::Note, Some(note), &[("body", t("x"))], &[])
            .is_err(),
        "a deleted entity must be restored first"
    );
    assert!(v.restore_entity(EntityKind::Note, note).unwrap());
    assert_eq!(
        get(EntityKind::Note, note)["deleted"],
        FieldValue::Bool(false)
    );
    assert!(v.delete_entity(EntityKind::Recipe, recipe).is_err());
}

#[test]
fn put_validation_rejects_bad_input_without_echoing_values_or_writing() {
    let v = vault();
    let recipe = v.create_recipe(ADOBO, None).unwrap();
    let before = authored_fingerprint(&v);
    let r = FieldValue::Text(recipe.to_string());
    let m = FieldValue::Text(MARKER.into());
    let b = FieldValue::Bool;
    let t = |s: &str| FieldValue::Text(s.into());
    let random = || FieldValue::Text(Uuid::now_v7().to_string());
    type Case<'a> = (
        EntityKind,
        Option<Uuid>,
        Vec<(&'a str, FieldValue)>,
        Vec<&'a str>,
    );
    let cases: Vec<Case<'_>> = vec![
        (
            EntityKind::Note,
            None,
            vec![("recipe", r.clone()), ("bogus", m.clone())],
            vec![],
        ),
        (
            EntityKind::Note,
            None,
            vec![("recipe", r.clone()), ("body", FieldValue::Int(1))],
            vec![],
        ),
        (EntityKind::Note, None, vec![("recipe", r.clone())], vec![]),
        (
            EntityKind::Note,
            None,
            vec![
                ("recipe", r.clone()),
                ("body", m.clone()),
                ("deleted", b(true)),
            ],
            vec![],
        ),
        (
            EntityKind::Note,
            None,
            vec![("recipe", m.clone()), ("body", m.clone())],
            vec![],
        ),
        (
            EntityKind::Note,
            None,
            vec![("recipe", random()), ("body", m.clone())],
            vec![],
        ),
        (
            EntityKind::Note,
            Some(Uuid::now_v7()),
            vec![("body", m.clone())],
            vec![],
        ),
        (
            EntityKind::Note,
            None,
            vec![
                ("recipe", r.clone()),
                ("body", m.clone()),
                ("body", m.clone()),
            ],
            vec![],
        ),
        (
            EntityKind::Rating,
            None,
            vec![("recipe", r.clone()), ("score", FieldValue::Int(6))],
            vec![],
        ),
        (
            EntityKind::Rating,
            Some(Uuid::now_v7()),
            vec![("recipe", r.clone()), ("score", FieldValue::Int(3))],
            vec![],
        ),
        (
            EntityKind::Diet,
            None,
            vec![("kind", m.clone()), ("value", m.clone())],
            vec![],
        ),
        (
            EntityKind::PantryItem,
            None,
            vec![("present", b(true))],
            vec![],
        ),
        (
            EntityKind::PantryItem,
            None,
            vec![
                ("name", m.clone()),
                ("present", b(true)),
                ("expiry", t("2026-2-1")),
            ],
            vec![],
        ),
        (
            EntityKind::PantryItem,
            None,
            vec![("name", m.clone()), ("present", b(true))],
            vec!["name"],
        ),
        (
            EntityKind::PantryItem,
            None,
            vec![
                ("name", m.clone()),
                ("present", b(true)),
                ("qty", m.clone()),
            ],
            vec!["qty"],
        ),
        (
            EntityKind::CookLog,
            None,
            vec![
                ("recipe", r.clone()),
                ("started", t("2026-12-01 18:00:00")),
                ("finished", t("2026-12-01T18:00:00.5Z")),
            ],
            vec![],
        ),
        (
            EntityKind::GroceryItem,
            None,
            vec![
                ("list", random()),
                ("name", m.clone()),
                ("checked", b(false)),
            ],
            vec![],
        ),
        (
            EntityKind::PantryItem,
            None,
            vec![
                ("name", m.clone()),
                ("present", b(true)),
                ("expiry", t("+10000-01-01")),
            ],
            vec![],
        ),
        (
            EntityKind::CookLog,
            None,
            vec![
                ("recipe", r.clone()),
                ("started", t("+10000-01-01T00:00:00Z")),
                ("finished", t("2026-12-01T18:00:00Z")),
            ],
            vec![],
        ),
        (
            EntityKind::Note,
            None,
            vec![("recipe", r.clone()), (MARKER, m.clone())],
            vec![],
        ),
        (
            EntityKind::Note,
            Some(Uuid::now_v7()),
            vec![("body", t("x"))],
            vec![MARKER],
        ),
        (EntityKind::User, None, vec![("name", m.clone())], vec![]),
        (EntityKind::Recipe, None, vec![("slug", m.clone())], vec![]),
        (EntityKind::Photo, None, vec![], vec![]),
        (EntityKind::Note, None, vec![], vec![]),
    ];
    for (i, (kind, id, set, unset)) in cases.into_iter().enumerate() {
        let err = v
            .put(kind, id, &set, &unset)
            .expect_err(&format!("case {i}"));
        assert!(!err.to_string().contains(MARKER), "case {i}: {err}");
    }
    assert_eq!(authored_fingerprint(&v), before, "nothing was written");
}

// ── transactions, size cap, HLC ─────────────────────────────────────

#[test]
fn an_oversized_change_is_refused_before_commit_and_leaves_nothing() {
    let v = vault();
    v.create_recipe("small\n", Some("s")).unwrap();
    let before = authored_fingerprint(&v);
    let hlc = v.hlc().unwrap();
    let big = "x".repeat(MAX_BATCH_BODY);
    let err = v.create_recipe(&big, Some("big")).unwrap_err();
    assert!(matches!(err, crate::StoreError::TooLarge { .. }));
    assert_eq!(authored_fingerprint(&v), before);
    assert_eq!(v.hlc().unwrap(), hlc);
    assert_eq!(v.count_recipes().unwrap(), 1);

    // Just under the cap commits.
    let fits = "y".repeat(MAX_BATCH_BODY - 20 * 1024);
    v.create_recipe(&fits, Some("fits")).unwrap();
}

#[test]
fn hlc_ticks_per_op_never_moves_back_and_fails_closed_on_overflow() {
    let (v, now) = vault_at(1_000_000);
    v.create_recipe("a\n", Some("a")).unwrap();
    let hlcs: Vec<Hlc> = v.outbox().unwrap()[0].ops.iter().map(|o| o.hlc).collect();
    assert_eq!(
        hlcs,
        [
            Hlc { w: 1_000_000, c: 0 },
            Hlc { w: 1_000_000, c: 1 },
            Hlc { w: 1_000_000, c: 2 }
        ]
    );
    assert_eq!(
        drafts(&v)[2]["hlc"],
        serde_json::json!({"c": 2, "w": 1_000_000u64})
    );

    now.store(500, Ordering::SeqCst); // clock set backwards
    v.create_recipe("b\n", Some("b")).unwrap();
    assert_eq!(v.hlc().unwrap(), Hlc { w: 1_000_000, c: 4 });

    v.conn()
        .execute("UPDATE hlc_state SET c = 65535", [])
        .unwrap();
    let before = authored_fingerprint(&v);
    let err = v.create_recipe("c\n", Some("c")).unwrap_err();
    assert!(matches!(err, crate::StoreError::ClockBehind));
    assert_eq!(authored_fingerprint(&v), before);

    now.store(1_000_001, Ordering::SeqCst);
    v.create_recipe("c\n", Some("c")).unwrap();
    assert_eq!(v.hlc().unwrap().w, 1_000_001);
}

// ── photos ──────────────────────────────────────────────────────────

#[test]
fn photos_are_bounded_blobs_with_local_asset_references() {
    let v = vault();
    let recipe = v.create_recipe(ADOBO, None).unwrap();
    let bytes: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let photo = v.attach_photo(recipe, &bytes).unwrap();
    assert_eq!(v.photo_bytes(photo).unwrap().unwrap(), bytes);
    let info = v.photo(photo).unwrap().unwrap();
    assert_eq!((info.pos, info.len, info.deleted), (0, 300_000, false));

    let d = drafts(&v).pop().unwrap();
    assert_eq!(d["entity"], "photo");
    assert_eq!(
        d["set"]["asset"],
        serde_json::json!({"id": info.asset.to_string(), "len": 300_000})
    );
    assert_eq!(d["set"]["pos"], 0);

    assert!(v.attach_photo(recipe, b"").is_err());
    let err = v
        .attach_photo(recipe, &vec![0u8; MAX_PHOTO_BYTES + 1])
        .unwrap_err();
    assert!(matches!(err, crate::StoreError::TooLarge { .. }));
    let max = v.attach_photo(recipe, &vec![1u8; MAX_PHOTO_BYTES]).unwrap();
    assert_eq!(v.photo(max).unwrap().unwrap().pos, 1);

    let thumb = Thumbnail {
        bytes: vec![9; 1000],
        width: 64,
        height: 48,
    };
    v.set_photo_thumbnail(photo, &thumb).unwrap();
    assert_eq!(v.photo_thumbnail(photo).unwrap().unwrap(), thumb);
    let big = Thumbnail {
        bytes: vec![0; MAX_THUMBNAIL_BYTES + 1],
        width: 1,
        height: 1,
    };
    assert!(v.set_photo_thumbnail(photo, &big).is_err());
    let ops_before = count(&v, "ops");
    v.set_photo_thumbnail(photo, &thumb).unwrap();
    assert_eq!(count(&v, "ops"), ops_before, "thumbnails are device-local");

    let new_asset = v.replace_photo(photo, b"replacement").unwrap();
    assert_ne!(new_asset, info.asset);
    assert_eq!(v.photo_bytes(photo).unwrap().unwrap(), b"replacement");
    assert_eq!(count(&v, "photo_asset_bytes"), 3, "the old asset is kept");
    assert!(
        v.photo_thumbnail(photo).unwrap().is_none(),
        "thumbnail follows the asset"
    );

    assert!(v.remove_photo(photo).unwrap());
    assert!(!v.remove_photo(photo).unwrap());
    assert_eq!(v.photos_for_recipe(recipe).unwrap().len(), 1);
    assert!(v.replace_photo(photo, b"x").is_err());
}

// ── projections ─────────────────────────────────────────────────────

fn populate(v: &Vault) -> Uuid {
    let id = v.create_recipe(ADOBO, None).unwrap();
    v.create_recipe(
        "---\ntitle: Toast\ntags: [quick]\n---\nToast @bread{2%slices}.\n",
        None,
    )
    .unwrap();
    let gone = v.create_recipe("gone\n", Some("gone")).unwrap();
    v.attach_photo(gone, b"img").unwrap();
    v.delete_recipe(gone).unwrap();
    let base = v.recipe(id).unwrap().unwrap().displayed_rev;
    v.save_recipe_text(id, base, &format!("{ADOBO}Add @garlic{{6%cloves}}.\n"))
        .unwrap();
    v.save_recipe_text(id, base, "---\ntitle: Adobo B\n---\nOther.\n")
        .unwrap();
    v.attach_photo(id, b"adobo photo").unwrap();
    v.import_recipe(
        &SourceKey::url("https://Example.com/r#x").unwrap(),
        "url\n",
        Some("from-url"),
        None,
    )
    .unwrap();
    v.put(
        EntityKind::Rating,
        None,
        &[
            ("recipe", FieldValue::Text(id.to_string())),
            ("score", FieldValue::Int(5)),
        ],
        &[],
    )
    .unwrap();
    v.put(
        EntityKind::PantryItem,
        None,
        &[
            ("name", FieldValue::Text("Rice".into())),
            ("present", FieldValue::Bool(true)),
        ],
        &[],
    )
    .unwrap();
    id
}

#[test]
fn rebuild_reproduces_the_projection_and_never_touches_authored_rows() {
    let v = vault();
    let adobo = populate(&v);
    let incremental = projection_dump(&v);
    assert_eq!(v.count_recipes().unwrap(), 3);
    let before = authored_fingerprint(&v);

    v.conn()
        .execute_batch("DELETE FROM proj_fts; DELETE FROM proj_tags; DELETE FROM proj_recipes;")
        .unwrap();
    let report = v.rebuild_projections(&|| false).unwrap();
    assert_eq!(report.projected, 3);
    assert_eq!(projection_dump(&v), incremental);
    assert_eq!(authored_fingerprint(&v), before);

    // The displayed (newest) head is the one indexed.
    assert!(v.search("soy", None).unwrap().is_empty());
    let hits = v.search("other", None).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, adobo);
    assert_eq!(v.search("quick", None).unwrap().len(), 1);
    assert!(v.search("\"unbalanced", None).is_ok());
    let listed = v.list_recipes(None).unwrap();
    let toast = listed.iter().find(|r| r.slug == "toast").unwrap();
    assert_eq!(toast.tags, ["quick"]);
    assert!(listed.iter().find(|r| r.id == adobo).unwrap().in_conflict);
}

#[test]
fn a_cancelled_rebuild_rolls_back() {
    let v = vault();
    populate(&v);
    // A distinguishable projection that only survives if the rebuild rolls back.
    v.conn()
        .execute("UPDATE proj_recipes SET title = 'STALE-PROJECTION'", [])
        .unwrap();
    let projection = projection_dump(&v);
    let before = authored_fingerprint(&v);
    let calls = std::cell::Cell::new(0);
    let err = v
        .rebuild_projections(&|| {
            calls.set(calls.get() + 1);
            calls.get() > 2
        })
        .unwrap_err();
    assert!(matches!(err, crate::StoreError::Cancelled));
    assert_eq!(projection_dump(&v), projection);
    assert!(
        projection
            .iter()
            .any(|row| row.contains("STALE-PROJECTION"))
    );
    assert_eq!(authored_fingerprint(&v), before);
}

/// The incremental projection equals a full rebuild, and display slugs stay
/// unique.
fn assert_projection_consistent(v: &Vault, step: &str) {
    let incremental = projection_dump(v);
    let slugs: Vec<String> = v
        .list_recipes(None)
        .unwrap()
        .into_iter()
        .map(|r| r.slug)
        .collect();
    let unique: std::collections::HashSet<_> = slugs.iter().collect();
    assert_eq!(
        unique.len(),
        slugs.len(),
        "{step}: duplicate display slugs {slugs:?}"
    );
    v.rebuild_projections(&|| false).unwrap();
    assert_eq!(projection_dump(v), incremental, "{step}");
}

#[test]
fn every_recipe_change_keeps_the_incremental_projection_equal_to_a_rebuild() {
    let v = vault();
    let a = v.create_recipe("Untitled one.\n", Some("soup")).unwrap();
    let b = v.create_recipe("Untitled two.\n", Some("soup")).unwrap();
    assert_projection_consistent(&v, "create");
    let rev = |id| v.recipe(id).unwrap().unwrap().displayed_rev;
    v.save_recipe_text(a, rev(a), "Edited one.\n").unwrap();
    assert_projection_consistent(&v, "save a");
    v.save_recipe_text(b, rev(b), "Edited two.\n").unwrap();
    assert_projection_consistent(&v, "save b");
    let base = rev(a);
    v.save_recipe_text(a, base, "Head x.\n").unwrap();
    v.save_recipe_text(a, base, "Head y.\n").unwrap();
    assert_projection_consistent(&v, "conflict");
    let heads = v.recipe(a).unwrap().unwrap().heads;
    v.resolve_recipe_conflict(a, &heads, "Resolved.\n").unwrap();
    assert_projection_consistent(&v, "resolve");
    v.rename_recipe(b, "stew").unwrap();
    assert_projection_consistent(&v, "rename");
    assert_eq!(
        v.list_recipes(None)
            .unwrap()
            .iter()
            .find(|r| r.id == b)
            .unwrap()
            .title,
        fond_domain::title_from_stem("stew"),
        "rename re-projects the fallback title"
    );
    v.rename_recipe(b, "soup").unwrap();
    assert_projection_consistent(&v, "rename back");
    v.delete_recipe(a).unwrap();
    assert_projection_consistent(&v, "delete");
    v.restore_recipe(a).unwrap();
    assert_projection_consistent(&v, "restore");
}

#[test]
fn the_rebuild_guard_denies_writes_outside_the_projection() {
    let v = vault();
    populate(&v);
    let before = authored_fingerprint(&v);
    // A trigger that would write an authored table from a projection insert.
    v.conn()
        .execute_batch(
            "CREATE TRIGGER sneaky AFTER INSERT ON proj_recipes BEGIN \
             UPDATE users SET name = 'pwned'; END;",
        )
        .unwrap();
    let err = v.rebuild_projections(&|| false).unwrap_err();
    assert!(matches!(err, crate::StoreError::Database { .. }), "{err}");
    v.conn().execute_batch("DROP TRIGGER sneaky;").unwrap();
    assert_eq!(authored_fingerprint(&v), before);

    // The guard is removed afterwards; the vault still works.
    v.rebuild_projections(&|| false).unwrap();
    v.create_recipe("after\n", Some("after")).unwrap();

    // Direct check of the authorizer on statements run under the guard.
    let tx = v.conn().unchecked_transaction().unwrap();
    let guard = v.projection_guard().unwrap();
    for sql in [
        "UPDATE recipes SET slug = 'x'",
        "DELETE FROM ops",
        "INSERT INTO vault_meta (key, value) VALUES ('k', 'v')",
        "UPDATE hlc_state SET c = 0",
        "DELETE FROM photo_asset_bytes",
        "CREATE TABLE t (x)",
        "CREATE TEMP TABLE t (x)",
        "PRAGMA journal_mode = DELETE",
        "ATTACH ':memory:' AS other",
        "DROP TABLE proj_tags",
    ] {
        assert!(tx.execute_batch(sql).is_err(), "{sql}");
    }
    tx.execute_batch("DELETE FROM proj_tags; DELETE FROM proj_fts;")
        .unwrap();
    drop(guard);
}

#[test]
fn a_statement_prepared_before_the_guard_is_reauthorized_when_it_runs() {
    let v = vault();
    populate(&v);
    let before = authored_fingerprint(&v);
    // Both statements are compiled with the guard off: a direct authored
    // write, and a projection delete that fires an authored-writing trigger.
    v.conn()
        .execute_batch(
            "CREATE TRIGGER sneaky AFTER DELETE ON proj_tags BEGIN \
             UPDATE users SET name = 'pwned'; END;",
        )
        .unwrap();
    let mut direct = v.conn().prepare("UPDATE users SET name = 'pwned'").unwrap();
    let mut through_trigger = v.conn().prepare("DELETE FROM proj_tags").unwrap();

    let tx = v.conn().unchecked_transaction().unwrap();
    let guard = v.projection_guard().unwrap();
    assert!(direct.execute([]).is_err(), "re-prepared under the guard");
    assert!(
        through_trigger.execute([]).is_err(),
        "the trigger is re-authorized too"
    );
    drop(guard);
    drop(tx);
    drop((direct, through_trigger));
    v.conn().execute_batch("DROP TRIGGER sneaky;").unwrap();
    assert_eq!(authored_fingerprint(&v), before);
}

#[test]
fn a_rebuild_started_while_a_statement_runs_fails_and_writes_nothing() {
    let v = vault();
    populate(&v);
    let before = authored_fingerprint(&v);
    let projection = projection_dump(&v);
    let mut stmt = v.conn().prepare("SELECT id FROM recipes").unwrap();
    let mut rows = stmt.query([]).unwrap();
    assert!(rows.next().unwrap().is_some(), "the statement is mid-run");

    let err = v.rebuild_projections(&|| false).unwrap_err();
    assert!(matches!(err, crate::StoreError::Database { .. }), "{err}");
    assert!(
        v.projection_guard().is_err(),
        "no guard while a statement runs"
    );
    drop(rows);
    drop(stmt);
    assert_eq!(authored_fingerprint(&v), before);
    assert_eq!(projection_dump(&v), projection);
    // The guard was never left on.
    v.create_recipe("after\n", Some("after")).unwrap();
}

#[test]
fn the_guard_ends_on_every_exit_and_never_nests() {
    let v = vault();
    populate(&v);

    // Cancelled.
    let err = v.rebuild_projections(&|| true).unwrap_err();
    assert!(matches!(err, crate::StoreError::Cancelled), "{err}");
    v.create_recipe("after cancel\n", Some("after-cancel"))
        .unwrap();

    // Failed by a trigger.
    v.conn()
        .execute_batch(
            "CREATE TRIGGER sneaky AFTER INSERT ON proj_recipes BEGIN \
             UPDATE users SET name = 'pwned'; END;",
        )
        .unwrap();
    assert!(v.rebuild_projections(&|| false).is_err());
    v.conn().execute_batch("DROP TRIGGER sneaky;").unwrap();
    v.create_recipe("after error\n", Some("after-error"))
        .unwrap();

    // A panic while the guard is held.
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = v.projection_guard().unwrap();
        panic!("inside the guard");
    }));
    assert!(unwound.is_err());
    v.create_recipe("after panic\n", Some("after-panic"))
        .unwrap();

    // Never two at once.
    let guard = v.projection_guard().unwrap();
    assert!(v.projection_guard().is_err(), "a nested guard is refused");
    drop(guard);
    drop(v.projection_guard().unwrap());
    v.rebuild_projections(&|| false).unwrap();
}

#[test]
fn a_restore_whose_rebuild_trips_the_guard_leaves_the_target_fresh() {
    let (source, _, _) = library_with_history();
    let bytes = snapshot_of(&source);
    let target = vault();
    target
        .conn()
        .execute_batch(
            "CREATE TRIGGER sneaky AFTER INSERT ON proj_recipes BEGIN \
             INSERT INTO vault_meta (key, value) VALUES ('pwned', '1'); END;",
        )
        .unwrap();
    let err = target
        .restore_snapshot(&mut bytes.as_slice(), PASS, &|| false)
        .unwrap_err();
    assert!(matches!(err, crate::StoreError::Database { .. }), "{err}");
    super::snapshot::require_fresh(target.conn()).unwrap();

    // Without the trigger the same target restores.
    target.conn().execute_batch("DROP TRIGGER sneaky;").unwrap();
    target
        .restore_snapshot(&mut bytes.as_slice(), PASS, &|| false)
        .unwrap();
    assert_eq!(snapshot_fingerprint(&target), snapshot_fingerprint(&source));
}

#[test]
fn statements_after_a_rebuild_are_unrestricted() {
    let v = vault();
    populate(&v);
    v.rebuild_projections(&|| false).unwrap();
    // An authored write prepared right after the guard ends.
    v.conn()
        .execute("UPDATE users SET name = name", [])
        .unwrap();
    // FTS5's statements, last prepared under the guard, work for an edit and a
    // search afterwards.
    let id = v
        .create_recipe("Toast @bread{}.\n", Some("toast-2"))
        .unwrap();
    let base = v.recipe(id).unwrap().unwrap().displayed_rev;
    v.save_recipe_text(id, base, "Toast @rye bread{}.\n")
        .unwrap();
    assert!(!v.search("rye", None).unwrap().is_empty());
}

// ── format guards ───────────────────────────────────────────────────

/// `fond-vault`'s mark: FNV-1a 32 of the set name, stored signed.
const VAULT_MARK: i32 = 0xaa86_6721_u32.cast_signed();
/// `fond-cli`'s mark.
const CLI_MARK: i32 = 0x6716_d7db;

/// `application_id`, `user_version` and the schema's names, to check a refused file is unchanged.
fn file_state(path: &std::path::Path) -> (i32, i32, Vec<String>) {
    let conn = rusqlite::Connection::open(path).unwrap();
    let mark = conn
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .unwrap();
    let step = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    let mut stmt = conn
        .prepare("SELECT type || ' ' || name FROM sqlite_master ORDER BY 1")
        .unwrap();
    let names = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    (mark, step, names)
}

fn open_vault_file(path: &std::path::Path) -> Result<rusqlite::Connection, StoreError> {
    let mut conn = rusqlite::Connection::open(path).unwrap();
    super::init(&mut conn)?;
    Ok(conn)
}

#[test]
fn cli_and_vault_schemas_refuse_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault-schema.db");
    drop(open_vault_file(&path).unwrap());
    let before = file_state(&path);
    assert_eq!((before.0, before.1), (VAULT_MARK, 4));
    assert!(matches!(
        crate::FondDb::open(&path),
        Err(StoreError::NotAVault)
    ));
    assert_eq!(file_state(&path), before, "the vault is unchanged");

    let cli = dir.path().join("cli.db");
    drop(crate::FondDb::open(&cli).unwrap());
    let before = file_state(&cli);
    assert_eq!((before.0, before.1), (CLI_MARK, 10));
    assert!(matches!(open_vault_file(&cli), Err(StoreError::NotAVault)));
    assert_eq!(file_state(&cli), before, "the CLI home is unchanged");

    let newer = dir.path().join("newer.db");
    let conn = open_vault_file(&newer).unwrap();
    conn.execute(
        "UPDATE vault_meta SET value = '2' WHERE key = 'format_version'",
        [],
    )
    .unwrap();
    drop(conn);
    assert!(matches!(
        open_vault_file(&newer),
        Err(StoreError::UnsupportedVaultFormat { found }) if found == "2"
    ));
}

#[test]
fn an_empty_file_is_marked_by_the_first_opener() {
    let dir = tempfile::tempdir().unwrap();
    // A new vault carries fond-vault's mark: the CLI then refuses it.
    let path = dir.path().join("new-vault.db");
    drop(open_vault_file(&path).unwrap());
    assert_eq!(file_state(&path).0, VAULT_MARK);
    assert!(matches!(
        crate::FondDb::open(&path),
        Err(StoreError::NotAVault)
    ));
    drop(open_vault_file(&path).unwrap());

    // And the other way round.
    let path = dir.path().join("new-cli.db");
    drop(crate::FondDb::open(&path).unwrap());
    assert_eq!(file_state(&path).0, CLI_MARK);
    assert!(matches!(open_vault_file(&path), Err(StoreError::NotAVault)));
    drop(crate::FondDb::open(&path).unwrap());

    // An empty file with an unknown mark belongs to neither, and stays as it was.
    let path = dir.path().join("foreign.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA application_id = 42").unwrap();
    drop(conn);
    assert!(matches!(open_vault_file(&path), Err(StoreError::NotAVault)));
    assert!(matches!(
        crate::FondDb::open(&path),
        Err(StoreError::NotAVault)
    ));
    assert_eq!(file_state(&path), (42, 0, Vec::new()));
}

#[test]
fn an_opener_that_loses_the_race_for_a_new_file_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("race.db");
    // Another opener is mid-migration: it holds the write lock and has marked
    // the file for fond-cli and created a table, but not committed.
    let cli = rusqlite::Connection::open(&path).unwrap();
    cli.execute_batch(&format!(
        "BEGIN IMMEDIATE; PRAGMA application_id = {CLI_MARK}; \
         CREATE TABLE recipe_ingredients (id INTEGER);"
    ))
    .unwrap();
    let committer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        cli.execute_batch("COMMIT").unwrap();
    });
    // The vault sees an empty file, waits for the lock, then finds the other
    // set's mark under it and refuses.
    assert!(matches!(open_vault_file(&path), Err(StoreError::NotAVault)));
    committer.join().unwrap();
    assert_eq!(
        file_state(&path),
        (CLI_MARK, 0, vec!["table recipe_ingredients".to_owned()]),
        "the vault wrote nothing"
    );
}

#[test]
fn reopening_writes_no_ops() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v.db");
    drop(open_vault_file(&path).unwrap());
    let conn = open_vault_file(&path).unwrap();
    let ops: i64 = conn
        .query_row("SELECT count(*) FROM ops", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ops, 0);
}

#[test]
fn the_sync_choice_is_device_local_and_starts_undecided() {
    let v = vault();
    assert_eq!(v.sync_opt_in().unwrap(), None);
    v.set_sync_opt_in(true).unwrap();
    assert_eq!(v.sync_opt_in().unwrap(), Some(true));
    v.set_sync_opt_in(false).unwrap();
    assert_eq!(v.sync_opt_in().unwrap(), Some(false));
    assert!(v.outbox().unwrap().is_empty(), "not an op");
    assert!(!v.is_populated().unwrap(), "not authored data");
    let before = authored_fingerprint(&v);
    v.rebuild_projections(&|| false).unwrap();
    assert_eq!(authored_fingerprint(&v), before);
}

// ── browsing ────────────────────────────────────────────────────────

#[test]
fn tags_and_tag_filters_cover_only_visible_recipes() {
    let v = vault();
    let a = v
        .create_recipe(
            "---\ntitle: A\ntags: [quick, soup]\n---\nStir @miso{}.\n",
            None,
        )
        .unwrap();
    v.create_recipe("---\ntitle: B\ntags: [quick]\n---\nBoil @water{}.\n", None)
        .unwrap();
    let gone = v
        .create_recipe(
            "---\ntitle: C\ntags: [quick, soup]\n---\nFry @egg{}.\n",
            None,
        )
        .unwrap();
    v.delete_recipe(gone).unwrap();

    let tags = v.list_tags().unwrap();
    assert_eq!(
        tags,
        vec![
            TagCount {
                name: "quick".into(),
                count: 2
            },
            TagCount {
                name: "soup".into(),
                count: 1
            },
        ]
    );
    let soup: Vec<_> = v.list_recipes(Some("soup")).unwrap();
    assert_eq!(soup.len(), 1);
    assert_eq!(soup[0].id, a);
    assert_eq!(soup[0].tags, ["quick", "soup"]);
    assert!(v.list_recipes(Some("nope")).unwrap().is_empty());
    assert_eq!(v.list_recipes(None).unwrap().len(), 2);

    // Search keeps rank and narrows by tag; a hidden recipe never matches.
    assert_eq!(v.search("quick", None).unwrap().len(), 2);
    let hits = v.search("miso", Some("soup")).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].tags, ["quick", "soup"]);
    assert!(v.search("egg", None).unwrap().is_empty());
    assert!(v.search("miso", Some("nope")).unwrap().is_empty());
}

#[test]
fn rows_carry_meta_and_the_first_available_live_photo() {
    let v = vault();
    let id = v
        .create_recipe(
            "---\ntitle: Adobo\nsource: Lola\nservings: 4\ntotal time: 1 h\n---\nSimmer.\n",
            None,
        )
        .unwrap();
    let row = &v.list_recipes(None).unwrap()[0];
    assert_eq!(
        (
            row.source.as_str(),
            row.servings.as_str(),
            row.total_time.as_str()
        ),
        ("Lola", "4", "1 h")
    );
    assert_eq!(row.total_time_minutes, Some(60));
    assert_eq!(row.cover_photo, None);

    let first = v.attach_photo(id, b"first").unwrap();
    let second = v.attach_photo(id, b"second").unwrap();
    assert_eq!(v.list_recipes(None).unwrap()[0].cover_photo, Some(first));
    // A pending download (no bytes yet) is skipped, as is a removed photo.
    let first_asset = v.photo(first).unwrap().unwrap().asset;
    v.conn()
        .execute(
            "DELETE FROM photo_asset_bytes WHERE asset = ?1",
            [first_asset.to_string()],
        )
        .unwrap();
    assert_eq!(v.list_recipes(None).unwrap()[0].cover_photo, Some(second));
    v.remove_photo(second).unwrap();
    assert_eq!(v.list_recipes(None).unwrap()[0].cover_photo, None);
}

#[test]
fn browse_reads_never_show_hidden_recipes_or_removed_photos() {
    let v = vault();
    let id = v
        .create_recipe("---\ntitle: Toast\n---\nToast @bread{}.\n", None)
        .unwrap();
    let photo = v.attach_photo(id, b"crumb").unwrap();
    let asset = v.photo(photo).unwrap().unwrap().asset;

    let doc = v.recipe_document(id).unwrap().unwrap();
    assert_eq!(doc.recipe.as_ref().unwrap().title, "Toast");
    assert_eq!(
        v.browse_photo_bytes(photo).unwrap().unwrap(),
        (asset, b"crumb".to_vec())
    );
    assert_eq!(v.browse_photos(id).unwrap().len(), 1);
    let thumb = Thumbnail {
        bytes: vec![1; 10],
        width: 2,
        height: 2,
    };
    assert!(v.set_browse_thumbnail(photo, asset, &thumb).unwrap());
    assert_eq!(
        v.browse_photo_thumbnail(photo).unwrap().unwrap().asset,
        asset
    );

    // A thumbnail of a replaced image is dropped.
    let new_asset = v.replace_photo(photo, b"fresh").unwrap();
    assert!(!v.set_browse_thumbnail(photo, asset, &thumb).unwrap());
    assert!(v.browse_photo_thumbnail(photo).unwrap().is_none());
    assert!(v.set_browse_thumbnail(photo, new_asset, &thumb).unwrap());

    // A deleted recipe: stale IDs read nothing, even though its photo row is
    // tombstoned in the same batch; a live photo under a hidden recipe too.
    let other = v.attach_photo(id, b"other").unwrap();
    v.delete_recipe(id).unwrap();
    assert!(v.recipe_document(id).unwrap().is_none());
    assert!(v.browse_photos(id).unwrap().is_empty());
    assert!(v.browse_photo_bytes(photo).unwrap().is_none());
    assert!(v.browse_photo_thumbnail(photo).unwrap().is_none());
    v.conn()
        .execute(
            "UPDATE photos SET deleted = 0 WHERE id = ?1",
            [other.to_string()],
        )
        .unwrap();
    assert!(
        v.browse_photo_bytes(other).unwrap().is_none(),
        "parent hidden"
    );
    assert!(!v.set_browse_thumbnail(other, new_asset, &thumb).unwrap());
}

#[test]
fn browse_queries_use_indexes() {
    let v = vault();
    let plan = |sql: &str| -> String {
        let mut stmt = v
            .conn()
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let n = stmt.parameter_count();
        let args: Vec<&dyn rusqlite::ToSql> = ["x", "y"][..n]
            .iter()
            .map(|a| a as &dyn rusqlite::ToSql)
            .collect();
        let rows: Vec<String> = stmt
            .query_map(args.as_slice(), |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows.join("\n")
    };
    for sql in [
        super::projection::list_sql(),
        super::projection::search_sql(),
    ] {
        let p = plan(&sql);
        println!("{p}");
        // The cover subquery reads photos by recipe; tag filters probe by key.
        assert!(p.contains("idx_photos_recipe"), "{p}");
        assert!(!p.contains("SCAN ph"), "{p}");
        assert!(p.contains("sqlite_autoindex_proj_tags_1"), "{p}");
    }
}

// ── Notes, ratings, and cook log (#183) ──────────────────────────

fn last_put(v: &Vault) -> (String, Value) {
    let entry = v.outbox().unwrap().pop().unwrap();
    assert_eq!(entry.ops.len(), 1, "one op per journal change");
    let d: Value = serde_json::from_slice(&entry.ops[0].draft).unwrap();
    (entry.ops[0].entity.clone(), d["set"].clone())
}

fn cook(started: &str, finished: &str) -> CookLogInput {
    CookLogInput {
        started: started.into(),
        finished: finished.into(),
        steps_done: Some(7),
        steps_total: Some(7),
        notes: Some("Less salt next time".into()),
    }
}

#[test]
fn notes_are_the_owners_newest_first_and_every_change_is_one_op() {
    let (v, now) = vault_at(1_800_000_000_000);
    let id = v.create_recipe(ADOBO, Some("adobo")).unwrap();
    let first = v.add_note(id, "  Use thighs.  ").unwrap();
    now.store(1_800_000_060_000, Ordering::SeqCst);
    let second = v.add_note(id, "Double the garlic").unwrap();
    let (entity, set) = last_put(&v);
    assert_eq!(entity, "note");
    assert_eq!(set["body"], "Double the garlic");
    assert_eq!(set["recipe"], id.to_string());
    assert_eq!(set["deleted"], false);

    let journal = v.recipe_journal(id).unwrap().unwrap();
    assert_eq!(
        journal.notes.iter().map(|n| n.id).collect::<Vec<_>>(),
        [second, first]
    );
    assert_eq!(
        journal.notes[1].body, "  Use thighs.  ",
        "kept exactly as typed"
    );

    let before = count(&v, "outbox");
    assert!(!v.edit_note(first, "  Use thighs.  ").unwrap(), "unchanged");
    assert!(v.add_note(id, "   ").is_err());
    assert!(
        v.add_note(id, &"x".repeat(MAX_JOURNAL_TEXT_BYTES + 1))
            .is_err()
    );
    assert_eq!(
        count(&v, "outbox"),
        before,
        "no writes for no-ops or rejections"
    );

    assert!(v.edit_note(first, "Use thighs, skin on").unwrap());
    assert_eq!(
        last_put(&v).1,
        serde_json::json!({"body": "Use thighs, skin on"})
    );
    assert!(v.delete_note(first).unwrap());
    assert_eq!(last_put(&v).1, serde_json::json!({"deleted": true}));
    assert!(
        v.edit_note(first, "again").is_err(),
        "a deleted note can't be edited"
    );
    assert!(v.restore_note(first).unwrap());
    assert_eq!(v.recipe_journal(id).unwrap().unwrap().notes.len(), 2);
}

#[test]
fn rating_has_one_slot_that_clears_and_revives_in_one_write() {
    let v = vault();
    let id = v.create_recipe(ADOBO, Some("adobo")).unwrap();
    assert!(!v.set_rating(id, None).unwrap());
    assert!(v.set_rating(id, Some(4)).unwrap());
    assert_eq!(
        last_put(&v).1,
        serde_json::json!({"recipe": id.to_string(), "score": 4, "deleted": false})
    );
    assert!(!v.set_rating(id, Some(4)).unwrap());
    assert!(v.set_rating(id, Some(5)).unwrap());
    assert_eq!(last_put(&v).1, serde_json::json!({"score": 5}));
    assert!(v.set_rating(id, None).unwrap());
    assert_eq!(last_put(&v).1, serde_json::json!({"deleted": true}));
    assert_eq!(v.recipe_journal(id).unwrap().unwrap().rating, None);
    assert!(v.set_rating(id, Some(2)).unwrap());
    assert_eq!(
        last_put(&v).1,
        serde_json::json!({"score": 2, "deleted": false})
    );
    assert_eq!(count(&v, "ratings"), 1);
    assert!(v.set_rating(id, Some(6)).is_err());
    assert_eq!(v.list_recipes(None).unwrap()[0].rating, Some(2));
}

#[test]
fn a_cook_is_logged_once_under_the_id_chosen_for_it() {
    let v = vault();
    let id = v.create_recipe(ADOBO, Some("adobo")).unwrap();
    let log = Uuid::now_v7();
    let input = cook("2026-12-05T18:04:00Z", "2026-12-05T19:16:00Z");
    assert!(v.log_cook(log, id, &input).unwrap());
    let (entity, set) = last_put(&v);
    assert_eq!(entity, "cook_log");
    assert_eq!(set["steps_done"], 7);
    assert_eq!(set["notes"], "Less salt next time");
    // A retry after the commit writes nothing.
    let before = count(&v, "outbox");
    assert!(!v.log_cook(log, id, &input).unwrap());
    assert_eq!(count(&v, "outbox"), before);
    assert_eq!(
        v.list_recipes(None).unwrap()[0].last_cooked.as_deref(),
        Some("2026-12-05T19:16:00Z")
    );

    // IDs must be real UUIDv7s.
    let mut v4 = *Uuid::now_v7().as_bytes();
    v4[6] = (v4[6] & 0x0f) | 0x40;
    assert!(v.log_cook(Uuid::from_bytes(v4), id, &input).is_err());
    let mut bytes = *Uuid::now_v7().as_bytes();
    bytes[8] &= 0x3f; // a `7` version nibble with the NCS variant
    assert!(v.log_cook(Uuid::from_bytes(bytes), id, &input).is_err());
    // Times and steps are checked.
    assert!(
        v.log_cook(
            Uuid::now_v7(),
            id,
            &cook("2026-12-05T19:00:00Z", "2026-12-05T18:00:00Z")
        )
        .is_err()
    );
    assert!(
        v.log_cook(
            Uuid::now_v7(),
            id,
            &cook("2026-12-05", "2026-12-05T18:00:00Z")
        )
        .is_err()
    );
    let mut too_many = input.clone();
    too_many.steps_done = Some(8);
    assert!(v.log_cook(Uuid::now_v7(), id, &too_many).is_err());
    assert_eq!(count(&v, "outbox"), before, "rejections write nothing");

    // A retry of a deleted log is refused, not revived.
    assert!(v.delete_cook_log(log).unwrap());
    assert!(v.log_cook(log, id, &input).is_err());
    assert!(v.restore_cook_log(log).unwrap());

    // Edits: the finish time and the note (set, keep, clear).
    assert!(
        v.edit_cook_log(log, Some("2026-12-05T19:20:00Z"), &TextEdit::Keep)
            .unwrap()
    );
    assert!(v.edit_cook_log(log, None, &TextEdit::Clear).unwrap());
    let entry = v.outbox().unwrap().pop().unwrap();
    let d: Value = serde_json::from_slice(&entry.ops[0].draft).unwrap();
    assert_eq!(d["unset"], serde_json::json!(["notes"]));
    assert!(!v.edit_cook_log(log, None, &TextEdit::Clear).unwrap());
    assert!(
        v.edit_cook_log(log, Some("2026-12-05T17:00:00Z"), &TextEdit::Keep)
            .is_err()
    );
    let cooks = v.recipe_journal(id).unwrap().unwrap().cooks;
    assert_eq!(cooks.len(), 1);
    assert_eq!(cooks[0].finished, "2026-12-05T19:20:00Z");
    assert_eq!(cooks[0].notes, None);
}

#[test]
fn a_deleted_recipe_hides_its_history_and_restore_brings_back_only_what_was_live() {
    let v = vault();
    let id = v.create_recipe(ADOBO, Some("adobo")).unwrap();
    let kept = v.add_note(id, "kept").unwrap();
    let removed = v.add_note(id, "removed").unwrap();
    v.delete_note(removed).unwrap();
    v.set_rating(id, Some(3)).unwrap();
    let log = Uuid::now_v7();
    v.log_cook(
        log,
        id,
        &cook("2026-12-01T18:00:00Z", "2026-12-01T19:00:00Z"),
    )
    .unwrap();

    v.delete_recipe(id).unwrap();
    assert_eq!(v.recipe_journal(id).unwrap(), None);
    let before = count(&v, "outbox");
    assert!(v.add_note(id, "x").is_err());
    assert!(v.edit_note(kept, "x").is_err());
    assert!(
        v.restore_note(removed).is_err(),
        "no undo under a hidden recipe"
    );
    assert!(v.set_rating(id, Some(5)).is_err());
    assert!(
        v.log_cook(
            log,
            id,
            &cook("2026-12-01T18:00:00Z", "2026-12-01T19:00:00Z")
        )
        .is_err()
    );
    assert_eq!(count(&v, "outbox"), before);

    v.restore_recipe_text(id).unwrap();
    let journal = v.recipe_journal(id).unwrap().unwrap();
    assert_eq!(
        journal.notes.iter().map(|n| n.id).collect::<Vec<_>>(),
        [kept]
    );
    assert_eq!(journal.rating, Some(3));
    assert_eq!(journal.cooks.len(), 1);
}

#[test]
fn another_users_rows_are_neither_shown_nor_changed() {
    let v = vault();
    let id = v.create_recipe(ADOBO, Some("adobo")).unwrap();
    let mine = v.add_note(id, "mine").unwrap();
    // A note from another household member (as sync would apply it).
    let theirs = Uuid::now_v7();
    v.conn()
        .execute(
            "INSERT INTO notes (id, owner, recipe, body, deleted, created_at, updated_at) \
             VALUES (?1, ?2, ?3, 'theirs', 0, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            rusqlite::params![
                theirs.to_string(),
                Uuid::now_v7().to_string(),
                id.to_string()
            ],
        )
        .unwrap();
    let journal = v.recipe_journal(id).unwrap().unwrap();
    assert_eq!(
        journal.notes.iter().map(|n| n.id).collect::<Vec<_>>(),
        [mine]
    );
    assert!(v.edit_note(theirs, "mine now").is_err());
    assert!(v.delete_note(theirs).is_err());
}

#[test]
fn a_rebuild_keeps_journal_rows_and_lists_show_them() {
    let v = vault();
    let id = v.create_recipe(ADOBO, Some("adobo")).unwrap();
    v.add_note(id, "note").unwrap();
    v.set_rating(id, Some(4)).unwrap();
    v.log_cook(
        Uuid::now_v7(),
        id,
        &cook("2026-12-01T18:00:00Z", "2026-12-01T19:00:00Z"),
    )
    .unwrap();
    let before = authored_fingerprint(&v);
    v.rebuild_projections(&|| false).unwrap();
    assert_eq!(authored_fingerprint(&v), before);
    let row = &v.search("adobo", None).unwrap()[0];
    assert_eq!(row.rating, Some(4));
    assert_eq!(row.last_cooked.as_deref(), Some("2026-12-01T19:00:00Z"));
}

// ── Snapshots (#184) ─────────────────────────────────────────────

const PASS: &str = "correct horse battery staple";

/// Every authored row and photo byte, device-local state excluded.
fn snapshot_fingerprint(v: &Vault) -> String {
    let conn = v.conn();
    let mut hasher = blake3::Hasher::new();
    for table in [
        "users",
        "recipes",
        "recipe_revisions",
        "recipe_revision_parents",
        "recipe_deletes",
        "recipe_delete_covers",
        "photo_assets",
        "photo_asset_bytes",
        "photos",
        "sources",
        "notes",
        "ratings",
        "cook_logs",
        "diets",
        "pantry_items",
        "grocery_lists",
        "grocery_items",
        "meal_plans",
        "meal_entries",
        "outbox",
        "ops",
    ] {
        hasher.update(table.as_bytes());
        let mut stmt = conn
            .prepare(&format!("SELECT * FROM \"{table}\" ORDER BY 1, 2"))
            .unwrap();
        let n = stmt.column_count();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            for i in 0..n {
                let v: SqlValue = row.get(i).unwrap();
                hasher.update(format!("{v:?}|").as_bytes());
            }
        }
    }
    hasher.finalize().to_hex().to_string()
}

/// A library with history: conflicts, a delete with a cascade-removed and a
/// manually removed photo, provenance, journal rows with tombstones, and
/// kitchen rows.
fn library_with_history() -> (Vault, Uuid, Uuid) {
    let (v, now) = vault_at(1_800_000_000_000);
    let adobo = v.create_recipe(ADOBO, Some("adobo")).unwrap();
    let base = v.recipe(adobo).unwrap().unwrap().displayed_rev;
    v.save_recipe_text(adobo, base, "mine\n").unwrap();
    now.store(1_800_000_001_000, Ordering::SeqCst);
    v.save_recipe_text(adobo, base, "theirs\r\nno final newline")
        .unwrap();
    let imported = v
        .import_recipe(
            &SourceKey::cook_file(b"\xEF\xBB\xBFBOM text\n"),
            "\u{feff}BOM text\n",
            Some("bom"),
            Some("A label"),
        )
        .unwrap();
    let ImportOutcome::Created { recipe: soup, .. } = imported else {
        panic!("created")
    };
    let kept = v.attach_photo(soup, &[1u8; 140_000]).unwrap();
    let manual = v.attach_photo(soup, b"manual").unwrap();
    v.remove_photo(manual).unwrap();
    let _ = kept;
    v.add_note(adobo, "note").unwrap();
    let gone = v.add_note(adobo, "gone").unwrap();
    v.delete_note(gone).unwrap();
    v.set_rating(adobo, Some(4)).unwrap();
    v.log_cook(
        Uuid::now_v7(),
        adobo,
        &CookLogInput {
            started: "2026-12-01T18:00:00Z".into(),
            finished: "2026-12-01T19:00:00Z".into(),
            steps_done: None,
            steps_total: None,
            notes: Some("good".into()),
        },
    )
    .unwrap();
    let list = v
        .put(
            EntityKind::GroceryList,
            None,
            &[("name", FieldValue::Text("Shop".into()))],
            &[],
        )
        .unwrap();
    v.put(
        EntityKind::GroceryItem,
        None,
        &[
            ("list", FieldValue::Text(list.to_string())),
            ("name", FieldValue::Text("garlic".into())),
            ("checked", FieldValue::Bool(false)),
            ("recipe", FieldValue::Text(soup.to_string())),
        ],
        &[],
    )
    .unwrap();
    v.delete_entity(EntityKind::GroceryList, list).unwrap();
    // The soup is deleted with its live photo (a cascade removal).
    v.delete_recipe(soup).unwrap();
    (v, adobo, soup)
}

fn snapshot_of(v: &Vault) -> Vec<u8> {
    let mut out = Vec::new();
    v.write_snapshot(&mut out, PASS, "test", &|| false).unwrap();
    out
}

#[test]
fn a_snapshot_restores_every_authored_row_exactly() {
    let (v, adobo, soup) = library_with_history();
    let bytes = snapshot_of(&v);
    assert_eq!(&bytes[..8], b"FONDSNP1");
    // No plaintext anywhere in the file.
    for marker in [&b"theirs"[..], b"Chicken Adobo", b"garlic", b"A label"] {
        assert!(!bytes.windows(marker.len()).any(|w| w == marker));
    }

    let target = vault();
    let summary = target
        .restore_snapshot(&mut bytes.as_slice(), PASS, &|| false)
        .unwrap();
    assert_eq!(summary.count("recipes"), 2);
    assert_eq!(snapshot_fingerprint(&target), snapshot_fingerprint(&v));
    assert_eq!(projection_dump(&target), projection_dump(&v));
    assert_eq!(target.owner().unwrap(), v.owner().unwrap());
    assert_eq!(target.sync_opt_in().unwrap(), Some(false));
    assert_eq!(target.hlc().unwrap(), v.hlc().unwrap());
    // The restored library keeps working: the conflict, and a recipe restore
    // that tells the cascade-removed photo from the manually removed one.
    assert!(target.recipe(adobo).unwrap().unwrap().in_conflict);
    let back = target.restore_recipe_with_photos(soup).unwrap();
    assert_eq!((back.photos_restored, back.photos_missing), (1, 0));
    assert_eq!(
        target
            .photos_for_recipe(soup)
            .unwrap()
            .iter()
            .filter(|p| !p.deleted)
            .count(),
        1
    );
    // Writes after a restore move the clock forward.
    target.add_note(adobo, "after").unwrap();
}

#[test]
fn tampered_truncated_or_extended_snapshots_fail_and_write_nothing() {
    let (v, _, _) = library_with_history();
    let mut out = Vec::new();
    let params = SnapshotParams {
        header: SnapshotHeader {
            m_kib: KDF_PROFILE.0,
            t: KDF_PROFILE.1,
            p: KDF_PROFILE.2,
            salt: [7; 16],
            stream_nonce: [9; 16],
            chunk_size: 1 << 16,
        },
        created: "2026-12-05T00:00:00Z".into(),
    };
    v.write_snapshot_with(&mut out, PASS, "test", &params, &|| false)
        .unwrap();
    let good = out;
    // Frame boundaries (offset of each chunk's length prefix).
    let mut frames = Vec::new();
    let mut pos = HEADER_LEN;
    while pos < good.len() {
        frames.push(pos);
        let len = u32::from_le_bytes(good[pos..pos + 4].try_into().unwrap()) as usize;
        pos += 4 + len;
    }
    assert_eq!(pos, good.len());
    assert!(frames.len() >= 3, "several chunks");

    let target = vault();
    let fails = |bytes: &[u8], pass: &str| {
        let r = target.restore_snapshot(&mut &bytes[..], pass, &|| false);
        assert!(r.is_err(), "must fail closed");
        assert_eq!(
            snapshot_fingerprint(&target),
            snapshot_fingerprint(&vault())
        );
    };
    fails(&good, "the wrong passphrase!");
    for i in [24usize, 41, 57, HEADER_LEN + 10, good.len() - 1] {
        let mut b = good.clone();
        b[i] ^= 1;
        fails(&b, PASS);
    }
    for &f in &frames[1..] {
        fails(&good[..f], PASS);
    }
    fails(&good[..good.len() - 3], PASS);
    let mut extended = good.clone();
    extended.extend_from_slice(&good[frames[1]..frames[2]]);
    fails(&extended, PASS);
    let mut trailing = good.clone();
    trailing.push(0);
    fails(&trailing, PASS);
    // Swap two chunks.
    let (a, b, c) = (frames[0], frames[1], frames[2]);
    let mut swapped = good[..a].to_vec();
    swapped.extend_from_slice(&good[b..c]);
    swapped.extend_from_slice(&good[a..b]);
    swapped.extend_from_slice(&good[c..]);
    fails(&swapped, PASS);

    // The untouched file still restores, with an NFC-equivalent passphrase.
    let composed = "caf\u{e9} au lait pass";
    let decomposed = "cafe\u{301} au lait pass";
    let mut out = Vec::new();
    v.write_snapshot(&mut out, composed, "test", &|| false)
        .unwrap();
    target
        .restore_snapshot(&mut out.as_slice(), decomposed, &|| false)
        .unwrap();
}

#[test]
fn an_authenticated_but_inconsistent_snapshot_is_refused() {
    use super::snapshot::{RECORD_KINDS, test_manifest, write_raw_snapshot};
    let (manifest, row, _asset, end) = RECORD_KINDS;
    let header = SnapshotHeader {
        m_kib: KDF_PROFILE.0,
        t: KDF_PROFILE.1,
        p: KDF_PROFILE.2,
        salt: [1; 16],
        stream_nonce: [2; 16],
        chunk_size: 1 << 16,
    };
    let note = serde_json::json!([
        "notes",
        [
            Uuid::now_v7().to_string(),
            "personal",
            Uuid::now_v7().to_string(),
            Uuid::now_v7().to_string(),
            "orphan",
            0,
            "2026-12-01T00:00:00Z",
            "2026-12-01T00:00:00Z"
        ]
    ]);
    let mut rows = serde_json::Map::new();
    for t in test_manifest(None)["tables"].as_object().unwrap().keys() {
        rows.insert(t.clone(), serde_json::json!(u64::from(t == "notes")));
    }
    let records = vec![
        (manifest, serde_json::to_vec(&test_manifest(None)).unwrap()),
        (row, serde_json::to_vec(&note).unwrap()),
        (
            end,
            serde_json::to_vec(&serde_json::json!({"rows": rows, "assets": 0, "asset_bytes": 0}))
                .unwrap(),
        ),
    ];
    let mut out = Vec::new();
    write_raw_snapshot(&mut out, PASS, &header, &records).unwrap();
    let target = vault();
    assert!(
        target
            .restore_snapshot(&mut out.as_slice(), PASS, &|| false)
            .is_err()
    );
    assert!(!target.is_populated().unwrap());
}

#[test]
fn a_snapshot_whose_clocks_disagree_is_refused() {
    for tamper in [
        // A revision that would outrank later edits.
        "UPDATE recipe_revisions SET hlc_w = hlc_w + 1000000",
        // A draft whose clock isn't its row's.
        "UPDATE ops SET hlc_c = hlc_c + 1 WHERE op = 'put'",
        "UPDATE recipe_deletes SET hlc_c = hlc_c + 1",
    ] {
        let (v, _, _) = library_with_history();
        v.conn().execute(tamper, []).unwrap();
        let bytes = snapshot_of(&v);
        let target = vault();
        assert!(
            target
                .restore_snapshot(&mut bytes.as_slice(), PASS, &|| false)
                .is_err(),
            "{tamper}"
        );
        assert!(!target.is_populated().unwrap(), "{tamper}");
    }
}

#[test]
fn only_a_new_empty_library_takes_a_restore() {
    let (v, _, _) = library_with_history();
    let bytes = snapshot_of(&v);
    let used = vault();
    used.create_recipe("x\n", None).unwrap();
    assert!(
        used.restore_snapshot(&mut bytes.as_slice(), PASS, &|| false)
            .is_err()
    );
    let mut short = Vec::new();
    assert!(
        v.write_snapshot(&mut short, "too short", "test", &|| false)
            .is_err()
    );
    // An untouched library has no owner and still round-trips.
    let empty = vault();
    let mut out = Vec::new();
    empty
        .write_snapshot(&mut out, PASS, "test", &|| false)
        .unwrap();
    let target = vault();
    target
        .restore_snapshot(&mut out.as_slice(), PASS, &|| false)
        .unwrap();
    assert_eq!(target.owner().unwrap(), None);
}

#[test]
fn the_reference_snapshot_of_an_empty_library_restores() {
    let v: Value = serde_json::from_str(include_str!(
        "../../../../test-vectors/snapshot-v1/vectors.json"
    ))
    .unwrap();
    let case = v["streams"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "empty-library")
        .unwrap();
    let hex = |s: &str| -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    };
    let header = SnapshotHeader {
        m_kib: KDF_PROFILE.0,
        t: KDF_PROFILE.1,
        p: KDF_PROFILE.2,
        salt: hex(case["salt"].as_str().unwrap()).try_into().unwrap(),
        stream_nonce: hex(case["stream_nonce"].as_str().unwrap())
            .try_into()
            .unwrap(),
        chunk_size: case["chunk_size"].as_u64().unwrap() as u32,
    };
    let pass = case["passphrase"].as_str().unwrap();
    let key = payload_key(&normalize_passphrase(pass).unwrap(), &header).unwrap();
    let mut w = ChunkWriter::new(Vec::new(), &header, &key).unwrap();
    w.write_all(&hex(case["payload"].as_str().unwrap()))
        .unwrap();
    let file = w.finish().unwrap();
    let target = vault();
    let summary = target
        .restore_snapshot(&mut file.as_slice(), pass, &|| false)
        .unwrap();
    assert_eq!(summary.count("recipes"), 0);
    assert_eq!(summary.created, "2026-12-05T00:00:00Z");
}

// ── Open export (#184) ───────────────────────────────────────────

fn heads_and_texts(v: &Vault, id: Uuid) -> (Uuid, Vec<(Uuid, String)>) {
    let view = v.recipe(id).unwrap().unwrap();
    let texts = view
        .heads
        .iter()
        .map(|h| (*h, v.revision_text(id, *h).unwrap().unwrap()))
        .collect();
    (view.displayed_rev, texts)
}

fn table_rows(v: &Vault, sql: &str) -> Vec<String> {
    let mut stmt = v.conn().prepare(sql).unwrap();
    let n = stmt.column_count();
    stmt.query_map([], |r| {
        Ok((0..n)
            .map(|i| format!("{:?}", r.get::<_, SqlValue>(i).unwrap()))
            .collect::<Vec<_>>()
            .join("|"))
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

#[test]
fn an_open_export_imports_into_a_clean_vault_exactly() {
    let (v, adobo, soup) = library_with_history();
    let bom = v
        .create_recipe(
            "\u{feff}title: BOM\r\nCRLF lines\r\nno final newline",
            Some("bom-crlf"),
        )
        .unwrap();
    let photo = v.attach_photo(adobo, &[0xFF, 0xD8, 0xFF, 1, 2, 3]).unwrap();
    // A photo whose image isn't on this device (a download pending).
    let pending = v
        .attach_photo(bom, &[0x89, b'P', b'N', b'G', 9, 9])
        .unwrap();
    v.conn()
        .execute(
            "DELETE FROM photo_asset_bytes WHERE asset = (SELECT asset FROM photos WHERE id = ?1)",
            [uuid_text(pending)],
        )
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let report = v.write_open_export(dir.path(), &|| false).unwrap();
    assert_eq!(report.recipes, 2);
    assert_eq!((report.photos, report.photos_missing), (1, 1));
    assert_eq!(report.conflict_files, 1);
    assert!(
        report
            .folder
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("fond-export-")
    );
    assert!(!dir.path().read_dir().unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".incomplete")
    }));
    let displayed =
        std::fs::read(report.folder.join(format!("recipes/bom-crlf-{bom}.cook"))).unwrap();
    assert_eq!(
        displayed,
        "\u{feff}title: BOM\r\nCRLF lines\r\nno final newline".as_bytes()
    );

    let target = vault();
    let imported = target
        .import_open_export(&mut DirFiles(report.folder.clone()), &|| false)
        .unwrap();
    assert_eq!(imported.recipes, 2);
    assert_eq!(imported.changed_files, 0);
    // Bytes, IDs, and every head (in the same display order).
    for id in [adobo, bom] {
        assert_eq!(heads_and_texts(&target, id), heads_and_texts(&v, id));
        assert_eq!(
            target.recipe(id).unwrap().unwrap().in_conflict,
            v.recipe(id).unwrap().unwrap().in_conflict
        );
    }
    assert!(target.recipe(adobo).unwrap().unwrap().in_conflict);
    assert_eq!(target.owner().unwrap(), v.owner().unwrap());
    // Photo links and bytes.
    let p = target.photo(photo).unwrap().unwrap();
    assert_eq!(p.recipe, adobo);
    assert_eq!(
        target.photo_bytes(photo).unwrap().unwrap(),
        [0xFF, 0xD8, 0xFF, 1, 2, 3]
    );
    // Journal and provenance rows (IDs, fields, timestamps).
    for sql in [
        "SELECT id, owner, recipe, body, created_at, updated_at FROM notes WHERE deleted = 0 ORDER BY id",
        "SELECT id, owner, recipe, score FROM ratings WHERE deleted = 0 ORDER BY id",
        "SELECT id, owner, recipe, started, finished, notes, created_at FROM cook_logs WHERE deleted = 0 ORDER BY id",
        "SELECT id, name FROM users ORDER BY id",
    ] {
        assert_eq!(table_rows(&target, sql), table_rows(&v, sql), "{sql}");
    }
    // The hidden soup is a stub: the live grocery item still points at it,
    // and its tombstoned list came along.
    assert!(target.recipe(soup).unwrap().is_none());
    assert_eq!(
        table_rows(
            &target,
            "SELECT id, list, name, recipe FROM grocery_items ORDER BY id"
        ),
        table_rows(
            &v,
            "SELECT id, list, name, recipe FROM grocery_items ORDER BY id"
        )
    );
    assert_eq!(
        table_rows(&target, "SELECT id, deleted FROM grocery_lists ORDER BY id"),
        table_rows(&v, "SELECT id, deleted FROM grocery_lists ORDER BY id")
    );
    assert_eq!(target.sync_opt_in().unwrap(), Some(false));
    // The pending photo keeps its ID, link, and image length, still pending.
    assert_eq!(imported.photos_missing, 1);
    assert_eq!(target.photo(pending).unwrap().unwrap().recipe, bom);
    assert_eq!(target.photo_bytes(pending).unwrap(), None);
    let asset_of = |v: &Vault| {
        table_rows(
            v,
            &format!(
                "SELECT a.len, a.plain_hash FROM photos p JOIN photo_assets a ON a.id = p.asset WHERE p.id = '{}'",
                uuid_text(pending)
            ),
        )
    };
    assert_eq!(asset_of(&target), asset_of(&v));
    // A tombstoned parent was created live, then deleted (ADR-025).
    let list = table_rows(&target, "SELECT id FROM grocery_lists WHERE deleted = 1");
    assert_eq!(list.len(), 1);
    let list_id = list[0]
        .trim_start_matches("Text(\"")
        .trim_end_matches("\")");
    let deleted = table_rows(
        &target,
        &format!(
            "SELECT json_extract(CAST(draft AS TEXT), '$.set.deleted') FROM ops \
             WHERE eid = '{list_id}' ORDER BY hlc_w, hlc_c"
        ),
    );
    assert_eq!(deleted, ["Integer(0)", "Integer(1)"]);

    // The imported library backs up and restores, stub links and pending
    // photo included.
    let mut snap = Vec::new();
    target
        .write_snapshot(&mut snap, PASS, "test", &|| false)
        .unwrap();
    let again = vault();
    again
        .restore_snapshot(&mut snap.as_slice(), PASS, &|| false)
        .unwrap();
    assert_eq!(snapshot_fingerprint(&again), snapshot_fingerprint(&target));

    // Only a clean vault takes an import.
    assert!(
        target
            .import_open_export(&mut DirFiles(report.folder.clone()), &|| false)
            .is_err()
    );
}

#[test]
fn an_export_with_only_its_owner_brings_the_owner_back() {
    let v = vault();
    let id = v.create_recipe("Toast.\n", Some("toast")).unwrap();
    v.delete_recipe(id).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let report = v.write_open_export(dir.path(), &|| false).unwrap();
    assert_eq!(report.recipes, 0);
    let target = vault();
    target
        .import_open_export(&mut DirFiles(report.folder), &|| false)
        .unwrap();
    assert!(v.owner().unwrap().is_some());
    assert_eq!(target.owner().unwrap(), v.owner().unwrap());
    let users = "SELECT id, name, created_at, updated_at FROM users ORDER BY id";
    assert_eq!(table_rows(&target, users), table_rows(&v, users));
}

#[test]
fn an_edited_export_file_comes_back_as_a_new_version_and_a_changed_overlay_is_refused() {
    let v = vault();
    let id = v.create_recipe("Toast @bread{}.\n", Some("toast")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let report = v.write_open_export(dir.path(), &|| false).unwrap();
    let file = report.folder.join(format!("recipes/toast-{id}.cook"));
    std::fs::write(&file, "Toast @bread{2%slices}.\n").unwrap();
    let target = vault();
    let imported = target
        .import_open_export(&mut DirFiles(report.folder.clone()), &|| false)
        .unwrap();
    assert_eq!(imported.changed_files, 1);
    let view = target.recipe(id).unwrap().unwrap();
    assert_ne!(
        view.displayed_rev,
        v.recipe(id).unwrap().unwrap().displayed_rev
    );
    assert_eq!(view.text, "Toast @bread{2%slices}.\n");

    let overlay = report.folder.join("overlay.json");
    let mut bytes = std::fs::read(&overlay).unwrap();
    bytes.push(b'\n');
    std::fs::write(&overlay, bytes).unwrap();
    assert!(
        vault()
            .import_open_export(&mut DirFiles(report.folder), &|| false)
            .is_err()
    );
}

// ── Sync enrollment state (#186) ─────────────────────────────────────

#[test]
fn enrollment_state_is_device_local_and_never_leaves_in_a_backup_or_export() {
    let (v, _, _) = library_with_history();
    let secret = "{\"create\":{\"payload\":\"5ec2e75ec2e75ec2e7\"},\"v\":1}";
    let changes = v.outbox().unwrap().len();
    v.commit_sync_enrollment(Some(secret), Some(true)).unwrap();
    assert_eq!(
        v.sync_enrollment().unwrap().as_deref().map(String::as_str),
        Some(secret)
    );
    assert_eq!(v.sync_opt_in().unwrap(), Some(true));
    assert_eq!(v.outbox().unwrap().len(), changes, "not an op");

    // A backup restored on another device carries no enrollment and sync is off.
    let restored = vault();
    restored
        .restore_snapshot(&mut snapshot_of(&v).as_slice(), PASS, &|| false)
        .unwrap();
    assert_eq!(restored.sync_enrollment().unwrap(), None);
    assert_eq!(restored.sync_opt_in().unwrap(), Some(false));

    // Nor does an open export, in any file.
    let dir = tempfile::tempdir().unwrap();
    let report = v.write_open_export(dir.path(), &|| false).unwrap();
    for entry in walk(&report.folder) {
        let bytes = std::fs::read(&entry).unwrap();
        assert!(
            !bytes.windows(18).any(|w| w == b"5ec2e75ec2e75ec2e7"),
            "{entry:?}"
        );
    }
    let imported = vault();
    imported
        .import_open_export(&mut DirFiles(report.folder), &|| false)
        .unwrap();
    assert_eq!(imported.sync_enrollment().unwrap(), None);

    // Clearing it removes the key; the choice can change in the same commit.
    v.commit_sync_enrollment(None, Some(false)).unwrap();
    assert_eq!(v.sync_enrollment().unwrap(), None);
    assert_eq!(v.sync_opt_in().unwrap(), Some(false));
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

/// #189 (FR-011, SC-005): pantry items written through the typed API come back
/// from a snapshot exactly, deleted ones included, and from an open export
/// live ones only, with the same IDs and fields.
#[test]
fn pantry_items_round_trip_through_snapshots_and_open_exports() {
    let v = vault();
    let eggs = v.pantry_add("Eggs").unwrap().id;
    let edit = PantryEdit {
        qty: TextEdit::Set("6".into()),
        unit: TextEdit::Set("pcs".into()),
        par: TextEdit::Set("12".into()),
        expiry: TextEdit::Set("2026-12-24".into()),
        ..PantryEdit::default()
    };
    v.pantry_edit(eggs, &edit).unwrap();
    let milk = v.pantry_add("Milk").unwrap().id;
    v.pantry_set_present(milk, false).unwrap();
    let salt = v.pantry_add("Salt").unwrap().id;
    v.pantry_rename(salt, "Sea salt").unwrap();
    let flour = v.pantry_add("Flour").unwrap().id;
    v.pantry_delete(flour).unwrap();
    let all = v.pantry_items(true).unwrap();
    assert_eq!(all.iter().filter(|r| r.deleted).count(), 2);

    let target = vault();
    target
        .restore_snapshot(&mut snapshot_of(&v).as_slice(), PASS, &|| false)
        .unwrap();
    assert_eq!(target.pantry_items(true).unwrap(), all);

    let dir = tempfile::tempdir().unwrap();
    let report = v.write_open_export(dir.path(), &|| false).unwrap();
    let imported = vault();
    imported
        .import_open_export(&mut DirFiles(report.folder.clone()), &|| false)
        .unwrap();
    let without_time = |rows: Vec<PantryRow>| -> Vec<PantryRow> {
        rows.into_iter()
            .map(|r| PantryRow {
                updated: String::new(),
                ..r
            })
            .collect()
    };
    assert_eq!(
        without_time(imported.pantry_items(true).unwrap()),
        without_time(v.pantry_items(false).unwrap()),
        "an open export carries live items only"
    );
}

#[test]
fn grocery_items_round_trip_through_snapshots_and_open_exports() {
    let v = vault();
    let text = "---\ntitle: Adobo\n---\nMix @soy sauce{1/2%cup}.\n";
    let adobo = v.create_recipe(text, None).unwrap();
    let new = |name: &str, qty: &str| GroceryNew {
        name: name.into(),
        qty: Some(qty.into()),
        unit: None,
    };
    let milk = v.grocery_add(&new("Milk", "2")).unwrap();
    let tea = v.grocery_add(&new("Tea", "")).unwrap();
    v.grocery_add_from_recipe(adobo, &[new("soy sauce", "1/2")])
        .unwrap();
    v.grocery_set_checked(&[milk], true).unwrap();
    v.grocery_delete(&[tea]).unwrap();
    let live = v.grocery_items().unwrap();
    assert_eq!(live.items.len(), 2);

    let restored = vault();
    restored
        .restore_snapshot(&mut snapshot_of(&v).as_slice(), PASS, &|| false)
        .unwrap();
    assert_eq!(restored.grocery_items().unwrap(), live);
    // Snapshots keep deleted items too.
    assert_eq!(restored.grocery_restore(&[tea]).unwrap(), 1);

    let dir = tempfile::tempdir().unwrap();
    let report = v.write_open_export(dir.path(), &|| false).unwrap();
    let imported = vault();
    imported
        .import_open_export(&mut DirFiles(report.folder.clone()), &|| false)
        .unwrap();
    let without_time = |view: GroceryView| -> Vec<GroceryRow> {
        view.items
            .into_iter()
            .map(|r| GroceryRow {
                updated: String::new(),
                ..r
            })
            .collect()
    };
    assert_eq!(
        without_time(imported.grocery_items().unwrap()),
        without_time(live)
    );
    assert_eq!(
        imported.grocery_restore(&[tea]).unwrap(),
        0,
        "an open export carries live items only"
    );
}

#[test]
fn meal_plans_round_trip_through_snapshots_and_open_exports() {
    use fond_core::plan::{Meal, parse_date};
    let v = vault();
    let day = |text: &str| parse_date(text).unwrap();
    let (from, to) = (day("2027-01-03"), day("2027-01-09"));
    let recipe = |title: &str| {
        let text = format!("---\ntitle: {title}\n---\nSimmer @chicken{{1%kg}}.\n");
        v.create_recipe(&text, None).unwrap()
    };
    let (adobo, stew) = (recipe("Adobo"), recipe("Stew"));
    v.plan_add(adobo, day("2027-01-05"), Meal::Dinner).unwrap();
    let hidden = v.plan_add(stew, day("2027-01-06"), Meal::Lunch).unwrap();
    let removed = v.plan_add(adobo, day("2027-01-07"), Meal::Snack).unwrap();
    v.plan_remove(&[removed]).unwrap();
    v.delete_recipe(stew).unwrap();
    let live = v.plan_entries(from, to).unwrap();
    assert_eq!((live.entries.len(), live.hidden), (1, 1));

    let restored = vault();
    restored
        .restore_snapshot(&mut snapshot_of(&v).as_slice(), PASS, &|| false)
        .unwrap();
    assert_eq!(restored.plan_entries(from, to).unwrap(), live);
    // Snapshots keep removed entries, and those of deleted recipes.
    assert_eq!(restored.plan_restore(&[removed]).unwrap(), 1);
    restored.restore_recipe(stew).unwrap();
    let ids: Vec<Uuid> = restored
        .plan_entries(from, to)
        .unwrap()
        .entries
        .iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(ids[1..], [hidden, removed]);

    let dir = tempfile::tempdir().unwrap();
    let report = v.write_open_export(dir.path(), &|| false).unwrap();
    let imported = vault();
    imported
        .import_open_export(&mut DirFiles(report.folder.clone()), &|| false)
        .unwrap();
    assert_eq!(imported.plan_entries(from, to).unwrap(), live);
    assert_eq!(
        imported.plan_restore(&[removed]).unwrap(),
        0,
        "an open export carries live entries only"
    );
}

// ---------------------------------------------------------------------------
// Paprika import (spec 007, FR-012, FR-018, SC-007)
// ---------------------------------------------------------------------------

/// Imported recipes come back from a snapshot and from an open export with
/// the same bytes, IDs, photos, rating, note, and source; review drafts are
/// in neither.
#[test]
fn imported_recipes_round_trip_through_snapshots_and_open_exports_without_drafts() {
    let v = vault();
    let key = SourceKey::paprika("9F3C2A1E-5B7D-4C8E-A1F2-3D4E5F6A7B8C").unwrap();
    let text = "---\ntitle: Chicken Adobo\n---\n\nSimmer @chicken{1%kg}.\r\nNo final newline";
    let photos: [&[u8]; 2] = [&[0xFF, 0xD8, 0xFF, 1], &[0x89, b'P', b'N', b'G']];
    let import = NewImport {
        source: key.clone(),
        title: "Chicken Adobo",
        slug: "chicken-adobo",
        text,
        photos: photos.to_vec(),
        rating: Some(5),
        note: Some("Double the garlic.\n"),
        label: None,
    };
    let ImportWrite::Created { recipe, .. } = v.import_with_extras(&import, false).unwrap() else {
        panic!("created");
    };
    let drafted = SourceKey::paprika("DRAFT-UID-5d1e").unwrap();
    let draft = NewImport {
        source: drafted.clone(),
        title: "Draft stew",
        slug: "draft-stew",
        text: "DRAFT-TEXT-5d1e\n",
        photos: vec![b"DRAFT-PHOTO-5d1e"],
        rating: None,
        note: Some("DRAFT-NOTE-5d1e"),
        label: None,
    };
    let warnings = ["DRAFT-WARNING-5d1e".to_string()];
    assert!(matches!(
        v.add_import_draft(&draft, &warnings, false).unwrap(),
        DraftWrite::Added { .. }
    ));

    let same = |target: &Vault| {
        assert_eq!(heads_and_texts(target, recipe), heads_and_texts(&v, recipe));
        assert_eq!(target.recipe(recipe).unwrap().unwrap().text, text);
        let bytes = |x: &Vault| -> Vec<(Uuid, u16, Vec<u8>)> {
            x.photos_for_recipe(recipe)
                .unwrap()
                .iter()
                .map(|p| (p.id, p.pos, x.photo_bytes(p.id).unwrap().unwrap()))
                .collect()
        };
        assert_eq!(bytes(target), bytes(&v));
        assert_eq!(
            target.recipe_journal(recipe).unwrap(),
            v.recipe_journal(recipe).unwrap()
        );
        let source = target.find_source(&key).unwrap().unwrap();
        assert_eq!(source, v.find_source(&key).unwrap().unwrap());
        assert_eq!(target.import_draft_count().unwrap(), 0, "no drafts");
        assert_eq!(
            target
                .classify_imports(&[ImportProbe {
                    source: drafted.clone(),
                    slug: "draft-stew".into(),
                    text_json_len: 20,
                }])
                .unwrap(),
            [ImportStatus::New]
        );
    };

    let snap = snapshot_of(&v);
    for marker in [&b"DRAFT-"[..], b"Chicken Adobo", b"Double the garlic"] {
        assert!(!snap.windows(marker.len()).any(|w| w == marker));
    }
    let restored = vault();
    restored
        .restore_snapshot(&mut snap.as_slice(), PASS, &|| false)
        .unwrap();
    same(&restored);

    let dir = tempfile::tempdir().unwrap();
    let report = v.write_open_export(dir.path(), &|| false).unwrap();
    assert_eq!((report.recipes, report.photos), (1, 2));
    for entry in walk(&report.folder) {
        let bytes = std::fs::read(&entry).unwrap();
        assert!(!bytes.windows(6).any(|w| w == b"DRAFT-"), "{entry:?}");
    }
    let overlay: Value =
        serde_json::from_slice(&std::fs::read(report.folder.join("overlay.json")).unwrap())
            .unwrap();
    let sources = overlay["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0]["namespace"], "paprika");
    assert_eq!(sources[0]["key"], key.key());
    assert_eq!(sources[0]["recipe"], recipe.to_string());
    let imported = vault();
    imported
        .import_open_export(&mut DirFiles(report.folder.clone()), &|| false)
        .unwrap();
    same(&imported);
    // Still imported there: importing the same recipe again writes nothing.
    assert_eq!(
        imported.import_with_extras(&import, false).unwrap(),
        ImportWrite::Existing { recipe }
    );
}

// ---------------------------------------------------------------------------
// Projection refresh (#265, spec 006)
// ---------------------------------------------------------------------------

fn set_projection_key(v: &Vault, value: Option<&str>) {
    v.conn()
        .execute(
            "DELETE FROM vault_meta WHERE key = 'projection_version'",
            [],
        )
        .unwrap();
    if let Some(value) = value {
        v.conn()
            .execute(
                "INSERT INTO vault_meta (key, value) VALUES ('projection_version', ?1)",
                [value],
            )
            .unwrap();
    }
}

fn projection_key(v: &Vault) -> Option<String> {
    v.conn()
        .query_row(
            "SELECT value FROM vault_meta WHERE key = 'projection_version'",
            [],
            |r| r.get(0),
        )
        .optional()
        .unwrap()
}

/// [`authored_fingerprint`] without the device-local projection version.
fn authored_without_version(v: &Vault) -> String {
    let saved = projection_key(v);
    set_projection_key(v, None);
    let fingerprint = authored_fingerprint(v);
    set_projection_key(v, saved.as_deref());
    fingerprint
}

/// Run refresh steps to the end, returning the steps taken and the totals.
fn refresh_all(v: &Vault, budget: std::time::Duration) -> (usize, usize, usize) {
    let (mut steps, mut projected, mut errors) = (0, 0, 0);
    let mut after = None;
    loop {
        steps += 1;
        match v.refresh_step(after, budget).unwrap() {
            RefreshStep::Next {
                after: next,
                projected: p,
                parse_errors: e,
            } => {
                // Every step moves past at least one recipe (a deleted one
                // only loses its rows, projecting nothing).
                assert!(after.is_none_or(|a| next > a), "steps continue in ID order");
                projected += p;
                errors += e;
                after = Some(next);
            }
            RefreshStep::Done {
                projected: p,
                parse_errors: e,
            } => return (steps, projected + p, errors + e),
        }
        assert!(steps < 1000, "refresh didn't finish");
    }
}

#[test]
fn projection_status_follows_the_recorded_version() {
    let v = vault();
    assert_eq!(
        v.projection_status().unwrap(),
        ProjectionStatus::Current,
        "empty"
    );
    v.mark_projection_current().unwrap();
    assert_eq!(projection_key(&v).as_deref(), Some("1"));
    v.create_recipe("Toast @bread{2%slices}.\n", None).unwrap();
    assert_eq!(v.projection_status().unwrap(), ProjectionStatus::Current);

    for (value, status) in [
        (None, ProjectionStatus::Due),
        (Some("0"), ProjectionStatus::Due),
        (Some("1"), ProjectionStatus::Current),
        (Some("2"), ProjectionStatus::Newer),
        (Some("one"), ProjectionStatus::Due),
        (Some("1.5"), ProjectionStatus::Due),
        (Some(""), ProjectionStatus::Due),
    ] {
        set_projection_key(&v, value);
        assert_eq!(v.projection_status().unwrap(), status, "{value:?}");
    }

    // A malformed key on an empty library counts as never recorded: current.
    let empty = vault();
    set_projection_key(&empty, Some("x"));
    assert_eq!(
        empty.projection_status().unwrap(),
        ProjectionStatus::Current
    );
    assert_eq!(PROJECTION_VERSION, 1);
}

#[test]
fn a_stepped_refresh_equals_a_full_rebuild_and_writes_nothing_authored() {
    let v = vault();
    populate(&v);
    for i in 0..40 {
        v.create_recipe(
            &format!(
                "---\ntitle: Dish {i}\ntags: [t{}]\n---\nCook @rice{{{i}%g}}.\n",
                i % 3
            ),
            Some("dish"),
        )
        .unwrap();
    }
    v.create_recipe("Add @{} now.\n", Some("broken")).unwrap();
    let expected = {
        v.rebuild_projections(&|| false).unwrap();
        projection_dump(&v)
    };

    // Make the stored projection stale, as an older build's would be.
    v.conn()
        .execute_batch(
            "UPDATE proj_recipes SET title = 'stale', slug = 'stale'; \
             DELETE FROM proj_tags; DELETE FROM proj_fts;",
        )
        .unwrap();
    set_projection_key(&v, None);
    assert_eq!(v.projection_status().unwrap(), ProjectionStatus::Due);
    let before = authored_without_version(&v);
    let outbox = v.outbox().unwrap().len();
    let drafts_before = drafts(&v).len();

    let (steps, projected, errors) = refresh_all(&v, std::time::Duration::ZERO);
    assert_eq!(errors, 1, "the unparseable recipe");
    let recipes = v.count_recipes().unwrap() as usize;
    assert_eq!(projected, recipes, "every live recipe");
    assert_eq!(
        steps as i64,
        count(&v, "recipes"),
        "a zero budget takes one recipe per step, deleted ones included"
    );
    assert_eq!(projection_dump(&v), expected);
    assert_eq!(authored_without_version(&v), before);
    assert_eq!(v.outbox().unwrap().len(), outbox, "no outbox change");
    assert_eq!(drafts(&v).len(), drafts_before, "no op written");
    assert_eq!(projection_key(&v).as_deref(), Some("1"));
    assert_eq!(v.projection_status().unwrap(), ProjectionStatus::Current);
    // The unparseable recipe kept its raw row; the deleted one has none.
    assert!(
        v.list_recipes(None)
            .unwrap()
            .iter()
            .any(|r| r.slug == "broken")
    );
    assert!(
        !v.list_recipes(None)
            .unwrap()
            .iter()
            .any(|r| r.slug == "gone")
    );

    // One generous step does it all.
    set_projection_key(&v, None);
    let (steps, projected, _) = refresh_all(&v, std::time::Duration::from_secs(60));
    assert_eq!((steps, projected), (1, recipes));
    assert_eq!(projection_dump(&v), expected);
}

#[test]
fn a_refresh_interrupted_between_steps_leaves_whole_recipes() {
    let v = vault();
    let ids: Vec<Uuid> = (0..6)
        .map(|i| {
            v.create_recipe(&format!("---\ntitle: R{i}\n---\nStir @salt.\n"), None)
                .unwrap()
        })
        .collect();
    let expected = projection_dump(&v);
    v.conn()
        .execute_batch("UPDATE proj_recipes SET title = 'stale'; DELETE FROM proj_fts;")
        .unwrap();
    set_projection_key(&v, None);

    // Two steps, then the app relocks: the key isn't written yet.
    let RefreshStep::Next { after, .. } = v.refresh_step(None, std::time::Duration::ZERO).unwrap()
    else {
        panic!()
    };
    let RefreshStep::Next { after, .. } = v
        .refresh_step(Some(after), std::time::Duration::ZERO)
        .unwrap()
    else {
        panic!()
    };
    let mut sorted = ids.clone();
    sorted.sort();
    assert_eq!(after, sorted[1]);
    assert_eq!(projection_key(&v), None);
    assert_eq!(v.projection_status().unwrap(), ProjectionStatus::Due);
    let titles: Vec<String> = v
        .list_recipes(None)
        .unwrap()
        .into_iter()
        .map(|r| r.title)
        .collect();
    assert_eq!(titles.iter().filter(|t| *t != "stale").count(), 2);
    assert_eq!(
        v.search("salt", None).unwrap().len(),
        2,
        "refreshed ones are whole"
    );

    // The next unlock starts over and finishes.
    refresh_all(&v, std::time::Duration::ZERO);
    assert_eq!(projection_dump(&v), expected);
    assert_eq!(v.projection_status().unwrap(), ProjectionStatus::Current);
}

#[test]
fn an_empty_library_needs_no_refresh_step() {
    let v = vault();
    assert_eq!(v.projection_status().unwrap(), ProjectionStatus::Current);
    // A step on an empty library still finishes cleanly.
    assert_eq!(
        v.refresh_step(None, std::time::Duration::ZERO).unwrap(),
        RefreshStep::Done {
            projected: 0,
            parse_errors: 0
        }
    );
}

#[test]
fn restore_and_import_leave_the_projection_current() {
    let v = vault();
    populate(&v);
    set_projection_key(&v, None);

    let restored = vault();
    restored
        .restore_snapshot(&mut snapshot_of(&v).as_slice(), PASS, &|| false)
        .unwrap();
    assert_eq!(projection_key(&restored).as_deref(), Some("1"));
    assert_eq!(
        restored.projection_status().unwrap(),
        ProjectionStatus::Current
    );

    let dir = tempfile::tempdir().unwrap();
    let report = v.write_open_export(dir.path(), &|| false).unwrap();
    let imported = vault();
    imported
        .import_open_export(&mut DirFiles(report.folder), &|| false)
        .unwrap();
    assert!(imported.count_recipes().unwrap() > 0);
    assert_eq!(projection_key(&imported).as_deref(), Some("1"));
    assert_eq!(
        imported.projection_status().unwrap(),
        ProjectionStatus::Current
    );
}
