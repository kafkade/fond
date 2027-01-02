//! A bounded, streaming reader for Paprika export files, for the app.
//!
//! [`ExportFile`] opens a `.paprikarecipes` archive or a `.paprikarecipe`
//! file by path, reads the ZIP's central directory without loading the file,
//! and decompresses and parses one entry at a time under [`Limits`]. Entry
//! names are used only for display; they are never joined to a path, and
//! nothing is ever written to disk.

use std::cell::Cell;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufReader, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use zip::ZipArchive;

use super::app_convert::{self, Converted};
use super::types::{PaprikaRecipe, RawPhotos};

const ZIP_MAGIC: &[u8; 4] = b"PK\x03\x04";
const EMPTY_ZIP_MAGIC: &[u8; 4] = b"PK\x05\x06";
const GZIP_MAGIC: &[u8; 2] = b"\x1f\x8b";
const RECIPE_SUFFIX: &str = ".paprikarecipe";

/// Bounds on what the reader accepts (research R2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Largest export file, in bytes.
    pub max_file_bytes: u64,
    /// Most ZIP entries read; entries past this are left unread and the scan
    /// says it was truncated.
    pub max_entries: usize,
    /// Largest JSON of one recipe after gunzip, in bytes. The decoder stops
    /// here, so a gzip bomb can't exhaust memory.
    pub max_entry_json_bytes: u64,
    /// Most photos kept per recipe.
    pub max_photos: usize,
    /// Largest photo passed to the app, in decoded bytes. The app downsizes a
    /// photo over the vault's 10 MB limit (research R8), so this cap is only a
    /// guard against absurd data: a 2048 × 2048 photo is well under it.
    pub max_photo_bytes: usize,
    /// Longest note, in UTF-8 bytes: the vault's limit on a note body
    /// (`MAX_JOURNAL_TEXT_BYTES`). A longer note makes the entry
    /// [`Problem::TooLarge`].
    pub max_note_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_file_bytes: 4 * 1024 * 1024 * 1024,
            max_entries: 10_000,
            max_entry_json_bytes: 64 * 1024 * 1024,
            max_photos: 8,
            max_photo_bytes: 32 * 1024 * 1024,
            max_note_bytes: 32 * 1024,
        }
    }
}

/// Identifies an entry's content: its CRC-32 and sizes from the ZIP's central
/// directory, or from a `.paprikarecipe` file's gzip trailer and length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint {
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
}

/// Why an entry can't be imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Problem {
    /// Not gzip, truncated, not JSON, or not a recipe object.
    Corrupt,
    /// No UID, so a later import couldn't recognize it.
    NoUid,
    /// An earlier entry in the file has the same UID.
    DuplicateUid,
    /// Its JSON is larger than [`Limits::max_entry_json_bytes`], or its note
    /// is longer than [`Limits::max_note_bytes`].
    TooLarge,
}

/// One recipe entry found by [`ExportFile::scan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanItem {
    /// Position in the ZIP's central directory; `0` for a `.paprikarecipe`.
    pub index: u32,
    pub fingerprint: Fingerprint,
    /// The entry's name in the archive (or the file's name), for display only.
    pub entry_name: String,
    pub uid: Option<String>,
    /// Empty when the entry couldn't be read.
    pub title: String,
    pub slug: String,
    pub warnings: Vec<String>,
    pub photo_count: u32,
    /// Length of the converted text encoded as a JSON string.
    pub text_json_len: u64,
    pub problem: Option<Problem>,
}

/// The result of [`ExportFile::scan`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Scan {
    pub items: Vec<ScanItem>,
    /// Files that aren't recipe entries, left out.
    pub skipped_files: u32,
    /// Folder entries, left out (recipes inside folders are read).
    pub skipped_directories: u32,
    /// Whether entries past [`Limits::max_entries`] were left unread.
    pub truncated: bool,
}

/// The result of [`ExportFile::read`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    Entry {
        uid: String,
        converted: Converted,
    },
    /// The entry's fingerprint differs from the one the preview saw.
    ChangedSincePreview,
}

/// Errors from reading an export. None of them carries recipe text.
#[derive(Debug, thiserror::Error)]
pub enum PaprikaError {
    #[error("failed to read the export file: {0}")]
    Io(#[from] io::Error),
    #[error("the file isn't a Paprika export")]
    NotAnExport,
    #[error("the file's ZIP directory can't be read")]
    CorruptArchive,
    #[error("the file has no Paprika recipes")]
    NoRecipes,
    #[error("the file is {bytes} bytes, over the {limit}-byte limit")]
    TooLarge { bytes: u64, limit: u64 },
    #[error("reading was cancelled")]
    Cancelled,
    #[error("entry {index} isn't a recipe in this file")]
    NoSuchEntry { index: u32 },
    #[error("entry {index} can't be imported: {problem:?}")]
    Entry { index: u32, problem: Problem },
}

enum Source {
    Archive(ZipArchive<File>),
    Single { file: File, name: String },
}

/// An open Paprika export, read without loading it into memory.
pub struct ExportFile {
    source: Source,
    limits: Limits,
}

impl std::fmt::Debug for ExportFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self.source {
            Source::Archive(_) => "archive",
            Source::Single { .. } => "single",
        };
        f.debug_struct("ExportFile")
            .field("kind", &kind)
            .field("limits", &self.limits)
            .finish()
    }
}

