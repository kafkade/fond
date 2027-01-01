//! Joining a library into a clean vault (#188, ADR-025 §5.4, §6, §9).
//!
//! A joining device takes the zone's records into the inbox, verifies the
//! genesis stream's chain from its first batch up to the seed commitment in
//! the `ready` header, downloads the images its live photos need into
//! sealed-only staging, and then applies the verified batches, in order, in
//! one transaction that also commits the enrollment state. Only a vault with
//! no authored rows is joined this way; applying into a populated vault,
//! other streams, and conflicts are #195.
//!
//! The replay is the genesis stream's verified prefix: every batch up to the
//! seed, then later genesis batches while they depend on no other stream (an
//! empty frontier). Every op is validated against ADR-025 §6.2–§6.3 before it
//! touches a row; an unknown entity or a newer schema is unsupported (R-17),
//! anything else invalid pauses sync.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use fond_sync::RootKey;
use fond_sync::batch::{self, BatchBody, ReceiveOutcome, Record, ZERO_LINK};
use fond_sync::enrollment::{AssetsTaken, JoinOutcome, JoinWork, TakeOutcome};
use fond_sync::envelope::{self, AssetRef, Expect, Kind, OpenError};
use fond_sync::header::Seed;
use rusqlite::types::Value as SqlValue;
use rusqlite::{OptionalExtension, Transaction, params, params_from_iter};
use serde_json::Value;
use uuid::Uuid;

use super::entity::{FieldValue, validate};
use super::hlc::{self, Hlc};
use super::ids::{parse_uuid, uuid_text};
use super::jcs::Json;
use super::schema::{ENTITY_SCHEMA, EntityKind, FieldType, Scope};
use super::{Vault, projection, time_text};
use crate::StoreError;

/// A staged asset row: `(asset, cek, hash, len, required, state)`.
type RemoteAsset = (String, Vec<u8>, Vec<u8>, i64, bool, String);

/// Most asset records asked for at once.
const ASSET_BATCH: usize = 32;

/// Why a replay can't proceed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    Waiting,
    Diverged,
    Unsupported,
}

impl Stop {
    fn work(self) -> JoinWork {
        match self {
            Stop::Waiting => JoinWork::Waiting,
            Stop::Diverged => JoinWork::Diverged,
            Stop::Unsupported => JoinWork::Unsupported,
        }
    }

    fn outcome(self) -> JoinOutcome {
        match self {
            Stop::Waiting => JoinOutcome::Waiting,
            Stop::Diverged => JoinOutcome::Diverged,
            Stop::Unsupported => JoinOutcome::Unsupported,
        }
    }
}

