//! The hub: several vaults on one computer, one of them open at a time
//! (DESIGN section 4). It keeps the list of vaults and the selection, owns what
//! belongs to the computer (the settings and the approved browsers) and passes
//! everything else to the selected vault's engine. It holds no keys.
//!
//! One thread, and it never waits for an engine: one may be busy deriving a
//! key. A command is handed over with a way to answer, and what the hub has to
//! do with the answer is queued as a [`Job`]. So an answer comes through here
//! again, after everything the engine had reported before it.

mod agents;
mod browsers;
mod switch;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

use logger::{Logger, Metadata, VoultContext, VoultLogger, metadata};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::time::Instant;
use voult_core::VaultId;
use voult_proto::agent::{self, SignIn};
use voult_proto::app::{
    Joining, Reply, Request, Settings, Status, SyncStatus, VaultEntry, VaultState,
};
use voult_proto::{Code, Error, Event, Role, browser};
use voult_store::{Computer, StoreError, delete_vault_dir, vault_dir};

use crate::engine::{
    self, AppReply, Command, ConnId, Effect, Handle, Host, LockReason, NetLink, Report, Reporter,
    Window, fail, invalid, locked, no_vault, not_found, now_ms, removed, stack, storage,
};
use agents::Agents;
use browsers::{Browsers, PROMPT_TTL};
use switch::Switch;

const LOG: VoultLogger = Logger::create(VoultContext::Daemon);

/// What a vault is called until its name can be read, at its next unlock.
const UNNAMED: &str = "Vault";

/// State names in `computer.db`.
const SETTINGS: &str = "settings";
const SELECTED: &str = "selected";

/// Starts the sync runtime of one engine: of a vault, or of a draft.
pub(crate) type NetStarter = Box<dyn Fn(Option<VaultId>, NetLink) + Send>;

/// Something left to do, run on the hub's thread.
type Job = Box<dyn FnOnce(&mut Hub) + Send>;

/// An engine that runs.
struct Running {
    /// Dropped to end it.
    commands: mpsc::UnboundedSender<Command>,
    /// Closed once its thread has ended and dropped its keys.
    alive: watch::Receiver<()>,
}

/// One vault on this computer, or the draft: the place for a new one.
struct Slot {
    /// Tells the engines apart.
    serial: u64,
    /// `None`: the draft. At most one slot is, and only while it is selected or
    /// about to be.
    vault: Option<VaultId>,
    /// Readable only here. Never log it.
    name: String,
    added_ms: u64,
    /// `None`: the vault is damaged.
    engine: Option<Running>,
    state: VaultState,
    /// Signed out of its mailbox.
    sign_in: bool,
    /// Unlocked at least once since the daemon started, so it syncs.
    opened: bool,
    /// `computer.db` has this name.
    recorded: bool,
}

/// What the runtime gets from a started daemon: the way in, what to do, and the
/// name of the selected vault for notifications.
pub(crate) type Started = (
    Handle,
    mpsc::UnboundedReceiver<Effect>,
    watch::Receiver<Option<String>>,
);

struct Hub {
    /// The data directory.
    root: PathBuf,
    /// `computer.db`. `None` while there is no vault, or if it cannot be made.
    computer: Option<Computer>,
    /// In the order to list them; the draft is last.
    slots: Vec<Slot>,
    /// The serial of the selected slot: the one every client sees.
    selected: u64,
    /// The vault selected before, to go back to.
    previous: Option<VaultId>,
    /// The connections that take part in the setup of the draft.
    draft_owners: BTreeSet<ConnId>,
    draft_joining: bool,
    /// The selected engine has a request to join on screen.
    join_prompt: bool,
    browsers: Browsers,
    agents: Agents,
    settings: watch::Sender<Settings>,
    /// The vaults there are, for the engines.
    here: watch::Sender<BTreeSet<VaultId>>,
    selected_name: watch::Sender<Option<String>>,
    events: broadcast::Sender<Event>,
    effects: mpsc::UnboundedSender<Effect>,
    switching: Option<Switch>,
    /// Commands that wait for the switch to finish, in their order.
    queue: VecDeque<Command>,
    /// The list as clients were last told of it.
    told: Vec<VaultEntry>,
    next_serial: u64,
    reports_in: mpsc::UnboundedSender<(u64, Report)>,
    reports: mpsc::UnboundedReceiver<(u64, Report)>,
    jobs_in: mpsc::UnboundedSender<Job>,
    jobs: mpsc::UnboundedReceiver<Job>,
    net: NetStarter,
}

/// Opens every vault below `root` and starts the hub's thread. `net` starts the
/// sync runtime of each engine as it is made.
pub(crate) fn start(root: PathBuf, net: NetStarter) -> Result<Started, StoreError> {
    start_with(root, net, PROMPT_TTL)
}

