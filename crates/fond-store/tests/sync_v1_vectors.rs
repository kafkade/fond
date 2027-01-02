//! Sync protocol v1 test vectors (ADR-025, `test-vectors/sync-v1/`).
//!
//! A test-only reference composition in Rust (RustCrypto XChaCha20-Poly1305 + `blake3`) that must
//! reproduce, byte for byte, the vectors produced by the independent Python generator (libsodium +
//! blake3-py). This is not the production sync module; #187 implements that and must keep these
//! vectors passing.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde_json::Value;

const MAGIC: &[u8; 4] = b"FSE1";
const PRELUDE_LEN: usize = 35;
const TAG_LEN: usize = 16;
const B32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
const CROCK: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

const CTX_HEADER: &str = "fond.sync.v1 2026-12-01 library header key";
const CTX_BATCH: &str = "fond.sync.v1 2026-12-01 op batch key";
const CTX_HEAD: &str = "fond.sync.v1 2026-12-01 stream head key";
const CTX_NAME: &str = "fond.sync.v1 2026-12-01 record name key";
const CTX_CHAIN: &str = "fond.sync.v1 2026-12-01 chain link";
const CTX_KIT: &str = "fond.sync.v1 2026-12-01 recovery kit check";
const CTX_EID: &str = "fond.sync.v1 2026-12-01 derived entity id";

#[derive(Debug, PartialEq)]
enum OpenError {
    Reject(&'static str),
    Unsupported,
}

fn vectors() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../test-vectors/sync-v1/vectors.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).expect("read vectors"))
        .expect("parse vectors")
}

fn unhex(s: &str) -> Vec<u8> {
    assert!(s.len().is_multiple_of(2) && !s.bytes().any(|b| b.is_ascii_uppercase()));
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
        .collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str()
        .unwrap_or_else(|| panic!("missing string {k}"))
}

fn uuid_bytes(s: &str) -> [u8; 16] {
    let u = uuid::Uuid::parse_str(s).expect("uuid");
    assert_eq!(
        u.hyphenated().to_string(),
        s,
        "UUIDs are lowercase hyphenated"
    );
    *u.as_bytes()
}

fn base32(data: &[u8], alphabet: &[u8; 32]) -> String {
    let nbits = data.len() * 8;
    let nchars = nbits.div_ceil(5);
    let mut out = String::with_capacity(nchars);
    for i in 0..nchars {
        let mut v = 0u8;
        for j in 0..5 {
            let bit = i * 5 + j;
            let b = if bit < nbits {
                (data[bit / 8] >> (7 - bit % 8)) & 1
            } else {
                0
            };
            v = (v << 1) | b;
        }
        out.push(alphabet[v as usize] as char);
    }
    out
}

fn derive(ctx: &str, material: &[u8]) -> [u8; 32] {
    blake3::derive_key(ctx, material)
}

fn record_name(k_name: &[u8; 32], domain: u8, input: &[u8]) -> String {
    let mut msg = vec![domain];
    msg.extend_from_slice(input);
    base32(&blake3::keyed_hash(k_name, &msg).as_bytes()[..16], B32)
}

fn bucket(kind: u8) -> usize {
    if kind == 4 { 65536 } else { 256 }
}

fn max_body(kind: u8) -> usize {
    match kind {
        2 => 512 * 1024,
        4 => 32 * 1024 * 1024,
        _ => 4 * 1024,
    }
}

fn padded_len(body_len: usize, bucket: usize) -> usize {
    (4 + body_len).div_ceil(bucket) * bucket
}

fn aad(prelude: &[u8], library_id: &[u8; 16], name: &str) -> Vec<u8> {
    let mut a = prelude.to_vec();
    a.extend_from_slice(library_id);
    a.push(u8::try_from(name.len()).expect("name length"));
    a.extend_from_slice(name.as_bytes());
    a
}

