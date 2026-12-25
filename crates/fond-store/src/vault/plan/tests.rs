use std::collections::HashMap;

use fond_core::plan::parse_date;
use serde_json::Value;

use super::super::Vault;
use super::*;

const TUE: &str = "2027-01-05";
const WED: &str = "2027-01-06";
const FRI: &str = "2027-01-08";
const SAT: &str = "2027-01-09";

fn vault() -> Vault {
    Vault::open_in_memory_for_tests()
}

fn d(text: &str) -> NaiveDate {
    parse_date(text).unwrap()
}

fn txns(v: &Vault) -> usize {
    v.outbox().unwrap().len()
}

fn recipe(v: &Vault, title: &str) -> Uuid {
    let text = format!("---\ntitle: {title}\n---\nMix @soy sauce{{1/2%cup}} and @garlic{{2}}.\n");
    v.create_recipe(&text, None).unwrap()
}

fn week(v: &Vault) -> PlanView {
    v.plan_entries(d("2027-01-03"), d(SAT)).unwrap()
}

/// "date meal" of each shown entry.
fn slots(v: &Vault) -> Vec<String> {
    let shown = |e: PlanRow| format!("{} {}", e.date, e.meal);
    week(v).entries.into_iter().map(shown).collect()
}

fn slot(date: &str, meal: &str) -> PlanSlot {
    PlanSlot {
        date: date.into(),
        meal: meal.into(),
    }
}

/// The kinds of entity each change since `from` wrote.
fn kinds_since(v: &Vault, from: usize) -> Vec<Vec<String>> {
    v.outbox()
        .unwrap()
        .iter()
        .skip(from)
        .map(|e| {
            e.ops
                .iter()
                .map(|op| serde_json::from_slice::<Value>(&op.draft).unwrap()["entity"].clone())
                .map(|kind| kind.as_str().unwrap().to_owned())
                .collect()
        })
        .collect()
}

// FR-001, FR-013

#[test]
fn the_first_add_creates_the_plan_and_later_adds_reuse_it() {
    let v = vault();
    let (adobo, rice) = (recipe(&v, "Adobo"), recipe(&v, "Rice"));
    let before = txns(&v);
    let first = v.plan_add(adobo, d(WED), Meal::Dinner).unwrap();
    assert_eq!(kinds_since(&v, before), [["meal_plan", "meal_entry"]]);
    // A side, and the same recipe again in the same meal.
    let side = v.plan_add(rice, d(WED), Meal::Dinner).unwrap();
    let again = v.plan_add(adobo, d(WED), Meal::Dinner).unwrap();
    v.plan_add(adobo, d(TUE), Meal::Breakfast).unwrap();
    assert_eq!(txns(&v), before + 4);

    let view = week(&v);
    assert_eq!(
        view.entries[1..],
        [(first, adobo), (side, rice), (again, adobo)].map(|(id, recipe)| PlanRow {
            id,
            date: WED.into(),
            meal: "dinner".into(),
            recipe,
        })
    );
    assert_eq!(view.entries[0].date, TUE);
    assert_eq!(
        view.titles,
        BTreeMap::from([(adobo, "Adobo".into()), (rice, "Rice".into())])
    );
    let plans: i64 = v
        .conn()
        .query_row("SELECT count(*) FROM meal_plans", [], |r| r.get(0))
        .unwrap();
    assert_eq!(plans, 1);
}

#[test]
fn an_unknown_recipe_or_a_date_with_no_stored_form_is_refused() {
    let v = vault();
    let adobo = recipe(&v, "Adobo");
    let gone = recipe(&v, "Gone");
    v.delete_recipe(gone).unwrap();
    let before = txns(&v);
    for bad in [gone, Uuid::now_v7()] {
        assert!(v.plan_add(bad, d(WED), Meal::Dinner).is_err());
    }
    assert!(v.plan_add(adobo, NaiveDate::MAX, Meal::Dinner).is_err());
    assert_eq!(txns(&v), before, "not even a plan was created");

    let id = v.plan_add(adobo, d(WED), Meal::Dinner).unwrap();
    assert!(v.plan_move(id, NaiveDate::MAX, Meal::Lunch).is_err());
    assert!(v.plan_move(Uuid::now_v7(), d(FRI), Meal::Lunch).is_err());
    assert!(v.plan_entries(d(SAT), d(TUE)).is_err());
    assert_eq!(slots(&v), ["2027-01-06 dinner"]);
}

