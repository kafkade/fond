//! The grocery list over FFI (#190, R-12): the list grouped by aisle, item
//! actions, the add-from-recipe review, and clearing with a confirmed
//! restock. IDs cross as strings; every call runs on the vault handle, so
//! relock abandons queued work (N-08).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

use fond_core::grocery::{Aisle, ItemRef, Line, aisle_for, lines};
use fond_core::name::normalized_name;
use fond_core::pantry::{IngredientRef, PantryName, coverage};
use fond_core::scale::{ScaleFactor, ScaleOptions, scale_recipe_with};
use fond_store::vault::{
    GroceryClear, GroceryEdit, GroceryNew, GroceryRow, GroceryView, RestockCandidate, Vault,
};
use uuid::Uuid;

use crate::dto::ScaleFactorDto;
use crate::error::FondError;
use crate::handle::Ctx;
use crate::pantry::FieldEditDto;
use crate::vault::{FondVault, parse_id};

/// A store aisle, in shop order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum AisleDto {
    Produce,
    MeatSeafood,
    DairyEggs,
    Bakery,
    GrainsPasta,
    Canned,
    OilsVinegars,
    Spices,
    Condiments,
    Baking,
    Frozen,
    Beverages,
    Other,
}

impl From<Aisle> for AisleDto {
    fn from(a: Aisle) -> Self {
        match a {
            Aisle::Produce => Self::Produce,
            Aisle::MeatSeafood => Self::MeatSeafood,
            Aisle::DairyEggs => Self::DairyEggs,
            Aisle::Bakery => Self::Bakery,
            Aisle::GrainsPasta => Self::GrainsPasta,
            Aisle::Canned => Self::Canned,
            Aisle::OilsVinegars => Self::OilsVinegars,
            Aisle::Spices => Self::Spices,
            Aisle::Condiments => Self::Condiments,
            Aisle::Baking => Self::Baking,
            Aisle::Frozen => Self::Frozen,
            Aisle::Beverages => Self::Beverages,
            Aisle::Other => Self::Other,
        }
    }
}

impl From<AisleDto> for Aisle {
    fn from(a: AisleDto) -> Self {
        match a {
            AisleDto::Produce => Self::Produce,
            AisleDto::MeatSeafood => Self::MeatSeafood,
            AisleDto::DairyEggs => Self::DairyEggs,
            AisleDto::Bakery => Self::Bakery,
            AisleDto::GrainsPasta => Self::GrainsPasta,
            AisleDto::Canned => Self::Canned,
            AisleDto::OilsVinegars => Self::OilsVinegars,
            AisleDto::Spices => Self::Spices,
            AisleDto::Condiments => Self::Condiments,
            AisleDto::Baking => Self::Baking,
            AisleDto::Frozen => Self::Frozen,
            AisleDto::Beverages => Self::Beverages,
            AisleDto::Other => Self::Other,
        }
    }
}

/// Every aisle, in shop order.
#[uniffi::export]
pub fn grocery_aisles() -> Vec<AisleDto> {
    Aisle::ALL.into_iter().map(Into::into).collect()
}

/// A recipe with items on the list.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct GroceryRecipeDto {
    pub id: String,
    pub title: String,
}

/// One stored item of a line: a hand-added entry, or one recipe's amount.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GroceryItemDto {
    pub id: String,
    /// As typed.
    pub name: String,
    pub qty: Option<String>,
    pub unit: Option<String>,
    pub recipe: Option<GroceryRecipeDto>,
}

/// One line of the list: the items with one name and checked state.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GroceryLineDto {
    pub name: String,
    pub checked: bool,
    pub aisle: AisleDto,
    /// The exact sum, or each amount side by side.
    pub quantity: Option<String>,
    pub items: Vec<GroceryItemDto>,
    /// By title.
    pub recipes: Vec<GroceryRecipeDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GroceryAisleDto {
    pub aisle: AisleDto,
    pub lines: Vec<GroceryLineDto>,
}

/// The grocery list as shown.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GroceryListDto {
    /// Lines still to buy, by aisle in shop order (empty aisles left out).
    pub to_buy: Vec<GroceryAisleDto>,
    /// Checked lines.
    pub in_cart: Vec<GroceryLineDto>,
    /// Items hidden because their recipe was deleted.
    pub hidden: u32,
    /// Recipes with items on the list, by title.
    pub recipes: Vec<GroceryRecipeDto>,
}