fn seal(
    kind: u8,
    key: &[u8; 32],
    nonce: &[u8; 24],
    library_id: &[u8; 16],
    name: &str,
    body: &[u8],
) -> Vec<u8> {
    let mut prelude = MAGIC.to_vec();
    prelude.extend_from_slice(&[1, 1, kind]);
    prelude.extend_from_slice(&1u32.to_be_bytes());
    prelude.extend_from_slice(nonce);
    let mut pt = u32::try_from(body.len())
        .expect("len")
        .to_be_bytes()
        .to_vec();
    pt.extend_from_slice(body);
    pt.resize(padded_len(body.len(), bucket(kind)), 0);
    let ct = XChaCha20Poly1305::new(key.into())
        .encrypt(
            &XNonce::from(*nonce),
            Payload {
                msg: &pt,
                aad: &aad(&prelude, library_id, name),
            },
        )
        .expect("seal");
    [prelude, ct].concat()
}

/// ADR-025 §5.2 steps 1–5: size, magic, version/suite, kind, generation.
fn check_prelude(expected_kind: u8, record: &[u8]) -> Result<(), OpenError> {
    let max_record =
        PRELUDE_LEN + padded_len(max_body(expected_kind), bucket(expected_kind)) + TAG_LEN;
    if record.len() < PRELUDE_LEN + TAG_LEN || record.len() > max_record {
        return Err(OpenError::Reject("size"));
    }
    let prelude = &record[..PRELUDE_LEN];
    if &prelude[0..4] != MAGIC {
        return Err(OpenError::Reject("magic"));
    }
    if prelude[4] != 1 || prelude[5] != 1 {
        return Err(OpenError::Unsupported);
    }
    if prelude[6] != expected_kind {
        return Err(OpenError::Reject("kind"));
    }
    if u32::from_be_bytes(prelude[7..11].try_into().expect("u32")) != 1 {
        return Err(OpenError::Reject("generation"));
    }
    Ok(())
}

/// ADR-025 §5.2 steps 7–8: AEAD, then cap, length, and padding. Call after `check_prelude`.
fn decrypt_body(
    expected_kind: u8,
    key: &[u8; 32],
    library_id: &[u8; 16],
    name: &str,
    record: &[u8],
) -> Result<Vec<u8>, OpenError> {
    let (prelude, ct) = record.split_at(PRELUDE_LEN);
    let nonce: [u8; 24] = prelude[11..35].try_into().expect("nonce");
    let pt = XChaCha20Poly1305::new(key.into())
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: ct,
                aad: &aad(prelude, library_id, name),
            },
        )
        .map_err(|_| OpenError::Reject("authentication"))?;
    if pt.len() < 4 {
        return Err(OpenError::Reject("length"));
    }
    let body_len = u32::from_be_bytes(pt[0..4].try_into().expect("u32")) as usize;
    if body_len > max_body(expected_kind) {
        return Err(OpenError::Reject("cap"));
    }
    if body_len > pt.len() - 4 || pt.len() != padded_len(body_len, bucket(expected_kind)) {
        return Err(OpenError::Reject("length"));
    }
    if pt[4 + body_len..].iter().any(|&b| b != 0) {
        return Err(OpenError::Reject("padding"));
    }
    Ok(pt[4..4 + body_len].to_vec())
}

/// Restricted JCS (ADR-025 §2): only objects, arrays, strings, booleans, and integers 0..2^53-1.
fn check_restricted(v: &Value) -> bool {
    match v {
        Value::Bool(_) | Value::String(_) => true,
        Value::Number(n) => n.as_u64().is_some_and(|x| x < (1u64 << 53)),
        Value::Array(a) => a.iter().all(check_restricted),
        Value::Object(o) => o.iter().all(|(k, x)| k.is_ascii() && check_restricted(x)),
        Value::Null => false,
    }
}

fn parse_canonical(body: &[u8]) -> Result<Value, OpenError> {
    let v: Value = serde_json::from_slice(body).map_err(|_| OpenError::Reject("json"))?;
    if !check_restricted(&v) || serde_json::to_vec(&v).expect("encode") != body {
        return Err(OpenError::Reject("non-canonical"));
    }
    if v["v"].as_u64().is_some_and(|x| x > 1) {
        return Err(OpenError::Unsupported);
    }
    Ok(v)
}

/// Kind is fixed by the CloudKit record type (H=1, E=2, D=3, A=4); the key follows from the kind.
fn key_for(kind: u8, keys: &Keys, asset_ref: Option<&Value>) -> [u8; 32] {
    match kind {
        1 => keys.header,
        2 => keys.batch,
        3 => keys.head,
        _ => unhex(s(asset_ref.expect("asset ref"), "cek"))
            .try_into()
            .expect("cek"),
    }
}

