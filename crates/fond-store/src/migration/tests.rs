//! Carrying over and refusing files on open (spec 005 T041–T043 and the review's P6 revision,
//! `contracts/open-and-migrate.md`). Plain files only; the keyed vault is in
//! `tests/migration_sets.rs`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};

use rusqlite::Connection;

use super::FAIL_CARRY_OVER;
use crate::legacy::{CLI_OLD_MARK, VAULT_OLD_MARK};
use crate::{FondDb, StoreError};

const VAULT_MARK: i32 = 0xaa86_6721_u32.cast_signed();
const CLI_MARK: i32 = 0x6716_d7db;

fn fixture(dir: &Path, name: &str) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/legacy")
        .join(name);
    let to = dir.join(name);
    std::fs::copy(from, &to).unwrap();
    to
}

fn open_vault(path: &Path) -> Result<Connection, StoreError> {
    let mut conn = Connection::open(path)?;
    crate::vault::init(&mut conn)?;
    Ok(conn)
}

fn open_cli(path: &Path) -> Result<FondDb, StoreError> {
    FondDb::open(path)
}

/// Change a copy with a plain connection, as another program might.
fn edit(path: &Path, sql: &str) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(sql).unwrap();
}

#[derive(Debug, PartialEq, Eq)]
struct State {
    mark: i32,
    step: i32,
    schema: Vec<String>,
    rows: Vec<(String, i64)>,
}

/// The header values, the schema, and the row count of every table.
fn state(path: &Path) -> State {
    let conn = Connection::open(path).unwrap();
    let mark = conn
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .unwrap();
    let step = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    let mut stmt = conn
        .prepare("SELECT type, name, coalesce(sql, '') FROM sqlite_master ORDER BY type, name")
        .unwrap();
    let objects: Vec<(String, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let rows = objects
        .iter()
        .filter(|(kind, name, sql)| {
            kind == "table" && !name.starts_with("sqlite_") && !sql.contains("VIRTUAL")
        })
        .map(|(_, name, _)| {
            let n = conn
                .query_row(&format!("SELECT count(*) FROM \"{name}\""), [], |r| {
                    r.get(0)
                })
                .unwrap();
            (name.clone(), n)
        })
        .collect();
    State {
        mark,
        step,
        schema: objects
            .into_iter()
            .map(|(kind, name, sql)| format!("{kind} {name} {sql}"))
            .collect(),
        rows,
    }
}

fn has_table(path: &Path, name: &str) -> bool {
    state(path)
        .schema
        .iter()
        .any(|s| s.starts_with(&format!("table {name} ")))
}

/// A refused file in rollback-journal mode: the same bytes, and no WAL files.
fn assert_untouched(path: &Path, before: &[u8]) {
    assert_eq!(std::fs::read(path).unwrap(), before, "bytes changed");
    for suffix in ["-wal", "-shm", "-journal"] {
        let side = format!("{}{suffix}", path.display());
        assert!(!Path::new(&side).exists(), "{side} appeared");
    }
}

fn cli_rows(path: &Path) -> (String, String, String) {
    let conn = Connection::open(path).unwrap();
    conn.query_row(
        "SELECT r.title, n.body, p.name FROM recipes r \
         JOIN notes n ON n.recipe_slug = r.slug, pantry_items p",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .unwrap()
}

fn vault_rows(path: &Path) -> (i64, i64, i64) {
    let conn = Connection::open(path).unwrap();
    let count = |table: &str| -> i64 {
        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    (count("recipes"), count("notes"), count("pantry_items"))
}

// ── T041: carry-over ────────────────────────────────────────────────

#[test]
fn cli_homes_from_earlier_builds_are_carried_over_once() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["cli-v10.db", "cli-v7.db"] {
        let path = fixture(dir.path(), name);
        drop(open_cli(&path).unwrap());
        let after = state(&path);
        assert_eq!((after.mark, after.step), (CLI_MARK, 10), "{name}");
        assert!(!has_table(&path, "refinery_schema_history"), "{name}");
        assert_eq!(
            cli_rows(&path),
            (
                "Fixture Soup".to_owned(),
                "Fixture note".to_owned(),
                "fixture salt".to_owned()
            ),
            "{name}"
        );
        drop(open_cli(&path).unwrap());
        assert_eq!(state(&path), after, "{name}: a second open changed nothing");
    }
}

#[test]
fn a_cli_home_from_before_its_mark_is_carried_over() {
    // Homes made before #227 have no mark at all.
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "cli-v10.db");
    edit(&path, "PRAGMA application_id = 0");
    drop(open_cli(&path).unwrap());
    let after = state(&path);
    assert_eq!((after.mark, after.step), (CLI_MARK, 10));
    assert!(!has_table(&path, "refinery_schema_history"));
    assert_eq!(cli_rows(&path).0, "Fixture Soup");
}

#[test]
fn plain_vaults_from_earlier_builds_are_carried_over_once() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["vault-plain-v3.db", "vault-plain-v1.db"] {
        let path = fixture(dir.path(), name);
        drop(open_vault(&path).unwrap());
        let after = state(&path);
        assert_eq!((after.mark, after.step), (VAULT_MARK, 3), "{name}");
        assert!(!has_table(&path, "vault_schema_history"), "{name}");
        assert!(has_table(&path, "sync_zone"), "{name}: migrated to step 3");
        assert_eq!(vault_rows(&path), (1, 1, 1), "{name}");
        drop(open_vault(&path).unwrap());
        assert_eq!(state(&path), after, "{name}: a second open changed nothing");
    }
}

