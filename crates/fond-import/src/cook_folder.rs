//! Read a folder of Cooklang recipes for import (#179, J7).
//!
//! A [`CookFolder`] pins the folder the user picked with a directory
//! descriptor and reaches everything below it with descriptor-relative,
//! no-follow opens, so a symlink, or a directory swapped for one between the
//! preview and the import, can never lead outside the folder. Files are
//! opened non-blocking and must be regular files before anything is read, so
//! a FIFO or device can't stall the import.
//!
//! Two layouts are recognised:
//!
//! - **fond home** (the CLI's `~/fond`): the picked folder holds `recipes/`.
//!   Recipes come from `recipes/` (and its subfolders); `image:` paths such as
//!   `photos/ab/cd….jpg` resolve against the picked folder.
//! - **Plain folder:** `.cook` files anywhere under the picked folder.
//!
//! A recipe's photos are the file named by its `image:` frontmatter (relative
//! to the picked folder, then to the recipe's own folder) and same-name images
//! beside it (`soup.jpg` next to `soup.cook`). Remote images are never
//! fetched. Scanning reads only `.cook` bytes, under a total budget; photos
//! are checked but not read until import.
//!
//! Nothing here writes to the folder.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Bounds on one scan. The defaults keep a preview quick and its memory small.
#[derive(Debug, Clone)]
pub struct ScanLimits {
    /// Most `.cook` files listed.
    pub max_recipes: usize,
    /// Most directory entries examined.
    pub max_entries: usize,
    /// Deepest subfolder visited below the recipe root.
    pub max_depth: usize,
    /// Largest `.cook` file read. Larger files can't fit one vault change.
    pub max_cook_bytes: u64,
    /// Total `.cook` bytes read by one scan.
    pub read_budget: u64,
    /// Most photos kept per recipe.
    pub max_photos: usize,
    /// Largest photo file accepted (the app downsizes big ones on import).
    pub max_photo_bytes: u64,
}

impl Default for ScanLimits {
    fn default() -> Self {
        Self {
            max_recipes: 5_000,
            max_entries: 20_000,
            max_depth: 8,
            max_cook_bytes: 400 * 1024,
            read_budget: 256 * 1024 * 1024,
            max_photos: 8,
            max_photo_bytes: 50 * 1024 * 1024,
        }
    }
}

/// Where recipes were found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderLayout {
    /// A fond home: recipes under `recipes/`, photos under the folder.
    Home,
    /// `.cook` files anywhere in the folder.
    Plain,
}

/// One importable `.cook` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedRecipe {
    /// Path below the picked folder, `/`-separated (pass to
    /// [`CookFolder::read_recipe`]).
    pub path: String,
    /// Path below the recipe root, for display.
    pub display_path: String,
    pub file_name: String,
    /// The recipe's title (metadata, else the file name).
    pub title: String,
    /// The slug an import would use ([`import_slug`]).
    pub slug: String,
    /// BLAKE3 of the bytes, lowercase hex: the `.cook` source key.
    pub digest: String,
    pub len: u64,
    /// Length of the text as a JSON string, for the vault's change-size limit.
    pub text_json_len: u64,
    /// Photos to import, cover first.
    pub photos: Vec<ScannedPhoto>,
    /// Photos that won't be imported, and why.
    pub photo_issues: Vec<PhotoIssue>,
}

/// A photo found for a recipe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedPhoto {
    /// Path below the picked folder (pass to [`CookFolder::read_photo`]).
    pub path: String,
    pub len: u64,
}

/// A photo reference that won't be imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoIssue {
    /// The `image:` value or file name as written.
    pub reference: String,
    pub kind: PhotoIssueKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhotoIssueKind {
    /// A web address: fond never fetches it.
    Remote,
    /// An absolute path or one that leaves the folder.
    OutsideFolder,
    /// No such file in the folder.
    Missing,
    /// A symlink, folder, or other non-file.
    NotAFile,
    /// Larger than [`ScanLimits::max_photo_bytes`].
    TooLarge,
    /// More than [`ScanLimits::max_photos`] for one recipe.
    TooMany,
}

/// A `.cook` file that can't be imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedFile {
    /// Path below the recipe root, for display.
    pub display_path: String,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// Not valid UTF-8.
    NotText,
    Empty,
    /// Larger than [`ScanLimits::max_cook_bytes`].
    TooLarge,
    Unreadable,
    /// An iCloud placeholder whose contents aren't on this device.
    NotDownloaded,
    /// A symlink (never followed).
    Symlink,
    /// The same bytes as an earlier file in the folder.
    Duplicate {
        of: String,
    },
}

/// Why a scan stopped early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanTruncation {
    TooManyRecipes,
    TooManyEntries,
    ReadBudget,
    TooDeep,
}

/// The result of [`CookFolder::scan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderScan {
    pub layout: FolderLayout,
    pub recipes: Vec<ScannedRecipe>,
    pub skipped: Vec<SkippedFile>,
    /// Set when the scan stopped at a limit; files past it weren't checked.
    /// (`TooDeep` only skips the deep folders.)
    pub truncated: Option<ScanTruncation>,
}

