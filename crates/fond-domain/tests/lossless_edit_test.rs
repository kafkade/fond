//! Lossless editing over a corpus of awkward `.cook` files (R-04, N-04):
//! untouched documents re-emit byte for byte, and an edit changes only the
//! bytes it is about.

use std::path::PathBuf;

use fond_domain::{Block, CookDocument};

fn corpus() -> Vec<(String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lossless");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "cook"))
        .collect();
    files.sort();
    assert!(files.len() >= 6, "the lossless corpus is missing");
    files
        .into_iter()
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read_to_string(&p).unwrap())
        })
        .collect()
}

fn fixture(name: &str) -> String {
    corpus().into_iter().find(|(n, _)| n == name).unwrap().1
}

fn blocks(doc: &CookDocument) -> Vec<Block> {
    doc.blocks().to_vec()
}

#[test]
fn every_file_round_trips_untouched_and_with_its_own_blocks() {
    for (name, raw) in corpus() {
        let doc = CookDocument::parse(&raw);
        assert_eq!(doc.emit(), raw, "{name}: parse → emit");
        // Setting the same blocks back is not an edit.
        let mut same = CookDocument::parse(&raw);
        same.set_blocks(blocks(&doc));
        assert_eq!(same.emit(), raw, "{name}: same blocks");
    }
}

#[test]
fn editing_one_step_changes_only_that_step() {
    for (name, raw) in corpus() {
        let doc = CookDocument::parse(&raw);
        let mut edited = blocks(&doc);
        let Some(k) = edited.iter().position(|b| b.text.contains("@")) else {
            continue;
        };
        let old = edited[k].text.clone();
        edited[k] = Block::new(format!("{old} Stir well."));
        let mut doc = CookDocument::parse(&raw);
        doc.set_blocks(edited);
        let out = doc.emit();
        // Everything outside the step is byte-identical: the step's own bytes
        // (through the end of its last line) are replaced by the new text.
        let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        let first = old.lines().next().unwrap();
        let last = old.lines().last().unwrap();
        let start = raw.find(first).unwrap();
        let tail = start + raw[start..].find(last).unwrap();
        let end = tail + raw[tail..].find(['\r', '\n']).unwrap_or(raw.len() - tail);
        let fresh = format!("{old} Stir well.").replace('\n', nl);
        let expected = format!("{}{}{}", &raw[..start], fresh, &raw[end..]);
        assert_eq!(out, expected, "{name}");
    }
}

#[test]
fn deleting_and_inserting_blocks_keep_every_other_byte() {
    let raw = fixture("irregular-spacing.cook");
    let doc = CookDocument::parse(&raw);
    let original = blocks(&doc);
    assert_eq!(original.len(), 3);

    // Delete the middle step: its bytes and the separator after it go.
    let mut doc = CookDocument::parse(&raw);
    doc.set_blocks(vec![original[0].clone(), original[2].clone()]);
    assert_eq!(
        doc.emit(),
        "---\ntitle: Rice\n---\n\n\nRinse @rice{2%cups}.   \n\n\n\nSimmer for ~{18%minutes}.\n\n\n"
    );

    // Insert a step after the first: the first keeps its own gap, and the
    // new step is followed by one blank line.
    let mut doc = CookDocument::parse(&raw);
    let mut more = original.clone();
    more.insert(1, Block::new("Soak for ~{30%minutes}."));
    doc.set_blocks(more);
    assert_eq!(
        doc.emit(),
        "---\ntitle: Rice\n---\n\n\nRinse @rice{2%cups}.   \n\n\n\nSoak for ~{30%minutes}.\n\nAdd @water{3%cups}.\n  \t\nSimmer for ~{18%minutes}.\n\n\n"
    );
}

