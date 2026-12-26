---

description: "Tasks for 005-licence-migration-runner"
---

# Tasks: The common licence, then kafkade-core's migration runner

**Input**: Design documents from `specs/005-licence-migration-runner/`

**Prerequisites**: [plan.md](plan.md) (Accepted 2026-12-26, with its Revisions), [spec.md](spec.md) (Accepted 2026-12-26),
[research.md](research.md), [data-model.md](data-model.md), [contracts/](contracts/), [quickstart.md](quickstart.md)

**Tests**: No new test code. The spec and plan verify User Story 1 with checks: the licence check and its negative test, the
MPL-2.0 scan, the CI selection probes, searches, and the existing test suites passing with the same counts. Rewritten
recipes keep everything the existing tests read (research R5).

**Organization**: Tasks are grouped by user story. Only User Story 1 has tasks; User Story 2 is provisional and is planned
in a later revision of the plan, after kafkade-core v0.1.0 is released and toku's adoption merges.

**Authorization**: these tasks don't authorize implementation. It starts when the maintainer says so, on a branch the
maintainer creates. Agents leave every change uncommitted.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: US1 (the licence)

## Phase 1: Setup

**Purpose**: The baseline that FR-010 compares against, and the tool the check needs

- [x] T001 On `main`, before any change, record the baseline: `cargo test` totals, and the `Fond` scheme's test totals on macOS and on a new iOS Simulator only this work uses (delete it at the end, in T027), in this task's evidence line in `specs/005-licence-migration-runner/tasks.md` (verified 2026-12-26 on `main` (af0546e) before the recipe changes: `cargo test` 983 passed, 0 failed, 1 ignored; `Fond` scheme macOS 148 tests, 1 skipped, 0 failed; iOS Simulator "fond-005 iPhone" (iPhone 17 Pro, iOS 26.5, 17174A92-F1BF-4D63-B74D-553EA8936BD9) 148 tests, 1 skipped, 0 failed)
- [x] T002 Install cargo-deny 0.22.2 outside the repository (the prebuilt release binary, as CI's `taiki-e/install-action` does), confirm `cargo deny --version` prints 0.22.2, and note the install method in this task's evidence line in `specs/005-licence-migration-runner/tasks.md` (verified 2026-12-26: prebuilt `cargo-deny-0.22.2-aarch64-apple-darwin` from the GitHub release, in `/tmp/f005-tools`; `cargo deny --version` prints 0.22.2)

---

## Phase 2: Foundational (blocks the rest of User Story 1)

**Purpose**: fond's own packages say AGPL-3.0-only, so the licence check sees the licence it allows

- [x] T003 Replace `LICENSE` with `../kafkade-core/LICENSE` byte for byte (research R1; data-model.md "Packages", `LICENSE` row), and set `[workspace.package] license = "AGPL-3.0-only"` in `Cargo.toml` (research R2; data-model.md "Packages", `[workspace.package] license` row). Check: `cmp LICENSE ../kafkade-core/LICENSE` prints nothing, and `cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | "\(.name) \(.license)"'` shows 11 × `AGPL-3.0-only` (FR-001) (verified 2026-12-26: `cmp` prints nothing; 11 × `AGPL-3.0-only`)
- [x] T004 [P] Add `TRADEMARKS.md` as [contracts/names-policy.md](contracts/names-policy.md) says, adapted from `../kafkade-core/TRADEMARKS.md`: fond (lowercase), its mark, wordmark, lockups and app icon in `brand/assets/`, the bundle identifier `com.kafkade.fond`, a link to kafkade-core's policy for the kafkade name, and kafkade-core's three sections in the same words where they apply (FR-002) (verified 2026-12-26: `TRADEMARKS.md` follows the contract; Markdown lint clean)

**Checkpoint**: the repository and every package carry the new licence

---

## Phase 3: User Story 1 - fond is under the common licence (Priority: P1) 🎯 MVP

**Goal**: One licence, a names policy, every current statement updated, material from elsewhere listed or rewritten, and a
licence check that keeps future dependencies compatible

**Independent Test**: In a checkout with only this story's change, every package reports AGPL-3.0-only, the licence check
passes on the dependencies the app ships, and no current document still says fond is MIT (quickstart §1 to §5)

### The licence check

- [x] T005 [US1] Add `deny.toml` at the repository root exactly as [contracts/licence-check.md](contracts/licence-check.md) shows (header comment, `[graph]` with the five targets, `[licenses]` with `confidence-threshold = 0.8` and the nine allowed licences, the one `sqlcipher-src` exception; no `[sources]`; data-model.md "Licence allow-list"). Check: `cargo deny --manifest-path crates/fond-ffi/Cargo.toml --locked check licenses` gives `licenses ok` with no warnings (FR-004, D1, D2) (verified 2026-12-26: `licenses ok`, no warnings, cargo-deny 0.22.2)
- [x] T006 [US1] Add the licence check to the `rust` job in `.github/workflows/validate.yml` after the tests, as the contract's CI section shows: `taiki-e/install-action@v2` with `cargo-deny@0.22.2`, then `cargo deny --manifest-path crates/fond-ffi/Cargo.toml --locked check licenses`. Add no job, and change no job name or `needs` (FR-005) (verified 2026-12-26: step added after the tests in the `rust` job; `actionlint` passes; no job added or renamed)
- [x] T007 [P] [US1] In `.github/scripts/plan-ci.sh`, make the `apple/build-xcframework.sh | apple/scripts/*` case also set `rust=true`, and update that row of the table in `docs/ci-jobs.md` ("Rust on Linux: Yes"). Check: `EVENT=pull_request .github/scripts/plan-ci.sh <<<"$p"` for `p` = `apple/build-xcframework.sh` and `apple/scripts/sqlcipher-env.sh` prints `rust=true`, `devtool=false`, `apple=true`, `apple-rust=true` (FR-005; plan Revisions round 1) (verified 2026-12-26: both paths print `rust=true devtool=false apple=true apple-rust=true`; `docs/ci-jobs.md` row updated)
- [x] T008 [P] [US1] Add a comment to the header of `apple/build-xcframework.sh` saying that `deny.toml`'s `[graph]` (crate, features, targets) must match what this script builds by default, and that a pull request changing either confirms they still do (contracts/licence-check.md rules) (verified 2026-12-26: comment added; `bash -n apple/build-xcframework.sh` passes)

### Licence statements

Each follows data-model.md "Licence statements" for its row: AGPL-3.0-only, linking `TRADEMARKS.md` (FR-006, FR-007).

- [x] T009 [P] [US1] Update `README.md`: the "Open source" bullet (AGPL-3.0-only; outside code isn't accepted until there's a rule for it, linking kafkade-core's licensing decision) and the License section (AGPL-3.0-only, the names policy, and that releases before the change stay MIT) (verified 2026-12-26: Markdown lint clean)
- [x] T010 [P] [US1] Update `CONTRIBUTING.md`: say at the top that outside code isn't accepted for now, linking kafkade-core's licensing decision; say the same in "Adding an Importer", keeping its guidance for later; and change the License section to AGPL-3.0-only with the names policy (verified 2026-12-26: Markdown lint clean)
- [x] T011 [P] [US1] Update the License line under Conventions in `AGENTS.md` to the wording in data-model.md "Licence statements" (AGPL-3.0-only with `TRADEMARKS.md`; Rust dependencies must pass `deny.toml`; a Swift or binary dependency, or a new MPL-2.0 crate, needs its licence checked by hand) (verified 2026-12-26)
- [x] T012 [P] [US1] Change the License section of `crates/fond-core/README.md`, `crates/fond-domain/README.md` and `crates/fond-store/README.md` to `[AGPL-3.0-only](https://github.com/kafkade/fond/blob/main/LICENSE)` (verified 2026-12-26: also links the names policy)
- [x] T013 [P] [US1] In the Licensing section of `brand/brand-guidelines.md`, replace the sentence about trademark rights with a link to `TRADEMARKS.md`, keeping the font line (verified 2026-12-26)
- [x] T014 [P] [US1] In `ROADMAP.md`, add to Section 11, assumption A13, decision D16 and principle 6 a dated note that kafkade-core's licensing decision replaced the MIT choice on 2026-12-25 (linking it), keeping their text; remove "MIT license" from persona 1.7's switching trigger and "MIT +" from risk F7's mitigation; leave the scaffolding deliverable "LICENSE (MIT)" as history (FR-006, FR-009) (verified 2026-12-26: Section 11 note, A13 and D16 status, principle 6 note; persona 1.7 and F7 no longer name MIT; line 892 unchanged)
- [x] T015 [P] [US1] In `docs/due-diligence/substitution-dataset.md`, change only the Compatibility statement to "released as original work under fond's licence, AGPL-3.0-only"; leave the rest of the dated review as written (FR-009) (verified 2026-12-26: one bullet changed)

### Material from elsewhere

- [x] T016 [US1] Rewrite the prose of `apple/SampleData/recipes/chocolate-chip-cookies.cook`, `sourdough-bread.cook` and `thai-green-curry.cook` in fond's own words, following research R5: keep front matter (except `source:`), every ingredient with its name, quantity, unit and note, every cookware item, every timer with its name and duration, section headings, the number and order of steps, and where comments sit; keep "Total bulk fermentation" in the sourdough comment. Set `source:` to `Inspired by Stella Parks (Bravetart)`, `Inspired by Tartine Bakery` and `Inspired by Pailin Chongchitnant (Hot Thai Kitchen)` (D4, P2). Then copy each to `crates/fond-domain/tests/fixtures/` so both copies stay byte-identical (verified 2026-12-26: token structure identical to the originals, paragraph by paragraph (front matter equal except `source:`); the two copies of each sample byte-identical; `cargo test -p fond-domain -p fond-store` 597 passed)
- [x] T017 [P] [US1] Rewrite the prose of `crates/fond-domain/tests/fixtures/cilbir.cook`, `pasta-alla-norma.cook`, `mapo-tofu.cook` and `birria-tacos.cook` by the same rule (research R5), with `source:` set to `Inspired by Ottolenghi`, `Inspired by Marcella Hazan`, `Inspired by Serious Eats / J. Kenji López-Alt` and `Inspired by Rick Martínez (NYT Cooking)` (P1, P2) (verified 2026-12-26: token structure identical to the originals; `cargo test -p fond-domain -p fond-store` 597 passed)
- [x] T018 [P] [US1] Rewrite the prose of the inline Mapo Tofu (`TOFU`) in `crates/fond-store/tests/store_test.rs` and `SAMPLE_TOFU` in `crates/fond-store/tests/sqlite_fts5_spike.rs` by the same rule, set `source: Inspired by Serious Eats`, and update the asserted source literal at `crates/fond-store/tests/store_test.rs:721` to match (data-model.md "Material from elsewhere", Mapo Tofu inline row) (verified 2026-12-26: `cargo test -p fond-domain -p fond-store` 597 passed, including `search_filtered_by_source`)
- [x] T019 [US1] Update `THIRD_PARTY.md`: the introduction says fond is AGPL-3.0-only (see `LICENSE`, `TRADEMARKS.md`); the substitution entry says "Original work, AGPL-3.0-only"; and add every other row of data-model.md "Material from elsewhere": the fonts (SIL OFL 1.1, files alongside); the rewritten recipes and their inspirations; the recipes kept as fond's own; htmx (loaded from a CDN by the dormant web UI, not bundled); Spec Kit 1.5.0 with its MIT copyright and permission notice reproduced from the `v1.5.0` tag of github/spec-kit; and the agentkit preset with its MIT copyright and permission notice reproduced from kafkade/agentkit (FR-003; after T016 to T018) (verified 2026-12-26: Spec Kit's MIT notice copied from github/spec-kit at `v1.5.0`. **Deviation**: kafkade/agentkit has no licence file (GitHub reports none, and the checkout has none); its preset only declares MIT, so `THIRD_PARTY.md` states that, with no notice to reproduce (plan Revisions))

### Changelog

- [x] T020 [US1] Add a **Changed** entry under `## [Unreleased]` in `CHANGELOG.md`: fond is now under AGPL-3.0-only with a names policy (`TRADEMARKS.md`), following kafkade-core's licensing decision of 2026-12-25, effective on the date this change merges; releases before it (the CLI's GitHub releases up to v1.0.0, and `fond` 0.3.0, `fond-core`, `fond-domain` and `fond-store` 1.0.0 on crates.io) stay available under MIT; three sample recipes were rewritten in fond's own words, so choosing **Add Sample Recipes** again in a library that has the earlier samples adds the new ones beside them (P4) (FR-008) (verified 2026-12-26: dated 2026-12-26 (the maintainer updates it if the merge falls on another day); Markdown lint clean)

