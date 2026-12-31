---
name: fond
description: A household's recipes as kitchen cards, in native iPhone and Mac chrome tinted deep olive.
world: "Kitchen fiche"
colors:
  olive: "#536907"
  olive-dark: "#879A39"
  ember: "#AF3029"
  ember-dark: "#D14D41"
  olive-wash: "rgba(83, 105, 7, 0.12)"
  olive-flash: "rgba(83, 105, 7, 0.22)"
  system-background: "#FFFFFF"
  system-background-dark: "#000000"
  label: "#000000"
  label-dark: "#FFFFFF"
  secondary-label: "rgba(60, 60, 67, 0.6)"
  secondary-label-dark: "rgba(235, 235, 245, 0.6)"
  separator: "rgba(60, 60, 67, 0.29)"
typography:
  display:
    fontFamily: "SF Pro, -apple-system, system-ui, sans-serif"
    fontSize: "34px"
    fontWeight: 700
    lineHeight: 1.21
  headline:
    fontFamily: "SF Pro, -apple-system, system-ui, sans-serif"
    fontSize: "22px"
    fontWeight: 700
    lineHeight: 1.27
  title:
    fontFamily: "SF Pro, -apple-system, system-ui, sans-serif"
    fontSize: "17px"
    fontWeight: 600
    lineHeight: 1.29
  body:
    fontFamily: "SF Pro, -apple-system, system-ui, sans-serif"
    fontSize: "17px"
    fontWeight: 400
    lineHeight: 1.29
  meta:
    fontFamily: "SF Pro, -apple-system, system-ui, sans-serif"
    fontSize: "15px"
    fontWeight: 400
    lineHeight: 1.33
  footnote:
    fontFamily: "SF Pro, -apple-system, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.38
  label:
    fontFamily: "SF Pro, -apple-system, system-ui, sans-serif"
    fontSize: "12px"
    fontWeight: 500
    lineHeight: 1.33
rounded:
  quantity: "6px"
  notice: "10px"
  tile: "22%"
  chip: "9999px"
spacing:
  xxs: "4px"
  xs: "6px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "24px"
  xxl: "32px"
  gutter: "36px"
  tail: "40px"
components:
  quantity-changed:
    textColor: "{colors.olive}"
    typography: "{typography.body}"
    rounded: "{rounded.quantity}"
    padding: "2px 6px"
  quantity-flash:
    backgroundColor: "{colors.olive-flash}"
    textColor: "{colors.olive}"
    rounded: "{rounded.quantity}"
    padding: "2px 6px"
  quantity-unchanged:
    textColor: "{colors.secondary-label}"
    typography: "{typography.body}"
    padding: "2px 6px"
  ingredient-row:
    typography: "{typography.body}"
    padding: "9px 0"
    height: "44px"
  rule-dot:
    backgroundColor: "{colors.ember}"
    rounded: "{rounded.chip}"
    size: "8px"
  timer-chip:
    backgroundColor: "{colors.olive-wash}"
    textColor: "{colors.olive}"
    typography: "{typography.label}"
    rounded: "{rounded.chip}"
    padding: "3px 8px"
  monogram-tile:
    backgroundColor: "{colors.olive-wash}"
    textColor: "{colors.olive}"
    rounded: "{rounded.tile}"
    size: "52px"
  text-button-more:
    textColor: "{colors.olive}"
    typography: "{typography.body}"
  recipe-row:
    typography: "{typography.title}"
    padding: "4px 0"
---

<!-- The frontmatter's typography `title:` token is not a document title. -->
<!-- markdownlint-configure-file { "MD025": { "front_matter_title": "" } } -->

# Design System: fond

## Overview

<!-- The Impeccable DESIGN.md format parses this exact line. -->
<!-- markdownlint-disable-next-line MD036 -->
**Creative North Star: "The Kitchen Fiche"**

A recipe in fond is a kitchen card, not an article. Every recipe screen reads in the same order: a photo band, the title, one line of meta, a story held to two lines with More, then the ingredients beside the method. The cook sees what the dish is and what goes into it in one glance, and the servings control sits right on the card. The world refuses the recipe-blog scroll, where an essay comes before the recipe, and the tabbed Ingredients | Steps split, which hides half the card.

