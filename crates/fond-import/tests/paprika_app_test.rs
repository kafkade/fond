//! Tests for the app's Paprika reader and converter (spec 007, T005 and T007).
//!
//! Every export is generated here from synthetic recipes (JSON → gzip → ZIP)
//! and tiny generated image bytes; there are no binary fixtures.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flate2::Compression;
use flate2::write::GzEncoder;
use fond_domain::CookDocument;
use fond_import::paprika::{
    Converted, ExportFile, Limits, PaprikaError, PaprikaRecipe, Problem, RawPhotos, Read, Scan,
    convert, convert_with_limits,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;

// ─────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn gz(recipe: &Value) -> Vec<u8> {
    gzip(recipe.to_string().as_bytes())
}

enum Item {
    File(&'static str, Vec<u8>),
    Dir(&'static str),
}

fn zip_bytes(items: Vec<Item>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let deflated =
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for item in items {
        match item {
            Item::File(name, bytes) => {
                zip.start_file(name, deflated).unwrap();
                zip.write_all(&bytes).unwrap();
            }
            Item::Dir(name) => zip.add_directory(name, deflated).unwrap(),
        }
    }
    zip.finish().unwrap().into_inner()
}

fn recipe_entries(recipes: &[(&'static str, Value)]) -> Vec<u8> {
    zip_bytes(
        recipes
            .iter()
            .map(|(name, json)| Item::File(name, gz(json)))
            .collect(),
    )
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn open(path: &Path) -> ExportFile {
    ExportFile::open(path, Limits::default()).unwrap()
}

fn scan(file: &mut ExportFile) -> Scan {
    file.scan(&AtomicBool::new(false)).unwrap()
}

/// Tiny stand-in image bytes, distinct per seed.
fn image(seed: u8, len: usize) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend((0..len).map(|i| seed.wrapping_add(i as u8)));
    bytes
}

fn b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

fn recipe(uid: &str, name: &str) -> Value {
    json!({
        "uid": uid,
        "name": name,
        "ingredients": "2 cups flour\n1 tsp salt",
        "directions": "Mix everything.\n\nBake for a while.",
    })
}

fn parse_value(value: Value) -> (PaprikaRecipe, RawPhotos) {
    PaprikaRecipe::from_json_value(value).unwrap()
}

fn converted(value: Value) -> Converted {
    let (recipe, photos) = parse_value(value);
    convert(&recipe, &photos)
}

fn cooklang(text: &str) -> cooklang::Recipe {
    let parser = cooklang::CooklangParser::new(cooklang::Extensions::all(), Default::default());
    let result = parser.parse(text);
    assert!(
        !result.report().has_errors(),
        "parse errors in:\n{text}\n{:?}",
        result.report()
    );
    result.into_output().unwrap()
}

fn meta_str(recipe: &cooklang::Recipe, key: &str) -> Option<String> {
    recipe
        .metadata
        .map
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn has_warning(c: &Converted, needle: &str) -> bool {
    c.warnings.iter().any(|w| w.contains(needle))
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(files_under(&path));
        }
        out.push(path);
    }
    out.sort();
    out
}

fn assert_lossless(text: &str) {
    assert_eq!(CookDocument::parse(text).emit(), text);
}

// ─────────────────────────────────────────────────────────────────
// Reader (T005)
// ─────────────────────────────────────────────────────────────────

#[test]
fn archive_is_recognized_by_its_first_bytes() {
    let tmp = TempDir::new().unwrap();
    let bytes = recipe_entries(&[
        ("A.paprikarecipe", recipe("UID-A", "Apple Pie")),
        ("B.paprikarecipe", recipe("UID-B", "Banana Bread")),
    ]);
    let path = write(tmp.path(), "export-without-extension", &bytes);

    let mut file = open(&path);
    let scan = scan(&mut file);
    assert_eq!(scan.items.len(), 2);
    assert!(!scan.truncated);
    let item = &scan.items[0];
    assert_eq!(item.uid.as_deref(), Some("UID-A"));
    assert_eq!(item.title, "Apple Pie");
    assert_eq!(item.slug, "apple-pie");
    assert_eq!(item.problem, None);
    assert!(item.warnings.is_empty(), "{:?}", item.warnings);

    let Read::Entry { uid, converted } = file.read(item.index, item.fingerprint).unwrap() else {
        panic!("expected an entry");
    };
    assert_eq!(uid, "UID-A");
    assert_eq!(converted.title, "Apple Pie");
    assert_eq!(
        serde_json::to_string(&converted.text).unwrap().len() as u64,
        item.text_json_len
    );
}

#[test]
fn single_paprikarecipe_is_entry_zero() {
    let tmp = TempDir::new().unwrap();
    let path = write(
        tmp.path(),
        "one.paprikarecipe",
        &gz(&recipe("UID-1", "Soup")),
    );

    let mut file = open(&path);
    let scan = scan(&mut file);
    assert_eq!(scan.items.len(), 1);
    let item = &scan.items[0];
    assert_eq!(item.index, 0);
    assert_eq!(item.entry_name, "one.paprikarecipe");
    assert_eq!(item.uid.as_deref(), Some("UID-1"));
    assert!(matches!(
        file.read(0, item.fingerprint).unwrap(),
        Read::Entry { .. }
    ));

    // Another file at the same path with different content.
    std::fs::write(&path, gz(&recipe("UID-1", "Soup, improved"))).unwrap();
    let mut reopened = open(&path);
    assert_eq!(
        reopened.read(0, item.fingerprint).unwrap(),
        Read::ChangedSincePreview
    );
}

#[test]
fn renamed_or_foreign_files_are_refused() {
    let tmp = TempDir::new().unwrap();
    for (name, bytes) in [
        ("notes.paprikarecipes", b"just some text".as_slice()),
        ("photo.paprikarecipe", b"\x89PNG\r\n\x1a\nrest".as_slice()),
        ("empty.paprikarecipes", b"".as_slice()),
    ] {
        let path = write(tmp.path(), name, bytes);
        let err = ExportFile::open(&path, Limits::default()).unwrap_err();
        assert!(matches!(err, PaprikaError::NotAnExport), "{name}: {err:?}");
    }

    let path = write(
        tmp.path(),
        "other.paprikarecipes",
        &zip_bytes(vec![Item::File("readme.txt", b"hello".to_vec())]),
    );
    let err = open(&path).scan(&AtomicBool::new(false)).unwrap_err();
    assert!(matches!(err, PaprikaError::NoRecipes), "{err:?}");
}

#[test]
fn subfolders_are_read_and_other_entries_skipped_and_counted() {
    let tmp = TempDir::new().unwrap();
    let bytes = zip_bytes(vec![
        Item::Dir("Recipes/"),
        Item::File("Recipes/A.paprikarecipe", gz(&recipe("UID-A", "A"))),
        Item::Dir("Recipes/Sub/"),
        Item::File("Recipes/Sub/B.PAPRIKARECIPE", gz(&recipe("UID-B", "B"))),
        Item::File("readme.txt", b"hello".to_vec()),
        Item::File("__MACOSX/Recipes/._A.paprikarecipe", b"fork".to_vec()),
    ]);
    let path = write(tmp.path(), "export.paprikarecipes", &bytes);

    let scan = scan(&mut open(&path));
    let uids: Vec<_> = scan.items.iter().map(|i| i.uid.as_deref()).collect();
    assert_eq!(uids, [Some("UID-A"), Some("UID-B")]);
    assert_eq!(scan.items[1].entry_name, "Recipes/Sub/B.PAPRIKARECIPE");
    assert_eq!(scan.skipped_directories, 2);
    assert_eq!(scan.skipped_files, 2);
}

#[test]
fn a_broken_entry_is_its_own_problem_and_the_rest_read() {
    let tmp = TempDir::new().unwrap();
    let good = gz(&recipe("UID-G", "Good"));
    let truncated = good[..good.len() - 12].to_vec();
    let bytes = zip_bytes(vec![
        Item::File("not-gzip.paprikarecipe", b"{\"name\": \"x\"}".to_vec()),
        Item::File("truncated.paprikarecipe", truncated),
        Item::File("not-json.paprikarecipe", gzip(b"{ not json }}}")),
        Item::File("array.paprikarecipe", gz(&json!(["name", "uid"]))),
        Item::File("good.paprikarecipe", good),
    ]);
    let path = write(tmp.path(), "export.paprikarecipes", &bytes);

    let mut file = open(&path);
    let scan = scan(&mut file);
    let problems: Vec<_> = scan.items.iter().map(|i| i.problem).collect();
    assert_eq!(
        problems,
        [
            Some(Problem::Corrupt),
            Some(Problem::Corrupt),
            Some(Problem::Corrupt),
            Some(Problem::Corrupt),
            None
        ]
    );
    let bad = &scan.items[2];
    assert_eq!(bad.uid, None);
    assert_eq!(bad.title, "");
    assert!(matches!(
        file.read(bad.index, bad.fingerprint),
        Err(PaprikaError::Entry {
            problem: Problem::Corrupt,
            ..
        })
    ));
}

#[test]
fn over_limit_file_is_refused() {
    let tmp = TempDir::new().unwrap();
    let bytes = recipe_entries(&[("A.paprikarecipe", recipe("UID-A", "A"))]);
    let path = write(tmp.path(), "export.paprikarecipes", &bytes);
    let limits = Limits {
        max_file_bytes: bytes.len() as u64 - 1,
        ..Limits::default()
    };
    let err = ExportFile::open(&path, limits).unwrap_err();
    assert!(matches!(err, PaprikaError::TooLarge { .. }), "{err:?}");
}

#[test]
fn entries_past_the_limit_are_left_unread() {
    let tmp = TempDir::new().unwrap();
    let bytes = recipe_entries(&[
        ("A.paprikarecipe", recipe("UID-A", "A")),
        ("B.paprikarecipe", recipe("UID-B", "B")),
        ("C.paprikarecipe", recipe("UID-C", "C")),
    ]);
    let path = write(tmp.path(), "export.paprikarecipes", &bytes);
    let limits = Limits {
        max_entries: 2,
        ..Limits::default()
    };
    let mut file = ExportFile::open(&path, limits).unwrap();
    let scan = scan(&mut file);
    assert_eq!(scan.items.len(), 2);
    assert!(scan.truncated);
    let fingerprint = scan.items[0].fingerprint;
    assert!(matches!(
        file.read(2, fingerprint),
        Err(PaprikaError::NoSuchEntry { index: 2 })
    ));
}

#[test]
fn a_gzip_bomb_stops_at_the_limit() {
    let tmp = TempDir::new().unwrap();
    let limit = 256 * 1024;
    // 16 MiB of JSON that compresses to a few kilobytes.
    let mut json = br#"{"uid": "BOMB", "name": ""#.to_vec();
    json.extend(std::iter::repeat_n(b'a', 16 * 1024 * 1024));
    json.extend(br#""}"#);
    let bomb = gzip(&json);
    assert!(bomb.len() < 64 * 1024);

    let mut at_limit = br#"{"uid": "EDGE", "name": "Edge", "description": ""#.to_vec();
    let fill = limit as usize - at_limit.len() - 2;
    at_limit.extend(std::iter::repeat_n(b'n', fill));
    at_limit.extend(br#""}"#);
    assert_eq!(at_limit.len() as u64, limit);

    let bytes = zip_bytes(vec![
        Item::File("bomb.paprikarecipe", bomb),
        Item::File("edge.paprikarecipe", gzip(&at_limit)),
        Item::File("good.paprikarecipe", gz(&recipe("UID-G", "Good"))),
    ]);
    let path = write(tmp.path(), "export.paprikarecipes", &bytes);
    let limits = Limits {
        max_entry_json_bytes: limit,
        ..Limits::default()
    };
    let scan = scan(&mut ExportFile::open(&path, limits).unwrap());
    let problems: Vec<_> = scan.items.iter().map(|i| i.problem).collect();
    assert_eq!(problems, [Some(Problem::TooLarge), None, None]);
}

#[test]
fn entry_names_never_touch_the_file_system() {
    let tmp = TempDir::new().unwrap();
    let inner = tmp.path().join("inner");
    std::fs::create_dir(&inner).unwrap();
    let absolute = tmp.path().join("abs-evil.paprikarecipe");
    let absolute_name: &'static str =
        Box::leak(absolute.to_string_lossy().into_owned().into_boxed_str());
    let bytes = zip_bytes(vec![
        Item::File("../evil.paprikarecipe", gz(&recipe("UID-1", "One"))),
        Item::File("../../evil2.paprikarecipe", gz(&recipe("UID-2", "Two"))),
        Item::File(absolute_name, gz(&recipe("UID-3", "Three"))),
    ]);
    let path = write(&inner, "export.paprikarecipes", &bytes);
    let before = files_under(tmp.path());

    let mut file = open(&path);
    let scan = scan(&mut file);
    assert_eq!(scan.items.len(), 3);
    for item in &scan.items {
        assert!(matches!(
            file.read(item.index, item.fingerprint).unwrap(),
            Read::Entry { .. }
        ));
    }
    drop(file);

    assert_eq!(files_under(tmp.path()), before);
    assert!(!absolute.exists());
    assert!(!tmp.path().join("evil.paprikarecipe").exists());
}

#[test]
fn a_changed_entry_is_changed_since_preview() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("export.paprikarecipes");
    std::fs::write(
        &path,
        recipe_entries(&[
            ("A.paprikarecipe", recipe("UID-A", "A")),
            ("B.paprikarecipe", recipe("UID-B", "B")),
        ]),
    )
    .unwrap();
    let preview = scan(&mut open(&path));

    std::fs::write(
        &path,
        recipe_entries(&[
            ("A.paprikarecipe", recipe("UID-A", "A")),
            ("B.paprikarecipe", recipe("UID-B", "B, edited in Paprika")),
        ]),
    )
    .unwrap();
    let mut file = open(&path);
    let [a, b] = [&preview.items[0], &preview.items[1]];
    assert!(matches!(
        file.read(a.index, a.fingerprint).unwrap(),
        Read::Entry { .. }
    ));
    assert_eq!(
        file.read(b.index, b.fingerprint).unwrap(),
        Read::ChangedSincePreview
    );
}

#[test]
fn cancel_stops_the_scan() {
    let tmp = TempDir::new().unwrap();
    let bytes = recipe_entries(&[("A.paprikarecipe", recipe("UID-A", "A"))]);
    let path = write(tmp.path(), "export.paprikarecipes", &bytes);
    let err = open(&path).scan(&AtomicBool::new(true)).unwrap_err();
    assert!(matches!(err, PaprikaError::Cancelled), "{err:?}");
}

#[test]
fn duplicate_and_missing_uids_are_problems() {
    let tmp = TempDir::new().unwrap();
    let mut no_uid = recipe("x", "No UID");
    no_uid.as_object_mut().unwrap().remove("uid");
    let bytes = recipe_entries(&[
        ("first.paprikarecipe", recipe("SAME", "First")),
        ("second.paprikarecipe", recipe("SAME", "Second")),
        ("none.paprikarecipe", no_uid),
        ("blank.paprikarecipe", recipe("", "Blank UID")),
        (
            "null.paprikarecipe",
            json!({"uid": null, "name": "Null UID"}),
        ),
    ]);
    let path = write(tmp.path(), "export.paprikarecipes", &bytes);

    let mut file = open(&path);
    let scan = scan(&mut file);
    let got: Vec<_> = scan
        .items
        .iter()
        .map(|i| (i.title.as_str(), i.problem))
        .collect();
    assert_eq!(
        got,
        [
            ("First", None),
            ("Second", Some(Problem::DuplicateUid)),
            ("No UID", Some(Problem::NoUid)),
            ("Blank UID", Some(Problem::NoUid)),
            ("Null UID", Some(Problem::NoUid)),
        ]
    );
    let none = &scan.items[2];
    assert!(matches!(
        file.read(none.index, none.fingerprint),
        Err(PaprikaError::Entry {
            problem: Problem::NoUid,
            ..
        })
    ));
}

#[test]
fn a_note_over_the_vault_limit_is_too_large() {
    let tmp = TempDir::new().unwrap();
    let limit = Limits::default().max_note_bytes;
    let mut at_limit = recipe("UID-AT", "At limit");
    at_limit["notes"] = json!("é".repeat(limit / 2));
    let mut over = recipe("UID-OVER", "Over limit");
    // Fewer characters than the limit, but more UTF-8 bytes.
    over["notes"] = json!(format!("é{}", "é".repeat(limit / 2)));
    let bytes = recipe_entries(&[("at.paprikarecipe", at_limit), ("over.paprikarecipe", over)]);
    let path = write(tmp.path(), "export.paprikarecipes", &bytes);

    let got: Vec<_> = scan(&mut open(&path))
        .items
        .iter()
        .map(|i| (i.title.clone(), i.uid.clone(), i.problem))
        .collect();
    assert_eq!(
        got,
        [
            ("At limit".to_string(), Some("UID-AT".to_string()), None),
            (
                "Over limit".to_string(),
                Some("UID-OVER".to_string()),
                Some(Problem::TooLarge)
            ),
        ]
    );
}

#[test]
fn scan_agrees_with_read() {
    let tmp = TempDir::new().unwrap();
    let main = image(1, 40);
    let value = json!({
        "uid": "UID-P",
        "name": "Photos and warnings",
        "ingredients": "2-3 cloves garlic\n2 - 3 eggs",
        "directions": "Email @me when done.",
        "photo_data": b64(&main),
        "photos": [{"data": b64(&image(2, 41))}, {"data": "not base64!"}, {"data": b64(&main)}],
    });
    let bytes = recipe_entries(&[("p.paprikarecipe", value)]);
    let path = write(tmp.path(), "export.paprikarecipes", &bytes);

    let mut file = open(&path);
    let item = scan(&mut file).items.remove(0);
    let Read::Entry { converted, .. } = file.read(item.index, item.fingerprint).unwrap() else {
        panic!("expected an entry");
    };
    assert_eq!(item.title, converted.title);
    assert_eq!(item.slug, converted.slug);
    assert_eq!(item.warnings, converted.warnings);
    assert_eq!(item.photo_count as usize, converted.photos.len());
    assert_eq!(item.photo_count, 2);
    assert_eq!(
        item.text_json_len,
        serde_json::to_string(&converted.text).unwrap().len() as u64
    );
    assert!(!item.warnings.is_empty());
}

#[test]
fn photo_data_never_lands_in_extra() {
    let (recipe, photos) = parse_value(json!({
        "name": "X",
        "photo_data": "QUJD",
        "photos": [{"data": "REVG", "name": "g.jpg"}, {"name": "no-data.jpg"}],
        "photo": "file.jpg",
        "something_new": 1,
    }));
    assert!(!recipe.extra.contains_key("photo_data"));
    assert!(!recipe.extra.contains_key("photos"));
    assert!(recipe.extra.contains_key("something_new"));
    assert_eq!(photos.main.as_deref(), Some("QUJD"));
    assert_eq!(photos.gallery, ["REVG"]);
}

// ─────────────────────────────────────────────────────────────────
// Converter (T007)
// ─────────────────────────────────────────────────────────────────

fn full_recipe() -> Value {
    json!({
        "uid": "5F1D-UID-SECRET",
        "hash": "HASH-SECRET-123",
        "name": "  Nana's \"Best\": Pie #1  ",
        "description": "First line.\n\n  Indented second: with colon\n# not a comment\n---\nlast",
        "servings": "4",
        "yield": "one 9-inch pie",
        "prep_time": "15 min",
        "cook_time": "1 hr",
        "total_time": "yes",
        "difficulty": "Easy",
        "source": "Nana's Kitchen",
        "source_url": "https://example.com/pie?x=1#top",
        "categories": ["Dessert", "Pies", "dessert", "  "],
        "nutritional_info": "Calories: 300\nFat: 12g",
        "created": "2020-01-01 12:00:00",
        "on_favorites": 1,
        "rating": 4,
        "notes": "  Use cold butter.\nReally cold.  ",
        "ingredients": "Crust:\n2 1/2 cups flour\n1 tsp salt\n\nFilling:\n6 apples\nsugar to taste",
        "directions": "Make the crust.\nChill it.\n\nFilling:\n\nSlice the apples.\n\nBake.",
    })
}

#[test]
fn every_field_reads_back_exactly() {
    let c = converted(full_recipe());
    let parsed = cooklang(&c.text);

    assert_eq!(c.title, "Nana's \"Best\": Pie #1");
    assert_eq!(
        meta_str(&parsed, "title").as_deref(),
        Some(c.title.as_str())
    );
    let source = full_recipe();
    for (key, field) in [
        ("description", "description"),
        ("servings", "servings"),
        ("yield", "yield"),
        ("prep time", "prep_time"),
        ("cook time", "cook_time"),
        ("total time", "total_time"),
        ("difficulty", "difficulty"),
        ("source", "source"),
        ("source url", "source_url"),
        ("nutrition", "nutritional_info"),
        ("paprika created", "created"),
    ] {
        assert_eq!(
            meta_str(&parsed, key).as_deref(),
            Some(source[field].as_str().unwrap().trim()),
            "{key} in:\n{}",
            c.text
        );
    }
    let tags: Vec<_> = parsed.metadata.tags().unwrap().into_iter().collect();
    assert_eq!(tags, ["dessert", "pies"]);
    assert_eq!(
        parsed
            .metadata
            .map
            .get("paprika favorite")
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(c.rating, Some(4));
    assert_eq!(
        c.note.as_deref(),
        Some("  Use cold butter.\nReally cold.  ")
    );
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);

    let domain = fond_domain::parse_cook(&c.text, &c.slug).unwrap();
    assert_eq!(domain.title, c.title);
    assert_eq!(domain.servings.as_deref(), Some("4"));
    assert_eq!(
        domain.source_url.as_deref(),
        Some("https://example.com/pie?x=1#top")
    );
    assert_lossless(&c.text);
}

#[test]
fn awkward_single_line_values_read_back() {
    for value in [
        "true",
        "No",
        "~",
        "null",
        "12",
        "0x1F",
        "1e3",
        ".5",
        "- dash",
        "key: value",
        "trailing:",
        "a #hash",
        "'quoted'",
        "\"double\"",
        "back\\slash",
        "tab\there",
        "bell\u{7}",
        "[list]",
        "{map}",
        "*alias",
        "&anchor",
        "!tag",
        "|pipe",
        ">fold",
        "%percent",
        "@at",
        "`tick",
        "double  space",
        "Crème brûlée",
        "line\r\nbreak",
        "nbsp\u{a0}inside",
    ] {
        let c = converted(json!({"uid": "U", "name": "T", "difficulty": value}));
        let parsed = cooklang(&c.text);
        assert_eq!(
            meta_str(&parsed, "difficulty").as_deref(),
            Some(value),
            "{value:?} in:\n{}",
            c.text
        );
        assert_lossless(&c.text);
    }
}

#[test]
fn no_ids_or_internal_fields_in_the_text() {
    let c = converted(full_recipe());
    for needle in [
        "paprika uid",
        "paprika hash",
        "import source",
        "5F1D-UID-SECRET",
        "HASH-SECRET-123",
    ] {
        assert!(!c.text.contains(needle), "{needle} in:\n{}", c.text);
    }
    // The notes are the note, not text.
    assert!(!c.text.contains("cold butter"));
}

#[test]
fn rating_and_note_edges() {
    let cases = [
        (json!(0), None, false),
        (json!(null), None, false),
        (json!(5), Some(5), false),
        (json!(1), Some(1), false),
        (json!(7), None, true),
        (json!(-1), None, true),
    ];
    for (rating, expected, warns) in cases {
        let c = converted(json!({"uid": "U", "name": "T", "rating": rating, "notes": "  \n "}));
        assert_eq!(c.rating, expected, "{rating}");
        assert_eq!(
            has_warning(&c, "rating"),
            warns,
            "{rating}: {:?}",
            c.warnings
        );
        assert_eq!(c.note, None);
    }
    let c = converted(json!({"uid": "U", "name": "T", "on_favorites": false}));
    assert!(!c.text.contains("favorite"));
}

#[test]
fn sections_kept_and_every_ingredient_line_present() {
    let c = converted(full_recipe());
    let parsed = fond_domain::parse_cook(&c.text, "x").unwrap();
    let names: Vec<_> = parsed.ingredients.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["flour", "salt", "apples", "sugar to taste"]);
    assert_eq!(parsed.ingredients[0].unit.as_deref(), Some("cups"));

    // Two ingredient blocks, then one step per line of directions.
    assert_eq!(parsed.steps.len(), 6);
    assert_eq!(parsed.steps[0].section.as_deref(), Some("Crust"));
    assert_eq!(parsed.steps[1].section.as_deref(), Some("Filling"));
    assert_eq!(parsed.steps[2].section, None);
    assert_eq!(parsed.steps[2].body, "Make the crust.");
    assert_eq!(parsed.steps[3].body, "Chill it.");
    assert_eq!(parsed.steps[4].section.as_deref(), Some("Filling"));
    assert_eq!(parsed.steps[4].body, "Slice the apples.");
    assert_eq!(parsed.steps[5].section.as_deref(), Some("Filling"));
    assert_lossless(&c.text);
}

#[test]
fn unreadable_ingredient_lines_keep_their_full_text() {
    let lines = [
        "2 - 3 eggs",
        "2 cups",
        "1/0 cup milk",
        "200gr flour",
        "3 to 4 apples",
    ];
    let c = converted(json!({
        "uid": "U",
        "name": "T",
        "ingredients": lines.join("\n"),
        "directions": "Cook.",
    }));
    let parsed = cooklang(&c.text);
    let names: Vec<_> = parsed.ingredients.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, lines);
    for n in 1..=lines.len() {
        assert!(
            has_warning(&c, &format!("Ingredient line {n} couldn't be read")),
            "{n}: {:?}",
            c.warnings
        );
    }
    assert_lossless(&c.text);
}

#[test]
fn readable_amounts_parse_without_errors() {
    let lines = [
        "2 cups flour",
        "1 1/2 cups milk",
        "1.5 kg beef",
        "½ cup sugar",
        "1½ tbsp. oil",
        "200g butter",
        "2-3 cloves garlic, crushed",
        "1 (14 oz) can tomatoes",
        "3 large eggs",
        "salt and pepper",
    ];
    let c = converted(json!({
        "uid": "U",
        "name": "T",
        "ingredients": lines.join("\n"),
        "directions": "Cook.",
    }));
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    let parsed = cooklang(&c.text);
    let names: Vec<_> = parsed.ingredients.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "flour",
            "milk",
            "beef",
            "sugar",
            "oil",
            "butter",
            "garlic, crushed",
            "(14 oz) can tomatoes",
            "eggs",
            "salt and pepper",
        ]
    );
}