### Verification

- [x] T021 [US1] Run [quickstart](quickstart.md) §1 (packages), §3 (the scoped `MIT` search, whose only results must be the ones it lists) and §4 (sample and fixture copies identical; `source:` lines; `cargo test -p fond-domain -p fond-store`), and record each result as evidence on this task's line in `specs/005-licence-migration-runner/tasks.md` (FR-001, FR-003, FR-006, FR-009, SC-001, SC-003) (verified 2026-12-26: §1 11 × `AGPL-3.0-only`, `cmp` equal; §3 only the matches it lists (README's earlier-releases note; roadmap Section 11, A13, D16, principle 6 with notes, and the scaffolding line; `THIRD_PARTY.md`'s Spec Kit and agentkit entries); §4 the five sample/fixture pairs byte-identical, `source:` lines as P2, Adobo unchanged; `cargo test -p fond-domain -p fond-store` 597 passed)
- [x] T022 [US1] Run quickstart §2: the licence check passes with no warnings; with the `sqlcipher-src` exception removed from `deny.toml` it fails naming `sqlcipher-src`, `blessing` and `WTFPL`, then restore it (`git diff deny.toml` empty afterwards); the MPL-2.0 scan prints `MPL-2.0 crates checked: 11` and exits 0. Record the outputs on this task's line (FR-004, FR-005, SC-002) (verified 2026-12-26 with cargo-deny 0.22.2: `licenses ok`, no warnings; without the exception `licenses FAILED` naming `sqlcipher-src` 420.0.0 (`blessing`, `WTFPL`), restored byte-identical; MPL-2.0 scan (final version after review) `MPL-2.0 crates checked: 11`, exit 0)
- [x] T023 [US1] Check P4 once on the macOS app: in a temporary XCTest that is not committed, import the five samples from `main` (`git show main:apple/SampleData/recipes/<file>`) into a throwaway vault, then run Add Sample Recipes with the new bundle; expect five recipes after the first import and eight after the second, and no change when only reopening. Record the counts on this task's line and delete the temporary test (FR-010; plan Verification row FR-010 (P4)) (verified 2026-12-26 on macOS with a temporary, deleted XCTest: 5 recipes from `main`'s samples, still 5 after reopening, 8 after Add Sample Recipes)
- [x] T024 [US1] Run the full checks: `cargo fmt --all --check`, `cargo clippy -- -D warnings`, `cargo test`, `npx markdownlint-cli2 "**/*.md"`, and the `Fond` scheme tests on macOS and on the simulator from T001 (rebuild the XCFramework with `apple/build-xcframework.sh` first, and run `xcodegen generate`). Compare totals with T001's baseline: the same counts, and no file under `crates/*/src` or `apple/FondApp/Sources` changed (`git diff --stat`). Record the results on this task's line (FR-010) (verified 2026-12-26 after the review fixes: `cargo fmt --all --check` and `cargo clippy -- -D warnings` clean; `cargo test` 983 passed, 0 failed, 1 ignored (= T001); Markdown lint 0 issues; XCFramework rebuilt, `xcodegen generate`; `Fond` scheme macOS 148 tests, 1 skipped, 0 failed and iOS Simulator 148, 1 skipped, 0 failed (= T001); `git diff --stat` shows no file under `crates/*/src` or `apple/FondApp/Sources`. Also, from the review: all nine rewritten recipes build the same `fond-timeline` timeline as before (every node except its label), checked with a temporary, deleted test)