The chrome is Apple's own. Split views, plain lists, steppers, switches, menus, popovers, the search field, and toolbars are all native iOS 26 and macOS 26 controls, tinted deep olive. Type is SF at system text styles, so Dynamic Type, Dark Mode, and VoiceOver work the way they do everywhere else on the device. The identity comes from three things only: the olive tint, food photography, and the way the card behaves when it is scaled.

That behavior is the signature. Changed quantities turn olive and flash olive once. A quantity that a kitchen rule adjusted (leavening, salt, fat) carries a small ember dot, and tapping it explains the rule. Ember appears nowhere else.

**Key Characteristics:**

- Fiche order on every recipe: photo band, title, meta, two-line story, ingredients beside method.
- Native chrome everywhere; one olive accent; ember only as the rule dot.
- SF at system text styles; Dynamic Type drives every size.
- Flat surfaces on the system background, with hairline dividers and no cards.
- Food photos as the only imagery; a quiet olive monogram tile stands in when a recipe has none.
- Quantities as a cook writes them: typographic fractions (1½, ⅝ to ¾) and tabular digits.

## Colors

One brand voice (olive) on system neutrals, plus a single semantic signal (ember) that the brand reserves.

### Primary

- **Deep Olive** (`olive`, `olive-dark` in Dark Mode): fond's own colour from the brand guidelines, mirrored in the `AccentColor` asset and `FondTheme.olive`. It tints all system chrome (selection, toolbar icons, switches, steppers, the sidebar), and in content it marks changed quantities, step numbers, row tags, the More button, timer chips, and monogram tiles. Change the asset and `FondTheme` together.
- **Olive Wash** (`olive-wash`): olive at 12% opacity. The fill behind timer chips and monogram tiles.
- **Olive Flash** (`olive-flash`): olive at 22% opacity. Only behind a quantity in the moment it changes, then fades to nothing.

### Secondary

- **Ember** (`ember`, `ember-dark` in Dark Mode): kafkade's family accent and the dot in fond's logo. In the app it marks a rule-adjusted quantity: the 8pt rule dot, the 6pt dot in the rule legend, and the 8pt dot in the rule popover's heading. It has no other use.

### Neutral

- **System Background** (`system-background`, `system-background-dark`): the recipe card's ground (`.background`), plain lists on iPhone, and native sidebar and list materials on Mac and iPad. fond never sets its own surface colour.
- **Label** (`label`, `label-dark`): titles, ingredient names, step text, and the story.
- **Secondary Label** (`secondary-label`, `secondary-label-dark`): meta lines, unchanged quantities, the Smart scaling caption, section names in the method, the legend, and notes.
- **Separator** (`separator`): the hairline `Divider` under every ingredient row and native list separators.

The neutral values are Apple's iOS semantic colours, given for reference. The build always uses the semantic colour, never a literal.

### Named Rules

**The One Voice Rule.** Olive is the only accent. Anything interactive or changed is olive; everything else is a system neutral.

**The Ember Reserve Rule.** Ember means one thing: "a kitchen rule adjusted this quantity." It is never a button, a badge, a warning, or decoration.

**The No Ember On Olive Rule.** The ember dot never sits directly on olive or on an olive wash. The two are almost equally light, and the dot disappears (brand guidelines).

## Typography

**Display Font:** SF Pro (system), at system text styles
**Body Font:** SF Pro (system), at system text styles
**Label/Mono Font:** SF Pro with monospaced digits for quantities, servings, and step numbers; SF Mono only for a recipe shown as raw text

**Character:** a native world. The type is the platform's, so a recipe reads like a well-set system document, and Dynamic Type scales it without breaking the card.

### Hierarchy

Sizes are the iOS Large defaults in points. macOS maps the same styles to its own smaller sizes, and Dynamic Type moves all of them together.

- **Display** (`.largeTitle` bold): the recipe title on the card, and the native large title of the recipe list on iPhone.
- **Headline** (`.title2` bold): the two section heads, Ingredients and Method.
- **Title** (`.headline`, semibold): recipe row titles (up to two lines), method section names (secondary), the rule popover heading, and the inline toolbar title once the card title scrolls away.
- **Body** (`.body`): ingredient names, quantities, step text, and the story. Quantities that changed are semibold olive. Step numbers are bold olive. The story is held to a 620pt measure.
- **Meta** (`.subheadline`, secondary): the meta line under the title and in rows ("Traditional Filipino Recipe · 4 servings · 15 min prep"), and the Smart scaling caption.
- **Footnote** (`.footnote`, secondary): the rule legend, scaling notes, and the raw-text notice. The rule popover body uses `.callout`.
- **Label** (`.caption`): row tags in olive; timer chips in medium weight, olive; the "optional" marker, secondary.

