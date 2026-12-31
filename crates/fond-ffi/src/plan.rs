//! Meal planning over FFI (#191, R-13): the week, adding, moving, removing,
//! and the week's grocery review. Dates cross as Gregorian `YYYY-MM-DD` text
//! and IDs as strings; every call runs on the vault handle, so relock
//! abandons queued work (N-08).
//!
//! The week's review reads everything in one handle job and then parses,
//! scales, and matches each recipe with the single-recipe review's own
//! function, so a one-recipe week gives the same rows as Add to Groceries on
//! that recipe (FR-011).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

use chrono::{Days, NaiveDate};
use fond_core::grocery::{ItemRef, lines};
use fond_core::name::normalized_name;
use fond_core::pantry::PantryName;
use fond_core::plan::{EntryRef, Meal, by_day, date_text, parse_date, week_of};
use fond_store::vault::{
    GroceryNew, PlanGroceries, PlanGroceriesResult, PlanGroceryItem, PlanSlot, PlannedRecipe, Vault,
};
use uuid::Uuid;

use crate::dto::ScaleFactorDto;
use crate::error::FondError;
use crate::grocery::{
    AisleDto, GroceryRecipeDto, GroceryReviewRowDto, by_title, count, parse_ids, recipe_dto,
    review, texts,
};
use crate::handle::Ctx;
use crate::vault::{FondVault, parse_id};

/// A meal a recipe can be planned for, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum MealDto {
    Breakfast,
    Lunch,
    Dinner,
    Snack,
}

impl From<Meal> for MealDto {
    fn from(m: Meal) -> Self {
        match m {
            Meal::Breakfast => Self::Breakfast,
            Meal::Lunch => Self::Lunch,
            Meal::Dinner => Self::Dinner,
            Meal::Snack => Self::Snack,
        }
    }
}

impl From<MealDto> for Meal {
    fn from(m: MealDto) -> Self {
        match m {
            MealDto::Breakfast => Self::Breakfast,
            MealDto::Lunch => Self::Lunch,
            MealDto::Dinner => Self::Dinner,
            MealDto::Snack => Self::Snack,
        }
    }
}

/// One planned recipe.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlanEntryDto {
    pub id: String,
    pub recipe: String,
    pub title: String,
}

/// One meal of a day.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlanMealDto {
    /// `None` for stored text that isn't one of the four meals.
    pub meal: Option<MealDto>,
    /// The stored text.
    pub key: String,
    /// In the order they were first planned.
    pub entries: Vec<PlanEntryDto>,
}

/// One day of the week.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlanDayDto {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// The four meals, always, then any other stored meal with entries.
    pub meals: Vec<PlanMealDto>,
}

/// The week containing a day.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlanWeekDto {
    pub days: Vec<PlanDayDto>,
    /// A day in the previous week; `None` at the end of the calendar.
    pub previous: Option<String>,
    /// A day in the next week; `None` at the end of the calendar.
    pub next: Option<String>,
    /// Entries this week hidden because their recipe was deleted.
    pub hidden: u32,
}

/// Where an entry was before a move, for Undo.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlanSlotDto {
    pub date: String,
    /// The stored meal text.
    pub meal: String,
}

impl From<PlanSlot> for PlanSlotDto {
    fn from(s: PlanSlot) -> Self {
        Self {
            date: s.date,
            meal: s.meal,
        }
    }
}

/// The owner's choice for one recipe in the review. `None` means the
/// default.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlanChoiceDto {
    pub recipe: String,
    pub included: Option<bool>,
    /// At least 1; ignored for a recipe that states no servings.
    pub servings: Option<u32>,
}

/// Why a planned recipe adds nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PlanReviewProblemDto {
    NoIngredients,
    Unreadable,
}

