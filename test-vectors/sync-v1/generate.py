#!/usr/bin/env python3
"""Generate fond sync protocol v1 test vectors (ADR-025).

Independent reference implementation: libsodium (PyNaCl) XChaCha20-Poly1305 and the `blake3`
Python package. The Rust test `crates/fond-store/tests/sync_v1_vectors.rs` re-derives every value
with RustCrypto `chacha20poly1305` and the `blake3` crate.

Reproduce:
    python3 -m venv .venv && .venv/bin/pip install pynacl==1.6.2 blake3==1.0.11
    .venv/bin/python test-vectors/sync-v1/generate.py > test-vectors/sync-v1/vectors.json

All keys, nonces, and IDs are fixed test values. Never reuse them for real data.
"""
import json
import struct
import sys
import uuid

import blake3
import nacl
from nacl.bindings import crypto_aead_xchacha20poly1305_ietf_encrypt as xc_seal

CTX = {
    "header": "fond.sync.v1 2026-12-01 library header key",
    "batch": "fond.sync.v1 2026-12-01 op batch key",
    "head": "fond.sync.v1 2026-12-01 stream head key",
    "name": "fond.sync.v1 2026-12-01 record name key",
    "chain": "fond.sync.v1 2026-12-01 chain link",
    "kit": "fond.sync.v1 2026-12-01 recovery kit check",
    "eid": "fond.sync.v1 2026-12-01 derived entity id",
}
BUCKET = {1: 256, 2: 256, 3: 256, 4: 65536}
B32 = "abcdefghijklmnopqrstuvwxyz234567"
CROCK = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"


def dk(ctx, material):
    return blake3.blake3(material, derive_key_context=ctx).digest()


def h(b):
    return b.hex()


def jcs(obj):
    def check(v):
        if isinstance(v, (bool, str)):
            return
        if isinstance(v, int):
            assert 0 <= v <= 2**53 - 1
            return
        if isinstance(v, list):
            for x in v:
                check(x)
            return
        if isinstance(v, dict):
            for k, x in v.items():
                assert k.isascii()
                check(x)
            return
        raise AssertionError(f"forbidden JSON value {v!r}")

    check(obj)
    return json.dumps(obj, ensure_ascii=False, separators=(",", ":"), sort_keys=True).encode("utf-8")


