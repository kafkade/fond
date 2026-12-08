//! Editing a recipe and its photos in one change, restoring with photos,
//! Recently Deleted, removed-photo purge, and conflict resolution by the
//! versions the owner reviewed (#181; ADR-025 §6.6, §9).

use std::collections::{BTreeSet, HashMap, HashSet};

use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use super::entity::{FieldWrite, write_put};
use super::ids::{parse_uuid, uuid_text};
use super::jcs::Json;
use super::ops::Batch;
use super::photo::{asset_write, attach_in, check_photo_size, deleted_write, insert_asset};
use super::projection;
use super::recipe::{
    Graph, create_in, in_conflict, insert_rev, parse_rev, recipe_exists, revision_text,
    validate_slug,
};
use super::schema::EntityKind;
use super::{Vault, invalid, not_found, time_text};
use crate::StoreError;
use rusqlite::types::Value as SqlValue;

/// Most photos one save may add or replace.
pub const MAX_EDIT_PHOTOS: usize = 20;
/// Most new photo bytes one save may carry.
pub const MAX_EDIT_PHOTO_BYTES: usize = 60 * 1024 * 1024;
/// Days a removed photo's bytes stay on the device (ADR-025 §9).
pub const PHOTO_RETENTION_DAYS: u64 = 30;
/// Most assets one purge call clears.
const PURGE_BATCH: usize = 500;

/// A live photo as the editor loaded it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhotoSnapshot {
    pub photo: Uuid,
    pub asset: Uuid,
    pub pos: u16,
}

/// A position in the edited photo order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhotoSlot {
    /// An existing live photo (not removed).
    Existing(Uuid),
    /// The `n`th entry of [`PhotoEdits::added`].
    New(usize),
}

/// Photo changes staged in the editor, applied with the text in one change.
#[derive(Debug, Clone, Default)]
pub struct PhotoEdits<'a> {
    /// The live photos the editor loaded; the save is refused if they changed.
    pub expected: Vec<PhotoSnapshot>,
    pub added: Vec<&'a [u8]>,
    pub replaced: Vec<(Uuid, &'a [u8])>,
    pub removed: Vec<Uuid>,
    /// The final order of every remaining photo, cover first.
    pub order: Vec<PhotoSlot>,
}

/// Result of [`Vault::save_recipe_edit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditOutcome {
    /// Nothing differed; nothing was written.
    NoChange,
    /// One change was written. `rev` is the new revision when the text
    /// changed; `in_conflict` is true when another version remains.
    Saved {
        rev: Option<Uuid>,
        in_conflict: bool,
    },
    /// The recipe's photos changed since the editor loaded them; nothing was
    /// written.
    StalePhotos,
}

/// Result of [`Vault::restore_recipe_with_photos`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestoreOutcome {
    pub rev: Uuid,
    /// Photos the delete removed that came back.
    pub photos_restored: u32,
    /// Photos the delete removed whose bytes are no longer on this device.
    pub photos_missing: u32,
}

/// A deleted recipe, for Recently Deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedRecipe {
    pub id: Uuid,
    pub slug: String,
    /// The title of the text it would restore to (else the slug).
    pub title: String,
    /// Wall-clock time of the latest delete, in milliseconds.
    pub deleted_ms: u64,
}

/// One current version (uncovered head) of a recipe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadInfo {
    pub rev: Uuid,
    pub text: String,
    /// Wall-clock time it was written, in milliseconds.
    pub written_ms: u64,
}

/// Result of keeping one version or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepOutcome {
    /// `rev` resolves the original; `copy` is the new recipe for Keep Both.
    Resolved { rev: Uuid, copy: Option<Uuid> },
    /// The versions changed since the owner reviewed them; nothing was written.
    Stale,
}