/// A planned recipe in the review.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlanReviewRecipeDto {
    pub id: String,
    pub title: String,
    /// The revision its ingredients were read from.
    pub revision: String,
    /// Its entries in the range, each adding its ingredients once.
    pub entries: Vec<String>,
    /// The servings the recipe states, if it states a whole number.
    pub base_servings: Option<u32>,
    /// The servings used.
    pub servings: Option<u32>,
    pub included: bool,
    /// It already has items on the grocery list, so it starts left out.
    pub on_list: bool,
    pub problem: Option<PlanReviewProblemDto>,
}

/// Where a review line is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum PlanReviewSectionDto {
    ToBuy,
    InPantry,
    Optional,
}

impl PlanReviewSectionDto {
    fn key(self) -> &'static str {
        match self {
            Self::ToBuy => "to-buy",
            Self::InPantry => "in-pantry",
            Self::Optional => "optional",
        }
    }
}

/// One item a selected line adds: one recipe's amount for one planned entry.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlanReviewItemDto {
    pub recipe: String,
    pub name: String,
    pub qty: Option<String>,
    pub unit: Option<String>,
}

/// One line of the review: an ingredient of the included recipes, combined
/// as the grocery list will show it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlanReviewLineDto {
    /// The section and the normalized name: stays the same when choices
    /// change.
    pub key: String,
    pub section: PlanReviewSectionDto,
    pub name: String,
    pub aisle: AisleDto,
    /// The exact sum, or each amount side by side.
    pub quantity: Option<String>,
    /// By title.
    pub recipes: Vec<GroceryRecipeDto>,
    /// The in-stock pantry item that covers it.
    pub matched_name: Option<String>,
    /// The same name is already on the list, still to buy.
    pub on_list: bool,
    /// Preselected: to buy.
    pub selected: bool,
    pub items: Vec<PlanReviewItemDto>,
}

/// The grocery review of a range of planned days.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlanReviewDto {
    pub from: String,
    pub to: String,
    /// In the order first planned.
    pub recipes: Vec<PlanReviewRecipeDto>,
    /// To buy, then in your pantry, then optional; by aisle within each.
    pub lines: Vec<PlanReviewLineDto>,
}

/// The result of [`FondVault::plan_add_to_groceries`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PlanGroceriesDto {
    /// The grocery items created.
    Added { ids: Vec<String> },
    /// A reviewed recipe or its place in the plan changed; nothing was
    /// written. Review again.
    Stale,
}

fn date(what: &str, text: &str) -> Result<NaiveDate, FondError> {
    parse_date(text).ok_or_else(|| FondError::InvalidArgument {
        message: format!("{what} must be a date written as YYYY-MM-DD"),
    })
}

fn shifted(day: NaiveDate, by: i64) -> Option<String> {
    let days = Days::new(by.unsigned_abs());
    let to = if by < 0 {
        day.checked_sub_days(days)
    } else {
        day.checked_add_days(days)
    };
    to.and_then(date_text)
}

/// The servings a recipe states, as the card reads them.
fn base_servings(text: &str, slug: &str) -> Option<u32> {
    catch_unwind(AssertUnwindSafe(|| {
        let recipe = fond_domain::parse_cook(text, slug).ok()?;
        recipe
            .servings?
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=99).contains(n))
    }))
    .ok()
    .flatten()
}

/// What the review reads from the vault in one handle job.
struct ReviewRead {
    /// By date, then ID.
    entries: Vec<(Uuid, Uuid)>,
    titles: BTreeMap<Uuid, String>,
    /// Displayed revision, text, slug.
    recipes: HashMap<Uuid, (Uuid, String, String)>,
    in_stock: Vec<PantryName>,
    /// Normalized names still to buy.
    on_list: HashSet<String>,
    /// Recipes with any live item on the list.
    listed: HashSet<Uuid>,
}

