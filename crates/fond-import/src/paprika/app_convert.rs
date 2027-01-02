//! Paprika → Cooklang conversion for the app (research R4).
//!
//! Separate from the CLI's [`convert_paprika_batch`](super::convert_paprika_batch),
//! which keeps its output. This converter writes YAML front matter whose every
//! value reads back exactly, keeps every ingredient line, escapes text that
//! Cooklang would read as markup, and depends on nothing but its input, so two
//! devices produce identical bytes.
//!
//! Markup escaping uses Cooklang's backslash escape (`\@`), which the parser
//! reads as the character alone, so the text shows exactly as Paprika had it.

use base64::Engine;
use base64::engine::general_purpose::STANDARD_PAD_INDIFFERENT;
use fond_domain::slugify;

use super::reader::Limits;
use super::types::{PaprikaRecipe, RawPhotos};

/// One Paprika recipe converted for the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    pub title: String,
    pub slug: String,
    /// Cooklang text.
    pub text: String,
    /// Plain-language reasons the recipe needs review; empty when it doesn't.
    pub warnings: Vec<String>,
    /// The owner's rating, `1..=5`, or none when Paprika's was 0 (unrated).
    pub rating: Option<u8>,
    /// Paprika's notes, exactly as written, when not blank.
    pub note: Option<String>,
    /// Decoded photos, main photo first, identical images kept once.
    pub photos: Vec<Vec<u8>>,
}

/// Convert with the default [`Limits`].
pub fn convert(recipe: &PaprikaRecipe, photos: &RawPhotos) -> Converted {
    convert_with_limits(recipe, photos, &Limits::default())
}

/// Convert, keeping at most `limits.max_photos` photos of at most
/// `limits.max_photo_bytes` each.
pub fn convert_with_limits(
    recipe: &PaprikaRecipe,
    photos: &RawPhotos,
    limits: &Limits,
) -> Converted {
    convert_inner(recipe, photos, limits, PhotoMode::Decode).0
}

