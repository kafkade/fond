# Legacy database fixtures

Databases written by fond builds that migrated with `refinery`, before fond adopted kafkade-core's migration
runner ([spec 005](../../../../../specs/005-licence-migration-runner/spec.md), User Story 2). Tests open private
copies of them to check that a file from an earlier build is carried over once, and that a file from the other kind is
refused unchanged: the plain files in [`src/migration/tests.rs`](../../../src/migration/tests.rs), and the keyed vault in
[`migration_sets.rs`](../../migration_sets.rs).

| File | Kind | Step | Old mark (`application_id`) | Old history table | Key |
| --- | --- | --- | --- | --- | --- |
| `cli-v10.db` | CLI home | 10 (last) | `0x66636c69` ("fcli") | `refinery_schema_history` | none |
| `cli-v7.db` | CLI home | 7 | `0x66636c69` ("fcli") | `refinery_schema_history` | none |
| `vault-plain-v3.db` | app vault | 3 (last) | `0x666f6e64` ("fond") | `vault_schema_history` | none (plain SQLite) |
| `vault-plain-v1.db` | app vault | 1 | `0x666f6e64` ("fond") | `vault_schema_history` | none (plain SQLite) |
| `vault-keyed-v3.db` | app vault | 3 (last) | `0x666f6e64` ("fond") | `vault_schema_history` | SQLCipher, raw key of 32 bytes `0x5a` |

Each file has `user_version` 0, one made-up recipe ("Fixture Soup"), one note and one pantry item, and is a single
file in rollback-journal mode (`journal_mode = DELETE`), with no `-wal` or `-shm`.

They were made on 2026-12-26 from commit `fc55f17` (fond `main` before User Story 2) by temporary, ignored generator
tests in `crates/fond-store/src/db.rs` and `crates/fond-store/src/vault/tests.rs`:

```sh
cargo test -p fond-store --lib legacy_fixture_generator -- --ignored --test-threads 1
source apple/scripts/sqlcipher-env.sh
cargo test -p fond-store --features sqlcipher --lib generate_keyed_vault_fixture -- --ignored
```

The CLI files were opened with `FondDb::open` (`cli-v7.db`: claimed as a CLI file, then refinery stopped at step 7),
and their rows inserted with SQL. The vault files were written through the vault's own `init` (the step-1 file with
refinery stopped at step 1) and its `create_recipe`, `add_note` and `pantry_add`. The step-1 file held V002's
`sync_*` tables as `TEMP` tables while writing, so the file itself has none of them.

The generators were removed with `refinery`, so these files can't be made again. Don't edit them; `.gitattributes`
marks them binary.