/// An item to add. Empty quantity or unit text means none.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GroceryNewDto {
    pub name: String,
    pub qty: Option<String>,
    pub unit: Option<String>,
}

impl From<GroceryNewDto> for GroceryNew {
    fn from(n: GroceryNewDto) -> Self {
        Self {
            name: n.name,
            qty: n.qty,
            unit: n.unit,
        }
    }
}

/// Changes to an item. Setting empty text clears a quantity or unit.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GroceryEditDto {
    pub name: Option<String>,
    pub qty: FieldEditDto,
    pub unit: FieldEditDto,
}

/// One ingredient of the add-from-recipe review, in recipe order.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GroceryReviewRowDto {
    pub name: String,
    /// As the card shows it at the reviewed scale.
    pub qty: Option<String>,
    pub unit: Option<String>,
    pub optional: bool,
    /// The in-stock pantry item that covers it.
    pub matched_name: Option<String>,
    pub aisle: AisleDto,
    /// The same name is already on the list, still to buy.
    pub on_list: bool,
    /// Preselected: not covered and not optional.
    pub selected: bool,
}

/// The result of [`FondVault::grocery_review`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum GroceryReviewOutcomeDto {
    Review {
        /// The revision it was read from (the displayed one).
        revision: String,
        rows: Vec<GroceryReviewRowDto>,
    },
    /// The recipe was edited since `expected_revision`.
    Changed,
    /// The recipe is gone (deleted or unknown).
    Missing,
}

/// An out-of-stock pantry item that checked items match.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GroceryRestockDto {
    pub pantry_id: String,
    pub name: String,
}

