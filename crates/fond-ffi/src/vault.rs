//! The [`FondVault`] interface object: the app's encrypted vault (ADR-024
//! D-04) over the FFI.
//!
//! A vault opens only with its key, runs every call on its owner thread (see
//! [`crate::handle`]), and is closed on relock. IDs cross the boundary as
//! lowercase hyphenated UUID strings; recipe text crosses as the exact Cooklang
//! string. Errors never carry recipe content.

use std::path::PathBuf;
use std::sync::Arc;

use fond_core::scale::{ScaleFactor, ScaleOptions, scale_recipe_with};
use fond_domain::Recipe;
use fond_store::vault::{
    CookImportOutcome, CookImportStatus, ImportOutcome, MAX_IMPORT_TEXT_JSON_LEN, PhotoInfo,
    ProjectedRecipe, ProjectionStatus, RebuildReport, RecipeView, RefreshStep, SaveOutcome,
    SourceKey, TagCount, Thumbnail,
};
use fond_store::{DB_KEY_LEN, DbKey, Vault};
use fond_timeline::{build_timeline, try_schedule_backward};
use uuid::Uuid;
use zeroize::Zeroize;

use crate::client::parse_naive_datetime;
use crate::dto::{RecipeDto, ScaleFactorDto, ScaledRecipeDto, ScheduledTimelineDto, TimelineDto};
use crate::error::FondError;
use crate::handle::{Ctx, DbHandle};

/// File name of the vault inside the data directory.
const VAULT_FILE: &str = "vault.db";

/// The time one projection refresh step may take before yielding to queued
/// jobs (spec 006, research R6).
const REFRESH_STEP_BUDGET: std::time::Duration = std::time::Duration::from_millis(15);

/// What [`FondVault::refresh_projections_if_due`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ProjectionRefreshDto {
    /// Nothing was due (or a newer build made the stored rows).
    Current,
    /// Every recipe was re-projected; `parse_errors` of them kept their raw
    /// row because their text doesn't parse.
    Refreshed { projected: u64, parse_errors: u64 },
}

/// A visible recipe in the vault, from the projection.
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultRecipeSummaryDto {
    pub id: String,
    /// Display slug (`-2`, `-3` … when several recipes share a slug).
    pub slug: String,
    pub title: String,
    pub description: String,
    pub source: String,
    pub servings: String,
    /// Total time as written in the recipe.
    pub total_time: String,
    pub total_time_minutes: Option<u32>,
    pub tags: Vec<String>,
    /// The photo to show for the recipe (live, bytes present), if any.
    pub cover_photo_id: Option<String>,
    /// The cover's current image version; it changes when the photo is
    /// replaced, so caches key on it.
    pub cover_asset_id: Option<String>,
    pub in_conflict: bool,
    /// The displayed text did not parse; the title falls back to the slug.
    pub parse_error: bool,
    /// The owner's rating, 1–5.
    pub rating: Option<u8>,
    /// When the owner last finished cooking it (Unix seconds).
    pub last_cooked: Option<i64>,
}

