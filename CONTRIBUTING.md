# Contributing to fond

Thank you for your interest in contributing to fond!

**Outside code isn't accepted for now.** fond is licensed under AGPL-3.0-only, and there isn't yet a rule for taking
in code from others that can ship in the App Store ([kafkade's licensing decision](https://github.com/kafkade/kafkade-core/blob/main/docs/licensing.md)). Bug reports and feature
ideas are welcome.

## Code of Conduct

Be respectful, constructive, and inclusive. We're building a tool for home cooks — let's treat each other well.

## How to Contribute

### Reporting Bugs

- Open an issue using the bug report template
- Include steps to reproduce, expected behavior, and actual behavior
- Include platform (Linux/macOS/Windows) and version information

### Suggesting Features

- Open an issue using the feature request template
- Describe the use case and how it aligns with fond's local-first, data-ownership principles
- Note: features that require a server for core functionality will not be accepted

### Adding an Importer

- Importers will be a great way to contribute once outside code is accepted (see the top of this guide). Until then,
  suggest a source with an issue; the `area/import` label lists requested ones
- Each importer lives in `fond-import/` and implements the `Importer` trait
- Importers must support: `--dry-run`, idempotent re-import via source IDs, and provenance tracking
- Clean recipes write immediately; ambiguous ones queue for `fond review`
- Include test fixtures (real or anonymized export files) in `tests/fixtures/`

### Pull Requests

1. Fork the repository
2. Create a feature branch (`git checkout -b feature/my-feature`)
3. Make your changes
4. Ensure all checks pass: `cargo fmt --all --check && cargo clippy -- -D warnings && cargo test`. Without `-p` or `--workspace`, these cover the workspace `default-members`: the active crates of the iPhone + Mac alpha, which the required `CI` check gates. The CLI and dormant crates are checked in a non-gating CI job (see below)
5. Submit a pull request with a clear description

Pull requests that change only documentation (root Markdown, `docs/`, `specs/`, `.specify/`, `.claude/`,
the PR template, or issue forms) run only the Markdown lint; `CI` accepts the skipped Rust and Apple jobs.
Changes to the app alone skip the Rust jobs, and most others run everything: see
[`docs/ci-jobs.md`](docs/ci-jobs.md).

### Specs

Most changes need only an issue. Changes to persisted data or formats, encryption, backup and recovery,
sync, the UniFFI surface, a new user journey, or work spanning several PRs go through a Spec Kit feature in
`specs/NNN-short-name/` first. See "Spec-Driven Workflow" in [`AGENTS.md`](AGENTS.md).

### Security Vulnerabilities

If you discover a security vulnerability, **do not open a public issue**. Instead, please use GitHub's private vulnerability reporting feature.

## Development Setup

```sh
# Clone the repo
git clone https://github.com/kafkade/fond.git
cd fond

# Build and test the active crates (the workspace default-members)
cargo build
cargo test

# The CLI developer tool and the dormant crates it uses (non-gating in CI)
cargo test -p fond -p fond-web -p fond-voice
cargo run -p fond -- --help
```

The CLI is an unreleased developer tool ([`crates/fond/DEVTOOL.md`](crates/fond/DEVTOOL.md)), and
`fond-web` and `fond-voice` are dormant (their `DORMANT.md`). Nothing is released from tags: the
release workflow is dormant in `.github/dormant-workflows/`.

## Architecture

See [`AGENTS.md`](AGENTS.md) for the full architecture overview and `docs/adr/` for Architecture Decision Records.

## License

fond is licensed under [AGPL-3.0-only](LICENSE). Contributions, once accepted, are licensed the same way. The fond
name, mark and icon are covered by the [names policy](TRADEMARKS.md).