/// Errors from a folder.
#[derive(Debug, thiserror::Error)]
pub enum FolderError {
    #[error("the folder couldn't be opened: {0}")]
    Open(std::io::Error),
    #[error("the file couldn't be read: {0}")]
    Read(std::io::Error),
    #[error("not a valid path in this folder")]
    BadPath,
    #[error("not a regular file")]
    NotAFile,
    #[error("the file is larger than {limit} bytes")]
    TooLarge { limit: u64 },
    #[error("the scan was cancelled")]
    Cancelled,
    #[error("reading folders is not supported on this platform")]
    Unsupported,
}

/// Photo extensions recognised beside a recipe (case-insensitive).
const SIDECAR_EXTENSIONS: [&str; 6] = ["jpg", "jpeg", "png", "heic", "webp", "gif"];
/// Subfolders never searched for recipes.
const SKIPPED_DIRS: [&str; 2] = ["photos", "overlay"];
const MAX_SLUG_LEN: usize = 200;

/// The slug an import of `file_name` with `text` uses: the file name's slug,
/// else the title's, else `recipe`. Shared with the app's `.cook` import so
/// the preview and the import agree.
pub fn import_slug(file_name: &str, text: &str) -> String {
    let stem = strip_cook_extension(file_name);
    let from_stem = clamp_slug(&fond_domain::slugify(stem));
    if !from_stem.is_empty() {
        return from_stem;
    }
    let title = fond_domain::parse_cook(text, "recipe")
        .map(|r| r.title)
        .unwrap_or_default();
    let from_title = clamp_slug(&fond_domain::slugify(&title));
    if from_title.is_empty() {
        "recipe".to_string()
    } else {
        from_title
    }
}

fn clamp_slug(slug: &str) -> String {
    let s: String = slug.chars().take(MAX_SLUG_LEN).collect();
    s.trim_end_matches('-').to_string()
}

fn strip_cook_extension(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, ext)) if ext.eq_ignore_ascii_case("cook") => stem,
        _ => name,
    }
}

fn is_cook_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("cook"))
}

/// `.soup.cook.icloud` → `soup.cook`.
fn icloud_placeholder(name: &str) -> Option<&str> {
    let inner = name.strip_prefix('.')?.strip_suffix(".icloud")?;
    is_cook_name(inner).then_some(inner)
}

/// Lowercase hex BLAKE3 of `bytes`, the `.cook` source key.
pub fn cook_digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// Split a `/`-separated path below the folder into safe components. Empty
/// and `.` components are dropped; `..`, NUL, and absolute paths are refused.
fn components(path: &str) -> Option<Vec<&str>> {
    if path.starts_with('/') {
        return None;
    }
    let mut out = Vec::new();
    for c in path.split('/') {
        match c {
            "" | "." => {}
            ".." => return None,
            c if c.contains('\0') => return None,
            c => out.push(c),
        }
    }
    (!out.is_empty()).then_some(out)
}

fn is_remote(reference: &str) -> bool {
    let lower = reference.to_ascii_lowercase();
    lower.contains("://") || lower.starts_with("data:") || lower.starts_with("//")
}

#[cfg(unix)]
pub use unix::CookFolder;

#[cfg(not(unix))]
pub use other::CookFolder;

#[cfg(not(unix))]
mod other {
    use super::*;

    /// Folder reading needs descriptor-relative opens; unsupported here.
    #[derive(Debug)]
    pub struct CookFolder;

    impl CookFolder {
        pub fn open(_root: &Path) -> Result<Self, FolderError> {
            Err(FolderError::Unsupported)
        }
        pub fn scan(&self, _: &ScanLimits, _: &AtomicBool) -> Result<FolderScan, FolderError> {
            Err(FolderError::Unsupported)
        }
        pub fn read_recipe(&self, _: &str, _: u64) -> Result<Vec<u8>, FolderError> {
            Err(FolderError::Unsupported)
        }
        pub fn read_photo(&self, _: &str, _: u64) -> Result<Vec<u8>, FolderError> {
            Err(FolderError::Unsupported)
        }
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::ffi::{CStr, CString};
    use std::fs::File;
    use std::io::Read;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::OsStrExt;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Dir,
        File,
        Symlink,
        Other,
    }

    #[derive(Debug, Clone, Copy)]
    struct Stat {
        kind: Kind,
        len: u64,
        dev: u64,
        ino: u64,
    }

    fn kind_of(mode: libc::mode_t) -> Kind {
        match mode & libc::S_IFMT {
            libc::S_IFDIR => Kind::Dir,
            libc::S_IFREG => Kind::File,
            libc::S_IFLNK => Kind::Symlink,
            _ => Kind::Other,
        }
    }

    // Field widths differ by platform (`st_dev` is i32 on Apple).
    #[allow(clippy::unnecessary_cast)]
    fn to_stat(st: &libc::stat) -> Stat {
        Stat {
            kind: kind_of(st.st_mode),
            len: st.st_size as u64,
            dev: st.st_dev as u64,
            ino: st.st_ino as u64,
        }
    }

