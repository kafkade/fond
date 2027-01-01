//! `FONDSNP1`: the encrypted vault snapshot (#184, R-14, ADR-024 D-12). The
//! normative spec is `docs/snapshot-format-v1.md`; test vectors are in
//! `test-vectors/snapshot-v1/`.
//!
//! A snapshot is a cleartext header followed by a chunked
//! XChaCha20-Poly1305 stream keyed from the owner's passphrase (Argon2id, then
//! a BLAKE3 domain-separated payload key). Every chunk authenticates the
//! header, its index, and whether it is the last, so reordering, truncation at
//! any point, and appended data all fail. The plaintext is a record stream:
//! a manifest, every authored row of the vault-format-v1 tables, every
//! photo's bytes, and an end record with the counts. Nothing is ever written
//! in plaintext.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::sync::Mutex;

use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, Generate, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, params_from_iter};
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use super::ids::{derive_eid, parse_uuid, uuid_text};
use super::jcs::Json;
use super::projection::rebuild_projections_in;
use super::{Vault, invalid};
use crate::StoreError;

// ── Header ─────────────────────────────────────────────────────────

/// File magic.
pub const SNAPSHOT_MAGIC: &[u8; 8] = b"FONDSNP1";
/// Format version.
pub const SNAPSHOT_VERSION: u8 = 1;
/// Header length in bytes.
pub const HEADER_LEN: usize = 60;
/// KDF identifier: Argon2id, version 0x13.
const KDF_ARGON2ID: u8 = 1;
/// The one reviewed KDF profile of v1 (m KiB, t, p).
pub const KDF_PROFILE: (u32, u32, u32) = (65_536, 3, 1);
/// The writer's chunk size.
pub const DEFAULT_CHUNK_SIZE: u32 = 1 << 20;
const MIN_CHUNK_SIZE: u32 = 1 << 16;
const MAX_CHUNK_SIZE: u32 = 1 << 22;
const TAG_LEN: usize = 16;
/// Most chunks a snapshot may have.
const MAX_CHUNKS: u64 = 1 << 32;
/// Largest record body.
const MAX_RECORD: usize = 32 << 20;
/// Passphrase length in Unicode scalar values, after NFC.
pub const MIN_PASSPHRASE_CHARS: usize = 12;
const MAX_PASSPHRASE_CHARS: usize = 1024;
/// BLAKE3 `derive_key` context for the payload key.
pub const PAYLOAD_KEY_CONTEXT: &str = "fond.snapshot.v1 2026-12-05 payload key";
/// Largest integer a record may carry (JSON-safe).
const MAX_SAFE_INT: i64 = (1 << 53) - 1;

/// The cleartext header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotHeader {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
    pub salt: [u8; 16],
    pub stream_nonce: [u8; 16],
    pub chunk_size: u32,
}

impl SnapshotHeader {
    pub fn to_bytes(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[..8].copy_from_slice(SNAPSHOT_MAGIC);
        out[8] = SNAPSHOT_VERSION;
        out[9] = KDF_ARGON2ID;
        // out[10..12] reserved, zero.
        out[12..16].copy_from_slice(&self.m_kib.to_le_bytes());
        out[16..20].copy_from_slice(&self.t.to_le_bytes());
        out[20..24].copy_from_slice(&self.p.to_le_bytes());
        out[24..40].copy_from_slice(&self.salt);
        out[40..56].copy_from_slice(&self.stream_nonce);
        out[56..60].copy_from_slice(&self.chunk_size.to_le_bytes());
        out
    }

    /// Parse and check a header: only the v1 profile and legal chunk sizes
    /// are accepted, before any key derivation.
    pub fn parse(bytes: &[u8; HEADER_LEN]) -> Result<Self, StoreError> {
        if &bytes[..8] != SNAPSHOT_MAGIC {
            return Err(invalid("this file isn't a fond backup"));
        }
        if bytes[8] != SNAPSHOT_VERSION || bytes[9] != KDF_ARGON2ID || bytes[10..12] != [0, 0] {
            return Err(invalid("this backup was made by a newer version of fond"));
        }
        let u32_at =
            |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        let header = Self {
            m_kib: u32_at(12),
            t: u32_at(16),
            p: u32_at(20),
            salt: bytes[24..40].try_into().expect("16 bytes"),
            stream_nonce: bytes[40..56].try_into().expect("16 bytes"),
            chunk_size: u32_at(56),
        };
        if (header.m_kib, header.t, header.p) != KDF_PROFILE {
            return Err(invalid(
                "this backup uses settings this version of fond doesn't support",
            ));
        }
        let c = header.chunk_size;
        if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&c) || !c.is_power_of_two() {
            return Err(invalid(
                "this backup uses settings this version of fond doesn't support",
            ));
        }
        Ok(header)
    }

    fn fresh(chunk_size: u32) -> Result<Self, StoreError> {
        let rng = |e: String| StoreError::Crypto {
            message: format!("the system random generator failed: {e}"),
        };
        Ok(Self {
            m_kib: KDF_PROFILE.0,
            t: KDF_PROFILE.1,
            p: KDF_PROFILE.2,
            salt: <[u8; 16]>::try_generate().map_err(|e| rng(e.to_string()))?,
            stream_nonce: <[u8; 16]>::try_generate().map_err(|e| rng(e.to_string()))?,
            chunk_size,
        })
    }
}

/// One Argon2 derivation at a time (each takes 64 MiB).
static KDF_LOCK: Mutex<()> = Mutex::new(());

/// NFC-normalize and check a passphrase.
pub fn normalize_passphrase(passphrase: &str) -> Result<Zeroizing<String>, StoreError> {
    let nfc: Zeroizing<String> = Zeroizing::new(passphrase.nfc().collect());
    let chars = nfc.chars().count();
    if chars < MIN_PASSPHRASE_CHARS {
        return Err(invalid(format!(
            "the passphrase must be at least {MIN_PASSPHRASE_CHARS} characters"
        )));
    }
    if chars > MAX_PASSPHRASE_CHARS {
        return Err(invalid("the passphrase is too long"));
    }
    Ok(nfc)
}