// ── T042: refusals ──────────────────────────────────────────────────

#[test]
fn each_kind_refuses_the_other_kinds_files_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["vault-plain-v3.db", "vault-plain-v1.db"] {
        let path = fixture(dir.path(), name);
        let before = std::fs::read(&path).unwrap();
        assert!(
            matches!(open_cli(&path), Err(StoreError::NotAVault)),
            "{name}"
        );
        assert_untouched(&path, &before);
    }
    for name in ["cli-v10.db", "cli-v7.db"] {
        let path = fixture(dir.path(), name);
        let before = std::fs::read(&path).unwrap();
        assert!(
            matches!(open_vault(&path), Err(StoreError::NotAVault)),
            "{name}"
        );
        assert_untouched(&path, &before);
    }
}

#[test]
fn a_history_past_the_last_step_is_refused_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "cli-v10.db");
    edit(
        &path,
        "INSERT INTO refinery_schema_history (version, name, applied_on, checksum) \
         VALUES (11, 'from_a_newer_build', '', '')",
    );
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(open_cli(&path), Err(StoreError::Migration { .. })));
    assert_untouched(&path, &before);

    let path = fixture(dir.path(), "vault-plain-v3.db");
    edit(
        &path,
        "INSERT INTO vault_schema_history (version, name, applied_on, checksum) \
         VALUES (4, 'from_a_newer_build', '', '')",
    );
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        open_vault(&path),
        Err(StoreError::UnsupportedVaultFormat { found }) if found == "step 4"
    ));
    assert_untouched(&path, &before);
}

#[test]
fn files_that_are_not_legacy_files_are_refused_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let old_vault_mark = format!("PRAGMA application_id = {}", VAULT_OLD_MARK.cast_signed());
    let cases: &[(&str, &str, &str)] = &[
        (
            "a gapped history",
            "cli-v10.db",
            "DELETE FROM refinery_schema_history WHERE version = 5",
        ),
        (
            "another set's step names",
            "cli-v10.db",
            "UPDATE refinery_schema_history SET name = 'vault_format_v1' WHERE version = 1",
        ),
        (
            "tables and no history",
            "cli-v10.db",
            "DROP TABLE refinery_schema_history",
        ),
        (
            "an unknown mark",
            "cli-v10.db",
            "PRAGMA application_id = 42",
        ),
        ("the other kind's old mark", "cli-v10.db", &old_vault_mark),
        (
            "a gapped vault history",
            "vault-plain-v3.db",
            "DELETE FROM vault_schema_history WHERE version = 2",
        ),
        (
            "another vault format",
            "vault-plain-v3.db",
            "UPDATE vault_meta SET value = 'not-fond' WHERE key = 'format'",
        ),
    ];
    for (what, name, sql) in cases {
        let path = dir.path().join(format!("{what}.db"));
        std::fs::copy(fixture(dir.path(), name), &path).unwrap();
        edit(&path, sql);
        let before = std::fs::read(&path).unwrap();
        let result = if name.starts_with("cli") {
            open_cli(&path).map(drop)
        } else {
            open_vault(&path).map(drop)
        };
        assert!(
            matches!(result, Err(StoreError::NotAVault)),
            "{what}: {result:?}"
        );
        assert_untouched(&path, &before);
    }
}

