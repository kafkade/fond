<!--
Sync Impact Report (scratch for review; remove before committing)
- Version change: template -> 1.0.0 (initial adoption of the kafkade preset 1.1.0)
- Principles: I-VI as in the preset template; none renamed
- Added sections: Product truth and scope filled; Principle sections listed
- Removed sections: none
- Deferred: Ratified date stays pending until the maintainer approves this file
-->
# fond Constitution

This constitution adopts the repository's agent instructions instead of
restating them, so the project has one source of principles. Agents load
`AGENTS.md` in every session; Spec Kit phases read this file and follow it
there.

## Core Principles

### I. AGENTS.md governs

`AGENTS.md` is authoritative. The sections listed under "Principle sections"
below are this project's non-negotiable principles. Read `AGENTS.md` in full
before any Spec Kit phase. Where a Spec Kit template or command conflicts with
it, `AGENTS.md` wins; note the conflict in the artifact.

### II. Product truth and scope

`PRODUCT.md` records current product truth and product principles.
`docs/release-alpha.md` is the Alpha scope contract and wins over
`ROADMAP.md` and older ADRs on scope, platform priority, or storage; every
spec cites its requirement IDs (R-NN functional, N-NN non-functional) and
the journeys (J1–J11) it serves, or explains why none apply. ADRs in `docs/adr/`
(`NNN-short-name.md`, titled `ADR-NNN`) record why; `ADR-024` sets the
iPhone + Mac direction and `ADR-025` the sync protocol. The persisted formats
are specified in `docs/vault-format-v1.md`, `docs/snapshot-format-v1.md`, and
`docs/export-format-v1.md`. `DESIGN.md` records the app's design system.
GitHub milestones and issues record status and order.

### III. Maintainer approval gates

Each phase (specify, plan, tasks, implement) needs the maintainer's explicit
approval before the next begins. Agents never record an approval the
maintainer didn't give, and a recommendation is not a decision. Accepting a
plan doesn't authorize implementation unless the maintainer says so.

### IV. Evidence over claims

A requirement is met only when a named check demonstrates it. Record the
exact command or procedure and its result; mark anything that needs hardware,
credentials, or maintainer access as blocked rather than passed.

### V. Git and tracker boundaries

Follow the Git policy in `AGENTS.md`. Unless it says otherwise, agents leave
every change uncommitted for maintainer review and don't create or change
branches, commits, pull requests, issues, or milestones without explicit
authorization.

### VI. Specs are not releases

Implementing a spec adds `Unreleased` changelog entries; it doesn't bump a
version, tag, or publish. The maintainer cuts releases, following the release
policy in `AGENTS.md`.

## Principle sections

- Non-Negotiable Constraints
- Architecture (including Storage Model and Key Data Model Decisions)
- Conventions
- Spec-Driven Workflow
- Specs and releases
- Git Policy
- CI / Infrastructure Dependency

## Governance

Amend principles in `AGENTS.md` through the normal review process, not here.
Change this file only when the list of principle sections or the product
truth documents change, and bump its version: MINOR when a section is added
or removed, PATCH for wording.

**Version**: 1.0.0 | **Ratified**: Pending maintainer review | **Last Amended**: 2026-12-13
