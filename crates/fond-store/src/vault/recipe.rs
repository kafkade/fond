//! Recipes: durable IDs, exact Cooklang bytes, revisions, heads, and deletes
//! (ADR-024 D-05; ADR-025 §6.3, §6.6).
//!
//! A recipe's text lives only in revisions. Every save adds a revision whose
//! parents are the revisions it replaces, so concurrent or stale edits become
//! extra heads instead of overwriting each other. A delete covers the heads it
//! saw; the recipe is visible while some head is uncovered. The ID never
//! appears in the Cooklang text.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::entity::{FieldWrite, write_put};
use super::hlc::Hlc;
use super::ids::{SourceKey, parse_uuid, uuid_text};
use super::jcs::Json;
use super::ops::Batch;
use super::projection;
use super::schema::EntityKind;
use super::{Vault, invalid, not_found};
use crate::StoreError;
use rusqlite::types::Value as SqlValue;

/// Longest slug accepted.
const MAX_SLUG_LEN: usize = 200;

/// A recipe's current state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeView {
    pub id: Uuid,
    /// The authored slug (the display slug can carry a `-2` suffix; see the
    /// projection).
    pub slug: String,
    /// Some head is not covered by a delete.
    pub visible: bool,
    /// More than one uncovered head with different text.
    pub in_conflict: bool,
    /// The revision shown: the highest-ordered uncovered head, or, for a
    /// deleted recipe, the highest-ordered covered head.
    pub displayed_rev: Uuid,
    /// The displayed revision's exact text.
    pub text: String,
    /// Uncovered heads, highest order first.
    pub heads: Vec<Uuid>,
    /// Heads covered by a delete, highest order first.
    pub covered_heads: Vec<Uuid>,
}

/// A visible recipe ready to show: its state and its parsed displayed text.
#[derive(Debug, Clone)]
pub struct RecipeDocument {
    pub view: RecipeView,
    /// `None` when the displayed text does not parse; show it raw instead.
    pub recipe: Option<fond_domain::Recipe>,
}

/// Result of [`Vault::save_recipe_text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    /// The text equals the base revision's bytes; nothing was written.
    NoChange,
    /// A new revision was written. `in_conflict` is true when another head
    /// remains (the base was stale).
    Saved { rev: Uuid, in_conflict: bool },
}

/// Result of [`Vault::import_recipe`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportOutcome {
    /// A new recipe and its source row were written.
    Created { recipe: Uuid, source: Uuid },
    /// This source was imported before (on any device once synced). Nothing
    /// was written; the existing recipe may have been edited or deleted.
    Existing { recipe: Uuid, source: Uuid },
}

/// Where an import of a `.cook` file would land ([`Vault::classify_cook_import`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CookImportStatus {
    /// Not imported before, and no visible recipe uses its slug.
    New,
    /// These exact bytes were imported before. `visible` is false when that
    /// recipe has since been deleted (importing again won't bring it back).
    Imported { recipe: Uuid, visible: bool },
    /// Not imported before, but a visible recipe already uses its slug.
    SameName { recipe: Uuid },
}

/// Result of [`Vault::import_cook_with_photos`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CookImportOutcome {
    /// The recipe, its source, and `photos` photos were written.
    Created { recipe: Uuid, photos: usize },
    /// These bytes were imported before; nothing was written.
    Existing { recipe: Uuid },
    /// A visible recipe uses this slug and a second copy wasn't allowed;
    /// nothing was written.
    SameName { recipe: Uuid },
}

/// Most photos one `.cook` import attaches.
pub const MAX_IMPORT_PHOTOS: usize = 8;
/// Most photo bytes one `.cook` import attaches, so the change stays quick.
pub const MAX_IMPORT_PHOTO_BYTES: usize = 24 * 1024 * 1024;
/// Longest recipe text (as a JSON string) an import can carry: the batch
/// body limit less its own reserve and room for the recipe's other ops and
/// photo references. Longer text is refused before anything is written.
pub const MAX_IMPORT_TEXT_JSON_LEN: usize =
    super::ops::MAX_BATCH_BODY - super::ops::BATCH_OVERHEAD_RESERVE - 16 * 1024;

