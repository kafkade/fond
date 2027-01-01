# Contract: vault and FFI surface (006)

The interfaces this feature adds. Names are the intended ones; signatures may change in review, but each must keep the
listed behavior.

## `fond-store` — `vault/projection.rs`

| Item | Behavior |
| --- | --- |
| `pub const PROJECTION_VERSION: u32` | The current reading of recipes; starts at 1 |
| `Vault::projection_status() -> ProjectionStatus { Current, Due, Newer }` | Reads only. `Due` when the key is missing and the library has any recipe, or the key is lower than the constant; `Newer` when it is higher; otherwise `Current` |
| `Vault::refresh_step(after: Option<Uuid>, budget: Duration) -> RefreshStep { Next { after, projected, parse_errors }, Done { projected, parse_errors } }` | One transaction under the projection guard: re-project recipes with ID greater than `after`, in ID order, until `budget` has elapsed (at least one recipe) or none remain; reassign display slugs; on the last step, drop the guard and write `projection_version`; commit. Writes nothing outside the projection tables and that key |
| `Vault::mark_projection_current()` | Write the key when the library has no recipe (the due check of a new library) |
| Snapshot restore, open-export import, sync join | Each also writes `projection_version` in its transaction (restore after its existing rebuild) |

## `fond-ffi` — `FondVault`

| Method | Returns | Behavior |
| --- | --- | --- |
| `refresh_projections_if_due()` | `ProjectionRefreshDto { Current \| Refreshed { projected, parse_errors } }` | Checks the status in one job; if due, runs `refresh_step` jobs (budget 15 ms) through `handle.run` until done; if empty, marks current. `Newer` returns `Current`. A closed or replaced vault ends it with `Closed` or `Cancelled`; nothing partial is visible beyond whole recipes |

Errors map to existing `FondError` variants; none carries recipe text.

## Swift (`apple/FondApp/Sources`)

- `LibraryModel.attach(_:)`: after its first `reloadAll()`, starts the refresh on a tracked task (so `detach()`
  cancels it). On `.refreshed`, calls `reloadAll()`. Errors are ignored (the next unlock retries).
- No new screen, setting, or message (D3-A).
