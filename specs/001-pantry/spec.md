# Feature Specification: Pantry (presence-first, confirmed deduction)

**Feature Branch**: `001-pantry` (spec directory only; no branch is created, see Git Policy in `AGENTS.md`)

**Created**: 2026-12-14

**Status**: Accepted

**Input**: User description: "#189 feat(app): pantry (presence-first, confirmed deduction). R-11 (M1.5). Presence-first items with optional quantity; recipe coverage %; deduction only after confirmation. Delete, backup, restore, export, and op-model fixtures per the entity matrix."

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Keep a pantry of what's in the kitchen (Priority: P1)

The owner opens Pantry on iPhone or Mac and records what they have by name alone ("eggs", "olive oil",
"cumin"). Each item is either in stock or out. They can mark an item out when it runs out and back in when
they restock, and optionally note a quantity, a unit, a par level, and an expiry date. They can delete an item
and restore it later.

**Why this priority**: every other pantry feature reads this list. Presence alone already answers "do I have
it?" while shopping or planning, which is the low-effort value ADR-009 is built on.

**Independent Test**: on a fresh vault, add, mark out, mark in, edit details of, delete, and restore items;
relaunch the app offline and in airplane mode; the list is unchanged.

**Acceptance Scenarios**:

1. **Given** an empty pantry, **When** the owner adds "Eggs", **Then** "Eggs" appears in stock, with no
   quantity required.
2. **Given** "Eggs" is in the pantry, **When** the owner adds " eggs " or "EGGS", **Then** no second item
   appears; the existing item is shown (and marked in stock if it was out).
3. **Given** "Eggs" is in stock, **When** the owner marks it out, **Then** it stays in the list as out of
   stock, and its optional details are kept.
4. **Given** "Eggs" has quantity "6", **When** the owner clears the quantity, **Then** the item keeps its
   stock state and shows no quantity.
5. **Given** "Eggs" was deleted, **When** the owner adds "eggs" again, **Then** the same item returns in stock
   with its earlier optional details cleared, and no duplicate exists.
6. **Given** items exist, **When** the owner relaunches the app, relocks and unlocks it, or turns on airplane
   mode, **Then** the pantry is unchanged.

---

### User Story 2 - See how much of a recipe the pantry covers (Priority: P2)

On a recipe, the owner sees a coverage figure ("7 of 9 ingredients in stock, 77%") and, per ingredient,
whether the pantry has it and which pantry item matched. They can see what's missing at a glance.

**Why this priority**: coverage is the first payoff of keeping a pantry and needs only presence data.

**Independent Test**: with a known pantry and a fixture recipe, the shown coverage and per-ingredient matches
equal the expected values for that fixture.

**Acceptance Scenarios**:

1. **Given** a recipe with 4 ingredients and a pantry holding 3 of them in stock, **When** the owner opens the
   recipe, **Then** it shows 3 of 4 (75%) and marks the missing ingredient.
2. **Given** a pantry item that is out of stock, **When** coverage is shown, **Then** that item does not count
   as covering any ingredient.
3. **Given** a recipe with no ingredients, **When** the owner opens it, **Then** no coverage figure is shown.
4. **Given** the pantry changes, **When** the owner returns to the recipe, **Then** coverage reflects the
   change without a relaunch.

---

### User Story 3 - Update the pantry after cooking, only when confirmed (Priority: P3)

When the owner finishes cook mode for a recipe, fond offers to update the pantry: it lists the pantry items
that covered the ingredients of the version they cooked, none selected, and the owner reviews the changes
before anything is saved. What a confirmed update changes is decided in D2. Nothing changes unless they
confirm; skipping changes nothing.

**Why this priority**: it keeps the pantry honest with little effort, but the pantry is useful without it.

**Independent Test**: finish a cook with matched pantry items; skip → pantry unchanged; confirm a change to
one item → only the reviewed change to that item is saved.

**Acceptance Scenarios**:

1. **Given** a recipe cooked with 3 matched pantry items, **When** cook mode finishes, **Then** fond offers
   the pantry update listing those 3 items, none selected.
2. **Given** the offer is shown, **When** the owner skips, dismisses it, or the app closes, **Then** no pantry
   item changes.