/// An import provenance row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceInfo {
    pub id: Uuid,
    pub recipe: Uuid,
    pub namespace: String,
    pub key: String,
    pub imported: String,
    pub label: Option<String>,
    pub deleted: bool,
}

#[derive(Debug, Clone)]
struct Rev {
    order: (u64, u16, String),
    parents: Vec<String>,
}

/// The revision graph of one recipe.
pub(crate) struct Graph {
    revs: HashMap<String, Rev>,
    named_covers: Vec<String>,
}

/// What the §6.6 rules say about a graph.
pub(crate) struct GraphState {
    /// Uncovered heads, highest order first.
    pub uncovered: Vec<String>,
    /// Covered heads, highest order first.
    pub covered: Vec<String>,
}

impl GraphState {
    pub fn visible(&self) -> bool {
        !self.uncovered.is_empty()
    }

    /// The displayed revision.
    pub fn displayed(&self) -> Option<&str> {
        self.uncovered
            .first()
            .or_else(|| self.covered.first())
            .map(String::as_str)
    }
}

impl Graph {
    pub fn load(conn: &Connection, recipe: Uuid) -> Result<Self, StoreError> {
        let id = uuid_text(recipe);
        let mut revs: HashMap<String, Rev> = conn
            .prepare("SELECT id, hlc_w, hlc_c FROM recipe_revisions WHERE recipe = ?1")?
            .query_map([&id], |r| {
                let rid: String = r.get(0)?;
                let w = u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0);
                let c = u16::try_from(r.get::<_, i64>(2)?).unwrap_or(0);
                Ok((
                    rid.clone(),
                    Rev {
                        order: (w, c, rid),
                        parents: Vec::new(),
                    },
                ))
            })?
            .collect::<Result<_, _>>()?;
        let edges: Vec<(String, String)> = conn
            .prepare(
                "SELECT p.rev, p.parent FROM recipe_revision_parents p \
                 JOIN recipe_revisions r ON r.id = p.rev WHERE r.recipe = ?1",
            )?
            .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (rev, parent) in edges {
            if let Some(r) = revs.get_mut(&rev) {
                r.parents.push(parent);
            }
        }
        let named_covers: Vec<String> = conn
            .prepare(
                "SELECT c.rev FROM recipe_delete_covers c \
                 JOIN recipe_deletes d ON d.id = c.del WHERE d.recipe = ?1",
            )?
            .query_map([&id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(Self { revs, named_covers })
    }

    pub fn contains(&self, rev: &str) -> bool {
        self.revs.contains_key(rev)
    }

    /// §6.6: a head is a revision no other revision names as a parent; a
    /// revision is covered if a delete names it or a revision it is an
    /// ancestor of.
    pub fn state(&self) -> GraphState {
        let parents: HashSet<&str> = self
            .revs
            .values()
            .flat_map(|r| r.parents.iter().map(String::as_str))
            .collect();
        let mut covered: HashSet<&str> = HashSet::new();
        let mut stack: Vec<&str> = self.named_covers.iter().map(String::as_str).collect();
        while let Some(rev) = stack.pop() {
            if covered.insert(rev)
                && let Some(r) = self.revs.get(rev)
            {
                stack.extend(r.parents.iter().map(String::as_str));
            }
        }
        let mut heads: Vec<&Rev> = self
            .revs
            .iter()
            .filter(|(id, _)| !parents.contains(id.as_str()))
            .map(|(_, r)| r)
            .collect();
        heads.sort_by(|a, b| b.order.cmp(&a.order));
        let (cov, unc): (Vec<&Rev>, Vec<&Rev>) = heads
            .into_iter()
            .partition(|r| covered.contains(r.order.2.as_str()));
        GraphState {
            uncovered: unc.into_iter().map(|r| r.order.2.clone()).collect(),
            covered: cov.into_iter().map(|r| r.order.2.clone()).collect(),
        }
    }
}

pub(crate) fn revision_text(conn: &Connection, rev: &str) -> Result<Option<String>, StoreError> {
    let bytes: Option<Vec<u8>> = conn
        .query_row(
            "SELECT text FROM recipe_revisions WHERE id = ?1",
            [rev],
            |r| r.get(0),
        )
        .optional()?;
    bytes
        .map(|b| {
            String::from_utf8(b).map_err(|_| StoreError::Database {
                message: "a stored revision is not valid UTF-8".into(),
            })
        })
        .transpose()
}

/// Distinct texts among the uncovered heads (byte-identical heads count once).
pub(crate) fn in_conflict(conn: &Connection, state: &GraphState) -> Result<bool, StoreError> {
    if state.uncovered.len() < 2 {
        return Ok(false);
    }
    let mut seen = HashSet::new();
    for rev in &state.uncovered {
        let bytes: Vec<u8> = conn.query_row(
            "SELECT text FROM recipe_revisions WHERE id = ?1",
            [rev],
            |r| r.get(0),
        )?;
        seen.insert(blake3::hash(&bytes));
    }
    Ok(seen.len() > 1)
}

pub(crate) fn recipe_exists(conn: &Connection, id: Uuid) -> Result<bool, StoreError> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM recipes WHERE id = ?1)",
        [uuid_text(id)],
        |r| r.get(0),
    )?)
}

