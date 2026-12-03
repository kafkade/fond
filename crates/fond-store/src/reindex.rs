use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::Path;

use crate::db::FondDb;
use crate::error::StoreError;

/// Result of a reindex operation.
#[derive(Debug, serde::Serialize)]
pub struct ReindexReport {
    /// Number of recipes successfully indexed.
    pub indexed: usize,
    /// Files that failed to parse, with error descriptions.
    pub errors: Vec<(String, String)>,
}

/// Rebuild the derived recipe index from `.cook` files on disk.
///
/// This is an atomic operation: all files are parsed first, then
/// a single transaction clears the old index and inserts the new one.
/// Invalid files are skipped with error reporting — they do not
/// prevent valid files from being indexed.
///
/// Only derived tables are touched (recipes, ingredients, steps,
/// cookware, tags, FTS). Overlay tables (users, etc.) are preserved.
pub fn reindex(db: &FondDb, recipes_dir: &Path) -> Result<ReindexReport, StoreError> {
    reindex_cancellable(db, recipes_dir, &|| false)
}

/// [`reindex`], checking `cancelled` between files and between inserts.
///
/// Returns [`StoreError::Cancelled`] as soon as `cancelled` reports `true`;
/// the rebuild transaction is rolled back, so the previous index is intact.
pub fn reindex_cancellable(
    db: &FondDb,
    recipes_dir: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<ReindexReport, StoreError> {
    // Phase 1: parse all .cook files (outside transaction)
    let mut parsed = Vec::new();
    let mut errors = Vec::new();

    if recipes_dir.exists() {
        for entry in fs::read_dir(recipes_dir)?.flatten() {
            if cancelled() {
                return Err(StoreError::Cancelled);
            }
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("cook") {
                let (Some(file_name), Some(file_stem)) = (
                    path.file_name().and_then(|n| n.to_str()),
                    path.file_stem().and_then(|n| n.to_str()),
                ) else {
                    errors.push((
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        "file name is not valid UTF-8".to_string(),
                    ));
                    continue;
                };
                let (file_name, file_stem) = (file_name.to_string(), file_stem.to_string());
                match fs::read_to_string(&path) {
                    Ok(content) => {
                        let hash = content_hash(&content);
                        match fond_domain::parse_cook(&content, &file_stem) {
                            Ok(recipe) => {
                                parsed.push((file_name, recipe, hash));
                            }
                            Err(e) => {
                                errors.push((file_name, e.to_string()));
                            }
                        }
                    }
                    Err(e) => {
                        errors.push((file_name, format!("failed to read: {e}")));
                    }
                }
            }
        }
    }

    // Deterministic ordering
    parsed.sort_by(|a, b| a.0.cmp(&b.0));

    // Phase 2: atomic rebuild inside transaction
    let conn = db.conn();
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| StoreError::Database {
            message: format!("failed to begin transaction: {e}"),
        })?;

    // Clear derived tables (preserves overlay tables like users)
    tx.execute_batch(
        "DELETE FROM recipe_fts;
         DELETE FROM tags;
         DELETE FROM cookware;
         DELETE FROM steps;
         DELETE FROM recipe_ingredients;
         DELETE FROM recipes;",
    )
    .map_err(|e| StoreError::Database {
        message: format!("failed to clear derived tables: {e}"),
    })?;

    // Create a temporary FondDb-like wrapper for the transaction
    // We can't use RecipeRepository directly since it needs &FondDb,
    // so we inline the insert logic here using the transaction.
    for (file_path, recipe, hash) in &parsed {
        if cancelled() {
            return Err(StoreError::Cancelled);
        }
        insert_recipe_in_tx(&tx, file_path, recipe, hash)?;
    }

    tx.commit().map_err(|e| StoreError::Database {
        message: format!("failed to commit reindex: {e}"),
    })?;

    Ok(ReindexReport {
        indexed: parsed.len(),
        errors,
    })
}

