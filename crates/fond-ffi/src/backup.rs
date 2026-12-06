//! Backups and exports over the FFI (#184): encrypted snapshots, open export
//! and its clean-vault import, and older `FONDBKP1` archives.

use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Read};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;

use fond_store::StoreError;
use fond_store::backup::{self, BackupMode, EntryKind};
use fond_store::crypto::{KeyMaterial, KeyMode};
use fond_store::vault::{
    CookImportOutcome, ExportFiles, ExportImportReport, ExportReport, MAX_IMPORT_PHOTO_BYTES,
    MAX_IMPORT_PHOTOS, MAX_PHOTO_BYTES, SnapshotSummary, SourceKey, Vault, read_snapshot_header,
};
use zeroize::Zeroizing;

use crate::error::FondError;
use crate::folder::ScanCancel;
use crate::handle::Ctx;
use crate::vault::FondVault;

/// Largest older backup the app opens (it is decoded in memory).
pub const MAX_LEGACY_BACKUP_BYTES: u64 = 128 << 20;
/// Argon2 costs an older backup may ask for.
const LEGACY_KDF_LIMIT: (u32, u32, u32) = (256 * 1024, 10, 4);

fn guarded<T>(f: impl FnOnce() -> Result<T, FondError>) -> Result<T, FondError> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        Err(FondError::Internal {
            message: "the backup operation failed unexpectedly".into(),
        })
    })
}

// ── DTOs ───────────────────────────────────────────────────────────

/// What a snapshot holds.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SnapshotSummaryDto {
    pub recipes: u64,
    pub revisions: u64,
    pub photos: u64,
    pub photo_bytes: u64,
    pub notes: u64,
    pub cooks: u64,
    /// When the backup was made (Unix seconds).
    pub created: i64,
}

impl From<SnapshotSummary> for SnapshotSummaryDto {
    fn from(s: SnapshotSummary) -> Self {
        Self {
            recipes: s.count("recipes"),
            revisions: s.count("recipe_revisions"),
            photos: s.count("photos"),
            photo_bytes: s.asset_bytes,
            notes: s.count("notes"),
            cooks: s.count("cook_logs"),
            created: crate::journal::seconds_of(&s.created).unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ExportReportDto {
    /// The export folder's path.
    pub folder: String,
    pub recipes: u64,
    pub conflict_files: u64,
    pub photos: u64,
    pub photos_missing: u64,
}

impl From<ExportReport> for ExportReportDto {
    fn from(r: ExportReport) -> Self {
        Self {
            folder: r.folder.to_string_lossy().into_owned(),
            recipes: r.recipes,
            conflict_files: r.conflict_files,
            photos: r.photos,
            photos_missing: r.photos_missing,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ExportImportReportDto {
    pub recipes: u64,
    pub photos: u64,
    pub notes: u64,
    pub cooks: u64,
    pub changed_files: u64,
    pub photos_missing: u64,
    pub skipped_rows: u64,
}

impl From<ExportImportReport> for ExportImportReportDto {
    fn from(r: ExportImportReport) -> Self {
        Self {
            recipes: r.recipes,
            photos: r.photos,
            notes: r.notes,
            cooks: r.cooks,
            changed_files: r.changed_files,
            photos_missing: r.photos_missing,
            skipped_rows: r.skipped_rows,
        }
    }
}

/// How an older backup is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LegacyBackupKindDto {
    Plaintext,
    Passphrase,
    /// Sealed with the CLI's keychain key: can't be opened in the app.
    Keychain,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LegacyImportReportDto {
    pub added: u64,
    pub already_there: u64,
    pub photos: u64,
    /// Photos too large, too many, missing, or remote.
    pub photos_skipped: u64,
    /// Notes, ratings, cook logs, and other overlay files (not imported).
    pub overlay_files: u64,
    /// `.cook` files that aren't UTF-8.
    pub unreadable: u64,
}

// ── Snapshots and export ───────────────────────────────────────────

fn cancelled<'a>(ctx: &'a Ctx<'_, Vault>, cancel: &'a ScanCancel) -> impl Fn() -> bool + 'a {
    move || ctx.is_cancelled() || cancel.is_cancelled()
}

/// Read an export through a folder pinned at pick time, never following a
/// link out of it.
struct PinnedExport(fond_import::cook_folder::CookFolder);

impl ExportFiles for PinnedExport {
    fn read(&mut self, path: &str, limit: u64) -> Result<Vec<u8>, StoreError> {
        self.0
            .read_recipe(path, limit)
            .map_err(|_| StoreError::Invalid {
                message: "an export file is missing, too large, or a link".into(),
            })
    }
}

#[uniffi::export]
impl FondVault {
    /// Stop accepting work now, without waiting: queued and later calls fail
    /// with `Cancelled`, and a running statement is interrupted. Call
    /// [`FondVault::close`] afterwards (it may block) to finish.
    pub fn invalidate(&self) {
        self.handle.invalidate();
    }

    /// Write an encrypted snapshot to `path` (created; must not exist). On
    /// failure the file is removed.
    pub fn write_snapshot(
        &self,
        path: String,
        passphrase: String,
        cancel: Arc<ScanCancel>,
    ) -> Result<SnapshotSummaryDto, FondError> {
        let passphrase = Zeroizing::new(passphrase);
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            guarded(|| {
                let file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .map_err(|e| FondError::Io {
                        message: e.to_string(),
                    })?;
                let result = (|| {
                    let mut out = BufWriter::new(file);
                    let summary = ctx.db.write_snapshot(
                        &mut out,
                        &passphrase,
                        "fond",
                        &cancelled(ctx, &cancel),
                    )?;
                    let file = out.into_inner().map_err(|e| FondError::Io {
                        message: e.to_string(),
                    })?;
                    file.sync_all().map_err(|e| FondError::Io {
                        message: e.to_string(),
                    })?;
                    Ok::<_, FondError>(summary.into())
                })();
                if result.is_err() {
                    let _ = std::fs::remove_file(&path);
                }
                result
            })
        })
    }

    /// Restore a snapshot from `path` into this vault, which must be new and
    /// never written (a staged vault).
    pub fn restore_snapshot(
        &self,
        path: String,
        passphrase: String,
        cancel: Arc<ScanCancel>,
    ) -> Result<SnapshotSummaryDto, FondError> {
        let passphrase = Zeroizing::new(passphrase);
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            guarded(|| {
                let file = File::open(&path).map_err(|e| FondError::Io {
                    message: e.to_string(),
                })?;
                let mut input = BufReader::new(file);
                Ok(ctx
                    .db
                    .restore_snapshot(&mut input, &passphrase, &cancelled(ctx, &cancel))?
                    .into())
            })
        })
    }