#[test]
fn a_range_includes_both_ends_and_nothing_outside() {
    let v = vault();
    let adobo = recipe(&v, "Adobo");
    for date in ["2026-12-31", "2027-01-01", "2027-01-02", "2027-01-03"] {
        v.plan_add(adobo, d(date), Meal::Lunch).unwrap();
    }
    let dates = |from, to| -> Vec<String> {
        let view = v.plan_entries(d(from), d(to)).unwrap();
        view.entries.into_iter().map(|e| e.date).collect()
    };
    assert_eq!(
        dates("2027-01-01", "2027-01-02"),
        ["2027-01-01", "2027-01-02"]
    );
    assert_eq!(dates("2026-12-31", "2026-12-31"), ["2026-12-31"]);
}

#[test]
fn every_live_plan_is_one_calendar_and_adds_go_to_the_oldest() {
    let v = vault();
    let adobo = recipe(&v, "Adobo");
    v.plan_add(adobo, d(TUE), Meal::Dinner).unwrap();
    let plan_of = |id: Uuid| -> Uuid {
        let sql = "SELECT plan FROM meal_entries WHERE id = ?1";
        let plan: String = v
            .conn()
            .query_row(sql, [id.to_string()], |r| r.get(0))
            .unwrap();
        Uuid::parse_str(&plan).unwrap()
    };
    let first = plan_of(week(&v).entries[0].id);
    // As another device's plan arrives after sync, with a meal of its own.
    let text = |t: &str| FieldValue::Text(t.into());
    let second = v.put(PLAN, None, &[("name", text("Week 1"))], &[]).unwrap();
    let fields = [
        ("plan", text(&second.to_string())),
        ("date", text(WED)),
        ("meal", text("tea")),
        ("recipe", text(&adobo.to_string())),
    ];
    let tea = v.put(ENTRY, None, &fields, &[]).unwrap();
    assert_eq!(
        plan_of(v.plan_add(adobo, d(FRI), Meal::Snack).unwrap()),
        first
    );
    assert_eq!(
        slots(&v),
        ["2027-01-05 dinner", "2027-01-06 tea", "2027-01-08 snack"]
    );
    // Undo puts back a meal the app itself never writes.
    let was = v.plan_move(tea, d(SAT), Meal::Lunch).unwrap().unwrap();
    assert_eq!(was, slot(WED, "tea"));
    assert!(v.plan_move_back(tea, &was).unwrap());
    assert_eq!(slots(&v)[1], "2027-01-06 tea");

    v.delete_entity(PLAN, first).unwrap();
    assert_eq!(slots(&v), ["2027-01-06 tea"]);
    let id = v.plan_add(adobo, d(FRI), Meal::Snack).unwrap();
    assert_eq!(plan_of(id), second);
}

// FR-007, FR-008

#[test]
fn removed_entries_come_back_exactly_and_the_recipe_is_untouched() {
    let v = vault();
    let adobo = recipe(&v, "Adobo");
    let a = v.plan_add(adobo, d(TUE), Meal::Dinner).unwrap();
    let b = v.plan_add(adobo, d(WED), Meal::Lunch).unwrap();
    let before = (week(&v), v.recipe(adobo).unwrap());
    let n = txns(&v);
    assert_eq!(v.plan_remove(&[a, b, a, Uuid::now_v7()]).unwrap(), [a, b]);
    assert_eq!(txns(&v), n + 1);
    assert_eq!(week(&v), PlanView::default());
    assert!(v.plan_remove(&[a]).unwrap().is_empty());
    assert_eq!(v.plan_restore(&[a, b]).unwrap(), 2);
    assert_eq!(v.plan_restore(&[a, b]).unwrap(), 0);
    assert_eq!(txns(&v), n + 2, "repeats write nothing");
    assert_eq!((week(&v), v.recipe(adobo).unwrap()), before);
}

#[test]
fn a_deleted_recipes_entries_are_hidden_and_counted_until_it_is_restored() {
    let v = vault();
    let (adobo, stew) = (recipe(&v, "Adobo"), recipe(&v, "Stew"));
    v.plan_add(adobo, d(TUE), Meal::Dinner).unwrap();
    for date in [WED, FRI, "2027-01-20"] {
        v.plan_add(stew, d(date), Meal::Dinner).unwrap();
    }
    v.delete_recipe(stew).unwrap();
    let view = week(&v);
    assert_eq!(
        (view.entries.len(), view.hidden),
        (1, 2),
        "only this week's"
    );
    assert!(!view.titles.contains_key(&stew));
    v.restore_recipe(stew).unwrap();
    let view = week(&v);
    assert_eq!((view.entries.len(), view.hidden), (3, 0));
}