/// What the directory says about one entry, before reading it.
enum EntryKind {
    Recipe {
        name: String,
        fingerprint: Fingerprint,
    },
    Directory,
    Other,
}

impl ExportFile {
    /// Open an export by path. The kind comes from the file's first bytes,
    /// not its extension.
    pub fn open(path: &Path, limits: Limits) -> Result<Self, PaprikaError> {
        let mut file = File::open(path)?;
        let bytes = file.metadata()?.len();
        if bytes > limits.max_file_bytes {
            return Err(PaprikaError::TooLarge {
                bytes,
                limit: limits.max_file_bytes,
            });
        }
        let mut magic = [0u8; 4];
        let got = read_up_to(&mut file, &mut magic)?;
        file.seek(SeekFrom::Start(0))?;
        let magic = &magic[..got];

        let source = if magic == ZIP_MAGIC || magic == EMPTY_ZIP_MAGIC {
            Source::Archive(ZipArchive::new(file).map_err(|_| PaprikaError::CorruptArchive)?)
        } else if magic.starts_with(GZIP_MAGIC) {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            Source::Single { file, name }
        } else {
            return Err(PaprikaError::NotAnExport);
        };
        Ok(Self { source, limits })
    }

    /// Read and convert every recipe entry, one at a time. `cancel` is checked
    /// before each entry.
    pub fn scan(&mut self, cancel: &AtomicBool) -> Result<Scan, PaprikaError> {
        let mut scan = Scan::default();
        let mut seen_uids = HashSet::new();
        let count = self.entry_count();
        let readable = count.min(self.limits.max_entries);
        scan.truncated = count > readable;

        for index in 0..readable {
            if cancel.load(Ordering::Relaxed) {
                return Err(PaprikaError::Cancelled);
            }
            let (name, fingerprint) = match self.entry_kind(index)? {
                EntryKind::Recipe { name, fingerprint } => (name, fingerprint),
                EntryKind::Directory => {
                    scan.skipped_directories += 1;
                    continue;
                }
                EntryKind::Other => {
                    scan.skipped_files += 1;
                    continue;
                }
            };
            let mut item = ScanItem {
                index: index_u32(index),
                fingerprint,
                entry_name: name,
                uid: None,
                title: String::new(),
                slug: String::new(),
                warnings: Vec::new(),
                photo_count: 0,
                text_json_len: 0,
                problem: None,
            };
            match self.read_entry(index) {
                Ok((recipe, photos)) => {
                    let (converted, photo_count) =
                        app_convert::convert_for_scan(&recipe, &photos, &self.limits);
                    let note_too_long = converted
                        .note
                        .as_ref()
                        .is_some_and(|n| n.len() > self.limits.max_note_bytes);
                    item.text_json_len = json_len(&converted.text);
                    item.title = converted.title;
                    item.slug = converted.slug;
                    item.warnings = converted.warnings;
                    item.photo_count = photo_count;
                    match usable_uid(&recipe) {
                        None => item.problem = Some(Problem::NoUid),
                        Some(uid) => {
                            if !seen_uids.insert(uid.to_string()) {
                                item.problem = Some(Problem::DuplicateUid);
                            }
                            item.uid = Some(uid.to_string());
                        }
                    }
                    if note_too_long && item.problem.is_none() {
                        item.problem = Some(Problem::TooLarge);
                    }
                }
                Err(problem) => item.problem = Some(problem),
            }
            scan.items.push(item);
        }

        if scan.items.is_empty() && !scan.truncated {
            return Err(PaprikaError::NoRecipes);
        }
        Ok(scan)
    }

    /// Read and convert one entry for import, photos decoded. A fingerprint
    /// that differs from `fingerprint` gives [`Read::ChangedSincePreview`].
    /// Duplicate UIDs are found only by [`Self::scan`].
    pub fn read(&mut self, index: u32, fingerprint: Fingerprint) -> Result<Read, PaprikaError> {
        let position = index as usize;
        if position >= self.entry_count().min(self.limits.max_entries) {
            return Err(PaprikaError::NoSuchEntry { index });
        }
        let EntryKind::Recipe {
            fingerprint: current,
            ..
        } = self.entry_kind(position)?
        else {
            return Err(PaprikaError::NoSuchEntry { index });
        };
        if current != fingerprint {
            return Ok(Read::ChangedSincePreview);
        }
        let (recipe, photos) = self
            .read_entry(position)
            .map_err(|problem| PaprikaError::Entry { index, problem })?;
        let Some(uid) = usable_uid(&recipe).map(str::to_string) else {
            return Err(PaprikaError::Entry {
                index,
                problem: Problem::NoUid,
            });
        };
        let converted = app_convert::convert_with_limits(&recipe, &photos, &self.limits);
        Ok(Read::Entry { uid, converted })
    }

