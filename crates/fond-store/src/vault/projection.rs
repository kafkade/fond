//! Projections: structured recipe rows, tags, full-text search, and display
//! slugs, derived from authored rows (ADR-024 D-04).
//!
//! Every recipe mutation re-projects that recipe in its own transaction, and
//! [`Vault::rebuild_projections`] recreates every projection from scratch. The
//! rebuild runs under a SQLite authorizer that allows writes only to the
//! projection tables, so it cannot modify an authored row even by mistake (or
//! through a trigger). The authorizer is installed once when the vault opens
//! and switched on only for each rebuild (ADR-026).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rusqlite::functions::FunctionFlags;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::Vault;
use super::ids::{parse_uuid, uuid_text};
use super::recipe::{Graph, in_conflict, revision_text};
use crate::StoreError;

/// fond's current reading of recipes: how a recipe's text becomes its
/// projection. **Raise it whenever parsing or projection output changes** (a
/// parser upgrade, a new projected field, a change to tags or search text), so
/// existing libraries are refreshed once (#265). The golden-file test
/// (`tests/projection_golden.rs`) fails when the output changes without it.
pub const PROJECTION_VERSION: u32 = 1;

/// Device-local `vault_meta` key: the [`PROJECTION_VERSION`] the stored
/// projection was last fully made with (never synced, never in snapshots).
pub(crate) const PROJECTION_VERSION_KEY: &str = "projection_version";

/// Whether a vault's stored projection matches this build's reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectionStatus {
    /// Made with this build's version, or an empty library.
    Current,
    /// Made with an earlier version, or never recorded and the library has
    /// recipes: refresh it.
    Due,
    /// Made by a newer build: never rebuilt backwards.
    Newer,
}

/// The result of [`Vault::refresh_step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshStep {
    /// More recipes remain after `after`.
    Next {
        after: Uuid,
        projected: usize,
        parse_errors: usize,
    },
    /// Every recipe is refreshed and the version recorded.
    Done {
        projected: usize,
        parse_errors: usize,
    },
}

/// Record that the stored projection matches this build, inside the caller's
/// transaction (after any projection guard is dropped).
pub(crate) fn mark_current_in(conn: &Connection) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO vault_meta (key, value) VALUES (?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![PROJECTION_VERSION_KEY, PROJECTION_VERSION.to_string()],
    )?;
    Ok(())
}

fn recorded_version(conn: &Connection) -> Result<Option<u32>, StoreError> {
    let text: Option<String> = conn
        .query_row(
            "SELECT value FROM vault_meta WHERE key = ?1",
            [PROJECTION_VERSION_KEY],
            |r| r.get(0),
        )
        .optional()?;
    // Anything that isn't a whole number counts as never recorded.
    Ok(text.and_then(|t| t.trim().parse().ok()))
}

/// Tables a projection may write (the FTS5 shadow tables included).
const PROJECTION_TABLES: &[&str] = &[
    "proj_recipes",
    "proj_ingredients",
    "proj_steps",
    "proj_cookware",
    "proj_tags",
    "proj_fts",
    "proj_fts_data",
    "proj_fts_idx",
    "proj_fts_content",
    "proj_fts_docsize",
    "proj_fts_config",
];

/// A projected (visible) recipe: what a list or search row shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedRecipe {
    pub id: Uuid,
    /// The display slug: the authored slug, or `slug-2`, `slug-3`, … when
    /// several visible recipes share one (ADR-025 §6.3).
    pub slug: String,
    pub title: String,
    pub description: String,
    pub source: String,
    pub servings: String,
    pub total_time: String,
    pub total_time_minutes: Option<u32>,
    pub tags: Vec<String>,
    /// The first live photo whose bytes are in the vault, by `(pos, id)`.
    pub cover_photo: Option<Uuid>,
    /// The cover's current image version (changes when the photo is replaced).
    pub cover_asset: Option<Uuid>,
    pub in_conflict: bool,
    /// The displayed text did not parse; the title falls back to the slug.
    pub parse_error: bool,
    /// The owner's rating (1–5), if any.
    pub rating: Option<u8>,
    /// When the owner last finished cooking it (ADR-025 `time` text).
    pub last_cooked: Option<String>,
}

/// A tag and how many visible recipes carry it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagCount {
    pub name: String,
    pub count: u64,
}