// FR-006

#[test]
fn a_move_writes_the_whole_slot_and_keeps_the_entry() {
    let v = vault();
    let adobo = recipe(&v, "Adobo");
    let id = v.plan_add(adobo, d(WED), Meal::Dinner).unwrap();
    let n = txns(&v);
    // Only the day changes, then only the meal: both fields are written.
    let day_only = v.plan_move(id, d(FRI), Meal::Dinner).unwrap();
    assert_eq!(day_only, Some(slot(WED, "dinner")));
    let meal_only = v.plan_move(id, d(FRI), Meal::Lunch).unwrap();
    assert_eq!(meal_only, Some(slot(FRI, "dinner")));
    for entry in v.outbox().unwrap().iter().skip(n) {
        assert_eq!(entry.ops.len(), 1);
        let op: Value = serde_json::from_slice(&entry.ops[0].draft).unwrap();
        let mut set: Vec<&String> = op["set"].as_object().unwrap().keys().collect();
        set.sort();
        assert_eq!(set, ["date", "meal"]);
    }
    assert_eq!(week(&v).entries[0].id, id);
    assert_eq!(slots(&v), ["2027-01-08 lunch"]);

    assert_eq!(v.plan_move(id, d(FRI), Meal::Lunch).unwrap(), None);
    assert_eq!(txns(&v), n + 2, "already there");

    let was = slot(WED, "dinner");
    assert!(v.plan_move_back(id, &was).unwrap());
    assert!(!v.plan_move_back(id, &was).unwrap());
    assert_eq!(slots(&v), ["2027-01-06 dinner"]);
    v.plan_remove(&[id]).unwrap();
    assert!(!v.plan_move_back(id, &slot(FRI, "lunch")).unwrap());
    assert!(v.plan_move(id, d(FRI), Meal::Lunch).is_err());
    assert_eq!(txns(&v), n + 4);
}

// FR-009, FR-012

fn item(recipe: Uuid, name: &str, qty: &str) -> PlanGroceryItem {
    PlanGroceryItem {
        recipe,
        item: GroceryNew {
            name: name.into(),
            qty: Some(qty.into()),
            unit: None,
        },
    }
}

/// The review of `recipes` from Tuesday to Saturday as the plan is now.
fn reviewed(v: &Vault, recipes: &[Uuid], items: Vec<PlanGroceryItem>) -> PlanGroceries {
    let entries = v.plan_entries(d(TUE), d(SAT)).unwrap().entries;
    PlanGroceries {
        from: d(TUE),
        to: d(SAT),
        recipes: recipes
            .iter()
            .map(|&id| PlannedRecipe {
                id,
                revision: v.recipe(id).unwrap().unwrap().displayed_rev,
                entries: entries
                    .iter()
                    .filter(|e| e.recipe == id)
                    .map(|e| e.id)
                    .collect(),
            })
            .collect(),
        items,
    }
}

#[test]
fn a_reviewed_week_joins_the_grocery_list_as_one_change() {
    let v = vault();
    let (adobo, soup) = (recipe(&v, "Adobo"), recipe(&v, "Soup"));
    v.pantry_add("garlic").unwrap();
    v.plan_add(adobo, d(TUE), Meal::Dinner).unwrap();
    v.plan_add(adobo, d(SAT), Meal::Dinner).unwrap();
    v.plan_add(soup, d(WED), Meal::Lunch).unwrap();
    let plan = week(&v);
    let n = txns(&v);
    let items = vec![
        item(adobo, "soy sauce", "1/2"),
        item(adobo, "soy sauce", "1/2"),
        item(soup, "garlic", "2"),
    ];
    let added = v
        .plan_add_to_groceries(&reviewed(&v, &[adobo, soup], items))
        .unwrap();
    let PlanGroceriesResult::Added { ids } = added else {
        panic!("{added:?}");
    };
    assert_eq!(
        kinds_since(&v, n),
        [[
            "grocery_list",
            "grocery_item",
            "grocery_item",
            "grocery_item"
        ]]
    );
    let list = v.grocery_items().unwrap().items;
    assert_eq!(list.iter().map(|i| i.id).collect::<Vec<_>>(), ids);
    let recipes: Vec<_> = list.iter().map(|i| i.recipe).collect();
    assert_eq!(recipes, [Some(adobo), Some(adobo), Some(soup)]);
    assert_eq!(week(&v), plan);

    // The list keeps what was added, whatever happens to the plan, and the
    // list's own Remove Recipe works on it.
    v.plan_remove(&plan.entries.iter().map(|e| e.id).collect::<Vec<_>>())
        .unwrap();
    assert_eq!(v.grocery_items().unwrap().items.len(), 3);
    assert_eq!(v.grocery_remove_recipe(adobo).unwrap().len(), 2);
}

