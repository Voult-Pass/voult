//! The socket against a small stand-in engine.

use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream as Client;

use voult_proto::app::{Reply, Request};
use voult_proto::{Text, read, write};

use super::*;
use crate::engine::LockReason;

struct Running {
    _dir: tempfile::TempDir,
    path: PathBuf,
    events: broadcast::Sender<Event>,
    closed: mpsc::UnboundedReceiver<ConnId>,
}

/// `Unlock` is never answered until a `Lock` arrives, which answers all of them.
async fn start() -> Running {
    start_at(Door::Main { group: None }).await
}

async fn start_at(door: Door) -> Running {
    let dir = tempfile::tempdir().unwrap();
    let (commands, mut queue) = mpsc::unbounded_channel();
    let (events, _) = broadcast::channel(16);
    let (closed, closed_rx) = mpsc::unbounded_channel();
    let handle = Handle {
        commands,
        events: events.clone(),
    };
    tokio::spawn(async move {
        let mut held = Vec::new();
        let mut unanswered = Vec::new();
        while let Some(command) = queue.recv().await {
            match command {
                Command::App {
                    request: Request::Unlock { .. },
                    reply,
                    ..
                } => held.push(reply),
                Command::App {
                    request: Request::Lock,
                    reply,
                    ..
                } => {
                    let _ = reply.send(Ok(Reply::Done));
                    for reply in held.drain(..) {
                        let _ = reply.send(Ok(Reply::Done));
                    }
                }
                // A dropped reply sender.
                Command::App {
                    request: Request::CancelSetup,
                    ..
                } => {}
                Command::App { reply, .. } => {
                    let _ = reply.send(Ok(Reply::Done));
                }
                // Waits for the user, who never comes.
                Command::Browser {
                    request: browser::Request::RequestUnlock,
                    reply,
                    ..
                } => unanswered.push(reply),
                Command::Browser { reply, .. } => {
                    let _ = reply.send(Ok(browser::Reply::Done));
                }
                Command::Peer { .. } => {}
                Command::Closed(conn) => {
                    let _ = closed.send(conn);
                }
                Command::Lock { done, reason } => {
                    assert_ne!(reason, LockReason::Quit);
                    let _ = done.send(());
                }
                Command::Agent { reply, .. } => {
                    let _ = reply.send(Ok(agent::Reply::Done));
                }
                Command::WindowClosed(_) | Command::Unused { .. } | Command::SignInEnded(_) => {}
            }
        }
    });
    let listener = UnixListener::from_std(bind(dir.path(), door).unwrap()).unwrap();
    let server = Arc::new(Server::new(handle, watch::channel(Instant::now()).0));
    tokio::spawn(server.serve(listener, door));
    Running {
        path: socket(dir.path(), door),
        _dir: dir,
        events,
        closed: closed_rx,
    }
}

fn raw(path: &Path) -> Client {
    let stream = Client::connect(path).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream
}

fn hello(path: &Path, role: Role) -> Client {
    let mut stream = raw(path);
    write(
        &mut stream,
        &Hello {
            protocol: PROTOCOL,
            role,
        },
    )
    .unwrap();
    let reply: HelloReply = read(&mut stream, MAX_APP).unwrap().unwrap();
    assert_eq!(reply.protocol, PROTOCOL);
    stream
}

fn ask<T: Serialize>(stream: &mut Client, id: u64, body: T) {
    write(stream, &Envelope { id, body }).unwrap();
}

fn answer(stream: &mut Client) -> ServerMessage<Reply> {
    read(stream, MAX_APP).unwrap().unwrap()
}

fn id_of(message: ServerMessage<Reply>) -> (u64, Result<(), Code>) {
    match message {
        ServerMessage::Reply { id, result } => (id, result.map(|_| ()).map_err(|e| e.code)),
        ServerMessage::Event(event) => panic!("unexpected event {event:?}"),
    }
}

