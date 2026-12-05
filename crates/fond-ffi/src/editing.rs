//! Editing on the vault over the FFI (#181): Cooklang fields for the editor's
//! form (parsed and applied in Rust, losslessly), and vault changes that save
//! text and photos together, restore, list Recently Deleted, purge removed
//! photo bytes, and resolve conflicts by the versions the owner compared.

use std::panic::{AssertUnwindSafe, catch_unwind};

use fond_domain::{BlockKind, CookDocument, parse_cook};
use fond_store::vault::{EditOutcome, KeepOutcome, PhotoEdits, PhotoSlot, PhotoSnapshot};
use uuid::Uuid;

use crate::dto::{CookBlockKindDto, IngredientDto};
use crate::error::FondError;
use crate::vault::{FondVault, VaultPhotoDto, parse_id};

fn guarded<T>(f: impl FnOnce() -> Result<T, FondError>) -> Result<T, FondError> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        Err(FondError::Internal {
            message: "editing failed unexpectedly".into(),
        })
    })
}

/// One metadata field in the form.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CookFieldDto {
    pub value: Option<String>,
    /// False when the value can only be edited as Cooklang text (a multi-line
    /// or structured value, a repeated key, or `>>` metadata).
    pub editable: bool,
}

/// A body block in the form, with where it came from.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CookEditBlockDto {
    /// Index of the block in the text the fields were read from; `None` for
    /// a new block. Pass it back unchanged, even when moving the block.
    pub origin: Option<u32>,
    pub kind: CookBlockKindDto,
    pub text: String,
    /// False for `>> key: value` metadata lines, which only Cooklang edits:
    /// keep them, unchanged.
    pub editable: bool,
}

/// A recipe's editable fields.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CookEditFieldsDto {
    pub title: CookFieldDto,
    pub servings: CookFieldDto,
    pub description: CookFieldDto,
    pub source: CookFieldDto,
    pub source_url: CookFieldDto,
    pub prep_time: CookFieldDto,
    pub cook_time: CookFieldDto,
    pub total_time: CookFieldDto,
    pub tags: Vec<String>,
    pub tags_editable: bool,
    pub blocks: Vec<CookEditBlockDto>,
}

/// `(primary key, aliases)` of each form field, in form order.
const FIELDS: [(&str, &[&str]); 8] = [
    ("title", &["title"]),
    ("servings", &["servings"]),
    ("description", &["description"]),
    ("source", &["source"]),
    ("source url", &["source url", "source_url"]),
    ("prep time", &["prep time", "prep_time"]),
    ("cook time", &["cook time", "cook_time"]),
    ("total time", &["total time", "total_time"]),
];

fn kind(k: BlockKind) -> CookBlockKindDto {
    match k {
        BlockKind::Step => CookBlockKindDto::Step,
        BlockKind::Section => CookBlockKindDto::Section,
        BlockKind::Note => CookBlockKindDto::Note,
        BlockKind::Comment => CookBlockKindDto::Comment,
        BlockKind::BlockComment => CookBlockKindDto::BlockComment,
    }
}

impl CookEditFieldsDto {
    fn fields(&self) -> [&CookFieldDto; 8] {
        [
            &self.title,
            &self.servings,
            &self.description,
            &self.source,
            &self.source_url,
            &self.prep_time,
            &self.cook_time,
            &self.total_time,
        ]
    }
}

fn read_fields(doc: &CookDocument) -> CookEditFieldsDto {
    let field = |keys: &[&str]| CookFieldDto {
        value: doc.get(keys),
        editable: doc.scalar_editable(keys),
    };
    CookEditFieldsDto {
        title: field(FIELDS[0].1),
        servings: field(FIELDS[1].1),
        description: field(FIELDS[2].1),
        source: field(FIELDS[3].1),
        source_url: field(FIELDS[4].1),
        prep_time: field(FIELDS[5].1),
        cook_time: field(FIELDS[6].1),
        total_time: field(FIELDS[7].1),
        tags: doc.tags(),
        tags_editable: doc.tags_editable(),
        blocks: doc
            .blocks()
            .iter()
            .enumerate()
            .map(|(i, b)| CookEditBlockDto {
                origin: Some(i as u32),
                kind: kind(b.kind),
                text: b.text.clone(),
                editable: !b.text.lines().any(|l| l.trim_start().starts_with(">>")),
            })
            .collect(),
    }
}

