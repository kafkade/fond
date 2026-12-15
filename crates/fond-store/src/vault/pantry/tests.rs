use serde_json::Value;
use uuid::Uuid;

use super::super::{CookLogInput, SourceKey, TextEdit, Vault, derive_eid};
use super::*;

fn vault() -> Vault {
    Vault::open_in_memory_for_tests()
}

fn txns(v: &Vault) -> usize {
    v.outbox().unwrap().len()
}

/// The ops of the last local transaction, as JSON.
fn last_ops(v: &Vault) -> Vec<Value> {
    v.outbox()
        .unwrap()
        .pop()
        .unwrap()
        .ops
        .into_iter()
        .map(|op| serde_json::from_slice(&op.draft).unwrap())
        .collect()
}

fn row(v: &Vault, id: Uuid) -> PantryRow {
    v.pantry_items(true)
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
        .unwrap()
}

fn set(text: &str) -> TextEdit {
    TextEdit::Set(text.to_owned())
}

fn with_qty(v: &Vault, name: &str, qty: &str) -> Uuid {
    let id = v.pantry_add(name).unwrap().id;
    let edit = PantryEdit {
        qty: set(qty),
        unit: set("pcs"),
        ..PantryEdit::default()
    };
    v.pantry_edit(id, &edit).unwrap();
    id
}

// FR-001

#[test]
fn add_creates_in_stock_with_name_only() {
    let v = vault();
    let added = v.pantry_add("Eggs").unwrap();
    assert_eq!(added.outcome, PantryAddOutcome::Created);
    assert_eq!(added.id, derive_eid(&["pantry", "eggs"]));
    let r = row(&v, added.id);
    assert_eq!(
        (r.name.as_str(), r.present, r.deleted),
        ("Eggs", true, false)
    );
    assert_eq!((r.qty, r.unit, r.par, r.expiry), (None, None, None, None));
    // data-model.md Pantry item.scope, Pantry item.owner
    let (scope, owner): (String, Option<String>) = v
        .conn()
        .query_row(
            "SELECT scope, owner FROM pantry_items WHERE id = ?1",
            [added.id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((scope.as_str(), owner), ("household", None));
}

#[test]
fn an_empty_name_is_refused_and_writes_nothing() {
    let v = vault();
    for name in ["", "   ", "\u{3000}\t"] {
        assert!(v.pantry_add(name).is_err());
    }
    assert_eq!(txns(&v), 0);
    assert!(v.pantry_items(true).unwrap().is_empty());
}

#[test]
fn long_and_non_latin_names_are_kept_as_typed() {
    let v = vault();
    let long = "a".repeat(1000);
    for name in [long.as_str(), "Ψωμί", "味噌"] {
        let id = v.pantry_add(name).unwrap().id;
        assert_eq!(row(&v, id).name, name);
    }
    assert_eq!(v.pantry_items(false).unwrap().len(), 3);
}

// FR-002

#[test]
fn names_equal_after_normalization_are_one_item() {
    let v = vault();
    let first = v.pantry_add("Eggs").unwrap();
    let before = txns(&v);
    for name in [" eggs ", "EGGS", "eggs\u{a0}"] {
        let again = v.pantry_add(name).unwrap();
        assert_eq!(again.id, first.id);
        assert_eq!(again.outcome, PantryAddOutcome::Restocked);
    }
    // Already in stock: nothing to write, and the name stays as first typed.
    assert_eq!(txns(&v), before);
    assert_eq!(v.pantry_items(true).unwrap().len(), 1);
    assert_eq!(row(&v, first.id).name, "Eggs");
    // "egg" is another item.
    assert_ne!(v.pantry_add("egg").unwrap().id, first.id);
}

#[test]
fn adding_an_out_of_stock_name_restocks_it() {
    let v = vault();
    let id = with_qty(&v, "Eggs", "2");
    v.pantry_set_present(id, false).unwrap();
    let added = v.pantry_add("eggs").unwrap();
    assert_eq!(added.outcome, PantryAddOutcome::Restocked);
    let r = row(&v, id);
    assert!(r.present);
    assert_eq!(r.qty.as_deref(), Some("2"));
    assert_eq!(r.name, "Eggs");
}

// FR-003

#[test]
fn stock_changes_keep_details() {
    let v = vault();
    let id = with_qty(&v, "Eggs", "6");
    assert!(v.pantry_set_present(id, false).unwrap());
    assert!(!v.pantry_set_present(id, false).unwrap());
    assert!(v.pantry_set_present(id, true).unwrap());
    let r = row(&v, id);
    assert!(r.present);
    assert_eq!(
        (r.qty.as_deref(), r.unit.as_deref()),
        (Some("6"), Some("pcs"))
    );
}

// FR-004

#[test]
fn details_set_change_clear_and_invalid_expiry() {
    let v = vault();
    let id = v.pantry_add("Flour").unwrap().id;
    let edit = PantryEdit {
        qty: set("about 2"),
        unit: set("kg"),
        par: set("1"),
        expiry: set("2027-02-28"),
        ..PantryEdit::default()
    };
    assert!(v.pantry_edit(id, &edit).unwrap());
    let r = row(&v, id);
    assert_eq!(r.qty.as_deref(), Some("about 2"), "text is kept as typed");
    assert_eq!(r.expiry.as_deref(), Some("2027-02-28"));
    // The same values again change nothing.
    let before = txns(&v);
    assert!(!v.pantry_edit(id, &edit).unwrap());
    assert_eq!(txns(&v), before);

    // An invalid date is refused and nothing is saved.
    let bad = PantryEdit {
        qty: set("3"),
        expiry: set("2026-02-30"),
        ..PantryEdit::default()
    };
    let err = v.pantry_edit(id, &bad).unwrap_err().to_string();
    assert!(
        err.contains("expiry") && !err.contains("2026-02-30"),
        "{err}"
    );
    assert_eq!(row(&v, id).qty.as_deref(), Some("about 2"));
    assert_eq!(txns(&v), before);

    // Clear, and empty text clears.
    let clear = PantryEdit {
        qty: TextEdit::Clear,
        unit: set(""),
        ..PantryEdit::default()
    };
    assert!(v.pantry_edit(id, &clear).unwrap());
    let r = row(&v, id);
    assert_eq!((r.qty, r.unit), (None, None));
    assert_eq!(r.par.as_deref(), Some("1"));
    let ops = last_ops(&v);
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0]["unset"], serde_json::json!(["qty", "unit"]));
}

