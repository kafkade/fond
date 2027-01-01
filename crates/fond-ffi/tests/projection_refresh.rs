//! Refreshing stored recipe data after the parser changes (#265, spec 006),
//! through the FFI on a keyed vault.

#![cfg(feature = "sqlcipher")]

use std::path::Path;
use std::sync::Arc;

use fond_ffi::{FondError, FondVault, ProjectionRefreshDto};
use tempfile::TempDir;

const KEY: u8 = 9;

fn open(dir: &Path) -> Arc<FondVault> {
    FondVault::open(dir.to_string_lossy().into_owned(), vec![KEY; 32]).unwrap()
}

/// Run `sql` on the closed vault in `dir`, outside fond, as another build
/// (or a test) would leave it.
fn edit(dir: &Path, sql: &str) {
    let conn = rusqlite::Connection::open(dir.join("vault.db")).unwrap();
    let hex: String = std::iter::repeat_n(format!("{KEY:02x}"), 32).collect();
    conn.execute_batch(&format!("PRAGMA key = \"x'{hex}'\"; {sql}"))
        .unwrap();
}

fn version(dir: &Path) -> Option<String> {
    let conn = rusqlite::Connection::open(dir.join("vault.db")).unwrap();
    let hex: String = std::iter::repeat_n(format!("{KEY:02x}"), 32).collect();
    conn.execute_batch(&format!("PRAGMA key = \"x'{hex}'\";"))
        .unwrap();
    conn.query_row(
        "SELECT value FROM vault_meta WHERE key = 'projection_version'",
        [],
        |r| r.get(0),
    )
    .ok()
}

fn searches(v: &FondVault) -> Vec<Vec<String>> {
    ["garlic", "toast", "quick", "bread", "stew"]
        .iter()
        .map(|q| {
            v.search((*q).into(), None)
                .unwrap()
                .into_iter()
                .map(|r| r.id)
                .collect()
        })
        .collect()
}

#[test]
fn a_new_library_is_current_and_marked() {
    let dir = TempDir::new().unwrap();
    let v = open(dir.path());
    assert_eq!(
        v.refresh_projections_if_due().unwrap(),
        ProjectionRefreshDto::Current
    );
    v.close();
    assert_eq!(version(dir.path()).as_deref(), Some("1"));
}

#[test]
fn a_stale_library_is_refreshed_once() {
    let dir = TempDir::new().unwrap();
    let v = open(dir.path());
    v.create_recipe(
        "---\ntitle: Toast\ntags: [quick]\n---\nToast @bread{2%slices}.\n".into(),
        None,
    )
    .unwrap();
    v.create_recipe("Soften @garlic{2%cloves}. Simmer the stew.\n".into(), None)
        .unwrap();
    v.create_recipe("Add @{} now.\n".into(), Some("broken".into()))
        .unwrap();
    let expected = searches(&v);
    v.close();
    // As an older build would have left it: stale rows, no version.
    edit(
        dir.path(),
        "DELETE FROM proj_fts; DELETE FROM proj_tags; UPDATE proj_recipes SET title = 'old';",
    );

    let v = open(dir.path());
    assert!(searches(&v).iter().all(Vec::is_empty), "stale search");
    assert_eq!(
        v.refresh_projections_if_due().unwrap(),
        ProjectionRefreshDto::Refreshed {
            projected: 3,
            parse_errors: 1
        }
    );
    assert_eq!(searches(&v), expected);
    v.rebuild_projections().unwrap();
    assert_eq!(searches(&v), expected, "the same as a full rebuild");
    assert_eq!(
        v.refresh_projections_if_due().unwrap(),
        ProjectionRefreshDto::Current
    );
    v.close();
    assert_eq!(version(dir.path()).as_deref(), Some("1"));
}

#[test]
fn a_library_made_by_a_newer_build_is_left_alone() {
    let dir = TempDir::new().unwrap();
    let v = open(dir.path());
    v.create_recipe("Toast @bread{2%slices}.\n".into(), None)
        .unwrap();
    v.close();
    edit(
        dir.path(),
        "INSERT INTO vault_meta (key, value) VALUES ('projection_version', '99'); \
         UPDATE proj_recipes SET title = 'newer';",
    );
    let v = open(dir.path());
    assert_eq!(
        v.refresh_projections_if_due().unwrap(),
        ProjectionRefreshDto::Current
    );
    assert_eq!(v.list_recipes(None).unwrap()[0].title, "newer");
    v.close();
    assert_eq!(version(dir.path()).as_deref(), Some("99"));
}

/// A library of `n` recipes whose stored rows an older build made: stale
/// titles, no search text, no version. Returns the open vault and the IDs.
fn stale_library(dir: &Path, n: usize) -> Vec<String> {
    let v = open(dir);
    let ids = (0..n)
        .map(|i| {
            v.create_recipe(
                format!(
                    "---\ntitle: Dish {i}\ntags: [t{}]\n---\nCook @rice{{{i}%g}}.\n",
                    i % 5
                ),
                None,
            )
            .unwrap()
        })
        .collect();
    v.close();
    edit(
        dir,
        "DELETE FROM proj_fts; DELETE FROM proj_tags; UPDATE proj_recipes SET title = 'old';",
    );
    ids
}

