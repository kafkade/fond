//! The recovery kit (ADR-025 §3.4): the root key written out for the owner.
//!
//! `K = Crockford-base32(P || C)` with `P` the 52-byte payload and
//! `C = derive_key(CTX_KIT, P)[0..4]`, displayed as `FK1-` and 18 groups of 5.
//! The check catches typing errors only; a decoded kit is trusted only after
//! it opens the library's header (see [`crate::header::open_header`]).

use zeroize::Zeroizing;

use crate::keys::{CTX_KIT, PAYLOAD_LEN, RootKey, base32};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CHARS: usize = 90;
const PREFIX: &str = "FK1-";

/// Why a typed kit was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KitError {
    #[error("this isn't a recovery kit: check each character")]
    Malformed,
    #[error("the recovery kit has a typing error")]
    BadCheck,
    #[error("this recovery kit is for a newer version of fond")]
    UnsupportedGeneration,
}

fn check(payload: &[u8]) -> [u8; 4] {
    blake3::derive_key(CTX_KIT, payload)[..4]
        .try_into()
        .expect("4 bytes")
}

/// The kit as shown and printed: `FK1-XXXXX-…` (18 groups).
pub fn encode_kit(key: &RootKey) -> Zeroizing<String> {
    let payload = key.payload();
    let mut data = Zeroizing::new(Vec::with_capacity(PAYLOAD_LEN + 4));
    data.extend_from_slice(&*payload);
    data.extend_from_slice(&check(&*payload));
    let code = Zeroizing::new(base32(&data, ALPHABET));
    let groups: Vec<&str> = (0..CHARS).step_by(5).map(|i| &code[i..i + 5]).collect();
    Zeroizing::new(format!("{PREFIX}{}", groups.join("-")))
}

/// Parse what the owner typed: an optional `FK1-` (any case), `-` and spaces
/// ignored, case-insensitive, `O` read as `0` and `I`/`L` as `1`; exactly 90
/// characters, zero padding bits, and a matching check.
pub fn decode_kit(input: &str) -> Result<RootKey, KitError> {
    if !input.is_ascii() {
        return Err(KitError::Malformed);
    }
    let text = input.trim_matches(|c: char| c.is_ascii_whitespace());
    let text = if text.len() >= 4 && text.as_bytes()[..4].eq_ignore_ascii_case(PREFIX.as_bytes()) {
        &text[4..]
    } else {
        text
    };
    let mut bits: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::with_capacity(CHARS * 5));
    for b in text
        .bytes()
        .filter(|b| *b != b'-' && !b.is_ascii_whitespace())
    {
        let c = match b.to_ascii_uppercase() {
            b'O' => b'0',
            b'I' | b'L' => b'1',
            c => c,
        };
        let index = ALPHABET
            .iter()
            .position(|&a| a == c)
            .ok_or(KitError::Malformed)?;
        if bits.len() >= CHARS * 5 {
            return Err(KitError::Malformed);
        }
        for j in (0..5).rev() {
            bits.push(((index >> j) & 1) as u8);
        }
    }
    if bits.len() != CHARS * 5 || bits[448..].iter().any(|&b| b != 0) {
        return Err(KitError::Malformed);
    }
    let bytes: Zeroizing<Vec<u8>> = Zeroizing::new(
        bits[..448]
            .chunks(8)
            .map(|c| c.iter().fold(0u8, |a, &b| (a << 1) | b))
            .collect(),
    );
    let (payload, sum) = bytes.split_at(PAYLOAD_LEN);
    if check(payload) != sum {
        return Err(KitError::BadCheck);
    }
    RootKey::from_payload(payload).ok_or(KitError::UnsupportedGeneration)
}