### Named Rules

**The System Styles Rule.** Every size is a system text style. No fixed point sizes and no custom faces. Weight changes carry the emphasis.

**The Kitchen Numerals Rule.** Quantities are set as a cook writes them: `1 1/2` becomes `1½`, `5/8 to 3/4` becomes `⅝ to ¾` (`KitchenNumerals`). Fractions without a glyph stay as written. Every number in a column uses monospaced digits.

**The Middle Dot Rule.** Meta and tag runs join with a spaced middle dot ("1 h · Traditional Filipino Recipe", "chicken · comfort food"). Rows show at most two tags.

## Layout

**Library.** At regular width (Mac, iPad) a three-column `NavigationSplitView`: a sidebar with All Recipes and Tags, each with a count badge (200 / 230 / 300pt min / ideal / max); a recipe list with search pinned (300 / 340 / 440pt); and the recipe. At compact width (iPhone) a tab bar holds Recipes, Pantry, Groceries, and Search. Recipes is a two-column split that opens on the recipe list with a large "Recipes" title; tags move into a filter menu at the leading edge of its toolbar, and More (with Settings) sits at the trailing edge. Search is "Title, ingredient, or tag". With nothing selected, the detail column is a native empty state ("Choose a recipe").

**The card.** One scroll column on the system background, at most 1100pt wide. Margins are 16pt narrow and 32pt wide. The photo band runs edge to edge (under the status bar on iPhone). Its height is about a third of the screen, never taller than 16:9 and never shorter than 160pt: `max(160, min(width × 0.56, height × 0.36))`. The header follows 20pt below the band (16pt with no photo), with 8pt between title, meta, and story. The fiche follows 24pt below and ends with 40pt of bottom space.

**Wide vs. narrow.** The card is wide when its own width is at least 680pt and the text size is not an accessibility size. Wide puts ingredients in a 330pt column beside the method with a 36pt gutter. Narrow stacks ingredients above the method with 32pt between. It is one layout that changes shape, so the chosen servings survive a reflow. On iPhone, the Ingredients head, servings stepper, Smart scaling switch, and the first ingredients sit in the first viewport.

**Rhythm.** Spacing comes from a small kit: 4, 6, 8, 12, 16, 24, 32 (with 9, 10, 14, 36, and 40 used once each). Ingredient rows are 9pt top and bottom with a 44pt minimum. Steps are 14pt apart, with 12pt between the number and its text. Recipe rows have a 52pt thumbnail, 12pt to the text, and 3pt between lines.

## Elevation & Depth

Flat. Content never casts shadows and never sits in a card. Depth comes only from the platform: Liquid Glass toolbars and search, the Mac sidebar material, and the popover that explains a rule. On the card, the photo band against the plain background and hairline dividers between ingredient rows do all the separating.

### Named Rules

**The No Card Rule.** The recipe card is a metaphor, not a container. Ingredients and method sit directly on the background, with no panel, border, or shadow around them.

## Shapes

Soft continuous corners, used sparingly. Photo thumbnails and monogram tiles are squares with a continuous corner of 22% of their side (the app-icon squircle in miniature). Timer chips are capsules. The changed-quantity flash uses a 6pt continuous corner. The rule dot and legend dot are circles. The photo band is a full-bleed rectangle with no corners. Everything else takes the native control's own shape.

## Components

Native controls carry their platform shape and states, tinted olive. The components below are fond's own.

### Buttons

- **Native first:** Start Cooking (flame, ⌘R) is a primary toolbar action, icon only on iPhone and with its title on Mac. Steppers, switches, menus, and the factor picker are stock controls tinted olive.
- **More / Less:** a plain text button in body semibold olive under the story. It appears only when the story actually runs past two lines and expands with a 0.25s ease-out.

### Chips

