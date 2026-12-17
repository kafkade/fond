# ADR-026: Projection guard installed once per vault and toggled per rebuild

**Status**: Accepted
**Date**: 2026-12-16
**Decision**: Install the projection-only SQLite authorizer once when a vault opens and switch it on only for
the length of a projection rebuild, expiring every prepared statement on each switch so each is re-authorized
before it runs again, and refusing to switch while any statement is running.
**Implements**: spec [002-sqlite-security-upgrade](../../specs/002-sqlite-security-upgrade/spec.md) D1-A
(#219); keeps the projection rule in [vault-format-v1](../vault-format-v1.md) ("Projections").

## Context

Search and browse projections are rebuilt from authored rows, on their own and inside a snapshot restore.
During a rebuild, a SQLite authorizer allows writes only to the projection tables, so neither fond's code nor
a trigger can change an authored row (AGENTS.md, principle 2). The guard used to install the authorizer at the
start of each rebuild and remove it at the end, through a shared `&Connection`.

`rusqlite` 0.41 made `Connection::authorizer` take `&mut self`. The vault exposes only shared access, vault
jobs reach it through a shared reference (`fond-ffi` `Ctx { db: &T }`), and a rebuild inside a restore runs
inside a `Transaction`, which dereferences only to `&Connection`. The upgrade to `rusqlite` 0.42 is needed for
CVE-2026-119375 (#219).

Installing an authorizer also had a side effect the old design relied on: `sqlite3_set_authorizer` expires every
prepared statement, so statements prepared earlier are re-authorized before they run again.

## Decision

- `Vault::open_keyed` installs one authorizer, while it still owns the connection mutably. The callback reads a
  per-vault mode (`Open` or `ProjectionOnly`) and in `Open` allows everything.
- A vault-owned RAII guard flushes the statement cache, switches the mode to `ProjectionOnly`, and redefines a
  sentinel SQL function registered at open. SQLite expires every prepared statement when an existing user
  function is redefined, and returns `SQLITE_BUSY` instead if a statement is running (`sqlite3CreateFunc`), so
  every statement, including FTS5's own cached ones on its shadow tables, is re-authorized under the new mode,
  and a rebuild started mid-statement fails closed. Dropping the guard does the same in reverse. A second guard
  while one is active is refused.
- The projection rules themselves are unchanged.

## Consequences

- The guard works with shared access, so vault jobs, the FFI handle, and snapshot restore keep their current
  shape, and the `rusqlite` upgrade needs no other change.
- Security keeps resting on SQLite's statement expiry, as before, now triggered by the sentinel function
  instead of by installing the authorizer. FTS5 keeps prepared statements on its shadow tables between calls, so
  a check that no statement exists would refuse every rebuild; expiry handles them, and a test proves a statement
  prepared before the switch is re-authorized when it runs during the rebuild.
- Every statement prepare calls the authorizer; in `Open` it returns at once. N-09 measures the cost.
- No `unsafe` code; `fond-store` enables `rusqlite`'s `functions` feature for the sentinel.

## Alternatives considered

- Give rebuilds exclusive access (`&mut` through the vault and the FFI handle, and restructure restore so the
  authorizer is installed before its transaction): larger blast radius across `fond-ffi` and snapshot restore.
- Wrap the connection in a `RefCell`: changes every connection access and can panic on nested borrows.
- Re-install the authorizer through raw FFI on each toggle to keep SQLite's expiry: bypasses `rusqlite`'s
  ownership of the boxed callback and risks freeing or leaking it.
- Refuse to switch while any prepared statement exists (`sqlite3_next_stmt`): FTS5's cached statements would make
  every rebuild fail.
