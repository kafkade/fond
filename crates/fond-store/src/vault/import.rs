//! Whole-recipe imports and the review queue (spec 007, research R5–R7).
//!
//! An import writes the recipe, its source, photos, rating, and note as one
//! change, or nothing. A recipe that needs the owner's review waits as a
//! **draft**: a device-local row in `import_drafts` (with its photos in
//! `import_draft_photos`) that is never an op, never in snapshots, exports, or
//! sync, and never makes a library populated. Saving a draft imports it and
//! removes the draft in the same transaction.

use std::collections::HashSet;

use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use super::ids::{SourceKey, SourceNamespace, parse_uuid, uuid_text};
use super::jcs::Json;
use super::journal::{check_text, note_in, rate_in};
use super::ops::Batch;
use super::projection;
use super::recipe::{
    ImportStep, MAX_IMPORT_TEXT_JSON_LEN, check_import_photos, import_photos_in, imported_recipe,
    is_visible, validate_slug, visible_with_slug,
};
use super::{Vault, invalid, time_text};
use crate::StoreError;

/// One recipe a preview asks about ([`Vault::classify_imports`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportProbe {
    pub source: SourceKey,
    /// The slug the import would use.
    pub slug: String,
    /// Length of the recipe text as a JSON string.
    pub text_json_len: u64,
}

/// Where an import would land.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportStatus {
    /// Not imported before, not waiting, and its slug is free.
    New,
    /// Imported before (on any device once synced). `visible` is false when
    /// that recipe has since been deleted; importing again won't bring it back.
    Imported { recipe: Uuid, visible: bool },
    /// A visible recipe uses the slug (`Some`), or an earlier `New` probe in
    /// the same call claimed it (`None`).
    SameName { recipe: Option<Uuid> },
    /// A draft for this source waits in the review queue.
    WaitingForReview { draft: Uuid },
    /// The text is longer than one change can carry
    /// ([`MAX_IMPORT_TEXT_JSON_LEN`]).
    TooLong,
}

/// One recipe to import, or to queue for review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewImport<'a> {
    pub source: SourceKey,
    /// Shown in the review queue; not written into the recipe.
    pub title: &'a str,
    pub slug: &'a str,
    /// Cooklang, stored byte for byte as the first revision.
    pub text: &'a str,
    /// Main photo first; at most [`MAX_IMPORT_PHOTOS`](super::MAX_IMPORT_PHOTOS).
    pub photos: Vec<&'a [u8]>,
    /// 1–5.
    pub rating: Option<u8>,
    /// Stored exactly as given.
    pub note: Option<&'a str>,
    /// The source name the owner entered (capture).
    pub label: Option<&'a str>,
}

/// Result of [`Vault::import_with_extras`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportWrite {
    /// The recipe, its source, `photos` photos, and the rating and note given
    /// were written as one change.
    Created { recipe: Uuid, photos: usize },
    /// The source was imported before; nothing was written.
    Existing { recipe: Uuid },
    /// A visible recipe uses the slug and a copy wasn't allowed; nothing was
    /// written.
    SameName { recipe: Uuid },
}

/// Result of [`Vault::add_import_draft`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftWrite {
    /// The draft was queued.
    Added { draft: Uuid },
    /// The source was imported before; nothing was queued.
    Existing { recipe: Uuid },
    /// A draft for this source is already queued; nothing changed.
    AlreadyWaiting { draft: Uuid },
}

/// A queued draft, for the review list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftSummary {
    pub id: Uuid,
    pub title: String,
    pub namespace: SourceNamespace,
    pub warning_count: usize,
    pub photo_count: usize,
    /// ADR-025 `time` text.
    pub created_at: String,
}

/// Everything in a queued draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub id: Uuid,
    pub source: SourceKey,
    pub title: String,
    pub slug: String,
    pub allow_same_name: bool,
    pub text: String,
    pub warnings: Vec<String>,
    pub rating: Option<u8>,
    pub note: Option<String>,
    pub label: Option<String>,
    /// Main photo first.
    pub photos: Vec<Vec<u8>>,
    /// ADR-025 `time` text.
    pub created_at: String,
}

