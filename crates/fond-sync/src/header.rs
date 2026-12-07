//! The library header `h` (ADR-025 §5.2): which library this is, its genesis
//! stream, and whether its seed is complete.

use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::envelope::{self, Expect, Kind, OpenError, SealError, Stage};
use crate::keys::RootKey;
use crate::{hex, json, unhex};

/// The protocol version this build reads (`min_reader` above it is unsupported).
pub const PROTOCOL_VERSION: u64 = 1;
/// The header's record name.
pub const NAME: &str = "h";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Seeding,
    Ready,
}

/// The seed commitment of a `ready` header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seed {
    pub link: [u8; 32],
    pub seq: u64,
    pub stream: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// HLC of creation: `(wall ms, counter)`.
    pub created: (u64, u16),
    pub generation: u32,
    pub genesis: Uuid,
    pub library: Uuid,
    pub min_reader: u64,
    pub seed: Option<Seed>,
    pub state: State,
}

impl Header {
    /// A new library's header, `seeding`.
    pub fn seeding(key: &RootKey, genesis: Uuid, created_ms: u64) -> Self {
        Self {
            created: (created_ms, 0),
            generation: key.generation,
            genesis,
            library: key.library_id,
            min_reader: PROTOCOL_VERSION,
            seed: None,
            state: State::Seeding,
        }
    }

    /// Canonical body bytes.
    pub fn body(&self) -> Vec<u8> {
        let mut o = Map::new();
        o.insert(
            "created".into(),
            json!({"c": self.created.1, "w": self.created.0}),
        );
        o.insert("generation".into(), json!(self.generation));
        o.insert(
            "genesis".into(),
            json!(self.genesis.hyphenated().to_string()),
        );
        o.insert(
            "library".into(),
            json!(self.library.hyphenated().to_string()),
        );
        o.insert("min_reader".into(), json!(self.min_reader));
        if let Some(seed) = &self.seed {
            o.insert(
                "seed".into(),
                json!({"link": hex(&seed.link), "seq": seed.seq, "stream": seed.stream.hyphenated().to_string()}),
            );
        }
        o.insert(
            "state".into(),
            json!(match self.state {
                State::Seeding => "seeding",
                State::Ready => "ready",
            }),
        );
        o.insert("v".into(), json!(1));
        json::encode(&Value::Object(o)).expect("a header is restricted JSON")
    }

    /// Parse a body under the exact schema.
    pub fn from_body(v: &Value) -> Option<Self> {
        if !json::has_exactly(
            v,
            &[
                "created",
                "generation",
                "genesis",
                "library",
                "min_reader",
                "state",
                "v",
            ],
            &["seed"],
        ) || v["v"].as_u64() != Some(1)
        {
            return None;
        }
        let created = &v["created"];
        if !json::has_exactly(created, &["c", "w"], &[]) {
            return None;
        }
        let state = match v["state"].as_str()? {
            "seeding" => State::Seeding,
            "ready" => State::Ready,
            _ => return None,
        };
        let genesis = json::uuid(&v["genesis"])?;
        let seed = match v.get("seed") {
            None => None,
            Some(s) => {
                if !json::has_exactly(s, &["link", "seq", "stream"], &[]) {
                    return None;
                }
                Some(Seed {
                    link: unhex(s["link"].as_str()?)?.try_into().ok()?,
                    seq: s["seq"].as_u64()?,
                    stream: json::uuid(&s["stream"])?,
                })
            }
        };
        // `seed` is present exactly when ready, and seeds the genesis stream.
        match (&state, &seed) {
            (State::Seeding, None) => {}
            (State::Ready, Some(s)) if s.stream == genesis => {}
            _ => return None,
        }
        Some(Self {
            created: (
                created["w"].as_u64()?,
                u16::try_from(created["c"].as_u64()?).ok()?,
            ),
            generation: u32::try_from(v["generation"].as_u64()?).ok()?,
            genesis,
            library: json::uuid(&v["library"])?,
            min_reader: v["min_reader"].as_u64()?,
            seed,
            state,
        })
    }
}

/// Seal a header with the library's key (fresh nonce).
pub fn seal_header(key: &RootKey, header: &Header) -> Result<Vec<u8>, SealError> {
    envelope::seal(
        Kind::Header,
        key.generation,
        key.library_id,
        NAME,
        &key.derived().header,
        &header.body(),
    )
}

/// Open `h` with a key: every envelope check, then the header schema and its
/// binding to the key's library and generation. A newer `min_reader` is
/// unsupported, as the ADR requires.
pub fn open_header(key: &RootKey, record: &[u8]) -> Result<Header, OpenError> {
    let keys = key.derived();
    let opened = envelope::open(
        Kind::Header,
        NAME,
        record,
        &Expect {
            library_id: key.library_id,
            generation: key.generation,
            keys: &keys,
            asset: None,
        },
    )?;
    let v = opened.json.expect("headers are JSON");
    if v["min_reader"]
        .as_u64()
        .is_some_and(|m| m > PROTOCOL_VERSION)
    {
        return Err(OpenError::Unsupported);
    }
    let header = Header::from_body(&v).ok_or(OpenError::Attributed(Stage::Json))?;
    if header.library != key.library_id || header.generation != key.generation {
        return Err(OpenError::Attributed(Stage::HeaderBinding));
    }
    Ok(header)
}

/// BLAKE3 of the exact record bytes, as pinned (§7.1).
pub fn record_hash(record: &[u8]) -> [u8; 32] {
    *blake3::hash(record).as_bytes()
}