    /// Write an open export into the folder at `parent` (the owner chose it,
    /// after a plaintext warning).
    pub fn write_open_export(
        &self,
        parent: String,
        cancel: Arc<ScanCancel>,
    ) -> Result<ExportReportDto, FondError> {
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            guarded(|| {
                Ok(ctx
                    .db
                    .write_open_export(Path::new(&parent), &cancelled(ctx, &cancel))?
                    .into())
            })
        })
    }

    /// Import the open export in `folder` into this vault, which must be new
    /// and never written (a staged vault).
    pub fn import_open_export(
        &self,
        folder: String,
        cancel: Arc<ScanCancel>,
    ) -> Result<ExportImportReportDto, FondError> {
        if folder.ends_with(".incomplete") {
            return Err(FondError::InvalidArgument {
                message: "this export didn't finish; export again".into(),
            });
        }
        let pinned =
            fond_import::cook_folder::CookFolder::open(Path::new(&folder)).map_err(|_| {
                FondError::InvalidArgument {
                    message: "this folder can't be read".into(),
                }
            })?;
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            guarded(|| {
                let mut files = PinnedExport(pinned);
                Ok(ctx
                    .db
                    .import_open_export(&mut files, &cancelled(ctx, &cancel))?
                    .into())
            })
        })
    }

    /// Import an older `FONDBKP1` backup's recipes and their photos. Recipes
    /// already here are left as they are; overlay files are counted, not
    /// imported.
    pub fn import_legacy_backup(
        &self,
        archive: Arc<LegacyBackup>,
    ) -> Result<LegacyImportReportDto, FondError> {
        self.handle.run(move |ctx: &Ctx<'_, Vault>| {
            guarded(|| import_legacy(ctx.db, &archive, &|| ctx.is_cancelled()))
        })
    }
}

/// When a snapshot file was made isn't readable without the passphrase; this
/// only checks that the file is a backup this version can open.
#[uniffi::export]
pub fn check_snapshot_file(path: String) -> Result<(), FondError> {
    guarded(|| {
        let mut f = File::open(&path).map_err(|e| FondError::Io {
            message: e.to_string(),
        })?;
        read_snapshot_header(&mut f)?;
        Ok(())
    })
}

