# Quickstart: validating Paprika import (007-paprika-import)

Run from the repository root. Commands that need SQLCipher first run `source apple/scripts/sqlcipher-env.sh`
(see `apple/README.md`). Contracts: [vault and FFI](contracts/vault-and-ffi.md),
[op fixtures](contracts/import-ops-fixtures.md). Data rules: [data-model.md](data-model.md).

## 0. Check the format against a real export (owner, once, before the converter is final)

The owner exports a few recipes from Paprika 3 (File ▸ Export, including one with a gallery photo, one with a
rating and notes, and one that is in Paprika's trash) and runs, on their Mac:

```sh
unzip -l ~/Desktop/Export.paprikarecipes
unzip -p ~/Desktop/Export.paprikarecipes '*.paprikarecipe' | gunzip | head -c 2000
```

Expected: entries are gzip JSON with the keys in [research R1](research.md#r1-the-export-format). Record, in
research R1, whether trashed recipes appear and which keys the gallery objects have. The file stays on the
owner's Mac; nothing from it is committed.

## 1. Reader and converter (no device needed)

```sh
cargo test -p fond-import paprika                 # reader limits, fingerprints, conversion rules, determinism
cargo test -p fond-import --test paprika_import_test   # the CLI's converter is unchanged
```

Expected: every generated fixture converts to text that `fond-domain` parses back to the Paprika values (SC-005),
with the expected warnings; markup-like text adds no ingredient, cookware, or timer.

## 2. Vault

```sh
source apple/scripts/sqlcipher-env.sh
cargo test -p fond-store vault::import            # one batch per recipe, drafts, re-import, same name, limits
cargo test -p fond-store --test import_ops_model  # fixtures 01-05, every delivery order and duplicates
cargo test -p fond-store --test migration_sets    # V004 fingerprint
cargo test -p fond-store --test sync_v1_vectors   # the note-source derived ID vector
cargo test -p fond-store vault::                  # snapshot and export exclude drafts; imported recipes round-trip
cargo test -p fond-store --features sqlcipher --test projection_golden   # unchanged: PROJECTION_VERSION stays
```

Expected: all pass; importing the same source twice writes one outbox entry.

## 3. FFI

```sh
source apple/scripts/sqlcipher-env.sh
cargo test -p fond-ffi --features sqlcipher --test paprika
cargo test -p fond-ffi --features sqlcipher --test lifecycle   # relock during scan, import, and draft save
```

## 4. App (macOS and iOS Simulator)

Build the XCFramework and project as in `apple/README.md`, then run the `Fond` scheme's tests on macOS and on an
iOS Simulator no other project is testing on. Cases live in `PaprikaImportTests.swift`, `ImportReviewTests.swift`,
`PlaintextAtRestTests.swift`, `LibraryPerformanceTests.swift` (500-recipe export), and `VaultControllerTests.swift`.

## 5. Manual walk-through (owner, both devices)

1. Airplane mode on. Settings ▸ Import from Paprika; pick the owner's full export. Time the preview (SC-002).
2. Check the preview's counts against Paprika's recipe count; open "Can't import" and "Needs review".
3. Import. Time it; press Stop part-way once, then import the same file again: only the rest is added.
4. Open three imported recipes: photos, tags, rating, notes, nutrition, and times are there (SC-005).
5. Open Review Imports; edit one draft and save it; discard one; lock and unlock; the rest are still waiting.
6. The summary reminds you the export file is still in Files.
7. Import the same file on the other device (before sync is live: a separate library; after M2: the same
   library): nothing is added twice (SC-003, SC-004 on devices in M2).
8. Search for a word from an imported recipe; scale it; start cooking it.
9. VoiceOver and the largest text size: the preview, progress, summary, and review screens read and fit.
