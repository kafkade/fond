//! The pantry through the FFI (#189): items, rename, coverage, and the
//! reviewed post-cook update, on a keyed vault.

#![cfg(feature = "sqlcipher")]

use fond_ffi::{
    FieldEditDto, FondError, FondVault, PantryAddOutcomeDto, PantryChangeDto,
    PantryCoverageOutcomeDto, PantryEditDto, PantryRenameDto, PantryUpdateDto, VaultSaveOutcomeDto,
};
use tempfile::TempDir;

fn open() -> (TempDir, std::sync::Arc<FondVault>) {
    let dir = TempDir::new().unwrap();
    let vault = FondVault::open(dir.path().to_string_lossy().into_owned(), vec![7; 32]).unwrap();
    (dir, vault)
}

fn keep() -> PantryEditDto {
    PantryEditDto {
        name: None,
        qty: FieldEditDto::Keep,
        unit: FieldEditDto::Keep,
        par: FieldEditDto::Keep,
        expiry: FieldEditDto::Keep,
    }
}

fn set(text: &str) -> FieldEditDto {
    FieldEditDto::Set { text: text.into() }
}

const OMELETTE: &str = "---\ntitle: Omelette\n---\nWhisk @eggs{3} with @milk{2%tbsp} and @salt{}. \
    Melt @butter{1%tbsp}, cook, and top with @?chives{}.\n";

#[test]
fn items_are_added_edited_renamed_deleted_and_restored() {
    let (_dir, v) = open();
    let eggs = v.pantry_add("Eggs".into()).unwrap();
    assert_eq!(eggs.outcome, PantryAddOutcomeDto::Created);
    assert_eq!(
        v.pantry_add(" EGGS ".into()).unwrap().outcome,
        PantryAddOutcomeDto::Restocked
    );
    let edit = PantryEditDto {
        qty: set("6"),
        expiry: set("2026-12-24"),
        ..keep()
    };
    assert!(v.pantry_edit(eggs.id.clone(), edit).unwrap());
    let bad = PantryEditDto {
        expiry: set("2026-13-01"),
        ..keep()
    };
    assert!(matches!(
        v.pantry_edit(eggs.id.clone(), bad),
        Err(FondError::InvalidArgument { .. })
    ));
    assert!(v.pantry_set_present(eggs.id.clone(), false).unwrap());
    let item = &v.pantry_items(false).unwrap()[0];
    assert_eq!((item.present, item.qty.as_deref()), (false, Some("6")));
    assert!(item.updated > 0);

    let milk = v.pantry_add("Milk".into()).unwrap().id;
    assert_eq!(
        v.pantry_rename(eggs.id.clone(), "milk".into()).unwrap(),
        PantryRenameDto::TargetExists { id: milk.clone() }
    );
    let PantryRenameDto::Renamed { id: free } = v
        .pantry_rename(eggs.id.clone(), "Free-range eggs".into())
        .unwrap()
    else {
        panic!("not renamed")
    };
    assert!(v.pantry_delete(milk.clone()).unwrap());
    assert_eq!(v.pantry_items(false).unwrap().len(), 1);
    assert_eq!(v.pantry_items(true).unwrap().len(), 3);
    assert!(v.pantry_restore(milk).unwrap());
    let names: Vec<String> = v
        .pantry_items(false)
        .unwrap()
        .into_iter()
        .map(|i| i.name)
        .collect();
    assert_eq!(names, ["Free-range eggs", "Milk"]);
    assert_ne!(free, eggs.id);

    assert!(matches!(
        v.pantry_add("  ".into()),
        Err(FondError::InvalidArgument { .. })
    ));
    assert!(matches!(
        v.pantry_set_present("not-an-id".into(), true),
        Err(FondError::InvalidArgument { .. })
    ));
    assert!(matches!(
        v.pantry_set_present("01938a6e-7c01-7000-8000-000000000010".into(), true),
        Err(FondError::RecordNotFound { .. })
    ));
}

