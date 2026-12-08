//! The sync-v1 vectors (`test-vectors/sync-v1/`) through the production code:
//! derived keys, record names, padding, the recovery kit, every envelope
//! (opened and re-sealed byte for byte), and every negative case with its
//! outcome class and stage.

use fond_sync::envelope::{self, AssetRef, Expect, Kind, OpenError, Stage};
use fond_sync::header::{self, State};
use fond_sync::{KitError, RootKey, decode_kit, encode_kit, hex, record_name, unhex};
use serde_json::Value;
use uuid::Uuid;

fn vectors() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../test-vectors/sync-v1/vectors.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_else(|| panic!("missing {k}"))
}

fn key(v: &Value) -> RootKey {
    let root: [u8; 32] = unhex(s(&v["inputs"], "root_hex"))
        .unwrap()
        .try_into()
        .unwrap();
    RootKey::from_parts(
        Uuid::parse_str(s(&v["inputs"], "library_id")).unwrap(),
        1,
        root,
    )
}

fn kind(v: &Value) -> Kind {
    match v["kind"].as_u64().unwrap() {
        1 => Kind::Header,
        2 => Kind::Batch,
        3 => Kind::Head,
        _ => Kind::Asset,
    }
}

fn asset_ref(r: &Value) -> AssetRef {
    AssetRef {
        id: Uuid::parse_str(s(r, "id")).unwrap(),
        hash: unhex(s(r, "hash")).unwrap().try_into().unwrap(),
        len: r["len"].as_u64().unwrap(),
        cek: zeroize::Zeroizing::new(unhex(s(r, "cek")).unwrap().try_into().unwrap()),
    }
}

#[test]
fn derived_keys_names_and_padding() {
    let v = vectors();
    let k = key(&v).derived();
    let d = &v["derived_keys"];
    assert_eq!(s(d, "header"), hex(&*k.header));
    assert_eq!(s(d, "batch"), hex(&*k.batch));
    assert_eq!(s(d, "head"), hex(&*k.head));
    assert_eq!(s(d, "name"), hex(&*k.name));
    for r in v["record_names"].as_array().unwrap() {
        let domain = u8::try_from(r["domain"].as_u64().unwrap()).unwrap();
        assert_eq!(
            record_name(&k.name, domain, &unhex(s(r, "input_hex")).unwrap()),
            s(r, "name")
        );
    }
    for p in v["padding"].as_array().unwrap() {
        let got = envelope::padded_len(
            p["body_len"].as_u64().unwrap() as usize,
            p["bucket"].as_u64().unwrap() as usize,
        );
        assert_eq!(got as u64, p["plaintext_len"].as_u64().unwrap());
    }
}

#[test]
fn recovery_kit_encodes_decodes_and_refuses() {
    let v = vectors();
    let k = &v["kit"];
    let root = key(&v);
    assert_eq!(hex(&*root.payload()), s(k, "payload_hex"));
    assert_eq!(*encode_kit(&root), s(k, "display"));
    for ok in k["decode_ok"].as_array().unwrap() {
        assert_eq!(decode_kit(ok.as_str().unwrap()), Ok(root.clone()), "{ok}");
    }
    for bad in k["decode_reject"].as_array().unwrap() {
        assert!(decode_kit(s(bad, "input")).is_err(), "{}", s(bad, "reason"));
    }
    // A typing error is caught by the check, not mistaken for another key.
    let display = s(k, "display");
    let last = display.chars().last().unwrap();
    let typo = format!(
        "{}{}",
        &display[..display.len() - 1],
        if last == 'Z' { 'Y' } else { 'Z' }
    );
    assert!(matches!(
        decode_kit(&typo),
        Err(KitError::BadCheck | KitError::Malformed)
    ));
}

#[test]
fn every_envelope_opens_and_reseals_byte_for_byte() {
    let v = vectors();
    let root = key(&v);
    let keys = root.derived();
    // The asset's reference comes from the decrypted photo op.
    let mut asset: Option<AssetRef> = None;
    let mut records: Vec<(Kind, String, Vec<u8>)> = v["envelopes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                kind(e),
                s(e, "name").to_string(),
                unhex(s(e, "record_hex")).unwrap(),
            )
        })
        .collect();
    records.sort_by_key(|r| r.0 as u8);
    let mut states = Vec::new();
    for (k, name, record) in &records {
        let expect = Expect {
            library_id: root.library_id,
            generation: 1,
            keys: &keys,
            asset: asset.as_ref(),
        };
        let opened =
            envelope::open(*k, name, record, &expect).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        if *k == Kind::Header {
            states.push(header::open_header(&root, record).unwrap().state);
        }
        if *k == Kind::Batch {
            for op in opened.json.as_ref().unwrap()["ops"].as_array().unwrap() {
                if op["entity"] == "photo" && op["set"].get("asset").is_some() {
                    asset = Some(asset_ref(&op["set"]["asset"]));
                }
            }
        }
        let key: [u8; 32] = match k {
            Kind::Header => *keys.header,
            Kind::Batch => *keys.batch,
            Kind::Head => *keys.head,
            Kind::Asset => *asset.as_ref().unwrap().cek,
        };
        let nonce: [u8; 24] = record[11..35].try_into().unwrap();
        let resealed =
            envelope::seal_with_nonce(*k, 1, root.library_id, name, &key, &nonce, &opened.body)
                .unwrap();
        assert_eq!(&resealed, record, "{name}");
    }
    assert_eq!(states, [State::Seeding, State::Ready]);
}

