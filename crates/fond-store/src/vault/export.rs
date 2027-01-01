//! Open export (#184, R-14): the library as plain files the owner can keep
//! and read anywhere, and the clean-vault import that brings it back with
//! the same bytes, IDs, links, provenance, and conflict heads. The format is
//! specified in `docs/export-format-v1.md`.
//!
//! An export is plaintext by design (the N-02 exemption): it is written only
//! into a destination the owner confirmed, first as
//! `fond-export-<time>.incomplete/`, renamed when every file is on disk.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use uuid::Uuid;

use super::entity::{FieldValue, FieldWrite, validate, write_put};
use super::ids::{derive_eid, parse_uuid, uuid_text};
use super::jcs::Json;
use super::ops::Batch;
use super::photo::{
    MAX_PHOTO_BYTES, asset_write, check_photo_size, deleted_write, insert_asset,
    insert_pending_asset,
};
use super::recipe::{insert_rev, revision_text, validate_slug};
use super::schema::EntityKind;
use super::snapshot::require_fresh;
use super::{Vault, invalid};
use crate::StoreError;

/// Largest recipe file an import reads.
const MAX_RECIPE_FILE: u64 = 4 << 20;
/// Largest manifest or overlay an import reads.
const MAX_JSON_FILE: u64 = 64 << 20;

/// What an export wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportReport {
    /// The finished export folder.
    pub folder: PathBuf,
    pub recipes: u64,
    /// Extra files for recipes edited in two places.
    pub conflict_files: u64,
    pub photos: u64,
    /// Live photos whose bytes aren't on this device (listed, no file).
    pub photos_missing: u64,
}

/// What an import brought in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportImportReport {
    pub recipes: u64,
    pub photos: u64,
    pub notes: u64,
    pub cooks: u64,
    /// Recipe files edited since the export: imported as new versions.
    pub changed_files: u64,
    /// Photos listed without a file (not on the exporting device).
    pub photos_missing: u64,
    /// Rows of other household members (multi-user arrives later).
    pub skipped_rows: u64,
}

/// Reads an export's files for an import (the app reads through a
/// no-follow, folder-pinned reader).
pub trait ExportFiles {
    /// The bytes of `path` (relative, `/`-separated), at most `limit` bytes.
    fn read(&mut self, path: &str, limit: u64) -> Result<Vec<u8>, StoreError>;
}

/// Plain `std::fs` reader for tests and the CLI.
pub struct DirFiles(pub PathBuf);

impl ExportFiles for DirFiles {
    fn read(&mut self, path: &str, limit: u64) -> Result<Vec<u8>, StoreError> {
        check_rel(path)?;
        let full = self.0.join(path);
        let meta = fs::symlink_metadata(&full)?;
        if !meta.file_type().is_file() || meta.len() > limit {
            return Err(invalid("an export file is missing or too large"));
        }
        Ok(fs::read(full)?)
    }
}

/// Export paths are `name` or `dir/name` of ASCII letters, digits, `-`,
/// `_`, and `.`, never `.`/`..`.
fn check_rel(path: &str) -> Result<(), StoreError> {
    let ok = !path.is_empty()
        && path.split('/').count() <= 2
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part.len() <= 200
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        });
    if ok {
        Ok(())
    } else {
        Err(invalid("an export path isn't valid"))
    }
}

fn image_ext(bytes: &[u8]) -> &'static str {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => "jpg",
        [0x89, b'P', b'N', b'G', ..] => "png",
        [b'G', b'I', b'F', b'8', ..] => "gif",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => "webp",
        [
            _,
            _,
            _,
            _,
            b'f',
            b't',
            b'y',
            b'p',
            b'h',
            b'e',
            b'i',
            b'c' | b'x',
            ..,
        ]
        | [
            _,
            _,
            _,
            _,
            b'f',
            b't',
            b'y',
            b'p',
            b'm',
            b'i',
            b'f',
            b'1',
            ..,
        ] => "heic",
        _ => "bin",
    }
}