#[test]
fn a_review_that_no_longer_matches_the_plan_writes_nothing() {
    type Change = fn(&Vault, Uuid, Uuid);
    let changes: [(&str, Change); 5] = [
        ("the recipe was edited", |v, adobo, _| {
            let base = v.recipe(adobo).unwrap().unwrap();
            let text = format!("{}\nServe.\n", base.text);
            v.save_recipe_text(adobo, base.displayed_rev, &text)
                .unwrap();
        }),
        ("the recipe was deleted", |v, adobo, _| {
            v.delete_recipe(adobo).unwrap();
        }),
        ("an entry was removed", |v, _, entry| {
            v.plan_remove(&[entry]).unwrap();
        }),
        ("an entry left the range", |v, _, entry| {
            v.plan_move(entry, d("2027-01-11"), Meal::Dinner).unwrap();
        }),
        ("another was planned", |v, adobo, _| {
            v.plan_add(adobo, d(FRI), Meal::Lunch).unwrap();
        }),
    ];
    for (what, change) in changes {
        let v = vault();
        let adobo = recipe(&v, "Adobo");
        let entry = v.plan_add(adobo, d(TUE), Meal::Dinner).unwrap();
        v.plan_add(adobo, d(SAT), Meal::Dinner).unwrap();
        let review = reviewed(&v, &[adobo], vec![item(adobo, "garlic", "2")]);
        change(&v, adobo, entry);
        let n = txns(&v);
        let got = v.plan_add_to_groceries(&review).unwrap();
        assert_eq!(got, PlanGroceriesResult::Stale, "{what}");
        assert_eq!(txns(&v), n, "{what}");
    }
}

#[test]
fn changes_that_do_not_affect_the_reviewed_recipes_are_not_stale() {
    let v = vault();
    let (adobo, soup) = (recipe(&v, "Adobo"), recipe(&v, "Soup"));
    let entry = v.plan_add(adobo, d(TUE), Meal::Dinner).unwrap();
    v.plan_add(soup, d(WED), Meal::Dinner).unwrap();
    // Soup is left out of the review.
    let review = reviewed(&v, &[adobo], vec![item(adobo, "garlic", "2")]);
    v.delete_recipe(soup).unwrap();
    v.plan_move(entry, d(FRI), Meal::Lunch).unwrap();
    v.plan_add(adobo, d("2027-01-12"), Meal::Dinner).unwrap();
    let got = v.plan_add_to_groceries(&review).unwrap();
    assert!(matches!(got, PlanGroceriesResult::Added { ids } if ids.len() == 1));
}

#[test]
fn a_bad_or_oversized_review_is_refused_whole() {
    let v = vault();
    let (adobo, soup) = (recipe(&v, "Adobo"), recipe(&v, "Soup"));
    v.plan_add(adobo, d(TUE), Meal::Dinner).unwrap();
    v.plan_add(soup, d(WED), Meal::Dinner).unwrap();
    let n = txns(&v);
    let refused = |items| v.plan_add_to_groceries(&reviewed(&v, &[adobo], items));
    assert!(refused(vec![item(soup, "garlic", "2")]).is_err());
    assert!(refused(vec![item(adobo, "garlic", "2"), item(adobo, " ", "")]).is_err());
    let many = vec![item(adobo, "extra virgin olive oil", "1 1/2"); 1500];
    assert!(matches!(refused(many), Err(StoreError::TooLarge { .. })));
    let none = refused(Vec::new()).unwrap();
    assert_eq!(none, PlanGroceriesResult::Added { ids: Vec::new() });
    assert_eq!(txns(&v), n);
    assert!(v.grocery_items().unwrap().items.is_empty());

    // A very full week fits: 14 recipes of 30 ingredients.
    let full = vec![item(adobo, "extra virgin olive oil", "1 1/2"); 420];
    let added = refused(full).unwrap();
    assert!(matches!(added, PlanGroceriesResult::Added { ids } if ids.len() == 420));
}