/// Result of [`Vault::save_import_draft`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftSave {
    /// The recipe was imported and the draft removed, in one transaction.
    Saved { recipe: Uuid },
    /// The source was imported meanwhile (on any device): the draft was
    /// removed and nothing else written.
    Existing { recipe: Uuid },
    /// A visible recipe uses the draft's slug and it doesn't allow a copy;
    /// nothing was written and the draft stays.
    SameName { recipe: Uuid },
    /// No such draft.
    Missing,
}

/// Refuse text too long for one change.
fn check_text_len(text: &str) -> Result<(), StoreError> {
    if Json::str(text).to_canonical().len() > MAX_IMPORT_TEXT_JSON_LEN {
        return Err(StoreError::TooLarge {
            what: "this recipe's text".into(),
            limit: MAX_IMPORT_TEXT_JSON_LEN as u64,
        });
    }
    Ok(())
}

fn check_rating(rating: Option<u8>) -> Result<(), StoreError> {
    match rating {
        Some(score) if !(1..=5).contains(&score) => Err(invalid("a rating must be 1–5")),
        _ => Ok(()),
    }
}

/// Every check an import makes before it writes, so a queued draft can be
/// saved later.
fn check_import(import: &NewImport<'_>) -> Result<(), StoreError> {
    validate_slug(import.slug)?;
    check_text_len(import.text)?;
    check_import_photos(&import.photos)?;
    check_rating(import.rating)?;
    if let Some(note) = import.note {
        check_text("the note", note)?;
    }
    Ok(())
}

fn waiting_draft(
    conn: &rusqlite::Connection,
    source: &SourceKey,
) -> Result<Option<Uuid>, StoreError> {
    let id: Option<String> = conn
        .query_row(
            "SELECT id FROM import_drafts WHERE namespace = ?1 AND key = ?2",
            params![source.namespace().as_str(), source.key()],
            |r| r.get(0),
        )
        .optional()?;
    Ok(id.as_deref().and_then(parse_uuid))
}

fn corrupt_draft() -> StoreError {
    StoreError::Database {
        message: "a stored import draft is not valid".into(),
    }
}

/// Write an import into `batch`: recipe, source, photos, rating, and note,
/// then the projection. Nothing is written unless it returns `Created`.
fn write_import(
    batch: &mut Batch<'_>,
    import: &NewImport<'_>,
    allow_same_name: bool,
) -> Result<ImportWrite, StoreError> {
    let recipe = match import_photos_in(
        batch,
        &import.source,
        import.text,
        import.slug,
        import.label,
        &import.photos,
        allow_same_name,
    )? {
        ImportStep::Created { recipe } => recipe,
        ImportStep::Existing { recipe } => return Ok(ImportWrite::Existing { recipe }),
        ImportStep::SameName { recipe } => return Ok(ImportWrite::SameName { recipe }),
    };
    if let Some(score) = import.rating {
        rate_in(batch, recipe, Some(score))?;
    }
    if let Some(body) = import.note {
        let id = import.source.note_source_id(batch.owner());
        note_in(batch, id, recipe, body)?;
    }
    projection::reproject(&batch.tx, recipe)?;
    Ok(ImportWrite::Created {
        recipe,
        photos: import.photos.len(),
    })
}

impl Vault {
    /// Classify each probe, in order, for a preview. Checks run in this order:
    /// imported before, too long, waiting for review, same name as a visible
    /// recipe, same name as an earlier `New` probe in this call, new. Only a
    /// `New` probe claims its slug.
    pub fn classify_imports(
        &self,
        probes: &[ImportProbe],
    ) -> Result<Vec<ImportStatus>, StoreError> {
        let conn = self.conn();
        let mut claimed: HashSet<&str> = HashSet::new();
        let mut out = Vec::with_capacity(probes.len());
        for probe in probes {
            let status = if let Some(recipe) = imported_recipe(conn, &probe.source)? {
                ImportStatus::Imported {
                    recipe,
                    visible: is_visible(conn, recipe)?,
                }
            } else if probe.text_json_len > MAX_IMPORT_TEXT_JSON_LEN as u64 {
                ImportStatus::TooLong
            } else if let Some(draft) = waiting_draft(conn, &probe.source)? {
                ImportStatus::WaitingForReview { draft }
            } else if let Some(recipe) = visible_with_slug(conn, &probe.slug)? {
                ImportStatus::SameName {
                    recipe: Some(recipe),
                }
            } else if !claimed.insert(probe.slug.as_str()) {
                ImportStatus::SameName { recipe: None }
            } else {
                ImportStatus::New
            };
            out.push(status);
        }
        Ok(out)
    }