pub(crate) fn start_with(
    root: PathBuf,
    net: NetStarter,
    prompt_ttl: Duration,
) -> Result<Started, StoreError> {
    let (commands, mut queue) = mpsc::unbounded_channel();
    let (events, _) = broadcast::channel(64);
    let (effects, effect_queue) = mpsc::unbounded_channel();
    let mut hub = Hub::load(root, net, prompt_ttl, events.clone(), effects)?;
    let name = hub.selected_name.subscribe();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    std::thread::Builder::new()
        .name("hub".into())
        // Room for the handlers below the part that `wipe_below` writes.
        .stack_size(4 << 20)
        .spawn(move || {
            runtime.block_on(async move {
                loop {
                    hub.settle();
                    // A browser's secret is hashed here.
                    stack::wipe_below();
                    let expires = hub.browsers.expires();
                    let agents = hub.agents.expires();
                    tokio::select! {
                        command = queue.recv() => match command {
                            Some(command) => {
                                // What the engines reported before this was
                                // asked counts first.
                                hub.take_reports();
                                hub.command(command);
                            }
                            None => break,
                        },
                        Some((serial, report)) = hub.reports.recv() => hub.report(serial, report),
                        Some(job) = hub.jobs.recv() => {
                            // An answer follows what was reported before it.
                            hub.take_reports();
                            job(&mut hub);
                        }
                        () = tokio::time::sleep_until(expires.unwrap_or_else(Instant::now)),
                            if expires.is_some() => hub.end_prompt(),
                        () = tokio::time::sleep_until(agents.unwrap_or_else(Instant::now)),
                            if agents.is_some() => hub.agents_tick(),
                    }
                }
                hub.stop().await;
            });
        })?;
    Ok((Handle { commands, events }, effect_queue, name))
}

/// Whether a command does not wait for a switch: locking never does.
fn overtakes(command: &Command) -> bool {
    matches!(
        command,
        Command::Lock { .. }
            | Command::App {
                request: Request::Lock | Request::Quit,
                ..
            }
            | Command::Browser {
                request: browser::Request::Lock,
                ..
            }
            | Command::Agent {
                request: agent::Request::Lock,
                ..
            }
    )
}

/// Requests that a window makes while it sets up the draft. Whoever sends one
/// keeps the draft from being given up.
fn sets_up(request: &Request) -> bool {
    use Request as R;
    matches!(
        request,
        R::PrepareVault { .. }
            | R::CommitSetup
            | R::CancelSetup
            | R::ConnectMailbox { .. }
            | R::MailboxCode { .. }
            | R::CancelSignIn
            | R::CheckRecoveryFile { .. }
            | R::PrepareRestore { .. }
            | R::StartJoin { .. }
            | R::ConfirmJoin
            | R::CancelJoin
            | R::FinishJoin { .. }
            // The password step of a setup.
            | R::Strength { .. }
    )
}

fn damaged() -> Error {
    fail(
        Code::Storage,
        "This vault cannot be read. Another computer or your recovery file may still have it.",
    )
}

/// Sends `Lock` now. Ready once the engine confirms it, or has ended and so
/// dropped its keys.
fn lock_engine(engine: &Running, reason: LockReason) -> impl Future<Output = ()> + Send + use<> {
    let (done, confirmed) = oneshot::channel();
    let _ = engine.commands.send(Command::Lock { reason, done });
    let mut alive = engine.alive.clone();
    async move {
        if confirmed.await.is_err() {
            while alive.changed().await.is_ok() {}
        }
    }
}