// ── Older backups (FONDBKP1) ───────────────────────────────────────

/// An older backup decoded in memory (Rust only; Swift holds no copy).
#[derive(uniffi::Object)]
pub struct LegacyBackup {
    files: Vec<backup::BackupFile>,
}

#[uniffi::export]
impl LegacyBackup {
    /// `.cook` files in the backup.
    pub fn recipe_count(&self) -> u64 {
        self.files
            .iter()
            .filter(|f| f.kind == EntryKind::Recipe)
            .count() as u64
    }
}

fn read_capped(path: &str) -> Result<Zeroizing<Vec<u8>>, FondError> {
    let file = File::open(path).map_err(|e| FondError::Io {
        message: e.to_string(),
    })?;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(MAX_LEGACY_BACKUP_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| FondError::Io {
            message: e.to_string(),
        })?;
    if bytes.len() as u64 > MAX_LEGACY_BACKUP_BYTES {
        return Err(FondError::InvalidArgument {
            message:
                "this backup is too large to open here; restore it with the fond command-line \
                      tool and use Import Cooklang Folder"
                    .into(),
        });
    }
    Ok(bytes)
}

/// How an older backup at `path` is protected (reads only its header).
#[uniffi::export]
pub fn legacy_backup_kind(path: String) -> Result<LegacyBackupKindDto, FondError> {
    guarded(|| {
        let mut head = vec![0u8; 64];
        let mut f = File::open(&path).map_err(|e| FondError::Io {
            message: e.to_string(),
        })?;
        let n = f.read(&mut head).map_err(|e| FondError::Io {
            message: e.to_string(),
        })?;
        head.truncate(n);
        let header = backup::read_header(&head).map_err(|_| FondError::InvalidArgument {
            message: "this file isn't a fond backup".into(),
        })?;
        Ok(match (header.mode, header.key_mode) {
            (BackupMode::Plaintext, _) => LegacyBackupKindDto::Plaintext,
            (_, Some(KeyMode::Passphrase)) => LegacyBackupKindDto::Passphrase,
            _ => LegacyBackupKindDto::Keychain,
        })
    })
}

/// Open and verify an older backup (decoded in Rust, off any vault).
#[uniffi::export]
pub fn open_legacy_backup(
    path: String,
    passphrase: Option<String>,
) -> Result<Arc<LegacyBackup>, FondError> {
    let passphrase = passphrase.map(Zeroizing::new);
    guarded(|| {
        let bytes = read_capped(&path)?;
        let header = backup::read_header(&bytes).map_err(|_| FondError::InvalidArgument {
            message: "this file isn't a fond backup".into(),
        })?;
        let key = match (header.mode, header.key_mode) {
            (BackupMode::Plaintext, _) => None,
            (_, Some(KeyMode::Passphrase)) => {
                let (m, t, p) = backup::encrypted_kdf_costs(&bytes).ok_or_else(|| {
                    FondError::InvalidArgument {
                        message: "this backup is damaged".into(),
                    }
                })?;
                if m > LEGACY_KDF_LIMIT.0 || t > LEGACY_KDF_LIMIT.1 || p > LEGACY_KDF_LIMIT.2 {
                    return Err(FondError::InvalidArgument {
                        message: "this backup uses settings this app can't open".into(),
                    });
                }
                // Older backups use the passphrase's raw UTF-8 bytes.
                let pass = passphrase
                    .as_ref()
                    .ok_or_else(|| FondError::InvalidArgument {
                        message: "this backup needs its passphrase".into(),
                    })?;
                Some(KeyMaterial::Passphrase(pass.to_string()))
            }
            _ => {
                return Err(FondError::InvalidArgument {
                    message:
                        "this backup is locked with the fond command-line tool's keychain key; \
                              restore it with the tool and use Import Cooklang Folder"
                            .into(),
                });
            }
        };
        let files = backup::decode_archive(&bytes, key.as_ref()).map_err(|_| {
            FondError::InvalidArgument {
                message:
                    "this backup can't be opened: the passphrase is wrong or the file is damaged"
                        .into(),
            }
        })?;
        drop(bytes);
        // Paths are unique, relative, and plain before anything is indexed.
        let mut seen = std::collections::HashSet::new();
        for f in &files {
            let ok = !f.path.is_empty()
                && !f.path.starts_with('/')
                && f.path
                    .split('/')
                    .all(|p| !p.is_empty() && p != "." && p != "..")
                && seen.insert(f.path.to_lowercase());
            if !ok {
                return Err(FondError::InvalidArgument {
                    message: "this backup lists an invalid file".into(),
                });
            }
        }
        Ok(Arc::new(LegacyBackup { files }))
    })
}

