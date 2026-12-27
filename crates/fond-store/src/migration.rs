//! Opening fond's databases with kafkade-core's migration runner (spec 005, User Story 2).
//!
//! Both kinds open the same way (`specs/005-licence-migration-runner/contracts/open-and-migrate.md`):
//! read the state in one snapshot and refuse, writing nothing, anything that isn't new or already
//! this kind's; then let the runner apply the missing steps.

use std::time::{Duration, Instant};

use kafkade_store::{MigrationSet, Progress};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, ErrorCode};

use crate::StoreError;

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
}

/// How long to wait for another opener's write lock when the connection has no wait set.
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// Accept the file for `kind` and migrate it to the set's last step.
///
/// Turns foreign keys on, refuses anything that isn't new or this kind's without writing, then turns
/// checkpoint-on-close back on (a keyed open leaves it off until the file is accepted) before
/// the first write.
pub(crate) fn open_and_migrate(conn: &mut Connection, kind: Kind) -> Result<(), StoreError> {
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    read_snapshot(conn, || check(conn, kind))?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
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

/// Refuse, reading only, anything that isn't new or already this set's. Runs inside one snapshot.
fn check(conn: &Connection, kind: Kind) -> Result<(), StoreError> {
    use kafkade_store::StoreError as Runner;
    match kind.set().progress(conn) {
        Ok(Progress::Empty) => Ok(()),
        Ok(Progress::At { .. }) => {
            if kind == Kind::Vault {
                crate::vault::check_meta(conn)?;
            }
            Ok(())
        }
        Err(Runner::AnotherSet | Runner::UnmarkedNotEmpty) => Err(StoreError::NotAVault),
        Err(e) => Err(StoreError::from_runner(kind, e)),
    }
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

#[cfg(test)]
mod tests;
