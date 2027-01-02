//! Derived entity IDs, normalized names, and import source keys
//! (ADR-025 §6.3).

pub use fond_core::name::normalized_name;
use uuid::Uuid;

use super::jcs::Json;
use crate::StoreError;

/// `CTX_EID` (ADR-025 §1.1).
const CTX_EID: &str = "fond.sync.v1 2026-12-01 derived entity id";

/// Derive a UUIDv8 entity ID from an array of strings:
/// `derive_key(CTX_EID, JCS(material))[0..16]` with the version and variant
/// bits set.
pub fn derive_eid(material: &[&str]) -> Uuid {
    let json = Json::Arr(material.iter().map(|s| Json::str(*s)).collect());
    let key = blake3::derive_key(CTX_EID, &json.to_canonical());
    let mut b = [0u8; 16];
    b.copy_from_slice(&key[..16]);
    b[6] = (b[6] & 0x0f) | 0x80;
    b[8] = (b[8] & 0x3f) | 0x80;
    Uuid::from_bytes(b)
}

/// Lowercase hyphenated text form of a UUID (ADR-025 §2).
pub(crate) fn uuid_text(id: Uuid) -> String {
    id.hyphenated().to_string()
}

/// Parse a UUID in the only accepted text form: lowercase, hyphenated, 36
/// characters.
pub(crate) fn parse_uuid(s: &str) -> Option<Uuid> {
    let id = Uuid::parse_str(s).ok()?;
    (uuid_text(id) == s).then_some(id)
}

/// Where an imported recipe came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceNamespace {
    /// A Paprika export; key = the recipe UID byte for byte.
    Paprika,
    /// A recipe web page; key = the normalized URL.
    Url,
    /// A `.cook` file; key = lowercase hex BLAKE3 of the file bytes.
    Cook,
    /// Pasted or OCR-captured text; key = lowercase hex BLAKE3 of the text.
    Capture,
}

impl SourceNamespace {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Paprika => "paprika",
            Self::Url => "url",
            Self::Cook => "cook",
            Self::Capture => "capture",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "paprika" => Self::Paprika,
            "url" => Self::Url,
            "cook" => Self::Cook,
            "capture" => Self::Capture,
            _ => return None,
        })
    }
}

/// A namespaced import key. Two devices that import the same source derive the
/// same recipe and source IDs, so re-import is idempotent everywhere.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceKey {
    namespace: SourceNamespace,
    key: String,
}

impl SourceKey {
    /// A Paprika recipe UID, kept byte for byte (case-sensitive).
    pub fn paprika(uid: &str) -> Result<Self, StoreError> {
        if uid.is_empty() {
            return Err(invalid("a Paprika UID must not be empty"));
        }
        Ok(Self {
            namespace: SourceNamespace::Paprika,
            key: uid.to_string(),
        })
    }

    /// An `http` or `https` URL, normalized per ADR-025 §6.3: lowercase scheme
    /// and host, remove a default port, remove the fragment; the path and query
    /// bytes are kept unchanged.
    pub fn url(raw: &str) -> Result<Self, StoreError> {
        Ok(Self {
            namespace: SourceNamespace::Url,
            key: normalize_url(raw)?,
        })
    }

    /// The bytes of an imported `.cook` file.
    pub fn cook_file(bytes: &[u8]) -> Self {
        Self {
            namespace: SourceNamespace::Cook,
            key: blake3::hash(bytes).to_hex().to_string(),
        }
    }

    /// A `.cook` source from the BLAKE3 digest of its bytes (lowercase hex),
    /// as computed by a folder scan; equal to [`Self::cook_file`] of them.
    pub fn cook_digest(hex: &str) -> Result<Self, StoreError> {
        let ok = hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !ok {
            return Err(invalid("a .cook digest must be 64 lowercase hex digits"));
        }
        Ok(Self {
            namespace: SourceNamespace::Cook,
            key: hex.to_string(),
        })
    }

    /// Captured text (pasted or OCR), as UTF-8.
    pub fn capture(text: &str) -> Self {
        Self {
            namespace: SourceNamespace::Capture,
            key: blake3::hash(text.as_bytes()).to_hex().to_string(),
        }
    }

    /// A key as stored in a source or draft row.
    pub(crate) fn from_stored(namespace: &str, key: String) -> Option<Self> {
        let namespace = SourceNamespace::parse(namespace)?;
        (!key.is_empty()).then_some(Self { namespace, key })
    }

