//! The library switch (#184): replace the vault at the top of the app's vault
//! folder with a staged one (a restored snapshot or an imported export),
//! keeping the current one set aside, so that a crash or power loss at any
//! point either completes the switch on the next launch or stops with both
//! libraries intact.
//!
//! A journal (`restore-switch.json`) is written before anything moves and
//! records both generations' files and key IDs. Every rename is followed by
//! syncing both directories; the journal advances a phase only after its
//! renames are durable. Recovery repeats the current phase: a file is
//! accepted as moved only when it is at its destination, so a lost rename is
//! caught rather than mispairing a database with the wrong key.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::error::FondError;

/// The files that make up a vault generation.
const FILES: [&str; 4] = ["vault.db", "vault.db-wal", "vault.db-shm", "key-id"];
const JOURNAL: &str = "restore-switch.json";

/// What recovery found.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum VaultSwitchStateDto {
    /// No switch was in progress.
    Idle,
    /// An interrupted switch was finished.
    Completed,
    /// The switch can't be completed safely; nothing was deleted.
    Failed { message: String },
}

fn fail(message: impl Into<String>) -> FondError {
    FondError::Internal {
        message: message.into(),
    }
}

/// A plain folder name (no separators, not `.`/`..`).
fn check_name(name: &str) -> Result<(), FondError> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\\') {
        return Err(fail("invalid folder name"));
    }
    Ok(())
}

/// Make a file's or directory's contents durable (`F_FULLFSYNC` on Apple).
fn full_sync(path: &Path) -> Result<(), FondError> {
    let file = File::open(path).map_err(|e| fail(format!("sync failed: {e}")))?;
    #[cfg(target_vendor = "apple")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: a valid open descriptor; F_FULLFSYNC takes no argument.
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC) } == 0 {
            return Ok(());
        }
    }
    file.sync_all()
        .map_err(|e| fail(format!("sync failed: {e}")))
}

fn read_key_id(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn write_journal(dir: &Path, journal: &Value) -> Result<(), FondError> {
    let tmp = dir.join(format!("{JOURNAL}.tmp"));
    let _ = fs::remove_file(&tmp);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| fail(format!("can't write the switch journal: {e}")))?;
    f.write_all(&serde_json::to_vec(journal).map_err(|_| fail("journal"))?)
        .map_err(|e| fail(format!("can't write the switch journal: {e}")))?;
    drop(f);
    full_sync(&tmp)?;
    fs::rename(&tmp, dir.join(JOURNAL))
        .map_err(|e| fail(format!("can't write the switch journal: {e}")))?;
    full_sync(dir)
}

fn rename_synced(from: &Path, to: &Path) -> Result<(), FondError> {
    fs::rename(from, to).map_err(|e| fail(format!("can't move a library file: {e}")))?;
    if let Some(p) = from.parent() {
        full_sync(p)?;
    }
    if let Some(p) = to.parent() {
        full_sync(p)?;
    }
    Ok(())
}

/// Start replacing the vault in `dir` with the one in `dir/staging`, moving
/// the current one (if any) into `dir/aside`. Every handle on both vaults
/// must be closed. Runs to completion unless interrupted; a later
/// [`recover_vault_switch`] finishes it.
#[uniffi::export]
pub fn begin_vault_switch(
    dir: String,
    staging: String,
    aside: String,
    new_key_id: String,
    old_key_id: Option<String>,
) -> Result<(), FondError> {
    begin(
        Path::new(&dir),
        &staging,
        &aside,
        &new_key_id,
        old_key_id.as_deref(),
        &mut None,
    )
}

/// Finish a switch that was interrupted (call before opening the vault).
#[uniffi::export]
pub fn recover_vault_switch(dir: String) -> VaultSwitchStateDto {
    recover(Path::new(&dir), &mut None)
}