/// A tag fond can write as a list item without changing its meaning.
fn check_tags(tags: &[String]) -> Result<(), FondError> {
    for tag in tags {
        let t = tag.trim();
        let bad = t.contains(['\n', '\r', ',', '#'])
            || t.contains(": ")
            || t.ends_with(':')
            || t.starts_with([
                '[', ']', '{', '}', '"', '\'', '-', '&', '*', '!', '|', '>', '%', '@', '`',
            ]);
        if bad {
            return Err(FondError::InvalidArgument {
                message: format!(
                    "the tag “{t}” has characters a tag can't hold here (such as , # : or a leading [ or -)"
                ),
            });
        }
    }
    Ok(())
}

fn single_line(value: &Option<String>) -> Result<(), FondError> {
    if value.as_deref().is_some_and(|v| v.contains(['\n', '\r'])) {
        return Err(FondError::InvalidArgument {
            message: "line breaks aren't supported in this field; edit it as Cooklang".into(),
        });
    }
    Ok(())
}

/// The editable fields of a recipe's exact text.
#[uniffi::export]
pub fn cook_edit_fields(text: String) -> Result<CookEditFieldsDto, FondError> {
    guarded(|| Ok(read_fields(&CookDocument::parse(&text))))
}

/// `text` with `fields` applied. Only what changed is rewritten: an unchanged
/// field, tag list, or block keeps its exact bytes, so applying the fields
/// read from `text` returns `text`. Fields marked not editable are ignored.
#[uniffi::export]
pub fn apply_cook_edits(text: String, fields: CookEditFieldsDto) -> Result<String, FondError> {
    guarded(|| {
        let mut doc = CookDocument::parse(&text);
        let original = read_fields(&doc);
        for ((primary, keys), (new, old)) in FIELDS
            .iter()
            .zip(fields.fields().into_iter().zip(original.fields()))
        {
            if !old.editable || new.value == old.value {
                continue;
            }
            single_line(&new.value)?;
            doc.set_scalar(primary, keys, new.value.as_deref());
        }
        if original.tags_editable && fields.tags != original.tags {
            check_tags(&fields.tags)?;
            doc.set_tags(&fields.tags);
        }
        // `>>` metadata blocks stay, unchanged (only Cooklang edits them).
        for kept in original.blocks.iter().filter(|b| !b.editable) {
            let present = fields
                .blocks
                .iter()
                .any(|b| b.origin == kept.origin && b.text == kept.text);
            if !present {
                return Err(FondError::InvalidArgument {
                    message: "`>>` metadata lines can only be changed as Cooklang".into(),
                });
            }
        }
        let blocks: Vec<(Option<u32>, &str)> = fields
            .blocks
            .iter()
            .map(|b| (b.origin, b.text.as_str()))
            .collect();
        let same: Vec<(Option<u32>, &str)> = original
            .blocks
            .iter()
            .map(|b| (b.origin, b.text.as_str()))
            .collect();
        if blocks != same {
            doc.set_edited_blocks(
                fields
                    .blocks
                    .iter()
                    .filter(|b| !b.text.trim().is_empty())
                    .map(|b| (b.origin.map(|o| o as usize), b.text.clone()))
                    .collect(),
            );
        }
        Ok(doc.emit())
    })
}

/// Cooklang text for a new recipe from form fields.
#[uniffi::export]
pub fn new_cook_text(fields: CookEditFieldsDto) -> Result<String, FondError> {
    guarded(|| {
        for f in fields.fields() {
            single_line(&f.value)?;
        }
        check_tags(&fields.tags)?;
        let title = fields.title.value.clone().unwrap_or_default();
        if title.trim().is_empty() {
            return Err(FondError::InvalidArgument {
                message: "a recipe needs a title".into(),
            });
        }
        let steps: Vec<String> = fields.blocks.iter().map(|b| b.text.clone()).collect();
        let mut doc = CookDocument::new_recipe(
            title.trim(),
            fields.servings.value.as_deref(),
            &fields.tags,
            fields.description.value.as_deref(),
            fields.source.value.as_deref(),
            &steps,
        );
        for ((primary, keys), f) in FIELDS.iter().zip(fields.fields()).skip(4) {
            doc.set_scalar(primary, keys, f.value.as_deref());
        }
        Ok(doc.emit())
    })
}