#[test]
fn an_edit_can_change_case_or_spacing_but_not_the_name() {
    let v = vault();
    let id = v.pantry_add("eggs").unwrap().id;
    let recased = PantryEdit {
        name: Some("Eggs".into()),
        ..PantryEdit::default()
    };
    assert!(v.pantry_edit(id, &recased).unwrap());
    assert_eq!(row(&v, id).name, "Eggs");
    let renamed = PantryEdit {
        name: Some("Milk".into()),
        ..PantryEdit::default()
    };
    assert!(v.pantry_edit(id, &renamed).is_err());
    assert_eq!(row(&v, id).name, "Eggs");
}

// FR-005

#[test]
fn readd_revives_in_one_batch_and_restore_keeps_details() {
    let v = vault();
    let id = with_qty(&v, "Eggs", "6");
    assert!(v.pantry_delete(id).unwrap());
    assert!(v.pantry_items(false).unwrap().is_empty());
    assert!(v.pantry_restore(id).unwrap());
    assert_eq!(
        row(&v, id).qty.as_deref(),
        Some("6"),
        "restore keeps details"
    );

    v.pantry_delete(id).unwrap();
    let before = txns(&v);
    let added = v.pantry_add("eggs").unwrap();
    assert_eq!((added.id, added.outcome), (id, PantryAddOutcome::Revived));
    assert_eq!(txns(&v), before + 1, "one change");
    let r = row(&v, id);
    assert_eq!(
        (r.name.as_str(), r.present, r.deleted),
        ("eggs", true, false)
    );
    assert_eq!((r.qty, r.unit), (None, None), "re-add clears details");
    let ops = last_ops(&v);
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0]["set"]["deleted"], false);
    assert_eq!(ops[0]["unset"], serde_json::json!(["qty", "unit"]));
}

#[test]
fn edits_need_a_live_item() {
    let v = vault();
    let id = v.pantry_add("Eggs").unwrap().id;
    v.pantry_delete(id).unwrap();
    assert!(v.pantry_set_present(id, false).is_err());
    assert!(v.pantry_edit(id, &PantryEdit::default()).is_err());
    assert!(v.pantry_rename(id, "Milk").is_err());
    assert!(v.pantry_set_present(Uuid::nil(), true).is_err());
}

// FR-009

