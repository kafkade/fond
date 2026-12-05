//! Lossless in-place editing of `.cook` documents.
//!
//! [`CookDocument`] models a `.cook` file as an editable *frontmatter* (an
//! ordered list of YAML-ish `key: value` lines) plus a *body* of ordered
//! [`Block`]s (steps, section headers, quotes, comments). It is the write-side
//! counterpart to [`crate::parser::parse_cook`].
//!
//! ## Round-trip guarantee
//!
//! Editing is *surgical* and *dirty-tracked*:
//!
//! - A document that is parsed and re-emitted without edits reproduces its
//!   input **byte-for-byte** (`emit() == original`).
//! - Metadata-only edits rewrite just the affected frontmatter line(s) and
//!   preserve the body **byte-for-byte** (unknown/extra keys, blank lines,
//!   quotes and comments included).
//! - Body edits are span-preserving: every block that is still present keeps
//!   its exact original bytes and the separator that followed it, and only
//!   inserted or changed blocks are written fresh (in the document's line
//!   ending). The body's leading and trailing bytes are kept.
//!
//! Ingredients, cookware and timers live *inline* in step text as Cooklang
//! markup (`@name{qty%unit}`, `#cookware{}`, `~timer{}`); there is no separate
//! ingredient list in a `.cook` file, so ingredient edits are made by editing
//! the step text and re-parsed for display via [`crate::parser::parse_cook`].

use crate::slug::slugify;

/// The kind of a body [`Block`], inferred from its leading markup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    /// A cooking step / instruction paragraph (may contain inline Cooklang).
    Step,
    /// A section header (`= Name` or `== Name ==`).
    Section,
    /// A block quote / tip (`> ...`).
    Note,
    /// A line comment paragraph (`-- ...`).
    Comment,
    /// A block comment (`[- ... -]`).
    BlockComment,
}

/// A single paragraph-level block of a recipe body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    /// The raw text of the block, verbatim (inline Cooklang markup preserved).
    pub text: String,
}

impl Block {
    /// Build a block, classifying its kind from the leading markup.
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let kind = classify(&text);
        Self { kind, text }
    }

    /// The section name, if this block is a section header.
    pub fn section_name(&self) -> Option<String> {
        if self.kind != BlockKind::Section {
            return None;
        }
        let name = self.text.trim().trim_matches('=').trim();
        if name.is_empty() {
            None
        } else {
            Some(name.to_string())
        }
    }
}

fn classify(text: &str) -> BlockKind {
    let t = text.trim_start();
    if t.starts_with('=') {
        BlockKind::Section
    } else if t.starts_with('>') {
        BlockKind::Note
    } else if t.starts_with("[-") {
        BlockKind::BlockComment
    } else if t.starts_with("--") {
        BlockKind::Comment
    } else {
        BlockKind::Step
    }
}

/// A body block paired with the section it belongs to (resolved by scanning
/// section headers in order).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionedBlock {
    pub kind: BlockKind,
    pub text: String,
    /// The section in effect at this block, if any.
    pub section: Option<String>,
}