3. **Given** the owner selects one item and confirms, **When** the update is saved, **Then** exactly the
   reviewed change (per D2) is saved for that item and no other item changes.
4. **Given** a recipe with no matched pantry items, **When** cook mode finishes, **Then** no pantry offer
   appears (the cook-log offer from R-07 is unaffected).
5. **Given** the recipe changed during the cook so fond can't tell which version was cooked, **When** cook
   mode finishes, **Then** no pantry offer appears and the cook-log offer is unaffected.

---

### Edge Cases

- Names that differ only in case or surrounding whitespace are one item (ADR-025 normalized name); names that
  differ otherwise ("egg" and "eggs") are two items.
- Retyping a name with different case or spacing updates how it's displayed; changing it to a different name
  targets a different item, so it is a rename (see D3).
- Re-adding the name of a deleted item brings that item back rather than failing or duplicating.
- An empty or whitespace-only name is refused with a clear message.
- An expiry that isn't a real calendar date (for example 2026-02-30) is refused with a clear message and
  nothing is saved.
- Very long names and non-Latin names display and match without truncating stored data.
- Quantity, unit, and par are stored exactly as typed; text that isn't a number is kept, not rejected.
- Two devices adding the same name offline end up with one item after sync (derived identity, by protocol);
  concurrent stock changes and edit-versus-delete resolve by ADR-025 §6.6. Fixtures prove the expected
  outcomes now; live sync is proven in M2 with #195.
- Coverage of a recipe with unresolved text conflicts uses the revision the app displays.
- Relock, restore, or termination in the middle of a pantry change leaves either the whole change or none of
  it.
- A pantry of several hundred items and a recipe with dozens of ingredients still show coverage without a
  visible delay (N-09).

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Users MUST be able to add a pantry item with only a name; it is created in stock.
- **FR-002**: The system MUST treat names equal after ADR-025 name normalization (trim Unicode white space,
  full lowercase) as the same item, on every device.
- **FR-003**: Users MUST be able to mark an item in stock or out of stock without losing its optional details.
- **FR-004**: Users MUST be able to set, change, and clear the optional quantity, unit, par level, and expiry
  date; quantity, unit, and par are kept exactly as typed, and expiry is a calendar date.