/// `(stale, refreshed)` recipe counts, failing if any recipe's rows are
/// partly refreshed.
fn row_states(dir: &Path) -> (usize, usize) {
    let conn = rusqlite::Connection::open(dir.join("vault.db")).unwrap();
    let hex: String = std::iter::repeat_n(format!("{KEY:02x}"), 32).collect();
    conn.execute_batch(&format!("PRAGMA key = \"x'{hex}'\";"))
        .unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT p.title, \
             (SELECT count(*) FROM proj_fts f WHERE f.rowid = p.pid), \
             (SELECT count(*) FROM proj_tags t WHERE t.pid = p.pid) \
             FROM proj_recipes p",
        )
        .unwrap();
    let rows: Vec<(String, i64, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut states = (0, 0);
    for (title, fts, tags) in rows {
        if title == "old" {
            assert_eq!((fts, tags), (0, 0), "a stale recipe is wholly stale");
            states.0 += 1;
        } else {
            assert!(title.starts_with("Dish "), "{title}");
            assert_eq!((fts, tags), (1, 1), "a refreshed recipe is whole: {title}");
            states.1 += 1;
        }
    }
    states
}

#[test]
fn a_relock_between_steps_leaves_whole_recipes_and_the_refresh_due() {
    let dir = TempDir::new().unwrap();
    let n = 1500;
    stale_library(dir.path(), n);
    let v = open(dir.path());
    let running = Arc::clone(&v);
    let refresh = std::thread::spawn(move || running.refresh_projections_if_due());
    // Relock as soon as a step has committed, seen from a second connection
    // (WAL lets it read while the vault writes). A fixed sleep isn't enough
    // on a slow runner.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while row_states(dir.path()).1 == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "no refresh step committed"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    v.invalidate();
    let ended = refresh.join().unwrap();
    assert!(
        matches!(ended, Err(FondError::Cancelled | FondError::Closed)),
        "{ended:?}"
    );
    v.close();

    let (stale, refreshed) = row_states(dir.path());
    assert_eq!(stale + refreshed, n);
    assert!(
        refreshed > 0 && stale > 0,
        "stopped mid-way: {refreshed} of {n}"
    );
    assert_eq!(version(dir.path()), None, "still due");

    // The next unlock completes it.
    let v = open(dir.path());
    assert!(matches!(
        v.refresh_projections_if_due().unwrap(),
        ProjectionRefreshDto::Refreshed { .. }
    ));
    v.close();
    assert_eq!(row_states(dir.path()), (0, n));
    assert_eq!(version(dir.path()).as_deref(), Some("1"));
}

#[test]
fn edits_between_steps_end_equal_to_a_full_rebuild() {
    let dir = TempDir::new().unwrap();
    let ids = stale_library(dir.path(), 1500);
    let v = open(dir.path());
    let running = Arc::clone(&v);
    let refresh = std::thread::spawn(move || running.refresh_projections_if_due());

    // The owner keeps working while it runs: each call queues between steps.
    let first = &ids[ids.len() - 1];
    let base = v.get_recipe(first.clone()).unwrap().unwrap().displayed_rev;
    v.save_recipe_text(
        first.clone(),
        base,
        "---\ntitle: Edited\ntags: [new]\n---\nAdd @saffron.\n".into(),
    )
    .unwrap();
    let added = v
        .create_recipe("---\ntitle: Added\n---\nStir @salt.\n".into(), None)
        .unwrap();
    assert!(v.delete_recipe(ids[0].clone()).unwrap());
    assert!(v.delete_recipe(ids[1].clone()).unwrap());
    v.restore_recipe(ids[1].clone()).unwrap();
    assert!(matches!(
        refresh.join().unwrap().unwrap(),
        ProjectionRefreshDto::Refreshed { .. }
    ));

    let view = |v: &FondVault| {
        let list: Vec<_> = v
            .list_recipes(None)
            .unwrap()
            .into_iter()
            .map(|r| (r.id, r.slug, r.title, r.tags))
            .collect();
        let found: Vec<Vec<String>> = ["saffron", "salt", "rice", "edited", "dish"]
            .iter()
            .map(|q| {
                // Equal-scoring hits come in storage order, which any
                // edit changes: compare what is found.
                let mut ids: Vec<String> = v
                    .search((*q).into(), None)
                    .unwrap()
                    .into_iter()
                    .map(|r| r.id)
                    .collect();
                ids.sort();
                ids
            })
            .collect();
        (list, found)
    };
    let refreshed = view(&v);
    assert!(refreshed.0.iter().any(|r| r.0 == added));
    assert!(!refreshed.0.iter().any(|r| r.0 == ids[0]));
    assert!(refreshed.0.iter().any(|r| &r.0 == first && r.2 == "Edited"));
    v.rebuild_projections().unwrap();
    assert_eq!(view(&v), refreshed);
    v.close();
}