impl From<ProjectedRecipe> for VaultRecipeSummaryDto {
    fn from(r: ProjectedRecipe) -> Self {
        Self {
            id: r.id.to_string(),
            slug: r.slug,
            title: r.title,
            description: r.description,
            source: r.source,
            servings: r.servings,
            total_time: r.total_time,
            total_time_minutes: r.total_time_minutes,
            tags: r.tags,
            cover_photo_id: r.cover_photo.map(|id| id.to_string()),
            cover_asset_id: r.cover_asset.map(|id| id.to_string()),
            in_conflict: r.in_conflict,
            parse_error: r.parse_error,
            rating: r.rating,
            last_cooked: r
                .last_cooked
                .as_deref()
                .and_then(crate::journal::seconds_of),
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

/// A tag on visible recipes and how many carry it.
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultTagDto {
    pub name: String,
    pub count: u64,
}

impl From<TagCount> for VaultTagDto {
    fn from(t: TagCount) -> Self {
        Self {
            name: t.name,
            count: t.count,
        }
    }
}

/// A live photo of a recipe.
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultPhotoDto {
    pub id: String,
    pub recipe_id: String,
    /// The current image version; thumbnails are made from it.
    pub asset_id: String,
    pub pos: u16,
    pub len: u64,
    /// Whether the image bytes are in the vault (not a pending download).
    pub available: bool,
}

impl VaultPhotoDto {
    pub(crate) fn new(p: PhotoInfo, available: bool) -> Self {
        Self {
            id: p.id.to_string(),
            recipe_id: p.recipe.to_string(),
            asset_id: p.asset.to_string(),
            pos: p.pos,
            len: p.len,
            available,
        }
    }
}

/// Everything the recipe screen shows: the text and state, the parsed recipe,
/// and the live photos.
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultRecipeDetailDto {
    pub recipe: VaultRecipeDto,
    /// `None` when the text does not parse; show `recipe.text` instead.
    pub parsed: Option<RecipeDto>,
    pub photos: Vec<VaultPhotoDto>,
}

/// A photo's image bytes and the image version they belong to.
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultPhotoBytesDto {
    pub asset_id: String,
    pub bytes: Vec<u8>,
}

/// A stored thumbnail and the image version it was made from.
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultThumbnailDto {
    pub asset_id: String,
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Result of importing a `.cook` file.
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultImportOutcomeDto {
    pub recipe_id: String,
    /// False when this exact file was imported before (nothing was written).
    pub created: bool,
}

/// A `.cook` file from a folder scan, for [`FondVault::classify_cook_files`].
#[derive(Debug, Clone, uniffi::Record)]
pub struct CookFileProbeDto {
    /// BLAKE3 of the bytes, lowercase hex.
    pub digest: String,
    pub slug: String,
    pub text_json_len: u64,
}

/// Where a `.cook` file would land if imported now.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CookFileStatusDto {
    New,
    /// Already imported and still in the library.
    Imported {
        recipe_id: String,
    },
    /// Imported before, then deleted; importing again won't bring it back.
    ImportedThenDeleted {
        recipe_id: String,
    },
    /// Same name as a recipe in the library (`recipe_id`) or as an earlier
    /// file in this folder (`None`), with different text.
    SameName {
        recipe_id: Option<String>,
    },
    /// Too long to fit one vault change.
    TooLarge,
}

/// Result of [`FondVault::import_cook_recipe`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CookImportResultDto {
    Created {
        recipe_id: String,
        photos: u32,
    },
    /// These bytes were imported before; nothing was written.
    Existing {
        recipe_id: String,
    },
    /// A recipe with this name exists and a copy wasn't allowed; nothing was
    /// written.
    SameName {
        recipe_id: String,
    },
    /// The file no longer matches the preview; nothing was written.
    ChangedSincePreview,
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

pub(crate) fn parse_id(what: &str, s: &str) -> Result<Uuid, FondError> {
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
    pub(crate) handle: DbHandle<Vault>,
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

    /// Visible recipes, by display slug; only those tagged `tag` when given.
    pub fn list_recipes(
        &self,
        tag: Option<String>,
    ) -> Result<Vec<VaultRecipeSummaryDto>, FondError> {
        self.handle.run(move |ctx| {
            Ok(ctx
                .db
                .list_recipes(tag.as_deref())?
                .into_iter()
                .map(Into::into)
                .collect())
        })
    }

    /// Tags on visible recipes with their counts, most-used first.
    pub fn list_tags(&self) -> Result<Vec<VaultTagDto>, FondError> {
        self.handle
            .run(|ctx| Ok(ctx.db.list_tags()?.into_iter().map(Into::into).collect()))
    }

    /// Full-text search over title, ingredients, steps, and tags, best match
    /// first; only recipes tagged `tag` when given. Raw user input is safe.
    pub fn search(
        &self,
        query: String,
        tag: Option<String>,
    ) -> Result<Vec<VaultRecipeSummaryDto>, FondError> {
        self.handle.run(move |ctx| {
            Ok(ctx
                .db
                .search(&query, tag.as_deref())?
                .into_iter()
                .map(Into::into)
                .collect())
        })
    }

    /// A visible recipe with its parsed content and photos, or `None` if it is
    /// unknown or deleted.
    pub fn get_recipe_detail(&self, id: String) -> Result<Option<VaultRecipeDetailDto>, FondError> {
        let id = parse_id("id", &id)?;
        self.handle.run(move |ctx| {
            let Some(doc) = ctx.db.recipe_document(id)? else {
                return Ok(None);
            };
            let photos = ctx
                .db
                .browse_photos(id)?
                .into_iter()
                .map(|(p, available)| VaultPhotoDto::new(p, available))
                .collect();
            Ok(Some(VaultRecipeDetailDto {
                recipe: doc.view.into(),
                parsed: doc.recipe.map(Into::into),
                photos,
            }))
        })
    }

    /// Scale a visible recipe's quantities (times are never changed). `rules`
    /// applies the rule-based engine; otherwise scaling is linear.
    pub fn scale_recipe(
        &self,
        id: String,
        factor: ScaleFactorDto,
        rules: bool,
    ) -> Result<ScaledRecipeDto, FondError> {
        let recipe = self.parsed(&id)?;
        let factor = match factor {
            ScaleFactorDto::Multiplier { value } => ScaleFactor::Multiplier(value),
            ScaleFactorDto::ToServings { servings } => ScaleFactor::ToServings(servings),
        };
        Ok(scale_recipe_with(&recipe, factor, ScaleOptions { rules })?.into())
    }

    /// A visible recipe's cooking timeline.
    pub fn build_timeline(&self, id: String) -> Result<TimelineDto, FondError> {
        Ok(build_timeline(&self.parsed(&id)?).into())
    }

    /// A visible recipe's timeline scheduled backward from `serve_at` (ISO 8601
    /// local datetime, e.g. `2026-01-31T18:30`).
    pub fn schedule_timeline(
        &self,
        id: String,
        serve_at: String,
    ) -> Result<ScheduledTimelineDto, FondError> {
        let recipe = self.parsed(&id)?;
        let serve_at = parse_naive_datetime(&serve_at)?;
        Ok(try_schedule_backward(&build_timeline(&recipe), serve_at)
            .map_err(crate::cook::too_long)?
            .into())
    }

    /// Import a `.cook` file's exact bytes (valid UTF-8). The same bytes always
    /// map to the same recipe, so importing them again writes nothing. The slug
    /// comes from the file name (else the title).
    pub fn import_cook_file(
        &self,
        file_name: String,
        bytes: Vec<u8>,
    ) -> Result<VaultImportOutcomeDto, FondError> {
        let key = SourceKey::cook_file(&bytes);
        let text = String::from_utf8(bytes).map_err(|_| FondError::InvalidArgument {
            message: "a .cook file must be valid UTF-8".into(),
        })?;
        self.handle.run(move |ctx| {
            // Parses the text, so it runs under the owner thread's panic guard.
            let slug = fond_import::cook_folder::import_slug(&file_name, &text);
            Ok(
                match ctx.db.import_recipe(&key, &text, Some(&slug), None)? {
                    ImportOutcome::Created { recipe, .. } => VaultImportOutcomeDto {
                        recipe_id: recipe.to_string(),
                        created: true,
                    },
                    ImportOutcome::Existing { recipe, .. } => VaultImportOutcomeDto {
                        recipe_id: recipe.to_string(),
                        created: false,
                    },
                },
            )
        })
    }

    /// Classify scanned `.cook` files, in folder order, for an import preview.
    /// A file whose slug an earlier new file in the list already uses is a
    /// `SameName` copy too, matching what the import will do.
    pub fn classify_cook_files(
        &self,
        probes: Vec<CookFileProbeDto>,
    ) -> Result<Vec<CookFileStatusDto>, FondError> {
        let keys = probes
            .iter()
            .map(|p| SourceKey::cook_digest(&p.digest).map_err(FondError::from))
            .collect::<Result<Vec<_>, _>>()?;
        self.handle.run(move |ctx| {
            let mut claimed = std::collections::HashSet::new();
            let mut out = Vec::with_capacity(probes.len());
            for (probe, key) in probes.iter().zip(&keys) {
                if ctx.is_cancelled() {
                    return Err(FondError::Cancelled);
                }
                let too_large = probe.text_json_len > MAX_IMPORT_TEXT_JSON_LEN as u64;
                let status = match ctx.db.classify_cook_import(key, &probe.slug)? {
                    CookImportStatus::Imported {
                        recipe,
                        visible: true,
                    } => CookFileStatusDto::Imported {
                        recipe_id: recipe.to_string(),
                    },
                    CookImportStatus::Imported {
                        recipe,
                        visible: false,
                    } => CookFileStatusDto::ImportedThenDeleted {
                        recipe_id: recipe.to_string(),
                    },
                    // Too long to import, whatever its name.
                    _ if too_large => CookFileStatusDto::TooLarge,
                    CookImportStatus::SameName { recipe } => CookFileStatusDto::SameName {
                        recipe_id: Some(recipe.to_string()),
                    },
                    CookImportStatus::New if !claimed.insert(probe.slug.clone()) => {
                        CookFileStatusDto::SameName { recipe_id: None }
                    }
                    CookImportStatus::New => CookFileStatusDto::New,
                };
                out.push(status);
            }
            Ok(out)
        })
    }

    /// Import one previewed `.cook` file with its photos (cover first) as a
    /// single change: all of it, or nothing. `expected_digest` is the digest
    /// the preview showed; different bytes are refused. With
    /// `allow_same_name` false, a recipe whose name is now taken is skipped.
    pub fn import_cook_recipe(
        &self,
        file_name: String,
        bytes: Vec<u8>,
        photos: Vec<Vec<u8>>,
        expected_digest: String,
        allow_same_name: bool,
    ) -> Result<CookImportResultDto, FondError> {
        if fond_import::cook_folder::cook_digest(&bytes) != expected_digest {
            return Ok(CookImportResultDto::ChangedSincePreview);
        }
        let key = SourceKey::cook_file(&bytes);
        let text = String::from_utf8(bytes).map_err(|_| FondError::InvalidArgument {
            message: "a .cook file must be valid UTF-8".into(),
        })?;
        self.handle.run(move |ctx| {
            // Parses the text, so it runs under the owner thread's panic guard.
            let slug = fond_import::cook_folder::import_slug(&file_name, &text);
            let refs: Vec<&[u8]> = photos.iter().map(Vec::as_slice).collect();
            Ok(
                match ctx
                    .db
                    .import_cook_with_photos(&key, &text, &slug, &refs, allow_same_name)?
                {
                    CookImportOutcome::Created { recipe, photos } => CookImportResultDto::Created {
                        recipe_id: recipe.to_string(),
                        photos: photos as u32,
                    },
                    CookImportOutcome::Existing { recipe } => CookImportResultDto::Existing {
                        recipe_id: recipe.to_string(),
                    },
                    CookImportOutcome::SameName { recipe } => CookImportResultDto::SameName {
                        recipe_id: recipe.to_string(),
                    },
                },
            )
        })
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

    /// Live photos of a visible recipe in order (empty for a deleted one).
    pub fn photos(&self, recipe_id: String) -> Result<Vec<VaultPhotoDto>, FondError> {
        let recipe = parse_id("recipe_id", &recipe_id)?;
        self.handle.run(move |ctx| {
            Ok(ctx
                .db
                .browse_photos(recipe)?
                .into_iter()
                .map(|(p, available)| VaultPhotoDto::new(p, available))
                .collect())
        })
    }

    /// A photo's current image with the version it belongs to, or `None`
    /// unless the photo is live, its recipe visible, and its bytes downloaded.
    pub fn photo_bytes(&self, photo_id: String) -> Result<Option<VaultPhotoBytesDto>, FondError> {
        let photo = parse_id("photo_id", &photo_id)?;
        self.handle.run(move |ctx| {
            Ok(ctx
                .db
                .browse_photo_bytes(photo)?
                .map(|(asset, bytes)| VaultPhotoBytesDto {
                    asset_id: asset.to_string(),
                    bytes,
                }))
        })
    }

    /// The stored thumbnail of a photo's current image, if any.
    pub fn photo_thumbnail(
        &self,
        photo_id: String,
    ) -> Result<Option<VaultThumbnailDto>, FondError> {
        let photo = parse_id("photo_id", &photo_id)?;
        self.handle.run(move |ctx| {
            Ok(ctx
                .db
                .browse_photo_thumbnail(photo)?
                .map(|t| VaultThumbnailDto {
                    asset_id: t.asset.to_string(),
                    bytes: t.thumbnail.bytes,
                    width: t.thumbnail.width,
                    height: t.thumbnail.height,
                }))
        })
    }

    /// Store a thumbnail made from `asset_id`. Dropped (returns `false`) when the
    /// photo was removed, its recipe deleted, or its image replaced since.
    pub fn set_photo_thumbnail(
        &self,
        photo_id: String,
        asset_id: String,
        bytes: Vec<u8>,
        width: u32,
        height: u32,
    ) -> Result<bool, FondError> {
        let photo = parse_id("photo_id", &photo_id)?;
        let asset = parse_id("asset_id", &asset_id)?;
        self.handle.run(move |ctx| {
            let thumbnail = Thumbnail {
                bytes,
                width,
                height,
            };
            Ok(ctx.db.set_browse_thumbnail(photo, asset, &thumbnail)?)
        })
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

    /// Bring stored search text and structured recipe rows up to this
    /// build's reading of recipes, if an earlier build made them (#265).
    /// Runs in short steps, each its own vault job, so the owner's own work
    /// interleaves; every step replaces whole recipes. Closing or replacing
    /// the vault ends it with `Closed` or `Cancelled`, and the next call
    /// carries on from the start.
    pub fn refresh_projections_if_due(&self) -> Result<ProjectionRefreshDto, FondError> {
        let status = self.handle.run(|ctx| {
            let status = ctx.db.projection_status()?;
            if status == ProjectionStatus::Current && ctx.db.count_recipes()? == 0 {
                ctx.db.mark_projection_current()?;
            }
            Ok(status)
        })?;
        if status != ProjectionStatus::Due {
            return Ok(ProjectionRefreshDto::Current);
        }
        let (mut projected, mut parse_errors) = (0u64, 0u64);
        let mut after = None;
        loop {
            let step = self
                .handle
                .run(move |ctx| Ok(ctx.db.refresh_step(after, REFRESH_STEP_BUDGET)?))?;
            let (p, e) = match step {
                RefreshStep::Next {
                    after: next,
                    projected,
                    parse_errors,
                } => {
                    after = Some(next);
                    (projected, parse_errors)
                }
                RefreshStep::Done {
                    projected,
                    parse_errors,
                } => (projected, parse_errors),
            };
            projected += p as u64;
            parse_errors += e as u64;
            if matches!(step, RefreshStep::Done { .. }) {
                return Ok(ProjectionRefreshDto::Refreshed {
                    projected,
                    parse_errors,
                });
            }
        }
    }
}

impl FondVault {
    /// The parsed displayed text of a visible recipe.
    fn parsed(&self, id: &str) -> Result<Recipe, FondError> {
        let id = parse_id("id", id)?;
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            let doc = ctx
                .db
                .recipe_document(id)?
                .ok_or_else(|| FondError::RecordNotFound {
                    what: format!("recipe {id}"),
                })?;
            doc.recipe.ok_or_else(|| FondError::Parse {
                message: "the recipe text could not be parsed".into(),
            })
        })
    }
}
