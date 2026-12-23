//! The pantry (#189, R-11, ADR-009): household items, presence-first, as
//! typed actions that each commit as one change.
//!
//! A pantry item's ID is derived from its normalized name (ADR-025 §6.3), so
//! the generic [`Vault::put`] can neither bring back a deleted name nor rename
//! an item in one change. These actions can: each opens one [`Batch`], reads
//! the rows it changes inside that transaction, and writes every op it needs
//! (a revive, or a tombstone plus a create) before committing. Errors name
//! fields and rules, never the text the owner typed.

use rusqlite::{Connection, OptionalExtension};
use uuid::Uuid;

use super::entity::{FieldValue, FieldWrite, validate, write_put};
use super::ids::{derive_eid, normalized_name, uuid_text};
use super::jcs::Json;
use super::journal::TextEdit;
use super::ops::Batch;
use super::schema::EntityKind;
use super::{Vault, invalid, not_found};
use crate::StoreError;

const KIND: EntityKind = EntityKind::PantryItem;
/// The optional fields, in schema order.
const DETAILS: [&str; 4] = ["qty", "unit", "par", "expiry"];

/// One pantry item as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PantryRow {
    pub id: Uuid,
    /// As last typed.
    pub name: String,
    pub present: bool,
    pub qty: Option<String>,
    pub unit: Option<String>,
    pub par: Option<String>,
    /// `YYYY-MM-DD`.
    pub expiry: Option<String>,
    pub deleted: bool,
    /// Local row time (not an op field).
    pub updated: String,
}

impl PantryRow {
    fn detail(&self, name: &str) -> Option<&str> {
        match name {
            "qty" => self.qty.as_deref(),
            "unit" => self.unit.as_deref(),
            "par" => self.par.as_deref(),
            "expiry" => self.expiry.as_deref(),
            _ => None,
        }
    }
}

/// What adding a name did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PantryAddOutcome {
    /// A new item, in stock.
    Created,
    /// The name was already a live item; it is now in stock.
    Restocked,
    /// The name was a deleted item; it is back, in stock, with no details.
    Revived,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PantryAdd {
    pub id: Uuid,
    pub outcome: PantryAddOutcome,
}

/// Changes to an item. `name` may change only its case or surrounding white
/// space; a different name is a [`Vault::pantry_rename`]. Setting a detail to
/// empty text clears it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PantryEdit {
    pub name: Option<String>,
    pub qty: TextEdit,
    pub unit: TextEdit,
    pub par: TextEdit,
    pub expiry: TextEdit,
}

impl Default for PantryEdit {
    fn default() -> Self {
        Self {
            name: None,
            qty: TextEdit::Keep,
            unit: TextEdit::Keep,
            par: TextEdit::Keep,
            expiry: TextEdit::Keep,
        }
    }
}

/// What a rename did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PantryRename {
    /// The item now lives under `id` (the same ID when only case or spacing
    /// changed).
    Renamed { id: Uuid },
    /// The new name is already a live item; nothing was written.
    TargetExists { id: Uuid },
}

/// One reviewed change of the post-cook update (D2-A): mark the item out of
/// stock, and optionally change its quantity. `seen_*` are the values the
/// owner reviewed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PantryChange {
    pub id: Uuid,
    pub seen_present: bool,
    pub seen_qty: Option<String>,
    pub qty: TextEdit,
}

/// The result of [`Vault::pantry_apply_update`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PantryUpdate {
    Applied,
    /// An item changed, or was deleted, since the owner reviewed it; nothing
    /// was written.
    Stale,
}

fn check_name(name: &str) -> Result<(), StoreError> {
    if normalized_name(name).is_empty() {
        return Err(invalid("pantry item name is empty"));
    }
    Ok(())
}

fn eid_of(name: &str) -> Uuid {
    derive_eid(&["pantry", &normalized_name(name)])
}

fn write(name: &str, value: FieldValue) -> Result<FieldWrite, StoreError> {
    let spec = KIND
        .field(name)
        .ok_or_else(|| invalid("unknown pantry field"))?;
    validate(spec, &value)
}

pub(super) fn deleted_write(deleted: bool) -> FieldWrite {
    FieldWrite {
        name: "deleted",
        json: Json::Bool(deleted),
        sql: rusqlite::types::Value::Integer(i64::from(deleted)),
    }
}

fn static_name(name: &str) -> &'static str {
    KIND.field(name).map_or("", |f| f.name)
}

/// The text an edit leaves, or `None` to clear; `Keep` keeps `current`.
pub(super) fn edited(edit: &TextEdit, current: Option<&str>) -> Option<String> {
    match edit {
        TextEdit::Keep => current.map(str::to_owned),
        TextEdit::Set(s) if s.is_empty() => None,
        TextEdit::Set(s) => Some(s.clone()),
        TextEdit::Clear => None,
    }
}

const COLUMNS: &str = "id, name, present, qty, unit, par, expiry, deleted, updated_at";