**Checkpoint**: User Story 1 is ready for the maintainer to review, commit and open as its own pull request

---

## Phase 4: User Story 2 - fond migrates with the shared runner (Priority: P1, provisional)

No tasks yet. User Story 2 is planned in a later revision of [plan.md](plan.md), after kafkade-core v0.1.0 is released, toku's
adoption has merged, and User Story 1 has merged; [research R9 and R10](research.md#r10-lessons-from-tokus-plan-compared-on-2026-12-26)
hold what planning already found. `/speckit-tasks` then adds its tasks here.

---

## Phase 5: Polish & Cross-Cutting Concerns

- [x] T025 Fill the Verification table in `specs/005-licence-migration-runner/plan.md` for FR-001 to FR-010 and SC-001 to SC-003 with each command, result and evidence from T021 to T024; leave the User Story 2 rows Deferred (verified 2026-12-26: User Story 1 rows filled; User Story 2 rows Deferred)
- [x] T026 Draft the pull request description for the maintainer (not opened by an agent), using `.github/pull_request_template.md`: the licence change, the `deny.toml` check, the workflow change (one step in the `rust` job and the `plan-ci.sh` line; the required `CI` check and `kafkade/github-infra` unchanged), that `deny.toml`'s graph matches `apple/build-xcframework.sh`, the rewritten recipes and P4, and the independent review (`gpt-6.2-sol`, five rounds) (verified 2026-12-26: drafted from `.github/pull_request_template.md`, given to the maintainer; not opened by an agent)
- [x] T027 Delete the iOS Simulator created in T001 and any temporary files outside the repository; confirm `git status` shows only this story's files (verified 2026-12-26: simulator 17174A92-F1BF-4D63-B74D-553EA8936BD9 deleted; temporary files under /tmp removed; `git status` shows 29 changed files, `TRADEMARKS.md`, `deny.toml` and this spec only)

---

## Dependencies & Execution Order

```text
T001, T002 → T003 → T005 → T006 ─┐
            T004 ────────────────┤
T007, T008 ──────────────────────┤
T009–T015 ───────────────────────┼→ T020 → T021, T022, T023 → T024 → T025 → T026 → T027
T016 ─┐                          │
T017 ─┼→ T019 ───────────────────┘
T018 ─┘
```

- **T003** comes before **T005**: with fond's crates still MIT, the check warns that `AGPL-3.0-only` isn't used.
- **T019** follows the recipe rewrites, since it lists their new credits.
- **T024** comes after every file change, because rewritten samples change what the app bundles.
- **User Story 2** depends on User Story 1 having merged (spec FR-010).

## Parallel Opportunities

```text
After T003:   T004 | T007 | T008 | T009 | T010 | T011 | T012 | T013 | T014 | T015 | T016 | T017 | T018
After T020:   T021 | T022 | T023
```

## Implementation Strategy

1. **Setup and foundation** (T001 to T004): baseline, tool, licence file, packages, names policy.
2. **The check** (T005 to T008), then **statements** (T009 to T015), **material from elsewhere** (T016 to T019) and the
   **changelog** (T020).
3. **Verify** (T021 to T024), then **polish** (T025 to T027). The maintainer reviews, commits and opens the pull request.
4. **User Story 2** waits for kafkade-core v0.1.0, toku's adoption and this pull request's merge, then gets its own plan
   revision and tasks.

## Completion rules

- Tick a task only after its check passes, and note the evidence on the task line.
- If the implementation contradicts the plan, stop and propose a revision for the plan's Revisions section instead of
  changing the design silently.
- Follow the repository's Git policy: agents leave every change uncommitted.

## Phase 6: Verification and documentation

- [x] TV01 Fill the Verification table with each command, result, and evidence in `specs/005-licence-migration-runner/plan.md` (done by T025) (verified 2026-12-26: by T025)
- [x] TV02 Update directly related documentation and the changelog's Unreleased section in `CHANGELOG.md` (done by T009 to T015 and T020) (verified 2026-12-26: by T009 to T015 and T020)
- [x] TV03 Update the release contract or issue checklists only as far as the evidence supports, and only with maintainer authorization: kafkade-core's tasks T035 and T036 belong to kafkade-core and are ticked there by its maintainer (verified 2026-12-26: nothing updated; kafkade-core's T035 and T036 are ticked there by its maintainer, and no fond issue or release-contract line depends on this story)
