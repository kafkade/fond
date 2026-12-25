# Quickstart: validating meal planning (004-meal-planning)

Run from the repository root. Commands that need SQLCipher first run `source apple/scripts/sqlcipher-env.sh`
(see `apple/README.md`). Contracts: [vault and FFI](contracts/vault-and-ffi.md),
[op fixtures](contracts/plan-ops-fixtures.md). Data rules: [data-model.md](data-model.md).

## 1. Core and vault (no device needed)

```sh
cargo test -p fond-core plan                      # weeks, meals, grouping
cargo test -p fond-store vault::plan              # typed API, one batch per action, op shapes vs fixtures 01-06
cargo test -p fond-store --test plan_ops_model    # fixtures 01-13, every delivery order and duplicates
cargo test -p fond-store --test pantry_ops_model --test grocery_ops_model   # unchanged after the model addition
cargo test -p fond-store vault::grocery           # unchanged after the item writer is shared
cargo test -p fond-store vault::                  # snapshot and export with plan rows
```

Expected: all pass. The ops-model test prints the number of delivery orders per fixture.

## 2. FFI

```sh
source apple/scripts/sqlcipher-env.sh
cargo test -p fond-ffi --features sqlcipher --test plan
cargo test -p fond-ffi --features sqlcipher --test lifecycle   # relock during a plan action and Add to Groceries
```

Expected: a one-recipe week's review equals `grocery_review` for that recipe; a changed plan or recipe returns
`Stale` and writes nothing.

## 3. App (macOS and iOS Simulator)

Build the XCFramework and project as in `apple/README.md`, then run the `Fond` scheme's tests on macOS and on an
iOS Simulator no other project is testing on. Plan cases live in `PlanTests.swift`, `PlaintextAtRestTests.swift`,
`LibraryPerformanceTests.swift`, and `VaultControllerTests.swift`.

## 4. Manual walk-through (owner, both devices)

1. Open Plan: this week shows, today is marked. Time planning one known recipe, then five dinners.
2. Put two recipes on one dinner; open one from the plan and start cooking it.
3. Go to next week and plan a meal; return to this week in one action.
4. Move Wednesday's dinner to Friday lunch, then Undo. Move it again without dragging.
5. Remove an entry, then Undo.
6. From a recipe, choose Add to Plan; the recipe stays open and the entry is on the plan.
7. Add to Groceries for the week: only missing ingredients are selected, and past days are left out. Change one
   recipe's servings: its amounts change. Cancel: nothing added. Do it again and confirm: the list has exactly the
   selected items.
8. Open the review again: those recipes say "Already on your list" and are left out.
9. Delete a planned recipe: the week says one is hidden. Restore it: it's back.
10. Airplane mode, relaunch, relock: the plan is unchanged.
11. Change the time zone by many hours and relaunch: every meal is on the same day. Change the region to one with
    a Sunday or Monday week start: the week starts there.
12. Leave the plan open over midnight: today moves.
13. Back up to Files and restore into a fresh vault; export and import into a clean vault: the plan is identical.
14. Time opening a week, one move, and the review for a full week with the N-09 library: each < 100 ms.
15. VoiceOver and the largest accessibility text size on the week, the add and move flow, and the review.

Record each result in the Verification table of [plan.md](plan.md).
