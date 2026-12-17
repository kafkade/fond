# Contract: projection guard and engine checks

Internal to `fond-store`; no change to the `fond-ffi` UniFFI surface or to any persisted format.

## `ProjectionGuard`

```text
Vault::projection_guard(&self) -> Result<ProjectionGuard<'_>, StoreError>
  if a guard is already active        -> Err(StoreError::Database { "projection guard already active" })
  flush the statement cache
  set mode = ProjectionOnly
  redefine the sentinel function      -> on SQLITE_BUSY (a statement is running): set mode = Open,
                                         Err(StoreError::Database { .. }); nothing was written
  Ok(guard)                              (every prepared statement is now expired and re-authorized on next run)

drop(ProjectionGuard)
  set mode = Open
  flush the statement cache
  redefine the sentinel function (expires statements prepared during the rebuild; an error is ignored, since
                                  a statement prepared under ProjectionOnly is only more restricted)
```

- Callers: `Vault::rebuild_projections` (guard taken after `unchecked_transaction`, dropped after commit) and
  `restore_snapshot`'s rebuild (`rebuild_projections_in(&Vault, &Transaction, cancelled)`), unchanged in where
  the guard starts and ends.
- Refusals use the existing `StoreError::Database` variant, the same one a denied write already produces, so
  the `fond-ffi` error mapping is unchanged; messages name the rule, never data.
- The authorizer callback (`projection_only`) keeps today's rules exactly (`projection.rs`); the test list in
  `the_rebuild_guard_denies_writes_outside_the_projection` is the conformance set.
- `docs/vault-format-v1.md` ("Projections") is updated to describe install-once-and-toggle and the
  no-live-statement rule.

## Engine checks

- `probe_engine()` gains no new fields. Tests assert floors: plain `sqlite_version >= 3.54.0`; sqlcipher build
  `cipher_version >= 4.20.0` and `sqlite_version >= 3.54.0` and provider `commoncrypto`
  (`crates/fond-store/tests/sqlcipher_vault.rs`, `crates/fond-store/tests/cipher_guard.rs`,
  `crates/fond-ffi/tests/client.rs`).
- The app's `AppStorageEngineTests` (`apple/FondApp/Tests/FondTests/LibraryModelTests.swift`) asserts the same
  floors on the shipped binary.
