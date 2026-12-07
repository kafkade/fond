//! The library root key and what derives from it (ADR-025 §1, §3.2).

use chacha20poly1305::aead::Generate;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::RandomUnavailable;

pub const CTX_HEADER: &str = "fond.sync.v1 2026-12-01 library header key";
pub const CTX_BATCH: &str = "fond.sync.v1 2026-12-01 op batch key";
pub const CTX_HEAD: &str = "fond.sync.v1 2026-12-01 stream head key";
pub const CTX_NAME: &str = "fond.sync.v1 2026-12-01 record name key";
pub const CTX_CHAIN: &str = "fond.sync.v1 2026-12-01 chain link";
pub const CTX_KIT: &str = "fond.sync.v1 2026-12-01 recovery kit check";
pub const CTX_EID: &str = "fond.sync.v1 2026-12-01 derived entity id";

/// The only generation protocol v1 knows (§3.3).
pub const GENERATION: u32 = 1;
/// `library_id[16] || generation u32 || root[32]`.
pub const PAYLOAD_LEN: usize = 52;

const NAME_ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// A library's root key with the library it belongs to.
#[derive(Clone)]
pub struct RootKey {
    pub library_id: Uuid,
    pub generation: u32,
    root: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for RootKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RootKey")
            .field("library_id", &self.library_id)
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl PartialEq for RootKey {
    fn eq(&self, other: &Self) -> bool {
        self.library_id == other.library_id
            && self.generation == other.generation
            && *self.root == *other.root
    }
}

impl RootKey {
    /// A new library: a random UUIDv4 and 32 random bytes.
    pub fn generate() -> Result<Self, RandomUnavailable> {
        let root = Zeroizing::new(<[u8; 32]>::try_generate().map_err(|_| RandomUnavailable)?);
        Ok(Self {
            library_id: random_uuid()?,
            generation: GENERATION,
            root,
        })
    }

    /// From explicit parts (tests and vectors).
    pub fn from_parts(library_id: Uuid, generation: u32, root: [u8; 32]) -> Self {
        Self {
            library_id,
            generation,
            root: Zeroizing::new(root),
        }
    }

    /// The 52-byte payload stored in the Keychain and in the kit.
    pub fn payload(&self) -> Zeroizing<[u8; PAYLOAD_LEN]> {
        let mut out = Zeroizing::new([0u8; PAYLOAD_LEN]);
        out[..16].copy_from_slice(self.library_id.as_bytes());
        out[16..20].copy_from_slice(&self.generation.to_be_bytes());
        out[20..].copy_from_slice(&*self.root);
        out
    }

    /// Parse a payload. Only generation 1 is accepted.
    pub fn from_payload(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != PAYLOAD_LEN {
            return None;
        }
        let generation = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
        if generation != GENERATION {
            return None;
        }
        let mut root = Zeroizing::new([0u8; 32]);
        root.copy_from_slice(&bytes[20..]);
        Some(Self {
            library_id: Uuid::from_bytes(bytes[..16].try_into().ok()?),
            generation,
            root,
        })
    }

    pub fn derived(&self) -> DerivedKeys {
        DerivedKeys {
            header: Zeroizing::new(blake3::derive_key(CTX_HEADER, &*self.root)),
            batch: Zeroizing::new(blake3::derive_key(CTX_BATCH, &*self.root)),
            head: Zeroizing::new(blake3::derive_key(CTX_HEAD, &*self.root)),
            name: Zeroizing::new(blake3::derive_key(CTX_NAME, &*self.root)),
        }
    }
}

/// A random UUIDv4 from the OS generator (library and stream IDs).
pub fn random_uuid() -> Result<Uuid, RandomUnavailable> {
    let bytes = <[u8; 16]>::try_generate().map_err(|_| RandomUnavailable)?;
    Ok(uuid::Builder::from_random_bytes(bytes).into_uuid())
}

/// Keys derived from a root (§3.2).
pub struct DerivedKeys {
    pub header: Zeroizing<[u8; 32]>,
    pub batch: Zeroizing<[u8; 32]>,
    pub head: Zeroizing<[u8; 32]>,
    pub name: Zeroizing<[u8; 32]>,
}

/// `name(d, x) = base32(BLAKE3-keyed(K_name, [d] || x)[0..16])` (§4).
pub fn record_name(k_name: &[u8; 32], domain: u8, input: &[u8]) -> String {
    let mut msg = Vec::with_capacity(1 + input.len());
    msg.push(domain);
    msg.extend_from_slice(input);
    base32(
        &blake3::keyed_hash(k_name, &msg).as_bytes()[..16],
        NAME_ALPHABET,
    )
}

/// RFC 4648 base32 bit packing, MSB first, no padding characters.
pub(crate) fn base32(data: &[u8], alphabet: &[u8; 32]) -> String {
    let bits = data.len() * 8;
    (0..bits.div_ceil(5))
        .map(|i| {
            let v = (0..5).fold(0u8, |v, j| {
                let bit = i * 5 + j;
                let b = if bit < bits {
                    (data[bit / 8] >> (7 - bit % 8)) & 1
                } else {
                    0
                };
                (v << 1) | b
            });
            alphabet[v as usize] as char
        })
        .collect()
}