#[test]
fn an_empty_file_with_the_other_kinds_old_mark_is_refused_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old-vault-mark.db");
    edit(
        &path,
        &format!("PRAGMA application_id = {}", VAULT_OLD_MARK.cast_signed()),
    );
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(open_cli(&path), Err(StoreError::NotAVault)));
    assert_untouched(&path, &before);

    let path = dir.path().join("old-cli-mark.db");
    edit(
        &path,
        &format!("PRAGMA application_id = {}", CLI_OLD_MARK.cast_signed()),
    );
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(open_vault(&path), Err(StoreError::NotAVault)));
    assert_untouched(&path, &before);
}

// ── T043: the rest ──────────────────────────────────────────────────

#[test]
fn an_empty_file_with_this_kinds_old_mark_is_cleared_and_migrated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old-vault-mark.db");
    edit(
        &path,
        &format!("PRAGMA application_id = {}", VAULT_OLD_MARK.cast_signed()),
    );
    drop(open_vault(&path).unwrap());
    let after = state(&path);
    assert_eq!((after.mark, after.step), (VAULT_MARK, 3));

    let path = dir.path().join("old-cli-mark.db");
    edit(
        &path,
        &format!("PRAGMA application_id = {}", CLI_OLD_MARK.cast_signed()),
    );
    drop(open_cli(&path).unwrap());
    let after = state(&path);
    assert_eq!((after.mark, after.step), (CLI_MARK, 10));
}

#[test]
fn a_vault_and_a_cli_opener_racing_on_a_new_file_cannot_both_win() {
    let dir = tempfile::tempdir().unwrap();
    for round in 0..20 {
        let path = dir.path().join(format!("race-{round}.db"));
        let start = Arc::new(Barrier::new(2));
        let vault = {
            let (path, start) = (path.clone(), Arc::clone(&start));
            std::thread::spawn(move || {
                start.wait();
                open_vault(&path).map(drop)
            })
        };
        let cli = {
            let (path, start) = (path.clone(), Arc::clone(&start));
            std::thread::spawn(move || {
                start.wait();
                open_cli(&path).map(drop)
            })
        };
        let (vault, cli) = (vault.join().unwrap(), cli.join().unwrap());
        let after = state(&path);
        match (vault, cli) {
            (Ok(()), Err(StoreError::NotAVault)) => {
                assert_eq!((after.mark, after.step), (VAULT_MARK, 3));
                assert!(!has_table(&path, "recipe_ingredients"));
            }
            (Err(StoreError::NotAVault), Ok(())) => {
                assert_eq!((after.mark, after.step), (CLI_MARK, 10));
                assert!(!has_table(&path, "vault_meta"));
            }
            other => panic!("round {round}: {other:?}"),
        }
    }
}

#[test]
fn four_openers_on_one_legacy_home_all_succeed_and_it_is_carried_over_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "cli-v10.db");
    let start = Arc::new(Barrier::new(4));
    let openers: Vec<_> = (0..4)
        .map(|_| {
            let (path, start) = (path.clone(), Arc::clone(&start));
            std::thread::spawn(move || {
                start.wait();
                open_cli(&path).map(drop)
            })
        })
        .collect();
    for opener in openers {
        opener.join().unwrap().unwrap();
    }
    let after = state(&path);
    assert_eq!((after.mark, after.step), (CLI_MARK, 10));
    assert!(!has_table(&path, "refinery_schema_history"));
    assert_eq!(cli_rows(&path).0, "Fixture Soup");
}

#[test]
fn a_carry_over_that_fails_after_dropping_the_history_leaves_the_file_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["cli-v10.db", "vault-plain-v1.db"] {
        let path = fixture(dir.path(), name);
        let before = std::fs::read(&path).unwrap();
        FAIL_CARRY_OVER.with(|f| f.set(true));
        let result = if name.starts_with("cli") {
            open_cli(&path).map(drop)
        } else {
            open_vault(&path).map(drop)
        };
        FAIL_CARRY_OVER.with(|f| f.set(false));
        assert!(
            matches!(result, Err(StoreError::Migration { .. })),
            "{name}: {result:?}"
        );
        assert_untouched(&path, &before);
        // And it still carries over afterwards.
        if name.starts_with("cli") {
            drop(open_cli(&path).unwrap());
        } else {
            drop(open_vault(&path).unwrap());
        }
    }
}