/// An editable `.cook` document: frontmatter + ordered body blocks.
#[derive(Debug, Clone)]
pub struct CookDocument {
    /// Whether the source had a `--- ... ---` frontmatter fence.
    fm_present: bool,
    /// The inner frontmatter lines (without the fences), verbatim.
    fm_lines: Vec<String>,
    /// The original frontmatter incl. fences and trailing newline (or empty).
    prefix_original: String,
    /// Everything after the frontmatter prefix, verbatim.
    body_original: String,
    /// Whitespace prefix of `body_original` (blank line after the fence).
    body_leading: String,
    /// Parsed body blocks.
    blocks: Vec<Block>,
    /// The document's dominant line ending (`"\n"` or `"\r\n"`), preserved so
    /// edits don't silently rewrite a CRLF file with LF fences (and vice
    /// versa) — Windows checkouts and hand-authored files may use CRLF.
    newline: String,
    fm_dirty: bool,
    body_dirty: bool,
    /// Byte ranges of the original blocks in `body_original`, one per
    /// original block.
    spans: Vec<(usize, usize)>,
    /// The original blocks, for aligning edited ones to their bytes.
    original_blocks: Vec<Block>,
    /// For each current block, the original block it came from (set by an
    /// edit; `None` for a new block).
    origins: Vec<Option<usize>>,
    /// The original frontmatter's raw lines, each with its line ending, and
    /// its opening and closing fences as written.
    fm_raw_lines: Vec<String>,
    /// For each current frontmatter line, the original line it still is
    /// (unchanged), or `None` for a changed or new line.
    fm_origin: Vec<Option<usize>>,
    fm_open: String,
    fm_close: String,
}

impl CookDocument {
    /// Parse raw `.cook` text into an editable document.
    pub fn parse(raw: &str) -> Self {
        let newline = detect_newline(raw);
        if let Some((inner, prefix_len)) = parse_frontmatter(raw) {
            let prefix_original = raw[..prefix_len].to_string();
            let body_original = raw[prefix_len..].to_string();
            let (body_leading, blocks, spans) = scan_body(&body_original);
            let (fm_open, fm_raw_lines, fm_close) = raw_frontmatter(&prefix_original);
            Self {
                fm_present: true,
                fm_lines: inner,
                prefix_original,
                original_blocks: blocks.clone(),
                origins: (0..blocks.len()).map(Some).collect(),
                body_original,
                body_leading,
                blocks,
                newline,
                fm_dirty: false,
                body_dirty: false,
                spans,
                fm_origin: (0..fm_raw_lines.len()).map(Some).collect(),
                fm_raw_lines,
                fm_open,
                fm_close,
            }
        } else {
            let (body_leading, blocks, spans) = scan_body(raw);
            Self {
                fm_present: false,
                fm_lines: Vec::new(),
                prefix_original: String::new(),
                original_blocks: blocks.clone(),
                origins: (0..blocks.len()).map(Some).collect(),
                body_original: raw.to_string(),
                body_leading,
                blocks,
                newline,
                fm_dirty: false,
                body_dirty: false,
                spans,
                fm_raw_lines: Vec::new(),
                fm_origin: Vec::new(),
                fm_open: String::new(),
                fm_close: String::new(),
            }
        }
    }

    /// Build a brand-new document from structured fields.
    ///
    /// `steps` are raw Cooklang step texts (inline `@ingredient{}` markup and
    /// all).
    pub fn new_recipe(
        title: &str,
        servings: Option<&str>,
        tags: &[String],
        description: Option<&str>,
        source: Option<&str>,
        steps: &[String],
    ) -> Self {
        let mut fm_lines = vec![format!("title: {}", yaml_scalar(title))];
        if let Some(s) = servings.filter(|s| !s.trim().is_empty()) {
            fm_lines.push(format!("servings: {}", yaml_scalar(s)));
        }
        if let Some(s) = source.filter(|s| !s.trim().is_empty()) {
            fm_lines.push(format!("source: {}", yaml_scalar(s)));
        }
        if let Some(s) = description.filter(|s| !s.trim().is_empty()) {
            fm_lines.push(format!("description: {}", yaml_scalar(s)));
        }
        let clean_tags: Vec<String> = tags
            .iter()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .map(|t| t.to_string())
            .collect();
        if !clean_tags.is_empty() {
            fm_lines.push(format!("tags: {}", clean_tags.join(", ")));
        }

        let blocks: Vec<Block> = steps
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(Block::new)
            .collect();

        let fm_count = fm_lines.len();
        Self {
            fm_present: true,
            fm_lines,
            prefix_original: String::new(),
            body_original: String::new(),
            body_leading: "\n".to_string(),
            blocks,
            newline: "\n".to_string(),
            fm_dirty: true,
            body_dirty: true,
            spans: Vec::new(),
            original_blocks: Vec::new(),
            origins: Vec::new(),
            fm_raw_lines: Vec::new(),
            fm_origin: vec![None; fm_count],
            fm_open: String::new(),
            fm_close: String::new(),
        }
    }

