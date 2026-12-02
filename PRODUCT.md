# Product

<!-- impeccable:product-schema 1 -->

## Platform

ios

One SwiftUI app for iPhone and Mac (ADR-024). The CLI is an unreleased developer
tool; web, voice, Watch, and the sync server are dormant.

## Users

The owner first: a home cook with an iPhone and a Mac, years of recipes in Paprika,
a CLI `~/fond` library, and subscription sites, who strongly prefers private, owned
data. Cooking happens in the kitchen, with wet or busy hands, not at a terminal.

## Product Purpose

fond is a private, local-first recipe and cooking app. It keeps every recipe, photo,
note, pantry item, list, and plan encrypted on the device, imports existing
collections in minutes, and helps you actually cook with timelines that work
backward from when you want to eat. Success: finding, planning, shopping, and
cooking are quick and native on both devices, and the library is always exportable
losslessly as Cooklang.

## Positioning

Cooklang-native plain-text recipes you own forever, frictionless import (Paprika,
schema.org sites, capture), and realistic cook timelines scheduled backward from
serve time, with end-to-end-encrypted sync and no account or server.

## Operating Context

Browsing and planning on the Mac or phone; cook mode and kitchen timers on the
iPhone at the counter; grocery lists checked off in the store.

## Capabilities and Constraints

See `docs/release-alpha.md` (source of truth, journeys J1–J11, R-xx/N-xx).

## Brand Commitments

- Name is always lowercase: **fond**.
- Mark: a round pan seen from above with the ember dot inset at its centre (the fond), straight handle to the right, on deep olive `#536907`; see `brand/brand-guidelines.md`.
- The name: French *fond de cuisine*, the browned bits in a pan that form the
  foundation of a sauce; English *fondness*, warmth and affection.
- fond is a kafkade app and shares the kafkade app system with brega and toku
  (`kafkade/brega` and `kafkade/toku` `brand/brand-guidelines.md`): Flexoki palette,
  flat bold mark of one or two shapes on the superellipse tile, the ember dot
  (`#AF3029` light / `#D14D41` dark) as the family signature, a 96-unit stroke on
  the 1024 grid, Space Grotesk SemiBold lowercase wordmark, IBM Plex for text.
- Each app owns one colour: brega signal yellow `#D0A215`, toku deep teal
  `#1C6C66`, fond deep olive `#536907`.
- Rejected across kafkade marks: cartoonish or puffy rendering, literal category
  clichés (for cooking: chef hats, crossed fork and knife, whisks, steam squiggles),
  ornament, mountain/outdoor themes.

## Evidence on Hand

- No user counts, testimonials, or ratings exist; do not fabricate them.

## Product Principles

1. Local-first and private: everything works offline; data is encrypted on device.
2. Your recipes are plain-text Cooklang you own forever.
3. Import is a superpower: lossless, idempotent, never overwrites edits.
4. Help people actually cook: realistic timelines, never fabricated timings.
5. Family-shared by design, with personal notes and ratings.
