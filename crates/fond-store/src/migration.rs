//! Opening fond's databases with kafkade-core's migration runner (spec 005, User Story 2).
//!
//! Both kinds open the same way (`specs/005-licence-migration-runner/contracts/open-and-migrate.md`):
//! read the state in one snapshot and refuse, writing nothing, anything that isn't this kind's;
//! then, under the write lock, clear an old empty mark or carry a legacy file over in one
//! transaction; then let the runner apply the missing steps.

use std::time::{Duration, Instant};

use kafkade_store::{Migration, MigrationSet, Progress};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, ErrorCode};

use crate::{StoreError, legacy};

/// Which of fond's two migration sets owns a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The CLI home's `fond.db` (`fond-cli`).
    Cli,
    /// The app's vault (`fond-vault`).
    Vault,
}

impl Kind {
    pub(crate) fn set(self) -> &'static MigrationSet {
        match self {
            Kind::Cli => &crate::db::CLI_MIGRATIONS,
            Kind::Vault => &crate::vault::VAULT_MIGRATIONS,
        }
    }

    pub(crate) fn steps(self) -> &'static [Migration] {
        match self {
            Kind::Cli => crate::db::CLI_STEPS,
            Kind::Vault => crate::vault::VAULT_STEPS,
        }
    }

    fn last(self) -> u32 {
        self.steps().last().map_or(0, |m| m.step)
    }
}

/// What opening does once the file is accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan {
    /// New, or already this set's: the runner does the rest.
    Migrate,
    /// Started by an older build that never finished step 1 (P6).
    ClearOldStart,
    /// A legacy file at `step` (kafkade-core D3).
    CarryOver { step: u32 },
}

/// How long to wait for another opener's write lock when the connection has no wait set.
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// Accept the file for `kind` and migrate it to the set's last step.
///
/// Turns foreign keys on, refuses anything that isn't this kind's without writing, then turns
/// checkpoint-on-close back on (a keyed open leaves it off until the file is accepted) before
/// the first write.
pub(crate) fn open_and_migrate(conn: &mut Connection, kind: Kind) -> Result<(), StoreError> {
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    let plan = read_snapshot(conn, || decide(conn, kind))?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
    if plan != Plan::Migrate {
        with_lock_wait(conn, |conn| {
            in_immediate(conn, |conn| match decide(conn, kind)? {
                // Another opener got here first.
                Plan::Migrate => Ok(()),
                Plan::ClearOldStart => clear_old_start(conn, kind),
                Plan::CarryOver { step } => carry_over(conn, kind, step),
            })
        })?;
    }
    kind.set()
        .migrate(conn)
        .map_err(|e| StoreError::from_runner(kind, e))?;
    Ok(())
}

/// Switch the accepted, migrated file to WAL.
///
/// The switch upgrades a read lock to a write lock, and SQLite doesn't run the busy handler for
/// that upgrade: while another opener holds the write lock, it fails at once with "database is
/// locked". Wait here instead, as long as the connection's own lock wait (5 seconds if none).
pub(crate) fn set_wal(conn: &Connection) -> rusqlite::Result<()> {
    let wait: i64 = conn.query_row("PRAGMA busy_timeout", [], |r| r.get(0))?;
    let wait = match u64::try_from(wait) {
        Ok(ms) if ms > 0 => Duration::from_millis(ms),
        _ => LOCK_WAIT,
    };
    let deadline = Instant::now() + wait;
    loop {
        match conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0)) {
            Ok(_) => return Ok(()),
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == ErrorCode::DatabaseBusy && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Classify the file, reading only. Runs inside one snapshot.
fn decide(conn: &Connection, kind: Kind) -> Result<Plan, StoreError> {
    use kafkade_store::StoreError as Runner;
    match kind.set().progress(conn) {
        Ok(Progress::Empty) => Ok(Plan::Migrate),
        Ok(Progress::At { .. }) => {
            if kind == Kind::Vault {
                crate::vault::check_meta(conn)?;
            }
            Ok(Plan::Migrate)
        }
        Err(Runner::AnotherSet | Runner::UnmarkedNotEmpty) => {
            if legacy::is_old_start(conn, kind)? {
                return Ok(Plan::ClearOldStart);
            }
            let Some(step) = legacy::step(conn, kind)? else {
                return Err(StoreError::NotAVault);
            };
            if kind == Kind::Vault {
                crate::vault::check_meta(conn)?;
            }
            if step > kind.last() {
                return Err(StoreError::from_runner(
                    kind,
                    Runner::Ahead {
                        found: step,
                        known: kind.last(),
                    },
                ));
            }
            Ok(Plan::CarryOver { step })
        }
        Err(e) => Err(StoreError::from_runner(kind, e)),
    }
}

/// Leave the file empty and unmarked, so the runner starts it from step 1.
fn clear_old_start(conn: &Connection, kind: Kind) -> Result<(), StoreError> {
    conn.execute_batch(&format!(
        "DROP TABLE IF EXISTS main.\"{}\"",
        legacy::history_table(kind)
    ))?;
    clear_mark(conn)
}

fn clear_mark(conn: &Connection) -> Result<(), StoreError> {
    conn.pragma_update(Some("main"), "application_id", 0)?;
    Ok(())
}

/// Clear the old mark, record the file at `step` for this set, and drop the old history; the
/// caller's transaction makes it one change.
fn carry_over(conn: &mut Connection, kind: Kind, step: u32) -> Result<(), StoreError> {
    clear_mark(conn)?;
    kind.set()
        .adopt(conn, step)
        .map_err(|e| StoreError::from_runner(kind, e))?;
    conn.execute_batch(&format!(
        "DROP TABLE main.\"{}\"",
        legacy::history_table(kind)
    ))?;
    #[cfg(test)]
    if FAIL_CARRY_OVER.with(std::cell::Cell::get) {
        return Err(StoreError::Migration {
            message: "carry-over failed (test)".into(),
        });
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Makes the next carry-over on this thread fail after dropping the old history.
    pub(crate) static FAIL_CARRY_OVER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn read_snapshot<T>(
    conn: &Connection,
    f: impl FnOnce() -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    conn.execute_batch("BEGIN DEFERRED")?;
    match f() {
        Ok(v) => {
            conn.execute_batch("COMMIT")?;
            Ok(v)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

fn in_immediate(
    conn: &mut Connection,
    f: impl FnOnce(&mut Connection) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    conn.execute_batch("BEGIN IMMEDIATE")?;
    match f(conn) {
        Ok(()) => {
            if let Err(e) = conn.execute_batch("COMMIT") {
                let _ = conn.execute_batch("ROLLBACK");
                return Err(e.into());
            }
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

/// Run `f` with a lock wait, as the runner does: 5 seconds when the connection has none, and the
/// connection's own setting given back afterwards.
fn with_lock_wait(
    conn: &mut Connection,
    f: impl FnOnce(&mut Connection) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    let previous: i64 = conn.query_row("PRAGMA busy_timeout", [], |r| r.get(0))?;
    let previous = u64::try_from(previous).unwrap_or(0);
    if previous == 0 {
        conn.busy_timeout(LOCK_WAIT)?;
    }
    let result = f(conn);
    let restored = conn.busy_timeout(Duration::from_millis(previous));
    result?;
    restored?;
    Ok(())
}

#[cfg(test)]
mod tests;
