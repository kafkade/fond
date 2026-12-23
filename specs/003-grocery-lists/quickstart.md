# Quickstart: validating grocery lists (003-grocery-lists)

Run from the repository root. Commands that need SQLCipher first run `source apple/scripts/sqlcipher-env.sh`
(see `apple/README.md`). Contracts: [vault and FFI](contracts/vault-and-ffi.md),
[op fixtures](contracts/grocery-ops-fixtures.md). Data rules: [data-model.md](data-model.md).

## 1. Core and vault (no device needed)

```sh
cargo test -p fond-core grocery              # aisle table, lines: grouping, sums, side-by-side, determinism
cargo test -p fond-store vault::grocery      # typed API, one batch per action, op shapes vs fixtures 01–09
cargo test -p fond-store --test grocery_ops_model   # fixtures 01–15, every delivery order + duplicates
cargo test -p fond-store --test pantry_ops_model    # unchanged after the shared model moves
cargo test -p fond-store vault::               # snapshot, export, and seed tests with grocery rows
```

Expected: all pass. The ops-model tests print the number of permutations checked per fixture.

## 2. FFI

```sh
source apple/scripts/sqlcipher-env.sh
cargo test -p fond-ffi --features sqlcipher grocery
cargo test -p fond-ffi --features sqlcipher --test lifecycle   # invalidate during Add to Groceries and Clear
```

Expected: `grocery_review` returns `Changed` for a stale `expected_revision` and `Missing` for a deleted
recipe; scaled quantities equal the card's; an invalidated handle yields `Closed` or `Cancelled` and no
partial batch.

## 3. App (macOS and iOS Simulator)

Build the XCFramework and project as in `apple/README.md`, then run the `Fond` scheme's tests on macOS and on
an iOS Simulator no other project is testing on. Grocery cases live in `GroceryTests.swift`,
`PlaintextAtRestTests.swift` (grocery markers), `LibraryPerformanceTests.swift` (300 items, 500 pantry items,
3,000 recipes), and `VaultControllerTests.swift` (relock and restore during a grocery action).

## 4. Manual walk-through (owner, both devices)

1. Unlock; open Groceries; add "Milk", "2 lemons", "Zaatar": Milk under Dairy & Eggs, lemons under Produce,
   Zaatar under its aisle or Other; move Zaatar to Spices & Seasonings.
2. Check Milk: it moves to In Cart; relaunch, relock, unlock: still checked. Uncheck it.
3. Delete lemons, then Undo: back with its quantity.
4. Open a recipe with ingredients the pantry has: Add to Groceries preselects only the missing ones, shows
   covered and optional ones unselected with the matching pantry item; cancel → nothing added; add again and
   confirm → only the selected ones, at the servings shown.
5. Add a second recipe that shares an ingredient: one line, both quantities combined or side by side, both
   recipes named. Remove the first recipe: only its items go.
6. Check two items that match out-of-stock pantry items; Clear Checked: the restock sheet lists them, none
   selected; skip → cleared, pantry unchanged. Repeat and confirm one → only that pantry item is in stock.
7. Delete a recipe whose items are on the list: they hide and the footer counts them; restore the recipe:
   they're back.
8. Airplane mode, relaunch, relock: list unchanged and usable.
9. Back up to Files and restore into a fresh vault; export and import into a clean vault: list and checked
   states identical (deleted items come back only from the snapshot).
10. Time opening the list, one check, Add to Groceries for a long recipe, and Clear Checked on each device
    with the N-09 library and 300 items: each < 100 ms.
11. VoiceOver and the largest accessibility text size on the list, review, and restock sheet.

Record each result in the Verification table of [plan.md](plan.md).
