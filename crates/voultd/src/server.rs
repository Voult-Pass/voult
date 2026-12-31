//! The socket (DESIGN sections 1 and 4). Each connection has its own reader and
//! writer, so a slow or stuck client only delays itself.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixListener as StdListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use logger::{Logger, Metadata, VoultContext, VoultLogger, metadata};
use serde::Serialize;
use serde::de::{DeserializeOwned, IgnoredAny};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Semaphore, broadcast, mpsc, oneshot, watch};
use tokio::task::JoinSet;
use voult_proto::{
    Code, Envelope, Error, Event, Hello, HelloReply, MAX_APP, MAX_BROWSER, PROTOCOL, Role,
    ServerMessage, agent, app, browser,
};
use zeroize::Zeroizing;

use crate::engine::{Command, ConnId, Handle};

const LOG: VoultLogger = Logger::create(VoultContext::Socket);

const MAX_CLIENTS: usize = 64;
/// Apart from the others, so that agents cannot keep the app out.
const MAX_AGENTS: usize = 8;
const AGENT_IDLE: Duration = Duration::from_secs(70);
/// A connection that has this many unanswered requests is not read further.
/// Requests that wait for the user are counted apart and refused beyond it, so
/// they can neither hold back a `Lock` nor hide that the client has gone.
const MAX_IN_FLIGHT: usize = 32;
const MAX_HELLO: usize = 4096;
const HELLO_WAIT: Duration = Duration::from_secs(5);
/// A client that does not take a message for this long is dropped.
const WRITE_WAIT: Duration = Duration::from_secs(30);
/// The browser helper's file name.
pub(crate) const HELPER: &str = "voult-browser-host";

/// The two ways in. What a connection may ask is decided by which it came
/// through, before by what it says it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    /// `daemon.sock`, for Voult's own programs. `group`: the one that only the
    /// installed ones have, as the kernel vouches for on every connection.
    Main { group: Option<u32> },
    /// `agent.sock`, for every program of the user.
    Agents,
}

impl Door {
    fn name(self) -> &'static str {
        match self {
            Self::Main { .. } => "daemon.sock",
            Self::Agents => "agent.sock",
        }
    }

    fn admits(self, role: Role) -> bool {
        (self == Self::Agents) == (role == Role::Agent)
    }

    /// The largest message of a role, either way.
    fn max(role: Role) -> usize {
        match role {
            Role::App => MAX_APP,
            Role::Browser => MAX_BROWSER,
            Role::Agent => agent::MAX_AGENT,
        }
    }
}