impl Hub {
    fn load(
        root: PathBuf,
        net: NetStarter,
        prompt_ttl: Duration,
        events: broadcast::Sender<Event>,
        effects: mpsc::UnboundedSender<Effect>,
    ) -> Result<Self, StoreError> {
        // Before anything is opened: an old vault moves to its place first.
        if let Err(error) = voult_store::adopt(&root, now_ms()) {
            LOG.error(
                format!("cannot move the old vault to its new place: {error}"),
                Metadata::new(),
            );
            // With no other vault, the app would offer to set one up, and the
            // old one would look lost. Better not to start at all.
            if voult_store::vault_dirs(&root)?.is_empty() {
                return Err(error);
            }
        }
        let mut computer = Computer::open(&root).unwrap_or_else(|error| {
            LOG.error(&error, Metadata::new());
            None
        });
        let mut found = voult_store::vault_dirs(&root)?;
        // Removing the last vault leaves nothing behind; finish that if a
        // crash cut it short.
        if found.is_empty()
            && let Some(computer) = computer.take()
            && let Err(error) = computer.delete()
        {
            LOG.error(&error, Metadata::new());
        }

        let mut labels = BTreeMap::new();
        let mut settings = Settings::default();
        let mut selected = None;
        if let Some(computer) = &mut computer {
            let read = |error: StoreError| LOG.error(&error, Metadata::new());
            for row in computer.vaults().map_err(read).unwrap_or_default() {
                if found.contains(&row.id) {
                    labels.insert(row.id, (row.name, row.added_ms));
                } else if let Err(error) = computer.forget_vault(row.id) {
                    read(error);
                }
            }
            let stored = computer.state(SETTINGS).map_err(read).ok().flatten();
            settings = stored.unwrap_or_default();
            selected = computer
                .state::<[u8; 32]>(SELECTED)
                .map_err(read)
                .ok()
                .flatten()
                .map(VaultId);
        }
        let now = now_ms();
        let added = |id: &VaultId| labels.get(id).map_or(now, |(_, added)| *added);
        found.sort_by_key(|id| (added(id), *id));

        let (reports_in, reports) = mpsc::unbounded_channel();
        let (jobs_in, jobs) = mpsc::unbounded_channel();
        let mut hub = Self {
            here: watch::Sender::new(found.iter().copied().collect()),
            root,
            computer,
            slots: Vec::new(),
            selected: 0,
            previous: None,
            draft_owners: BTreeSet::new(),
            draft_joining: false,
            join_prompt: false,
            browsers: Browsers::new(prompt_ttl),
            agents: Agents::new(prompt_ttl),
            settings: watch::Sender::new(settings),
            selected_name: watch::Sender::new(None),
            events,
            effects,
            switching: None,
            queue: VecDeque::new(),
            told: Vec::new(),
            next_serial: 0,
            reports_in,
            reports,
            jobs_in,
            jobs,
            net,
        };

        // Each reads and checks its whole log, so they do that side by side.
        let hosts: Vec<(VaultId, u64, Host)> = found
            .iter()
            .map(|id| {
                hub.next_serial += 1;
                (*id, hub.next_serial, hub.host(hub.next_serial))
            })
            .collect();
        let opened = std::thread::scope(|scope| {
            let opening: Vec<_> = hosts
                .into_iter()
                .map(|(id, serial, host)| {
                    (
                        id,
                        serial,
                        scope.spawn(move || engine::start(host, Some(id))),
                    )
                })
                .collect();
            opening
                .into_iter()
                .map(|(id, serial, thread)| {
                    let started = thread
                        .join()
                        .unwrap_or(Err(StoreError::Damaged("opening the vault failed")));
                    (id, serial, started)
                })
                .collect::<Vec<_>>()
        });
        for (id, serial, started) in opened {
            let (engine, state) = match started {
                Ok(started) => {
                    (hub.net)(Some(id), started.link);
                    let running = Running {
                        commands: started.commands,
                        alive: started.alive,
                    };
                    (Some(running), started.state)
                }
                // The others still open, and this one can be removed.
                Err(error) => {
                    LOG.error(
                        format!("cannot open a vault: {error}"),
                        metadata! { "vault" => id.short() },
                    );
                    (None, VaultState::Damaged)
                }
            };
            let label = labels.get(&id);
            hub.slots.push(Slot {
                serial,
                vault: Some(id),
                name: label.map_or_else(|| UNNAMED.to_owned(), |(name, _)| name.clone()),
                added_ms: label.map_or(now, |(_, added)| *added),
                engine,
                state,
                sign_in: false,
                opened: false,
                recorded: label.is_some(),
            });
        }

        hub.selected = match selected
            .and_then(|id| hub.serial_of(id))
            .or_else(|| hub.first_vault())
        {
            Some(serial) => serial,
            None => hub.new_draft(),
        };
        let unrecorded: Vec<u64> = hub
            .slots
            .iter()
            .filter(|s| s.vault.is_some() && !s.recorded)
            .map(|s| s.serial)
            .collect();
        for serial in unrecorded {
            hub.record(serial);
        }
        hub.told = hub.entries();
        hub.settle();
        Ok(hub)
    }

    fn host(&self, serial: u64) -> Host {
        Host {
            root: self.root.clone(),
            reports: Reporter {
                serial,
                to: self.reports_in.clone(),
            },
            settings: self.settings.subscribe(),
            here: self.here.subscribe(),
        }
    }

    /// Adds a draft with an engine of its own, and returns its serial.
    fn new_draft(&mut self) -> u64 {
        self.next_serial += 1;
        let serial = self.next_serial;
        let engine = match engine::start(self.host(serial), None) {
            Ok(started) => {
                (self.net)(None, started.link);
                Some(Running {
                    commands: started.commands,
                    alive: started.alive,
                })
            }
            // Only a thread or a runtime that cannot be made. What is asked of
            // the draft then fails.
            Err(error) => {
                LOG.error(format!("cannot start an engine: {error}"), Metadata::new());
                None
            }
        };
        self.draft_joining = false;
        self.slots.push(Slot {
            serial,
            vault: None,
            name: String::new(),
            added_ms: 0,
            engine,
            state: VaultState::None,
            sign_in: false,
            opened: false,
            recorded: false,
        });
        serial
    }

