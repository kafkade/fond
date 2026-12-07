//! Op batches, stream heads, chain links, and asset records (ADR-025 §5.3,
//! §6.1, §6.2, §9), and the opaque records that cross to the app.
//!
//! Everything here is pure: the vault decides what to seal and persists the
//! results; the app only ever sees a record's type, its opaque name, and its
//! ciphertext.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::envelope::{self, Kind, SealError};
use crate::keys::{CTX_CHAIN, DerivedKeys, RootKey, record_name};
use crate::{hex, json, unhex};

/// `link_0`: 32 zero bytes.
pub const ZERO_LINK: [u8; 32] = [0; 32];

/// `link_n = derive_key(CTX_CHAIN, stream || seq || link_{n−1} || BLAKE3(body_n))`.
pub fn chain_link(stream: Uuid, seq: u64, prev: &[u8; 32], body: &[u8]) -> [u8; 32] {
    let mut m = Vec::with_capacity(16 + 8 + 32 + 32);
    m.extend_from_slice(stream.as_bytes());
    m.extend_from_slice(&seq.to_be_bytes());
    m.extend_from_slice(prev);
    m.extend_from_slice(blake3::hash(body).as_bytes());
    blake3::derive_key(CTX_CHAIN, &m)
}

/// `name(0x02, stream || seq)`.
pub fn batch_name(keys: &DerivedKeys, stream: Uuid, seq: u64) -> String {
    let mut input = stream.as_bytes().to_vec();
    input.extend_from_slice(&seq.to_be_bytes());
    record_name(&keys.name, 0x02, &input)
}

/// `name(0x03, stream)`.
pub fn head_name(keys: &DerivedKeys, stream: Uuid) -> String {
    record_name(&keys.name, 0x03, stream.as_bytes())
}

/// `name(0x04, asset_id)`.
pub fn asset_name(keys: &DerivedKeys, asset: Uuid) -> String {
    record_name(&keys.name, 0x04, asset.as_bytes())
}

/// The CloudKit record type of a kind (§4).
pub fn record_type(kind: Kind) -> &'static str {
    match kind {
        Kind::Header => "H",
        Kind::Batch => "E",
        Kind::Head => "D",
        Kind::Asset => "A",
    }
}

/// An opaque record: what the app uploads or hands back from CloudKit.
#[derive(Clone, PartialEq, Eq)]
pub struct Record {
    pub kind: Kind,
    pub name: String,
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}:{} ({} bytes)",
            record_type(self.kind),
            self.name,
            self.bytes.len()
        )
    }
}

// ── Batch body (§6.1) ─────────────────────────────────────────────

/// A batch body. `ops` are canonical op bodies in transaction order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchBody {
    pub frontier: BTreeMap<Uuid, u64>,
    pub ops: Vec<Value>,
    pub prev: [u8; 32],
    pub seq: u64,
    pub stream: Uuid,
}

impl BatchBody {
    /// Canonical body bytes, or `None` if an op isn't restricted JSON.
    pub fn encode(&self) -> Option<Vec<u8>> {
        let frontier: Map<String, Value> = self
            .frontier
            .iter()
            .map(|(s, n)| (s.hyphenated().to_string(), json!(n)))
            .collect();
        json::encode(&json!({
            "frontier": frontier,
            "ops": self.ops,
            "prev": hex(&self.prev),
            "seq": self.seq,
            "stream": self.stream.hyphenated().to_string(),
            "v": 1,
        }))
    }