pub(crate) fn begin(
    dir: &Path,
    staging: &str,
    aside: &str,
    new_key: &str,
    old_key: Option<&str>,
    budget: &mut Option<usize>,
) -> Result<(), FondError> {
    check_name(staging)?;
    check_name(aside)?;
    if dir.join(JOURNAL).exists() {
        return Err(fail("a library switch is already in progress"));
    }
    let staged_dir = dir.join(staging);
    let staged: Vec<&str> = FILES
        .iter()
        .copied()
        .filter(|f| staged_dir.join(f).exists())
        .collect();
    if !staged.contains(&"vault.db")
        || read_key_id(&staged_dir.join("key-id")).as_deref() != Some(new_key)
    {
        return Err(fail("the new library is incomplete"));
    }
    let current: Vec<&str> = FILES
        .iter()
        .copied()
        .filter(|f| dir.join(f).exists())
        .collect();
    if current.contains(&"vault.db") {
        if read_key_id(&dir.join("key-id")).as_deref() != old_key || old_key.is_none() {
            return Err(fail("the current library's key doesn't match"));
        }
    } else if !current.is_empty() && old_key.is_some() {
        return Err(fail("the current library is incomplete"));
    }
    // Everything the switch will move is durable first.
    for f in &staged {
        full_sync(&staged_dir.join(f))?;
    }
    full_sync(&staged_dir)?;
    for f in &current {
        full_sync(&dir.join(f))?;
    }
    let aside_dir = dir.join(aside);
    fs::create_dir(&aside_dir).map_err(|e| fail(format!("can't set the library aside: {e}")))?;
    full_sync(&aside_dir)?;
    full_sync(dir)?;
    write_journal(
        dir,
        &json!({
            "version": 1,
            "phase": "aside",
            "staging": staging,
            "aside": aside,
            "new_key": new_key,
            "old_key": old_key,
            "current": current,
            "staged": staged,
        }),
    )?;
    run(dir, budget)
}

pub(crate) fn recover(dir: &Path, budget: &mut Option<usize>) -> VaultSwitchStateDto {
    if !dir.join(JOURNAL).exists() {
        return VaultSwitchStateDto::Idle;
    }
    match run(dir, budget) {
        Ok(()) => VaultSwitchStateDto::Completed,
        Err(e) => VaultSwitchStateDto::Failed {
            message: e.to_string(),
        },
    }
}