#[test]
fn cooking_logging_importing_never_touch_pantry() {
    let v = vault();
    with_qty(&v, "Eggs", "6");
    let before = v.pantry_items(true).unwrap();
    let recipe = v
        .create_recipe("Crack @eggs{2} into a bowl.\n", Some("eggs"))
        .unwrap();
    v.log_cook(
        Uuid::now_v7(),
        recipe,
        &CookLogInput {
            started: "2026-12-01T18:00:00Z".into(),
            finished: "2026-12-01T18:20:00Z".into(),
            steps_done: Some(1),
            steps_total: Some(1),
            notes: None,
        },
    )
    .unwrap();
    v.import_recipe(
        &SourceKey::capture("Use @eggs{3}."),
        "Use @eggs{3}.\n",
        None,
        Some("Note"),
    )
    .unwrap();
    v.delete_recipe(recipe).unwrap();
    assert_eq!(v.pantry_items(true).unwrap(), before);
}

// FR-010

#[test]
fn each_action_is_one_change() {
    let v = vault();
    let one = |v: &Vault, act: &dyn Fn(&Vault)| {
        let before = txns(v);
        act(v);
        assert_eq!(txns(v), before + 1);
    };
    one(&v, &|v| {
        v.pantry_add("Eggs").unwrap();
    });
    let id = v.pantry_add("Eggs").unwrap().id;
    one(&v, &|v| {
        v.pantry_set_present(id, false).unwrap();
    });
    one(&v, &|v| {
        let edit = PantryEdit {
            qty: set("2"),
            unit: set("pcs"),
            ..PantryEdit::default()
        };
        v.pantry_edit(id, &edit).unwrap();
    });
    one(&v, &|v| {
        v.pantry_delete(id).unwrap();
    });
    one(&v, &|v| {
        v.pantry_restore(id).unwrap();
    });
    one(&v, &|v| {
        v.pantry_rename(id, "Free-range eggs").unwrap();
    });
    assert_eq!(
        last_ops(&v).len(),
        2,
        "a rename is a tombstone and a create"
    );
}

// D3-A

#[test]
fn rename_moves_state_and_details_to_a_new_name() {
    let v = vault();
    let id = with_qty(&v, "Eggs", "6");
    v.pantry_set_present(id, false).unwrap();
    let PantryRename::Renamed { id: new } = v.pantry_rename(id, "Free-range eggs").unwrap() else {
        panic!("not renamed")
    };
    assert_eq!(new, derive_eid(&["pantry", "free-range eggs"]));
    assert!(row(&v, id).deleted);
    let r = row(&v, new);
    assert_eq!(
        (r.name.as_str(), r.present, r.deleted),
        ("Free-range eggs", false, false)
    );
    assert_eq!(
        (r.qty.as_deref(), r.unit.as_deref()),
        (Some("6"), Some("pcs"))
    );
    let ops = last_ops(&v);
    assert_eq!(ops[0]["eid"], id.to_string());
    assert_eq!(ops[0]["set"], serde_json::json!({"deleted": true}));
    assert_eq!(ops[1]["eid"], new.to_string());
}

#[test]
fn rename_onto_a_deleted_name_revives_it_with_the_moved_values() {
    let v = vault();
    let target = v.pantry_add("Milk").unwrap().id;
    let edit = PantryEdit {
        qty: set("1"),
        par: set("2"),
        expiry: set("2026-12-20"),
        ..PantryEdit::default()
    };
    v.pantry_edit(target, &edit).unwrap();
    v.pantry_delete(target).unwrap();
    let source = with_qty(&v, "Oat milk", "3");
    v.pantry_set_present(source, false).unwrap();

    let before = txns(&v);
    assert_eq!(
        v.pantry_rename(source, "milk").unwrap(),
        PantryRename::Renamed { id: target }
    );
    assert_eq!(txns(&v), before + 1);
    let r = row(&v, target);
    assert_eq!(
        (r.name.as_str(), r.present, r.deleted),
        ("milk", false, false)
    );
    assert_eq!(
        (r.qty.as_deref(), r.unit.as_deref()),
        (Some("3"), Some("pcs"))
    );
    assert_eq!(
        (r.par, r.expiry),
        (None, None),
        "the destination's own extras are cleared"
    );
    assert!(row(&v, source).deleted);
}

#[test]
fn rename_onto_a_live_name_is_refused_and_writes_nothing() {
    let v = vault();
    let milk = v.pantry_add("Milk").unwrap().id;
    let oat = with_qty(&v, "Oat milk", "3");
    let before = (txns(&v), v.pantry_items(true).unwrap());
    assert_eq!(
        v.pantry_rename(oat, "MILK").unwrap(),
        PantryRename::TargetExists { id: milk }
    );
    assert_eq!((txns(&v), v.pantry_items(true).unwrap()), before);
}

