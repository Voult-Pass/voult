//! Moves the one vault of an older Voult to its place among several
//! (`plans/multiple-vaults.md` section 4.1). Temporary: removed before the
//! first public release.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

use logger::Metadata;
use voult_core::VaultId;

use crate::{Computer, LOG, Store, StoreError, browsers, db, local, vault_dir};

/// The old vault carried no name that can be read while locked.
const NAME: &str = "Vault";

/// Moves `<data>/vault.db` to `vaults/<id>/`, and its browsers and settings to
/// `computer.db`. `Ok(None)` when there is nothing to move.
///
/// Every step can be repeated, and a crash leaves the file in exactly one of the
/// two places. The caller holds the daemon's lock.
pub fn adopt(data: &Path, now_ms: u64) -> Result<Option<VaultId>, StoreError> {
    // Also clears what an interrupted creation of the old kind left here.
    let Some(store) = Store::open(data)? else {
        return Ok(None);
    };
    let id = store.vault_id()?;
    let old = data.join(db::DB_FILE);
    let dir = vault_dir(data, id);
    let new = dir.join(db::DB_FILE);
    if new.try_exists()? {
        LOG.error(
            "an old vault file and a new one exist for the same vault; neither is changed",
            logger::metadata! { "vault" => id.short() },
        );
        return Err(io::Error::from(ErrorKind::AlreadyExists).into());
    }

    // Copy first: until the file has moved, this runs again after a crash.
    let has_browsers: bool = store.db.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'browsers')",
        [],
        |row| row.get(0),
    )?;
    let approved = if has_browsers {
        browsers::read(&store.db)?
    } else {
        Vec::new()
    };
    // As stored: the settings have not changed their shape.
    let settings = local::get(&store.db, "state/settings")?;
    let mut computer = match Computer::open(data)? {
        Some(computer) => computer,
        None => Computer::create(data)?,
    };
    for browser in &approved {
        computer.approve_browser(browser)?;
    }
    if let Some(settings) = settings {
        local::put(&computer.db, "state/settings", &settings)?;
    }
    computer.put_vault(id, NAME, now_ms)?;
    computer.put_state("selected", &id.0)?;
    drop(computer);

    // Closing moves the write-ahead log into the file. What is left in it would
    // stay behind when the file moves.
    store.close()?;
    let mut wal = old.clone().into_os_string();
    wal.push("-wal");
    match fs::metadata(&wal) {
        Ok(found) if found.len() > 0 => {
            LOG.error(
                "the old vault file is still in use; it stays where it is",
                Metadata::new(),
            );
            return Err(io::Error::other("the old vault file is still in use").into());
        }
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }

    db::prepare_dir(&dir)?;
    let _lock = db::lock(data)?;
    db::remove_sidecars(&old)?;
    // A log lying at the target belongs to another file.
    db::remove_sidecars(&new)?;
    fs::rename(&old, &new)?;
    db::sync(&dir)?;
    db::sync(data)?;
    LOG.log(
        "moved the vault to its new place",
        logger::metadata! { "vault" => id.short() },
    );
    Ok(Some(id))
}
