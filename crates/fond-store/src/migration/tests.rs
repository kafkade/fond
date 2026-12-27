//! Refusing files on open (spec 005, `contracts/open-and-migrate.md`). Plain files only; the keyed
//! vault is in `tests/migration_sets.rs`.

use std::path::Path;
use std::sync::{Arc, Barrier};

use rusqlite::Connection;

use crate::{FondDb, StoreError};

const VAULT_MARK: i32 = 0xaa86_6721_u32.cast_signed();
const CLI_MARK: i32 = 0x6716_d7db;
/// The marks builds that migrated with `refinery` gave a vault ("fond") and a CLI home ("fcli").
const VAULT_OLD_MARK: i32 = 0x666f_6e64;
const CLI_OLD_MARK: i32 = 0x6663_6c69;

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

// ── Files from builds that migrated with `refinery` ─────────────────

/// The table `refinery` kept its history in, recording `steps`.
fn refinery_history(table: &str, steps: &[kafkade_store::Migration]) -> String {
    let mut sql = format!(
        "CREATE TABLE {table} (version INT4 PRIMARY KEY, name VARCHAR(255), \
         applied_on VARCHAR(255), checksum VARCHAR(255));"
    );
    for m in steps {
        sql.push_str(&format!(
            "INSERT INTO {table} VALUES ({}, '{}', '', '');",
            m.step, m.name
        ));
    }
    sql
}

/// Turn a migrated file into one shaped like a `refinery` build's: `mark`, `user_version` 0, the
/// old history table with every step, and rollback-journal mode.
fn as_refinery_file(path: &Path, mark: i32, table: &str, steps: &[kafkade_store::Migration]) {
    edit(
        path,
        &format!(
            "PRAGMA journal_mode = DELETE; PRAGMA application_id = {mark}; \
             PRAGMA user_version = 0; {}",
            refinery_history(table, steps)
        ),
    );
}

#[test]
fn a_file_from_a_refinery_build_is_refused_unchanged() {
    // Nothing is carried over: such a file isn't this set's, and opening it writes nothing.
    let dir = tempfile::tempdir().unwrap();
    for mark in [VAULT_OLD_MARK, 0] {
        let path = dir.path().join(format!("vault-{mark}.db"));
        drop(open_vault(&path).unwrap());
        as_refinery_file(
            &path,
            mark,
            "vault_schema_history",
            crate::vault::VAULT_STEPS,
        );
        let before = std::fs::read(&path).unwrap();
        let result = open_vault(&path).map(drop);
        assert!(
            matches!(result, Err(StoreError::NotAVault)),
            "{mark}: {result:?}"
        );
        assert_untouched(&path, &before);
    }
    for mark in [CLI_OLD_MARK, 0] {
        let path = dir.path().join(format!("cli-{mark}.db"));
        drop(open_cli(&path).unwrap());
        as_refinery_file(&path, mark, "refinery_schema_history", crate::db::CLI_STEPS);
        let before = std::fs::read(&path).unwrap();
        let result = open_cli(&path).map(drop);
        assert!(
            matches!(result, Err(StoreError::NotAVault)),
            "{mark}: {result:?}"
        );
        assert_untouched(&path, &before);
    }
}

#[test]
fn a_file_an_older_build_only_started_is_refused_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let cases: &[(&str, String)] = &[
        (
            "an empty file with the vault's old mark",
            format!("PRAGMA application_id = {VAULT_OLD_MARK}"),
        ),
        (
            "an empty file with the CLI's old mark",
            format!("PRAGMA application_id = {CLI_OLD_MARK}"),
        ),
        (
            "an empty vault history",
            refinery_history("vault_schema_history", &[]),
        ),
        (
            "an empty CLI history",
            refinery_history("refinery_schema_history", &[]),
        ),
    ];
    for (what, sql) in cases {
        let path = dir.path().join(format!("{what}.db"));
        edit(&path, sql);
        let before = std::fs::read(&path).unwrap();
        let vault = open_vault(&path).map(drop);
        assert!(
            matches!(vault, Err(StoreError::NotAVault)),
            "{what}: {vault:?}"
        );
        assert_untouched(&path, &before);
        let cli = open_cli(&path).map(drop);
        assert!(matches!(cli, Err(StoreError::NotAVault)), "{what}: {cli:?}");
        assert_untouched(&path, &before);
    }
}

// ── The rest ────────────────────────────────────────────────────────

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