- **Timer chip:** a capsule on olive wash with olive caption-medium text and a timer symbol (3 × 8pt padding). It shows a step's timer duration under the step text. It is informational, not a control.

### Cards / Containers

- **None.** See The No Card Rule. The only filled container is a one-off notice for recipes in conflict (quaternary fill, 10pt corner), and it is not a pattern to repeat.

### Inputs / Fields

- **Search:** the native `.searchable` field, pinned in the list column. Toolbar field on Mac; on iPhone recipes have a Search tab, and Pantry has its own field under its title.
- **Servings:** a native `Stepper` labelled "6 servings" in tabular digits (range 1 to 99). When a recipe has no numeric servings, a native menu picker offers ×½, ×1, ×1½, ×2, and ×3.
- **Smart scaling:** a small native switch with a secondary subheadline caption to its left. Beside the servings control when it fits, stacked below it when not (`ViewThatFits`).

### Navigation

- **Tab bar (iPhone):** the native glass bar with Recipes (book.closed), Pantry (cabinet), and Groceries (cart), and Search as the separate button at its trailing edge. Each tab keeps its place, and after a relock fond returns to the same tab. Search opens with the keyboard up, and closing it returns to the tab before. When a tag is chosen on Recipes, Search says so in its first row ("In baking") with a borderless olive Search All Recipes. Settings, the tag filter, New Recipe, and import stay on Recipes.
- **Sidebar (Mac, iPad):** All Recipes (book.closed), Pantry (cabinet), Groceries (cart), and a Tags section (tag symbol per row), each with a count badge, with olive selection.
- **Recipe row:** a 52pt photo thumbnail or monogram tile, then a title (headline, up to two lines), a meta line (secondary subheadline: total time · source), and up to two tags (olive caption). A "two versions" symbol trails when the recipe is in conflict.
- **Monogram tile:** the recipe's initial in title3 semibold olive on olive wash, standing in for a missing photo. It is quiet on purpose.

### Import sheet

- **Folder import:** a native sheet (`Form`, grouped style, on iPhone and Mac) titled "Import Folder", with Cancel and Import in the toolbar. A first section holds the facts as `LabeledContent` (Folder, To import: "4 recipes · 3 photos") and a footer saying the folder isn't changed. Then sections headed New, Same Name, Already in Your Library, and Can't Import, each with its count trailing in tabular digits. Rows are a title (headline) over the path (secondary subheadline, one line, truncated in the middle) and, when there is something to say, a wrapping secondary line ("1 photo left out"). Same-name rows carry a native switch, off by default. Already-imported recipes sit in a collapsed disclosure group. Progress is a native determinate bar with "4 of 9"; the result is an olive checkmark, a title3 headline ("Imported 4 recipes"), and a footer saying the plain-text files remain. No ember, no cards, no custom chrome.

### Editor sheet

- **Recipe editor:** a native sheet ("New Recipe" / "Edit Recipe") with Cancel and Save, holding a grouped `Form`. First row: a segmented **Form | Cooklang** switch. Form sections: Photos, Details (Title and Description full-width with their names as placeholders; Servings, Source, Source URL, and times as labelled rows with trailing values), Tags, Method (each step numbered in bold olive tabular digits, as on the card; sections, notes, and comments keep a secondary caption), and a read-only Ingredients preview in kitchen numerals. Cooklang shows the exact text in SF Mono at the body style, problems listed in the footer. Fields the form can't hold say "Edit in Cooklang". Delete Recipe is the last, destructive row.
- **Photo strip:** 72pt squircles (22% corner) in a horizontal row, the first captioned "Cover", then a dashed olive Add tile with a menu (Photo Library, Choose File, Take Photo). Each photo's context menu and accessibility actions: Make Cover, Move Earlier/Later, Replace, Remove Location, Remove Photo.
- **Location marker:** `location.fill` in a small capsule on the thin material, on the card's photo band (44pt target, opens a popover with Remove Location) and on strip thumbnails. It means only "this photo says where it was taken"; it is never ember.
- **Compare Versions:** one column per version (side by side on wide screens, a segmented picker on iPhone), monospaced text with each differing line marked by a small olive dot and an olive wash (and an accessibility value), then Keep This Version (prominent) and, when there are exactly two versions, Keep Both. The version the owner just saved is labelled "Your edit".
- **Recently Deleted:** a plain list of title and "Deleted 3 days ago", restored by swipe, context menu, or a Restore button on Mac, with a footer on what comes back.

