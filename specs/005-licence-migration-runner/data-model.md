# Data model: what the licence change touches

No stored data changes in User Story 1. This lists the licence's surfaces, so each task and check can point to a row.
User Story 2's entities (migration sets, progress, old history, file mark) are in the [spec](spec.md#key-entities) and
are designed after toku's adoption merges.

## Packages

| Item | Today | After |
| --- | --- | --- |
| `[workspace.package] license` in `Cargo.toml` | `MIT` | `AGPL-3.0-only` |
| The 11 crates in `crates/` | `license.workspace = true` | Unchanged; they inherit the new value |
| `LICENSE` | MIT text, "Copyright (c) 2025 kafkade" | kafkade-core's AGPL-3.0 text, byte for byte (research R1) |
| `TRADEMARKS.md` | None | New ([contracts/names-policy.md](contracts/names-policy.md)) |

## Licence statements

Each row changes to say AGPL-3.0-only and links `TRADEMARKS.md` (FR-006, FR-007).

| File | Today | After |
| --- | --- | --- |
| `README.md` "Open source" bullet | "MIT licensed. Contributions welcome." | AGPL-3.0-only; outside code isn't accepted until there's a rule for it |
| `README.md` License section | `[MIT](LICENSE)` | AGPL-3.0-only, the names policy, and that earlier releases stay MIT |
| `CONTRIBUTING.md` License section, and "Adding an Importer" | Contributions licensed under MIT; importers invited | Licensed under AGPL-3.0-only; outside code isn't accepted for now, said at the top of the guide and in the importer section, which keeps its guidance for later |
| `AGENTS.md` Conventions, License line | "MIT — all contributions must be compatible" | "AGPL-3.0-only, with the names policy in `TRADEMARKS.md`. Rust dependencies must pass `deny.toml`; a Swift or binary dependency, or a new MPL-2.0 crate, needs its licence checked by hand" |
| `crates/fond-core/README.md`, `crates/fond-domain/README.md`, `crates/fond-store/README.md` | `[MIT](…/LICENSE)` | `[AGPL-3.0-only](…/LICENSE)` |
| `brand/brand-guidelines.md` Licensing | Code licence grants no trademark rights | Links `TRADEMARKS.md`; the font line stays |
| `THIRD_PARTY.md` intro and substitution entry | "licensed under MIT", "Original work, MIT" | AGPL-3.0-only; new entries from [Material from elsewhere](#material-from-elsewhere) |
| `docs/due-diligence/substitution-dataset.md` Compatibility | Released under fond's MIT licence | Released as original work under fond's licence, AGPL-3.0-only. Only this current statement changes; the rest of the dated review stays as history (FR-009) |
| `ROADMAP.md` A13, D16, principle 6, persona 1.7, risk F7, Section 11 | MIT | Section 11, A13, D16 and principle 6 keep their text with a dated note that kafkade-core's decision replaced it on 2026-12-25 (FR-006); persona 1.7 and F7's mitigation stop naming MIT. The scaffolding deliverable ("LICENSE (MIT)") stays as history |
| `CHANGELOG.md` `Unreleased` | — | A **Changed** entry dated with the merge date (FR-008) |
| `apple/build-xcframework.sh` header, `.github/scripts/plan-ci.sh`, `docs/ci-jobs.md` | — | A comment pointing to `deny.toml`; framework build changes also run the Rust job ([contract](contracts/licence-check.md#ci)) |

Left as history (FR-009): ADRs, spikes, `docs/due-diligence/ingredient-dataset-review.md` and the other reviews, specs
001 to 004, and released changelog entries.

## Material from elsewhere

`THIRD_PARTY.md` lists every row that isn't fond's own work (FR-003).

| Item | Where | Origin | After |
| --- | --- | --- | --- |
| USDA nutrition subset | `data/usda/` | U.S. Government, public domain | Listed as today |
| IBM Plex, Space Grotesk | `brand/fonts/` | SIL OFL 1.1, licence files alongside | Added to `THIRD_PARTY.md` |
| Substitution dataset | `data/substitutions/` | fond's own, citing sources for ratios | fond's own, AGPL-3.0-only |
| Chocolate Chip Cookies, Sourdough Bread, Thai Green Curry | `apple/SampleData/recipes/` and the identical copies in `crates/fond-domain/tests/fixtures/` | Name Stella Parks (Bravetart), Tartine Bakery, Pailin Chongchitnant (Hot Thai Kitchen) | Prose rewritten in fond's words, both copies identical (D4, research R5); credit as P2 decides |
| Classic Chicken Adobo, Simple Eggs | Both folders | "Traditional Filipino Recipe"; no source | Kept (D4); listed as fond's own |
| Çılbır, Pasta alla Norma, Mapo Tofu, Birria Tacos | `crates/fond-domain/tests/fixtures/` | Name Ottolenghi, Marcella Hazan, Serious Eats / J. Kenji López-Alt, Rick Martínez (NYT Cooking, adapted) | Prose rewritten (P1), credited "Inspired by …" (P2) |
| Mapo Tofu, inline | `TOFU` in `crates/fond-store/tests/store_test.rs` and `SAMPLE_TOFU` in `crates/fond-store/tests/sqlite_fts5_spike.rs` | `source: Serious Eats` | Prose rewritten as P1, credited as P2; the asserted source literal (`store_test.rs:721`) updated to match |
| Crème Brûlée, Miso Ramen, `lossless/` | `crates/fond-domain/tests/fixtures/` | No source; made up for tests | fond's own |
| Import test recipes | `crates/fond-import/tests/`, `crates/fond-import/src/` | Made up, on `example.com` | fond's own |
| Test vectors | `test-vectors/snapshot-v1/`, `test-vectors/sync-v1/` | Generated by fond's `generate.py` scripts | fond's own |
| FONDENC2 illustrative vectors | `test-vectors/fondenc2/` | Written during fond's own A0.5 review (`docs/reviews/a05-fondenc2-adversarial-review.md`), primitive outputs only | fond's own |
| htmx | `crates/fond-web/templates/base.html` | Loaded from a CDN at run time by the dormant web UI; not in the repository or any shipped build | No change; noted in `THIRD_PARTY.md` as loaded, not bundled |
| Spec Kit preset | `.specify/presets/kafkade/` | Generated from kafkade's agentkit, MIT | Keeps its own terms. agentkit has no licence file, so `THIRD_PARTY.md` states the MIT licence its preset declares and its author (plan Revisions) |
| Spec Kit | `.specify/scripts/`, `.specify/templates/`, `.specify/workflows/`, `.claude/skills/` (the files in `.specify/integrations/*.manifest.json`) | Installed from github/spec-kit 1.5.0, MIT, copyright GitHub, Inc. | Keeps its own terms; `THIRD_PARTY.md` reproduces its copyright and permission notice |
| Brand assets | `brand/assets/`, `brand/preview.html` | Generated by `brand/build.py` | fond's own, under the names policy |

## Licence allow-list

Kept in `deny.toml` ([contracts/licence-check.md](contracts/licence-check.md)). Rules:

- An entry is added only for a licence a shipped dependency uses, after someone checks that it allows the AGPL.
- A term only one crate needs, outside the usual permissive set, is an exception for that crate, never a general allowance
  (D1). Today that is `sqlcipher-src`: `blessing` and `WTFPL`.
- A dependency whose MPL-2.0 files say "Incompatible With Secondary Licenses" is refused. None does today.
