//! Files made by fond builds that migrated with `refinery` (spec 005, kafkade-core D3).
//!
//! TEMPORARY: remove this module, and the carry-over in [`crate::migration`] that uses it, once no
//! file from before the change can exist.

use rusqlite::Connection;

use crate::StoreError;
use crate::migration::Kind;

/// `application_id` a vault had before the change ("fond").
pub(crate) const VAULT_OLD_MARK: u32 = 0x666f_6e64;
/// `application_id` a CLI home had before the change ("fcli"); homes made before #227 have 0.
pub(crate) const CLI_OLD_MARK: u32 = 0x6663_6c69;

pub(crate) fn old_mark(kind: Kind) -> u32 {
    match kind {
        Kind::Vault => VAULT_OLD_MARK,
        Kind::Cli => CLI_OLD_MARK,
    }
}

/// The table in which `refinery` recorded the steps it ran.
pub(crate) fn history_table(kind: Kind) -> &'static str {
    match kind {
        Kind::Vault => "vault_schema_history",
        Kind::Cli => "refinery_schema_history",
    }
}

/// A table only this kind's first step creates.
fn own_table(kind: Kind) -> &'static str {
    match kind {
        Kind::Vault => "vault_meta",
        Kind::Cli => "recipe_ingredients",
    }
}

fn other(kind: Kind) -> Kind {
    match kind {
        Kind::Vault => Kind::Cli,
        Kind::Cli => Kind::Vault,
    }
}

struct Header {
    mark: u32,
    version: i32,
    has_objects: bool,
}

fn header(conn: &Connection) -> Result<Header, StoreError> {
    let mark: i32 = conn.query_row("PRAGMA main.application_id", [], |r| r.get(0))?;
    let version: i32 = conn.query_row("PRAGMA main.user_version", [], |r| r.get(0))?;
    let has_objects: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM main.sqlite_schema \
         WHERE name NOT LIKE 'sqlite\\_%' ESCAPE '\\')",
        [],
        |r| r.get(0),
    )?;
    Ok(Header {
        mark: mark.cast_unsigned(),
        version,
        has_objects,
    })
}

fn has_table(conn: &Connection, name: &str) -> Result<bool, StoreError> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM main.sqlite_schema WHERE type = 'table' AND name = ?1)",
        [name],
        |r| r.get(0),
    )?)
}

/// Whether an older build started this file and never finished its first step (P6): `user_version`
/// 0, and either no schema objects and this kind's old mark, or mark 0 or this kind's old mark
/// and nothing but this kind's old history table, empty. (`refinery` created that table in its
/// own commit before running step 1.) Reads only.
pub(crate) fn is_old_start(conn: &Connection, kind: Kind) -> Result<bool, StoreError> {
    let h = header(conn)?;
    if h.version != 0 {
        return Ok(false);
    }
    if !h.has_objects {
        return Ok(h.mark == old_mark(kind));
    }
    if !(h.mark == 0 || h.mark == old_mark(kind)) {
        return Ok(false);
    }
    let table = history_table(kind);
    let others: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM main.sqlite_schema \
         WHERE name NOT LIKE 'sqlite\\_%' ESCAPE '\\' AND name <> ?1)",
        [table],
        |r| r.get(0),
    )?;
    if others || !has_table(conn, table)? {
        return Ok(false);
    }
    let empty: bool = conn.query_row(
        &format!("SELECT NOT EXISTS (SELECT 1 FROM main.\"{table}\")"),
        [],
        |r| r.get(0),
    )?;
    Ok(empty)
}

/// The step `k` a legacy file for this kind's set is at, or `None` when the file isn't one (P5).
///
/// A legacy file has mark 0 or this kind's old mark, `user_version` 0, this kind's first table
/// and not the other kind's, and an old history with exactly steps 1 to k (k ≥ 1), each named as
/// the set names that step. `k` may be past the set's last step (a newer build's file). For a
/// vault, the caller also checks `vault_meta` as it does for a marked vault. Reads only; call it
/// inside the caller's read snapshot.
pub(crate) fn step(conn: &Connection, kind: Kind) -> Result<Option<u32>, StoreError> {
    let h = header(conn)?;
    if !(h.mark == 0 || h.mark == old_mark(kind)) || h.version != 0 {
        return Ok(None);
    }
    if !has_table(conn, own_table(kind))? || has_table(conn, own_table(other(kind)))? {
        return Ok(None);
    }
    let table = history_table(kind);
    if !has_table(conn, table)? {
        return Ok(None);
    }
    // A table with this name but not refinery's columns isn't a history.
    let Some(mut stmt) = conn
        .prepare(&format!(
            "SELECT version, name FROM \"{table}\" ORDER BY version"
        ))
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::SqliteFailure(..) => Ok(None),
            e => Err(e),
        })?
    else {
        return Ok(None);
    };
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<String>>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()
        .optional_rows()?;
    let Some(rows) = rows else {
        return Ok(None);
    };
    let steps = kind.steps();
    let mut k = 0u32;
    for (expected, (version, name)) in (1u32..).zip(rows) {
        if version != Some(i64::from(expected)) {
            return Ok(None);
        }
        if let Some(step) = steps.get(expected as usize - 1)
            && name.as_deref() != Some(step.name)
        {
            return Ok(None);
        }
        k = expected;
    }
    Ok((k >= 1).then_some(k))
}

/// Reading a history row of the wrong type isn't an error, just not a history.
trait OptionalRows<T> {
    fn optional_rows(self) -> Result<Option<T>, rusqlite::Error>;
}

impl<T> OptionalRows<T> for Result<T, rusqlite::Error> {
    fn optional_rows(self) -> Result<Option<T>, rusqlite::Error> {
        match self {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::FromSqlConversionFailure(..))
            | Err(rusqlite::Error::InvalidColumnType(..)) => Ok(None),
            Err(e) => Err(e),
        }
    }
}
