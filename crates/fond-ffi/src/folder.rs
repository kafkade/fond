//! [`CookFolder`]: a folder of Cooklang recipes the user picked, read for
//! import (#179). Scanning and reads run on the caller's thread, never on a
//! vault's owner thread, and never write to the folder. Panics become
//! `Internal` errors instead of crossing the FFI.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fond_import::cook_folder::{
    self, FolderError, FolderLayout, FolderScan, PhotoIssueKind, ScanLimits, ScanTruncation,
    SkipReason,
};

use crate::error::FondError;

fn guarded<T>(f: impl FnOnce() -> Result<T, FondError>) -> Result<T, FondError> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        Err(FondError::Internal {
            message: "reading the folder failed unexpectedly".into(),
        })
    })
}

impl From<FolderError> for FondError {
    fn from(e: FolderError) -> Self {
        match e {
            FolderError::Open(e) | FolderError::Read(e) => FondError::Io {
                message: e.to_string(),
            },
            FolderError::TooLarge { limit } => FondError::TooLarge {
                what: "this file".into(),
                limit,
            },
            FolderError::Cancelled => FondError::Cancelled,
            other => FondError::InvalidArgument {
                message: other.to_string(),
            },
        }
    }
}

/// Cancels a running [`CookFolder::scan`] or
/// [`PaprikaExport::scan`](crate::PaprikaExport::scan) from another thread.
#[derive(Debug, Default, uniffi::Object)]
pub struct ScanCancel {
    pub(crate) flag: AtomicBool,
}

