//! `computer.db`, the vault directories, and the adoption of an old `vault.db`.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use tempfile::TempDir;
use voult_core::VaultId;
use voult_core::crypto::{Key, PasswordRecord};
use voult_core::frame::Frame;
use voult_core::ops::{Op, Value};
use voult_core::testkit::{identity, recovery_secret};
use voult_core::vault::Vault;
use voult_store::{
    ApprovedBrowser, Computer, LocalKeys, NewVault, Store, StoreError, adopt, delete_vault_dir,
    vault_dir, vault_dirs,
};

const PASSWORD: &str = "correct horse";

fn temp() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("voult");
    (dir, data)
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn id(n: u8) -> VaultId {
    VaultId([n; 32])
}

fn rows(computer: &Computer) -> Vec<(VaultId, String, u64)> {
    let vaults = computer.vaults().unwrap();
    vaults
        .into_iter()
        .map(|v| (v.id, v.name, v.added_ms))
        .collect()
}

fn browser(id: &str, name: &str, at: u64) -> ApprovedBrowser {
    ApprovedBrowser {
        id: id.to_owned(),
        secret_hash: [3; 32],
        name: name.to_owned(),
        approved_ms: at,
    }
}

fn names(computer: &Computer) -> Vec<String> {
    let browsers = computer.browsers().unwrap();
    browsers.into_iter().map(|b| b.name).collect()
}

/// A new vault written to `dir`; returns its id, its keys and more frames that
/// are not stored yet.
fn vault(dir: &Path) -> (Store, VaultId, LocalKeys, Vec<Frame>) {
    let password = PasswordRecord::cheap(PASSWORD);
    let secret = recovery_secret(0);
    let device = identity(0);
    let (mut vault, frames) = Vault::create(
        "Test",
        "this one",
        password.clone(),
        &secret,
        device.clone(),
        1,
    )
    .unwrap();
    let keys = LocalKeys {
        root: Key::random(),
        device,
    };
    let store = Store::create(
        dir,
        &NewVault {
            vault_id: vault.id(),
            keys: &keys,
            password: &password,
            recovery: &secret.keys().pubs(),
            frames: &frames,
        },
    )
    .unwrap();
    let op = Op::VaultSet {
        key: "name".to_owned(),
        value: Value::Text("renamed".to_owned()),
    };
    let more = vault.apply(vec![op], 2).unwrap();
    (store, vault.id(), keys, more)
}

fn frame_count(store: &Store) -> usize {
    1 + store.frames().unwrap().1.len()
}

// -- computer.db ------------------------------------------------------------

#[test]
fn there_is_no_computer_until_one_is_made() {
    let (_dir, data) = temp();
    assert!(Computer::open(&data).unwrap().is_none());
    assert!(!data.exists());
    assert!(vault_dirs(&data).unwrap().is_empty());
    assert!(!data.exists());
}

#[test]
fn the_vault_list_is_kept_and_a_rename_keeps_when_it_was_added() {
    let (_dir, data) = temp();
    let mut computer = Computer::create(&data).unwrap();
    assert!(rows(&computer).is_empty());
    computer.put_vault(id(2), "Work", 20).unwrap();
    computer.put_vault(id(3), "Family", 10).unwrap();
    computer.put_vault(id(1), "Personal", 20).unwrap();
    computer.put_vault(id(2), "Office", 99).unwrap();
    let expected = vec![
        (id(3), "Family".to_owned(), 10),
        (id(1), "Personal".to_owned(), 20),
        (id(2), "Office".to_owned(), 20),
    ];
    assert_eq!(rows(&computer), expected);
    computer.put_state("selected", &id(2).0).unwrap();
    drop(computer);

    let mut computer = Computer::open(&data).unwrap().unwrap();
    assert_eq!(rows(&computer), expected);
    assert_eq!(computer.state("selected").unwrap(), Some(id(2).0));
    assert_eq!(computer.state::<u32>("settings").unwrap(), None);
    computer.forget_vault(id(3)).unwrap();
    computer.forget_vault(id(9)).unwrap();
    assert_eq!(rows(&computer).len(), 2);
}

