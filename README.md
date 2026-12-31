<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/assets/fond-lockup-horizontal-night.svg">
    <img alt="fond" src="brand/assets/fond-lockup-horizontal-paper.svg" width="300">
  </picture>
</h1>

**A local-first personal cooking & recipe management system.**

Your recipes, your data, your kitchen. No fond account. Private by design.

> **Today vs. the alpha:** the encrypted vault and end-to-end encrypted sync described here
> are **alpha goals, not yet built**. The current app and CLI store recipes, photos, and the
> database in **plaintext** (protected only by your OS disk encryption); see
> [What fond protects](docs/book/src/security.md) before putting sensitive data in them.

fond combines the web-clipping convenience of [Paprika](https://www.paprikaapp.com/),
the open-format philosophy of [Cooklang](https://cooklang.org/), and the meal-planning
depth of [Mealie](https://mealie.io/). The alpha is a private iPhone and Mac app designed
to keep every recipe, photo, note, and plan encrypted on your devices, sync it end to end
encrypted through your own iCloud, and always export it losslessly as Cooklang.

The examples below use the CLI, which is now an unreleased developer tool over the same
Rust core:

```sh
fond import paprika ~/recipes.paprikarecipes  # Bring your Paprika collection
fond import url https://example.com/recipe    # Import from any recipe site
fond search "braised pork"                    # Instant full-text search
fond view chicken-adobo                       # Render a recipe
fond cook chicken-adobo --serve-at 19:00      # Backward-scheduled cook mode
fond cook chicken-adobo --voice               # Hands-free voice cook mode (local-first)
fond pantry check chicken-adobo               # What do you have? 85% coverage
fond suggest                                  # What can I cook now? Ranked by coverage
fond grocery from-recipe chicken-adobo        # Pantry-aware shopping list
fond plan week --add monday:dinner=chicken-adobo
fond scoreboard --since 2025-01-01            # What have you cooked most?
```

> **Status**: Re-baselined to an **iPhone + Mac alpha** (personal, TestFlight) —
> see [ADR-024](docs/adr/024-iphone-mac-first-product-direction.md) for the direction and
> [docs/release-alpha.md](docs/release-alpha.md) for scope, requirements, and the release
> gate. The CLI exists as an unreleased developer tool; [ROADMAP.md](ROADMAP.md) holds the
> long-term plan and domain research.

---

## Why "fond"?

**fond** has two meanings that capture what this project is about:

In French cooking, a **fond** (*fond de cuisine*) is the caramelized layer of browned
bits left at the bottom of a pan after searing. It's the flavor foundation — you deglaze
it to build a sauce. Every great dish starts with a good fond.

In English, **fond** means warmth and affection — the feeling embedded in a family's
recipes, the handwritten notes in the margins, the memory of cooking together.

The name captures both: the technical foundation of good cooking and the emotional
foundation of a family kitchen.

> *"The foundation of your kitchen."*

---

## Principles

- **Your data, your recipes.** Every recipe keeps its exact Cooklang text. In the alpha, the
  app's encrypted vault is the working copy and a lossless export gives you a plain `.cook`
  folder, photos, and your notes and plans at any time.
- **Local-first.** Works fully offline with no fond account; sync additionally needs an Apple
  Account. Network access is only for user-initiated URL imports and opt-in sync. No telemetry.
- **Private by default (alpha goal).** The alpha app encrypts everything you author at rest
  (SQLCipher, unlocked with Face ID / Touch ID), and opt-in sync sends recipe and activity
  payloads through your iCloud private database as ciphertext; Apple can still see record
  counts, sizes, and timing. See [ADR-024](docs/adr/024-iphone-mac-first-product-direction.md).
  What is protected today is described in [What fond protects](docs/book/src/security.md).
- **Family-shared.** Designed for a household from day one. Personal notes, ratings,
  and dietary preferences are per-user; recipes are shared. The alpha is single-user;
  household sharing builds on the same schema.
- **Cooklang-native.** Recipes use the open [Cooklang](https://cooklang.org/) format.
  No proprietary file formats. No lock-in.
- **iPhone + Mac first.** One SwiftUI app over a Rust core. The CLI, web UI, and Apple
  Watch companion are dormant or developer-only for now.
- **Import everything.** Bring your Paprika collection, a `.cook` folder, or any recipe
  site with structured data, and capture subscription recipes (NYT Cooking, Cook's
  Illustrated) by pasting or photographing them — fond never scrapes those services.
- **Open source.** Licensed under AGPL-3.0-only, with a [names policy](TRADEMARKS.md). Outside code isn't accepted
  until there's a rule for it ([kafkade's licensing decision](https://github.com/kafkade/kafkade-core/blob/main/docs/licensing.md)); issues and ideas are welcome.

## Planned Features

- 📝 Recipe management with Cooklang round-trip fidelity
- 📥 Import from Paprika, schema.org sites, `.cook` folders, and captured text or photos
- 📤 Lossless export to a `.cook` folder, photos, and JSON
- 🔐 Encrypted vault on device and end-to-end encrypted iCloud sync between iPhone and Mac (alpha, planned)
- 🔍 Instant full-text search with tag, cuisine, and time filters
- ⏱️ Realistic cooking timelines with backward scheduling from serve time
- 🍳 TUI cook mode with live timers and step-by-step guidance
- 🥘 Presence-based pantry with recipe coverage percentage
- 🛒 Pantry-aware, aisle-grouped grocery lists
- 📅 Weekly meal planning with consolidated shopping
- 👨‍👩‍👧‍👦 Family profiles with dietary preferences and allergen flags
- 📊 Personal scoreboard — most cooked, highest rated, cooking history
- ⚖️ Recipe scaling with non-linear ingredient warnings
- 📱 Native iPhone and Mac app (alpha in progress)
- 💤 Dormant for now: web UI (`fond serve`), voice cook mode, Apple Watch companion,
  community sharing, self-hosted sync server

## Architecture

In the alpha app, an encrypted SQLCipher vault per device will be authoritative; search and
structured rows are rebuildable projections, and sync relays encrypted ops through CloudKit
([ADR-024](docs/adr/024-iphone-mac-first-product-direction.md)). The CLI developer tool keeps
its own file-based home:

```text
~/fond/
  recipes/            ← .cook files (SOURCE OF TRUTH)
    chicken-adobo.cook
    sourdough.cook
  photos/             ← content-addressed images
  fond.db             ← SQLite index (DERIVED, rebuildable)
  config.toml
```

### Tech Stack

- **Language**: Rust (2021 edition)
- **Recipe format**: [Cooklang](https://cooklang.org/) (`.cook` plain text)
- **Database**: SQLite with FTS5 full-text search
- **CLI**: clap v4 with `--json` for scripting
- **TUI**: ratatui (cook mode)
- **Web**: Axum + HTMX (Phase 4)
- **Native Apple**: UniFFI + SwiftUI (`fond-ffi` + [`apple/`](apple/)) — the primary product (alpha)
- **Architecture**: Cargo workspace — `fond`, `fond-core`, `fond-domain`, `fond-store`,
  `fond-import`, `fond-scrape`, `fond-timeline`, `fond-ffi`, plus dormant `fond-web` and `fond-voice`

## Documentation

- [Alpha scope](docs/release-alpha.md) — what's in the iPhone + Mac alpha and how readiness is judged
- [Product Roadmap](ROADMAP.md) — long-term plan and domain research
- [Architecture Decision Records](docs/adr/) — 24 ADRs covering load-bearing decisions
- [What fond protects](docs/book/src/security.md) — what's encrypted, what isn't, and recovery honesty
- [Native Apple apps](apple/) — building the SwiftUI app over the UniFFI bridge
- [Brand files](brand/brand-guidelines.md) — the logo, app icon and lockups, and how they may be used
- [Contributing Guide](CONTRIBUTING.md) — development setup and contribution guidelines

## License

[AGPL-3.0-only](LICENSE). The fond name, mark and icon are covered by the [names policy](TRADEMARKS.md), not by
the licence. Releases made before this
change stay available under MIT. Why: [kafkade's licensing
decision](https://github.com/kafkade/kafkade-core/blob/main/docs/licensing.md).

---

*Built by [kafkade](https://github.com/kafkade).*