/// Convert without decoding photos, only counting those that would be kept.
/// The text, warnings, rating, and note equal [`convert_with_limits`]'s.
pub(crate) fn convert_for_scan(
    recipe: &PaprikaRecipe,
    photos: &RawPhotos,
    limits: &Limits,
) -> (Converted, u32) {
    convert_inner(recipe, photos, limits, PhotoMode::Count)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PhotoMode {
    Decode,
    Count,
}

fn convert_inner(
    recipe: &PaprikaRecipe,
    raw_photos: &RawPhotos,
    limits: &Limits,
    mode: PhotoMode,
) -> (Converted, u32) {
    let mut warnings = Vec::new();

    let title = match recipe.name.trim() {
        "" => {
            warnings.push("The recipe has no title in Paprika, so it's called Untitled.".into());
            "Untitled"
        }
        t => t,
    };
    let slug = match slugify(title) {
        s if s.is_empty() => "untitled".to_string(),
        s => s,
    };

    let rating = match recipe.rating {
        None | Some(0) => None,
        Some(n @ 1..=5) => u8::try_from(n).ok(),
        Some(n) => {
            warnings.push(format!(
                "The Paprika rating {n} isn't between 0 and 5, so it was left out."
            ));
            None
        }
    };
    let note = recipe.notes.clone().filter(|n| !n.trim().is_empty());

    let mut text = front_matter(recipe, title);
    let mut blocks = Vec::new();
    let in_named_section = ingredient_blocks(
        recipe.ingredients.as_deref().unwrap_or(""),
        &mut blocks,
        &mut warnings,
    );
    direction_blocks(
        recipe.directions.as_deref().unwrap_or(""),
        in_named_section,
        &mut blocks,
        &mut warnings,
    );
    if !blocks.is_empty() {
        text.push('\n');
        text.push_str(&blocks.join("\n\n"));
        text.push('\n');
    }

    let (photos, photo_count) = select_photos(raw_photos, limits, mode, &mut warnings);
    if photo_count == 0 {
        let urls: Vec<&str> = [recipe.image_url.as_deref(), recipe.photo_url.as_deref()]
            .into_iter()
            .flatten()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .fold(Vec::new(), |mut acc, u| {
                if !acc.contains(&u) {
                    acc.push(u);
                }
                acc
            });
        if !urls.is_empty() {
            warnings.push(format!(
                "The photo is only linked on the web ({}); fond doesn't download it.",
                urls.join(", ")
            ));
        }
    }

    let converted = Converted {
        title: title.to_string(),
        slug,
        text,
        warnings,
        rating,
        note,
        photos,
    };
    (converted, photo_count)
}

// ── Front matter ─────────────────────────────────────────────────

fn front_matter(recipe: &PaprikaRecipe, title: &str) -> String {
    let mut out = String::from("---\n");
    yaml_field(&mut out, "title", Some(title));
    yaml_field(&mut out, "description", recipe.description.as_deref());
    yaml_field(&mut out, "servings", recipe.servings.as_deref());
    yaml_field(&mut out, "yield", recipe.recipe_yield.as_deref());
    yaml_field(&mut out, "prep time", recipe.prep_time.as_deref());
    yaml_field(&mut out, "cook time", recipe.cook_time.as_deref());
    yaml_field(&mut out, "total time", recipe.total_time.as_deref());
    yaml_field(&mut out, "difficulty", recipe.difficulty.as_deref());
    yaml_field(&mut out, "source", recipe.source.as_deref());
    yaml_field(&mut out, "source url", recipe.source_url.as_deref());

    let tags = tags_of(recipe.categories.as_deref().unwrap_or_default());
    if !tags.is_empty() {
        out.push_str("tags:\n");
        for tag in &tags {
            out.push_str("  - ");
            push_single_line_scalar(&mut out, tag);
            out.push('\n');
        }
    }

    let nutrition = recipe
        .nutritional_info
        .as_deref()
        .filter(|n| !n.trim().is_empty())
        .or(recipe.nutrition.as_deref());
    yaml_field(&mut out, "nutrition", nutrition);
    yaml_field(&mut out, "paprika created", recipe.created.as_deref());
    if recipe.on_favorites == Some(true) {
        out.push_str("paprika favorite: true\n");
    }
    out.push_str("---\n");
    out
}

/// Categories as tags, as the CLI's converter makes them: trimmed,
/// lowercased, blanks and repeats left out.
fn tags_of(categories: &[String]) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for category in categories {
        let tag = category.trim().to_lowercase();
        if !tag.is_empty() && !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    tags
}

/// Write `key: value` for a value that isn't blank. The value is trimmed and
/// written so that YAML reads it back exactly: plain when safe, a literal
/// block when it has several lines, and a double-quoted scalar otherwise.
fn yaml_field(out: &mut String, key: &str, value: Option<&str>) {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return;
    };
    out.push_str(key);
    out.push(':');
    if value.contains('\n') && literal_block_ok(value) {
        out.push_str(" |-\n");
        for line in value.split('\n') {
            if !line.is_empty() {
                out.push_str("  ");
                out.push_str(line);
            }
            out.push('\n');
        }
    } else {
        out.push(' ');
        push_single_line_scalar(out, value);
        out.push('\n');
    }
}

fn push_single_line_scalar(out: &mut String, value: &str) {
    if plain_ok(value) {
        out.push_str(value);
    } else {
        push_double_quoted(out, value);
    }
}

/// Words YAML (1.1 or 1.2) may read as something other than text.
const YAML_RESERVED: &[&str] = &["true", "false", "null", "yes", "no", "on", "off", "y", "n"];

/// A plain scalar that any YAML reader takes as exactly this text: it starts
/// with a letter, uses only letters, digits, single spaces, and common
/// punctuation, has no `: ` or ` #`, and isn't a reserved word.
fn plain_ok(value: &str) -> bool {
    let mut chars = value.chars().peekable();
    if !chars.peek().is_some_and(|c| c.is_alphabetic()) {
        return false;
    }
    if YAML_RESERVED.contains(&value.to_lowercase().as_str()) {
        return false;
    }
    let mut prev = ' ';
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        let ok = match c {
            c if c.is_alphanumeric() => true,
            ' ' => prev != ' ' && next.is_some_and(|n| n != ' '),
            ':' => next.is_some_and(|n| !n.is_whitespace()),
            '#' => prev != ' ',
            ',' | '.' | '\'' | '(' | ')' | '/' | '-' | '&' | '+' | '!' | '?' | ';' | '_' | '%'
            | '=' => true,
            _ => false,
        };
        if !ok {
            return false;
        }
        prev = c;
    }
    true
}

