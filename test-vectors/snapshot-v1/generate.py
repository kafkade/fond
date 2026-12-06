#!/usr/bin/env python3
"""Generate fond vault snapshot v1 (FONDSNP1) test vectors (docs/snapshot-format-v1.md).

Independent reference implementation: libsodium (PyNaCl) Argon2id and XChaCha20-Poly1305, the
`blake3` Python package, and Python's `unicodedata` for NFC. The Rust test
`crates/fond-store/tests/snapshot_v1_vectors.rs` re-derives every key, re-encodes every file
byte for byte with RustCrypto, decodes every valid file, and checks that every tampered file
fails.

Reproduce:
    python3 -m venv .venv && .venv/bin/pip install pynacl==1.6.2 blake3==1.0.11
    .venv/bin/python test-vectors/snapshot-v1/generate.py > test-vectors/snapshot-v1/vectors.json

All passphrases, salts, and nonces are fixed test values. Never reuse them for real data.
"""
import json
import struct
import sys
import unicodedata

import blake3
from nacl.bindings import crypto_aead_xchacha20poly1305_ietf_encrypt as xc_seal
from nacl.pwhash import argon2id

MAGIC = b"FONDSNP1"
M_KIB, T, P = 65536, 3, 1
CONTEXT = "fond.snapshot.v1 2026-12-05 payload key"


def header(salt, nonce, chunk):
    return (MAGIC + bytes([1, 1, 0, 0]) + struct.pack("<III", M_KIB, T, P)
            + salt + nonce + struct.pack("<I", chunk))


def keys(passphrase, salt):
    nfc = unicodedata.normalize("NFC", passphrase).encode("utf-8")
    k = argon2id.kdf(32, nfc, salt, opslimit=T, memlimit=M_KIB * 1024)
    return k, blake3.blake3(k, derive_key_context=CONTEXT).digest()


def encode(passphrase, salt, nonce, chunk, payload):
    head = header(salt, nonce, chunk)
    _, key = keys(passphrase, salt)
    # Full chunks while more bytes follow; the final chunk is shorter (maybe empty).
    pieces = []
    rest = payload
    while len(rest) >= chunk:
        pieces.append(rest[:chunk])
        rest = rest[chunk:]
    pieces.append(rest)
    out = bytearray(head)
    for i, pt in enumerate(pieces):
        last = i == len(pieces) - 1
        idx = struct.pack("<Q", i)
        ct = xc_seal(pt, head + idx + bytes([1 if last else 0]), nonce + idx, key)
        out += struct.pack("<I", len(ct)) + ct
    return bytes(out)


def record(kind, body):
    return bytes([kind]) + struct.pack("<I", len(body)) + body


TABLES = {
    "users": ["id", "scope", "owner", "name", "deleted", "created_at", "updated_at"],
    "recipes": ["id", "scope", "owner", "slug", "created_at", "updated_at"],
    "recipe_revisions": ["id", "recipe", "text", "hlc_w", "hlc_c", "created_at"],
    "recipe_revision_parents": ["rev", "parent"],
    "recipe_deletes": ["id", "recipe", "hlc_w", "hlc_c"],
    "recipe_delete_covers": ["del", "rev"],
    "photo_assets": ["id", "len", "plain_hash", "created_at"],
    "photos": ["id", "scope", "owner", "recipe", "asset", "pos", "deleted", "deleted_at", "created_at", "updated_at"],
    "sources": ["id", "scope", "owner", "recipe", "namespace", "key", "imported", "label", "deleted", "created_at", "updated_at"],
    "notes": ["id", "scope", "owner", "recipe", "body", "deleted", "created_at", "updated_at"],
    "ratings": ["id", "scope", "owner", "recipe", "score", "deleted", "created_at", "updated_at"],
    "cook_logs": ["id", "scope", "owner", "recipe", "started", "finished", "steps_done", "steps_total", "notes", "deleted", "created_at", "updated_at"],
    "diets": ["id", "scope", "owner", "kind", "value", "deleted", "created_at", "updated_at"],
    "pantry_items": ["id", "scope", "owner", "name", "present", "qty", "unit", "par", "expiry", "deleted", "created_at", "updated_at"],
    "grocery_lists": ["id", "scope", "owner", "name", "deleted", "created_at", "updated_at"],
    "grocery_items": ["id", "scope", "owner", "list", "name", "checked", "qty", "unit", "aisle", "recipe", "deleted", "created_at", "updated_at"],
    "meal_plans": ["id", "scope", "owner", "name", "start", "deleted", "created_at", "updated_at"],
    "meal_entries": ["id", "scope", "owner", "plan", "date", "meal", "recipe", "deleted", "created_at", "updated_at"],
    "outbox": ["txn", "created_ms", "op_count", "draft_len"],
    "ops": ["id", "txn", "idx", "entity", "eid", "op", "hlc_w", "hlc_c", "draft"],
}


