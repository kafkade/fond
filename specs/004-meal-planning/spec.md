# Feature Specification: Meal planning

**Feature Branch**: to be created by the maintainer (spec directory `specs/004-meal-planning`)

**Created**: 2026-12-24

**Status**: Accepted

**Input**: User description: "#191 feat(app): meal planning. R-13 (M1.5). Assign recipes to dates and slots; move and remove; feeds the grocery list. Delete, backup, restore, export, and op-model fixtures per the entity matrix. Depends on #177."

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Plan the week's meals (Priority: P1)

The owner opens Plan on iPhone or Mac and sees this week, day by day. They choose a day and a meal (Breakfast,
Lunch, Dinner, or Snack), pick a recipe from the library, and it appears there. A meal can hold several recipes
(a main and a side). They can look at other weeks, open a planned recipe to read or cook it, and remove one,
with Undo.

**Why this priority**: seeing what's for dinner all week is the core of R-13 and is useful with no grocery link.

**Independent Test**: on a vault with a few recipes, plan meals on several days, go to another week and back,
remove one and undo; relaunch in airplane mode; the plan is unchanged.

**Acceptance Scenarios**:

1. **Given** an empty week, **When** the owner adds Chicken Adobo to Wednesday dinner, **Then** it shows under
   Wednesday, Dinner, and stays there after relaunch, relock, and unlock.
2. **Given** Wednesday dinner has Chicken Adobo, **When** the owner adds Garlic Rice to the same meal, **Then**
   both show, in the order they were added.
3. **Given** the plan shows this week, **When** the owner goes to next week and plans a meal, **Then** it shows
   only in that week, and one action returns to this week with today marked.
4. **Given** a planned recipe, **When** the owner opens it, **Then** the recipe screen opens and Start Cooking
   works as it does from the library.
5. **Given** a planned recipe, **When** the owner removes it from the plan, **Then** only that entry goes, the
   recipe itself is untouched, and Undo brings the entry back to the same day and meal.
6. **Given** no recipes in the library, **When** the owner opens Plan, **Then** the screen explains that recipes
   come first and offers a way to add one.

---

### User Story 2 - Shop for the planned week (Priority: P2)

From the plan, the owner chooses Add to Groceries. fond shows one review for the shown week: the planned recipes,
and their ingredients split into what to buy, what the pantry has, and what's optional. The owner adjusts the
selection and confirms; the selected ingredients join the grocery list, each remembering its recipe (per D3).

**Why this priority**: it completes journey J8 (pantry, plan, list) and the "or the meal plan" part of R-12. It
needs US1 to have something to shop for.

**Independent Test**: with a known pantry and three planned fixture recipes, the review selects exactly the
ingredients the pantry lacks; confirming adds exactly the selected ones, credited to the right recipes.

**Acceptance Scenarios**:

1. **Given** three recipes planned from today to the end of the week, **When** the owner chooses Add to
   Groceries, **Then** one review covers all three, with ingredients the pantry lacks selected and covered and
   optional ones listed but not selected.
2. **Given** the review is open, **When** the owner confirms, **Then** exactly the selected ingredients are added
   as one change, and the grocery list combines and credits them as it does for a single recipe.
3. **Given** a recipe is planned twice in the range, **When** the review opens, **Then** its ingredients are
   counted twice, and the review says it's planned twice.
4. **Given** a planned recipe already has items on the grocery list, **When** the review opens, **Then** that
   recipe is marked "Already on your list" and starts left out, and the owner can include it.
5. **Given** today is Thursday, **When** the review opens for this week, **Then** meals from Monday to Wednesday
   are left out.
6. **Given** the review is open, **When** the owner cancels or the app closes, **Then** the grocery list doesn't
   change.
7. **Given** ingredients were added from the plan, **When** the owner later moves or removes a planned meal,
   **Then** the grocery list doesn't change, and Remove Recipe on the list still removes that recipe's items.
8. **Given** the review is open, **When** the owner changes a recipe from 4 to 6 servings, **Then** its quantities
   update as they would on the recipe screen, and the plan and recipe are unchanged (per D2).

---

### User Story 3 - Change the plan as the week changes (Priority: P3)

Plans slip. The owner moves Wednesday's dinner to Friday, or from dinner to lunch, in one action. While reading
a recipe, they can also put it on the plan without leaving it.