    /// The body blocks, in order.
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// The body blocks with their resolved section context.
    pub fn sectioned_blocks(&self) -> Vec<SectionedBlock> {
        let mut current: Option<String> = None;
        let mut out = Vec::with_capacity(self.blocks.len());
        for b in &self.blocks {
            if b.kind == BlockKind::Section {
                current = b.section_name();
            }
            out.push(SectionedBlock {
                kind: b.kind,
                text: b.text.clone(),
                section: current.clone(),
            });
        }
        out
    }

    /// Replace the entire body with a new ordered list of blocks. Blocks are
    /// matched to the original ones by text (and an edited block by its
    /// position between matches), so unchanged blocks keep their bytes. Use
    /// [`set_edited_blocks`](Self::set_edited_blocks) when the caller knows
    /// each block's origin.
    pub fn set_blocks(&mut self, blocks: Vec<Block>) {
        self.origins = infer_origins(&self.original_blocks, &blocks);
        self.blocks = blocks;
        self.body_dirty = true;
    }

    /// Replace the body with blocks whose origins are known: `Some(i)` is the
    /// `i`th block of the parsed document (edited or not, possibly moved),
    /// `None` a new block. An origin that is out of range or used twice is
    /// treated as new.
    pub fn set_edited_blocks(&mut self, blocks: Vec<(Option<usize>, String)>) {
        let mut used = vec![false; self.original_blocks.len()];
        let mut origins = Vec::with_capacity(blocks.len());
        let mut out = Vec::with_capacity(blocks.len());
        for (origin, text) in blocks {
            let origin =
                origin.filter(|&i| i < used.len() && !std::mem::replace(&mut used[i], true));
            origins.push(origin);
            out.push(Block::new(text));
        }
        self.origins = origins;
        self.blocks = out;
        self.body_dirty = true;
    }

    // ── Frontmatter accessors ─────────────────────────────────────

    /// Read a scalar metadata value by any of `keys` (first match wins).
    pub fn get(&self, keys: &[&str]) -> Option<String> {
        for line in &self.fm_lines {
            if let Some((k, v)) = split_kv(line)
                && keys.iter().any(|key| k.eq_ignore_ascii_case(key))
            {
                let v = unquote(v.trim());
                if !v.is_empty() {
                    return Some(v);
                }
            }
        }
        None
    }

    /// Whether the scalar under any of `keys` can be edited as one line
    /// without losing anything: it is absent or written once as a plain
    /// `key: value` line (not a block scalar, a flow list or map, or a value
    /// continued on indented lines), and the recipe keeps no `>>` metadata
    /// in its body.
    pub fn scalar_editable(&self, keys: &[&str]) -> bool {
        if self.has_body_metadata() {
            return false;
        }
        let mut found = None;
        for (i, line) in self.fm_lines.iter().enumerate() {
            if let Some((k, _)) = split_kv(line)
                && keys.iter().any(|key| k.eq_ignore_ascii_case(key))
            {
                if found.is_some() {
                    return false;
                }
                found = Some(i);
            }
        }
        let Some(i) = found else {
            return true;
        };
        let value = split_kv(&self.fm_lines[i])
            .map(|(_, v)| v.trim())
            .unwrap_or("");
        if value.starts_with(['|', '>', '[', '{', '&', '*', '!']) {
            return false;
        }
        // A value continued (or a list) on the following indented lines.
        !self
            .fm_lines
            .get(i + 1)
            .is_some_and(|next| next.starts_with(char::is_whitespace) && !next.trim().is_empty())
    }