def base32(data, alphabet):
    bits = int.from_bytes(data, "big")
    nbits = len(data) * 8
    nchars = -(-nbits // 5)
    bits <<= nchars * 5 - nbits
    return "".join(alphabet[(bits >> (5 * (nchars - 1 - i))) & 31] for i in range(nchars))


def record_name(k_name, domain, data):
    return base32(blake3.blake3(bytes([domain]) + data, key=k_name).digest()[:16], B32)


def padded_len(body_len, bucket):
    return -(-(4 + body_len) // bucket) * bucket


def prelude(kind, nonce, version=1, suite=1, generation=1):
    return b"FSE1" + bytes([version, suite, kind]) + struct.pack(">I", generation) + nonce


def aad(pre, library_id, name):
    n = name.encode("ascii")
    return pre + library_id + bytes([len(n)]) + n


def seal(kind, key, nonce, library_id, name, body, *, pad_byte=0, body_len=None, plen=None, **pre_kw):
    pre = prelude(kind, nonce, **pre_kw)
    blen = len(body) if body_len is None else body_len
    total = padded_len(len(body), BUCKET[kind]) if plen is None else plen
    pt = struct.pack(">I", blen) + body
    pt += bytes([pad_byte]) * (total - len(pt))
    return pre + xc_seal(pt, aad(pre, library_id, name), nonce, key)


def chain_link(stream_id, seq, prev, body):
    return dk(CTX["chain"], stream_id + struct.pack(">Q", seq) + prev + blake3.blake3(body).digest())


def derived_eid(parts):
    b = bytearray(dk(CTX["eid"], jcs(parts))[:16])
    b[6] = (b[6] & 0x0F) | 0x80
    b[8] = (b[8] & 0x3F) | 0x80
    return str(uuid.UUID(bytes=bytes(b)))


# Unicode White_Space property (ADR-025 §6.3). Python's str.isspace() differs (it includes U+001C–U+001F),
# so the set is spelled out.
WHITE_SPACE = "".join(map(chr, [*range(0x09, 0x0E), 0x20, 0x85, 0xA0, 0x1680, *range(0x2000, 0x200B),
                                 0x2028, 0x2029, 0x202F, 0x205F, 0x3000]))


def normalize_name(s):
    return s.strip(WHITE_SPACE).lower()


def nonce(i):
    return bytes([0xA0 + i]) * 24


def flip(b, i):
    b = bytearray(b)
    b[i] ^= 0x01
    return bytes(b)


def main():
    root = bytes(range(0x00, 0x20))
    library_id = uuid.UUID("3b7e0c52-9a14-4d6f-b2c8-5e1f0a9d7c43")
    lib = library_id.bytes
    stream_a = uuid.UUID("5f0c1d2e-3a4b-4c6d-8e9f-a0b1c2d3e4f5")
    stream_b = uuid.UUID("6a1b2c3d-4e5f-4061-8273-8495a6b7c8d9")
    user = uuid.UUID("01938a6e-7c00-7000-8000-0000000000aa")
    recipe = uuid.UUID("01938a6e-7c01-7000-8000-000000000010")
    asset_id = uuid.UUID("01938a6e-7c02-7000-8000-000000000020")
    cek = bytes(range(0x40, 0x60))

    keys = {k: dk(CTX[k], root) for k in ("header", "batch", "head", "name")}
    names = {
        "header": "h",
        "batch_a1": record_name(keys["name"], 0x02, stream_a.bytes + struct.pack(">Q", 1)),
        "batch_a2": record_name(keys["name"], 0x02, stream_a.bytes + struct.pack(">Q", 2)),
        "head_a": record_name(keys["name"], 0x03, stream_a.bytes),
        "asset": record_name(keys["name"], 0x04, asset_id.bytes),
    }

    # Recipe text exercising every JCS escape class plus raw non-ASCII and a BOM.
    text = "\ufeff---\r\ntitle: Crème brûlée \"classic\"\r\n---\r\n\tWhisk @eggs{4} \\ path\x01\x08\x0c 🍮\n"
    asset_plain = bytes((i * 7) % 251 for i in range(300))

    header_seeding = {"created": {"c": 0, "w": 1764633600000}, "generation": 1, "genesis": str(stream_a),
                      "library": str(library_id), "min_reader": 1, "state": "seeding", "v": 1}
    header_body = jcs(header_seeding)
    rec_header = seal(1, keys["header"], nonce(1), lib, "h", header_body)

    asset_record = seal(4, cek, nonce(5), lib, names["asset"], asset_plain)
    asset_ref = {"cek": h(cek), "hash": h(blake3.blake3(asset_record).digest()), "id": str(asset_id),
                 "len": len(asset_plain)}

    pantry_raw = "\u3000Crème Fraîche\u00a0 "
    rating_eid = derived_eid(["rating", str(recipe), str(user)])
    pantry_eid = derived_eid(["pantry", normalize_name(pantry_raw)])
    ops1 = [
        {"entity": "recipe", "eid": str(recipe), "hlc": {"c": 0, "w": 1764633601000},
         "id": "01938a6e-7c03-7000-8000-000000000031", "op": "rev", "parents": [], "schema": 1,
         "scope": "household", "text": text},
        {"entity": "recipe", "eid": str(recipe), "hlc": {"c": 1, "w": 1764633601000},
         "id": "01938a6e-7c03-7000-8000-000000000032", "op": "put", "schema": 1, "scope": "household",
         "set": {"slug": "creme-brulee"}},
        {"entity": "photo", "eid": "01938a6e-7c03-7000-8000-000000000033", "hlc": {"c": 2, "w": 1764633601000},
         "id": "01938a6e-7c03-7000-8000-000000000034", "op": "put", "schema": 1, "scope": "household",
         "set": {"asset": asset_ref, "deleted": False, "pos": 0, "recipe": str(recipe)}},
    ]
    zero = bytes(32)
    batch1 = {"frontier": {}, "ops": ops1, "prev": h(zero), "seq": 1, "stream": str(stream_a), "v": 1}
    body1 = jcs(batch1)
    link1 = chain_link(stream_a.bytes, 1, zero, body1)

    ops2 = [
        {"entity": "rating", "eid": rating_eid, "hlc": {"c": 0, "w": 1764633700000},
         "id": "01938a6e-7c04-7000-8000-000000000041", "op": "put", "owner": str(user), "schema": 1,
         "scope": "personal", "set": {"deleted": False, "recipe": str(recipe), "score": 5}},
        {"entity": "pantry_item", "eid": pantry_eid, "hlc": {"c": 1, "w": 1764633700000},
         "id": "01938a6e-7c04-7000-8000-000000000042", "op": "put", "schema": 1, "scope": "household",
         "set": {"deleted": False, "name": "Crème Fraîche", "present": True}, "unset": ["expiry", "qty"]},
        {"covers": ["01938a6e-7c03-7000-8000-000000000031"], "entity": "recipe", "eid": str(recipe),
         "hlc": {"c": 2, "w": 1764633700000}, "id": "01938a6e-7c04-7000-8000-000000000043", "op": "del",
         "schema": 1, "scope": "household"},
        {"entity": "photo", "eid": "01938a6e-7c03-7000-8000-000000000033", "hlc": {"c": 3, "w": 1764633700000},
         "id": "01938a6e-7c04-7000-8000-000000000044", "op": "put", "schema": 1, "scope": "household",
         "set": {"deleted": True}},
    ]
    batch2 = {"frontier": {}, "ops": ops2, "prev": h(link1), "seq": 2,
              "stream": str(stream_a), "v": 1}
    body2 = jcs(batch2)
    link2 = chain_link(stream_a.bytes, 2, link1, body2)

    rec_b1 = seal(2, keys["batch"], nonce(2), lib, names["batch_a1"], body1)
    rec_b2 = seal(2, keys["batch"], nonce(3), lib, names["batch_a2"], body2)
    head_body = jcs({"link": h(link2), "seq": 2, "stream": str(stream_a), "v": 1})
    rec_head = seal(3, keys["head"], nonce(4), lib, names["head_a"], head_body)
    header_ready = dict(header_seeding, state="ready", seed={"link": h(link2), "seq": 2, "stream": str(stream_a)})
    header_ready_body = jcs(header_ready)
    rec_header_ready = seal(1, keys["header"], nonce(7), lib, "h", header_ready_body)

    kit_payload = lib + struct.pack(">I", 1) + root
    kit_check = dk(CTX["kit"], kit_payload)[:4]
    code = base32(kit_payload + kit_check, CROCK)
    assert len(code) == 90 and CROCK.index(code[-1]) % 4 == 0
    display = "FK1-" + "-".join(code[i:i + 5] for i in range(0, 90, 5))
    sloppy = "fk1-" + " ".join(code[i:i + 5] for i in range(0, 90, 5)).lower().replace("0", "o").replace("1", "l")
    bad = list(code)
    bad[10] = CROCK[(CROCK.index(bad[10]) + 1) % 32]
    pad_bits = code[:-1] + CROCK[CROCK.index(code[-1]) | 1]
    with_u = code[:10] + "U" + code[11:]

    def env(name, kind, record, key_name, expect="ok", reason=None, body=None, **extra):
        v = {"name": name, "kind": kind, "key": key_name, "record_hex": h(record), "expect": expect}
        if body is not None:
            v["body_hex"] = h(body)
        if reason:
            v["reason"] = reason
        v.update(extra)
        return v

    n1 = names["batch_a1"]
    sem = {"stream": str(stream_a), "seq": 1}
    negative = [
        env(n1, 2, flip(rec_b1, len(rec_b1) - 1), "batch", "reject", "tag", **sem),
        env(n1, 2, flip(rec_b1, 40), "batch", "reject", "ciphertext", **sem),
        env(n1, 2, flip(rec_b1, 10), "batch", "reject", "generation", **sem),
        env(n1, 2, flip(rec_b1, 20), "batch", "reject", "nonce", **sem),
        env(n1, 2, rec_b1[:-1], "batch", "reject", "truncated", **sem),
        env(n1, 2, rec_b1[:20], "batch", "reject", "truncated prelude", **sem),
        env(n1, 3, rec_b1, "head", "reject", "kind not expected", **sem),
        env(names["batch_a2"], 2, rec_b1, "batch", "reject", "swapped record name",
            stream=str(stream_a), seq=2),
        env(n1, 2, b"FSE2" + rec_b1[4:], "batch", "reject", "magic", **sem),
        env(n1, 2, seal(2, keys["batch"], nonce(6), lib, n1, body1, version=2), "batch", "unsupported",
            "version", **sem),
        env(n1, 2, seal(2, keys["batch"], nonce(6), lib, n1, body1, version=2)[:4].replace(b"FSE1", b"FSE2")
            + seal(2, keys["batch"], nonce(6), lib, n1, body1, version=2)[4:], "batch", "reject",
            "magic and version both wrong", **sem),
        env(n1, 2, seal(2, keys["batch"], nonce(6), lib, n1, jcs(dict(batch1, v=2))), "batch", "unsupported",
            "authenticated body version", **sem),
        env(n1, 2, seal(2, keys["batch"], nonce(6), lib, n1, body1, suite=2), "batch", "unsupported",
            "suite", **sem),
        env(n1, 2, seal(2, keys["batch"], nonce(6), bytes(16), n1, body1), "batch", "reject",
            "wrong library id", **sem),
        env(n1, 2, seal(2, keys["batch"], nonce(6), lib, n1, body1, pad_byte=1), "batch", "reject",
            "authenticated nonzero padding", **sem),
        env(n1, 2, seal(2, keys["batch"], nonce(6), lib, n1, body1, body_len=len(body1) + 9999), "batch",
            "reject", "authenticated body_len too large", **sem),
        env(n1, 2, seal(2, keys["batch"], nonce(6), lib, n1, body1, plen=padded_len(len(body1), 256) + 256),
            "batch", "reject", "authenticated padding beyond bucket", **sem),
        env(n1, 2, seal(2, keys["batch"], nonce(6), lib, n1, json.dumps(batch1).encode()), "batch", "reject",
            "authenticated non-canonical body", **sem),
        env(n1, 2, seal(2, keys["batch"], nonce(6), lib, n1, jcs(dict(batch1, seq=2))), "batch", "reject",
            "authenticated body seq does not match record name", **sem),
        env("h", 1, seal(1, keys["header"], nonce(6), lib, "h", jcs(dict(header_seeding, pad="x" * 3900))),
            "header", "reject", "authenticated body over the kind cap"),
        env(names["asset"], 4, seal(4, cek, nonce(8), lib, names["asset"], asset_plain[::-1]), "cek", "reject",
            "asset record replaced (hash mismatch)", asset_ref=asset_ref),
        env(names["asset"], 4, asset_record, "cek", "reject", "asset plaintext length mismatch",
            asset_ref=dict(asset_ref, len=len(asset_plain) + 1)),
        env(names["asset"], 4, seal(4, cek, nonce(8), lib, names["asset"], asset_plain, version=2), "cek",
            "unsupported", "asset with unsupported version (hash also mismatches)", asset_ref=asset_ref),
    ]

    out = {
        "format": "fond-sync-v1-vectors",
        "spec": "docs/adr/025-sync-protocol-v1.md",
        "status": "NORMATIVE",
        "generator": {"python": sys.version.split()[0], "pynacl": nacl.__version__,
                      "aead": "libsodium crypto_aead_xchacha20poly1305_ietf", "blake3": "blake3-py"},
        "contexts": CTX,
        "inputs": {"root_hex": h(root), "library_id": str(library_id), "stream_a": str(stream_a),
                   "stream_b": str(stream_b), "user": str(user), "recipe": str(recipe),
                   "asset_id": str(asset_id), "cek_hex": h(cek)},
        "derived_keys": {k: h(v) for k, v in keys.items()},
        "record_names": [
            {"domain": 2, "input_hex": h(stream_a.bytes + struct.pack(">Q", 1)), "name": names["batch_a1"]},
            {"domain": 2, "input_hex": h(stream_a.bytes + struct.pack(">Q", 2)), "name": names["batch_a2"]},
            {"domain": 3, "input_hex": h(stream_a.bytes), "name": names["head_a"]},
            {"domain": 4, "input_hex": h(asset_id.bytes), "name": names["asset"]},
        ],
        "padding": [{"body_len": n, "bucket": b, "plaintext_len": padded_len(n, b)}
                    for b in (256, 65536) for n in (0, 1, 251, 252, 253, 1000, 65532, 65533)],
        "derived_ids": [
            {"material": ["rating", str(recipe), str(user)], "eid": rating_eid},
            {"raw_name": pantry_raw, "material": ["pantry", normalize_name(pantry_raw)], "eid": pantry_eid},
            {"material": ["source", "paprika", "A1B2C3D4-E5F6-4711-8899-AABBCCDDEEFF"],
             "eid": derived_eid(["source", "paprika", "A1B2C3D4-E5F6-4711-8899-AABBCCDDEEFF"])},
            {"material": ["diet", str(user), "allergen", "sesame"],
             "eid": derived_eid(["diet", str(user), "allergen", "sesame"])},
            {"material": ["note-source", "paprika", "A1B2C3D4-E5F6-4711-8899-AABBCCDDEEFF", str(user)],
             "eid": derived_eid(["note-source", "paprika", "A1B2C3D4-E5F6-4711-8899-AABBCCDDEEFF", str(user)])},
        ],
        "chain": [
            {"stream": str(stream_a), "seq": 1, "prev_hex": h(zero), "body_hex": h(body1), "link_hex": h(link1)},
            {"stream": str(stream_a), "seq": 2, "prev_hex": h(link1), "body_hex": h(body2), "link_hex": h(link2)},
        ],
        "jcs": [
            {"value": batch1, "canonical_hex": h(body1)},
            {"value": batch2, "canonical_hex": h(body2)},
            {"value": header_seeding, "canonical_hex": h(header_body)},
            {"value": {"frontier": {str(stream_b): 7, "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0": 3}, "ops": [], "prev": h(zero),
                       "seq": 1, "stream": str(stream_a), "v": 1},
             "canonical_hex": h(jcs({"frontier": {str(stream_b): 7, "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0": 3},
                                     "ops": [], "prev": h(zero), "seq": 1, "stream": str(stream_a), "v": 1}))},
        ],
        "envelopes": [
            env("h", 1, rec_header, "header", body=header_body),
            env("h", 1, rec_header_ready, "header", body=header_ready_body),
            env(names["batch_a1"], 2, rec_b1, "batch", body=body1, stream=str(stream_a), seq=1),
            env(names["batch_a2"], 2, rec_b2, "batch", body=body2, stream=str(stream_a), seq=2),
            env(names["head_a"], 3, rec_head, "head", body=head_body, stream=str(stream_a), seq=2),
            env(names["asset"], 4, asset_record, "cek", body=asset_plain, asset_ref=asset_ref),
        ],
        "negative_envelopes": negative,
        "kit": {
            "payload_hex": h(kit_payload), "check_hex": h(kit_check), "code": code, "display": display,
            "decode_ok": [display, code, sloppy],
            "decode_reject": [
                {"input": "FK1-" + "".join(bad), "reason": "check mismatch"},
                {"input": with_u, "reason": "U is not in the alphabet"},
                {"input": code[:-1], "reason": "wrong length"},
                {"input": pad_bits, "reason": "nonzero padding bits"},
                {"input": "FK1\u2013" + code, "reason": "non-ASCII separator"},
                {"input": code[:5] + "\uff10" + code[6:], "reason": "non-ASCII digit"},
            ],
        },
    }
    json.dump(out, sys.stdout, indent=1, ensure_ascii=False)
    sys.stdout.write("\n")


if __name__ == "__main__":
    main()
