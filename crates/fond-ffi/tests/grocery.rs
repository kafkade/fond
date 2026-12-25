//! The grocery list through the FFI (#190): the grouped list, the review, and
//! clearing with a confirmed restock, on a keyed vault.

#![cfg(feature = "sqlcipher")]

use fond_ffi::{
    AisleDto, FieldEditDto, FondError, FondVault, GroceryClearDto, GroceryEditDto, GroceryListDto,
    GroceryNewDto, GroceryReviewOutcomeDto, GroceryReviewRowDto, PantryCoverageOutcomeDto,
    ScaleFactorDto, VaultSaveOutcomeDto, grocery_aisles,
};
use tempfile::TempDir;

const ADOBO: &str = "---\ntitle: Adobo\nservings: 4\n---\nMix @soy sauce{1/2%cup}, \
    @white vinegar{1/2%cup}, and @garlic{6%cloves}. Add @chicken thighs{2%lbs}. \
    Serve over @steamed rice{} with @?green onions{2}.\n";

fn open() -> (TempDir, std::sync::Arc<FondVault>) {
    let dir = TempDir::new().unwrap();
    let vault = FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32]).unwrap();
    (dir, vault)
}

fn new(name: &str, qty: &str, unit: &str) -> GroceryNewDto {
    GroceryNewDto {
        name: name.into(),
        qty: Some(qty.into()),
        unit: Some(unit.into()),
    }
}

fn add(v: &FondVault, name: &str) -> String {
    v.grocery_add(new(name, "", "")).unwrap()
}

/// `(aisle, line, quantity)` of the lines to buy.
fn shown(list: &GroceryListDto) -> Vec<(AisleDto, &str, Option<&str>)> {
    list.to_buy
        .iter()
        .flat_map(|a| {
            a.lines
                .iter()
                .map(|l| (a.aisle, l.name.as_str(), l.quantity.as_deref()))
        })
        .collect()
}

fn review(
    v: &FondVault,
    recipe: &str,
    scale: Option<ScaleFactorDto>,
    rules: bool,
) -> Vec<GroceryReviewRowDto> {
    match v.grocery_review(recipe.into(), None, scale, rules).unwrap() {
        GroceryReviewOutcomeDto::Review { rows, .. } => rows,
        other => panic!("no review: {other:?}"),
    }
}

#[test]
fn the_list_groups_lines_by_aisle_and_credits_recipes() {
    let (_dir, v) = open();
    let adobo = v.create_recipe(ADOBO.into(), None).unwrap();
    let stew = v
        .create_recipe("---\ntitle: a stew\n---\nBoil @onion{1}.\n".into(), None)
        .unwrap();
    let milk = v.grocery_add(new("Milk", "1", "l")).unwrap();
    v.grocery_add_from_recipe(adobo.clone(), vec![new("Onion", "1", "")])
        .unwrap();
    v.grocery_add_from_recipe(stew.clone(), vec![new("onion", "1/2", "")])
        .unwrap();
    let eggs = add(&v, "Eggs");
    assert_eq!(v.grocery_set_checked(vec![eggs.clone()], true).unwrap(), 1);

    let list = v.grocery_list().unwrap();
    assert_eq!(
        shown(&list),
        [
            (AisleDto::Produce, "Onion", Some("1 1/2")),
            (AisleDto::DairyEggs, "Milk", Some("1 l")),
        ]
    );
    let titles = |r: &[fond_ffi::GroceryRecipeDto]| -> Vec<String> {
        r.iter().map(|r| r.title.clone()).collect()
    };
    let onion = &list.to_buy[0].lines[0];
    assert_eq!(titles(&onion.recipes), ["a stew", "Adobo"]);
    assert_eq!(titles(&list.recipes), ["a stew", "Adobo"]);
    assert_eq!(onion.items.len(), 2);
    assert_eq!(list.in_cart.len(), 1);
    assert_eq!(list.in_cart[0].items[0].id, eggs);

    assert_eq!(
        v.grocery_move(vec![milk.clone()], AisleDto::Frozen)
            .unwrap(),
        1
    );
    let edit = GroceryEditDto {
        name: None,
        qty: FieldEditDto::Set { text: "2".into() },
        unit: FieldEditDto::Clear,
    };
    assert!(v.grocery_edit(milk.clone(), edit).unwrap());
    assert_eq!(
        shown(&v.grocery_list().unwrap())[1],
        (AisleDto::Frozen, "Milk", Some("2"))
    );

    let removed = v.grocery_remove_recipe(adobo.clone()).unwrap();
    assert_eq!(removed.len(), 1);
    assert_eq!(v.grocery_restore(removed).unwrap(), 1);
    v.delete_recipe(adobo).unwrap();
    let list = v.grocery_list().unwrap();
    assert_eq!(
        (list.hidden, titles(&list.recipes)),
        (1, vec!["a stew".into()])
    );
    assert_eq!(v.grocery_delete(vec![milk.clone()]).unwrap(), [milk]);

    assert_eq!(grocery_aisles().len(), 13);
    assert!(matches!(
        v.grocery_add(new("  ", "", "")),
        Err(FondError::InvalidArgument { .. })
    ));
    assert!(matches!(
        v.grocery_delete(vec!["not-an-id".into()]),
        Err(FondError::InvalidArgument { .. })
    ));
}

