//! The pantry over FFI (#189, R-11): items, coverage, and the confirmed
//! post-cook update. IDs cross as strings and times as Unix seconds; every
//! call runs on the vault handle, so relock abandons queued work (N-08).

use std::panic::{AssertUnwindSafe, catch_unwind};

use fond_core::pantry::{Coverage, IngredientRef, PantryName, coverage};
use fond_store::vault::{
    PantryAdd, PantryAddOutcome, PantryChange, PantryEdit, PantryRename, PantryRow, PantryUpdate,
    TextEdit, Vault,
};

use crate::error::FondError;
use crate::handle::Ctx;
use crate::journal::seconds_of;
use crate::vault::{FondVault, parse_id};

/// One pantry item.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PantryItemDto {
    pub id: String,
    /// As typed.
    pub name: String,
    /// In stock.
    pub present: bool,
    pub qty: Option<String>,
    pub unit: Option<String>,
    pub par: Option<String>,
    /// `YYYY-MM-DD`.
    pub expiry: Option<String>,
    pub deleted: bool,
    /// Unix seconds of this device's last change to the row.
    pub updated: i64,
}

impl From<PantryRow> for PantryItemDto {
    fn from(r: PantryRow) -> Self {
        Self {
            id: r.id.to_string(),
            name: r.name,
            present: r.present,
            qty: r.qty,
            unit: r.unit,
            par: r.par,
            expiry: r.expiry,
            deleted: r.deleted,
            updated: seconds_of(&r.updated).unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PantryAddOutcomeDto {
    /// A new item, in stock.
    Created,
    /// Already an item; now in stock, unchanged otherwise.
    Restocked,
    /// A deleted item, back in stock with no details.
    Revived,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PantryAddDto {
    pub id: String,
    pub outcome: PantryAddOutcomeDto,
}

impl From<PantryAdd> for PantryAddDto {
    fn from(a: PantryAdd) -> Self {
        Self {
            id: a.id.to_string(),
            outcome: match a.outcome {
                PantryAddOutcome::Created => PantryAddOutcomeDto::Created,
                PantryAddOutcome::Restocked => PantryAddOutcomeDto::Restocked,
                PantryAddOutcome::Revived => PantryAddOutcomeDto::Revived,
            },
        }
    }
}

/// What an edit does to an optional field. Setting empty text clears it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FieldEditDto {
    Keep,
    Set { text: String },
    Clear,
}

impl From<FieldEditDto> for TextEdit {
    fn from(e: FieldEditDto) -> Self {
        match e {
            FieldEditDto::Keep => TextEdit::Keep,
            FieldEditDto::Set { text } => TextEdit::Set(text),
            FieldEditDto::Clear => TextEdit::Clear,
        }
    }
}

/// Changes to an item. `name` may change only case or surrounding spacing;
/// a different name is [`FondVault::pantry_rename`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PantryEditDto {
    pub name: Option<String>,
    pub qty: FieldEditDto,
    pub unit: FieldEditDto,
    pub par: FieldEditDto,
    pub expiry: FieldEditDto,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PantryRenameDto {
    /// The item now has `id`.
    Renamed { id: String },
    /// `id` is already a live item with that name; nothing changed.
    TargetExists { id: String },
}

/// One reviewed change of the post-cook update: mark the item out of stock
/// and keep, set, or clear its quantity. `seen_*` are what the owner reviewed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PantryChangeDto {
    pub id: String,
    pub seen_present: bool,
    pub seen_qty: Option<String>,
    pub qty: FieldEditDto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PantryUpdateDto {
    Applied,
    /// An item changed since review; nothing was written. Reload the offer.
    Stale,
}

/// How one ingredient is covered.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct IngredientCoverageDto {
    pub name: String,
    pub optional: bool,
    /// The pantry item that covers it.
    pub matched_id: Option<String>,
    pub matched_name: Option<String>,
}

/// A recipe's coverage by the in-stock pantry.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PantryCoverageDto {
    /// The revision it was computed from (the displayed one).
    pub revision: String,
    /// Non-optional ingredients.
    pub total: u32,
    pub covered: u32,
    /// Rounded down; `None` when no ingredient counts.
    pub percent: Option<u8>,
    pub ingredients: Vec<IngredientCoverageDto>,
}

/// The result of [`FondVault::pantry_coverage`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PantryCoverageOutcomeDto {
    Coverage {
        coverage: PantryCoverageDto,
    },
    /// The recipe was edited since `expected_revision`.
    Changed,
    /// The recipe is gone (deleted or unknown).
    Missing,
}

fn coverage_dto(revision: String, c: Coverage) -> PantryCoverageDto {
    PantryCoverageDto {
        revision,
        total: u32::try_from(c.total).unwrap_or(u32::MAX),
        covered: u32::try_from(c.covered).unwrap_or(u32::MAX),
        percent: c.percent,
        ingredients: c
            .ingredients
            .into_iter()
            .map(|i| IngredientCoverageDto {
                name: i.name,
                optional: i.optional,
                matched_id: i.matched.as_ref().map(|p| p.id.to_string()),
                matched_name: i.matched.map(|p| p.name),
            })
            .collect(),
    }
}

