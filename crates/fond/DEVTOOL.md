# fond (CLI) — unreleased developer tool

The CLI (including the TUI, `fond serve`, voice cook mode, and `fond share`) is **not part of the
iPhone + Mac alpha**. It keeps building as a developer tool
([`docs/release-alpha.md`](../../docs/release-alpha.md), OD-1;
[ADR-024](../../docs/adr/024-iphone-mac-first-product-direction.md) D-15):

- **Not released:** `publish = false`, no release binaries, no crates.io package. The release
  workflow is dormant (`.github/dormant-workflows/`).
- **Not in default builds:** outside the workspace `default-members`; build it by name with
  `cargo build -p fond`. CI builds, lints, and tests it in the non-gating *CLI and dormant
  crates* job, which is not part of the required `CI` check. Building it compiles the dormant
  `fond-web` and `fond-voice` crates transitively; that does not bring them back into scope.

## It never opens the app's vault

The CLI works on its own file-based home (ADR-002): `.cook` files plus a plaintext
`<data-dir>/fond.db` index (data dir: `--data-dir` or `FOND_DATA_DIR`, else the platform data
directory — on macOS `~/Library/Application Support/com.kafkade.fond/`). The app keeps its encrypted vault
(`vault.db`, SQLCipher) inside its sandbox container, and the CLI is built without SQLCipher and
has no key, so it cannot open it. Never point `--data-dir` at the app's container: the CLI would
create or migrate a separate plaintext `fond.db` there.

Use it on CLI-owned libraries, for example:

```bash
cargo run -p fond -- --data-dir /tmp/fond-scratch init
cargo run -p fond -- --data-dir /tmp/fond-scratch import paprika ~/Downloads/export.paprikarecipes
```

Moving a CLI library's recipes and photos into the app is the app's Cooklang folder import (#179), not the CLI.