#[test]
fn markup_in_steps_is_escaped_and_reads_as_written() {
    let steps = [
        "Email @me when done.",
        "Use the #2 pan.",
        "Wait ~5 minutes.",
        "Whisk -- do not stop.",
        "Stir [- gently -] now.",
        "= not a section =",
        "> not a note",
        "Save to C:\\temp\\pie.",
        "Serve @ once with {extra} cream.",
        "Pour --- slowly.",
        "Bake #1 at ~{20%minutes}.",
    ];
    let c = converted(json!({
        "uid": "U",
        "name": "T",
        "ingredients": "",
        "directions": steps.join("\n\n"),
    }));
    let parsed = cooklang(&c.text);
    assert!(parsed.ingredients.is_empty(), "{:?}", parsed.ingredients);
    assert!(parsed.cookware.is_empty(), "{:?}", parsed.cookware);
    assert!(parsed.timers.is_empty(), "{:?}", parsed.timers);

    let domain = fond_domain::parse_cook(&c.text, "x").unwrap();
    let bodies: Vec<_> = domain.steps.iter().map(|s| s.body.as_str()).collect();
    assert_eq!(bodies, steps);
    for n in 1..=steps.len() {
        assert!(
            has_warning(
                &c,
                &format!("Step {n} had text Cooklang would read as markup")
            ),
            "{n}: {:?}",
            c.warnings
        );
    }
    assert_lossless(&c.text);
}