def empty_library_payload():
    """The record stream of a snapshot of an untouched library."""
    manifest = {"format": "fond-snapshot", "version": 1, "vault_format": 1,
                "created": "2026-12-05T00:00:00Z", "app": "vectors", "owner_user": None,
                "tables": TABLES}
    end = {"rows": {t: 0 for t in TABLES}, "assets": 0, "asset_bytes": 0}
    return (record(1, json.dumps(manifest).encode()) + record(4, json.dumps(end).encode()))


def pattern(n):
    return bytes((i * 31 + 7) % 251 for i in range(n))


def hexs(b):
    return b.hex()


def main():
    chunk = 65536
    pw = "correct horse battery staple"
    salt = bytes(range(16))
    nonce = bytes(range(100, 116))
    k, pk = keys(pw, salt)
    nfc_salt = bytes(range(16, 32))

    streams = []
    for name, payload in [
        ("one-chunk", pattern(1000)),
        ("exact-multiple", pattern(chunk)),
        ("two-chunks", pattern(chunk + 100)),
        ("empty-library", empty_library_payload()),
    ]:
        file = encode(pw, salt, nonce, chunk, payload)
        streams.append({
            "name": name, "passphrase": pw, "salt": hexs(salt), "stream_nonce": hexs(nonce),
            "chunk_size": chunk, "payload_len": len(payload),
            "payload": hexs(payload) if name == "empty-library" else None,
            "payload_pattern": None if name == "empty-library" else "(i * 31 + 7) % 251",
            "file_blake3": blake3.blake3(file).hexdigest(), "file_len": len(file),
            "file_head": hexs(file[:200]),
        })

    two = encode(pw, salt, nonce, chunk, pattern(chunk + 100))
    frame1 = 60 + 4 + struct.unpack("<I", two[60:64])[0]
    tamper = [
        {"name": "flip-ciphertext", "op": "flip", "offset": 100},
        {"name": "flip-salt", "op": "flip", "offset": 30},
        {"name": "flip-nonce", "op": "flip", "offset": 45},
        {"name": "flip-chunk-size", "op": "flip", "offset": 58},
        {"name": "flip-last-tag", "op": "flip", "offset": len(two) - 1},
        {"name": "truncate-at-boundary", "op": "truncate", "len": frame1},
        {"name": "truncate-partial-frame", "op": "truncate", "len": len(two) - 3},
        {"name": "truncate-inside-length", "op": "truncate", "len": frame1 + 2},
        {"name": "trailing-byte", "op": "append", "bytes": "00"},
        {"name": "appended-chunk", "op": "append_range", "start": 60, "end": frame1},
        {"name": "swapped-chunks", "op": "swap", "a": 60, "b": frame1},
        {"name": "wrong-passphrase", "op": "passphrase", "passphrase": "correct horse battery stable"},
    ]

    # A stream truncated after END but before its empty final frame.
    exact = encode(pw, salt, nonce, chunk, pattern(chunk))
    exact_first = 60 + 4 + struct.unpack("<I", exact[60:64])[0]

    composed = "caf\u00e9 au lait pass"
    decomposed = "cafe\u0301 au lait pass"
    _, nfc_a = keys(composed, nfc_salt)
    _, nfc_b = keys(decomposed, nfc_salt)
    assert nfc_a == nfc_b

    json.dump({
        "format": "FONDSNP1", "version": 1,
        "kdf": {"algorithm": "argon2id", "version": 19, "m_kib": M_KIB, "t": T, "p": P},
        "payload_key_context": CONTEXT,
        "keys": [
            {"passphrase": pw, "salt": hexs(salt), "argon2": hexs(k), "payload_key": hexs(pk)},
            {"passphrase": composed, "salt": hexs(nfc_salt), "payload_key": hexs(nfc_a)},
            {"passphrase": decomposed, "salt": hexs(nfc_salt), "payload_key": hexs(nfc_b)},
        ],
        "streams": streams,
        "tamper": {"base": "two-chunks", "cases": tamper},
        "truncate_before_empty_final": {"base": "exact-multiple", "len": exact_first},
    }, sys.stdout, indent=2)
    sys.stdout.write("\n")


if __name__ == "__main__":
    main()
