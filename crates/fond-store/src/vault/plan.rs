//! Meal planning (#191, R-13): recipes on dates and meals, as typed actions
//! that each commit as one change.
//!
//! The app shows one ongoing plan (spec D1-A). ADR-025 gives plans random IDs,
//! so two devices can each create one while offline; every live plan is
//! therefore read as one calendar, and new entries go to the live plan with
//! the smallest ID.
//!
//! A move always writes both the date and the meal, even when only one
//! changes: fields merge separately (ADR-025 §6.6), and two concurrent moves
//! must not combine into a slot nobody chose.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::NaiveDate;
use fond_core::plan::{Meal, date_text};
use rusqlite::{Connection, OptionalExtension};
use uuid::Uuid;

use super::entity::{FieldValue, FieldWrite, existing, validate, write_put};
use super::grocery::{self, GroceryNew, distinct, title};
use super::ids::{parse_uuid, uuid_text};
use super::ops::Batch;
use super::pantry::deleted_write;
use super::recipe::{Graph, is_visible};
use super::schema::EntityKind;
use super::{Vault, invalid, not_found};
use crate::StoreError;

const PLAN: EntityKind = EntityKind::MealPlan;
const ENTRY: EntityKind = EntityKind::MealEntry;
/// The one plan's name (D1-A); the app never shows or edits it.
const PLAN_NAME: &str = "Meal Plan";

/// One planned recipe as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRow {
    pub id: Uuid,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// A [`Meal::key`], or text an import or a newer build wrote.
    pub meal: String,
    pub recipe: Uuid,
}

/// The planned recipes of a range of days.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanView {
    /// By date, then ID.
    pub entries: Vec<PlanRow>,
    /// Live entries in the range hidden because their recipe isn't visible
    /// (ADR-025 §6.6).
    pub hidden: usize,
    /// The titles of the entries' recipes.
    pub titles: BTreeMap<Uuid, String>,
}

/// Where an entry was before a move, for Undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanSlot {
    pub date: String,
    pub meal: String,
}

/// A planned recipe as the owner reviewed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedRecipe {
    pub id: Uuid,
    /// The revision its ingredients were read from.
    pub revision: Uuid,
    /// Its entries in the range.
    pub entries: Vec<Uuid>,
}

/// An ingredient to buy for a planned recipe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanGroceryItem {
    pub recipe: Uuid,
    pub item: GroceryNew,
}

/// The confirmed review of a range of days.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanGroceries {
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// The recipes the owner kept in the review.
    pub recipes: Vec<PlannedRecipe>,
    pub items: Vec<PlanGroceryItem>,
}

/// The result of [`Vault::plan_add_to_groceries`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanGroceriesResult {
    /// The grocery items created.
    Added { ids: Vec<Uuid> },
    /// A reviewed recipe or its place in the plan changed; nothing was
    /// written.
    Stale,
}

fn text(name: &str, value: &str) -> Result<FieldWrite, StoreError> {
    let spec = ENTRY
        .field(name)
        .ok_or_else(|| invalid("unknown meal plan field"))?;
    validate(spec, &FieldValue::Text(value.to_owned()))
}

fn day(date: NaiveDate) -> Result<String, StoreError> {
    date_text(date).ok_or_else(|| invalid("the plan date is out of range"))
}

fn row_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<PlanRow> {
    let id: String = r.get(0)?;
    let recipe: String = r.get(3)?;
    Ok(PlanRow {
        id: Uuid::parse_str(&id).unwrap_or_default(),
        date: r.get(1)?,
        meal: r.get(2)?,
        recipe: Uuid::parse_str(&recipe).unwrap_or_default(),
    })
}

fn live(conn: &Connection, id: Uuid) -> Result<Option<PlanRow>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT id, date, meal, recipe FROM meal_entries WHERE id = ?1 AND deleted = 0",
            [uuid_text(id)],
            row_of,
        )
        .optional()?)
}