fn take_photo<'a>(bytes: &'a [u8], photos: &mut Vec<&'a [u8]>, skipped: &mut u64) {
    let total: usize = photos.iter().map(|p| p.len()).sum();
    if bytes.is_empty()
        || bytes.len() > MAX_PHOTO_BYTES
        || photos.len() >= MAX_IMPORT_PHOTOS
        || total + bytes.len() > MAX_IMPORT_PHOTO_BYTES
    {
        *skipped += 1;
    } else {
        photos.push(bytes);
    }
}

const SIDECAR_EXTENSIONS: [&str; 5] = ["jpg", "jpeg", "png", "heic", "webp"];

fn import_legacy(
    vault: &Vault,
    archive: &LegacyBackup,
    cancelled: &dyn Fn() -> bool,
) -> Result<LegacyImportReportDto, FondError> {
    // Photos resolve only to photo entries with an image extension.
    let index: HashMap<&str, &backup::BackupFile> = archive
        .files
        .iter()
        .filter(|f| {
            f.kind == EntryKind::Photo
                && f.path.rsplit_once('.').is_some_and(|(_, ext)| {
                    SIDECAR_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
                        || ext.eq_ignore_ascii_case("gif")
                })
        })
        .map(|f| (f.path.as_str(), f))
        .collect();
    let mut report = LegacyImportReportDto {
        added: 0,
        already_there: 0,
        photos: 0,
        photos_skipped: 0,
        overlay_files: archive
            .files
            .iter()
            .filter(|f| f.kind == EntryKind::Overlay)
            .count() as u64,
        unreadable: 0,
    };
    let mut recipes: BTreeMap<&str, &backup::BackupFile> = BTreeMap::new();
    for f in &archive.files {
        if f.kind == EntryKind::Recipe
            && f.path.starts_with("recipes/")
            && f.path.ends_with(".cook")
        {
            recipes.insert(f.path.as_str(), f);
        }
    }
    for (path, file) in recipes {
        if cancelled() {
            return Err(FondError::Cancelled);
        }
        let Ok(text) = std::str::from_utf8(&file.data) else {
            report.unreadable += 1;
            continue;
        };
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let stem = name.strip_suffix(".cook").unwrap_or(name);
        let mut photos: Vec<&[u8]> = Vec::new();
        let mut used: Vec<&str> = Vec::new();
        if let Some(reference) = fond_domain::CookDocument::parse(text).get(&["image"]) {
            let reference = reference.trim();
            let clean = !reference.contains("://")
                && !reference.starts_with('/')
                && reference
                    .split('/')
                    .all(|p| !p.is_empty() && p != "." && p != "..");
            let local = if dir.is_empty() {
                reference.to_string()
            } else {
                format!("{dir}/{reference}")
            };
            match [reference.to_string(), local]
                .iter()
                .find_map(|p| index.get(p.as_str()).filter(|_| clean))
            {
                Some(f) => {
                    used.push(f.path.as_str());
                    take_photo(&f.data, &mut photos, &mut report.photos_skipped);
                }
                None => report.photos_skipped += 1,
            }
        }
        for ext in SIDECAR_EXTENSIONS {
            for candidate in [
                format!("{stem}.{ext}"),
                format!("{stem}.{}", ext.to_uppercase()),
            ] {
                let p = if dir.is_empty() {
                    candidate
                } else {
                    format!("{dir}/{candidate}")
                };
                if let Some(f) = index.get(p.as_str())
                    && !used.contains(&f.path.as_str())
                {
                    used.push(f.path.as_str());
                    take_photo(&f.data, &mut photos, &mut report.photos_skipped);
                }
            }
        }
        let slug = fond_import::cook_folder::import_slug(name, text);
        let key = SourceKey::cook_file(&file.data);
        match vault.import_cook_with_photos(&key, text, &slug, &photos, true)? {
            CookImportOutcome::Created { photos: n, .. } => {
                report.added += 1;
                report.photos += n as u64;
            }
            CookImportOutcome::Existing { .. } | CookImportOutcome::SameName { .. } => {
                report.already_there += 1;
            }
        }
    }
    Ok(report)
}