/// The payload key for a header and an NFC passphrase.
pub fn payload_key(
    passphrase: &str,
    header: &SnapshotHeader,
) -> Result<Zeroizing<[u8; 32]>, StoreError> {
    let params = Params::new(header.m_kib, header.t, header.p, Some(32)).map_err(|e| {
        StoreError::Crypto {
            message: e.to_string(),
        }
    })?;
    let mut k = Zeroizing::new([0u8; 32]);
    {
        let _one = KDF_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(passphrase.as_bytes(), &header.salt, &mut *k)
            .map_err(|e| StoreError::Crypto {
                message: e.to_string(),
            })?;
    }
    Ok(Zeroizing::new(blake3::derive_key(PAYLOAD_KEY_CONTEXT, &*k)))
}

fn damaged() -> StoreError {
    StoreError::Crypto {
        message: "this backup can't be opened: the passphrase is wrong or the file is damaged"
            .into(),
    }
}

fn nonce_aad(
    header: &[u8; HEADER_LEN],
    prefix: &[u8; 16],
    index: u64,
    last: bool,
) -> ([u8; 24], Vec<u8>) {
    let mut nonce = [0u8; 24];
    nonce[..16].copy_from_slice(prefix);
    nonce[16..].copy_from_slice(&index.to_le_bytes());
    let mut aad = Vec::with_capacity(HEADER_LEN + 9);
    aad.extend_from_slice(header);
    aad.extend_from_slice(&index.to_le_bytes());
    aad.push(u8::from(last));
    (nonce, aad)
}

// ── Chunk stream ───────────────────────────────────────────────────

/// Encrypts a plaintext stream into chunks. Every non-final chunk holds
/// exactly `chunk_size` bytes; the final one holds fewer (possibly none).
pub struct ChunkWriter<W: Write> {
    out: W,
    cipher: XChaCha20Poly1305,
    header: [u8; HEADER_LEN],
    prefix: [u8; 16],
    chunk_size: usize,
    buf: Zeroizing<Vec<u8>>,
    index: u64,
}

impl<W: Write> ChunkWriter<W> {
    /// Start a snapshot: writes the header.
    pub fn new(mut out: W, header: &SnapshotHeader, key: &[u8; 32]) -> Result<Self, StoreError> {
        let bytes = header.to_bytes();
        out.write_all(&bytes)?;
        Ok(Self {
            out,
            cipher: XChaCha20Poly1305::new_from_slice(key).map_err(|_| damaged())?,
            header: bytes,
            prefix: header.stream_nonce,
            chunk_size: header.chunk_size as usize,
            buf: Zeroizing::new(Vec::with_capacity(header.chunk_size as usize)),
            index: 0,
        })
    }

    pub fn write_all(&mut self, mut data: &[u8]) -> Result<(), StoreError> {
        while !data.is_empty() {
            // A full chunk is sealed only once more bytes follow, so the
            // final chunk is always shorter than `chunk_size`.
            if self.buf.len() == self.chunk_size {
                self.emit(false)?;
            }
            let take = (self.chunk_size - self.buf.len()).min(data.len());
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
        }
        Ok(())
    }

    /// Seal the rest as the final chunk and return the output.
    pub fn finish(mut self) -> Result<W, StoreError> {
        if self.buf.len() == self.chunk_size {
            self.emit(false)?;
        }
        self.emit(true)?;
        self.out.flush()?;
        Ok(self.out)
    }

    fn emit(&mut self, last: bool) -> Result<(), StoreError> {
        if self.index >= MAX_CHUNKS {
            return Err(StoreError::TooLarge {
                what: "the backup".into(),
                limit: MAX_CHUNKS * self.chunk_size as u64,
            });
        }
        let (nonce, aad) = nonce_aad(&self.header, &self.prefix, self.index, last);
        let ct = self
            .cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &self.buf,
                    aad: &aad,
                },
            )
            .map_err(|_| damaged())?;
        let len = u32::try_from(ct.len()).map_err(|_| damaged())?;
        self.out.write_all(&len.to_le_bytes())?;
        self.out.write_all(&ct)?;
        self.buf.zeroize();
        self.buf.clear();
        self.index += 1;
        Ok(())
    }
}

/// Decrypts a chunk stream, failing closed on any reordering, truncation,
/// appended data, or tampering.
pub struct ChunkReader<R: Read> {
    input: R,
    cipher: XChaCha20Poly1305,
    header: [u8; HEADER_LEN],
    prefix: [u8; 16],
    chunk_size: usize,
    index: u64,
    lookahead: Option<[u8; 4]>,
    done: bool,
    buf: Zeroizing<Vec<u8>>,
    pos: usize,
}

/// Read up to `buf.len()` bytes, retrying short reads; returns how many.
fn read_up_to<R: Read + ?Sized>(r: &mut R, buf: &mut [u8]) -> Result<usize, StoreError> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(n)
}

/// Read and check a snapshot's header (before deriving its key).
pub fn read_snapshot_header(input: &mut dyn Read) -> Result<SnapshotHeader, StoreError> {
    let mut bytes = [0u8; HEADER_LEN];
    if read_up_to(input, &mut bytes)? != HEADER_LEN {
        return Err(invalid("this file isn't a fond backup"));
    }
    SnapshotHeader::parse(&bytes)
}

impl<R: Read> ChunkReader<R> {
    pub fn new(input: R, header: &SnapshotHeader, key: &[u8; 32]) -> Result<Self, StoreError> {
        Ok(Self {
            input,
            cipher: XChaCha20Poly1305::new_from_slice(key).map_err(|_| damaged())?,
            header: header.to_bytes(),
            prefix: header.stream_nonce,
            chunk_size: header.chunk_size as usize,
            index: 0,
            lookahead: None,
            done: false,
            buf: Zeroizing::new(Vec::new()),
            pos: 0,
        })
    }