/// ADR-025 §5.2 with the semantic bindings of step 8: the record's actual name must equal the name
/// derived from its authenticated contents (header: `h`; batch: stream+seq; head: stream), and an asset
/// must match the authenticated reference that points at it (hash before opening, length after).
fn open_record(
    kind: u8,
    name: &str,
    record: &[u8],
    keys: &Keys,
    library_id: &[u8; 16],
    asset_ref: Option<&Value>,
) -> Result<Vec<u8>, OpenError> {
    check_prelude(kind, record)?;
    if kind == 4 {
        let r = asset_ref.expect("asset ref");
        if record_name(&keys.name, 0x04, &uuid_bytes(s(r, "id"))) != name {
            return Err(OpenError::Reject("asset name"));
        }
        if hex(blake3::hash(record).as_bytes()) != s(r, "hash") {
            return Err(OpenError::Reject("asset hash"));
        }
    }
    let body = decrypt_body(
        kind,
        &key_for(kind, keys, asset_ref),
        library_id,
        name,
        record,
    )?;
    match kind {
        1 => {
            let b = parse_canonical(&body)?;
            if name != "h" || uuid_bytes(s(&b, "library")) != *library_id {
                return Err(OpenError::Reject("header binding"));
            }
        }
        2 => {
            let b = parse_canonical(&body)?;
            let mut input = uuid_bytes(s(&b, "stream")).to_vec();
            input.extend_from_slice(
                &b["seq"]
                    .as_u64()
                    .ok_or(OpenError::Reject("seq"))?
                    .to_be_bytes(),
            );
            if record_name(&keys.name, 0x02, &input) != name {
                return Err(OpenError::Reject("name binding"));
            }
        }
        3 => {
            let b = parse_canonical(&body)?;
            if record_name(&keys.name, 0x03, &uuid_bytes(s(&b, "stream"))) != name {
                return Err(OpenError::Reject("name binding"));
            }
        }
        _ => {
            if asset_ref.and_then(|r| r["len"].as_u64()) != Some(body.len() as u64) {
                return Err(OpenError::Reject("asset length"));
            }
        }
    }
    Ok(body)
}

fn chain_link(stream: &[u8; 16], seq: u64, prev: &[u8; 32], body: &[u8]) -> [u8; 32] {
    let mut t = stream.to_vec();
    t.extend_from_slice(&seq.to_be_bytes());
    t.extend_from_slice(prev);
    t.extend_from_slice(blake3::hash(body).as_bytes());
    derive(CTX_CHAIN, &t)
}

struct Keys {
    header: [u8; 32],
    batch: [u8; 32],
    head: [u8; 32],
    name: [u8; 32],
}

fn setup(v: &Value) -> (Keys, [u8; 16]) {
    let root = unhex(s(&v["inputs"], "root_hex"));
    let keys = Keys {
        header: derive(CTX_HEADER, &root),
        batch: derive(CTX_BATCH, &root),
        head: derive(CTX_HEAD, &root),
        name: derive(CTX_NAME, &root),
    };
    (keys, uuid_bytes(s(&v["inputs"], "library_id")))
}

#[test]
fn contexts_and_derived_keys() {
    let v = vectors();
    let c = &v["contexts"];
    for (k, ctx) in [
        ("header", CTX_HEADER),
        ("batch", CTX_BATCH),
        ("head", CTX_HEAD),
        ("name", CTX_NAME),
        ("chain", CTX_CHAIN),
        ("kit", CTX_KIT),
        ("eid", CTX_EID),
    ] {
        assert_eq!(s(c, k), ctx);
    }
    let (keys, _) = setup(&v);
    let d = &v["derived_keys"];
    assert_eq!(s(d, "header"), hex(&keys.header));
    assert_eq!(s(d, "batch"), hex(&keys.batch));
    assert_eq!(s(d, "head"), hex(&keys.head));
    assert_eq!(s(d, "name"), hex(&keys.name));
}

