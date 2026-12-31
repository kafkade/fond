//! Meal planning through the FFI (#191): the week, adding, moving, removing,
//! and the week's grocery review, on a keyed vault.

#![cfg(feature = "sqlcipher")]

use std::sync::Arc;

use fond_ffi::{
    FondError, FondVault, GroceryNewDto, GroceryReviewOutcomeDto, MealDto, PlanChoiceDto,
    PlanGroceriesDto, PlanReviewDto, PlanReviewProblemDto, PlanReviewSectionDto, PlanWeekDto,
    ScaleFactorDto,
};
use tempfile::TempDir;

const ADOBO: &str = "---\ntitle: Adobo\nservings: 4\n---\nMix @soy sauce{1/2%cup}, \
    @white vinegar{1/2%cup}, and @garlic{6%cloves}. Add @chicken thighs{2%lbs}. \
    Serve over @steamed rice{} with @?green onions{2}.\n";
const STEW: &str = "---\ntitle: Bean stew\nservings: 2\n---\nSoften @garlic{2%cloves} \
    and @onion{1}. Add @beans{400%g}.\n";
const TOAST: &str = "---\ntitle: Toast\n---\nToast the bread.\n";

// 2027-01-04 is a Monday.
const MON: &str = "2027-01-04";
const SUNDAY: u8 = 1;
const MONDAY: u8 = 2;

fn open() -> (TempDir, Arc<FondVault>) {
    let dir = TempDir::new().unwrap();
    let vault = FondVault::open(dir.path().to_string_lossy().into_owned(), vec![9; 32]).unwrap();
    (dir, vault)
}

fn recipe(v: &FondVault, text: &str) -> String {
    v.create_recipe(text.into(), None).unwrap()
}

fn plan(v: &FondVault, recipe: &str, date: &str, meal: MealDto) -> String {
    v.plan_add(recipe.into(), date.into(), meal).unwrap()
}

/// `(date, meal key, titles)` of every meal with entries.
fn planned(week: &PlanWeekDto) -> Vec<(String, String, Vec<String>)> {
    week.days
        .iter()
        .flat_map(|d| {
            d.meals.iter().filter(|m| !m.entries.is_empty()).map(|m| {
                (
                    d.date.clone(),
                    m.key.clone(),
                    m.entries.iter().map(|e| e.title.clone()).collect(),
                )
            })
        })
        .collect()
}

fn week(v: &FondVault) -> PlanWeekDto {
    v.plan_week(MON.into(), MONDAY).unwrap()
}

fn review(v: &FondVault, choices: Vec<PlanChoiceDto>) -> PlanReviewDto {
    v.plan_grocery_review(MON.into(), "2027-01-10".into(), choices)
        .unwrap()
}

fn choice(recipe: &str, included: Option<bool>, servings: Option<u32>) -> PlanChoiceDto {
    PlanChoiceDto {
        recipe: recipe.into(),
        included,
        servings,
    }
}

/// `(section, name, quantity, selected)` of each line.
fn lines(r: &PlanReviewDto) -> Vec<(PlanReviewSectionDto, String, Option<String>, bool)> {
    r.lines
        .iter()
        .map(|l| (l.section, l.name.clone(), l.quantity.clone(), l.selected))
        .collect()
}

fn in_stock(v: &FondVault, name: &str) {
    v.pantry_add(name.into()).unwrap();
}

// T013: the week