/// Whether a multi-line value can be a literal block: every character
/// printable without escapes (no tabs or other controls besides the line
/// breaks) and no line ending in a space.
fn literal_block_ok(value: &str) -> bool {
    value.chars().all(|c| c == '\n' || !needs_escape(c))
        && value.split('\n').all(|line| !line.ends_with(' '))
}

fn needs_escape(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{85}' | '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}'
        )
}

fn push_double_quoted(out: &mut String, value: &str) {
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if needs_escape(c) => out.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

// ── Ingredients ──────────────────────────────────────────────────

/// Append the ingredient blocks. Returns whether the last block is inside a
/// named section, so the directions can leave it.
fn ingredient_blocks(text: &str, blocks: &mut Vec<String>, warnings: &mut Vec<String>) -> bool {
    let mut current: Vec<String> = Vec::new();
    let mut in_named_section = false;
    let mut count = 0usize;

    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(name) = heading(line) {
            if !current.is_empty() {
                blocks.push(current.join("\n"));
                current.clear();
            }
            blocks.push(format!("== {name} =="));
            in_named_section = true;
            continue;
        }
        count += 1;
        let ingredient = read_ingredient(line);
        if !ingredient.readable {
            warnings.push(format!(
                "Ingredient line {count} couldn't be read as amount, unit, and name, so it's kept as written."
            ));
        }
        let (name, changed) = escape_ingredient_name(&ingredient.name);
        if changed {
            warnings.push(format!(
                "Ingredient line {count} had text Cooklang would read as markup; it was escaped so it reads as written."
            ));
        }
        current.push(match (ingredient.quantity, ingredient.unit) {
            (Some(q), Some(u)) => format!("@{name}{{{q}%{u}}}"),
            (Some(q), None) => format!("@{name}{{{q}}}"),
            _ => format!("@{name}{{}}"),
        });
    }
    if !current.is_empty() {
        blocks.push(current.join("\n"));
    }
    if count == 0 {
        warnings.push("The recipe has no ingredients.".into());
    }
    in_named_section
}

/// A heading line: text ending in `:`, short, and usable as a section name.
fn heading(line: &str) -> Option<&str> {
    let name = line.strip_suffix(':')?.trim_end();
    if name.is_empty() || line.chars().count() >= 80 {
        return None;
    }
    let unsafe_name = name.contains(['=', '\\', '@', '#', '~', '>'])
        || name.contains("--")
        || name.contains("[-");
    (!unsafe_name).then_some(name)
}

struct IngredientLine {
    name: String,
    quantity: Option<String>,
    unit: Option<String>,
    readable: bool,
}

/// Known cooking units, matched case-insensitively (the CLI's list).
const KNOWN_UNITS: &[&str] = &[
    "tsp",
    "teaspoon",
    "teaspoons",
    "tbsp",
    "tablespoon",
    "tablespoons",
    "cup",
    "cups",
    "oz",
    "ounce",
    "ounces",
    "lb",
    "lbs",
    "pound",
    "pounds",
    "g",
    "gram",
    "grams",
    "kg",
    "kilogram",
    "kilograms",
    "ml",
    "milliliter",
    "milliliters",
    "l",
    "liter",
    "liters",
    "clove",
    "cloves",
    "can",
    "cans",
    "bunch",
    "bunches",
    "pinch",
    "dash",
    "package",
    "packages",
    "pkg",
    "large",
    "medium",
    "small",
    "whole",
    "slice",
    "slices",
    "piece",
    "pieces",
    "head",
    "heads",
    "sprig",
    "sprigs",
    "stalk",
    "stalks",
    "stick",
    "sticks",
];

fn is_unit(word: &str) -> bool {
    let bare = word.strip_suffix('.').unwrap_or(word).to_lowercase();
    KNOWN_UNITS.contains(&bare.as_str())
}