    /// Parse an authenticated body under the batch schema: exact keys, `v` 1,
    /// canonical IDs and hex, `seq ≥ 1`, frontier entries `≥ 1` that never name
    /// the batch's own stream, and every op an object carrying the common op
    /// fields of §6.2. Entity-level validation belongs to apply (#195).
    pub fn parse(v: &Value) -> Option<Self> {
        if !json::has_exactly(v, &["frontier", "ops", "prev", "seq", "stream", "v"], &[])
            || v["v"].as_u64() != Some(1)
        {
            return None;
        }
        let stream = json::uuid(&v["stream"])?;
        let seq = v["seq"].as_u64().filter(|s| *s >= 1)?;
        let prev: [u8; 32] = unhex(v["prev"].as_str()?)?.try_into().ok()?;
        let mut frontier = BTreeMap::new();
        for (k, n) in v["frontier"].as_object()? {
            let s = json::uuid(&Value::String(k.clone()))?;
            let n = n.as_u64().filter(|n| *n >= 1)?;
            if s == stream {
                return None;
            }
            frontier.insert(s, n);
        }
        let ops = v["ops"].as_array()?;
        if ops.is_empty() || !ops.iter().all(op_is_well_formed) {
            return None;
        }
        Some(Self {
            frontier,
            ops: ops.clone(),
            prev,
            seq,
            stream,
        })
    }
}

/// The common op fields of §6.2 (the op-specific ones are checked on apply).
fn op_is_well_formed(op: &Value) -> bool {
    let Some(o) = op.as_object() else {
        return false;
    };
    let hlc = &op["hlc"];
    json::uuid(&op["id"]).is_some()
        && json::uuid(&op["eid"]).is_some()
        && op["entity"].is_string()
        && op["schema"].as_u64().is_some()
        && matches!(op["op"].as_str(), Some("put" | "rev" | "del"))
        && match op["scope"].as_str() {
            Some("household") => !o.contains_key("owner"),
            Some("personal") => json::uuid(&op["owner"]).is_some(),
            _ => false,
        }
        && json::has_exactly(hlc, &["c", "w"], &[])
        && hlc["c"].as_u64().is_some_and(|c| c <= u64::from(u16::MAX))
        && hlc["w"].as_u64().is_some()
}

// ── Stream head (§5.3) ────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadBody {
    pub link: [u8; 32],
    pub seq: u64,
    pub stream: Uuid,
}

impl HeadBody {
    pub fn encode(&self) -> Vec<u8> {
        json::encode(&json!({
            "link": hex(&self.link),
            "seq": self.seq,
            "stream": self.stream.hyphenated().to_string(),
            "v": 1,
        }))
        .expect("a head is restricted JSON")
    }

    pub fn parse(v: &Value) -> Option<Self> {
        if !json::has_exactly(v, &["link", "seq", "stream", "v"], &[]) || v["v"].as_u64() != Some(1)
        {
            return None;
        }
        Some(Self {
            link: unhex(v["link"].as_str()?)?.try_into().ok()?,
            seq: v["seq"].as_u64().filter(|s| *s >= 1)?,
            stream: json::uuid(&v["stream"])?,
        })
    }
}

// ── Assets (§6.2, §9) ─────────────────────────────────────────────

/// A sealed asset: its record and the complete reference the batch carries.
pub struct SealedAsset {
    pub record: Record,
    pub cek: Zeroizing<[u8; 32]>,
    pub nonce: [u8; 24],
    pub hash: [u8; 32],
}

/// Seal an image under a fresh content key and nonce.
pub fn seal_new_asset(key: &RootKey, asset: Uuid, bytes: &[u8]) -> Result<SealedAsset, SealError> {
    use chacha20poly1305::aead::Generate;
    let cek = Zeroizing::new(<[u8; 32]>::try_generate().map_err(|_| crate::RandomUnavailable)?);
    let nonce = <[u8; 24]>::try_generate().map_err(|_| crate::RandomUnavailable)?;
    reseal_asset(key, asset, bytes, &cek, &nonce)
}

/// Seal an image again under its stored content key and nonce. The same
/// inputs give the same record, so a retry uploads identical bytes; callers
/// check the plaintext digest before and the record hash after.
pub fn reseal_asset(
    key: &RootKey,
    asset: Uuid,
    bytes: &[u8],
    cek: &[u8; 32],
    nonce: &[u8; 24],
) -> Result<SealedAsset, SealError> {
    let name = asset_name(&key.derived(), asset);
    let sealed = envelope::seal_with_nonce(
        Kind::Asset,
        key.generation,
        key.library_id,
        &name,
        cek,
        nonce,
        bytes,
    )?;
    let hash = *blake3::hash(&sealed).as_bytes();
    Ok(SealedAsset {
        record: Record {
            kind: Kind::Asset,
            name,
            bytes: sealed,
        },
        cek: Zeroizing::new(*cek),
        nonce: *nonce,
        hash,
    })
}