/// Live photos of `recipe` as (photo, asset, pos).
fn live_photos(
    conn: &rusqlite::Connection,
    recipe: Uuid,
) -> Result<Vec<PhotoSnapshot>, StoreError> {
    let rows: Vec<(String, String, i64)> = conn
        .prepare("SELECT id, asset, pos FROM photos WHERE recipe = ?1 AND deleted = 0")?
        .query_map([uuid_text(recipe)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(p, a, pos)| {
            Some(PhotoSnapshot {
                photo: parse_uuid(&p)?,
                asset: parse_uuid(&a)?,
                pos: u16::try_from(pos).ok()?,
            })
        })
        .collect())
}

/// Check staged photo edits against themselves and their limits.
fn validate_edits(edits: &PhotoEdits<'_>) -> Result<(), StoreError> {
    let expected: HashSet<Uuid> = edits.expected.iter().map(|p| p.photo).collect();
    if expected.len() != edits.expected.len() {
        return Err(invalid("the loaded photos repeat a photo"));
    }
    let removed: HashSet<Uuid> = edits.removed.iter().copied().collect();
    if removed.len() != edits.removed.len() || !removed.is_subset(&expected) {
        return Err(invalid("a removed photo is not one of the recipe's photos"));
    }
    let mut replaced = HashSet::new();
    for (photo, _) in &edits.replaced {
        if !expected.contains(photo) || removed.contains(photo) || !replaced.insert(*photo) {
            return Err(invalid(
                "a replaced photo is not one of the recipe's remaining photos",
            ));
        }
    }
    let mut seen_existing = HashSet::new();
    let mut seen_new = HashSet::new();
    for slot in &edits.order {
        let ok = match slot {
            PhotoSlot::Existing(p) => {
                expected.contains(p) && !removed.contains(p) && seen_existing.insert(*p)
            }
            PhotoSlot::New(i) => *i < edits.added.len() && seen_new.insert(*i),
        };
        if !ok {
            return Err(invalid(
                "the photo order names a photo twice or one that isn't there",
            ));
        }
    }
    if seen_existing.len() != expected.len() - removed.len() || seen_new.len() != edits.added.len()
    {
        return Err(invalid(
            "the photo order must list every remaining photo once",
        ));
    }
    if edits.order.len() > 1000 {
        return Err(invalid("a recipe can hold at most 1000 photos"));
    }
    let count = edits.added.len() + edits.replaced.len();
    if count > MAX_EDIT_PHOTOS {
        return Err(invalid(format!(
            "a save can add or replace at most {MAX_EDIT_PHOTOS} photos"
        )));
    }
    let bytes = edits
        .added
        .iter()
        .chain(edits.replaced.iter().map(|(_, b)| b))
        .map(|b| b.len())
        .sum::<usize>();
    if bytes > MAX_EDIT_PHOTO_BYTES {
        return Err(StoreError::TooLarge {
            what: "these photos".into(),
            limit: MAX_EDIT_PHOTO_BYTES as u64,
        });
    }
    for b in edits
        .added
        .iter()
        .chain(edits.replaced.iter().map(|(_, b)| b))
    {
        check_photo_size(b)?;
    }
    Ok(())
}

/// Same members, assets, and positions (order of the list doesn't matter).
fn same_photos(a: &[PhotoSnapshot], b: &[PhotoSnapshot]) -> bool {
    let key = |v: &[PhotoSnapshot]| {
        v.iter()
            .map(|p| (p.photo, p.asset, p.pos))
            .collect::<BTreeSet<_>>()
    };
    a.len() == b.len() && key(a) == key(b)
}