    pub fn namespace(&self) -> SourceNamespace {
        self.namespace
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// `["source", namespace, key]`.
    pub fn source_id(&self) -> Uuid {
        derive_eid(&["source", self.namespace.as_str(), &self.key])
    }

    /// `["recipe-source", namespace, key]`: the ID of a recipe created by this
    /// import.
    pub fn recipe_id(&self) -> Uuid {
        derive_eid(&["recipe-source", self.namespace.as_str(), &self.key])
    }

    /// `["note-source", namespace, key, owner]`: the ID of the note this
    /// import writes for `owner`, so two devices importing the same source
    /// offline converge on one note (ADR-025 §6.3, 2027-01-02 amendment).
    pub fn note_source_id(&self, owner: Uuid) -> Uuid {
        derive_eid(&[
            "note-source",
            self.namespace.as_str(),
            &self.key,
            &uuid_text(owner),
        ])
    }
}

fn invalid(message: &str) -> StoreError {
    StoreError::Invalid {
        message: message.to_string(),
    }
}

/// Normalize a URL without reserializing its path or query.
fn normalize_url(raw: &str) -> Result<String, StoreError> {
    let (scheme, rest) = raw
        .split_once("://")
        .ok_or_else(|| invalid("a source URL needs a scheme"))?;
    let scheme = scheme.to_ascii_lowercase();
    let default_port: u16 = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        _ => return Err(invalid("a source URL must be http or https")),
    };
    // The fragment starts at the first '#', wherever it is.
    let rest = rest.split_once('#').map_or(rest, |(before, _)| before);
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);

    let (userinfo, hostport) = match authority.rfind('@') {
        Some(at) => authority.split_at(at + 1),
        None => ("", authority),
    };
    let (host, port) = if hostport.starts_with('[') {
        let close = hostport
            .find(']')
            .ok_or_else(|| invalid("a source URL has an unterminated IPv6 host"))?;
        let (host, after) = hostport.split_at(close + 1);
        match after.strip_prefix(':') {
            Some(port) => (host, Some(port)),
            None if after.is_empty() => (host, None),
            None => return Err(invalid("a source URL has an invalid host")),
        }
    } else {
        match hostport.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (hostport, None),
        }
    };
    // Hosts must be ASCII (punycode for internationalized names), so
    // lowercasing is the same on every device.
    if host.is_empty() || !host.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(invalid("a source URL needs an ASCII host"));
    }
    // Ports compare by value (`:0443` is the default port too); a
    // non-default port keeps its original spelling.
    let port: Option<&str> = match port {
        None | Some("") => None,
        Some(p) if p.bytes().all(|b| b.is_ascii_digit()) => {
            let value: u16 = p
                .parse()
                .map_err(|_| invalid("a source URL has an invalid port"))?;
            (value != default_port).then_some(p)
        }
        Some(_) => return Err(invalid("a source URL has an invalid port")),
    };

    let mut out = String::with_capacity(raw.len());
    out.push_str(&scheme);
    out.push_str("://");
    out.push_str(userinfo);
    out.push_str(&host.to_ascii_lowercase());
    if let Some(p) = port {
        out.push(':');
        out.push_str(p);
    }
    out.push_str(tail);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_committed_derived_id_vectors() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../test-vectors/sync-v1/vectors.json"
        );
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let cases = v["derived_ids"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let material: Vec<&str> = case["material"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m.as_str().unwrap())
                .collect();
            assert_eq!(
                uuid_text(derive_eid(&material)),
                case["eid"].as_str().unwrap()
            );
            if let Some(raw) = case["raw_name"].as_str() {
                assert_eq!(normalized_name(raw), material[1]);
            }
        }
        // The Paprika vector is reachable through the typed key.
        let key = SourceKey::paprika("A1B2C3D4-E5F6-4711-8899-AABBCCDDEEFF").unwrap();
        assert_eq!(
            uuid_text(key.source_id()),
            "018379f8-adf7-84f8-b11a-d6981676964d"
        );
    }

    #[test]
    fn normalized_name_trims_white_space_lowercases_fully_and_skips_nfc() {
        assert_eq!(normalized_name("\u{3000}ΣΟΦΟΣ\u{a0}\u{85}"), "σοφος");
        assert_eq!(normalized_name("\u{2028}MILK\t"), "milk");
        // Decomposed é stays decomposed; zero-width space is not White_Space.
        assert_eq!(normalized_name("E\u{301}"), "e\u{301}");
        assert_eq!(normalized_name("\u{200b}x"), "\u{200b}x");
    }

    #[test]
    fn paprika_uids_are_kept_byte_for_byte() {
        let upper = SourceKey::paprika("ABC-1").unwrap();
        let lower = SourceKey::paprika("abc-1").unwrap();
        assert_eq!(upper.key(), "ABC-1");
        assert_ne!(upper.source_id(), lower.source_id());
        assert!(SourceKey::paprika("").is_err());
    }

    #[test]
    fn url_keys_normalize_only_scheme_host_port_and_fragment() {
        let n = |s: &str| SourceKey::url(s).unwrap().key().to_string();
        assert_eq!(
            n("HTTPS://Example.COM:443/A/./b/../C%2f?Q=1&q=%2F#Frag"),
            "https://example.com/A/./b/../C%2f?Q=1&q=%2F"
        );
        assert_eq!(n("http://Example.com:80"), "http://example.com");
        assert_eq!(n("http://example.com:8080/x"), "http://example.com:8080/x");
        assert_eq!(n("https://example.com:/"), "https://example.com/");
        assert_eq!(n("https://example.com?"), "https://example.com?");
        assert_eq!(n("https://example.com#a?b"), "https://example.com");
        assert_eq!(
            n("https://User:Pw@Example.com/p"),
            "https://User:Pw@example.com/p"
        );
        assert_eq!(n("https://[2001:DB8::1]:443/p"), "https://[2001:db8::1]/p");
        assert_eq!(
            n("https://[2001:db8::1]:8443"),
            "https://[2001:db8::1]:8443"
        );
        for bad in [
            "example.com",
            "ftp://example.com",
            "https://",
            "https://:443/",
            "https://[::1",
            "https://h:x/",
            "https://h:65536/",
            "https://bücher.example/",
        ] {
            assert!(SourceKey::url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn content_keys_are_lowercase_blake3_hex() {
        let k = SourceKey::cook_file(b"abc");
        assert_eq!(k.key(), blake3::hash(b"abc").to_hex().as_str());
        assert!(k.key().bytes().all(|b| !b.is_ascii_uppercase()));
        assert_eq!(SourceKey::capture("abc").key(), k.key());
        assert_ne!(
            SourceKey::capture("abc").source_id(),
            SourceKey::cook_file(b"abc").source_id()
        );
    }

    #[test]
    fn uuids_parse_only_in_canonical_form() {
        let id = "01938a6e-7c01-7000-8000-000000000010";
        assert!(parse_uuid(id).is_some());
        assert!(parse_uuid(&id.to_uppercase()).is_none());
        assert!(parse_uuid(&id.replace('-', "")).is_none());
    }
}
