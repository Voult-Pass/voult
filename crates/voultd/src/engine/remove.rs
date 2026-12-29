//! Deleting the vault from this computer. The mailbox and the other computers
//! are not touched.
//!
//! The order makes a crash harmless. The database goes first, in one step:
//! before it the old vault opens as it was, after it there is no vault. What
//! SQLite keeps beside it holds only what was encrypted, is never read without
//! the database, and is cleared at the next start at the latest.

use logger::Metadata;
use voult_core::VaultId;
use voult_proto::{Code, Error, Event};
use voult_store::{delete_vault_dir, vault_dir};

use super::{Effect, Engine, LOG, LockReason, Phase, Report, fail, invalid, no_vault, storage};

impl Engine {
    /// Only on a removed computer: deletes its vault and every trace of it.
    pub(super) fn start_over(&mut self) -> Result<(), Error> {
        match self.disk.as_ref().map(|d| &d.phase) {
            Some(Phase::Removed(_)) => self.remove_vault(),
            None => Err(no_vault()),
            Some(_) => Err(invalid("This computer was not removed.")),
        }
    }

    /// Locked or not: whoever can ask for this could delete the file anyway.
    pub(super) fn remove_vault_here(&mut self, vault: VaultId) -> Result<(), Error> {
        let here = self.disk()?.store.vault_id().map_err(|e| storage(&e))?;
        if here != vault {
            return Err(fail(
                Code::NotFound,
                "That vault is not on this computer any more.",
            ));
        }
        self.remove_vault()
    }

    fn remove_vault(&mut self) -> Result<(), Error> {
        // Wipes the keys, and ends prompts, imports and requests to join.
        self.lock(LockReason::Manual);
        self.end_inviting();
        let vault = self.disk()?.store.vault_id().map_err(|e| storage(&e))?;
        if let Err(error) = delete_vault_dir(&self.dir, vault) {
            // The database goes first: with it there, nothing was deleted and
            // the vault stays, locked. Without it there is no vault left, and
            // the next start clears what stayed behind.
            let file = vault_dir(&self.dir, vault).join("vault.db");
            if file.try_exists().unwrap_or(true) {
                return Err(storage(&error));
            }
            LOG.error(
                format!("cannot delete all of the old vault: {error}"),
                Metadata::new(),
            );
        }
        // Closed only now: closing moves the log into the file that is gone.
        self.disk = None;
        // With the store gone, this only stops things; nothing is written.
        self.forget_sync();
        self.net.unsealed = false;
        self.cancel_join();
        LOG.log("vault removed from this computer", Metadata::new());
        self.emit(Event::Locked);
        self.effect(Effect::ClearClipboard);
        // The hub selects another vault, and ends this engine.
        self.told_name = None;
        self.told_entry = None;
        self.reports.send(Report::Gone);
        Ok(())
    }
}