- **FR-005**: Users MUST be able to delete an item, see deleted items, and restore them (restoring keeps the
  item's details); adding the name of a deleted item MUST bring that item back in stock with the details this
  device last saw cleared, in one change, instead of failing or creating a duplicate. Concurrent edits from
  another device still resolve by ADR-025 §6.6.
- **FR-006**: The system MUST show, for a recipe, how many of its ingredients are covered by in-stock pantry
  items, as a count and a percentage, and per ingredient whether it is covered and by which item, using the
  matching and counting rule chosen in D1, for the revision of the recipe the app displays. The rule MUST be
  deterministic: the same recipe text and pantry give the same matches, counts, and rounded percentage on
  every device, including a stable choice when several items match one ingredient and a defined result when
  nothing counts toward the total.
- **FR-007**: Coverage MUST be computed in the shared core so iPhone and Mac (and any later surface) agree for
  the same recipe and pantry.
- **FR-008**: After cook mode finishes, the system MUST offer a pantry update listing only the pantry items
  that covered the version that was cooked, with none preselected, and MUST change nothing unless the owner
  confirms; a confirmed update saves exactly the reviewed changes as one change (what it changes follows D2).
  No offer is shown when no pantry item matched or the cooked version can't be determined. If a listed item
  changes, or the vault is locked, restored, or replaced, before the owner confirms, the offer is refreshed
  for review or discarded; it is never applied to changed items without review or to another vault.
- **FR-009**: The system MUST never deduct or otherwise change a pantry item as a side effect of cooking,
  logging a cook, importing recipes, or planning; only an explicit pantry action by the owner on some device
  changes it. Applying those changes through opted-in sync, and the owner-initiated restore of a snapshot or
  import of an open export, are not side effects.
- **FR-010**: Every pantry action (including re-adding a deleted name, a rename under D3, and a confirmed
  post-cook update) MUST be one vault transaction that records all its sync ops, so pantry items sync (R-15),
  back up and restore (R-14), and export to the JSON overlay exactly as the entity matrix in
  `docs/release-alpha.md` states.
- **FR-011**: Deleted pantry items MUST be excluded from the open export and coverage, kept in vault
  snapshots, and synced as tombstones.
- **FR-012**: Pantry item names and details MUST never appear in logs, crash reports, notifications, or any
  network request other than encrypted sync (N-01, N-02, N-13).
- **FR-013**: The pantry MUST work fully offline and without an Apple Account (N-03).
- **FR-014**: Pantry screens MUST meet the accessibility baseline: VoiceOver labels on all controls, Dynamic
  Type, and stock state not conveyed by color alone (N-10).
- **FR-015**: The pantry MUST be available on iPhone and Mac in the one multiplatform app (N-06).
- **FR-016**: Op-model fixtures MUST define the sync ops and expected merged result for pantry create, edit,
  stock change, clear, delete, restore, re-add of a deleted name, and rename (per D3), and for concurrent
  same-name adds, conflicting stock changes, edit versus delete, and rename onto a deleted name. Each
  concurrent case lists its expected pantry state and recorded losing values (ADR-025 §6.6) and is checked
  in every permutation of delivery order and with a duplicate delivery. This is the M1.5 sync gate;
  executable remote apply, live two-device proof, and R-16/R-17 behavior are M2.
- **FR-017**: Pantry calls across the app/core boundary MUST follow N-08: no panic escapes, network work never
  holds the vault, and lock, restore, and migration cancel or finish pending pantry work without a partial
  change.

### Key Entities *(include if feature involves data)*

- **Pantry item** (household, synced): a name (its identity, by normalized name), in-stock flag, optional
  quantity, unit, par level (text as typed), optional expiry date, deleted flag, created and updated times.
  Already defined in the vault format, the snapshot and export formats, and ADR-025 §6.3; this feature adds no
  new persisted fields.
- **Recipe coverage** (derived, never stored): for one recipe and the current pantry, the covered and missing
  ingredients and the percentage.
- **Pantry update offer** (ephemeral, device-local): the matched items for a finished cook, shown once.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: The owner can add an item by name in under 5 seconds and mark it out in one action.
- **SC-002**: With 500 pantry items on the N-09 baseline library (3,000 recipes, 3,000 photos, 20,000
  activity records), the pantry list, a recipe's coverage, and each pantry action complete in under 100 ms on
  the owner's iPhone and Mac.
- **SC-003**: For a fixture set of recipes and pantries, coverage counts, per-ingredient matches, and the
  displayed percentage equal the expected values in 100% of cases, on both iPhone and Mac.
- **SC-004**: In tests and in the 14-day dogfood, zero pantry deductions or other pantry changes happen
  without an explicit owner pantry action (sync, restore, and open-export import of such actions excepted,
  per FR-009).
- **SC-005**: A vault snapshot restore and an open-export import into a clean vault reproduce every live
  pantry item with identical fields and identity; snapshots also reproduce deleted items.
- **SC-006**: A scan of the app container after pantry use finds no plaintext markers placed in pantry item
  names, quantities, units, or par levels, including in staging, caches, and app-switcher snapshots (N-02
  procedure in `docs/plaintext-at-rest.md`).
- **SC-007**: Every op-model fixture in FR-016 produces its expected state and recorded losing values in
  every permutation of delivery order and with duplicate delivery.
- **SC-008**: Tests show that locking, restoring, or migrating the vault while a pantry action or coverage
  request is in flight leaves no partial change, raises no crash across the app/core boundary, and leaves no
  vault handle open after relock (N-08).

## Assumptions

- One user and one Apple ID (OD-6); pantry items are household-scoped with no owner.
- Pantry size up to about 500 items; recipe library up to about 3,000 recipes (release-alpha assumptions).
- "What can I cook" suggestions and ranking stay out of the app in the alpha ("Explicitly not in the alpha");
  the CLI's suggestion code is not ported.
- Grocery lists (#190) and meal planning (#191) will read the pantry later; this spec only keeps coverage
  reusable for them.
- The pantry update offer appears in the cook-mode finish flow next to the existing cook-log offer (R-06,
  R-07); its exact placement is a plan decision.
- No unit conversion or quantity arithmetic is needed for the chosen deduction behavior unless D2 picks it.

## Traceability *(mandatory)*

- **Release requirements**: R-11 (pantry; journey J8, stage M1.5). Coverage obligations from the entity
  matrix: R-14 (backup, restore, export), R-15 (synced entity; op-model fixtures now, live sync in M2), R-16
and R-17 (conflict, deletion, and version safety for this entity; proven in M2 with #195 and #196).
Constraints: N-01,
  N-02, N-03, N-05, N-06, N-08, N-09, N-10, N-13.
- **Issue**: #189
- **Related ADRs**: [ADR-009](../../docs/adr/009-pantry-model.md) (presence-first, confirmed deduction;
  status Proposed), [ADR-024](../../docs/adr/024-iphone-mac-first-product-direction.md),
  [ADR-025](../../docs/adr/025-sync-protocol-v1.md) §6.3 (`pantry_item` entity, derived ID, normalized name).

## Current behavior and evidence *(mandatory)*

| Surface | Current behavior | Source |
| --- | --- | --- |
| Vault schema | `pantry_items` table exists: household scope, no owner, `name`, `present`, optional `qty`, `unit`, `par`, `expiry`, `deleted`, timestamps. | `crates/fond-store/vault-migrations/V001__vault_format_v1.sql` (`CREATE TABLE pantry_items`) |
| Vault writes | Generic `Vault::put` / `delete_entity` / `restore_entity` accept `PantryItem`. `put` takes no ID for derived kinds and derives it from `["pantry", normalized name]`, so a case or space change addresses the same item and a different name addresses a different item (there is no rename). A put on a deleted item is refused ("restore it first"), and restore commits separately, so re-adding a deleted name is two changes today. Each call is one `ops::Batch` (entity row, op draft, outbox). | `crates/fond-store/src/vault/entity.rs` (`put`, derived-ID match, `set_deleted`); `crates/fond-store/src/vault/schema.rs` (`PANTRY_ITEM`) |
| Vault tests | Pantry puts and the derived ID (`derive_eid(&["pantry", "milk"])`, with " milk\u{a0}" mapping to the same item) are covered; a sync test creates and deletes a pantry item for the seed. No test covers remote merge of pantry ops (remote apply is #195). | `crates/fond-store/src/vault/tests.rs` (around the `milk` assertions); `crates/fond-store/src/vault/sync_tests.rs` |
| Snapshot | `pantry_items` is included in `FONDSNP1` with all columns, deleted rows included. | `crates/fond-store/src/vault/snapshot.rs` (table list); `docs/snapshot-format-v1.md` |
| Open export | Live pantry items are written to the JSON overlay and read back on clean-vault import. | `crates/fond-store/src/vault/export.rs` (`pantry_items` query and import mapping); `docs/export-format-v1.md` |
| Sync protocol | `pantry_item` is a household entity with derived ID and normalized-name rule; by protocol, concurrent adds of one name converge (not yet exercised: remote apply is #195). | `docs/adr/025-sync-protocol-v1.md` §6.3 |
| Recipe ingredients | The vault projection stores each recipe's ingredients with name, quantity, unit, note, and optional flag. | `crates/fond-store/src/vault/projection.rs` (`proj_ingredients`) |
| Coverage logic | Exists only for the CLI's file-based home: `PantryStore::check_coverage` lowercases, removes prep words as substrings and punctuation, tries an exact match and then bidirectional whole-word phrase matching, counts optional ingredients in the total, and reports 100% for a recipe with no ingredients. The pantry query has no order, so which item matches first is not deterministic. Not reachable from the app's vault. | `crates/fond-store/src/pantry.rs` (`check_coverage`, `find_pantry_match`, `normalize_for_matching`) |
| FFI | No pantry functions. The journal (notes, rating, cook log) is the closest pattern. | `crates/fond-ffi/src/journal.rs` |
| App | No pantry screens. Cook mode has a finish screen; when the recipe changed during the cook it shows `FinishScreen(plan: nil)` (the cook can still be logged, by recipe). Recently Deleted lists recipes only. | `apple/FondApp/Sources/CookModeView.swift` (`FinishScreen`); `apple/FondApp/Sources/RecentlyDeletedView.swift` |

## Data, security, and recovery *(mandatory)*

- **Persisted data and migrations**: Unchanged format. The `pantry_items` table, its op shape, its snapshot
  columns, and its export overlay already exist at their v1 versions; no migration, no new field, and no
  format version change. If planning finds a needed field, that becomes a format change requiring its own
  decision and doc updates.
- **Encryption, keys, and secrets**: Pantry items live only in the SQLCipher vault and travel only inside
  sync envelopes, encrypted snapshots, and (after the plaintext warning) open exports. No new keys; no
  plaintext caches or temp files.
- **Interruption and recovery**: each pantry action is one vault transaction; relock, restore, migration,
  termination, or failure keeps all of it or none, and pending pantry work is cancelled or finished per N-08. The pantry update offer is ephemeral: if the app is closed before the owner confirms,
  nothing changes and the offer isn't shown again. Deleted items can be restored; snapshots restore the
  whole pantry, tombstones included.
- **Privacy**: item names are authored content and never appear in logs, notifications, crash reports, or
  network requests other than encrypted sync. The pantry update is an in-app prompt, never a notification.

## Out of scope

- "What can I cook" suggestions or ranking recipes by coverage (excluded from the alpha).
- Grocery list generation from the pantry (#190) and meal planning (#191).
- Expiry reminders or notifications.
- Unit conversion between pantry and recipe quantities, unless D2 chooses quantity subtraction.
- Barcode scanning, photos of items, categories, or locations (fridge, freezer).
- Live two-device sync proof of pantry items (M2, with #195).
- Migrating pantry data from the CLI home (R-02 excludes legacy overlay data).

## Decisions

### D1: How coverage matches ingredients and what it counts

- **Options**: A: start from the CLI's rule, moved into the shared core: lowercase, remove prep words
  ("diced", "minced", …; today as substrings, which the plan should tighten to whole words) and punctuation,
  match exact names first, then whole-word phrases in either direction ("olive oil" covers "extra virgin olive
  oil"); count every ingredient, optional ones included. B: as A, but leave optional ingredients out of the
  count (shown, never "missing"). C: exact normalized-name match only; predictable but misses most real
  recipes. Every option adds a stable tie-break when several items match (exact before phrase, then longest
  phrase, then normalized name), rounds the percentage down to a whole number, and shows no percentage when
  nothing counts toward the total (no ingredients, or under B only optional ones).
- **Recommendation**: B. The CLI rule already handles real ingredient text, and excluding optional
  ingredients keeps "missing" honest. Per-ingredient matches are shown, so a wrong fuzzy match is visible.
- **Status**: Decided (2026-12-14): option B

### D2: What the confirmed pantry update after cooking does

- **Options**: A: mark selected items out of stock; for items with a quantity, the owner may type the new
  quantity in the same sheet (no automatic arithmetic). Marking an item in stock again restores its stock
  state, not an edited quantity. B: also subtract the recipe's quantity from the pantry quantity when both
  parse as numbers in compatible units, shown for confirmation. C (scope change, not a way to close #189): no
  update after cooking in the alpha; would need the maintainer to amend R-11 in `docs/release-alpha.md`.
- **Recommendation**: A. It meets R-11's "deduction only after explicit confirmation" with presence data,
  needs no unit conversion, and never shows false precision (ADR-009). B can follow once grocery lists need
  quantities.
- **Status**: Decided (2026-12-14): option A

### D3: Renaming an item to a different name

- **Options**: A: offer Rename, which deletes the old item and adds the new name with the same stock state
  and details, in one change. B: no rename; the owner deletes and re-adds. C: allow changing the name in place
  (needs a format change: identity would no longer follow the name).
- **Recommendation**: A. It's what an owner expects, keeps ADR-025's derived identity, and needs no format
  change. If the new name is a live item, the rename is refused, both items stay untouched, and the owner is
  told. If the new name is a deleted item, that item is brought back with the old item's stock state and
  details, any of its own details the old item lacks are cleared, and the old item is deleted, in one change.
  (This differs from FR-005's re-add, which starts in stock with no details, because a rename carries the old
  item over.)
- **Status**: Decided (2026-12-14): option A

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-14 | Spec | Accepted by the maintainer, with D1: B, D2: A, D3: A |
