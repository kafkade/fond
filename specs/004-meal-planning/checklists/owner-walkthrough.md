# Owner walk-through: meal planning (T046)

**Purpose**: Record the manual walk-through of [quickstart.md](../quickstart.md) §4 on both owner devices.
**Feature**: [spec.md](../spec.md) · results feed the Verification table in [plan.md](../plan.md).

Use a development or TestFlight build that includes the Plan screens.
Record each step per device as **Pass**, **Fail** (say what happened), or **Blocked** (say why).
A step not run stays blank; it is never marked Pass.

Build: \_\_\_\_\_\_\_\_ (commit or TestFlight build number) · Date: \_\_\_\_\_\_\_\_

| # | Step (quickstart §4) | Plan row | iPhone | Mac |
| --- | --- | --- | --- | --- |
| 1 | Open Plan: this week shows, today is marked. Time planning one known recipe, then five dinners. | FR-002, SC-001 | | |
| 2 | Put two recipes on one dinner; open one from the plan and start cooking it. | FR-001, FR-004 | | |
| 3 | Go to next week and plan a meal; return to this week in one action. | FR-002 | | |
| 4 | Move Wednesday's dinner to Friday lunch, then Undo. Move it again without dragging (Move… in its menu). Count the actions. | FR-006, FR-007, SC-002 | | |
| 5 | Remove an entry, then Undo. | FR-007 | | |
| 6 | From a recipe, choose Add to Plan: the recipe stays open and the entry is on the plan. | FR-005 | | |
| 7 | Add to Groceries for the week: only missing ingredients are selected, and past days are left out. Change one recipe's servings: its amounts change. Cancel: nothing added. Do it again and confirm: the list has exactly the selected items. Count the actions for a five-recipe week. | FR-009, FR-010, FR-011, SC-003 | | |
| 8 | Open the review again: those recipes say "Already on your list" and are left out. | FR-010 | | |
| 9 | Delete a planned recipe: the week says one is hidden. Restore it: it's back. | FR-008 | | |
| 10 | Airplane mode (no Apple Account needed), relaunch, relock: the plan is unchanged. | FR-016 | | |
| 11 | Change the time zone by many hours and relaunch: every meal is on the same day. Change the region to one with a Sunday or Monday week start: the week starts there. | SC-006 | | |
| 12 | Leave the plan open over midnight: today moves. | FR-002 | | |
| 13 | Back up to Files and restore into a fresh vault; export and import into a clean vault: the plan is identical. | FR-014, SC-007 | | |
| 14 | With the N-09 library, time opening a week, one move, and the review for a full week: each < 100 ms. | SC-004 | | |

## Accessibility (FR-017)

| Check | Plan row | iPhone | Mac |
| --- | --- | --- | --- |
| VoiceOver reads each day in the strip as its date, "today" where it is, and its number of meals; each meal as its title and meal; Move and Remove are announced and work. | FR-017 | | |
| VoiceOver moves a meal and adds from a recipe through the week grid: each square reads its day, meal, and what's planned, and the meal's current square says so. | FR-017 | | |
| At the largest accessibility text size, the week, the picker, the week grid, and the review stay readable and every button is reachable. | FR-017 | | |

## Dogfood (no single sitting)

| Check | Plan row | Result |
| --- | --- | --- |
| Over the dogfood period, no plan action changed the grocery list or the pantry without a confirmed Add to Groceries. | FR-012 | |

## Notes

Step 14 needs the N-09 fixture on the device: run `LibraryPerformanceTests` there and copy the plan lines here.