/// Result of [`Vault::rebuild_projections`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RebuildReport {
    /// Visible recipes projected.
    pub projected: usize,
    /// Projected recipes whose text did not parse.
    pub parse_errors: usize,
}

fn delete_projection(conn: &Connection, recipe: &str) -> Result<(), StoreError> {
    let pid: Option<i64> = conn
        .query_row(
            "SELECT pid FROM proj_recipes WHERE recipe = ?1",
            [recipe],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(pid) = pid {
        conn.execute("DELETE FROM proj_fts WHERE rowid = ?1", [pid])?;
        conn.execute("DELETE FROM proj_tags WHERE pid = ?1", [pid])?;
        conn.execute("DELETE FROM proj_cookware WHERE pid = ?1", [pid])?;
        conn.execute("DELETE FROM proj_steps WHERE pid = ?1", [pid])?;
        conn.execute("DELETE FROM proj_ingredients WHERE pid = ?1", [pid])?;
        conn.execute("DELETE FROM proj_recipes WHERE pid = ?1", [pid])?;
    }
    Ok(())
}

/// Re-project one recipe from its authored rows. Returns `Some(parse_error)`
/// when the recipe is visible and projected, `None` when it is hidden.
pub(crate) fn project_recipe(conn: &Connection, id: Uuid) -> Result<Option<bool>, StoreError> {
    let rid = uuid_text(id);
    delete_projection(conn, &rid)?;
    let slug: Option<String> = conn
        .query_row("SELECT slug FROM recipes WHERE id = ?1", [&rid], |r| {
            r.get(0)
        })
        .optional()?;
    let Some(slug) = slug else {
        return Ok(None);
    };
    let state = Graph::load(conn, id)?.state();
    if !state.visible() {
        return Ok(None);
    }
    let shown = state.uncovered[0].clone();
    let text = revision_text(conn, &shown)?.unwrap_or_default();
    let conflict = in_conflict(conn, &state)?;
    let parsed = fond_domain::parse_cook(&text, &slug).ok();
    let parse_error = parsed.is_none();
    let empty = |o: &Option<String>| o.clone().unwrap_or_default();

    let (title, recipe) = match &parsed {
        Some(r) => (r.title.clone(), Some(r)),
        None => (fond_domain::title_from_stem(&slug), None),
    };
    conn.execute(
        "INSERT INTO proj_recipes (recipe, slug, title, description, servings, recipe_yield, \
         prep_time, cook_time, total_time, total_time_minutes, source, source_url, \
         displayed_rev, heads, in_conflict, parse_error) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            rid,
            slug,
            title,
            recipe.map(|r| empty(&r.description)).unwrap_or_default(),
            recipe.map(|r| empty(&r.servings)).unwrap_or_default(),
            recipe.map(|r| empty(&r.recipe_yield)).unwrap_or_default(),
            recipe.map(|r| empty(&r.prep_time)).unwrap_or_default(),
            recipe.map(|r| empty(&r.cook_time)).unwrap_or_default(),
            recipe.map(|r| empty(&r.total_time)).unwrap_or_default(),
            recipe.and_then(crate::repo::compute_total_time_minutes),
            recipe.map(|r| empty(&r.source)).unwrap_or_default(),
            recipe.map(|r| empty(&r.source_url)).unwrap_or_default(),
            shown,
            state.uncovered.len() as i64,
            conflict,
            parse_error,
        ],
    )?;
    let pid = conn.last_insert_rowid();

    let mut ingredients_text = Vec::new();
    let mut steps_text = Vec::new();
    let mut tags: Vec<String> = Vec::new();
    if let Some(r) = recipe {
        for (i, ing) in r.ingredients.iter().enumerate() {
            conn.execute(
                "INSERT INTO proj_ingredients (pid, sort_order, name, quantity, unit, note, optional) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    pid,
                    i as i64,
                    ing.name,
                    empty(&ing.quantity),
                    empty(&ing.unit),
                    empty(&ing.note),
                    ing.optional
                ],
            )?;
            ingredients_text.push(ing.name.as_str());
        }
        for step in &r.steps {
            conn.execute(
                "INSERT INTO proj_steps (pid, sort_order, section, body) VALUES (?1, ?2, ?3, ?4)",
                params![pid, i64::from(step.order), empty(&step.section), step.body],
            )?;
            steps_text.push(step.body.as_str());
        }
        for cw in &r.cookware {
            conn.execute(
                "INSERT INTO proj_cookware (pid, name, quantity) VALUES (?1, ?2, ?3)",
                params![pid, cw.name, empty(&cw.quantity)],
            )?;
        }
        for tag in &r.tags {
            conn.execute(
                "INSERT OR IGNORE INTO proj_tags (name, pid) VALUES (?1, ?2)",
                params![tag, pid],
            )?;
            tags.push(tag.clone());
        }
    }
    conn.execute(
        "INSERT INTO proj_fts (rowid, title, ingredients_text, steps_text, tags_text) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            pid,
            title,
            ingredients_text.join(" "),
            steps_text.join(" "),
            tags.join(" ")
        ],
    )?;
    Ok(Some(parse_error))
}