const VULGAR_FRACTIONS: &str = "½⅓⅔¼¾⅕⅖⅗⅘⅙⅚⅛⅜⅝⅞";

/// Read a line as amount, unit, and name. A line that doesn't start with an
/// amount is all name; one that starts with an amount that can't be read is
/// kept whole as the name and marked unreadable.
fn read_ingredient(line: &str) -> IngredientLine {
    let whole = |readable| IngredientLine {
        name: line.to_string(),
        quantity: None,
        unit: None,
        readable,
    };
    let starts_with_amount = line
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit() || VULGAR_FRACTIONS.contains(c));
    if !starts_with_amount {
        return whole(true);
    }
    match split_amount(line) {
        Some((quantity, unit, name)) => IngredientLine {
            name: name.to_string(),
            quantity: Some(quantity.to_string()),
            unit: unit.map(str::to_string),
            readable: true,
        },
        None => whole(false),
    }
}

fn split_amount(line: &str) -> Option<(&str, Option<&str>, &str)> {
    let quantity_len = amount_len(line)?;
    let (quantity, rest) = line.split_at(quantity_len);
    let (unit, name) = if rest.starts_with(char::is_whitespace) {
        let rest = rest.trim_start();
        match rest.split_once(char::is_whitespace) {
            Some((word, after)) if is_unit(word) => (Some(word), after.trim_start()),
            None if is_unit(rest) => return None,
            _ => (None, rest),
        }
    } else {
        // A unit written against the amount, as in "200g flour".
        let (word, after) = rest.split_once(char::is_whitespace)?;
        if !is_unit(word) {
            return None;
        }
        (Some(word), after.trim_start())
    };
    let lower = name.to_lowercase();
    let looks_like_more_amount = name.is_empty()
        || name.starts_with(|c: char| {
            c.is_ascii_digit() || VULGAR_FRACTIONS.contains(c) || matches!(c, '-' | '–' | '—' | '/')
        })
        || lower.starts_with("to ")
        || lower.starts_with("or ");
    if looks_like_more_amount {
        return None;
    }
    Some((quantity, unit, name))
}

/// Length of a leading amount: a number, or a range of two (`2-3`).
fn amount_len(s: &str) -> Option<usize> {
    let first = number_len(s)?;
    let rest = &s[first..];
    for dash in ['-', '–'] {
        if let Some(after) = rest.strip_prefix(dash)
            && let Some(second) = number_len(after)
        {
            return Some(first + dash.len_utf8() + second);
        }
    }
    Some(first)
}

/// Length of a leading number: `2`, `1.5`, `1/2`, `1 1/2`, `½`, or `1½`.
/// Whole parts are at most nine digits and denominators aren't zero, so
/// Cooklang reads every amount written.
fn number_len(s: &str) -> Option<usize> {
    let digits = |from: usize| {
        s[from..]
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(s.len() - from)
    };
    let vulgar = |from: usize| {
        s[from..]
            .chars()
            .next()
            .filter(|c| VULGAR_FRACTIONS.contains(*c))
            .map(char::len_utf8)
    };
    let whole = digits(0);
    if whole == 0 {
        return vulgar(0);
    }
    if whole > 9 {
        return None;
    }
    let fraction_at = |from: usize| -> Option<usize> {
        let num = digits(from);
        if num == 0 || num > 9 || !s[from + num..].starts_with('/') {
            return None;
        }
        let den_from = from + num + 1;
        let den = digits(den_from);
        let den_text = &s[den_from..den_from + den];
        (den > 0 && den <= 9 && !den_text.trim_start_matches('0').is_empty())
            .then_some(num + 1 + den)
    };
    if let Some(frac) = fraction_at(0) {
        return Some(frac);
    }
    let rest = &s[whole..];
    if rest.starts_with('.') {
        let decimals = digits(whole + 1);
        return (decimals > 0).then_some(whole + 1 + decimals);
    }
    if rest.starts_with(' ')
        && let Some(frac) = fraction_at(whole + 1)
    {
        return Some(whole + 1 + frac);
    }
    Some(whole + vulgar(whole).unwrap_or(0))
}

