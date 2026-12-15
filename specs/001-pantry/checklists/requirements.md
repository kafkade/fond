# Specification Quality Checklist: Pantry (presence-first, confirmed deduction)

**Purpose**: Validate specification completeness and quality before proceeding to planning
**Created**: 2026-12-14
**Feature**: [spec.md](../spec.md)

## Content Quality

- [x] No implementation details (languages, frameworks, APIs)
- [x] Focused on user value and business needs
- [x] Written for non-technical stakeholders
- [x] All mandatory sections completed

## Requirement Completeness

- [x] No [NEEDS CLARIFICATION] markers remain
- [x] Requirements are testable and unambiguous
- [x] Success criteria are measurable
- [x] Success criteria are technology-agnostic (no implementation details)
- [x] All acceptance scenarios are defined
- [x] Edge cases are identified
- [x] Scope is clearly bounded
- [x] Dependencies and assumptions identified

## Feature Readiness

- [x] All functional requirements have clear acceptance criteria
- [x] User scenarios cover primary flows
- [x] Feature meets measurable outcomes defined in Success Criteria
- [x] No implementation details leak into specification

## Notes

- Code paths appear only in the kafkade preset's mandatory "Current behavior and evidence" and "Data,
  security, and recovery" sections, which require sources. FR-007 (coverage in the shared core) and FR-010
  (one vault change with its sync op) restate constitutional constraints (N-05, the vault mutation rule in
  `AGENTS.md`), not design choices.
- Three open choices are recorded as Decisions D1–D3 with recommendations instead of
  [NEEDS CLARIFICATION] markers; the maintainer decides them before `/speckit-plan`.
- SC-001 (add in under 5 seconds) is checked by hand during dogfood; the rest have automated or documented
  procedures.

## Revisions after review (2026-12-14, independent review by GPT-6.2 Sol)

- FR-009 and SC-004 no longer forbid sync, restore, or open-export import from applying pantry changes;
  they forbid unconfirmed deduction and side effects of cooking, logging, importing recipes, or planning.
- Added FR-016 and SC-007: the M1.5 op-model fixture gate (create through rename, concurrent adds,
  conflicting stock, edit versus delete, order independence); R-16 and R-17 traced to M2.
- FR-005, FR-010, and D3 now require one transaction with all ops for re-add and rename (today's API needs
  two changes), and define rename onto a live or deleted name.
- User Story 3 and FR-008 no longer assume D2's outcome; D2 option C is marked as a scope change; the
  cooked version decides the offer, and no offer appears when it can't be determined.
- FR-006 and D1 require a deterministic rule (stable tie-break, rounding, empty total) and the displayed
  revision; the CLI rule is described accurately.
- Added FR-017 (N-08), widened SC-002 to the N-09 baseline, widened SC-006 to all text details and staging,
  and added an invalid-expiry edge case.
- Corrected the evidence table: there is no rename in the vault API, no pantry projection, and no remote
  merge test yet.
- Round 2: fixtures must cover every delivery-order permutation and duplicate delivery, with recorded losing
  values; D3-A's rename onto a deleted name is defined separately from FR-005's re-add; the coverage example
  matches round-down (77%); stale post-cook offers are refreshed or discarded; SC-008 gives N-08 a check.
