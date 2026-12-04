# Dormant workflows

GitHub Actions only loads workflows from `.github/workflows/`. The files here are kept for
reference and **cannot run**: not on a tag push, not by manual dispatch.

| Workflow | What it did | Why it is dormant |
| --- | --- | --- |
| `release.yml` | On a `v*` tag: built `fond` CLI binaries for five targets, created a GitHub release, and published the library crates, `fond-web`, and `fond` to crates.io | The CLI is an unreleased developer tool (OD-1); the alpha ships through TestFlight |

This is the release cutoff required before any alpha tag ([`docs/release-alpha.md`](../../docs/release-alpha.md),
"Existing out-of-scope code"; ADR-024 D-15; #174). Consequences:

- Pushing a `v*` tag no longer builds CLI binaries, creates a GitHub release, or publishes
  crates.
- Automated crates.io publishing of the library crates is suspended. Reviving it needs a
  separately approved, dependency-closed allowlist of crates to publish — not this workflow
  minus `fond`. The CLI and the dormant crates have `publish = false`.
- The `CARGO_REGISTRY_TOKEN` secret is unused; it is removed through `kafkade/github-infra`
  (`repos/fond/main.tf`).

To revive a workflow, move it back to `.github/workflows/` in a PR that records the scope
decision.