pub(crate) fn is_visible(conn: &Connection, id: Uuid) -> Result<bool, StoreError> {
    if !recipe_exists(conn, id)? {
        return Ok(false);
    }
    Ok(Graph::load(conn, id)?.state().visible())
}

pub(crate) fn validate_slug(slug: &str) -> Result<(), StoreError> {
    let ok = !slug.is_empty()
        && slug.len() <= MAX_SLUG_LEN
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(invalid(format!(
            "a slug must be 1–{MAX_SLUG_LEN} characters of a–z, 0–9, and '-'"
        )))
    }
}

/// Slug from the recipe's title, else `recipe`.
pub(crate) fn default_slug(text: &str) -> String {
    let title = fond_domain::parse_cook(text, "recipe")
        .map(|r| r.title)
        .unwrap_or_default();
    let slug: String = fond_domain::slugify(&title)
        .chars()
        .take(MAX_SLUG_LEN)
        .collect();
    let slug = slug.trim_end_matches('-').to_string();
    if slug.is_empty() {
        "recipe".to_string()
    } else {
        slug
    }
}

pub(crate) fn parse_rev(rev: Uuid) -> String {
    uuid_text(rev)
}

/// Insert a revision row and its parent edges.
pub(crate) fn insert_rev(
    batch: &Batch<'_>,
    recipe: Uuid,
    rev: Uuid,
    hlc: Hlc,
    parents: &[Uuid],
    text: &str,
) -> Result<(), StoreError> {
    batch.tx.execute(
        "INSERT INTO recipe_revisions (id, recipe, text, hlc_w, hlc_c, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            uuid_text(rev),
            uuid_text(recipe),
            text.as_bytes(),
            hlc.w as i64,
            i64::from(hlc.c),
            batch.now_text()
        ],
    )?;
    for parent in parents {
        batch.tx.execute(
            "INSERT OR IGNORE INTO recipe_revision_parents (rev, parent) VALUES (?1, ?2)",
            params![uuid_text(rev), uuid_text(*parent)],
        )?;
    }
    batch.tx.execute(
        "UPDATE recipes SET updated_at = ?1 WHERE id = ?2",
        params![batch.now_text(), uuid_text(recipe)],
    )?;
    Ok(())
}