#[test]
fn record_names() {
    let v = vectors();
    let (keys, _) = setup(&v);
    for r in v["record_names"].as_array().expect("names") {
        let domain = u8::try_from(r["domain"].as_u64().expect("domain")).expect("domain");
        let name = record_name(&keys.name, domain, &unhex(s(r, "input_hex")));
        assert_eq!(name, s(r, "name"));
        assert_eq!(name.len(), 26);
    }
}

#[test]
fn padding_table() {
    for p in vectors()["padding"].as_array().expect("padding") {
        let got = padded_len(
            p["body_len"].as_u64().expect("n") as usize,
            p["bucket"].as_u64().expect("b") as usize,
        );
        assert_eq!(got as u64, p["plaintext_len"].as_u64().expect("len"));
    }
}

#[test]
fn canonical_json() {
    for j in vectors()["jcs"].as_array().expect("jcs") {
        assert!(check_restricted(&j["value"]));
        assert_eq!(
            hex(&serde_json::to_vec(&j["value"]).expect("encode")),
            s(j, "canonical_hex")
        );
    }
}

#[test]
fn chain_links() {
    for c in vectors()["chain"].as_array().expect("chain") {
        let prev: [u8; 32] = unhex(s(c, "prev_hex")).try_into().expect("prev");
        let body = unhex(s(c, "body_hex"));
        let link = chain_link(
            &uuid_bytes(s(c, "stream")),
            c["seq"].as_u64().expect("seq"),
            &prev,
            &body,
        );
        assert_eq!(hex(&link), s(c, "link_hex"));
    }
}

#[test]
fn derived_entity_ids() {
    for d in vectors()["derived_ids"].as_array().expect("ids") {
        let material = serde_json::to_vec(&d["material"]).expect("encode");
        let mut b: [u8; 16] = derive(CTX_EID, &material)[..16].try_into().expect("16");
        b[6] = (b[6] & 0x0f) | 0x80;
        b[8] = (b[8] & 0x3f) | 0x80;
        assert_eq!(
            uuid::Uuid::from_bytes(b).hyphenated().to_string(),
            s(d, "eid")
        );
        if let Some(raw) = d["raw_name"].as_str() {
            assert_eq!(
                raw.trim().to_lowercase(),
                d["material"][1].as_str().expect("name")
            );
        }
    }
}

/// An imported note's ID (2027-01-02 amendment): the vault derives the committed vector.
#[test]
fn imported_note_ids_match_the_note_source_vector() {
    let v = vectors();
    let case = v["derived_ids"]
        .as_array()
        .expect("ids")
        .iter()
        .find(|d| d["material"][0] == "note-source")
        .expect("a note-source vector");
    let m = |i: usize| case["material"][i].as_str().expect("material");
    assert_eq!(m(1), "paprika");
    let key = fond_store::vault::SourceKey::paprika(m(2)).expect("uid");
    let owner = uuid::Uuid::parse_str(m(3)).expect("owner");
    assert_eq!(
        key.note_source_id(owner).hyphenated().to_string(),
        s(case, "eid")
    );
}

