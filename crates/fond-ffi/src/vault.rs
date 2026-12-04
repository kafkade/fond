//! The [`FondVault`] interface object: the app's encrypted vault (ADR-024
//! D-04) over the FFI.
//!
//! A vault opens only with its key, runs every call on its owner thread (see
//! [`crate::handle`]), and is closed on relock. IDs cross the boundary as
//! lowercase hyphenated UUID strings; recipe text crosses as the exact Cooklang
//! string. Errors never carry recipe content.

use std::path::PathBuf;
use std::sync::Arc;

use fond_store::vault::{ProjectedRecipe, RebuildReport, RecipeView, SaveOutcome, VaultSearchHit};
use fond_store::{DB_KEY_LEN, DbKey, Vault};
use uuid::Uuid;
use zeroize::Zeroize;

use crate::error::FondError;
use crate::handle::DbHandle;

/// File name of the vault inside the data directory.
const VAULT_FILE: &str = "vault.db";

/// A visible recipe in the vault, from the projection.
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultRecipeSummaryDto {
    pub id: String,
    /// Display slug (`-2`, `-3` … when several recipes share a slug).
    pub slug: String,
    pub title: String,
    pub description: String,
    pub total_time_minutes: Option<u32>,
    pub tags: Vec<String>,
    pub in_conflict: bool,
    /// The displayed text did not parse; the title falls back to the slug.
    pub parse_error: bool,
}

impl From<ProjectedRecipe> for VaultRecipeSummaryDto {
    fn from(r: ProjectedRecipe) -> Self {
        Self {
            id: r.id.to_string(),
            slug: r.slug,
            title: r.title,
            description: r.description,
            total_time_minutes: r.total_time_minutes,
            tags: r.tags,
            in_conflict: r.in_conflict,
            parse_error: r.parse_error,
        }
    }
}

/// A recipe's current text and revision state.
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultRecipeDto {
    pub id: String,
    /// Authored slug.
    pub slug: String,
    /// False when every head is covered by a delete.
    pub visible: bool,
    pub in_conflict: bool,
    /// The revision `text` comes from; pass it back as the save base.
    pub displayed_rev: String,
    /// Exact Cooklang text of the displayed revision.
    pub text: String,
    /// Uncovered heads, newest first.
    pub heads: Vec<String>,
    /// Heads covered by a delete, newest first.
    pub covered_heads: Vec<String>,
}

impl From<RecipeView> for VaultRecipeDto {
    fn from(v: RecipeView) -> Self {
        let ids = |v: Vec<Uuid>| v.into_iter().map(|id| id.to_string()).collect();
        Self {
            id: v.id.to_string(),
            slug: v.slug,
            visible: v.visible,
            in_conflict: v.in_conflict,
            displayed_rev: v.displayed_rev.to_string(),
            text: v.text,
            heads: ids(v.heads),
            covered_heads: ids(v.covered_heads),
        }
    }
}

/// Result of saving recipe text.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum VaultSaveOutcomeDto {
    /// The text equals the base revision; nothing was written.
    NoChange,
    /// A revision was written; `in_conflict` when another head remains.
    Saved { rev: String, in_conflict: bool },
}

impl From<SaveOutcome> for VaultSaveOutcomeDto {
    fn from(o: SaveOutcome) -> Self {
        match o {
            SaveOutcome::NoChange => Self::NoChange,
            SaveOutcome::Saved { rev, in_conflict } => Self::Saved {
                rev: rev.to_string(),
                in_conflict,
            },
        }
    }
}

/// A full-text search hit.
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultSearchHitDto {
    pub id: String,
    pub slug: String,
    pub title: String,
}

impl From<VaultSearchHit> for VaultSearchHitDto {
    fn from(h: VaultSearchHit) -> Self {
        Self {
            id: h.id.to_string(),
            slug: h.slug,
            title: h.title,
        }
    }
}

/// A live photo of a recipe.
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultPhotoDto {
    pub id: String,
    pub recipe_id: String,
    pub pos: u16,
    pub len: u64,
}

/// Result of rebuilding projections.
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultRebuildReportDto {
    pub projected: u64,
    pub parse_errors: u64,
}

