//! The record envelope (ADR-025 §5.1–5.2).
//!
//! ```text
//! prelude   = "FSE1" | version u8 = 1 | suite u8 = 1 | kind u8 | generation u32 | nonce[24]
//! aad       = prelude | library_id[16] | name_len u8 | name
//! plaintext = body_len u32 | body | zero padding to the kind's bucket
//! record    = prelude | XChaCha20-Poly1305(key, nonce, aad, plaintext)
//! ```
//!
//! [`open`] runs the receiver checks in the ADR's order and stops at the
//! first failure, classifying it as the ADR requires: an unknown version or a
//! newer body is [`OpenError::Unsupported`]; any other failure up to and
//! including authentication (step 7) is [`OpenError::Unreadable`] (it can't be
//! attributed to a stream); a failure after authentication (steps 8–9) is
//! [`OpenError::Attributed`].

use chacha20poly1305::aead::{Aead, Generate, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde_json::Value;
use uuid::Uuid;

use crate::keys::{DerivedKeys, record_name};
use crate::{RandomUnavailable, json};

pub const MAGIC: &[u8; 4] = b"FSE1";
pub const PRELUDE_LEN: usize = 35;
pub const TAG_LEN: usize = 16;
pub const VERSION: u8 = 1;
pub const SUITE: u8 = 1;
/// The newest body `v` this build reads.
pub const BODY_VERSION: u64 = 1;

/// The record kind, fixed by the CloudKit record type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `H`: the library header.
    Header = 1,
    /// `E`: an op batch.
    Batch = 2,
    /// `D`: a stream head.
    Head = 3,
    /// `A`: an asset.
    Asset = 4,
}

impl Kind {
    pub fn bucket(self) -> usize {
        if self == Kind::Asset { 65_536 } else { 256 }
    }

    pub fn max_body(self) -> usize {
        match self {
            Kind::Batch => 512 * 1024,
            Kind::Asset => 32 * 1024 * 1024,
            Kind::Header | Kind::Head => 4 * 1024,
        }
    }

    /// Largest record of this kind.
    pub fn max_record(self) -> usize {
        PRELUDE_LEN + padded_len(self.max_body(), self.bucket()) + TAG_LEN
    }
}

/// `4 + body_len` rounded up to the bucket.
pub fn padded_len(body_len: usize, bucket: usize) -> usize {
    (4 + body_len).div_ceil(bucket) * bucket
}

/// Where a check failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Size,
    Magic,
    Kind,
    Generation,
    AssetName,
    AssetHash,
    Authentication,
    Cap,
    Length,
    Padding,
    Json,
    NonCanonical,
    NameBinding,
    HeaderBinding,
    AssetLength,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OpenError {
    /// A newer version, suite, or body: keep it and pause until updated (R-17).
    #[error("written by a newer version of fond")]
    Unsupported,
    /// Can't be attributed to a stream: skip and report, never apply.
    #[error("unreadable record ({0:?})")]
    Unreadable(Stage),
    /// Authenticated but invalid: pause its stream (or all sync, for `h`).
    #[error("invalid record ({0:?})")]
    Attributed(Stage),
}

/// An asset reference from an applied op (§6.2).
#[derive(Clone)]
pub struct AssetRef {
    pub id: Uuid,
    pub hash: [u8; 32],
    pub len: u64,
    pub cek: zeroize::Zeroizing<[u8; 32]>,
}

/// What the receiver expects of the record.
pub struct Expect<'a> {
    pub library_id: Uuid,
    pub generation: u32,
    pub keys: &'a DerivedKeys,
    /// Required for [`Kind::Asset`].
    pub asset: Option<&'a AssetRef>,
}

/// An opened record: its body, and the parsed JSON for kinds 1–3.
#[derive(Debug, Clone, PartialEq)]
pub struct Opened {
    pub body: Vec<u8>,
    pub json: Option<Value>,
}

fn aad(prelude: &[u8], library_id: &Uuid, name: &str) -> Option<Vec<u8>> {
    let len = u8::try_from(name.len()).ok()?;
    let mut a = Vec::with_capacity(prelude.len() + 17 + name.len());
    a.extend_from_slice(prelude);
    a.extend_from_slice(library_id.as_bytes());
    a.push(len);
    a.extend_from_slice(name.as_bytes());
    Some(a)
}

