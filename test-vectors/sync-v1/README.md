# Sync protocol v1 test vectors

Normative known-answer vectors for [ADR-025](../../docs/adr/025-sync-protocol-v1.md): derived keys,
record names, padding, canonical JSON, chain links, derived entity IDs, sealed envelopes (header, op
batches, stream head, asset), negative envelopes that must fail at a specific stage, and the recovery kit.

Two independent implementations must agree byte for byte:

- `generate.py` — Python with libsodium (PyNaCl) and `blake3-py`; produces `vectors.json`.
- `crates/fond-store/tests/sync_v1_vectors.rs` — Rust with RustCrypto `chacha20poly1305` and the `blake3`
  crate; opens and re-seals every envelope and rejects every negative vector.

```sh
python3 -m venv .venv && .venv/bin/pip install pynacl==1.6.2 blake3==1.0.11
.venv/bin/python test-vectors/sync-v1/generate.py > test-vectors/sync-v1/vectors.json
cargo test -p fond-store --test sync_v1_vectors
```

The generator is deterministic (fixed keys, nonces, and IDs), so regenerating must leave `vectors.json`
unchanged unless ADR-025 changes. The keys and nonces here are test values; never use them for real data.
Real seals use fresh random nonces.