    /// Whether the tag list can be edited as a list: absent, `a, b` on one
    /// line, or a block of `- item` lines.
    pub fn tags_editable(&self) -> bool {
        if self.has_body_metadata() {
            return false;
        }
        match self.find_key("tags") {
            None => true,
            Some(i) => {
                let value = split_kv(&self.fm_lines[i])
                    .map(|(_, v)| v.trim())
                    .unwrap_or("");
                if value.starts_with(['[', '{', '|', '>', '&', '*', '!']) {
                    return false;
                }
                // A block list is editable only as plain `- item` lines; an
                // item continued on another indented line is left to Cooklang.
                !self.fm_lines[i + 1..]
                    .iter()
                    .take_while(|l| {
                        l.starts_with(char::is_whitespace) || l.trim_start().starts_with('-')
                    })
                    .any(|l| {
                        let t = l.trim_start();
                        !t.is_empty() && !t.starts_with('-')
                    })
            }
        }
    }

    /// Whether metadata is written as `>> key: value` lines in the body
    /// (edited only as Cooklang text).
    pub fn has_body_metadata(&self) -> bool {
        self.blocks
            .iter()
            .any(|b| b.text.lines().any(|l| l.trim_start().starts_with(">>")))
    }

    /// The recipe title, or `None` if unset.
    pub fn title(&self) -> Option<String> {
        self.get(&["title"])
    }

    /// The parsed tag list (supports inline `a, b` and YAML block form).
    pub fn tags(&self) -> Vec<String> {
        let Some(idx) = self.find_key("tags") else {
            return Vec::new();
        };
        let line = &self.fm_lines[idx];
        let inline = split_kv(line)
            .map(|(_, v)| v.trim().to_string())
            .unwrap_or_default();
        if !inline.is_empty() {
            return inline
                .split(',')
                .map(|t| t.trim())
                .filter(|t| !t.is_empty())
                .map(|t| t.to_string())
                .collect();
        }
        // YAML block form: subsequent `  - item` lines.
        let mut out = Vec::new();
        for l in &self.fm_lines[idx + 1..] {
            let trimmed = l.trim_start();
            if let Some(item) = trimmed.strip_prefix("- ") {
                out.push(unquote(item.trim()));
            } else if trimmed == "-" {
                continue;
            } else {
                break;
            }
        }
        out
    }

    /// Set (or clear, when `value` is `None`/empty) a scalar metadata field.
    ///
    /// `primary` is the key used when inserting a new line; `keys` are all the
    /// recognised aliases used when locating an existing line. No-ops when the
    /// value is unchanged, so unrelated formatting is never disturbed.
    pub fn set_scalar(&mut self, primary: &str, keys: &[&str], value: Option<&str>) {
        let value = value.map(str::trim).filter(|s| !s.is_empty());
        if value.map(str::to_string) == self.get(keys) {
            return;
        }
        self.fm_dirty = true;
        let existing = self.find_key_any(keys);
        match (existing, value) {
            (Some(idx), Some(v)) => {
                self.fm_lines[idx] = format!("{primary}: {}", yaml_scalar(v));
                self.fm_origin[idx] = None;
            }
            (Some(idx), None) => {
                self.fm_lines.remove(idx);
                self.fm_origin.remove(idx);
            }
            (None, Some(v)) => {
                self.insert_fm_line(format!("{primary}: {}", yaml_scalar(v)));
            }
            (None, None) => {}
        }
    }

