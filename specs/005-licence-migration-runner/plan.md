# Implementation Plan: The common licence, then kafkade-core's migration runner

**Branch**: to be created by the maintainer (spec directory `specs/005-licence-migration-runner`) | **Date**: 2026-12-26 |
**Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/005-licence-migration-runner/spec.md` (Accepted 2026-12-26; D1–D5 as
recommended)

**Status**: Accepted

**Scope of this plan**: User Story 1, the licence, in full. User Story 2 is provisional in the spec and can't start until
kafkade-core v0.1.0 is released and toku's adoption has merged. It is planned then, as a revision to this plan, after
re-reading the spec against toku's change. [Research R9](research.md#r9-effects-on-user-story-2-provisional) records
what planning found that affects it.

## Summary

Move fond from MIT to AGPL-3.0-only with a names policy, as kafkade-core's
[Changing an app](https://github.com/kafkade/kafkade-core/blob/main/docs/licensing.md#changing-an-app) asks, in one pull
request that changes no code behaviour or stored data. It replaces the licence file and the workspace `license`, adds
`TRADEMARKS.md`, updates every current licence statement, and lists or rewrites what came from elsewhere. That includes
rewriting the methods of three sample recipes in fond's own words, four test fixtures and one inline test recipe (P1). A `deny.toml`
licence allow-list, checked by `cargo deny` in the existing Rust CI job, keeps future dependencies compatible.

## Technical Context

**Language/Version**: Rust 2024 edition (stable); Swift/SwiftUI with Xcode 26 (unchanged; only bundled sample text
changes)

**Primary Dependencies**: none added to any crate. CI adds the `cargo-deny` 0.22.2 tool, installed as a prebuilt binary
with `taiki-e/install-action@v2`, as toku does

**Storage**: unchanged; no stored data, format or migration changes in this story

**Testing**: `cargo test` (fond-domain fixture tests must pass unchanged), `cargo deny check licenses`, Markdown lint, the
`Fond` scheme tests on macOS and the iOS Simulator (the bundled samples change)

**Target Platform**: the repository and CI; the app's bundled samples on iOS 26 and macOS 26

**Project Type**: mobile and desktop app over a Rust core (Cargo workspace + XcodeGen project)

**Performance Goals**: N/A

**Constraints**: no code behaviour change (FR-010); no new job or renamed check in CI; the required `CI` context and
`kafkade/github-infra` stay as they are; records of the past stay as written (FR-009)

**Scale/Scope**: 1 licence file, 1 `Cargo.toml` line, 1 new `TRADEMARKS.md`, 1 new `deny.toml`, 1 CI step, about 12
documents, 3 sample recipes in 2 copies each, 4 test fixtures and 1 inline test recipe in 2 tests (P1), and a
`plan-ci.sh` line with its doc

Research R1 to R10 answer each technical question. The maintainer decided P1 to P4.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Gate (constitution / `AGENTS.md`) | Pre-design | Post-design | How the plan meets it |
| --- | --- | --- | --- |
| I. `AGENTS.md` governs | Pass | Pass | No conflict with the Spec Kit templates. `AGENTS.md`'s License line is itself one of the changes |
| II. Product truth and scope | Pass | Pass | No R-xx or N-xx changes; serves kafkade-core FR-022. fond is paused on everything else |
| III. Approval gates | Pass | Pass | Spec accepted 2026-12-26. This plan, P1 to P3, tasks and implementation each need the maintainer |
| IV. Evidence over claims | Pass | Pass | Every FR and SC of User Story 1 has a command below; the trial licence check already ran |
| V. Git and tracker boundaries | Pass | Pass | No commits, branches, PRs or issues by agents. P3's issue is opened only if the maintainer asks |
| VI. Specs are not releases | Pass | Pass | A changelog entry under `Unreleased`; no version bump |
| Local-first, no telemetry | Pass | Pass | Nothing runs in the app; the check runs only in CI |
| Security and privacy by default | Pass | Pass | No keys, data or logs touched |
| Cooklang-native, lossless | Pass | Pass | Rewritten samples are valid Cooklang; the lossless tests run over them |
| CI required context `CI` unchanged | Pass | Pass | A step in the existing `rust` job ([contract](contracts/licence-check.md#ci)); flagged for review as a workflow change |

No violations.

## Project Structure

### Documentation (this feature)

```text
specs/005-licence-migration-runner/
├── spec.md
├── plan.md               # this file
├── research.md
├── data-model.md         # the licence's surfaces and the material from elsewhere
├── quickstart.md
├── contracts/
│   ├── licence-check.md  # deny.toml and the CI step
│   └── names-policy.md   # what TRADEMARKS.md says
├── checklists/requirements.md
└── tasks.md              # /speckit-tasks, after this plan is accepted
```

### Source Code (repository root)

```text
LICENSE                                   # AGPL-3.0 text, from kafkade-core
TRADEMARKS.md                             # NEW: names policy
deny.toml                                 # NEW: licence allow-list
Cargo.toml                                # [workspace.package] license
.github/workflows/validate.yml            # one step in the rust job
README.md, CONTRIBUTING.md, AGENTS.md, THIRD_PARTY.md, ROADMAP.md, CHANGELOG.md
crates/fond-core/README.md, crates/fond-domain/README.md, crates/fond-store/README.md
brand/brand-guidelines.md
docs/due-diligence/substitution-dataset.md
apple/SampleData/recipes/{chocolate-chip-cookies,sourdough-bread,thai-green-curry}.cook
crates/fond-domain/tests/fixtures/{chocolate-chip-cookies,sourdough-bread,thai-green-curry}.cook
crates/fond-domain/tests/fixtures/{cilbir,pasta-alla-norma,mapo-tofu,birria-tacos}.cook
crates/fond-store/tests/{store_test,sqlite_fts5_spike}.rs            # inline Mapo Tofu and the source it asserts
apple/build-xcframework.sh                # a comment pointing to deny.toml
.github/scripts/plan-ci.sh, docs/ci-jobs.md   # framework build changes also run the Rust job
```

**Structure Decision**: the existing layout. No crate source, module or Swift file changes; two Rust test files change
only test data.

**Delivery**: User Story 1 is one pull request, merged before any of User Story 2 (FR-010). User Story 2 is a later pull
request, planned in a revision.

## Planning decisions

Details and trade-offs are in [research.md](research.md#planning-decisions). Decided by the maintainer on 2026-12-26: P1 A, P2 A, P3 A with issue #270, P4 A.

| | Question | Decision |
| --- | --- | --- |
| P1 | Four test fixtures name a published source (Ottolenghi, Marcella Hazan, Serious Eats, NYT Cooking) | **A**: rewrite their prose as D4 does for the samples, keeping everything tests read |
| P2 | How a rewritten recipe credits its source | **A**: `source: Inspired by …` |
| P3 | AGPL's legal notices inside the app | **A**: not in this pull request; #270 adds an About section in Settings before fond is shared beyond the owner's devices, raised with kafkade-core for every app |
| P4 | Adding the samples again after the rewrite adds them beside the old ones | **A**: accept it, and say so in the changelog |

## Complexity Tracking

None.

## Architecture decisions

- None. The licence is decided in kafkade-core's licensing decision, and the roadmap's Section 11 is marked as replaced
  rather than superseded by a fond ADR.

## Data, security, and recovery design *(mandatory)*

- **Migrations and compatibility**: Unchanged; User Story 1 touches no stored data or format. Rewritten sample recipes
  change only what is imported from the samples: opening an existing library changes nothing, a fresh library gets
  the new text, and choosing Add Sample Recipes again in a library with the old samples adds three new recipes beside
  them (the import key is the file's bytes), as P4 decides.
- **Failure and interruption handling**: Unchanged. A refused licence fails one CI step and blocks the merge; nothing
  runs on devices.
- **Security boundaries**: Unchanged. The check reads `Cargo.lock` metadata only. `cargo-deny` is a prebuilt binary,
  pinned to 0.22.2, as in toku.
- **Unchanged guarantees**: app and CLI behaviour, the vault, snapshot and export formats, the sync protocol, test
  counts, the required `CI` check, and every record of the past (FR-009). Earlier releases stay available under MIT.

## Verification *(mandatory)*

| Criterion | Command or procedure | Result | Evidence |
| --- | --- | --- | --- |
| FR-001 | `cargo metadata --no-deps` shows 11 × `AGPL-3.0-only`; `cmp LICENSE ../kafkade-core/LICENSE` | Pass | `cargo metadata --no-deps`: 11 × `AGPL-3.0-only`; `cmp LICENSE ../kafkade-core/LICENSE` equal (T003, T021) |
| FR-002 | Review `TRADEMARKS.md` against [contracts/names-policy.md](contracts/names-policy.md); the brand guidelines link it | Pass | `TRADEMARKS.md` follows the contract; brand guidelines link it (T004, T013) |
| FR-003 | Review `THIRD_PARTY.md` against [data-model.md](data-model.md#material-from-elsewhere); quickstart §4 | Pass | `THIRD_PARTY.md` lists every row of the data model; agentkit has no licence file to reproduce (Revisions); quickstart §4 (T019, T021) |
| FR-004 | `cargo deny --manifest-path crates/fond-ffi/Cargo.toml --locked check licenses` passes with no warnings; the MPL-2.0 scan in quickstart §2 prints `MPL-2.0 crates checked: 11` and exits 0 | Pass | `licenses ok`, no warnings; MPL-2.0 scan 11 crates, exit 0 (T005, T022) |
| FR-005 | `EVENT=pull_request .github/scripts/plan-ci.sh <<<"$p"` for `p` = `apple/build-xcframework.sh` and `apple/scripts/sqlcipher-env.sh` prints `rust=true`, `devtool=false`, `apple=true`, `apple-rust=true` (today `rust=false`); the pull request description confirms `[graph]` matches the build script; the `rust` job runs the check on the pull request; removing the `sqlcipher-src` exception locally makes it fail naming the crate, then restore (quickstart §2) | Pass | plan-ci probes print `rust=true devtool=false apple=true apple-rust=true` for both paths; step in the `rust` job, `actionlint` clean; negative test fails naming `sqlcipher-src` (T006, T007, T022). On the pull request: pending |
| FR-006 | Quickstart §3 search; review each row of [data-model.md](data-model.md#licence-statements) | Pass | quickstart §3 finds only the expected matches; each data-model row edited (T009–T015, T021) |
| FR-007 | Review `README.md` and `CONTRIBUTING.md` | Pass | README and CONTRIBUTING say outside code isn't accepted for now (T009, T010) |
| FR-008 | Review `CHANGELOG.md` `Unreleased`: the entry is dated with the merge date and says earlier releases stay MIT | Pass | **Changed** entry dated 2026-12-26 (the maintainer updates it if the merge falls later); earlier releases stay MIT (T020) |
| FR-009 | `git diff --stat main` lists no ADR, spike, review, earlier spec or released changelog entry | Pass | no ADR, spike, review, earlier spec or released changelog entry changed (`git diff --stat`) |
| FR-010 | `cargo test` and the `Fond` scheme tests pass with the same counts as `main`; no file under `crates/*/src` or `apple/FondApp/Sources` changes | Pass | `cargo test` 983 and `Fond` 148/148 (1 skipped each) = baseline; no `crates/*/src` or `apple/FondApp/Sources` change; nine rewritten recipes build identical timelines (T001, T024) |
| FR-010 (P4) | An existing library is unchanged on opening, and Add Sample Recipes again adds three recipes, checked once on the macOS app with a library made by `main`; the changelog says so | Pass | 5 → 5 on reopen → 8 after Add Sample Recipes (T023) |
| FR-011 to FR-021 | User Story 2; planned in a later revision | Deferred | |
| SC-001 | FR-001 and FR-006 checks | Pass | as FR-001 and FR-006 |
| SC-002 | FR-004 check: 0 exceptions beyond `sqlcipher-src` | Pass | only exception: `sqlcipher-src` |
| SC-003 | Quickstart §4; every `.cook` file naming a published source follows D4 and P1 | Pass | quickstart §4; every recipe naming a published source rewritten and credited "Inspired by …" |
| SC-004 to SC-006 | User Story 2 | Deferred | |

## Revisions

- 2026-12-26 (planning, correction of a fact in the accepted spec): the crate the licence check refuses is
  `sqlcipher-src` 420.0.0, a build dependency of `libsqlite3-sys` 0.40.0, not `libsqlite3-sys` itself. The spec's D1,
  edge case and evidence row now name it. The decision is unchanged: an exception for that one crate. Accepted with the plan.

- 2026-12-26 (comparison with toku's plan, [research R10](research.md#r10-lessons-from-tokus-plan-compared-on-2026-12-26);
  accepted 2026-12-26): the licence check was re-run with fond's crates set to `AGPL-3.0-only` (`licenses
  ok`, no warnings); the negative test removes the `sqlcipher-src` exception instead of adding a crate;
  `confidence-threshold` is written out; `.specify`'s preset keeps agentkit's MIT. Lessons for User Story 2 are recorded
  for when it is planned.

- 2026-12-26 (independent review by `gpt-6.2-sol`, round 1; accepted 2026-12-26). Each finding was checked
  against the code first:
  1. **Adding the samples again duplicates them** (was blocking): the vault keys a `.cook` import by its bytes, so after
     the rewrite, Add Sample Recipes in a library with the old samples adds three new recipes. New planning decision
     [P4](research.md#p4-adding-the-samples-again-after-the-rewrite-found-in-review).
  2. **The check could be skipped** (was blocking): a change only to `apple/build-xcframework.sh` or `apple/scripts/`
     ran only the Apple jobs, so it could change the shipped graph unchecked. Those paths also set `rust=true` in
     `.github/scripts/plan-ci.sh`, and `docs/ci-jobs.md` says so. The required `CI` check and `kafkade/github-infra` don't
     change. An automatic parity check between the script and `deny.toml` was not added: it would parse shell
     variables; comments in both files point to each other instead.
  3. **Intel slices**: the default framework build also makes `x86_64-apple-darwin` and `x86_64-apple-ios`; the graph now
     covers them. Re-checked with cargo-deny 0.22.2: `licenses ok`.
  4. **More material from elsewhere**: an inline Mapo Tofu credited to Serious Eats in two store tests (rewritten as P1,
     its asserted source updated); htmx loaded from a CDN by the dormant web UI (noted, not bundled); the FONDENC2
     vectors (fond's own review); the agentkit preset (its own MIT terms).
  5. **More statements**: roadmap D16 and risk F7, and the contribution guide's importer section, which invites code.
  6. **MPL-2.0 has a check**: a scripted search for the "Incompatible With Secondary Licenses" notice (quickstart §2),
     recorded with a new or upgraded MPL-2.0 crate; Swift or binary dependencies need a check by hand (`AGENTS.md`).
  7. **Quickstart scoped** to the files it means, the changelog checked by diff, and "up to four" fixtures made exact.

- 2026-12-26 (independent review by `gpt-6.2-sol`, round 2; accepted 2026-12-26):
  1. **P4 is a gate** (blocking until decided): the plan no longer says no unknowns remain, and the compatibility text
     says what Add Sample Recipes does over old samples.
  2. **The MPL-2.0 scan uses the shipped graph**: it reads the MPL-2.0 crates from `cargo deny list` with `deny.toml`
     (11 crates, all five targets), exits 0 when clean, 1 on a notice and 2 on a missing source. Run on 2026-12-26: 11
     checked, exit 0.
  3. **The CI routing check sets `EVENT`** and asserts all four outputs for both framework paths; graph parity is a line
     in the pull request description.
  4. **Spec Kit's own files** (github/spec-kit, MIT) are listed, with its notice reproduced in `THIRD_PARTY.md`.
  5. **Principle 6 gets the dated note** FR-006 asks for, and the quickstart lists every expected remaining `MIT`.

- 2026-12-26 (independent review by `gpt-6.2-sol`, round 3; accepted 2026-12-26):
  1. **The MPL-2.0 scan can't pass falsely** (was blocking): it now skips only a file that is the MPL-2.0 text (it
     contains Exhibit A), so a standalone notice file is caught; a read error or missing source exits 2. Tested with
     made-up crates for all four cases, and on the shipped graph: 11 checked, exit 0.
  2. **Wording aligned**: the plan no longer says no unknowns remain; research R7 keeps principle 6 with a dated note,
     as the data model and FR-006 say; the agentkit preset is listed in `THIRD_PARTY.md` and expected in the search.

- 2026-12-26 (independent review by `gpt-6.2-sol`, round 4; accepted 2026-12-26):
  1. **A licence file with a notice appended is caught** (was blocking): the scan skips a file only if it is the MPL-2.0
     text and names the notice on no more than the stock text's 4 lines. Re-tested: stock 0, standalone notice 1,
     appended notice 1, missing source 2, unreadable file 2; shipped graph 11 checked, exit 0.
  2. **agentkit's notice is kept**: `THIRD_PARTY.md` reproduces its MIT copyright and permission notice, as for Spec Kit.

- 2026-12-26 (independent review by `gpt-6.2-sol`, round 5; accepted 2026-12-26): **rewrapping can't hide an
  appended notice** (was blocking). The scan collapses whitespace before counting, and skips a licence file only if it
  names the notice no more than the stock MPL-2.0 text's 6 times. Tested with made-up crates: stock 0, stock rewrapped 0,
  standalone notice 1, appended 1, rewrapped and appended 1, missing source 2, unreadable 2; shipped graph 11 checked,
  exit 0. Not sent for a sixth round: these reviews stop after about five rounds; the fix is covered by the tests above.

- 2026-12-26 (implementation, T019): kafkade/agentkit has no licence file, so there is no copyright and permission notice
  to reproduce. `THIRD_PARTY.md` states the MIT licence its preset declares and its author. Adding a `LICENSE` to agentkit
  belongs to that repository.

- 2026-12-26 (implementation, independent review by `gpt-6.2-sol`, five rounds; for the maintainer's review):
  1. **Rewording changed cook mode's timeline** (was blocking): the timeline classifies a step by keywords in its text
     (`crates/fond-timeline/src/classify.rs`, `infer.rs`). Six of the nine rewritten recipes changed a step's type,
     resource or hands-on flag, for example the cookies' last five minutes from rest to hands-on. The keywords were put back
     in fond's own phrasing ("cool", "set aside", "simmer", "poached", "browned", "griddle", "wok"), and a temporary test
     confirmed all nine build the same timeline as before, every node except its label. Research R5's rule is extended:
     keep the words the timeline reads.
  2. **The MPL-2.0 scan** (quickstart §2) became a short Python check after four rounds of gaps: each text file is read as
     words only, one copy of the official MPL-2.0 text is removed, and any remaining notice fails; missing or unreadable
     sources fail too. 13 made-up cases and the real graph (11 crates, exit 0) pass.
  3. **Nits**: the brand guide names the licence; the substitution note, `AGENTS.md` and `THIRD_PARTY.md` link the
     names policy; htmx's 0BSD terms are noted. The final round reported no blocking issues.

## Approval

| Date | Gate | Decision |
| --- | --- | --- |
| 2026-12-26 | Plan | Accepted by the maintainer, for User Story 1, with P1: A ("as is"), P2: A ("as is"), P3: A with the issue opened (#270), and the `sqlcipher-src` correction in Revisions. User Story 2 is planned in a later revision. Tasks and implementation aren't authorized by this |
| 2026-12-26 | Revisions | Accepted by the maintainer ("accept the revisions with the recommendations"): the comparison with toku's plan and review rounds 1 to 5, with P4: A. Tasks and implementation aren't authorized by this |
