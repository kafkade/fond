//! Cancelling a reindex rolls back and keeps the previous index (#175).

use std::cell::Cell;

use fond_store::{FondDb, RecipeRepository, StoreError, reindex, reindex_cancellable};

fn write_recipes(dir: &std::path::Path, n: usize) {
    std::fs::create_dir_all(dir).unwrap();
    for i in 0..n {
        std::fs::write(
            dir.join(format!("r{i:03}.cook")),
            format!("---\ntitle: Recipe {i}\n---\n\nBoil @water{{1%l}}.\n"),
        )
        .unwrap();
    }
}

#[test]
fn cancelled_reindex_keeps_the_previous_index() {
    let dir = tempfile::tempdir().unwrap();
    let recipes = dir.path().join("recipes");
    write_recipes(&recipes, 3);
    let db = FondDb::open_memory().unwrap();
    assert_eq!(reindex(&db, &recipes).unwrap().indexed, 3);

    write_recipes(&recipes, 10);
    // Cancel partway through the inserts (after the 10 file checks).
    let calls = Cell::new(0);
    let cancel_after = |limit: usize| {
        calls.set(calls.get() + 1);
        calls.get() > limit
    };
    let result = reindex_cancellable(&db, &recipes, &|| cancel_after(13));
    assert!(matches!(result, Err(StoreError::Cancelled)));
    assert_eq!(RecipeRepository::new(&db).count_recipes().unwrap(), 3);

    assert_eq!(reindex(&db, &recipes).unwrap().indexed, 10);
}