    /// Replace the tag list, preserving inline vs. block style where possible.
    pub fn set_tags(&mut self, tags: &[String]) {
        let clean: Vec<String> = tags
            .iter()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .map(|t| t.to_string())
            .collect();
        if clean == self.tags() {
            return;
        }
        self.fm_dirty = true;

        // Remove any existing tags representation (line + block items).
        if let Some(idx) = self.find_key("tags") {
            let inline_empty = split_kv(&self.fm_lines[idx])
                .map(|(_, v)| v.trim().is_empty())
                .unwrap_or(true);
            let block_style = inline_empty;
            // Remove following block items first.
            let mut end = idx + 1;
            if block_style {
                while end < self.fm_lines.len() {
                    let t = self.fm_lines[end].trim_start();
                    if t.starts_with("- ") || t == "-" {
                        end += 1;
                    } else {
                        break;
                    }
                }
            }
            self.fm_lines.drain(idx..end);
            self.fm_origin.drain(idx..end);
            if clean.is_empty() {
                return;
            }
            if block_style {
                let mut insert = vec!["tags:".to_string()];
                for t in &clean {
                    insert.push(format!("  - {}", yaml_scalar(t)));
                }
                for (offset, line) in insert.into_iter().enumerate() {
                    self.fm_lines.insert(idx + offset, line);
                    self.fm_origin.insert(idx + offset, None);
                }
            } else {
                self.fm_lines
                    .insert(idx, format!("tags: {}", clean.join(", ")));
                self.fm_origin.insert(idx, None);
            }
            return;
        }

        if !clean.is_empty() {
            self.insert_fm_line(format!("tags: {}", clean.join(", ")));
        }
    }

    fn find_key(&self, key: &str) -> Option<usize> {
        self.find_key_any(&[key])
    }

    fn find_key_any(&self, keys: &[&str]) -> Option<usize> {
        self.fm_lines.iter().position(|line| {
            split_kv(line)
                .map(|(k, _)| keys.iter().any(|key| k.eq_ignore_ascii_case(key)))
                .unwrap_or(false)
        })
    }

    /// Insert a new frontmatter line after `title` (or at the end).
    fn insert_fm_line(&mut self, line: String) {
        match self.find_key("title") {
            Some(idx) => {
                self.fm_lines.insert(idx + 1, line);
                self.fm_origin.insert(idx + 1, None);
            }
            None => {
                self.fm_lines.push(line);
                self.fm_origin.push(None);
            }
        }
    }

    fn original(&self) -> String {
        format!("{}{}", self.prefix_original, self.body_original)
    }

    /// Emit the document back to `.cook` text.
    pub fn emit(&self) -> String {
        if !self.fm_dirty && !self.body_dirty {
            return self.original();
        }

        let mut out = String::new();
        let nl = self.newline.as_str();

        // A document may gain a frontmatter fence it didn't originally have
        // (e.g. the first metadata field set on a bare `.cook` file).
        let has_fm = self.fm_present || !self.fm_lines.is_empty();
        let created_fm = has_fm && !self.fm_present;

        if has_fm {
            if self.fm_dirty && !self.fm_open.is_empty() {
                out.push_str(&self.spliced_frontmatter());
            } else if self.fm_dirty || created_fm {
                out.push_str("---");
                out.push_str(nl);
                for line in &self.fm_lines {
                    out.push_str(line);
                    out.push_str(nl);
                }
                out.push_str("---");
                out.push_str(nl);
            } else {
                out.push_str(&self.prefix_original);
            }
        }

        if self.body_dirty
            && let Some(body) = self.spliced_body()
        {
            // A newly created frontmatter needs a blank line before the body.
            if created_fm && !body.starts_with(['\n', '\r']) && !body.is_empty() {
                out.push_str(nl);
            }
            out.push_str(&body);
            return out;
        }
        if !self.body_dirty {
            // Only the frontmatter changed: the body is written as it was. A
            // newly created frontmatter gets a blank line before it.
            if created_fm
                && !self.body_original.starts_with(['\n', '\r'])
                && !self.body_original.is_empty()
            {
                out.push_str(nl);
            }
            out.push_str(&self.body_original);
            return out;
        }

        if self.body_dirty {
            let mut leading = if self.fm_present {
                // Ensure at least one blank line separates fence from body.
                if self.body_leading.is_empty() {
                    nl.to_string()
                } else {
                    self.body_leading.clone()
                }
            } else {
                self.body_leading.clone()
            };
            // When the frontmatter was rebuilt it already ends in a newline;
            // the body_leading supplies the blank separator line.
            if self.blocks.is_empty() {
                leading.push_str(nl);
                out.push_str(&leading);
                return normalize_trailing(out, nl);
            }
            out.push_str(&leading);
            let separator = format!("{nl}{nl}");
            let joined = self
                .blocks
                .iter()
                .map(|b| b.text.trim_end().replace("\r\n", "\n").replace('\n', nl))
                .collect::<Vec<_>>()
                .join(&separator);
            out.push_str(&joined);
            out.push_str(nl);
        } else {
            // A newly-created frontmatter needs a blank line before a body
            // that never had one.
            if created_fm
                && !self.body_original.starts_with(['\n', '\r'])
                && !self.body_original.is_empty()
            {
                out.push_str(nl);
            }
            out.push_str(&self.body_original);
        }

        normalize_trailing(out, nl)
    }

