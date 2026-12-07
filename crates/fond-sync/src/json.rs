//! Restricted canonical JSON (ADR-025 §2): RFC 8785 over objects, arrays,
//! strings, booleans, and integers `0 … 2^53 − 1`; no floats, negatives, or
//! `null`; ASCII keys. A body is accepted only if re-encoding it reproduces its
//! exact bytes, which also rejects duplicate keys and any other spelling.

use serde_json::Value;

/// Largest integer allowed (2^53 − 1).
pub const MAX_INT: u64 = (1 << 53) - 1;

/// Whether every value is in the restricted set.
pub fn is_restricted(v: &Value) -> bool {
    match v {
        Value::Bool(_) | Value::String(_) => true,
        Value::Number(n) => n.as_u64().is_some_and(|x| x <= MAX_INT),
        Value::Array(a) => a.iter().all(is_restricted),
        Value::Object(o) => o.iter().all(|(k, x)| k.is_ascii() && is_restricted(x)),
        Value::Null => false,
    }
}

/// Canonical bytes of a restricted value (keys in byte order, no spaces).
pub fn encode(v: &Value) -> Option<Vec<u8>> {
    is_restricted(v).then(|| serde_json::to_vec(v).expect("a JSON value always encodes"))
}

/// Parse canonical bytes; anything else is `None`.
pub fn parse(bytes: &[u8]) -> Option<Value> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    (encode(&v)? == bytes).then_some(v)
}

/// A lowercase, hyphenated UUID string, as JSON requires.
pub fn uuid(v: &Value) -> Option<uuid::Uuid> {
    let text = v.as_str()?;
    let id = uuid::Uuid::parse_str(text).ok()?;
    (id.hyphenated().to_string() == text).then_some(id)
}

/// Exactly these keys, no others.
pub fn has_exactly(v: &Value, required: &[&str], optional: &[&str]) -> bool {
    let Some(o) = v.as_object() else { return false };
    required.iter().all(|k| o.contains_key(*k))
        && o.keys()
            .all(|k| required.contains(&k.as_str()) || optional.contains(&k.as_str()))
}