    /// `lstat` of `name` in `dir`.
    fn stat_at(dir: RawFd, name: &str) -> std::io::Result<Stat> {
        let c = CString::new(name).map_err(|_| std::io::ErrorKind::InvalidInput)?;
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: `c` is NUL-terminated and `st` is a valid out pointer.
        let rc =
            unsafe { libc::fstatat(dir, c.as_ptr(), st.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: fstatat succeeded and filled `st`.
        let st = unsafe { st.assume_init() };
        Ok(to_stat(&st))
    }

    fn fstat(fd: RawFd) -> std::io::Result<Stat> {
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: `st` is a valid out pointer.
        if unsafe { libc::fstat(fd, st.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: fstat succeeded and filled `st`.
        let st = unsafe { st.assume_init() };
        Ok(to_stat(&st))
    }

    fn open_at(dir: RawFd, name: &str, flags: libc::c_int) -> std::io::Result<OwnedFd> {
        let c = CString::new(name).map_err(|_| std::io::ErrorKind::InvalidInput)?;
        // SAFETY: `c` is NUL-terminated; the returned fd is owned below.
        let fd =
            unsafe { libc::openat(dir, c.as_ptr(), flags | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `fd` is a fresh descriptor we own.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    fn open_dir_at(dir: RawFd, name: &str) -> std::io::Result<OwnedFd> {
        open_at(dir, name, libc::O_RDONLY | libc::O_DIRECTORY)
    }

    /// Open a regular file without following links or blocking, then check
    /// its type and size before reading.
    fn open_file_at(dir: RawFd, name: &str, limit: u64) -> Result<(File, u64), FolderError> {
        let fd = open_at(dir, name, libc::O_RDONLY | libc::O_NONBLOCK).map_err(map_open)?;
        let st = fstat(fd.as_raw_fd()).map_err(FolderError::Read)?;
        if st.kind != Kind::File {
            return Err(FolderError::NotAFile);
        }
        if st.len > limit {
            return Err(FolderError::TooLarge { limit });
        }
        Ok((File::from(fd), st.len))
    }

    fn map_open(e: std::io::Error) -> FolderError {
        // O_NOFOLLOW on a symlink fails with ELOOP (EMLINK on some BSDs).
        match e.raw_os_error() {
            Some(code) if code == libc::ELOOP || code == libc::EMLINK => FolderError::NotAFile,
            _ => FolderError::Read(e),
        }
    }

    fn read_limited(file: File, len: u64, limit: u64) -> Result<Vec<u8>, FolderError> {
        let mut bytes = Vec::with_capacity(len.min(limit) as usize);
        // Read one byte past the limit so a file that grew is refused.
        file.take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(FolderError::Read)?;
        if bytes.len() as u64 > limit {
            return Err(FolderError::TooLarge { limit });
        }
        Ok(bytes)
    }

    /// Up to `max` entries of a directory: their UTF-8 names, sorted
    /// (excluding `.` and `..`), how many entries were read, and `true` when
    /// there were more. Checks `cancel` as it reads.
    fn list(
        dir: RawFd,
        max: usize,
        cancel: &AtomicBool,
    ) -> Result<(Vec<String>, usize, bool), FolderError> {
        // SAFETY: dup gives fdopendir its own descriptor; closedir closes it.
        let dup = unsafe { libc::fcntl(dir, libc::F_DUPFD_CLOEXEC, 0) };
        if dup < 0 {
            return Err(FolderError::Read(std::io::Error::last_os_error()));
        }
        // SAFETY: `dup` is a valid directory descriptor we own.
        let stream = unsafe { libc::fdopendir(dup) };
        if stream.is_null() {
            let err = std::io::Error::last_os_error();
            // SAFETY: fdopendir failed, so `dup` is still ours to close.
            unsafe { libc::close(dup) };
            return Err(FolderError::Read(err));
        }
        // The duplicate shares the original's offset; start from the top.
        // SAFETY: `stream` is a valid open DIR*.
        unsafe { libc::rewinddir(stream) };
        let mut names = Vec::new();
        let mut seen = 0usize;
        let mut more = false;
        let mut cancelled = false;
        loop {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            // SAFETY: `stream` is a valid open DIR*.
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break;
            }
            // SAFETY: readdir returned a valid dirent with a NUL-terminated name.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            let bytes = name.to_bytes();
            if bytes == b"." || bytes == b".." {
                continue;
            }
            // Every entry counts toward the cap, readable name or not.
            if seen >= max {
                more = true;
                break;
            }
            seen += 1;
            // Names that aren't UTF-8 can't be named in a path string; skip.
            if let Ok(s) = std::str::from_utf8(bytes) {
                names.push(s.to_string());
            }
        }
        // SAFETY: `stream` is valid and closed exactly once.
        unsafe { libc::closedir(stream) };
        if cancelled {
            return Err(FolderError::Cancelled);
        }
        names.sort();
        Ok((names, seen, more))
    }

    /// A folder the user picked, pinned by its directory descriptor.
    #[derive(Debug)]
    pub struct CookFolder {
        root: OwnedFd,
    }

    impl CookFolder {
        /// Open the picked folder. Its parent path may contain links (the
        /// system resolves the picker's choice), but the folder itself must
        /// not be one, and nothing below it is followed.
        pub fn open(root: &Path) -> Result<Self, FolderError> {
            let c = CString::new(root.as_os_str().as_bytes()).map_err(|_| FolderError::BadPath)?;
            // SAFETY: `c` is NUL-terminated; the fd is owned below.
            let fd = unsafe {
                libc::open(
                    c.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                return Err(FolderError::Open(std::io::Error::last_os_error()));
            }
            // SAFETY: `fd` is a fresh descriptor we own.
            Ok(Self {
                root: unsafe { OwnedFd::from_raw_fd(fd) },
            })
        }

        /// Walk to the directory holding the last component of `parts`.
        fn parent_of(&self, parts: &[&str]) -> Result<Option<OwnedFd>, FolderError> {
            let mut current: Option<OwnedFd> = None;
            for part in &parts[..parts.len() - 1] {
                let base = current
                    .as_ref()
                    .map_or(self.root.as_raw_fd(), |f| f.as_raw_fd());
                match open_dir_at(base, part) {
                    Ok(fd) => current = Some(fd),
                    // macOS reports a symlinked folder as ENOTDIR, not ELOOP.
                    Err(e) => {
                        if stat_at(base, part).is_ok_and(|st| st.kind == Kind::Symlink) {
                            return Err(FolderError::NotAFile);
                        }
                        return Err(map_open(e));
                    }
                }
            }
            Ok(current)
        }

        fn read(&self, path: &str, limit: u64) -> Result<Vec<u8>, FolderError> {
            let parts = components(path).ok_or(FolderError::BadPath)?;
            let parent = self.parent_of(&parts)?;
            let dir = parent
                .as_ref()
                .map_or(self.root.as_raw_fd(), |f| f.as_raw_fd());
            let (file, len) = open_file_at(dir, parts[parts.len() - 1], limit)?;
            read_limited(file, len, limit)
        }

        /// Read a `.cook` file found by [`scan`](Self::scan), re-walking from
        /// the pinned folder without following links.
        pub fn read_recipe(&self, path: &str, limit: u64) -> Result<Vec<u8>, FolderError> {
            self.read(path, limit)
        }

        /// Read a photo found by [`scan`](Self::scan), the same way.
        pub fn read_photo(&self, path: &str, limit: u64) -> Result<Vec<u8>, FolderError> {
            self.read(path, limit)
        }

        /// `lstat` of a path below the folder, walking without links.
        fn stat_path(&self, parts: &[&str]) -> Result<Option<Stat>, FolderError> {
            let parent = match self.parent_of(parts) {
                Ok(p) => p,
                Err(FolderError::Read(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(None);
                }
                Err(FolderError::Read(e)) if e.raw_os_error() == Some(libc::ENOTDIR) => {
                    return Ok(None);
                }
                Err(e) => return Err(e),
            };
            let dir = parent
                .as_ref()
                .map_or(self.root.as_raw_fd(), |f| f.as_raw_fd());
            match stat_at(dir, parts[parts.len() - 1]) {
                Ok(st) => Ok(Some(st)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(FolderError::Read(e)),
            }
        }

        /// List the importable recipes, read-only. Checks `cancel` per entry.
        pub fn scan(
            &self,
            limits: &ScanLimits,
            cancel: &AtomicBool,
        ) -> Result<FolderScan, FolderError> {
            let root = self.root.as_raw_fd();
            let (layout, recipe_root, prefix) = match stat_at(root, "recipes") {
                Ok(st) if st.kind == Kind::Dir => {
                    let fd = open_dir_at(root, "recipes").map_err(FolderError::Open)?;
                    (FolderLayout::Home, Some(fd), vec!["recipes".to_string()])
                }
                _ => (FolderLayout::Plain, None, Vec::new()),
            };
            let mut walk = Walk {
                folder: self,
                limits,
                cancel,
                scan: FolderScan {
                    layout,
                    recipes: Vec::new(),
                    skipped: Vec::new(),
                    truncated: None,
                },
                entries: 0,
                read: 0,
                digests: HashMap::new(),
                stop: false,
            };
            let start = recipe_root.as_ref().map_or(root, |f| f.as_raw_fd());
            walk.dir(start, &prefix, &[], 0)?;
            Ok(walk.scan)
        }
    }

    struct Walk<'a> {
        folder: &'a CookFolder,
        limits: &'a ScanLimits,
        cancel: &'a AtomicBool,
        scan: FolderScan,
        entries: usize,
        read: u64,
        /// Digest → display path of the first file with those bytes.
        digests: HashMap<String, String>,
        stop: bool,
    }

    impl Walk<'_> {
        fn truncate(&mut self, why: ScanTruncation) {
            if self.scan.truncated.is_none() || why != ScanTruncation::TooDeep {
                self.scan.truncated = Some(why);
            }
            if why != ScanTruncation::TooDeep {
                self.stop = true;
            }
        }

        /// `prefix` is the path from the picked folder to the recipe root;
        /// `rel` is the path from the recipe root to `dir`.
        fn dir(
            &mut self,
            dir: RawFd,
            prefix: &[String],
            rel: &[String],
            depth: usize,
        ) -> Result<(), FolderError> {
            let remaining = self.limits.max_entries.saturating_sub(self.entries);
            let (names, seen, more) = match list(dir, remaining, self.cancel) {
                Ok(n) => n,
                Err(FolderError::Cancelled) => return Err(FolderError::Cancelled),
                // An unreadable subfolder is skipped; an unreadable root fails.
                Err(FolderError::Read(e)) if depth == 0 => return Err(FolderError::Open(e)),
                Err(_) => return Ok(()),
            };
            self.entries += seen;
            if more {
                // Process what was read, then stop.
                self.scan.truncated = Some(ScanTruncation::TooManyEntries);
            }
            let mut subdirs = Vec::new();
            let mut stats = Vec::with_capacity(names.len());
            for name in &names {
                if self.cancel.load(Ordering::Relaxed) {
                    return Err(FolderError::Cancelled);
                }
                if let Some(inner) = icloud_placeholder(name) {
                    self.scan.skipped.push(SkippedFile {
                        display_path: join(rel, inner),
                        reason: SkipReason::NotDownloaded,
                    });
                    continue;
                }
                if name.starts_with('.') {
                    continue;
                }
                let Ok(st) = stat_at(dir, name) else { continue };
                stats.push((name.as_str(), st));
            }
            for &(name, st) in &stats {
                if self.stop {
                    return Ok(());
                }
                if self.cancel.load(Ordering::Relaxed) {
                    return Err(FolderError::Cancelled);
                }
                match st.kind {
                    Kind::Dir if !SKIPPED_DIRS.contains(&name) => subdirs.push(name),
                    Kind::Symlink if is_cook_name(name) => self.scan.skipped.push(SkippedFile {
                        display_path: join(rel, name),
                        reason: SkipReason::Symlink,
                    }),
                    Kind::File if is_cook_name(name) => {
                        self.recipe(dir, prefix, rel, name, st, &stats)?
                    }
                    _ => {}
                }
            }
            if more {
                self.truncate(ScanTruncation::TooManyEntries);
            }
            for name in subdirs {
                if self.stop {
                    return Ok(());
                }
                if depth + 1 > self.limits.max_depth {
                    self.truncate(ScanTruncation::TooDeep);
                    continue;
                }
                let Ok(fd) = open_dir_at(dir, name) else {
                    continue;
                };
                let mut child = rel.to_vec();
                child.push(name.to_string());
                self.dir(fd.as_raw_fd(), prefix, &child, depth + 1)?;
            }
            Ok(())
        }

        fn recipe(
            &mut self,
            dir: RawFd,
            prefix: &[String],
            rel: &[String],
            name: &str,
            st: Stat,
            siblings: &[(&str, Stat)],
        ) -> Result<(), FolderError> {
            let display_path = join(rel, name);
            let skip = |reason| SkippedFile {
                display_path: display_path.clone(),
                reason,
            };
            if st.len == 0 {
                self.scan.skipped.push(skip(SkipReason::Empty));
                return Ok(());
            }
            if st.len > self.limits.max_cook_bytes {
                self.scan.skipped.push(skip(SkipReason::TooLarge));
                return Ok(());
            }
            if self.scan.recipes.len() >= self.limits.max_recipes {
                self.truncate(ScanTruncation::TooManyRecipes);
                return Ok(());
            }
            if self.read + st.len > self.limits.read_budget {
                self.truncate(ScanTruncation::ReadBudget);
                return Ok(());
            }
            let bytes = match open_file_at(dir, name, self.limits.max_cook_bytes)
                .and_then(|(f, len)| read_limited(f, len, self.limits.max_cook_bytes))
            {
                Ok(b) => b,
                Err(FolderError::TooLarge { .. }) => {
                    self.scan.skipped.push(skip(SkipReason::TooLarge));
                    return Ok(());
                }
                Err(FolderError::NotAFile) => {
                    self.scan.skipped.push(skip(SkipReason::Symlink));
                    return Ok(());
                }
                Err(_) => {
                    self.scan.skipped.push(skip(SkipReason::Unreadable));
                    return Ok(());
                }
            };
            self.read += bytes.len() as u64;
            if bytes.is_empty() {
                self.scan.skipped.push(skip(SkipReason::Empty));
                return Ok(());
            }
            let digest = cook_digest(&bytes);
            if let Some(first) = self.digests.get(&digest) {
                let of = first.clone();
                self.scan.skipped.push(skip(SkipReason::Duplicate { of }));
                return Ok(());
            }
            let Ok(text) = String::from_utf8(bytes) else {
                self.scan.skipped.push(skip(SkipReason::NotText));
                return Ok(());
            };
            self.digests.insert(digest.clone(), display_path.clone());

            let stem = strip_cook_extension(name);
            let title = fond_domain::parse_cook(&text, stem)
                .map(|r| r.title)
                .unwrap_or_else(|_| stem.to_string());
            let text_json_len = serde_json::to_string(&text).map_or(u64::MAX, |s| s.len() as u64);
            let mut path_parts: Vec<String> = prefix.to_vec();
            path_parts.extend(rel.iter().cloned());
            let (photos, photo_issues) = self.photos(&text, &path_parts, stem, siblings)?;
            path_parts.push(name.to_string());
            self.scan.recipes.push(ScannedRecipe {
                path: path_parts.join("/"),
                display_path,
                file_name: name.to_string(),
                title,
                slug: import_slug(name, &text),
                digest,
                len: st.len,
                text_json_len,
                photos,
                photo_issues,
            });
            Ok(())
        }

        /// `dir_parts` is the recipe's folder below the picked folder.
        fn photos(
            &self,
            text: &str,
            dir_parts: &[String],
            stem: &str,
            siblings: &[(&str, Stat)],
        ) -> Result<(Vec<ScannedPhoto>, Vec<PhotoIssue>), FolderError> {
            let mut photos = Vec::new();
            let mut issues = Vec::new();
            let mut seen: HashSet<(u64, u64)> = HashSet::new();
            let mut take = |path: String,
                            st: Stat,
                            reference: &str,
                            photos: &mut Vec<ScannedPhoto>,
                            issues: &mut Vec<PhotoIssue>| {
                if !seen.insert((st.dev, st.ino)) {
                    return;
                }
                if st.len > self.limits.max_photo_bytes {
                    issues.push(PhotoIssue {
                        reference: reference.to_string(),
                        kind: PhotoIssueKind::TooLarge,
                    });
                } else if photos.len() >= self.limits.max_photos {
                    if !issues
                        .iter()
                        .any(|i: &PhotoIssue| i.kind == PhotoIssueKind::TooMany)
                    {
                        issues.push(PhotoIssue {
                            reference: reference.to_string(),
                            kind: PhotoIssueKind::TooMany,
                        });
                    }
                } else {
                    photos.push(ScannedPhoto { path, len: st.len });
                }
            };

            if let Some(reference) = fond_domain::CookDocument::parse(text).get(&["image"]) {
                let issue = |kind| PhotoIssue {
                    reference: reference.clone(),
                    kind,
                };
                if is_remote(&reference) {
                    issues.push(issue(PhotoIssueKind::Remote));
                } else if let Some(parts) = components(&reference) {
                    // Against the picked folder (fond home), then the recipe's folder.
                    let local: Vec<&str> = dir_parts
                        .iter()
                        .map(String::as_str)
                        .chain(parts.iter().copied())
                        .collect();
                    let mut found = None;
                    let mut not_a_file = false;
                    for candidate in [parts.clone(), local] {
                        match self.folder.stat_path(&candidate) {
                            Ok(Some(st)) if st.kind == Kind::File => {
                                found = Some((candidate.join("/"), st));
                                break;
                            }
                            Ok(Some(_)) | Err(FolderError::NotAFile) => not_a_file = true,
                            _ => {}
                        }
                    }
                    match found {
                        Some((path, st)) => take(path, st, &reference, &mut photos, &mut issues),
                        None if not_a_file => issues.push(issue(PhotoIssueKind::NotAFile)),
                        None => issues.push(issue(PhotoIssueKind::Missing)),
                    }
                } else {
                    issues.push(issue(PhotoIssueKind::OutsideFolder));
                }
            }

            let wanted: BTreeSet<&str> = siblings
                .iter()
                .filter(|(n, st)| st.kind == Kind::File && is_sidecar(n, stem))
                .map(|(n, _)| *n)
                .collect();
            for name in wanted {
                let st = siblings.iter().find(|(n, _)| *n == name).map(|(_, s)| *s);
                if let Some(st) = st {
                    let mut parts = dir_parts.to_vec();
                    parts.push(name.to_string());
                    take(parts.join("/"), st, name, &mut photos, &mut issues);
                }
            }
            Ok((photos, issues))
        }
    }

    fn is_sidecar(name: &str, stem: &str) -> bool {
        match name.rsplit_once('.') {
            Some((s, ext)) => {
                s == stem
                    && SIDECAR_EXTENSIONS
                        .iter()
                        .any(|e| ext.eq_ignore_ascii_case(e))
            }
            None => false,
        }
    }

    fn join(rel: &[String], name: &str) -> String {
        if rel.is_empty() {
            name.to_string()
        } else {
            format!("{}/{name}", rel.join("/"))
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn write(root: &Path, rel: &str, bytes: &[u8]) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn scan(root: &Path) -> FolderScan {
        CookFolder::open(root)
            .unwrap()
            .scan(&ScanLimits::default(), &AtomicBool::new(false))
            .unwrap()
    }

    #[test]
    fn a_fond_home_reads_recipes_and_resolves_image_paths_against_the_home() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            "recipes/chicken-adobo.cook",
            b"---\ntitle: Chicken Adobo\nimage: photos/ab/cdef.jpg\n---\nBrown @chicken{1%kg}.\n",
        );
        write(root, "photos/ab/cdef.jpg", b"jpeg");
        write(root, "fond.db", b"not a recipe");
        write(root, "overlay/users/me/notes.jsonl", b"{}");

        let scan = scan(root);
        assert_eq!(scan.layout, FolderLayout::Home);
        assert_eq!(scan.recipes.len(), 1);
        let r = &scan.recipes[0];
        assert_eq!(r.path, "recipes/chicken-adobo.cook");
        assert_eq!(r.display_path, "chicken-adobo.cook");
        assert_eq!(r.title, "Chicken Adobo");
        assert_eq!(r.slug, "chicken-adobo");
        assert_eq!(
            r.photos,
            vec![ScannedPhoto {
                path: "photos/ab/cdef.jpg".into(),
                len: 4
            }]
        );

        let folder = CookFolder::open(root).unwrap();
        let bytes = folder.read_recipe(&r.path, 1 << 20).unwrap();
        assert_eq!(cook_digest(&bytes), r.digest);
        assert_eq!(
            folder.read_photo(&r.photos[0].path, 1 << 20).unwrap(),
            b"jpeg"
        );
    }

    #[test]
    fn a_plain_folder_includes_subfolders_and_same_name_photos() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "soup.cook", b"Simmer @water{1%l}.\n");
        write(root, "soup.JPG", b"img");
        write(root, "soup.txt", b"no");
        write(
            root,
            "mains/stew.cook",
            b"---\nimage: stew-cover.png\n---\nStew.\n",
        );
        write(root, "mains/stew-cover.png", b"png");
        write(root, "mains/stew.webp", b"webp");
        write(root, ".hidden/x.cook", b"hidden");

        let scan = scan(root);
        assert_eq!(scan.layout, FolderLayout::Plain);
        let paths: Vec<_> = scan.recipes.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, ["soup.cook", "mains/stew.cook"]);
        assert_eq!(scan.recipes[0].photos[0].path, "soup.JPG");
        let stew: Vec<_> = scan.recipes[1]
            .photos
            .iter()
            .map(|p| p.path.as_str())
            .collect();
        // The image: reference (relative to the recipe's folder) is the cover.
        assert_eq!(stew, ["mains/stew-cover.png", "mains/stew.webp"]);
    }

    #[test]
    fn image_references_never_leave_the_folder_or_reach_the_network() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write(outside.path(), "secret.jpg", b"secret");
        let root = dir.path();
        let cases = [
            (
                "a.cook",
                "https://example.com/a.jpg",
                PhotoIssueKind::Remote,
            ),
            ("b.cook", "../secret.jpg", PhotoIssueKind::OutsideFolder),
            ("c.cook", "/etc/hosts", PhotoIssueKind::OutsideFolder),
            ("d.cook", "missing.jpg", PhotoIssueKind::Missing),
            ("e.cook", "link.jpg", PhotoIssueKind::NotAFile),
            ("f.cook", "linkdir/secret.jpg", PhotoIssueKind::NotAFile),
        ];
        for (name, image, _) in &cases {
            write(
                root,
                name,
                format!("---\nimage: {image}\n---\n{name}\n").as_bytes(),
            );
        }
        symlink(outside.path().join("secret.jpg"), root.join("link.jpg")).unwrap();
        symlink(outside.path(), root.join("linkdir")).unwrap();

        let scan = scan(root);
        for (name, _, kind) in cases {
            let r = scan.recipes.iter().find(|r| r.file_name == name).unwrap();
            assert!(r.photos.is_empty(), "{name}");
            assert_eq!(r.photo_issues[0].kind, kind, "{name}");
        }
    }

    #[test]
    fn symlinked_recipes_and_folders_are_never_followed() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write(outside.path(), "x.cook", b"outside");
        let root = dir.path();
        symlink(outside.path().join("x.cook"), root.join("x.cook")).unwrap();
        symlink(outside.path(), root.join("more")).unwrap();

        let scan = scan(root);
        assert!(scan.recipes.is_empty());
        assert_eq!(scan.skipped[0].reason, SkipReason::Symlink);

        // A symlinked recipes/ root is not a fond home.
        let home = tempfile::tempdir().unwrap();
        symlink(outside.path(), home.path().join("recipes")).unwrap();
        let scan = super::tests::scan(home.path());
        assert_eq!(scan.layout, FolderLayout::Plain);
        assert!(scan.recipes.is_empty());
    }

    #[test]
    fn a_folder_swapped_for_a_symlink_after_the_scan_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "mains/stew.cook", b"inside");
        write(outside.path(), "stew.cook", b"outside");
        let folder = CookFolder::open(root).unwrap();
        let scan = folder
            .scan(&ScanLimits::default(), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(scan.recipes[0].path, "mains/stew.cook");

        fs::rename(root.join("mains"), root.join("old")).unwrap();
        symlink(outside.path(), root.join("mains")).unwrap();
        assert!(folder.read_recipe("mains/stew.cook", 1 << 20).is_err());

        fs::remove_file(root.join("mains")).unwrap();
        fs::rename(root.join("old"), root.join("mains")).unwrap();
        fs::remove_file(root.join("mains/stew.cook")).unwrap();
        symlink(
            outside.path().join("stew.cook"),
            root.join("mains/stew.cook"),
        )
        .unwrap();
        assert!(folder.read_recipe("mains/stew.cook", 1 << 20).is_err());
        assert!(matches!(
            folder.read_recipe("../x", 10),
            Err(FolderError::BadPath)
        ));
        assert!(matches!(
            folder.read_recipe("/etc/hosts", 10),
            Err(FolderError::BadPath)
        ));
    }

    #[test]
    fn a_picked_folder_that_is_a_symlink_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        write(&real, "a.cook", b"A.\n");
        symlink(&real, dir.path().join("link")).unwrap();
        assert!(matches!(
            CookFolder::open(&dir.path().join("link")),
            Err(FolderError::Open(_))
        ));
        assert!(CookFolder::open(&real).is_ok());
    }