    /// The edited body: each block from an original keeps that block's bytes
    /// (when its text is unchanged) and the separator that followed it; new
    /// or edited text is written in the document's line ending, and a new
    /// block is followed by one blank line. The leading bytes and the end of
    /// the file stay as they were. `None` when the original body had no
    /// blocks or the edit removed them all.
    fn spliced_body(&self) -> Option<String> {
        let spans = &self.spans;
        if spans.is_empty() {
            return None;
        }
        let body = self.body_original.as_str();
        let nl = self.newline.as_str();
        let last = spans.len() - 1;
        if self.blocks.is_empty() {
            // Every block removed: the bytes before the first and after the
            // last stay.
            return Some(format!("{}{}", &body[..spans[0].0], &body[spans[last].1..]));
        }
        let mut out = String::with_capacity(body.len() + 64);
        out.push_str(&body[..spans[0].0]);
        for (k, block) in self.blocks.iter().enumerate() {
            let origin = self.origins.get(k).copied().flatten();
            match origin {
                Some(i) if self.original_blocks[i].text == block.text => {
                    out.push_str(&body[spans[i].0..spans[i].1]);
                }
                _ => out.push_str(&fresh(&block.text, nl)),
            }
            if k + 1 == self.blocks.len() {
                break;
            }
            match origin {
                Some(i) if i < last => out.push_str(&body[spans[i].1..spans[i + 1].0]),
                _ => {
                    out.push_str(nl);
                    out.push_str(nl);
                }
            }
        }
        out.push_str(&body[spans[last].1..]);
        Some(out)
    }

    /// The frontmatter as it will be written: unchanged lines and the fences
    /// keep their original bytes; changed and new lines use the document's
    /// line ending.
    fn spliced_frontmatter(&self) -> String {
        let nl = self.newline.as_str();
        let mut out = String::new();
        out.push_str(&self.fm_open);
        for (k, line) in self.fm_lines.iter().enumerate() {
            match self.fm_origin.get(k).copied().flatten() {
                Some(i) => out.push_str(&self.fm_raw_lines[i]),
                None => {
                    out.push_str(line);
                    out.push_str(nl);
                }
            }
        }
        out.push_str(&self.fm_close);
        out
    }

    /// Emit and compute the resulting slug from the title.
    pub fn slug(&self) -> String {
        self.title().map(|t| slugify(&t)).unwrap_or_default()
    }
}

fn normalize_trailing(mut s: String, nl: &str) -> String {
    // Collapse accidental trailing blank lines, keeping exactly one newline.
    let double = format!("{nl}{nl}");
    while s.ends_with(&double) {
        for _ in 0..nl.len() {
            s.pop();
        }
    }
    if !s.ends_with('\n') {
        s.push_str(nl);
    }
    s
}