/// The complete asset reference `{cek, hash, id, len}`.
pub fn asset_ref_json(asset: Uuid, cek: &[u8; 32], hash: &[u8; 32], len: u64) -> Value {
    json!({
        "cek": hex(cek),
        "hash": hex(hash),
        "id": asset.hyphenated().to_string(),
        "len": len,
    })
}

/// The asset a local draft references (`set.asset = {"id","len"}`), if any.
pub fn local_asset(op: &Value) -> Option<(Uuid, u64)> {
    let r = op.get("set")?.get("asset")?;
    if !json::has_exactly(r, &["id", "len"], &[]) {
        return None;
    }
    Some((json::uuid(&r["id"])?, r["len"].as_u64()?))
}

/// Replace a draft's local asset reference with the complete one.
pub fn complete_asset(op: &mut Value, complete: Value) {
    if let Some(set) = op.get_mut("set").and_then(Value::as_object_mut) {
        set.insert("asset".into(), complete);
    }
}

// ── Sealing ───────────────────────────────────────────────────────

/// Seal a batch body (fresh nonce).
pub fn seal_batch(key: &RootKey, stream: Uuid, seq: u64, body: &[u8]) -> Result<Record, SealError> {
    let keys = key.derived();
    let name = batch_name(&keys, stream, seq);
    let bytes = envelope::seal(
        Kind::Batch,
        key.generation,
        key.library_id,
        &name,
        &keys.batch,
        body,
    )?;
    Ok(Record {
        kind: Kind::Batch,
        name,
        bytes,
    })
}

/// Seal a stream head (fresh nonce).
pub fn seal_head(key: &RootKey, head: &HeadBody) -> Result<Record, SealError> {
    let keys = key.derived();
    let name = head_name(&keys, head.stream);
    let bytes = envelope::seal(
        Kind::Head,
        key.generation,
        key.library_id,
        &name,
        &keys.head,
        &head.encode(),
    )?;
    Ok(Record {
        kind: Kind::Head,
        name,
        bytes,
    })
}

// ── Transfer outcomes ─────────────────────────────────────────────

/// The result of one create-only save.
#[derive(Clone, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved,
    /// A record already exists under that name; these are its bytes.
    Exists(Vec<u8>),
    /// Not saved, or unknown (timeout, network, quota): retried later.
    Failed,
}

impl std::fmt::Debug for SaveOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            SaveOutcome::Saved => "Saved",
            SaveOutcome::Exists(_) => "Exists(..)",
            SaveOutcome::Failed => "Failed",
        })
    }
}

/// The result of a conditional replace (`h` or a stream head).
#[derive(Clone, PartialEq, Eq)]
pub enum ReplaceOutcome {
    Replaced,
    /// The record wasn't the expected one; these are its current bytes
    /// (`None`: there is no record).
    Conflict(Option<Vec<u8>>),
    /// Not replaced, or unknown: reconciled later.
    Failed,
}

impl std::fmt::Debug for ReplaceOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ReplaceOutcome::Replaced => "Replaced",
            ReplaceOutcome::Conflict(_) => "Conflict(..)",
            ReplaceOutcome::Failed => "Failed",
        })
    }
}

/// What a received record became (the inbox).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiveOutcome {
    /// Authenticated and kept for apply.
    Stored,
    /// Already kept, byte for byte.
    Duplicate,
    /// This device's own record, as it uploaded it.
    Own,
    /// Not an inbox record (`h`, or an asset: assets are fetched by reference).
    Ignored,
    /// Can't be attributed to a stream: skipped and reported, never applied.
    Unreadable(envelope::Stage),
    /// Written by a newer fond: kept as fetched; sync must pause (R-17).
    Unsupported,
    /// Authenticated but invalid: kept as evidence; its stream must pause.
    Invalid(envelope::Stage),
    /// A different record where one is already known (fork): kept as evidence.
    Fork,
}