/// The genesis stream's verified prefix (see the module docs).
fn verified_prefix(
    tx: &Transaction<'_>,
    genesis: Uuid,
    seed: &Seed,
) -> Result<Result<Vec<BatchBody>, Stop>, StoreError> {
    if seed.stream != genesis || (seed.seq == 0 && seed.link != ZERO_LINK) {
        return Ok(Err(Stop::Diverged));
    }
    let rows: Vec<(i64, Vec<u8>)> = tx
        .prepare("SELECT seq, body FROM sync_inbox WHERE stream = ?1 ORDER BY seq")?
        .query_map([uuid_text(genesis)], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    let mut prev = ZERO_LINK;
    for (seq, bytes) in rows {
        let seq = seq as u64;
        if seq != out.len() as u64 + 1 {
            break;
        }
        let Some(body) = fond_sync::json::parse(&bytes)
            .as_ref()
            .and_then(BatchBody::parse)
        else {
            return Ok(Err(Stop::Diverged));
        };
        if body.stream != genesis || body.seq != seq || body.prev != prev {
            return Ok(Err(Stop::Diverged));
        }
        if !body.frontier.is_empty() {
            if seq <= seed.seq {
                // A seed depends on nothing else.
                return Ok(Err(Stop::Diverged));
            }
            // Later batches that depend on other streams are #195's.
            break;
        }
        let link = batch::chain_link(genesis, seq, &prev, &bytes);
        if seq == seed.seq && link != seed.link {
            return Ok(Err(Stop::Diverged));
        }
        out.push(body);
        prev = link;
    }
    if (out.len() as u64) < seed.seq {
        return Ok(Err(Stop::Waiting));
    }
    Ok(Ok(out))
}

/// A parsed, validated op.
struct Op {
    id: Uuid,
    kind: EntityKind,
    eid: Uuid,
    hlc: Hlc,
    owner: Option<String>,
    body: OpBody,
    raw: Value,
}

enum OpBody {
    Put {
        set: Vec<(String, Value)>,
        unset: Vec<String>,
    },
    Rev {
        parents: Vec<Uuid>,
        text: String,
    },
    Del {
        covers: Vec<Uuid>,
    },
}

fn sorted_unique_ids(v: &Value) -> Option<Vec<Uuid>> {
    let items = v.as_array()?;
    let texts: Vec<&str> = items.iter().map(Value::as_str).collect::<Option<_>>()?;
    if texts.windows(2).any(|w| w[0] >= w[1]) {
        return None;
    }
    texts
        .iter()
        .map(|t| fond_sync::json::uuid(&Value::String((*t).to_string())))
        .collect()
}

fn asset_ref(v: &Value) -> Option<AssetRef> {
    if !fond_sync::json::has_exactly(v, &["cek", "hash", "id", "len"], &[]) {
        return None;
    }
    Some(AssetRef {
        id: fond_sync::json::uuid(&v["id"])?,
        hash: fond_sync::unhex(v["hash"].as_str()?)?.try_into().ok()?,
        len: v["len"].as_u64().filter(|n| *n > 0)?,
        cek: zeroize::Zeroizing::new(fond_sync::unhex(v["cek"].as_str()?)?.try_into().ok()?),
    })
}

/// Check one field value; the column value to write.
fn field_sql(kind: EntityKind, name: &str, value: &Value) -> Result<SqlValue, Stop> {
    let spec = kind.field(name).ok_or(Stop::Diverged)?;
    if spec.ty == FieldType::Asset {
        let r = asset_ref(value).ok_or(Stop::Diverged)?;
        return Ok(SqlValue::Text(uuid_text(r.id)));
    }
    let fv = match value {
        Value::String(s) => FieldValue::Text(s.clone()),
        Value::Bool(b) => FieldValue::Bool(*b),
        Value::Number(n) => FieldValue::Int(n.as_i64().ok_or(Stop::Diverged)?),
        _ => return Err(Stop::Diverged),
    };
    if kind == EntityKind::Recipe
        && name == "slug"
        && matches!(&fv, FieldValue::Text(s) if s.is_empty())
    {
        return Err(Stop::Diverged);
    }
    validate(spec, &fv)
        .map(|w| w.sql)
        .map_err(|_| Stop::Diverged)
}

fn parse_op(raw: &Value) -> Result<Op, Stop> {
    let kind = match raw["entity"].as_str() {
        Some(e) => EntityKind::ALL
            .into_iter()
            .find(|k| k.as_str() == e)
            .ok_or(Stop::Unsupported)?,
        None => return Err(Stop::Diverged),
    };
    match raw["schema"].as_u64() {
        Some(s) if s == ENTITY_SCHEMA => {}
        Some(s) if s > ENTITY_SCHEMA => return Err(Stop::Unsupported),
        _ => return Err(Stop::Diverged),
    }
    let op = raw["op"].as_str().ok_or(Stop::Diverged)?;
    let common = ["entity", "eid", "hlc", "id", "op", "schema", "scope"];
    let (required, optional): (Vec<&str>, Vec<&str>) = match op {
        "put" => ([&common[..], &["set"]].concat(), vec!["owner", "unset"]),
        "rev" => ([&common[..], &["parents", "text"]].concat(), vec!["owner"]),
        "del" => ([&common[..], &["covers"]].concat(), vec!["owner"]),
        _ => return Err(Stop::Unsupported),
    };
    if !fond_sync::json::has_exactly(raw, &required, &optional) {
        return Err(Stop::Diverged);
    }
    if raw["scope"].as_str() != Some(kind.scope().as_str()) {
        return Err(Stop::Diverged);
    }
    let owner = match (kind.scope(), raw.get("owner")) {
        (Scope::Personal, Some(o)) => {
            Some(uuid_text(fond_sync::json::uuid(o).ok_or(Stop::Diverged)?))
        }
        (Scope::Household, None) => None,
        _ => return Err(Stop::Diverged),
    };
    let hlc = &raw["hlc"];
    let hlc = Hlc {
        w: hlc["w"].as_u64().ok_or(Stop::Diverged)?,
        c: u16::try_from(hlc["c"].as_u64().ok_or(Stop::Diverged)?).map_err(|_| Stop::Diverged)?,
    };
    let body = match op {
        "put" => {
            let set_obj = raw["set"].as_object().ok_or(Stop::Diverged)?;
            let mut set = Vec::new();
            for (name, value) in set_obj {
                field_sql(kind, name, value)?;
                set.push((name.clone(), value.clone()));
            }
            let unset: Vec<String> = match raw.get("unset") {
                None => Vec::new(),
                Some(u) => {
                    let names: Vec<String> = u
                        .as_array()
                        .ok_or(Stop::Diverged)?
                        .iter()
                        .map(|n| n.as_str().map(str::to_string))
                        .collect::<Option<_>>()
                        .ok_or(Stop::Diverged)?;
                    let sorted_unique = names.windows(2).all(|w| w[0] < w[1]);
                    let optional = names
                        .iter()
                        .all(|n| kind.field(n).is_some_and(|f| !f.required));
                    if !sorted_unique || !optional || names.iter().any(|n| set_obj.contains_key(n))
                    {
                        return Err(Stop::Diverged);
                    }
                    names
                }
            };
            if set.is_empty() && unset.is_empty() {
                return Err(Stop::Diverged);
            }
            OpBody::Put { set, unset }
        }
        "rev" if kind == EntityKind::Recipe => OpBody::Rev {
            parents: sorted_unique_ids(&raw["parents"]).ok_or(Stop::Diverged)?,
            text: raw["text"].as_str().ok_or(Stop::Diverged)?.to_string(),
        },
        "del" if kind == EntityKind::Recipe => OpBody::Del {
            covers: sorted_unique_ids(&raw["covers"]).ok_or(Stop::Diverged)?,
        },
        _ => return Err(Stop::Diverged),
    };
    Ok(Op {
        id: fond_sync::json::uuid(&raw["id"]).ok_or(Stop::Diverged)?,
        kind,
        eid: fond_sync::json::uuid(&raw["eid"]).ok_or(Stop::Diverged)?,
        hlc,
        owner,
        body,
        raw: raw.clone(),
    })
}

/// The assets a replay references: every reference, and those its live
/// photos end on (required).
fn asset_refs(batches: &[BatchBody]) -> (BTreeMap<Uuid, AssetRef>, BTreeSet<Uuid>) {
    let mut refs = BTreeMap::new();
    let mut photos: HashMap<String, (Option<Uuid>, bool)> = HashMap::new();
    for op in batches.iter().flat_map(|b| &b.ops) {
        if op["entity"] != "photo" || op["op"] != "put" {
            continue;
        }
        let entry = photos
            .entry(op["eid"].as_str().unwrap_or_default().to_string())
            .or_insert((None, false));
        if let Some(r) = op.pointer("/set/asset").and_then(asset_ref) {
            entry.0 = Some(r.id);
            refs.entry(r.id).or_insert(r);
        }
        if let Some(d) = op.pointer("/set/deleted").and_then(Value::as_bool) {
            entry.1 = d;
        }
    }
    let required = photos
        .values()
        .filter(|(_, deleted)| !deleted)
        .filter_map(|(asset, _)| *asset)
        .collect();
    (refs, required)
}

impl Vault {
    /// The persisted change-feed token.
    pub fn sync_zone_token(&self) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self
            .conn()
            .query_row("SELECT token FROM sync_zone WHERE id = 1", [], |r| r.get(0))
            .optional()?)
    }

    pub fn sync_clear_zone_token(&self) -> Result<(), StoreError> {
        self.conn().execute("DELETE FROM sync_zone", [])?;
        Ok(())
    }

    /// Take a page of the change feed into the inbox and save `token`, in one
    /// transaction. Anything from a newer fond is unsupported; an invalid or
    /// forked record of `watch` (or one that can't be attributed after
    /// authentication) means the join can't trust that stream.
    pub fn sync_take_changes(
        &self,
        key: &RootKey,
        own: Option<Uuid>,
        watch: Uuid,
        records: &[Record],
        token: &[u8],
    ) -> Result<TakeOutcome, StoreError> {
        self.durably(|conn| {
            let tx = conn.unchecked_transaction()?;
            let outcomes = self.receive_in(&tx, key, own, records)?;
            let mut result = TakeOutcome::Continue;
            for (outcome, stream) in outcomes {
                match outcome {
                    ReceiveOutcome::Unsupported => result = TakeOutcome::Unsupported,
                    ReceiveOutcome::Invalid(_) | ReceiveOutcome::Fork
                        if stream.is_none_or(|s| s == watch)
                            && result != TakeOutcome::Unsupported =>
                    {
                        result = TakeOutcome::Diverged;
                    }
                    _ => {}
                }
            }
            // The token moves past a page only when nothing in it stops the
            // join, so a stopping record is delivered (and stops) again.
            if result == TakeOutcome::Continue {
                tx.execute(
                    "INSERT INTO sync_zone (id, token) VALUES (1, ?1) \
                     ON CONFLICT(id) DO UPDATE SET token = excluded.token",
                    [token],
                )?;
            }
            tx.commit()?;
            Ok(result)
        })
    }

    /// What the join of `genesis` up to `seed` needs next: wait for missing
    /// batches, fetch images, or apply.
    pub fn sync_join_next(
        &self,
        key: &RootKey,
        genesis: Uuid,
        seed: &Seed,
    ) -> Result<JoinWork, StoreError> {
        self.durably(|conn| {
            let tx = conn.unchecked_transaction()?;
            if newer_records_kept(&tx)? {
                return Ok(JoinWork::Unsupported);
            }
            let batches = match verified_prefix(&tx, genesis, seed)? {
                Ok(b) => b,
                Err(stop) => return Ok(stop.work()),
            };
            for op in batches.iter().flat_map(|b| &b.ops) {
                if let Err(stop) = parse_op(op) {
                    return Ok(stop.work());
                }
            }
            let (refs, required) = asset_refs(&batches);
            let keys = key.derived();
            for (id, r) in &refs {
                tx.execute(
                    "INSERT OR IGNORE INTO sync_remote_assets (asset, name, cek, hash, len) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        uuid_text(*id),
                        batch::asset_name(&keys, *id),
                        r.cek.to_vec(),
                        r.hash.to_vec(),
                        r.len as i64
                    ],
                )?;
                tx.execute(
                    "UPDATE sync_remote_assets SET required = ?2 WHERE asset = ?1",
                    params![uuid_text(*id), required.contains(id)],
                )?;
            }
            // Required images not yet here, then any never tried.
            let mut names = Vec::new();
            for id in refs.keys() {
                let (name, state, req): (String, String, bool) = tx.query_row(
                    "SELECT name, state, required FROM sync_remote_assets WHERE asset = ?1",
                    [uuid_text(*id)],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?;
                let wanted = match state.as_str() {
                    "pending" => true,
                    "absent" => req,
                    _ => false,
                };
                if wanted && names.len() < ASSET_BATCH {
                    names.push(name);
                }
            }
            tx.commit()?;
            Ok(if names.is_empty() {
                JoinWork::Ready
            } else {
                JoinWork::Assets(names)
            })
        })
    }

    /// Stage downloaded asset records (sealed), each checked against its
    /// reference in ADR-025 §5.2 order. `true` when every required one asked
    /// for is staged.
    pub fn sync_take_assets(
        &self,
        key: &RootKey,
        names: &[String],
        records: &[Option<Vec<u8>>],
    ) -> Result<AssetsTaken, StoreError> {
        let keys = key.derived();
        self.durably(|conn| {
            let tx = conn.unchecked_transaction()?;
            let mut complete = true;
            let mut newer = false;
            for (i, name) in names.iter().enumerate() {
                let row: Option<RemoteAsset> = tx
                    .query_row(
                        "SELECT asset, cek, hash, len, required, state FROM sync_remote_assets \
                         WHERE name = ?1",
                        [name],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((asset, cek, hash, len, required, state)) = row else {
                    continue;
                };
                if state == "staged" || state == "applied" {
                    continue;
                }
                let reference = AssetRef {
                    id: parse_uuid(&asset).ok_or_else(|| damaged("asset id"))?,
                    hash: hash.try_into().map_err(|_| damaged("asset hash"))?,
                    len: len as u64,
                    cek: zeroize::Zeroizing::new(cek.try_into().map_err(|_| damaged("asset key"))?),
                };
                let mut opened = None;
                if let Some(bytes) = records.get(i).and_then(Option::as_ref) {
                    match envelope::open(
                        Kind::Asset,
                        name,
                        bytes,
                        &Expect {
                            library_id: key.library_id,
                            generation: key.generation,
                            keys: &keys,
                            asset: Some(&reference),
                        },
                    ) {
                        Ok(_) => opened = Some(bytes),
                        Err(OpenError::Unsupported) => {
                            newer = true;
                            tx.execute(
                                "INSERT OR IGNORE INTO sync_evidence \
                                 (hash, record_type, name, record, reason, seen_ms) \
                                 VALUES (?1, 'A', ?2, ?3, 'unsupported', ?4)",
                                params![
                                    blake3::hash(bytes).as_bytes().to_vec(),
                                    name,
                                    bytes,
                                    self.now_ms() as i64
                                ],
                            )?;
                        }
                        Err(_) => {}
                    }
                }
                match opened {
                    Some(bytes) => {
                        tx.execute(
                            "UPDATE sync_remote_assets SET state = 'staged', record = ?2 \
                             WHERE asset = ?1",
                            params![asset, bytes],
                        )?;
                    }
                    None => {
                        tx.execute(
                            "UPDATE sync_remote_assets SET state = 'absent' WHERE asset = ?1",
                            [&asset],
                        )?;
                        complete &= !required;
                    }
                }
            }
            tx.commit()?;
            Ok(if newer {
                AssetsTaken::Unsupported
            } else if complete {
                AssetsTaken::Complete
            } else {
                AssetsTaken::Incomplete
            })
        })
    }

    /// Apply the verified genesis prefix into this clean vault and write
    /// `enrollment`, in one durable transaction. A vault with authored rows
    /// is never joined (`Populated`, nothing written).
    pub fn sync_finish_join(
        &self,
        key: &RootKey,
        enrollment: &str,
        stream: Uuid,
        genesis: Uuid,
        seed: &Seed,
    ) -> Result<JoinOutcome, StoreError> {
        if self.is_populated()? {
            return Ok(JoinOutcome::Populated);
        }
        let keys = key.derived();
        self.durably(|conn| {
            let tx = conn.unchecked_transaction()?;
            if newer_records_kept(&tx)? {
                return Ok(JoinOutcome::Unsupported);
            }
            let batches = match verified_prefix(&tx, genesis, seed)? {
                Ok(b) => b,
                Err(stop) => return Ok(stop.outcome()),
            };
            let (refs, required) = asset_refs(&batches);
            for id in &required {
                let state: Option<String> = tx
                    .query_row(
                        "SELECT state FROM sync_remote_assets WHERE asset = ?1",
                        [uuid_text(*id)],
                        |r| r.get(0),
                    )
                    .optional()?;
                if state.as_deref() != Some("staged") {
                    return Ok(JoinOutcome::Waiting);
                }
            }
            let mut replay = Replay {
                tx: &tx,
                key,
                keys: &keys,
                refs: &refs,
                now: self.now_ms(),
                hlc: hlc::load(&tx)?,
                revs: HashMap::new(),
                recipes: BTreeSet::new(),
                users: Vec::new(),
            };
            for b in &batches {
                for (idx, raw) in b.ops.iter().enumerate() {
                    let op = match parse_op(raw) {
                        Ok(op) => op,
                        Err(stop) => return Ok(stop.outcome()),
                    };
                    if let Err(stop) = replay.apply(&op, idx)? {
                        return Ok(stop.outcome());
                    }
                }
            }
            hlc::store(&tx, replay.hlc)?;
            // The library's user becomes this vault's owner.
            let mut users = replay.users.clone();
            users.sort();
            let owner = users
                .iter()
                .find(|u| user_live(&tx, u).unwrap_or(false))
                .or(users.first());
            if let Some(owner) = owner {
                tx.execute(
                    "INSERT INTO vault_meta (key, value) VALUES ('owner_user', ?1)",
                    [owner],
                )?;
            }
            if let Some(last) = batches.last() {
                tx.execute(
                    "INSERT INTO sync_streams (stream, applied_seq) VALUES (?1, ?2) \
                     ON CONFLICT(stream) DO UPDATE SET applied_seq = excluded.applied_seq",
                    params![uuid_text(genesis), last.seq as i64],
                )?;
            }
            tx.execute(
                "INSERT INTO sync_writer (stream, next_seq, link, seed_seq, seed_link, folded_through) \
                 VALUES (?1, 1, ?2, 0, ?2, 0)",
                params![uuid_text(stream), ZERO_LINK.to_vec()],
            )?;
            for recipe in &replay.recipes {
                projection::project_recipe(&tx, *recipe)?;
            }
            projection::refresh_display_slugs(&tx)?;
            tx.execute(
                "INSERT INTO vault_meta (key, value) VALUES ('sync_enrollment', ?1) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [enrollment],
            )?;
            // Every recipe was just projected by this build (#265).
            projection::mark_current_in(&tx)?;
            tx.commit()?;
            Ok(JoinOutcome::Joined)
        })
    }
}

