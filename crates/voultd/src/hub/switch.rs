//! Selecting another vault (DESIGN section 4).
//!
//! One rule keeps at most one vault open: an `Unlock` reaches an engine only if
//! it is selected, and it is selected only after the one before has confirmed
//! its lock. Commands that arrive meanwhile wait in their order.

use logger::Metadata;
use tokio::sync::oneshot;
use voult_core::VaultId;
use voult_proto::agent::SignIn;
use voult_proto::app::{MAX_VAULTS, Reply, VaultState};
use voult_proto::{Code, Error, Event, browser};

use super::{Hub, LOG, damaged, lock_engine};
use crate::engine::{AppReply, BrowserReply, ConnId, Effect, LockReason, fail, invalid, locked};

/// A switch under way: the vault being left is still the selected one.
pub(super) struct Switch {
    to: u64,
    then: Then,
    /// A lock arrived meanwhile: no unlock window is opened after it.
    pub(super) locked: bool,
}

/// Who asked for the switch.
enum Then {
    App(AppReply),
    Browser(ConnId, BrowserReply),
    /// A draft that was given up.
    Nothing,
}

impl Hub {
    pub(super) fn select_vault(&mut self, conn: ConnId, vault: Option<VaultId>, reply: AppReply) {
        let answer: Result<u64, Result<Reply, Error>> = match vault {
            Some(vault) if self.selected_vault() == Some(vault) => Err(Ok(Reply::Done)),
            Some(vault) => (self.serial_of(vault))
                .ok_or_else(|| Err(fail(Code::NotFound, "That vault is not on this computer."))),
            // Already adding one: this window takes part too.
            None if self.selected_vault().is_none() => {
                self.draft_owners.insert(conn);
                Err(Ok(Reply::Done))
            }
            None if self.vaults().count() >= MAX_VAULTS => Err(Err(invalid(format!(
                "This computer can hold {MAX_VAULTS} vaults."
            )))),
            None => {
                let draft = self.new_draft();
                self.draft_owners = [conn].into();
                Ok(draft)
            }
        };
        match answer {
            Ok(to) => self.switch(to, Then::App(reply)),
            Err(answer) => drop(reply.send(answer)),
        }
    }

    /// The browser's version, which then waits for the unlock.
    pub(super) fn switch_vault(&mut self, conn: ConnId, vault: VaultId, reply: BrowserReply) {
        let target = self.approved(conn).and_then(|()| {
            // A page or a popup must not end a setup the user is in.
            if self.selected_vault().is_none()
                && (!self.draft_owners.is_empty() || self.draft_joining)
            {
                return Err(fail(
                    Code::Busy,
                    "Voult is setting up a vault. Finish that first.",
                ));
            }
            if self.damaged_slot(vault).is_some() {
                return Err(damaged());
            }
            self.serial_of(vault)
                .ok_or_else(|| fail(Code::NotFound, "That vault is not on this computer."))
        });
        match target {
            Err(error) => drop(reply.send(Err(error))),
            Ok(to) if to == self.selected => self.request_unlock(conn, reply),
            Ok(to) => self.switch(to, Then::Browser(conn, reply)),
        }
    }

    /// Leaves a draft that nobody uses for the vault selected before.
    pub(super) fn switch_back(&mut self) {
        let to = self
            .previous
            .and_then(|id| self.serial_of(id))
            .or_else(|| self.first_vault());
        if let Some(to) = to {
            self.switch(to, Then::Nothing);
        }
    }

    /// Locks the selected vault, and selects `to` once it has confirmed.
    fn switch(&mut self, to: u64, then: Then) {
        self.switching = Some(Switch {
            to,
            then,
            locked: false,
        });
        // What was asked about the vault being left ends here. An agent's
        // question that waits for the password is about none yet: the login may
        // be in the vault the user switches to.
        if self.selected_state() == VaultState::Unlocked {
            self.end_sign_in(SignIn::NotSignedIn);
        }
        self.fail_waiting(locked);
        self.end_prompt();
        self.effect(Effect::JoinGone);
        match self.slot(self.selected).and_then(|s| s.engine.as_ref()) {
            Some(engine) => {
                let locked = lock_engine(engine, LockReason::Switched);
                self.after(locked, |hub, ()| hub.switched());
            }
            // Damaged: nothing is open there.
            None => self.switched(),
        }
    }

    /// The vault being left holds no key any more.
    fn switched(&mut self) {
        let Some(switch) = self.switching.take() else {
            return;
        };
        let from = self.selected;
        // A draft that is left ends, with its setup, join and sign-in. One that
        // was written meanwhile is a vault and stays.
        match self.slot(from).map(|s| s.vault) {
            Some(Some(vault)) => self.previous = Some(vault),
            Some(None) => {
                self.slots.retain(|s| s.serial != from);
                self.draft_owners.clear();
                self.draft_joining = false;
            }
            None => {}
        }
        let to = match self.slot(switch.to) {
            Some(_) => switch.to,
            // It went away meanwhile.
            None => self.first_vault().unwrap_or_else(|| self.new_draft()),
        };
        self.select(to);
        match switch.then {
            Then::App(reply) => drop(reply.send(Ok(Reply::Done))),
            Then::Browser(_, reply) if switch.locked => drop(reply.send(Err(locked()))),
            Then::Browser(conn, reply) => self.request_unlock(conn, reply),
            Then::Nothing => {}
        }
    }

    /// Makes `to` the vault that every client sees. The caller has made sure
    /// that no other vault is open.
    pub(super) fn select(&mut self, to: u64) {
        self.selected = to;
        self.join_prompt = false;
        self.store_selected();
        LOG.log("another vault selected", Metadata::new());
        self.publish_entries();
        self.emit(Event::VaultSelected);
    }

    /// Done, or an unlock window and the answer later.
    pub(super) fn request_unlock(
        &mut self,
        conn: ConnId,
        reply: oneshot::Sender<Result<browser::Reply, Error>>,
    ) {
        self.publish_entries();
        match self.need_open() {
            Ok(()) => drop(reply.send(Ok(browser::Reply::Done))),
            Err(error) if error.code == Code::Locked => {
                self.browsers.wait(conn, reply);
                self.effect(Effect::OpenWindow(crate::engine::Window::Unlock));
            }
            Err(error) => drop(reply.send(Err(error))),
        }
    }
}
