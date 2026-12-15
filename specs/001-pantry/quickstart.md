# Quickstart: validating the pantry (001-pantry)

Run from the repository root. Commands that need SQLCipher first run `source apple/scripts/sqlcipher-env.sh`
(see `apple/README.md`). Contracts: [vault and FFI](contracts/vault-and-ffi.md),
[op fixtures](contracts/pantry-ops-fixtures.md). Data rules: [data-model.md](data-model.md).

## 1. Core and vault (no device needed)

```sh
cargo test -p fond-core pantry             # coverage rule: D1-B, tie-break, rounding, empty total
cargo test -p fond-store vault::pantry     # typed API, one batch per action, op shapes vs fixtures 01–09
cargo test -p fond-store --test pantry_ops_model   # fixtures 01–15, every delivery order + duplicates
cargo test -p fond-store vault::             # snapshot, export, and seed tests still pass with pantry rows
```

Expected: all pass. `pantry_ops_model` prints the number of permutations checked per fixture.

## 2. FFI

```sh
source apple/scripts/sqlcipher-env.sh
cargo test -p fond-ffi --features sqlcipher pantry
cargo test -p fond-ffi --features sqlcipher --test lifecycle   # invalidate during a pantry write and coverage
```

Expected: `pantry_coverage` returns `Changed` for a stale `expected_revision` and `Missing` for a deleted
recipe; an invalidated handle yields `Closed` or `Cancelled` and no partial batch.

## 3. App (macOS and iOS Simulator)

Build the XCFramework and project as in `apple/README.md`, then run the `Fond` scheme's tests on macOS and on
an iOS Simulator (use a simulator no other project is testing on). Pantry cases live in `PantryTests.swift`,
`PlaintextAtRestTests.swift` (pantry markers), `LibraryPerformanceTests.swift` (500 items on the 3,000-recipe
library), and `CookModeTests.swift` (offer, skip, confirm, stale, changed recipe).

## 4. Manual walk-through (owner, both devices)

1. Unlock; open Pantry; add "Eggs", " eggs ", "EGGS": one item, in stock.
2. Set qty 6, mark out, mark in: qty kept. Clear qty.
3. Delete "Eggs"; add "eggs": back in stock, details empty. Delete and Restore: details kept.
4. Rename "Eggs" to "Free-range eggs"; try renaming another item onto it: refused, both unchanged.
5. Open a recipe: coverage shows count and percentage; optional ingredients are not "missing".
6. Cook it to the end: the offer lists matched items, none selected; Skip → nothing changes. Cook again,
   select one, confirm → only that item is out.
7. Airplane mode, relaunch, relock: pantry unchanged.
8. Back up to Files and restore into a fresh vault; export and import into a clean vault: pantry identical
   (deleted items come back only from the snapshot).
9. Time the pantry list, a coverage view, and one action on each device with the N-09 library: each < 100 ms.

Record each result in the Verification table of [plan.md](plan.md).