/// End-to-end composition: enumerate the "zone" (records keyed by their actual names), open every
/// record by type, derive keys and names ourselves, carry chain links forward, take the asset reference
/// from the decrypted photo op, and check the stream head and the ready header's seed commitment.
#[test]
fn composed_library_replay() {
    let v = vectors();
    let (keys, lib) = setup(&v);
    let records: Vec<(u8, String, Vec<u8>)> = v["envelopes"]
        .as_array()
        .expect("envelopes")
        .iter()
        .map(|e| {
            (
                u8::try_from(e["kind"].as_u64().expect("kind")).expect("kind"),
                s(e, "name").to_string(),
                unhex(s(e, "record_hex")),
            )
        })
        .collect();

    let headers: Vec<Value> = records
        .iter()
        .filter(|r| r.0 == 1)
        .map(|(k, n, r)| {
            parse_canonical(&open_record(*k, n, r, &keys, &lib, None).expect("header"))
                .expect("json")
        })
        .collect();
    assert_eq!(s(&headers[0], "state"), "seeding");
    assert!(headers[0].get("seed").is_none());
    let ready = &headers[1];
    assert_eq!(s(ready, "state"), "ready");
    assert_eq!(s(ready, "genesis"), s(&ready["seed"], "stream"));

    // Batches: open each with its actual name, then order by authenticated (stream, seq).
    let mut batches: Vec<Value> = records
        .iter()
        .filter(|r| r.0 == 2)
        .map(|(k, n, r)| {
            let body = open_record(*k, n, r, &keys, &lib, None).expect("batch");
            let mut b = parse_canonical(&body).expect("json");
            b["_body_hex"] = Value::String(hex(&body));
            b
        })
        .collect();
    batches.sort_by_key(|b| b["seq"].as_u64());
    let stream = uuid_bytes(s(&batches[0], "stream"));
    let mut link = [0u8; 32];
    let mut ops: Vec<Value> = Vec::new();
    for (i, b) in batches.iter().enumerate() {
        assert_eq!(b["seq"].as_u64(), Some(i as u64 + 1), "contiguous sequence");
        assert_eq!(
            s(b, "prev"),
            hex(&link),
            "batch commits to the previous link"
        );
        link = chain_link(&stream, i as u64 + 1, &link, &unhex(s(b, "_body_hex")));
        ops.extend(b["ops"].as_array().expect("ops").iter().cloned());
    }

    for b in &batches {
        assert!(
            b["frontier"].as_object().expect("frontier").is_empty(),
            "single-stream fixture is causally closed"
        );
    }
    let head = records
        .iter()
        .find(|r| r.0 == 3)
        .map(|(k, n, r)| {
            parse_canonical(&open_record(*k, n, r, &keys, &lib, None).expect("head")).expect("json")
        })
        .expect("head");
    assert_eq!(uuid_bytes(s(&head, "stream")), stream);
    assert_eq!(uuid_bytes(s(&ready["seed"], "stream")), stream);
    assert_eq!(s(ready, "genesis"), s(&head, "stream"));
    assert_eq!(s(&head, "link"), hex(&link));
    assert_eq!(head["seq"].as_u64(), Some(batches.len() as u64));
    assert_eq!(
        s(&ready["seed"], "link"),
        hex(&link),
        "ready header commits to the verified seed chain"
    );
    assert_eq!(ready["seed"]["seq"].as_u64(), Some(batches.len() as u64));

    // Asset: the reference comes from the decrypted photo op, never from fixture metadata.
    let photo = ops
        .iter()
        .find(|o| s(o, "entity") == "photo")
        .expect("photo op");
    let asset_ref = &photo["set"]["asset"];
    let asset_name = record_name(&keys.name, 0x04, &uuid_bytes(s(asset_ref, "id")));
    let (_, _, asset_record) = records
        .iter()
        .find(|r| r.0 == 4 && r.1 == asset_name)
        .expect("asset record at derived name");
    let plain =
        open_record(4, &asset_name, asset_record, &keys, &lib, Some(asset_ref)).expect("asset");
    assert_eq!(plain.len() as u64, asset_ref["len"].as_u64().expect("len"));

    // Deletes travel inside the ciphertext like any other op (N-01).
    let del = ops.iter().find(|o| s(o, "op") == "del").expect("delete op");
    let rev = ops.iter().find(|o| s(o, "op") == "rev").expect("revision");
    assert_eq!(del["covers"][0], rev["id"]);
    let tombstone = ops
        .iter()
        .find(|o| s(o, "entity") == "photo" && o["set"]["deleted"] == Value::Bool(true))
        .expect("photo tombstone");
    assert_eq!(
        tombstone["eid"], photo["eid"],
        "a recipe delete tombstones its live photos in the same batch"
    );

    // Re-sealing every record with its nonce reproduces the generator's bytes.
    for (kind, name, record) in &records {
        let r = if *kind == 4 { Some(asset_ref) } else { None };
        let body = open_record(*kind, name, record, &keys, &lib, r).expect("open");
        let nonce: [u8; 24] = record[11..35].try_into().expect("nonce");
        assert_eq!(
            &seal(*kind, &key_for(*kind, &keys, r), &nonce, &lib, name, &body),
            record,
            "{name}"
        );
    }
}