/// Ingredients of step texts, for the form's live preview.
#[uniffi::export]
pub fn preview_step_ingredients(steps: Vec<String>) -> Result<Vec<IngredientDto>, FondError> {
    guarded(|| {
        let doc = CookDocument::new_recipe("Preview", None, &[], None, None, &steps);
        let recipe = parse_cook(&doc.emit(), "preview")?;
        Ok(recipe.ingredients.into_iter().map(Into::into).collect())
    })
}

/// Problems that keep Cooklang text from parsing (empty when it parses).
#[uniffi::export]
pub fn cook_text_problems(text: String) -> Vec<String> {
    guarded(|| {
        Ok(match parse_cook(&text, "recipe") {
            Ok(_) => Vec::new(),
            Err(e) => vec![e.to_string()],
        })
    })
    .unwrap_or_else(|e| vec![e.to_string()])
}

/// A live photo as the editor loaded it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PhotoSnapshotDto {
    pub photo_id: String,
    pub asset_id: String,
    pub pos: u16,
}

impl From<&VaultPhotoDto> for PhotoSnapshotDto {
    fn from(p: &VaultPhotoDto) -> Self {
        Self {
            photo_id: p.id.clone(),
            asset_id: p.asset_id.clone(),
            pos: p.pos,
        }
    }
}

/// A slot in the edited photo order.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PhotoSlotDto {
    Existing {
        photo_id: String,
    },
    /// The `index`th entry of `added`.
    New {
        index: u32,
    },
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PhotoReplaceDto {
    pub photo_id: String,
    pub bytes: Vec<u8>,
}