impl From<RestockCandidate> for GroceryRestockDto {
    fn from(c: RestockCandidate) -> Self {
        Self {
            pantry_id: c.pantry.id.to_string(),
            name: c.pantry.name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum GroceryClearDto {
    /// The items removed, for Undo.
    Cleared { ids: Vec<String> },
    /// A pantry item chosen for restock changed since review; nothing was
    /// written. Reload the offer.
    Stale,
}

pub(crate) fn parse_ids(ids: &[String]) -> Result<Vec<Uuid>, FondError> {
    ids.iter().map(|id| parse_id("id", id)).collect()
}

pub(crate) fn texts(ids: Vec<Uuid>) -> Vec<String> {
    ids.into_iter().map(|id| id.to_string()).collect()
}

pub(crate) fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

pub(crate) fn recipe_dto(id: Uuid, titles: &BTreeMap<Uuid, String>) -> GroceryRecipeDto {
    GroceryRecipeDto {
        id: id.to_string(),
        title: titles.get(&id).cloned().unwrap_or_default(),
    }
}

pub(crate) fn by_title(mut recipes: Vec<GroceryRecipeDto>) -> Vec<GroceryRecipeDto> {
    recipes.sort_by_cached_key(|r| (r.title.to_lowercase(), r.id.clone()));
    recipes
}

fn list_dto(view: GroceryView) -> GroceryListDto {
    let refs: Vec<ItemRef> = view
        .items
        .iter()
        .map(|r| ItemRef {
            id: r.id,
            name: r.name.clone(),
            checked: r.checked,
            qty: r.qty.clone(),
            unit: r.unit.clone(),
            aisle: r.aisle.clone(),
            recipe: r.recipe,
        })
        .collect();
    let mut rows: HashMap<Uuid, GroceryRow> = view.items.into_iter().map(|r| (r.id, r)).collect();
    let titles = view.titles;
    let mut line_dto = |line: Line| GroceryLineDto {
        name: line.name,
        checked: line.checked,
        aisle: line.aisle.into(),
        quantity: line.quantity,
        items: line
            .items
            .iter()
            .filter_map(|id| rows.remove(id))
            .map(|r| GroceryItemDto {
                id: r.id.to_string(),
                name: r.name,
                qty: r.qty,
                unit: r.unit,
                recipe: r.recipe.map(|id| recipe_dto(id, &titles)),
            })
            .collect(),
        recipes: by_title(
            line.recipes
                .iter()
                .map(|id| recipe_dto(*id, &titles))
                .collect(),
        ),
    };
    let mut to_buy: Vec<GroceryAisleDto> = Vec::new();
    let mut in_cart = Vec::new();
    // Unchecked lines come first, already in aisle order.
    for line in lines(&refs) {
        let line = line_dto(line);
        if line.checked {
            in_cart.push(line);
        } else if let Some(last) = to_buy.last_mut().filter(|a| a.aisle == line.aisle) {
            last.lines.push(line);
        } else {
            to_buy.push(GroceryAisleDto {
                aisle: line.aisle,
                lines: vec![line],
            });
        }
    }
    GroceryListDto {
        to_buy,
        in_cart,
        hidden: count(view.hidden),
        recipes: by_title(titles.keys().map(|id| recipe_dto(*id, &titles)).collect()),
    }
}

/// Parse, scale as the card does, and match against the pantry, off the vault
/// handle; a panic becomes an error (N-08).
pub(crate) fn review(
    text: &str,
    slug: &str,
    scale: Option<ScaleFactorDto>,
    rules: bool,
    in_stock: &[PantryName],
    on_list: &HashSet<String>,
) -> Result<Vec<GroceryReviewRowDto>, FondError> {
    catch_unwind(AssertUnwindSafe(|| {
        let recipe = fond_domain::parse_cook(text, slug).map_err(|_| FondError::Parse {
            message: "the recipe text could not be parsed".into(),
        })?;
        let mut amounts: Vec<(Option<String>, Option<String>)> = recipe
            .ingredients
            .iter()
            .map(|i| (i.quantity.clone(), i.unit.clone()))
            .collect();
        if let Some(factor) = scale {
            let factor = match factor {
                ScaleFactorDto::Multiplier { value } => ScaleFactor::Multiplier(value),
                ScaleFactorDto::ToServings { servings } => ScaleFactor::ToServings(servings),
            };
            amounts = scale_recipe_with(&recipe, factor, ScaleOptions { rules })?
                .ingredients
                .into_iter()
                .map(|i| (i.scaled_quantity, i.unit))
                .collect();
        }
        let ingredients: Vec<IngredientRef> = recipe
            .ingredients
            .into_iter()
            .map(|i| IngredientRef {
                name: i.name,
                optional: i.optional,
            })
            .collect();
        Ok(coverage(&ingredients, in_stock)
            .ingredients
            .into_iter()
            .zip(amounts)
            .map(|(row, (qty, unit))| GroceryReviewRowDto {
                aisle: aisle_for(&row.name).into(),
                on_list: on_list.contains(&normalized_name(&row.name)),
                selected: row.matched.is_none() && !row.optional,
                name: row.name,
                qty,
                unit,
                optional: row.optional,
                matched_name: row.matched.map(|p| p.name),
            })
            .collect())
    }))
    .unwrap_or_else(|_| {
        Err(FondError::Internal {
            message: "the grocery review failed unexpectedly".into(),
        })
    })
}

#[uniffi::export]
impl FondVault {
    /// The list: lines to buy by aisle, then what's in the cart.
    pub fn grocery_list(&self) -> Result<GroceryListDto, FondError> {
        let view = self
            .handle
            .run(|ctx: &Ctx<'_, Vault>| Ok(ctx.db.grocery_items()?))?;
        Ok(list_dto(view))
    }

    /// Add one item by hand; returns its ID.
    pub fn grocery_add(&self, item: GroceryNewDto) -> Result<String, FondError> {
        let item = item.into();
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.grocery_add(&item)?.to_string()))
    }

    /// Edit a live item; `false` when nothing changed.
    pub fn grocery_edit(&self, id: String, edit: GroceryEditDto) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        let edit = GroceryEdit {
            name: edit.name,
            qty: edit.qty.into(),
            unit: edit.unit.into(),
        };
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.grocery_edit(id, &edit)?))
    }

    /// Check or uncheck the items of a line; returns how many changed.
    pub fn grocery_set_checked(&self, ids: Vec<String>, checked: bool) -> Result<u32, FondError> {
        let ids = parse_ids(&ids)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(count(ctx.db.grocery_set_checked(&ids, checked)?)))
    }

    /// Move the items of a line to another aisle; returns how many changed.
    pub fn grocery_move(&self, ids: Vec<String>, aisle: AisleDto) -> Result<u32, FondError> {
        let ids = parse_ids(&ids)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(count(ctx.db.grocery_move(&ids, aisle.into())?)))
    }

    /// Delete items; returns the ones deleted, for Undo.
    pub fn grocery_delete(&self, ids: Vec<String>) -> Result<Vec<String>, FondError> {
        let ids = parse_ids(&ids)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(texts(ctx.db.grocery_delete(&ids)?)))
    }

    /// Undo a delete, clear, or recipe removal; returns how many came back.
    pub fn grocery_restore(&self, ids: Vec<String>) -> Result<u32, FondError> {
        let ids = parse_ids(&ids)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(count(ctx.db.grocery_restore(&ids)?)))
    }

    /// Delete everything a recipe added; returns the items, for Undo.
    pub fn grocery_remove_recipe(&self, recipe: String) -> Result<Vec<String>, FondError> {
        let recipe = parse_id("recipe", &recipe)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(texts(ctx.db.grocery_remove_recipe(recipe)?)))
    }

    /// Out-of-stock pantry items the seen checked items match.
    pub fn grocery_restock_candidates(
        &self,
        seen: Vec<String>,
    ) -> Result<Vec<GroceryRestockDto>, FondError> {
        let seen = parse_ids(&seen)?;
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            Ok(ctx
                .db
                .grocery_restock_candidates(&seen)?
                .into_iter()
                .map(Into::into)
                .collect())
        })
    }

    /// Clear the seen items that are still checked and mark the confirmed
    /// pantry items in stock, as one change, or nothing (`Stale`).
    pub fn grocery_clear_checked(
        &self,
        seen: Vec<String>,
        restock: Vec<String>,
    ) -> Result<GroceryClearDto, FondError> {
        let seen = parse_ids(&seen)?;
        let restock = parse_ids(&restock)?;
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            Ok(match ctx.db.grocery_clear_checked(&seen, &restock)? {
                GroceryClear::Cleared { ids } => GroceryClearDto::Cleared { ids: texts(ids) },
                GroceryClear::Stale => GroceryClearDto::Stale,
            })
        })
    }

    /// Review a visible recipe's displayed revision for the list, at the
    /// card's scale. With `expected_revision` (the one on screen), a recipe
    /// whose displayed revision is now different returns `Changed`; a deleted
    /// one `Missing`. Parsing, scaling, and matching run after the handle is
    /// released.
    pub fn grocery_review(
        &self,
        recipe: String,
        expected_revision: Option<String>,
        scale: Option<ScaleFactorDto>,
        rules: bool,
    ) -> Result<GroceryReviewOutcomeDto, FondError> {
        let id = parse_id("recipe", &recipe)?;
        let read = self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            let Some(view) = ctx.db.recipe(id)?.filter(|v| v.visible) else {
                return Ok(None);
            };
            let in_stock: Vec<PantryName> = ctx
                .db
                .pantry_present_names()?
                .into_iter()
                .map(|(id, name)| PantryName { id, name })
                .collect();
            let on_list: HashSet<String> = ctx
                .db
                .grocery_items()?
                .items
                .iter()
                .filter(|i| !i.checked)
                .map(|i| normalized_name(&i.name))
                .collect();
            Ok(Some((
                view.displayed_rev.to_string(),
                view.text,
                view.slug,
                in_stock,
                on_list,
            )))
        })?;
        let Some((revision, text, slug, in_stock, on_list)) = read else {
            return Ok(GroceryReviewOutcomeDto::Missing);
        };
        if expected_revision.is_some_and(|expected| expected != revision) {
            return Ok(GroceryReviewOutcomeDto::Changed);
        }
        let rows = review(&text, &slug, scale, rules, &in_stock, &on_list)?;
        Ok(GroceryReviewOutcomeDto::Review { revision, rows })
    }

    /// Add the reviewed ingredients of a recipe as one change; returns the new
    /// items' IDs. `RecordNotFound` when the recipe is gone.
    pub fn grocery_add_from_recipe(
        &self,
        recipe: String,
        rows: Vec<GroceryNewDto>,
    ) -> Result<Vec<String>, FondError> {
        let recipe = parse_id("recipe", &recipe)?;
        let rows: Vec<GroceryNew> = rows.into_iter().map(Into::into).collect();
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            Ok(texts(ctx.db.grocery_add_from_recipe(recipe, &rows)?))
        })
    }
}