#[test]
fn coverage_reads_the_displayed_revision_and_only_live_in_stock_items() {
    let (_dir, v) = open();
    let recipe = v.create_recipe(OMELETTE.into(), None).unwrap();
    for name in ["eggs", "Whole milk", "Salt", "chives"] {
        v.pantry_add(name.into()).unwrap();
    }
    let salt = v
        .pantry_items(false)
        .unwrap()
        .into_iter()
        .find(|i| i.name == "Salt")
        .unwrap()
        .id;
    v.pantry_set_present(salt.clone(), false).unwrap();
    let butter = v.pantry_add("butter".into()).unwrap().id;
    v.pantry_delete(butter).unwrap();

    let rev = v.get_recipe(recipe.clone()).unwrap().unwrap().displayed_rev;
    let PantryCoverageOutcomeDto::Coverage { coverage } = v
        .pantry_coverage(recipe.clone(), Some(rev.clone()))
        .unwrap()
    else {
        panic!("no coverage")
    };
    assert_eq!(coverage.revision, rev);
    // eggs, milk, salt, and butter count; chives is optional (`@?`).
    assert_eq!(
        (coverage.total, coverage.covered, coverage.percent),
        (4, 2, Some(50))
    );
    let by_name = |n: &str| coverage.ingredients.iter().find(|i| i.name == n).unwrap();
    assert_eq!(by_name("milk").matched_name.as_deref(), Some("Whole milk"));
    assert_eq!(
        by_name("salt").matched_id,
        None,
        "out of stock never matches"
    );
    assert_eq!(by_name("butter").matched_id, None, "deleted never matches");
    assert!(by_name("chives").optional && by_name("chives").matched_id.is_some());

    // The pantry changes; coverage follows without a reopen.
    v.pantry_set_present(salt, true).unwrap();
    let PantryCoverageOutcomeDto::Coverage { coverage } =
        v.pantry_coverage(recipe.clone(), None).unwrap()
    else {
        panic!("no coverage")
    };
    assert_eq!(coverage.covered, 3);

    // A newer revision: the cooked one is stale.
    let VaultSaveOutcomeDto::Saved { .. } = v
        .save_recipe_text(recipe.clone(), rev.clone(), OMELETTE.replace("3", "4"))
        .unwrap()
    else {
        panic!("not saved")
    };
    assert_eq!(
        v.pantry_coverage(recipe.clone(), Some(rev)).unwrap(),
        PantryCoverageOutcomeDto::Changed
    );
    v.delete_recipe(recipe.clone()).unwrap();
    assert_eq!(
        v.pantry_coverage(recipe, None).unwrap(),
        PantryCoverageOutcomeDto::Missing
    );
}

#[test]
fn a_recipe_with_no_ingredients_has_no_percentage() {
    let (_dir, v) = open();
    let recipe = v
        .create_recipe("Let it rest overnight.\n".into(), Some("rest".into()))
        .unwrap();
    let PantryCoverageOutcomeDto::Coverage { coverage } = v.pantry_coverage(recipe, None).unwrap()
    else {
        panic!("no coverage")
    };
    assert_eq!((coverage.total, coverage.percent), (0, None));
}

#[test]
fn the_reviewed_update_applies_or_reports_stale() {
    let (_dir, v) = open();
    let eggs = v.pantry_add("Eggs".into()).unwrap().id;
    v.pantry_edit(
        eggs.clone(),
        PantryEditDto {
            qty: set("6"),
            ..keep()
        },
    )
    .unwrap();
    let change = |seen: &str| PantryChangeDto {
        id: eggs.clone(),
        seen_present: true,
        seen_qty: Some(seen.into()),
        qty: set("2"),
    };
    assert_eq!(
        v.pantry_apply_update(vec![change("5")]).unwrap(),
        PantryUpdateDto::Stale
    );
    assert!(v.pantry_items(false).unwrap()[0].present);
    assert_eq!(
        v.pantry_apply_update(vec![change("6")]).unwrap(),
        PantryUpdateDto::Applied
    );
    let item = &v.pantry_items(false).unwrap()[0];
    assert_eq!((item.present, item.qty.as_deref()), (false, Some("2")));
}
