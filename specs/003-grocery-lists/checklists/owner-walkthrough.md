# Owner walk-through: grocery lists (T051)

**Purpose**: Record the manual walk-through of [quickstart.md](../quickstart.md) §4 on both owner devices.
**Feature**: [spec.md](../spec.md) · results feed the Verification table in [plan.md](../plan.md).

Use a development or TestFlight build that includes the grocery list screens.
Record each step per device as **Pass**, **Fail** (say what happened), or **Blocked** (say why).
A step not run stays blank; it is never marked Pass.

Build: \_\_\_\_\_\_\_\_ (commit or TestFlight build number) · Date: \_\_\_\_\_\_\_\_

| # | Step (quickstart §4) | Plan row | iPhone | Mac |
| --- | --- | --- | --- | --- |
| 1 | Open Groceries; add "Milk", "Lemons" with quantity 2, and "Zaatar": Milk is under Dairy & Eggs, Lemons under Produce. Move Zaatar to Spices & Seasonings. Time from opening Groceries to the first item showing. | FR-001, FR-002, SC-001 | | |
| 2 | Check Milk: it moves to In Cart. Relaunch, relock, unlock: still checked. Uncheck it. | FR-003, FR-004, SC-001 | | |
| 3 | Delete Lemons, then Undo: back with its quantity. | FR-005 | | |
| 4 | On a recipe the pantry partly covers, choose Add to Groceries: only missing ingredients are selected. Cancel: nothing added. Add again and confirm: only the selected ones, at the servings shown. Time it for a 12-ingredient recipe. | FR-007, FR-008, SC-002 | | |
| 4a | Open a recipe with no ingredients: there is no Add to Groceries, and the Ingredients heading says "This recipe lists none." | FR-007 (edge case) | | |
| 5 | Add a second recipe that shares an ingredient: one line, both recipes named, quantities added or side by side. Remove the first recipe (More ▸ Remove Recipe): only its items go. | FR-006, FR-009 | | |
| 6 | Check two items that are out in the pantry, then Clear: "Back in stock?" lists them, none selected. Dismiss it: cleared, pantry unchanged. Repeat and select one: only that pantry item is in stock. | FR-010 | | |
| 7 | Delete a recipe whose items are on the list: they hide and the footer counts them. Restore it: they're back. | FR-009 | | |
| 8 | Airplane mode (no Apple Account needed), relaunch, relock: list unchanged and usable. | FR-014 | | |
| 9 | Back up to Files and restore into a fresh vault; export and import into a clean vault: list and checked states identical (deleted items come back only from the snapshot). | FR-012, SC-006 | | |
| 10 | With the N-09 library and 300 items, time the list, one check, Add to Groceries for a long recipe, and Clear: each < 100 ms. | SC-003 | | |
| 11 | On iPhone, turn on Store Mode: bigger rows, Clear at the bottom. Relaunch: still on. On Mac there is no Store Mode. | FR-003 | | |

## Accessibility (FR-015)

| Check | Plan row | iPhone | Mac |
| --- | --- | --- | --- |
| VoiceOver reads each row as name, quantity, recipes, then "To buy" or "In cart"; Put in Cart and Move Back to List are announced and work. | FR-015 | | |
| VoiceOver reads the review and restock rows with whether they're selected, and the buttons with their count. | FR-015 | | |
| At the largest accessibility text size, the list, Store Mode, review, and restock sheet stay readable and every button is reachable. | FR-015 | | |
| A 200-character name and "味噌" / "Ψωμί" wrap in full in the list, the editor, and the review, and share a line with the same name typed again. | Edge cases | | |

## Dogfood (no single sitting)

| Check | Plan row | Result |
| --- | --- | --- |
| Over the dogfood period, no grocery action changed the pantry without a confirmed restock. | SC-010 | |

## Notes

Step 10 needs the N-09 fixture on the device: run `LibraryPerformanceTests` there and copy the grocery lines here.