/// Write staged photo edits into `batch`. `expected` has been checked.
fn apply_photo_edits(
    batch: &mut Batch<'_>,
    recipe: Uuid,
    edits: &PhotoEdits<'_>,
) -> Result<bool, StoreError> {
    let mut changed = false;
    for photo in &edits.removed {
        write_put(
            batch,
            EntityKind::Photo,
            *photo,
            vec![deleted_write(true)],
            Vec::new(),
            false,
        )?;
        batch.tx.execute(
            "UPDATE photos SET deleted_at = ?1 WHERE id = ?2",
            params![batch.now_text(), uuid_text(*photo)],
        )?;
        changed = true;
    }
    for (photo, bytes) in &edits.replaced {
        let (asset, reference) = insert_asset(batch, bytes)?;
        write_put(
            batch,
            EntityKind::Photo,
            *photo,
            vec![asset_write(asset, reference)],
            Vec::new(),
            false,
        )?;
        changed = true;
    }
    let pos_of: HashMap<Uuid, u16> = edits.expected.iter().map(|p| (p.photo, p.pos)).collect();
    for (k, slot) in edits.order.iter().enumerate() {
        let k = k as i64;
        match *slot {
            PhotoSlot::Existing(photo) => {
                if pos_of.get(&photo).map(|&p| i64::from(p)) != Some(k) {
                    write_put(
                        batch,
                        EntityKind::Photo,
                        photo,
                        vec![FieldWrite {
                            name: "pos",
                            json: Json::Int(k as u64),
                            sql: SqlValue::Integer(k),
                        }],
                        Vec::new(),
                        false,
                    )?;
                    changed = true;
                }
            }
            PhotoSlot::New(i) => {
                attach_in(batch, recipe, edits.added[i], k)?;
                changed = true;
            }
        }
    }
    Ok(changed)
}

/// The photos a recipe delete removed and nothing has touched since: the op
/// that last set each one's `deleted` field is a `deleted: true` put in the
/// same batch as a `del` of this recipe.
fn cascade_removed_photos(
    conn: &rusqlite::Connection,
    recipe: Uuid,
) -> Result<Vec<(Uuid, Uuid)>, StoreError> {
    let rid = uuid_text(recipe);
    let photos: Vec<(String, String)> = conn
        .prepare("SELECT id, asset FROM photos WHERE recipe = ?1 AND deleted = 1 ORDER BY pos, id")?
        .query_map([&rid], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for (photo, asset) in photos {
        let ops: Vec<(Option<i64>, Vec<u8>)> = conn
            .prepare(
                "SELECT txn, draft FROM ops WHERE entity = 'photo' AND eid = ?1 AND op = 'put' \
                 ORDER BY hlc_w DESC, hlc_c DESC, id DESC",
            )?
            .query_map([&photo], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let last = ops.into_iter().find_map(|(txn, draft)| {
            let v: serde_json::Value = serde_json::from_slice(&draft).ok()?;
            v.get("set")?.get("deleted")?.as_bool().map(|d| (txn, d))
        });
        let Some((Some(txn), true)) = last else {
            continue;
        };
        let in_delete: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM ops WHERE txn = ?1 AND entity = 'recipe' \
             AND eid = ?2 AND op = 'del')",
            params![txn, &rid],
            |r| r.get(0),
        )?;
        if let (true, Some(p), Some(a)) = (in_delete, parse_uuid(&photo), parse_uuid(&asset)) {
            out.push((p, a));
        }
    }
    Ok(out)
}

/// Bring back a removed photo with a fresh copy of its bytes (ADR-025 §9).
/// `false` when its bytes aren't on this device.
fn undelete_photo(batch: &mut Batch<'_>, photo: Uuid, asset: Uuid) -> Result<bool, StoreError> {
    let bytes: Option<Vec<u8>> = batch
        .tx
        .query_row(
            "SELECT bytes FROM photo_asset_bytes WHERE asset = ?1",
            [uuid_text(asset)],
            |r| r.get(0),
        )
        .optional()?;
    let Some(bytes) = bytes else {
        return Ok(false);
    };
    let (fresh, reference) = insert_asset(batch, &bytes)?;
    write_put(
        batch,
        EntityKind::Photo,
        photo,
        vec![asset_write(fresh, reference), deleted_write(false)],
        Vec::new(),
        false,
    )?;
    batch.tx.execute(
        "UPDATE photos SET deleted_at = NULL WHERE id = ?1",
        [uuid_text(photo)],
    )?;
    Ok(true)
}