/// Re-project one recipe after a mutation and reassign display slugs, so the
/// incremental projection always equals a rebuild.
pub(crate) fn reproject(conn: &Connection, id: Uuid) -> Result<(), StoreError> {
    project_recipe(conn, id)?;
    refresh_display_slugs(conn)
}

/// Assign display slugs (ADR-025 §6.3): among visible recipes sharing an
/// authored slug, the lowest ID keeps it and the rest get `-2`, `-3`, … in ID
/// order, skipping names another recipe already holds.
pub(crate) fn refresh_display_slugs(conn: &Connection) -> Result<(), StoreError> {
    let rows: Vec<(i64, String, String, String)> = conn
        .prepare(
            "SELECT p.pid, p.recipe, r.slug, p.slug FROM proj_recipes p \
             JOIN recipes r ON r.id = p.recipe ORDER BY r.slug, p.recipe",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut groups: BTreeMap<&str, Vec<&(i64, String, String, String)>> = BTreeMap::new();
    for row in &rows {
        groups.entry(row.2.as_str()).or_default().push(row);
    }
    let mut taken: HashSet<String> = groups.keys().map(|s| (*s).to_string()).collect();
    let mut assigned: Vec<(i64, String, &str)> = Vec::new();
    for (slug, members) in &groups {
        for (i, row) in members.iter().enumerate() {
            let name = if i == 0 {
                (*slug).to_string()
            } else {
                let mut n = 2u32;
                loop {
                    let candidate = format!("{slug}-{n}");
                    if taken.insert(candidate.clone()) {
                        break candidate;
                    }
                    n += 1;
                }
            };
            assigned.push((row.0, name, row.3.as_str()));
        }
    }
    for (pid, name, current) in assigned {
        if name != current {
            conn.execute(
                "UPDATE proj_recipes SET slug = ?1 WHERE pid = ?2",
                params![name, pid],
            )?;
        }
    }
    Ok(())
}

/// A SQL function that exists only to be redefined: SQLite expires every
/// prepared statement when an existing user function is redefined (or refuses
/// with `SQLITE_BUSY` while a statement is running), so each switch of the
/// authorizer's mode makes every statement, including FTS5's own cached ones,
/// be authorized again before it next runs.
const SENTINEL: &str = "fond_projection_epoch";

fn define_sentinel(conn: &Connection) -> Result<(), StoreError> {
    conn.create_scalar_function(
        SENTINEL,
        0,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |_| Ok(0_i64),
    )?;
    Ok(())
}

/// Install the vault's one authorizer, off until a [`ProjectionGuard`] turns
/// it on, and register the sentinel. Returns the mode switch.
pub(super) fn install_authorizer(conn: &mut Connection) -> Result<Arc<AtomicBool>, StoreError> {
    let on = Arc::new(AtomicBool::new(false));
    let mode = Arc::clone(&on);
    conn.authorizer(Some(move |ctx: AuthContext<'_>| {
        if mode.load(Ordering::SeqCst) {
            projection_only(ctx)
        } else {
            Authorization::Allow
        }
    }))?;
    define_sentinel(conn)?;
    Ok(on)
}

/// Restricts the vault's connection to projection writes while alive.
pub(crate) struct ProjectionGuard<'v> {
    vault: &'v Vault,
}