### Cook mode

- **Plan:** a grouped list. First section: a segmented **As Soon As Possible | At a Time** switch (a date picker follows for a serve time), then `LabeledContent` rows Start ("Now") and Ready, with a footer meta line in middle dots ("10 min hands-on · 1 hr, 35 min hands-off · for 6 servings"). Then Steps: a secondary time column in tabular digits (only for steps with a known length; untimed steps never show a time), the bold olive step number, the step text (three lines), and a timer chip ("about 20 min" when estimated). **Start Cooking** is one full-width prominent button at the bottom.
- **Step:** "Step 2 of 7 · Sauce · 5:25 PM" in secondary subheadline, then the number in bold olive and the step in `.title2`, readable at arm's length. One bordered button per timer the step names ("Start Marinate · 1 hr"), or "Start 20 min Timer" over "Estimated from the step". Then the step's ingredients as fiche rows (name left, kitchen-numeral quantity right, olive semibold when scaling changed it, hairline dividers). **Back** (bordered) and **Next** / **Finish** (prominent) are labelled, full-width, extra-large buttons in a bottom bar on iPhone and iPad, toolbar buttons on Mac (← →). Wide screens keep the timeline in a sidebar, with the current step on an olive wash and done steps as olive checkmarks.
- **Timer rows:** flat, separated by hairlines, never cards. The label (typed, the step's timer name, "Step 2", or "Timer 2") in secondary subheadline, the time left in `.title2` semibold tabular digits (secondary when paused; an olive bell and "Done" when rung), then circular bordered icon buttons (Pause/Resume, +1 minute, Stop) at the large control size. At accessibility sizes the buttons move under the time. The context menu adds **Label…**, whose alert says the label shows in the notification and on the Lock Screen.
- **Finish:** an olive checkmark, "Done Cooking" (title2 bold), and a secondary meta line; running timers stay listed above **Stop Timers and Finish** (or **Done**).
- **Away from cook mode:** the lock screen lists every timer (running, paused, or rung) under Unlock, with the label the owner typed or "Timer 2", never recipe text. On iPhone a **Return to Cooking** bar on Liquid Glass (olive flame, the next timer in tabular digits) sits just above the tab bar on every tab, clear of Store Mode's bar and notices, and hides while searching. On iPad it sits under the library.
- No orange, green, or red: state shows through olive, secondary text, and symbols.

### Recovery kit

- **Kit sheet:** a native grouped sheet titled "Recovery Kit". The code's 18 groups sit in a three-column grid in
  `.title3` monospaced (the one place besides raw Cooklang where a monospaced face is used, because every character
  must be read exactly), under a secondary `FK1` label, followed by Library, Version, and Created rows and **Print…**.
  A new library's kit has **Not Now** and **I Saved It** (which asks once more); a kit shown again has **Done**. No
  Copy: the kit never goes to the clipboard.
- **Entering the kit:** one monospaced multi-line field (no autocorrection, capitals), a secondary footer with the
  problem when there is one, Cancel and Continue.
- **Sync status:** in Settings ▸ iCloud Sync a `LabeledContent` Status row with a secondary footnote explaining the
  state in plain words, then only the actions that apply (Check Again, Enter Recovery Kit…, Show Recovery Kit…,
  Stop Creating Library, destructive Abandon Library Creation… and Forget This Library…), and a link to **How Sync
  Protects Your Library**. Olive only; no badges or colored states.

### Notes and cooks

- **Rating:** five SF stars under the meta line, filled olive for the score and tertiary outlines for the rest, each a 44pt target on iPhone (28pt on Mac). Tapping the current score clears it. VoiceOver hears one adjustable "Rating, 4 of 5 stars" with a Clear Rating action.
- **After the method:** two heads in `.title2` bold like Ingredients and Method, **Notes** and **Cooked**, each with a borderless olive "+" action (Add Note, Log a Cook) trailing, stacked under the head at accessibility sizes. Rows are flat with hairline dividers: a note's text in body over its date in secondary footnote; a cook's day ("Thursday, December 3") over a secondary line in middle dots ("6:04 PM · 1 hr, 12 min · 7 of 7 steps", only what was recorded), then its note in secondary body. Empty states are one secondary line ("No notes yet.", "Not cooked yet."). Edit and Delete live in the context menu and as accessibility actions; a deletion shows "Note deleted." with an Undo button for a few seconds.
- **Sheets:** native grouped forms with Cancel and Save: New/Edit Note (a text editor), Log a Cook (a date-and-time picker and a note), and cook mode's Log This Cook (the cook's summary and a note).
- **Library rows:** the meta line adds the rating (a star symbol and the digit) and "Cooked Dec 3", joined by middle dots, wrapping to two lines rather than clipping.

