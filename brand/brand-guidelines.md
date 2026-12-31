# fond brand files

These are fond's name, mark, and icons. They are generated files: kafkade draws them in
its private brand repository and copies them in here. Don't edit them in this repository;
ask the maintainer for a change to the mark. CI checks every file against
[`SHA256SUMS`](SHA256SUMS).

The mark is a pan seen from above, with the ember dot in it: the *fond*, the browned bits a
good sauce is built on. The pan is cut from paper, with an opening that shows its base
underneath, and a straight handle to the right, on fond's deep olive tile.

## What the files are

| Folder | Files |
| --- | --- |
| `assets/` | `fond-icon-{light,dark,tinted}.svg`: the icon on its rounded tile, for documents, websites, and presentations; `fond-glyph.svg`: the single-colour mark; `fond-wordmark.svg`: the name alone; `fond-lockup-horizontal-{paper,night,olive}.svg` and `fond-lockup-stacked-{paper,night}.svg`: mark and name together, for light, dark, and olive backgrounds |
| `assets/app-icon/` | `fond.icon`: the Icon Composer document the app uses (`apple/FondApp/project.yml`), with flat layers (the system adds the light and shadows); `fond-appicon-{light,dark,tinted}-1024.svg` and `.png`: 1024 px full-bleed masters with the shadows drawn in, for the web and older asset catalogs; `layers/`: the inside of the pan, the pan, and the dot as separate layers, back to front |
| `social/` | `banner-github-1280x640.svg` and `.png`: the repository's social preview |
| `SHA256SUMS` | The checksum of every file above |

## Colours

| Name | Hex | Role |
| --- | --- | --- |
| Deep olive | `#536907` | fond's colour: the light tile, and the app's accent in light mode |
| Light olive | `#879A39` | The pan on the dark tile, and the app's accent in dark mode |
| Ember | `#AF3029` | The dot (light); kafkade's accent |
| Ember, dark | `#D14D41` | The dot (dark) |
| Night | `#1C1B1A` | The dark tile; the wordmark on light backgrounds |
| Paper | `#FFFCF0` | The pan on olive; the wordmark on dark backgrounds |

## Using the logo

Do:

- write the name in lowercase: **fond**;
- use the files as they are, with the lockup that suits the background;
- keep at least one dot diameter clear around the icon and any lockup.

Don't:

- angle the handle, or draw the pan in perspective;
- put the ember dot directly on olive (the two are almost equally light), recolour it, or
  shade it into a ball;
- put the light icon on an olive background (use the dark icon, as the olive lockup does);
- stretch, rotate, mirror, outline, or add effects to any file;
- set the wordmark in another typeface, in capitals, or with a capital F;
- use another kafkade app's colour as fond's tile;
- use the name or logo to suggest that kafkade made or endorses something it didn't.

The code is licensed AGPL-3.0-only; the name, mark, wordmark, lockups, and app icon
aren't part of that licence. [`TRADEMARKS.md`](../TRADEMARKS.md) says how they may be used.
