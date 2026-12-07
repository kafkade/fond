//! Op drafts, the op log, and the outbox (ADR-025 §6.2, §6.4).
//!
//! Every mutation opens one [`Batch`]: it runs in one SQLite transaction that
//! writes the op drafts, the outbox row, the HLC, the entity state, and the
//! projection, and commits all of it or nothing.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, Transaction, params};
use uuid::Uuid;

use super::hlc::{self, Hlc};
use super::ids::uuid_text;
use super::jcs::Json;
use super::schema::{ENTITY_SCHEMA, EntityKind, Scope};
use super::{Vault, invalid, time_text};
use crate::StoreError;

/// Largest batch body the sync protocol accepts (ADR-025 §5.1, §6.1). A
/// mutation whose batch would exceed it is refused before it commits.
pub const MAX_BATCH_BODY: usize = 512 * 1024;
/// Reserved for the batch's own fields (`frontier`, `prev`, `seq`, `stream`,
/// `v`, and the array punctuation) around the op drafts.
pub(crate) const BATCH_OVERHEAD_RESERVE: usize = 16 * 1024;
/// Reserved per asset reference for the `cek` and `hash` that sealing adds.
const ASSET_REF_RESERVE: usize = 192;
/// How long a write waits for the wall clock to pass a saturated HLC counter.
const HLC_WAIT_MS: u64 = 100;
/// Name of the user created with the vault's first mutation.
const DEFAULT_OWNER_NAME: &str = "Me";

/// One op as stored in the op log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpRecord {
    pub id: Uuid,
    pub entity: String,
    pub eid: Uuid,
    /// `put`, `rev`, or `del`.
    pub op: String,
    pub hlc: Hlc,
    /// The canonical op body, with local asset references `{"id","len"}`.
    pub draft: Vec<u8>,
}

/// One local transaction awaiting sealing (#187).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxEntry {
    pub txn: i64,
    pub created_ms: u64,
    /// The transaction's ops in the order they were made.
    pub ops: Vec<OpRecord>,
}

struct PendingOp {
    record: OpRecord,
}

/// One mutation in progress.
pub(crate) struct Batch<'v> {
    pub tx: Transaction<'v>,
    vault: &'v Vault,
    hlc: Hlc,
    ops: Vec<PendingOp>,
    assets: usize,
    now_ms: u64,
    owner: Uuid,
}

impl<'v> Batch<'v> {
    /// Start a mutation. The vault's first mutation also creates the owner
    /// user, in the same transaction.
    pub fn begin(vault: &'v Vault) -> Result<Self, StoreError> {
        Self::begin_with(vault, None)
    }

    /// [`Batch::begin`], adopting `owner` (with its name) as the vault's user
    /// when the vault has none yet (importing an open export keeps its IDs).
    pub(crate) fn begin_as(vault: &'v Vault, owner: Uuid, name: &str) -> Result<Self, StoreError> {
        Self::begin_with(vault, Some((owner, name)))
    }

    fn begin_with(vault: &'v Vault, adopt: Option<(Uuid, &str)>) -> Result<Self, StoreError> {
        let tx = vault.conn().unchecked_transaction()?;
        let hlc = hlc::load(&tx)?;
        let now_ms = vault.now_ms();
        let existing: Option<String> = tx
            .query_row(
                "SELECT value FROM vault_meta WHERE key = 'owner_user'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let owner = match (existing.as_deref().and_then(super::ids::parse_uuid), adopt) {
            (Some(owner), _) => owner,
            (None, Some((owner, _))) => owner,
            (None, None) => Uuid::now_v7(),
        };
        let mut batch = Self {
            tx,
            vault,
            hlc,
            ops: Vec::new(),
            assets: 0,
            now_ms,
            owner,
        };
        if existing.is_none() {
            batch.create_owner(adopt.map_or(DEFAULT_OWNER_NAME, |(_, name)| name))?;
        }
        Ok(batch)
    }

    fn create_owner(&mut self, name: &str) -> Result<(), StoreError> {
        let owner = self.owner;
        let now = self.now_text();
        self.put(
            EntityKind::User,
            owner,
            [
                ("name".to_string(), Json::str(name)),
                ("deleted".to_string(), Json::Bool(false)),
            ]
            .into(),
            Vec::new(),
        )?;
        self.tx.execute(
            "INSERT INTO users (id, name, deleted, created_at, updated_at) \
             VALUES (?1, ?2, 0, ?3, ?3)",
            params![uuid_text(owner), name, now],
        )?;
        self.tx.execute(
            "INSERT INTO vault_meta (key, value) VALUES ('owner_user', ?1)",
            [uuid_text(owner)],
        )?;
        Ok(())
    }