#[test]
fn negative_envelopes_fail_with_their_class_and_stage() {
    let v = vectors();
    let root = key(&v);
    let keys = root.derived();
    for e in v["negative_envelopes"].as_array().unwrap() {
        let asset = e.get("asset_ref").map(asset_ref);
        let expect = Expect {
            library_id: root.library_id,
            generation: 1,
            keys: &keys,
            asset: asset.as_ref(),
        };
        let got = envelope::open(
            kind(e),
            s(e, "name"),
            &unhex(s(e, "record_hex")).unwrap(),
            &expect,
        );
        let reason = s(e, "reason");
        let want = match reason {
            "version" | "suite" | "unknown version" | "newer body version" => {
                OpenError::Unsupported
            }
            "tag"
            | "ciphertext"
            | "nonce"
            | "truncated"
            | "swapped record name"
            | "wrong library id" => OpenError::Unreadable(Stage::Authentication),
            "generation" => OpenError::Unreadable(Stage::Generation),
            "truncated prelude" => OpenError::Unreadable(Stage::Size),
            "kind not expected" => OpenError::Unreadable(Stage::Kind),
            "magic" | "magic and version both wrong" => OpenError::Unreadable(Stage::Magic),
            "asset record replaced (hash mismatch)" => OpenError::Unreadable(Stage::AssetHash),
            "authenticated nonzero padding" => OpenError::Attributed(Stage::Padding),
            "authenticated body_len too large" | "authenticated padding beyond bucket" => {
                OpenError::Attributed(Stage::Length)
            }
            "authenticated non-canonical body" => OpenError::Attributed(Stage::NonCanonical),
            "authenticated body seq does not match record name" => {
                OpenError::Attributed(Stage::NameBinding)
            }
            "authenticated body over the kind cap" => OpenError::Attributed(Stage::Cap),
            "asset plaintext length mismatch" => OpenError::Attributed(Stage::AssetLength),
            other if s(e, "expect") == "unsupported" => {
                let _ = other;
                OpenError::Unsupported
            }
            other => panic!("no expected outcome for {other}"),
        };
        assert_eq!(got, Err(want), "{reason}");
    }
}

/// The batch, head, chain, and asset writers reproduce the vectors byte for
/// byte, starting from local drafts (asset references `{"id","len"}`).
#[test]
fn batch_head_and_asset_writers_reproduce_the_vectors() {
    use fond_sync::batch::{self, BatchBody, HeadBody};
    use std::collections::BTreeMap;

    let v = vectors();
    let root = key(&v);
    let keys = root.derived();
    let jcs = v["jcs"].as_array().unwrap();
    let envelopes = v["envelopes"].as_array().unwrap();
    let asset_env = envelopes.iter().find(|e| e["kind"] == 4).unwrap();
    let r = asset_ref(&asset_env["asset_ref"]);

    let mut prev = batch::ZERO_LINK;
    for (i, chain) in v["chain"].as_array().unwrap().iter().enumerate() {
        let expected = &jcs[i]["value"];
        let stream = Uuid::parse_str(s(expected, "stream")).unwrap();
        let seq = expected["seq"].as_u64().unwrap();
        // Local drafts: complete asset references reduced to `{id, len}`.
        let mut ops: Vec<Value> = expected["ops"].as_array().unwrap().clone();
        for op in &mut ops {
            if let Some(a) = op.pointer_mut("/set/asset") {
                *a = serde_json::json!({"id": a["id"], "len": a["len"]});
            }
        }
        for op in &mut ops {
            if let Some((id, len)) = batch::local_asset(op) {
                assert_eq!((id, len), (r.id, r.len));
                batch::complete_asset(op, batch::asset_ref_json(id, &r.cek, &r.hash, len));
            }
        }
        let body = BatchBody {
            frontier: BTreeMap::new(),
            ops,
            prev,
            seq,
            stream,
        }
        .encode()
        .unwrap();
        assert_eq!(hex(&body), s(&jcs[i], "canonical_hex"), "batch {seq} body");
        assert_eq!(s(chain, "body_hex"), hex(&body));
        let parsed = BatchBody::parse(&serde_json::from_slice(&body).unwrap()).unwrap();
        assert_eq!(parsed.encode().unwrap(), body);
        let link = batch::chain_link(stream, seq, &prev, &body);
        assert_eq!(hex(&link), s(chain, "link_hex"), "batch {seq} link");
        let env = envelopes
            .iter()
            .find(|e| e["kind"] == 2 && e["seq"] == seq)
            .unwrap();
        assert_eq!(batch::batch_name(&keys, stream, seq), s(env, "name"));
        prev = link;
    }

    // The frontier example encodes canonically too.
    let f = &jcs[3]["value"];
    let frontier: BTreeMap<Uuid, u64> = f["frontier"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, n)| (Uuid::parse_str(k).unwrap(), n.as_u64().unwrap()))
        .collect();
    let body = BatchBody {
        frontier,
        ops: Vec::new(),
        prev: batch::ZERO_LINK,
        seq: 1,
        stream: Uuid::parse_str(s(f, "stream")).unwrap(),
    }
    .encode()
    .unwrap();
    assert_eq!(hex(&body), s(&jcs[3], "canonical_hex"));

    // The head after batch 2.
    let head_env = envelopes.iter().find(|e| e["kind"] == 3).unwrap();
    let stream = Uuid::parse_str(s(head_env, "stream")).unwrap();
    let head = HeadBody {
        link: prev,
        seq: 2,
        stream,
    };
    assert_eq!(hex(&head.encode()), s(head_env, "body_hex"));
    assert_eq!(batch::head_name(&keys, stream), s(head_env, "name"));
    let parsed = HeadBody::parse(&serde_json::from_slice(&head.encode()).unwrap()).unwrap();
    assert_eq!(parsed, head);

    // The asset record re-seals byte for byte under its key and nonce.
    let plain = unhex(s(asset_env, "body_hex")).unwrap();
    let sealed = batch::reseal_asset(&root, r.id, &plain, &r.cek, &[0xa5; 24]).unwrap();
    assert_eq!(hex(&sealed.record.bytes), s(asset_env, "record_hex"));
    assert_eq!(sealed.hash, r.hash);
    assert_eq!(sealed.record.name, s(asset_env, "name"));
}