#[test]
fn approved_browsers() {
    let (_dir, data) = temp();
    let mut computer = Computer::create(&data).unwrap();
    assert!(computer.browsers().unwrap().is_empty());
    computer.approve_browser(&browser("b", "Brave", 2)).unwrap();
    computer
        .approve_browser(&browser("a", "Chrome", 4))
        .unwrap();
    computer
        .approve_browser(&browser("b", "Chromium", 3))
        .unwrap();
    assert_eq!(names(&computer), ["Chromium", "Chrome"]); // oldest approval first
    assert_eq!(computer.browsers().unwrap()[0].secret_hash, [3; 32]);
    computer.remove_browser("a").unwrap();
    computer.remove_browser("missing").unwrap();
    assert_eq!(names(&computer), ["Chromium"]);
}

#[test]
fn only_one_computer_file_is_made_and_only_the_user_reads_it() {
    let (_dir, data) = temp();
    fs::create_dir(&data).unwrap();
    fs::set_permissions(&data, fs::Permissions::from_mode(0o755)).unwrap();
    // What an interrupted creation left.
    fs::write(data.join("computer.db.tmp"), b"half").unwrap();
    let mut computer = Computer::create(&data).unwrap();
    assert!(matches!(
        Computer::create(&data),
        Err(StoreError::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists
    ));
    computer.put_vault(id(1), "Personal", 1).unwrap();
    assert_eq!(mode(&data), 0o700);
    for name in ["computer.db", "computer.db-wal", "computer.db-shm"] {
        assert_eq!(mode(&data.join(name)), 0o600, "{name}");
    }
    assert!(!data.join("computer.db.tmp").exists());

    fs::set_permissions(data.join("computer.db"), fs::Permissions::from_mode(0o644)).unwrap();
    drop(computer);
    Computer::open(&data).unwrap().unwrap();
    assert_eq!(mode(&data.join("computer.db")), 0o600);
}

#[test]
fn an_unreadable_computer_file_is_set_aside() {
    let (_dir, data) = temp();
    let path = data.join("computer.db");
    let aside = data.join("computer.db.damaged");
    let damage = |sql: &str| {
        let mut computer = match Computer::open(&data).unwrap() {
            Some(computer) => computer,
            None => Computer::create(&data).unwrap(),
        };
        computer.put_vault(id(1), "Personal", 1).unwrap();
        computer
            .approve_browser(&browser("a", "Chrome", 1))
            .unwrap();
        drop(computer);
        Connection::open(&path).unwrap().execute_batch(sql).unwrap();
        assert!(Computer::open(&data).unwrap().is_none(), "{sql}");
        assert!(!path.exists() && aside.exists(), "{sql}");
    };
    damage("DROP TABLE vaults");
    damage("DROP TABLE local");
    damage("UPDATE vaults SET id = x'00'");
    damage("UPDATE browsers SET secret_hash = x'00'");
    damage("UPDATE vaults SET name = x'ff'");

    // Junk and an empty file, each replacing the older copy.
    let junk = b"not a database, but long enough to be one";
    fs::write(&path, junk).unwrap();
    assert!(Computer::open(&data).unwrap().is_none());
    assert_eq!(fs::read(&aside).unwrap(), junk);
    // Opening an empty file gives it a header, so only that it moved is checked.
    fs::write(&path, b"").unwrap();
    assert!(Computer::open(&data).unwrap().is_none());
    assert!(!path.exists());
    assert_ne!(fs::read(&aside).unwrap(), junk);
    // A new one can be made, and removing it takes the damaged copy along.
    Computer::create(&data).unwrap().delete().unwrap();
    assert_eq!(fs::read_dir(&data).unwrap().count(), 0);
}

#[test]
fn delete_leaves_no_trace() {
    let (_dir, data) = temp();
    let mut computer = Computer::create(&data).unwrap();
    computer.put_vault(id(1), "Personal", 1).unwrap();
    computer.delete().unwrap();
    assert_eq!(fs::read_dir(&data).unwrap().count(), 0);
    assert!(Computer::open(&data).unwrap().is_none());
}

// -- vault directories -------------------------------------------------------

#[test]
fn vault_dirs_finds_vaults_and_removes_what_was_never_finished() {
    let (dir, data) = temp();
    let make = |n: u8, files: &[&str]| {
        let at = vault_dir(&data, id(n));
        fs::create_dir_all(&at).unwrap();
        for file in files {
            fs::write(at.join(file), b"x").unwrap();
        }
        at
    };
    let second = make(2, &["vault.db"]);
    let first = make(1, &["vault.db", "vault.db-wal"]);
    let empty = make(3, &[]);
    let half = make(4, &["vault.db.tmp", "vault.db.tmp-journal", "vault.db-wal"]);
    let foreign = make(5, &["notes.txt", "vault.db.tmp"]);
    // Not names `vault_dir` writes, so none of Voult's business.
    let upper = data
        .join("vaults")
        .join(id(0xab).to_string().to_uppercase());
    let other = data.join("vaults/backup");
    fs::create_dir(&upper).unwrap();
    fs::create_dir(&other).unwrap();
    let file = data.join("vaults").join(id(6).to_string());
    fs::write(&file, b"x").unwrap();
    let elsewhere = dir.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::write(elsewhere.join("vault.db.tmp"), b"x").unwrap();
    let link = vault_dir(&data, id(7));
    symlink(&elsewhere, &link).unwrap();

    assert_eq!(vault_dirs(&data).unwrap(), [id(1), id(2)]);
    assert!(first.join("vault.db-wal").exists() && second.exists());
    assert!(!empty.exists() && !half.exists());
    assert!(foreign.join("notes.txt").exists());
    assert!(!foreign.join("vault.db.tmp").exists());
    assert!(upper.exists() && other.exists() && file.exists());
    assert!(elsewhere.join("vault.db.tmp").exists() && link.exists());
}

#[test]
fn delete_vault_dir_takes_only_voults_own_files() {
    let (_dir, data) = temp();
    let (one, two) = (vault_dir(&data, id(1)), vault_dir(&data, id(2)));
    for dir in [&one, &two] {
        fs::create_dir_all(dir).unwrap();
        for name in ["vault.db", "vault.db-wal", "vault.db-shm", "vault.db.tmp"] {
            fs::write(dir.join(name), b"x").unwrap();
        }
    }
    fs::write(one.join("keep.txt"), b"mine").unwrap();
    delete_vault_dir(&data, id(1)).unwrap();
    let left: Vec<_> = fs::read_dir(&one)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["keep.txt"]);
    // Removing one that is not there is not an error.
    delete_vault_dir(&data, id(9)).unwrap();
    delete_vault_dir(&data, id(2)).unwrap();
    assert!(!two.exists() && data.join("vaults").exists());
    fs::remove_file(one.join("keep.txt")).unwrap();
    delete_vault_dir(&data, id(1)).unwrap();
    assert!(!data.join("vaults").exists() && data.exists());
}

