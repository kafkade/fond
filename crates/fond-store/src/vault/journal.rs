//! The owner's notes, rating, and cook history for a recipe (#183, R-07).
//!
//! These are personal entities (ADR-025 §6.3): every row carries the vault
//! owner, and every write here checks, inside its own transaction, that the
//! row belongs to the owner, what its tombstone state is, and that its recipe
//! is visible. A recipe that is deleted hides its dependents without touching
//! them (§6.6), so restoring the recipe brings back exactly what was live.

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::entity::{FieldValue, FieldWrite, validate, write_put};
use super::ids::{derive_eid, parse_uuid, uuid_text};
use super::jcs::Json;
use super::ops::Batch;
use super::recipe::is_visible;
use super::schema::EntityKind;
use super::{Vault, invalid, not_found};
use crate::StoreError;

/// The longest note body or cook-log note, in UTF-8 bytes. Even escaped as
/// JSON it stays far below one batch (`MAX_BATCH_BODY`).
pub const MAX_JOURNAL_TEXT_BYTES: usize = 32 * 1024;

/// A note on a recipe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteRow {
    pub id: Uuid,
    /// Exactly as typed.
    pub body: String,
    /// ADR-025 `time` text.
    pub created: String,
    pub updated: String,
}

/// One time the recipe was cooked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookLogRow {
    pub id: Uuid,
    pub started: String,
    pub finished: String,
    /// Steps the cook reached, when logged from cook mode.
    pub steps_done: Option<u32>,
    pub steps_total: Option<u32>,
    pub notes: Option<String>,
}

/// The owner's notes, rating, and cooks for one recipe.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecipeJournal {
    /// Newest first.
    pub notes: Vec<NoteRow>,
    pub rating: Option<u8>,
    /// Most recently finished first.
    pub cooks: Vec<CookLogRow>,
}

/// A cook to log. Times are ADR-025 `time` text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookLogInput {
    pub started: String,
    pub finished: String,
    pub steps_done: Option<u32>,
    pub steps_total: Option<u32>,
    pub notes: Option<String>,
}

/// What an edit does to an optional text field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextEdit {
    Keep,
    Set(String),
    Clear,
}

pub(crate) fn check_text(what: &str, text: &str) -> Result<(), StoreError> {
    if text.trim().is_empty() {
        return Err(invalid(format!("{what} is empty")));
    }
    if text.len() > MAX_JOURNAL_TEXT_BYTES {
        return Err(invalid(format!(
            "{what} is longer than {MAX_JOURNAL_TEXT_BYTES} bytes"
        )));
    }
    Ok(())
}

fn field(kind: EntityKind, name: &str, value: FieldValue) -> Result<FieldWrite, StoreError> {
    let spec = kind
        .field(name)
        .ok_or_else(|| invalid("unknown journal field"))?;
    validate(spec, &value)
}

fn deleted(value: bool) -> FieldWrite {
    FieldWrite {
        name: "deleted",
        json: Json::Bool(value),
        sql: SqlValue::Integer(i64::from(value)),
    }
}