impl Vault {
    /// Save an edit: new text (a revision on `base_rev`, as
    /// [`save_recipe_text`](Vault::save_recipe_text)) and staged photo
    /// changes, in one change or not at all. `photos` is `None` for a
    /// text-only save. A stale base keeps both versions (conflict); photos
    /// that changed since loading refuse the whole save.
    pub fn save_recipe_edit(
        &self,
        id: Uuid,
        base_rev: Uuid,
        text: Option<&str>,
        photos: Option<&PhotoEdits<'_>>,
    ) -> Result<EditOutcome, StoreError> {
        if let Some(edits) = photos {
            validate_edits(edits)?;
        }
        let mut batch = Batch::begin(self)?;
        if !recipe_exists(&batch.tx, id)? {
            return Err(not_found("recipe", id));
        }
        let graph = Graph::load(&batch.tx, id)?;
        let base = parse_rev(base_rev);
        if !graph.contains(&base) {
            return Err(not_found("revision", base_rev));
        }
        if !graph.state().visible() {
            return Err(invalid("the recipe is deleted; restore it first"));
        }
        if let Some(edits) = photos
            && !same_photos(&edits.expected, &live_photos(&batch.tx, id)?)
        {
            return Ok(EditOutcome::StalePhotos);
        }
        let mut rev = None;
        if let Some(text) = text
            && revision_text(&batch.tx, &base)?.as_deref() != Some(text)
        {
            let (r, hlc) = batch.rev(id, &[base_rev], text)?;
            insert_rev(&batch, id, r, hlc, &[base_rev], text)?;
            rev = Some(r);
        }
        let photos_changed = match photos {
            Some(edits) => apply_photo_edits(&mut batch, id, edits)?,
            None => false,
        };
        if rev.is_none() && !photos_changed {
            return Ok(EditOutcome::NoChange);
        }
        let state = Graph::load(&batch.tx, id)?.state();
        let conflict = in_conflict(&batch.tx, &state)?;
        projection::reproject(&batch.tx, id)?;
        batch.commit()?;
        Ok(EditOutcome::Saved {
            rev,
            in_conflict: conflict,
        })
    }

    /// Create a recipe from exact text with its photos (cover first), in one
    /// change. Returns its ID.
    pub fn create_recipe_with_photos(
        &self,
        text: &str,
        slug: &str,
        photos: &[&[u8]],
    ) -> Result<Uuid, StoreError> {
        validate_slug(slug)?;
        let edits = PhotoEdits {
            added: photos.to_vec(),
            order: (0..photos.len()).map(PhotoSlot::New).collect(),
            ..PhotoEdits::default()
        };
        validate_edits(&edits)?;
        let id = Uuid::now_v7();
        let mut batch = Batch::begin(self)?;
        create_in(&mut batch, id, slug, text)?;
        for (pos, bytes) in photos.iter().enumerate() {
            attach_in(&mut batch, id, bytes, pos as i64)?;
        }
        projection::reproject(&batch.tx, id)?;
        batch.commit()?;
        Ok(id)
    }

    /// Restore a deleted recipe and the photos its delete removed. Each photo
    /// whose bytes are still here comes back with a fresh copy of its image
    /// (a new asset, ADR-025 §9); the rest are counted as missing. Photos
    /// removed on their own stay removed.
    pub fn restore_recipe_with_photos(&self, id: Uuid) -> Result<RestoreOutcome, StoreError> {
        let mut batch = Batch::begin(self)?;
        if !recipe_exists(&batch.tx, id)? {
            return Err(not_found("recipe", id));
        }
        let state = Graph::load(&batch.tx, id)?.state();
        if state.visible() {
            return Err(invalid("the recipe is not deleted"));
        }
        let shown = state
            .displayed()
            .ok_or_else(|| not_found("revision of recipe", id))?
            .to_string();
        let text =
            revision_text(&batch.tx, &shown)?.ok_or_else(|| not_found("revision", &shown))?;
        let parents: Vec<Uuid> = state.covered.iter().filter_map(|s| parse_uuid(s)).collect();
        let (rev, hlc) = batch.rev(id, &parents, &text)?;
        let mut sorted = parents.clone();
        sorted.sort_unstable();
        insert_rev(&batch, id, rev, hlc, &sorted, &text)?;

        let (mut restored, mut missing) = (0u32, 0u32);
        for (photo, asset) in cascade_removed_photos(&batch.tx, id)? {
            if undelete_photo(&mut batch, photo, asset)? {
                restored += 1;
            } else {
                missing += 1;
            }
        }
        projection::reproject(&batch.tx, id)?;
        batch.commit()?;
        Ok(RestoreOutcome {
            rev,
            photos_restored: restored,
            photos_missing: missing,
        })
    }