#[test]
fn each_vault_has_a_private_directory_of_its_own() {
    let (_dir, data) = temp();
    let at = vault_dir(&data, id(0xab));
    assert_eq!(at, data.join("vaults").join("ab".repeat(32)));
    let dir = vault_dir(&data, id(1));
    let (store, ..) = vault(&dir);
    drop(store);
    for path in [&data, &data.join("vaults"), &dir] {
        assert_eq!(mode(path), 0o700, "{}", path.display());
    }
    assert_eq!(mode(&dir.join("vault.db")), 0o600);
    assert_eq!(vault_dirs(&data).unwrap(), [id(1)]);
}

#[test]
fn an_empty_vaults_directory_does_not_stay() {
    let (_dir, data) = temp();
    fs::create_dir_all(data.join("vaults")).unwrap();
    assert!(vault_dirs(&data).unwrap().is_empty());
    assert!(!data.join("vaults").exists() && data.exists());
}

#[test]
fn a_removal_cut_short_of_the_only_vault_is_finished() {
    let (_dir, data) = temp();
    let dir = vault_dir(&data, id(1));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("vault.db-wal"), b"x").unwrap();
    assert!(vault_dirs(&data).unwrap().is_empty());
    assert!(!data.join("vaults").exists() && data.exists());
    assert!(vault_dirs(&data).unwrap().is_empty());
}