impl From<RebuildReport> for VaultRebuildReportDto {
    fn from(r: RebuildReport) -> Self {
        Self {
            projected: r.projected as u64,
            parse_errors: r.parse_errors as u64,
        }
    }
}

fn parse_id(what: &str, s: &str) -> Result<Uuid, FondError> {
    Uuid::parse_str(s)
        .ok()
        .filter(|id| id.hyphenated().to_string() == s)
        .ok_or_else(|| FondError::InvalidArgument {
            message: format!("{what} must be a lowercase hyphenated UUID"),
        })
}

/// The encrypted vault.
#[derive(uniffi::Object)]
pub struct FondVault {
    handle: DbHandle<Vault>,
}

#[uniffi::export]
impl FondVault {
    /// Open (or create) the vault `<data_dir>/vault.db` with a raw 32-byte
    /// key.
    ///
    /// The key is used once, on the owner thread, and zeroized; Rust keeps no
    /// copy. Fails with `WrongKey` for a wrong key or a plaintext file,
    /// `NotAVault` for an encrypted file that is not a vault,
    /// `UnsupportedVaultFormat` for a newer vault, and `EncryptionUnavailable`
    /// when SQLCipher is not linked. The caller should zeroize its own copy.
    #[uniffi::constructor]
    pub fn open(data_dir: String, key: Vec<u8>) -> Result<Arc<Self>, FondError> {
        let mut key = key;
        if key.len() != DB_KEY_LEN {
            key.zeroize();
            return Err(FondError::InvalidArgument {
                message: format!("the vault key must be {DB_KEY_LEN} bytes"),
            });
        }
        let mut bytes = [0u8; DB_KEY_LEN];
        bytes.copy_from_slice(&key);
        key.zeroize();
        let db_key = DbKey::from_bytes(bytes);
        bytes.zeroize();

        let path = PathBuf::from(data_dir).join(VAULT_FILE);
        // `db_key` moves to the owner thread and is dropped (zeroized) there
        // right after the open.
        let handle = DbHandle::open(move || Vault::open_keyed(&path, &db_key))?;
        Ok(Arc::new(Self { handle }))
    }

    /// Close the vault (relock): cancel in-flight and queued calls, wait for
    /// them, and close the database. Later calls return `Closed`. Idempotent.
    pub fn close(&self) {
        self.handle.close();
    }

    pub fn is_open(&self) -> bool {
        self.handle.is_open()
    }

    /// Whether any authored entity exists.
    pub fn is_populated(&self) -> Result<bool, FondError> {
        self.handle.run(|ctx| Ok(ctx.db.is_populated()?))
    }

    /// The owner's sync choice on this device: `None` until they decide.
    /// Enrollment (#186) starts only after `Some(true)`.
    pub fn sync_opt_in(&self) -> Result<Option<bool>, FondError> {
        self.handle.run(|ctx| Ok(ctx.db.sync_opt_in()?))
    }

    /// Record the owner's sync choice on this device (device-local, never
    /// synced).
    pub fn set_sync_opt_in(&self, enabled: bool) -> Result<(), FondError> {
        self.handle
            .run(move |ctx| Ok(ctx.db.set_sync_opt_in(enabled)?))
    }

    /// Number of visible recipes.
    pub fn count_recipes(&self) -> Result<u64, FondError> {
        self.handle.run(|ctx| Ok(ctx.db.count_recipes()?))
    }

    /// Visible recipes, by display slug.
    pub fn list_recipes(&self) -> Result<Vec<VaultRecipeSummaryDto>, FondError> {
        self.handle
            .run(|ctx| Ok(ctx.db.list_recipes()?.into_iter().map(Into::into).collect()))
    }

    /// Full-text search; raw user input is safe.
    pub fn search(&self, query: String) -> Result<Vec<VaultSearchHitDto>, FondError> {
        self.handle
            .run(move |ctx| Ok(ctx.db.search(&query)?.into_iter().map(Into::into).collect()))
    }