impl Vault {
    /// Turn the projection-only authorizer on until the guard drops. Fails
    /// while another guard is active or while a statement is running; then
    /// nothing has changed.
    pub(crate) fn projection_guard(&self) -> Result<ProjectionGuard<'_>, StoreError> {
        if self.projection_only.swap(true, Ordering::SeqCst) {
            return Err(StoreError::Database {
                message: "a projection rebuild is already running".into(),
            });
        }
        let conn = self.conn();
        conn.flush_prepared_statement_cache();
        if let Err(e) = define_sentinel(conn) {
            self.projection_only.store(false, Ordering::SeqCst);
            return Err(e);
        }
        Ok(ProjectionGuard { vault: self })
    }
}

impl Drop for ProjectionGuard<'_> {
    fn drop(&mut self) {
        self.vault.projection_only.store(false, Ordering::SeqCst);
        let conn = self.vault.conn();
        conn.flush_prepared_statement_cache();
        // Statements prepared during the rebuild were only more restricted;
        // expire them so they're authorized as ordinary ones next time.
        let _ = define_sentinel(conn);
    }
}

fn projection_only(ctx: AuthContext<'_>) -> Authorization {
    let main = ctx.database_name == Some("main");
    let writable = |table: &str| main && PROJECTION_TABLES.contains(&table);
    match ctx.action {
        AuthAction::Read { .. }
        | AuthAction::Select
        | AuthAction::Function { .. }
        | AuthAction::Recursive
        | AuthAction::Transaction { .. }
        | AuthAction::Savepoint { .. } => Authorization::Allow,
        // FTS5 reads `data_version` to detect other writers; it is read-only.
        AuthAction::Pragma {
            pragma_name: "data_version",
            pragma_value: None,
        } => Authorization::Allow,
        AuthAction::Insert { table_name } | AuthAction::Delete { table_name }
            if writable(table_name) =>
        {
            Authorization::Allow
        }
        AuthAction::Update { table_name, .. } if writable(table_name) => Authorization::Allow,
        _ => Authorization::Deny,
    }
}

/// Recreate every projection inside the caller's open transaction, under the
/// projection-only authorizer (a snapshot restore validates the projection
/// before it commits).
pub(crate) fn rebuild_projections_in(
    vault: &Vault,
    conn: &Connection,
    cancelled: &dyn Fn() -> bool,
) -> Result<RebuildReport, StoreError> {
    let _guard = vault.projection_guard()?;
    rebuild_unguarded(conn, cancelled)
}

fn rebuild_unguarded(
    conn: &Connection,
    cancelled: &dyn Fn() -> bool,
) -> Result<RebuildReport, StoreError> {
    let ids: Vec<String> = conn
        .prepare("SELECT id FROM recipes ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    conn.execute_batch(
        "DELETE FROM proj_fts; DELETE FROM proj_tags; DELETE FROM proj_cookware; \
         DELETE FROM proj_steps; DELETE FROM proj_ingredients; DELETE FROM proj_recipes;",
    )?;
    let mut report = RebuildReport {
        projected: 0,
        parse_errors: 0,
    };
    for id in ids {
        if cancelled() {
            return Err(StoreError::Cancelled);
        }
        let Some(uuid) = parse_uuid(&id) else {
            continue;
        };
        if let Some(parse_error) = project_recipe(conn, uuid)? {
            report.projected += 1;
            report.parse_errors += usize::from(parse_error);
        }
    }
    refresh_display_slugs(conn)?;
    if cancelled() {
        return Err(StoreError::Cancelled);
    }
    Ok(report)
}