// -- adoption ----------------------------------------------------------------

/// A data directory as the version with one vault left it: `vault.db` at the
/// top, with the settings and the `browsers` table in it.
struct Old {
    _dir: TempDir,
    data: PathBuf,
    id: VaultId,
    keys: LocalKeys,
    frames: usize,
}

const SETTINGS: &[u8] = &[1, 15, 30, 1];

fn old() -> Old {
    let (dir, data) = temp();
    let (mut store, id, keys, more) = vault(&data);
    store.append(&more).unwrap();
    let frames = frame_count(&store);
    drop(store);
    let db = Connection::open(data.join("vault.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE browsers (
             id TEXT NOT NULL PRIMARY KEY,
             secret_hash BLOB NOT NULL,
             name TEXT NOT NULL,
             approved_ms INTEGER NOT NULL
         );
         INSERT INTO browsers VALUES ('a', zeroblob(32), 'Chrome', 5);
         INSERT INTO browsers VALUES ('b', zeroblob(32), 'Brave', 2);",
    )
    .unwrap();
    db.execute(
        "INSERT INTO local (key, value) VALUES ('state/settings', ?1)",
        [SETTINGS],
    )
    .unwrap();
    Old {
        _dir: dir,
        data,
        id,
        keys,
        frames,
    }
}

