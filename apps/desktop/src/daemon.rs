//! The one connection to `voultd` (DESIGN 2).
//!
//! Views never touch the socket. They call [`request`], which returns a task,
//! and observe the [`Session`] entity for the status, the item list and the
//! daemon's events (`cx.subscribe` with [`Event`]).
//!
//! **Lock rule.** Leaving the unlocked state bumps an epoch, empties the list
//! and emits `Event::Locked`. A reply to a request sent in an earlier epoch is
//! replaced by `Code::Locked`, so late vault content can never reach a view.
//!
//! **Switch rule.** Leaving a vault for another one does the same and forgets the
//! status too, before the daemon is asked ([`select_vault`]) or as soon as it
//! says that somebody else switched. Nothing of the vault before, and no late
//! reply about it, can be drawn under the name of the next.

use std::collections::HashMap;
use std::io;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::{mpsc as async_mpsc, oneshot};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, Global, Image, ImageFormat, RenderImage,
    SharedString, SvgRenderer, Task,
};
use logger::Metadata;
use voult_core::VaultId;
use voult_proto::app::{ItemRow, List, Notice, Reply, Request, Status, VaultEntry, VaultState};
use voult_proto::{Code, Envelope, Error, Event, FrameError, MAX_APP, Role, ServerMessage, client};

use crate::{LOG, bus, programs, ui};

