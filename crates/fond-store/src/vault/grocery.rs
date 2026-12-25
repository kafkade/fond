//! Grocery lists (#190, R-12, ADR-009): household items to buy, as typed
//! actions that each commit as one change.
//!
//! The app shows one list (spec D1-A). ADR-025 gives lists random IDs, so two
//! devices can each create one while offline; every live list is therefore
//! read as one, and new items go to the live list with the smallest ID. Items
//! allow duplicates: each source keeps its own item, and
//! [`fond_core::grocery::lines`] groups them for display.
//!
//! Actions on several items take the IDs the owner saw and skip any that are
//! gone or already as asked, so nothing that arrived unseen is touched. Errors
//! name fields and rules, never the text the owner typed.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use fond_core::grocery::{Aisle, aisle_for};
use fond_core::pantry::{IngredientRef, PantryName, coverage};
use rusqlite::{Connection, OptionalExtension};
use uuid::Uuid;

use super::entity::{FieldValue, FieldWrite, existing, validate, write_put};
use super::ids::{normalized_name, parse_uuid, uuid_text};
use super::journal::TextEdit;
use super::ops::Batch;
use super::pantry::{deleted_write, edited};
use super::recipe::is_visible;
use super::schema::EntityKind;
use super::{Vault, invalid, not_found};
use crate::StoreError;

const LIST: EntityKind = EntityKind::GroceryList;
const ITEM: EntityKind = EntityKind::GroceryItem;
/// The one list's name (D1-A); the app never shows or edits it.
const LIST_NAME: &str = "Groceries";

/// One live grocery item as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroceryRow {
    pub id: Uuid,
    pub list: Uuid,
    pub name: String,
    pub checked: bool,
    pub qty: Option<String>,
    pub unit: Option<String>,
    /// An aisle key ([`Aisle::key`]), or text a newer build wrote.
    pub aisle: Option<String>,
    pub recipe: Option<Uuid>,
    /// Local row time (not an op field).
    pub updated: String,
}

/// The one list: every live list's visible items.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroceryView {
    /// By ID, so in the order they were added on one device.
    pub items: Vec<GroceryRow>,
    /// Live items hidden because their recipe isn't visible (ADR-025 §6.6).
    pub hidden: usize,
    /// The titles of the items' recipes.
    pub titles: BTreeMap<Uuid, String>,
}

/// An item to add. Empty quantity or unit text means none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroceryNew {
    pub name: String,
    pub qty: Option<String>,
    pub unit: Option<String>,
}

/// Changes to an item. Setting a quantity or unit to empty text clears it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroceryEdit {
    pub name: Option<String>,
    pub qty: TextEdit,
    pub unit: TextEdit,
}

impl Default for GroceryEdit {
    fn default() -> Self {
        Self {
            name: None,
            qty: TextEdit::Keep,
            unit: TextEdit::Keep,
        }
    }
}

/// An out-of-stock pantry item that checked grocery items match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestockCandidate {
    pub pantry: PantryName,
    /// The checked items that match it.
    pub items: Vec<Uuid>,
}

/// The result of [`Vault::grocery_clear_checked`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroceryClear {
    /// The items removed, for Undo.
    Cleared { ids: Vec<Uuid> },
    /// A pantry item chosen for restock is gone or no longer out of stock;
    /// nothing was written.
    Stale,
}

fn check_name(name: &str) -> Result<(), StoreError> {
    if normalized_name(name).is_empty() {
        return Err(invalid("grocery item name is empty"));
    }
    Ok(())
}

fn write(kind: EntityKind, name: &str, value: FieldValue) -> Result<FieldWrite, StoreError> {
    let spec = kind
        .field(name)
        .ok_or_else(|| invalid("unknown grocery field"))?;
    validate(spec, &value)
}

fn text(name: &str, value: &str) -> Result<FieldWrite, StoreError> {
    write(ITEM, name, FieldValue::Text(value.to_owned()))
}

fn checked_write(checked: bool) -> Result<FieldWrite, StoreError> {
    write(ITEM, "checked", FieldValue::Bool(checked))
}

const COLUMNS: &str = "i.id, i.list, i.name, i.checked, i.qty, i.unit, i.aisle, i.recipe, \
                       i.updated_at";

fn row_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<GroceryRow> {
    let id: String = r.get(0)?;
    let list: String = r.get(1)?;
    let recipe: Option<String> = r.get(7)?;
    Ok(GroceryRow {
        id: Uuid::parse_str(&id).unwrap_or_default(),
        list: Uuid::parse_str(&list).unwrap_or_default(),
        name: r.get(2)?,
        checked: r.get(3)?,
        qty: r.get(4)?,
        unit: r.get(5)?,
        aisle: r.get(6)?,
        recipe: recipe.as_deref().and_then(parse_uuid),
        updated: r.get(8)?,
    })
}