#[test]
fn rename_to_the_same_name_only_changes_how_it_is_written() {
    let v = vault();
    let id = v.pantry_add("eggs").unwrap().id;
    assert_eq!(
        v.pantry_rename(id, " Eggs").unwrap(),
        PantryRename::Renamed { id }
    );
    assert_eq!(row(&v, id).name, " Eggs");
    assert_eq!(v.pantry_items(true).unwrap().len(), 1);
}

// FR-006 input, FR-011

#[test]
fn present_names_are_live_and_in_stock() {
    let v = vault();
    let eggs = v.pantry_add("Eggs").unwrap().id;
    let milk = v.pantry_add("Milk").unwrap().id;
    let salt = v.pantry_add("Salt").unwrap().id;
    v.pantry_set_present(milk, false).unwrap();
    v.pantry_delete(salt).unwrap();
    assert_eq!(
        v.pantry_present_names().unwrap(),
        vec![(eggs, "Eggs".to_owned())]
    );
}

// D2-A (FR-008)

#[test]
fn a_reviewed_update_applies_in_one_change() {
    let v = vault();
    let eggs = with_qty(&v, "Eggs", "6");
    let milk = v.pantry_add("Milk").unwrap().id;
    let salt = v.pantry_add("Salt").unwrap().id;
    let before = txns(&v);
    let changes = [
        PantryChange {
            id: eggs,
            seen_present: true,
            seen_qty: Some("6".into()),
            qty: set("2"),
        },
        PantryChange {
            id: milk,
            seen_present: true,
            seen_qty: None,
            qty: TextEdit::Keep,
        },
    ];
    assert_eq!(
        v.pantry_apply_update(&changes).unwrap(),
        PantryUpdate::Applied
    );
    assert_eq!(txns(&v), before + 1);
    let e = row(&v, eggs);
    assert_eq!((e.present, e.qty.as_deref()), (false, Some("2")));
    assert!(!row(&v, milk).present);
    assert!(row(&v, salt).present, "unselected items don't change");
}

#[test]
fn a_stale_update_writes_nothing() {
    let v = vault();
    let eggs = with_qty(&v, "Eggs", "6");
    let milk = v.pantry_add("Milk").unwrap().id;
    let reviewed = |qty: &str| {
        vec![
            PantryChange {
                id: milk,
                seen_present: true,
                seen_qty: None,
                qty: TextEdit::Keep,
            },
            PantryChange {
                id: eggs,
                seen_present: true,
                seen_qty: Some(qty.into()),
                qty: TextEdit::Clear,
            },
        ]
    };
    // The quantity changed after review.
    let edit = PantryEdit {
        qty: set("5"),
        ..PantryEdit::default()
    };
    v.pantry_edit(eggs, &edit).unwrap();
    let before = (txns(&v), v.pantry_items(true).unwrap());
    assert_eq!(
        v.pantry_apply_update(&reviewed("6")).unwrap(),
        PantryUpdate::Stale
    );
    assert_eq!((txns(&v), v.pantry_items(true).unwrap()), before);
    // The stock state changed.
    v.pantry_set_present(eggs, false).unwrap();
    assert_eq!(
        v.pantry_apply_update(&reviewed("5")).unwrap(),
        PantryUpdate::Stale
    );
    // The item was deleted.
    v.pantry_set_present(eggs, true).unwrap();
    v.pantry_delete(eggs).unwrap();
    let before = (txns(&v), v.pantry_items(true).unwrap());
    assert_eq!(
        v.pantry_apply_update(&reviewed("5")).unwrap(),
        PantryUpdate::Stale
    );
    assert_eq!((txns(&v), v.pantry_items(true).unwrap()), before);
    // Fresh values apply.
    v.pantry_restore(eggs).unwrap();
    assert_eq!(
        v.pantry_apply_update(&reviewed("5")).unwrap(),
        PantryUpdate::Applied
    );
    assert_eq!(row(&v, eggs).qty, None);
}

#[test]
fn an_update_naming_an_item_twice_is_refused() {
    let v = vault();
    let eggs = v.pantry_add("Eggs").unwrap().id;
    let change = PantryChange {
        id: eggs,
        seen_present: true,
        seen_qty: None,
        qty: TextEdit::Keep,
    };
    assert!(v.pantry_apply_update(&[change.clone(), change]).is_err());
    assert!(row(&v, eggs).present);
}

