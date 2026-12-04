//! Restricted canonical JSON (ADR-025 §2): RFC 8785 limited to objects,
//! arrays, strings, booleans, and integers in `0 ..= 2^53 − 1`.
//!
//! Keys are sorted here explicitly rather than relying on `serde_json`'s map
//! ordering, which a `preserve_order` feature anywhere in the build graph
//! would change.

use std::collections::BTreeMap;

/// Largest integer allowed in a canonical body.
pub const MAX_INT: u64 = (1 << 53) - 1;

/// A value in the restricted canonical JSON model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Json {
    Str(String),
    Int(u64),
    Bool(bool),
    Arr(Vec<Json>),
    /// Keys are ASCII; `BTreeMap` byte order equals the JCS order for ASCII.
    Obj(BTreeMap<String, Json>),
}

impl Json {
    /// Build an object from `(key, value)` pairs.
    pub fn obj<I, K>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, Json)>,
        K: Into<String>,
    {
        Json::Obj(pairs.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    pub fn str(s: impl Into<String>) -> Self {
        Json::Str(s.into())
    }

    /// Canonical bytes. Panics only on a non-ASCII key or an integer above
    /// [`MAX_INT`], which are programming errors (callers build bodies from
    /// fixed field names and validated ranges).
    pub fn to_canonical(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Json::Str(s) => write_str(s, out),
            Json::Int(n) => {
                assert!(*n <= MAX_INT, "canonical integer out of range");
                out.extend_from_slice(n.to_string().as_bytes());
            }
            Json::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
            Json::Arr(items) => {
                out.push(b'[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    item.write(out);
                }
                out.push(b']');
            }
            Json::Obj(map) => {
                out.push(b'{');
                for (i, (k, v)) in map.iter().enumerate() {
                    assert!(k.is_ascii(), "canonical keys are ASCII");
                    if i > 0 {
                        out.push(b',');
                    }
                    write_str(k, out);
                    out.push(b':');
                    v.write(out);
                }
                out.push(b'}');
            }
        }
    }

    /// Convert a `serde_json` value, or `None` if it is outside the restricted
    /// model (null, float, negative, out-of-range integer, non-ASCII key).
    pub fn from_value(v: &serde_json::Value) -> Option<Self> {
        use serde_json::Value;
        Some(match v {
            Value::Null => return None,
            Value::Bool(b) => Json::Bool(*b),
            Value::Number(n) => Json::Int(n.as_u64().filter(|x| *x <= MAX_INT)?),
            Value::String(s) => Json::Str(s.clone()),
            Value::Array(a) => Json::Arr(a.iter().map(Json::from_value).collect::<Option<_>>()?),
            Value::Object(o) => Json::Obj(
                o.iter()
                    .map(|(k, x)| {
                        k.is_ascii()
                            .then(|| Some((k.clone(), Json::from_value(x)?)))?
                    })
                    .collect::<Option<_>>()?,
            ),
        })
    }
}

/// JCS string escaping: `\"`, `\\`, `\b`, `\f`, `\n`, `\r`, `\t`, other
/// U+0000–U+001F as `\u00xx` (lowercase hex), everything else as raw UTF-8.
fn write_str(s: &str, out: &mut Vec<u8>) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push(b'"');
    for &b in s.as_bytes() {
        match b {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            0x08 => out.extend_from_slice(b"\\b"),
            0x0c => out.extend_from_slice(b"\\f"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            0x00..=0x1f => {
                out.extend_from_slice(b"\\u00");
                out.push(HEX[usize::from(b >> 4)]);
                out.push(HEX[usize::from(b & 0x0f)]);
            }
            _ => out.push(b),
        }
    }
    out.push(b'"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors() -> serde_json::Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../test-vectors/sync-v1/vectors.json"
        );
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn matches_the_committed_jcs_vectors() {
        let v = vectors();
        let cases = v["jcs"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let json = Json::from_value(&case["value"]).expect("restricted value");
            let hex: String = json
                .to_canonical()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(hex, case["canonical_hex"].as_str().unwrap());
        }
    }

    #[test]
    fn escapes_controls_and_keeps_other_bytes_raw() {
        let s = Json::str("a\"\\\u{8}\u{c}\n\r\t\u{1}\u{7f}é\u{feff}");
        assert_eq!(
            s.to_canonical(),
            "\"a\\\"\\\\\\b\\f\\n\\r\\t\\u0001\u{7f}é\u{feff}\"".as_bytes()
        );
    }

    #[test]
    fn sorts_keys_and_rejects_values_outside_the_model() {
        let o = Json::obj([("b", Json::Int(1)), ("a", Json::Bool(false))]);
        assert_eq!(o.to_canonical(), br#"{"a":false,"b":1}"#);
        assert!(Json::from_value(&serde_json::json!(null)).is_none());
        assert!(Json::from_value(&serde_json::json!(-1)).is_none());
        assert!(Json::from_value(&serde_json::json!(1.5)).is_none());
        assert!(Json::from_value(&serde_json::json!(1u64 << 53)).is_none());
    }
}
