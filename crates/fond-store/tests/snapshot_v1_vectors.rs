//! FONDSNP1 test vectors (docs/snapshot-format-v1.md): every key is re-derived,
//! every file re-encoded byte for byte and decoded, and every tampered file
//! fails. The vectors come from an independent Python generator
//! (`test-vectors/snapshot-v1/generate.py`, libsodium + blake3).

use fond_store::vault::{
    ChunkReader, ChunkWriter, SnapshotHeader, normalize_passphrase, payload_key,
    read_snapshot_header,
};
use serde_json::Value;

const VECTORS: &str = include_str!("../../../test-vectors/snapshot-v1/vectors.json");

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn arr16(v: &Value) -> [u8; 16] {
    hex(v.as_str().unwrap()).try_into().unwrap()
}

fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| ((i * 31 + 7) % 251) as u8).collect()
}

fn header(case: &Value) -> SnapshotHeader {
    SnapshotHeader {
        m_kib: 65_536,
        t: 3,
        p: 1,
        salt: arr16(&case["salt"]),
        stream_nonce: arr16(&case["stream_nonce"]),
        chunk_size: case["chunk_size"].as_u64().unwrap() as u32,
    }
}

fn payload_of(case: &Value) -> Vec<u8> {
    match case["payload"].as_str() {
        Some(h) => hex(h),
        None => pattern(case["payload_len"].as_u64().unwrap() as usize),
    }
}

fn encode(case: &Value) -> Vec<u8> {
    let header = header(case);
    let pass = normalize_passphrase(case["passphrase"].as_str().unwrap()).unwrap();
    let key = payload_key(&pass, &header).unwrap();
    let mut w = ChunkWriter::new(Vec::new(), &header, &key).unwrap();
    w.write_all(&payload_of(case)).unwrap();
    w.finish().unwrap()
}

/// Decode a whole file's plaintext, or fail.
fn decode(file: &[u8], passphrase: &str) -> Result<Vec<u8>, String> {
    let mut input = file;
    let header = read_snapshot_header(&mut input).map_err(|e| e.to_string())?;
    let pass = normalize_passphrase(passphrase).map_err(|e| e.to_string())?;
    let key = payload_key(&pass, &header).map_err(|e| e.to_string())?;
    let mut r = ChunkReader::new(input, &header, &key).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    while !r.at_end().map_err(|e| e.to_string())? {
        let mut b = [0u8; 1];
        r.read_exact(&mut b).map_err(|e| e.to_string())?;
        out.push(b[0]);
    }
    Ok(out)
}

#[test]
fn keys_match_the_reference() {
    let v: Value = serde_json::from_str(VECTORS).unwrap();
    assert_eq!(
        v["payload_key_context"].as_str().unwrap(),
        fond_store::vault::PAYLOAD_KEY_CONTEXT
    );
    for k in v["keys"].as_array().unwrap() {
        let header = SnapshotHeader {
            m_kib: 65_536,
            t: 3,
            p: 1,
            salt: arr16(&k["salt"]),
            stream_nonce: [0; 16],
            chunk_size: 1 << 20,
        };
        let pass = normalize_passphrase(k["passphrase"].as_str().unwrap()).unwrap();
        let key = payload_key(&pass, &header).unwrap();
        assert_eq!(key.to_vec(), hex(k["payload_key"].as_str().unwrap()));
    }
}

#[test]
fn streams_encode_byte_for_byte_and_decode() {
    let v: Value = serde_json::from_str(VECTORS).unwrap();
    for case in v["streams"].as_array().unwrap() {
        let file = encode(case);
        assert_eq!(file.len() as u64, case["file_len"].as_u64().unwrap());
        assert_eq!(
            blake3::hash(&file).to_hex().as_str(),
            case["file_blake3"].as_str().unwrap(),
            "{}",
            case["name"]
        );
        assert_eq!(
            hex(case["file_head"].as_str().unwrap()),
            file[..200.min(file.len())]
        );
        let pt = decode(&file, case["passphrase"].as_str().unwrap()).unwrap();
        assert_eq!(pt, payload_of(case));
    }
}

#[test]
fn every_tampered_file_fails_closed() {
    let v: Value = serde_json::from_str(VECTORS).unwrap();
    let streams = v["streams"].as_array().unwrap();
    let find = |name: &str| streams.iter().find(|s| s["name"] == name).unwrap();
    let base = find(v["tamper"]["base"].as_str().unwrap());
    let good = encode(base);
    let pass = base["passphrase"].as_str().unwrap();
    assert!(decode(&good, pass).is_ok());
    for case in v["tamper"]["cases"].as_array().unwrap() {
        let mut file = good.clone();
        let mut passphrase = pass.to_string();
        let n = |k: &str| case[k].as_u64().unwrap() as usize;
        match case["op"].as_str().unwrap() {
            "flip" => file[n("offset")] ^= 1,
            "truncate" => file.truncate(n("len")),
            "append" => file.extend(hex(case["bytes"].as_str().unwrap())),
            "append_range" => {
                let extra = good[n("start")..n("end")].to_vec();
                file.extend(extra);
            }
            "swap" => {
                let (a, b) = (n("a"), n("b"));
                let mut swapped = good[..a].to_vec();
                swapped.extend_from_slice(&good[b..]);
                swapped.extend_from_slice(&good[a..b]);
                file = swapped;
            }
            "passphrase" => passphrase = case["passphrase"].as_str().unwrap().to_string(),
            other => panic!("unknown op {other}"),
        }
        assert!(
            decode(&file, &passphrase).is_err(),
            "{} must fail",
            case["name"]
        );
    }
    let t = &v["truncate_before_empty_final"];
    let exact = encode(find(t["base"].as_str().unwrap()));
    let len = t["len"].as_u64().unwrap() as usize;
    assert!(decode(&exact[..len], pass).is_err());
}