/// Escape what Cooklang would read inside or around an ingredient name: `\`,
/// characters that end the name or start another component (`{ @ # ~`), an
/// alias bar `|`, comments (`--`, `[-`), and a leading modifier (`? + - &`).
fn escape_ingredient_name(name: &str) -> (String, bool) {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len());
    let mut changed = false;
    for (i, &c) in chars.iter().enumerate() {
        let next = chars.get(i + 1).copied();
        let escape = matches!(c, '\\' | '{' | '@' | '#' | '~' | '|')
            || (c == '-' && next == Some('-'))
            || (c == '[' && next == Some('-'))
            || (i == 0 && matches!(c, '?' | '+' | '-' | '&'));
        if escape {
            out.push('\\');
            changed = true;
        }
        out.push(c);
    }
    (out, changed)
}

// ── Directions ───────────────────────────────────────────────────

fn direction_blocks(
    text: &str,
    ingredients_in_named_section: bool,
    blocks: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    let mut step = 0usize;
    // Each non-blank line is one step: Paprika keeps one step per line, and a
    // Cooklang step is a paragraph.
    for (i, line) in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .enumerate()
    {
        if let Some(name) = heading(line) {
            blocks.push(format!("== {name} =="));
            continue;
        }
        if i == 0 && ingredients_in_named_section {
            // Leave the ingredients' last section, so the directions aren't
            // shown as part of it.
            blocks.push("==".to_string());
        }
        step += 1;
        let (escaped, changed) = escape_step(line);
        if changed {
            warnings.push(format!(
                "Step {step} had text Cooklang would read as markup; it was escaped so it reads as written."
            ));
        }
        blocks.push(escaped);
    }
    if step == 0 {
        warnings.push("The recipe has no directions.".into());
    }
}

/// Escape, in a step paragraph, the smallest set of characters Cooklang would
/// read as markup: `\`; `@`, `#`, `~` before a non-space character, or before
/// a space when a `{` follows later in the paragraph; `--` and `[-` comments;
/// `=` starting a line; `>` starting the paragraph; `>>` starting a line.
fn escape_step(paragraph: &str) -> (String, bool) {
    let chars: Vec<char> = paragraph.chars().collect();
    let last_brace = chars.iter().rposition(|&c| c == '{');
    let mut out = String::with_capacity(paragraph.len());
    let mut changed = false;
    let mut line_start = true;
    let mut first_line = true;
    for (i, &c) in chars.iter().enumerate() {
        if c == '\n' {
            out.push(c);
            line_start = true;
            first_line = false;
            continue;
        }
        let next = chars.get(i + 1).copied();
        let at_line_start =
            line_start && (c == '=' || (c == '>' && (first_line || next == Some('>'))));
        let escape = at_line_start
            || match c {
                '\\' => true,
                '-' | '[' => next == Some('-'),
                '@' | '#' | '~' => match next {
                    None => false,
                    Some(n) if n.is_whitespace() => last_brace.is_some_and(|b| b > i),
                    Some(_) => true,
                },
                _ => false,
            };
        if escape {
            out.push('\\');
            changed = true;
        }
        out.push(c);
        line_start = false;
    }
    (out, changed)
}

// ── Photos ───────────────────────────────────────────────────────