/// A journal row's recipe and tombstone state, if it is the owner's.
fn owned(
    conn: &Connection,
    kind: EntityKind,
    id: Uuid,
    owner: Uuid,
) -> Result<Option<(Uuid, bool)>, StoreError> {
    let sql = format!(
        "SELECT recipe, deleted FROM {} WHERE id = ?1 AND owner = ?2",
        kind.table()
    );
    let row: Option<(String, bool)> = conn
        .query_row(&sql, params![uuid_text(id), uuid_text(owner)], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    Ok(row.and_then(|(recipe, deleted)| parse_uuid(&recipe).map(|r| (r, deleted))))
}

fn require_visible(conn: &Connection, recipe: Uuid) -> Result<(), StoreError> {
    if is_visible(conn, recipe)? {
        Ok(())
    } else {
        Err(not_found("recipe", recipe))
    }
}

/// The owner's live row of `kind` under a visible recipe; anything else is
/// "not found" (including another user's row and a deleted one).
fn live(batch: &Batch<'_>, kind: EntityKind, id: Uuid) -> Result<Uuid, StoreError> {
    match owned(&batch.tx, kind, id, batch.owner())? {
        Some((recipe, false)) => {
            require_visible(&batch.tx, recipe)?;
            Ok(recipe)
        }
        _ => Err(not_found(kind.as_str(), id)),
    }
}

fn time_of(seconds: i64) -> Option<String> {
    chrono::DateTime::from_timestamp(seconds, 0).map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// ADR-025 `time` text for Unix seconds, or an error when out of range.
pub fn time_text_of(seconds: i64) -> Result<String, StoreError> {
    let text = time_of(seconds).ok_or_else(|| invalid("the time is out of range"))?;
    // Four-digit years only (the `time` type).
    if text.len() != 20 {
        return Err(invalid("the time is out of range"));
    }
    Ok(text)
}

/// Write a new note `id` with `body`, exactly as given, on a visible recipe
/// into the caller's batch.
pub(crate) fn note_in(
    batch: &mut Batch<'_>,
    id: Uuid,
    recipe: Uuid,
    body: &str,
) -> Result<(), StoreError> {
    check_text("the note", body)?;
    require_visible(&batch.tx, recipe)?;
    let writes = vec![
        field(
            EntityKind::Note,
            "recipe",
            FieldValue::Text(uuid_text(recipe)),
        )?,
        field(EntityKind::Note, "body", FieldValue::Text(body.to_string()))?,
        deleted(false),
    ];
    write_put(batch, EntityKind::Note, id, writes, Vec::new(), true)
}

/// Rate a visible recipe (or clear its rating) in the caller's batch; see
/// [`Vault::set_rating`]. Returns `false`, writing nothing, when nothing
/// changes.
pub(crate) fn rate_in(
    batch: &mut Batch<'_>,
    recipe: Uuid,
    score: Option<u8>,
) -> Result<bool, StoreError> {
    require_visible(&batch.tx, recipe)?;
    let id = derive_eid(&["rating", &uuid_text(recipe), &uuid_text(batch.owner())]);
    let current: Option<(i64, bool)> = batch
        .tx
        .query_row(
            "SELECT score, deleted FROM ratings WHERE id = ?1",
            [uuid_text(id)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let score_field = |s: u8| field(EntityKind::Rating, "score", FieldValue::Int(i64::from(s)));
    let (writes, create) = match (current, score) {
        (None, None) | (Some((_, true)), None) => return Ok(false),
        (Some((old, false)), Some(s)) if old == i64::from(s) => return Ok(false),
        (None, Some(s)) => (
            vec![
                field(
                    EntityKind::Rating,
                    "recipe",
                    FieldValue::Text(uuid_text(recipe)),
                )?,
                score_field(s)?,
                deleted(false),
            ],
            true,
        ),
        (Some((_, false)), None) => (vec![deleted(true)], false),
        (Some((_, false)), Some(s)) => (vec![score_field(s)?], false),
        (Some((_, true)), Some(s)) => (vec![score_field(s)?, deleted(false)], false),
    };
    write_put(batch, EntityKind::Rating, id, writes, Vec::new(), create)?;
    Ok(true)
}

impl Vault {
    /// The owner's notes, rating, and cooks for a recipe; `None` when the
    /// recipe isn't visible (its history is hidden, not gone).
    pub fn recipe_journal(&self, recipe: Uuid) -> Result<Option<RecipeJournal>, StoreError> {
        let conn = self.conn();
        if !is_visible(conn, recipe)? {
            return Ok(None);
        }
        let Some(owner) = self.owner()? else {
            return Ok(Some(RecipeJournal::default()));
        };
        let (recipe, owner) = (uuid_text(recipe), uuid_text(owner));
        let notes = conn
            .prepare(
                "SELECT id, body, created_at, updated_at FROM notes \
                 WHERE recipe = ?1 AND owner = ?2 AND deleted = 0 \
                 ORDER BY created_at DESC, id DESC",
            )?
            .query_map(params![recipe, owner], |r| {
                let id: String = r.get(0)?;
                Ok(NoteRow {
                    id: parse_uuid(&id).unwrap_or_default(),
                    body: r.get(1)?,
                    created: r.get(2)?,
                    updated: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let rating: Option<i64> = conn
            .query_row(
                "SELECT score FROM ratings WHERE recipe = ?1 AND owner = ?2 AND deleted = 0",
                params![recipe, owner],
                |r| r.get(0),
            )
            .optional()?;
        let cooks = conn
            .prepare(
                "SELECT id, started, finished, steps_done, steps_total, notes FROM cook_logs \
                 WHERE recipe = ?1 AND owner = ?2 AND deleted = 0 \
                 ORDER BY finished DESC, id DESC",
            )?
            .query_map(params![recipe, owner], |r| {
                let id: String = r.get(0)?;
                let count = |v: Option<i64>| v.and_then(|n| u32::try_from(n).ok());
                Ok(CookLogRow {
                    id: parse_uuid(&id).unwrap_or_default(),
                    started: r.get(1)?,
                    finished: r.get(2)?,
                    steps_done: count(r.get(3)?),
                    steps_total: count(r.get(4)?),
                    notes: r.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(RecipeJournal {
            notes,
            rating: rating.and_then(|s| u8::try_from(s).ok()),
            cooks,
        }))
    }

    // ── Notes ──────────────────────────────────────────────────────

    /// Add a note to a visible recipe. The body is stored exactly as typed.
    pub fn add_note(&self, recipe: Uuid, body: &str) -> Result<Uuid, StoreError> {
        let mut batch = Batch::begin(self)?;
        let id = Uuid::now_v7();
        note_in(&mut batch, id, recipe, body)?;
        batch.commit()?;
        Ok(id)
    }

    /// Replace a note's body. Returns `false` when it is unchanged.
    pub fn edit_note(&self, id: Uuid, body: &str) -> Result<bool, StoreError> {
        check_text("the note", body)?;
        let mut batch = Batch::begin(self)?;
        live(&batch, EntityKind::Note, id)?;
        let current: String = batch.tx.query_row(
            "SELECT body FROM notes WHERE id = ?1",
            [uuid_text(id)],
            |r| r.get(0),
        )?;
        if current == body {
            return Ok(false);
        }
        let writes = vec![field(
            EntityKind::Note,
            "body",
            FieldValue::Text(body.to_string()),
        )?];
        write_put(&mut batch, EntityKind::Note, id, writes, Vec::new(), false)?;
        batch.commit()?;
        Ok(true)
    }

    /// Delete a note (a tombstone). Returns `false` when it already was.
    pub fn delete_note(&self, id: Uuid) -> Result<bool, StoreError> {
        self.set_journal_deleted(EntityKind::Note, id, true)
    }

    /// Bring back a deleted note (Undo). Returns `false` when it wasn't deleted.
    pub fn restore_note(&self, id: Uuid) -> Result<bool, StoreError> {
        self.set_journal_deleted(EntityKind::Note, id, false)
    }

    // ── Rating ─────────────────────────────────────────────────────

    /// Rate a visible recipe 1–5, or clear the rating with `None`. The owner
    /// has one rating slot per recipe (a derived ID), so rating again after
    /// clearing revives the same slot with the new score in one write.
    /// Returns `false` when nothing changed.
    pub fn set_rating(&self, recipe: Uuid, score: Option<u8>) -> Result<bool, StoreError> {
        let mut batch = Batch::begin(self)?;
        if !rate_in(&mut batch, recipe, score)? {
            return Ok(false);
        }
        batch.commit()?;
        Ok(true)
    }

    // ── Cook log ───────────────────────────────────────────────────

    /// Log a cook of a visible recipe under `id`, a UUIDv7 the caller chose
    /// once for this cook. Logging the same cook again (a retry) writes
    /// nothing and returns `false`, as long as that log is still the owner's,
    /// live, and under this visible recipe; otherwise it is refused.
    pub fn log_cook(
        &self,
        id: Uuid,
        recipe: Uuid,
        input: &CookLogInput,
    ) -> Result<bool, StoreError> {
        if id.get_version_num() != 7 || id.get_variant() != uuid::Variant::RFC4122 {
            return Err(invalid("a cook log ID must be a UUIDv7"));
        }
        let mut writes = vec![
            field(
                EntityKind::CookLog,
                "recipe",
                FieldValue::Text(uuid_text(recipe)),
            )?,
            field(
                EntityKind::CookLog,
                "started",
                FieldValue::Text(input.started.clone()),
            )?,
            field(
                EntityKind::CookLog,
                "finished",
                FieldValue::Text(input.finished.clone()),
            )?,
            deleted(false),
        ];
        if input.finished < input.started {
            return Err(invalid("a cook can't finish before it started"));
        }
        if let (Some(done), Some(total)) = (input.steps_done, input.steps_total)
            && done > total
        {
            return Err(invalid("more steps done than the recipe has"));
        }
        for (name, value) in [
            ("steps_done", input.steps_done),
            ("steps_total", input.steps_total),
        ] {
            if let Some(n) = value {
                writes.push(field(
                    EntityKind::CookLog,
                    name,
                    FieldValue::Int(i64::from(n)),
                )?);
            }
        }
        if let Some(notes) = input.notes.as_deref().filter(|n| !n.trim().is_empty()) {
            check_text("the cook note", notes)?;
            writes.push(field(
                EntityKind::CookLog,
                "notes",
                FieldValue::Text(notes.to_string()),
            )?);
        }

        let mut batch = Batch::begin(self)?;
        let existing: Option<(String, String, bool)> = batch
            .tx
            .query_row(
                "SELECT owner, recipe, deleted FROM cook_logs WHERE id = ?1",
                [uuid_text(id)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((owner, logged, deleted)) = existing {
            let same = owner == uuid_text(batch.owner()) && logged == uuid_text(recipe);
            if same && !deleted && is_visible(&batch.tx, recipe)? {
                return Ok(false);
            }
            return Err(invalid("this cook log is not available"));
        }
        require_visible(&batch.tx, recipe)?;
        write_put(
            &mut batch,
            EntityKind::CookLog,
            id,
            writes,
            Vec::new(),
            true,
        )?;
        batch.commit()?;
        Ok(true)
    }

    /// Change when a cook finished and its note. Returns `false` when nothing
    /// changed.
    pub fn edit_cook_log(
        &self,
        id: Uuid,
        finished: Option<&str>,
        notes: &TextEdit,
    ) -> Result<bool, StoreError> {
        if let TextEdit::Set(text) = notes {
            check_text("the cook note", text)?;
        }
        let mut batch = Batch::begin(self)?;
        live(&batch, EntityKind::CookLog, id)?;
        let (started, old_finished, old_notes): (String, String, Option<String>) =
            batch.tx.query_row(
                "SELECT started, finished, notes FROM cook_logs WHERE id = ?1",
                [uuid_text(id)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
        let mut writes = Vec::new();
        let mut unset = Vec::new();
        if let Some(finished) = finished
            && finished != old_finished
        {
            let write = field(
                EntityKind::CookLog,
                "finished",
                FieldValue::Text(finished.into()),
            )?;
            if finished < started.as_str() {
                return Err(invalid("a cook can't finish before it started"));
            }
            writes.push(write);
        }
        match notes {
            TextEdit::Keep => {}
            TextEdit::Set(text) if old_notes.as_deref() == Some(text.as_str()) => {}
            TextEdit::Set(text) => {
                writes.push(field(
                    EntityKind::CookLog,
                    "notes",
                    FieldValue::Text(text.clone()),
                )?);
            }
            TextEdit::Clear if old_notes.is_none() => {}
            TextEdit::Clear => unset.push("notes"),
        }
        if writes.is_empty() && unset.is_empty() {
            return Ok(false);
        }
        write_put(&mut batch, EntityKind::CookLog, id, writes, unset, false)?;
        batch.commit()?;
        Ok(true)
    }

    /// Delete a cook log (a tombstone). Returns `false` when it already was.
    pub fn delete_cook_log(&self, id: Uuid) -> Result<bool, StoreError> {
        self.set_journal_deleted(EntityKind::CookLog, id, true)
    }

    /// Bring back a deleted cook log (Undo).
    pub fn restore_cook_log(&self, id: Uuid) -> Result<bool, StoreError> {
        self.set_journal_deleted(EntityKind::CookLog, id, false)
    }

    fn set_journal_deleted(
        &self,
        kind: EntityKind,
        id: Uuid,
        value: bool,
    ) -> Result<bool, StoreError> {
        let mut batch = Batch::begin(self)?;
        let Some((recipe, current)) = owned(&batch.tx, kind, id, batch.owner())? else {
            return Err(not_found(kind.as_str(), id));
        };
        // Hidden with its recipe: neither deleted nor restored from here.
        require_visible(&batch.tx, recipe)?;
        if current == value {
            return Ok(false);
        }
        write_put(
            &mut batch,
            kind,
            id,
            vec![deleted(value)],
            Vec::new(),
            false,
        )?;
        batch.commit()?;
        Ok(true)
    }
}
