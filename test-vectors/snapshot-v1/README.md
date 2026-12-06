# Vault snapshot v1 test vectors

Vectors for [`docs/snapshot-format-v1.md`](../../docs/snapshot-format-v1.md) (`FONDSNP1`).

- `generate.py` is an independent reference implementation: libsodium (PyNaCl) Argon2id and XChaCha20-Poly1305,
  the `blake3` package, and Python's `unicodedata` NFC.
- `vectors.json` is its output.
- `crates/fond-store/tests/snapshot_v1_vectors.rs` re-derives every key with the Rust implementation, re-encodes
  every file byte for byte, decodes it, and checks that every tampered file fails. A unit test in
  `crates/fond-store/src/vault/tests.rs` restores the empty-library snapshot into a vault.

Reproduce:

```sh
python3 -m venv .venv && .venv/bin/pip install pynacl==1.6.2 blake3==1.0.11
.venv/bin/python test-vectors/snapshot-v1/generate.py > test-vectors/snapshot-v1/vectors.json
cargo test -p fond-store --test snapshot_v1_vectors
```

All passphrases, salts, and nonces are fixed test values. Never reuse them for real data.
