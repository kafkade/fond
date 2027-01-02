//! Paprika import and the import review queue on [`FondVault`] (spec 007).
//! IDs cross as lowercase hyphenated UUID text; errors never carry recipe
//! text.

use fond_store::vault::{
    Draft, DraftSave, DraftSummary, DraftWrite, ImportProbe, ImportStatus, ImportWrite, NewImport,
    SourceKey, SourceNamespace,
};

use crate::error::FondError;
use crate::journal::seconds_of;
use crate::paprika::PaprikaRecipeDto;
use crate::vault::{FondVault, parse_id};

/// A scanned Paprika recipe, for [`FondVault::classify_paprika`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PaprikaProbeDto {
    pub uid: String,
    pub slug: String,
    pub text_json_len: u64,
}

/// Where an import would land if made now.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ImportStatusDto {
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
    /// new recipe in the same list (`None`).
    SameName {
        recipe_id: Option<String>,
    },
    /// A draft for this recipe waits in the review queue.
    WaitingForReview {
        draft_id: String,
    },
    /// Too long to fit one vault change.
    TooLong,
}

impl From<ImportStatus> for ImportStatusDto {
    fn from(s: ImportStatus) -> Self {
        match s {
            ImportStatus::New => Self::New,
            ImportStatus::Imported {
                recipe,
                visible: true,
            } => Self::Imported {
                recipe_id: recipe.to_string(),
            },
            ImportStatus::Imported {
                recipe,
                visible: false,
            } => Self::ImportedThenDeleted {
                recipe_id: recipe.to_string(),
            },
            ImportStatus::SameName { recipe } => Self::SameName {
                recipe_id: recipe.map(|r| r.to_string()),
            },
            ImportStatus::WaitingForReview { draft } => Self::WaitingForReview {
                draft_id: draft.to_string(),
            },
            ImportStatus::TooLong => Self::TooLong,
        }
    }
}

/// Result of [`FondVault::import_paprika_recipe`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PaprikaImportResultDto {
    /// The recipe, its photos, rating, and note were written as one change.
    Created { recipe_id: String, photos: u32 },
    /// The recipe needs review and was queued; nothing else was written.
    Queued { draft_id: String },
    /// This recipe was imported before; nothing was written.
    Existing { recipe_id: String },
    /// A draft for this recipe is already queued; nothing changed.
    AlreadyWaiting { draft_id: String },
    /// A recipe with this name exists and a copy wasn't allowed; nothing was
    /// written.
    SameName { recipe_id: String },
}

/// Where a queued draft came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ImportSourceKindDto {
    Paprika,
    Url,
    Cook,
    Capture,
}

impl From<SourceNamespace> for ImportSourceKindDto {
    fn from(n: SourceNamespace) -> Self {
        match n {
            SourceNamespace::Paprika => Self::Paprika,
            SourceNamespace::Url => Self::Url,
            SourceNamespace::Cook => Self::Cook,
            SourceNamespace::Capture => Self::Capture,
        }
    }
}

/// A queued draft, for the review list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportDraftSummaryDto {
    pub id: String,
    pub title: String,
    pub source: ImportSourceKindDto,
    pub warning_count: u32,
    pub photo_count: u32,
    /// Unix seconds.
    pub created: i64,
}

impl From<DraftSummary> for ImportDraftSummaryDto {
    fn from(d: DraftSummary) -> Self {
        Self {
            id: d.id.to_string(),
            title: d.title,
            source: d.namespace.into(),
            warning_count: u32::try_from(d.warning_count).unwrap_or(u32::MAX),
            photo_count: u32::try_from(d.photo_count).unwrap_or(u32::MAX),
            created: seconds_of(&d.created_at).unwrap_or_default(),
        }
    }
}

/// Everything in a queued draft.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportDraftDto {
    pub id: String,
    pub source: ImportSourceKindDto,
    pub title: String,
    pub slug: String,
    /// Whether saving may make a second recipe with a taken name.
    pub allow_same_name: bool,
    /// Cooklang text as converted.
    pub text: String,
    pub warnings: Vec<String>,
    pub rating: Option<u8>,
    pub note: Option<String>,
    pub label: Option<String>,
    /// Main photo first.
    pub photos: Vec<Vec<u8>>,
    /// Unix seconds.
    pub created: i64,
}

impl From<Draft> for ImportDraftDto {
    fn from(d: Draft) -> Self {
        Self {
            id: d.id.to_string(),
            source: d.source.namespace().into(),
            title: d.title,
            slug: d.slug,
            allow_same_name: d.allow_same_name,
            text: d.text,
            warnings: d.warnings,
            rating: d.rating,
            note: d.note,
            label: d.label,
            photos: d.photos,
            created: seconds_of(&d.created_at).unwrap_or_default(),
        }
    }
}

/// Result of [`FondVault::save_import_draft`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum DraftSaveDto {
    /// The recipe was imported and the draft removed.
    Saved { recipe_id: String },
    /// The recipe was imported meanwhile: the draft was removed and nothing
    /// else written.
    Existing { recipe_id: String },
    /// A recipe uses the draft's name and it doesn't allow a copy; nothing
    /// was written and the draft stays.
    SameName { recipe_id: String },
    /// No such draft.
    Missing,
}