    // -- looking things up

    fn slot(&self, serial: u64) -> Option<&Slot> {
        self.slots.iter().find(|s| s.serial == serial)
    }

    fn slot_mut(&mut self, serial: u64) -> Option<&mut Slot> {
        self.slots.iter_mut().find(|s| s.serial == serial)
    }

    /// The selected vault's id; `None` for the draft.
    fn selected_vault(&self) -> Option<VaultId> {
        self.slot(self.selected).and_then(|s| s.vault)
    }

    fn selected_state(&self) -> VaultState {
        self.slot(self.selected)
            .map_or(VaultState::None, |s| s.state)
    }

    fn serial_of(&self, vault: VaultId) -> Option<u64> {
        self.slots
            .iter()
            .find(|s| s.vault == Some(vault))
            .map(|s| s.serial)
    }

    fn first_vault(&self) -> Option<u64> {
        self.slots
            .iter()
            .find(|s| s.vault.is_some())
            .map(|s| s.serial)
    }

    fn vaults(&self) -> impl Iterator<Item = (VaultId, &Slot)> {
        self.slots.iter().filter_map(|s| Some((s.vault?, s)))
    }

    fn has_vaults(&self) -> bool {
        self.vaults().next().is_some()
    }

    /// Why the selected vault cannot be read, or that it can.
    fn need_open(&self) -> Result<(), Error> {
        if self.selected_vault().is_none() {
            return Err(no_vault());
        }
        match self.selected_state() {
            VaultState::Unlocked => Ok(()),
            VaultState::Locked => Err(locked()),
            VaultState::Removed => Err(removed()),
            VaultState::Damaged => Err(damaged()),
            VaultState::None => Err(no_vault()),
        }
    }

    // -- telling

    fn emit(&self, event: Event) {
        // No subscriber is not an error.
        let _ = self.events.send(event);
    }

    fn effect(&self, effect: Effect) {
        let _ = self.effects.send(effect);
    }

    fn entries(&self) -> Vec<VaultEntry> {
        self.vaults()
            .map(|(id, slot)| VaultEntry {
                id,
                name: slot.name.clone(),
                added_ms: slot.added_ms,
                state: slot.state,
                attention: slot.sign_in
                    || matches!(slot.state, VaultState::Removed | VaultState::Damaged),
                opened: slot.opened,
            })
            .collect()
    }

    /// Tells the clients and the notifications what changed in the list.
    fn publish_entries(&mut self) {
        let name = self
            .slot(self.selected)
            .and_then(|s| s.vault.map(|_| s.name.clone()));
        self.selected_name.send_if_modified(|told| {
            let changed = *told != name;
            *told = name;
            changed
        });
        let entries = self.entries();
        if entries != self.told {
            self.told = entries;
            self.emit(Event::VaultsChanged);
        }
    }

    /// Run after everything: commands that a switch held back, then the list.
    fn settle(&mut self) {
        while self.switching.is_none() {
            let Some(command) = self.queue.pop_front() else {
                break;
            };
            self.take_reports();
            self.command(command);
        }
        self.publish_entries();
    }