/// How long a started daemon gets before the app says it is not running.
const START_TIMEOUT: Duration = Duration::from_secs(5);
const ACTIVITY_EVERY: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Link {
    Connecting,
    Up,
    /// Not connected; the text says what to do.
    Down(&'static str),
}

enum Incoming {
    Up(mpsc::Sender<Envelope<Request>>),
    Message(Box<ServerMessage<Reply>>),
    Down(&'static str),
}

/// Where the list stands, so that "not there yet" never reads as "empty".
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Listing {
    Loading,
    Ready,
    /// The daemon's message.
    Failed(SharedString),
}

type Pending = oneshot::Sender<Result<Reply, Error>>;

pub struct Session {
    pub link: Link,
    /// `None` until the first answer, and again from a switch until the daemon
    /// has described the vault switched to.
    pub status: Option<Status>,
    /// Set from a switch until that answer.
    pub switching: bool,
    /// The last vault that was selected, to go back to from "Add a vault".
    last_vault: Option<VaultId>,
    /// Empty unless unlocked.
    pub list: Arc<List>,
    pub listing: Listing,
    /// Decoded site icons, by origin. Kept here and not in GPUI's asset cache, so
    /// that locking drops them with the list.
    icons: HashMap<String, Arc<RenderImage>>,
    /// Replies may come out of order: only the last `List` asked for counts.
    list_asked: u64,
    epoch: u64,
    out: Option<mpsc::Sender<Envelope<Request>>>,
    pending: HashMap<u64, Pending>,
    next_id: u64,
    last_activity: Option<Instant>,
    start: Arc<AtomicBool>,
}

impl EventEmitter<Event> for Session {}

struct Daemon(Entity<Session>);
impl Global for Daemon {}

pub fn session(cx: &App) -> Entity<Session> {
    cx.global::<Daemon>().0.clone()
}

fn offline() -> Error {
    Error {
        code: Code::Offline,
        message: "Voult is not running. Start it and try again.".into(),
    }
}

fn stale() -> Error {
    Error {
        code: Code::Locked,
        message: "Voult was locked.".into(),
    }
}

/// Connects in the background. With `autostart` a missing daemon is started.
pub fn start(cx: &mut App, autostart: bool) {
    let start = Arc::new(AtomicBool::new(autostart));
    let (tx, mut rx) = async_mpsc::unbounded();
    let flag = start.clone();
    std::thread::spawn(move || connection(tx, &flag));
    let session = cx.new(|_| Session {
        link: Link::Connecting,
        status: None,
        switching: false,
        last_vault: None,
        list: Arc::default(),
        listing: Listing::Loading,
        icons: HashMap::new(),
        list_asked: 0,
        epoch: 0,
        out: None,
        pending: HashMap::new(),
        next_id: 0,
        last_activity: None,
        start,
    });
    cx.set_global(Daemon(session.clone()));
    cx.spawn(async move |cx| {
        while let Some(incoming) = rx.next().await {
            session.update(cx, |session, cx| session.receive(incoming, cx));
        }
    })
    .detach();
}

/// Sends `request` and resolves with the daemon's answer.
pub fn request(cx: &mut App, request: Request) -> Task<Result<Reply, Error>> {
    let session = session(cx);
    let (reply, epoch) = session.update(cx, |s, _| (s.send(request), s.epoch));
    cx.spawn(async move |cx| {
        let answer = reply.await.unwrap_or_else(|_| Err(offline()));
        if session.read_with(cx, |s, _| s.epoch) != epoch {
            return Err(stale());
        }
        answer
    })
}

/// The user turned to Voult: told at once, because the daemon looks for what
/// another computer left (a request to join) when it hears of it.
pub fn focused(cx: &mut App) {
    session(cx).update(cx, |s, _| s.last_activity = None);
    activity(cx);
}

/// Call on real input; reaches the daemon at most once a minute.
pub fn activity(cx: &mut App) {
    let due = session(cx).update(cx, |s, _| {
        let due = s.unlocked()
            && s.last_activity
                .is_none_or(|t| t.elapsed() >= ACTIVITY_EVERY);
        if due {
            s.last_activity = Some(Instant::now());
        }
        due
    });
    if due {
        request(cx, Request::Activity).detach();
    }
}

/// Selects another vault, or with `None` a place for a new one. Everything of
/// the vault before is dropped here first, views included: the request leaves
/// only after the windows have seen that there is nothing to show.
pub fn select_vault(cx: &mut App, vault: Option<VaultId>) {
    let session = session(cx);
    if session.read(cx).out.is_none() {
        return;
    }
    session.update(cx, |s, cx| s.leave(cx));
    // Runs after the observers that the line above woke.
    cx.defer(move |cx| {
        let reply = request(cx, Request::SelectVault { vault });
        // The daemon answers in order, so this describes the new one. It also
        // brings back the old one if the switch is refused.
        session.update(cx, |s, cx| s.refresh(cx));
        cx.spawn(async move |cx| match reply.await {
            Err(error) if error.code != Code::Locked => {
                LOG.warn(
                    format_args!("the vault was not switched: {:?}", error.code),
                    Metadata::new(),
                );
                cx.update(|cx| ui::toast(cx, error.message));
            }
            _ => {}
        })
        .detach();
    });
}

/// Locks at once on this side, then tells the daemon.
pub fn lock(cx: &mut App) {
    session(cx).update(cx, |s, cx| s.locked(cx));
    request(cx, Request::Lock).detach();
}

impl Session {
    pub fn state(&self) -> Option<VaultState> {
        self.status.as_ref().map(|s| s.state)
    }

    pub fn unlocked(&self) -> bool {
        self.state() == Some(VaultState::Unlocked)
    }

    /// Every vault on this computer, as last heard.
    pub fn vaults(&self) -> &[VaultEntry] {
        self.status.as_ref().map_or(&[], |s| &s.vaults)
    }

    /// The selected vault. `None` while a new one is being added.
    pub fn vault(&self) -> Option<VaultId> {
        self.status.as_ref()?.vault_id
    }

    /// Where "Back" from "Add a vault" leads: the vault selected before, or the
    /// first if that one is gone or was never seen by this process.
    pub fn previous_vault(&self) -> Option<&VaultEntry> {
        previous(self.vaults(), self.last_vault)
    }

    pub fn notices(&self) -> Vec<Notice> {
        let status = self.status.iter();
        status.flat_map(|s| s.notices.iter().cloned()).collect()
    }

    pub fn dismiss(&mut self, notice: Notice, cx: &mut Context<Self>) {
        if let Some(status) = &mut self.status {
            status.notices.retain(|n| n != &notice);
        }
        self.call(Request::DismissNotice { notice }, cx, |_, _, _| {});
        cx.notify();
    }

    pub fn dismiss_take_back_undone(&mut self, cx: &mut Context<Self>) {
        if let Some(status) = &mut self.status {
            status.take_back_undone = false;
        }
        self.call(Request::DismissTakeBackUndone, cx, |_, _, _| {});
        cx.notify();
    }

    /// The user asks for the daemon to be started again: "Start Voult", or
    /// opening the app once more.
    pub fn start_daemon(&mut self, cx: &mut Context<Self>) {
        self.start.store(true, Ordering::SeqCst);
        self.link = Link::Connecting;
        cx.notify();
    }

    fn send(&mut self, request: Request) -> oneshot::Receiver<Result<Reply, Error>> {
        let (tx, rx) = oneshot::channel();
        self.next_id += 1;
        let id = self.next_id;
        if let Some(out) = &self.out
            && out.send(Envelope { id, body: request }).is_ok()
        {
            self.pending.insert(id, tx);
        }
        // Otherwise `tx` drops here and the caller reads it as offline.
        rx
    }

    /// The items and their pictures.
    fn forget_items(&mut self, cx: &mut Context<Self>) {
        self.list = Arc::default();
        self.listing = Listing::Loading;
        for (_, icon) in self.icons.drain() {
            // Out of the windows' textures too, which would outlive the lock.
            cx.drop_image(icon, None);
        }
    }

    /// Forgets everything about the selected vault, the status too: another one
    /// is coming. Replies to what was asked before count for nothing.
    fn leave(&mut self, cx: &mut Context<Self>) {
        self.forget_items(cx);
        self.epoch += 1;
        self.status = None;
        self.switching = true;
        LOG.log("leaving the vault, views cleared", Metadata::new());
        cx.emit(Event::Locked);
        cx.notify();
    }

    /// Forgets everything that came from inside the vault.
    fn locked(&mut self, cx: &mut Context<Self>) {
        let unlocked = self.unlocked();
        // The name stays: this computer keeps it readable for the lock screen.
        if let Some(status) = &mut self.status
            && status.state == VaultState::Unlocked
        {
            status.state = VaultState::Locked;
        }
        self.forget_items(cx);
        if unlocked {
            self.epoch += 1;
            LOG.log("vault locked, views cleared", Metadata::new());
            cx.emit(Event::Locked);
        }
        cx.notify();
    }

    fn receive(&mut self, incoming: Incoming, cx: &mut Context<Self>) {
        match incoming {
            Incoming::Up(out) => {
                LOG.log("connected to the daemon", Metadata::new());
                self.out = Some(out);
                self.link = Link::Up;
                self.call(Request::Subscribe, cx, |_, _, _| {});
                self.refresh(cx);
                cx.notify();
            }
            Incoming::Down(why) => {
                if self.link == Link::Up {
                    LOG.warn("lost the connection to the daemon", Metadata::new());
                }
                self.locked(cx);
                // The next daemon starts locked, and may hold another vault.
                self.status = None;
                self.switching = false;
                self.out = None;
                self.pending.clear();
                self.link = Link::Down(why);
                cx.notify();
            }
            Incoming::Message(message) => match *message {
                ServerMessage::Reply { id, result } => {
                    if let Some(waiting) = self.pending.remove(&id) {
                        // The caller may be gone; dropping the reply wipes it.
                        let _ = waiting.send(result);
                    }
                }
                ServerMessage::Event(event) => self.event(event, cx),
            },
        }
    }

    fn event(&mut self, event: Event, cx: &mut Context<Self>) {
        if event == Event::Locked {
            self.locked(cx);
            self.refresh(cx);
            return;
        }
        if event == Event::VaultSelected {
            // Somebody else switched: the browser extension, or the daemon after
            // a removal. Without a vault here there is nothing to drop, which
            // is so while our own switch is under way and while a new vault is
            // being written: its answers must still arrive.
            if self.vault().is_some() {
                self.leave(cx);
            }
            self.refresh(cx);
            cx.emit(event);
            return;
        }
        if let Some(status) = &mut self.status {
            match &event {
                Event::Unlocked => status.state = VaultState::Unlocked,
                Event::SyncStatus(sync) => status.sync = sync.clone(),
                Event::JoinRequest(prompt) => status.join = Some(prompt.clone()),
                Event::JoinRequestGone => status.join = None,
                Event::BrowserRequest(prompt) => status.browser = Some(prompt.clone()),
                Event::BrowserApproved | Event::BrowserRequestGone => status.browser = None,
                Event::Joining { progress } => status.joining = progress.clone(),
                Event::RecoveryFileLost { lost } => status.recovery_file_lost = *lost,
                Event::Notice(notice) => {
                    if !status.notices.contains(notice) {
                        status.notices.push(notice.clone());
                    }
                }
                Event::TakeBackUndone => status.take_back_undone = true,
                // No data comes with these: the status is asked for below. The
                // one to browsers is not for the app.
                Event::SignInRequest
                | Event::SignInRequestGone
                | Event::SignInWaiting
                | Event::VaultChanged
                | Event::VaultSelected
                | Event::VaultsChanged
                | Event::Locked => {}
            }
        }
        match event {
            Event::Unlocked => {
                self.refresh(cx);
                self.load_list(cx);
            }
            Event::VaultChanged => {
                self.refresh(cx);
                self.load_list(cx);
            }
            Event::VaultsChanged | Event::SignInRequest | Event::SignInRequestGone => {
                self.refresh(cx)
            }
            _ => {}
        }
        cx.emit(event);
        cx.notify();
    }

    /// Runs `then` with a successful reply, unless the vault was locked meanwhile.
    fn call(
        &mut self,
        request: Request,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Reply, &mut Context<Self>) + 'static,
    ) {
        let (reply, epoch) = (self.send(request), self.epoch);
        cx.spawn(async move |this, cx| match reply.await {
            Ok(Ok(reply)) => {
                let _ = this.update(cx, |this, cx| {
                    if this.epoch == epoch {
                        then(this, reply, cx)
                    }
                });
            }
            Ok(Err(error)) if error.code != Code::Locked => {
                LOG.warn(
                    format_args!("daemon refused a status request: {:?}", error.code),
                    Metadata::new(),
                );
            }
            _ => {}
        })
        .detach();
    }

    /// Asks for the status again; views call this after answering a prompt.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.call(Request::Status, cx, |this, reply, cx| {
            let Reply::Status(status) = reply else { return };
            // Another vault without having been told: the same rule.
            if this.vault().is_some() && this.vault() != status.vault_id {
                this.forget_items(cx);
                this.epoch += 1;
            }
            if status.state != VaultState::Unlocked {
                this.locked(cx);
            }
            let unlocked_now = status.state == VaultState::Unlocked && !this.unlocked();
            this.last_vault = status.vault_id.or(this.last_vault);
            this.status = Some(status);
            this.switching = false;
            if unlocked_now {
                cx.emit(Event::Unlocked);
                this.load_list(cx);
            }
            cx.notify();
        });
    }

    /// Fetches the list again, for "Try again".
    pub fn load_list(&mut self, cx: &mut Context<Self>) {
        self.list_asked += 1;
        let (reply, asked, epoch) = (self.send(Request::List), self.list_asked, self.epoch);
        if matches!(self.listing, Listing::Failed(_)) {
            self.listing = Listing::Loading;
            cx.notify();
        }
        cx.spawn(async move |this, cx| {
            let Ok(reply) = reply.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch || this.list_asked != asked || !this.unlocked() {
                    return;
                }
                match reply {
                    Ok(Reply::List(list)) => {
                        this.list = Arc::new(list);
                        this.listing = Listing::Ready;
                        this.load_icons(cx);
                    }
                    Ok(_) => return,
                    Err(error) => {
                        LOG.warn(
                            format_args!("the list did not load: {:?}", error.code),
                            Metadata::new(),
                        );
                        this.listing = Listing::Failed(error.message.into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn icon(&self, row: &ItemRow) -> Option<Arc<RenderImage>> {
        self.icons.get(row.icon.as_ref()?).cloned()
    }

    /// Fetches the icons if the list names one that is not here yet. A kept icon
    /// is not replaced later, so the ones already decoded stay.
    fn load_icons(&mut self, cx: &mut Context<Self>) {
        let list = self.list.clone();
        let mut named = list
            .items
            .iter()
            .chain(&list.trash)
            .filter_map(|r| r.icon.as_ref());
        if named.all(|origin| self.icons.contains_key(origin)) {
            return;
        }
        let epoch = self.epoch;
        self.call(Request::Icons, cx, move |this, reply, cx| {
            let Reply::Icons(mut icons) = reply else {
                return;
            };
            icons.retain(|origin, _| !this.icons.contains_key(origin));
            let renderer = cx.svg_renderer();
            let decoded = cx.background_spawn(async move {
                let icons = icons.into_iter();
                icons
                    .filter_map(|(origin, icon)| Some((origin, decode_icon(&icon, &renderer)?)))
                    .collect::<Vec<_>>()
            });
            cx.spawn(async move |this, cx| {
                let decoded = decoded.await;
                let _ = this.update(cx, |this, cx| {
                    // Locked while decoding: they must not come back.
                    if this.epoch == epoch && this.unlocked() {
                        this.icons.extend(decoded);
                        cx.notify();
                    }
                });
            })
            .detach();
        });
    }
}

fn previous(vaults: &[VaultEntry], last: Option<VaultId>) -> Option<&VaultEntry> {
    let found = vaults.iter().find(|v| Some(v.id) == last);
    found.or_else(|| vaults.first())
}

/// `None` for an icon that is not what the daemon should have let through, or is
/// damaged: the item then keeps its letter.
fn decode_icon(icon: &str, renderer: &SvgRenderer) -> Option<Arc<RenderImage>> {
    let png = voult_core::icon::decode(icon)?;
    let image = Image::from_bytes(ImageFormat::Png, png);
    image.to_image_data(renderer.clone()).ok()
}

/// The connection thread: connect, read until it breaks, try again.
fn connection(to_app: async_mpsc::UnboundedSender<Incoming>, start: &AtomicBool) {
    let mut down_since = Instant::now();
    let mut pause = Duration::from_millis(50);
    let mut reported = false;
    // Set while a daemon we were asked to start is not yet answering.
    let mut started: Option<Arc<AtomicBool>> = None;
    let report = |incoming| to_app.unbounded_send(incoming).is_ok();
    loop {
        match client::connect(Role::App) {
            Ok(mut stream) => {
                started = None;
                // A daemon that stops now was stopped on purpose (an upgrade,
                // a removal, the user): only the user asks for another.
                start.store(false, Ordering::SeqCst);
                let (out, requests) = mpsc::channel::<Envelope<Request>>();
                let Ok(mut writer) = stream.try_clone() else {
                    return;
                };
                std::thread::spawn(move || {
                    for envelope in requests {
                        let sent = voult_proto::write(&mut writer, &envelope);
                        if sent.is_err() {
                            let _ = writer.shutdown(std::net::Shutdown::Both);
                            return;
                        }
                    }
                });
                if !report(Incoming::Up(out)) {
                    return;
                }
                loop {
                    match voult_proto::read::<ServerMessage<Reply>>(&mut stream, MAX_APP) {
                        Ok(Some(message)) => {
                            if !report(Incoming::Message(Box::new(message))) {
                                return;
                            }
                        }
                        Ok(None) => break,
                        Err(error) => {
                            LOG.error(format_args!("reading: {error}"), Metadata::new());
                            break;
                        }
                    }
                }
                let _ = stream.shutdown(std::net::Shutdown::Both);
                if !report(Incoming::Down("Voult stopped running.")) {
                    return;
                }
                reported = true;
                down_since = Instant::now();
                pause = Duration::from_millis(200);
            }
            Err(error) => {
                if start.swap(false, Ordering::SeqCst) {
                    started = Some(start_daemon());
                    down_since = Instant::now();
                    pause = Duration::from_millis(50);
                    reported = false;
                } else if started.as_ref().is_some_and(|x| x.load(Ordering::SeqCst))
                    && down_since.elapsed() < START_TIMEOUT
                {
                    // It gave up, for example because the one before it was
                    // still quitting and held the lock.
                    started = Some(start_daemon());
                }
                let why = match error {
                    FrameError::Io(_) => "Start it to get to your passwords.",
                    _ => "Voult was updated. Restart your computer or stop the old Voult.",
                };
                if !reported && down_since.elapsed() >= START_TIMEOUT {
                    reported = true;
                    if !report(Incoming::Down(why)) {
                        return;
                    }
                }
            }
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_secs(1));
    }
}

/// Connects before there is an app, starting the daemon if there is none.
pub fn reach() -> Option<UnixStream> {
    let since = Instant::now();
    let mut started: Option<Arc<AtomicBool>> = None;
    loop {
        match client::connect(Role::App) {
            Ok(stream) => return Some(stream),
            Err(_) if since.elapsed() >= START_TIMEOUT => return None,
            // Again if it gave up: the one before it may still be quitting.
            Err(_) if started.as_ref().is_none_or(|x| x.load(Ordering::SeqCst)) => {
                started = Some(start_daemon());
            }
            Err(_) => {}
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Starts the `voultd` next to this binary (or `VOULT_DAEMON`, in a build that
/// is not installed), detached. The flag turns true if that process ends.
fn start_daemon() -> Arc<AtomicBool> {
    let exited = Arc::new(AtomicBool::new(false));
    let Some(path) = programs::path("VOULT_DAEMON", "voultd") else {
        return exited;
    };
    let spawned: io::Result<_> = bus::child(&mut Command::new(&path))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // Its own group: closing a terminal must not take the daemon along.
        .process_group(0)
        .spawn();
    match spawned {
        Ok(mut child) => {
            LOG.log("started the daemon", Metadata::new());
            // Reaped if it exits, for example because one was already running.
            let exited = exited.clone();
            std::thread::spawn(move || {
                let _ = child.wait();
                exited.store(true, Ordering::SeqCst);
            });
        }
        Err(error) => LOG.error(
            format_args!("cannot start the daemon: {error}"),
            Metadata::new(),
        ),
    }
    exited
}

#[cfg(test)]
mod tests {
    // Not `super::*`: `gpui::*` brings in a `test` macro that shadows the built-in one.
    use voult_core::VaultId;

    use super::previous;
    use crate::vaults::tests::vault;

    #[test]
    fn back_goes_to_the_vault_before() {
        let vaults = [vault(1, "Personal"), vault(2, "Work")];
        let found = |last| previous(&vaults, last).map(|v| v.id.0[0]);
        assert_eq!(found(Some(VaultId([2; 32]))), Some(2));
        // Gone, or never seen by this process.
        assert_eq!(found(Some(VaultId([9; 32]))), Some(1));
        assert_eq!(found(None), Some(1));
        assert_eq!(previous(&[], None), None);
    }
}