/// Insert a recipe and its child rows using a transaction reference.
fn insert_recipe_in_tx(
    tx: &rusqlite::Transaction<'_>,
    file_path: &str,
    recipe: &fond_domain::Recipe,
    content_hash: &str,
) -> Result<i64, StoreError> {
    let total_time_minutes = compute_total_time_minutes_for_reindex(recipe);

    tx.execute(
        "INSERT INTO recipes (file_path, slug, title, source, source_url,
         description, recipe_yield, prep_time, cook_time, total_time,
         servings, content_hash, raw_source, total_time_minutes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        rusqlite::params![
            file_path,
            recipe.slug,
            recipe.title,
            recipe.source.as_deref().unwrap_or(""),
            recipe.source_url.as_deref().unwrap_or(""),
            recipe.description.as_deref().unwrap_or(""),
            recipe.recipe_yield.as_deref().unwrap_or(""),
            recipe.prep_time.as_deref().unwrap_or(""),
            recipe.cook_time.as_deref().unwrap_or(""),
            recipe.total_time.as_deref().unwrap_or(""),
            recipe.servings.as_deref().unwrap_or(""),
            content_hash,
            recipe.raw_source.as_deref().unwrap_or(""),
            total_time_minutes,
        ],
    )?;
    let recipe_id = tx.last_insert_rowid();

    for (i, ing) in recipe.ingredients.iter().enumerate() {
        tx.execute(
            "INSERT INTO recipe_ingredients (recipe_id, name, quantity, unit, note, optional, sort_order)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                recipe_id,
                ing.name,
                ing.quantity.as_deref().unwrap_or(""),
                ing.unit.as_deref().unwrap_or(""),
                ing.note.as_deref().unwrap_or(""),
                ing.optional as i32,
                i as i32,
            ],
        )?;
    }

    for step in &recipe.steps {
        tx.execute(
            "INSERT INTO steps (recipe_id, section, body, sort_order)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                recipe_id,
                step.section.as_deref().unwrap_or(""),
                step.body,
                step.order as i32,
            ],
        )?;
    }

    for cw in &recipe.cookware {
        tx.execute(
            "INSERT INTO cookware (recipe_id, name, quantity)
             VALUES (?1, ?2, ?3)",
            rusqlite::params![recipe_id, cw.name, cw.quantity.as_deref().unwrap_or("")],
        )?;
    }

    for tag in &recipe.tags {
        tx.execute(
            "INSERT OR IGNORE INTO tags (name, recipe_id) VALUES (?1, ?2)",
            rusqlite::params![tag, recipe_id],
        )?;
    }

    // FTS5
    let ingredients_text: String = recipe
        .ingredients
        .iter()
        .map(|i| i.name.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let steps_text: String = recipe
        .steps
        .iter()
        .map(|s| s.body.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let tags_text: String = recipe.tags.join(" ");

    tx.execute(
        "INSERT INTO recipe_fts (rowid, title, ingredients_text, steps_text, tags_text)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![
            recipe_id,
            recipe.title,
            ingredients_text,
            steps_text,
            tags_text
        ],
    )?;

    Ok(recipe_id)
}

fn content_hash(content: &str) -> String {
    let mut h = DefaultHasher::new();
    content.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// Compute total_time_minutes from the recipe's time fields.
fn compute_total_time_minutes_for_reindex(recipe: &fond_domain::Recipe) -> Option<u32> {
    if let Some(ref total) = recipe.total_time
        && let Some(mins) = fond_domain::parse_time_minutes(total)
    {
        return Some(mins);
    }

    let prep = recipe
        .prep_time
        .as_deref()
        .and_then(fond_domain::parse_time_minutes)
        .unwrap_or(0);
    let cook = recipe
        .cook_time
        .as_deref()
        .and_then(fond_domain::parse_time_minutes)
        .unwrap_or(0);

    if prep > 0 || cook > 0 {
        Some(prep + cook)
    } else {
        None
    }
}
