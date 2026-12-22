# Owner walk-through: pantry (T047)

**Purpose**: Record the manual walk-through of [quickstart.md](../quickstart.md) §4 on both owner devices.
**Feature**: [spec.md](../spec.md) · results feed the Verification table in [plan.md](../plan.md).

Use a development or TestFlight build from `main` at or after the pantry merges (#248, #252, #253).
Record each step per device as **Pass**, **Fail** (say what happened), or **Blocked** (say why).
A step not run stays blank; it is never marked Pass.

Build: \_\_\_\_\_\_\_\_ (commit or TestFlight build number) · Date: \_\_\_\_\_\_\_\_

| # | Step (quickstart §4) | Plan row | iPhone | Mac |
| --- | --- | --- | --- | --- |
| 1 | Unlock; open Pantry; add "Eggs", " eggs ", "EGGS": one item, in stock. Time from opening Pantry to the item showing. | FR-001, FR-002, SC-001 | | |
| 2 | Set Quantity 6; mark out; mark back in: quantity kept. Clear Quantity. | FR-003, FR-004 | | |
| 3 | Delete "Eggs"; add "eggs": back in stock, details empty. Delete it again and restore it from Recently Deleted: details kept. | FR-005 | | |
| 4 | Rename "Eggs" to "Free-range eggs"; rename another item onto that name: refused, both unchanged. | FR-002 | | |
| 5 | Open a recipe: coverage shows a count and a percentage; optional ingredients (`@?name{}`) are not listed as missing. | FR-006 | | |
| 6 | Cook it to the end: the offer lists matched items, none selected; Skip changes nothing. Cook again, select one, confirm: only that item is out. | FR-008, FR-009 | | |
| 7 | Airplane mode (no Apple Account needed), relaunch, relock, unlock: pantry unchanged. | FR-013 | | |
| 8 | Back up to Files and restore into a fresh vault; export and import into a clean vault: pantry identical (deleted items come back only from the snapshot). | FR-011, SC-005 | | |
| 9 | With the N-09 library (3,000 recipes, 500 pantry items), time the pantry list, a coverage view, and one stock change: each < 100 ms. | SC-002, N-09 | | |

## Accessibility (FR-014)

| Check | Plan row | iPhone | Mac |
| --- | --- | --- | --- |
| VoiceOver reads each row as name, quantity or "need …", use-by, then "In stock" or "Out of stock"; the Back in Stock button and the Mark Out / Back in Stock actions are announced and work. | FR-014 | | |
| The item editor's fields, In Stock switch, and use-by date are labeled and operable with VoiceOver. | FR-014 | | |
| At the largest accessibility text size, rows wrap instead of truncating names, and the Back in Stock button stays reachable. | FR-014 | | |
| Stock is never told by color alone: the Out and In Stock section headers and the row's "need …" or quantity say it. | FR-014 | | |

## Dogfood (no single sitting)

| Check | Plan row | Result |
| --- | --- | --- |
| Over the dogfood period, no cook, cook log, or import changed the pantry without a confirmed offer (review the pantry against what was confirmed). | SC-004 | |

## Notes

Step 9 needs the N-09 fixture on the device. `LibraryPerformanceTests` builds it in a temporary vault and
prints warm medians; run it on the device (`xcodebuild test -only-testing:FondTests/LibraryPerformanceTests`
against the signed iPhone, and the `Fond` scheme on the owner's Mac) and copy the pantry lines here. Owner-device
timing for the whole library is tracked in #199 and #218.