impl Old {
    /// Everything is where it belongs, and nothing was lost.
    fn assert_adopted(&self) {
        let data = &self.data;
        for name in ["vault.db", "vault.db-wal", "vault.db-shm", "vault.db.tmp"] {
            assert!(!data.join(name).exists(), "{name}");
        }
        assert_eq!(vault_dirs(data).unwrap(), [self.id]);
        let store = Store::open(&vault_dir(data, self.id)).unwrap().unwrap();
        assert_eq!(store.vault_id().unwrap(), self.id);
        assert_eq!(frame_count(&store), self.frames);
        let opened = store.unlock(PASSWORD).unwrap();
        assert_eq!(opened.device.pubs().id(), self.keys.device.pubs().id());

        let computer = Computer::open(data).unwrap().unwrap();
        assert_eq!(names(&computer), ["Brave", "Chrome"]);
        assert_eq!(rows(&computer).len(), 1);
        assert_eq!(rows(&computer)[0].0, self.id);
        assert_eq!(rows(&computer)[0].1, "Vault");
        assert_eq!(computer.state("selected").unwrap(), Some(self.id.0));
        let db = Connection::open(data.join("computer.db")).unwrap();
        let settings: Vec<u8> = db
            .query_row(
                "SELECT value FROM local WHERE key = 'state/settings'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(settings, SETTINGS);
    }
}

#[test]
fn an_old_vault_moves_with_its_browsers_settings_and_history() {
    let old = old();
    assert_eq!(adopt(&old.data, 7).unwrap(), Some(old.id));
    old.assert_adopted();
    let computer = Computer::open(&old.data).unwrap().unwrap();
    assert_eq!(rows(&computer)[0].2, 7);
    drop(computer);
    // Again, and again: nothing more to do.
    assert_eq!(adopt(&old.data, 8).unwrap(), None);
    assert_eq!(adopt(&old.data, 9).unwrap(), None);
    old.assert_adopted();
}

#[test]
fn there_is_nothing_to_adopt_on_a_new_computer() {
    let (_dir, data) = temp();
    assert_eq!(adopt(&data, 1).unwrap(), None);
    assert!(!data.exists());
    // An interrupted creation of the old kind is cleared away.
    fs::create_dir(&data).unwrap();
    fs::write(data.join("vault.db.tmp"), b"half").unwrap();
    assert_eq!(adopt(&data, 1).unwrap(), None);
    assert_eq!(fs::read_dir(&data).unwrap().count(), 0);
}

#[test]
fn a_crash_between_any_two_steps_is_finished_the_next_time() {
    // While computer.db was being made.
    let a = old();
    fs::write(a.data.join("computer.db.tmp"), b"half").unwrap();
    // After it was made, with nothing in it.
    let b = old();
    drop(Computer::create(&b.data).unwrap());
    // With some of the browsers copied.
    let c = old();
    let mut computer = Computer::create(&c.data).unwrap();
    computer
        .approve_browser(&ApprovedBrowser {
            secret_hash: [0; 32],
            ..browser("a", "Chrome", 5)
        })
        .unwrap();
    drop(computer);
    // With everything copied and the target directory made, not yet renamed. A
    // log lying at the target belongs to nothing and must not be replayed.
    let d = old();
    let mut computer = Computer::create(&d.data).unwrap();
    computer.put_vault(d.id, "Vault", 3).unwrap();
    computer.put_state("selected", &d.id.0).unwrap();
    drop(computer);
    fs::create_dir_all(vault_dir(&d.data, d.id)).unwrap();
    fs::write(vault_dir(&d.data, d.id).join("vault.db-wal"), [7; 4096]).unwrap();

    for old in [a, b, c, d] {
        assert_eq!(adopt(&old.data, 1).unwrap(), Some(old.id));
        old.assert_adopted();
    }
}

#[test]
fn what_a_killed_daemon_left_in_the_log_moves_too() {
    let mut old = old();
    // A copy taken while a connection is open: the last write is only in the
    // log, as after a crash.
    let db = Connection::open(old.data.join("vault.db")).unwrap();
    db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
        .unwrap();
    db.execute("INSERT INTO local VALUES ('state/late', x'01')", [])
        .unwrap();
    let (_other, data) = temp();
    fs::create_dir(&data).unwrap();
    for name in ["vault.db", "vault.db-wal"] {
        fs::copy(old.data.join(name), data.join(name)).unwrap();
    }
    assert!(fs::metadata(data.join("vault.db-wal")).unwrap().len() > 0);
    drop(db);
    old.data = data;

    assert_eq!(adopt(&old.data, 1).unwrap(), Some(old.id));
    old.assert_adopted();
    let store = Store::open(&vault_dir(&old.data, old.id)).unwrap().unwrap();
    assert_eq!(store.state::<u8>("late").unwrap(), Some(1));
}

#[test]
fn an_existing_target_means_nothing_changes() {
    let old = old();
    let target = vault_dir(&old.data, old.id);
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("vault.db"), b"another").unwrap();
    let before = fs::read(old.data.join("vault.db")).unwrap();
    assert!(adopt(&old.data, 1).is_err());
    assert_eq!(fs::read(old.data.join("vault.db")).unwrap(), before);
    assert_eq!(fs::read(target.join("vault.db")).unwrap(), b"another");
    assert!(!old.data.join("computer.db").exists());
}

#[test]
fn a_log_that_cannot_be_emptied_keeps_the_vault_where_it_is() {
    let old = old();
    let path = old.data.join("vault.db");
    // A reader in the middle of a transaction keeps the log from being moved
    // into the file.
    let writer = Connection::open(&path).unwrap();
    writer
        .query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
        .unwrap();
    let reader = Connection::open(&path).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    reader
        .query_row("SELECT count(*) FROM frames", [], |_| Ok(()))
        .unwrap();
    writer
        .execute("INSERT INTO local VALUES ('state/late', x'01')", [])
        .unwrap();

    assert!(adopt(&old.data, 1).is_err());
    assert!(path.exists());
    assert!(!vault_dir(&old.data, old.id).join("vault.db").exists());

    drop(reader);
    drop(writer);
    assert_eq!(adopt(&old.data, 2).unwrap(), Some(old.id));
    old.assert_adopted();
}
