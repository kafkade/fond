use std::collections::HashMap;

use serde_json::Value;
use uuid::Uuid;

use super::super::{TextEdit, Vault};
use super::*;

const ADOBO: &str = "---\ntitle: Adobo\n---\nMix @soy sauce{1/2%cup} and @garlic{6%cloves}.\n";

fn vault() -> Vault {
    Vault::open_in_memory_for_tests()
}

fn txns(v: &Vault) -> usize {
    v.outbox().unwrap().len()
}

fn new(name: &str, qty: &str, unit: &str) -> GroceryNew {
    GroceryNew {
        name: name.into(),
        qty: Some(qty.into()),
        unit: Some(unit.into()),
    }
}

fn add(v: &Vault, name: &str) -> Uuid {
    v.grocery_add(&new(name, "", "")).unwrap()
}

fn items(v: &Vault) -> Vec<GroceryRow> {
    v.grocery_items().unwrap().items
}

fn row(v: &Vault, id: Uuid) -> GroceryRow {
    items(v).into_iter().find(|r| r.id == id).unwrap()
}

fn names(v: &Vault) -> Vec<String> {
    items(v).into_iter().map(|r| r.name).collect()
}

fn recipe(v: &Vault, title: &str) -> Uuid {
    v.create_recipe(&ADOBO.replace("Adobo", title), None)
        .unwrap()
}

fn out_pantry(v: &Vault, name: &str) -> Uuid {
    let id = v.pantry_add(name).unwrap().id;
    v.pantry_set_present(id, false).unwrap();
    id
}

fn in_stock(v: &Vault, id: Uuid) -> bool {
    v.pantry_items(true)
        .unwrap()
        .into_iter()
        .any(|p| p.id == id && p.present)
}

// FR-001, FR-002