#[test]
fn plan_actions_write_only_the_plan() {
    let v = vault();
    let adobo = recipe(&v, "Adobo");
    v.pantry_add("garlic").unwrap();
    let grocery = GroceryNew {
        name: "garlic".into(),
        ..GroceryNew::default()
    };
    let list = v.grocery_add_from_recipe(adobo, &[grocery]).unwrap();
    let n = txns(&v);
    let id = v.plan_add(adobo, d(TUE), Meal::Dinner).unwrap();
    let was = v.plan_move(id, d(FRI), Meal::Lunch).unwrap().unwrap();
    v.plan_move_back(id, &was).unwrap();
    v.plan_remove(&[id]).unwrap();
    v.plan_restore(&[id]).unwrap();
    let kinds = kinds_since(&v, n);
    assert_eq!(kinds.len(), 5);
    assert!(kinds.iter().flatten().all(|k| k.starts_with("meal_")));

    let n = txns(&v);
    v.grocery_set_checked(&list, true).unwrap();
    v.grocery_clear_checked(&list, &[]).unwrap();
    assert!(
        kinds_since(&v, n)
            .iter()
            .flatten()
            .all(|k| k == "grocery_item")
    );
}

// FR-019: the typed API writes exactly the ops of the single-device fixtures,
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
                    o["eid"] = alias(&o["eid"]);
                    let set = o["set"].as_object_mut().unwrap();
                    for field in ["list", "plan", "recipe"] {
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
                entity.starts_with("meal_") || entity.starts_with("grocery_")
            })
            .collect()
    }))
}

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../../tests/fixtures/plan-ops/", $name, ".json"))
    };
}

#[test]
fn the_api_writes_the_single_device_fixture_ops() {
    const WED: &str = "2026-12-02";
    const THU: &str = "2026-12-03";
    const FRI: &str = "2026-12-04";
    const SAT: &str = "2026-12-05";
    fn dinner(v: &Vault) -> (Uuid, Uuid) {
        let adobo = recipe(v, "Adobo");
        (adobo, v.plan_add(adobo, d(WED), Meal::Dinner).unwrap())
    }
    type Script = fn(&Vault);
    let cases: [(&str, &str, Script); 6] = [
        ("01", fixture!("01-first-add"), |v| {
            dinner(v);
        }),
        ("02", fixture!("02-same-recipe-twice"), |v| {
            let (adobo, _) = dinner(v);
            v.plan_add(adobo, d(WED), Meal::Dinner).unwrap();
        }),
        ("03", fixture!("03-move"), |v| {
            let (_, id) = dinner(v);
            v.plan_move(id, d(FRI), Meal::Dinner).unwrap();
        }),
        ("04", fixture!("04-move-undo"), |v| {
            let (_, id) = dinner(v);
            let was = v.plan_move(id, d(FRI), Meal::Lunch).unwrap().unwrap();
            v.plan_move_back(id, &was).unwrap();
        }),
        ("05", fixture!("05-remove-undo"), |v| {
            let (_, id) = dinner(v);
            let removed = v.plan_remove(&[id]).unwrap();
            v.plan_restore(&removed).unwrap();
        }),
        ("06", fixture!("06-add-to-groceries"), |v| {
            let (adobo, first) = dinner(v);
            let second = v.plan_add(adobo, d(SAT), Meal::Dinner).unwrap();
            let soup = recipe(v, "Soup");
            let third = v.plan_add(soup, d(THU), Meal::Lunch).unwrap();
            let planned = |id, entries| PlannedRecipe {
                id,
                revision: v.recipe(id).unwrap().unwrap().displayed_rev,
                entries,
            };
            let buy = |recipe, name: &str, qty: &str, unit: &str| PlanGroceryItem {
                recipe,
                item: GroceryNew {
                    name: name.into(),
                    qty: Some(qty.into()),
                    unit: Some(unit.into()),
                },
            };
            let soy = buy(adobo, "soy sauce", "1/2", "cup");
            v.plan_add_to_groceries(&PlanGroceries {
                from: d(WED),
                to: d(SAT),
                recipes: vec![
                    planned(adobo, vec![second, first]),
                    planned(soup, vec![third]),
                ],
                items: vec![soy.clone(), soy, buy(soup, "garlic", "2", "cloves")],
            })
            .unwrap();
        }),
    ];
    for (name, json, script) in cases {
        let v = vault();
        script(&v);
        assert_eq!(api_shapes(&v), fixture_shapes(json), "fixture {name}");
    }
}