#[test]
fn crlf_edits_write_crlf_and_keep_the_rest() {
    let raw = fixture("crlf.cook");
    let mut doc = CookDocument::parse(&raw);
    let mut b = blocks(&doc);
    b[1] = Block::new("Spread @butter{2%tbsp}.\nAdd jam.");
    doc.set_blocks(b);
    assert_eq!(
        doc.emit(),
        "---\r\ntitle: Toast\r\ntags: [quick, breakfast]\r\n---\r\n\r\nToast @bread{2%slices}.\r\nTurn once.\r\n\r\nSpread @butter{2%tbsp}.\r\nAdd jam.\r\n"
    );
}

#[test]
fn a_file_without_a_final_newline_keeps_that() {
    let raw = fixture("no-trailing-newline.cook");
    let mut doc = CookDocument::parse(&raw);
    let mut b = blocks(&doc);
    b[0] = Block::new("Boil @water{2%l}.");
    doc.set_blocks(b);
    assert_eq!(doc.emit(), "Boil @water{2%l}.\n\nAdd @salt{1%tsp}.");
}

#[test]
fn comments_spanning_blank_lines_survive_a_step_edit() {
    let raw = fixture("comments-and-unknown-metadata.cook");
    let mut doc = CookDocument::parse(&raw);
    let b: Vec<Block> = blocks(&doc)
        .into_iter()
        .map(|b| {
            if b.text.starts_with("Trim") {
                Block::new("Trim @leeks{8} and halve them.")
            } else {
                b
            }
        })
        .collect();
    doc.set_blocks(b);
    assert_eq!(doc.emit(), raw.replace("@leeks{6}", "@leeks{8}"));
}

#[test]
fn a_metadata_edit_leaves_the_body_and_other_lines_alone() {
    for (name, raw) in corpus() {
        let mut doc = CookDocument::parse(&raw);
        if doc.get(&["servings"]).is_none() || raw.starts_with(">>") {
            continue;
        }
        doc.set_scalar("servings", &["servings"], Some("6"));
        let out = doc.emit();
        let old_line = raw.lines().find(|l| l.starts_with("servings:")).unwrap();
        assert_eq!(out, raw.replacen(old_line, "servings: 6", 1), "{name}");
    }
}

#[test]
fn explicit_origins_keep_duplicate_steps_and_moves_exact() {
    let raw = "Stir.\n\n\nStir.\n\nRest ~{5%minutes}.\n";
    let mut doc = CookDocument::parse(raw);
    // Edit the second "Stir." only; the first keeps its bytes and gap.
    doc.set_edited_blocks(vec![
        (Some(0), "Stir.".into()),
        (Some(1), "Stir again.".into()),
        (Some(2), "Rest ~{5%minutes}.".into()),
    ]);
    assert_eq!(doc.emit(), "Stir.\n\n\nStir again.\n\nRest ~{5%minutes}.\n");

    // Move the last block to the front: it gets one blank line after it,
    // and the end of the file stays at the end.
    let mut doc = CookDocument::parse(raw);
    doc.set_edited_blocks(vec![
        (Some(2), "Rest ~{5%minutes}.".into()),
        (Some(0), "Stir.".into()),
        (Some(1), "Stir.".into()),
    ]);
    assert_eq!(doc.emit(), "Rest ~{5%minutes}.\n\nStir.\n\n\nStir.\n");
}

#[test]
fn appending_after_a_last_block_without_a_newline() {
    let raw = fixture("no-trailing-newline.cook");
    let mut doc = CookDocument::parse(&raw);
    doc.set_edited_blocks(vec![
        (Some(0), "Boil @water{1%l}.".into()),
        (Some(1), "Add @salt{1%tsp}.".into()),
        (None, "Serve.".into()),
    ]);
    assert_eq!(
        doc.emit(),
        "Boil @water{1%l}.\n\nAdd @salt{1%tsp}.\n\nServe."
    );
}