    pub fn owner(&self) -> Uuid {
        self.owner
    }

    /// Wall-clock time of this mutation as ADR-025 `time` text.
    pub fn now_text(&self) -> String {
        time_text(self.now_ms)
    }

    /// Count an asset reference that sealing will complete (size reserve).
    pub fn note_asset(&mut self) {
        self.assets += 1;
    }

    fn next_hlc(&mut self) -> Result<Hlc, StoreError> {
        let mut now = self.now_ms;
        // Bounded by elapsed time, not by the (possibly stalled) clock.
        let started = std::time::Instant::now();
        loop {
            if let Some(next) = hlc::tick(self.hlc, now) {
                self.hlc = next;
                return Ok(next);
            }
            if started.elapsed() >= std::time::Duration::from_millis(HLC_WAIT_MS) {
                return Err(StoreError::ClockBehind);
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
            now = self.vault.now_ms().max(now);
        }
    }

    fn push(
        &mut self,
        kind: EntityKind,
        eid: Uuid,
        op: &str,
        extra: BTreeMap<String, Json>,
    ) -> Result<Uuid, StoreError> {
        self.push_with(Uuid::now_v7(), kind, eid, op, extra)
    }

    fn push_with(
        &mut self,
        id: Uuid,
        kind: EntityKind,
        eid: Uuid,
        op: &str,
        extra: BTreeMap<String, Json>,
    ) -> Result<Uuid, StoreError> {
        let hlc = self.next_hlc()?;
        let mut body = extra;
        body.insert("entity".into(), Json::str(kind.as_str()));
        body.insert("eid".into(), Json::str(uuid_text(eid)));
        body.insert(
            "hlc".into(),
            Json::obj([("c", Json::Int(u64::from(hlc.c))), ("w", Json::Int(hlc.w))]),
        );
        body.insert("id".into(), Json::str(uuid_text(id)));
        body.insert("op".into(), Json::str(op));
        body.insert("schema".into(), Json::Int(ENTITY_SCHEMA));
        body.insert("scope".into(), Json::str(kind.scope().as_str()));
        if kind.scope() == Scope::Personal {
            body.insert("owner".into(), Json::str(uuid_text(self.owner)));
        }
        self.ops.push(PendingOp {
            record: OpRecord {
                id,
                entity: kind.as_str().to_string(),
                eid,
                op: op.to_string(),
                hlc,
                draft: Json::Obj(body).to_canonical(),
            },
        });
        Ok(id)
    }

    /// Record a `put`. `set` holds canonical field values; `unset` is sorted
    /// and disjoint from `set` (callers validate).
    pub fn put(
        &mut self,
        kind: EntityKind,
        eid: Uuid,
        set: BTreeMap<String, Json>,
        unset: Vec<String>,
    ) -> Result<Uuid, StoreError> {
        let mut extra = BTreeMap::new();
        extra.insert("set".into(), Json::Obj(set));
        if !unset.is_empty() {
            extra.insert(
                "unset".into(),
                Json::Arr(unset.into_iter().map(Json::Str).collect()),
            );
        }
        self.push(kind, eid, "put", extra)
    }

    /// Record a recipe revision. Returns the revision ID (the op ID).
    pub fn rev(
        &mut self,
        recipe: Uuid,
        parents: &[Uuid],
        text: &str,
    ) -> Result<(Uuid, Hlc), StoreError> {
        let mut extra = BTreeMap::new();
        extra.insert("parents".into(), sorted_ids(parents));
        extra.insert("text".into(), Json::str(text));
        let id = self.push(EntityKind::Recipe, recipe, "rev", extra)?;
        Ok((id, self.hlc))
    }

    /// Record a recipe revision under a given ID (importing an open export
    /// keeps its revision IDs in a new library lineage).
    pub(crate) fn rev_with_id(
        &mut self,
        id: Uuid,
        recipe: Uuid,
        parents: &[Uuid],
        text: &str,
    ) -> Result<Hlc, StoreError> {
        let mut extra = BTreeMap::new();
        extra.insert("parents".into(), sorted_ids(parents));
        extra.insert("text".into(), Json::str(text));
        self.push_with(id, EntityKind::Recipe, recipe, "rev", extra)?;
        Ok(self.hlc)
    }

    /// Record a recipe delete covering `covers`.
    pub fn del(&mut self, recipe: Uuid, covers: &[Uuid]) -> Result<(Uuid, Hlc), StoreError> {
        let mut extra = BTreeMap::new();
        extra.insert("covers".into(), sorted_ids(covers));
        let id = self.push(EntityKind::Recipe, recipe, "del", extra)?;
        Ok((id, self.hlc))
    }

    /// Size of the batch body this transaction will seal into, with reserves.
    fn sealed_size_bound(&self) -> usize {
        let drafts: usize = self.ops.iter().map(|o| o.record.draft.len() + 1).sum();
        drafts + self.assets * ASSET_REF_RESERVE + BATCH_OVERHEAD_RESERVE
    }

    /// Refuse an oversized batch, then write the outbox row, the op log, and
    /// the HLC, and commit everything.
    pub fn commit(self) -> Result<(), StoreError> {
        if self.ops.is_empty() {
            return Err(invalid("a mutation must write at least one op"));
        }
        if self.sealed_size_bound() > MAX_BATCH_BODY {
            return Err(StoreError::TooLarge {
                what: "this change".into(),
                limit: (MAX_BATCH_BODY - BATCH_OVERHEAD_RESERVE) as u64,
            });
        }
        let draft_len: usize = self.ops.iter().map(|o| o.record.draft.len()).sum();
        self.tx.execute(
            "INSERT INTO outbox (created_ms, op_count, draft_len) VALUES (?1, ?2, ?3)",
            params![self.now_ms as i64, self.ops.len() as i64, draft_len as i64],
        )?;
        let txn = self.tx.last_insert_rowid();
        super::sync::capture_frontier(&self.tx, txn)?;
        {
            let mut stmt = self.tx.prepare(
                "INSERT INTO ops (id, txn, idx, entity, eid, op, hlc_w, hlc_c, draft) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for (idx, op) in self.ops.iter().enumerate() {
                let r = &op.record;
                stmt.execute(params![
                    uuid_text(r.id),
                    txn,
                    idx as i64,
                    r.entity,
                    uuid_text(r.eid),
                    r.op,
                    r.hlc.w as i64,
                    i64::from(r.hlc.c),
                    r.draft,
                ])?;
            }
        }
        hlc::store(&self.tx, self.hlc)?;
        self.tx.commit()?;
        Ok(())
    }
}

fn sorted_ids(ids: &[Uuid]) -> Json {
    let mut text: Vec<String> = ids.iter().map(|id| uuid_text(*id)).collect();
    text.sort();
    text.dedup();
    Json::Arr(text.into_iter().map(Json::Str).collect())
}

impl Vault {
    /// Every local transaction in commit order, with its ops. #187 seals these;
    /// before sync is enabled they are the vault's full local history.
    pub fn outbox(&self) -> Result<Vec<OutboxEntry>, StoreError> {
        let conn = self.conn();
        let mut entries: Vec<OutboxEntry> = conn
            .prepare("SELECT txn, created_ms FROM outbox ORDER BY txn")?
            .query_map([], |r| {
                Ok(OutboxEntry {
                    txn: r.get(0)?,
                    created_ms: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                    ops: Vec::new(),
                })
            })?
            .collect::<Result<_, _>>()?;
        let mut stmt = conn.prepare(
            "SELECT id, entity, eid, op, hlc_w, hlc_c, draft FROM ops WHERE txn = ?1 ORDER BY idx",
        )?;
        for entry in &mut entries {
            entry.ops = stmt
                .query_map([entry.txn], |r| {
                    let id: String = r.get(0)?;
                    let eid: String = r.get(2)?;
                    Ok(OpRecord {
                        id: Uuid::parse_str(&id).unwrap_or_default(),
                        entity: r.get(1)?,
                        eid: Uuid::parse_str(&eid).unwrap_or_default(),
                        op: r.get(3)?,
                        hlc: Hlc {
                            w: u64::try_from(r.get::<_, i64>(4)?).unwrap_or(0),
                            c: u16::try_from(r.get::<_, i64>(5)?).unwrap_or(0),
                        },
                        draft: r.get(6)?,
                    })
                })?
                .collect::<Result<_, _>>()?;
        }
        Ok(entries)
    }
}
