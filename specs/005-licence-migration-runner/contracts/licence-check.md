# Contract: the licence check

What `deny.toml` and CI must do for User Story 1 (D1, D2), and what User Story 2 adds (D3). The rules below are the
contract; the snippets show the intended shape and were trialled on 2026-12-26 with cargo-deny 0.19.9 and 0.22.2.

## `deny.toml`

```toml
# The licence check for the dependencies fond ships: fond-ffi, inside the iPhone + Mac app's
# XCFramework, with the sqlcipher feature, for every target apple/build-xcframework.sh builds by
# default, without dev-dependencies. Keep [graph] in step with that script. The CLI and dormant
# crates are outside this graph (spec D2). Swift or binary dependencies aren't seen here; none
# exist today, and one needs its licence checked by hand. A new or upgraded MPL-2.0 crate is checked
# for an "Incompatible With Secondary Licenses" notice (quickstart §2).

[graph]
targets = [
    "aarch64-apple-ios",
    "aarch64-apple-ios-sim",
    "x86_64-apple-ios",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
]
features = ["sqlcipher"]
exclude-dev = true

[licenses]
confidence-threshold = 0.8
allow = [
    "AGPL-3.0-only",
    "Apache-2.0",
    "BSD-3-Clause",
    "ISC",
    "MIT",
    "MPL-2.0",
    "Unicode-3.0",
    "Unicode-DFS-2016",
    "Zlib",
]

# SQLCipher's build crate also declares SQLite's public-domain blessing and WTFPL (spec D1).
[[licenses.exceptions]]
crate = "sqlcipher-src"
allow = ["blessing", "WTFPL"]
```

Rules:

- The graph matches what `apple/build-xcframework.sh` builds by default: `fond-ffi` with `sqlcipher`, for arm64 and
  x86_64 slices (CI builds only arm64; the default build also makes Intel slices, and the app excludes only the Intel
  simulator). The script gets a comment pointing to `deny.toml`, and `deny.toml` one pointing back.
- Swift and binary dependencies aren't in Cargo's graph. There are none today (`apple/FondKit/Package.swift` depends only
  on the local framework); adding one needs a licence review by hand, which `AGENTS.md`'s License line says.
- MPL-2.0 is allowed by name. A new or upgraded MPL-2.0 crate in the shipped graph is checked for the "Incompatible With
  Secondary Licenses" notice with the scan in [quickstart §2](../quickstart.md#2-the-licence-check), which reads its list
  from this same graph, and the scan's output is recorded in that pull request.
- A pull request that changes `[graph]`, or the crate, features or targets in `apple/build-xcframework.sh`, says in its
  description that the two still match. The comments in both files ask for it.
- Every allowed licence is used by at least one shipped dependency, once fond's own crates say `AGPL-3.0-only`.
- No `[advisories]`, `[bans]` or `[sources]` sections in User Story 1.

User Story 2 adds (D3), as toku's merged `deny.toml` does, including `required-git-spec = "tag"` so only a release tag
is accepted:

```toml
[sources]
unknown-registry = "deny"
unknown-git = "deny"
required-git-spec = "tag"
allow-git = ["https://github.com/kafkade/kafkade-core"]
```

The header comment's first paragraph then says that sources allow crates.io and, from GitHub, only kafkade-core at a
release tag.

## CI

A step in the existing `rust` job of `.github/workflows/validate.yml`, after the tests:

```yaml
      # The licence check (deny.toml): the dependencies the app ships. Same tool and version as toku.
      - uses: taiki-e/install-action@v2
        with:
          tool: cargo-deny@0.22.2
      - name: Licences of shipped dependencies
        run: cargo deny --manifest-path crates/fond-ffi/Cargo.toml --locked check licenses
```

Rules:

- It runs from the repository root, where cargo-deny 0.22 finds `deny.toml`.
- No job is added, removed or renamed. The required `CI` check, its `needs`, and branch protection in
  `kafkade/github-infra` don't change.
- `.github/scripts/plan-ci.sh`: `Cargo.toml`, `Cargo.lock`, crate files (including Cargo dependabot updates) and a root
  `deny.toml` already set `rust=true`. A change to how the framework is built (`apple/build-xcframework.sh`,
  `apple/scripts/*`) sets only the Apple jobs today, so it could change the shipped graph without the check. That case
  also sets `rust=true`, and the table in `docs/ci-jobs.md` says so. `CI` stays fail-closed: the `rust` job may be
  skipped only when its own output is `false`.
- A refused licence fails the step, and the output names the crate and its licence (spec scenario US1-6).
- User Story 2 changes the step to `check licenses sources`, and its name to "Licences and sources of shipped
  dependencies". The job's name doesn't change.
