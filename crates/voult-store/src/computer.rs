//! What belongs to this computer and not to one vault: `<data>/computer.db`
//! (the vault list, settings, the selection and approved browsers), and where
//! each vault's own directory is.
//!
//! The directories are the truth about which vaults exist. `computer.db` only
//! labels them, so losing it costs names, settings and browser approvals, and
//! never a vault.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use logger::Metadata;
use rusqlite::{Connection, ErrorCode};
use serde::{Serialize, de::DeserializeOwned};
use voult_core::VaultId;

use crate::{LOG, StoreError, browsers, db, local};

/// An unreadable `computer.db` is kept under this name, for a person to look at.
const DAMAGED_FILE: &str = "computer.db.damaged";
const VAULTS_DIR: &str = "vaults";

pub struct VaultRow {
    pub id: VaultId,
    /// Readable on this computer only. Never log it.
    pub name: String,
    pub added_ms: u64,
}

/// `<data>/computer.db`.
pub struct Computer {
    pub(crate) db: Connection,
    dir: PathBuf,
}

impl Computer {
    /// `Ok(None)` when there is no file. An unreadable one is set aside as
    /// `computer.db.damaged` (replacing an older one), and `Ok(None)` returned.
    pub fn open(data: &Path) -> Result<Option<Self>, StoreError> {
        let _lock = match db::lock(data) {
            Ok(lock) => lock,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        db::remove_leftovers(data, db::COMPUTER_TMP)?;
        let path = data.join(db::COMPUTER_FILE);
        if !path.try_exists()? {
            return Ok(None);
        }
        db::restrict(data, &path)?;
        let opened = db::connect(&path).and_then(|db| {
            let computer = Self {
                db,
                dir: data.to_owned(),
            };
            computer.check()?;
            Ok(computer)
        });
        match opened {
            Ok(computer) => {
                // A replaced or forgotten name must not linger in the log.
                computer.checkpoint();
                Ok(Some(computer))
            }
            Err(error) if unreadable(&error) => {
                LOG.error(
                    "computer.db cannot be read; setting it aside",
                    logger::metadata! { "error" => error.to_string() },
                );
                // The log goes with the file it belonged to: replayed onto a
                // new database it would damage that one too.
                fs::rename(&path, data.join(DAMAGED_FILE))?;
                db::remove_sidecars(&path)?;
                db::sync(data)?;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Makes the data directory, readable by this user only, and the file.
    /// Fails if the file is there.
    pub fn create(data: &Path) -> Result<Self, StoreError> {
        db::prepare_dir(data)?;
        let _lock = db::lock(data)?;
        let path = data.join(db::COMPUTER_FILE);
        if path.try_exists()? {
            return Err(io::Error::from(ErrorKind::AlreadyExists).into());
        }
        db::remove_leftovers(data, db::COMPUTER_TMP)?;

        // Under a temporary name first, so that a half-made file is never found.
        let mut cleanup = db::Cleanup::new(data.join(db::COMPUTER_TMP));
        db::create_private(cleanup.path())?;
        let mut new = db::connect_new(cleanup.path())?;
        let tx = new.transaction()?;
        tx.execute_batch(db::COMPUTER_SCHEMA)?;
        tx.commit()?;
        new.close().map_err(|(_, e)| e)?;
        db::sync(cleanup.path())?;
        db::remove_sidecars(&path)?;
        fs::rename(cleanup.path(), &path)?;
        cleanup.renamed_to(path.clone());
        db::sync(data)?;

        let computer = Self {
            db: db::connect(&path)?,
            dir: data.to_owned(),
        };
        cleanup.keep();
        LOG.log("computer.db created", Metadata::new());
        Ok(computer)
    }

    /// Removes the file, so that a computer without vaults keeps no trace.
    pub fn delete(self) -> Result<(), StoreError> {
        let Self { db, dir } = self;
        db.close().map_err(|(_, e)| e)?;
        let _lock = db::lock(&dir)?;
        let path = dir.join(db::COMPUTER_FILE);
        db::remove(&path)?;
        db::remove_sidecars(&path)?;
        // An old damaged copy holds vault names too.
        db::remove(&dir.join(DAMAGED_FILE))?;
        db::remove_leftovers(&dir, db::COMPUTER_TMP)?;
        db::sync(&dir)?;
        LOG.log("computer.db removed", Metadata::new());
        Ok(())
    }

    /// In the order vaults were added.
    pub fn vaults(&self) -> Result<Vec<VaultRow>, StoreError> {
        let damaged = || StoreError::Damaged("a vault entry cannot be read");
        let mut statement = self
            .db
            .prepare("SELECT id, name, added_ms FROM vaults ORDER BY added_ms, id")?;
        let mut rows = statement.query([])?;
        let mut vaults = Vec::new();
        while let Some(row) = rows.next()? {
            let id: Vec<u8> = row.get(0)?;
            vaults.push(VaultRow {
                id: VaultId(id.try_into().map_err(|_| damaged())?),
                name: row.get(1)?,
                added_ms: u64::try_from(row.get::<_, i64>(2)?).map_err(|_| damaged())?,
            });
        }
        Ok(vaults)
    }

    /// Adds the vault, or renames it, which keeps when it was added.
    pub fn put_vault(&mut self, id: VaultId, name: &str, now_ms: u64) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT INTO vaults (id, name, added_ms) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name",
            (id.0, name, i64::try_from(now_ms).unwrap_or(i64::MAX)),
        )?;
        self.checkpoint();
        Ok(())
    }

    /// Forgetting one that is not there is not an error.
    pub fn forget_vault(&mut self, id: VaultId) -> Result<(), StoreError> {
        self.db
            .execute("DELETE FROM vaults WHERE id = ?1", [id.0])?;
        self.checkpoint();
        Ok(())
    }

    /// Plain local state: settings and the selection. Never vault content.
    pub fn put_state<T: Serialize>(&mut self, name: &str, value: &T) -> Result<(), StoreError> {
        let bytes = postcard::to_allocvec(value)
            .map_err(|_| StoreError::Damaged("a setting could not be encoded"))?;
        local::put(&self.db, &format!("state/{name}"), &bytes)
    }

    pub fn state<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, StoreError> {
        local::get(&self.db, &format!("state/{name}"))?
            .map(|bytes| {
                postcard::from_bytes(&bytes)
                    .map_err(|_| StoreError::Damaged("a setting could not be read"))
            })
            .transpose()
    }

    /// Reads everything once, so that damage shows at the start.
    fn check(&self) -> Result<(), StoreError> {
        let ok: String = self
            .db
            .query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        if ok != "ok" {
            return Err(StoreError::Damaged("computer.db fails its check"));
        }
        self.vaults()?;
        browsers::read(&self.db)?;
        local::get(&self.db, "")?;
        Ok(())
    }

    fn checkpoint(&self) {
        let done = self
            .db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                row.get::<_, i64>(0)
            });
        if !matches!(done, Ok(0)) {
            LOG.warn("checkpoint of computer.db failed", Metadata::new());
        }
    }
}