/// The photos kept, main first, and how many. In [`PhotoMode::Count`] nothing
/// is decoded: the base64 is checked and measured, and repeats are found by
/// comparing the text, which matches comparing bytes because only canonical
/// base64 is accepted.
fn select_photos(
    raw: &RawPhotos,
    limits: &Limits,
    mode: PhotoMode,
    warnings: &mut Vec<String>,
) -> (Vec<Vec<u8>>, u32) {
    let candidates = raw
        .main
        .iter()
        .map(|data| ("The main photo".to_string(), data))
        .chain(
            raw.gallery
                .iter()
                .enumerate()
                .map(|(i, data)| (format!("Gallery photo {}", i + 1), data)),
        );

    let mut kept_text: Vec<Vec<u8>> = Vec::new();
    let mut kept: Vec<Vec<u8>> = Vec::new();
    let mut over_count = 0usize;
    for (label, data) in candidates {
        let normalized: Vec<u8> = data.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        if normalized.is_empty() {
            continue;
        }
        let Some(size) = canonical_decoded_len(&normalized) else {
            warnings.push(format!("{label} couldn't be read, so it was left out."));
            continue;
        };
        if size > limits.max_photo_bytes {
            warnings.push(format!(
                "{label} is over {} MB, so it was left out.",
                limits.max_photo_bytes / (1024 * 1024)
            ));
            continue;
        }
        let unpadded = normalized
            .strip_suffix(b"==")
            .or_else(|| normalized.strip_suffix(b"="))
            .unwrap_or(&normalized)
            .to_vec();
        if kept_text.contains(&unpadded) {
            continue;
        }
        if kept_text.len() == limits.max_photos {
            over_count += 1;
            continue;
        }
        if mode == PhotoMode::Decode {
            match STANDARD_PAD_INDIFFERENT.decode(&normalized) {
                Ok(bytes) => kept.push(bytes),
                Err(_) => {
                    warnings.push(format!("{label} couldn't be read, so it was left out."));
                    continue;
                }
            }
        }
        kept_text.push(unpadded);
    }
    if over_count > 0 {
        warnings.push(format!(
            "The recipe has more than {} photos; {over_count} more were left out.",
            limits.max_photos
        ));
    }
    let count = u32::try_from(kept_text.len()).unwrap_or(u32::MAX);
    (kept, count)
}

fn base64_value(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// The decoded length of standard base64 (whitespace already removed), or
/// `None` if [`STANDARD_PAD_INDIFFERENT`] wouldn't decode it: padding is
/// optional but never more than canonical, and the unused bits of the last
/// character are zero.
fn canonical_decoded_len(data: &[u8]) -> Option<usize> {
    let pad = data.iter().rev().take_while(|&&b| b == b'=').count();
    let body = &data[..data.len() - pad];
    let values: Option<Vec<u8>> = body.iter().map(|&b| base64_value(b)).collect();
    let last = *values?.last()?;
    let (extra, canonical_pad, unused_mask) = match body.len() % 4 {
        0 => (0, 0, 0),
        2 => (1, 2, 0x0f),
        3 => (2, 1, 0x03),
        _ => return None,
    };
    if pad > canonical_pad || last & unused_mask != 0 {
        return None;
    }
    Some(body.len() / 4 * 3 + extra)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_check_agrees_with_the_decoder() {
        let cases: &[&[u8]] = &[
            b"QQ==", b"QQ=", b"QQ", b"QR==", b"QUI=", b"QUI", b"QUJ=", b"QUJD", b"QUJD=", b"Q",
            b"Q===", b"====", b"QU=I", b"QU*I", b"",
        ];
        for case in cases {
            let decoded = STANDARD_PAD_INDIFFERENT.decode(case).ok();
            let expected = decoded.as_ref().map(Vec::len).filter(|&n| n > 0);
            assert_eq!(
                canonical_decoded_len(case),
                expected,
                "{}",
                String::from_utf8_lossy(case)
            );
        }
    }

    #[test]
    fn amounts() {
        let cases = [
            ("2 cups flour", Some(("2", Some("cups"), "flour"))),
            ("1 1/2 cups flour", Some(("1 1/2", Some("cups"), "flour"))),
            ("1.5 kg beef", Some(("1.5", Some("kg"), "beef"))),
            ("½ cup sugar", Some(("½", Some("cup"), "sugar"))),
            ("1½ tbsp. oil", Some(("1½", Some("tbsp."), "oil"))),
            ("200g flour", Some(("200", Some("g"), "flour"))),
            ("2-3 cloves garlic", Some(("2-3", Some("cloves"), "garlic"))),
            ("3 eggs", Some(("3", None, "eggs"))),
            ("2 cups", None),
            ("2 - 3 eggs", None),
            ("2 to 3 eggs", None),
            ("1/0 cup milk", None),
            ("12345678901 g salt", None),
            ("200gr flour", None),
        ];
        for (line, expected) in cases {
            assert_eq!(split_amount(line), expected, "{line}");
        }
    }
}