#[test]
fn markup_on_any_line_of_the_directions_is_escaped() {
    let c = converted(json!({
        "uid": "U",
        "name": "T",
        "ingredients": "1 egg",
        "directions": "First line\n>> key: value\n= also text\nlast @ line {x}",
    }));
    let parsed = cooklang(&c.text);
    assert_eq!(parsed.ingredients.len(), 1);
    assert!(parsed.metadata.map.get("key").is_none(), "{}", c.text);
    let domain = fond_domain::parse_cook(&c.text, "x").unwrap();
    // The ingredient block plus one step per line.
    assert_eq!(domain.steps.len(), 5, "{}", c.text);
    assert!(!has_warning(&c, "Step 1 had text"));
    assert!(has_warning(&c, "Step 2 had text"));
    assert!(has_warning(&c, "Step 4 had text"));
}

#[test]
fn plain_steps_are_not_changed() {
    let steps = [
        "Preheat the oven to 180 C.",
        "Mix 2 cups of flour - gently - with salt.",
        "Add the eggs; email me @ home.",
        "Cover (about 5-10 min) and rest ~",
    ];
    let c = converted(json!({
        "uid": "U",
        "name": "T",
        "ingredients": "1 egg",
        "directions": steps.join("\n\n"),
    }));
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    for step in steps {
        assert!(c.text.contains(step), "{step} in:\n{}", c.text);
    }
}