/// Test hook: stop with an error after `budget` steps.
fn step(budget: &mut Option<usize>) -> Result<(), FondError> {
    if let Some(n) = budget {
        if *n == 0 {
            return Err(fail("interrupted (test)"));
        }
        *n -= 1;
    }
    Ok(())
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn run(dir: &Path, budget: &mut Option<usize>) -> Result<(), FondError> {
    let raw = fs::read(dir.join(JOURNAL))
        .map_err(|e| fail(format!("can't read the switch journal: {e}")))?;
    let mut journal: Value =
        serde_json::from_slice(&raw).map_err(|_| fail("the switch journal is damaged"))?;
    let get = |k: &str| journal[k].as_str().map(str::to_string);
    let (staging, aside) = (
        get("staging").ok_or_else(|| fail("the switch journal is damaged"))?,
        get("aside").ok_or_else(|| fail("the switch journal is damaged"))?,
    );
    check_name(&staging)?;
    check_name(&aside)?;
    let new_key = get("new_key").ok_or_else(|| fail("the switch journal is damaged"))?;
    let old_key = get("old_key");
    let current = strings(&journal["current"]);
    let staged = strings(&journal["staged"]);
    if current
        .iter()
        .chain(staged.iter())
        .any(|f| !FILES.contains(&f.as_str()))
    {
        return Err(fail("the switch journal is damaged"));
    }
    let (staged_dir, aside_dir) = (dir.join(&staging), dir.join(&aside));

    if journal["phase"] == "aside" {
        for f in &current {
            step(budget)?;
            let (from, to) = (dir.join(f), aside_dir.join(f));
            match (from.exists(), to.exists()) {
                (true, false) => rename_synced(&from, &to)?,
                (false, true) => {}
                _ => return Err(fail("a library file is missing or in two places")),
            }
        }
        full_sync(&aside_dir)?;
        full_sync(dir)?;
        step(budget)?;
        journal["phase"] = json!("up");
        write_journal(dir, &journal)?;
    }
    if journal["phase"] != "up" {
        return Err(fail("the switch journal is damaged"));
    }
    for f in &staged {
        step(budget)?;
        let (from, to) = (staged_dir.join(f), dir.join(f));
        match (from.exists(), to.exists()) {
            (true, false) => rename_synced(&from, &to)?,
            (false, true) => {}
            _ => return Err(fail("a library file is missing or in two places")),
        }
    }
    // Renames recovery found already done may not be durable yet: sync every
    // directory the switch touched before the journal can go.
    full_sync(&staged_dir)?;
    full_sync(&aside_dir)?;
    full_sync(dir)?;
    // Both generations are whole and paired with their keys.
    if !dir.join("vault.db").exists()
        || read_key_id(&dir.join("key-id")).as_deref() != Some(new_key.as_str())
    {
        return Err(fail("the new library isn't in place"));
    }
    if current.iter().any(|f| f == "vault.db")
        && (!aside_dir.join("vault.db").exists()
            || read_key_id(&aside_dir.join("key-id")).as_deref() != old_key.as_deref())
    {
        return Err(fail("the set-aside library isn't complete"));
    }
    step(budget)?;
    fs::remove_file(dir.join(JOURNAL))
        .map_err(|e| fail(format!("can't finish the switch: {e}")))?;
    full_sync(dir)?;
    let _ = fs::remove_dir(&staged_dir);
    if current.is_empty() {
        let _ = fs::remove_dir(&aside_dir);
    }
    Ok(())
}

/// Files of a vault generation that exist in `dir`.
#[cfg(test)]
fn inventory(dir: &Path) -> Vec<PathBuf> {
    FILES
        .iter()
        .map(|f| dir.join(f))
        .filter(|p| p.exists())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(with_current: bool) -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        if with_current {
            fs::write(d.join("vault.db"), b"old db").unwrap();
            fs::write(d.join("vault.db-wal"), b"old wal").unwrap();
            fs::write(d.join("key-id"), b"old-key").unwrap();
        }
        fs::create_dir(d.join("staging-1")).unwrap();
        fs::write(d.join("staging-1/vault.db"), b"new db").unwrap();
        fs::write(d.join("staging-1/key-id"), b"new-key").unwrap();
        t
    }

    fn assert_done(d: &Path, with_current: bool) {
        assert_eq!(fs::read(d.join("vault.db")).unwrap(), b"new db");
        assert_eq!(fs::read(d.join("key-id")).unwrap(), b"new-key");
        assert!(
            !d.join("vault.db-wal").exists(),
            "the old WAL never pairs with the new db"
        );
        assert!(!d.join(JOURNAL).exists());
        assert!(!d.join("staging-1").exists());
        if with_current {
            assert_eq!(fs::read(d.join("aside-1/vault.db")).unwrap(), b"old db");
            assert_eq!(
                fs::read(d.join("aside-1/vault.db-wal")).unwrap(),
                b"old wal"
            );
            assert_eq!(fs::read(d.join("aside-1/key-id")).unwrap(), b"old-key");
        }
    }

    #[test]
    fn a_switch_moves_both_generations_whole() {
        for with_current in [true, false] {
            let t = setup(with_current);
            let old = with_current.then_some("old-key");
            begin(t.path(), "staging-1", "aside-1", "new-key", old, &mut None).unwrap();
            assert_done(t.path(), with_current);
            assert_eq!(recover(t.path(), &mut None), VaultSwitchStateDto::Idle);
        }
    }

    #[test]
    fn a_switch_interrupted_at_any_step_completes_on_recovery() {
        for stop in 0..10 {
            let t = setup(true);
            let r = begin(
                t.path(),
                "staging-1",
                "aside-1",
                "new-key",
                Some("old-key"),
                &mut Some(stop),
            );
            if r.is_ok() {
                assert_done(t.path(), true);
                continue;
            }
            // Interrupted again during recovery, then finished.
            let _ = recover(t.path(), &mut Some(1));
            assert_eq!(recover(t.path(), &mut None), VaultSwitchStateDto::Completed);
            assert_done(t.path(), true);
        }
    }

    #[test]
    fn a_lost_rename_is_caught_not_mispaired() {
        let t = setup(true);
        let d = t.path();
        // Stop right after the journal moved to `up`.
        let _ = begin(
            d,
            "staging-1",
            "aside-1",
            "new-key",
            Some("old-key"),
            &mut Some(4),
        );
        let journal: Value = serde_json::from_slice(&fs::read(d.join(JOURNAL)).unwrap()).unwrap();
        assert_eq!(journal["phase"], "up");
        // A power loss undid the set-aside of the old database.
        fs::rename(d.join("aside-1/vault.db"), d.join("vault.db")).unwrap();
        assert!(matches!(
            recover(d, &mut None),
            VaultSwitchStateDto::Failed { .. }
        ));
        // Nothing was deleted.
        assert_eq!(fs::read(d.join("vault.db")).unwrap(), b"old db");
        assert_eq!(fs::read(d.join("staging-1/vault.db")).unwrap(), b"new db");
        assert!(d.join(JOURNAL).exists());
    }

    #[test]
    fn a_mismatched_or_incomplete_library_is_refused_before_anything_moves() {
        let t = setup(true);
        assert!(
            begin(
                t.path(),
                "staging-1",
                "aside-1",
                "new-key",
                Some("other"),
                &mut None
            )
            .is_err()
        );
        assert!(
            begin(
                t.path(),
                "staging-1",
                "aside-1",
                "wrong",
                Some("old-key"),
                &mut None
            )
            .is_err()
        );
        assert!(
            begin(
                t.path(),
                "../x",
                "aside-1",
                "new-key",
                Some("old-key"),
                &mut None
            )
            .is_err()
        );
        assert_eq!(inventory(t.path()).len(), 3);
        assert!(!t.path().join(JOURNAL).exists());
    }
}
