//! Who may use the browser role, for all vaults (DESIGN section 7). One
//! approval is good for every vault; an approved browser only ever reaches the
//! open one.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use logger::{Logger, Metadata, VoultContext, VoultLogger};
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;
use tokio::time::Instant;
use voult_core::items::normalize_name;
use voult_core::matching::rank;
use voult_proto::app::{Browser, BrowserPrompt, VaultState};
use voult_proto::browser::{Reply, Request, State, VaultName};
use voult_proto::{Code, Error, Event, Text};
use voult_store::ApprovedBrowser;

use super::{Hub, damaged};
use crate::engine::{
    BrowserReply, Command, ConnId, Effect, LockReason, Window, fail, invalid, no_vault, now_ms,
    storage,
};

const LOG: VoultLogger = Logger::create(VoultContext::Browser);

/// Unanswered "Allow this browser?" prompts end after this long.
pub(super) const PROMPT_TTL: Duration = Duration::from_secs(120);
const MIN_SECRET: usize = 32;
const MAX_SECRET: usize = 1_024;
const REFUSALS: usize = 3;
const REFUSAL_WINDOW: Duration = Duration::from_secs(600);

/// "Allow Chrome to use Voult?", waiting for an answer.
struct Prompt {
    id: String,
    hash: [u8; 32],
    name: String,
    program: Option<String>,
    conns: BTreeSet<ConnId>,
    expires: Instant,
}

/// What the hub keeps about browser connections.
pub(super) struct Browsers {
    /// Connections that said `Connect`, approved or not: the hash of the secret.
    clients: HashMap<ConnId, [u8; 32]>,
    /// The program behind each browser connection, and its main process.
    peers: HashMap<ConnId, (Option<String>, Option<i32>)>,
    prompt: Option<Prompt>,
    refusals: Vec<Instant>,
    /// `RequestUnlock`s waiting for the unlock window: for the selected vault.
    waiting: Vec<(ConnId, BrowserReply)>,
    prompt_ttl: Duration,
}

impl Browsers {
    pub(super) fn new(prompt_ttl: Duration) -> Self {
        Self {
            clients: HashMap::new(),
            peers: HashMap::new(),
            prompt: None,
            refusals: Vec::new(),
            waiting: Vec::new(),
            prompt_ttl,
        }
    }

    pub(super) fn peer(&mut self, conn: ConnId, program: Option<String>, pid: Option<i32>) {
        self.peers.insert(conn, (program, pid));
    }

    /// The connections of the browser with this secret, the newest first.
    pub(super) fn connections(&self, hash: &[u8; 32]) -> Vec<ConnId> {
        let of = self.clients.iter().filter(|(_, known)| *known == hash);
        let mut found: Vec<ConnId> = of.map(|(conn, _)| *conn).collect();
        found.sort_by(|a, b| b.cmp(a));
        found
    }

    /// Whether a program controls that whole browser. Looked up every time:
    /// debugging can be switched on while it runs. The socket names the program
    /// behind every connection; one it could not find counts as controlled.
    pub(super) fn controlled(&self, conn: ConnId) -> bool {
        match self.peers.get(&conn) {
            Some((_, Some(pid))) => crate::controlled::is(*pid),
            Some((_, None)) => true,
            // Only in tests that have no socket.
            None => !cfg!(test),
        }
    }

    /// Returns whether the pending question has nobody left who asked it.
    pub(super) fn closed(&mut self, conn: ConnId) -> bool {
        self.waiting.retain(|(c, _)| *c != conn);
        self.clients.remove(&conn);
        self.peers.remove(&conn);
        self.prompt
            .as_mut()
            .is_some_and(|p| p.conns.remove(&conn) && p.conns.is_empty())
    }

    pub(super) fn wait(&mut self, conn: ConnId, reply: BrowserReply) {
        self.waiting.push((conn, reply));
    }

    pub(super) fn expires(&self) -> Option<Instant> {
        self.prompt.as_ref().map(|p| p.expires)
    }

    pub(super) fn asking(&self) -> bool {
        self.prompt.is_some()
    }

    pub(super) fn shown(&self) -> Option<BrowserPrompt> {
        self.prompt.as_ref().map(|p| BrowserPrompt {
            browser: p.id.clone(),
            name: p.name.clone(),
            program: p.program.clone(),
        })
    }

    pub(super) fn forget_refusals(&mut self) {
        self.refusals.clear();
    }
}