#[test]
fn the_week_has_seven_days_four_meals_and_its_neighbours() {
    let (_dir, v) = open();
    let adobo = recipe(&v, ADOBO);
    let stew = recipe(&v, STEW);
    plan(&v, &adobo, "2027-01-06", MealDto::Dinner);
    plan(&v, &stew, "2027-01-06", MealDto::Dinner);
    plan(&v, &stew, "2027-01-10", MealDto::Lunch);
    plan(&v, &adobo, "2027-01-11", MealDto::Dinner); // the next week

    let w = week(&v);
    let dates: Vec<&str> = w.days.iter().map(|d| d.date.as_str()).collect();
    assert_eq!(
        dates,
        [
            "2027-01-04",
            "2027-01-05",
            "2027-01-06",
            "2027-01-07",
            "2027-01-08",
            "2027-01-09",
            "2027-01-10"
        ]
    );
    for day in &w.days {
        let meals: Vec<Option<MealDto>> = day.meals.iter().map(|m| m.meal).collect();
        assert_eq!(
            meals,
            [
                Some(MealDto::Breakfast),
                Some(MealDto::Lunch),
                Some(MealDto::Dinner),
                Some(MealDto::Snack)
            ]
        );
    }
    assert_eq!(
        planned(&w),
        [
            (
                "2027-01-06".into(),
                "dinner".into(),
                vec!["Adobo".into(), "Bean stew".into()]
            ),
            (
                "2027-01-10".into(),
                "lunch".into(),
                vec!["Bean stew".into()]
            ),
        ]
    );
    assert_eq!(w.previous.as_deref(), Some("2026-12-28"));
    assert_eq!(w.next.as_deref(), Some("2027-01-11"));
    assert_eq!(w.hidden, 0);

    // The same day in a week that starts on Sunday.
    let sunday = v.plan_week("2027-01-06".into(), SUNDAY).unwrap();
    assert_eq!(sunday.days[0].date, "2027-01-03");
    assert_eq!(sunday.days[6].date, "2027-01-09");
    assert_eq!(planned(&sunday).len(), 1);
}

#[test]
fn a_deleted_recipes_entries_are_counted_until_it_is_restored() {
    let (_dir, v) = open();
    let adobo = recipe(&v, ADOBO);
    plan(&v, &adobo, "2027-01-05", MealDto::Dinner);
    plan(&v, &adobo, "2027-01-07", MealDto::Lunch);
    assert!(v.delete_recipe(adobo.clone()).unwrap());
    let w = week(&v);
    assert!(planned(&w).is_empty());
    assert_eq!(w.hidden, 2);
    v.restore_recipe(adobo).unwrap();
    let w = week(&v);
    assert_eq!(planned(&w).len(), 2);
    assert_eq!(w.hidden, 0);
}

#[test]
fn add_remove_and_restore_change_only_what_they_name() {
    let (_dir, v) = open();
    let adobo = recipe(&v, ADOBO);
    let first = plan(&v, &adobo, "2027-01-05", MealDto::Dinner);
    let second = plan(&v, &adobo, "2027-01-05", MealDto::Dinner);
    assert_eq!(
        planned(&week(&v))[0].2.len(),
        2,
        "the same recipe twice in a meal"
    );

    assert_eq!(
        v.plan_remove(vec![first.clone()]).unwrap(),
        std::slice::from_ref(&first)
    );
    assert!(v.plan_remove(vec![first.clone()]).unwrap().is_empty());
    let left: Vec<String> = week(&v).days[1].meals[2]
        .entries
        .iter()
        .map(|e| e.id.clone())
        .collect();
    assert_eq!(left, [second]);
    assert_eq!(v.plan_restore(vec![first.clone()]).unwrap(), 1);
    assert_eq!(v.plan_restore(vec![first]).unwrap(), 0);
    assert_eq!(planned(&week(&v))[0].2.len(), 2);
}

#[test]
fn bad_dates_ids_and_weekdays_are_refused() {
    let (_dir, v) = open();
    let adobo = recipe(&v, ADOBO);
    assert!(bad(v.plan_week("2027-02-30".into(), MONDAY)));
    assert!(bad(v.plan_week("4 Jan 2027".into(), MONDAY)));
    assert!(bad(v.plan_week(MON.into(), 0)));
    assert!(bad(v.plan_week(MON.into(), 8)));
    assert!(bad(v.plan_add(
        adobo.clone(),
        "2027-1-4".into(),
        MealDto::Lunch
    )));
    assert!(bad(v.plan_add(
        "not-an-id".into(),
        MON.into(),
        MealDto::Lunch
    )));
    assert!(bad(v.plan_grocery_review(
        "2027-01-10".into(),
        MON.into(),
        vec![]
    )));
    assert!(bad(v.plan_grocery_review(
        MON.into(),
        "2027-01-10".into(),
        vec![choice(&adobo, None, Some(0))]
    )));
    assert!(matches!(
        v.plan_add(uuid::Uuid::now_v7().to_string(), MON.into(), MealDto::Lunch),
        Err(FondError::RecordNotFound { .. })
    ));
    assert!(planned(&week(&v)).is_empty());
}

