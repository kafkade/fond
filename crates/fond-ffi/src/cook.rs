//! Cook mode (#182): one call that plans a recipe for the cook screen. The
//! timeline is scheduled on an absolute time axis (Unix seconds), each step
//! carries its own ingredients scaled the way the card was, and the plan is
//! tied to the revision it was read from.

use std::panic::{AssertUnwindSafe, catch_unwind};

use chrono::{DateTime, NaiveDateTime};
use fond_core::scale::{ScaleFactor, ScaleOptions, scale_recipe_with};
use fond_domain::parse_cook_with_step_ingredients;
use fond_timeline::duration::parse_duration_str;
use fond_timeline::{
    MAX_STEP_SECONDS, ScheduleError, ScheduledTimeline, build_timeline, try_schedule_backward,
    try_schedule_from_start,
};

use crate::dto::{ScaleFactorDto, StepDurationDto, TaskTypeDto};
use crate::error::FondError;
use crate::handle::Ctx;
use crate::vault::{FondVault, parse_id};

/// When the cook wants to eat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CookServeDto {
    /// Start at `now` (Unix seconds) and serve when the last step ends.
    Asap { now: i64 },
    /// Serve at `serve_at` (Unix seconds); steps are scheduled backward.
    At { serve_at: i64 },
}

/// A timer written in a step.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CookTimerDto {
    pub name: Option<String>,
    pub duration: Option<String>,
    /// Set only when the duration parses to between 1 second and 7 days, so a
    /// timer can be started from it.
    pub seconds: Option<u64>,
}

/// One ingredient a step mentions, scaled as on the card.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CookIngredientDto {
    pub name: String,
    pub quantity: Option<String>,
    pub original_quantity: Option<String>,
    pub unit: Option<String>,
    pub optional: bool,
    /// The quantity differs from the recipe's own.
    pub changed: bool,
    /// Why a kitchen rule adjusted the quantity (smart scaling only).
    pub explanation: Option<String>,
}

/// One step of the plan, in recipe order.
#[derive(Debug, Clone, uniffi::Record)]
pub struct CookStepDto {
    /// Index into the recipe's steps (as numbered on the card, from 0).
    pub index: u32,
    pub section: Option<String>,
    pub body: String,
    pub timers: Vec<CookTimerDto>,
    pub ingredients: Vec<CookIngredientDto>,
    pub task_type: TaskTypeDto,
    /// The step's known length; `None` for an untimed step.
    pub duration: Option<StepDurationDto>,
    /// Start and end (Unix seconds); `None` for an untimed step, whose place
    /// in the plan is never shown as a time.
    pub start: Option<i64>,
    pub end: Option<i64>,
}

/// A recipe planned for cooking.
#[derive(Debug, Clone, uniffi::Record)]
pub struct CookPlanDto {
    /// The revision the plan was read from.
    pub revision: String,
    pub title: String,
    /// Servings after scaling ("6"), when the recipe states them.
    pub servings: Option<String>,
    pub start_at: i64,
    pub serve_at: i64,
    pub active_seconds: u64,
    pub passive_seconds: u64,
    pub has_untimed_steps: bool,
    pub steps: Vec<CookStepDto>,
}

/// The result of [`FondVault::cook_plan`].
#[derive(Debug, Clone, uniffi::Enum)]
pub enum CookPlanOutcomeDto {
    Plan {
        plan: CookPlanDto,
    },
    /// The recipe was edited since `expected_revision`.
    Changed,
    /// The recipe is gone (deleted or unknown).
    Missing,
}

#[uniffi::export]
impl FondVault {
    /// Plan a visible recipe for cook mode. With `expected_revision`, a recipe
    /// whose shown revision is now different returns `Changed` (checked before
    /// the text is parsed), and a deleted one `Missing`.
    pub fn cook_plan(
        &self,
        id: String,
        expected_revision: Option<String>,
        serve: CookServeDto,
        scale: Option<ScaleFactorDto>,
        rules: bool,
    ) -> Result<CookPlanOutcomeDto, FondError> {
        let id = parse_id("id", &id)?;
        let read = self.handle.run(move |ctx: &Ctx<'_, _>| {
            let Some(view) = ctx.db.recipe(id)? else {
                return Ok(None);
            };
            if !view.visible {
                return Ok(None);
            }
            Ok(Some((view.displayed_rev.to_string(), view.text, view.slug)))
        })?;
        let Some((revision, text, slug)) = read else {
            return Ok(CookPlanOutcomeDto::Missing);
        };
        if expected_revision.is_some_and(|expected| expected != revision) {
            return Ok(CookPlanOutcomeDto::Changed);
        }
        let plan = guarded(|| build_cook_plan(&text, &slug, revision, serve, scale, rules))?;
        Ok(CookPlanOutcomeDto::Plan { plan })
    }
}