fn damaged(what: &str) -> StoreError {
    StoreError::Database {
        message: format!("the sync state is damaged ({what})"),
    }
}

/// A record from a newer fond is kept: nothing is applied until fond is
/// updated (R-17).
fn newer_records_kept(tx: &Transaction<'_>) -> Result<bool, StoreError> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM sync_evidence WHERE reason = 'unsupported')",
        [],
        |r| r.get(0),
    )?)
}

fn user_live(tx: &Transaction<'_>, id: &str) -> Result<bool, StoreError> {
    Ok(
        tx.query_row("SELECT deleted = 0 FROM users WHERE id = ?1", [id], |r| {
            r.get(0)
        })?,
    )
}

struct Replay<'a> {
    tx: &'a Transaction<'a>,
    key: &'a RootKey,
    keys: &'a fond_sync::DerivedKeys,
    refs: &'a BTreeMap<Uuid, AssetRef>,
    now: u64,
    hlc: Hlc,
    /// Revisions applied so far, per recipe.
    revs: HashMap<Uuid, BTreeSet<Uuid>>,
    recipes: BTreeSet<Uuid>,
    users: Vec<String>,
}

impl Replay<'_> {
    fn apply(&mut self, op: &Op, idx: usize) -> Result<Result<(), Stop>, StoreError> {
        let tx = self.tx;
        // Dates follow the write, as on the device that made it.
        let now = time_text(op.hlc.w);
        let exists_op: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM ops WHERE id = ?1)",
            [uuid_text(op.id)],
            |r| r.get(0),
        )?;
        if exists_op {
            return Ok(Err(Stop::Diverged));
        }
        let eid = uuid_text(op.eid);
        match &op.body {
            OpBody::Put { set, unset } => {
                let table = op.kind.table();
                let exists: bool = tx.query_row(
                    &format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE id = ?1)"),
                    [&eid],
                    |r| r.get(0),
                )?;
                let mut cols: Vec<String> = Vec::new();
                let mut vals: Vec<SqlValue> = Vec::new();
                for (name, value) in set {
                    let sql = match field_sql(op.kind, name, value) {
                        Ok(v) => v,
                        Err(stop) => return Ok(Err(stop)),
                    };
                    if op
                        .kind
                        .field(name)
                        .is_some_and(|f| f.ty == FieldType::Asset)
                        && let Err(stop) = self.asset(value)?
                    {
                        return Ok(Err(stop));
                    }
                    cols.push(format!("\"{name}\""));
                    vals.push(sql);
                }
                let deleted = set
                    .iter()
                    .find(|(n, _)| n == "deleted")
                    .and_then(|(_, v)| v.as_bool());
                if op.kind == EntityKind::Photo
                    && let Some(d) = deleted
                {
                    cols.push("\"deleted_at\"".into());
                    vals.push(if d {
                        SqlValue::Text(time_text(op.hlc.w))
                    } else {
                        SqlValue::Null
                    });
                }
                if exists && op.owner.is_some() {
                    // A personal row stays its owner's.
                    let stored: Option<String> = tx.query_row(
                        &format!("SELECT owner FROM {table} WHERE id = ?1"),
                        [&eid],
                        |r| r.get(0),
                    )?;
                    if stored != op.owner {
                        return Ok(Err(Stop::Diverged));
                    }
                }
                if exists {
                    let mut sets: Vec<String> = cols
                        .iter()
                        .enumerate()
                        .map(|(i, c)| format!("{c} = ?{}", i + 1))
                        .collect();
                    for name in unset {
                        sets.push(format!("\"{name}\" = NULL"));
                    }
                    vals.push(SqlValue::Text(now));
                    sets.push(format!("\"updated_at\" = ?{}", vals.len()));
                    vals.push(SqlValue::Text(eid.clone()));
                    tx.execute(
                        &format!(
                            "UPDATE {table} SET {} WHERE id = ?{}",
                            sets.join(", "),
                            vals.len()
                        ),
                        params_from_iter(vals),
                    )?;
                } else {
                    // The creating put: every required field, live.
                    let complete = op
                        .kind
                        .fields()
                        .iter()
                        .filter(|f| f.required)
                        .all(|f| set.iter().any(|(n, _)| n == f.name));
                    if !complete || deleted == Some(true) || !unset.is_empty() {
                        return Ok(Err(Stop::Diverged));
                    }
                    cols.push("\"id\"".into());
                    vals.push(SqlValue::Text(eid.clone()));
                    if let Some(owner) = &op.owner {
                        cols.push("\"owner\"".into());
                        vals.push(SqlValue::Text(owner.clone()));
                    }
                    cols.push("\"created_at\"".into());
                    vals.push(SqlValue::Text(now.clone()));
                    cols.push("\"updated_at\"".into());
                    vals.push(SqlValue::Text(now));
                    let marks: Vec<String> = (1..=vals.len()).map(|i| format!("?{i}")).collect();
                    tx.execute(
                        &format!(
                            "INSERT INTO {table} ({}) VALUES ({})",
                            cols.join(", "),
                            marks.join(", ")
                        ),
                        params_from_iter(vals),
                    )?;
                    if op.kind == EntityKind::User {
                        self.users.push(eid.clone());
                    }
                }
                if op.kind == EntityKind::Recipe {
                    self.recipes.insert(op.eid);
                }
            }
            OpBody::Rev { parents, text } => {
                let known = self.revs.entry(op.eid).or_default();
                if !self.recipes.contains(&op.eid) || !parents.iter().all(|p| known.contains(p)) {
                    return Ok(Err(Stop::Diverged));
                }
                tx.execute(
                    "INSERT INTO recipe_revisions (id, recipe, text, hlc_w, hlc_c, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        uuid_text(op.id),
                        &eid,
                        text.as_bytes(),
                        op.hlc.w as i64,
                        i64::from(op.hlc.c),
                        now
                    ],
                )?;
                for p in parents {
                    tx.execute(
                        "INSERT INTO recipe_revision_parents (rev, parent) VALUES (?1, ?2)",
                        params![uuid_text(op.id), uuid_text(*p)],
                    )?;
                }
                known.insert(op.id);
            }
            OpBody::Del { covers } => {
                let known = self.revs.entry(op.eid).or_default();
                if !self.recipes.contains(&op.eid) || !covers.iter().all(|c| known.contains(c)) {
                    return Ok(Err(Stop::Diverged));
                }
                tx.execute(
                    "INSERT INTO recipe_deletes (id, recipe, hlc_w, hlc_c) VALUES (?1, ?2, ?3, ?4)",
                    params![uuid_text(op.id), &eid, op.hlc.w as i64, i64::from(op.hlc.c)],
                )?;
                for c in covers {
                    tx.execute(
                        "INSERT INTO recipe_delete_covers (del, rev) VALUES (?1, ?2)",
                        params![uuid_text(op.id), uuid_text(*c)],
                    )?;
                }
            }
        }
        // The op log keeps the op, its asset reference in local form.
        let mut draft = op.raw.clone();
        if let Some(a) = draft.pointer_mut("/set/asset") {
            *a = serde_json::json!({"id": a["id"], "len": a["len"]});
        }
        let draft = Json::from_value(&draft)
            .ok_or_else(|| damaged("op"))?
            .to_canonical();
        let kind = match op.body {
            OpBody::Put { .. } => "put",
            OpBody::Rev { .. } => "rev",
            OpBody::Del { .. } => "del",
        };
        tx.execute(
            "INSERT INTO ops (id, txn, idx, entity, eid, op, hlc_w, hlc_c, draft) \
             VALUES (?1, NULL, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                uuid_text(op.id),
                idx as i64,
                op.kind.as_str(),
                &eid,
                kind,
                op.hlc.w as i64,
                i64::from(op.hlc.c),
                draft
            ],
        )?;
        self.hlc = hlc::receive(self.hlc, self.now, op.hlc);
        Ok(Ok(()))
    }

    /// Bring a referenced image into the vault: opened in memory from its
    /// staged sealed record, or recorded without bytes if iCloud didn't have
    /// it (only for images no live photo needs).
    fn asset(&mut self, value: &Value) -> Result<Result<(), Stop>, StoreError> {
        let tx = self.tx;
        let Some(r) = asset_ref(value) else {
            return Ok(Err(Stop::Diverged));
        };
        let id = uuid_text(r.id);
        let known: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM photo_assets WHERE id = ?1)",
            [&id],
            |row| row.get(0),
        )?;
        if known {
            return Ok(Ok(()));
        }
        let staged: Option<(String, Option<Vec<u8>>)> = tx
            .query_row(
                "SELECT state, record FROM sync_remote_assets WHERE asset = ?1",
                [&id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let reference = self.refs.get(&r.id).unwrap_or(&r);
        let plain = match staged {
            Some((state, Some(record))) if state == "staged" => {
                let name = batch::asset_name(self.keys, r.id);
                let opened = envelope::open(
                    Kind::Asset,
                    &name,
                    &record,
                    &Expect {
                        library_id: self.key.library_id,
                        generation: self.key.generation,
                        keys: self.keys,
                        asset: Some(reference),
                    },
                );
                match opened {
                    Ok(o) => Some(zeroize::Zeroizing::new(o.body)),
                    Err(_) => return Ok(Err(Stop::Diverged)),
                }
            }
            _ => None,
        };
        let plain_hash = plain
            .as_ref()
            .map(|b| blake3::hash(b).to_hex().to_string())
            .unwrap_or_default();
        tx.execute(
            "INSERT INTO photo_assets (id, len, plain_hash, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![&id, r.len as i64, plain_hash, time_text(self.now)],
        )?;
        if let Some(bytes) = plain {
            tx.execute(
                "INSERT INTO photo_asset_bytes (asset, bytes) VALUES (?1, ?2)",
                params![&id, bytes.as_slice()],
            )?;
            // The ciphertext isn't needed once the image is in the vault.
            tx.execute(
                "UPDATE sync_remote_assets SET state = 'applied', record = NULL WHERE asset = ?1",
                [&id],
            )?;
        }
        Ok(Ok(()))
    }
}