    /// Runs `then` here once `ready` is, without holding anything up.
    fn after<T: Send + 'static>(
        &self,
        ready: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&mut Hub, T) + Send + 'static,
    ) {
        let jobs = self.jobs_in.clone();
        tokio::spawn(async move {
            let ready = ready.await;
            let _ = jobs.send(Box::new(move |hub: &mut Hub| then(hub, ready)));
        });
    }

    /// Passes an answer on, after what was reported before it. One that never
    /// comes drops `reply`, which the socket answers with an error.
    fn pass<T: Send + 'static>(&self, answer: oneshot::Receiver<T>, reply: oneshot::Sender<T>) {
        self.after(answer, |_, answer| {
            if let Ok(answer) = answer {
                let _ = reply.send(answer);
            }
        });
    }

    // -- commands

    fn command(&mut self, command: Command) {
        if self.switching.is_some() && !overtakes(&command) {
            self.queue.push_back(command);
            return;
        }
        self.handle(command);
    }

    // Commands carry passwords: handled in frames below the loop's, where
    // `stack::wipe_below` reaches.
    #[inline(never)]
    fn handle(&mut self, command: Command) {
        match command {
            Command::App {
                conn,
                request,
                reply,
            } => self.app(conn, request, reply),
            Command::Browser {
                conn,
                request,
                reply,
            } => self.browser(conn, request, reply),
            Command::Agent {
                conn,
                request,
                reply,
            } => self.agent(conn, request, reply),
            Command::Peer {
                conn,
                role: Role::Agent,
                program,
                ..
            } => {
                if let Some(program) = program {
                    self.agents.peer(conn, program);
                }
            }
            Command::Peer {
                conn, program, pid, ..
            } => self.browsers.peer(conn, program, pid),
            Command::Closed(conn) => self.closed(conn),
            Command::WindowClosed(Window::Unlock) => self.fail_waiting(locked),
            // A dismissed prompt window is not a refusal; the browser may ask again.
            Command::WindowClosed(Window::Prompt) => {
                self.end_prompt();
                self.sign_in_window_closed();
            }
            Command::WindowClosed(Window::Main) => {}
            Command::Lock { reason, done } => self.lock_all(reason, move |_| {
                let _ = done.send(());
            }),
            // Only the hub sends it.
            Command::Unused { .. } | Command::SignInEnded(_) => {}
        }
    }

    fn app(&mut self, conn: ConnId, request: Request, reply: AppReply) {
        use Request as R;
        if self.selected_vault().is_none() && sets_up(&request) {
            self.draft_owners.insert(conn);
        }
        let done = |reply: AppReply| {
            let _ = reply.send(Ok(Reply::Done));
        };
        let answer = match request {
            R::SelectVault { vault } => return self.select_vault(conn, vault, reply),
            R::Status => return self.status(conn, reply),
            R::Lock => return self.lock_all(LockReason::Manual, move |_| done(reply)),
            R::Quit => {
                return self.lock_all(LockReason::Quit, move |hub| {
                    hub.effect(Effect::Quit);
                    done(reply);
                });
            }
            R::PromptSeen => {
                self.effect(Effect::PromptSeen);
                Ok(Reply::Done)
            }
            R::Settings => self
                .need_open()
                .map(|()| Reply::Settings(*self.settings.borrow())),
            R::SetSettings { settings } => self.set_settings(settings),
            R::Browsers => {
                // The user may have installed a browser since the daemon started.
                crate::manifests::refresh();
                self.browser_list().map(Reply::Browsers)
            }
            R::AnswerBrowser { browser, allow } => {
                self.answer_browser(&browser, allow).map(|()| Reply::Done)
            }
            R::AnswerSignIn { id, item, browser } => self
                .answer_sign_in(&id, item, browser.as_deref())
                .map(|()| Reply::Done),
            R::RemoveBrowser { browser } => self.remove_browser(&browser).map(|()| Reply::Done),
            // A password typed for one vault is never tried on another, and
            // costs no key derivation.
            R::Unlock { vault, .. }
                if self.has_vaults() && self.selected_vault() != Some(vault) =>
            {
                Err(not_found())
            }
            // Nothing has it open, so it is deleted from here.
            R::RemoveVaultHere { vault } if self.damaged_slot(vault).is_some() => {
                self.remove_damaged(vault).map(|()| Reply::Done)
            }
            request => return self.forward(conn, request, reply),
        };
        // What changed is told before the answer.
        self.publish_entries();
        let _ = reply.send(answer);
    }

    /// To the selected vault's engine.
    fn forward(&mut self, conn: ConnId, request: Request, reply: AppReply) {
        let Some(engine) = self.slot(self.selected).and_then(|s| s.engine.as_ref()) else {
            let _ = reply.send(match request {
                Request::Activity => Ok(Reply::Done),
                _ => Err(damaged()),
            });
            return;
        };
        let (sender, answer) = oneshot::channel();
        let _ = engine.commands.send(Command::App {
            conn,
            request,
            reply: sender,
        });
        self.pass(answer, reply);
    }

    /// The selected engine's status, with what only the hub knows added.
    fn status(&mut self, conn: ConnId, reply: AppReply) {
        let serial = self.selected;
        let Some(engine) = self.slot(serial).and_then(|s| s.engine.as_ref()) else {
            let status = Status {
                vaults: Vec::new(),
                state: VaultState::Damaged,
                locked_by: None,
                vault_id: None,
                vault_name: None,
                this_device: None,
                recovery_file_lost: false,
                recovery_made_ms: None,
                sync: SyncStatus::default(),
                join: None,
                joining: None,
                browser: None,
                sign_in: None,
                notices: Vec::new(),
                take_back_undone: false,
            };
            let _ = reply.send(Ok(Reply::Status(self.completed(status))));
            return;
        };
        let (sender, answer) = oneshot::channel();
        let _ = engine.commands.send(Command::App {
            conn,
            request: Request::Status,
            reply: sender,
        });
        self.after(answer, move |hub, answer| {
            // Another vault was selected meanwhile: it is the one asked about.
            if hub.selected != serial {
                return hub.status(conn, reply);
            }
            let _ = match answer {
                Ok(Ok(Reply::Status(status))) => {
                    reply.send(Ok(Reply::Status(hub.completed(status))))
                }
                Ok(other) => reply.send(other),
                Err(_) => Ok(()),
            };
        });
    }

    fn completed(&mut self, mut status: Status) -> Status {
        status.vaults = self.entries();
        status.browser = self.browsers.shown();
        status.sign_in = self.sign_in_prompt();
        if let Some(slot) = self.slot(self.selected)
            && let Some(vault) = slot.vault
        {
            status.vault_id = Some(vault);
            // Also while locked, when the engine cannot read it.
            status.vault_name = Some(slot.name.clone());
        }
        status
    }

    fn set_settings(&mut self, settings: Settings) -> Result<Reply, Error> {
        self.need_open()?;
        if settings
            .idle_minutes
            .is_some_and(|m| !(1..=240).contains(&m))
        {
            return Err(invalid("Choose between 1 minute and 4 hours, or never."));
        }
        if !(1..=3600).contains(&settings.clear_clipboard_seconds) {
            return Err(invalid("Choose between 1 second and 1 hour."));
        }
        self.need_computer()?
            .put_state(SETTINGS, &settings)
            .map_err(|e| storage(&e))?;
        self.settings.send_replace(settings);
        self.effect(Effect::IdleLimit(settings.idle_minutes));
        if !settings.agents {
            self.end_sign_in(SignIn::NotSignedIn);
        }
        Ok(Reply::Done)
    }

    /// Every engine locks. `then` runs once all have dropped their keys.
    fn lock_all(&mut self, reason: LockReason, then: impl FnOnce(&mut Hub) + Send + 'static) {
        self.end_prompt();
        // Before the engines lock: its note is sealed with the open vault.
        self.end_sign_in(SignIn::NotSignedIn);
        if let Some(switch) = &mut self.switching {
            switch.locked = true;
        }
        self.refuse_queued();
        let locks: Vec<_> = self
            .slots
            .iter()
            .filter_map(|s| s.engine.as_ref())
            .map(|engine| lock_engine(engine, reason))
            .collect();
        let all = async {
            for lock in locks {
                lock.await;
            }
        };
        self.after(all, |hub, ()| then(hub));
    }

    /// A lock overtakes what a switch holds back. Whatever of that was sent
    /// before the lock and would open a vault must not run after it.
    fn refuse_queued(&mut self) {
        use Request as R;
        use browser::Request as B;
        for command in std::mem::take(&mut self.queue) {
            match command {
                Command::App {
                    request:
                        R::Unlock { .. }
                        | R::ResetPassword { .. }
                        | R::TakeBackControl { .. }
                        | R::PrepareVault { .. }
                        | R::CommitSetup
                        | R::PrepareRestore { .. }
                        | R::FinishJoin { .. },
                    reply,
                    ..
                } => {
                    let _ = reply.send(Err(locked()));
                }
                Command::Browser {
                    request: B::RequestUnlock | B::SwitchVault { .. },
                    reply,
                    ..
                } => {
                    let _ = reply.send(Err(locked()));
                }
                other => self.queue.push_back(other),
            }
        }
    }

    fn closed(&mut self, conn: ConnId) {
        for engine in self.slots.iter().filter_map(|s| s.engine.as_ref()) {
            let _ = engine.commands.send(Command::Closed(conn));
        }
        if self.browsers.closed(conn) {
            self.end_prompt();
        }
        self.agents_closed(conn);
        if self.draft_owners.remove(&conn) && self.draft_owners.is_empty() {
            self.give_up_draft();
        }
    }

    /// Nobody is setting up the draft any more. If nothing is under way there,
    /// the vault before is selected again.
    fn give_up_draft(&mut self) {
        let serial = self.selected;
        if self.selected_vault().is_some() || !self.has_vaults() {
            return;
        }
        let Some(engine) = self.slot(serial).and_then(|s| s.engine.as_ref()) else {
            return;
        };
        // Asked of the engine, which answers after everything sent before.
        let (reply, unused) = oneshot::channel();
        let _ = engine.commands.send(Command::Unused { reply });
        self.after(unused, move |hub, unused| {
            if unused == Ok(true)
                && hub.selected == serial
                && hub.switching.is_none()
                && hub.draft_owners.is_empty()
            {
                hub.switch_back();
            }
        });
    }

    // -- reports

    /// Takes what the engines have reported by now.
    fn take_reports(&mut self) {
        // Only what waits now, so that a busy engine cannot hold a command back.
        for _ in 0..self.reports.len() {
            let Ok((serial, report)) = self.reports.try_recv() else {
                break;
            };
            self.report(serial, report);
        }
    }

    fn report(&mut self, serial: u64, report: Report) {
        let selected = serial == self.selected;
        if self.slot(serial).is_none() {
            // From an engine that was let go. A secret it wants cleared still is.
            if let Report::Effect(effect @ Effect::ClearClipboard) = report {
                self.effect(effect);
            }
            return;
        }
        match report {
            Report::Event(event) => self.event(serial, event),
            Report::Effect(effect) => {
                if selected {
                    // The browser's question stays, whatever the engine asked.
                    if matches!(effect, Effect::PromptGone)
                        && (self.browsers.asking() || self.agents.asking())
                    {
                        return;
                    }
                } else if matches!(
                    effect,
                    Effect::IdleLimit(_)
                        | Effect::OpenWindow(_)
                        | Effect::JoinWaiting
                        | Effect::JoinGone
                        // No window was opened for it: the one on screen is
                        // somebody else's.
                        | Effect::PromptGone
                ) {
                    return;
                }
                self.effect(effect);
            }
            Report::Here { vault, name } => self.vault_here(serial, vault, name),
            Report::Gone => self.gone(serial),
            Report::Entry { state, attention } => {
                if let Some(slot) = self.slot_mut(serial) {
                    slot.state = state;
                    slot.sign_in = attention;
                    slot.opened |= state == VaultState::Unlocked;
                }
                if selected && state == VaultState::Removed {
                    self.end_prompt();
                    self.fail_waiting(removed);
                }
            }
            Report::Ended => self.ended(serial),
        }
        debug_assert!(
            (self.slots.iter())
                .filter(|s| s.state == VaultState::Unlocked)
                .count()
                <= 1,
            "two vaults are open"
        );
    }

    fn event(&mut self, serial: u64, event: Event) {
        let selected = serial == self.selected;
        let Some(slot) = self.slot_mut(serial) else {
            return;
        };
        match &event {
            Event::Unlocked => {
                slot.state = VaultState::Unlocked;
                slot.opened = true;
            }
            Event::Locked if slot.state == VaultState::Unlocked => slot.state = VaultState::Locked,
            Event::Joining { progress } if slot.vault.is_none() => {
                self.draft_joining = progress
                    .as_ref()
                    .is_some_and(|p| !matches!(p, Joining::Failed { .. }));
            }
            _ => {}
        }
        // Clients see the selected vault only.
        if !selected {
            return;
        }
        match &event {
            Event::JoinRequest(_) => {
                self.join_prompt = true;
                self.agents.cover();
            }
            Event::JoinRequestGone => self.join_prompt = false,
            _ => {}
        }
        let unlocked = event == Event::Unlocked;
        let locked = event == Event::Locked;
        let changed = event == Event::VaultChanged;
        let join_over = matches!(event, Event::Joining { .. }) && !self.draft_joining;
        self.emit(event);
        if unlocked {
            self.answer_waiting();
        }
        if unlocked || changed {
            self.load_sign_in_logins();
        }
        // Also a lock that nobody asked for, as after a removal.
        if locked {
            self.end_sign_in(SignIn::NotSignedIn);
        }
        // Its window closed while the join went on, which kept the draft. Now
        // nothing does. A no-op when a vault is selected.
        if join_over && self.draft_owners.is_empty() {
            self.give_up_draft();
        }
    }

    /// An engine has written its vault, or read its name.
    fn vault_here(&mut self, serial: u64, vault: VaultId, name: String) {
        let Some(slot) = self.slot_mut(serial) else {
            return;
        };
        if slot.vault.is_none() {
            // The draft is a vault now.
            slot.vault = Some(vault);
            slot.added_ms = now_ms();
            slot.state = VaultState::Locked;
            slot.name = name;
            self.draft_owners.clear();
            self.draft_joining = false;
            self.tell_here();
            self.record(serial);
            if serial == self.selected {
                self.store_selected();
            }
        } else if slot.name != name || !slot.recorded {
            slot.name = name;
            self.record(serial);
        }
    }

    fn tell_here(&mut self) {
        let here = self.vaults().map(|(id, _)| id).collect();
        self.here.send_replace(here);
    }

    /// A vault's files are deleted.
    fn gone(&mut self, serial: u64) {
        let Some(at) = self.slots.iter().position(|s| s.serial == serial) else {
            return;
        };
        let selected = serial == self.selected;
        if selected {
            self.end_prompt();
            self.end_sign_in(SignIn::NotSignedIn);
            self.fail_waiting(no_vault);
        }
        // Ends its engine.
        let slot = self.slots.remove(at);
        self.tell_here();
        if let Some(vault) = slot.vault {
            self.previous.take_if(|p| *p == vault);
            if !self.has_vaults() {
                self.forget_computer();
            } else if let Some(computer) = &mut self.computer
                && let Err(error) = computer.forget_vault(vault)
            {
                LOG.error(&error, Metadata::new());
            }
        }
        // A switch under way selects what it was asked to.
        if selected && self.switching.is_none() {
            let next = self
                .previous
                .and_then(|id| self.serial_of(id))
                .or_else(|| self.first_vault());
            let next = next.unwrap_or_else(|| self.new_draft());
            self.select(next);
        }
    }

    /// Removing the last vault leaves nothing of ours on disk.
    fn forget_computer(&mut self) {
        if let Some(computer) = self.computer.take()
            && let Err(error) = computer.delete()
        {
            LOG.error(&error, Metadata::new());
        }
        self.previous = None;
        self.browsers.forget_refusals();
        let default = Settings::default();
        if *self.settings.borrow() != default {
            self.settings.send_replace(default);
            self.effect(Effect::IdleLimit(default.idle_minutes));
        }
    }

    fn damaged_slot(&self, vault: VaultId) -> Option<u64> {
        self.vaults()
            .find(|(id, slot)| *id == vault && slot.engine.is_none())
            .map(|(_, slot)| slot.serial)
    }

    fn remove_damaged(&mut self, vault: VaultId) -> Result<(), Error> {
        let serial = self.damaged_slot(vault).ok_or_else(not_found)?;
        if let Err(error) = delete_vault_dir(&self.root, vault) {
            let file = vault_dir(&self.root, vault).join("vault.db");
            if file.try_exists().unwrap_or(true) {
                return Err(storage(&error));
            }
            LOG.error(
                format!("cannot delete all of the old vault: {error}"),
                Metadata::new(),
            );
        }
        LOG.log(
            "removed a damaged vault",
            metadata! { "vault" => vault.short() },
        );
        self.gone(serial);
        Ok(())
    }

    /// An engine's thread ended without being let go: it failed. Its keys are
    /// gone with it.
    fn ended(&mut self, serial: u64) {
        LOG.error("an engine stopped unexpectedly", Metadata::new());
        let selected = serial == self.selected;
        if self.slot(serial).is_some_and(|s| s.vault.is_none()) {
            self.slots.retain(|s| s.serial != serial);
            self.draft_owners.clear();
            self.draft_joining = false;
            if selected && self.switching.is_none() {
                let draft = self.new_draft();
                self.select(draft);
            }
            return;
        }
        let Some(slot) = self.slot_mut(serial) else {
            return;
        };
        let was_open = slot.state == VaultState::Unlocked;
        slot.engine = None;
        slot.state = VaultState::Damaged;
        if selected {
            self.end_prompt();
            self.end_sign_in(SignIn::NotSignedIn);
            self.fail_waiting(damaged);
            if was_open {
                self.emit(Event::Locked);
                self.effect(Effect::ClearClipboard);
            }
        }
    }

    // -- computer.db

    /// `computer.db`, made together with the first vault. `None` when it cannot
    /// be: the vaults work without it, and it is tried again the next time.
    fn computer(&mut self) -> Option<&mut Computer> {
        if self.computer.is_none() && self.has_vaults() {
            match self.make_computer() {
                Ok(computer) => self.computer = Some(computer),
                Err(error) => LOG.error(
                    format!("cannot write computer.db: {error}"),
                    Metadata::new(),
                ),
            }
        }
        self.computer.as_mut()
    }

    fn need_computer(&mut self) -> Result<&mut Computer, Error> {
        self.computer()
            .ok_or_else(|| fail(Code::Storage, "Voult could not read or save your vault."))
    }

    /// With everything that is known, also what an earlier failure left out.
    fn make_computer(&self) -> Result<Computer, StoreError> {
        let mut computer = match Computer::open(&self.root)? {
            Some(computer) => computer,
            None => Computer::create(&self.root)?,
        };
        for (id, slot) in self.vaults() {
            computer.put_vault(id, &slot.name, slot.added_ms)?;
        }
        computer.put_state(SETTINGS, &*self.settings.borrow())?;
        if let Some(id) = self.selected_vault() {
            computer.put_state(SELECTED, &id.0)?;
        }
        Ok(computer)
    }

    /// Writes a vault's name, which also adds it to the list on disk.
    fn record(&mut self, serial: u64) {
        let Some((vault, name, added_ms)) = self
            .slot(serial)
            .and_then(|s| Some((s.vault?, s.name.clone(), s.added_ms)))
        else {
            return;
        };
        let written = match self.computer() {
            Some(computer) => computer
                .put_vault(vault, &name, added_ms)
                .map_err(|error| LOG.error(&error, Metadata::new()))
                .is_ok(),
            None => false,
        };
        if let Some(slot) = self.slot_mut(serial) {
            slot.recorded = written;
        }
    }

    /// The draft is never stored as the selection.
    fn store_selected(&mut self) {
        if let Some(id) = self.selected_vault()
            && let Some(computer) = self.computer()
            && let Err(error) = computer.put_state(SELECTED, &id.0)
        {
            LOG.warn(
                format!("cannot save the selection: {error}"),
                Metadata::new(),
            );
        }
    }

    /// Nothing asks any more: every engine ends, and is waited for.
    async fn stop(mut self) {
        let alive: Vec<_> = self
            .slots
            .drain(..)
            .filter_map(|slot| slot.engine)
            .map(|engine| engine.alive)
            .collect();
        for mut alive in alive {
            while alive.changed().await.is_ok() {}
        }
    }
}