/// A live item, whatever its list or recipe.
fn live(conn: &Connection, id: Uuid) -> Result<Option<GroceryRow>, StoreError> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM grocery_items i WHERE i.id = ?1 AND i.deleted = 0"),
            [uuid_text(id)],
            row_of,
        )
        .optional()?)
}

fn view(conn: &Connection) -> Result<GroceryView, StoreError> {
    let rows: Vec<GroceryRow> = conn
        .prepare(&format!(
            "SELECT {COLUMNS} FROM grocery_items i JOIN grocery_lists l ON l.id = i.list \
             WHERE i.deleted = 0 AND l.deleted = 0 ORDER BY i.id"
        ))?
        .query_map([], row_of)?
        .collect::<Result<_, _>>()?;
    let mut visible: HashMap<Uuid, bool> = HashMap::new();
    let mut out = GroceryView::default();
    for row in rows {
        let shown = match row.recipe {
            None => true,
            Some(recipe) => match visible.get(&recipe) {
                Some(known) => *known,
                None => {
                    let known = is_visible(conn, recipe)?;
                    visible.insert(recipe, known);
                    known
                }
            },
        };
        if shown {
            if let Some(recipe) = row.recipe
                && !out.titles.contains_key(&recipe)
            {
                out.titles.insert(recipe, title(conn, recipe)?);
            }
            out.items.push(row);
        } else {
            out.hidden += 1;
        }
    }
    Ok(out)
}

