//! Paprika recipe importer.
//!
//! Parses `.paprikarecipe` (single gzipped JSON) and `.paprikarecipes`
//! (ZIP archive of gzipped JSONs) export files from the Paprika app.
//!
//! # Format
//!
//! - `.paprikarecipe`:  single gzip-compressed JSON
//! - `.paprikarecipes`: ZIP archive where each entry is a gzipped JSON
//!
//! No encryption, no DRM — standard gzip + ZIP.
//!
//! The CLI uses [`read_paprika_file`] and [`convert_paprika_batch`]. The app
//! uses [`ExportFile`], a bounded streaming reader, and [`convert`], which
//! writes Cooklang whose metadata reads back exactly.

pub mod app_convert;
mod convert;
mod parse;
pub mod reader;
mod types;

pub use app_convert::{Converted, convert, convert_with_limits};
pub use convert::*;
pub use parse::*;
pub use reader::{ExportFile, Fingerprint, Limits, PaprikaError, Problem, Read, Scan, ScanItem};
pub use types::*;
