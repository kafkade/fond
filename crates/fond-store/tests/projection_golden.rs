//! The stored recipe data can't change unnoticed (#265, spec 006 FR-009).
//!
//! Projects a fixed set of recipes into a fresh vault and compares every
//! projection table with `fixtures/projection/golden.json`, which records the
//! `PROJECTION_VERSION` it was made with. When parsing or projection output
//! changes, existing libraries only pick it up if `PROJECTION_VERSION` is
//! raised, so a change without a raise fails here.
//!
//! Regenerate after raising the version:
//! `FOND_UPDATE_PROJECTION_GOLDEN=1 cargo test -p fond-store --features sqlcipher --test projection_golden`
//! (after `source apple/scripts/sqlcipher-env.sh` on a Mac).

#![cfg(feature = "sqlcipher")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fond_store::vault::PROJECTION_VERSION;
use fond_store::{DbKey, Vault};
use rusqlite::types::Value as SqlValue;
use serde_json::{Map, Value, json};

const KEY: u8 = 7;

/// Recipes covering what the corpus doesn't: notes, recipe links, sections,
/// tags, timers, cookware, optional and noted ingredients, an unparseable
/// recipe, and metadata the projection reads.
const EXTRA: &[(&str, &str)] = &[
    (
        "notes-links-sections",
        "---\ntitle: Weeknight Bowl\ndescription: A bowl for busy nights.\nservings: 2\n\
         yield: 2 bowls\nprep time: 10 min\ncook time: 20 min\ntotal time: 30 min\n\
         source: Family\nsource url: https://example.com/bowl\ntags: [weeknight, Bowls, rice]\n---\n\
         > Make the rice ahead if you can.\n\n\
         == Rice ==\n\n\
         Rinse @rice{1%cup} and cook in a #pot{} for ~{15%minutes}.\n\n\
         == Toppings ==\n\n\
         Top with @./sauces/chili-crisp{2%tbsp}, @?scallions{2}(thinly sliced), \
         and @egg{1} fried in a #skillet{1}.\n",
    ),
    ("unparseable", "Add @{} now.\n"),
    (
        "frontmatter-only",
        "---\ntitle: Just a title\ntags: single\n---\n",
    ),
];

fn sources() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut out = Vec::new();
    for (prefix, dir) in [
        ("domain", "crates/fond-domain/tests/fixtures"),
        ("lossless", "crates/fond-domain/tests/fixtures/lossless"),
        ("sample", "apple/SampleData/recipes"),
    ] {
        let mut files: Vec<PathBuf> = std::fs::read_dir(root.join(dir))
            .unwrap_or_else(|e| panic!("{dir}: {e}"))
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "cook"))
            .collect();
        files.sort();
        assert!(!files.is_empty(), "{dir} has recipes");
        for path in files {
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            out.push((
                format!("{prefix}/{stem}"),
                std::fs::read_to_string(&path).unwrap(),
            ));
        }
    }
    out.extend(
        EXTRA
            .iter()
            .map(|(name, text)| (format!("extra/{name}"), (*text).to_string())),
    );
    out
}

fn json_value(v: SqlValue) -> Value {
    match v {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(i) => json!(i),
        SqlValue::Real(f) => json!(f),
        SqlValue::Text(t) => json!(t),
        SqlValue::Blob(b) => json!(b.iter().map(|x| format!("{x:02x}")).collect::<String>()),
    }
}