impl Vault {
    /// Recreate every projection from authored rows in one transaction.
    ///
    /// Runs under an authorizer that denies any write outside the projection
    /// tables, so authored rows are never modified. `cancelled` is checked
    /// between recipes and before commit; a cancelled rebuild rolls back and
    /// keeps the previous projection.
    pub fn rebuild_projections(
        &self,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<RebuildReport, StoreError> {
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        // The guard covers everything up to and including the commit.
        let guard = self.projection_guard()?;
        let report = rebuild_unguarded(&tx, cancelled)?;
        tx.commit()?;
        drop(guard);
        Ok(report)
    }

    /// Whether the stored projection matches this build's
    /// [`PROJECTION_VERSION`]. Reads only.
    pub fn projection_status(&self) -> Result<ProjectionStatus, StoreError> {
        let conn = self.conn();
        Ok(match recorded_version(conn)? {
            Some(v) if v > PROJECTION_VERSION => ProjectionStatus::Newer,
            Some(v) if v == PROJECTION_VERSION => ProjectionStatus::Current,
            Some(_) => ProjectionStatus::Due,
            None => {
                let any: bool =
                    conn.query_row("SELECT EXISTS (SELECT 1 FROM recipes)", [], |r| r.get(0))?;
                if any {
                    ProjectionStatus::Due
                } else {
                    ProjectionStatus::Current
                }
            }
        })
    }

    /// Record a library with no recipe as current, so its first recipes,
    /// projected by this build, never trigger a refresh.
    pub fn mark_projection_current(&self) -> Result<(), StoreError> {
        mark_current_in(self.conn())
    }

    /// Refresh the stored projection one step at a time (#265): re-project
    /// recipes after `after`, in ID order, until the next one would run past
    /// `budget` (at least one recipe) or none remain, and reassign display slugs, in one
    /// transaction under the projection guard. The last step also records
    /// [`PROJECTION_VERSION`]. Each step replaces whole recipes, so an
    /// interruption between steps leaves every recipe complete.
    pub fn refresh_step(
        &self,
        after: Option<Uuid>,
        budget: Duration,
    ) -> Result<RefreshStep, StoreError> {
        let started = Instant::now();
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let guard = self.projection_guard()?;
        let floor = after.map(uuid_text).unwrap_or_default();
        let mut ids = tx.prepare("SELECT id FROM recipes WHERE id > ?1 ORDER BY id")?;
        let mut rows = ids.query([floor])?;
        let (mut projected, mut parse_errors) = (0, 0);
        let mut last: Option<Uuid> = None;
        let mut more = false;
        // The slowest recipe so far: stop before one would overrun the budget.
        let mut slowest = Duration::ZERO;
        while let Some(row) = rows.next()? {
            if last.is_some() && started.elapsed() + slowest >= budget {
                more = true;
                break;
            }
            let id: String = row.get(0)?;
            let Some(uuid) = parse_uuid(&id) else {
                continue;
            };
            let recipe_started = Instant::now();
            if let Some(parse_error) = project_recipe(&tx, uuid)? {
                projected += 1;
                parse_errors += usize::from(parse_error);
            }
            slowest = slowest.max(recipe_started.elapsed());
            last = Some(uuid);
        }
        drop(rows);
        drop(ids);
        refresh_display_slugs(&tx)?;
        drop(guard);
        let step = match (more, last) {
            (true, Some(after)) => RefreshStep::Next {
                after,
                projected,
                parse_errors,
            },
            _ => {
                mark_current_in(&tx)?;
                RefreshStep::Done {
                    projected,
                    parse_errors,
                }
            }
        };
        tx.commit()?;
        Ok(step)
    }

    /// Visible recipes, by display slug; only those carrying `tag` when given.
    pub fn list_recipes(&self, tag: Option<&str>) -> Result<Vec<ProjectedRecipe>, StoreError> {
        self.rows(&list_sql(), rusqlite::params![tag])
    }

    /// Every tag on a visible recipe with its count, most-used first.
    pub fn list_tags(&self) -> Result<Vec<TagCount>, StoreError> {
        let tags = self
            .conn()
            .prepare(
                "SELECT name, count(*) AS n FROM proj_tags GROUP BY name ORDER BY n DESC, name",
            )?
            .query_map([], |r| {
                Ok(TagCount {
                    name: r.get(0)?,
                    count: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(tags)
    }

    /// Rows for `sql` (which selects [`ROW_SELECT`]), with tags filled in by
    /// one query for all rows.
    fn rows(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
    ) -> Result<Vec<ProjectedRecipe>, StoreError> {
        let conn = self.conn();
        let rows: Vec<(i64, ProjectedRecipe)> = conn
            .prepare(sql)?
            .query_map(params, |r| {
                let id: String = r.get(1)?;
                let cover: Option<String> = r.get(11)?;
                let cover_asset: Option<String> = r.get(12)?;
                let rating: Option<i64> = r.get(13)?;
                Ok((
                    r.get(0)?,
                    ProjectedRecipe {
                        id: parse_uuid(&id).unwrap_or_default(),
                        slug: r.get(2)?,
                        title: r.get(3)?,
                        description: r.get(4)?,
                        source: r.get(5)?,
                        servings: r.get(6)?,
                        total_time: r.get(7)?,
                        total_time_minutes: r
                            .get::<_, Option<i64>>(8)?
                            .and_then(|m| u32::try_from(m).ok()),
                        tags: Vec::new(),
                        cover_photo: cover.and_then(|c| parse_uuid(&c)),
                        cover_asset: cover_asset.and_then(|c| parse_uuid(&c)),
                        in_conflict: r.get(9)?,
                        parse_error: r.get(10)?,
                        rating: rating.and_then(|s| u8::try_from(s).ok()),
                        last_cooked: r.get(14)?,
                    },
                ))
            })?
            .collect::<Result<_, _>>()?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let mut tags: HashMap<i64, Vec<String>> = HashMap::new();
        let mut stmt = conn.prepare("SELECT pid, name FROM proj_tags ORDER BY pid, name")?;
        let mut q = stmt.query([])?;
        while let Some(r) = q.next()? {
            tags.entry(r.get(0)?).or_default().push(r.get(1)?);
        }
        Ok(rows
            .into_iter()
            .map(|(pid, mut recipe)| {
                recipe.tags = tags.remove(&pid).unwrap_or_default();
                recipe
            })
            .collect())
    }

    /// Number of visible recipes.
    pub fn count_recipes(&self) -> Result<u64, StoreError> {
        let n: i64 = self
            .conn()
            .query_row("SELECT count(*) FROM proj_recipes", [], |r| r.get(0))?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// The visible recipe with this display slug.
    pub fn recipe_id_by_slug(&self, slug: &str) -> Result<Option<Uuid>, StoreError> {
        let id: Option<String> = self
            .conn()
            .query_row(
                "SELECT recipe FROM proj_recipes WHERE slug = ?1",
                [slug],
                |r| r.get(0),
            )
            .optional()?;
        Ok(id.and_then(|s| parse_uuid(&s)))
    }

    /// Full-text search over title, ingredients, steps, and tags, best match
    /// first; only recipes carrying `tag` when given. The query is escaped for
    /// FTS5, so raw user input is safe.
    pub fn search(
        &self,
        query: &str,
        tag: Option<&str>,
    ) -> Result<Vec<ProjectedRecipe>, StoreError> {
        let escaped = fond_domain::escape_fts5_query(query);
        if escaped.is_empty() {
            return Ok(Vec::new());
        }
        self.rows(&search_sql(), rusqlite::params![escaped, tag])
    }
}

/// A list of visible recipes, optionally by tag (`?1`).
pub(crate) fn list_sql() -> String {
    format!(
        "{ROW_SELECT} \
         WHERE ?1 IS NULL OR EXISTS (SELECT 1 FROM proj_tags t WHERE t.name = ?1 AND t.pid = p.pid) \
         ORDER BY p.slug"
    )
}

/// Full-text matches (`?1`), optionally by tag (`?2`), best first.
pub(crate) fn search_sql() -> String {
    format!(
        "{ROW_SELECT} JOIN proj_fts f ON f.rowid = p.pid \
         WHERE proj_fts MATCH ?1 \
         AND (?2 IS NULL OR EXISTS (SELECT 1 FROM proj_tags t WHERE t.name = ?2 AND t.pid = p.pid)) \
         ORDER BY f.rank"
    )
}

/// The columns of a list or search row; `p` is `proj_recipes`. The cover is
/// the first live photo whose bytes are present, by `(pos, id)`.
pub(crate) const ROW_SELECT: &str = "SELECT p.pid, p.recipe, p.slug, p.title, p.description, p.source, \
     p.servings, p.total_time, p.total_time_minutes, p.in_conflict, p.parse_error, \
     c.id, c.asset, \
     (SELECT r.score FROM ratings r WHERE r.recipe = p.recipe AND r.owner = o.value AND r.deleted = 0), \
     (SELECT MAX(l.finished) FROM cook_logs l WHERE l.recipe = p.recipe AND l.owner = o.value AND l.deleted = 0) \
     FROM proj_recipes p LEFT JOIN vault_meta o ON o.key = 'owner_user' \
     LEFT JOIN photos c ON c.id = (SELECT ph.id FROM photos ph \
        WHERE ph.recipe = p.recipe AND ph.deleted = 0 \
        AND EXISTS (SELECT 1 FROM photo_asset_bytes b WHERE b.asset = ph.asset) \
        ORDER BY ph.pos, ph.id LIMIT 1)";