    #[test]
    fn a_huge_folder_is_read_only_up_to_the_entry_limit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for i in 0..50 {
            write(
                root,
                &format!("r{i:02}.cook"),
                format!("Recipe {i}.\n").as_bytes(),
            );
        }
        let folder = CookFolder::open(root).unwrap();
        let limits = ScanLimits {
            max_entries: 10,
            ..ScanLimits::default()
        };
        let scan = folder.scan(&limits, &AtomicBool::new(false)).unwrap();
        assert_eq!(scan.recipes.len(), 10, "what was read is still listed");
        assert_eq!(scan.truncated, Some(ScanTruncation::TooManyEntries));
    }

    #[test]
    fn a_fifo_is_skipped_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let fifo =
            std::ffi::CString::new(root.join("pipe.cook").as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let folder = CookFolder::open(root).unwrap();
        assert!(scan(root).recipes.is_empty());
        assert!(matches!(
            folder.read_recipe("pipe.cook", 10),
            Err(FolderError::NotAFile)
        ));
    }

    #[test]
    fn unimportable_files_are_reported_with_a_reason() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "a.cook", b"Same text.\n");
        write(root, "b.cook", b"Same text.\n");
        write(root, "bin.cook", &[0xff, 0xfe, 0x00]);
        write(root, "empty.cook", b"");
        write(root, "big.cook", &vec![b'a'; 400 * 1024 + 1]);
        write(root, ".later.cook.icloud", b"placeholder");

        let scan = scan(root);
        assert_eq!(scan.recipes.len(), 1);
        let reasons: HashMap<_, _> = scan
            .skipped
            .iter()
            .map(|s| (s.display_path.as_str(), s.reason.clone()))
            .collect();
        assert_eq!(
            reasons["b.cook"],
            SkipReason::Duplicate {
                of: "a.cook".into()
            }
        );
        assert_eq!(reasons["bin.cook"], SkipReason::NotText);
        assert_eq!(reasons["empty.cook"], SkipReason::Empty);
        assert_eq!(reasons["big.cook"], SkipReason::TooLarge);
        assert_eq!(reasons["later.cook"], SkipReason::NotDownloaded);
    }

    #[test]
    fn limits_stop_the_scan_and_say_why() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for i in 0..5 {
            write(
                root,
                &format!("r{i}.cook"),
                format!("Recipe {i}.\n").as_bytes(),
            );
        }
        let folder = CookFolder::open(root).unwrap();
        let limits = ScanLimits {
            max_recipes: 3,
            ..ScanLimits::default()
        };
        let scan = folder.scan(&limits, &AtomicBool::new(false)).unwrap();
        assert_eq!(scan.recipes.len(), 3);
        assert_eq!(scan.truncated, Some(ScanTruncation::TooManyRecipes));

        let limits = ScanLimits {
            read_budget: 20,
            ..ScanLimits::default()
        };
        let scan = folder.scan(&limits, &AtomicBool::new(false)).unwrap();
        assert_eq!(scan.recipes.len(), 2);
        assert_eq!(scan.truncated, Some(ScanTruncation::ReadBudget));

        let cancelled = folder.scan(&ScanLimits::default(), &AtomicBool::new(true));
        assert!(matches!(cancelled, Err(FolderError::Cancelled)));
    }

    #[test]
    fn the_import_slug_comes_from_the_file_name_then_the_title() {
        assert_eq!(import_slug("Chicken Adobo.cook", ""), "chicken-adobo");
        assert_eq!(
            import_slug("½.cook", "---\ntitle: Half Batch\n---\n"),
            "half-batch"
        );
        assert_eq!(import_slug("½.cook", "No title.\n"), "recipe");
    }
}
