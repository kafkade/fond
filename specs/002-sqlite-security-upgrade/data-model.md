# Data model: Upgrade bundled SQLite and SQLCipher past CVE-2026-119375

No persisted data changes: no schema, migration, vault, snapshot, export, or sync format change (spec FR-008).
The two entities below are runtime state.

## Storage engine (reported, never stored)

| Field | Meaning | Required after this feature |
| --- | --- | --- |
| `sqlite_version` | `sqlite_version()` of the linked library | ≥ 3.54.0 in every build (FR-001, FR-002) |
| `cipher_version` | `PRAGMA cipher_version`, `None` in the plain build | ≥ 4.20.0 in the encrypted build (FR-002) |
| `cipher_provider` | `PRAGMA cipher_provider` on a keyed connection | `commoncrypto` on every Apple slice (FR-003) |

Reported by `fond_store::probe_engine()` (`crates/fond-store/src/cipher.rs`) and `fond_ffi::storage_engine()`
(`StorageEngineDto`).

## Projection mode (per open vault, in memory)

| State | Authorizer behavior | Entered by | Left by |
| --- | --- | --- | --- |
| `Open` (default) | every action allowed | opening the vault; dropping the guard | — |
| `ProjectionOnly` | `projection_only` rules: writes only to projection tables and `proj_fts` shadows, read-only `data_version` pragma; DDL, `ATTACH`, temp-schema writes, other pragmas denied | `ProjectionGuard` entry: the cache is flushed and every prepared statement expired; refused while a statement is running | guard drop (success, error, cancel, or unwind), which flushes and expires again |

Invariants:

- Exactly one authorizer is installed per connection, at open, and never replaced.
- Every statement prepared before a switch is expired by it and re-authorized under the new mode before it runs
  again (FR-006); a switch while a statement is running fails closed.
- At most one guard is active; a second request is refused.
- The mode lives only in memory: reopening a vault always starts in `Open`.