    /// First step of restoring a recipe too large to come back with its
    /// photos in one change ([`restore_recipe_with_photos`](Self::restore_recipe_with_photos)
    /// refused with `TooLarge`): the text alone. The photos its delete
    /// removed then come back with
    /// [`restore_removed_photos`](Self::restore_removed_photos). Returns the
    /// displayed revision (the existing one when already restored).
    pub fn restore_recipe_text(&self, id: Uuid) -> Result<Uuid, StoreError> {
        let mut batch = Batch::begin(self)?;
        if !recipe_exists(&batch.tx, id)? {
            return Err(not_found("recipe", id));
        }
        let state = Graph::load(&batch.tx, id)?.state();
        let shown = state
            .displayed()
            .ok_or_else(|| not_found("revision of recipe", id))?
            .to_string();
        if state.visible() {
            return parse_uuid(&shown).ok_or_else(|| not_found("revision", &shown));
        }
        let text =
            revision_text(&batch.tx, &shown)?.ok_or_else(|| not_found("revision", &shown))?;
        let parents: Vec<Uuid> = state.covered.iter().filter_map(|s| parse_uuid(s)).collect();
        let (rev, hlc) = batch.rev(id, &parents, &text)?;
        let mut sorted = parents.clone();
        sorted.sort_unstable();
        insert_rev(&batch, id, rev, hlc, &sorted, &text)?;
        projection::reproject(&batch.tx, id)?;
        batch.commit()?;
        Ok(rev)
    }