**Why this priority**: moving can be done as remove and add again, so US1 works without it, but R-13 requires it
and it's what makes a plan survive a real week.

**Independent Test**: move an entry to another day and another meal; add a recipe to the plan from its own
screen; each shows in the new place only, after relaunch too.

**Acceptance Scenarios**:

1. **Given** Chicken Adobo is on Wednesday dinner, **When** the owner moves it to Friday lunch, **Then** it shows
   only on Friday lunch, and it's the same entry, not a copy.
2. **Given** an entry was just moved, **When** the owner chooses Undo, **Then** it returns to its previous day and
   meal.
3. **Given** a recipe is open, **When** the owner chooses Add to Plan and picks a day and meal, **Then** it is
   planned there and the recipe stays open.
4. **Given** the owner uses VoiceOver or a keyboard, **When** they move an entry, **Then** they can do it without
   dragging.

---

### Edge Cases

- The same recipe may be planned any number of times, including twice in one meal; each is its own entry.
- When a planned recipe is deleted, ADR-025 hides its entries until it's restored. The week says how many are
  hidden, so nothing disappears silently, and restoring the recipe brings them back.
- A planned recipe whose text changed since shows its current title, and the grocery review uses its current
  ingredients.
- Planned dates are calendar days with no time or time zone: Wednesday dinner stays on Wednesday when the owner
  travels, or when daylight saving starts or ends. "Today" is the device's current day and updates at midnight
  while the plan is open.
- A week can span two months or years. The first day of the week follows the device's region setting.
- A stored meal name that isn't one of the four (from an import or a later version) is shown under its own name
  after them. It is never dropped or rewritten.
- A planned recipe with no ingredients, or whose text can't be read, is named in the grocery review as adding
  nothing; the others can still be added.
- If a planned recipe changes or is deleted while the grocery review is open, nothing is added until the review
  has reloaded and the owner confirms again.
- A week with nothing planned from today onward has no Add to Groceries action.
- Two devices that each start a plan offline end up with two stored plans; the app shows them as one.
- Two devices moving the same entry, or one moving while the other removes it, resolve by ADR-025 §6.6. The
  result is one device's whole move, never the day from one and the meal from the other.
- Relock, restore, or termination during any plan change, including Add to Groceries, leaves the whole change
  or none of it.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Users MUST be able to assign any visible recipe to a calendar date and one of four meals:
  Breakfast, Lunch, Dinner, or Snack. A meal MUST accept several recipes and the same recipe more than once.