/// Write the creating `put {slug}` and first revision of a new recipe.
pub(crate) fn create_in(
    batch: &mut Batch<'_>,
    id: Uuid,
    slug: &str,
    text: &str,
) -> Result<Uuid, StoreError> {
    let now = batch.now_text();
    write_slug_op(batch, id, slug)?;
    batch.tx.execute(
        "INSERT INTO recipes (id, slug, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
        params![uuid_text(id), slug, now],
    )?;
    let (rev, hlc) = batch.rev(id, &[], text)?;
    insert_rev(batch, id, rev, hlc, &[], text)?;
    Ok(rev)
}

fn write_slug_op(batch: &mut Batch<'_>, id: Uuid, slug: &str) -> Result<(), StoreError> {
    batch.put(
        EntityKind::Recipe,
        id,
        [("slug".to_string(), Json::str(slug))].into(),
        Vec::new(),
    )?;
    Ok(())
}

/// Write a new imported recipe and its source row into `batch`; returns the
/// recipe's ID.
fn import_in(
    batch: &mut Batch<'_>,
    source: &SourceKey,
    text: &str,
    slug: &str,
    label: Option<&str>,
) -> Result<Uuid, StoreError> {
    let recipe = source.recipe_id();
    let source_id = source.source_id();
    create_in(batch, recipe, slug, text)?;
    let mut fields = vec![
        FieldWrite {
            name: "recipe",
            json: Json::str(uuid_text(recipe)),
            sql: SqlValue::Text(uuid_text(recipe)),
        },
        FieldWrite {
            name: "namespace",
            json: Json::str(source.namespace().as_str()),
            sql: SqlValue::Text(source.namespace().as_str().into()),
        },
        FieldWrite {
            name: "key",
            json: Json::str(source.key()),
            sql: SqlValue::Text(source.key().into()),
        },
        FieldWrite {
            name: "imported",
            json: Json::str(batch.now_text()),
            sql: SqlValue::Text(batch.now_text()),
        },
        FieldWrite {
            name: "deleted",
            json: Json::Bool(false),
            sql: SqlValue::Integer(0),
        },
    ];
    if let Some(label) = label {
        fields.push(FieldWrite {
            name: "label",
            json: Json::str(label),
            sql: SqlValue::Text(label.into()),
        });
    }
    write_put(
        batch,
        EntityKind::Source,
        source_id,
        fields,
        Vec::new(),
        true,
    )?;
    Ok(recipe)
}

/// What the shared import writer did ([`import_photos_in`]).
pub(crate) enum ImportStep {
    /// The recipe, its source, and its photos are in the batch.
    Created { recipe: Uuid },
    /// The source was imported before; the batch is untouched.
    Existing { recipe: Uuid },
    /// A visible recipe uses the slug and a copy wasn't allowed; the batch is
    /// untouched.
    SameName { recipe: Uuid },
}

/// Refuse photos over an import's limits before anything is written.
pub(crate) fn check_import_photos(photos: &[&[u8]]) -> Result<(), StoreError> {
    if photos.len() > MAX_IMPORT_PHOTOS {
        return Err(invalid(format!(
            "an import can attach at most {MAX_IMPORT_PHOTOS} photos"
        )));
    }
    let total: usize = photos.iter().map(|p| p.len()).sum();
    if total > MAX_IMPORT_PHOTO_BYTES {
        return Err(StoreError::TooLarge {
            what: "these photos".into(),
            limit: MAX_IMPORT_PHOTO_BYTES as u64,
        });
    }
    for photo in photos {
        super::photo::check_photo_size(photo)?;
    }
    Ok(())
}