    /// Photos the recipe's delete removed that could still come back:
    /// `(with bytes on this device, without)`.
    pub fn restorable_photos(&self, id: Uuid) -> Result<(u32, u32), StoreError> {
        let conn = self.conn();
        let (mut present, mut missing) = (0u32, 0u32);
        for (_, asset) in cascade_removed_photos(conn, id)? {
            let has: bool = conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM photo_asset_bytes WHERE asset = ?1)",
                [uuid_text(asset)],
                |r| r.get(0),
            )?;
            if has { present += 1 } else { missing += 1 }
        }
        Ok((present, missing))
    }

    /// Bring back up to `limit` photos the recipe's delete removed (those
    /// whose bytes are here), each in its own change. The recipe must be
    /// visible. Returns how many came back; call again until it returns 0.
    pub fn restore_removed_photos(&self, id: Uuid, limit: u32) -> Result<u32, StoreError> {
        if !super::recipe::is_visible(self.conn(), id)? {
            return Err(invalid("restore the recipe first"));
        }
        let mut restored = 0;
        for (photo, asset) in cascade_removed_photos(self.conn(), id)? {
            if restored >= limit {
                break;
            }
            let mut batch = Batch::begin(self)?;
            if undelete_photo(&mut batch, photo, asset)? {
                projection::reproject(&batch.tx, id)?;
                batch.commit()?;
                restored += 1;
            }
        }
        Ok(restored)
    }

    /// Deleted recipes, most recently deleted first.
    pub fn list_deleted_recipes(&self) -> Result<Vec<DeletedRecipe>, StoreError> {
        let conn = self.conn();
        let rows: Vec<(String, String, i64)> = conn
            .prepare(
                "SELECT r.id, r.slug, MAX(d.hlc_w) FROM recipes r \
                 JOIN recipe_deletes d ON d.recipe = r.id GROUP BY r.id",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let mut out = Vec::new();
        for (id, slug, deleted) in rows {
            let Some(uid) = parse_uuid(&id) else { continue };
            let state = Graph::load(conn, uid)?.state();
            if state.visible() {
                continue;
            }
            let title = match state.displayed() {
                Some(rev) => revision_text(conn, rev)?
                    .and_then(|t| fond_domain::parse_cook(&t, &slug).ok())
                    .map(|r| r.title)
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| slug.clone()),
                None => slug.clone(),
            };
            out.push(DeletedRecipe {
                id: uid,
                slug,
                title,
                deleted_ms: u64::try_from(deleted).unwrap_or(0),
            });
        }
        out.sort_by(|a, b| b.deleted_ms.cmp(&a.deleted_ms).then(a.id.cmp(&b.id)));
        Ok(out)
    }

    /// Clear the bytes (and thumbnails) of images whose photos were all
    /// removed more than [`PHOTO_RETENTION_DAYS`] ago, that no live photo uses,
    /// and that no unpublished change still references (the outbox must upload
    /// an asset before its batch, ADR-025 §9): no op of a local transaction not
    /// yet in iCloud, no asset sealed but not uploaded, and no unsealed seed
    /// batch. Before sync publishes anything, nothing is purged. Metadata and
    /// tombstones stay.
    /// Local only: writes no ops. Clears at most a bounded number per call;
    /// returns how many.
    pub fn purge_removed_photo_bytes(&self) -> Result<u32, StoreError> {
        let cutoff = time_text(
            self.now_ms()
                .saturating_sub(PHOTO_RETENTION_DAYS * 24 * 60 * 60 * 1000),
        );
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        let candidates: Vec<String> = tx
            .prepare(
                "SELECT b.asset FROM photo_asset_bytes b \
                 WHERE EXISTS (SELECT 1 FROM photos p WHERE p.asset = b.asset) \
                 AND NOT EXISTS (SELECT 1 FROM photos p WHERE p.asset = b.asset AND \
                     (p.deleted = 0 OR p.deleted_at IS NULL OR p.deleted_at > ?1)) \
                 AND NOT EXISTS (SELECT 1 FROM ops o JOIN outbox x ON x.txn = o.txn \
                     WHERE x.txn NOT IN (SELECT txn FROM sync_published) \
                     AND instr(CAST(o.draft AS TEXT), b.asset) > 0) \
                 AND NOT EXISTS (SELECT 1 FROM sync_assets s WHERE s.asset = b.asset \
                     AND s.uploaded = 0) \
                 AND NOT EXISTS (SELECT 1 FROM sync_batches sb WHERE sb.record IS NULL \
                     AND sb.drafts IS NOT NULL AND instr(CAST(sb.drafts AS TEXT), b.asset) > 0) \
                 LIMIT ?2",
            )?
            .query_map(params![cutoff, PURGE_BATCH as i64], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for asset in &candidates {
            tx.execute("DELETE FROM photo_asset_bytes WHERE asset = ?1", [asset])?;
            tx.execute("DELETE FROM photo_thumbnails WHERE asset = ?1", [asset])?;
        }
        tx.commit()?;
        Ok(candidates.len() as u32)
    }

    /// The recipe's current versions (uncovered heads), newest first.
    pub fn recipe_heads(&self, id: Uuid) -> Result<Vec<HeadInfo>, StoreError> {
        let conn = self.conn();
        if !recipe_exists(conn, id)? {
            return Err(not_found("recipe", id));
        }
        let state = Graph::load(conn, id)?.state();
        let mut out = Vec::new();
        for rev in &state.uncovered {
            let (text, w): (Vec<u8>, i64) = conn.query_row(
                "SELECT text, hlc_w FROM recipe_revisions WHERE id = ?1",
                [rev],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            out.push(HeadInfo {
                rev: parse_uuid(rev).ok_or_else(|| not_found("revision", rev))?,
                text: String::from_utf8(text).map_err(|_| StoreError::Database {
                    message: "a stored revision is not valid UTF-8".into(),
                })?,
                written_ms: u64::try_from(w).unwrap_or(0),
            });
        }
        Ok(out)
    }

    /// Resolve a conflict by keeping `keep` (one of `reviewed`, the versions
    /// the owner compared). With `copy`, that version also becomes its own new
    /// recipe (text only; photos stay with the original). Refused as stale if
    /// the current versions are no longer exactly `reviewed`.
    pub fn keep_recipe_version(
        &self,
        id: Uuid,
        keep: Uuid,
        copy: Option<Uuid>,
        reviewed: &[Uuid],
    ) -> Result<KeepOutcome, StoreError> {
        let reviewed_set: BTreeSet<String> = reviewed.iter().map(|r| uuid_text(*r)).collect();
        if reviewed_set.len() < 2 || reviewed_set.len() != reviewed.len() {
            return Err(invalid(
                "a resolution needs the two or more versions that were compared",
            ));
        }
        let keep_s = uuid_text(keep);
        if !reviewed_set.contains(&keep_s)
            || copy.is_some_and(|c| c == keep || !reviewed.contains(&c))
        {
            return Err(invalid(
                "the kept version must be one of the compared versions",
            ));
        }
        let mut batch = Batch::begin(self)?;
        if !recipe_exists(&batch.tx, id)? {
            return Err(not_found("recipe", id));
        }
        let state = Graph::load(&batch.tx, id)?.state();
        let current: BTreeSet<String> = state.uncovered.iter().cloned().collect();
        if current != reviewed_set {
            return Ok(KeepOutcome::Stale);
        }
        let text = revision_text(&batch.tx, &keep_s)?.ok_or_else(|| not_found("revision", keep))?;
        let mut copy_id = None;
        if let Some(copy) = copy {
            let copy_text = revision_text(&batch.tx, &uuid_text(copy))?
                .ok_or_else(|| not_found("revision", copy))?;
            let slug: String = batch.tx.query_row(
                "SELECT slug FROM recipes WHERE id = ?1",
                [uuid_text(id)],
                |r| r.get(0),
            )?;
            let new_id = Uuid::now_v7();
            create_in(&mut batch, new_id, &slug, &copy_text)?;
            projection::reproject(&batch.tx, new_id)?;
            copy_id = Some(new_id);
        }
        let mut parents = reviewed.to_vec();
        parents.sort_unstable();
        let (rev, hlc) = batch.rev(id, &parents, &text)?;
        insert_rev(&batch, id, rev, hlc, &parents, &text)?;
        projection::reproject(&batch.tx, id)?;
        batch.commit()?;
        Ok(KeepOutcome::Resolved { rev, copy: copy_id })
    }

    /// Replace a live photo's image only if it still shows `expected_asset`
    /// (for example, removing its location). `None` when it changed or was
    /// removed; nothing is written then.
    pub fn replace_photo_if(
        &self,
        photo: Uuid,
        expected_asset: Uuid,
        bytes: &[u8],
    ) -> Result<Option<Uuid>, StoreError> {
        check_photo_size(bytes)?;
        let mut batch = Batch::begin(self)?;
        let current: Option<(String, i64)> = batch
            .tx
            .query_row(
                "SELECT asset, deleted FROM photos WHERE id = ?1",
                [uuid_text(photo)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match current {
            Some((asset, 0)) if asset == uuid_text(expected_asset) => {}
            Some(_) => return Ok(None),
            None => return Err(not_found("photo", photo)),
        }
        let (asset, reference) = insert_asset(&mut batch, bytes)?;
        write_put(
            &mut batch,
            EntityKind::Photo,
            photo,
            vec![asset_write(asset, reference)],
            Vec::new(),
            false,
        )?;
        batch.commit()?;
        Ok(Some(asset))
    }
}
