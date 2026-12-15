# Data model: Pantry (001-pantry)

No persisted format changes. Every field below already exists in vault format v1
(`crates/fond-store/vault-migrations/V001__vault_format_v1.sql`), snapshot v1, export v1, and ADR-025 §6.3.

## Pantry item (persisted, household, synced)

| Field | Type (ADR-025) | Required | Rules |
| --- | --- | --- | --- |
| `id` | uuid (UUIDv8, derived) | yes | `derive_eid(["pantry", normalized_name(name)])`; never set by callers |
| `scope` / `owner` | — | — | always `household` / null |
| `name` | text | yes | non-empty after trimming Unicode white space; stored as last typed; may change only to a name with the same normalized form |
| `present` | bool | yes | in stock |
| `qty`, `unit`, `par` | text | no | stored exactly as typed; empty input means unset |
| `expiry` | date `YYYY-MM-DD` | no | must be a real calendar date (`entity::validate`) |
| `deleted` | bool | yes | written only by delete, restore, re-add (revive), and rename |
| `created_at`, `updated_at` | local text | — | row bookkeeping, not op fields (snapshots and exports carry them) |

### State transitions (one vault transaction each, FR-010)

| Action | Precondition | Ops in the batch |
| --- | --- | --- |
| Add new name | no row for the derived ID | `put {name, present: true, deleted: false}` (creating put) |
| Add a live name | live row | `put {name (if display changed), present: true}` |
| Re-add a deleted name (FR-005) | deleted row | `put {deleted: false, name, present: true; unset: qty, unit, par, expiry that are set}` |
| Edit details | live row | `put {set …; unset …}` for changed fields only |
| Set stock | live row | `put {present}` |
| Delete | live row | `put {deleted: true}` |
| Restore | deleted row | `put {deleted: false}`; details kept |
| Rename to a new name (D3-A) | source live; no row for the target ID | `put {deleted: true}` on source; creating `put` on target with source's `present` and set details |
| Rename onto a deleted name (D3-A) | source live; target deleted | `put {deleted: true}` on source; `put {deleted: false, name, present, details from source; unset target details the source lacks}` on target |
| Rename onto a live name | target live | refused: nothing written, both untouched |
| Confirmed post-cook update (D2-A) | every item live with the shown `present`/`qty` | per selected item `put {present: false[, qty set or unset]}`; otherwise `Stale`, nothing written |

Refusals return an error that names the rule, never the value: empty name, invalid expiry, unknown or deleted
item for edit, rename target live, stale update.

## Recipe coverage (derived, never stored)

| Field | Meaning |
| --- | --- |
| `revision` | the recipe revision the coverage was computed from (displayed head) |
| `total` | count of non-optional ingredients |
| `covered` | non-optional ingredients matched by an in-stock item |
| `percent` | `floor(covered × 100 / total)`; absent when `total = 0` |
| `ingredients[]` | per ingredient, in recipe order: `name`, `optional`, `matched_item` (pantry item ID and display name, or none) |

Computed by `fond_core::pantry::coverage` from the parsed revision and the in-stock items (research R3, R4).

## Pantry update offer (ephemeral, device-local)

Built in the app at the end of a cook from a coverage call with the cook's revision. Holds, per matched item:
item ID, display name, the `present` and `qty` shown, and the owner's selection and typed quantity. Discarded
on skip, dismiss, relock, or app exit; never persisted, synced, or backed up.