pub(super) fn title(conn: &Connection, recipe: Uuid) -> Result<String, StoreError> {
    Ok(conn
        .query_row(
            "SELECT title FROM proj_recipes WHERE recipe = ?1",
            [uuid_text(recipe)],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_default())
}

/// The IDs without repeats, in the order given.
pub(super) fn distinct(ids: &[Uuid]) -> Vec<Uuid> {
    let mut seen = BTreeSet::new();
    ids.iter().copied().filter(|id| seen.insert(*id)).collect()
}

/// The list new items go to, created in this batch when there is none.
fn target_list(batch: &mut Batch<'_>) -> Result<Uuid, StoreError> {
    let first: Option<String> = batch
        .tx
        .query_row(
            "SELECT id FROM grocery_lists WHERE deleted = 0 ORDER BY id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = first.as_deref().and_then(parse_uuid) {
        return Ok(id);
    }
    let id = Uuid::now_v7();
    let fields = vec![
        write(LIST, "name", FieldValue::Text(LIST_NAME.to_owned()))?,
        deleted_write(false),
    ];
    write_put(batch, LIST, id, fields, Vec::new(), true)?;
    Ok(id)
}

/// Create one item per entry in `batch`, each recording the recipe it came
/// from, if any. A name still to buy keeps its line's
/// aisle, so a line the owner moved stays together; other names are placed by
/// the aisle rule.
pub(super) fn insert(
    batch: &mut Batch<'_>,
    new: &[(Option<Uuid>, &GroceryNew)],
) -> Result<Vec<Uuid>, StoreError> {
    for (_, entry) in new {
        check_name(&entry.name)?;
    }
    let mut aisles: HashMap<String, Aisle> = HashMap::new();
    for row in view(&batch.tx)?.items.iter().filter(|r| !r.checked) {
        aisles.entry(normalized_name(&row.name)).or_insert_with(|| {
            let kept = row.aisle.as_deref().and_then(Aisle::parse);
            kept.unwrap_or_else(|| aisle_for(&row.name))
        });
    }
    let list = target_list(batch)?;
    let mut ids = Vec::with_capacity(new.len());
    for (recipe, entry) in new {
        let aisle = aisles
            .get(&normalized_name(&entry.name))
            .copied()
            .unwrap_or_else(|| aisle_for(&entry.name));
        let mut fields = vec![
            text("list", &uuid_text(list))?,
            text("name", &entry.name)?,
            checked_write(false)?,
            text("aisle", aisle.key())?,
            deleted_write(false),
        ];
        for (field, value) in [("qty", &entry.qty), ("unit", &entry.unit)] {
            if let Some(value) = value.as_deref().filter(|v| !v.is_empty()) {
                fields.push(text(field, value)?);
            }
        }
        if let Some(recipe) = recipe {
            fields.push(text("recipe", &uuid_text(*recipe))?);
        }
        let id = Uuid::now_v7();
        write_put(batch, ITEM, id, fields, Vec::new(), true)?;
        ids.push(id);
    }
    Ok(ids)
}

impl Vault {
    /// The grocery list: live items of every live list whose recipe, if any,
    /// is visible, and how many are hidden because theirs isn't.
    pub fn grocery_items(&self) -> Result<GroceryView, StoreError> {
        view(self.conn())
    }

    /// Add one item to buy, creating the list on first use.
    pub fn grocery_add(&self, new: &GroceryNew) -> Result<Uuid, StoreError> {
        let mut batch = Batch::begin(self)?;
        let ids = insert(&mut batch, &[(None, new)])?;
        batch.commit()?;
        ids.first()
            .copied()
            .ok_or_else(|| invalid("no grocery item was added"))
    }

    /// Add the ingredients the owner reviewed from a recipe as one change. Each
    /// item records the recipe. Refused when the recipe isn't visible.
    pub fn grocery_add_from_recipe(
        &self,
        recipe: Uuid,
        rows: &[GroceryNew],
    ) -> Result<Vec<Uuid>, StoreError> {
        let mut batch = Batch::begin(self)?;
        if !is_visible(&batch.tx, recipe)? {
            return Err(not_found("recipe", recipe));
        }
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<_> = rows.iter().map(|row| (Some(recipe), row)).collect();
        let ids = insert(&mut batch, &rows)?;
        batch.commit()?;
        Ok(ids)
    }

    /// Edit a live item; its aisle and checked state are kept. Returns `false`
    /// when nothing changed.
    pub fn grocery_edit(&self, id: Uuid, edit: &GroceryEdit) -> Result<bool, StoreError> {
        let mut batch = Batch::begin(self)?;
        let row = live(&batch.tx, id)?.ok_or_else(|| not_found(ITEM.as_str(), id))?;
        let mut fields = Vec::new();
        let mut unsets = Vec::new();
        if let Some(name) = &edit.name {
            check_name(name)?;
            if *name != row.name {
                fields.push(text("name", name)?);
            }
        }
        for (field, change, have) in [
            ("qty", &edit.qty, row.qty.as_deref()),
            ("unit", &edit.unit, row.unit.as_deref()),
        ] {
            match edited(change, have) {
                Some(want) if have != Some(want.as_str()) => fields.push(text(field, &want)?),
                None if have.is_some() => unsets.push(field),
                _ => {}
            }
        }
        if fields.is_empty() && unsets.is_empty() {
            return Ok(false);
        }
        write_put(&mut batch, ITEM, id, fields, unsets, false)?;
        batch.commit()?;
        Ok(true)
    }

    /// Check or uncheck the seen items. Returns how many changed.
    pub fn grocery_set_checked(&self, seen: &[Uuid], checked: bool) -> Result<usize, StoreError> {
        self.grocery_change(
            seen,
            |row| row.checked != checked,
            || checked_write(checked),
        )
    }

    /// Move the seen items to another aisle. Returns how many changed.
    pub fn grocery_move(&self, seen: &[Uuid], aisle: Aisle) -> Result<usize, StoreError> {
        self.grocery_change(
            seen,
            |row| row.aisle.as_deref() != Some(aisle.key()),
            || text("aisle", aisle.key()),
        )
    }

    /// Delete the seen items (tombstones). Returns the ones it deleted, for
    /// Undo.
    pub fn grocery_delete(&self, seen: &[Uuid]) -> Result<Vec<Uuid>, StoreError> {
        let mut batch = Batch::begin(self)?;
        let ids = tombstone(&mut batch, seen, |_| true)?;
        if !ids.is_empty() {
            batch.commit()?;
        }
        Ok(ids)
    }

    /// Undo a delete or clear: bring back the items that are still deleted.
    /// Returns how many came back.
    pub fn grocery_restore(&self, ids: &[Uuid]) -> Result<usize, StoreError> {
        let mut batch = Batch::begin(self)?;
        let mut changed = 0;
        for id in distinct(ids) {
            if existing(&batch.tx, ITEM, id)? == Some(true) {
                let fields = vec![deleted_write(false)];
                write_put(&mut batch, ITEM, id, fields, Vec::new(), false)?;
                changed += 1;
            }
        }
        if changed > 0 {
            batch.commit()?;
        }
        Ok(changed)
    }

    /// Delete every live item a recipe added; items added by hand or by other
    /// recipes stay. Returns the ones it deleted, for Undo.
    pub fn grocery_remove_recipe(&self, recipe: Uuid) -> Result<Vec<Uuid>, StoreError> {
        let mut batch = Batch::begin(self)?;
        let ids: Vec<String> = batch
            .tx
            .prepare("SELECT id FROM grocery_items WHERE recipe = ?1 AND deleted = 0 ORDER BY id")?
            .query_map([uuid_text(recipe)], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let ids: Vec<Uuid> = ids.iter().filter_map(|s| parse_uuid(s)).collect();
        let ids = tombstone(&mut batch, &ids, |_| true)?;
        if !ids.is_empty() {
            batch.commit()?;
        }
        Ok(ids)
    }

    /// The out-of-stock pantry items the seen checked items match, by the
    /// pantry coverage rule. Reads only; the owner decides what to restock.
    pub fn grocery_restock_candidates(
        &self,
        seen: &[Uuid],
    ) -> Result<Vec<RestockCandidate>, StoreError> {
        let out: Vec<PantryName> = self
            .pantry_items(false)?
            .into_iter()
            .filter(|p| !p.present)
            .map(|p| PantryName {
                id: p.id,
                name: p.name,
            })
            .collect();
        let mut items = Vec::new();
        for id in distinct(seen) {
            items.extend(live(self.conn(), id)?.filter(|r| r.checked));
        }
        let names: Vec<IngredientRef> = items
            .iter()
            .map(|r| IngredientRef {
                name: r.name.clone(),
                optional: false,
            })
            .collect();
        let mut found: BTreeMap<(String, Uuid), RestockCandidate> = BTreeMap::new();
        for (item, row) in items.iter().zip(coverage(&names, &out).ingredients) {
            if let Some(pantry) = row.matched {
                found
                    .entry((normalized_name(&pantry.name), pantry.id))
                    .or_insert_with(|| RestockCandidate {
                        pantry,
                        items: Vec::new(),
                    })
                    .items
                    .push(item.id);
            }
        }
        Ok(found.into_values().collect())
    }

    /// Delete the seen items that are still checked and, in the same change,
    /// mark the pantry items the owner confirmed in stock (D4-A). If any of
    /// those is gone or no longer out of stock, nothing is written and the
    /// result is `Stale`. This is the only grocery action that writes to the
    /// pantry.
    pub fn grocery_clear_checked(
        &self,
        seen: &[Uuid],
        restock: &[Uuid],
    ) -> Result<GroceryClear, StoreError> {
        let mut batch = Batch::begin(self)?;
        let restock = distinct(restock);
        for id in &restock {
            if !out_of_stock(&batch.tx, *id)? {
                return Ok(GroceryClear::Stale);
            }
        }
        let ids = tombstone(&mut batch, seen, |row| row.checked)?;
        for id in &restock {
            let kind = EntityKind::PantryItem;
            let fields = vec![write(kind, "present", FieldValue::Bool(true))?];
            write_put(&mut batch, kind, *id, fields, Vec::new(), false)?;
        }
        if !ids.is_empty() || !restock.is_empty() {
            batch.commit()?;
        }
        Ok(GroceryClear::Cleared { ids })
    }

    /// One field write on each seen live item that `differs`, as one change.
    fn grocery_change(
        &self,
        seen: &[Uuid],
        differs: impl Fn(&GroceryRow) -> bool,
        field: impl Fn() -> Result<FieldWrite, StoreError>,
    ) -> Result<usize, StoreError> {
        let mut batch = Batch::begin(self)?;
        let mut changed = 0;
        for id in distinct(seen) {
            if live(&batch.tx, id)?.is_some_and(|row| differs(&row)) {
                write_put(&mut batch, ITEM, id, vec![field()?], Vec::new(), false)?;
                changed += 1;
            }
        }
        if changed > 0 {
            batch.commit()?;
        }
        Ok(changed)
    }
}

fn tombstone(
    batch: &mut Batch<'_>,
    seen: &[Uuid],
    applies: impl Fn(&GroceryRow) -> bool,
) -> Result<Vec<Uuid>, StoreError> {
    let mut ids = Vec::new();
    for id in distinct(seen) {
        if live(&batch.tx, id)?.is_some_and(|row| applies(&row)) {
            let fields = vec![deleted_write(true)];
            write_put(batch, ITEM, id, fields, Vec::new(), false)?;
            ids.push(id);
        }
    }
    Ok(ids)
}

fn out_of_stock(conn: &Connection, id: Uuid) -> Result<bool, StoreError> {
    let present: Option<bool> = conn
        .query_row(
            "SELECT present FROM pantry_items WHERE id = ?1 AND deleted = 0",
            [uuid_text(id)],
            |r| r.get(0),
        )
        .optional()?;
    Ok(present == Some(false))
}

#[cfg(test)]
mod tests;