#[test]
fn an_empty_old_history_left_by_an_older_build_is_ignored() {
    // An older build opening a carried-over file creates its history table,
    // fails at its first step and rolls that step back (P9).
    let dir = tempfile::tempdir().unwrap();
    let history = refinery_history;
    let path = fixture(dir.path(), "cli-v10.db");
    drop(open_cli(&path).unwrap());
    edit(&path, &history("refinery_schema_history"));
    let before = state(&path);
    drop(open_cli(&path).unwrap());
    assert_eq!(state(&path), before);

    let path = fixture(dir.path(), "vault-plain-v3.db");
    drop(open_vault(&path).unwrap());
    edit(&path, &history("vault_schema_history"));
    let before = state(&path);
    drop(open_vault(&path).unwrap());
    assert_eq!(state(&path), before);
}

#[test]
fn a_file_of_this_set_past_its_last_step_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    drop(open_vault(&path).unwrap());
    edit(&path, "PRAGMA user_version = 4");
    let before = state(&path);
    assert!(matches!(
        open_vault(&path),
        Err(StoreError::UnsupportedVaultFormat { found }) if found == "step 4"
    ));
    assert_eq!(state(&path), before);

    let path = dir.path().join("cli.db");
    drop(open_cli(&path).unwrap());
    edit(&path, "PRAGMA user_version = 11");
    let before = state(&path);
    assert!(matches!(open_cli(&path), Err(StoreError::Migration { .. })));
    assert_eq!(state(&path), before);
}

/// The table `refinery` created, in its own commit, before running step 1.
fn refinery_history(table: &str) -> String {
    format!(
        "CREATE TABLE IF NOT EXISTS {table} (version INT4 PRIMARY KEY, name VARCHAR(255), \
         applied_on VARCHAR(255), checksum VARCHAR(255))"
    )
}

#[test]
fn a_file_an_older_build_left_before_its_first_step_is_started_again() {
    let dir = tempfile::tempdir().unwrap();
    for (kind, table, old, mark, last) in [
        (
            "vault",
            "vault_schema_history",
            VAULT_OLD_MARK,
            VAULT_MARK,
            3,
        ),
        ("cli", "refinery_schema_history", CLI_OLD_MARK, CLI_MARK, 10),
    ] {
        for start_mark in [old.cast_signed(), 0] {
            let path = dir.path().join(format!("{kind}-{start_mark}.db"));
            edit(
                &path,
                &format!(
                    "PRAGMA application_id = {start_mark}; {};",
                    refinery_history(table)
                ),
            );
            if kind == "vault" {
                drop(open_vault(&path).unwrap());
            } else {
                drop(open_cli(&path).unwrap());
            }
            let after = state(&path);
            assert_eq!(
                (after.mark, after.step),
                (mark, last),
                "{kind} {start_mark}"
            );
            assert!(!has_table(&path, table), "{kind} {start_mark}");
        }
    }
}

#[test]
fn an_old_start_is_only_this_kinds_and_only_empty() {
    let dir = tempfile::tempdir().unwrap();
    // The other kind's old start.
    let path = dir.path().join("cli-start.db");
    edit(
        &path,
        &format!(
            "PRAGMA application_id = {}; {};",
            CLI_OLD_MARK.cast_signed(),
            refinery_history("refinery_schema_history")
        ),
    );
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(open_vault(&path), Err(StoreError::NotAVault)));
    assert_untouched(&path, &before);

    // A history with a row but none of its tables isn't a start.
    let path = dir.path().join("vault-row.db");
    edit(
        &path,
        &format!(
            "PRAGMA application_id = {}; {}; \
             INSERT INTO vault_schema_history VALUES (1, 'vault_format_v1', '', '');",
            VAULT_OLD_MARK.cast_signed(),
            refinery_history("vault_schema_history")
        ),
    );
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(open_vault(&path), Err(StoreError::NotAVault)));
    assert_untouched(&path, &before);
}

#[test]
fn the_wal_switch_waits_for_another_openers_write_lock() {
    // SQLite fails this switch at once, busy timeout or not, while another
    // connection holds the write lock; fond waits for it instead.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wal.db");
    edit(&path, "CREATE TABLE t (x)");
    let holder = Connection::open(&path).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        holder.execute_batch("COMMIT").unwrap();
    });
    let conn = Connection::open(&path).unwrap();
    super::set_wal(&conn).unwrap();
    release.join().unwrap();
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
}