fn bad<T>(r: Result<T, FondError>) -> bool {
    matches!(r, Err(FondError::InvalidArgument { .. }))
}

// T033: moving

#[test]
fn a_move_keeps_the_entry_and_undo_puts_it_back() {
    let (_dir, v) = open();
    let adobo = recipe(&v, ADOBO);
    let id = plan(&v, &adobo, "2027-01-05", MealDto::Dinner);

    let was = v
        .plan_move(id.clone(), "2027-01-12".into(), MealDto::Lunch)
        .unwrap()
        .expect("moved");
    assert_eq!(
        (was.date.as_str(), was.meal.as_str()),
        ("2027-01-05", "dinner")
    );
    assert!(planned(&week(&v)).is_empty());
    let next = v.plan_week("2027-01-12".into(), MONDAY).unwrap();
    assert_eq!(next.days[1].meals[1].entries[0].id, id);
    assert!(
        v.plan_move(id.clone(), "2027-01-12".into(), MealDto::Lunch)
            .unwrap()
            .is_none(),
        "already there"
    );

    assert!(v.plan_move_back(id.clone(), was.clone()).unwrap());
    assert!(
        !v.plan_move_back(id.clone(), was.clone()).unwrap(),
        "already back"
    );
    assert_eq!(week(&v).days[1].meals[2].entries[0].id, id);

    v.plan_move(id.clone(), MON.into(), MealDto::Snack).unwrap();
    v.plan_remove(vec![id.clone()]).unwrap();
    assert!(!v.plan_move_back(id, was).unwrap(), "removed meanwhile");
}

// T024: the week's grocery review

#[test]
fn a_one_recipe_week_reviews_like_the_recipe_itself() {
    let (_dir, v) = open();
    let adobo = recipe(&v, ADOBO);
    in_stock(&v, "Rice");
    plan(&v, &adobo, "2027-01-06", MealDto::Dinner);

    for (servings, scale) in [
        (None, None),
        (Some(6), Some(ScaleFactorDto::ToServings { servings: 6 })),
    ] {
        let week = review(
            &v,
            servings
                .map(|s| vec![choice(&adobo, None, Some(s))])
                .unwrap_or_default(),
        );
        let GroceryReviewOutcomeDto::Review { revision, rows } =
            v.grocery_review(adobo.clone(), None, scale, false).unwrap()
        else {
            panic!("no single review")
        };
        assert_eq!(week.recipes[0].revision, revision);
        assert_eq!(week.recipes[0].servings, Some(servings.unwrap_or(4)));
        assert_eq!(week.recipes[0].base_servings, Some(4));
        let mut from_week: Vec<_> = week
            .lines
            .iter()
            .flat_map(|l| {
                l.items
                    .iter()
                    .map(move |i| (i.name.clone(), i.qty.clone(), i.unit.clone(), l.selected))
            })
            .collect();
        let mut single: Vec<_> = rows
            .iter()
            .map(|r| (r.name.clone(), r.qty.clone(), r.unit.clone(), r.selected))
            .collect();
        from_week.sort();
        single.sort();
        assert_eq!(from_week, single, "servings {servings:?}");
    }
}

#[test]
fn lines_are_sorted_into_sections_and_only_what_to_buy_starts_selected() {
    let (_dir, v) = open();
    let adobo = recipe(&v, ADOBO);
    in_stock(&v, "Rice");
    plan(&v, &adobo, "2027-01-06", MealDto::Dinner);
    let r = review(&v, vec![]);
    use PlanReviewSectionDto::*;
    let sections: Vec<(PlanReviewSectionDto, String, bool)> = lines(&r)
        .into_iter()
        .map(|(s, n, _, sel)| (s, n, sel))
        .collect();
    assert_eq!(
        sections.iter().filter(|(s, ..)| *s == ToBuy).count(),
        4,
        "soy sauce, vinegar, garlic, chicken: {sections:?}"
    );
    assert!(
        sections
            .iter()
            .filter(|(s, ..)| *s == ToBuy)
            .all(|(.., sel)| *sel)
    );
    assert_eq!(sections.iter().filter(|(s, ..)| *s != ToBuy).count(), 2);
    assert!(sections.contains(&(InPantry, "steamed rice".into(), false)));
    assert!(sections.contains(&(Optional, "green onions".into(), false)));
    let rice = r.lines.iter().find(|l| l.section == InPantry).unwrap();
    assert_eq!(rice.matched_name.as_deref(), Some("Rice"));
    // Sections in order.
    let order: Vec<_> = r.lines.iter().map(|l| l.section).collect();
    let mut sorted = order.clone();
    sorted.sort_by_key(|s| match s {
        ToBuy => 0,
        InPantry => 1,
        Optional => 2,
    });
    assert_eq!(order, sorted);
}

