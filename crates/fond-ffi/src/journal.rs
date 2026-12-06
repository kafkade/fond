//! The owner's notes, rating, and cook history for a recipe (#183, R-07).
//! Times cross the FFI as Unix seconds.

use fond_store::vault::{
    CookLogInput, CookLogRow, NoteRow, RecipeJournal, TextEdit, Vault, time_text_of,
};
use uuid::Uuid;

use crate::error::FondError;
use crate::handle::Ctx;
use crate::vault::{FondVault, parse_id};

/// ADR-025 `time` text as Unix seconds.
pub(crate) fn seconds_of(text: &str) -> Option<i64> {
    chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%SZ")
        .ok()
        .map(|t| t.and_utc().timestamp())
}

fn time(seconds: i64) -> Result<String, FondError> {
    Ok(time_text_of(seconds)?)
}

/// A note on a recipe.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NoteDto {
    pub id: String,
    pub body: String,
    pub created: i64,
    pub updated: i64,
}

impl From<NoteRow> for NoteDto {
    fn from(n: NoteRow) -> Self {
        Self {
            id: n.id.to_string(),
            body: n.body,
            created: seconds_of(&n.created).unwrap_or_default(),
            updated: seconds_of(&n.updated).unwrap_or_default(),
        }
    }
}

/// One time the recipe was cooked.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CookLogDto {
    pub id: String,
    pub started: i64,
    pub finished: i64,
    /// Steps reached, when logged from cook mode.
    pub steps_done: Option<u32>,
    pub steps_total: Option<u32>,
    pub notes: Option<String>,
}

impl From<CookLogRow> for CookLogDto {
    fn from(c: CookLogRow) -> Self {
        Self {
            id: c.id.to_string(),
            started: seconds_of(&c.started).unwrap_or_default(),
            finished: seconds_of(&c.finished).unwrap_or_default(),
            steps_done: c.steps_done,
            steps_total: c.steps_total,
            notes: c.notes,
        }
    }
}

/// The owner's notes (newest first), rating, and cooks (latest first).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RecipeJournalDto {
    pub notes: Vec<NoteDto>,
    pub rating: Option<u8>,
    pub cooks: Vec<CookLogDto>,
}

impl From<RecipeJournal> for RecipeJournalDto {
    fn from(j: RecipeJournal) -> Self {
        Self {
            notes: j.notes.into_iter().map(Into::into).collect(),
            rating: j.rating,
            cooks: j.cooks.into_iter().map(Into::into).collect(),
        }
    }
}

/// A cook to log (Unix seconds).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CookLogInputDto {
    pub started: i64,
    pub finished: i64,
    pub steps_done: Option<u32>,
    pub steps_total: Option<u32>,
    pub notes: Option<String>,
}

/// What an edit does to a cook's note.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum NoteChangeDto {
    Keep,
    Set { text: String },
    Clear,
}

/// A fresh UUIDv7 for a record the app names itself (a cook log, so that
/// logging the same cook twice is a no-op).
#[uniffi::export]
pub fn new_record_id() -> String {
    Uuid::now_v7().to_string()
}

#[uniffi::export]
impl FondVault {
    /// The owner's notes, rating, and cooks for a recipe; `None` when the
    /// recipe isn't visible.
    pub fn recipe_journal(&self, recipe: String) -> Result<Option<RecipeJournalDto>, FondError> {
        let recipe = parse_id("recipe", &recipe)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.recipe_journal(recipe)?.map(Into::into)))
    }

    /// Add a note; returns its ID.
    pub fn add_note(&self, recipe: String, body: String) -> Result<String, FondError> {
        let recipe = parse_id("recipe", &recipe)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.add_note(recipe, &body)?.to_string()))
    }

    /// Replace a note's body; `false` when unchanged.
    pub fn edit_note(&self, id: String, body: String) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.edit_note(id, &body)?))
    }

    pub fn delete_note(&self, id: String) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.delete_note(id)?))
    }

    /// Undo a note's deletion.
    pub fn restore_note(&self, id: String) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.restore_note(id)?))
    }

    /// Rate a recipe 1–5, or clear the rating with `None`.
    pub fn set_rating(&self, recipe: String, score: Option<u8>) -> Result<bool, FondError> {
        let recipe = parse_id("recipe", &recipe)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.set_rating(recipe, score)?))
    }

    /// Log a cook under `id` (from [`new_record_id`], kept for this cook).
    /// Returns `false` when this cook was already logged.
    pub fn log_cook(
        &self,
        id: String,
        recipe: String,
        input: CookLogInputDto,
    ) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        let recipe = parse_id("recipe", &recipe)?;
        let input = CookLogInput {
            started: time(input.started)?,
            finished: time(input.finished)?,
            steps_done: input.steps_done,
            steps_total: input.steps_total,
            notes: input.notes,
        };
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.log_cook(id, recipe, &input)?))
    }

    /// Change when a cook finished and its note.
    pub fn edit_cook_log(
        &self,
        id: String,
        finished: Option<i64>,
        notes: NoteChangeDto,
    ) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        let finished = finished.map(time).transpose()?;
        let notes = match notes {
            NoteChangeDto::Keep => TextEdit::Keep,
            NoteChangeDto::Set { text } => TextEdit::Set(text),
            NoteChangeDto::Clear => TextEdit::Clear,
        };
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            Ok(ctx.db.edit_cook_log(id, finished.as_deref(), &notes)?)
        })
    }

    pub fn delete_cook_log(&self, id: String) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.delete_cook_log(id)?))
    }

    /// Undo a cook log's deletion.
    pub fn restore_cook_log(&self, id: String) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx: &Ctx<'_, Vault>| Ok(ctx.db.restore_cook_log(id)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_round_trip_and_out_of_range_is_an_error() {
        let t = time(1_800_000_000).unwrap();
        assert_eq!(t, "2027-01-15T08:00:00Z");
        assert_eq!(seconds_of(&t), Some(1_800_000_000));
        assert!(time(i64::MAX).is_err());
        assert!(time(-100_000_000_000).is_err());
        assert!(Uuid::parse_str(&new_record_id()).unwrap().get_version_num() == 7);
    }
}