/// Photo changes staged in the editor.
#[derive(Debug, Clone, uniffi::Record)]
pub struct PhotoEditsDto {
    pub expected: Vec<PhotoSnapshotDto>,
    pub added: Vec<Vec<u8>>,
    pub replaced: Vec<PhotoReplaceDto>,
    pub removed: Vec<String>,
    /// Every remaining photo, cover first.
    pub order: Vec<PhotoSlotDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RecipeEditOutcomeDto {
    NoChange,
    /// `rev` is the new revision when the text changed; `in_conflict` when
    /// another version remains (the base was stale).
    Saved {
        rev: Option<String>,
        in_conflict: bool,
    },
    /// The photos changed since the editor loaded them; nothing was saved.
    StalePhotos,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RestoreOutcomeDto {
    pub rev: String,
    pub photos_restored: u32,
    pub photos_missing: u32,
}

/// Photos a recipe's delete removed that could come back.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RestorablePhotosDto {
    /// With their bytes on this device.
    pub present: u32,
    /// Without (they can't come back here).
    pub missing: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeletedRecipeDto {
    pub id: String,
    pub title: String,
    pub deleted_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RecipeHeadDto {
    pub rev: String,
    pub text: String,
    pub written_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum KeepVersionOutcomeDto {
    /// `copy_id` is the new recipe made for Keep Both.
    Resolved {
        rev: String,
        copy_id: Option<String>,
    },
    /// The versions changed since they were compared; nothing was written.
    Stale,
}

fn ids(what: &str, list: &[String]) -> Result<Vec<Uuid>, FondError> {
    list.iter().map(|s| parse_id(what, s)).collect()
}

/// Owned form of the staged edits, parsed before reaching the owner thread.
struct OwnedEdits {
    expected: Vec<PhotoSnapshot>,
    added: Vec<Vec<u8>>,
    replaced: Vec<(Uuid, Vec<u8>)>,
    removed: Vec<Uuid>,
    order: Vec<PhotoSlot>,
}

impl OwnedEdits {
    fn parse(dto: PhotoEditsDto) -> Result<Self, FondError> {
        Ok(Self {
            expected: dto
                .expected
                .iter()
                .map(|p| {
                    Ok(PhotoSnapshot {
                        photo: parse_id("photo_id", &p.photo_id)?,
                        asset: parse_id("asset_id", &p.asset_id)?,
                        pos: p.pos,
                    })
                })
                .collect::<Result<_, FondError>>()?,
            added: dto.added,
            replaced: dto
                .replaced
                .into_iter()
                .map(|r| Ok((parse_id("photo_id", &r.photo_id)?, r.bytes)))
                .collect::<Result<_, FondError>>()?,
            removed: ids("photo_id", &dto.removed)?,
            order: dto
                .order
                .iter()
                .map(|s| {
                    Ok(match s {
                        PhotoSlotDto::Existing { photo_id } => {
                            PhotoSlot::Existing(parse_id("photo_id", photo_id)?)
                        }
                        PhotoSlotDto::New { index } => PhotoSlot::New(*index as usize),
                    })
                })
                .collect::<Result<_, FondError>>()?,
        })
    }

    fn borrowed(&self) -> PhotoEdits<'_> {
        PhotoEdits {
            expected: self.expected.clone(),
            added: self.added.iter().map(Vec::as_slice).collect(),
            replaced: self
                .replaced
                .iter()
                .map(|(p, b)| (*p, b.as_slice()))
                .collect(),
            removed: self.removed.clone(),
            order: self.order.clone(),
        }
    }
}

#[uniffi::export]
impl FondVault {
    /// Save an edit: `text` (a new revision on `base_rev`; `None` to keep the
    /// text) and staged photo changes (`None` for none), as one change or not
    /// at all.
    pub fn save_recipe_edit(
        &self,
        id: String,
        base_rev: String,
        text: Option<String>,
        photos: Option<PhotoEditsDto>,
    ) -> Result<RecipeEditOutcomeDto, FondError> {
        let id = parse_id("id", &id)?;
        let base = parse_id("base_rev", &base_rev)?;
        let photos = photos.map(OwnedEdits::parse).transpose()?;
        self.handle.run(move |ctx| {
            let edits = photos.as_ref().map(OwnedEdits::borrowed);
            Ok(
                match ctx
                    .db
                    .save_recipe_edit(id, base, text.as_deref(), edits.as_ref())?
                {
                    EditOutcome::NoChange => RecipeEditOutcomeDto::NoChange,
                    EditOutcome::Saved { rev, in_conflict } => RecipeEditOutcomeDto::Saved {
                        rev: rev.map(|r| r.to_string()),
                        in_conflict,
                    },
                    EditOutcome::StalePhotos => RecipeEditOutcomeDto::StalePhotos,
                },
            )
        })
    }

    /// Create a recipe from exact text with its photos (cover first), in one
    /// change. The slug comes from the title. Returns the recipe's ID.
    pub fn create_recipe_with_photos(
        &self,
        text: String,
        photos: Vec<Vec<u8>>,
    ) -> Result<String, FondError> {
        self.handle.run(move |ctx| {
            let slug = fond_import::cook_folder::import_slug("", &text);
            let refs: Vec<&[u8]> = photos.iter().map(Vec::as_slice).collect();
            Ok(ctx
                .db
                .create_recipe_with_photos(&text, &slug, &refs)?
                .to_string())
        })
    }

    /// Restore a deleted recipe and the photos its delete removed (those
    /// whose bytes are still on this device).
    pub fn restore_recipe_with_photos(&self, id: String) -> Result<RestoreOutcomeDto, FondError> {
        let id = parse_id("id", &id)?;
        self.handle.run(move |ctx| {
            let out = ctx.db.restore_recipe_with_photos(id)?;
            Ok(RestoreOutcomeDto {
                rev: out.rev.to_string(),
                photos_restored: out.photos_restored,
                photos_missing: out.photos_missing,
            })
        })
    }

    /// Restore a deleted recipe's text alone (for one too large to come
    /// back with its photos at once). Returns the displayed revision.
    pub fn restore_recipe_text(&self, id: String) -> Result<String, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx| Ok(ctx.db.restore_recipe_text(id)?.to_string()))
    }

    /// Photos the recipe's delete removed that could still come back.
    pub fn restorable_photos(&self, id: String) -> Result<RestorablePhotosDto, FondError> {
        let id = parse_id("id", &id)?;
        self.handle.run(move |ctx| {
            let (present, missing) = ctx.db.restorable_photos(id)?;
            Ok(RestorablePhotosDto { present, missing })
        })
    }

    /// Bring back up to `limit` of those photos, each in its own change.
    pub fn restore_removed_photos(&self, id: String, limit: u32) -> Result<u32, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx| Ok(ctx.db.restore_removed_photos(id, limit)?))
    }

    /// Deleted recipes, most recently deleted first.
    pub fn list_deleted_recipes(&self) -> Result<Vec<DeletedRecipeDto>, FondError> {
        self.handle.run(|ctx| {
            Ok(ctx
                .db
                .list_deleted_recipes()?
                .into_iter()
                .map(|d| DeletedRecipeDto {
                    id: d.id.to_string(),
                    title: d.title,
                    deleted_ms: d.deleted_ms,
                })
                .collect())
        })
    }

    /// Clear bytes of photos removed more than 30 days ago that nothing
    /// unpublished still needs. Returns how many images were cleared.
    pub fn purge_removed_photo_bytes(&self) -> Result<u32, FondError> {
        self.handle
            .run(|ctx| Ok(ctx.db.purge_removed_photo_bytes()?))
    }

    /// A recipe's current versions, newest first.
    pub fn recipe_heads(&self, id: String) -> Result<Vec<RecipeHeadDto>, FondError> {
        let id = parse_id("id", &id)?;
        self.handle.run(move |ctx| {
            Ok(ctx
                .db
                .recipe_heads(id)?
                .into_iter()
                .map(|h| RecipeHeadDto {
                    rev: h.rev.to_string(),
                    text: h.text,
                    written_ms: h.written_ms,
                })
                .collect())
        })
    }

    /// Keep `keep`, one of the `reviewed` versions; with `copy`, that version
    /// also becomes its own recipe (text only).
    pub fn keep_recipe_version(
        &self,
        id: String,
        keep: String,
        copy: Option<String>,
        reviewed: Vec<String>,
    ) -> Result<KeepVersionOutcomeDto, FondError> {
        let id = parse_id("id", &id)?;
        let keep = parse_id("keep", &keep)?;
        let copy = copy.map(|c| parse_id("copy", &c)).transpose()?;
        let reviewed = ids("reviewed", &reviewed)?;
        self.handle.run(move |ctx| {
            Ok(
                match ctx.db.keep_recipe_version(id, keep, copy, &reviewed)? {
                    KeepOutcome::Resolved { rev, copy } => KeepVersionOutcomeDto::Resolved {
                        rev: rev.to_string(),
                        copy_id: copy.map(|c| c.to_string()),
                    },
                    KeepOutcome::Stale => KeepVersionOutcomeDto::Stale,
                },
            )
        })
    }

    /// Replace a photo's image only while it still shows `expected_asset_id`.
    /// Returns the new image version, or `None` when it had changed.
    pub fn replace_photo_if(
        &self,
        photo_id: String,
        expected_asset_id: String,
        bytes: Vec<u8>,
    ) -> Result<Option<String>, FondError> {
        let photo = parse_id("photo_id", &photo_id)?;
        let expected = parse_id("expected_asset_id", &expected_asset_id)?;
        self.handle.run(move |ctx| {
            Ok(ctx
                .db
                .replace_photo_if(photo, expected, &bytes)?
                .map(|a| a.to_string()))
        })
    }
}

/// Which lines of two versions differ, for the compare view.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChangedLinesDto {
    /// One entry per line of `a` (split on `\n`): true when it isn't in `b`.
    pub a: Vec<bool>,
    pub b: Vec<bool>,
}

/// Mark the lines of `a` and `b` that aren't part of their longest common
/// run of lines.
#[uniffi::export]
pub fn changed_lines(a: String, b: String) -> ChangedLinesDto {
    let la: Vec<&str> = a.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    let lb: Vec<&str> = b.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    // Bounded: versions of one recipe are a few hundred lines at most.
    let (n, m) = (la.len().min(4000), lb.len().min(4000));
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if la[i] == lb[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut out = ChangedLinesDto {
        a: vec![true; la.len()],
        b: vec![true; lb.len()],
    };
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if la[i] == lb[j] {
            out.a[i] = false;
            out.b[j] = false;
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}