#[test]
fn markup_in_ingredient_names_is_escaped() {
    let lines = [
        "1 cup milk|cream",
        "2 tbsp butter @ room temp",
        "1 #10 can tomatoes",
        "?mystery spice",
        "-dash of salt",
        "1 cup flour {sifted}",
        "1 tsp salt -- or more",
        "back\\slash sugar",
    ];
    let c = converted(json!({
        "uid": "U",
        "name": "T",
        "ingredients": lines.join("\n"),
        "directions": "Cook.",
    }));
    let parsed = cooklang(&c.text);
    let names: Vec<_> = parsed.ingredients.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "milk|cream",
            "butter @ room temp",
            "#10 can tomatoes",
            "?mystery spice",
            "-dash of salt",
            "flour {sifted}",
            "salt -- or more",
            "back\\slash sugar",
        ]
    );
    assert!(parsed.cookware.is_empty() && parsed.timers.is_empty());
    for n in 1..=lines.len() {
        assert!(
            has_warning(&c, &format!("Ingredient line {n} had text")),
            "{n}: {:?}",
            c.warnings
        );
    }
    assert_lossless(&c.text);
}

#[test]
fn each_warning_rule() {
    let untitled = converted(json!({"uid": "U", "name": "  "}));
    assert_eq!(untitled.title, "Untitled");
    assert_eq!(untitled.slug, "untitled");
    assert!(has_warning(&untitled, "no title"));
    assert!(has_warning(&untitled, "no ingredients"));
    assert!(has_warning(&untitled, "no directions"));

    let missing_name = converted(json!({"uid": "U"}));
    assert_eq!(missing_name.title, "Untitled");

    let clean = converted(recipe("U", "Clean"));
    assert!(clean.warnings.is_empty(), "{:?}", clean.warnings);

    let linked = converted(json!({
        "uid": "U",
        "name": "T",
        "image_url": "https://example.com/pie.jpg",
        "photo_url": "https://example.com/pie-large.jpg",
    }));
    assert!(has_warning(
        &linked,
        "only linked on the web (https://example.com/pie.jpg, https://example.com/pie-large.jpg)"
    ));

    // A photo from the file replaces the link.
    let with_photo = converted(json!({
        "uid": "U",
        "name": "T",
        "image_url": "https://example.com/pie.jpg",
        "photo_data": b64(&image(1, 8)),
    }));
    assert!(!has_warning(&with_photo, "linked on the web"));
}

