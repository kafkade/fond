# fond-voice — dormant

Voice cook mode (`fond cook --voice`, ADR-018) is **out of scope for the iPhone + Mac alpha** and
kept in the repository dormant ([`docs/release-alpha.md`](../../docs/release-alpha.md), "Existing
out-of-scope code"; [ADR-024](../../docs/adr/024-iphone-mac-first-product-direction.md) D-01, D-15).

- Not released: `publish = false`; no release artifacts.
- Not in the workspace `default-members` or the required `CI` check. It still compiles and its
  tests run in the non-gating *CLI and dormant crates* job, because the CLI developer tool
  depends on it.

Do not add features here. Reviving it needs an explicit scope decision in `docs/release-alpha.md`
(or a later release scope), then restoring what the list above turns off. If it stays unused, it
may be removed later.