    /// Decrypt the next chunk into the buffer; `false` after the final one.
    fn next_chunk(&mut self) -> Result<bool, StoreError> {
        if self.done {
            return Ok(false);
        }
        if self.index >= MAX_CHUNKS {
            return Err(damaged());
        }
        let len_bytes = match self.lookahead.take() {
            Some(b) => b,
            None => {
                let mut b = [0u8; 4];
                if read_up_to(&mut self.input, &mut b)? != 4 {
                    return Err(damaged());
                }
                b
            }
        };
        let ct_len = u32::from_le_bytes(len_bytes) as usize;
        if !(TAG_LEN..=self.chunk_size + TAG_LEN).contains(&ct_len) {
            return Err(damaged());
        }
        let mut ct = vec![0u8; ct_len];
        if read_up_to(&mut self.input, &mut ct)? != ct_len {
            return Err(damaged());
        }
        let mut next = [0u8; 4];
        let last = match read_up_to(&mut self.input, &mut next)? {
            0 => true,
            4 => {
                self.lookahead = Some(next);
                false
            }
            _ => return Err(damaged()),
        };
        let (nonce, aad) = nonce_aad(&self.header, &self.prefix, self.index, last);
        let pt = self
            .cipher
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &ct,
                    aad: &aad,
                },
            )
            .map_err(|_| damaged())?;
        let pt = Zeroizing::new(pt);
        // Canonical sizes: full chunks before the last, a short last one.
        if (last && pt.len() >= self.chunk_size) || (!last && pt.len() != self.chunk_size) {
            return Err(damaged());
        }
        self.index += 1;
        self.done = last;
        self.buf.zeroize();
        self.buf = pt;
        self.pos = 0;
        Ok(true)
    }

    /// Fill `out` from the plaintext stream; fails if it ends first.
    pub fn read_exact(&mut self, out: &mut [u8]) -> Result<(), StoreError> {
        let mut n = 0;
        while n < out.len() {
            if self.pos == self.buf.len() && !self.next_chunk()? {
                return Err(damaged());
            }
            let take = (self.buf.len() - self.pos).min(out.len() - n);
            out[n..n + take].copy_from_slice(&self.buf[self.pos..self.pos + take]);
            self.pos += take;
            n += take;
        }
        Ok(())
    }

    /// Whether the plaintext stream is exhausted (reads ahead through empty
    /// chunks, so the final frame and EOF are checked).
    pub fn at_end(&mut self) -> Result<bool, StoreError> {
        while self.pos == self.buf.len() {
            if !self.next_chunk()? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

// ── Records ────────────────────────────────────────────────────────

const REC_MANIFEST: u8 = 1;
const REC_ROW: u8 = 2;
const REC_ASSET: u8 = 3;
const REC_END: u8 = 4;

/// A column's type in the v1 snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Col {
    Text,
    OptText,
    Int,
    OptInt,
    Blob,
}

use Col::{Blob, Int, OptInt, OptText, Text};

/// The v1 tables, in snapshot (and insert) order, with their frozen columns.
/// A table's columns, in order.
type Columns = &'static [(&'static str, Col)];
/// A table: name, columns, and the order rows are written in.
type TableSpec = (&'static str, Columns, &'static str);

const TABLES: &[TableSpec] = &[
    (
        "users",
        &[
            ("id", Text),
            ("scope", Text),
            ("owner", OptText),
            ("name", Text),
            ("deleted", Int),
            ("created_at", Text),
            ("updated_at", Text),
        ],
        "id",
    ),
    (
        "recipes",
        &[
            ("id", Text),
            ("scope", Text),
            ("owner", OptText),
            ("slug", Text),
            ("created_at", Text),
            ("updated_at", Text),
        ],
        "id",
    ),
    (
        "recipe_revisions",
        &[
            ("id", Text),
            ("recipe", Text),
            ("text", Blob),
            ("hlc_w", Int),
            ("hlc_c", Int),
            ("created_at", Text),
        ],
        "id",
    ),
    (
        "recipe_revision_parents",
        &[("rev", Text), ("parent", Text)],
        "rev, parent",
    ),
    (
        "recipe_deletes",
        &[
            ("id", Text),
            ("recipe", Text),
            ("hlc_w", Int),
            ("hlc_c", Int),
        ],
        "id",
    ),
    (
        "recipe_delete_covers",
        &[("del", Text), ("rev", Text)],
        "del, rev",
    ),
    (
        "photo_assets",
        &[
            ("id", Text),
            ("len", Int),
            ("plain_hash", Text),
            ("created_at", Text),
        ],
        "id",
    ),
    (
        "photos",
        &[
            ("id", Text),
            ("scope", Text),
            ("owner", OptText),
            ("recipe", Text),
            ("asset", Text),
            ("pos", Int),
            ("deleted", Int),
            ("deleted_at", OptText),
            ("created_at", Text),
            ("updated_at", Text),
        ],
        "id",
    ),
    (
        "sources",
        &[
            ("id", Text),
            ("scope", Text),
            ("owner", OptText),
            ("recipe", Text),
            ("namespace", Text),
            ("key", Text),
            ("imported", Text),
            ("label", OptText),
            ("deleted", Int),
            ("created_at", Text),
            ("updated_at", Text),
        ],
        "id",
    ),
    (
        "notes",
        &[
            ("id", Text),
            ("scope", Text),
            ("owner", Text),
            ("recipe", Text),
            ("body", Text),
            ("deleted", Int),
            ("created_at", Text),
            ("updated_at", Text),
        ],
        "id",
    ),
    (
        "ratings",
        &[
            ("id", Text),
            ("scope", Text),
            ("owner", Text),
            ("recipe", Text),
            ("score", Int),
            ("deleted", Int),
            ("created_at", Text),
            ("updated_at", Text),
        ],
        "id",
    ),
    (
        "cook_logs",
        &[
            ("id", Text),
            ("scope", Text),
            ("owner", Text),
            ("recipe", Text),
            ("started", Text),
            ("finished", Text),
            ("steps_done", OptInt),
            ("steps_total", OptInt),
            ("notes", OptText),
            ("deleted", Int),
            ("created_at", Text),
            ("updated_at", Text),
        ],
        "id",
    ),
    (
        "diets",
        &[
            ("id", Text),
            ("scope", Text),
            ("owner", Text),
            ("kind", Text),
            ("value", Text),
            ("deleted", Int),
            ("created_at", Text),
            ("updated_at", Text),
        ],
        "id",
    ),
    (
        "pantry_items",
        &[
            ("id", Text),
            ("scope", Text),
            ("owner", OptText),
            ("name", Text),
            ("present", Int),
            ("qty", OptText),
            ("unit", OptText),
            ("par", OptText),
            ("expiry", OptText),
            ("deleted", Int),
            ("created_at", Text),
            ("updated_at", Text),
        ],
        "id",
    ),
    (
        "grocery_lists",
        &[
            ("id", Text),
            ("scope", Text),
            ("owner", OptText),
            ("name", Text),
            ("deleted", Int),
            ("created_at", Text),
            ("updated_at", Text),
        ],
        "id",
    ),
    (
        "grocery_items",
        &[
            ("id", Text),
            ("scope", Text),
            ("owner", OptText),
            ("list", Text),
            ("name", Text),
            ("checked", Int),
            ("qty", OptText),
            ("unit", OptText),
            ("aisle", OptText),
            ("recipe", OptText),
            ("deleted", Int),
            ("created_at", Text),
            ("updated_at", Text),
        ],
        "id",
    ),
    (
        "meal_plans",
        &[
            ("id", Text),
            ("scope", Text),
            ("owner", OptText),
            ("name", Text),
            ("start", OptText),
            ("deleted", Int),
            ("created_at", Text),
            ("updated_at", Text),
        ],
        "id",
    ),
    (
        "meal_entries",
        &[
            ("id", Text),
            ("scope", Text),
            ("owner", OptText),
            ("plan", Text),
            ("date", Text),
            ("meal", Text),
            ("recipe", Text),
            ("deleted", Int),
            ("created_at", Text),
            ("updated_at", Text),
        ],
        "id",
    ),
    (
        "outbox",
        &[
            ("txn", Int),
            ("created_ms", Int),
            ("op_count", Int),
            ("draft_len", Int),
        ],
        "txn",
    ),
    (
        "ops",
        &[
            ("id", Text),
            ("txn", OptInt),
            ("idx", Int),
            ("entity", Text),
            ("eid", Text),
            ("op", Text),
            ("hlc_w", Int),
            ("hlc_c", Int),
            ("draft", Blob),
        ],
        "id",
    ),
];