#[test]
fn the_first_add_creates_the_list_and_later_adds_reuse_it() {
    let v = vault();
    let milk = add(&v, "Milk");
    assert_eq!(txns(&v), 1, "the list and the item are one change");
    let r = row(&v, milk);
    assert_eq!((r.name.as_str(), r.checked), ("Milk", false));
    assert_eq!((r.qty, r.unit, r.recipe), (None, None, None));
    assert_eq!(r.aisle.as_deref(), Some("dairy_eggs"));

    let rice = v.grocery_add(&new("rice", "1 1/2 ", "Cups")).unwrap();
    let r2 = row(&v, rice);
    assert_eq!(r2.list, r.list);
    // As typed.
    assert_eq!(
        (r2.qty.as_deref(), r2.unit.as_deref()),
        (Some("1 1/2 "), Some("Cups"))
    );
    let (scope, owner): (String, Option<String>) = v
        .conn()
        .query_row(
            "SELECT scope, owner FROM grocery_items WHERE id = ?1",
            [milk.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((scope.as_str(), owner), ("household", None));
}

#[test]
fn an_empty_name_is_refused_and_writes_nothing() {
    let v = vault();
    let adobo = recipe(&v, "Adobo");
    let before = txns(&v);
    for name in ["", "  ", "\u{3000}\t"] {
        assert!(v.grocery_add(&new(name, "1", "")).is_err());
        let rows = [new("soy sauce", "", ""), new(name, "", "")];
        assert!(v.grocery_add_from_recipe(adobo, &rows).is_err());
    }
    assert_eq!(txns(&v), before);
    let milk = add(&v, "Milk");
    let edit = GroceryEdit {
        name: Some(" ".into()),
        ..GroceryEdit::default()
    };
    assert!(v.grocery_edit(milk, &edit).is_err());
    assert_eq!(names(&v), ["Milk"]);
}

#[test]
fn long_and_non_latin_names_are_kept_as_typed() {
    let v = vault();
    let long = "a".repeat(1000);
    for name in [long.as_str(), "Ψωμί", " 味噌 "] {
        assert_eq!(row(&v, add(&v, name)).name, name);
    }
}

#[test]
fn every_live_list_is_one_list_and_adds_go_to_the_oldest() {
    let v = vault();
    let first = row(&v, add(&v, "Milk")).list;
    // As another device's list arrives after sync.
    let name = [("name", FieldValue::Text("Groceries".into()))];
    let second = v.put(LIST, None, &name, &[]).unwrap();
    assert!(second > first);
    let fields = [
        ("list", FieldValue::Text(second.to_string())),
        ("name", FieldValue::Text("Lemons".into())),
        ("checked", FieldValue::Bool(false)),
    ];
    v.put(ITEM, None, &fields, &[]).unwrap();
    assert_eq!(row(&v, add(&v, "Eggs")).list, first);
    assert_eq!(names(&v), ["Milk", "Lemons", "Eggs"]);

    // A list deleted elsewhere hides its items; a new add uses a live one.
    v.delete_entity(LIST, first).unwrap();
    assert_eq!(names(&v), ["Lemons"]);
    assert_eq!(row(&v, add(&v, "Rice")).list, second);
}

#[test]
fn a_new_item_joins_its_lines_aisle_while_the_line_is_to_buy() {
    let v = vault();
    let first = add(&v, "Zhoug");
    assert_eq!(row(&v, first).aisle.as_deref(), Some("other"));
    assert_eq!(v.grocery_move(&[first], Aisle::Condiments).unwrap(), 1);
    let second = add(&v, " zhoug");
    assert_eq!(row(&v, second).aisle.as_deref(), Some("condiments"));
    // D5-A: once nothing is left to buy, the rule places the name again.
    v.grocery_set_checked(&[first, second], true).unwrap();
    assert_eq!(row(&v, add(&v, "zhoug")).aisle.as_deref(), Some("other"));
}

// FR-004, FR-005

#[test]
fn edits_keep_the_checked_state_and_aisle_and_need_a_live_item() {
    let v = vault();
    let id = v.grocery_add(&new("Milk", "2", "l")).unwrap();
    v.grocery_set_checked(&[id], true).unwrap();
    let edit = GroceryEdit {
        name: Some("Oat drink".into()),
        qty: TextEdit::Set("a carton".into()),
        unit: TextEdit::Set(String::new()),
    };
    assert!(v.grocery_edit(id, &edit).unwrap());
    let r = row(&v, id);
    assert_eq!((r.name.as_str(), r.checked), ("Oat drink", true));
    assert_eq!((r.qty.as_deref(), r.unit), (Some("a carton"), None));
    assert_eq!(r.aisle.as_deref(), Some("dairy_eggs"));

    let before = txns(&v);
    assert!(!v.grocery_edit(id, &edit).unwrap());
    v.grocery_delete(&[id]).unwrap();
    assert!(v.grocery_edit(id, &edit).is_err());
    assert!(v.grocery_edit(Uuid::now_v7(), &edit).is_err());
    assert_eq!(txns(&v), before + 1);
}

#[test]
fn line_actions_touch_only_seen_items_that_differ() {
    let v = vault();
    let (a, b, c) = (add(&v, "Milk"), add(&v, "milk"), add(&v, "MILK"));
    v.grocery_set_checked(&[b], true).unwrap();
    let before = txns(&v);
    // Unknown, repeated, and already-checked IDs are skipped.
    let seen = [a, a, b, Uuid::now_v7()];
    assert_eq!(v.grocery_set_checked(&seen, true).unwrap(), 1);
    assert!(row(&v, a).checked && row(&v, b).checked && !row(&v, c).checked);
    assert_eq!(v.grocery_set_checked(&seen, true).unwrap(), 0);
    assert_eq!(v.grocery_move(&[a], Aisle::DairyEggs).unwrap(), 0);
    assert_eq!(v.grocery_delete(&[a, b]).unwrap(), [a, b]);
    assert!(v.grocery_delete(&[a, b]).unwrap().is_empty());
    assert_eq!(v.grocery_set_checked(&[a], false).unwrap(), 0);
    assert_eq!(txns(&v), before + 2, "no-ops commit nothing");
}

#[test]
fn undo_brings_back_exactly_what_was_removed() {
    let v = vault();
    let milk = v.grocery_add(&new("Milk", "2", "l")).unwrap();
    let eggs = add(&v, "Eggs");
    v.grocery_set_checked(&[milk], true).unwrap();
    let before = {
        let r = row(&v, milk);
        (r.name, r.qty, r.unit, r.aisle, r.checked, r.list)
    };
    let removed = v.grocery_delete(&[milk]).unwrap();
    assert_eq!(names(&v), ["Eggs"]);
    assert_eq!(v.grocery_restore(&removed).unwrap(), 1);
    let r = row(&v, milk);
    assert_eq!((r.name, r.qty, r.unit, r.aisle, r.checked, r.list), before);
    assert_eq!(v.grocery_restore(&[milk, eggs, Uuid::now_v7()]).unwrap(), 0);
}

#[test]
fn clear_removes_only_seen_items_that_are_still_checked() {
    let v = vault();
    let ids: Vec<Uuid> = ["Milk", "Eggs", "Rice", "Tea"].map(|n| add(&v, n)).to_vec();
    v.grocery_set_checked(&ids[..3], true).unwrap();
    // Eggs was unchecked again, and Rice was checked without being seen.
    v.grocery_set_checked(&ids[1..2], false).unwrap();
    let before = txns(&v);
    assert_eq!(
        v.grocery_clear_checked(&ids[..2], &[]).unwrap(),
        GroceryClear::Cleared { ids: vec![ids[0]] }
    );
    assert_eq!(names(&v), ["Eggs", "Rice", "Tea"]);
    assert_eq!(txns(&v), before + 1);
    assert_eq!(
        v.grocery_clear_checked(&ids[..2], &[]).unwrap(),
        GroceryClear::Cleared { ids: vec![] }
    );
    assert_eq!(txns(&v), before + 1);
}

// FR-007, FR-009

#[test]
fn a_recipes_items_are_added_and_removed_together() {
    let v = vault();
    let (adobo, stew) = (recipe(&v, "Adobo"), recipe(&v, "Stew"));
    let by_hand = add(&v, "Garlic");
    let before = txns(&v);
    let rows = [new("soy sauce", "1/2", "cup"), new("garlic", "6", "cloves")];
    let ids = v.grocery_add_from_recipe(adobo, &rows).unwrap();
    assert_eq!(txns(&v), before + 1);
    assert!(ids.iter().all(|id| row(&v, *id).recipe == Some(adobo)));
    assert_eq!(row(&v, ids[0]).qty.as_deref(), Some("1/2"));
    let titles = v.grocery_items().unwrap().titles;
    assert_eq!(titles, BTreeMap::from([(adobo, "Adobo".to_owned())]));
    let other = v
        .grocery_add_from_recipe(stew, &[new("garlic", "2", "cloves")])
        .unwrap();

    assert_eq!(v.grocery_remove_recipe(adobo).unwrap(), ids);
    let left: Vec<Uuid> = items(&v).iter().map(|r| r.id).collect();
    assert_eq!(left, [by_hand, other[0]]);
    assert_eq!(txns(&v), before + 3);
    assert!(v.grocery_remove_recipe(adobo).unwrap().is_empty());
    assert!(v.grocery_add_from_recipe(adobo, &[]).unwrap().is_empty());
    assert_eq!(txns(&v), before + 3);
}

// US2 scenario 6: the list keeps what was added, not the recipe's current text.
#[test]
fn editing_a_recipe_leaves_its_items_on_the_list_as_added() {
    let v = vault();
    let adobo = recipe(&v, "Adobo");
    let ids = v
        .grocery_add_from_recipe(adobo, &[new("soy sauce", "1/2", "cup")])
        .unwrap();
    let base = v.recipe(adobo).unwrap().unwrap().displayed_rev;
    let edited = ADOBO.replace("@soy sauce{1/2%cup}", "@tamari{2%tbsp}");
    v.save_recipe_text(adobo, base, &edited).unwrap();
    assert_ne!(v.recipe(adobo).unwrap().unwrap().displayed_rev, base);

    let item = row(&v, ids[0]);
    assert_eq!(
        (
            item.name.as_str(),
            item.qty.as_deref(),
            item.unit.as_deref()
        ),
        ("soy sauce", Some("1/2"), Some("cup"))
    );
    assert_eq!(item.recipe, Some(adobo));
}

#[test]
fn a_deleted_recipe_refuses_adds_and_hides_its_items_until_restored() {
    let v = vault();
    let adobo = recipe(&v, "Adobo");
    add(&v, "Milk");
    let rows = [new("soy sauce", "", ""), new("garlic", "", "")];
    v.grocery_add_from_recipe(adobo, &rows).unwrap();
    v.delete_recipe(adobo).unwrap();
    let view = v.grocery_items().unwrap();
    assert_eq!((view.items.len(), view.hidden), (1, 2));

    let before = txns(&v);
    assert!(v.grocery_add_from_recipe(adobo, &rows).is_err());
    assert!(v.grocery_add_from_recipe(Uuid::now_v7(), &rows).is_err());
    assert_eq!(txns(&v), before);

    v.restore_recipe(adobo).unwrap();
    let view = v.grocery_items().unwrap();
    assert_eq!((view.items.len(), view.hidden), (3, 0));
}

// FR-010, SC-010

#[test]
fn restock_candidates_are_out_of_stock_matches_of_checked_items() {
    let v = vault();
    let milk = out_pantry(&v, "Milk");
    let oil = out_pantry(&v, "olive oil");
    v.pantry_add("Eggs").unwrap();
    let gone = out_pantry(&v, "Rice");
    v.pantry_delete(gone).unwrap();
    let ids: Vec<Uuid> = [
        "milk",
        "MILK",
        "extra virgin olive oil",
        "eggs",
        "rice",
        "tea",
    ]
    .map(|n| add(&v, n))
    .to_vec();
    v.grocery_set_checked(&ids, true).unwrap();
    v.grocery_set_checked(&ids[1..2], false).unwrap();
    let before = txns(&v);
    let found: Vec<(Uuid, Vec<Uuid>)> = v
        .grocery_restock_candidates(&ids)
        .unwrap()
        .into_iter()
        .map(|c| (c.pantry.id, c.items))
        .collect();
    assert_eq!(found, [(milk, vec![ids[0]]), (oil, vec![ids[2]])]);
    assert_eq!(txns(&v), before);
}

#[test]
fn a_confirmed_restock_is_saved_with_the_clear() {
    let v = vault();
    let (milk, tea) = (out_pantry(&v, "Milk"), out_pantry(&v, "Tea"));
    let ids = [add(&v, "Milk"), add(&v, "Tea")];
    v.grocery_set_checked(&ids, true).unwrap();
    let before = txns(&v);
    assert_eq!(
        v.grocery_clear_checked(&ids, &[milk, milk]).unwrap(),
        GroceryClear::Cleared { ids: ids.to_vec() }
    );
    assert_eq!(txns(&v), before + 1);
    assert!(in_stock(&v, milk) && !in_stock(&v, tea));
    // Undo brings the items back and leaves the pantry alone.
    assert_eq!(v.grocery_restore(&ids).unwrap(), 2);
    assert!(in_stock(&v, milk));
}

#[test]
fn a_stale_restock_writes_nothing() {
    let v = vault();
    let (milk, tea) = (out_pantry(&v, "Milk"), out_pantry(&v, "Tea"));
    let ids = [add(&v, "Milk"), add(&v, "Tea")];
    v.grocery_set_checked(&ids, true).unwrap();
    v.pantry_set_present(tea, true).unwrap();
    let before = txns(&v);
    let stale = |restock: &[Uuid]| {
        assert_eq!(
            v.grocery_clear_checked(&ids, restock).unwrap(),
            GroceryClear::Stale
        );
    };
    stale(&[milk, tea]);
    stale(&[milk, Uuid::now_v7()]);
    assert_eq!((items(&v).len(), txns(&v)), (2, before));
    v.pantry_delete(milk).unwrap();
    stale(&[milk]);
    assert_eq!((items(&v).len(), txns(&v)), (2, before + 1));
}

#[test]
fn no_other_grocery_action_touches_the_pantry() {
    let v = vault();
    out_pantry(&v, "Milk");
    let adobo = recipe(&v, "Adobo");
    let pantry = v.pantry_items(true).unwrap();
    let milk = add(&v, "Milk");
    let edit = GroceryEdit {
        qty: TextEdit::Set("2".into()),
        ..GroceryEdit::default()
    };
    v.grocery_edit(milk, &edit).unwrap();
    v.grocery_move(&[milk], Aisle::Frozen).unwrap();
    v.grocery_set_checked(&[milk], true).unwrap();
    v.grocery_clear_checked(&[milk], &[]).unwrap();
    v.grocery_restore(&[milk]).unwrap();
    v.grocery_delete(&[milk]).unwrap();
    v.grocery_add_from_recipe(adobo, &[new("milk", "", "")])
        .unwrap();
    v.grocery_remove_recipe(adobo).unwrap();
    assert_eq!(v.pantry_items(true).unwrap(), pantry);
}

// FR-017: the typed API writes exactly the ops of the single-device fixtures,
// apart from op IDs, HLCs, and the random entity IDs (named by first use).

fn shapes(batches: impl Iterator<Item = Vec<Value>>) -> Vec<Value> {
    let mut aliases: HashMap<String, String> = HashMap::new();
    let mut alias = |id: &Value| {
        let n = aliases.len();
        let id = id.as_str().unwrap().to_owned();
        Value::String(aliases.entry(id).or_insert(format!("#{n}")).clone())
    };
    batches
        .map(|ops| {
            ops.into_iter()
                .map(|mut op| {
                    let o = op.as_object_mut().unwrap();
                    o.remove("id");
                    o.remove("hlc");
                    if o["entity"] != "pantry_item" {
                        o["eid"] = alias(&o["eid"]);
                    }
                    let set = o["set"].as_object_mut().unwrap();
                    for field in ["list", "recipe"] {
                        if let Some(id) = set.get_mut(field) {
                            *id = alias(id);
                        }
                    }
                    op
                })
                .collect::<Vec<_>>()
        })
        .filter(|ops| !ops.is_empty())
        .map(Value::Array)
        .collect()
}

fn fixture_shapes(json: &str) -> Vec<Value> {
    let f: Value = serde_json::from_str(json).unwrap();
    let batches = f["batches"].as_array().unwrap().clone();
    shapes(
        batches
            .into_iter()
            .map(|b| b["ops"].as_array().unwrap().clone()),
    )
}

fn api_shapes(v: &Vault) -> Vec<Value> {
    shapes(v.outbox().unwrap().into_iter().map(|e| {
        e.ops
            .iter()
            .map(|op| serde_json::from_slice::<Value>(&op.draft).unwrap())
            .filter(|op| {
                let entity = op["entity"].as_str().unwrap_or("");
                entity.starts_with("grocery_") || entity == "pantry_item"
            })
            .collect()
    }))
}

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!(
            "../../../tests/fixtures/grocery-ops/",
            $name,
            ".json"
        ))
    };
}

