//! The sync outbox and inbox (#187): the seed, sealing, upload order, retries,
//! the purge guard, and the inbox, through a modelled CloudKit zone.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use fond_sync::RootKey;
use fond_sync::batch::{
    self, BatchBody, HeadBody, ReceiveOutcome, Record, ReplaceOutcome, SaveOutcome,
};
use fond_sync::enrollment::{Phase, Progress, Work};
use fond_sync::envelope::{self, AssetRef, Expect, Kind, Stage};
use serde_json::{Value, json};
use uuid::Uuid;

use super::*;

const MARKER: &str = "FOND-SYNC-MARKER-7c2a";
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

fn vault_at(ms: u64) -> (Vault, Arc<AtomicU64>) {
    let mut v = Vault::open_in_memory_for_tests();
    let now = Arc::new(AtomicU64::new(ms));
    let cell = Arc::clone(&now);
    v.set_clock(Arc::new(move || cell.load(Ordering::SeqCst)));
    (v, now)
}

fn t(s: &str) -> FieldValue {
    FieldValue::Text(s.into())
}

fn image(tag: u8, len: usize) -> Vec<u8> {
    let mut b: Vec<u8> = (0..len).map(|i| (i as u8).wrapping_mul(31) ^ tag).collect();
    b[..MARKER.len()].copy_from_slice(MARKER.as_bytes());
    b
}

/// CloudKit's zone, modelled: create-only `E`/`A`, conditional `D`.
#[derive(Default)]
struct Zone {
    records: HashMap<String, (Kind, Vec<u8>)>,
    /// Every save action, in order.
    saves: Vec<Vec<Record>>,
}

impl Zone {
    fn save(&mut self, records: &[Record]) -> Vec<SaveOutcome> {
        self.saves.push(records.to_vec());
        records
            .iter()
            .map(|r| match self.records.get(&r.name) {
                Some((_, b)) => SaveOutcome::Exists(b.clone()),
                None => {
                    self.records
                        .insert(r.name.clone(), (r.kind, r.bytes.clone()));
                    SaveOutcome::Saved
                }
            })
            .collect()
    }

    fn replace(&mut self, record: &Record, current: &Option<Vec<u8>>) -> ReplaceOutcome {
        let held = self.records.get(&record.name).map(|(_, b)| b.clone());
        if held != *current {
            return ReplaceOutcome::Conflict(held);
        }
        self.records
            .insert(record.name.clone(), (record.kind, record.bytes.clone()));
        ReplaceOutcome::Replaced
    }

    fn of(&self, kind: Kind) -> Vec<(String, Vec<u8>)> {
        let mut out: Vec<_> = self
            .records
            .iter()
            .filter(|(_, (k, _))| *k == kind)
            .map(|(n, (_, b))| (n.clone(), b.clone()))
            .collect();
        out.sort();
        out
    }
}

/// Run one session to its end. Returns the final work (`Done` or `Diverged`).
fn session(v: &Vault, key: &RootKey, stream: Uuid, phase: Phase, zone: &mut Zone) -> Work {
    let mut mark = None;
    for _ in 0..1000 {
        let work = v.sync_next_upload(key, stream, phase, &mut mark).unwrap();
        let progress = match &work {
            Work::Save(records) => {
                let outcomes = zone.save(records);
                v.sync_record_saves(stream, records, &outcomes).unwrap()
            }
            Work::Head { record, current } => {
                let outcome = zone.replace(record, current);
                v.sync_record_head(key, stream, &record.bytes, &outcome)
                    .unwrap()
            }
            Work::Done { .. } | Work::Diverged => return work,
        };
        if progress != Progress::Continue {
            panic!("session stopped: {progress:?}");
        }
    }
    panic!("session didn't end");
}

/// Seed `v` as a new library's genesis device.
fn seed(v: &Vault, key: &RootKey, stream: Uuid, zone: &mut Zone) -> Work {
    let work = session(v, key, stream, Phase::Seeding, zone);
    v.sync_finish_seed("{}", stream).unwrap();
    work
}

fn expect<'a>(key: &RootKey, keys: &'a fond_sync::DerivedKeys) -> Expect<'a> {
    Expect {
        library_id: key.library_id,
        generation: key.generation,
        keys,
        asset: None,
    }
}

/// Every batch in the zone for `stream`, opened and chain-checked from zero.
fn verified_batches(key: &RootKey, stream: Uuid, zone: &Zone) -> Vec<BatchBody> {
    let keys = key.derived();
    let by_name: HashMap<String, Vec<u8>> = zone.of(Kind::Batch).into_iter().collect();
    let mut out = Vec::new();
    let mut prev = batch::ZERO_LINK;
    for seq in 1.. {
        let name = batch::batch_name(&keys, stream, seq);
        let Some(record) = by_name.get(&name) else {
            break;
        };
        let opened = envelope::open(Kind::Batch, &name, record, &expect(key, &keys)).unwrap();
        let body = BatchBody::parse(opened.json.as_ref().unwrap()).unwrap();
        assert_eq!(body.prev, prev, "batch {seq} chains to its predecessor");
        assert_eq!(body.seq, seq);
        prev = batch::chain_link(stream, seq, &prev, &opened.body);
        out.push(body);
    }
    let of_stream = by_name
        .iter()
        .filter(|(name, record)| {
            envelope::open(Kind::Batch, name, record, &expect(key, &keys))
                .ok()
                .and_then(|o| BatchBody::parse(o.json.as_ref()?))
                .is_some_and(|b| b.stream == stream)
        })
        .count();
    assert_eq!(out.len(), of_stream, "no stray batches of this stream");
    out
}

fn eid(op: &Value) -> String {
    op["eid"].as_str().unwrap().to_string()
}

/// A library with every entity kind, tombstones, a conflict, and photos.
struct Library {
    recipe: Uuid,
    deleted_recipe: Uuid,
    cascaded: Uuid,
    removed: Uuid,
}