#[test]
fn a_recipe_planned_twice_adds_twice_and_lines_combine_across_recipes() {
    let (_dir, v) = open();
    let adobo = recipe(&v, ADOBO);
    let stew = recipe(&v, STEW);
    let first = plan(&v, &adobo, "2027-01-05", MealDto::Dinner);
    let second = plan(&v, &adobo, "2027-01-08", MealDto::Dinner);
    plan(&v, &stew, "2027-01-07", MealDto::Lunch);
    let r = review(&v, vec![]);
    let adobo_r = r.recipes.iter().find(|x| x.id == adobo).unwrap();
    assert_eq!(adobo_r.entries, [first, second]);
    let line = |name: &str| r.lines.iter().find(|l| l.name == name).unwrap();
    assert_eq!(line("chicken thighs").quantity.as_deref(), Some("4 lbs"));
    assert_eq!(line("chicken thighs").items.len(), 2);
    let garlic = line("garlic");
    assert_eq!(garlic.quantity.as_deref(), Some("14 cloves"));
    let credited: Vec<&str> = garlic.recipes.iter().map(|x| x.title.as_str()).collect();
    assert_eq!(credited, ["Adobo", "Bean stew"]);
    // Recipes in the order first planned.
    let order: Vec<&str> = r.recipes.iter().map(|x| x.title.as_str()).collect();
    assert_eq!(order, ["Adobo", "Bean stew"]);
}

#[test]
fn a_recipe_already_on_the_list_starts_left_out_and_can_be_included() {
    let (_dir, v) = open();
    let adobo = recipe(&v, ADOBO);
    let stew = recipe(&v, STEW);
    plan(&v, &adobo, "2027-01-05", MealDto::Dinner);
    plan(&v, &stew, "2027-01-06", MealDto::Dinner);
    v.grocery_add_from_recipe(
        stew.clone(),
        vec![GroceryNewDto {
            name: "beans".into(),
            qty: None,
            unit: None,
        }],
    )
    .unwrap();
    v.grocery_add(GroceryNewDto {
        name: "Garlic".into(),
        qty: None,
        unit: None,
    })
    .unwrap();

    let r = review(&v, vec![]);
    let s = r.recipes.iter().find(|x| x.id == stew).unwrap();
    assert!(s.on_list && !s.included);
    assert!(
        r.lines
            .iter()
            .all(|l| l.items.iter().all(|i| i.recipe != stew))
    );
    let garlic = r.lines.iter().find(|l| l.name == "garlic").unwrap();
    assert!(
        garlic.on_list && garlic.selected,
        "already on the list, still to buy"
    );

    let r = review(&v, vec![choice(&stew, Some(true), None)]);
    assert!(r.recipes.iter().find(|x| x.id == stew).unwrap().included);
    assert!(r.lines.iter().any(|l| l.name == "beans"));
    let r = review(
        &v,
        vec![
            choice(&adobo, Some(false), None),
            choice(&stew, Some(true), None),
        ],
    );
    assert!(
        r.lines
            .iter()
            .all(|l| l.items.iter().all(|i| i.recipe == stew))
    );
}

#[test]
fn recipes_that_add_nothing_are_reported_without_failing_the_rest() {
    let (_dir, v) = open();
    let adobo = recipe(&v, ADOBO);
    let toast = recipe(&v, TOAST);
    plan(&v, &toast, "2027-01-05", MealDto::Breakfast);
    plan(&v, &adobo, "2027-01-05", MealDto::Dinner);
    let r = review(&v, vec![choice(&toast, None, Some(3))]);
    let t = r.recipes.iter().find(|x| x.id == toast).unwrap();
    assert_eq!(t.problem, Some(PlanReviewProblemDto::NoIngredients));
    assert_eq!(
        (t.base_servings, t.servings),
        (None, None),
        "no servings to change"
    );
    assert!(r.lines.iter().any(|l| l.name == "garlic"));
}