### Pantry

- **List:** a plain list under the large title "Pantry" with a secondary subtitle ("11 in stock · 3 out"). **Out · 3** comes first, as a ready shopping list: the name, the par as "need 1 kg" in secondary, and a borderless olive Back in Stock button (`arrow.uturn.backward.circle`, a 44pt target that doesn't make the row taller than an In Stock row). **In Stock · 11** follows: the name, then the quantity in kitchen numerals and a calendar symbol with the use-by date, both secondary. Section headers carry the stock state in words, never a colour. A plain olive Recently Deleted row with its count closes the list. Search is pinned (under the title on iPhone); Add sits in the toolbar and asks only for a name.
- **No checkmarks:** stock is in or out, never "done"; checkmarks belong to grocery lists. Swipe trailing to Mark Out (grey) or Delete, leading to Back in Stock (olive); the context menu and VoiceOver actions offer the same. At accessibility sizes the details move under the name.
- **Item editor:** a grouped form: In Stock (switch), then Quantity, Unit, and Par Level as labelled rows with trailing values ("None" placeholders), Use By (a date picker, or Add Use-By Date), and the footer "Quantity, unit, and par are kept exactly as you type them." Rename… and the destructive Delete Item close it. On Mac the form opens with the item's name in `.title2` bold over "In stock" or "Out of stock". Removing a use-by date is reversible, so it stays olive, not red.
- **Coverage on the card:** under the Ingredients head, "5 of 7 in stock · 71%" (the count semibold) beside a thin olive progress bar. Missing ingredients carry a small outlined "need" capsule in secondary before their quantity; optional ingredients never count as missing.
- **After cooking:** on the Finish screen, "Ran out of anything?" (headline) and a secondary line saying nothing changes unless you mark it. Each matched item shows its stored quantity and a capsule toggle, outlined "Used up" until chosen and filled olive "Out" once chosen, with an optional "Left" field. Nothing is selected to start with; **Mark Out** (or "Mark 2 Out") changes only the chosen items.
- No ember, no red or amber states: stock shows through words, order, olive, and secondary text.

### Groceries

- **List:** a plain list under the large title "Groceries" with a secondary subtitle ("9 to buy · 3 in cart"). Aisles in shop order, then **In Cart · 3** with a borderless olive Clear. Each row is a ring, the name over its recipes in secondary caption, and the quantity in kitchen numerals; a checked row has a filled olive ring and a struck-through secondary name, never colour alone. At accessibility sizes the quantity moves under the name.
- **Store Mode (iPhone only):** a labelled toolbar toggle, filled olive when on. Rows are 56pt with a larger ring and name, aisle heads are bold primary, and "3 in cart" with a filled Clear stays in a bar at the bottom. Same items, same actions. Mac and iPad have only the standard list.
- **Item editor:** a grouped form: In Cart (switch) and Aisle, then one row per amount named by its recipe or "Added by you". Choosing a row edits its name, quantity, and unit. Delete closes it.
- **Add to Groceries:** a borderless olive button beside the Ingredients head. Its sheet lists **To Buy** (selected), **In Your Pantry**, and **Optional** (both unselected), each with its count; the filled button names the count ("Add 2").
- **Back in stock?:** when Clear finds pantry items that are out, a half-height sheet lists them with none selected. One filled button reads Clear, or "Clear and Restock 2".
- **Floating bars:** the Store Mode bar and the notices with one action ("5 items cleared." Undo) are solid capsules with a soft shadow, because list text must not show through them. Text on filled olive is white in light mode and black in dark mode.

### Plan

- **iPhone (the Plan tab):** under the large title, the month and week arrows (Today when another week shows), then a seven-day strip: narrow weekday letters over day numbers, the chosen day filled olive, today in olive, and up to three olive dots for its meals. The strip stops growing at the xxLarge text size; VoiceOver reads each day in full ("Tuesday, January 5, today, 2 meals"). A line reads "8 meals from today" with a borderless olive **Add to Groceries**. Below, the chosen day's heading ("Today, Tuesday") and its four meals, each a bold name, "Nothing planned" in secondary when empty, and an olive + at the trailing edge. A recipe with a photo shows it wide (2.4 : 1, 16pt corners) above its title; others are a row with the photo or initial tile.
- **Mac and iPad (Plan in the sidebar):** the recipes, searchable, in the content column ("Drag onto a day"), and the week as a board in the detail: day columns by meal rows, today's column tinted olive at 6% with "Today" and its number on an olive capsule. Each meal shows the recipe's 56pt tile over its title. + appears only in empty squares from today on (on hover elsewhere on the Mac). The toolbar holds the week arrows with This Week, and Add to Groceries with its title. Narrower than 96pt a day, the board scrolls sideways a day at a time.
- **Recipe picker:** + opens it with the day and meal set: a segmented meal choice, a capsule search field, tag chips (All filled olive), and recipe rows; one tap adds, with Undo. On the Mac it is a 300pt popover.
- **Week grid (move, Add to Plan):** days by meals as rounded squares showing what's planned (photos or initials). The meal's current square reads "Here" in a dashed outline; past days' labels are secondary. One tap fills the square olive with a check and closes, with Undo ("Adobo moved to Thursday."). Move… is in each meal's menu and VoiceOver actions; on the board meals also drag between squares.
- **Add to Groceries for the week:** one combined list (To Buy selected, In Your Pantry, Optional) as in the single recipe's review. On iPhone a filled rounded row above it shows the recipes' tiles and "5 recipes · 1 left out", opening the recipes to leave one out or change servings; on Mac and iPad that list sits beside it. "N items added." with Show List follows.

### Ingredient row (signature)

Name on the left, quantity on the right, a hairline divider below, at least 44pt tall. Unchanged quantities are secondary. After scaling, changed quantities turn semibold olive and flash olive once. The flash holds for 60ms, then fades over 0.9s ease-out, and it is skipped when Reduce Motion is on. "optional" follows the name in secondary caption.

### Rule dot (signature)

An 8pt ember circle after the name of a rule-adjusted ingredient. It sits at the name's x-height and is a real button with a 44pt hit target on iOS (28pt on Mac). Tapping it opens a popover: an 8pt ember dot beside "Adjusted by a rule" (headline), the rule in callout, and "Simple multiplying would give …" in secondary. The popover is about 300pt wide and wraps instead of truncating. When any dot is shown, a footnote legend follows the list: a 6pt ember dot and "Adjusted by a rule. Tap the dot for why." ("Click" on Mac).

### Method step

The step number in bold olive tabular digits, right-aligned in a 22pt column, then the step text in body, with timer chips 6pt below. Section names appear as secondary headlines between groups.

## Do's and Don'ts

### Do

- **Do** keep the fiche order on every recipe: photo band, title, meta, two-line story with More, then ingredients beside (or above) the method.
- **Do** use native controls and system materials, tinted with `FondTheme.olive` / the `AccentColor` asset.
- **Do** set every size as a system text style, and let Dynamic Type stack the fiche at accessibility sizes.
- **Do** show what scaling changed: olive semibold quantities, one olive flash, an ember dot with an explanation for rule adjustments.
- **Do** write quantities with kitchen numerals and monospaced digits.
- **Do** fall back to the olive monogram tile when a recipe has no photo.
- **Do** keep the wordmark and display name lowercase: fond.

### Don't

- **Don't** put the ember dot directly on olive or on an olive wash.
- **Don't** use ember for anything except a rule-adjusted quantity.
- **Don't** split ingredients and method into tabs, or put an essay or long story ahead of the ingredients.
- **Don't** wrap the ingredients or method in cards, panels, borders, or shadows.
- **Don't** add an explanatory header or introduction above the recipe or the list.
- **Don't** introduce a second accent colour, a custom typeface, or fixed point sizes.
- **Don't** flash or animate quantities when Reduce Motion is on.