fn populate(v: &Vault) -> Library {
    let recipe = v
        .create_recipe(
            &format!("Whisk @eggs{{2}} {MARKER}.\n"),
            Some("marker-slug"),
        )
        .unwrap();
    let base = v.recipe(recipe).unwrap().unwrap().displayed_rev;
    v.save_recipe_text(recipe, base, "v2-a\n").unwrap();
    v.save_recipe_text(recipe, base, "v2-b\n").unwrap();
    v.attach_photo(recipe, &image(1, 3000)).unwrap();
    let source = SourceKey::paprika("A1B2C3D4-E5F6-4711-8899-AABBCCDDEEFF").unwrap();
    v.import_recipe(&source, "Imported.\n", None, Some("Paprika"))
        .unwrap();
    v.add_note(recipe, &format!("note {MARKER}")).unwrap();
    v.set_rating(recipe, Some(4)).unwrap();
    v.put(
        EntityKind::CookLog,
        None,
        &[
            ("recipe", t(&recipe.to_string())),
            ("started", t("2026-12-01T18:00:00Z")),
            ("finished", t("2026-12-01T18:45:00Z")),
        ],
        &[],
    )
    .unwrap();
    v.put(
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
    v.delete_entity(EntityKind::PantryItem, milk).unwrap();
    let list = v
        .put(EntityKind::GroceryList, None, &[("name", t("Sat"))], &[])
        .unwrap();
    v.put(
        EntityKind::GroceryItem,
        None,
        &[
            ("list", t(&list.to_string())),
            ("name", t("eggs")),
            ("checked", FieldValue::Bool(false)),
        ],
        &[],
    )
    .unwrap();
    let plan = v
        .put(EntityKind::MealPlan, None, &[("name", t("Week"))], &[])
        .unwrap();
    v.put(
        EntityKind::MealEntry,
        None,
        &[
            ("plan", t(&plan.to_string())),
            ("date", t("2026-12-08")),
            ("meal", t("dinner")),
            ("recipe", t(&recipe.to_string())),
        ],
        &[],
    )
    .unwrap();
    // A deleted recipe: one photo removed by hand first, one by the delete.
    let deleted_recipe = v.create_recipe("Gone.\n", Some("gone")).unwrap();
    let removed = v.attach_photo(deleted_recipe, &image(2, 2000)).unwrap();
    let cascaded = v.attach_photo(deleted_recipe, &image(3, 2500)).unwrap();
    v.remove_photo(removed).unwrap();
    v.delete_recipe(deleted_recipe).unwrap();
    Library {
        recipe,
        deleted_recipe,
        cascaded,
        removed,
    }
}

#[test]
fn the_seed_carries_every_entity_as_valid_chained_batches() {
    let (v, _) = vault_at(1_764_633_600_000);
    let lib = populate(&v);
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let mut zone = Zone::default();
    let Work::Done { seed: Some(seed) } = seed(&v, &key, stream, &mut zone) else {
        panic!("seeding didn't finish")
    };
    let batches = verified_batches(&key, stream, &zone);
    assert_eq!(seed.seq, batches.len() as u64);
    assert_eq!(seed.stream, stream);
    // The seed commitment is the chain's last link.
    let keys = key.derived();
    let mut prev = batch::ZERO_LINK;
    for b in &batches {
        prev = batch::chain_link(stream, b.seq, &prev, &b.encode().unwrap());
    }
    assert_eq!(seed.link, prev);
    // The head covers the seed.
    let (head_name, head) = zone.of(Kind::Head).pop().unwrap();
    assert_eq!(head_name, batch::head_name(&keys, stream));
    let opened = envelope::open(Kind::Head, &head_name, &head, &expect(&key, &keys)).unwrap();
    let head = HeadBody::parse(opened.json.as_ref().unwrap()).unwrap();
    assert_eq!((head.seq, head.link), (seed.seq, seed.link));

    let ops: Vec<Value> = batches.iter().flat_map(|b| b.ops.clone()).collect();
    // Every authored row of every kind is in the seed.
    for kind in EntityKind::ALL {
        let ids: Vec<String> = v
            .conn()
            .prepare(&format!("SELECT id FROM {}", kind.table()))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(!ids.is_empty(), "the fixture has a {}", kind.as_str());
        for id in ids {
            assert!(
                ops.iter()
                    .any(|o| o["entity"] == kind.as_str() && eid(o) == id),
                "{} {id} is in the seed",
                kind.as_str()
            );
        }
    }
    // Creating puts carry every required field and `deleted: false`; a
    // tombstone follows its creation.
    let mut created: BTreeSet<String> = BTreeSet::new();
    let mut seen_revs: BTreeSet<String> = BTreeSet::new();
    for op in &ops {
        let kind = EntityKind::ALL
            .into_iter()
            .find(|k| op["entity"] == k.as_str())
            .unwrap();
        match op["op"].as_str().unwrap() {
            "put" if created.insert(eid(op)) => {
                for f in kind.fields().iter().filter(|f| f.required) {
                    assert!(
                        op["set"].get(f.name).is_some(),
                        "{} needs {}",
                        kind.as_str(),
                        f.name
                    );
                }
                if kind != EntityKind::Recipe {
                    assert_eq!(op["set"]["deleted"], json!(false));
                }
            }
            "put" => assert_eq!(
                op["set"],
                json!({"deleted": true}),
                "a later put is a tombstone"
            ),
            "rev" => {
                assert!(created.contains(&eid(op)), "the recipe is created first");
                for p in op["parents"].as_array().unwrap() {
                    assert!(
                        seen_revs.contains(p.as_str().unwrap()),
                        "parents come first"
                    );
                }
                seen_revs.insert(op["id"].as_str().unwrap().to_string());
            }
            "del" => {
                for c in op["covers"].as_array().unwrap() {
                    assert!(
                        seen_revs.contains(c.as_str().unwrap()),
                        "covered revisions come first"
                    );
                }
            }
            other => panic!("unexpected op {other}"),
        }
        if kind.scope() == Scope::Personal {
            assert_eq!(op["owner"], json!(v.owner().unwrap().unwrap().to_string()));
        } else {
            assert!(op.get("owner").is_none());
        }
    }
    // Revisions and deletes keep their identities.
    let revs: i64 = v
        .conn()
        .query_row("SELECT count(*) FROM recipe_revisions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(seen_revs.len() as i64, revs);
    // The conflict and the delete travel.
    let heads: Vec<&Value> = ops
        .iter()
        .filter(|o| o["op"] == "rev" && eid(o) == lib.recipe.to_string())
        .collect();
    assert_eq!(heads.len(), 3);
    assert!(
        ops.iter()
            .any(|o| o["op"] == "del" && eid(o) == lib.deleted_recipe.to_string())
    );
    // Seed ops aren't added to the local op log.
    let logged: i64 = v
        .conn()
        .query_row("SELECT count(*) FROM ops WHERE txn IS NULL", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(logged, 0);
}

#[test]
fn a_delete_and_its_photo_cleanup_share_a_batch_and_a_hand_removal_never_does() {
    let (v, _) = vault_at(1_764_633_600_000);
    let lib = populate(&v);
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let mut zone = Zone::default();
    seed(&v, &key, stream, &mut zone);
    let batches = verified_batches(&key, stream, &zone);
    let tombstone_of = |photo: Uuid| {
        batches
            .iter()
            .position(|b| {
                b.ops
                    .iter()
                    .any(|o| eid(o) == photo.to_string() && o["set"] == json!({"deleted": true}))
            })
            .unwrap()
    };
    let has_del = |i: usize| {
        batches[i]
            .ops
            .iter()
            .any(|o| o["op"] == "del" && eid(o) == lib.deleted_recipe.to_string())
    };
    assert!(
        has_del(tombstone_of(lib.cascaded)),
        "the cleanup travels with its delete"
    );
    assert!(
        !has_del(tombstone_of(lib.removed)),
        "a hand removal is never mistaken for cleanup"
    );

    // Locally, restore still finds the photo the delete removed.
    let restored = v.restore_recipe_with_photos(lib.deleted_recipe).unwrap();
    assert_eq!((restored.photos_restored, restored.photos_missing), (1, 0));
    assert!(!v.photo(lib.cascaded).unwrap().unwrap().deleted);
    assert!(v.photo(lib.removed).unwrap().unwrap().deleted);
}

#[test]
fn assets_are_uploaded_before_the_batches_that_reference_them() {
    let (v, _) = vault_at(1_764_633_600_000);
    let lib = populate(&v);
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let mut zone = Zone::default();
    seed(&v, &key, stream, &mut zone);
    let keys = key.derived();
    // Later: replace a photo while active.
    let photo = v.photos_for_recipe(lib.recipe).unwrap()[0].id;
    v.replace_photo(photo, &image(9, 4000)).unwrap();
    assert!(matches!(
        session(&v, &key, stream, Phase::Active, &mut zone),
        Work::Done { seed: None }
    ));

    let mut confirmed: BTreeSet<String> = BTreeSet::new();
    let mut refs = 0;
    for save in &zone.saves {
        for r in save {
            if r.kind == Kind::Batch {
                let opened =
                    envelope::open(Kind::Batch, &r.name, &r.bytes, &expect(&key, &keys)).unwrap();
                for op in BatchBody::parse(opened.json.as_ref().unwrap()).unwrap().ops {
                    let Some(a) = op.pointer("/set/asset") else {
                        continue;
                    };
                    refs += 1;
                    let id = Uuid::parse_str(a["id"].as_str().unwrap()).unwrap();
                    let name = batch::asset_name(&keys, id);
                    assert!(
                        confirmed.contains(&name),
                        "the asset is confirmed before its batch"
                    );
                    // The asset opens through the reference, with every check.
                    let reference = AssetRef {
                        id,
                        hash: fond_sync::unhex(a["hash"].as_str().unwrap())
                            .unwrap()
                            .try_into()
                            .unwrap(),
                        len: a["len"].as_u64().unwrap(),
                        cek: zeroize::Zeroizing::new(
                            fond_sync::unhex(a["cek"].as_str().unwrap())
                                .unwrap()
                                .try_into()
                                .unwrap(),
                        ),
                    };
                    let record = &zone.records[&name].1;
                    let opened = envelope::open(
                        Kind::Asset,
                        &name,
                        record,
                        &Expect {
                            asset: Some(&reference),
                            ..expect(&key, &keys)
                        },
                    )
                    .unwrap();
                    assert_eq!(&opened.body[..MARKER.len()], MARKER.as_bytes());
                }
            }
        }
        // A save never mixes assets with the batches that need them.
        assert!(
            save.iter().all(|r| r.kind == Kind::Asset)
                || save.iter().all(|r| r.kind == Kind::Batch)
        );
        confirmed.extend(
            save.iter()
                .filter(|r| r.kind == Kind::Asset)
                .map(|r| r.name.clone()),
        );
    }
    assert!(refs >= 4, "every photo, and the replacement");
}

#[test]
fn nothing_readable_leaves_the_vault_including_deletes() {
    let (v, _) = vault_at(1_764_633_600_000);
    let lib = populate(&v);
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let mut zone = Zone::default();
    seed(&v, &key, stream, &mut zone);
    // A delete after seeding, uploaded on its own.
    let before = zone.of(Kind::Batch).len();
    v.delete_recipe(lib.recipe).unwrap();
    session(&v, &key, stream, Phase::Active, &mut zone);
    assert_eq!(zone.of(Kind::Batch).len(), before + 1);

    let mut markers: Vec<Vec<u8>> = vec![
        MARKER.as_bytes().to_vec(),
        b"marker-slug".to_vec(),
        b"\"op\":\"del\"".to_vec(),
        b"\"op\":\"rev\"".to_vec(),
        b"\"entity\":\"recipe\"".to_vec(),
        b"\"hlc\"".to_vec(),
        b"household".to_vec(),
        stream.to_string().into_bytes(),
        stream.as_bytes().to_vec(),
        image(1, 3000)[MARKER.len()..MARKER.len() + 32].to_vec(),
    ];
    for id in [lib.recipe, lib.deleted_recipe, lib.cascaded, lib.removed] {
        markers.push(id.to_string().into_bytes());
        markers.push(id.as_bytes().to_vec());
    }
    for (name, (kind, bytes)) in &zone.records {
        for m in &markers {
            assert!(
                !bytes.windows(m.len()).any(|w| w == m.as_slice()),
                "{kind:?} {name} leaks {:?}",
                String::from_utf8_lossy(m)
            );
            assert!(!name.as_bytes().windows(m.len()).any(|w| w == m.as_slice()));
        }
        // Names are opaque base32, never IDs.
        assert_eq!(name.len(), 26);
        assert!(
            name.bytes()
                .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
        );
    }
}

#[test]
fn retries_hand_out_identical_bytes() {
    let (v, _) = vault_at(1_764_633_600_000);
    populate(&v);
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let mut first = None;
    let mut second = None;
    v.sync_next_upload(&key, stream, Phase::Seeding, &mut first)
        .unwrap();
    // The app died before reporting: the next session gets the same records.
    let a = v
        .sync_next_upload(&key, stream, Phase::Seeding, &mut None)
        .unwrap();
    let b = v
        .sync_next_upload(&key, stream, Phase::Seeding, &mut second)
        .unwrap();
    assert_eq!(a, b);
    let Work::Save(assets) = a else { panic!() };
    assert!(assets.iter().all(|r| r.kind == Kind::Asset));
    // A save that already landed reports `Exists` with the same bytes: done.
    let exists: Vec<SaveOutcome> = assets
        .iter()
        .map(|r| SaveOutcome::Exists(r.bytes.clone()))
        .collect();
    assert_eq!(
        v.sync_record_saves(stream, &assets, &exists).unwrap(),
        Progress::Continue
    );
    let Work::Save(batches) = v
        .sync_next_upload(&key, stream, Phase::Seeding, &mut None)
        .unwrap()
    else {
        panic!()
    };
    assert!(batches.iter().all(|r| r.kind == Kind::Batch));
    let again = v
        .sync_next_upload(&key, stream, Phase::Seeding, &mut None)
        .unwrap();
    assert_eq!(Work::Save(batches.clone()), again);
    // Something else at our name: diverged, nothing marked.
    let mut other = vec![SaveOutcome::Saved; batches.len()];
    other[0] = SaveOutcome::Exists(vec![1, 2, 3]);
    assert_eq!(
        v.sync_record_saves(stream, &batches, &other).unwrap(),
        Progress::Diverged
    );
}

#[test]
fn an_asset_whose_image_changed_is_never_uploaded() {
    let (v, _) = vault_at(1_764_633_600_000);
    let recipe = v.create_recipe("x\n", None).unwrap();
    let photo = v.attach_photo(recipe, &image(1, 3000)).unwrap();
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let Work::Save(_) = v
        .sync_next_upload(&key, stream, Phase::Seeding, &mut None)
        .unwrap()
    else {
        panic!()
    };
    let asset = v.photo(photo).unwrap().unwrap().asset;
    v.conn()
        .execute(
            "UPDATE photo_asset_bytes SET bytes = ?2 WHERE asset = ?1",
            rusqlite::params![asset.to_string(), image(7, 3000)],
        )
        .unwrap();
    assert!(
        v.sync_next_upload(&key, stream, Phase::Seeding, &mut None)
            .is_err()
    );
}

#[test]
fn removed_photo_bytes_are_purged_only_once_published() {
    let start = 1_764_633_600_000;
    let (v, now) = vault_at(start);
    let recipe = v.create_recipe("x\n", None).unwrap();
    let photo = v.attach_photo(recipe, &image(1, 3000)).unwrap();
    v.remove_photo(photo).unwrap();
    now.store(start + 31 * DAY_MS, Ordering::SeqCst);
    // Never published: kept.
    assert_eq!(v.purge_removed_photo_bytes().unwrap(), 0);
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let mut zone = Zone::default();
    // Prepared but not uploaded: kept.
    v.sync_next_upload(&key, stream, Phase::Seeding, &mut None)
        .unwrap();
    assert_eq!(v.purge_removed_photo_bytes().unwrap(), 0);
    session(&v, &key, stream, Phase::Seeding, &mut zone);
    // Uploaded, but the seed isn't finished: the folded change is unpublished.
    assert_eq!(v.purge_removed_photo_bytes().unwrap(), 0);
    v.sync_finish_seed("{}", stream).unwrap();
    assert_eq!(v.purge_removed_photo_bytes().unwrap(), 1);
}

#[test]
fn a_change_records_the_streams_it_had_seen() {
    let (v, _) = vault_at(1_764_633_600_000);
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let mut zone = Zone::default();
    let recipe = v.create_recipe("x\n", None).unwrap();
    seed(&v, &key, stream, &mut zone);
    let other = Uuid::new_v4();
    // Before anything is applied, then after another stream's batch 5 (#195).
    v.rename_recipe(recipe, "first").unwrap();
    v.conn()
        .execute(
            "INSERT INTO sync_streams (stream, applied_seq) VALUES (?1, 5)",
            [other.to_string()],
        )
        .unwrap();
    v.rename_recipe(recipe, "second").unwrap();
    session(&v, &key, stream, Phase::Active, &mut zone);
    let batches = verified_batches(&key, stream, &zone);
    let n = batches.len();
    assert!(batches[n - 2].frontier.is_empty());
    assert_eq!(batches[n - 1].frontier, BTreeMap::from([(other, 5)]));
}

#[test]
fn large_histories_split_across_batches_in_causal_order() {
    let (v, _) = vault_at(1_764_633_600_000);
    let recipe = v.create_recipe("start\n", None).unwrap();
    let mut base = v.recipe(recipe).unwrap().unwrap().displayed_rev;
    for i in 0..14 {
        let text = format!("{i}\n{}", "x".repeat(60_000));
        let recipe::SaveOutcome::Saved { rev, .. } =
            v.save_recipe_text(recipe, base, &text).unwrap()
        else {
            panic!()
        };
        base = rev;
    }
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let mut zone = Zone::default();
    seed(&v, &key, stream, &mut zone);
    let batches = verified_batches(&key, stream, &zone);
    assert!(batches.len() > 1);
    let mut seen = BTreeSet::new();
    for b in &batches {
        assert!(b.encode().unwrap().len() <= MAX_BATCH_BODY);
        for op in b.ops.iter().filter(|o| o["op"] == "rev") {
            for p in op["parents"].as_array().unwrap() {
                assert!(seen.contains(p.as_str().unwrap()));
            }
            seen.insert(op["id"].as_str().unwrap().to_string());
        }
    }
    assert_eq!(seen.len(), 15);
}

#[test]
fn the_head_moves_only_over_its_own_chain() {
    let (v, _) = vault_at(1_764_633_600_000);
    let recipe = v.create_recipe("x\n", None).unwrap();
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let mut zone = Zone::default();
    seed(&v, &key, stream, &mut zone);
    let keys = key.derived();
    let head_name = batch::head_name(&keys, stream);
    let seeded_head = zone.records[&head_name].1.clone();

    // The device lost the head's confirmation: iCloud holds its own older head.
    v.conn()
        .execute(
            "UPDATE sync_writer SET head_record = NULL, head_seq = 0",
            [],
        )
        .unwrap();
    v.rename_recipe(recipe, "next").unwrap();
    assert!(matches!(
        session(&v, &key, stream, Phase::Active, &mut zone),
        Work::Done { .. }
    ));
    assert_ne!(zone.records[&head_name].1, seeded_head);

    // A head this chain never wrote: diverged.
    v.rename_recipe(recipe, "again").unwrap();
    let forged = batch::seal_head(
        &key,
        &HeadBody {
            link: [7; 32],
            seq: 1,
            stream,
        },
    )
    .unwrap();
    zone.records
        .insert(head_name.clone(), (Kind::Head, forged.bytes.clone()));
    let mut mark = None;
    let work = loop {
        match v
            .sync_next_upload(&key, stream, Phase::Active, &mut mark)
            .unwrap()
        {
            Work::Save(r) => {
                let o = zone.save(&r);
                v.sync_record_saves(stream, &r, &o).unwrap();
            }
            w => break w,
        }
    };
    let Work::Head { record, current } = work else {
        panic!()
    };
    let outcome = zone.replace(&record, &current);
    assert_eq!(
        v.sync_record_head(&key, stream, &record.bytes, &outcome)
            .unwrap(),
        Progress::Diverged
    );
    assert_eq!(
        zone.records[&head_name].1, forged.bytes,
        "never overwritten"
    );
}

#[test]
fn an_active_stream_without_its_writer_is_never_restarted() {
    let (v, _) = vault_at(1_764_633_600_000);
    let key = RootKey::generate().unwrap();
    assert_eq!(
        v.sync_next_upload(&key, Uuid::new_v4(), Phase::Active, &mut None)
            .unwrap(),
        Work::Diverged
    );
}

#[test]
fn forgetting_the_library_clears_its_sync_state() {
    let (v, _) = vault_at(1_764_633_600_000);
    populate(&v);
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let mut zone = Zone::default();
    seed(&v, &key, stream, &mut zone);
    v.commit_sync_enrollment(None, Some(false)).unwrap();
    for table in sync::SYNC_TABLES {
        let n: i64 = v
            .conn()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
}

// ── Inbox ─────────────────────────────────────────────────────────

fn remote_batch(key: &RootKey, stream: Uuid, seq: u64, prev: [u8; 32], v: u64) -> Record {
    let body = json!({
        "frontier": {},
        "ops": [{"eid": Uuid::now_v7().to_string(), "entity": "note", "hlc": {"c": 0, "w": 1},
                 "id": Uuid::now_v7().to_string(), "op": "put", "owner": Uuid::now_v7().to_string(),
                 "schema": 1, "scope": "personal", "set": {"body": "hi"}}],
        "prev": fond_sync::hex(&prev), "seq": seq, "stream": stream.to_string(), "v": v,
    });
    batch::seal_batch(key, stream, seq, &fond_sync::json::encode(&body).unwrap()).unwrap()
}

#[test]
fn the_inbox_keeps_authenticated_records_and_rejects_the_rest() {
    let (v, _) = vault_at(1_764_633_600_000);
    v.create_recipe("x\n", None).unwrap();
    let key = RootKey::generate().unwrap();
    let own = Uuid::new_v4();
    let mut zone = Zone::default();
    seed(&v, &key, own, &mut zone);
    let other = Uuid::new_v4();
    let b1 = remote_batch(&key, other, 1, batch::ZERO_LINK, 1);
    let receive = |records: &[Record]| v.sync_receive(&key, Some(own), records).unwrap();

    assert_eq!(
        receive(std::slice::from_ref(&b1)),
        vec![ReceiveOutcome::Stored]
    );
    assert_eq!(
        receive(std::slice::from_ref(&b1)),
        vec![ReceiveOutcome::Duplicate]
    );
    // A second, different batch at the same place: a fork, kept as evidence.
    let fork = remote_batch(&key, other, 1, batch::ZERO_LINK, 1);
    assert_eq!(receive(&[fork]), vec![ReceiveOutcome::Fork]);
    // Tampered, swapped under another name, or for another library: unreadable.
    let mut tampered = b1.clone();
    let last = tampered.bytes.len() - 1;
    tampered.bytes[last] ^= 1;
    let swapped = Record {
        name: batch::batch_name(&key.derived(), other, 2),
        ..b1.clone()
    };
    let foreign = remote_batch(&RootKey::generate().unwrap(), other, 1, batch::ZERO_LINK, 1);
    assert_eq!(
        receive(&[tampered, swapped, foreign]),
        vec![
            ReceiveOutcome::Unreadable(Stage::Authentication),
            ReceiveOutcome::Unreadable(Stage::Authentication),
            ReceiveOutcome::Unreadable(Stage::Authentication),
        ]
    );
    // Written by a newer fond: kept, reported.
    let newer = remote_batch(&key, other, 2, batch::ZERO_LINK, 2);
    assert_eq!(receive(&[newer]), vec![ReceiveOutcome::Unsupported]);
    // This device's own uploads come back as its own; heads are witnessed.
    let (name, bytes) = zone.of(Kind::Batch).pop().unwrap();
    let head = batch::seal_head(
        &key,
        &HeadBody {
            link: batch::chain_link(other, 1, &batch::ZERO_LINK, b"x"),
            seq: 1,
            stream: other,
        },
    )
    .unwrap();
    let (own_head_name, own_head) = zone.of(Kind::Head).pop().unwrap();
    let conflicting_head = batch::seal_head(
        &key,
        &HeadBody {
            link: [5; 32],
            seq: 1,
            stream: other,
        },
    )
    .unwrap();
    assert_eq!(
        receive(&[
            Record {
                kind: Kind::Batch,
                name,
                bytes
            },
            Record {
                kind: Kind::Head,
                name: own_head_name,
                bytes: own_head
            },
            head.clone(),
            head,
            conflicting_head,
            Record {
                kind: Kind::Header,
                name: "h".into(),
                bytes: vec![0; 64]
            },
        ]),
        vec![
            ReceiveOutcome::Own,
            ReceiveOutcome::Own,
            ReceiveOutcome::Stored,
            ReceiveOutcome::Duplicate,
            ReceiveOutcome::Fork,
            ReceiveOutcome::Ignored,
        ]
    );
    let count = |table: &str| -> i64 {
        v.conn()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(count("sync_inbox"), 1);
    assert_eq!(count("sync_heads"), 2, "both witnesses are kept");
    assert_eq!(
        count("sync_evidence"),
        3,
        "the batch fork, the newer batch, and the head fork"
    );
}

#[test]
fn a_gap_in_the_sealed_chain_is_never_uploaded() {
    let (v, _) = vault_at(1_764_633_600_000);
    let recipe = v.create_recipe("x\n", None).unwrap();
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let mut zone = Zone::default();
    seed(&v, &key, stream, &mut zone);
    v.rename_recipe(recipe, "a").unwrap();
    v.rename_recipe(recipe, "b").unwrap();
    // Seal both without uploading, then lose the first.
    let mut mark = None;
    v.sync_next_upload(&key, stream, Phase::Active, &mut mark)
        .unwrap();
    let seed_seq: i64 = v
        .conn()
        .query_row("SELECT seed_seq FROM sync_writer", [], |r| r.get(0))
        .unwrap();
    v.conn()
        .execute("DELETE FROM sync_batches WHERE seq = ?1", [seed_seq + 1])
        .unwrap();
    assert_eq!(
        v.sync_next_upload(&key, stream, Phase::Active, &mut None)
            .unwrap(),
        Work::Diverged
    );
}

#[test]
fn an_older_head_than_the_confirmed_one_is_a_rollback() {
    let (v, _) = vault_at(1_764_633_600_000);
    let recipe = v.create_recipe("x\n", None).unwrap();
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let mut zone = Zone::default();
    seed(&v, &key, stream, &mut zone);
    let head_name = batch::head_name(&key.derived(), stream);
    let seeded_head = zone.records[&head_name].1.clone();
    v.rename_recipe(recipe, "a").unwrap();
    session(&v, &key, stream, Phase::Active, &mut zone);
    // iCloud rolls the head back to the seed's; the next head must not land.
    zone.records
        .insert(head_name.clone(), (Kind::Head, seeded_head.clone()));
    v.rename_recipe(recipe, "b").unwrap();
    let mut mark = None;
    let work = loop {
        match v
            .sync_next_upload(&key, stream, Phase::Active, &mut mark)
            .unwrap()
        {
            Work::Save(r) => {
                let o = zone.save(&r);
                v.sync_record_saves(stream, &r, &o).unwrap();
            }
            w => break w,
        }
    };
    let Work::Head { record, current } = work else {
        panic!()
    };
    let outcome = zone.replace(&record, &current);
    assert_eq!(
        v.sync_record_head(&key, stream, &record.bytes, &outcome)
            .unwrap(),
        Progress::Diverged
    );
    assert_eq!(zone.records[&head_name].1, seeded_head, "never overwritten");
    // A reply for a head that isn't the pending one confirms nothing.
    assert_eq!(
        v.sync_record_head(&key, stream, b"other", &ReplaceOutcome::Replaced)
            .unwrap(),
        Progress::Failed
    );
}

#[test]
fn a_writer_tip_that_doesnt_match_its_chain_seals_nothing() {
    let (v, _) = vault_at(1_764_633_600_000);
    let recipe = v.create_recipe("x\n", None).unwrap();
    let key = RootKey::generate().unwrap();
    let stream = Uuid::new_v4();
    let mut zone = Zone::default();
    seed(&v, &key, stream, &mut zone);
    v.conn()
        .execute("UPDATE sync_writer SET link = ?1", [vec![9u8; 32]])
        .unwrap();
    v.rename_recipe(recipe, "pending").unwrap();
    let sealed_before: i64 = v
        .conn()
        .query_row("SELECT count(*) FROM sync_batches", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        v.sync_next_upload(&key, stream, Phase::Active, &mut None)
            .unwrap(),
        Work::Diverged
    );
    let sealed_after: i64 = v
        .conn()
        .query_row("SELECT count(*) FROM sync_batches", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        sealed_before, sealed_after,
        "nothing sealed on a broken tip"
    );
}

// ── Joining a clean vault (#188) ──────────────────────────────────

use fond_sync::enrollment::{AssetsTaken, JoinOutcome, JoinWork, TakeOutcome};
use fond_sync::header::Seed;

/// Every authored row, without device-local timestamps, by table.
fn authored_rows(v: &Vault) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    for kind in EntityKind::ALL {
        let table = kind.table();
        let cols: Vec<String> = v
            .conn()
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<Vec<String>, _>>()
            .unwrap()
            .into_iter()
            .filter(|c| !["updated_at"].contains(&c.as_str()))
            .collect();
        let mut stmt = v
            .conn()
            .prepare(&format!(
                "SELECT {} FROM {table} ORDER BY id",
                cols.join(", ")
            ))
            .unwrap();
        let n = stmt.column_count();
        let rows = stmt
            .query_map([], |r| {
                Ok((0..n)
                    .map(|i| format!("{:?}", r.get::<_, rusqlite::types::Value>(i).unwrap()))
                    .collect::<Vec<_>>()
                    .join("|"))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        out.insert(table.to_string(), rows);
    }
    for (name, sql) in [
        (
            "revisions",
            "SELECT id, recipe, text, hlc_w, hlc_c FROM recipe_revisions ORDER BY id",
        ),
        (
            "parents",
            "SELECT rev, parent FROM recipe_revision_parents ORDER BY 1, 2",
        ),
        (
            "deletes",
            "SELECT id, recipe, hlc_w, hlc_c FROM recipe_deletes ORDER BY id",
        ),
        (
            "covers",
            "SELECT del, rev FROM recipe_delete_covers ORDER BY 1, 2",
        ),
        (
            "assets",
            "SELECT a.id, a.len, a.plain_hash, b.bytes FROM photo_assets a \
                    LEFT JOIN photo_asset_bytes b ON b.asset = a.id ORDER BY a.id",
        ),
    ] {
        let mut stmt = v.conn().prepare(sql).unwrap();
        let n = stmt.column_count();
        let rows = stmt
            .query_map([], |r| {
                Ok((0..n)
                    .map(|i| format!("{:?}", r.get::<_, rusqlite::types::Value>(i).unwrap()))
                    .collect::<Vec<_>>()
                    .join("|"))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        out.insert(name.to_string(), rows);
    }
    out
}

fn zone_records(zone: &Zone, kinds: &[Kind]) -> Vec<Record> {
    let mut out: Vec<Record> = zone
        .records
        .iter()
        .filter(|(_, (k, _))| kinds.contains(k))
        .map(|(name, (kind, bytes))| Record {
            kind: *kind,
            name: name.clone(),
            bytes: bytes.clone(),
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Drive a join to its outcome, fetching images from `zone`.
fn join_from(
    b: &Vault,
    key: &RootKey,
    zone: &Zone,
    genesis: Uuid,
    seed: &Seed,
    stream: Uuid,
) -> JoinOutcome {
    let feed = zone_records(zone, &[Kind::Batch, Kind::Head, Kind::Asset]);
    assert_eq!(
        b.sync_take_changes(key, Some(stream), genesis, &feed, b"t1")
            .unwrap(),
        TakeOutcome::Continue
    );
    for _ in 0..20 {
        match b.sync_join_next(key, genesis, seed).unwrap() {
            JoinWork::Assets(names) => {
                let records: Vec<Option<Vec<u8>>> = names
                    .iter()
                    .map(|n| zone.records.get(n).map(|(_, b)| b.clone()))
                    .collect();
                match b.sync_take_assets(key, &names, &records).unwrap() {
                    AssetsTaken::Complete => {}
                    AssetsTaken::Incomplete => return JoinOutcome::Waiting,
                    AssetsTaken::Unsupported => return JoinOutcome::Unsupported,
                }
            }
            JoinWork::Ready => {
                return b
                    .sync_finish_join(key, "{\"v\":1}", stream, genesis, seed)
                    .unwrap();
            }
            JoinWork::Waiting => return JoinOutcome::Waiting,
            JoinWork::Diverged => return JoinOutcome::Diverged,
            JoinWork::Unsupported => return JoinOutcome::Unsupported,
        }
    }
    panic!("join didn't settle")
}

fn seeded_library() -> (Vault, Library, RootKey, Uuid, Zone, Seed) {
    let (a, _) = vault_at(1_764_633_600_000);
    let lib = populate(&a);
    let key = RootKey::generate().unwrap();
    let genesis = Uuid::new_v4();
    let mut zone = Zone::default();
    let Work::Done { seed: Some(seed) } = seed(&a, &key, genesis, &mut zone) else {
        panic!()
    };
    (a, lib, key, genesis, zone, seed)
}

#[test]
fn a_clean_vault_joins_with_exactly_the_creators_library() {
    let (a, lib, key, genesis, zone, seed) = seeded_library();
    let (b, _) = vault_at(1_764_633_900_000);
    let stream = Uuid::new_v4();
    assert_eq!(
        join_from(&b, &key, &zone, genesis, &seed, stream),
        JoinOutcome::Joined
    );
    assert_eq!(authored_rows(&b), authored_rows(&a));
    assert_eq!(b.owner().unwrap(), a.owner().unwrap(), "the library's user");
    // Every recipe was projected by this build: no refresh is due (#265).
    assert_eq!(
        b.projection_status().unwrap(),
        crate::vault::ProjectionStatus::Current
    );
    assert_eq!(
        b.conn()
            .query_row(
                "SELECT value FROM vault_meta WHERE key = 'projection_version'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        crate::vault::PROJECTION_VERSION.to_string()
    );
    // What the owner sees.
    let view = |v: &Vault| {
        v.list_recipes(None)
            .unwrap()
            .into_iter()
            .map(|r| (r.slug, r.title))
            .collect::<Vec<_>>()
    };
    assert_eq!(view(&b), view(&a));
    assert_eq!(
        b.recipe(lib.recipe).unwrap().unwrap().text,
        a.recipe(lib.recipe).unwrap().unwrap().text
    );
    let photo = a.photos_for_recipe(lib.recipe).unwrap()[0].id;
    assert_eq!(b.photo_bytes(photo).unwrap(), a.photo_bytes(photo).unwrap());
    assert_eq!(
        b.recipe_journal(lib.recipe).unwrap(),
        a.recipe_journal(lib.recipe).unwrap()
    );
    // Its own stream starts empty; the genesis stream is applied through the seed.
    let applied: i64 = b
        .conn()
        .query_row(
            "SELECT applied_seq FROM sync_streams WHERE stream = ?1",
            [genesis.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(applied as u64, seed.seq);
    assert!(b.hlc().unwrap() >= a.hlc().unwrap());
    // No sealed image is kept once applied.
    let staged: i64 = b
        .conn()
        .query_row(
            "SELECT count(*) FROM sync_remote_assets WHERE record IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(staged, 0);
    // A second attempt never applies twice.
    assert_eq!(
        b.sync_finish_join(&key, "{}", stream, genesis, &seed)
            .unwrap(),
        JoinOutcome::Populated
    );

    // Its own changes upload on its stream, after what it applied.
    let mut zone = zone;
    b.rename_recipe(lib.recipe, "renamed-on-b").unwrap();
    session(&b, &key, stream, Phase::Active, &mut zone);
    let mine = verified_batches(&key, stream, &zone);
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].frontier, BTreeMap::from([(genesis, seed.seq)]));
}

#[test]
fn a_join_waits_for_missing_batches_and_images() {
    let (_a, _lib, key, genesis, zone, seed) = seeded_library();
    let (b, _) = vault_at(1_764_633_900_000);
    let stream = Uuid::new_v4();
    // Only the first batch has arrived.
    let first = Record {
        kind: Kind::Batch,
        name: batch::batch_name(&key.derived(), genesis, 1),
        bytes: zone.records[&batch::batch_name(&key.derived(), genesis, 1)]
            .1
            .clone(),
    };
    b.sync_take_changes(
        &key,
        Some(stream),
        genesis,
        std::slice::from_ref(&first),
        b"t",
    )
    .unwrap();
    if seed.seq > 1 {
        assert_eq!(
            b.sync_join_next(&key, genesis, &seed).unwrap(),
            JoinWork::Waiting
        );
    }
    // Everything arrives, twice (duplicate delivery), but no image yet.
    let feed = zone_records(&zone, &[Kind::Batch, Kind::Head]);
    for _ in 0..2 {
        assert_eq!(
            b.sync_take_changes(&key, Some(stream), genesis, &feed, b"t2")
                .unwrap(),
            TakeOutcome::Continue
        );
    }
    assert_eq!(b.sync_zone_token().unwrap().as_deref(), Some(&b"t2"[..]));
    let JoinWork::Assets(names) = b.sync_join_next(&key, genesis, &seed).unwrap() else {
        panic!()
    };
    // Missing, then the wrong image under a name: never staged, never applied.
    assert_eq!(
        b.sync_take_assets(&key, &names, &vec![None; names.len()])
            .unwrap(),
        AssetsTaken::Incomplete
    );
    let swapped: Vec<Option<Vec<u8>>> = (0..names.len())
        .map(|i| Some(zone.records[&names[(i + 1) % names.len()]].1.clone()))
        .collect();
    assert!(names.len() > 1, "the fixture has several images");
    assert_eq!(
        b.sync_take_assets(&key, &names, &swapped).unwrap(),
        AssetsTaken::Incomplete
    );
    let staged: i64 = b
        .conn()
        .query_row(
            "SELECT count(*) FROM sync_remote_assets WHERE state = 'staged'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(staged, 0, "a swapped image is never staged");
    assert_eq!(
        b.sync_finish_join(&key, "{}", stream, genesis, &seed)
            .unwrap(),
        JoinOutcome::Waiting
    );
    assert!(!b.is_populated().unwrap(), "nothing applied while waiting");
    assert_eq!(
        join_from(&b, &key, &zone, genesis, &seed, stream),
        JoinOutcome::Joined
    );
}

#[test]
fn a_populated_vault_is_never_joined() {
    let (_a, _lib, key, genesis, zone, seed) = seeded_library();
    let (b, _) = vault_at(1_764_633_900_000);
    let mine = b.create_recipe("B's own recipe\n", None).unwrap();
    let before = authored_rows(&b);
    assert_eq!(
        join_from(&b, &key, &zone, genesis, &seed, Uuid::new_v4()),
        JoinOutcome::Populated
    );
    assert_eq!(authored_rows(&b), before, "nothing written");
    assert!(b.recipe(mine).unwrap().is_some());
}

#[test]
fn a_seed_that_doesnt_match_its_commitment_is_refused() {
    let (_a, _lib, key, genesis, zone, seed) = seeded_library();
    let (b, _) = vault_at(1_764_633_900_000);
    let forged = Seed {
        link: [7; 32],
        ..seed.clone()
    };
    assert_eq!(
        join_from(&b, &key, &zone, genesis, &forged, Uuid::new_v4()),
        JoinOutcome::Diverged
    );
    assert!(!b.is_populated().unwrap());
}

/// A one-batch genesis stream holding `ops`, and its seed.
fn crafted_genesis(key: &RootKey, ops: Vec<Value>) -> (Uuid, Zone, Seed) {
    let genesis = Uuid::new_v4();
    let body = BatchBody {
        frontier: BTreeMap::new(),
        ops,
        prev: batch::ZERO_LINK,
        seq: 1,
        stream: genesis,
    }
    .encode()
    .unwrap();
    let link = batch::chain_link(genesis, 1, &batch::ZERO_LINK, &body);
    let record = batch::seal_batch(key, genesis, 1, &body).unwrap();
    let mut zone = Zone::default();
    zone.records
        .insert(record.name.clone(), (Kind::Batch, record.bytes));
    (
        genesis,
        zone,
        Seed {
            link,
            seq: 1,
            stream: genesis,
        },
    )
}

fn op(entity: &str, op_kind: &str, extra: Value) -> Value {
    let mut v = json!({
        "entity": entity, "eid": Uuid::now_v7().to_string(), "hlc": {"c": 0, "w": 1},
        "id": Uuid::now_v7().to_string(), "op": op_kind, "schema": 1, "scope": "household",
    });
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

#[test]
fn ops_that_break_the_schema_are_never_applied() {
    let key = RootKey::generate().unwrap();
    let cases: Vec<(Vec<Value>, JoinOutcome)> = vec![
        // A newer schema, an unknown entity: update fond.
        (
            vec![op(
                "grocery_list",
                "put",
                json!({"schema": 2, "set": {"name": "x", "deleted": false}}),
            )],
            JoinOutcome::Unsupported,
        ),
        (
            vec![op("wine", "put", json!({"set": {"name": "x"}}))],
            JoinOutcome::Unsupported,
        ),
        // Unknown field, missing required field, wrong scope, a creating tombstone.
        (
            vec![op(
                "grocery_list",
                "put",
                json!({"set": {"name": "x", "deleted": false, "colour": "red"}}),
            )],
            JoinOutcome::Diverged,
        ),
        (
            vec![op(
                "grocery_list",
                "put",
                json!({"set": {"deleted": false}}),
            )],
            JoinOutcome::Diverged,
        ),
        (
            vec![op(
                "grocery_list",
                "put",
                json!({"scope": "personal", "owner": Uuid::now_v7().to_string(), "set": {"name": "x", "deleted": false}}),
            )],
            JoinOutcome::Diverged,
        ),
        (
            vec![op(
                "grocery_list",
                "put",
                json!({"set": {"name": "x", "deleted": true}}),
            )],
            JoinOutcome::Diverged,
        ),
        // A revision of a recipe that doesn't exist, or whose parent isn't known.
        (
            vec![op("recipe", "rev", json!({"parents": [], "text": "x"}))],
            JoinOutcome::Diverged,
        ),
    ];
    for (ops, expected) in cases {
        let (genesis, zone, seed) = crafted_genesis(&key, ops);
        let (b, _) = vault_at(1_764_633_900_000);
        assert_eq!(
            join_from(&b, &key, &zone, genesis, &seed, Uuid::new_v4()),
            expected
        );
        assert!(!b.is_populated().unwrap());
    }
    // A personal row edited under another owner.
    let note = Uuid::now_v7().to_string();
    let personal = |owner: &str, set: Value| {
        let mut o = op(
            "note",
            "put",
            json!({"scope": "personal", "owner": owner, "set": set}),
        );
        o["eid"] = json!(note);
        o
    };
    let (alice, mallory) = (Uuid::now_v7().to_string(), Uuid::now_v7().to_string());
    let (genesis, zone, seed) = crafted_genesis(
        &key,
        vec![
            personal(
                &alice,
                json!({"recipe": Uuid::now_v7().to_string(), "body": "hi", "deleted": false}),
            ),
            personal(&mallory, json!({"body": "mine now"})),
        ],
    );
    let (b, _) = vault_at(1_764_633_900_000);
    assert_eq!(
        join_from(&b, &key, &zone, genesis, &seed, Uuid::new_v4()),
        JoinOutcome::Diverged
    );
    // A recipe whose revision names an unknown parent.
    let recipe = Uuid::now_v7().to_string();
    let mut create = op("recipe", "put", json!({"set": {"slug": "x"}}));
    create["eid"] = json!(recipe);
    let mut rev = op(
        "recipe",
        "rev",
        json!({"parents": [Uuid::now_v7().to_string()], "text": "x"}),
    );
    rev["eid"] = json!(recipe);
    let (genesis, zone, seed) = crafted_genesis(&key, vec![create, rev]);
    let (b, _) = vault_at(1_764_633_900_000);
    assert_eq!(
        join_from(&b, &key, &zone, genesis, &seed, Uuid::new_v4()),
        JoinOutcome::Diverged
    );
}

#[test]
fn a_forked_or_newer_record_stops_taking_changes() {
    let (_a, _lib, key, genesis, zone, seed) = seeded_library();
    let (b, _) = vault_at(1_764_633_900_000);
    let own = Uuid::new_v4();
    let feed = zone_records(&zone, &[Kind::Batch]);
    b.sync_take_changes(&key, Some(own), genesis, &feed, b"t")
        .unwrap();
    let fork = remote_batch(&key, genesis, 1, batch::ZERO_LINK, 1);
    assert_eq!(
        b.sync_take_changes(&key, Some(own), genesis, &[fork], b"after-fork")
            .unwrap(),
        TakeOutcome::Diverged
    );
    assert_eq!(
        b.sync_zone_token().unwrap().as_deref(),
        Some(&b"t"[..]),
        "the feed doesn't move past what stopped it"
    );
    let newer = remote_batch(&key, Uuid::new_v4(), 1, batch::ZERO_LINK, 2);
    assert_eq!(
        b.sync_take_changes(&key, Some(own), genesis, &[newer], b"after-newer")
            .unwrap(),
        TakeOutcome::Unsupported
    );
    assert_eq!(b.sync_zone_token().unwrap().as_deref(), Some(&b"t"[..]));
    // Even if the feed doesn't deliver it again, the join won't apply.
    assert_eq!(
        b.sync_join_next(&key, genesis, &seed).unwrap(),
        JoinWork::Unsupported
    );
    // Another stream's fork doesn't stop this join.
    let other = Uuid::new_v4();
    b.sync_take_changes(
        &key,
        Some(own),
        genesis,
        &[remote_batch(&key, other, 1, batch::ZERO_LINK, 1)],
        b"t",
    )
    .unwrap();
    assert_eq!(
        b.sync_take_changes(
            &key,
            Some(own),
            genesis,
            &[remote_batch(&key, other, 1, batch::ZERO_LINK, 1)],
            b"t"
        )
        .unwrap(),
        TakeOutcome::Continue
    );
}

#[test]
fn an_empty_library_joins_without_a_user() {
    let (a, _) = vault_at(1_764_633_600_000);
    let key = RootKey::generate().unwrap();
    let genesis = Uuid::new_v4();
    let mut zone = Zone::default();
    let Work::Done { seed: Some(seed) } = seed(&a, &key, genesis, &mut zone) else {
        panic!()
    };
    assert_eq!(seed.seq, 0);
    let (b, _) = vault_at(1_764_633_900_000);
    assert_eq!(
        join_from(&b, &key, &zone, genesis, &seed, Uuid::new_v4()),
        JoinOutcome::Joined
    );
    assert_eq!(b.owner().unwrap(), None);
}