#[test]
fn the_review_selects_what_the_pantry_does_not_cover() {
    let (_dir, v) = open();
    let adobo = v.create_recipe(ADOBO.into(), None).unwrap();
    for name in ["Soy sauce", "Garlic", "Rice"] {
        v.pantry_add(name.into()).unwrap();
    }
    let vinegar = v.pantry_add("White vinegar".into()).unwrap().id;
    v.pantry_set_present(vinegar, false).unwrap();
    add(&v, " WHITE vinegar");
    let checked = add(&v, "chicken thighs");
    v.grocery_set_checked(vec![checked], true).unwrap();

    let rows = review(&v, &adobo, None, false);
    let summary: Vec<(&str, bool, bool, Option<&str>)> = rows
        .iter()
        .map(|r| {
            (
                r.name.as_str(),
                r.selected,
                r.on_list,
                r.matched_name.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("soy sauce", false, false, Some("Soy sauce")),
            ("white vinegar", true, true, None),
            ("garlic", false, false, Some("Garlic")),
            ("chicken thighs", true, false, None),
            ("steamed rice", false, false, Some("Rice")),
            ("green onions", false, false, None),
        ]
    );
    assert!(rows[5].optional);
    assert_eq!(rows[3].aisle, AisleDto::MeatSeafood);

    // FR-008: the same matches as the recipe's coverage.
    let PantryCoverageOutcomeDto::Coverage { coverage } =
        v.pantry_coverage(adobo.clone(), None).unwrap()
    else {
        panic!("no coverage")
    };
    let covered: Vec<Option<String>> = coverage
        .ingredients
        .into_iter()
        .map(|i| i.matched_name)
        .collect();
    let matched: Vec<Option<String>> = rows.iter().map(|r| r.matched_name.clone()).collect();
    assert_eq!(matched, covered);

    // FR-007: the card's quantities at its scale, with and without rules.
    for rules in [false, true] {
        let factor = || ScaleFactorDto::ToServings { servings: 6 };
        let card = v.scale_recipe(adobo.clone(), factor(), rules).unwrap();
        let card: Vec<_> = card
            .ingredients
            .into_iter()
            .map(|i| (i.scaled_quantity, i.unit))
            .collect();
        let rows: Vec<_> = review(&v, &adobo, Some(factor()), rules)
            .into_iter()
            .map(|r| (r.qty, r.unit))
            .collect();
        assert_eq!(rows, card);
        assert_eq!(rows[3].0.as_deref(), Some("3"));
    }
}

#[test]
fn the_review_is_for_the_displayed_revision_of_a_live_recipe() {
    let (_dir, v) = open();
    let adobo = v.create_recipe(ADOBO.into(), None).unwrap();
    let rev = v.get_recipe(adobo.clone()).unwrap().unwrap().displayed_rev;
    let at = |rev: &str| {
        v.grocery_review(adobo.clone(), Some(rev.into()), None, false)
            .unwrap()
    };
    assert!(matches!(
        at(&rev),
        GroceryReviewOutcomeDto::Review { revision, .. } if revision == rev
    ));
    let saved = v
        .save_recipe_text(adobo.clone(), rev.clone(), ADOBO.replace("2%lbs", "3%lbs"))
        .unwrap();
    assert!(matches!(saved, VaultSaveOutcomeDto::Saved { .. }));
    assert_eq!(at(&rev), GroceryReviewOutcomeDto::Changed);

    v.delete_recipe(adobo.clone()).unwrap();
    assert_eq!(at(&rev), GroceryReviewOutcomeDto::Missing);
    assert!(matches!(
        v.grocery_add_from_recipe(adobo, vec![new("garlic", "", "")]),
        Err(FondError::RecordNotFound { .. })
    ));
    assert!(v.grocery_list().unwrap().to_buy.is_empty());
}

#[test]
fn clearing_restocks_only_what_was_confirmed_or_reports_stale() {
    let (_dir, v) = open();
    for name in ["Milk", "Tea"] {
        let id = v.pantry_add(name.into()).unwrap().id;
        v.pantry_set_present(id, false).unwrap();
    }
    let ids = vec![add(&v, "Milk"), add(&v, "Tea"), add(&v, "Eggs")];
    v.grocery_set_checked(ids.clone(), true).unwrap();
    let offer = v.grocery_restock_candidates(ids.clone()).unwrap();
    let names: Vec<&str> = offer.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Milk", "Tea"]);
    let (milk, tea) = (offer[0].pantry_id.clone(), offer[1].pantry_id.clone());

    v.pantry_set_present(tea.clone(), true).unwrap();
    assert_eq!(
        v.grocery_clear_checked(ids.clone(), vec![milk.clone(), tea])
            .unwrap(),
        GroceryClearDto::Stale
    );
    assert_eq!(v.grocery_list().unwrap().in_cart.len(), 3);
    assert_eq!(
        v.grocery_clear_checked(ids.clone(), vec![milk.clone()])
            .unwrap(),
        GroceryClearDto::Cleared { ids }
    );
    assert!(v.grocery_list().unwrap().in_cart.is_empty());
    let pantry = v.pantry_items(false).unwrap();
    assert!(pantry.iter().any(|p| p.id == milk && p.present));
}