/// The recipe of an earlier import of `source`, if any (on any device once
/// synced): its source row, or a recipe with the derived ID.
pub(crate) fn imported_recipe(
    conn: &Connection,
    source: &SourceKey,
) -> Result<Option<Uuid>, StoreError> {
    let recipe = source.recipe_id();
    let found: Option<String> = conn
        .query_row(
            "SELECT recipe FROM sources WHERE id = ?1",
            [uuid_text(source.source_id())],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(existing) = found {
        return Ok(Some(parse_uuid(&existing).unwrap_or(recipe)));
    }
    Ok(recipe_exists(conn, recipe)?.then_some(recipe))
}

/// The shared import writer: unless `source` was imported before or (without
/// `allow_same_name`) a visible recipe uses `slug`, write the recipe, its
/// source, and `photos` (validated with [`check_import_photos`] first) into
/// `batch`. The caller adds anything else, reprojects, and commits.
pub(crate) fn import_photos_in(
    batch: &mut Batch<'_>,
    source: &SourceKey,
    text: &str,
    slug: &str,
    label: Option<&str>,
    photos: &[&[u8]],
    allow_same_name: bool,
) -> Result<ImportStep, StoreError> {
    validate_slug(slug)?;
    check_import_photos(photos)?;
    if let Some(recipe) = imported_recipe(&batch.tx, source)? {
        return Ok(ImportStep::Existing { recipe });
    }
    if !allow_same_name && let Some(recipe) = visible_with_slug(&batch.tx, slug)? {
        return Ok(ImportStep::SameName { recipe });
    }
    let recipe = import_in(batch, source, text, slug, label)?;
    for (pos, bytes) in photos.iter().enumerate() {
        super::photo::attach_in(batch, recipe, bytes, pos as i64)?;
    }
    Ok(ImportStep::Created { recipe })
}

/// A visible recipe whose authored slug is `slug` (oldest first).
pub(crate) fn visible_with_slug(conn: &Connection, slug: &str) -> Result<Option<Uuid>, StoreError> {
    let ids: Vec<String> = conn
        .prepare("SELECT id FROM recipes WHERE slug = ?1 ORDER BY id")?
        .query_map([slug], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for id in ids {
        if let Some(id) = parse_uuid(&id)
            && is_visible(conn, id)?
        {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

impl Vault {
    /// Create a recipe from Cooklang text, stored byte for byte. `slug`
    /// defaults to the title's slug. Returns the new recipe's UUIDv7.
    pub fn create_recipe(&self, text: &str, slug: Option<&str>) -> Result<Uuid, StoreError> {
        let slug = match slug {
            Some(s) => s.to_string(),
            None => default_slug(text),
        };
        validate_slug(&slug)?;
        let id = Uuid::now_v7();
        let mut batch = Batch::begin(self)?;
        create_in(&mut batch, id, &slug, text)?;
        projection::reproject(&batch.tx, id)?;
        batch.commit()?;
        Ok(id)
    }

    /// Import a recipe from a namespaced source. The recipe and source IDs
    /// are derived from the source key, so importing the same source again,
    /// here or on another device, finds the earlier import and writes nothing:
    /// user edits are never overwritten. `label` is the source name the user
    /// entered for a capture.
    pub fn import_recipe(
        &self,
        source: &SourceKey,
        text: &str,
        slug: Option<&str>,
        label: Option<&str>,
    ) -> Result<ImportOutcome, StoreError> {
        if let Some(existing) = self.imported(source)? {
            return Ok(existing);
        }
        let slug = match slug {
            Some(s) => s.to_string(),
            None => default_slug(text),
        };
        validate_slug(&slug)?;
        let mut batch = Batch::begin(self)?;
        let recipe = import_in(&mut batch, source, text, &slug, label)?;
        projection::reproject(&batch.tx, recipe)?;
        batch.commit()?;
        Ok(ImportOutcome::Created {
            recipe,
            source: source.source_id(),
        })
    }

    /// The earlier import of `source`, if any (on any device once synced).
    fn imported(&self, source: &SourceKey) -> Result<Option<ImportOutcome>, StoreError> {
        Ok(
            imported_recipe(self.conn(), source)?.map(|recipe| ImportOutcome::Existing {
                recipe,
                source: source.source_id(),
            }),
        )
    }

    /// Where an import of a `.cook` file would land, for a preview: imported
    /// before (and whether that recipe is still visible), sharing its slug
    /// with a visible recipe, or new.
    pub fn classify_cook_import(
        &self,
        source: &SourceKey,
        slug: &str,
    ) -> Result<CookImportStatus, StoreError> {
        if let Some(ImportOutcome::Existing { recipe, .. }) = self.imported(source)? {
            let visible = is_visible(self.conn(), recipe)?;
            return Ok(CookImportStatus::Imported { recipe, visible });
        }
        Ok(match visible_with_slug(self.conn(), slug)? {
            Some(recipe) => CookImportStatus::SameName { recipe },
            None => CookImportStatus::New,
        })
    }

    /// Import a `.cook` file and its photos in one change: either the recipe,
    /// its source, and every photo are written, or nothing is. An earlier
    /// import of the same bytes writes nothing (photos included). When
    /// `allow_same_name` is false and a visible recipe already uses `slug`,
    /// nothing is written either, so a preview that said "new" can't quietly
    /// add a second copy.
    pub fn import_cook_with_photos(
        &self,
        source: &SourceKey,
        text: &str,
        slug: &str,
        photos: &[&[u8]],
        allow_same_name: bool,
    ) -> Result<CookImportOutcome, StoreError> {
        let mut batch = Batch::begin(self)?;
        let recipe = match import_photos_in(
            &mut batch,
            source,
            text,
            slug,
            None,
            photos,
            allow_same_name,
        )? {
            ImportStep::Created { recipe } => recipe,
            ImportStep::Existing { recipe } => return Ok(CookImportOutcome::Existing { recipe }),
            ImportStep::SameName { recipe } => return Ok(CookImportOutcome::SameName { recipe }),
        };
        projection::reproject(&batch.tx, recipe)?;
        batch.commit()?;
        Ok(CookImportOutcome::Created {
            recipe,
            photos: photos.len(),
        })
    }

    /// Save new text for a recipe as a revision whose only parent is
    /// `base_rev`, the revision the editor loaded.
    ///
    /// If `base_rev` is no longer the only head (another edit landed since),
    /// the save adds a head and the recipe is in conflict; nothing is
    /// overwritten. Saving the base's exact bytes writes nothing. Refused for
    /// a deleted recipe (restore it first).
    pub fn save_recipe_text(
        &self,
        id: Uuid,
        base_rev: Uuid,
        text: &str,
    ) -> Result<SaveOutcome, StoreError> {
        let mut batch = Batch::begin(self)?;
        if !recipe_exists(&batch.tx, id)? {
            return Err(not_found("recipe", id));
        }
        let graph = Graph::load(&batch.tx, id)?;
        let base = parse_rev(base_rev);
        if !graph.contains(&base) {
            return Err(not_found("revision", base_rev));
        }
        if !graph.state().visible() {
            return Err(invalid("the recipe is deleted; restore it first"));
        }
        if revision_text(&batch.tx, &base)?.as_deref() == Some(text) {
            return Ok(SaveOutcome::NoChange);
        }
        let (rev, hlc) = batch.rev(id, &[base_rev], text)?;
        insert_rev(&batch, id, rev, hlc, &[base_rev], text)?;
        let state = Graph::load(&batch.tx, id)?.state();
        let conflict = in_conflict(&batch.tx, &state)?;
        projection::reproject(&batch.tx, id)?;
        batch.commit()?;
        Ok(SaveOutcome::Saved {
            rev,
            in_conflict: conflict,
        })
    }

    /// Resolve a conflict: write `text` as a revision whose parents are
    /// exactly `superseded`, the heads the user chose to replace. Each must be
    /// a current uncovered head. Heads not named (for example one that arrived
    /// while the user was resolving) stay heads.
    pub fn resolve_recipe_conflict(
        &self,
        id: Uuid,
        superseded: &[Uuid],
        text: &str,
    ) -> Result<Uuid, StoreError> {
        if superseded.is_empty() {
            return Err(invalid("a resolution must name the heads it supersedes"));
        }
        let mut batch = Batch::begin(self)?;
        if !recipe_exists(&batch.tx, id)? {
            return Err(not_found("recipe", id));
        }
        let state = Graph::load(&batch.tx, id)?.state();
        for head in superseded {
            if !state.uncovered.contains(&uuid_text(*head)) {
                return Err(invalid("a resolution may supersede only current heads"));
            }
        }
        let (rev, hlc) = batch.rev(id, superseded, text)?;
        let mut parents = superseded.to_vec();
        parents.sort_unstable();
        parents.dedup();
        insert_rev(&batch, id, rev, hlc, &parents, text)?;
        projection::reproject(&batch.tx, id)?;
        batch.commit()?;
        Ok(rev)
    }

    /// Rename a recipe. References use its ID, so nothing else changes.
    /// Returns `false` when the slug is unchanged.
    pub fn rename_recipe(&self, id: Uuid, slug: &str) -> Result<bool, StoreError> {
        validate_slug(slug)?;
        let mut batch = Batch::begin(self)?;
        let current: Option<String> = batch
            .tx
            .query_row(
                "SELECT slug FROM recipes WHERE id = ?1",
                [uuid_text(id)],
                |r| r.get(0),
            )
            .optional()?;
        match current {
            None => return Err(not_found("recipe", id)),
            Some(s) if s == slug => return Ok(false),
            Some(_) => {}
        }
        write_slug_op(&mut batch, id, slug)?;
        batch.tx.execute(
            "UPDATE recipes SET slug = ?1, updated_at = ?2 WHERE id = ?3",
            params![slug, batch.now_text(), uuid_text(id)],
        )?;
        projection::reproject(&batch.tx, id)?;
        batch.commit()?;
        Ok(true)
    }

    /// Delete a recipe: a `del` covering its current heads, plus `deleted:
    /// true` for each live photo of the recipe in the same transaction
    /// (ADR-025 §6.6). Notes, ratings, and other dependents stay and are hidden
    /// while the recipe is not visible. Returns `false` if it was already
    /// deleted.
    pub fn delete_recipe(&self, id: Uuid) -> Result<bool, StoreError> {
        let mut batch = Batch::begin(self)?;
        if !recipe_exists(&batch.tx, id)? {
            return Err(not_found("recipe", id));
        }
        let state = Graph::load(&batch.tx, id)?.state();
        if !state.visible() {
            return Ok(false);
        }
        let covers: Vec<Uuid> = state
            .uncovered
            .iter()
            .filter_map(|s| parse_uuid(s))
            .collect();
        let (del, hlc) = batch.del(id, &covers)?;
        batch.tx.execute(
            "INSERT INTO recipe_deletes (id, recipe, hlc_w, hlc_c) VALUES (?1, ?2, ?3, ?4)",
            params![
                uuid_text(del),
                uuid_text(id),
                hlc.w as i64,
                i64::from(hlc.c)
            ],
        )?;
        for rev in &covers {
            batch.tx.execute(
                "INSERT INTO recipe_delete_covers (del, rev) VALUES (?1, ?2)",
                params![uuid_text(del), uuid_text(*rev)],
            )?;
        }
        super::photo::delete_live_photos(&mut batch, id)?;
        projection::reproject(&batch.tx, id)?;
        batch.commit()?;
        Ok(true)
    }

    /// Restore a deleted recipe: a revision whose parents are all its covered
    /// heads, carrying the exact text of the highest-ordered one, plus the
    /// photos its delete removed (see
    /// [`restore_recipe_with_photos`](Vault::restore_recipe_with_photos)).
    /// Returns the new revision.
    pub fn restore_recipe(&self, id: Uuid) -> Result<Uuid, StoreError> {
        Ok(self.restore_recipe_with_photos(id)?.rev)
    }

    /// A recipe's current state, or `None` if no such recipe exists.
    pub fn recipe(&self, id: Uuid) -> Result<Option<RecipeView>, StoreError> {
        let conn = self.conn();
        let slug: Option<String> = conn
            .query_row(
                "SELECT slug FROM recipes WHERE id = ?1",
                [uuid_text(id)],
                |r| r.get(0),
            )
            .optional()?;
        let Some(slug) = slug else {
            return Ok(None);
        };
        let state = Graph::load(conn, id)?.state();
        let shown = state
            .displayed()
            .ok_or_else(|| not_found("revision of recipe", id))?
            .to_string();
        let text = revision_text(conn, &shown)?.ok_or_else(|| not_found("revision", &shown))?;
        let to_ids = |v: &[String]| v.iter().filter_map(|s| parse_uuid(s)).collect::<Vec<_>>();
        Ok(Some(RecipeView {
            id,
            slug,
            visible: state.visible(),
            in_conflict: in_conflict(conn, &state)?,
            displayed_rev: parse_uuid(&shown).unwrap_or_default(),
            text,
            heads: to_ids(&state.uncovered),
            covered_heads: to_ids(&state.covered),
        }))
    }

    /// A visible recipe's displayed revision, parsed. `None` for an unknown or
    /// hidden (deleted) recipe, so a stale ID never shows covered text.
    pub fn recipe_document(&self, id: Uuid) -> Result<Option<RecipeDocument>, StoreError> {
        let Some(view) = self.recipe(id)? else {
            return Ok(None);
        };
        if !view.visible {
            return Ok(None);
        }
        let recipe = fond_domain::parse_cook(&view.text, &view.slug).ok();
        Ok(Some(RecipeDocument { view, recipe }))
    }

    /// The exact text of one revision of a recipe.
    pub fn revision_text(&self, recipe: Uuid, rev: Uuid) -> Result<Option<String>, StoreError> {
        let owner: Option<String> = self
            .conn()
            .query_row(
                "SELECT recipe FROM recipe_revisions WHERE id = ?1",
                [uuid_text(rev)],
                |r| r.get(0),
            )
            .optional()?;
        if owner.as_deref() != Some(uuid_text(recipe).as_str()) {
            return Ok(None);
        }
        revision_text(self.conn(), &uuid_text(rev))
    }

    /// The import provenance rows of a recipe.
    pub fn sources_for_recipe(&self, recipe: Uuid) -> Result<Vec<SourceInfo>, StoreError> {
        let rows = self
            .conn()
            .prepare(
                "SELECT id, recipe, namespace, key, imported, label, deleted FROM sources \
                 WHERE recipe = ?1 ORDER BY id",
            )?
            .query_map([uuid_text(recipe)], |r| {
                let id: String = r.get(0)?;
                let recipe: String = r.get(1)?;
                Ok(SourceInfo {
                    id: parse_uuid(&id).unwrap_or_default(),
                    recipe: parse_uuid(&recipe).unwrap_or_default(),
                    namespace: r.get(2)?,
                    key: r.get(3)?,
                    imported: r.get(4)?,
                    label: r.get(5)?,
                    deleted: r.get(6)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// The import provenance row for a source key, if it was imported.
    pub fn find_source(&self, source: &SourceKey) -> Result<Option<SourceInfo>, StoreError> {
        let recipe: Option<String> = self
            .conn()
            .query_row(
                "SELECT recipe FROM sources WHERE id = ?1",
                [uuid_text(source.source_id())],
                |r| r.get(0),
            )
            .optional()?;
        let Some(recipe) = recipe.and_then(|r| parse_uuid(&r)) else {
            return Ok(None);
        };
        Ok(self
            .sources_for_recipe(recipe)?
            .into_iter()
            .find(|s| s.id == source.source_id()))
    }
}