fn row_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<PantryRow> {
    let id: String = r.get(0)?;
    Ok(PantryRow {
        id: Uuid::parse_str(&id).unwrap_or_default(),
        name: r.get(1)?,
        present: r.get(2)?,
        qty: r.get(3)?,
        unit: r.get(4)?,
        par: r.get(5)?,
        expiry: r.get(6)?,
        deleted: r.get(7)?,
        updated: r.get(8)?,
    })
}

fn read(conn: &Connection, id: Uuid) -> Result<Option<PantryRow>, StoreError> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM pantry_items WHERE id = ?1"),
            [uuid_text(id)],
            row_of,
        )
        .optional()?)
}

fn live(conn: &Connection, id: Uuid) -> Result<PantryRow, StoreError> {
    match read(conn, id)? {
        Some(row) if !row.deleted => Ok(row),
        _ => Err(not_found(KIND.as_str(), id)),
    }
}

/// Field writes that turn `target`'s details into `details`: sets for values
/// that differ, unsets for values `target` has and `details` lacks.
fn detail_writes(
    target: Option<&PantryRow>,
    details: [Option<&str>; 4],
) -> Result<(Vec<FieldWrite>, Vec<&'static str>), StoreError> {
    let mut sets = Vec::new();
    let mut unsets = Vec::new();
    for (name, want) in DETAILS.iter().zip(details) {
        let have = target.and_then(|t| t.detail(name));
        match want {
            Some(v) if have != Some(v) => sets.push(write(name, FieldValue::Text(v.to_owned()))?),
            None if have.is_some() => unsets.push(static_name(name)),
            _ => {}
        }
    }
    // ADR-025 §6.2: `unset` is sorted.
    unsets.sort_unstable();
    Ok((sets, unsets))
}

impl Vault {
    /// Pantry items sorted by normalized name, then ID; deleted ones only
    /// with `include_deleted`.
    pub fn pantry_items(&self, include_deleted: bool) -> Result<Vec<PantryRow>, StoreError> {
        let sql = if include_deleted {
            format!("SELECT {COLUMNS} FROM pantry_items")
        } else {
            format!("SELECT {COLUMNS} FROM pantry_items WHERE deleted = 0")
        };
        let mut rows: Vec<PantryRow> = self
            .conn()
            .prepare(&sql)?
            .query_map([], row_of)?
            .collect::<Result<_, _>>()?;
        rows.sort_by_cached_key(|r| (normalized_name(&r.name), r.id));
        Ok(rows)
    }

    /// Live, in-stock items as `(id, name)`, for coverage.
    pub fn pantry_present_names(&self) -> Result<Vec<(Uuid, String)>, StoreError> {
        Ok(self
            .pantry_items(false)?
            .into_iter()
            .filter(|r| r.present)
            .map(|r| (r.id, r.name))
            .collect())
    }

    /// Add `name` in stock: a new item, a live one restocked (its name and
    /// details unchanged; [`Vault::pantry_edit`] changes how it's written), or a
    /// deleted one brought back under the typed name with its details cleared.
    /// One change, or none when nothing differs.
    pub fn pantry_add(&self, name: &str) -> Result<PantryAdd, StoreError> {
        check_name(name)?;
        let id = eid_of(name);
        let mut batch = Batch::begin(self)?;
        let current = read(&batch.tx, id)?;
        let outcome = match &current {
            None => {
                let fields = vec![
                    write("name", FieldValue::Text(name.to_owned()))?,
                    write("present", FieldValue::Bool(true))?,
                    deleted_write(false),
                ];
                write_put(&mut batch, KIND, id, fields, Vec::new(), true)?;
                PantryAddOutcome::Created
            }
            Some(row) if row.deleted => {
                let (_, unsets) = detail_writes(Some(row), [None; 4])?;
                let fields = vec![
                    deleted_write(false),
                    write("name", FieldValue::Text(name.to_owned()))?,
                    write("present", FieldValue::Bool(true))?,
                ];
                write_put(&mut batch, KIND, id, fields, unsets, false)?;
                PantryAddOutcome::Revived
            }
            Some(row) => {
                if row.present {
                    return Ok(PantryAdd {
                        id,
                        outcome: PantryAddOutcome::Restocked,
                    });
                }
                let fields = vec![write("present", FieldValue::Bool(true))?];
                write_put(&mut batch, KIND, id, fields, Vec::new(), false)?;
                PantryAddOutcome::Restocked
            }
        };
        batch.commit()?;
        Ok(PantryAdd { id, outcome })
    }

    /// Edit a live item. Returns `false` when nothing changed.
    pub fn pantry_edit(&self, id: Uuid, edit: &PantryEdit) -> Result<bool, StoreError> {
        let mut batch = Batch::begin(self)?;
        let row = live(&batch.tx, id)?;
        let mut fields = Vec::new();
        if let Some(name) = &edit.name {
            check_name(name)?;
            if eid_of(name) != id {
                return Err(invalid(
                    "a pantry name can change only its case or spacing; rename the item instead",
                ));
            }
            if *name != row.name {
                fields.push(write("name", FieldValue::Text(name.clone()))?);
            }
        }
        let want = [&edit.qty, &edit.unit, &edit.par, &edit.expiry]
            .iter()
            .zip(DETAILS)
            .map(|(e, n)| edited(e, row.detail(n)))
            .collect::<Vec<_>>();
        let (sets, unsets) = detail_writes(
            Some(&row),
            [
                want[0].as_deref(),
                want[1].as_deref(),
                want[2].as_deref(),
                want[3].as_deref(),
            ],
        )?;
        fields.extend(sets);
        if fields.is_empty() && unsets.is_empty() {
            return Ok(false);
        }
        write_put(&mut batch, KIND, id, fields, unsets, false)?;
        batch.commit()?;
        Ok(true)
    }

