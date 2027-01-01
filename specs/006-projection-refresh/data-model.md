# Data model: Refresh stored recipe data when the parser changes (006)

Phase 1 of [plan.md](plan.md). No table, column, migration, or format version changes. One device-local key is
added to `vault_meta`; everything else is the existing projection ([vault format](../../docs/vault-format-v1.md),
"Projections").

## Persisted (device-local, never synced, never in snapshots or exports)

### `vault_meta.projection_version`

| Property | Value |
| --- | --- |
| Value | Decimal text of a whole number ≥ 1 |
| Meaning | The `PROJECTION_VERSION` the vault's stored recipe data was last fully made with |
| Written by | The last refresh step (same transaction as its rows); a snapshot restore (same transaction as its rebuild); an open-export import and a sync join, each into a fresh library and in its own transaction (every recipe in them was just projected by this build); the due check, for a library with no recipe |
| Missing | A library made before this feature, or never checked: due if it has a recipe |
| Older builds | Ignore the key (it is like the other device-local keys); they never write it |

## Constant

- `PROJECTION_VERSION` (`crates/fond-store/src/vault/projection.rs`): `1` at first; raised by hand whenever parsing or
  projection output changes, enforced by the golden-file test (research R5).

## Derived (unchanged)

`proj_recipes`, `proj_ingredients`, `proj_steps`, `proj_cookware`, `proj_tags`, `proj_fts` and its shadow tables:
rebuilt per recipe by `project_recipe`, with display slugs by `refresh_display_slugs`, under the projection guard.

## States of a vault

```text
                      unlock, has recipes,
     (no key) ────── key missing or < VERSION ──────▶ due ──┐
        │                                                    │ steps (each commits recipes in ID order)
        │ unlock, no recipe                                  ▼
        └──────────────▶ current (key = VERSION) ◀──── last step writes the key
                             ▲        │
      restore, import, join ─┘        │ an update raises VERSION
                                      ▼
                                     due
  key > VERSION (a newer build's library): never due, never rebuilt (FR-010)
  lock or failure during the steps: still due; next unlock starts again at the first recipe
```

## Validation

- The key parses as a whole number; anything else is treated as missing (due if the library has recipes), never as
  an error that blocks unlock.
- Only the vault writes the key; the app has no setter.