#[test]
fn a_block_comment_with_blank_lines_is_one_block() {
    let raw = fixture("comments-and-unknown-metadata.cook");
    let doc = CookDocument::parse(&raw);
    let comment = doc
        .blocks()
        .iter()
        .find(|b| b.text.starts_with("[-"))
        .unwrap();
    assert_eq!(comment.text, "[- Old method: boil first.\n\nDon't. -]");
}

#[test]
fn a_frontmatter_edit_keeps_fences_line_endings_and_other_lines() {
    let raw = "---  \r\ntitle: Toast\r\nx-kitchen: copper   \r\nservings: 2\r\n---\r\nToast.";
    let mut doc = CookDocument::parse(raw);
    doc.set_scalar("servings", &["servings"], Some("4"));
    assert_eq!(
        doc.emit(),
        "---  \r\ntitle: Toast\r\nx-kitchen: copper   \r\nservings: 4\r\n---\r\nToast."
    );
}

#[test]
fn an_inline_comment_that_spans_blank_lines_stays_inside_its_step() {
    let raw = "Stir @sauce{} [- old note\n\nstill a note -] gently.\n\nServe.\n";
    let doc = CookDocument::parse(raw);
    assert_eq!(doc.blocks().len(), 2);
    assert!(doc.blocks()[0].text.ends_with("gently."));
}

#[test]
fn adding_metadata_to_a_fenceless_recipe_keeps_the_body_bytes() {
    let raw = "Boil @water{1%l}.\n\n\n\n";
    let mut doc = CookDocument::parse(raw);
    doc.set_scalar("servings", &["servings"], Some("2"));
    assert_eq!(doc.emit(), format!("---\nservings: 2\n---\n\n{raw}"));
}

#[test]
fn deleting_every_block_keeps_the_end_of_the_file() {
    let raw = "---\ntitle: T\n---\n\nOnly step.\n\n\n";
    let mut doc = CookDocument::parse(raw);
    doc.set_edited_blocks(vec![]);
    // The leading blank line and the three trailing newlines stay.
    assert_eq!(doc.emit(), "---\ntitle: T\n---\n\n\n\n\n");
}

#[test]
fn a_first_step_after_an_unterminated_fence_starts_on_its_own_line() {
    let raw = "---\ntitle: T\n---";
    let mut doc = CookDocument::parse(raw);
    doc.set_edited_blocks(vec![(None, "Boil @water{1%l}.".into())]);
    let out = doc.emit();
    assert!(out.starts_with("---\ntitle: T\n---\n"), "{out:?}");
    assert!(out.contains("\nBoil @water{1%l}."), "{out:?}");
    assert_eq!(CookDocument::parse(&out).blocks().len(), 1);
}

#[test]
fn a_block_comment_opener_inside_a_line_comment_or_escaped_is_text() {
    let raw = "Stir. -- not a [- comment\n\nServe.\n";
    assert_eq!(CookDocument::parse(raw).blocks().len(), 2);
    let raw = "Use \\[- literally.\n\nServe.\n";
    assert_eq!(CookDocument::parse(raw).blocks().len(), 2);
}

#[test]
fn a_metadata_edit_in_a_long_frontmatter_touches_one_line() {
    let mut raw = String::from("---\ntitle: T\n");
    for i in 0..5000 {
        raw.push_str(&format!("x{i}: v\n"));
    }
    raw.push_str("servings: 2\n---\nStep.\n");
    let mut doc = CookDocument::parse(&raw);
    doc.set_scalar("servings", &["servings"], Some("3"));
    assert_eq!(doc.emit(), raw.replace("servings: 2", "servings: 3"));
}

#[test]
fn a_tag_list_with_a_continued_item_is_not_form_editable() {
    let doc = CookDocument::parse("---\ntags:\n  - quick\n    and easy\n  - soup\n---\nStir.\n");
    assert!(!doc.tags_editable());
    let doc = CookDocument::parse("---\ntags:\n  - quick\n  - soup\n---\nStir.\n");
    assert!(doc.tags_editable());
}