/// What a snapshot holds (and a restore brought back).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SnapshotSummary {
    /// Rows per table.
    pub rows: BTreeMap<String, u64>,
    pub assets: u64,
    pub asset_bytes: u64,
    /// When the snapshot was made (ADR-025 `time`).
    pub created: String,
}

impl SnapshotSummary {
    pub fn count(&self, table: &str) -> u64 {
        self.rows.get(table).copied().unwrap_or(0)
    }
}

fn to_json(value: SqlValue, col: Col) -> Result<Value, StoreError> {
    Ok(match (value, col) {
        (SqlValue::Null, OptText | OptInt) => Value::Null,
        (SqlValue::Text(s), Text | OptText) => Value::String(s),
        (SqlValue::Integer(n), Int | OptInt) if (-MAX_SAFE_INT..=MAX_SAFE_INT).contains(&n) => {
            Value::from(n)
        }
        (SqlValue::Blob(b), Blob) => serde_json::json!({ "b64": B64.encode(b) }),
        // `recipe_revisions.text` written as TEXT by an older path is still
        // carried as its exact bytes.
        (SqlValue::Text(s), Blob) => serde_json::json!({ "b64": B64.encode(s.as_bytes()) }),
        _ => {
            return Err(invalid(
                "a value in the library doesn't fit the backup format",
            ));
        }
    })
}

fn from_json(value: &Value, col: Col) -> Result<SqlValue, StoreError> {
    let bad = || damaged_record();
    Ok(match (value, col) {
        (Value::Null, OptText | OptInt) => SqlValue::Null,
        (Value::String(s), Text | OptText) => SqlValue::Text(s.clone()),
        (Value::Number(n), Int | OptInt) => {
            let n = n.as_i64().ok_or_else(bad)?;
            if !(-MAX_SAFE_INT..=MAX_SAFE_INT).contains(&n) {
                return Err(bad());
            }
            SqlValue::Integer(n)
        }
        (Value::Object(map), Blob) if map.len() == 1 => {
            let s = map.get("b64").and_then(Value::as_str).ok_or_else(bad)?;
            SqlValue::Blob(B64.decode(s).map_err(|_| bad())?)
        }
        _ => return Err(bad()),
    })
}

fn damaged_record() -> StoreError {
    invalid("this backup's contents aren't valid")
}

/// Writes records into a chunk stream.
struct RecordWriter<W: Write> {
    chunks: ChunkWriter<W>,
}

impl<W: Write> RecordWriter<W> {
    fn record(&mut self, kind: u8, body: &[u8]) -> Result<(), StoreError> {
        if body.len() > MAX_RECORD {
            return Err(StoreError::TooLarge {
                what: "a backup record".into(),
                limit: MAX_RECORD as u64,
            });
        }
        let mut head = [0u8; 5];
        head[0] = kind;
        head[1..].copy_from_slice(&(body.len() as u32).to_le_bytes());
        self.chunks.write_all(&head)?;
        self.chunks.write_all(body)
    }

    fn json(&mut self, kind: u8, value: &Value) -> Result<(), StoreError> {
        let body = Zeroizing::new(serde_json::to_vec(value).map_err(|_| damaged_record())?);
        self.record(kind, &body)
    }
}

/// Reads records from a chunk stream.
struct RecordReader<R: Read> {
    chunks: ChunkReader<R>,
}