/// Detect a raw document's dominant line ending. Returns `"\r\n"` if the first
/// line break is a CRLF, otherwise `"\n"`.
fn detect_newline(raw: &str) -> String {
    match raw.find('\n') {
        Some(i) if i > 0 && raw.as_bytes()[i - 1] == b'\r' => "\r\n".to_string(),
        _ => "\n".to_string(),
    }
}

/// Detect a leading `--- ... ---` frontmatter fence.
///
/// Returns the inner lines (verbatim, without fences) and the byte length of
/// the whole frontmatter prefix (including the closing fence and its newline).
fn parse_frontmatter(raw: &str) -> Option<(Vec<String>, usize)> {
    let mut lines = raw.split_inclusive('\n');
    let first = lines.next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let mut inner = Vec::new();
    let mut consumed = first.len();
    let mut closed = false;
    for line in lines {
        consumed += line.len();
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        inner.push(
            line.trim_end_matches('\n')
                .trim_end_matches('\r')
                .to_string(),
        );
    }
    if closed {
        Some((inner, consumed))
    } else {
        None
    }
}

/// Split a body string into its leading whitespace and paragraph blocks.
/// Split a body into its leading whitespace, its paragraph blocks, and each
/// block's byte range. A block is a run of non-blank lines, from the first
/// line's start (indentation included) to the end of the last line's text
/// (before its line ending). A block comment (`[- … -]`) runs through blank
/// lines until it closes. Block text joins the lines with `\n` and drops the
/// trailing whitespace of the last line.
fn scan_body(body: &str) -> (String, Vec<Block>, Vec<(usize, usize)>) {
    struct Open {
        start: usize,
        end: usize,
        lines: Vec<String>,
        comment: bool,
    }
    fn close(open: Open, blocks: &mut Vec<Block>, spans: &mut Vec<(usize, usize)>) {
        let mut lines = open.lines;
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        let text = lines.join("\n").trim_end().to_string();
        blocks.push(Block::new(text));
        spans.push((open.start, open.end));
    }

    let mut blocks = Vec::new();
    let mut spans = Vec::new();
    let mut open: Option<Open> = None;
    let mut offset = 0;
    for piece in body.split_inclusive('\n') {
        let line = piece.strip_suffix('\n').unwrap_or(piece);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let end = offset + line.len();
        let blank = line.trim().is_empty();
        match open.as_mut() {
            // Inside an unclosed `[- … -]`, blank lines don't end the block.
            Some(o) if o.comment => {
                o.lines.push(line.to_string());
                if !blank {
                    o.end = end;
                }
                o.comment = comment_open_after(true, line);
            }
            Some(_) if blank => {
                if let Some(done) = open.take() {
                    close(done, &mut blocks, &mut spans);
                }
            }
            Some(o) => {
                o.lines.push(line.to_string());
                o.end = end;
                o.comment = comment_open_after(false, line);
            }
            None if blank => {}
            None => {
                open = Some(Open {
                    start: offset,
                    end,
                    lines: vec![line.to_string()],
                    comment: comment_open_after(false, line),
                });
            }
        }
        offset += piece.len();
    }
    if let Some(done) = open {
        close(done, &mut blocks, &mut spans);
    }
    let leading = spans
        .first()
        .map_or_else(|| body.to_string(), |s| body[..s.0].to_string());
    (leading, blocks, spans)
}

/// Whether a `[- … -]` block comment is still open after `line`, given
/// whether one was open before it.
fn comment_open_after(mut open: bool, line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let next = bytes.get(i + 1).copied();
        match (open, bytes[i], next) {
            // An escaped character is text.
            (false, b'\\', _) => i += 2,
            // A line comment runs to the end of the line.
            (false, b'-', Some(b'-')) => break,
            (false, b'[', Some(b'-')) => {
                open = true;
                i += 2;
            }
            (true, b'-', Some(b']')) => {
                open = false;
                i += 2;
            }
            _ => i += 1,
        }
    }
    open
}