fn needs_approval() -> Error {
    fail(Code::NeedsApproval, "Approve this browser in Voult.")
}

impl Hub {
    pub(super) fn browser(&mut self, conn: ConnId, request: Request, reply: BrowserReply) {
        let answer = match request {
            Request::Connect { secret, browser } => self.connect(conn, &secret, &browser),
            Request::State => Ok(self.browser_state(conn)),
            // The popup's button when there is no vault yet, or none any more.
            // It shows a window and tells the browser nothing.
            Request::OpenApp => {
                self.effect(Effect::OpenWindow(Window::Main));
                Ok(Reply::Done)
            }
            Request::SwitchVault { vault } => return self.switch_vault(conn, vault, reply),
            request => match self.approved(conn) {
                Err(error) => Err(error),
                Ok(()) => match request {
                    Request::RequestUnlock => return self.request_unlock(conn, reply),
                    Request::Lock => {
                        return self.lock_all(LockReason::Manual, move |_| {
                            let _ = reply.send(Ok(Reply::Done));
                        });
                    }
                    // Whoever controls the browser could ask for any login.
                    _ if self.browsers.controlled(conn) => Err(fail(
                        Code::Forbidden,
                        "A program controls this whole browser, so Voult stays closed there.",
                    )),
                    Request::SignInTask => Ok(Reply::SignInTask(self.sign_in_task(conn))),
                    Request::SignInStep {
                        id,
                        origin,
                        password,
                    } => return self.sign_in_step(conn, id, origin, password, reply),
                    Request::SignInReport { id, state } => {
                        (self.sign_in_report(conn, &id, state)).map(|()| Reply::Done)
                    }
                    // Says nothing about what is saved, so no vault is read.
                    Request::SameSite { origin, page } => {
                        Ok(Reply::SameSite(rank(&[origin], &page).is_some()))
                    }
                    request => return self.forward_browser(conn, request, reply),
                },
            },
        };
        let _ = reply.send(answer);
    }

    /// A request about logins, for the selected vault.
    fn forward_browser(&mut self, conn: ConnId, request: Request, reply: BrowserReply) {
        let Some(engine) = self.slot(self.selected).and_then(|s| s.engine.as_ref()) else {
            let _ = reply.send(Err(damaged()));
            return;
        };
        let (sender, answer) = oneshot::channel();
        let _ = engine.commands.send(Command::Browser {
            conn,
            request,
            reply: sender,
        });
        self.pass(answer, reply);
    }

    /// The unlock window went, or what it was for.
    pub(super) fn fail_waiting(&mut self, why: fn() -> Error) {
        for (_, reply) in self.browsers.waiting.drain(..) {
            let _ = reply.send(Err(why()));
        }
    }

    pub(super) fn answer_waiting(&mut self) {
        for (_, reply) in self.browsers.waiting.drain(..) {
            let _ = reply.send(Ok(Reply::Done));
        }
    }

    fn is_approved(&mut self, hash: &[u8; 32]) -> Result<bool, Error> {
        let Some(computer) = self.computer() else {
            return Ok(false);
        };
        let known = computer.browsers().map_err(|e| storage(&e))?;
        // The stored value is a hash of the secret, so timing tells nothing.
        Ok(known.iter().any(|b| b.secret_hash == *hash))
    }

    /// Asked for every request, so removing a browser takes effect at once.
    pub(super) fn approved(&mut self, conn: ConnId) -> Result<(), Error> {
        if !self.has_vaults() {
            return Err(no_vault());
        }
        match self.browsers.clients.get(&conn).copied() {
            Some(hash) if self.is_approved(&hash)? => Ok(()),
            _ => Err(needs_approval()),
        }
    }

    fn browser_state(&mut self, conn: ConnId) -> Reply {
        let approved = self.approved(conn).is_ok();
        let selected = self.selected_vault();
        let state = match self.selected_state() {
            _ if !self.has_vaults() => State::NoVault,
            // Nothing there to approve: every browser is told.
            VaultState::Removed => State::Removed,
            // A new vault is being added in the app.
            _ if selected.is_none() => State::NoVault,
            _ if !approved => State::NeedsApproval,
            VaultState::Unlocked => State::Unlocked,
            _ => State::Locked,
        };
        // An unapproved browser learns neither how many vaults there are nor
        // their names.
        let vaults = match approved {
            true => (self.vaults())
                .map(|(id, slot)| VaultName {
                    id,
                    name: slot.name.clone(),
                })
                .collect(),
            false => Vec::new(),
        };
        Reply::State {
            state,
            clear_clipboard_seconds: self.settings.borrow().clear_clipboard_seconds,
            controlled: approved && self.browsers.controlled(conn),
            vaults,
            selected: selected.filter(|_| approved),
        }
    }