// FR-016 / T013: the typed API writes exactly the ops of the single-device
// fixtures (apart from op IDs and HLCs).

fn fixture_ops(json: &str) -> Vec<Value> {
    let f: Value = serde_json::from_str(json).unwrap();
    f["batches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            let ops: Vec<Value> = b["ops"].as_array().unwrap().iter().map(shape).collect();
            Value::Array(ops)
        })
        .collect()
}

fn shape(op: &Value) -> Value {
    let mut op = op.clone();
    let o = op.as_object_mut().unwrap();
    o.remove("id");
    o.remove("hlc");
    op
}

/// The pantry ops of each local transaction, in commit order.
fn api_ops(v: &Vault) -> Vec<Value> {
    v.outbox()
        .unwrap()
        .into_iter()
        .map(|e| {
            let ops: Vec<Value> = e
                .ops
                .iter()
                .map(|op| serde_json::from_slice::<Value>(&op.draft).unwrap())
                .filter(|op| op["entity"] == "pantry_item")
                .map(|op| shape(&op))
                .collect();
            Value::Array(ops)
        })
        .filter(|ops| !ops.as_array().unwrap().is_empty())
        .collect()
}

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!(
            "../../../tests/fixtures/pantry-ops/",
            $name,
            ".json"
        ))
    };
}

fn edit_qty_unit(v: &Vault, id: Uuid, qty: TextEdit, unit: TextEdit) {
    let edit = PantryEdit {
        qty,
        unit,
        ..PantryEdit::default()
    };
    assert!(v.pantry_edit(id, &edit).unwrap());
}

#[test]
fn the_api_writes_the_single_device_fixture_ops() {
    type Script = fn(&Vault);
    let cases: [(&str, &str, Script); 9] = [
        ("01", fixture!("01-create"), |v| {
            v.pantry_add("Eggs").unwrap();
        }),
        ("02", fixture!("02-edit-details"), |v| {
            let id = v.pantry_add("Eggs").unwrap().id;
            edit_qty_unit(v, id, set("6"), set("pcs"));
            edit_qty_unit(v, id, set("5"), TextEdit::Clear);
        }),
        ("03", fixture!("03-stock-change"), |v| {
            let id = v.pantry_add("Eggs").unwrap().id;
            v.pantry_set_present(id, false).unwrap();
        }),
        ("04", fixture!("04-clear-detail"), |v| {
            let id = v.pantry_add("Eggs").unwrap().id;
            let par = |par| PantryEdit {
                par,
                ..PantryEdit::default()
            };
            v.pantry_edit(id, &par(set("2"))).unwrap();
            v.pantry_edit(id, &par(TextEdit::Clear)).unwrap();
        }),
        ("05", fixture!("05-delete"), |v| {
            let id = v.pantry_add("Eggs").unwrap().id;
            v.pantry_delete(id).unwrap();
        }),
        ("06", fixture!("06-restore"), |v| {
            let id = v.pantry_add("Eggs").unwrap().id;
            edit_qty_unit(v, id, set("6"), TextEdit::Keep);
            v.pantry_delete(id).unwrap();
            v.pantry_restore(id).unwrap();
        }),
        ("07", fixture!("07-readd-deleted"), |v| {
            let id = v.pantry_add("Eggs").unwrap().id;
            edit_qty_unit(v, id, set("6"), set("pcs"));
            v.pantry_delete(id).unwrap();
            v.pantry_add("eggs").unwrap();
        }),
        ("08", fixture!("08-rename"), |v| {
            let id = v.pantry_add("Eggs").unwrap().id;
            edit_qty_unit(v, id, set("6"), TextEdit::Keep);
            v.pantry_rename(id, "Free-range eggs").unwrap();
        }),
        ("09", fixture!("09-rename-onto-deleted"), |v| {
            let milk = v.pantry_add("Milk").unwrap().id;
            let edit = PantryEdit {
                qty: set("1"),
                par: set("2"),
                ..PantryEdit::default()
            };
            v.pantry_edit(milk, &edit).unwrap();
            v.pantry_delete(milk).unwrap();
            let oat = v.pantry_add("Oat milk").unwrap().id;
            edit_qty_unit(v, oat, set("3"), set("pcs"));
            v.pantry_set_present(oat, false).unwrap();
            v.pantry_rename(oat, "milk").unwrap();
        }),
    ];
    for (name, json, script) in cases {
        let v = vault();
        script(&v);
        assert_eq!(api_ops(&v), fixture_ops(json), "fixture {name}");
    }
}
