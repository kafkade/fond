//! fond's two migration sets for kafkade-core's runner (spec 005, User Story 2).
//!
//! The fingerprint test (kafkade-core D2) fails when a released step's SQL changes. The
//! carry-over and refusal tests on plain files are in `src/migration/tests.rs`, which can open a
//! plain vault; the keyed vault is opened here through the public API.

use fond_store::{CLI_MIGRATIONS, VAULT_MIGRATIONS};

/// FNV-1a 64 of each released step's SQL, exactly as committed (research R13).
const CLI_FINGERPRINTS: &[(u32, u64)] = &[
    (1, 0xf414_1d91_d483_0fb6),
    (2, 0x2450_331d_4952_3dbd),
    (3, 0xc06b_d8b7_2679_9bc7),
    (4, 0x85a8_6380_3920_e66c),
    (5, 0x0c5f_ef0b_b127_7f48),
    (6, 0xaa6d_41e4_e671_7292),
    (7, 0x0e1f_7de0_3536_e8d9),
    (8, 0x527a_d3c3_b703_e5ce),
    (9, 0xf10a_81c7_9e1d_2a85),
    (10, 0x4b7e_c282_e08b_6d79),
];

const VAULT_FINGERPRINTS: &[(u32, u64)] = &[
    (1, 0xfefd_f020_772e_662a),
    (2, 0xb0ec_a6e2_396d_5a1a),
    (3, 0x6945_9762_faf3_c154),
];

fn mismatches(set: &str, expected: &[(u32, u64)], actual: &[(u32, u64)]) -> Vec<String> {
    let mut out = Vec::new();
    let last = expected.len().max(actual.len());
    for i in 0..last {
        match (expected.get(i), actual.get(i)) {
            (Some(e), Some(a)) if e == a => {}
            (Some((step, _)), Some(_)) => out.push(format!(
                "{set} step {step}: its SQL changed; released steps never change, add a new step"
            )),
            (Some((step, _)), None) => out.push(format!("{set} step {step}: missing from the set")),
            (None, Some((step, fp))) => out.push(format!(
                "{set} step {step}: not in the committed list; add ({step}, {fp:#018x})"
            )),
            (None, None) => {}
        }
    }
    out
}

#[test]
fn released_steps_never_change() {
    let mut problems = mismatches("fond-cli", CLI_FINGERPRINTS, &CLI_MIGRATIONS.fingerprints());
    problems.extend(mismatches(
        "fond-vault",
        VAULT_FINGERPRINTS,
        &VAULT_MIGRATIONS.fingerprints(),
    ));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn both_sets_are_valid() {
    CLI_MIGRATIONS.check().unwrap();
    VAULT_MIGRATIONS.check().unwrap();
}

#[cfg(feature = "sqlcipher")]
mod keyed {
    use std::path::{Path, PathBuf};

    use fond_store::{DbKey, FondDb, StoreError, Vault};
    use rusqlite::Connection;
    use rusqlite::config::DbConfig;

    fn fixture(dir: &Path, name: &str) -> PathBuf {
        let from = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/legacy")
            .join(name);
        let to = dir.join(name);
        std::fs::copy(from, &to).unwrap();
        to
    }

    fn key() -> DbKey {
        DbKey::from_bytes([0x5a; 32])
    }

    /// A raw connection with the fixture's key, outside fond's open path.
    fn raw(path: &Path) -> Connection {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(&format!("PRAGMA key = \"x'{}'\";", "5a".repeat(32)))
            .unwrap();
        conn
    }

    /// The mark, the step, and whether the old history is still there.
    fn header(path: &Path) -> (i32, i32, bool) {
        let conn = raw(path);
        let mark = conn
            .query_row("PRAGMA application_id", [], |r| r.get(0))
            .unwrap();
        let step = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        let history = conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'vault_schema_history')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        (mark, step, history)
    }

    /// Put the copy in WAL mode with a write still in the WAL, as a running app leaves it.
    fn with_pending_wal(path: &Path) {
        let conn = raw(path);
        let _: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .unwrap();
        conn.execute(
            "INSERT INTO vault_meta (key, value) VALUES ('wal-probe', '1')",
            [],
        )
        .unwrap();
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .unwrap();
        drop(conn);
        assert!(Path::new(&format!("{}-wal", path.display())).exists());
    }

    fn side(path: &Path, suffix: &str) -> Option<Vec<u8>> {
        std::fs::read(format!("{}{suffix}", path.display())).ok()
    }

    #[test]
    fn a_keyed_vault_from_an_earlier_build_opens_with_its_recipe() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path(), "vault-keyed-v3.db");
        assert_eq!(header(&path), (0x666f_6e64, 0, true));
        for _ in 0..2 {
            let vault = Vault::open_keyed(&path, &key()).unwrap();
            let titles: Vec<String> = vault
                .list_recipes(None)
                .unwrap()
                .into_iter()
                .map(|r| r.title)
                .collect();
            assert_eq!(titles, ["Fixture Soup"]);
            let pantry = vault.pantry_items(false).unwrap();
            assert_eq!(pantry.len(), 1);
            drop(vault);
            assert_eq!(header(&path), (0xaa86_6721_u32.cast_signed(), 3, false));
        }
    }

    #[test]
    fn a_keyed_vault_in_wal_mode_is_carried_over_with_its_pending_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path(), "vault-keyed-v3.db");
        with_pending_wal(&path);
        let vault = Vault::open_keyed(&path, &key()).unwrap();
        assert_eq!(vault.list_recipes(None).unwrap().len(), 1);
        drop(vault);
        assert_eq!(header(&path), (0xaa86_6721_u32.cast_signed(), 3, false));
        let probe: String = raw(&path)
            .query_row(
                "SELECT value FROM vault_meta WHERE key = 'wal-probe'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(probe, "1");
    }

    #[test]
    fn a_keyed_vault_in_wal_mode_refused_as_a_cli_home_keeps_its_wal() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path(), "vault-keyed-v3.db");
        with_pending_wal(&path);
        let before = (std::fs::read(&path).unwrap(), side(&path, "-wal"));
        assert!(matches!(
            FondDb::open_keyed(&path, &key()),
            Err(StoreError::NotAVault)
        ));
        // Not checkpointed into the file on close: the write is still only in the WAL.
        assert_eq!((std::fs::read(&path).unwrap(), side(&path, "-wal")), before);
    }

    #[test]
    fn a_keyed_vault_is_refused_as_a_cli_home_and_left_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path(), "vault-keyed-v3.db");
        let before = std::fs::read(&path).unwrap();
        assert!(matches!(
            FondDb::open_keyed(&path, &key()),
            Err(StoreError::NotAVault)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        for suffix in ["-wal", "-shm"] {
            assert!(!Path::new(&format!("{}{suffix}", path.display())).exists());
        }
    }
}