/// The group of Voult's installed programs: that of the app beside this
/// program, if root put it there set-group-id. A build run from `target/` has
/// none, and only the user is checked there.
pub fn own_group() -> io::Result<Option<u32>> {
    let app = std::env::current_exe()?.with_file_name("voult-app");
    match fs::metadata(&app) {
        Ok(found) => {
            let group = group_of(found.uid(), found.mode(), found.gid());
            // For a moment in every upgrade, until the package's script has run.
            // Without the group this daemon would take any program for the app.
            if group.is_none() && found.uid() == 0 && app.starts_with("/usr") {
                return Err(io::Error::other("its installation is not finished"));
            }
            Ok(group)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn group_of(owner: u32, mode: u32, group: u32) -> Option<u32> {
    const SET_GROUP_ID: u32 = 0o2000;
    (owner == 0 && mode & SET_GROUP_ID != 0).then_some(group)
}

fn socket(dir: &Path, door: Door) -> PathBuf {
    dir.join(door.name())
}

/// `$XDG_RUNTIME_DIR/voult`, created private.
pub fn runtime_dir() -> io::Result<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR is not set"))?;
    private_dir(&base.join("voult"))
}

fn private_dir(dir: &Path) -> io::Result<PathBuf> {
    match DirBuilder::new().mode(0o700).create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    // Not followed: a link could point somewhere others can write.
    let found = fs::symlink_metadata(dir)?;
    if !found.is_dir() || found.uid() != rustix::process::getuid().as_raw() {
        return Err(io::Error::other("the voult runtime directory is not ours"));
    }
    fs::set_permissions(dir, Permissions::from_mode(0o700))?;
    Ok(dir.to_owned())
}

/// Takes `daemon.lock`. The lock lasts as long as the returned file is open.
pub fn lock(dir: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(dir.join("daemon.lock"))?;
    rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)?;
    Ok(file)
}

/// Whether `daemon.lock` in `dir` is no longer the file this daemon holds.
pub fn abandoned(dir: &Path, lock: &File) -> bool {
    match (fs::metadata(dir.join("daemon.lock")), lock.metadata()) {
        (Ok(there), Ok(held)) => (there.dev(), there.ino()) != (held.dev(), held.ino()),
        (Err(error), _) => error.kind() == io::ErrorKind::NotFound,
        _ => false,
    }
}

/// Binds the socket. Only call while holding [`lock`]: any socket already there
/// is then left over from a daemon that died.
///
/// The group this process has now is what clients see of it, for as long as the
/// socket is there.
pub fn bind(dir: &Path, door: Door) -> io::Result<StdListener> {
    let path = socket(dir, door);
    match fs::remove_file(&path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let listener = StdListener::bind(&path)?;
    listener.set_nonblocking(true)?;
    fs::set_permissions(&path, Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub fn remove_sockets(dir: &Path) {
    for door in [Door::Main { group: None }, Door::Agents] {
        let _ = fs::remove_file(socket(dir, door));
    }
}

pub struct Server {
    handle: Handle,
    /// Last request that shows the user is there; the fallback idle timer.
    activity: watch::Sender<Instant>,
    next: AtomicU64,
    /// Subscribed app connections that can show a prompt.
    apps: Arc<AtomicUsize>,
    slots: Arc<Semaphore>,
    agent_slots: Arc<Semaphore>,
}

impl Server {
    pub fn new(handle: Handle, activity: watch::Sender<Instant>) -> Self {
        Self {
            handle,
            activity,
            next: AtomicU64::new(1),
            apps: Arc::default(),
            slots: Arc::new(Semaphore::new(MAX_CLIENTS)),
            agent_slots: Arc::new(Semaphore::new(MAX_AGENTS)),
        }
    }

    pub fn app_connected(&self) -> bool {
        self.apps.load(Ordering::Relaxed) > 0
    }

    pub async fn serve(self: Arc<Self>, listener: UnixListener, door: Door) {
        let slots = match door {
            Door::Main { .. } => &self.slots,
            Door::Agents => &self.agent_slots,
        };
        loop {
            let stream = match listener.accept().await {
                Ok((stream, _)) => stream,
                Err(error) => {
                    LOG.warn(format!("accept failed: {error}"), Metadata::new());
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let peer = match stream.peer_cred() {
                Ok(peer) if peer.uid() == rustix::process::getuid().as_raw() => peer,
                _ => {
                    LOG.warn("refused a connection from another user", Metadata::new());
                    continue;
                }
            };
            if let Door::Main { group: Some(group) } = door
                && peer.gid() != group
            {
                LOG.warn(
                    "refused a program that is not one of Voult's",
                    Metadata::new(),
                );
                continue;
            }
            let Ok(slot) = slots.clone().try_acquire_owned() else {
                LOG.warn("too many clients; refused a connection", Metadata::new());
                continue;
            };
            let server = self.clone();
            tokio::spawn(async move {
                server.connection(stream, peer.pid(), door).await;
                drop(slot);
            });
        }
    }

    async fn connection(&self, stream: UnixStream, pid: Option<i32>, door: Door) {
        let (mut read, mut write) = stream.into_split();
        let hello = tokio::time::timeout(HELLO_WAIT, read_frame(&mut read, MAX_HELLO)).await;
        let Ok(Ok(Some(body))) = hello else {
            LOG.debug("a client left without saying hello", Metadata::new());
            return;
        };
        let Ok(hello) = serde_json::from_slice::<Hello>(&body) else {
            LOG.warn("a client sent a malformed hello", Metadata::new());
            return;
        };
        if !door.admits(hello.role) {
            LOG.warn("a client came to the wrong socket", Metadata::new());
            return;
        }
        let ours = HelloReply {
            protocol: PROTOCOL,
            version: env!("CARGO_PKG_VERSION").to_owned(),
        };
        let Some(frame) = encode(&ours, MAX_BROWSER) else {
            return;
        };
        if send(&mut write, &frame).await.is_err() {
            return;
        }
        if hello.protocol != PROTOCOL {
            LOG.warn(
                "a client speaks another protocol version",
                metadata! { "protocol" => hello.protocol },
            );
            return;
        }

        // Before the first request, so a question raised by it can name the program.
        let behind = match hello.role {
            Role::App => None,
            Role::Browser => Some(pid.and_then(browser_behind)),
            Role::Agent => Some(pid.and_then(agent_behind)),
        };
        // Anybody can start our browser host and speak through it.
        if hello.role == Role::Browser
            && matches!(door, Door::Main { group: Some(_) })
            && !behind.flatten().is_some_and(is_browser)
        {
            LOG.warn(
                "refused a browser host that no known browser started",
                Metadata::new(),
            );
            return;
        }

        let conn = ConnId(self.next.fetch_add(1, Ordering::Relaxed));
        LOG.debug(
            "client connected",
            metadata! { "conn" => conn.0, "browser" => hello.role == Role::Browser },
        );
        if let Some(behind) = behind {
            let _ = self.handle.commands.send(Command::Peer {
                conn,
                role: hello.role,
                program: behind.and_then(executable).map(shown_path),
                pid: behind,
            });
        }
        let (out, queue) = mpsc::channel(MAX_IN_FLIGHT);
        let writer = tokio::spawn(write_loop(write, queue, hello.role));
        self.read_loop(conn, hello.role, pid, &mut read, out).await;
        // The reader dropped every sender, so the writer ends once it has sent
        // what was queued. A stuck client is cut off by the write deadline.
        let _ = writer.await;
        let _ = self.handle.commands.send(Command::Closed(conn));
        LOG.debug("client disconnected", metadata! { "conn" => conn.0 });
    }

    async fn read_loop(
        &self,
        conn: ConnId,
        role: Role,
        pid: Option<i32>,
        read: &mut OwnedReadHalf,
        out: mpsc::Sender<Out>,
    ) {
        let max = Door::max(role);
        let slots = Arc::new(Semaphore::new(MAX_IN_FLIGHT));
        let unlocks = Arc::new(Semaphore::new(MAX_IN_FLIGHT));
        // Dropped on return, which cancels replies nobody will read.
        let mut waiting = JoinSet::new();
        let mut subscribed = false;
        // Held while the connection lives; dropping it uncounts the app.
        let mut _prompter = None;
        loop {
            while waiting.try_join_next().is_some() {}
            // Cancelling a half-read frame is fine: the connection ends.
            let frame = tokio::select! {
                frame = read_frame(read, max) => frame,
                () = out.closed() => return,
                // There are few places for agents, and no answer takes as long.
                () = tokio::time::sleep(AGENT_IDLE), if role == Role::Agent => return,
            };
            let body = match frame {
                Ok(Some(body)) => body,
                Ok(None) => return,
                Err(error) => {
                    LOG.warn(
                        format!("closing a connection: {error}"),
                        metadata! { "conn" => conn.0 },
                    );
                    return;
                }
            };
            match role {
                Role::App => {
                    let Some(Envelope { id, body }) =
                        decode::<app::Request>(&body, role, &out).await
                    else {
                        continue;
                    };
                    if is_user_activity(&body) {
                        self.activity.send_replace(Instant::now());
                    }
                    if matches!(body, app::Request::Subscribe) {
                        // Answered here: events are the socket's business.
                        if !subscribed {
                            subscribed = true;
                            _prompter = can_prompt(pid).then(|| Counted::new(self.apps.clone()));
                            // A window just opened: look at the mailbox now.
                            if _prompter.is_some() {
                                let (reply, _) = oneshot::channel();
                                let _ = self.handle.commands.send(Command::App {
                                    conn,
                                    request: app::Request::Activity,
                                    reply,
                                });
                            }
                            let _ = out
                                .send(Out::Subscribe(self.handle.events.subscribe()))
                                .await;
                        }
                        let done = ServerMessage::Reply {
                            id,
                            result: Ok(app::Reply::Done),
                        };
                        if let Some(frame) = encode(&done, MAX_APP) {
                            let _ = out.send(Out::Frame(frame)).await;
                        }
                        continue;
                    }
                    let Ok(slot) = slots.clone().acquire_owned().await else {
                        return;
                    };
                    let (reply, answer) = oneshot::channel();
                    if self
                        .handle
                        .commands
                        .send(Command::App {
                            conn,
                            request: body,
                            reply,
                        })
                        .is_err()
                    {
                        return;
                    }
                    let out = out.clone();
                    waiting.spawn(async move {
                        respond(id, answer, &out, MAX_APP).await;
                        drop(slot);
                    });
                }
                Role::Browser => {
                    let Some(Envelope { id, body }) =
                        decode::<browser::Request>(&body, role, &out).await
                    else {
                        continue;
                    };
                    if is_browser_activity(&body) {
                        self.activity.send_replace(Instant::now());
                    }
                    // Browsers have no `Subscribe`: they hear about the lock
                    // from their first `Connect` on.
                    if !subscribed && matches!(body, browser::Request::Connect { .. }) {
                        subscribed = true;
                        let _ = out
                            .send(Out::Subscribe(self.handle.events.subscribe()))
                            .await;
                    }
                    // Both wait for the user.
                    let slot = if matches!(
                        body,
                        browser::Request::RequestUnlock | browser::Request::SwitchVault { .. }
                    ) {
                        let Ok(slot) = unlocks.clone().try_acquire_owned() else {
                            refuse(&out, id, Code::Busy, "Voult is already waiting.").await;
                            continue;
                        };
                        slot
                    } else {
                        let Ok(slot) = slots.clone().acquire_owned().await else {
                            return;
                        };
                        slot
                    };
                    let (reply, answer) = oneshot::channel();
                    if self
                        .handle
                        .commands
                        .send(Command::Browser {
                            conn,
                            request: body,
                            reply,
                        })
                        .is_err()
                    {
                        return;
                    }
                    let out = out.clone();
                    waiting.spawn(async move {
                        respond(id, answer, &out, MAX_BROWSER).await;
                        drop(slot);
                    });
                }
                // Never activity: an agent must not keep the vault open.
                Role::Agent => {
                    let Some(Envelope { id, body }) =
                        decode::<agent::Request>(&body, role, &out).await
                    else {
                        continue;
                    };
                    let Ok(slot) = slots.clone().acquire_owned().await else {
                        return;
                    };
                    let (reply, answer) = oneshot::channel();
                    let command = Command::Agent {
                        conn,
                        request: body,
                        reply,
                    };
                    if self.handle.commands.send(command).is_err() {
                        return;
                    }
                    let out = out.clone();
                    waiting.spawn(async move {
                        respond(id, answer, &out, agent::MAX_AGENT).await;
                        drop(slot);
                    });
                }
            }
        }
    }
}

/// Counts a connection while it lives.
struct Counted(Arc<AtomicUsize>);

impl Counted {
    fn new(count: Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Self(count)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The tray, the developer tool and the app's own unlock and prompt windows
/// subscribe too, but will not show a new prompt. `comm` and `cmdline` are used
/// because the app may hide its `exe` link by being undumpable.
fn can_prompt(pid: Option<i32>) -> bool {
    let Some(pid) = pid else { return true };
    let name = fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
    let arguments = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    !matches!(name.trim_end(), "voult-tray" | "voult-cli")
        && !arguments
            .split(|&b| b == 0)
            .any(|a| a == b"--unlock" || a == b"--prompt")
}

/// The program that is really behind a browser connection, as far as this
/// machine can tell: what started our browser helper, or, when the other end is
/// not our helper, that program itself. The path is what the kernel says in
/// `/proc`, so nothing the program says goes into it.
///
/// The helper cannot be dumped, so its `exe` link is closed to us and only the
/// name it goes by tells that it is one. Any program can take that name, but
/// gains nothing: it could as well run the real helper under a parent of its
/// choice. Either way the path shown is that of a real program.
fn browser_behind(pid: i32) -> Option<i32> {
    let is_helper = match executable(pid) {
        Some(own) if own != std::env::current_exe().ok()?.with_file_name(HELPER) => {
            return Some(pid);
        }
        Some(_) => true,
        None => {
            // The kernel keeps 15 bytes of a name.
            let name = fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
            name.trim_end().as_bytes() == &HELPER.as_bytes()[..15]
        }
    };
    is_helper.then(|| parent(pid)).flatten()
}

/// Whether this is a browser that root installed. It keeps out a script that
/// starts our browser host itself, not one that makes the real browser do it.
fn is_browser(pid: i32) -> bool {
    const BROWSERS: [&str; 6] = [
        "chrome",
        "chromium",
        "chromium-browser",
        "brave",
        "msedge",
        "vivaldi-bin",
    ];
    // The metadata is that of the running file, also after an update.
    let by_root = fs::metadata(format!("/proc/{pid}/exe")).is_ok_and(|exe| exe.uid() == 0);
    let name = executable(pid).and_then(|exe| Some(exe.file_name()?.to_str()?.to_owned()));
    let name = name.as_deref().unwrap_or_default();
    by_root && BROWSERS.contains(&name.strip_suffix(" (deleted)").unwrap_or(name))
}

fn executable(pid: i32) -> Option<PathBuf> {
    fs::read_link(format!("/proc/{pid}/exe")).ok()
}

fn shown_path(path: PathBuf) -> String {
    path.to_string_lossy().into_owned()
}

fn parent(pid: i32) -> Option<i32> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let parent = status.lines().find_map(|l| l.strip_prefix("PPid:"))?;
    parent.trim().parse().ok()
}

/// The agent behind the `voult` command: the first of the programs that started
/// it that says something, so no shell. Only shown, never relied on.
fn agent_behind(pid: i32) -> Option<i32> {
    /// Far more than any agent puts between itself and a command.
    const STEPS: usize = 12;
    const SAY_NOTHING: [&str; 12] = [
        "voult", "sh", "bash", "dash", "zsh", "fish", "busybox", "env", "timeout", "sudo", "nice",
        "xargs",
    ];
    let mut at = pid;
    for _ in 0..STEPS {
        let program = executable(at)?;
        let name = program.file_name()?.to_string_lossy().into_owned();
        if !SAY_NOTHING.contains(&name.as_str()) {
            return Some(at);
        }
        at = parent(at).filter(|&parent| parent > 1)?;
    }
    None
}

/// Requests that only happen because the user did something. Status polls and
/// refreshes after an event must not keep the vault open.
fn is_user_activity(request: &app::Request) -> bool {
    use app::Request as R;
    !matches!(
        request,
        R::Subscribe
            | R::PromptSeen
            | R::Status
            | R::Lock
            | R::Quit
            | R::List
            | R::Icons
            | R::Devices
            | R::Settings
            | R::Browsers
            | R::AgentLog
            | R::Strength { .. }
    )
}

fn is_browser_activity(request: &browser::Request) -> bool {
    use browser::Request as R;
    matches!(
        request,
        R::RequestUnlock
            | R::SwitchVault { .. }
            | R::Fill { .. }
            | R::LinkOrigin { .. }
            | R::Search { .. }
            | R::Reveal { .. }
            | R::Save { .. }
            | R::Update { .. }
            | R::SaveSso { .. }
            | R::Never { .. }
            | R::Generate { .. }
            | R::Copied { .. }
    )
}

enum Out {
    Frame(Zeroizing<Vec<u8>>),
    Subscribe(broadcast::Receiver<Event>),
}

/// Decodes a request with the decoder of this role. Anything else that carries
/// an id is answered with an error; without one there is nothing to answer.
async fn decode<T: DeserializeOwned>(
    body: &[u8],
    role: Role,
    out: &mpsc::Sender<Out>,
) -> Option<Envelope<T>> {
    if let Ok(envelope) = serde_json::from_slice::<Envelope<T>>(body) {
        return Some(envelope);
    }
    // The parser's own error can quote input, so it is not logged.
    LOG.warn(
        "a client sent a request that was not understood",
        Metadata::new(),
    );
    let Ok(Envelope { id, .. }) = serde_json::from_slice::<Envelope<IgnoredAny>>(body) else {
        return None;
    };
    let code = match role {
        Role::App => Code::Invalid,
        Role::Browser | Role::Agent => Code::Forbidden,
    };
    refuse(out, id, code, "Voult did not understand that request.").await;
    None
}

/// Answers a request that does not reach the engine.
async fn refuse(out: &mpsc::Sender<Out>, id: u64, code: Code, message: &str) {
    let message = message.to_owned();
    let refusal = ServerMessage::<()>::Reply {
        id,
        result: Err(Error { code, message }),
    };
    if let Some(frame) = encode(&refusal, MAX_BROWSER) {
        let _ = out.send(Out::Frame(frame)).await;
    }
}

async fn respond<T: Serialize>(
    id: u64,
    answer: oneshot::Receiver<Result<T, Error>>,
    out: &mpsc::Sender<Out>,
    max: usize,
) {
    let failed = |message: &str| {
        Err::<T, _>(Error {
            code: Code::Internal,
            message: message.to_owned(),
        })
    };
    let result = answer
        .await
        .unwrap_or_else(|_| failed("Voult could not finish that."));
    let frame = encode(&ServerMessage::Reply { id, result }, max).or_else(|| {
        LOG.error("a reply was too large to send", Metadata::new());
        encode(
            &ServerMessage::Reply {
                id,
                result: failed("The answer was too large."),
            },
            max,
        )
    });
    if let Some(frame) = frame {
        let _ = out.send(Out::Frame(frame)).await;
    }
}

fn encode<T: Serialize>(message: &T, max: usize) -> Option<Zeroizing<Vec<u8>>> {
    let mut frame = Zeroizing::new(Vec::new());
    voult_proto::write(&mut *frame, message).ok()?;
    (frame.len() - 4 <= max).then_some(frame)
}

async fn read_frame(
    from: &mut OwnedReadHalf,
    max: usize,
) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let mut len = [0; 4];
    match from.read_exact(&mut len).await {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        other => other?,
    };
    let len = u32::from_le_bytes(len) as usize;
    if len > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message is too large",
        ));
    }
    let mut body = Zeroizing::new(vec![0; len]);
    from.read_exact(&mut body).await?;
    Ok(Some(body))
}

async fn send(to: &mut OwnedWriteHalf, frame: &[u8]) -> io::Result<()> {
    tokio::time::timeout(WRITE_WAIT, to.write_all(frame))
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
}

async fn next_event(
    events: &mut Option<broadcast::Receiver<Event>>,
) -> Result<Event, broadcast::error::RecvError> {
    match events {
        Some(events) => events.recv().await,
        None => std::future::pending().await,
    }
}

async fn write_loop(mut to: OwnedWriteHalf, mut queue: mpsc::Receiver<Out>, role: Role) {
    let mut events = None;
    loop {
        let frame = tokio::select! {
            out = queue.recv() => match out {
                Some(Out::Frame(frame)) => frame,
                Some(Out::Subscribe(receiver)) => {
                    events = Some(receiver);
                    continue;
                }
                None => return,
            },
            event = next_event(&mut events) => match event {
                Ok(event) if role == Role::Browser && !matches!(
                    event,
                    Event::Locked
                        | Event::Unlocked
                        | Event::VaultChanged
                        | Event::VaultSelected
                        | Event::BrowserApproved
                        | Event::SignInWaiting
                ) => continue,
                Ok(event) => {
                    let event = ServerMessage::<()>::Event(event);
                    let Some(frame) = encode(&event, Door::max(role)) else { continue };
                    frame
                }
                // Missing a `Locked` would leave the client showing secrets, so
                // it has to reconnect and ask again.
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    LOG.warn("dropping a client that fell behind on events", Metadata::new());
                    return;
                }
                Err(broadcast::error::RecvError::Closed) => {
                    events = None;
                    continue;
                }
            },
        };
        if let Err(error) = send(&mut to, &frame).await {
            LOG.debug(
                format!("could not write to a client: {error}"),
                Metadata::new(),
            );
            return;
        }
    }
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