/// Whether the file itself is at fault. A full disk or a locked file is not a
/// reason to set it aside.
fn unreadable(error: &StoreError) -> bool {
    match error {
        StoreError::Damaged(_) => true,
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(failure, _)) => matches!(
            failure.code,
            // `Unknown` is a plain SQL error, such as a missing table.
            ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt | ErrorCode::Unknown
        ),
        // A value of the wrong type.
        StoreError::Sqlite(
            rusqlite::Error::InvalidColumnType(..)
            | rusqlite::Error::FromSqlConversionFailure(..)
            | rusqlite::Error::IntegralValueOutOfRange(..)
            | rusqlite::Error::SqlInputError { .. },
        ) => true,
        _ => false,
    }
}

/// `<data>/vaults/<vault id in hex>`.
pub fn vault_dir(data: &Path, id: VaultId) -> PathBuf {
    data.join(VAULTS_DIR).join(id.to_string())
}

/// Every vault directory that holds a `vault.db`. Deletes directories with a
/// vault id for a name but no `vault.db` (an interrupted creation or removal).
/// Leaves anything else alone.
pub fn vault_dirs(data: &Path) -> Result<Vec<VaultId>, StoreError> {
    let entries = match fs::read_dir(data.join(VAULTS_DIR)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut found = Vec::new();
    let mut unfinished = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        // Only the exact spelling `vault_dir` writes.
        let Some(id) = name
            .to_str()
            .and_then(|name| VaultId::from_hex(name).filter(|id| id.to_string() == name))
        else {
            continue;
        };
        // Not a link to somewhere else.
        if !entry.file_type()?.is_dir() {
            continue;
        }
        // Where it cannot be told, keep it: it shows as damaged, and the user
        // decides. Nothing is deleted on a guess.
        match entry.path().join(db::DB_FILE).try_exists() {
            Ok(false) => unfinished.push(id),
            Ok(true) | Err(_) => found.push(id),
        }
    }
    for id in unfinished {
        // One that cannot be cleaned up must not stop the others from opening.
        if let Err(error) = remove_vault_dir(data, id, true) {
            LOG.warn(
                "could not remove an unfinished vault directory",
                logger::metadata! { "vault" => id.short(), "error" => error.to_string() },
            );
        }
    }
    // A crash between making `vaults/` and the first directory in it leaves an
    // empty one, and before the first vault nothing is to be on disk.
    remove_if_empty(&data.join(VAULTS_DIR))?;
    found.sort();
    Ok(found)
}

/// Deletes a vault's files and its directory, and `vaults/` once it is empty.
/// Only Voult's own files go: a directory holding something else stays.
pub fn delete_vault_dir(data: &Path, id: VaultId) -> Result<(), StoreError> {
    remove_vault_dir(data, id, false)
}

fn remove_vault_dir(data: &Path, id: VaultId, only_unfinished: bool) -> Result<(), StoreError> {
    let dir = vault_dir(data, id);
    let vaults = data.join(VAULTS_DIR);
    match fs::symlink_metadata(&dir) {
        Ok(found) if found.is_dir() => {}
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    {
        // Waits for a creation that is under way in this directory.
        let _lock = db::lock(&dir)?;
        let path = dir.join(db::DB_FILE);
        if only_unfinished && path.try_exists()? {
            return Ok(());
        }
        // The database first: what a crash leaves then counts as unfinished.
        if db::remove(&path)? {
            db::sync(&dir)?;
        }
        db::remove_sidecars(&path)?;
        db::remove_leftovers(&dir, db::TMP_FILE)?;
        db::sync(&dir)?;
    }
    if remove_if_empty(&dir)? {
        db::sync(&vaults)?;
        if remove_if_empty(&vaults)? {
            db::sync(data)?;
        }
    }
    Ok(())
}

/// Returns whether it was removed. One that is not there is not an error: the
/// last vault directory takes `vaults/` with it.
fn remove_if_empty(dir: &Path) -> io::Result<bool> {
    match fs::remove_dir(dir) {
        Ok(()) => Ok(true),
        Err(e) if matches!(e.kind(), ErrorKind::DirectoryNotEmpty | ErrorKind::NotFound) => {
            Ok(false)
        }
        Err(e) => Err(e),
    }
}
