# Contract: opening and migrating fond's databases (User Story 2)

What `FondDb` (the CLI home) and `Vault` (the app's library) do when they open a database, after the change. The
runner's own interface is [kafkade-core's contract](https://github.com/kafkade/kafkade-core/blob/main/specs/003-store-migration-runner/contracts/runner.md).
The states and marks are in the [data model](../data-model.md#migration-sets-user-story-2).

## Public surface

Unchanged: `FondDb::open`, `FondDb::open_keyed`, `FondDb::open_memory`, `Vault::open_keyed`, and over the FFI
`FondVault::open` and `FondClient::new`, with the same arguments and results. `StoreError` keeps its variants; what each
refusal maps to is below.

New, crate-public in `fond-store`, for tests: `CLI_MIGRATIONS` and `VAULT_MIGRATIONS`, each a
`kafkade_store::MigrationSet`.

Removed: `crate::vault::claim_format`, `Format`, `is_vault`, and the `refinery` dependency.

## Order on open

For both kinds:

1. Open the file. For a keyed file, prove the key with checkpoint-on-close **off**, as today.
2. Turn foreign keys on (a connection setting, not a write).
3. Read the state in **one read snapshot**: the runner's `progress`, and for a vault that has `vault_meta`, also its
   `format` and `format_version`, as today: an unknown format is `NotAVault`, a newer version `UnsupportedVaultFormat`.
4. Refuse, writing nothing, anything the "Opening" table refuses.
5. Accept: for a keyed file, turn checkpoint-on-close back on.
6. `migrate`. A refusal here (another opener claimed the empty file for the other set) also comes before any write by
   fond.
7. Only then: `journal_mode = WAL`, and for the vault `synchronous = NORMAL` and the projection authorizer.

Until 2026-12-26 a step between 5 and 6 carried over, under the write lock and in one transaction, a file made by a build
that migrated with `refinery`, and cleared an old mark on an empty file. The maintainer removed it that day because no
kafkade app has real-world data ([plan Revisions](../plan.md#revisions)); such a file is now refused as `NotAVault`,
unchanged.

## Errors

| From | Vault opener | CLI opener |
| --- | --- | --- |
| `AnotherSet`, `UnmarkedNumbered`, or `UnmarkedNotEmpty` | `NotAVault` | `NotAVault` |
| `Ahead` | `UnsupportedVaultFormat { found: "step N" }` | `Migration { message }` |
| `StepFailed` | `Migration { message }`, naming the set, step and step name | same |
| `ReadOnly`, `Database` | `Database { message }` | same |
| `InvalidSet`, `NotAdoptable` | `Migration { message }` (a mistake in fond) | same |

No message includes SQL results or table contents. The FFI keeps its error kinds (`FondError::NotAVault`,
`UnsupportedVaultFormat`, `Migration`, `Database`), so the app's screens don't change.

## Unchanged guarantees

- A vault is never migrated as a CLI home, nor the reverse, and two openers racing on one new file can't both migrate it.
- No file is created, reset, replaced or emptied because of the change.
- `FORMAT_VERSION` stays 1; tables, ops, snapshots, exports and sync don't change.
- Opening an existing vault writes no ops.