fn guarded<T>(f: impl FnOnce() -> Result<T, FondError>) -> Result<T, FondError> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        Err(FondError::Internal {
            message: "planning failed unexpectedly".into(),
        })
    })
}

fn instant(secs: i64) -> Result<NaiveDateTime, FondError> {
    DateTime::from_timestamp(secs, 0)
        .map(|t| t.naive_utc())
        .ok_or_else(|| FondError::InvalidArgument {
            message: "the time is out of range".into(),
        })
}

fn seconds(t: NaiveDateTime) -> i64 {
    t.and_utc().timestamp()
}

pub(crate) fn too_long(_: ScheduleError) -> FondError {
    FondError::InvalidArgument {
        message: "this recipe's times are too long to schedule".into(),
    }
}

/// The plan for one recipe text (the vault-free part of
/// [`FondVault::cook_plan`]).
pub(crate) fn build_cook_plan(
    text: &str,
    slug: &str,
    revision: String,
    serve: CookServeDto,
    scale: Option<ScaleFactorDto>,
    rules: bool,
) -> Result<CookPlanDto, FondError> {
    let (recipe, step_ingredients) =
        parse_cook_with_step_ingredients(text, slug).map_err(|_| FondError::Parse {
            message: "the recipe text could not be parsed".into(),
        })?;
    let timeline = build_timeline(&recipe);
    let schedule: ScheduledTimeline = match serve {
        CookServeDto::Asap { now } => try_schedule_from_start(&timeline, instant(now)?),
        CookServeDto::At { serve_at } => try_schedule_backward(&timeline, instant(serve_at)?),
    }
    .map_err(too_long)?;

    let scaled = match scale {
        None => None,
        Some(factor) => {
            let factor = match factor {
                ScaleFactorDto::Multiplier { value } => ScaleFactor::Multiplier(value),
                ScaleFactorDto::ToServings { servings } => ScaleFactor::ToServings(servings),
            };
            Some(scale_recipe_with(&recipe, factor, ScaleOptions { rules })?)
        }
    };
    let ingredient = |index: usize| -> Option<CookIngredientDto> {
        let original = recipe.ingredients.get(index)?;
        Some(
            match scaled.as_ref().and_then(|s| s.ingredients.get(index)) {
                Some(s) => CookIngredientDto {
                    name: original.name.clone(),
                    changed: s.scaled_quantity != s.original_quantity,
                    quantity: s.scaled_quantity.clone(),
                    original_quantity: s.original_quantity.clone(),
                    unit: s.unit.clone(),
                    optional: original.optional,
                    explanation: if rules { s.explanation.clone() } else { None },
                },
                None => CookIngredientDto {
                    name: original.name.clone(),
                    quantity: original.quantity.clone(),
                    original_quantity: original.quantity.clone(),
                    unit: original.unit.clone(),
                    optional: original.optional,
                    changed: false,
                    explanation: None,
                },
            },
        )
    };

    let nodes: std::collections::HashMap<usize, &fond_timeline::ScheduledNode> = schedule
        .nodes
        .iter()
        .map(|n| (n.node.step_index as usize, n))
        .collect();
    let mut steps = Vec::with_capacity(recipe.steps.len());
    for (index, step) in recipe.steps.iter().enumerate() {
        let node = nodes.get(&index).copied();
        let timed = node.and_then(|n| n.node.duration.as_ref().map(|_| n));
        steps.push(CookStepDto {
            index: index as u32,
            section: step.section.clone(),
            body: step.body.clone(),
            timers: step
                .timers
                .iter()
                .map(|t| CookTimerDto {
                    name: t.name.clone(),
                    duration: t.duration.clone(),
                    seconds: t
                        .duration
                        .as_deref()
                        .and_then(parse_duration_str)
                        .filter(|&s| s > 0 && s <= MAX_STEP_SECONDS),
                })
                .collect(),
            ingredients: step_ingredients
                .get(index)
                .map(|refs| refs.iter().filter_map(|&i| ingredient(i)).collect())
                .unwrap_or_default(),
            task_type: node
                .map(|n| n.node.task_type.into())
                .unwrap_or(TaskTypeDto::ActivePrep),
            duration: timed.and_then(|n| n.node.duration.clone().map(Into::into)),
            start: timed.map(|n| seconds(n.scheduled_start)),
            end: timed.map(|n| seconds(n.scheduled_end)),
        });
    }

    Ok(CookPlanDto {
        revision,
        title: recipe.title.clone(),
        servings: match &scaled {
            Some(s) => s.scaled_servings.clone(),
            None => recipe.servings.clone(),
        },
        start_at: seconds(schedule.start_at),
        serve_at: seconds(schedule.serve_at),
        active_seconds: schedule.total_active_seconds,
        passive_seconds: schedule.total_passive_seconds,
        has_untimed_steps: schedule.has_untimed_steps,
        steps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOUP: &str = "---\ntitle: Soup\nservings: 2\n---\n\n\
        Chop @onion{1} and @carrot{2}.\n\n\
        Simmer with @water{1%l} for ~{20%minutes}.\n\n\
        > Taste it.\n\n\
        Season with @salt{1%tsp} and @&onion{1/2} and rest ~{5%minutes} then ~{900%hours}.\n";

    fn plan(serve: CookServeDto, scale: Option<ScaleFactorDto>) -> CookPlanDto {
        build_cook_plan(SOUP, "soup", "rev".into(), serve, scale, false).unwrap()
    }

    #[test]
    fn as_soon_as_possible_starts_now_and_never_times_untimed_steps() {
        let now = 1_800_000_000;
        let p = plan(CookServeDto::Asap { now }, None);
        assert_eq!(p.start_at, now);
        assert_eq!(p.serve_at, now + 25 * 60);
        assert!(p.has_untimed_steps);
        let chop = &p.steps[0];
        assert!(chop.duration.is_none() && chop.start.is_none() && chop.end.is_none());
        let simmer = &p.steps[1];
        assert_eq!(simmer.start, Some(now));
        assert_eq!(simmer.end, Some(now + 20 * 60));
        // The note is a step of its own with nothing in it.
        assert!(p.steps[2].ingredients.is_empty() && p.steps[2].start.is_none());
    }

    #[test]
    fn a_serve_time_is_kept_exactly() {
        let serve_at = 1_800_003_600;
        let p = plan(CookServeDto::At { serve_at }, None);
        assert_eq!(p.serve_at, serve_at);
        assert_eq!(p.start_at, serve_at - 25 * 60);
    }

    #[test]
    fn step_ingredients_are_scaled_like_the_card() {
        let p = plan(
            CookServeDto::Asap { now: 0 },
            Some(ScaleFactorDto::ToServings { servings: 4 }),
        );
        assert_eq!(p.servings.as_deref(), Some("4"));
        let chop: Vec<_> = p.steps[0]
            .ingredients
            .iter()
            .map(|i| (i.name.as_str(), i.quantity.as_deref(), i.changed))
            .collect();
        assert_eq!(
            chop,
            vec![("onion", Some("2"), true), ("carrot", Some("4"), true)]
        );
        // A `&` reference keeps its own quantity.
        let season = &p.steps[3].ingredients;
        assert_eq!(season[1].name, "onion");
        assert_eq!(season[1].quantity.as_deref(), Some("1"));
        assert_eq!(season[1].original_quantity.as_deref(), Some("1/2"));
        // Unscaled, nothing is marked changed.
        let p = plan(CookServeDto::Asap { now: 0 }, None);
        assert!(
            p.steps
                .iter()
                .flat_map(|s| &s.ingredients)
                .all(|i| !i.changed)
        );
    }

    #[test]
    fn only_a_sensible_timer_can_be_started() {
        let p = plan(CookServeDto::Asap { now: 0 }, None);
        let timers = &p.steps[3].timers;
        assert_eq!(timers[0].seconds, Some(300));
        // A second, oversized timer is shown but can't be started.
        assert_eq!(timers[1].duration.as_deref(), Some("900 hours"));
        assert_eq!(timers[1].seconds, None);
    }

    #[test]
    fn out_of_range_plans_are_errors_not_panics() {
        let long = "Rest for ~{10000%hours}.\n";
        let err = build_cook_plan(
            long,
            "x",
            "rev".into(),
            CookServeDto::Asap { now: 0 },
            None,
            false,
        )
        .unwrap_err();
        assert!(matches!(err, FondError::InvalidArgument { .. }));
        let err = build_cook_plan(
            SOUP,
            "x",
            "rev".into(),
            CookServeDto::At { serve_at: i64::MIN },
            None,
            false,
        )
        .unwrap_err();
        assert!(matches!(err, FondError::InvalidArgument { .. }));
    }
}