fn view(conn: &Connection, from: NaiveDate, to: NaiveDate) -> Result<PlanView, StoreError> {
    if to < from {
        return Err(invalid("the plan range ends before it starts"));
    }
    let rows: Vec<PlanRow> = conn
        .prepare(
            "SELECT e.id, e.date, e.meal, e.recipe FROM meal_entries e \
             JOIN meal_plans p ON p.id = e.plan \
             WHERE e.deleted = 0 AND p.deleted = 0 AND e.date BETWEEN ?1 AND ?2 \
             ORDER BY e.date, e.id",
        )?
        .query_map([day(from)?, day(to)?], row_of)?
        .collect::<Result<_, _>>()?;
    let mut visible: HashMap<Uuid, bool> = HashMap::new();
    let mut out = PlanView::default();
    for row in rows {
        let shown = match visible.get(&row.recipe) {
            Some(known) => *known,
            None => {
                let known = is_visible(conn, row.recipe)?;
                visible.insert(row.recipe, known);
                if known {
                    out.titles.insert(row.recipe, title(conn, row.recipe)?);
                }
                known
            }
        };
        if shown {
            out.entries.push(row);
        } else {
            out.hidden += 1;
        }
    }
    Ok(out)
}

/// The plan new entries go to, created in this batch when there is none.
fn target_plan(batch: &mut Batch<'_>) -> Result<Uuid, StoreError> {
    let first: Option<String> = batch
        .tx
        .query_row(
            "SELECT id FROM meal_plans WHERE deleted = 0 ORDER BY id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = first.as_deref().and_then(parse_uuid) {
        return Ok(id);
    }
    let id = Uuid::now_v7();
    let name = PLAN
        .field("name")
        .ok_or_else(|| invalid("unknown meal plan field"))?;
    let fields = vec![
        validate(name, &FieldValue::Text(PLAN_NAME.to_owned()))?,
        deleted_write(false),
    ];
    write_put(batch, PLAN, id, fields, Vec::new(), true)?;
    Ok(id)
}

/// Write an entry's whole slot.
fn place(batch: &mut Batch<'_>, id: Uuid, slot: &PlanSlot) -> Result<(), StoreError> {
    let fields = vec![text("date", &slot.date)?, text("meal", &slot.meal)?];
    write_put(batch, ENTRY, id, fields, Vec::new(), false)
}

/// Whether a reviewed recipe is still visible at the reviewed revision.
fn unchanged(conn: &Connection, recipe: &PlannedRecipe) -> Result<bool, StoreError> {
    let state = Graph::load(conn, recipe.id)?.state();
    Ok(state.visible() && state.displayed() == Some(uuid_text(recipe.revision).as_str()))
}

impl Vault {
    /// The planned recipes from `from` to `to`, both included, of every live
    /// plan, and how many are hidden because their recipe isn't visible.
    pub fn plan_entries(&self, from: NaiveDate, to: NaiveDate) -> Result<PlanView, StoreError> {
        view(self.conn(), from, to)
    }

    /// Plan a visible recipe for a day and meal, creating the plan on first
    /// use. The same recipe can be planned any number of times.
    pub fn plan_add(&self, recipe: Uuid, date: NaiveDate, meal: Meal) -> Result<Uuid, StoreError> {
        let mut batch = Batch::begin(self)?;
        if !is_visible(&batch.tx, recipe)? {
            return Err(not_found("recipe", recipe));
        }
        let date = text("date", &day(date)?)?;
        let plan = target_plan(&mut batch)?;
        let fields = vec![
            text("plan", &uuid_text(plan))?,
            date,
            text("meal", meal.key())?,
            text("recipe", &uuid_text(recipe))?,
            deleted_write(false),
        ];
        let id = Uuid::now_v7();
        write_put(&mut batch, ENTRY, id, fields, Vec::new(), true)?;
        batch.commit()?;
        Ok(id)
    }

