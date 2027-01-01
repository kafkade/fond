# Owner check: projection refresh (T020)

**Purpose**: Record the manual check of [quickstart.md](../quickstart.md) §3 on both owner devices.
**Feature**: [spec.md](../spec.md) · results feed the Verification table in [plan.md](../plan.md) (SC-002).

Use two development builds from this branch:

- **A**: the branch as it is (`PROJECTION_VERSION` 1).
- **B**: a test build with `PROJECTION_VERSION` raised to 2 in `crates/fond-store/src/vault/projection.rs`, made with
  `apple/build-xcframework.sh`. Don't commit it; regenerating the golden file isn't needed for a local build.

Use a library of about 3,000 recipes (the N-09 size), already opened once with build A.
Record each step per device as **Pass**, **Fail** (say what happened), or **Blocked** (say why).
A step not run stays blank; it is never marked Pass.

Build A: \_\_\_\_\_\_\_\_ · Build B: \_\_\_\_\_\_\_\_ (commit) · Date: \_\_\_\_\_\_\_\_

| # | Step (quickstart §3) | Plan row | iPhone | Mac |
| --- | --- | --- | --- | --- |
| 1 | With build A, unlock: nothing visible happens (no message, no delay, no flicker). | FR-003, D3 | | |
| 2 | Install build B and unlock. Right away, scroll the list and search: no delay you can feel. | FR-005, SC-002 | | |
| 3 | Within a few seconds the library reloads once; nothing asks for attention, and nothing in it is lost or changed. | FR-004, FR-008, SC-002 | | |
| 4 | With build A, restore a backup (the library is current at version 1 again). Install build B, unlock, and lock again at once. Unlock: the list and search work, and the refresh finishes. | FR-006, SC-004 | | |
| 5 | Unlock build B again: no second refresh (nothing reloads). | SC-005 | | |
| 6 | Reinstall build A over B and unlock: nothing visible happens, and nothing is rebuilt backwards. | FR-010 | | |

## Notes

<!-- Anything unexpected: timings, a reload you noticed, an error. -->