    fn entry_count(&self) -> usize {
        match &self.source {
            Source::Archive(archive) => archive.len(),
            Source::Single { .. } => 1,
        }
    }

    fn entry_kind(&mut self, index: usize) -> Result<EntryKind, PaprikaError> {
        match &mut self.source {
            Source::Archive(archive) => {
                let entry = archive
                    .by_index_data(index)
                    .map_err(|_| PaprikaError::CorruptArchive)?;
                let name = String::from_utf8_lossy(entry.name_raw()).into_owned();
                if entry.is_dir() {
                    return Ok(EntryKind::Directory);
                }
                if !is_recipe_name(&name) {
                    return Ok(EntryKind::Other);
                }
                Ok(EntryKind::Recipe {
                    name,
                    fingerprint: Fingerprint {
                        crc32: entry.crc32(),
                        compressed_size: entry.compressed_size(),
                        uncompressed_size: entry.size(),
                    },
                })
            }
            Source::Single { file, name } => Ok(EntryKind::Recipe {
                name: name.clone(),
                fingerprint: gzip_fingerprint(file)?,
            }),
        }
    }

    fn read_entry(&mut self, index: usize) -> Result<(PaprikaRecipe, RawPhotos), Problem> {
        let limit = self.limits.max_entry_json_bytes;
        match &mut self.source {
            Source::Archive(archive) => {
                let entry = archive.by_index(index).map_err(|_| Problem::Corrupt)?;
                parse_gzip_json(entry, limit)
            }
            Source::Single { file, .. } => {
                file.seek(SeekFrom::Start(0))
                    .map_err(|_| Problem::Corrupt)?;
                parse_gzip_json(&*file, limit)
            }
        }
    }
}

fn index_u32(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

fn json_len(text: &str) -> u64 {
    serde_json::to_string(text).map_or(u64::MAX, |s| s.len() as u64)
}

fn usable_uid(recipe: &PaprikaRecipe) -> Option<&str> {
    recipe.uid.as_deref().filter(|uid| !uid.trim().is_empty())
}

/// A `.paprikarecipe` entry anywhere in the archive, except macOS resource
/// forks (`__MACOSX/`, `._name`) that a re-zipped export can carry.
fn is_recipe_name(name: &str) -> bool {
    if !name.to_lowercase().ends_with(RECIPE_SUFFIX) {
        return false;
    }
    !name
        .split(['/', '\\'])
        .any(|part| part == "__MACOSX" || part.starts_with("._"))
}

fn read_up_to(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match io::Read::read(file, &mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// A `.paprikarecipe` file's fingerprint: the CRC-32 and size of its content
/// from the gzip trailer, and the file's length.
fn gzip_fingerprint(file: &mut File) -> Result<Fingerprint, PaprikaError> {
    let len = file.metadata()?.len();
    let mut trailer = [0u8; 8];
    if len >= 8 {
        file.seek(SeekFrom::End(-8))?;
        read_up_to(file, &mut trailer)?;
    }
    let [c0, c1, c2, c3, s0, s1, s2, s3] = trailer;
    Ok(Fingerprint {
        crc32: u32::from_le_bytes([c0, c1, c2, c3]),
        compressed_size: len,
        uncompressed_size: u64::from(u32::from_le_bytes([s0, s1, s2, s3])),
    })
}

/// Stops reading after `remaining` bytes, setting `exceeded` when more follow.
struct Bounded<'a, R> {
    inner: R,
    remaining: u64,
    exceeded: &'a Cell<bool>,
}

impl<R: io::Read> io::Read for Bounded<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            let mut probe = [0u8; 1];
            if self.inner.read(&mut probe)? == 0 {
                return Ok(0);
            }
            self.exceeded.set(true);
            return Err(io::Error::other("entry over the size limit"));
        }
        let max = usize::try_from(self.remaining)
            .unwrap_or(usize::MAX)
            .min(buf.len());
        let n = self.inner.read(&mut buf[..max])?;
        self.remaining -= n as u64;
        Ok(n)
    }
}

fn parse_gzip_json<R: io::Read>(
    compressed: R,
    limit: u64,
) -> Result<(PaprikaRecipe, RawPhotos), Problem> {
    let exceeded = Cell::new(false);
    let bounded = Bounded {
        inner: flate2::read::GzDecoder::new(compressed),
        remaining: limit,
        exceeded: &exceeded,
    };
    let parsed = serde_json::from_reader::<_, serde_json::Value>(BufReader::new(bounded));
    if exceeded.get() {
        return Err(Problem::TooLarge);
    }
    let value = parsed.map_err(|_| Problem::Corrupt)?;
    if !value.is_object() {
        return Err(Problem::Corrupt);
    }
    PaprikaRecipe::from_json_value(value).map_err(|_| Problem::Corrupt)
}