    /// Move an entry to a day and meal; it stays the same entry. Returns where
    /// it was, for [`Vault::plan_move_back`], or `None` when it was already
    /// there.
    pub fn plan_move(
        &self,
        id: Uuid,
        date: NaiveDate,
        meal: Meal,
    ) -> Result<Option<PlanSlot>, StoreError> {
        let mut batch = Batch::begin(self)?;
        let row = live(&batch.tx, id)?.ok_or_else(|| not_found(ENTRY.as_str(), id))?;
        let was = PlanSlot {
            date: row.date,
            meal: row.meal,
        };
        let to = PlanSlot {
            date: day(date)?,
            meal: meal.key().to_owned(),
        };
        if was == to {
            return Ok(None);
        }
        place(&mut batch, id, &to)?;
        batch.commit()?;
        Ok(Some(was))
    }

    /// Undo a move: put the entry back where [`Vault::plan_move`] found it.
    /// Returns `false` when it was removed meanwhile or is already there.
    pub fn plan_move_back(&self, id: Uuid, slot: &PlanSlot) -> Result<bool, StoreError> {
        let mut batch = Batch::begin(self)?;
        let Some(row) = live(&batch.tx, id)? else {
            return Ok(false);
        };
        if row.date == slot.date && row.meal == slot.meal {
            return Ok(false);
        }
        place(&mut batch, id, slot)?;
        batch.commit()?;
        Ok(true)
    }

    /// Remove entries from the plan (tombstones); their recipes are untouched.
    /// Returns the ones it removed, for Undo.
    pub fn plan_remove(&self, ids: &[Uuid]) -> Result<Vec<Uuid>, StoreError> {
        self.plan_set_deleted(ids, true)
    }

    /// Undo a removal: bring back the entries that are still removed. Returns
    /// how many came back.
    pub fn plan_restore(&self, ids: &[Uuid]) -> Result<usize, StoreError> {
        Ok(self.plan_set_deleted(ids, false)?.len())
    }

    fn plan_set_deleted(&self, ids: &[Uuid], deleted: bool) -> Result<Vec<Uuid>, StoreError> {
        let mut batch = Batch::begin(self)?;
        let mut changed = Vec::new();
        for id in distinct(ids) {
            if existing(&batch.tx, ENTRY, id)? == Some(!deleted) {
                let fields = vec![deleted_write(deleted)];
                write_put(&mut batch, ENTRY, id, fields, Vec::new(), false)?;
                changed.push(id);
            }
        }
        if !changed.is_empty() {
            batch.commit()?;
        }
        Ok(changed)
    }

    /// Add the ingredients the owner reviewed for a range of days to the
    /// grocery list as one change; each item records its recipe. If a reviewed
    /// recipe was edited or deleted, or its entries in the range are no longer
    /// the reviewed ones, nothing is written and the result is `Stale`. This is
    /// the only plan action that writes to the grocery list; none writes to the
    /// pantry.
    pub fn plan_add_to_groceries(
        &self,
        add: &PlanGroceries,
    ) -> Result<PlanGroceriesResult, StoreError> {
        let kept: BTreeSet<Uuid> = add.recipes.iter().map(|r| r.id).collect();
        if add.items.iter().any(|i| !kept.contains(&i.recipe)) {
            return Err(invalid("a grocery item names a recipe that isn't included"));
        }
        let mut batch = Batch::begin(self)?;
        let mut planned: HashMap<Uuid, BTreeSet<Uuid>> = HashMap::new();
        for row in view(&batch.tx, add.from, add.to)?.entries {
            planned.entry(row.recipe).or_default().insert(row.id);
        }
        for recipe in &add.recipes {
            let reviewed: BTreeSet<Uuid> = recipe.entries.iter().copied().collect();
            if planned.get(&recipe.id) != Some(&reviewed) || !unchanged(&batch.tx, recipe)? {
                return Ok(PlanGroceriesResult::Stale);
            }
        }
        if add.items.is_empty() {
            return Ok(PlanGroceriesResult::Added { ids: Vec::new() });
        }
        let items: Vec<_> = add
            .items
            .iter()
            .map(|i| (Some(i.recipe), &i.item))
            .collect();
        let ids = grocery::insert(&mut batch, &items)?;
        batch.commit()?;
        Ok(PlanGroceriesResult::Added { ids })
    }
}

#[cfg(test)]
mod tests;