impl From<DraftSave> for DraftSaveDto {
    fn from(s: DraftSave) -> Self {
        match s {
            DraftSave::Saved { recipe } => Self::Saved {
                recipe_id: recipe.to_string(),
            },
            DraftSave::Existing { recipe } => Self::Existing {
                recipe_id: recipe.to_string(),
            },
            DraftSave::SameName { recipe } => Self::SameName {
                recipe_id: recipe.to_string(),
            },
            DraftSave::Missing => Self::Missing,
        }
    }
}

#[uniffi::export]
impl FondVault {
    /// Classify scanned Paprika recipes, in file order, for an import preview.
    pub fn classify_paprika(
        &self,
        probes: Vec<PaprikaProbeDto>,
    ) -> Result<Vec<ImportStatusDto>, FondError> {
        let probes = probes
            .into_iter()
            .map(|p| {
                Ok(ImportProbe {
                    source: SourceKey::paprika(&p.uid)?,
                    slug: p.slug,
                    text_json_len: p.text_json_len,
                })
            })
            .collect::<Result<Vec<_>, FondError>>()?;
        self.handle.run(move |ctx| {
            if ctx.is_cancelled() {
                return Err(FondError::Cancelled);
            }
            Ok(ctx
                .db
                .classify_imports(&probes)?
                .into_iter()
                .map(Into::into)
                .collect())
        })
    }

    /// Import one Paprika recipe read from the export. With no warnings (the
    /// reader's plus `extra_warnings`, such as photos the app left out) it is
    /// written with its photos, rating, and note as one change; otherwise it
    /// is queued for review. With `allow_same_name` false, a recipe whose
    /// name is taken is skipped (or saved later only if a copy is allowed).
    pub fn import_paprika_recipe(
        &self,
        recipe: PaprikaRecipeDto,
        extra_warnings: Vec<String>,
        allow_same_name: bool,
    ) -> Result<PaprikaImportResultDto, FondError> {
        let source = SourceKey::paprika(&recipe.uid)?;
        self.handle.run(move |ctx| {
            let import = NewImport {
                source,
                title: &recipe.title,
                slug: &recipe.slug,
                text: &recipe.text,
                photos: recipe.photos.iter().map(Vec::as_slice).collect(),
                rating: recipe.rating,
                note: recipe.note.as_deref(),
                label: None,
            };
            let mut warnings = recipe.warnings.clone();
            warnings.extend(extra_warnings);
            Ok(if warnings.is_empty() {
                match ctx.db.import_with_extras(&import, allow_same_name)? {
                    ImportWrite::Created { recipe, photos } => PaprikaImportResultDto::Created {
                        recipe_id: recipe.to_string(),
                        photos: u32::try_from(photos).unwrap_or(u32::MAX),
                    },
                    ImportWrite::Existing { recipe } => PaprikaImportResultDto::Existing {
                        recipe_id: recipe.to_string(),
                    },
                    ImportWrite::SameName { recipe } => PaprikaImportResultDto::SameName {
                        recipe_id: recipe.to_string(),
                    },
                }
            } else {
                match ctx
                    .db
                    .add_import_draft(&import, &warnings, allow_same_name)?
                {
                    DraftWrite::Added { draft } => PaprikaImportResultDto::Queued {
                        draft_id: draft.to_string(),
                    },
                    DraftWrite::Existing { recipe } => PaprikaImportResultDto::Existing {
                        recipe_id: recipe.to_string(),
                    },
                    DraftWrite::AlreadyWaiting { draft } => {
                        PaprikaImportResultDto::AlreadyWaiting {
                            draft_id: draft.to_string(),
                        }
                    }
                }
            })
        })
    }

    /// The review queue, oldest first.
    pub fn import_drafts(&self) -> Result<Vec<ImportDraftSummaryDto>, FondError> {
        self.handle.run(|ctx| {
            Ok(ctx
                .db
                .import_drafts()?
                .into_iter()
                .map(Into::into)
                .collect())
        })
    }

    /// Everything in one draft, photos included; `None` when it's gone.
    pub fn import_draft(&self, id: String) -> Result<Option<ImportDraftDto>, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx| Ok(ctx.db.import_draft(id)?.map(Into::into)))
    }

    /// How many drafts wait for review.
    pub fn import_draft_count(&self) -> Result<u32, FondError> {
        self.handle.run(|ctx| Ok(ctx.db.import_draft_count()?))
    }

    /// Save a draft with `text` (the owner may have edited it) as a new
    /// recipe with the draft's photos, rating, and note, and remove the
    /// draft, as one change.
    pub fn save_import_draft(&self, id: String, text: String) -> Result<DraftSaveDto, FondError> {
        let id = parse_id("id", &id)?;
        self.handle
            .run(move |ctx| Ok(ctx.db.save_import_draft(id, &text)?.into()))
    }

    /// Remove drafts and their photos; returns how many were removed.
    pub fn discard_import_drafts(&self, ids: Vec<String>) -> Result<u32, FondError> {
        let ids = ids
            .iter()
            .map(|id| parse_id("ids", id))
            .collect::<Result<Vec<_>, _>>()?;
        self.handle.run(move |ctx| {
            let removed = ctx.db.discard_import_drafts(&ids)?;
            Ok(u32::try_from(removed).unwrap_or(u32::MAX))
        })
    }
}
