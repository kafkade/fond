# fond — Brand Guidelines

fond is a kafkade app. It shares the kafkade app system with its siblings
[brega](https://github.com/kafkade/brega/blob/main/brand/brand-guidelines.md) and
[toku](https://github.com/kafkade/toku/blob/main/brand/brand-guidelines.md): the
Flexoki palette, Space Grotesk and IBM Plex, a flat mark on the rounded tile, and
the ember dot as the family signature. Each app owns one colour; fond's is deep
olive.

Open [preview.html](preview.html) in a browser to see every variation side by
side.

## The mark

A round pan seen from directly above, with the ember dot at its centre. The dot is
the *fond*: the browned bits left in the pan that a good sauce is built on.

- **The pan** is a solid circle with a straight handle pointing right and a
  hanging hole at its end. The handle never angles: a diagonal handle turns the
  pan into a magnifying glass.
- **The dot** is the kafkade signature. It sits at the pan's centre inside a
  20-unit inset ring that is cut out of the pan, so the ring always shows the
  colour behind the icon.
- Like brega, the dot leads and a horizontal shape runs to the right; like toku,
  the dot is held in paper by an inset ring.
- Keep the dot ember (`#AF3029`, or `#D14D41` on dark) in every colour rendering.

## Name

- Always lowercase: **fond**, including the wordmark and the app's display name.
- The endorsement line is **by kafkade**, set in IBM Plex Mono.

## Colour

| Name | Hex | Role |
| --- | --- | --- |
| Deep olive | `#536907` | Light tile. fond's own colour (Flexoki green-700). |
| Light olive | `#879A39` | Pan on the dark tile. |
| Ember | `#AF3029` | The dot (light). kafkade's accent. |
| Ember, dark | `#D14D41` | The dot (dark). |
| Night | `#1C1B1A` | Dark tile; wordmark on light backgrounds. |
| Paper | `#FFFCF0` | Pan on olive; light background; wordmark on dark. |

Paper on deep olive is 6.0 : 1, matching brega (6.3 : 1) and toku (6.0 : 1), so
the three icons carry the same weight side by side.

**Never put the ember dot directly on olive.** The two are almost equally light,
so the dot only reads because the paper of the pan sits between them.

Every kafkade app's tile colour and measured contrast are in the
[colour registry](https://github.com/kafkade/brand/blob/main/docs/colour-registry.md).

## Typography

- **Wordmark:** Space Grotesk SemiBold, tracking −0.02em, outlined in the SVGs so
  it renders without the font installed.
- **Display:** Space Grotesk. **Body:** IBM Plex Sans. **Labels and code:** IBM
  Plex Mono.
- In the app, use the platform system fonts for interface text and keep the brand
  faces for marketing surfaces.

## Variations

| Use | File |
| --- | --- |
| App icon, light (default) | `assets/fond-icon-light.svg` |
| App icon, dark | `assets/fond-icon-dark.svg` |
| App icon, tinted | `assets/fond-icon-tinted.svg` |
| App icon, dimensional finish (marketing only) | `assets/fond-icon-dimensional.svg` |
| Single-colour glyph (menu bar, templates, favicons on busy backgrounds) | `assets/fond-glyph.svg` |
| Wordmark only | `assets/fond-wordmark.svg` |
| Horizontal lockup, light backgrounds | `assets/fond-lockup-horizontal-paper.svg` |
| Horizontal lockup, dark backgrounds | `assets/fond-lockup-horizontal-night.svg` |
| Horizontal lockup, on deep olive | `assets/fond-lockup-horizontal-olive.svg` |
| Stacked lockup, light / dark | `assets/fond-lockup-stacked-paper.svg`, `assets/fond-lockup-stacked-night.svg` |
| GitHub social preview | `social/banner-github-1280x640.png` (upload in repository settings) |

`fond-icon-*.svg` include the rounded tile and are for documents, websites, and
presentations. Use the full-bleed sources below for the real app icon.

## App icon

`assets/app-icon/` holds full-bleed squares with no rounded corners and no
transparency; iOS and macOS apply the mask:

- `fond-appicon-{light,dark,tinted}-1024.svg` and `.png`: one 1024×1024 image per
  iOS 26 appearance.
- `layers/pan.svg` and `layers/dot.svg`: separate foreground layers for Icon
  Composer (`.icon`), with deep olive `#536907` as the background fill. The inset
  ring and hanging hole are already cut out of the pan layer. Let the system add
  the Liquid Glass highlights; don't bake shadows or gradients into the layers.

## Clear space and minimum size

- Keep at least one dot diameter clear around the icon and around any lockup.
- The icon holds down to 16 px. Below 24 px in a lockup, drop "by kafkade".

## Don't

- Angle or tilt the handle, or draw the pan in perspective; the dot stays a
  perfect circle.
- Recolour the dot, fill the inset ring, or put the dot directly on olive.
- Put the light icon on a deep-olive background (use the dark icon, as in the
  olive lockup).
- Use brega's signal yellow or toku's deep teal as fond's tile.
- Set the wordmark in another typeface, in capitals, or with a capital F.
- Stretch, rotate, outline, or add effects to any asset.

## Rollout

Applying the brand is tracked in two milestones:

- [Brand rollout](https://github.com/kafkade/fond/milestone/13): app icon and accent
  colour (#204), lowercase display name and App Store name (#205), onboarding and unlock
  (#206), and the dormant watch, web, and CLI surfaces when they return (#207).
- The website, fond.kafkade.com, is built in
  [kafkade/app-sites](https://github.com/kafkade/app-sites) (milestone
  [fond.kafkade.com](https://github.com/kafkade/app-sites/milestone/4)) alongside the
  other kafkade app sites. Linking it from this repo stays here (#214).
- Rules shared by every kafkade app live in [kafkade/brand](https://github.com/kafkade/brand).

## Regenerating

Every SVG and `preview.html` is generated by [build.py](build.py), which outlines
the wordmark from the fonts in `fonts/`. Edit `build.py` rather than the outputs,
then run from the repository root:

```sh
python3 -m venv /tmp/fond-brand
/tmp/fond-brand/bin/pip install -r brand/requirements.txt
/tmp/fond-brand/bin/python brand/build.py
```

PNGs are exported from the SVGs at their native size (1024×1024 for app icons,
1280×640 for the banner) with any SVG renderer, for example
`rsvg-convert -w 1024 in.svg -o out.png`.

## Licensing

- The fond name, mark, and wordmark identify kafkade's app. The repository's
  licence covers the code and does not grant trademark rights. Use the assets to
  refer to fond; don't use them for other products or in ways that suggest
  endorsement.
- The fonts in `fonts/` are distributed under the SIL Open Font License 1.1
  (`fonts/OFL-*.txt`).