/// Every projection table, keyed by recipe name, without the IDs that differ
/// on every run.
fn projection(dir: &Path, names: &BTreeMap<String, String>) -> Value {
    let conn = rusqlite::Connection::open(dir.join("vault.db")).unwrap();
    let hex: String = std::iter::repeat_n(format!("{KEY:02x}"), 32).collect();
    conn.execute_batch(&format!("PRAGMA key = \"x'{hex}'\";"))
        .unwrap();
    let pid_name: BTreeMap<i64, String> = conn
        .prepare("SELECT pid, recipe FROM proj_recipes")
        .unwrap()
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .unwrap()
        .map(|r| {
            let (pid, recipe) = r.unwrap();
            (pid, names[&recipe].clone())
        })
        .collect();
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'proj\\_%' ESCAPE '\\' \
             AND name NOT LIKE 'proj\\_fts\\_%' ESCAPE '\\' ORDER BY name",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(tables.len() >= 6, "{tables:?}");
    let mut out = Map::new();
    for table in tables {
        let fts = table == "proj_fts";
        let sql = if fts {
            "SELECT rowid AS pid, * FROM proj_fts".to_string()
        } else {
            format!("SELECT * FROM \"{table}\"")
        };
        let mut stmt = conn.prepare(&sql).unwrap();
        let columns: Vec<String> = stmt.column_names().map(str::to_string).collect();
        let mut rows: Vec<Value> = stmt
            .query_map([], |r| {
                let mut row = Map::new();
                for (i, column) in columns.iter().enumerate() {
                    let value: SqlValue = r.get(i)?;
                    match column.as_str() {
                        "recipe" | "displayed_rev" => {}
                        "pid" => {
                            let SqlValue::Integer(pid) = value else {
                                panic!("{table}.pid")
                            };
                            row.insert("recipe".into(), json!(pid_name[&pid]));
                        }
                        _ => {
                            row.insert(column.clone(), json_value(value));
                        }
                    }
                }
                Ok(Value::Object(row))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows.sort_by_key(|r| r.to_string());
        out.insert(table, Value::Array(rows));
    }
    Value::Object(out)
}

#[test]
fn stored_recipe_data_matches_the_golden_file() {
    let golden_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/projection/golden.json");
    let dir = tempfile::tempdir().unwrap();
    let mut names = BTreeMap::new();
    {
        let v =
            Vault::open_keyed(&dir.path().join("vault.db"), &DbKey::from_bytes([KEY; 32])).unwrap();
        for (name, text) in sources() {
            let slug = name.replace('/', "-");
            let id = v.create_recipe(&text, Some(&slug)).unwrap();
            names.insert(id.to_string(), name);
        }
    }
    let actual = json!({
        "projection_version": PROJECTION_VERSION,
        "tables": projection(dir.path(), &names),
    });

    if std::env::var_os("FOND_UPDATE_PROJECTION_GOLDEN").is_some() {
        std::fs::create_dir_all(golden_path.parent().unwrap()).unwrap();
        let mut text = serde_json::to_string_pretty(&actual).unwrap();
        text.push('\n');
        std::fs::write(&golden_path, text).unwrap();
        return;
    }
    let regenerate = "regenerate the golden file with `FOND_UPDATE_PROJECTION_GOLDEN=1 cargo test \
                      -p fond-store --features sqlcipher --test projection_golden`";
    let golden: Value = serde_json::from_str(
        &std::fs::read_to_string(&golden_path)
            .unwrap_or_else(|e| panic!("{}: {e}; {regenerate}", golden_path.display())),
    )
    .unwrap();
    if golden["projection_version"] != actual["projection_version"] {
        panic!(
            "PROJECTION_VERSION is {PROJECTION_VERSION} but the golden file was made with {}: {regenerate}",
            golden["projection_version"]
        );
    }
    if golden["tables"] != actual["tables"] {
        let mut first = String::new();
        if let (Some(g), Some(a)) = (golden["tables"].as_object(), actual["tables"].as_object()) {
            for (table, rows) in a {
                if g.get(table) != Some(rows) {
                    first = format!(" (first difference in {table})");
                    break;
                }
            }
            if first.is_empty() {
                first = " (a projection table was removed)".into();
            }
        }
        panic!(
            "The stored recipe data changed{first}: raise `PROJECTION_VERSION` in \
             `crates/fond-store/src/vault/projection.rs`, then {regenerate}."
        );
    }
}