/// Parse and match off the vault handle; a panic becomes an error (N-08).
fn compute(text: &str, slug: &str, in_stock: &[PantryName]) -> Result<Coverage, FondError> {
    catch_unwind(AssertUnwindSafe(|| {
        let recipe = fond_domain::parse_cook(text, slug).map_err(|_| FondError::Parse {
            message: "the recipe text could not be parsed".into(),
        })?;
        let ingredients: Vec<IngredientRef> = recipe
            .ingredients
            .into_iter()
            .map(|i| IngredientRef {
                name: i.name,
                optional: i.optional,
            })
            .collect();
        Ok(coverage(&ingredients, in_stock))
    }))
    .unwrap_or_else(|_| {
        Err(FondError::Internal {
            message: "pantry coverage failed unexpectedly".into(),
        })
    })
}

#[uniffi::export]
impl FondVault {
    /// Pantry items sorted by name; deleted ones too with `include_deleted`.
    pub fn pantry_items(&self, include_deleted: bool) -> Result<Vec<PantryItemDto>, FondError> {
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            Ok(ctx
                .db
                .pantry_items(include_deleted)?
                .into_iter()
                .map(Into::into)
                .collect())
        })
    }

    /// Add a name in stock (new, restocked, or brought back).
    pub fn pantry_add(&self, name: String) -> Result<PantryAddDto, FondError> {
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.pantry_add(&name)?.into()))
    }

    /// Edit a live item; `false` when nothing changed.
    pub fn pantry_edit(&self, id: String, edit: PantryEditDto) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        let edit = PantryEdit {
            name: edit.name,
            qty: edit.qty.into(),
            unit: edit.unit.into(),
            par: edit.par.into(),
            expiry: edit.expiry.into(),
        };
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.pantry_edit(id, &edit)?))
    }

    /// Mark an item in or out of stock; `false` when it already was.
    pub fn pantry_set_present(&self, id: String, present: bool) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.pantry_set_present(id, present)?))
    }

    pub fn pantry_delete(&self, id: String) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.pantry_delete(id)?))
    }

    /// Bring back a deleted item with its details.
    pub fn pantry_restore(&self, id: String) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.pantry_restore(id)?))
    }

    /// Rename an item (its stock state and details move with it).
    pub fn pantry_rename(
        &self,
        id: String,
        new_name: String,
    ) -> Result<PantryRenameDto, FondError> {
        let id = parse_id("id", &id)?;
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            Ok(match ctx.db.pantry_rename(id, &new_name)? {
                PantryRename::Renamed { id } => PantryRenameDto::Renamed { id: id.to_string() },
                PantryRename::TargetExists { id } => {
                    PantryRenameDto::TargetExists { id: id.to_string() }
                }
            })
        })
    }

    /// Apply the reviewed post-cook update as one change, or nothing (`Stale`).
    pub fn pantry_apply_update(
        &self,
        changes: Vec<PantryChangeDto>,
    ) -> Result<PantryUpdateDto, FondError> {
        let changes = changes
            .into_iter()
            .map(|c| {
                Ok(PantryChange {
                    id: parse_id("id", &c.id)?,
                    seen_present: c.seen_present,
                    seen_qty: c.seen_qty,
                    qty: c.qty.into(),
                })
            })
            .collect::<Result<Vec<_>, FondError>>()?;
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            Ok(match ctx.db.pantry_apply_update(&changes)? {
                PantryUpdate::Applied => PantryUpdateDto::Applied,
                PantryUpdate::Stale => PantryUpdateDto::Stale,
            })
        })
    }

    /// How much of a visible recipe's displayed revision the in-stock pantry
    /// covers. With `expected_revision` (the cooked one), a recipe whose
    /// displayed revision is now different returns `Changed`; a deleted one
    /// `Missing`. Parsing and matching run after the handle is released.
    pub fn pantry_coverage(
        &self,
        recipe: String,
        expected_revision: Option<String>,
    ) -> Result<PantryCoverageOutcomeDto, FondError> {
        let id = parse_id("recipe", &recipe)?;
        let read = self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            let Some(view) = ctx.db.recipe(id)? else {
                return Ok(None);
            };
            if !view.visible {
                return Ok(None);
            }
            let in_stock: Vec<PantryName> = ctx
                .db
                .pantry_present_names()?
                .into_iter()
                .map(|(id, name)| PantryName { id, name })
                .collect();
            Ok(Some((
                view.displayed_rev.to_string(),
                view.text,
                view.slug,
                in_stock,
            )))
        })?;
        let Some((revision, text, slug, in_stock)) = read else {
            return Ok(PantryCoverageOutcomeDto::Missing);
        };
        if expected_revision.is_some_and(|expected| expected != revision) {
            return Ok(PantryCoverageOutcomeDto::Changed);
        }
        let c = compute(&text, &slug, &in_stock)?;
        Ok(PantryCoverageOutcomeDto::Coverage {
            coverage: coverage_dto(revision, c),
        })
    }
}