impl<R: Read> RecordReader<R> {
    fn next(&mut self) -> Result<(u8, Zeroizing<Vec<u8>>), StoreError> {
        let mut head = [0u8; 5];
        self.chunks.read_exact(&mut head)?;
        let len = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
        if len > MAX_RECORD {
            return Err(damaged_record());
        }
        let mut body = Zeroizing::new(vec![0u8; len]);
        self.chunks.read_exact(&mut body)?;
        Ok((head[0], body))
    }
}

/// Parse JSON, refusing duplicate object keys anywhere.
fn parse_json(bytes: &[u8]) -> Result<Value, StoreError> {
    struct Strict(Value);
    impl<'de> serde::Deserialize<'de> for Strict {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> serde::de::Visitor<'de> for V {
                type Value = Value;
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("JSON")
                }
                fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
                    Ok(Value::Bool(v))
                }
                fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
                    Ok(Value::from(v))
                }
                fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
                    Ok(Value::from(v))
                }
                fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Value, E> {
                    Err(E::custom("fractions are not allowed"))
                }
                fn visit_str<E>(self, v: &str) -> Result<Value, E> {
                    Ok(Value::String(v.to_string()))
                }
                fn visit_string<E>(self, v: String) -> Result<Value, E> {
                    Ok(Value::String(v))
                }
                fn visit_unit<E>(self) -> Result<Value, E> {
                    Ok(Value::Null)
                }
                fn visit_seq<A: serde::de::SeqAccess<'de>>(
                    self,
                    mut a: A,
                ) -> Result<Value, A::Error> {
                    let mut out = Vec::new();
                    while let Some(Strict(v)) = a.next_element()? {
                        out.push(v);
                    }
                    Ok(Value::Array(out))
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    mut a: A,
                ) -> Result<Value, A::Error> {
                    let mut out = serde_json::Map::new();
                    while let Some(k) = a.next_key::<String>()? {
                        let Strict(v) = a.next_value()?;
                        if out.insert(k, v).is_some() {
                            return Err(serde::de::Error::custom("duplicate key"));
                        }
                    }
                    Ok(Value::Object(out))
                }
            }
            d.deserialize_any(V).map(Strict)
        }
    }
    serde_json::from_slice::<Strict>(bytes)
        .map(|s| s.0)
        .map_err(|_| damaged_record())
}

fn manifest(created: &str, app: &str, owner: Option<&str>) -> Value {
    let tables: serde_json::Map<String, Value> = TABLES
        .iter()
        .map(|(name, cols, _)| {
            (
                (*name).to_string(),
                Value::Array(
                    cols.iter()
                        .map(|(c, _)| Value::String((*c).into()))
                        .collect(),
                ),
            )
        })
        .collect();
    serde_json::json!({
        "format": "fond-snapshot",
        "version": 1,
        "vault_format": 1,
        "created": created,
        "app": app,
        "owner_user": owner,
        "tables": tables,
    })
}

// ── Writing ────────────────────────────────────────────────────────

/// Snapshot parameters for tests and vectors (salt, nonce, chunk size).
#[derive(Debug, Clone)]
pub struct SnapshotParams {
    pub header: SnapshotHeader,
    pub created: String,
}