#[test]
fn photos_main_first_repeats_once_and_caps_warn() {
    let main = image(1, 30);
    let mut gallery: Vec<Value> = (2..=10)
        .map(|s| json!({"data": b64(&image(s, 30))}))
        .collect();
    // The main photo again, wrapped as some encoders write base64.
    let wrapped = b64(&main)
        .as_bytes()
        .chunks(16)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect::<Vec<_>>()
        .join("\r\n");
    gallery.insert(0, json!({"data": wrapped}));
    gallery.insert(2, json!({"data": b64(&image(2, 30))}));
    let c = converted(json!({
        "uid": "U",
        "name": "T",
        "ingredients": "1 egg",
        "directions": "Cook.",
        "photo_data": b64(&main),
        "photos": gallery,
    }));
    assert_eq!(c.photos.len(), 8);
    assert_eq!(c.photos[0], main);
    assert_eq!(c.photos[1], image(2, 30));
    assert_eq!(c.photos[7], image(8, 30));
    assert!(
        has_warning(&c, "more than 8 photos; 2 more were left out"),
        "{:?}",
        c.warnings
    );
}

#[test]
fn bad_or_oversized_photos_are_left_out_with_a_warning() {
    let limits = Limits {
        max_photo_bytes: 64,
        ..Limits::default()
    };
    let (recipe, photos) = parse_value(json!({
        "uid": "U",
        "name": "T",
        "ingredients": "1 egg",
        "directions": "Cook.",
        "photo_data": "%%% not base64 %%%",
        "photos": [{"data": b64(&image(3, 100))}, {"data": b64(&image(4, 10))}],
    }));
    let c = convert_with_limits(&recipe, &photos, &limits);
    assert_eq!(c.photos, [image(4, 10)]);
    assert!(has_warning(&c, "The main photo couldn't be read"));
    assert!(has_warning(&c, "Gallery photo 1 is over"));
}

#[test]
fn conversion_is_deterministic() {
    let value = full_recipe();
    let mut with_photos = value.clone();
    with_photos["photo_data"] = json!(b64(&image(9, 20)));
    for v in [value, with_photos] {
        let a = converted(v.clone());
        let b = converted(serde_json::from_str(&v.to_string()).unwrap());
        assert_eq!(a, b);
    }
}

#[test]
fn every_fixture_re_emits_byte_identical() {
    for value in [
        full_recipe(),
        recipe("U", "Plain"),
        json!({"uid": "U", "name": "Only a name"}),
        json!({"uid": "U", "name": "T", "directions": "Email @me.\n\n-- comment"}),
    ] {
        let c = converted(value);
        assert_lossless(&c.text);
        let domain = fond_domain::parse_cook(&c.text, &c.slug).unwrap();
        assert_eq!(domain.raw_source.as_deref(), Some(c.text.as_str()));
    }
}