/// Swapped records and assets never open (N-01).
#[test]
fn swapped_records_and_assets_are_rejected() {
    use fond_sync::batch;

    let v = vectors();
    let root = key(&v);
    let keys = root.derived();
    let envelopes = v["envelopes"].as_array().unwrap();
    let expect = |asset| Expect {
        library_id: root.library_id,
        generation: 1,
        keys: &keys,
        asset,
    };
    let b1 = envelopes
        .iter()
        .find(|e| e["kind"] == 2 && e["seq"] == 1)
        .unwrap();
    let b2 = envelopes
        .iter()
        .find(|e| e["kind"] == 2 && e["seq"] == 2)
        .unwrap();
    // Batch 2's record under batch 1's name, and as a head.
    let rec2 = unhex(s(b2, "record_hex")).unwrap();
    assert_eq!(
        envelope::open(Kind::Batch, s(b1, "name"), &rec2, &expect(None)),
        Err(OpenError::Unreadable(Stage::Authentication))
    );
    let head = envelopes.iter().find(|e| e["kind"] == 3).unwrap();
    assert_eq!(
        envelope::open(Kind::Head, s(head, "name"), &rec2, &expect(None)),
        Err(OpenError::Unreadable(Stage::Kind))
    );
    // An asset presented for another asset's reference.
    let asset_env = envelopes.iter().find(|e| e["kind"] == 4).unwrap();
    let plain = unhex(s(asset_env, "body_hex")).unwrap();
    let r = asset_ref(&asset_env["asset_ref"]);
    let other_id = Uuid::now_v7();
    let other = batch::seal_new_asset(&root, other_id, &plain).unwrap();
    let other_ref = AssetRef {
        id: other_id,
        hash: other.hash,
        len: plain.len() as u64,
        cek: other.cek.clone(),
    };
    let original = unhex(s(asset_env, "record_hex")).unwrap();
    // The original record under the other asset's name: wrong hash.
    assert_eq!(
        envelope::open(
            Kind::Asset,
            &other.record.name,
            &original,
            &expect(Some(&other_ref))
        ),
        Err(OpenError::Unreadable(Stage::AssetHash))
    );
    // The other record under the original's name: wrong name for the reference.
    assert_eq!(
        envelope::open(
            Kind::Asset,
            s(asset_env, "name"),
            &other.record.bytes,
            &expect(Some(&other_ref))
        ),
        Err(OpenError::Unreadable(Stage::AssetName))
    );
    // The other record against the original reference: wrong hash.
    assert_eq!(
        envelope::open(
            Kind::Asset,
            s(asset_env, "name"),
            &other.record.bytes,
            &expect(Some(&r))
        ),
        Err(OpenError::Unreadable(Stage::AssetHash))
    );
    // Each opens only with its own reference.
    assert!(
        envelope::open(
            Kind::Asset,
            &other.record.name,
            &other.record.bytes,
            &expect(Some(&other_ref))
        )
        .is_ok()
    );
}