    /// Mark a live item in or out of stock; its details are kept. Returns
    /// `false` when it already was.
    pub fn pantry_set_present(&self, id: Uuid, present: bool) -> Result<bool, StoreError> {
        let mut batch = Batch::begin(self)?;
        let row = live(&batch.tx, id)?;
        if row.present == present {
            return Ok(false);
        }
        let fields = vec![write("present", FieldValue::Bool(present))?];
        write_put(&mut batch, KIND, id, fields, Vec::new(), false)?;
        batch.commit()?;
        Ok(true)
    }

    /// Delete an item (a tombstone). Returns `false` when already deleted.
    pub fn pantry_delete(&self, id: Uuid) -> Result<bool, StoreError> {
        self.delete_entity(KIND, id)
    }

    /// Bring back a deleted item with its details. Returns `false` when it
    /// wasn't deleted.
    pub fn pantry_restore(&self, id: Uuid) -> Result<bool, StoreError> {
        self.restore_entity(KIND, id)
    }

    /// Rename a live item (D3-A). A name that differs only in case or spacing
    /// keeps the item; otherwise the item moves to the new name's ID with its
    /// stock state and details, and the old item is deleted, in one change. A
    /// deleted item under the new name is brought back with the moved values
    /// (its own extra details cleared). A live item under the new name refuses
    /// the rename and nothing is written.
    pub fn pantry_rename(&self, id: Uuid, new_name: &str) -> Result<PantryRename, StoreError> {
        check_name(new_name)?;
        let target = eid_of(new_name);
        if target == id {
            let edit = PantryEdit {
                name: Some(new_name.to_owned()),
                ..PantryEdit::default()
            };
            self.pantry_edit(id, &edit)?;
            return Ok(PantryRename::Renamed { id });
        }
        let mut batch = Batch::begin(self)?;
        let source = live(&batch.tx, id)?;
        let existing = read(&batch.tx, target)?;
        if existing.as_ref().is_some_and(|t| !t.deleted) {
            return Ok(PantryRename::TargetExists { id: target });
        }
        write_put(
            &mut batch,
            KIND,
            id,
            vec![deleted_write(true)],
            Vec::new(),
            false,
        )?;
        let details = [
            source.qty.as_deref(),
            source.unit.as_deref(),
            source.par.as_deref(),
            source.expiry.as_deref(),
        ];
        let (sets, unsets) = detail_writes(existing.as_ref(), details)?;
        let mut fields = vec![
            write("name", FieldValue::Text(new_name.to_owned()))?,
            write("present", FieldValue::Bool(source.present))?,
            deleted_write(false),
        ];
        fields.extend(sets);
        write_put(&mut batch, KIND, target, fields, unsets, existing.is_none())?;
        batch.commit()?;
        Ok(PantryRename::Renamed { id: target })
    }

    /// Apply the owner's reviewed post-cook update (D2-A) as one change: each
    /// item is marked out of stock and its quantity kept, set, or cleared. If
    /// any item is gone, deleted, or no longer shows the reviewed stock state
    /// and quantity, nothing is written and the result is `Stale`.
    pub fn pantry_apply_update(
        &self,
        changes: &[PantryChange],
    ) -> Result<PantryUpdate, StoreError> {
        let mut ids = std::collections::BTreeSet::new();
        if !changes.iter().all(|c| ids.insert(c.id)) {
            return Err(invalid("a pantry item appears twice in one update"));
        }
        let mut batch = Batch::begin(self)?;
        let mut wrote = false;
        for change in changes {
            let Some(row) = read(&batch.tx, change.id)?.filter(|r| !r.deleted) else {
                return Ok(PantryUpdate::Stale);
            };
            if row.present != change.seen_present || row.qty != change.seen_qty {
                return Ok(PantryUpdate::Stale);
            }
            let mut fields = Vec::new();
            if row.present {
                fields.push(write("present", FieldValue::Bool(false))?);
            }
            let mut unsets = Vec::new();
            match edited(&change.qty, row.qty.as_deref()) {
                Some(q) if row.qty.as_deref() != Some(q.as_str()) => {
                    fields.push(write("qty", FieldValue::Text(q))?);
                }
                None if row.qty.is_some() => unsets.push("qty"),
                _ => {}
            }
            if fields.is_empty() && unsets.is_empty() {
                continue;
            }
            write_put(&mut batch, KIND, change.id, fields, unsets, false)?;
            wrote = true;
        }
        if wrote {
            batch.commit()?;
        }
        Ok(PantryUpdate::Applied)
    }
}

#[cfg(test)]
mod tests;