fn read_review(vault: &Vault, from: NaiveDate, to: NaiveDate) -> Result<ReviewRead, FondError> {
    let view = vault.plan_entries(from, to)?;
    let mut recipes = HashMap::new();
    for row in &view.entries {
        if recipes.contains_key(&row.recipe) {
            continue;
        }
        if let Some(r) = vault.recipe(row.recipe)?.filter(|r| r.visible) {
            recipes.insert(row.recipe, (r.displayed_rev, r.text, r.slug));
        }
    }
    let in_stock = vault
        .pantry_present_names()?
        .into_iter()
        .map(|(id, name)| PantryName { id, name })
        .collect();
    let items = vault.grocery_items()?.items;
    Ok(ReviewRead {
        entries: view.entries.iter().map(|e| (e.id, e.recipe)).collect(),
        titles: view.titles,
        recipes,
        in_stock,
        on_list: items
            .iter()
            .filter(|i| !i.checked)
            .map(|i| normalized_name(&i.name))
            .collect(),
        listed: items.iter().filter_map(|i| i.recipe).collect(),
    })
}

fn section(row: &GroceryReviewRowDto) -> PlanReviewSectionDto {
    if row.optional {
        PlanReviewSectionDto::Optional
    } else if row.matched_name.is_some() {
        PlanReviewSectionDto::InPantry
    } else {
        PlanReviewSectionDto::ToBuy
    }
}

fn build_review(
    from: NaiveDate,
    to: NaiveDate,
    read: ReviewRead,
    choices: &[PlanChoiceDto],
) -> Result<PlanReviewDto, FondError> {
    let mut chosen: HashMap<Uuid, &PlanChoiceDto> = HashMap::new();
    for c in choices {
        if c.servings == Some(0) {
            return Err(FondError::InvalidArgument {
                message: "servings must be at least 1".into(),
            });
        }
        chosen.insert(parse_id("recipe", &c.recipe)?, c);
    }
    let mut order: Vec<Uuid> = Vec::new();
    let mut entries: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for (entry, recipe) in &read.entries {
        if !read.recipes.contains_key(recipe) {
            continue;
        }
        let list = entries.entry(*recipe).or_default();
        if list.is_empty() {
            order.push(*recipe);
        }
        list.push(*entry);
    }

    let mut recipes = Vec::new();
    // Each row of an included recipe, once per planned entry, with the
    // section it goes in.
    let mut rows: Vec<(PlanReviewSectionDto, Uuid, GroceryReviewRowDto)> = Vec::new();
    for id in order {
        let (revision, text, slug) = &read.recipes[&id];
        let choice = chosen.get(&id);
        let base = base_servings(text, slug);
        let servings = base.map(|b| choice.and_then(|c| c.servings).unwrap_or(b));
        let scale = servings
            .filter(|s| Some(*s) != base)
            .map(|servings| ScaleFactorDto::ToServings { servings });
        let on_list = read.listed.contains(&id);
        let included = choice.and_then(|c| c.included).unwrap_or(!on_list);
        let planned = &entries[&id];
        let (problem, found) = match review(text, slug, scale, false, &read.in_stock, &read.on_list)
        {
            Ok(found) if found.is_empty() => (Some(PlanReviewProblemDto::NoIngredients), found),
            Ok(found) => (None, found),
            Err(_) => (Some(PlanReviewProblemDto::Unreadable), Vec::new()),
        };
        if included {
            for _ in planned {
                rows.extend(found.iter().map(|r| (section(r), id, r.clone())));
            }
        }
        recipes.push(PlanReviewRecipeDto {
            id: id.to_string(),
            title: read.titles.get(&id).cloned().unwrap_or_default(),
            revision: revision.to_string(),
            entries: texts(planned.clone()),
            base_servings: base,
            servings,
            included,
            on_list,
            problem,
        });
    }

    let mut lines_out = Vec::new();
    for want in [
        PlanReviewSectionDto::ToBuy,
        PlanReviewSectionDto::InPantry,
        PlanReviewSectionDto::Optional,
    ] {
        // Stand-in IDs in recipe and row order, so the line rule combines
        // amounts in that order on every device.
        let picked: Vec<(Uuid, Uuid, &GroceryReviewRowDto)> = (1..)
            .zip(rows.iter().filter(|(s, _, _)| *s == want))
            .map(|(n, (_, recipe, row))| (Uuid::from_u128(n), *recipe, row))
            .collect();
        let refs: Vec<ItemRef> = picked
            .iter()
            .map(|(id, recipe, row)| ItemRef {
                id: *id,
                name: row.name.clone(),
                checked: false,
                qty: row.qty.clone(),
                unit: row.unit.clone(),
                aisle: None,
                recipe: Some(*recipe),
            })
            .collect();
        let by_id: HashMap<Uuid, (Uuid, &GroceryReviewRowDto)> = picked
            .iter()
            .map(|(id, r, row)| (*id, (*r, *row)))
            .collect();
        for line in lines(&refs) {
            let items: Vec<(Uuid, &GroceryReviewRowDto)> = line
                .items
                .iter()
                .filter_map(|id| by_id.get(id).copied())
                .collect();
            let Some((_, first)) = items.first() else {
                continue;
            };
            lines_out.push(PlanReviewLineDto {
                key: format!("{}:{}", want.key(), normalized_name(&line.name)),
                section: want,
                aisle: first.aisle,
                matched_name: items.iter().find_map(|(_, r)| r.matched_name.clone()),
                on_list: items.iter().any(|(_, r)| r.on_list),
                selected: want == PlanReviewSectionDto::ToBuy,
                name: line.name,
                quantity: line.quantity,
                recipes: by_title(
                    line.recipes
                        .iter()
                        .map(|id| recipe_dto(*id, &read.titles))
                        .collect(),
                ),
                items: items
                    .iter()
                    .map(|(recipe, r)| PlanReviewItemDto {
                        recipe: recipe.to_string(),
                        name: r.name.clone(),
                        qty: r.qty.clone(),
                        unit: r.unit.clone(),
                    })
                    .collect(),
            });
        }
    }
    Ok(PlanReviewDto {
        from: date_text(from).unwrap_or_default(),
        to: date_text(to).unwrap_or_default(),
        recipes,
        lines: lines_out,
    })
}

