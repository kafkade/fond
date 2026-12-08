//! The sync outbox and inbox (#187, ADR-025 §5–§6, §9).
//!
//! - **Seed.** A library's first device uploads its authored state, not its
//!   op history: [`Vault::sync_next_upload`] builds the seed once, in one
//!   transaction, from the entity tables and the revision graph, and folds
//!   every earlier local transaction into it.
//! - **Sealing.** Seed batches, then local transactions in commit order, are
//!   sealed one per transaction: assets first (fresh content key each), then
//!   the batch body with the frontier captured when the change committed, its
//!   chain link, and the envelope. Once sealed, a batch's bytes never change,
//!   so a retry uploads the same record.
//! - **Upload.** Work is handed out in dependency order: an asset's record
//!   before the batch that references it, every batch before the head that
//!   covers it. Results are recorded only for records this vault issued.
//! - **Inbox.** Records fetched from iCloud are opened under their actual
//!   names; authenticated batches and heads of other streams are kept for
//!   apply (#195), and anything newer, invalid, or conflicting is kept as
//!   evidence.
//!
//! Every table involved is device-local (`V002__sync_outbox_inbox.sql`).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use fond_sync::RootKey;
use fond_sync::batch::{
    self, BatchBody, HeadBody, ReceiveOutcome, Record, ReplaceOutcome, SaveOutcome, ZERO_LINK,
};
use fond_sync::enrollment::{Phase, Progress, Work};
use fond_sync::envelope::{self, Expect, Kind, OpenError, Stage};
use fond_sync::header::Seed;
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use uuid::Uuid;

use super::hlc::{self, Hlc};
use super::ids::{parse_uuid, uuid_text};
use super::jcs::Json;
use super::ops::{BATCH_OVERHEAD_RESERVE, MAX_BATCH_BODY};
use super::schema::{ENTITY_SCHEMA, EntityKind, FieldType, Scope};
use super::{Vault, invalid};
use crate::StoreError;

/// Most records in one save.
const SAVE_RECORDS: usize = 64;
/// About the most bytes in one save (always at least one record).
const SAVE_BYTES: usize = 24 * 1024 * 1024;
/// Per asset reference: the `cek` and `hash` sealing adds (as in `ops.rs`).
const ASSET_REF_RESERVE: usize = 192;
/// Most records kept as evidence.
const EVIDENCE_CAP: i64 = 256;
/// Longest a seed waits for the clock when its HLC counter is saturated.
const SEED_CLOCK_WAIT_MS: u64 = 5_000;

pub(crate) const SYNC_TABLES: [&str; 11] = [
    "sync_zone",
    "sync_remote_assets",
    "sync_writer",
    "sync_batches",
    "sync_assets",
    "sync_published",
    "sync_txn_frontier",
    "sync_streams",
    "sync_inbox",
    "sync_heads",
    "sync_evidence",
];

/// An asset sealed but not uploaded: `(id, cek, nonce, hash, len)`.
type PendingAsset = (String, Vec<u8>, Vec<u8>, Vec<u8>, i64);

fn damaged(what: &str) -> StoreError {
    StoreError::Database {
        message: format!("the sync state is damaged ({what})"),
    }
}

fn crypto(e: impl std::fmt::Display) -> StoreError {
    StoreError::Crypto {
        message: e.to_string(),
    }
}

fn blob32(v: Vec<u8>) -> Result<[u8; 32], StoreError> {
    v.try_into().map_err(|_| damaged("link"))
}

/// Remove every device-local sync row (a library forgotten or replaced).
pub(crate) fn clear_sync_tables(conn: &Connection) -> Result<(), StoreError> {
    for table in SYNC_TABLES {
        conn.execute(&format!("DELETE FROM {table}"), [])?;
    }
    Ok(())
}

/// The causal frontier of a committing local transaction (§6.1): every other
/// stream applied so far. Written in the mutation's own transaction.
pub(crate) fn capture_frontier(tx: &Transaction<'_>, txn: i64) -> Result<(), StoreError> {
    let entries: Vec<(String, i64)> = tx
        .prepare(
            "SELECT stream, applied_seq FROM sync_streams WHERE applied_seq > 0 ORDER BY stream",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    if entries.is_empty() {
        return Ok(());
    }
    let frontier = Json::Obj(
        entries
            .into_iter()
            .map(|(s, n)| (s, Json::Int(u64::try_from(n).unwrap_or(0))))
            .collect(),
    );
    tx.execute(
        "INSERT INTO sync_txn_frontier (txn, frontier) VALUES (?1, ?2)",
        params![txn, frontier.to_canonical()],
    )?;
    Ok(())
}

struct Writer {
    next_seq: u64,
    link: [u8; 32],
    seed_seq: u64,
    seed_link: [u8; 32],
    folded_through: i64,
    head_record: Option<Vec<u8>>,
    head_seq: u64,
    head_pending: Option<Vec<u8>>,
    head_pending_seq: Option<u64>,
}

fn load_writer(conn: &Connection, stream: Uuid) -> Result<Option<Writer>, StoreError> {
    let row = conn
        .query_row(
            "SELECT next_seq, link, seed_seq, seed_link, folded_through, head_record, head_seq, \
             head_pending, head_pending_seq FROM sync_writer WHERE stream = ?1",
            [uuid_text(stream)],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<Vec<u8>>>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, Option<Vec<u8>>>(7)?,
                    r.get::<_, Option<i64>>(8)?,
                ))
            },
        )
        .optional()?;
    let Some((next, link, seed_seq, seed_link, folded, head, head_seq, pending, pending_seq)) = row
    else {
        return Ok(None);
    };
    Ok(Some(Writer {
        next_seq: next as u64,
        link: blob32(link)?,
        seed_seq: seed_seq as u64,
        seed_link: blob32(seed_link)?,
        folded_through: folded,
        head_record: head,
        head_seq: head_seq as u64,
        head_pending: pending,
        head_pending_seq: pending_seq.map(|s| s as u64),
    }))
}

fn link_at(conn: &Connection, stream: Uuid, seq: u64) -> Result<Option<[u8; 32]>, StoreError> {
    conn.query_row(
        "SELECT link FROM sync_batches WHERE stream = ?1 AND seq = ?2 AND link IS NOT NULL",
        params![uuid_text(stream), seq as i64],
        |r| r.get::<_, Vec<u8>>(0),
    )
    .optional()?
    .map(blob32)
    .transpose()
}

