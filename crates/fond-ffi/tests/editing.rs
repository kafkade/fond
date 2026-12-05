//! The editor's Cooklang functions (#181): reading fields and applying them
//! back changes only what was edited.

use fond_ffi::{
    CookBlockKindDto, CookEditBlockDto, CookFieldDto, apply_cook_edits, cook_edit_fields,
    cook_text_problems, new_cook_text, preview_step_ingredients,
};

const TEXT: &str = "---\r\ntitle: Toast\r\nx-oven: 200C   \r\nservings: 2\r\n---\r\n\r\n\
Toast @bread{2%slices}.\r\n\r\n\r\n-- keep this\r\n\r\nSpread @butter{1%tbsp}.\r\n";

#[test]
fn applying_unchanged_fields_returns_the_exact_text() {
    let fields = cook_edit_fields(TEXT.into()).unwrap();
    assert_eq!(fields.title.value.as_deref(), Some("Toast"));
    assert!(fields.title.editable);
    assert_eq!(fields.blocks.len(), 3);
    assert_eq!(fields.blocks[1].kind, CookBlockKindDto::Comment);
    assert_eq!(apply_cook_edits(TEXT.into(), fields).unwrap(), TEXT);
}

#[test]
fn an_edit_rewrites_only_its_own_bytes() {
    let mut fields = cook_edit_fields(TEXT.into()).unwrap();
    fields.servings.value = Some("4".into());
    fields.blocks[2].text = "Spread @butter{2%tbsp}.".into();
    // Move the comment to the end and add a step before it.
    let comment = fields.blocks.remove(1);
    fields.blocks.push(CookEditBlockDto {
        origin: None,
        kind: CookBlockKindDto::Step,
        text: "Serve.".into(),
        editable: true,
    });
    fields.blocks.push(comment);
    let out = apply_cook_edits(TEXT.into(), fields).unwrap();
    assert_eq!(
        out,
        "---\r\ntitle: Toast\r\nx-oven: 200C   \r\nservings: 4\r\n---\r\n\r\n\
Toast @bread{2%slices}.\r\n\r\n\r\nSpread @butter{2%tbsp}.\r\n\r\nServe.\r\n\r\n-- keep this\r\n"
    );
}

#[test]
fn structured_values_are_left_to_cooklang() {
    let text =
        "---\ntitle: Soup\ndescription: |\n  Line one.\n  Line two.\ntags: [a, b]\n---\nSimmer.\n";
    let mut fields = cook_edit_fields(text.into()).unwrap();
    assert!(!fields.description.editable);
    assert!(!fields.tags_editable);
    fields.description.value = Some("flattened".into());
    fields.tags = vec!["c".into()];
    assert_eq!(
        apply_cook_edits(text.into(), fields).unwrap(),
        text,
        "ignored"
    );

    let mut fields = cook_edit_fields("Simmer.\n".into()).unwrap();
    fields.source.value = Some("two\nlines".into());
    assert!(apply_cook_edits("Simmer.\n".into(), fields).is_err());

    let body_meta = ">> title: Soup\n\nSimmer.\n";
    let fields = cook_edit_fields(body_meta.into()).unwrap();
    assert!(!fields.title.editable);
    assert!(!fields.blocks[0].editable);
    assert!(fields.blocks[1].editable);
    // Editing or dropping the `>>` block through the form is refused.
    let mut dropped = fields.clone();
    dropped.blocks.remove(0);
    assert!(apply_cook_edits(body_meta.into(), dropped).is_err());
    let mut kept = fields;
    kept.blocks[1].text = "Simmer gently.".into();
    assert_eq!(
        apply_cook_edits(body_meta.into(), kept).unwrap(),
        ">> title: Soup\n\nSimmer gently.\n"
    );

    // Tags that would change meaning in YAML are refused.
    let mut tagged = cook_edit_fields("Simmer.\n".into()).unwrap();
    tagged.tags = vec!["a #b".into()];
    assert!(apply_cook_edits("Simmer.\n".into(), tagged.clone()).is_err());
    tagged.tags = vec!["[x".into()];
    assert!(apply_cook_edits("Simmer.\n".into(), tagged).is_err());
}

#[test]
fn new_text_previews_and_problems() {
    let field = |v: Option<&str>| CookFieldDto {
        value: v.map(str::to_string),
        editable: true,
    };
    let fields = fond_ffi::CookEditFieldsDto {
        title: field(Some("Rice")),
        servings: field(Some("2")),
        description: field(None),
        source: field(None),
        source_url: field(Some("https://example.com/rice")),
        prep_time: field(None),
        cook_time: field(Some("20 min")),
        total_time: field(None),
        tags: vec!["grain".into()],
        tags_editable: true,
        blocks: vec![CookEditBlockDto {
            origin: None,
            kind: CookBlockKindDto::Step,
            text: "Simmer @rice{1%cup} in @water{2%cups}.".into(),
            editable: true,
        }],
    };
    let text = new_cook_text(fields).unwrap();
    let back = cook_edit_fields(text.clone()).unwrap();
    assert_eq!(back.title.value.as_deref(), Some("Rice"));
    assert_eq!(
        back.source_url.value.as_deref(),
        Some("https://example.com/rice")
    );
    assert_eq!(back.cook_time.value.as_deref(), Some("20 min"));
    assert_eq!(back.tags, ["grain"]);
    assert!(cook_text_problems(text).is_empty());

    let names: Vec<String> = preview_step_ingredients(vec!["Add @salt{1%tsp}.".into()])
        .unwrap()
        .into_iter()
        .map(|i| i.name)
        .collect();
    assert_eq!(names, ["salt"]);
}

#[test]
fn changed_lines_mark_only_the_differences() {
    let out = fond_ffi::changed_lines("a\nb\nc\n".into(), "a\nB\nc\nd\n".into());
    assert_eq!(out.a, [false, true, false, false]);
    assert_eq!(out.b, [false, true, false, true, false]);
}