- **FR-002**: The plan MUST be shown one week at a time, by day in date order and by meal in the order above, with
  today marked. Users MUST be able to go to earlier and later weeks and return to this week in one action. On
  iPhone the week is a strip of its seven days, showing how much each has planned, above one selected day's meals
  (the maintainer's mockup choice, 2026-12-24).
- **FR-003**: Recipes in one meal MUST be shown in the order they were added, the same on every device.
- **FR-004**: Users MUST be able to find the recipe to plan by the library's search and tags, and to open a
  planned recipe from the plan.
- **FR-005**: Users MUST be able to add a recipe to the plan from the recipe screen by choosing a date and meal.
- **FR-006**: Users MUST be able to move an entry to another date, another meal, or both in one action that keeps
  the entry's identity. Moving MUST be possible without a drag gesture. The recorded change MUST carry both the
  date and the meal, so concurrent moves resolve to one whole move.
- **FR-007**: Users MUST be able to remove an entry without affecting the recipe. A removal or move MUST offer
  Undo, which restores exactly what it changed.
- **FR-008**: Entries whose recipe is deleted MUST be hidden, counted on the week they belong to, and shown again
  if the recipe is restored.
- **FR-009**: Users MUST be able to add the shown week's planned recipes to the grocery list through one review
  that covers entries from today onward, lists the recipes, preselects the ingredients that in-stock pantry
  items don't cover, shows covered and optional ingredients unselected, and adds only what the owner confirms,
  as one change (per D3).
- **FR-010**: The review MUST count a recipe once per planned entry in the range. It MUST leave out, by default,
  recipes that already have items on the grocery list, and say so. Users MUST be able to include or leave out
  each recipe.
- **FR-011**: The review MUST use the same ingredient, scaling, and pantry-coverage rules as adding a single
  recipe (003-grocery-lists FR-007, FR-008), at the servings given by D2, so both give the same rows for the
  same recipe and servings. Users MUST be able to change each recipe's servings in the review, starting from the
  recipe's own; a recipe that states no servings is used as written.
- **FR-012**: Items added from the plan MUST record their recipe, so the grocery list combines, credits, and
  removes them as it does today. Later plan changes MUST NOT change the grocery list, and grocery changes MUST
  NOT change the plan. Neither may change the pantry.
- **FR-013**: Every plan action (add, move, remove, undo) and the confirmed Add to Groceries MUST each be one
  vault transaction that records all its sync ops, so plans sync (R-15), back up and restore (R-14), and export
  to the JSON overlay as the entity matrix in `docs/release-alpha.md` states.
- **FR-014**: Removed entries MUST be excluded from the plan and the open export, kept in vault snapshots, and
  synced as tombstones.
- **FR-015**: What is planned and when MUST never appear in logs, crash reports, notifications, widgets, or any
  network request other than encrypted sync (N-01, N-02, N-13).
- **FR-016**: Meal planning MUST work fully offline and without an Apple Account (N-03).
- **FR-017**: Plan screens MUST meet the accessibility baseline: VoiceOver labels and actions on all controls,
  Dynamic Type, and today not conveyed by color alone (N-10).
- **FR-018**: Meal planning MUST be available on iPhone and Mac in the one multiplatform app (N-06).
- **FR-019**: Op-model fixtures MUST define the sync ops and expected merged result for plan create, entry
  create, move, remove, restore (Undo), and add to groceries from the plan, and for concurrent move versus move,
  move versus remove, the same recipe planned on two devices, plans created on two devices, and a recipe deleted
  while it's planned. Each concurrent case lists its expected state and recorded losing values (ADR-025 §6.6)
  and is checked in every permutation of delivery order and with a duplicate delivery. This is the M1.5 sync
  gate; remote apply and live two-device proof are M2.
- **FR-020**: Plan calls across the app/core boundary MUST follow N-08: no panic escapes, network work never holds
  the vault, and lock, restore, and migration cancel or finish pending plan work without a partial change.

### Key Entities *(include if feature involves data)*

- **Meal plan** (household, synced): a name, an optional start date, deleted flag, created and updated times. The
  app uses one per D1 and shows no name. Already defined in the vault, snapshot, export, and sync formats.
- **Meal entry** (household, synced): the plan it belongs to, a date, a meal, a recipe, deleted flag, created and
  updated times. Date, meal, and recipe are all required, and duplicates are allowed. Already defined; it has no
  field for servings (D2) or free text (D4).
- **Week view** (derived, never stored): the entries of seven days, grouped by day and meal, with a count of
  hidden ones.
- **Week grocery review** (ephemeral, device-local): the planned recipes in range and their ingredients, each to
  buy, in the pantry, or optional; discarded on cancel.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: The owner can plan a known recipe for a given day and meal in under 10 seconds, and five dinners in
  under 2 minutes.
- **SC-002**: Moving an entry to another day takes at most three actions.
- **SC-003**: From the plan, the owner can put a five-recipe week on the grocery list in at most three actions
  (open, review, confirm) when the preselection is right.
- **SC-004**: With 3,000 recipes, 1,000 plan entries across a year, 300 grocery items, and 500 pantry items,
  opening a week, each plan action, and the review and confirmation for 14 planned recipes each complete in
  under 100 ms on the owner's iPhone and Mac.
- **SC-005**: For fixture weeks and pantries, the review preselects exactly the expected ingredients and
  quantities in 100% of cases, on both platforms.
- **SC-006**: Tests across time-zone changes, daylight-saving changes, year ends, and Sunday-, Monday-, and
  Saturday-first regions show every entry on the date it was planned for in 100% of cases.
- **SC-007**: A vault snapshot restore and an open-export import into a clean vault reproduce every live plan and
  entry with identical fields and identity; snapshots also reproduce removed entries.
- **SC-008**: A scan of the app container after planning finds no plaintext markers from planned recipes,
  including in staging, caches, and app-switcher snapshots (N-02 procedure in `docs/plaintext-at-rest.md`).
- **SC-009**: Every op-model fixture in FR-019 produces its expected state and recorded losing values in every
  permutation of delivery order and with duplicate delivery.
- **SC-010**: Tests show that locking, restoring, or migrating the vault during a plan action or Add to Groceries
  leaves no partial change, raises no crash across the app/core boundary, and leaves no vault handle open after
  relock (N-08).

## Assumptions

- One user and one Apple ID (OD-6); plans are household-scoped with no owner.
- The four meals and their order are fixed, as in the CLI. They are stored as lowercase English words and shown
  with their display names.
- A typical week has 5 to 14 planned recipes, and past weeks are kept until the owner removes them.
- The shown week is the shopping range. Shopping for two weeks means doing it once for each.
- "Already on your list" is known only while a recipe's items are still on the grocery list. After the cart is
  cleared, the same planned recipe is offered again, because the plan doesn't record what was bought.
- The grocery list, its review rules, and Remove Recipe from 003-grocery-lists are reused, not changed.
- Mockups of the week, the move and add flows, and the grocery review are chosen by the maintainer during
  planning, as for the pantry and grocery lists.

## Traceability *(mandatory)*

- **Release requirements**: R-13 (meal planning; journey J8, stage M1.5) and the "or the meal plan" part of R-12
  that 003-grocery-lists left to this feature. Coverage obligations from the entity matrix: R-14 (backup,
  restore, export), R-15 (synced entity; op-model fixtures now, live sync in M2), R-16 and R-17 (conflict,
  deletion, and version safety; proven in M2 with #195 and #196). Reads R-11 (pantry coverage). Constraints:
  N-01, N-02, N-03, N-05, N-06, N-08, N-09, N-10, N-13.
- **Issue**: #191. It also covers the meal-plan part of #190's first acceptance item.
- **Related ADRs**: [ADR-009](../../docs/adr/009-pantry-model.md) (the pantry changes only on confirmation),
  [ADR-024](../../docs/adr/024-iphone-mac-first-product-direction.md),
  [ADR-025](../../docs/adr/025-sync-protocol-v1.md) §6.3 (`meal_plan`, `meal_entry`; duplicates allowed) and
  §6.6 (dependents of a recipe are hidden, not deleted). [ADR-016](../../docs/adr/016-multi-recipe-coordination.md)
  (coordinating several recipes for one meal) is not used; release-alpha excludes it.

## Current behavior and evidence *(mandatory)*

| Surface | Current behavior | Source |
| --- | --- | --- |
| Vault schema | `meal_plans` (household, `name`, optional `start`, `deleted`, timestamps) and `meal_entries` (household, `plan`, `date`, `meal`, `recipe`, `deleted`, timestamps; `date`, `meal`, and `recipe` are `NOT NULL`) exist, with indexes on `plan` and `recipe` and none on `date`. | `crates/fond-store/vault-migrations/V001__vault_format_v1.sql` |
| Vault writes | The generic entity calls accept both kinds. There is no typed plan API and no way to read a week. | `crates/fond-store/src/vault/schema.rs`; `crates/fond-store/src/vault/entity.rs` |
| Vault tests | One test creates a plan and a "dinner" entry; none covers moving, removing, or merging. | `crates/fond-store/src/vault/tests.rs` (`Week 49`) |
| Snapshot | Both tables are included with all columns, deleted rows too. An entry must have its plan; its recipe may be missing. | `crates/fond-store/src/vault/snapshot.rs`; `docs/snapshot-format-v1.md` |
| Open export | Live plans and entries are written to the JSON overlay and imported into a new library. A deleted plan with live entries is exported with `"deleted": 1`. | `crates/fond-store/src/vault/export.rs`; `docs/export-format-v1.md` |
| Sync protocol | `meal_plan` and `meal_entry` have UUIDv7 identity; entries allow duplicates; entries of a hidden recipe are hidden. Not yet exercised: remote apply is #195. | `docs/adr/025-sync-protocol-v1.md` §6.3, §6.6 |
| Grocery feed | A recipe's reviewed ingredients can be added in one change, one recipe at a time. The review scales, matches the pantry, and refuses a recipe that changed. | `crates/fond-ffi/src/grocery.rs` (`grocery_review`, `grocery_add_from_recipe`) |
| CLI | The file-based home has named plans with the same four meals, and builds a list from a plan on the fly. It counts a recipe planned twice only once. The app's vault can't use it. | `crates/fond-store/src/meal_plan.rs` (`VALID_MEALS`); `crates/fond-store/src/grocery.rs` (`SELECT DISTINCT recipe_slug`) |
| App | No plan screens. Pantry and Groceries are library destinations (sidebar on Mac and iPad, toolbar on iPhone); the recipe screen has Add to Groceries. | `apple/FondApp/Sources/LibraryView.swift`; `apple/FondApp/Sources/RecipeView.swift` |

## Data, security, and recovery *(mandatory)*

- **Persisted data and migrations**: Unchanged format with the decisions below. The tables, op shapes,
  snapshot columns, and export overlay exist at v1. D2-B or D4-B would each need a migration and new versions of
  the vault, snapshot, export, and sync formats. If planning finds that reading a week needs an index on `date`,
  that is a vault migration to be decided in the plan; it changes no format that leaves the device.
- **Encryption, keys, and secrets**: Plan data lives only in the encrypted vault and travels only inside sync
  envelopes, encrypted snapshots, and (after the plaintext warning) open exports. No new keys, plaintext caches,
  widgets, or temp files.
- **Interruption and recovery**: each plan action is one vault transaction; relock, restore, migration,
  termination, or failure keeps all of it or none. The grocery review is ephemeral: if the app closes first,
  nothing changes. Undo lasts a few seconds; after that, snapshots still hold removed entries.
- **Privacy**: what the household eats and when is authored content. It never appears in logs, notifications,
  crash reports, widgets, the system calendar, or network requests other than encrypted sync.

## Out of scope

- Reminders or notifications about planned meals, and Calendar or Reminders export.
- Suggested or automatic plans, repeating meals, plan templates, and copying a week.
- Several named plans, and sharing a plan with other people (D1; sharing is post-alpha).
- Setting a serving or cooking time from the plan, or coordinating several recipes for one meal (excluded by
  release-alpha). Start Cooking from an opened recipe works as today.
- Marking a planned meal as cooked, or linking it to the cook log.
- Tracking leftovers, nutrition totals, or cost.
- Month and list views.
- Live two-device sync proof of plan data (M2, with #195).
- Migrating plans from the CLI home (R-02 excludes legacy overlay data).

## Decisions

### D1: One ongoing plan or several named plans

- **Options**: A: one ongoing plan, a calendar the owner moves through week by week, created on first use, with
  no plan management. B: named plans the owner creates and deletes ("Week 49", "Holidays"), as in the CLI.
- **Recommendation**: A. The question is "what's for dinner on Wednesday", and one calendar always has one
  answer. Named plans could overlap on the same day and add steps before the first meal. The format still allows
  several plans later.
- **Status**: Decided (2026-12-24): option A

### D2: Servings for a planned meal

- **Options**: A: don't store servings with the plan. The grocery review starts at each recipe's own servings,
  and the owner can change them per recipe there, for that shopping trip. No format change. B: store servings on
  each entry ("Saturday, for 6"), used by the grocery review and shown on the plan. This needs a new optional
  field, so a migration and new vault, snapshot, export, and sync versions.
- **Recommendation**: A for the alpha. It gets the right amounts onto the list, which is where servings matter
  most, without touching the formats. The cost is that a changed number isn't remembered. If you expect to plan
  for guests often, choose B now: it's cheapest before sync goes live in M2, because after that a device on an
  older version pauses sync until it's updated (R-17).
- **Status**: Decided (2026-12-24): option A

### D3: How the plan feeds the grocery list

- **Options**: A: one review for the shown week, from today onward, with each recipe that can be left out and
  recipes already on the list left out at first. B: no combined review; the owner opens Add to Groceries on each
  planned recipe. C: planned recipes go on the grocery list automatically and follow the plan as it changes.
- **Recommendation**: A. It is one pass for the weekly shop and keeps the pantry's and grocery list's rule that
  nothing changes without confirmation. B takes five passes for five dinners. C would change the list while
  someone is shopping from it.
- **Status**: Decided (2026-12-24): option A

### D4: Meals that aren't recipes

- **Options**: A: only recipes can be planned. B: also allow a short text such as "Leftovers" or "Eating out".
  The stored entry requires a recipe, so this is a format change like D2-B, and older versions could not read
  such an entry.
- **Recommendation**: A for the alpha. R-13 asks for recipes, and an empty meal is an acceptable stand-in for
  eating out. If you choose D2-B, consider B at the same time so the formats change only once.
- **Status**: Decided (2026-12-24): option A

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-24 | Spec | Accepted by the maintainer ("accept spec with the recommended decisions"), with D1: A, D2: A, D3: A, D4: A |
