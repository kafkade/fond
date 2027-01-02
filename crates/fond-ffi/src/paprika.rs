//! [`PaprikaExport`]: a Paprika export file the user picked, read for import
//! (spec 007). Scanning and reads run on the caller's thread, never on a
//! vault's owner thread, and never write anything. Panics become `Internal`
//! errors instead of crossing the FFI, and errors never carry recipe text.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, Mutex};

use fond_import::paprika::{
    ExportFile, Fingerprint, Limits, PaprikaError, Problem, Read, Scan, ScanItem,
};

use crate::error::FondError;
use crate::folder::ScanCancel;

fn guarded<T>(f: impl FnOnce() -> Result<T, FondError>) -> Result<T, FondError> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err(internal()))
}

fn internal() -> FondError {
    FondError::Internal {
        message: "reading the Paprika export failed unexpectedly".into(),
    }
}

impl From<PaprikaError> for FondError {
    fn from(e: PaprikaError) -> Self {
        match e {
            PaprikaError::Io(e) => FondError::Io {
                message: e.to_string(),
            },
            PaprikaError::TooLarge { limit, .. } => FondError::TooLarge {
                what: "this export".into(),
                limit,
            },
            PaprikaError::Cancelled => FondError::Cancelled,
            // Every other message is fixed text plus an entry index.
            other => FondError::InvalidArgument {
                message: other.to_string(),
            },
        }
    }
}

/// Identifies an entry's content; pass the one from the scan back to
/// [`PaprikaExport::read`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct PaprikaFingerprintDto {
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
}

impl From<Fingerprint> for PaprikaFingerprintDto {
    fn from(f: Fingerprint) -> Self {
        Self {
            crc32: f.crc32,
            compressed_size: f.compressed_size,
            uncompressed_size: f.uncompressed_size,
        }
    }
}

impl From<PaprikaFingerprintDto> for Fingerprint {
    fn from(f: PaprikaFingerprintDto) -> Self {
        Self {
            crc32: f.crc32,
            compressed_size: f.compressed_size,
            uncompressed_size: f.uncompressed_size,
        }
    }
}

/// Why an entry can't be imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PaprikaProblemDto {
    /// Not gzip, truncated, not JSON, or not a recipe.
    Corrupt,
    /// No UID, so a later import couldn't recognize it.
    NoUid,
    /// An earlier entry in the file has the same UID.
    DuplicateUid,
    /// Its JSON or its note is over the size limit.
    TooLarge,
}

impl From<Problem> for PaprikaProblemDto {
    fn from(p: Problem) -> Self {
        match p {
            Problem::Corrupt => Self::Corrupt,
            Problem::NoUid => Self::NoUid,
            Problem::DuplicateUid => Self::DuplicateUid,
            Problem::TooLarge => Self::TooLarge,
        }
    }
}

/// One recipe entry found by [`PaprikaExport::scan`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PaprikaScanItemDto {
    /// Pass to [`PaprikaExport::read`].
    pub index: u32,
    pub fingerprint: PaprikaFingerprintDto,
    /// The entry's name in the archive, for display only.
    pub entry_name: String,
    pub uid: Option<String>,
    /// Empty when the entry couldn't be read.
    pub title: String,
    pub slug: String,
    /// Plain-language reasons the recipe needs review; empty when it doesn't.
    pub warnings: Vec<String>,
    pub photo_count: u32,
    /// Length of the converted text as a JSON string.
    pub text_json_len: u64,
    /// Set when the entry can't be imported.
    pub problem: Option<PaprikaProblemDto>,
}

impl From<ScanItem> for PaprikaScanItemDto {
    fn from(i: ScanItem) -> Self {
        Self {
            index: i.index,
            fingerprint: i.fingerprint.into(),
            entry_name: i.entry_name,
            uid: i.uid,
            title: i.title,
            slug: i.slug,
            warnings: i.warnings,
            photo_count: i.photo_count,
            text_json_len: i.text_json_len,
            problem: i.problem.map(Into::into),
        }
    }
}