#[test]
fn negative_envelopes_fail_closed() {
    let v = vectors();
    let (keys, lib) = setup(&v);
    for e in v["negative_envelopes"].as_array().expect("negatives") {
        let kind = u8::try_from(e["kind"].as_u64().expect("kind")).expect("kind");
        let got = open_record(
            kind,
            s(e, "name"),
            &unhex(s(e, "record_hex")),
            &keys,
            &lib,
            e.get("asset_ref"),
        );
        match s(e, "expect") {
            "unsupported" => assert_eq!(got, Err(OpenError::Unsupported), "{}", s(e, "reason")),
            "reject" => {
                let Err(OpenError::Reject(stage)) = got else {
                    panic!("{}: {got:?}", s(e, "reason"))
                };
                assert_eq!(stage, expected_stage(s(e, "reason")), "{}", s(e, "reason"));
            }
            other => panic!("unknown expectation {other}"),
        }
    }
}

/// The stage at which each negative vector must fail, so a vector cannot pass for the wrong reason.
fn expected_stage(reason: &str) -> &'static str {
    match reason {
        "tag"
        | "ciphertext"
        | "nonce"
        | "truncated"
        | "swapped record name"
        | "wrong library id" => "authentication",
        "generation" => "generation",
        "truncated prelude" => "size",
        "kind not expected" => "kind",
        "magic" => "magic",
        "authenticated nonzero padding" => "padding",
        "authenticated body_len too large" | "authenticated padding beyond bucket" => "length",
        "authenticated non-canonical body" => "non-canonical",
        "authenticated body seq does not match record name" => "name binding",
        "magic and version both wrong" => "magic",
        "authenticated body over the kind cap" => "cap",
        "asset record replaced (hash mismatch)" => "asset hash",
        "asset plaintext length mismatch" => "asset length",
        other => panic!("no expected stage for {other}"),
    }
}

fn kit_decode(input: &str) -> Option<Vec<u8>> {
    if !input.is_ascii() {
        return None;
    }
    let t = input.trim_matches(|c: char| c.is_ascii_whitespace());
    let t = if t.len() >= 4 && t.as_bytes()[..4].eq_ignore_ascii_case(b"FK1-") {
        &t[4..]
    } else {
        t
    };
    let mut bits: Vec<u8> = Vec::with_capacity(450);
    let mut n = 0;
    for b in t.bytes().filter(|b| *b != b'-' && !b.is_ascii_whitespace()) {
        let c = match b.to_ascii_uppercase() {
            b'O' => b'0',
            b'I' | b'L' => b'1',
            c => c,
        };
        let idx = CROCK.iter().position(|&a| a == c)?;
        n += 1;
        for j in (0..5).rev() {
            bits.push(((idx >> j) & 1) as u8);
        }
    }
    if n != 90 || bits[448..].iter().any(|&b| b != 0) {
        return None;
    }
    let bytes: Vec<u8> = bits[..448]
        .chunks(8)
        .map(|c| c.iter().fold(0u8, |a, &b| (a << 1) | b))
        .collect();
    let (payload, check) = bytes.split_at(52);
    (derive(CTX_KIT, payload)[..4] == *check).then(|| payload.to_vec())
}

#[test]
fn recovery_kit() {
    let v = vectors();
    let k = &v["kit"];
    let payload = unhex(s(k, "payload_hex"));
    let mut expected_payload = uuid_bytes(s(&v["inputs"], "library_id")).to_vec();
    expected_payload.extend_from_slice(&1u32.to_be_bytes());
    expected_payload.extend_from_slice(&unhex(s(&v["inputs"], "root_hex")));
    assert_eq!(payload, expected_payload);

    let check = &derive(CTX_KIT, &payload)[..4];
    assert_eq!(hex(check), s(k, "check_hex"));
    let code = base32(&[payload.as_slice(), check].concat(), CROCK);
    assert_eq!(code, s(k, "code"));
    let groups: Vec<&str> = (0..90).step_by(5).map(|i| &code[i..i + 5]).collect();
    assert_eq!(format!("FK1-{}", groups.join("-")), s(k, "display"));

    for ok in k["decode_ok"].as_array().expect("ok") {
        assert_eq!(
            kit_decode(ok.as_str().expect("str")),
            Some(payload.clone()),
            "{ok}"
        );
    }
    for bad in k["decode_reject"].as_array().expect("reject") {
        assert_eq!(kit_decode(s(bad, "input")), None, "{}", s(bad, "reason"));
    }
}