impl Vault {
    /// Write an encrypted snapshot of every authored row and photo to `out`,
    /// from one consistent read. `cancelled` is checked between records.
    pub fn write_snapshot(
        &self,
        out: &mut dyn Write,
        passphrase: &str,
        app: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<SnapshotSummary, StoreError> {
        let params = SnapshotParams {
            header: SnapshotHeader::fresh(DEFAULT_CHUNK_SIZE)?,
            created: super::time_text(self.now_ms()),
        };
        self.write_snapshot_with(out, passphrase, app, &params, cancelled)
    }

    /// [`Vault::write_snapshot`] with fixed parameters (vectors).
    pub fn write_snapshot_with(
        &self,
        out: &mut dyn Write,
        passphrase: &str,
        app: &str,
        params: &SnapshotParams,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<SnapshotSummary, StoreError> {
        let passphrase = normalize_passphrase(passphrase)?;
        let key = payload_key(&passphrase, &params.header)?;
        drop(passphrase);
        // One read transaction: every record comes from the same state.
        let tx = self.conn().unchecked_transaction()?;
        let owner = self.owner()?.map(uuid_text);
        let mut w = RecordWriter {
            chunks: ChunkWriter::new(out, &params.header, &key)?,
        };
        w.json(
            REC_MANIFEST,
            &manifest(&params.created, app, owner.as_deref()),
        )?;
        let mut summary = SnapshotSummary {
            created: params.created.clone(),
            ..Default::default()
        };
        for (table, cols, order) in TABLES {
            let names: Vec<String> = cols.iter().map(|(c, _)| format!("\"{c}\"")).collect();
            let sql = format!("SELECT {} FROM {table} ORDER BY {order}", names.join(", "));
            let mut stmt = tx.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            let mut n = 0u64;
            while let Some(r) = rows.next()? {
                if cancelled() {
                    return Err(StoreError::Cancelled);
                }
                let mut values = Vec::with_capacity(cols.len());
                for (i, (_, col)) in cols.iter().enumerate() {
                    values.push(to_json(r.get::<_, SqlValue>(i)?, *col)?);
                }
                w.json(
                    REC_ROW,
                    &Value::Array(vec![Value::String((*table).into()), Value::Array(values)]),
                )?;
                n += 1;
            }
            summary.rows.insert((*table).to_string(), n);
        }
        let mut stmt = tx.prepare("SELECT asset, bytes FROM photo_asset_bytes ORDER BY asset")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            if cancelled() {
                return Err(StoreError::Cancelled);
            }
            let id: String = r.get(0)?;
            let id = parse_uuid(&id).ok_or_else(damaged_record)?;
            let bytes: Vec<u8> = r.get(1)?;
            let mut body = Vec::with_capacity(16 + bytes.len());
            body.extend_from_slice(id.as_bytes());
            body.extend_from_slice(&bytes);
            w.record(REC_ASSET, &body)?;
            summary.assets += 1;
            summary.asset_bytes += bytes.len() as u64;
        }
        w.json(
            REC_END,
            &serde_json::json!({
                "rows": summary.rows,
                "assets": summary.assets,
                "asset_bytes": summary.asset_bytes,
            }),
        )?;
        w.chunks.finish()?;
        drop(rows);
        drop(stmt);
        tx.finish()?;
        Ok(summary)
    }

    // ── Restoring ──────────────────────────────────────────────────

    /// Restore a snapshot into this vault, which must be freshly created and
    /// never written. Everything happens in one transaction that commits only
    /// after the whole stream authenticated to its end and every check
    /// passed; otherwise nothing is written. The restored vault is
    /// disconnected from sync and marked as a restored lineage.
    pub fn restore_snapshot(
        &self,
        input: &mut dyn Read,
        passphrase: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<SnapshotSummary, StoreError> {
        let header = read_snapshot_header(input)?;
        let passphrase = normalize_passphrase(passphrase)?;
        let key = payload_key(&passphrase, &header)?;
        drop(passphrase);
        let mut r = RecordReader {
            chunks: ChunkReader::new(input, &header, &key)?,
        };
        let conn = self.conn();
        let tx = conn.unchecked_transaction()?;
        require_fresh(&tx)?;

        // Manifest.
        let (kind, body) = r.next()?;
        if kind != REC_MANIFEST {
            return Err(damaged_record());
        }
        let m = parse_json(&body)?;
        if m.get("format") != Some(&Value::from("fond-snapshot"))
            || m.get("version") != Some(&Value::from(1))
            || m.get("vault_format") != Some(&Value::from(1))
            || m.get("tables") != manifest("", "", None).get("tables")
        {
            return Err(invalid(
                "this backup was made by a different version of fond",
            ));
        }
        let created = m
            .get("created")
            .and_then(Value::as_str)
            .ok_or_else(damaged_record)?
            .to_string();
        let owner = match m.get("owner_user") {
            Some(Value::Null) | None => None,
            Some(Value::String(s)) => Some(parse_uuid(s).ok_or_else(damaged_record)?),
            _ => return Err(damaged_record()),
        };

        let specs: HashMap<&str, (usize, Columns)> = TABLES
            .iter()
            .enumerate()
            .map(|(i, (t, c, _))| (*t, (i, *c)))
            .collect();
        let mut inserts: HashMap<&str, String> = HashMap::new();
        let mut summary = SnapshotSummary {
            created,
            ..Default::default()
        };
        let mut last_table = 0usize;
        let mut assets_started = false;
        let mut seen_assets: HashSet<Uuid> = HashSet::new();
        let end = loop {
            if cancelled() {
                return Err(StoreError::Cancelled);
            }
            let (kind, body) = r.next()?;
            match kind {
                REC_ROW if !assets_started => {
                    let v = parse_json(&body)?;
                    let arr = v
                        .as_array()
                        .filter(|a| a.len() == 2)
                        .ok_or_else(damaged_record)?;
                    let table = arr[0].as_str().ok_or_else(damaged_record)?;
                    let (index, cols) = *specs.get(table).ok_or_else(damaged_record)?;
                    // Tables arrive in their fixed order.
                    if index < last_table {
                        return Err(damaged_record());
                    }
                    last_table = index;
                    let values = arr[1]
                        .as_array()
                        .filter(|a| a.len() == cols.len())
                        .ok_or_else(damaged_record)?;
                    let row: Vec<SqlValue> = values
                        .iter()
                        .zip(cols.iter())
                        .map(|(v, (_, c))| from_json(v, *c))
                        .collect::<Result<_, _>>()?;
                    let name = TABLES[index].0;
                    let sql = inserts.entry(name).or_insert_with(|| {
                        let names: Vec<String> =
                            cols.iter().map(|(c, _)| format!("\"{c}\"")).collect();
                        let marks: Vec<String> =
                            (1..=cols.len()).map(|i| format!("?{i}")).collect();
                        format!(
                            "INSERT INTO {name} ({}) VALUES ({})",
                            names.join(", "),
                            marks.join(", ")
                        )
                    });
                    tx.execute(sql, params_from_iter(row))
                        .map_err(|_| damaged_record())?;
                    *summary.rows.entry(table.to_string()).or_default() += 1;
                }
                REC_ASSET => {
                    assets_started = true;
                    if body.len() < 16 {
                        return Err(damaged_record());
                    }
                    let id = Uuid::from_slice(&body[..16]).map_err(|_| damaged_record())?;
                    if !seen_assets.insert(id) {
                        return Err(damaged_record());
                    }
                    let bytes = &body[16..];
                    let meta: Option<(i64, String)> = tx
                        .query_row(
                            "SELECT len, plain_hash FROM photo_assets WHERE id = ?1",
                            [uuid_text(id)],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?;
                    let (len, hash) = meta.ok_or_else(damaged_record)?;
                    if len != bytes.len() as i64 || hash != blake3::hash(bytes).to_hex().as_str() {
                        return Err(damaged_record());
                    }
                    tx.execute(
                        "INSERT INTO photo_asset_bytes (asset, bytes) VALUES (?1, ?2)",
                        rusqlite::params![uuid_text(id), bytes],
                    )?;
                    summary.assets += 1;
                    summary.asset_bytes += bytes.len() as u64;
                }
                REC_END => break parse_json(&body)?,
                _ => return Err(damaged_record()),
            }
        };
        // END is last: the stream must end exactly here (final frame + EOF).
        if !r.chunks.at_end()? {
            return Err(damaged_record());
        }
        let expect = serde_json::json!({
            "rows": TABLES.iter().map(|(t, _, _)| ((*t).to_string(), Value::from(summary.count(t)))).collect::<serde_json::Map<_, _>>(),
            "assets": summary.assets,
            "asset_bytes": summary.asset_bytes,
        });
        if end != expect {
            return Err(damaged_record());
        }
        for (t, _, _) in TABLES {
            summary.rows.entry((*t).to_string()).or_insert(0);
        }

        validate(&tx, owner)?;
        // Device state for a restored library.
        if let Some(owner) = owner {
            tx.execute(
                "INSERT INTO vault_meta (key, value) VALUES ('owner_user', ?1)",
                [uuid_text(owner)],
            )?;
        }
        let (w, c): (i64, i64) = tx
            .query_row(
                "SELECT hlc_w, hlc_c FROM (SELECT hlc_w, hlc_c FROM ops \
                 UNION ALL SELECT hlc_w, hlc_c FROM recipe_revisions \
                 UNION ALL SELECT hlc_w, hlc_c FROM recipe_deletes) \
                 ORDER BY hlc_w DESC, hlc_c DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .unwrap_or((0, 0));
        tx.execute("UPDATE hlc_state SET w = ?1, c = ?2 WHERE id = 1", [w, c])?;
        for (k, v) in [
            ("sync_opt_in", "0"),
            ("lineage", "restored-snapshot"),
            ("restored_from", summary.created.as_str()),
        ] {
            tx.execute(
                "INSERT INTO vault_meta (key, value) VALUES (?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [k, v],
            )?;
        }
        rebuild_projections_in(self, &tx, cancelled)?;
        let fk: Option<String> = tx
            .query_row("PRAGMA foreign_key_check", [], |r| r.get(0))
            .optional()?;
        if fk.is_some() {
            return Err(damaged_record());
        }
        let ok: String = tx.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if ok != "ok" {
            return Err(damaged_record());
        }
        if cancelled() {
            return Err(StoreError::Cancelled);
        }
        // The projection was just rebuilt by this build (#265).
        super::projection::mark_current_in(&tx)?;
        tx.commit()?;
        Ok(summary)
    }
}

/// A restore target must never have been written.
pub(crate) fn require_fresh(conn: &Connection) -> Result<(), StoreError> {
    let mut any = false;
    for (t, _, _) in TABLES {
        any |= conn.query_row(&format!("SELECT EXISTS (SELECT 1 FROM {t})"), [], |r| {
            r.get::<_, bool>(0)
        })?;
    }
    any |= conn.query_row("SELECT EXISTS (SELECT 1 FROM photo_asset_bytes)", [], |r| {
        r.get::<_, bool>(0)
    })?;
    let owner: Option<String> = conn
        .query_row(
            "SELECT value FROM vault_meta WHERE key = 'owner_user'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let hlc: (i64, i64) = conn.query_row("SELECT w, c FROM hlc_state WHERE id = 1", [], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?;
    if any || owner.is_some() || hlc != (0, 0) {
        return Err(invalid(
            "a backup can only be restored into a new, empty library",
        ));
    }
    Ok(())
}

fn exists(conn: &Connection, sql: &str) -> Result<bool, StoreError> {
    Ok(conn.query_row(sql, [], |r| r.get::<_, bool>(0))?)
}

/// Domain checks a valid SQLite file can still fail (ADR-025 invariants).
fn validate(conn: &Connection, owner: Option<Uuid>) -> Result<(), StoreError> {
    let bad = |what: &str| invalid(format!("this backup's contents aren't consistent ({what})"));
    // Every ID column holds a canonical UUID.
    for (table, cols, _) in TABLES {
        for (col, ty) in cols.iter() {
            let is_id = matches!(
                *col,
                "id" | "recipe"
                    | "asset"
                    | "owner"
                    | "rev"
                    | "parent"
                    | "del"
                    | "list"
                    | "plan"
                    | "eid"
            );
            if !is_id || !matches!(ty, Text | OptText) || (*table == "ops" && *col == "eid") {
                continue;
            }
            let mut stmt = conn.prepare(&format!(
                "SELECT \"{col}\" FROM {table} WHERE \"{col}\" IS NOT NULL"
            ))?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let v: String = r.get(0)?;
                if parse_uuid(&v).is_none() {
                    return Err(bad("an ID isn't canonical"));
                }
            }
        }
    }
    // Revision graph: parents and covers in the same recipe, acyclic.
    if exists(
        conn,
        "SELECT EXISTS (SELECT 1 FROM recipe_revision_parents p \
        JOIN recipe_revisions a ON a.id = p.rev JOIN recipe_revisions b ON b.id = p.parent \
        WHERE a.recipe != b.recipe OR p.rev = p.parent)",
    )? {
        return Err(bad("a revision's parent belongs to another recipe"));
    }
    if exists(
        conn,
        "SELECT EXISTS (SELECT 1 FROM recipe_delete_covers c \
        JOIN recipe_deletes d ON d.id = c.del JOIN recipe_revisions r ON r.id = c.rev \
        WHERE d.recipe != r.recipe)",
    )? {
        return Err(bad("a delete covers another recipe"));
    }
    if exists(
        conn,
        "WITH RECURSIVE walk(start, node, depth) AS ( \
            SELECT rev, parent, 1 FROM recipe_revision_parents \
            UNION SELECT w.start, p.parent, w.depth + 1 FROM walk w \
            JOIN recipe_revision_parents p ON p.rev = w.node WHERE w.depth < 100000) \
        SELECT EXISTS (SELECT 1 FROM walk WHERE start = node)",
    )? {
        return Err(bad("the revision history has a cycle"));
    }
    // A recipe's own rows reference an existing recipe. Household rows
    // (grocery items, meal entries) only name a recipe, which may not be here
    // (an export's hidden recipe, or one sync hasn't delivered).
    for (table, col) in [
        ("photos", "recipe"),
        ("sources", "recipe"),
        ("notes", "recipe"),
        ("ratings", "recipe"),
        ("cook_logs", "recipe"),
    ] {
        if exists(
            conn,
            &format!(
                "SELECT EXISTS (SELECT 1 FROM {table} x WHERE x.{col} IS NOT NULL \
             AND NOT EXISTS (SELECT 1 FROM recipes r WHERE r.id = x.{col}))"
            ),
        )? {
            return Err(bad("a record refers to a missing recipe"));
        }
    }
    if exists(
        conn,
        "SELECT EXISTS (SELECT 1 FROM grocery_items i WHERE NOT EXISTS \
        (SELECT 1 FROM grocery_lists l WHERE l.id = i.list))",
    )? || exists(
        conn,
        "SELECT EXISTS (SELECT 1 FROM meal_entries e WHERE NOT EXISTS \
        (SELECT 1 FROM meal_plans p WHERE p.id = e.plan))",
    )? {
        return Err(bad("an item refers to a missing list or plan"));
    }
    // Every recipe has at least one revision.
    if exists(
        conn,
        "SELECT EXISTS (SELECT 1 FROM recipes r WHERE NOT EXISTS \
        (SELECT 1 FROM recipe_revisions v WHERE v.recipe = r.id))",
    )? {
        return Err(bad("a recipe has no text"));
    }
    // Ratings sit in their derived slots.
    let ratings: Vec<(String, String, String)> = conn
        .prepare("SELECT id, recipe, owner FROM ratings")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    for (id, recipe, owner) in ratings {
        if uuid_text(derive_eid(&["rating", &recipe, &owner])) != id {
            return Err(bad("a rating isn't in its slot"));
        }
    }
    // The owner, when there is one, is a user.
    match owner {
        Some(o) => {
            let found: bool = conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM users WHERE id = ?1)",
                [uuid_text(o)],
                |r| r.get(0),
            )?;
            if !found {
                return Err(bad("the library's owner is missing"));
            }
        }
        None => {
            if exists(conn, "SELECT EXISTS (SELECT 1 FROM users)")? {
                return Err(bad("the library's owner is missing"));
            }
        }
    }
    // Ops: canonical drafts matching their columns; outbox counts match.
    let mut stmt = conn.prepare("SELECT id, entity, eid, op, hlc_w, hlc_c, draft FROM ops")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let (id, entity, eid, op): (String, String, String, String) =
            (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
        let (w, c): (i64, i64) = (r.get(4)?, r.get(5)?);
        let draft: Vec<u8> = r.get(6)?;
        if parse_uuid(&id).is_none()
            || !(0..=MAX_SAFE_INT).contains(&w)
            || !(0..=65_535).contains(&c)
        {
            return Err(bad("an op is malformed"));
        }
        let v: Value = serde_json::from_slice(&draft).map_err(|_| bad("an op is malformed"))?;
        let canonical = Json::from_value(&v)
            .map(|j| j.to_canonical())
            .ok_or_else(|| bad("an op is malformed"))?;
        if canonical != draft
            || v.get("entity").and_then(Value::as_str) != Some(entity.as_str())
            || v.get("eid").and_then(Value::as_str) != Some(eid.as_str())
            || v.get("op").and_then(Value::as_str) != Some(op.as_str())
            || v.get("id").and_then(Value::as_str) != Some(id.as_str())
            || v["hlc"]["w"].as_i64() != Some(w)
            || v["hlc"]["c"].as_i64() != Some(c)
        {
            return Err(bad("an op doesn't match its record"));
        }
    }
    if exists(
        conn,
        "SELECT EXISTS (SELECT 1 FROM outbox o WHERE o.op_count != \
        (SELECT count(*) FROM ops p WHERE p.txn = o.txn) OR o.draft_len != \
        (SELECT coalesce(sum(length(p.draft)), 0) FROM ops p WHERE p.txn = o.txn))",
    )? {
        return Err(bad("a change's op count doesn't match"));
    }
    // Each revision and delete is its op: same ID, kind, recipe, and clock.
    for (table, op) in [("recipe_revisions", "rev"), ("recipe_deletes", "del")] {
        if exists(
            conn,
            &format!(
                "SELECT EXISTS (SELECT 1 FROM {table} x WHERE NOT EXISTS (SELECT 1 FROM ops o \
                 WHERE o.id = x.id AND o.op = '{op}' AND o.entity = 'recipe' AND o.eid = x.recipe \
                 AND o.hlc_w = x.hlc_w AND o.hlc_c = x.hlc_c))"
            ),
        )? {
            return Err(bad("a recipe version doesn't match its change"));
        }
    }
    // Revision and delete HLCs are in range.
    if exists(
        conn,
        &format!(
            "SELECT EXISTS (SELECT 1 FROM recipe_revisions WHERE hlc_w < 0 OR hlc_w > {MAX_SAFE_INT} \
        OR hlc_c < 0 OR hlc_c > 65535) OR EXISTS (SELECT 1 FROM recipe_deletes WHERE hlc_w < 0 \
        OR hlc_w > {MAX_SAFE_INT} OR hlc_c < 0 OR hlc_c > 65535)"
        ),
    )? {
        return Err(bad("a clock value is out of range"));
    }
    // Revision text is valid UTF-8 (the exact Cooklang bytes).
    let mut stmt = conn.prepare("SELECT text FROM recipe_revisions")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let text: Vec<u8> = match r.get::<_, SqlValue>(0)? {
            SqlValue::Blob(b) => b,
            SqlValue::Text(s) => s.into_bytes(),
            _ => return Err(bad("a recipe's text is missing")),
        };
        if std::str::from_utf8(&text).is_err() {
            return Err(bad("a recipe's text isn't UTF-8"));
        }
    }
    Ok(())
}

/// Write the record stream of a snapshot from parts (tests only: builds
/// authenticated but invalid snapshots).
#[cfg(test)]
pub(crate) fn write_raw_snapshot(
    out: &mut dyn Write,
    passphrase: &str,
    header: &SnapshotHeader,
    records: &[(u8, Vec<u8>)],
) -> Result<(), StoreError> {
    let key = payload_key(&normalize_passphrase(passphrase)?, header)?;
    let mut w = RecordWriter {
        chunks: ChunkWriter::new(out, header, &key)?,
    };
    for (kind, body) in records {
        w.record(*kind, body)?;
    }
    w.chunks.finish()?;
    Ok(())
}

#[cfg(test)]
pub(crate) const RECORD_KINDS: (u8, u8, u8, u8) = (REC_MANIFEST, REC_ROW, REC_ASSET, REC_END);

#[cfg(test)]
pub(crate) fn test_manifest(owner: Option<&str>) -> Value {
    manifest("2026-12-05T00:00:00Z", "test", owner)
}