/// `text` written as new bytes: trailing whitespace dropped, line endings in
/// the document's style.
fn fresh(text: &str, nl: &str) -> String {
    text.trim_end().replace("\r\n", "\n").replace('\n', nl)
}

/// For each edited item, the original item it keeps (longest common
/// subsequence on equality), or `None`.
fn lcs_match<T: PartialEq>(original: &[T], edited: &[T]) -> Vec<Option<usize>> {
    let (n, m) = (original.len(), edited.len());
    // Bounded work: past this, nothing is matched and blocks are rewritten.
    if n.saturating_mul(m) > 4_000_000 {
        return vec![None; m];
    }
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if original[i] == edited[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut matched = vec![None; m];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if original[i] == edited[j] {
            matched[j] = Some(i);
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    matched
}

/// Origins for a whole new block list: blocks matched by text, then, in
/// each gap between matches with as many new as original blocks, the new
/// ones paired in order with the originals they replace (edits).
fn infer_origins(original: &[Block], edited: &[Block]) -> Vec<Option<usize>> {
    let a: Vec<&str> = original.iter().map(|b| b.text.as_str()).collect();
    let b: Vec<&str> = edited.iter().map(|b| b.text.as_str()).collect();
    let mut origins = lcs_match(&a, &b);
    let mut prev_orig: isize = -1;
    let mut gap_start = 0;
    for j in 0..=origins.len() {
        let next_orig = if j < origins.len() {
            match origins[j] {
                Some(i) => i as isize,
                None => continue,
            }
        } else {
            original.len() as isize
        };
        let new_gap = j - gap_start;
        let old_gap = (next_orig - prev_orig - 1) as usize;
        if new_gap > 0 && new_gap == old_gap {
            for (k, slot) in origins[gap_start..j].iter_mut().enumerate() {
                *slot = Some((prev_orig + 1) as usize + k);
            }
        }
        prev_orig = next_orig;
        gap_start = j + 1;
    }
    origins
}

/// Split a frontmatter prefix into its opening fence, its inner lines (each
/// with its line ending), and its closing fence, all as written.
fn raw_frontmatter(prefix: &str) -> (String, Vec<String>, String) {
    let mut pieces: Vec<&str> = prefix.split_inclusive('\n').collect();
    let open = if pieces.is_empty() {
        String::new()
    } else {
        pieces.remove(0).to_string()
    };
    let close = pieces.pop().unwrap_or_default().to_string();
    (
        open,
        pieces.into_iter().map(str::to_string).collect(),
        close,
    )
}

/// Split a `key: value` line. Returns `None` for list items / blank / non-kv.
fn split_kv(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('-') || trimmed.starts_with('#') {
        return None;
    }
    // Keys are unindented; indented lines belong to a block value.
    if line.starts_with(char::is_whitespace) {
        return None;
    }
    let idx = line.find(':')?;
    let key = line[..idx].trim();
    if key.is_empty() {
        return None;
    }
    Some((key, &line[idx + 1..]))
}

/// Strip surrounding matching quotes from a scalar value.
fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2
        && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\'')))
    {
        v[1..v.len() - 1].to_string()
    } else {
        v.to_string()
    }
}

/// Quote a scalar value for YAML frontmatter when it would otherwise be
/// ambiguous (contains `:`/`#`, leading/trailing space, or starts with a
/// YAML indicator).
fn yaml_scalar(value: &str) -> String {
    let needs_quote = value.is_empty()
        || value != value.trim()
        || value.contains(": ")
        || value.ends_with(':')
        || value.contains(" #")
        || value.starts_with([
            '#', '"', '\'', '[', ']', '{', '}', '&', '*', '!', '|', '>', '%', '@', '`',
        ])
        || value.starts_with('-') && value.len() > 1 && value.as_bytes()[1] == b' ';
    if needs_quote {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        value.to_string()
    }
}