/// Step 1, before downloading or allocating more.
pub fn preflight(kind: Kind, len: usize) -> Result<(), OpenError> {
    if len < PRELUDE_LEN + TAG_LEN || len > kind.max_record() {
        return Err(OpenError::Unreadable(Stage::Size));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SealError {
    #[error(transparent)]
    Random(#[from] RandomUnavailable),
    #[error("the body is too large for this record kind")]
    TooLarge,
    #[error("the record name is too long")]
    Name,
}

/// Seal `body` with a fresh random nonce.
pub fn seal(
    kind: Kind,
    generation: u32,
    library_id: Uuid,
    name: &str,
    key: &[u8; 32],
    body: &[u8],
) -> Result<Vec<u8>, SealError> {
    let nonce = <[u8; 24]>::try_generate().map_err(|_| RandomUnavailable)?;
    seal_with_nonce(kind, generation, library_id, name, key, &nonce, body)
}

/// Seal with a given nonce (vectors only; production uses [`seal`]).
pub fn seal_with_nonce(
    kind: Kind,
    generation: u32,
    library_id: Uuid,
    name: &str,
    key: &[u8; 32],
    nonce: &[u8; 24],
    body: &[u8],
) -> Result<Vec<u8>, SealError> {
    if body.len() > kind.max_body() {
        return Err(SealError::TooLarge);
    }
    let mut prelude = Vec::with_capacity(PRELUDE_LEN);
    prelude.extend_from_slice(MAGIC);
    prelude.extend_from_slice(&[VERSION, SUITE, kind as u8]);
    prelude.extend_from_slice(&generation.to_be_bytes());
    prelude.extend_from_slice(nonce);
    let aad = aad(&prelude, &library_id, name).ok_or(SealError::Name)?;
    let mut pt = zeroize::Zeroizing::new(Vec::with_capacity(padded_len(body.len(), kind.bucket())));
    pt.extend_from_slice(&(body.len() as u32).to_be_bytes());
    pt.extend_from_slice(body);
    pt.resize(padded_len(body.len(), kind.bucket()), 0);
    let ct = XChaCha20Poly1305::new(key.into())
        .encrypt(
            &XNonce::from(*nonce),
            Payload {
                msg: &pt,
                aad: &aad,
            },
        )
        .expect("XChaCha20-Poly1305 sealing can't fail for these sizes");
    prelude.extend_from_slice(&ct);
    Ok(prelude)
}

/// Open a record under its actual `name`, with every check of §5.2 in order.
pub fn open(
    kind: Kind,
    name: &str,
    record: &[u8],
    expect: &Expect<'_>,
) -> Result<Opened, OpenError> {
    use OpenError::{Attributed, Unreadable, Unsupported};
    // 1. Size.
    preflight(kind, record.len())?;
    let prelude = &record[..PRELUDE_LEN];
    // 2. Magic.
    if &prelude[..4] != MAGIC {
        return Err(Unreadable(Stage::Magic));
    }
    // 3. Version and suite.
    if prelude[4] != VERSION || prelude[5] != SUITE {
        return Err(Unsupported);
    }
    // 4. Kind.
    if prelude[6] != kind as u8 {
        return Err(Unreadable(Stage::Kind));
    }
    // 5. Generation.
    if u32::from_be_bytes(prelude[7..11].try_into().expect("4 bytes")) != expect.generation {
        return Err(Unreadable(Stage::Generation));
    }
    // 6. Asset reference.
    let asset_key;
    let key: &[u8; 32] = match kind {
        Kind::Header => &expect.keys.header,
        Kind::Batch => &expect.keys.batch,
        Kind::Head => &expect.keys.head,
        Kind::Asset => {
            let r = expect.asset.ok_or(Unreadable(Stage::AssetName))?;
            if record_name(&expect.keys.name, 0x04, r.id.as_bytes()) != name {
                return Err(Unreadable(Stage::AssetName));
            }
            if blake3::hash(record).as_bytes() != &r.hash {
                return Err(Unreadable(Stage::AssetHash));
            }
            asset_key = r.cek.clone();
            &asset_key
        }
    };
    // 7. AEAD.
    let aad = aad(prelude, &expect.library_id, name).ok_or(Unreadable(Stage::Authentication))?;
    let nonce: [u8; 24] = prelude[11..35].try_into().expect("24 bytes");
    let pt = zeroize::Zeroizing::new(
        XChaCha20Poly1305::new(key.into())
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &record[PRELUDE_LEN..],
                    aad: &aad,
                },
            )
            .map_err(|_| Unreadable(Stage::Authentication))?,
    );
    // 8. Plaintext: cap, bucketed length, zero padding.
    if pt.len() < 4 {
        return Err(Attributed(Stage::Length));
    }
    let body_len = u32::from_be_bytes(pt[..4].try_into().expect("4 bytes")) as usize;
    if body_len > kind.max_body() {
        return Err(Attributed(Stage::Cap));
    }
    if body_len > pt.len() - 4 || pt.len() != padded_len(body_len, kind.bucket()) {
        return Err(Attributed(Stage::Length));
    }
    if pt[4 + body_len..].iter().any(|&b| b != 0) {
        return Err(Attributed(Stage::Padding));
    }
    let body = pt[4..4 + body_len].to_vec();
    // 9. Body and bindings.
    if kind == Kind::Asset {
        if expect.asset.map(|r| r.len) != Some(body.len() as u64) {
            return Err(Attributed(Stage::AssetLength));
        }
        return Ok(Opened { body, json: None });
    }
    let v: Value = serde_json::from_slice(&body).map_err(|_| Attributed(Stage::Json))?;
    if json::encode(&v).as_deref() != Some(body.as_slice()) {
        return Err(Attributed(Stage::NonCanonical));
    }
    if v.get("v")
        .and_then(Value::as_u64)
        .is_some_and(|x| x > BODY_VERSION)
    {
        return Err(Unsupported);
    }
    let bound = match kind {
        Kind::Header => name == "h" && json::uuid(&v["library"]) == Some(expect.library_id),
        Kind::Batch => match (json::uuid(&v["stream"]), v["seq"].as_u64()) {
            (Some(stream), Some(seq)) => {
                let mut input = stream.as_bytes().to_vec();
                input.extend_from_slice(&seq.to_be_bytes());
                record_name(&expect.keys.name, 0x02, &input) == name
            }
            _ => false,
        },
        Kind::Head => json::uuid(&v["stream"])
            .is_some_and(|s| record_name(&expect.keys.name, 0x03, s.as_bytes()) == name),
        Kind::Asset => unreachable!(),
    };
    if !bound {
        return Err(Attributed(if kind == Kind::Header {
            Stage::HeaderBinding
        } else {
            Stage::NameBinding
        }));
    }
    Ok(Opened {
        body,
        json: Some(v),
    })
}