    /// A recipe's text and revision state, or `None` if unknown.
    pub fn get_recipe(&self, id: String) -> Result<Option<VaultRecipeDto>, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx| Ok(ctx.db.recipe(id)?.map(Into::into)))
    }

    /// Create a recipe from Cooklang text, stored byte for byte. Returns its
    /// ID.
    pub fn create_recipe(&self, text: String, slug: Option<String>) -> Result<String, FondError> {
        self.handle
            .run(move |ctx| Ok(ctx.db.create_recipe(&text, slug.as_deref())?.to_string()))
    }

    /// Save text as a new revision of `base_rev` (the revision the editor
    /// loaded). A stale base adds a head instead of overwriting.
    pub fn save_recipe_text(
        &self,
        id: String,
        base_rev: String,
        text: String,
    ) -> Result<VaultSaveOutcomeDto, FondError> {
        let id = parse_id("id", &id)?;
        let base = parse_id("base_rev", &base_rev)?;
        self.handle
            .run(move |ctx| Ok(ctx.db.save_recipe_text(id, base, &text)?.into()))
    }

    /// Resolve a conflict by superseding exactly the named heads. Returns the
    /// new revision.
    pub fn resolve_recipe_conflict(
        &self,
        id: String,
        superseded: Vec<String>,
        text: String,
    ) -> Result<String, FondError> {
        let id = parse_id("id", &id)?;
        let superseded = superseded
            .iter()
            .map(|s| parse_id("superseded", s))
            .collect::<Result<Vec<_>, _>>()?;
        self.handle.run(move |ctx| {
            Ok(ctx
                .db
                .resolve_recipe_conflict(id, &superseded, &text)?
                .to_string())
        })
    }

    /// Rename a recipe; references keep working. `false` if unchanged.
    pub fn rename_recipe(&self, id: String, slug: String) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx| Ok(ctx.db.rename_recipe(id, &slug)?))
    }

    /// Delete a recipe and its photos. `false` if already deleted.
    pub fn delete_recipe(&self, id: String) -> Result<bool, FondError> {
        let id = parse_id("id", &id)?;
        self.handle.run(move |ctx| Ok(ctx.db.delete_recipe(id)?))
    }

    /// Restore a deleted recipe. Returns the new revision.
    pub fn restore_recipe(&self, id: String) -> Result<String, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx| Ok(ctx.db.restore_recipe(id)?.to_string()))
    }

    /// Attach a photo (at most 10 MiB) to a recipe. Returns the photo ID.
    pub fn attach_photo(&self, recipe_id: String, bytes: Vec<u8>) -> Result<String, FondError> {
        let recipe = parse_id("recipe_id", &recipe_id)?;
        self.handle
            .run(move |ctx| Ok(ctx.db.attach_photo(recipe, &bytes)?.to_string()))
    }

    /// Live photos of a recipe in order.
    pub fn photos(&self, recipe_id: String) -> Result<Vec<VaultPhotoDto>, FondError> {
        let recipe = parse_id("recipe_id", &recipe_id)?;
        self.handle.run(move |ctx| {
            Ok(ctx
                .db
                .photos_for_recipe(recipe)?
                .into_iter()
                .map(|p| VaultPhotoDto {
                    id: p.id.to_string(),
                    recipe_id: p.recipe.to_string(),
                    pos: p.pos,
                    len: p.len,
                })
                .collect())
        })
    }

    /// A photo's image bytes, or `None` if unknown or not yet downloaded.
    pub fn photo_bytes(&self, photo_id: String) -> Result<Option<Vec<u8>>, FondError> {
        let photo = parse_id("photo_id", &photo_id)?;
        self.handle.run(move |ctx| Ok(ctx.db.photo_bytes(photo)?))
    }

    /// Remove a photo. `false` if already removed.
    pub fn remove_photo(&self, photo_id: String) -> Result<bool, FondError> {
        let photo = parse_id("photo_id", &photo_id)?;
        self.handle.run(move |ctx| Ok(ctx.db.remove_photo(photo)?))
    }

    /// Rebuild search and structured recipe rows from authored data. Closing
    /// the vault cancels it and keeps the previous projection.
    pub fn rebuild_projections(&self) -> Result<VaultRebuildReportDto, FondError> {
        self.handle
            .run(|ctx| Ok(ctx.db.rebuild_projections(&|| ctx.is_cancelled())?.into()))
    }
}