    /// Import a recipe with its source, photos, rating, and note as one
    /// change: all of it, or nothing. An earlier import of the source writes
    /// nothing (`Existing`); so does a slug a visible recipe uses, unless
    /// `allow_same_name`. The note's ID is derived from the source and the
    /// owner, so two devices importing it offline converge on one note.
    pub fn import_with_extras(
        &self,
        import: &NewImport<'_>,
        allow_same_name: bool,
    ) -> Result<ImportWrite, StoreError> {
        check_import(import)?;
        let mut batch = Batch::begin(self)?;
        let written = write_import(&mut batch, import, allow_same_name)?;
        if matches!(written, ImportWrite::Created { .. }) {
            batch.commit()?;
        }
        Ok(written)
    }

    /// Queue an import for the owner's review, keeping `allow_same_name` for
    /// its save. Checked against the same limits as an import, so it can be
    /// saved later. Device-local: writes no op.
    pub fn add_import_draft(
        &self,
        import: &NewImport<'_>,
        warnings: &[String],
        allow_same_name: bool,
    ) -> Result<DraftWrite, StoreError> {
        check_import(import)?;
        let warnings = serde_json::to_string(warnings).map_err(|_| invalid("warnings"))?;
        let tx = self.conn().unchecked_transaction()?;
        if let Some(recipe) = imported_recipe(&tx, &import.source)? {
            return Ok(DraftWrite::Existing { recipe });
        }
        if let Some(draft) = waiting_draft(&tx, &import.source)? {
            return Ok(DraftWrite::AlreadyWaiting { draft });
        }
        let id = Uuid::now_v7();
        tx.execute(
            "INSERT INTO import_drafts (id, namespace, key, title, slug, allow_same_name, text, \
             warnings, rating, note, label, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                uuid_text(id),
                import.source.namespace().as_str(),
                import.source.key(),
                import.title,
                import.slug,
                allow_same_name,
                import.text,
                warnings,
                import.rating,
                import.note,
                import.label,
                time_text(self.now_ms()),
            ],
        )?;
        for (pos, bytes) in import.photos.iter().enumerate() {
            tx.execute(
                "INSERT INTO import_draft_photos (draft, pos, bytes) VALUES (?1, ?2, ?3)",
                params![uuid_text(id), pos as i64, bytes],
            )?;
        }
        tx.commit()?;
        Ok(DraftWrite::Added { draft: id })
    }

    /// The review queue, oldest first.
    pub fn import_drafts(&self) -> Result<Vec<DraftSummary>, StoreError> {
        let rows = self
            .conn()
            .prepare(
                "SELECT d.id, d.title, d.namespace, json_array_length(d.warnings), \
                 (SELECT count(*) FROM import_draft_photos p WHERE p.draft = d.id), d.created_at \
                 FROM import_drafts d ORDER BY d.created_at, d.id",
            )?
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(id, title, namespace, warnings, photos, created_at)| {
                Ok(DraftSummary {
                    id: parse_uuid(&id).ok_or_else(corrupt_draft)?,
                    title,
                    namespace: SourceNamespace::parse(&namespace).ok_or_else(corrupt_draft)?,
                    warning_count: usize::try_from(warnings).unwrap_or(0),
                    photo_count: usize::try_from(photos).unwrap_or(0),
                    created_at,
                })
            })
            .collect()
    }

    /// Everything in one draft, photos included.
    pub fn import_draft(&self, id: Uuid) -> Result<Option<Draft>, StoreError> {
        let conn = self.conn();
        let row = conn
            .query_row(
                "SELECT namespace, key, title, slug, allow_same_name, text, warnings, rating, \
                 note, label, created_at FROM import_drafts WHERE id = ?1",
                [uuid_text(id)],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, bool>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, Option<i64>>(7)?,
                        r.get::<_, Option<String>>(8)?,
                        r.get::<_, Option<String>>(9)?,
                        r.get::<_, String>(10)?,
                    ))
                },
            )
            .optional()?;
        let Some((namespace, key, title, slug, allow, text, warnings, rating, note, label, at)) =
            row
        else {
            return Ok(None);
        };
        let source = SourceKey::from_stored(&namespace, key).ok_or_else(corrupt_draft)?;
        let warnings: Vec<String> = serde_json::from_str(&warnings).map_err(|_| corrupt_draft())?;
        let rating = rating
            .map(|r| u8::try_from(r).map_err(|_| corrupt_draft()))
            .transpose()?;
        let photos = conn
            .prepare("SELECT bytes FROM import_draft_photos WHERE draft = ?1 ORDER BY pos")?
            .query_map([uuid_text(id)], |r| r.get::<_, Vec<u8>>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(Draft {
            id,
            source,
            title,
            slug,
            allow_same_name: allow,
            text,
            warnings,
            rating,
            note,
            label,
            photos,
            created_at: at,
        }))
    }

    /// Save a draft with `text` (the owner may have edited it) as the
    /// recipe's first revision, with the draft's slug, photos, rating, note,
    /// and label, and its stored `allow_same_name`. The import and the draft's
    /// removal are one transaction. A source imported meanwhile removes the
    /// draft and writes nothing else; a taken slug keeps it.
    pub fn save_import_draft(&self, id: Uuid, text: &str) -> Result<DraftSave, StoreError> {
        let Some(draft) = self.import_draft(id)? else {
            return Ok(DraftSave::Missing);
        };
        if let Some(recipe) = imported_recipe(self.conn(), &draft.source)? {
            self.remove_draft(id)?;
            return Ok(DraftSave::Existing { recipe });
        }
        let import = NewImport {
            source: draft.source.clone(),
            title: &draft.title,
            slug: &draft.slug,
            text,
            photos: draft.photos.iter().map(Vec::as_slice).collect(),
            rating: draft.rating,
            note: draft.note.as_deref(),
            label: draft.label.as_deref(),
        };
        check_import(&import)?;
        let mut batch = Batch::begin(self)?;
        match write_import(&mut batch, &import, draft.allow_same_name)? {
            ImportWrite::Created { recipe, .. } => {
                batch
                    .tx
                    .execute("DELETE FROM import_drafts WHERE id = ?1", [uuid_text(id)])?;
                batch.commit()?;
                Ok(DraftSave::Saved { recipe })
            }
            ImportWrite::SameName { recipe } => Ok(DraftSave::SameName { recipe }),
            ImportWrite::Existing { recipe } => {
                drop(batch);
                self.remove_draft(id)?;
                Ok(DraftSave::Existing { recipe })
            }
        }
    }

    fn remove_draft(&self, id: Uuid) -> Result<usize, StoreError> {
        Ok(self
            .conn()
            .execute("DELETE FROM import_drafts WHERE id = ?1", [uuid_text(id)])?)
    }

    /// Remove drafts and their photos; returns how many were removed.
    pub fn discard_import_drafts(&self, ids: &[Uuid]) -> Result<usize, StoreError> {
        let tx = self.conn().unchecked_transaction()?;
        let mut removed = 0;
        for id in ids {
            removed += tx.execute("DELETE FROM import_drafts WHERE id = ?1", [uuid_text(*id)])?;
        }
        tx.commit()?;
        Ok(removed)
    }

    /// How many drafts wait for review.
    pub fn import_draft_count(&self) -> Result<u32, StoreError> {
        let n: i64 = self
            .conn()
            .query_row("SELECT count(*) FROM import_drafts", [], |r| r.get(0))?;
        Ok(u32::try_from(n).unwrap_or(u32::MAX))
    }
}

#[cfg(test)]
mod tests;