#[test]
fn only_the_range_is_reviewed_and_line_keys_survive_new_choices() {
    let (_dir, v) = open();
    let adobo = recipe(&v, ADOBO);
    let stew = recipe(&v, STEW);
    plan(&v, &adobo, "2027-01-05", MealDto::Dinner);
    plan(&v, &stew, "2027-01-09", MealDto::Dinner);
    let later = v
        .plan_grocery_review("2027-01-07".into(), "2027-01-10".into(), vec![])
        .unwrap();
    assert_eq!(later.from, "2027-01-07");
    let titles: Vec<&str> = later.recipes.iter().map(|x| x.title.as_str()).collect();
    assert_eq!(titles, ["Bean stew"]);

    let before = review(&v, vec![]);
    let after = review(&v, vec![choice(&stew, None, Some(4))]);
    let key = |r: &PlanReviewDto, name: &str| {
        r.lines.iter().find(|l| l.name == name).unwrap().key.clone()
    };
    assert_eq!(key(&before, "garlic"), key(&after, "garlic"));
    assert_ne!(
        before
            .lines
            .iter()
            .find(|l| l.name == "beans")
            .unwrap()
            .quantity,
        after
            .lines
            .iter()
            .find(|l| l.name == "beans")
            .unwrap()
            .quantity
    );
}

// T025: confirming

#[test]
fn confirming_adds_the_selected_lines_credited_to_their_recipes() {
    let (_dir, v) = open();
    let adobo = recipe(&v, ADOBO);
    let stew = recipe(&v, STEW);
    plan(&v, &adobo, "2027-01-05", MealDto::Dinner);
    plan(&v, &stew, "2027-01-07", MealDto::Lunch);
    let r = review(&v, vec![]);
    let keys: Vec<String> = r
        .lines
        .iter()
        .filter(|l| l.name == "garlic" || l.name == "beans")
        .map(|l| l.key.clone())
        .collect();
    let PlanGroceriesDto::Added { ids } = v.plan_add_to_groceries(r, keys).unwrap() else {
        panic!("stale")
    };
    assert_eq!(ids.len(), 3, "garlic for each recipe, and beans");
    let list = v.grocery_list().unwrap();
    let shown: Vec<(&str, Option<&str>, usize)> = list
        .to_buy
        .iter()
        .flat_map(|a| a.lines.iter())
        .map(|l| (l.name.as_str(), l.quantity.as_deref(), l.recipes.len()))
        .collect();
    assert_eq!(
        shown,
        [("garlic", Some("8 cloves"), 2), ("beans", Some("400 g"), 1)]
    );
    assert!(planned(&week(&v)).len() == 2, "the plan is unchanged");
}

#[test]
fn a_review_that_no_longer_matches_the_plan_adds_nothing() {
    let (_dir, v) = open();
    let adobo = recipe(&v, ADOBO);
    let entry = plan(&v, &adobo, "2027-01-05", MealDto::Dinner);
    let r = review(&v, vec![]);
    let all: Vec<String> = r.lines.iter().map(|l| l.key.clone()).collect();

    v.plan_add(adobo.clone(), "2027-01-06".into(), MealDto::Lunch)
        .unwrap();
    assert_eq!(
        v.plan_add_to_groceries(r.clone(), all.clone()).unwrap(),
        PlanGroceriesDto::Stale
    );
    let r = review(&v, vec![]);
    v.plan_remove(vec![entry]).unwrap();
    assert_eq!(
        v.plan_add_to_groceries(r, all.clone()).unwrap(),
        PlanGroceriesDto::Stale
    );

    let r = review(&v, vec![]);
    let base = v.get_recipe(adobo.clone()).unwrap().unwrap().displayed_rev;
    v.save_recipe_text(adobo, base, ADOBO.replace("6%cloves", "8%cloves"))
        .unwrap();
    assert_eq!(
        v.plan_add_to_groceries(r, all).unwrap(),
        PlanGroceriesDto::Stale
    );
    assert!(v.grocery_list().unwrap().to_buy.is_empty());
}