/// The result of [`PaprikaExport::scan`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PaprikaScanDto {
    pub items: Vec<PaprikaScanItemDto>,
    /// Files that aren't recipe entries, left out.
    pub skipped_files: u32,
    /// Folder entries, left out (recipes inside folders are read).
    pub skipped_directories: u32,
    /// Whether entries past the limit were left unread.
    pub truncated: bool,
}

impl From<Scan> for PaprikaScanDto {
    fn from(s: Scan) -> Self {
        Self {
            items: s.items.into_iter().map(Into::into).collect(),
            skipped_files: s.skipped_files,
            skipped_directories: s.skipped_directories,
            truncated: s.truncated,
        }
    }
}

/// One converted recipe, ready for
/// [`FondVault::import_paprika_recipe`](crate::FondVault::import_paprika_recipe).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PaprikaRecipeDto {
    pub uid: String,
    pub fingerprint: PaprikaFingerprintDto,
    pub title: String,
    pub slug: String,
    /// Cooklang text.
    pub text: String,
    pub warnings: Vec<String>,
    /// 1–5, or none when unrated.
    pub rating: Option<u8>,
    /// Paprika's notes, exactly as written.
    pub note: Option<String>,
    /// Decoded photos, main photo first.
    pub photos: Vec<Vec<u8>>,
}

/// The result of [`PaprikaExport::read`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PaprikaReadDto {
    Recipe {
        recipe: PaprikaRecipeDto,
    },
    /// The entry changed since the scan; nothing was read.
    ChangedSincePreview,
}

/// A Paprika export (`.paprikarecipes` or `.paprikarecipe`), read without
/// loading it into memory. Read-only.
#[derive(Debug, uniffi::Object)]
pub struct PaprikaExport {
    inner: Mutex<ExportFile>,
}

impl PaprikaExport {
    fn with_file<T>(
        &self,
        f: impl FnOnce(&mut ExportFile) -> Result<T, FondError>,
    ) -> Result<T, FondError> {
        guarded(|| {
            let mut file = self.inner.lock().map_err(|_| internal())?;
            f(&mut file)
        })
    }
}

#[uniffi::export]
impl PaprikaExport {
    /// Open the export at `path`. On Apple platforms the caller holds the
    /// file's security scope for as long as this object is used.
    #[uniffi::constructor]
    pub fn open(path: String) -> Result<Arc<Self>, FondError> {
        guarded(|| {
            Ok(Arc::new(Self {
                inner: Mutex::new(ExportFile::open(Path::new(&path), Limits::default())?),
            }))
        })
    }

    /// Read and convert every recipe entry, one at a time, for a preview.
    /// Checks `cancel` before each entry.
    pub fn scan(&self, cancel: Arc<ScanCancel>) -> Result<PaprikaScanDto, FondError> {
        self.with_file(|file| Ok(file.scan(&cancel.flag)?.into()))
    }

    /// Read and convert one scanned entry for import, photos decoded.
    /// `fingerprint` is the one the scan showed; a changed entry gives
    /// `ChangedSincePreview`.
    pub fn read(
        &self,
        index: u32,
        fingerprint: PaprikaFingerprintDto,
    ) -> Result<PaprikaReadDto, FondError> {
        self.with_file(|file| {
            Ok(match file.read(index, fingerprint.into())? {
                Read::Entry { uid, converted } => PaprikaReadDto::Recipe {
                    recipe: PaprikaRecipeDto {
                        uid,
                        fingerprint,
                        title: converted.title,
                        slug: converted.slug,
                        text: converted.text,
                        warnings: converted.warnings,
                        rating: converted.rating,
                        note: converted.note,
                        photos: converted.photos,
                    },
                },
                Read::ChangedSincePreview => PaprikaReadDto::ChangedSincePreview,
            })
        })
    }
}