#[uniffi::export]
impl ScanCancel {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CookFolderLayoutDto {
    /// A fond home: recipes under `recipes/`, photos under the folder.
    Home,
    /// `.cook` files anywhere in the folder.
    Plain,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CookFolderPhotoDto {
    /// Path below the picked folder; pass to [`CookFolder::read_photo`].
    pub path: String,
    pub len: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CookFolderPhotoIssueKindDto {
    Remote,
    OutsideFolder,
    Missing,
    NotAFile,
    TooLarge,
    TooMany,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CookFolderPhotoIssueDto {
    pub reference: String,
    pub kind: CookFolderPhotoIssueKindDto,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CookFolderRecipeDto {
    /// Path below the picked folder; pass to [`CookFolder::read_recipe`].
    pub path: String,
    /// Path below the recipe root, for display.
    pub display_path: String,
    pub file_name: String,
    pub title: String,
    pub slug: String,
    /// BLAKE3 of the bytes (lowercase hex): the `.cook` source key.
    pub digest: String,
    pub len: u64,
    pub text_json_len: u64,
    /// Cover first.
    pub photos: Vec<CookFolderPhotoDto>,
    pub photo_issues: Vec<CookFolderPhotoIssueDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CookFolderSkipReasonDto {
    NotText,
    Empty,
    TooLarge,
    Unreadable,
    NotDownloaded,
    Symlink,
    Duplicate { of: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CookFolderSkippedDto {
    pub display_path: String,
    pub reason: CookFolderSkipReasonDto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CookFolderTruncationDto {
    TooManyRecipes,
    TooManyEntries,
    ReadBudget,
    TooDeep,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CookFolderScanDto {
    pub layout: CookFolderLayoutDto,
    pub recipes: Vec<CookFolderRecipeDto>,
    pub skipped: Vec<CookFolderSkippedDto>,
    /// Set when the scan stopped at a limit.
    pub truncated: Option<CookFolderTruncationDto>,
}

impl From<FolderScan> for CookFolderScanDto {
    fn from(s: FolderScan) -> Self {
        Self {
            layout: match s.layout {
                FolderLayout::Home => CookFolderLayoutDto::Home,
                FolderLayout::Plain => CookFolderLayoutDto::Plain,
            },
            recipes: s
                .recipes
                .into_iter()
                .map(|r| CookFolderRecipeDto {
                    path: r.path,
                    display_path: r.display_path,
                    file_name: r.file_name,
                    title: r.title,
                    slug: r.slug,
                    digest: r.digest,
                    len: r.len,
                    text_json_len: r.text_json_len,
                    photos: r
                        .photos
                        .into_iter()
                        .map(|p| CookFolderPhotoDto {
                            path: p.path,
                            len: p.len,
                        })
                        .collect(),
                    photo_issues: r
                        .photo_issues
                        .into_iter()
                        .map(|i| CookFolderPhotoIssueDto {
                            reference: i.reference,
                            kind: match i.kind {
                                PhotoIssueKind::Remote => CookFolderPhotoIssueKindDto::Remote,
                                PhotoIssueKind::OutsideFolder => {
                                    CookFolderPhotoIssueKindDto::OutsideFolder
                                }
                                PhotoIssueKind::Missing => CookFolderPhotoIssueKindDto::Missing,
                                PhotoIssueKind::NotAFile => CookFolderPhotoIssueKindDto::NotAFile,
                                PhotoIssueKind::TooLarge => CookFolderPhotoIssueKindDto::TooLarge,
                                PhotoIssueKind::TooMany => CookFolderPhotoIssueKindDto::TooMany,
                            },
                        })
                        .collect(),
                })
                .collect(),
            skipped: s
                .skipped
                .into_iter()
                .map(|f| CookFolderSkippedDto {
                    display_path: f.display_path,
                    reason: match f.reason {
                        SkipReason::NotText => CookFolderSkipReasonDto::NotText,
                        SkipReason::Empty => CookFolderSkipReasonDto::Empty,
                        SkipReason::TooLarge => CookFolderSkipReasonDto::TooLarge,
                        SkipReason::Unreadable => CookFolderSkipReasonDto::Unreadable,
                        SkipReason::NotDownloaded => CookFolderSkipReasonDto::NotDownloaded,
                        SkipReason::Symlink => CookFolderSkipReasonDto::Symlink,
                        SkipReason::Duplicate { of } => CookFolderSkipReasonDto::Duplicate { of },
                    },
                })
                .collect(),
            truncated: s.truncated.map(|t| match t {
                ScanTruncation::TooManyRecipes => CookFolderTruncationDto::TooManyRecipes,
                ScanTruncation::TooManyEntries => CookFolderTruncationDto::TooManyEntries,
                ScanTruncation::ReadBudget => CookFolderTruncationDto::ReadBudget,
                ScanTruncation::TooDeep => CookFolderTruncationDto::TooDeep,
            }),
        }
    }
}

/// A folder of `.cook` files, pinned when opened: later reads re-walk from
/// that folder without following links. Read-only.
#[derive(Debug, uniffi::Object)]
pub struct CookFolder {
    inner: cook_folder::CookFolder,
    limits: ScanLimits,
}

#[uniffi::export]
impl CookFolder {
    /// Open the folder at `path`. On Apple platforms the caller holds the
    /// folder's security scope for as long as this object is used.
    #[uniffi::constructor]
    pub fn open(path: String) -> Result<Arc<Self>, FondError> {
        guarded(|| {
            Ok(Arc::new(Self {
                inner: cook_folder::CookFolder::open(Path::new(&path))?,
                limits: ScanLimits::default(),
            }))
        })
    }

    /// List the folder's recipes and what can't be imported. Reads only
    /// `.cook` files; checks `cancel` as it goes.
    pub fn scan(&self, cancel: Arc<ScanCancel>) -> Result<CookFolderScanDto, FondError> {
        guarded(|| Ok(self.inner.scan(&self.limits, &cancel.flag)?.into()))
    }

    /// The bytes of a recipe from [`scan`](Self::scan).
    pub fn read_recipe(&self, path: String) -> Result<Vec<u8>, FondError> {
        guarded(|| Ok(self.inner.read_recipe(&path, self.limits.max_cook_bytes)?))
    }

    /// The bytes of a photo from [`scan`](Self::scan).
    pub fn read_photo(&self, path: String) -> Result<Vec<u8>, FondError> {
        guarded(|| Ok(self.inner.read_photo(&path, self.limits.max_photo_bytes)?))
    }
}