/// Reads away what was sent; a read that times out is not a closed connection.
fn closed_by_server(stream: &mut Client) -> bool {
    let mut rest = [0; 4096];
    loop {
        match stream.read(&mut rest) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(e) => return e.kind() == io::ErrorKind::ConnectionReset,
        }
    }
}

async fn blocking<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(run).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn replies_arrive_out_of_order_and_closing_is_reported() {
    let mut running = start().await;
    let path = running.path.clone();
    blocking(move || {
        let mut client = hello(&path, Role::App);
        ask(
            &mut client,
            1,
            Request::Unlock {
                vault: voult_core::VaultId([0; 32]),
                password: Text::new("x"),
            },
        );
        ask(&mut client, 2, Request::Status);
        assert_eq!(id_of(answer(&mut client)), (2, Ok(())));
        ask(&mut client, 3, Request::Lock);
        let mut ids = [id_of(answer(&mut client)).0, id_of(answer(&mut client)).0];
        ids.sort();
        assert_eq!(ids, [1, 3]);
        // The engine dropping a reply is an error, not silence.
        ask(&mut client, 4, Request::CancelSetup);
        assert_eq!(id_of(answer(&mut client)), (4, Err(Code::Internal)));
    })
    .await;
    assert!(running.closed.recv().await.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn modes_and_stale_socket() {
    let running = start().await;
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&running.path), 0o600);
    let dir = tempfile::tempdir().unwrap();
    let private = private_dir(&dir.path().join("voult")).unwrap();
    assert_eq!(mode(&private), 0o700);
    let held = lock(&private).unwrap();
    assert!(lock(&private).is_err(), "a second daemon must not start");
    drop(held);
    drop(bind(&private, Door::Agents).unwrap());
    bind(&private, Door::Agents).expect("a leftover socket is replaced");
    std::os::unix::fs::symlink(dir.path(), dir.path().join("link")).unwrap();
    assert!(private_dir(&dir.path().join("link")).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_can_only_send_browser_requests() {
    let running = start().await;
    let path = running.path.clone();
    let events = running.events.clone();
    blocking(move || {
        let mut host = hello(&path, Role::Browser);
        ask(
            &mut host,
            1,
            Request::Export {
                path: "/tmp/x".into(),
                kind: app::ExportKind::Csv,
                overwrite: false,
                password: Text::new("p"),
            },
        );
        assert_eq!(id_of(answer(&mut host)), (1, Err(Code::Forbidden)));
        ask(&mut host, 2, browser::Request::State);
        assert_eq!(id_of(answer(&mut host)), (2, Ok(())));
        ask(
            &mut host,
            3,
            browser::Request::Connect {
                secret: Text::new("s"),
                browser: "Chrome".into(),
            },
        );
        assert_eq!(id_of(answer(&mut host)), (3, Ok(())));
        events.send(Event::JoinRequestGone).unwrap();
        events.send(Event::Locked).unwrap();
        assert!(matches!(
            answer(&mut host),
            ServerMessage::Event(Event::Locked)
        ));
        // That another vault is selected, it must know; the list with its
        // names, it asks for.
        events.send(Event::VaultsChanged).unwrap();
        events.send(Event::VaultSelected).unwrap();
        assert!(matches!(
            answer(&mut host),
            ServerMessage::Event(Event::VaultSelected)
        ));
        // Over the browser limit: the connection is closed, not buffered.
        host.write_all(&u32::try_from(MAX_BROWSER + 1).unwrap().to_le_bytes())
            .unwrap();
        assert!(closed_by_server(&mut host));
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn subscribing_and_bad_input() {
    let running = start().await;
    let path = running.path.clone();
    let events = running.events.clone();
    blocking(move || {
        let mut client = hello(&path, Role::App);
        ask(&mut client, 1, Request::Subscribe);
        assert_eq!(id_of(answer(&mut client)), (1, Ok(())));
        events.send(Event::JoinRequestGone).unwrap();
        assert!(matches!(
            answer(&mut client),
            ServerMessage::Event(Event::JoinRequestGone)
        ));

        // Unknown request with an id: refused, and the connection stays.
        ask(&mut client, 2, serde_json::json!({ "do": "nonsense" }));
        assert_eq!(id_of(answer(&mut client)), (2, Err(Code::Invalid)));
        ask(&mut client, 3, Request::Status);
        assert_eq!(id_of(answer(&mut client)), (3, Ok(())));

        // Deeply nested and non-JSON input must not take anything down.
        for body in ["[".repeat(100_000), "\u{0}garbage".to_owned()] {
            let mut bad = hello(&path, Role::App);
            bad.write_all(&u32::try_from(body.len()).unwrap().to_le_bytes())
                .unwrap();
            bad.write_all(body.as_bytes()).unwrap();
            ask(&mut bad, 9, Request::Status);
            assert_eq!(id_of(answer(&mut bad)), (9, Ok(())));
        }

        let mut old = raw(&path);
        write(
            &mut old,
            &Hello {
                protocol: PROTOCOL + 1,
                role: Role::App,
            },
        )
        .unwrap();
        let reply: HelloReply = read(&mut old, MAX_APP).unwrap().unwrap();
        assert_eq!(reply.protocol, PROTOCOL);
        assert!(closed_by_server(&mut old));
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn silent_and_slow_clients_do_not_block_others() {
    let running = start().await;
    let path = running.path.clone();
    blocking(move || {
        let started = Instant::now();
        let mut silent = raw(&path);

        // Never reads: its queue and socket buffer fill up.
        let mut slow = hello(&path, Role::App);
        slow.set_write_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        for id in 0..20_000 {
            if write(
                &mut slow,
                &Envelope {
                    id,
                    body: Request::Status,
                },
            )
            .is_err()
            {
                break;
            }
        }

        let mut client = hello(&path, Role::App);
        ask(&mut client, 1, Request::Status);
        assert_eq!(id_of(answer(&mut client)), (1, Ok(())));

        assert!(closed_by_server(&mut silent), "no hello within the limit");
        let waited = started.elapsed();
        assert!(
            waited >= HELLO_WAIT && waited < HELLO_WAIT + Duration::from_secs(5),
            "{waited:?}"
        );
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn at_most_64_clients() {
    let running = start().await;
    let path = running.path.clone();
    blocking(move || {
        let mut held: Vec<Client> = (0..MAX_CLIENTS).map(|_| hello(&path, Role::App)).collect();
        let mut extra = raw(&path);
        let _ = write(
            &mut extra,
            &Hello {
                protocol: PROTOCOL,
                role: Role::App,
            },
        );
        assert!(closed_by_server(&mut extra));
        held.pop();
        for _ in 0..100 {
            let mut next = raw(&path);
            let said = write(
                &mut next,
                &Hello {
                    protocol: PROTOCOL,
                    role: Role::App,
                },
            )
            .is_ok();
            if said && matches!(read::<HelloReply>(&mut next, MAX_APP), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("a freed slot was not reused");
    })
    .await;
}

/// Requests waiting for the user (an unlock window) must not stop the same
/// connection from locking, nor hide that the client has gone.
#[tokio::test(flavor = "multi_thread")]
async fn waiting_requests_do_not_starve_lock_or_hang_up() {
    let mut running = start().await;
    let path = running.path.clone();
    blocking(move || {
        let waiting = |client: &mut Client| {
            for id in 0..MAX_IN_FLIGHT as u64 {
                ask(client, id, browser::Request::RequestUnlock);
            }
        };
        let mut gone = hello(&path, Role::Browser);
        waiting(&mut gone);
        drop(gone);

        let mut client = hello(&path, Role::Browser);
        waiting(&mut client);
        ask(&mut client, 100, browser::Request::RequestUnlock);
        assert_eq!(id_of(answer(&mut client)), (100, Err(Code::Busy)));
        ask(&mut client, 101, browser::Request::Lock);
        assert_eq!(id_of(answer(&mut client)), (101, Ok(())));
    })
    .await;
    for _ in 0..2 {
        tokio::time::timeout(Duration::from_secs(5), running.closed.recv())
            .await
            .expect("a client that left was not reported");
    }
}

#[test]
fn only_a_main_window_can_show_prompts() {
    // `sh` keeps the arguments after the script in its command line.
    let can = |args: &[&str]| {
        let mut child = std::process::Command::new("sh")
            .args(["-c", "echo; read line", "voult-app"])
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // Until it has said something its arguments may not be readable yet.
        std::io::Read::read_exact(child.stdout.as_mut().unwrap(), &mut [0]).unwrap();
        let answer = can_prompt(i32::try_from(child.id()).ok());
        drop(child.stdin.take());
        child.wait().unwrap();
        answer
    };
    assert!(can(&[]));
    assert!(!can(&["--unlock"]));
    assert!(!can(&["--prompt"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn oversized_messages_close_the_connection() {
    let running = start().await;
    let path = running.path.clone();
    blocking(move || {
        let too_long = |mut stream: Client, max: usize| {
            let length = u32::try_from(max + 1).unwrap().to_le_bytes();
            stream.write_all(&length).unwrap();
            // Sooner than the hello deadline: the length alone is enough.
            stream.set_read_timeout(Some(HELLO_WAIT / 2)).unwrap();
            assert!(matches!(stream.read(&mut [0; 1]), Ok(0)), "{max}");
        };
        too_long(raw(&path), MAX_HELLO);
        too_long(hello(&path, Role::App), MAX_APP);
    })
    .await;
}

/// One thread, so the events pile up before the writer can take any.
#[tokio::test]
async fn a_client_that_misses_events_is_dropped() {
    let mut running = start().await;
    let path = running.path.clone();
    let mut client = blocking(move || {
        let mut client = hello(&path, Role::App);
        ask(&mut client, 1, Request::Subscribe);
        assert_eq!(id_of(answer(&mut client)), (1, Ok(())));
        client
    })
    .await;
    for _ in 0..100 {
        running.events.send(Event::Locked).unwrap();
    }
    // Held open: the daemon must be done with it all the same.
    tokio::time::timeout(Duration::from_secs(5), running.closed.recv())
        .await
        .expect("the dropped connection was kept");
    blocking(move || assert!(closed_by_server(&mut client))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_with_32_requests_in_flight_is_not_read_further() {
    let running = start().await;
    let path = running.path.clone();
    blocking(move || {
        let mut client = hello(&path, Role::App);
        for id in 0..MAX_IN_FLIGHT as u64 {
            let vault = voult_core::VaultId([0; 32]);
            let password = Text::new("x");
            ask(&mut client, id, Request::Unlock { vault, password });
        }
        ask(&mut client, 100, Request::Status);
        client
            .set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        assert!(read::<ServerMessage<Reply>>(&mut client, MAX_APP).is_err());
    })
    .await;
}

#[test]
fn a_removed_runtime_directory_is_noticed() {
    let temp = tempfile::tempdir().unwrap();
    let lock = super::lock(temp.path()).unwrap();
    assert!(!super::abandoned(temp.path(), &lock));
    // Somebody else's file of the same name is not ours either.
    std::fs::remove_file(temp.path().join("daemon.lock")).unwrap();
    assert!(super::abandoned(temp.path(), &lock));
    let _other = super::lock(temp.path()).unwrap();
    assert!(super::abandoned(temp.path(), &lock));
}

#[test]
fn only_an_app_that_root_put_there_gives_its_group() {
    assert_eq!(group_of(0, 0o102_755, 990), Some(990));
    assert_eq!(group_of(0, 0o100_755, 990), None);
    // The user could make such a file with a group of their own.
    assert_eq!(group_of(1000, 0o102_755, 990), None);
}

/// A connection that is closed before or after the hello, without an answer.
fn turned_away(path: &Path, role: Role) -> bool {
    let mut stream = raw(path);
    let hello = Hello {
        protocol: PROTOCOL,
        role,
    };
    // Closed at once, it may fail to write.
    let _ = write(&mut stream, &hello);
    !matches!(read::<HelloReply>(&mut stream, MAX_APP), Ok(Some(_)))
}

#[tokio::test(flavor = "multi_thread")]
async fn each_role_has_its_own_socket() {
    let main = start().await;
    let agents = start_at(Door::Agents).await;
    let (main_path, agents_path) = (main.path.clone(), agents.path.clone());
    assert_ne!(main_path.file_name(), agents_path.file_name());
    blocking(move || {
        assert!(turned_away(&main_path, Role::Agent));
        assert!(turned_away(&agents_path, Role::App));
        assert!(turned_away(&agents_path, Role::Browser));
        hello(&main_path, Role::App);
        hello(&main_path, Role::Browser);
        hello(&agents_path, Role::Agent);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn programs_without_the_group_are_turned_away() {
    let own = rustix::process::getegid().as_raw();
    let ours = start_at(Door::Main { group: Some(own) }).await;
    let theirs = Door::Main {
        group: Some(own + 1),
    };
    let theirs = start_at(theirs).await;
    let (ours_path, theirs_path) = (ours.path.clone(), theirs.path.clone());
    blocking(move || {
        hello(&ours_path, Role::App);
        assert!(turned_away(&theirs_path, Role::App));
        assert!(turned_away(&theirs_path, Role::Browser));
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_can_only_send_agent_requests() {
    let running = start_at(Door::Agents).await;
    let path = running.path.clone();
    let events = running.events.clone();
    blocking(move || {
        let mut agent = hello(&path, Role::Agent);
        let item = voult_core::ItemId([0; 16]);
        // Not `Status` and `Lock`: the same words are requests of an agent too,
        // with an answer of their own.
        let app = [
            Request::Subscribe,
            Request::List,
            Request::AgentLog,
            Request::Item { item },
            Request::Reveal {
                item,
                field: "password".into(),
                version: 0,
            },
            Request::Unlock {
                vault: voult_core::VaultId([0; 32]),
                password: Text::new("p"),
            },
            Request::AnswerSignIn {
                id: "1".into(),
                item: Some(item),
                browser: None,
            },
        ];
        let browser = [
            browser::Request::State,
            browser::Request::SignInTask,
            browser::Request::LoginsFor {
                origin: "https://a.example".into(),
            },
            browser::Request::Fill {
                item,
                origin: "https://a.example".into(),
            },
        ];
        let mut id = 0;
        for request in &app {
            id += 1;
            ask(&mut agent, id, request);
            assert_eq!(id_of(answer(&mut agent)), (id, Err(Code::Forbidden)));
        }
        for request in &browser {
            id += 1;
            ask(&mut agent, id, request);
            assert_eq!(id_of(answer(&mut agent)), (id, Err(Code::Forbidden)));
        }
        // No event reaches an agent: nobody listens for it.
        assert!(events.send(Event::Unlocked).is_err());
        ask(&mut agent, 99, agent::Request::Lock);
        assert_eq!(id_of(answer(&mut agent)), (99, Ok(())));
        let limit = u32::try_from(agent::MAX_AGENT + 1).unwrap();
        agent.write_all(&limit.to_le_bytes()).unwrap();
        assert!(closed_by_server(&mut agent));
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_are_few_at_a_time() {
    let running = start_at(Door::Agents).await;
    let path = running.path.clone();
    blocking(move || {
        let mut held: Vec<_> = (0..MAX_AGENTS).map(|_| hello(&path, Role::Agent)).collect();
        assert!(turned_away(&path, Role::Agent));
        held.pop();
        let until = Instant::now() + Duration::from_secs(5);
        while turned_away(&path, Role::Agent) {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(20));
        }
    })
    .await;
}