#[uniffi::export]
impl FondVault {
    /// The week containing `day`, starting on `first_weekday` (1 is Sunday,
    /// 7 Saturday, as the system reports it).
    pub fn plan_week(&self, day: String, first_weekday: u8) -> Result<PlanWeekDto, FondError> {
        let day = date("the day", &day)?;
        let week = week_of(day, first_weekday).ok_or_else(|| FondError::InvalidArgument {
            message: "the week is out of range or the first weekday isn't 1 to 7".into(),
        })?;
        let view = self
            .handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.plan_entries(week[0], week[6])?))?;
        let refs: Vec<EntryRef> = view
            .entries
            .iter()
            .map(|e| EntryRef {
                id: e.id,
                date: e.date.clone(),
                meal: e.meal.clone(),
                recipe: e.recipe,
            })
            .collect();
        let days = by_day(&week, &refs)
            .into_iter()
            .map(|d| PlanDayDto {
                date: date_text(d.date).unwrap_or_default(),
                meals: d
                    .meals
                    .into_iter()
                    .map(|m| PlanMealDto {
                        meal: m.meal.map(Into::into),
                        key: m.key,
                        entries: m
                            .entries
                            .into_iter()
                            .map(|e| PlanEntryDto {
                                id: e.id.to_string(),
                                recipe: e.recipe.to_string(),
                                title: view.titles.get(&e.recipe).cloned().unwrap_or_default(),
                            })
                            .collect(),
                    })
                    .collect(),
            })
            .collect();
        Ok(PlanWeekDto {
            days,
            previous: shifted(week[0], -7),
            next: shifted(week[0], 7),
            hidden: count(view.hidden),
        })
    }

    /// Plan a visible recipe for a day and meal; returns the entry's ID.
    /// `RecordNotFound` when the recipe is gone.
    pub fn plan_add(
        &self,
        recipe: String,
        date: String,
        meal: MealDto,
    ) -> Result<String, FondError> {
        let recipe = parse_id("recipe", &recipe)?;
        let date = self::date("the date", &date)?;
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            Ok(ctx.db.plan_add(recipe, date, meal.into())?.to_string())
        })
    }

    /// Move an entry to a day and meal. Returns where it was, for
    /// [`FondVault::plan_move_back`], or `None` when it was already there.
    pub fn plan_move(
        &self,
        id: String,
        date: String,
        meal: MealDto,
    ) -> Result<Option<PlanSlotDto>, FondError> {
        let id = parse_id("id", &id)?;
        let date = self::date("the date", &date)?;
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            Ok(ctx.db.plan_move(id, date, meal.into())?.map(Into::into))
        })
    }

    /// Undo a move; `false` when the entry was removed meanwhile or is
    /// already there.
    pub fn plan_move_back(&self, id: String, slot: PlanSlotDto) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        date("the date", &slot.date)?;
        let slot = PlanSlot {
            date: slot.date,
            meal: slot.meal,
        };
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.plan_move_back(id, &slot)?))
    }

    /// Remove entries; returns the ones removed, for Undo.
    pub fn plan_remove(&self, ids: Vec<String>) -> Result<Vec<String>, FondError> {
        let ids = parse_ids(&ids)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(texts(ctx.db.plan_remove(&ids)?)))
    }

    /// Undo a removal; returns how many came back.
    pub fn plan_restore(&self, ids: Vec<String>) -> Result<u32, FondError> {
        let ids = parse_ids(&ids)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(count(ctx.db.plan_restore(&ids)?)))
    }

    /// Review the planned recipes from `from` to `to` for the grocery list,
    /// with the owner's choices so far. Reads only. Parsing, scaling, and
    /// matching run after the handle is released; a recipe that can't be
    /// read is reported with `problem` and never fails the rest.
    pub fn plan_grocery_review(
        &self,
        from: String,
        to: String,
        choices: Vec<PlanChoiceDto>,
    ) -> Result<PlanReviewDto, FondError> {
        let from = date("the start", &from)?;
        let to = date("the end", &to)?;
        if to < from {
            return Err(FondError::InvalidArgument {
                message: "the range ends before it starts".into(),
            });
        }
        let read = self
            .handle
            .run(move |ctx: &Ctx<'_, Vault>| read_review(ctx.db, from, to))?;
        build_review(from, to, read, &choices)
    }

    /// Add the selected lines of a review to the grocery list as one change,
    /// each item crediting its recipe. `Stale` when a reviewed recipe or its
    /// place in the plan changed; `TooLarge` when the change can't be made
    /// in one piece.
    pub fn plan_add_to_groceries(
        &self,
        review: PlanReviewDto,
        selected: Vec<String>,
    ) -> Result<PlanGroceriesDto, FondError> {
        let from = date("the start", &review.from)?;
        let to = date("the end", &review.to)?;
        let selected: HashSet<String> = selected.into_iter().collect();
        let mut recipes = Vec::new();
        for r in review.recipes.iter().filter(|r| r.included) {
            recipes.push(PlannedRecipe {
                id: parse_id("recipe", &r.id)?,
                revision: parse_id("revision", &r.revision)?,
                entries: parse_ids(&r.entries)?,
            });
        }
        let mut items = Vec::new();
        for line in review.lines.iter().filter(|l| selected.contains(&l.key)) {
            for item in &line.items {
                items.push(PlanGroceryItem {
                    recipe: parse_id("recipe", &item.recipe)?,
                    item: GroceryNew {
                        name: item.name.clone(),
                        qty: item.qty.clone(),
                        unit: item.unit.clone(),
                    },
                });
            }
        }
        let add = PlanGroceries {
            from,
            to,
            recipes,
            items,
        };
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            Ok(match ctx.db.plan_add_to_groceries(&add)? {
                PlanGroceriesResult::Added { ids } => PlanGroceriesDto::Added { ids: texts(ids) },
                PlanGroceriesResult::Stale => PlanGroceriesDto::Stale,
            })
        })
    }
}