impl Vault {
    /// Run `f` with power-loss durability for its commits: sync state that
    /// authorizes a CloudKit write must survive a crash (the vault otherwise
    /// runs `synchronous = NORMAL`).
    pub(crate) fn durably<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let conn = self.conn();
        conn.execute_batch("PRAGMA synchronous = FULL;")?;
        let out = f(conn);
        let restored = conn.execute_batch("PRAGMA synchronous = NORMAL;");
        let out = out?;
        restored?;
        Ok(out)
    }

    /// The next upload of `stream` for a session (see [`Work`]). Seeding
    /// builds the seed the first time; sealing runs before any work is handed
    /// out, and `mark` bounds an active session to the changes committed
    /// when it started.
    pub fn sync_next_upload(
        &self,
        key: &RootKey,
        stream: Uuid,
        phase: Phase,
        mark: &mut Option<i64>,
    ) -> Result<Work, StoreError> {
        if load_writer(self.conn(), stream)?.is_none() {
            match phase {
                Phase::Seeding => self.prepare_seed(stream)?,
                // Never restart a stream that should exist.
                Phase::Active => return Ok(Work::Diverged),
            }
        }
        // Check what is already sealed before sealing more on top of it.
        if !self.writer_consistent(stream)? {
            return Ok(Work::Diverged);
        }
        if mark.is_none() {
            let top: i64 =
                self.conn()
                    .query_row("SELECT coalesce(max(txn), 0) FROM outbox", [], |r| r.get(0))?;
            *mark = Some(top);
        }
        let through = match phase {
            Phase::Seeding => None,
            Phase::Active => *mark,
        };
        if !self.seal_pending(key, stream, through)? || !self.writer_consistent(stream)? {
            return Ok(Work::Diverged);
        }
        self.plan(key, stream, phase)
    }

    /// Seal every unsealed seed batch, then (when `through` is given) every
    /// local transaction after the seed up to `through`, in order, one
    /// transaction each. `false` if the writer's state is inconsistent.
    fn seal_pending(
        &self,
        key: &RootKey,
        stream: Uuid,
        through: Option<i64>,
    ) -> Result<bool, StoreError> {
        let sid = uuid_text(stream);
        loop {
            let sealed = self.durably(|conn| {
                let tx = conn.unchecked_transaction()?;
                let Some(w) = load_writer(&tx, stream)? else {
                    return Ok(None);
                };
                let seed: Option<(i64, Vec<u8>)> = tx
                    .query_row(
                        "SELECT seq, drafts FROM sync_batches WHERE stream = ?1 AND record IS NULL \
                         ORDER BY seq LIMIT 1",
                        [&sid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let (seq, drafts, frontier) = if let Some((seq, drafts)) = seed {
                    if seq as u64 != w.next_seq {
                        return Ok(Some(false));
                    }
                    let list: Vec<serde_json::Value> =
                        serde_json::from_slice(&drafts).map_err(|_| damaged("seed batch"))?;
                    (w.next_seq, list, BTreeMap::new())
                } else {
                    let Some(through) = through else {
                        return Ok(None);
                    };
                    let next: Option<i64> = tx
                        .query_row(
                            "SELECT txn FROM outbox WHERE txn > ?1 AND txn <= ?2 AND txn NOT IN \
                             (SELECT txn FROM sync_batches WHERE stream = ?3 AND txn IS NOT NULL) \
                             ORDER BY txn LIMIT 1",
                            params![w.folded_through, through, &sid],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let Some(txn) = next else {
                        return Ok(None);
                    };
                    let drafts: Vec<Vec<u8>> = tx
                        .prepare("SELECT draft FROM ops WHERE txn = ?1 ORDER BY idx")?
                        .query_map([txn], |r| r.get(0))?
                        .collect::<Result<_, _>>()?;
                    let list = drafts
                        .iter()
                        .map(|d| serde_json::from_slice(d).map_err(|_| damaged("op draft")))
                        .collect::<Result<Vec<serde_json::Value>, _>>()?;
                    let frontier = read_frontier(&tx, txn)?;
                    tx.execute(
                        "INSERT INTO sync_batches (stream, seq, txn) VALUES (?1, ?2, ?3)",
                        params![&sid, w.next_seq as i64, txn],
                    )?;
                    (w.next_seq, list, frontier)
                };
                let (body, link, record) =
                    seal_batch_in(&tx, key, stream, seq, &w.link, drafts, frontier)?;
                tx.execute(
                    "UPDATE sync_batches SET body = ?3, link = ?4, name = ?5, record = ?6 \
                     WHERE stream = ?1 AND seq = ?2",
                    params![
                        &sid,
                        seq as i64,
                        body,
                        link.to_vec(),
                        record.name,
                        record.bytes
                    ],
                )?;
                tx.execute(
                    "UPDATE sync_writer SET next_seq = ?2, link = ?3 WHERE stream = ?1",
                    params![&sid, (seq + 1) as i64, link.to_vec()],
                )?;
                if seq == w.seed_seq {
                    tx.execute(
                        "UPDATE sync_writer SET seed_link = ?2 WHERE stream = ?1",
                        params![&sid, link.to_vec()],
                    )?;
                }
                tx.commit()?;
                Ok(Some(true))
            })?;
            match sealed {
                Some(true) => continue,
                Some(false) => return Ok(false),
                None => return Ok(true),
            }
        }
    }

    /// Every batch below `next_seq` is sealed and present, and the last one's
    /// link is the writer's: a chain with a gap or a different tip is never
    /// uploaded.
    fn writer_consistent(&self, stream: Uuid) -> Result<bool, StoreError> {
        let conn = self.conn();
        let w = load_writer(conn, stream)?.ok_or_else(|| damaged("writer"))?;
        let sealed: i64 = conn.query_row(
            "SELECT count(*) FROM sync_batches WHERE stream = ?1 AND seq < ?2 AND record IS NOT NULL",
            params![uuid_text(stream), w.next_seq as i64],
            |r| r.get(0),
        )?;
        if sealed as u64 != w.next_seq - 1 {
            return Ok(false);
        }
        let tip = if w.next_seq == 1 {
            Some(ZERO_LINK)
        } else {
            link_at(conn, stream, w.next_seq - 1)?
        };
        Ok(tip == Some(w.link) && w.head_seq < w.next_seq)
    }

    /// The next work in dependency order (see [`Work`]).
    fn plan(&self, key: &RootKey, stream: Uuid, phase: Phase) -> Result<Work, StoreError> {
        let conn = self.conn();
        let sid = uuid_text(stream);
        let w = load_writer(conn, stream)?.ok_or_else(|| damaged("writer"))?;
        let limit = match phase {
            Phase::Seeding => w.seed_seq,
            Phase::Active => w.next_seq - 1,
        };
        // The lowest batches not yet in iCloud.
        let mut window: Vec<Record> = Vec::new();
        let mut window_max = 0u64;
        let mut bytes = 0usize;
        {
            let mut stmt = conn.prepare(
                "SELECT seq, name, record FROM sync_batches WHERE stream = ?1 AND uploaded = 0 \
                 AND record IS NOT NULL AND seq <= ?2 ORDER BY seq",
            )?;
            let mut rows = stmt.query(params![&sid, limit as i64])?;
            while let Some(r) = rows.next()? {
                let record: Vec<u8> = r.get(2)?;
                if !window.is_empty()
                    && (window.len() >= SAVE_RECORDS || bytes + record.len() > SAVE_BYTES)
                {
                    break;
                }
                bytes += record.len();
                window_max = r.get::<_, i64>(0)? as u64;
                window.push(Record {
                    kind: Kind::Batch,
                    name: r.get(1)?,
                    bytes: record,
                });
            }
        }
        if !window.is_empty() {
            // Assets those batches reference go first (§9).
            let pending: Vec<PendingAsset> = conn
                .prepare(
                    "SELECT asset, cek, nonce, hash, len FROM sync_assets WHERE stream = ?1 \
                     AND uploaded = 0 AND seq <= ?2 ORDER BY seq, asset",
                )?
                .query_map(params![&sid, window_max as i64], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<Result<_, _>>()?;
            if pending.is_empty() {
                return Ok(Work::Save(window));
            }
            let mut records = Vec::new();
            let mut total = 0usize;
            for (asset, cek, nonce, hash, len) in pending {
                if !records.is_empty()
                    && (records.len() >= SAVE_RECORDS || total + len as usize > SAVE_BYTES)
                {
                    break;
                }
                let record = self.reseal_asset(key, &asset, &cek, &nonce, &hash, len)?;
                total += record.bytes.len();
                records.push(record);
            }
            return Ok(Work::Save(records));
        }
        let seed = (phase == Phase::Seeding).then_some(Seed {
            link: if w.seed_seq == 0 {
                ZERO_LINK
            } else {
                w.seed_link
            },
            seq: w.seed_seq,
            stream,
        });
        if limit == 0 || w.head_seq >= limit {
            return Ok(Work::Done { seed });
        }
        // Every batch up to `limit` is in iCloud: move the head there.
        let pending = match (&w.head_pending, w.head_pending_seq) {
            (Some(bytes), Some(seq)) if seq == limit => bytes.clone(),
            _ => {
                let link = link_at(conn, stream, limit)?.ok_or_else(|| damaged("link"))?;
                let record = batch::seal_head(
                    key,
                    &HeadBody {
                        link,
                        seq: limit,
                        stream,
                    },
                )
                .map_err(crypto)?;
                self.durably(|conn| {
                    conn.execute(
                        "UPDATE sync_writer SET head_pending = ?2, head_pending_seq = ?3 \
                         WHERE stream = ?1",
                        params![&sid, record.bytes, limit as i64],
                    )?;
                    Ok(())
                })?;
                record.bytes
            }
        };
        Ok(Work::Head {
            record: Record {
                kind: Kind::Head,
                name: batch::head_name(&key.derived(), stream),
                bytes: pending,
            },
            current: w.head_record,
        })
    }

    /// An asset's record, sealed again from the vault's bytes under its stored
    /// key and nonce. The plaintext must still be the image that was sealed,
    /// and the record must hash to what the batch committed to; otherwise
    /// nothing is returned.
    fn reseal_asset(
        &self,
        key: &RootKey,
        asset: &str,
        cek: &[u8],
        nonce: &[u8],
        hash: &[u8],
        len: i64,
    ) -> Result<Record, StoreError> {
        let id = parse_uuid(asset).ok_or_else(|| damaged("asset id"))?;
        let bytes = asset_plaintext(self.conn(), asset, len)?;
        let cek: [u8; 32] = cek.try_into().map_err(|_| damaged("asset key"))?;
        let nonce: [u8; 24] = nonce.try_into().map_err(|_| damaged("asset nonce"))?;
        let sealed = batch::reseal_asset(key, id, &bytes, &cek, &nonce).map_err(crypto)?;
        if sealed.hash.as_slice() != hash {
            return Err(damaged("an asset no longer matches its upload"));
        }
        Ok(sealed.record)
    }

    /// Record the outcomes of a save, in the order issued. Only records this
    /// vault issued for `stream` are marked.
    pub fn sync_record_saves(
        &self,
        stream: Uuid,
        records: &[Record],
        outcomes: &[SaveOutcome],
    ) -> Result<Progress, StoreError> {
        let sid = uuid_text(stream);
        self.durably(|conn| {
            let tx = conn.unchecked_transaction()?;
            let mut progress = Progress::Continue;
            for (i, record) in records.iter().enumerate() {
                let saved = match outcomes.get(i) {
                    Some(SaveOutcome::Saved) => true,
                    Some(SaveOutcome::Exists(b)) => {
                        if *b != record.bytes {
                            progress = Progress::Diverged;
                            break;
                        }
                        true
                    }
                    Some(SaveOutcome::Failed) | None => false,
                };
                if !saved {
                    progress = Progress::Failed;
                    continue;
                }
                match record.kind {
                    Kind::Asset => {
                        tx.execute(
                            "UPDATE sync_assets SET uploaded = 1 WHERE stream = ?1 AND name = ?2",
                            params![&sid, record.name],
                        )?;
                    }
                    Kind::Batch => {
                        let txn: Option<Option<i64>> = tx
                            .query_row(
                                "SELECT txn FROM sync_batches WHERE stream = ?1 AND name = ?2 \
                                 AND record = ?3",
                                params![&sid, record.name, record.bytes],
                                |r| r.get(0),
                            )
                            .optional()?;
                        let Some(txn) = txn else { continue };
                        tx.execute(
                            "UPDATE sync_batches SET uploaded = 1 WHERE stream = ?1 AND name = ?2",
                            params![&sid, record.name],
                        )?;
                        if let Some(txn) = txn {
                            tx.execute(
                                "INSERT OR IGNORE INTO sync_published (txn) VALUES (?1)",
                                [txn],
                            )?;
                        }
                    }
                    Kind::Header | Kind::Head => {}
                }
            }
            tx.commit()?;
            Ok(progress)
        })
    }

    /// Record the outcome of the head replace that sent `issued`. A conflict
    /// is resolved only in favour of this stream's own head at or after the
    /// last confirmed one (an acknowledgment that was lost); an older head is
    /// a rollback, and anything else has diverged.
    pub fn sync_record_head(
        &self,
        key: &RootKey,
        stream: Uuid,
        issued: &[u8],
        outcome: &ReplaceOutcome,
    ) -> Result<Progress, StoreError> {
        let sid = uuid_text(stream);
        let conn = self.conn();
        let w = load_writer(conn, stream)?.ok_or_else(|| damaged("writer"))?;
        let (Some(pending), Some(pending_seq)) = (w.head_pending.clone(), w.head_pending_seq)
        else {
            return Ok(Progress::Failed);
        };
        if pending != issued {
            // A reply for a head that is no longer the one being written.
            return Ok(Progress::Failed);
        }
        let accept = |record: &[u8], seq: u64, keep_pending: bool| {
            self.durably(|conn| {
                if keep_pending {
                    conn.execute(
                        "UPDATE sync_writer SET head_record = ?2, head_seq = ?3 WHERE stream = ?1",
                        params![&sid, record, seq as i64],
                    )?;
                } else {
                    conn.execute(
                        "UPDATE sync_writer SET head_record = ?2, head_seq = ?3, \
                         head_pending = NULL, head_pending_seq = NULL WHERE stream = ?1",
                        params![&sid, record, seq as i64],
                    )?;
                }
                Ok(Progress::Continue)
            })
        };
        match outcome {
            ReplaceOutcome::Replaced => accept(&pending, pending_seq, false),
            ReplaceOutcome::Conflict(Some(current)) if *current == pending => {
                accept(&pending, pending_seq, false)
            }
            ReplaceOutcome::Conflict(Some(current)) => {
                if w.head_record.as_deref() == Some(current.as_slice()) {
                    // The adapter compared against what we sent: not a real conflict.
                    return Ok(Progress::Failed);
                }
                match self.own_head(key, stream, current)? {
                    Some(seq) if seq >= w.head_seq && seq < pending_seq => {
                        accept(current, seq, true)
                    }
                    _ => Ok(Progress::Diverged),
                }
            }
            // Our head is gone from iCloud (§5.4), or it was never there.
            ReplaceOutcome::Conflict(None) if w.head_record.is_some() => Ok(Progress::Diverged),
            ReplaceOutcome::Conflict(None) | ReplaceOutcome::Failed => Ok(Progress::Failed),
        }
    }

    /// The seq of `record` if it is a head of `stream` that this vault's own
    /// chain wrote (its link matches the sealed batch at that seq).
    fn own_head(
        &self,
        key: &RootKey,
        stream: Uuid,
        record: &[u8],
    ) -> Result<Option<u64>, StoreError> {
        let keys = key.derived();
        let name = batch::head_name(&keys, stream);
        let Ok(opened) = envelope::open(
            Kind::Head,
            &name,
            record,
            &Expect {
                library_id: key.library_id,
                generation: key.generation,
                keys: &keys,
                asset: None,
            },
        ) else {
            return Ok(None);
        };
        let Some(head) = opened.json.as_ref().and_then(HeadBody::parse) else {
            return Ok(None);
        };
        if head.stream != stream {
            return Ok(None);
        }
        Ok((link_at(self.conn(), stream, head.seq)? == Some(head.link)).then_some(head.seq))
    }

    /// The seed is complete: write the enrollment state and mark every change
    /// the seed carried as published, in one durable transaction.
    pub fn sync_finish_seed(&self, enrollment: &str, stream: Uuid) -> Result<(), StoreError> {
        self.durably(|conn| {
            let tx = conn.unchecked_transaction()?;
            let w = load_writer(&tx, stream)?.ok_or_else(|| damaged("writer"))?;
            tx.execute(
                "INSERT INTO vault_meta (key, value) VALUES ('sync_enrollment', ?1) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [enrollment],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO sync_published (txn) SELECT txn FROM outbox WHERE txn <= ?1",
                [w.folded_through],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Take records fetched from iCloud into the inbox (ADR-025 §5.2). Each
    /// is opened under its actual name with the library's key: batches and
    /// heads of other streams are kept for apply; this device's own records
    /// are compared with what it uploaded; newer, invalid, and conflicting
    /// records are kept as evidence. Nothing is applied here (#195).
    pub fn sync_receive(
        &self,
        key: &RootKey,
        own: Option<Uuid>,
        records: &[Record],
    ) -> Result<Vec<ReceiveOutcome>, StoreError> {
        let tx = self.conn().unchecked_transaction()?;
        let out = self.receive_in(&tx, key, own, records)?;
        tx.commit()?;
        Ok(out.into_iter().map(|(o, _)| o).collect())
    }

    /// [`Vault::sync_receive`] inside `tx`; each outcome comes with the
    /// stream an authenticated record names.
    pub(crate) fn receive_in(
        &self,
        tx: &Transaction<'_>,
        key: &RootKey,
        own: Option<Uuid>,
        records: &[Record],
    ) -> Result<Vec<(ReceiveOutcome, Option<Uuid>)>, StoreError> {
        let keys = key.derived();
        let now = self.now_ms();
        let mut out = Vec::with_capacity(records.len());
        for record in records {
            if matches!(record.kind, Kind::Header | Kind::Asset) {
                out.push((ReceiveOutcome::Ignored, None));
                continue;
            }
            let expect = Expect {
                library_id: key.library_id,
                generation: key.generation,
                keys: &keys,
                asset: None,
            };
            let opened = match envelope::open(record.kind, &record.name, &record.bytes, &expect) {
                Ok(o) => o,
                Err(OpenError::Unreadable(stage)) => {
                    out.push((ReceiveOutcome::Unreadable(stage), None));
                    continue;
                }
                Err(OpenError::Unsupported) => {
                    keep_evidence(tx, record, "unsupported", now)?;
                    out.push((ReceiveOutcome::Unsupported, None));
                    continue;
                }
                Err(OpenError::Attributed(stage)) => {
                    keep_evidence(tx, record, "invalid", now)?;
                    out.push((ReceiveOutcome::Invalid(stage), None));
                    continue;
                }
            };
            let json = opened.json.as_ref();
            let stream = json.and_then(|v| fond_sync::json::uuid(&v["stream"]));
            let outcome = match record.kind {
                Kind::Batch => match json.and_then(BatchBody::parse) {
                    None => {
                        keep_evidence(tx, record, "invalid", now)?;
                        ReceiveOutcome::Invalid(Stage::Json)
                    }
                    Some(b) if Some(b.stream) == own => {
                        let ours: Option<Vec<u8>> = tx
                            .query_row(
                                "SELECT record FROM sync_batches WHERE stream = ?1 AND seq = ?2",
                                params![uuid_text(b.stream), b.seq as i64],
                                |r| r.get(0),
                            )
                            .optional()?
                            .flatten();
                        if ours.as_deref() == Some(record.bytes.as_slice()) {
                            ReceiveOutcome::Own
                        } else {
                            keep_evidence(tx, record, "fork", now)?;
                            ReceiveOutcome::Fork
                        }
                    }
                    Some(b) => {
                        let sid = uuid_text(b.stream);
                        let known: Option<Vec<u8>> = tx
                            .query_row(
                                "SELECT record FROM sync_inbox WHERE stream = ?1 AND seq = ?2",
                                params![&sid, b.seq as i64],
                                |r| r.get(0),
                            )
                            .optional()?;
                        match known {
                            Some(k) if k == record.bytes => ReceiveOutcome::Duplicate,
                            Some(_) => {
                                keep_evidence(tx, record, "fork", now)?;
                                ReceiveOutcome::Fork
                            }
                            None => {
                                tx.execute(
                                    "INSERT INTO sync_inbox (stream, seq, name, record, body) \
                                     VALUES (?1, ?2, ?3, ?4, ?5)",
                                    params![
                                        &sid,
                                        b.seq as i64,
                                        record.name,
                                        record.bytes,
                                        opened.body
                                    ],
                                )?;
                                ReceiveOutcome::Stored
                            }
                        }
                    }
                },
                _ => match json.and_then(HeadBody::parse) {
                    None => {
                        keep_evidence(tx, record, "invalid", now)?;
                        ReceiveOutcome::Invalid(Stage::Json)
                    }
                    Some(h) if Some(h.stream) == own => {
                        if link_at(tx, h.stream, h.seq)? == Some(h.link) {
                            ReceiveOutcome::Own
                        } else {
                            keep_evidence(tx, record, "fork", now)?;
                            ReceiveOutcome::Fork
                        }
                    }
                    Some(h) => {
                        let conflicting: bool = tx.query_row(
                            "SELECT EXISTS (SELECT 1 FROM sync_heads WHERE stream = ?1 AND seq = ?2 \
                             AND link != ?3)",
                            params![uuid_text(h.stream), h.seq as i64, h.link.to_vec()],
                            |r| r.get(0),
                        )?;
                        if conflicting {
                            keep_evidence(tx, record, "fork", now)?;
                        }
                        let n = tx.execute(
                            "INSERT OR IGNORE INTO sync_heads (stream, seq, link) VALUES (?1, ?2, ?3)",
                            params![uuid_text(h.stream), h.seq as i64, h.link.to_vec()],
                        )?;
                        if conflicting {
                            ReceiveOutcome::Fork
                        } else if n == 0 {
                            ReceiveOutcome::Duplicate
                        } else {
                            ReceiveOutcome::Stored
                        }
                    }
                },
            };
            out.push((outcome, stream));
        }
        Ok(out)
    }
}

fn keep_evidence(
    tx: &Transaction<'_>,
    record: &Record,
    reason: &str,
    now: u64,
) -> Result<(), StoreError> {
    let n: i64 = tx.query_row("SELECT count(*) FROM sync_evidence", [], |r| r.get(0))?;
    if n >= EVIDENCE_CAP {
        return Ok(());
    }
    tx.execute(
        "INSERT OR IGNORE INTO sync_evidence (hash, record_type, name, record, reason, seen_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            blake3::hash(&record.bytes).as_bytes().to_vec(),
            batch::record_type(record.kind),
            record.name,
            record.bytes,
            reason,
            now as i64
        ],
    )?;
    Ok(())
}

fn read_frontier(tx: &Transaction<'_>, txn: i64) -> Result<BTreeMap<Uuid, u64>, StoreError> {
    let Some(bytes) = tx
        .query_row(
            "SELECT frontier FROM sync_txn_frontier WHERE txn = ?1",
            [txn],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .optional()?
    else {
        return Ok(BTreeMap::new());
    };
    let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| damaged("frontier"))?;
    v.as_object()
        .ok_or_else(|| damaged("frontier"))?
        .iter()
        .map(|(s, n)| {
            Ok((
                parse_uuid(s).ok_or_else(|| damaged("frontier"))?,
                n.as_u64().ok_or_else(|| damaged("frontier"))?,
            ))
        })
        .collect()
}

/// An asset's bytes, checked against its recorded length and BLAKE3.
fn asset_plaintext(conn: &Connection, asset: &str, len: i64) -> Result<Vec<u8>, StoreError> {
    let (meta_len, plain_hash): (i64, String) = conn.query_row(
        "SELECT len, plain_hash FROM photo_assets WHERE id = ?1",
        [asset],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let bytes: Option<Vec<u8>> = conn
        .query_row(
            "SELECT bytes FROM photo_asset_bytes WHERE asset = ?1",
            [asset],
            |r| r.get(0),
        )
        .optional()?;
    let Some(bytes) = bytes else {
        return Err(invalid(
            "a photo's image isn't on this device, so it can't be uploaded",
        ));
    };
    if meta_len != len
        || bytes.len() as i64 != len
        || blake3::hash(&bytes).to_hex().as_str() != plain_hash
    {
        return Err(damaged("a photo's image doesn't match its record"));
    }
    Ok(bytes)
}

/// Seal one batch: its assets (each once, fresh key), then the body with
/// complete asset references, its link, and the envelope.
fn seal_batch_in(
    tx: &Transaction<'_>,
    key: &RootKey,
    stream: Uuid,
    seq: u64,
    prev: &[u8; 32],
    mut ops: Vec<serde_json::Value>,
    frontier: BTreeMap<Uuid, u64>,
) -> Result<(Vec<u8>, [u8; 32], Record), StoreError> {
    let sid = uuid_text(stream);
    for op in &mut ops {
        let Some((asset, len)) = batch::local_asset(op) else {
            continue;
        };
        let aid = uuid_text(asset);
        let known: Option<(Vec<u8>, Vec<u8>)> = tx
            .query_row(
                "SELECT cek, hash FROM sync_assets WHERE asset = ?1",
                [&aid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (cek, hash) = match known {
            Some((cek, hash)) => (
                cek.try_into().map_err(|_| damaged("asset key"))?,
                blob32(hash)?,
            ),
            None => {
                let bytes = asset_plaintext(tx, &aid, len as i64)?;
                let sealed = batch::seal_new_asset(key, asset, &bytes).map_err(crypto)?;
                tx.execute(
                    "INSERT INTO sync_assets (asset, stream, seq, cek, nonce, hash, len, name) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        &aid,
                        &sid,
                        seq as i64,
                        sealed.cek.to_vec(),
                        sealed.nonce.to_vec(),
                        sealed.hash.to_vec(),
                        len as i64,
                        sealed.record.name
                    ],
                )?;
                (*sealed.cek, sealed.hash)
            }
        };
        let cek: [u8; 32] = cek;
        batch::complete_asset(op, batch::asset_ref_json(asset, &cek, &hash, len));
    }
    let body = BatchBody {
        frontier,
        ops,
        prev: *prev,
        seq,
        stream,
    }
    .encode()
    .ok_or_else(|| damaged("an op isn't canonical"))?;
    if body.len() > MAX_BATCH_BODY {
        return Err(StoreError::TooLarge {
            what: "a synced change".into(),
            limit: MAX_BATCH_BODY as u64,
        });
    }
    let link = batch::chain_link(stream, seq, prev, &body);
    let record = batch::seal_batch(key, stream, seq, &body).map_err(crypto)?;
    Ok((body, link, record))
}

// ── Seed (§6.1, vault-format-v1.md "Seed") ────────────────────────

/// One indivisible run of ops in the seed.
struct Unit {
    drafts: Vec<Vec<u8>>,
    assets: usize,
}

impl Unit {
    fn size(&self) -> usize {
        self.drafts.iter().map(|d| d.len() + 1).sum::<usize>() + self.assets * ASSET_REF_RESERVE
    }
}

/// An entity row as authored state.
struct Row {
    kind: EntityKind,
    id: String,
    owner: Option<String>,
    recipe: Option<String>,
    set: BTreeMap<String, Json>,
    deleted: bool,
    asset: bool,
    /// A photo whose image isn't on this device.
    missing_bytes: bool,
}

struct SeedOps<'a> {
    hlc: Hlc,
    vault: &'a Vault,
}

impl SeedOps<'_> {
    fn next_hlc(&mut self) -> Result<Hlc, StoreError> {
        let started = std::time::Instant::now();
        loop {
            if let Some(next) = hlc::tick(self.hlc, self.vault.now_ms()) {
                self.hlc = next;
                return Ok(next);
            }
            if started.elapsed() >= std::time::Duration::from_millis(SEED_CLOCK_WAIT_MS) {
                return Err(StoreError::ClockBehind);
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// A `put` draft with a new op ID, at `at` (the write it stands for, so
    /// a joining device shows the same dates) or a fresh tick.
    fn put(
        &mut self,
        kind: EntityKind,
        eid: &str,
        owner: Option<&str>,
        set: BTreeMap<String, Json>,
        at: Option<Hlc>,
    ) -> Result<Vec<u8>, StoreError> {
        let hlc = match at {
            Some(h) => h,
            None => self.next_hlc()?,
        };
        let mut body = BTreeMap::new();
        body.insert("entity".to_string(), Json::str(kind.as_str()));
        body.insert("eid".to_string(), Json::str(eid));
        body.insert(
            "hlc".to_string(),
            Json::obj([("c", Json::Int(u64::from(hlc.c))), ("w", Json::Int(hlc.w))]),
        );
        body.insert("id".to_string(), Json::str(uuid_text(Uuid::now_v7())));
        body.insert("op".to_string(), Json::str("put"));
        body.insert("schema".to_string(), Json::Int(ENTITY_SCHEMA));
        body.insert("scope".to_string(), Json::str(kind.scope().as_str()));
        if kind.scope() == Scope::Personal {
            let owner = owner.ok_or_else(|| damaged("a personal row has no owner"))?;
            body.insert("owner".to_string(), Json::str(owner));
        }
        body.insert("set".to_string(), Json::Obj(set));
        Ok(Json::Obj(body).to_canonical())
    }
}

/// The HLC of the first op written for an entity (its creation).
fn first_op_hlc(
    tx: &Transaction<'_>,
    kind: EntityKind,
    eid: &str,
) -> Result<Option<Hlc>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT hlc_w, hlc_c FROM ops WHERE entity = ?1 AND eid = ?2 \
             ORDER BY hlc_w, hlc_c, id LIMIT 1",
            params![kind.as_str(), eid],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        )
        .optional()?
        .map(|(w, c)| Hlc {
            w: w as u64,
            c: c as u16,
        }))
}

/// The HLC of the op that last set an entity's `deleted` to true.
fn tombstone_hlc(
    tx: &Transaction<'_>,
    kind: EntityKind,
    eid: &str,
) -> Result<Option<Hlc>, StoreError> {
    let ops: Vec<(i64, i64, Vec<u8>)> = tx
        .prepare(
            "SELECT hlc_w, hlc_c, draft FROM ops WHERE entity = ?1 AND eid = ?2 AND op = 'put' \
             ORDER BY hlc_w DESC, hlc_c DESC, id DESC",
        )?
        .query_map(params![kind.as_str(), eid], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<_, _>>()?;
    Ok(ops.into_iter().find_map(|(w, c, draft)| {
        let v: serde_json::Value = serde_json::from_slice(&draft).ok()?;
        (v.get("set")?.get("deleted")?.as_bool()?).then_some(Hlc {
            w: w as u64,
            c: c as u16,
        })
    }))
}

fn load_rows(tx: &Transaction<'_>, kind: EntityKind) -> Result<Vec<Row>, StoreError> {
    let fields = kind.fields();
    let cols: Vec<&str> = fields.iter().map(|f| f.name).collect();
    let sql = format!(
        "SELECT id, owner, {} FROM {} ORDER BY id",
        cols.join(", "),
        kind.table()
    );
    let mut stmt = tx.prepare(&sql)?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        let owner: Option<String> = r.get(1)?;
        let mut set = BTreeMap::new();
        let mut deleted = false;
        let mut recipe = None;
        let mut asset = false;
        let mut missing_bytes = false;
        for (i, f) in fields.iter().enumerate() {
            let value: SqlValue = r.get(i + 2)?;
            let json = match (value, f.ty) {
                (SqlValue::Null, _) if !f.required => continue,
                (SqlValue::Text(s), FieldType::Asset) => {
                    let (len, present): (i64, bool) = tx.query_row(
                        "SELECT a.len, EXISTS (SELECT 1 FROM photo_asset_bytes b WHERE b.asset = a.id) \
                         FROM photo_assets a WHERE a.id = ?1",
                        [&s],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?;
                    asset = true;
                    missing_bytes = !present;
                    Json::obj([("id", Json::str(s)), ("len", Json::Int(len as u64))])
                }
                (SqlValue::Text(s), _) => Json::Str(s),
                (SqlValue::Integer(n), FieldType::Bool) => Json::Bool(n != 0),
                (SqlValue::Integer(n), FieldType::Int { .. }) if n >= 0 => Json::Int(n as u64),
                (SqlValue::Blob(b), FieldType::Text) => {
                    Json::Str(String::from_utf8(b).map_err(|_| damaged("text"))?)
                }
                _ => return Err(damaged("a field doesn't fit its type")),
            };
            if f.name == "deleted" {
                deleted = json == Json::Bool(true);
                continue;
            }
            if f.name == "recipe"
                && let Json::Str(s) = &json
            {
                recipe = Some(s.clone());
            }
            set.insert(f.name.to_string(), json);
        }
        out.push(Row {
            kind,
            id,
            owner,
            recipe,
            set,
            deleted,
            asset,
            missing_bytes,
        });
    }
    Ok(out)
}

/// The draft of a recipe revision or delete, rebuilt from authored rows
/// (its original ID and HLC: the revision graph keeps its identities).
fn graph_draft(
    kind: &str,
    recipe: &str,
    id: &str,
    hlc: (i64, i64),
    edges: &[String],
    text: Option<String>,
) -> Vec<u8> {
    let mut sorted = edges.to_vec();
    sorted.sort();
    let mut body = BTreeMap::new();
    body.insert("entity".to_string(), Json::str("recipe"));
    body.insert("eid".to_string(), Json::str(recipe));
    body.insert(
        "hlc".to_string(),
        Json::obj([
            ("c", Json::Int(hlc.1 as u64)),
            ("w", Json::Int(hlc.0 as u64)),
        ]),
    );
    body.insert("id".to_string(), Json::str(id));
    body.insert("op".to_string(), Json::str(kind));
    body.insert("schema".to_string(), Json::Int(ENTITY_SCHEMA));
    body.insert("scope".to_string(), Json::str("household"));
    let list = Json::Arr(sorted.into_iter().map(Json::Str).collect());
    if kind == "rev" {
        body.insert("parents".to_string(), list);
        body.insert("text".to_string(), Json::Str(text.unwrap_or_default()));
    } else {
        body.insert("covers".to_string(), list);
    }
    Json::Obj(body).to_canonical()
}

/// A recipe's revisions and deletes in causal order: parents before
/// children, covered revisions before the delete; ties by `(hlc, id)`.
fn graph_units(
    tx: &Transaction<'_>,
    recipe: &str,
    cascades: &HashMap<String, Vec<Vec<u8>>>,
) -> Result<Vec<Unit>, StoreError> {
    struct Node {
        draft: Vec<u8>,
        deps: Vec<String>,
        is_del: bool,
    }
    let mut nodes: BTreeMap<String, Node> = BTreeMap::new();
    let mut order: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    let revs: Vec<(String, Vec<u8>, i64, i64)> = tx
        .prepare("SELECT id, text, hlc_w, hlc_c FROM recipe_revisions WHERE recipe = ?1")?
        .query_map([recipe], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
    for (id, text, w, c) in revs {
        let parents: Vec<String> = tx
            .prepare("SELECT parent FROM recipe_revision_parents WHERE rev = ?1")?
            .query_map([&id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let text = String::from_utf8(text).map_err(|_| damaged("a revision isn't UTF-8"))?;
        let draft = graph_draft("rev", recipe, &id, (w, c), &parents, Some(text));
        order.insert(id.clone(), (w, c));
        nodes.insert(
            id,
            Node {
                draft,
                deps: parents,
                is_del: false,
            },
        );
    }
    let dels: Vec<(String, i64, i64)> = tx
        .prepare("SELECT id, hlc_w, hlc_c FROM recipe_deletes WHERE recipe = ?1")?
        .query_map([recipe], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    for (id, w, c) in dels {
        let covers: Vec<String> = tx
            .prepare("SELECT rev FROM recipe_delete_covers WHERE del = ?1")?
            .query_map([&id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let draft = graph_draft("del", recipe, &id, (w, c), &covers, None);
        order.insert(id.clone(), (w, c));
        nodes.insert(
            id,
            Node {
                draft,
                deps: covers,
                is_del: true,
            },
        );
    }
    let mut remaining: BTreeMap<String, usize> = nodes
        .iter()
        .map(|(id, n)| {
            (
                id.clone(),
                n.deps.iter().filter(|d| nodes.contains_key(*d)).count(),
            )
        })
        .collect();
    let mut ready: BTreeSet<((i64, i64), String)> = remaining
        .iter()
        .filter(|(_, n)| **n == 0)
        .map(|(id, _)| (order[id], id.clone()))
        .collect();
    let mut units = Vec::new();
    while let Some(next) = ready.pop_first() {
        let id = next.1;
        remaining.remove(&id);
        let node = &nodes[&id];
        let mut drafts = vec![node.draft.clone()];
        if node.is_del
            && let Some(tombstones) = cascades.get(&id)
        {
            drafts.extend(tombstones.iter().cloned());
        }
        units.push(Unit { drafts, assets: 0 });
        for (other, n) in remaining.iter_mut() {
            if nodes[other].deps.contains(&id) {
                *n -= 1;
                if *n == 0 {
                    ready.insert((order[other], other.clone()));
                }
            }
        }
    }
    if !remaining.is_empty() {
        return Err(damaged("a recipe's revision graph has a cycle"));
    }
    Ok(units)
}

/// For each photo tombstone written by a recipe delete (the op that last set
/// its `deleted` is a `deleted: true` put in the same transaction as a `del`
/// of its recipe), that delete's ID.
fn cascade_delete(
    tx: &Transaction<'_>,
    photo: &str,
    recipe: &str,
) -> Result<Option<String>, StoreError> {
    let ops: Vec<(Option<i64>, Vec<u8>)> = tx
        .prepare(
            "SELECT txn, draft FROM ops WHERE entity = 'photo' AND eid = ?1 AND op = 'put' \
             ORDER BY hlc_w DESC, hlc_c DESC, id DESC",
        )?
        .query_map([photo], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let last = ops.into_iter().find_map(|(txn, draft)| {
        let v: serde_json::Value = serde_json::from_slice(&draft).ok()?;
        v.get("set")?.get("deleted")?.as_bool().map(|d| (txn, d))
    });
    let Some((Some(txn), true)) = last else {
        return Ok(None);
    };
    Ok(tx
        .query_row(
            "SELECT id FROM ops WHERE txn = ?1 AND entity = 'recipe' AND eid = ?2 AND op = 'del' \
             ORDER BY idx LIMIT 1",
            params![txn, recipe],
            |r| r.get(0),
        )
        .optional()?)
}

impl Vault {
    /// Build the seed of a new library from authored state, in one durable
    /// transaction, and start the writer of `stream`. Any sync state of an
    /// earlier library is discarded first.
    fn prepare_seed(&self, stream: Uuid) -> Result<(), StoreError> {
        self.durably(|conn| {
            let tx = conn.unchecked_transaction()?;
            clear_sync_tables(&tx)?;
            let mut seed = SeedOps {
                hlc: hlc::load(&tx)?,
                vault: self,
            };
            let deleted_true = || BTreeMap::from([("deleted".to_string(), Json::Bool(true))]);

            let mut by_recipe: BTreeMap<String, Vec<Row>> = BTreeMap::new();
            let mut others: Vec<Row> = Vec::new();
            for kind in EntityKind::ALL {
                if kind == EntityKind::Recipe {
                    continue;
                }
                for row in load_rows(&tx, kind)? {
                    if row.kind == EntityKind::Photo && row.missing_bytes {
                        if !row.deleted {
                            return Err(invalid(
                                "a photo's image isn't on this device, so the library can't be uploaded",
                            ));
                        }
                        // A removed photo whose image is gone can't be restored anywhere.
                        continue;
                    }
                    match (&row.kind, &row.recipe) {
                        (EntityKind::Photo | EntityKind::Source, Some(r)) => {
                            by_recipe.entry(r.clone()).or_default().push(row);
                        }
                        _ => others.push(row),
                    }
                }
            }

            let mut units: Vec<Unit> = Vec::new();
            let mut tombstones: Vec<Unit> = Vec::new();
            let recipes: Vec<(String, String)> = tx
                .prepare("SELECT id, slug FROM recipes ORDER BY id")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            for (recipe, slug) in &recipes {
                // The recipe, then its photos and sources, each created live;
                // one unit each so a large recipe can still be split.
                units.push(Unit {
                    drafts: vec![seed.put(
                        EntityKind::Recipe,
                        recipe,
                        None,
                        BTreeMap::from([("slug".to_string(), Json::str(slug))]),
                        first_op_hlc(&tx, EntityKind::Recipe, recipe)?,
                    )?],
                    assets: 0,
                });
                let mut cascades: HashMap<String, Vec<Vec<u8>>> = HashMap::new();
                for row in by_recipe.remove(recipe).unwrap_or_default() {
                    let mut set = row.set.clone();
                    set.insert("deleted".into(), Json::Bool(false));
                    let at = first_op_hlc(&tx, row.kind, &row.id)?;
                    units.push(Unit {
                        drafts: vec![seed.put(row.kind, &row.id, row.owner.as_deref(), set, at)?],
                        assets: usize::from(row.asset),
                    });
                    if !row.deleted {
                        continue;
                    }
                    let at = tombstone_hlc(&tx, row.kind, &row.id)?;
                    let tombstone =
                        seed.put(row.kind, &row.id, row.owner.as_deref(), deleted_true(), at)?;
                    match (row.kind, cascade_delete(&tx, &row.id, recipe)?) {
                        (EntityKind::Photo, Some(del)) => {
                            cascades.entry(del).or_default().push(tombstone)
                        }
                        _ => tombstones.push(Unit {
                            drafts: vec![tombstone],
                            assets: 0,
                        }),
                    }
                }
                units.extend(graph_units(&tx, recipe, &cascades)?);
            }
            // Rows whose recipe isn't here, and every other kind.
            others.extend(by_recipe.into_values().flatten());
            for row in others {
                let mut set = row.set.clone();
                set.insert("deleted".into(), Json::Bool(false));
                let at = first_op_hlc(&tx, row.kind, &row.id)?;
                units.push(Unit {
                    drafts: vec![seed.put(row.kind, &row.id, row.owner.as_deref(), set, at)?],
                    assets: usize::from(row.asset),
                });
                if row.deleted {
                    let at = tombstone_hlc(&tx, row.kind, &row.id)?;
                    tombstones.push(Unit {
                        drafts: vec![seed.put(
                            row.kind,
                            &row.id,
                            row.owner.as_deref(),
                            deleted_true(),
                            at,
                        )?],
                        assets: 0,
                    });
                }
            }

            // Pack: creations and the revision graph, then — never in the same
            // batch as a recipe delete — every tombstone a delete didn't write.
            let mut batches: Vec<Vec<Vec<u8>>> = Vec::new();
            for section in [units, tombstones] {
                let mut current: Vec<Vec<u8>> = Vec::new();
                let mut size = BATCH_OVERHEAD_RESERVE;
                for unit in section {
                    let s = unit.size();
                    if BATCH_OVERHEAD_RESERVE + s > MAX_BATCH_BODY {
                        return Err(StoreError::TooLarge {
                            what: "a recipe's history".into(),
                            limit: (MAX_BATCH_BODY - BATCH_OVERHEAD_RESERVE) as u64,
                        });
                    }
                    if !current.is_empty() && size + s > MAX_BATCH_BODY {
                        batches.push(std::mem::take(&mut current));
                        size = BATCH_OVERHEAD_RESERVE;
                    }
                    size += s;
                    current.extend(unit.drafts);
                }
                if !current.is_empty() {
                    batches.push(current);
                }
            }

            let sid = uuid_text(stream);
            for (i, drafts) in batches.iter().enumerate() {
                let mut list = Vec::with_capacity(drafts.iter().map(|d| d.len() + 1).sum::<usize>() + 2);
                list.push(b'[');
                for (j, d) in drafts.iter().enumerate() {
                    if j > 0 {
                        list.push(b',');
                    }
                    list.extend_from_slice(d);
                }
                list.push(b']');
                tx.execute(
                    "INSERT INTO sync_batches (stream, seq, drafts) VALUES (?1, ?2, ?3)",
                    params![&sid, (i + 1) as i64, list],
                )?;
            }
            let folded: i64 =
                tx.query_row("SELECT coalesce(max(txn), 0) FROM outbox", [], |r| r.get(0))?;
            tx.execute(
                "INSERT INTO sync_writer (stream, next_seq, link, seed_seq, seed_link, folded_through) \
                 VALUES (?1, 1, ?2, ?3, ?2, ?4)",
                params![&sid, ZERO_LINK.to_vec(), batches.len() as i64, folded],
            )?;
            hlc::store(&tx, seed.hlc)?;
            tx.commit()?;
            Ok(())
        })
    }
}