#[test]
fn the_api_writes_the_single_device_fixture_ops() {
    type Script = fn(&Vault);
    let cases: [(&str, &str, Script); 9] = [
        ("01", fixture!("01-first-add"), |v| {
            add(v, "Milk");
        }),
        ("02", fixture!("02-edit"), |v| {
            let id = add(v, "Milk");
            let edit = |name: Option<&str>, qty: &str, unit| GroceryEdit {
                name: name.map(str::to_owned),
                qty: TextEdit::Set(qty.into()),
                unit,
            };
            v.grocery_edit(id, &edit(None, "2", TextEdit::Set("l".into())))
                .unwrap();
            v.grocery_edit(id, &edit(Some("Whole milk"), "3", TextEdit::Clear))
                .unwrap();
        }),
        ("03", fixture!("03-check-uncheck"), |v| {
            let id = add(v, "Milk");
            v.grocery_set_checked(&[id], true).unwrap();
            v.grocery_set_checked(&[id], false).unwrap();
        }),
        ("04", fixture!("04-move-line"), |v| {
            let ids = [
                add(v, "Zhoug"),
                v.grocery_add(&new("zhoug", "2", "")).unwrap(),
            ];
            v.grocery_move(&ids, Aisle::Condiments).unwrap();
        }),
        ("05", fixture!("05-delete-undo"), |v| {
            let id = v.grocery_add(&new("Lemons", "2", "")).unwrap();
            let removed = v.grocery_delete(&[id]).unwrap();
            v.grocery_restore(&removed).unwrap();
        }),
        ("06", fixture!("06-clear-checked"), |v| {
            let ids = ["Milk", "Lemons", "Coffee"].map(|n| add(v, n));
            v.grocery_set_checked(&ids[..2], true).unwrap();
            v.grocery_clear_checked(&ids, &[]).unwrap();
        }),
        ("07", fixture!("07-clear-with-restock"), |v| {
            let milk = out_pantry(v, "Milk");
            let id = add(v, "Milk");
            v.grocery_set_checked(&[id], true).unwrap();
            v.grocery_clear_checked(&[id], &[milk]).unwrap();
        }),
        ("08", fixture!("08-add-from-recipe"), |v| {
            let adobo = recipe(v, "Adobo");
            let rows = [new("soy sauce", "1/2", "cup"), new("bay leaves", "3", "")];
            v.grocery_add_from_recipe(adobo, &rows).unwrap();
        }),
        ("09", fixture!("09-remove-recipe"), |v| {
            let (adobo, stew) = (recipe(v, "Adobo"), recipe(v, "Stew"));
            add(v, "Onion");
            let rows = [new("onion", "1", ""), new("garlic", "6", "cloves")];
            v.grocery_add_from_recipe(adobo, &rows).unwrap();
            v.grocery_add_from_recipe(stew, &[new("onion", "2", "")])
                .unwrap();
            v.grocery_remove_recipe(adobo).unwrap();
        }),
    ];
    for (name, json, script) in cases {
        let v = vault();
        script(&v);
        assert_eq!(api_shapes(&v), fixture_shapes(json), "fixture {name}");
    }
}