/// `<slug ≤ 60>-<recipe uuid>`: ASCII, unique, case-insensitively too.
fn file_stem(slug: &str, id: Uuid) -> String {
    let cut: String = slug
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
        .take(60)
        .collect();
    let cut = cut.trim_matches('-');
    if cut.is_empty() {
        uuid_text(id)
    } else {
        format!("{cut}-{}", uuid_text(id))
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}

fn sync_dir(path: &Path) -> Result<(), StoreError> {
    File::open(path)?.sync_all()?;
    Ok(())
}

fn rows(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
    cols: &[&str],
) -> Result<Vec<Value>, StoreError> {
    let mut stmt = conn.prepare(sql)?;
    let mut q = stmt.query(params)?;
    let mut out = Vec::new();
    while let Some(r) = q.next()? {
        let mut obj = serde_json::Map::new();
        for (i, c) in cols.iter().enumerate() {
            let v = match r.get::<_, SqlValue>(i)? {
                SqlValue::Null => Value::Null,
                SqlValue::Integer(n) => Value::from(n),
                SqlValue::Text(s) => Value::String(s),
                SqlValue::Real(f) => Value::from(f),
                SqlValue::Blob(_) => return Err(invalid("unexpected binary value")),
            };
            obj.insert((*c).to_string(), v);
        }
        out.push(Value::Object(obj));
    }
    Ok(out)
}

impl Vault {
    /// Write an open export of the library into `parent` (a folder the owner
    /// chose). Visible recipes only; older revisions stay in snapshots.
    pub fn write_open_export(
        &self,
        parent: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ExportReport, StoreError> {
        let stamp = chrono::DateTime::from_timestamp_millis(self.now_ms() as i64)
            .unwrap_or_default()
            .format("%Y%m%d-%H%M%S")
            .to_string();
        let name = format!("fond-export-{stamp}");
        let staging = parent.join(format!("{name}.incomplete"));
        let done = parent.join(&name);
        if done.exists() {
            return Err(invalid("an export with this name already exists"));
        }
        fs::create_dir(&staging)?;
        let result = self.export_into(&staging, cancelled);
        let mut report = match result {
            Ok(r) => r,
            Err(e) => {
                // Plaintext must not linger half-written.
                let _ = fs::remove_dir_all(&staging);
                return Err(e);
            }
        };
        sync_dir(&staging)?;
        fs::rename(&staging, &done)?;
        sync_dir(parent)?;
        report.folder = done;
        Ok(report)
    }

    fn export_into(
        &self,
        dir: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ExportReport, StoreError> {
        fs::create_dir(dir.join("recipes"))?;
        fs::create_dir(dir.join("photos"))?;
        let tx = self.conn().unchecked_transaction()?;
        let mut report = ExportReport::default();
        let owner = self.owner()?.map(uuid_text);

        let ids: Vec<String> = tx
            .prepare("SELECT id FROM recipes ORDER BY id")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut exported: HashSet<String> = HashSet::new();
        let mut manifest_recipes = Vec::new();
        let mut file_hashes: BTreeMap<String, String> = BTreeMap::new();
        for id in &ids {
            if cancelled() {
                return Err(StoreError::Cancelled);
            }
            let uuid = parse_uuid(id).ok_or_else(|| invalid("bad recipe id"))?;
            let Some(view) = self.recipe(uuid)? else {
                continue;
            };
            if !view.visible {
                continue;
            }
            let stem = file_stem(&view.slug, uuid);
            let mut heads = Vec::new();
            for (n, rev) in view.heads.iter().enumerate() {
                let text = revision_text(&tx, &uuid_text(*rev))?
                    .ok_or_else(|| invalid("a revision is missing"))?;
                let file = if n == 0 {
                    format!("recipes/{stem}.cook")
                } else {
                    format!("recipes/{stem}.head-{n}.cook")
                };
                write_new(&dir.join(&file), text.as_bytes())?;
                let hash = blake3::hash(text.as_bytes()).to_hex().to_string();
                file_hashes.insert(file.clone(), hash.clone());
                heads.push(json!({ "rev": uuid_text(*rev), "file": file, "blake3": hash }));
                if n > 0 {
                    report.conflict_files += 1;
                }
            }
            manifest_recipes.push(json!({
                "id": id,
                "slug": view.slug,
                "displayed_rev": uuid_text(view.displayed_rev),
                "heads": heads,
            }));
            exported.insert(id.clone());
            report.recipes += 1;
        }

        // Live photos of exported recipes.
        let mut photos = Vec::new();
        let mut manifest_photos = Vec::new();
        let all = rows(
            &tx,
            "SELECT id, recipe, pos, asset, created_at, updated_at FROM photos WHERE deleted = 0 ORDER BY recipe, pos, id",
            [],
            &["id", "recipe", "pos", "asset", "created_at", "updated_at"],
        )?;
        for p in all {
            if cancelled() {
                return Err(StoreError::Cancelled);
            }
            let recipe = p["recipe"].as_str().unwrap_or_default().to_string();
            if !exported.contains(&recipe) {
                continue;
            }
            let id = p["id"].as_str().unwrap_or_default().to_string();
            let bytes: Option<Vec<u8>> = tx
                .query_row(
                    "SELECT bytes FROM photo_asset_bytes WHERE asset = ?1",
                    [p["asset"].as_str().unwrap_or_default()],
                    |r| r.get(0),
                )
                .optional()?;
            let file = match bytes {
                Some(bytes) => {
                    let file = format!("photos/{id}.{}", image_ext(&bytes));
                    write_new(&dir.join(&file), &bytes)?;
                    let hash = blake3::hash(&bytes).to_hex().to_string();
                    file_hashes.insert(file.clone(), hash.clone());
                    manifest_photos.push(
                        json!({ "id": id, "file": file, "blake3": hash, "len": bytes.len() }),
                    );
                    report.photos += 1;
                    Some(file)
                }
                None => {
                    // Bytes not on this device (a download pending): keep
                    // the photo and what its image must be.
                    let (len, hash): (i64, String) = tx.query_row(
                        "SELECT len, plain_hash FROM photo_assets WHERE id = ?1",
                        [p["asset"].as_str().unwrap_or_default()],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?;
                    manifest_photos
                        .push(json!({ "id": id, "file": Value::Null, "blake3": hash, "len": len }));
                    report.photos_missing += 1;
                    None
                }
            };
            photos.push(json!({
                "id": id, "recipe": recipe, "pos": p["pos"], "file": file,
                "created_at": p["created_at"], "updated_at": p["updated_at"],
            }));
        }

        let of_exported = |list: Vec<Value>| -> Vec<Value> {
            list.into_iter()
                .filter(|r| r["recipe"].as_str().is_some_and(|id| exported.contains(id)))
                .collect()
        };
        let notes = of_exported(rows(
            &tx,
            "SELECT id, owner, recipe, body, created_at, updated_at FROM notes WHERE deleted = 0 ORDER BY id",
            [],
            &["id", "owner", "recipe", "body", "created_at", "updated_at"],
        )?);
        let ratings = of_exported(rows(
            &tx,
            "SELECT id, owner, recipe, score, created_at, updated_at FROM ratings WHERE deleted = 0 ORDER BY id",
            [],
            &["id", "owner", "recipe", "score", "created_at", "updated_at"],
        )?);
        let cooks = of_exported(rows(
            &tx,
            "SELECT id, owner, recipe, started, finished, steps_done, steps_total, notes, created_at, updated_at FROM cook_logs WHERE deleted = 0 ORDER BY id",
            [],
            &[
                "id",
                "owner",
                "recipe",
                "started",
                "finished",
                "steps_done",
                "steps_total",
                "notes",
                "created_at",
                "updated_at",
            ],
        )?);
        let sources = of_exported(rows(
            &tx,
            "SELECT id, recipe, namespace, key, imported, label, created_at, updated_at FROM sources WHERE deleted = 0 ORDER BY id",
            [],
            &[
                "id",
                "recipe",
                "namespace",
                "key",
                "imported",
                "label",
                "created_at",
                "updated_at",
            ],
        )?);
        let users = rows(
            &tx,
            "SELECT id, name, created_at, updated_at FROM users WHERE deleted = 0 ORDER BY id",
            [],
            &["id", "name", "created_at", "updated_at"],
        )?;
        let diets = rows(
            &tx,
            "SELECT id, owner, kind, value, created_at, updated_at FROM diets WHERE deleted = 0 ORDER BY id",
            [],
            &["id", "owner", "kind", "value", "created_at", "updated_at"],
        )?;
        let pantry = rows(
            &tx,
            "SELECT id, name, present, qty, unit, par, expiry, created_at, updated_at FROM pantry_items WHERE deleted = 0 ORDER BY id",
            [],
            &[
                "id",
                "name",
                "present",
                "qty",
                "unit",
                "par",
                "expiry",
                "created_at",
                "updated_at",
            ],
        )?;
        let items = rows(
            &tx,
            "SELECT id, list, name, checked, qty, unit, aisle, recipe, created_at, updated_at FROM grocery_items WHERE deleted = 0 ORDER BY id",
            [],
            &[
                "id",
                "list",
                "name",
                "checked",
                "qty",
                "unit",
                "aisle",
                "recipe",
                "created_at",
                "updated_at",
            ],
        )?;
        let entries = rows(
            &tx,
            "SELECT id, plan, date, meal, recipe, created_at, updated_at FROM meal_entries WHERE deleted = 0 ORDER BY id",
            [],
            &[
                "id",
                "plan",
                "date",
                "meal",
                "recipe",
                "created_at",
                "updated_at",
            ],
        )?;
        // Parents of live children, tombstoned ones included.
        let lists = rows(
            &tx,
            "SELECT id, name, deleted, created_at, updated_at FROM grocery_lists l WHERE deleted = 0 \
            OR EXISTS (SELECT 1 FROM grocery_items i WHERE i.list = l.id AND i.deleted = 0) ORDER BY id",
            [],
            &["id", "name", "deleted", "created_at", "updated_at"],
        )?;
        let plans = rows(
            &tx,
            "SELECT id, name, start, deleted, created_at, updated_at FROM meal_plans p WHERE deleted = 0 \
            OR EXISTS (SELECT 1 FROM meal_entries e WHERE e.plan = p.id AND e.deleted = 0) ORDER BY id",
            [],
            &["id", "name", "start", "deleted", "created_at", "updated_at"],
        )?;
        // Hidden recipes that live household rows still point to.
        let mut stubs = Vec::new();
        let mut stubbed = HashSet::new();
        for r in items.iter().chain(entries.iter()) {
            if let Some(id) = r["recipe"].as_str()
                && !exported.contains(id)
                && stubbed.insert(id.to_string())
            {
                let slug: Option<String> = tx
                    .query_row("SELECT slug FROM recipes WHERE id = ?1", [id], |r| r.get(0))
                    .optional()?;
                stubs.push(json!({ "id": id, "slug": slug }));
            }
        }

        let overlay = json!({
            "format": "fond-export-overlay",
            "version": 1,
            "users": users,
            "photos": photos,
            "sources": sources,
            "notes": notes,
            "ratings": ratings,
            "cook_logs": cooks,
            "diets": diets,
            "pantry_items": pantry,
            "grocery_lists": lists,
            "grocery_items": items,
            "meal_plans": plans,
            "meal_entries": entries,
        });
        let overlay_bytes =
            serde_json::to_vec_pretty(&overlay).map_err(|_| invalid("export failed"))?;
        write_new(&dir.join("overlay.json"), &overlay_bytes)?;
        file_hashes.insert(
            "overlay.json".into(),
            blake3::hash(&overlay_bytes).to_hex().to_string(),
        );
        let created = super::time_text(self.now_ms());
        let manifest = json!({
            "format": "fond-export",
            "version": 1,
            "created": created,
            "owner_user": owner,
            "recipes": manifest_recipes,
            "stubs": stubs,
            "photos": manifest_photos,
            "files": file_hashes,
        });
        write_new(
            &dir.join("manifest.json"),
            &serde_json::to_vec_pretty(&manifest).map_err(|_| invalid("export failed"))?,
        )?;
        sync_dir(&dir.join("recipes"))?;
        sync_dir(&dir.join("photos"))?;
        tx.finish()?;
        Ok(report)
    }

    /// Import an open export into this vault, which must be new and never
    /// written (the app stages it, then switches). Recipe bytes, IDs, photo
    /// and overlay links, provenance, and every conflict head come back. A
    /// recipe file edited since the export is imported as a new version
    /// (reported). The result is a new library lineage, disconnected from
    /// sync.
    pub fn import_open_export(
        &self,
        files: &mut dyn ExportFiles,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ExportImportReport, StoreError> {
        require_fresh(self.conn())?;
        let bad = || invalid("this export's manifest isn't valid");
        let manifest = parse(&files.read("manifest.json", MAX_JSON_FILE)?)?;
        if manifest["format"] != "fond-export" || manifest["version"] != 1 {
            return Err(invalid(
                "this folder isn't a fond export, or was made by a newer version",
            ));
        }
        let overlay_bytes = files.read("overlay.json", MAX_JSON_FILE)?;
        let overlay_hash = blake3::hash(&overlay_bytes).to_hex().to_string();
        let overlay = parse(&overlay_bytes)?;
        if manifest["files"]["overlay.json"].as_str() != Some(overlay_hash.as_str()) {
            return Err(invalid(
                "this export's overlay.json was changed after the export",
            ));
        }
        let owner = match manifest["owner_user"].as_str() {
            Some(s) => Some(parse_uuid(s).ok_or_else(bad)?),
            None => None,
        };
        let owner_name = overlay["users"]
            .as_array()
            .and_then(|u| {
                u.iter()
                    .find(|u| owner.is_some_and(|o| u["id"] == uuid_text(o)))
            })
            .and_then(|u| u["name"].as_str())
            .unwrap_or("Me")
            .to_string();
        let mut report = ExportImportReport::default();
        // Every file is read once, by a name the export itself would write.
        let mut seen: HashSet<String> = HashSet::new();
        let mut claim = |file: &str, dir: &str, cook: bool| -> Result<(), StoreError> {
            check_rel(file)?;
            let ok = file
                .strip_prefix(dir)
                .is_some_and(|name| !name.contains('/'))
                && file.ends_with(".cook") == cook
                && seen.insert(file.to_ascii_lowercase());
            if ok {
                Ok(())
            } else {
                Err(invalid(
                    "this export lists a file twice or in the wrong place",
                ))
            }
        };
        let is_owner = |row: &Value| owner.is_some_and(|o| row["owner"] == uuid_text(o));

        // Recipes, each head in its own change, oldest first (the displayed
        // head is written last, so it stays displayed).
        let mut recipe_ids: HashSet<String> = HashSet::new();
        for r in manifest["recipes"].as_array().ok_or_else(bad)? {
            if cancelled() {
                return Err(StoreError::Cancelled);
            }
            let id = r["id"].as_str().and_then(parse_uuid).ok_or_else(bad)?;
            let slug = r["slug"].as_str().ok_or_else(bad)?;
            validate_slug(slug)?;
            let heads = r["heads"]
                .as_array()
                .filter(|h| !h.is_empty())
                .ok_or_else(bad)?;
            if heads[0]["rev"] != r["displayed_rev"] {
                return Err(bad());
            }
            for (n, head) in heads.iter().rev().enumerate() {
                let file = head["file"].as_str().ok_or_else(bad)?;
                claim(file, "recipes/", true)?;
                let bytes = files.read(file, MAX_RECIPE_FILE)?;
                let text =
                    String::from_utf8(bytes).map_err(|_| invalid("a recipe file isn't UTF-8"))?;
                let unchanged = head["blake3"].as_str()
                    == Some(blake3::hash(text.as_bytes()).to_hex().as_str());
                let rev = head["rev"].as_str().and_then(parse_uuid).ok_or_else(bad)?;
                let mut batch = begin_owned(self, owner, &owner_name)?;
                if n == 0 {
                    batch.put(
                        EntityKind::Recipe,
                        id,
                        [("slug".to_string(), Json::str(slug))].into(),
                        Vec::new(),
                    )?;
                    let now = batch.now_text();
                    batch.tx.execute(
                        "INSERT INTO recipes (id, slug, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
                        params![uuid_text(id), slug, now],
                    )?;
                }
                let (rev, hlc) = if unchanged {
                    (rev, batch.rev_with_id(rev, id, &[], &text)?)
                } else {
                    report.changed_files += 1;
                    batch.rev(id, &[], &text)?
                };
                insert_rev(&batch, id, rev, hlc, &[], &text)?;
                super::projection::reproject(&batch.tx, id)?;
                batch.commit()?;
            }
            recipe_ids.insert(uuid_text(id));
            report.recipes += 1;
        }
        let stubs: HashSet<String> = manifest["stubs"]
            .as_array()
            .map(|s| {
                s.iter()
                    .filter_map(|s| s["id"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        // Photos: same photo IDs, fresh image versions.
        for p in overlay["photos"].as_array().ok_or_else(bad)? {
            if cancelled() {
                return Err(StoreError::Cancelled);
            }
            let recipe = p["recipe"]
                .as_str()
                .filter(|r| recipe_ids.contains(*r))
                .ok_or_else(bad)?;
            let id_text = p["id"].as_str().ok_or_else(bad)?;
            let id = parse_uuid(id_text).ok_or_else(bad)?;
            let pos = p["pos"]
                .as_i64()
                .filter(|n| (0..=999).contains(n))
                .ok_or_else(bad)?;
            let listed = manifest["photos"]
                .as_array()
                .and_then(|l| l.iter().find(|m| m["id"] == id_text))
                .ok_or_else(bad)?;
            if listed["file"] != p["file"] {
                return Err(bad());
            }
            let mut batch = begin_owned(self, owner, &owner_name)?;
            let (asset, reference) = match p["file"].as_str() {
                Some(file) => {
                    claim(file, "photos/", false)?;
                    let bytes = files.read(file, MAX_PHOTO_BYTES as u64)?;
                    check_photo_size(&bytes)?;
                    if listed["blake3"].as_str() != Some(blake3::hash(&bytes).to_hex().as_str()) {
                        report.changed_files += 1;
                    }
                    report.photos += 1;
                    insert_asset(&mut batch, &bytes)?
                }
                None => {
                    // The image wasn't on the exporting device: the photo
                    // comes back with its image pending.
                    let len = listed["len"]
                        .as_u64()
                        .filter(|n| (1..=MAX_PHOTO_BYTES as u64).contains(n))
                        .ok_or_else(bad)?;
                    let hash = listed["blake3"]
                        .as_str()
                        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                        .ok_or_else(bad)?;
                    report.photos_missing += 1;
                    insert_pending_asset(&mut batch, len, &hash.to_ascii_lowercase())?
                }
            };
            let fields = vec![
                field(EntityKind::Photo, "recipe", FieldValue::Text(recipe.into()))?,
                asset_write(asset, reference),
                FieldWrite {
                    name: "pos",
                    json: Json::Int(pos as u64),
                    sql: SqlValue::Integer(pos),
                },
                deleted_write(false),
            ];
            write_put(&mut batch, EntityKind::Photo, id, fields, Vec::new(), true)?;
            stamp(&batch, "photos", id, p)?;
            super::projection::reproject(&batch.tx, parse_uuid(recipe).ok_or_else(bad)?)?;
            batch.commit()?;
        }

        // Provenance: the same derived source IDs.
        for s in overlay["sources"].as_array().ok_or_else(bad)? {
            let recipe = s["recipe"]
                .as_str()
                .filter(|r| recipe_ids.contains(*r))
                .ok_or_else(bad)?;
            let (ns, key) = (
                s["namespace"].as_str().ok_or_else(bad)?,
                s["key"].as_str().ok_or_else(bad)?,
            );
            let id = derive_eid(&["source", ns, key]);
            if s["id"].as_str() != Some(uuid_text(id).as_str()) {
                return Err(bad());
            }
            let mut fields = vec![
                field(
                    EntityKind::Source,
                    "recipe",
                    FieldValue::Text(recipe.into()),
                )?,
                field(EntityKind::Source, "namespace", FieldValue::Text(ns.into()))?,
                field(EntityKind::Source, "key", FieldValue::Text(key.into()))?,
                field(
                    EntityKind::Source,
                    "imported",
                    FieldValue::Text(s["imported"].as_str().ok_or_else(bad)?.into()),
                )?,
                deleted_write(false),
            ];
            if let Some(label) = s["label"].as_str() {
                fields.push(field(
                    EntityKind::Source,
                    "label",
                    FieldValue::Text(label.into()),
                )?);
            }
            let mut batch = begin_owned(self, owner, &owner_name)?;
            write_put(&mut batch, EntityKind::Source, id, fields, Vec::new(), true)?;
            stamp(&batch, "sources", id, s)?;
            batch.commit()?;
        }

        // The owner's journal; other members' rows wait for multi-user.
        let journal: [(&str, EntityKind, &[&str]); 3] = [
            ("notes", EntityKind::Note, &["recipe", "body"]),
            ("ratings", EntityKind::Rating, &["recipe", "score"]),
            (
                "cook_logs",
                EntityKind::CookLog,
                &[
                    "recipe",
                    "started",
                    "finished",
                    "steps_done",
                    "steps_total",
                    "notes",
                ],
            ),
        ];
        for (table, kind, cols) in journal {
            for row in overlay[table].as_array().ok_or_else(bad)? {
                if !is_owner(row) {
                    report.skipped_rows += 1;
                    continue;
                }
                if !row["recipe"]
                    .as_str()
                    .is_some_and(|r| recipe_ids.contains(r))
                {
                    return Err(bad());
                }
                let id = row["id"].as_str().and_then(parse_uuid).ok_or_else(bad)?;
                let mut fields = fields_of(kind, row, cols)?;
                fields.push(deleted_write(false));
                let mut batch = begin_owned(self, owner, &owner_name)?;
                if kind == EntityKind::Rating
                    && derive_eid(&[
                        "rating",
                        row["recipe"].as_str().unwrap_or(""),
                        &uuid_text(batch.owner()),
                    ]) != id
                {
                    return Err(bad());
                }
                write_put(&mut batch, kind, id, fields, Vec::new(), true)?;
                stamp(&batch, table, id, row)?;
                batch.commit()?;
                match kind {
                    EntityKind::Note => report.notes += 1,
                    EntityKind::CookLog => report.cooks += 1,
                    _ => {}
                }
            }
        }

        // Household kitchen rows (and the diets of the owner).
        let lists: HashSet<String> = ids_of(&overlay["grocery_lists"]);
        let plans: HashSet<String> = ids_of(&overlay["meal_plans"]);
        let refs_ok = |row: &Value| -> bool {
            row["recipe"]
                .as_str()
                .is_none_or(|r| recipe_ids.contains(r) || stubs.contains(r))
        };
        let kitchen: [(&str, EntityKind, &[&str], bool); 6] = [
            ("diets", EntityKind::Diet, &["kind", "value"], true),
            (
                "pantry_items",
                EntityKind::PantryItem,
                &["name", "present", "qty", "unit", "par", "expiry"],
                false,
            ),
            ("grocery_lists", EntityKind::GroceryList, &["name"], false),
            (
                "grocery_items",
                EntityKind::GroceryItem,
                &["list", "name", "checked", "qty", "unit", "aisle", "recipe"],
                false,
            ),
            (
                "meal_plans",
                EntityKind::MealPlan,
                &["name", "start"],
                false,
            ),
            (
                "meal_entries",
                EntityKind::MealEntry,
                &["plan", "date", "meal", "recipe"],
                false,
            ),
        ];
        for (table, kind, cols, personal) in kitchen {
            for row in overlay[table].as_array().ok_or_else(bad)? {
                if personal && !is_owner(row) {
                    report.skipped_rows += 1;
                    continue;
                }
                if !refs_ok(row)
                    || row["list"].as_str().is_some_and(|l| !lists.contains(l))
                    || row["plan"].as_str().is_some_and(|p| !plans.contains(p))
                {
                    return Err(bad());
                }
                let id = row["id"].as_str().and_then(parse_uuid).ok_or_else(bad)?;
                let deleted = match &row["deleted"] {
                    Value::Null => false,
                    Value::Bool(b) => *b,
                    Value::Number(n) if n.as_i64() == Some(0) => false,
                    Value::Number(n) if n.as_i64() == Some(1) => true,
                    _ => return Err(bad()),
                };
                let mut fields = fields_of(kind, row, cols)?;
                // Created live, then deleted, like any tombstone (ADR-025).
                fields.push(deleted_write(false));
                let mut batch = begin_owned(self, owner, &owner_name)?;
                write_put(&mut batch, kind, id, fields, Vec::new(), true)?;
                if deleted {
                    write_put(
                        &mut batch,
                        kind,
                        id,
                        vec![deleted_write(true)],
                        Vec::new(),
                        false,
                    )?;
                }
                stamp(&batch, table, id, row)?;
                batch.commit()?;
            }
        }

        // The owner comes back even when nothing else needed a change.
        if let Some(o) = owner
            && self.owner()?.is_none()
        {
            Batch::begin_as(self, o, &owner_name)?.commit()?;
        }
        if let (Some(o), Some(user)) = (
            owner,
            overlay["users"].as_array().and_then(|u| {
                u.iter()
                    .find(|u| owner.is_some_and(|o| u["id"] == uuid_text(o)))
            }),
        ) {
            // Device columns only, so no change is recorded.
            if let (Some(c), Some(u)) = (user["created_at"].as_str(), user["updated_at"].as_str()) {
                self.conn().execute(
                    "UPDATE users SET created_at = ?1, updated_at = ?2 WHERE id = ?3",
                    params![c, u, uuid_text(o)],
                )?;
            }
        }

        // A new lineage, disconnected from sync.
        for (k, v) in [("sync_opt_in", "0"), ("lineage", "imported-export")] {
            self.conn().execute(
                "INSERT INTO vault_meta (key, value) VALUES (?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [k, v],
            )?;
        }
        // Every recipe was just projected by this build into a fresh
        // library (#265).
        super::projection::mark_current_in(self.conn())?;
        Ok(report)
    }
}

fn begin_owned<'v>(v: &'v Vault, owner: Option<Uuid>, name: &str) -> Result<Batch<'v>, StoreError> {
    match owner {
        Some(o) => Batch::begin_as(v, o, name),
        None => Batch::begin(v),
    }
}

fn parse(bytes: &[u8]) -> Result<Value, StoreError> {
    serde_json::from_slice(bytes).map_err(|_| invalid("this export's files aren't valid JSON"))
}

fn ids_of(list: &Value) -> HashSet<String> {
    list.as_array()
        .map(|l| {
            l.iter()
                .filter_map(|r| r["id"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn field(kind: EntityKind, name: &str, value: FieldValue) -> Result<FieldWrite, StoreError> {
    let spec = kind.field(name).ok_or_else(|| invalid("unknown field"))?;
    validate(spec, &value)
}

/// The listed fields of an overlay row that are present (nulls skipped).
fn fields_of(kind: EntityKind, row: &Value, cols: &[&str]) -> Result<Vec<FieldWrite>, StoreError> {
    let mut out = Vec::new();
    for c in cols {
        let spec = kind.field(c).ok_or_else(|| invalid("unknown field"))?;
        let value = match &row[*c] {
            Value::Null => continue,
            Value::String(s) => FieldValue::Text(s.clone()),
            Value::Number(n) if spec.ty == super::schema::FieldType::Bool => {
                FieldValue::Bool(n.as_i64() == Some(1))
            }
            Value::Number(n) => FieldValue::Int(n.as_i64().ok_or_else(|| invalid("bad number"))?),
            Value::Bool(b) => FieldValue::Bool(*b),
            _ => return Err(invalid("this export's overlay isn't valid")),
        };
        out.push(validate(spec, &value)?);
    }
    Ok(out)
}

/// Keep the row's original timestamps (device columns, not op fields).
fn stamp(batch: &Batch<'_>, table: &str, id: Uuid, row: &Value) -> Result<(), StoreError> {
    if let (Some(c), Some(u)) = (row["created_at"].as_str(), row["updated_at"].as_str()) {
        batch.tx.execute(
            &format!("UPDATE {table} SET created_at = ?1, updated_at = ?2 WHERE id = ?3"),
            params![c, u, uuid_text(id)],
        )?;
    }
    Ok(())
}