    fn connect(&mut self, conn: ConnId, secret: &Text, browser: &str) -> Result<Reply, Error> {
        if !(MIN_SECRET..=MAX_SECRET).contains(&secret.expose().len()) {
            return Err(invalid("That browser secret is not usable."));
        }
        let mut hasher = Sha256::new();
        hasher.update(b"voult/1/browser");
        hasher.update(secret.expose().as_bytes());
        let hash: [u8; 32] = hasher.finalize().into();
        self.browsers.clients.insert(conn, hash);
        // Without a vault to approve it in, there is nothing to ask.
        if !self.has_vaults()
            || self.selected_vault().is_none()
            || self.selected_state() == VaultState::Removed
            || self.is_approved(&hash)?
        {
            return Ok(self.browser_state(conn));
        }
        let browsers = &mut self.browsers;
        match &mut browsers.prompt {
            Some(prompt) if prompt.hash == hash => {
                prompt.conns.insert(conn);
            }
            // One question at a time.
            Some(_) => {}
            None => {
                browsers.refusals.retain(|at| at.elapsed() < REFUSAL_WINDOW);
                // Never over an agent's question: a click meant for that one
                // could allow a browser. The extension's "Ask again" does later.
                if browsers.refusals.len() < REFUSALS && !self.agents.asking() {
                    browsers.prompt = Some(Prompt {
                        id: hex::encode(&hash[..8]),
                        hash,
                        name: normalize_name(browser).unwrap_or_else(|| "A browser".to_owned()),
                        program: browsers.peers.get(&conn).and_then(|p| p.0.clone()),
                        conns: BTreeSet::from([conn]),
                        expires: Instant::now() + browsers.prompt_ttl,
                    });
                    LOG.log("a new browser asks for access", Metadata::new());
                    if let Some(shown) = self.browsers.shown() {
                        self.emit(Event::BrowserRequest(shown));
                    }
                    self.effect(Effect::OpenWindow(Window::Prompt));
                }
            }
        }
        Err(needs_approval())
    }

    /// The prompt ends for any reason: answered, expired, closed, locked or
    /// another vault selected.
    pub(super) fn end_prompt(&mut self) {
        if self.browsers.prompt.take().is_some() {
            if !self.join_prompt && !self.agents.asking() {
                self.effect(Effect::PromptGone);
            }
            self.emit(Event::BrowserRequestGone);
        }
    }

    pub(super) fn answer_browser(&mut self, browser: &str, allow: bool) -> Result<(), Error> {
        let expired = || fail(Code::NotFound, "That request has expired.");
        // Saying no changes nothing, so it needs no unlocked vault.
        if allow {
            self.need_open()?;
        }
        let prompt = self.browsers.prompt.as_ref().filter(|p| p.id == browser);
        let prompt = prompt.ok_or_else(expired)?;
        if allow {
            let approved = ApprovedBrowser {
                id: prompt.id.clone(),
                secret_hash: prompt.hash,
                name: prompt.name.clone(),
                approved_ms: now_ms(),
            };
            self.need_computer()?
                .approve_browser(&approved)
                .map_err(|e| storage(&e))?;
            LOG.log("browser approved", Metadata::new());
            self.emit(Event::BrowserApproved);
        } else {
            self.browsers.refusals.push(Instant::now());
            LOG.log("browser refused", Metadata::new());
        }
        self.end_prompt();
        Ok(())
    }

    pub(super) fn browser_list(&mut self) -> Result<Vec<Browser>, Error> {
        self.need_open()?;
        let browsers = self.need_computer()?.browsers();
        Ok(browsers
            .map_err(|e| storage(&e))?
            .into_iter()
            .map(|b| Browser {
                id: b.id,
                name: b.name,
                approved_ms: b.approved_ms,
            })
            .collect())
    }

    pub(super) fn remove_browser(&mut self, browser: &str) -> Result<(), Error> {
        self.need_open()?;
        self.need_computer()?
            .remove_browser(browser)
            .map_err(|e| storage(&e))?;
        LOG.log("browser removed", Metadata::new());
        Ok(())
    }
}
