//! Several vaults behind one [`Handle`](crate::engine::Handle), driven as the
//! socket, the windows and D-Bus drive it. What one vault does is tested in
//! `engine/tests.rs`.

use std::fs;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use tokio::sync::oneshot;
use voult_core::VaultId;
use voult_proto::app::{
    JoinFailure, MAX_VAULTS, Reply, Request as R, Settings, VaultEntry, VaultState as V,
};
use voult_proto::{Code, Error, Event, Text, browser as b};

use crate::engine::tests::{
    APP, CHROME, OTHER, PASSWORD, PROMPT_TTL, SECRET, T, nothing_written, second, start_on, stop,
};
use crate::engine::{Command, ConnId, Effect, LockReason, Peer, Window};

mod agents;

type Answer = oneshot::Receiver<Result<Reply, Error>>;

/// Keeps an engine busy, as a key derivation would, until dropped or opened.
struct Gate(mpsc::Sender<()>);

impl Gate {
    fn shut(engine: &Peer) -> Self {
        let (open, closed) = mpsc::channel::<()>();
        let (entered, inside) = mpsc::channel();
        engine.post(move |_| {
            let _ = entered.send(());
            let _ = closed.recv();
        });
        inside.recv().unwrap();
        Self(open)
    }

    fn open(self) {
        drop(self.0);
    }
}

/// Whether an answer comes although an engine is kept busy: time enough for
/// the hub to do whatever it can do by itself. An answer is taken by this, so
/// only for asserting that there is none.
fn answered<T>(answer: &mut oneshot::Receiver<T>) -> bool {
    std::thread::sleep(Duration::from_millis(200));
    answer.try_recv().is_ok()
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < until, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn state_of(entries: &[VaultEntry], vault: VaultId) -> V {
    entries.iter().find(|e| e.id == vault).unwrap().state
}

impl T {
    fn send(&self, conn: ConnId, request: R) -> Answer {
        let (reply, answer) = oneshot::channel();
        self.command(Command::App {
            conn,
            request,
            reply,
        });
        answer
    }

    fn lock_signal(&self) -> oneshot::Receiver<()> {
        let (done, locked) = oneshot::channel();
        self.command(Command::Lock {
            reason: LockReason::Sleep,
            done,
        });
        locked
    }

    fn entries(&self) -> Vec<VaultEntry> {
        self.status().vaults
    }

    fn names(&self) -> Vec<String> {
        self.entries().into_iter().map(|e| e.name).collect()
    }

    fn select(&self, vault: VaultId) {
        self.done(R::SelectVault { vault: Some(vault) });
    }

    fn draft(&self) {
        self.done(R::SelectVault { vault: None });
    }

    fn prepare_named(&self, name: &str) -> Vec<u8> {
        let request = R::PrepareVault {
            name: name.into(),
            device_name: "Laptop".into(),
            password: Text::new(PASSWORD),
        };
        match self.app(request).unwrap() {
            Reply::RecoveryFile { file, .. } => file.expose().to_vec(),
            other => panic!("{other:?}"),
        }
    }

    /// Adds a vault, which leaves it selected and open.
    fn add(&self, name: &str) -> VaultId {
        self.draft();
        self.prepare_named(name);
        self.done(R::CommitSetup);
        self.vault()
    }

    /// The engine started after those taken before.
    fn next_engine(&self) -> Peer {
        let (_, link) = self.links.recv_timeout(Duration::from_secs(5)).unwrap();
        let peer = link.peer.clone();
        // Its sync runtime is not run; the link must not close.
        std::mem::forget(link);
        peer
    }

    fn browser_state(&self, conn: ConnId) -> (b::State, Vec<String>, Option<VaultId>) {
        match self.browser_from(conn, b::Request::State).blocking_recv() {
            Ok(Ok(b::Reply::State {
                state,
                vaults,
                selected,
                ..
            })) => (
                state,
                vaults.into_iter().map(|v| v.name).collect(),
                selected,
            ),
            other => panic!("{other:?}"),
        }
    }

    fn all_events(&mut self) -> Vec<Event> {
        let _ = self.app(R::Status);
        std::iter::from_fn(|| self.events.try_recv().ok()).collect()
    }
}

/// Two vaults, "Test" and "Work", the second selected and open.
fn two() -> (T, VaultId, VaultId) {
    let (t, _) = T::created();
    let a = t.vault();
    let b = t.add("Work");
    (t, a, b)
}

#[test]
fn two_vaults_are_switched_and_kept_across_a_restart() {
    let (mut t, _) = T::created();
    let a = t.vault();
    let in_a = t.login("Personal site", "me", "pw", "https://a.example");
    t.events();

    // "Add a vault" locks the one before.
    t.draft();
    let events = t.all_events();
    assert!(events.contains(&Event::Locked), "{events:?}");
    assert!(events.contains(&Event::VaultSelected), "{events:?}");
    assert!(events.contains(&Event::VaultsChanged), "{events:?}");
    let status = t.status();
    assert_eq!(
        (status.state, status.vault_id, status.vault_name),
        (V::None, None, None)
    );
    assert_eq!(state_of(&status.vaults, a), V::Locked);
    assert_eq!(t.code(R::List), Code::NoVault);
    assert_eq!(voult_store::vault_dirs(&t.dir).unwrap().len(), 1);

    t.prepare_named("Work");
    t.done(R::CommitSetup);
    let b = t.vault();
    assert_ne!(a, b);
    assert_eq!(t.names(), ["Test", "Work"]);
    assert!(t.list().items.is_empty());
    let in_b = t.login("Work site", "me", "pw", "https://b.example");

    t.events();
    t.select(a);
    assert_eq!(
        t.all_events()
            .into_iter()
            .filter(|e| matches!(e, Event::Locked | Event::VaultSelected))
            .collect::<Vec<_>>(),
        [Event::Locked, Event::VaultSelected]
    );
    let status = t.status();
    assert_eq!((status.state, status.vault_id), (V::Locked, Some(a)));
    assert_eq!(status.vault_name.as_deref(), Some("Test"));
    assert_eq!(state_of(&status.vaults, b), V::Locked);
    assert!(status.vaults.iter().all(|e| e.opened && !e.attention));
    // Already selected: nothing happens.
    t.select(a);
    assert!(t.all_events().is_empty());
    let other = VaultId([9; 32]);
    let unknown = R::SelectVault { vault: Some(other) };
    assert_eq!(t.code(unknown), Code::NotFound);
    assert_eq!(t.code(R::List), Code::Locked);

    // A password typed for one vault is not tried on another.
    for vault in [b, other] {
        let wrong = R::Unlock {
            vault,
            password: Text::new("wrong"),
        };
        assert_eq!(t.code(wrong), Code::NotFound);
    }
    t.unlock(PASSWORD).unwrap();
    let list = t.list();
    assert_eq!(list.items.iter().map(|i| i.id).collect::<Vec<_>>(), [in_a]);
    t.select(b);
    t.unlock(PASSWORD).unwrap();
    assert_eq!(t.list().items[0].id, in_b);

    let t = t.restart();
    let status = t.status();
    // The one selected last, and both closed.
    assert_eq!((status.state, status.vault_id), (V::Locked, Some(b)));
    assert_eq!(t.names(), ["Test", "Work"]);
    assert!(
        status
            .vaults
            .iter()
            .all(|e| e.state == V::Locked && !e.opened)
    );
    t.unlock(PASSWORD).unwrap();
    assert_eq!(t.list().items[0].id, in_b);
    assert_eq!(t.entries().iter().filter(|e| e.opened).count(), 1);
}

/// After `SelectVault` answers, nothing of the vault before can be had, whatever
/// was under way.
#[test]
fn never_two_open_vaults_however_requests_interleave() {
    let (t, a, b) = two();
    t.login("In work", "u", "pw", "https://b.example");
    let (mut from, mut to) = (b, a);
    for round in 0..1000 {
        let unlock = t.send(
            APP,
            R::Unlock {
                vault: from,
                password: Text::new(PASSWORD),
            },
        );
        let lock = (round % 3 == 0).then(|| t.lock_signal());
        let switch = t.send(APP, R::SelectVault { vault: Some(to) });
        // Sent after the switch, so it must not reach the one before.
        let again = t.send(
            APP,
            R::Unlock {
                vault: from,
                password: Text::new(PASSWORD),
            },
        );
        let list = t.send(APP, R::List);
        assert!(unlock.blocking_recv().unwrap().is_ok());
        assert!(matches!(switch.blocking_recv().unwrap(), Ok(Reply::Done)));
        // A lock that overtook refuses what had not run yet.
        let code = again.blocking_recv().unwrap().unwrap_err().code;
        assert!(matches!(code, Code::NotFound | Code::Locked), "{code:?}");
        let code = list.blocking_recv().unwrap().unwrap_err().code;
        assert_eq!(code, Code::Locked);
        if let Some(lock) = lock {
            lock.blocking_recv().unwrap();
        }
        let status = t.status();
        assert_eq!((status.vault_id, status.state), (Some(to), V::Locked));
        assert!(
            status.vaults.iter().all(|e| e.state == V::Locked),
            "{round}"
        );
        (from, to) = (to, from);
    }
}

#[test]
fn a_lock_waits_for_every_engine_and_nothing_else_does() {
    let (t, a, _) = two();
    let engine_a = t.peer.clone();
    let engine_b = t.next_engine();
    t.approve();

    // A vault that is not selected holds up nothing but the lock.
    let gate = Gate::shut(&engine_a);
    assert_eq!(t.state(), V::Unlocked);
    let mut locked = t.lock_signal();
    assert!(!answered(&mut locked));
    gate.open();
    locked.blocking_recv().unwrap();
    assert!(t.entries().iter().all(|e| e.state == V::Locked));

    // Nor does the selected one hold up what the hub answers itself.
    let gate = Gate::shut(&engine_b);
    let mut status = t.send(APP, R::Status);
    assert!(!answered(&mut status));
    assert_eq!(t.browser_state(CHROME).0, b::State::Locked);
    let mut locked = t.lock_signal();
    assert!(!answered(&mut locked));
    gate.open();
    locked.blocking_recv().unwrap();
    assert!(status.blocking_recv().unwrap().is_ok());

    // The app's and the browser's lock are answered the same way.
    let gate = Gate::shut(&engine_a);
    let mut app = t.send(APP, R::Lock);
    let mut browser = t.browser_from(CHROME, b::Request::Lock);
    assert!(!answered(&mut app) && !answered(&mut browser));
    gate.open();
    assert!(app.blocking_recv().unwrap().is_ok());
    assert!(browser.blocking_recv().unwrap().is_ok());
    t.select(a);
}

#[test]
fn commands_wait_in_order_for_a_switch_and_only_a_lock_passes() {
    let (t, a, b) = two();
    let engine_b = t.next_engine();

    // In order: the unlock finds the new vault selected, and the switch after
    // it takes it away again.
    let gate = Gate::shut(&engine_b);
    let mut there = t.send(APP, R::SelectVault { vault: Some(a) });
    let unlock = t.send(
        APP,
        R::Unlock {
            vault: a,
            password: Text::new(PASSWORD),
        },
    );
    let back = t.send(APP, R::SelectVault { vault: Some(b) });
    assert!(!answered(&mut there));
    gate.open();
    assert!(there.blocking_recv().unwrap().is_ok());
    assert!(unlock.blocking_recv().unwrap().is_ok());
    assert!(back.blocking_recv().unwrap().is_ok());
    let status = t.status();
    assert_eq!((status.vault_id, status.state), (Some(b), V::Locked));

    // A lock passes, and what would open a vault after it is refused.
    let gate = Gate::shut(&engine_b);
    let switch = t.send(APP, R::SelectVault { vault: Some(a) });
    let mut unlock = t.send(
        APP,
        R::Unlock {
            vault: a,
            password: Text::new(PASSWORD),
        },
    );
    let mut locked = t.lock_signal();
    // While the engine is still kept busy.
    let mut refused = None;
    wait("the unlock is refused", || {
        refused = unlock.try_recv().ok();
        refused.is_some()
    });
    assert_eq!(refused.unwrap().unwrap_err().code, Code::Locked);
    assert!(!answered(&mut locked));
    gate.open();
    locked.blocking_recv().unwrap();
    assert!(switch.blocking_recv().unwrap().is_ok());
    let status = t.status();
    assert_eq!((status.vault_id, status.state), (Some(a), V::Locked));
}

#[test]
fn quit_locks_every_vault() {
    let (mut t, _, _) = two();
    t.effects();
    t.done(R::Quit);
    assert!(t.effects().iter().any(|e| matches!(e, Effect::Quit)));
    assert!(t.entries().iter().all(|e| e.state == V::Locked));
}

#[test]
fn a_draft_that_is_left_writes_nothing() {
    let (mut t, _) = T::created();
    let a = t.vault();
    let back_on_a = |t: &T| {
        wait("the vault before is selected again", || {
            t.status().vault_id == Some(a)
        });
        assert_eq!(t.state(), V::Locked);
        assert_eq!(voult_store::vault_dirs(&t.dir).unwrap(), [a]);
    };

    // Whoever asked for it goes away.
    t.draft();
    t.command(Command::Closed(APP));
    back_on_a(&t);

    // A connection that takes part keeps it, whoever asked.
    t.draft();
    assert!(
        t.app_from(
            OTHER,
            R::Strength {
                password: Text::new("x"),
                context: Vec::new(),
            }
        )
        .is_ok()
    );
    t.command(Command::Closed(APP));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(t.status().vault_id, None);
    t.command(Command::Closed(OTHER));
    back_on_a(&t);

    // So does one that asks for it again.
    t.draft();
    assert!(t.app_from(OTHER, R::SelectVault { vault: None }).is_ok());
    t.command(Command::Closed(APP));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(t.status().vault_id, None);
    t.command(Command::Closed(OTHER));
    back_on_a(&t);

    // A join goes on without its window; the draft stays until it is over.
    t.draft();
    t.done(R::StartJoin {
        device_name: "Desk".into(),
        mailbox: false,
    });
    t.command(Command::Closed(APP));
    std::thread::sleep(Duration::from_millis(200));
    assert!(t.status().joining.is_some());
    assert_eq!(t.status().vault_id, None);
    assert!(t.app_from(OTHER, R::CancelJoin).is_ok());
    t.command(Command::Closed(OTHER));
    back_on_a(&t);

    // Choosing another vault ends the setup with the draft.
    t.draft();
    t.prepare_named("Lost");
    t.select(a);
    t.draft();
    assert_eq!(t.code(R::CommitSetup), Code::Invalid);
    t.select(a);
    assert_eq!(voult_store::vault_dirs(&t.dir).unwrap(), [a]);
    assert_eq!(t.names(), ["Test"]);

    // A vault that was being written as it was left stays.
    t.draft();
    t.prepare_named("Kept");
    t.effects();
    let commit = t.send(APP, R::CommitSetup);
    let switch = t.send(APP, R::SelectVault { vault: Some(a) });
    assert!(commit.blocking_recv().unwrap().is_ok());
    assert!(switch.blocking_recv().unwrap().is_ok());
    let status = t.status();
    assert_eq!((status.vault_id, status.state), (Some(a), V::Locked));
    assert_eq!(t.names(), ["Test", "Kept"]);
    assert!(status.vaults.iter().all(|e| e.state == V::Locked));
}

/// The window closed while the join went on. Nobody is there to see it fail, so
/// the computer must not be left without its vault selected.
#[test]
fn a_join_that_fails_without_its_window_gives_the_draft_up() {
    let (t, _) = T::created();
    let a = t.vault();
    t.draft();
    let draft = t.next_engine();
    let fail = |attempt| {
        let failed =
            draft.run(move |engine| engine.joining_failed(attempt, JoinFailure::NoVaultFound));
        crate::engine::tests::block(failed).unwrap();
    };
    let start = || R::StartJoin {
        device_name: "Desk".into(),
        mailbox: false,
    };
    // With its window there, the failure stays on screen.
    t.done(start());
    fail(1);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(t.status().vault_id, None);

    t.done(start());
    t.command(Command::Closed(APP));
    fail(2);
    wait("the vault before is selected again", || {
        t.status().vault_id == Some(a)
    });
}

#[test]
fn a_ninth_vault_is_refused() {
    let (t, _) = T::created();
    for n in 2..=MAX_VAULTS {
        t.add(&format!("Vault {n}"));
    }
    let refused = t.app(R::SelectVault { vault: None }).unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    assert!(refused.message.contains("8 vaults"), "{}", refused.message);
    assert_eq!(t.entries().len(), MAX_VAULTS);
    assert_eq!(t.state(), V::Unlocked);
    let t = t.restart();
    assert_eq!(t.entries().len(), MAX_VAULTS);
}

#[test]
fn a_damaged_vault_does_not_stop_the_others_and_can_be_removed() {
    let (mut t, a, b) = two();
    let c = t.add("Third");
    t.approve();
    t.select(b);
    let T {
        dir,
        handle,
        events,
        _temp,
        ..
    } = t;
    stop(handle, events);
    for vault in [b, c] {
        let file = voult_store::vault_dir(&dir, vault).join("vault.db");
        for side in ["-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{side}", file.display()));
        }
        fs::write(file, "junk, not a database at all").unwrap();
    }
    t = start_on(dir, _temp, PROMPT_TTL);

    let status = t.status();
    assert_eq!((status.state, status.vault_id), (V::Damaged, Some(b)));
    assert_eq!(status.vault_name.as_deref(), Some("Work"));
    assert_eq!(state_of(&status.vaults, a), V::Locked);
    let marked: Vec<bool> = status.vaults.iter().map(|e| e.attention).collect();
    assert_eq!(marked, [false, true, true]);
    for request in [R::List, R::Devices, R::Settings, R::Browsers] {
        assert_eq!(t.code(request), Code::Storage);
    }
    assert_eq!(t.unlock(PASSWORD).unwrap_err().code, Code::Storage);
    t.done(R::Activity);
    t.lock();
    let filled = t.browser_from(CHROME, b::Request::Folders).blocking_recv();
    assert_eq!(filled.unwrap().unwrap_err().code, Code::NeedsApproval);
    assert_eq!(
        t.connect(CHROME, SECRET).map(drop).map_err(|e| e.code),
        Ok(())
    );
    for request in [b::Request::Folders, b::Request::RequestUnlock] {
        assert_eq!(t.browser(request).unwrap_err().code, Code::Storage);
    }

    // One that is not selected is removed where it is.
    t.done(R::RemoveVaultHere { vault: c });
    assert_eq!(t.vault(), b);
    t.done(R::RemoveVaultHere { vault: b });
    let status = t.status();
    assert_eq!((status.state, status.vault_id), (V::Locked, Some(a)));
    assert_eq!(t.names(), ["Test"]);
    assert_eq!(voult_store::vault_dirs(&t.dir).unwrap(), [a]);
    assert!(!voult_store::vault_dir(&t.dir, b).exists());
    t.unlock(PASSWORD).unwrap();
}

#[test]
fn an_engine_that_fails_leaves_the_daemon_running() {
    let (mut t, a, b) = two();
    let engine_b = t.next_engine();
    t.effects();
    t.events();
    engine_b.post(|_| panic!("a failure inside an engine, on purpose"));
    // What was on its way to the engine as it failed is answered with an error.
    wait("the vault is damaged", || {
        match t.send(APP, R::Status).blocking_recv() {
            Ok(Ok(Reply::Status(status))) => status.state == V::Damaged,
            _ => false,
        }
    });
    let events = t.events();
    assert!(events.contains(&Event::Locked), "{events:?}");
    let effects = t.effects();
    assert!(effects.iter().any(|e| matches!(e, Effect::ClearClipboard)));
    assert_eq!(t.code(R::List), Code::Storage);
    t.lock_signal().blocking_recv().unwrap();
    t.select(a);
    t.unlock(PASSWORD).unwrap();
    t.select(b);
    assert_eq!(t.state(), V::Damaged);
    t.done(R::RemoveVaultHere { vault: b });
    assert_eq!(t.vault(), a);
}

#[test]
fn after_a_removal_the_vault_before_is_selected() {
    let (mut t, a, b) = two();
    let c = t.add("Third");
    t.select(a);
    t.select(c);
    t.unlock(PASSWORD).unwrap();
    t.events();
    t.done(R::RemoveVaultHere { vault: c });
    let events = t.events();
    assert!(events.contains(&Event::VaultSelected), "{events:?}");
    let status = t.status();
    assert_eq!((status.vault_id, status.state), (Some(a), V::Locked));
    assert_eq!(t.names(), ["Test", "Work"]);
    // The one before is gone too: the first.
    t.done(R::RemoveVaultHere { vault: a });
    assert_eq!(t.vault(), b);
    assert!(t.dir.join("computer.db").exists());

    t.done(R::RemoveVaultHere { vault: b });
    let status = t.status();
    assert_eq!((status.state, status.vault_id), (V::None, None));
    assert!(status.vaults.is_empty());
    assert!(nothing_written(&t.dir));
    // Nothing of ours is left, and a new vault starts from nothing.
    let t = t.restart();
    assert_eq!(t.state(), V::None);
}

#[test]
fn one_approval_is_good_for_every_vault() {
    let (t, _) = T::created();
    let a = t.vault();
    t.login("Personal site", "me", "pw", "https://a.example");
    t.approve();
    let other = format!("x{SECRET}");
    let b = t.add("Work");

    let both = ["Test".to_owned(), "Work".to_owned()];
    assert_eq!(
        t.browser_state(CHROME),
        (b::State::Unlocked, both.to_vec(), Some(b))
    );
    let logins = |t: &T| match t.browser(b::Request::LoginsFor {
        origin: "https://a.example".into(),
    }) {
        Ok(b::Reply::Logins(logins)) => logins.len(),
        other => panic!("{other:?}"),
    };
    assert_eq!(logins(&t), 0);
    let same = |conn, origin: &str, page: &str| {
        let (origin, page) = (origin.into(), page.into());
        t.browser_from(conn, b::Request::SameSite { origin, page })
            .blocking_recv()
            .unwrap()
    };
    let related = |page| same(CHROME, "https://accounts.example.com", page);
    for (page, with) in [
        ("https://accounts.example.com", true),
        ("https://www.example.com", true),
        ("http://www.example.com", false),
        ("https://example.org", false),
        ("null", false),
    ] {
        assert!(matches!(related(page), Ok(b::Reply::SameSite(is)) if is == with));
    }
    let asked = same(OTHER, "https://a.example", "https://a.example");
    assert_eq!(asked.unwrap_err().code, Code::NeedsApproval);

    // An unapproved browser learns neither how many vaults there are nor names.
    assert_eq!(
        t.connect(OTHER, &other).unwrap_err().code,
        Code::NeedsApproval
    );
    assert_eq!(
        t.browser_state(OTHER),
        (b::State::NeedsApproval, Vec::new(), None)
    );
    let switch = b::Request::SwitchVault { vault: a };
    let refused = t.browser_from(OTHER, switch.clone()).blocking_recv();
    assert_eq!(refused.unwrap().unwrap_err().code, Code::NeedsApproval);
    assert_eq!(t.vault(), b);

    // Chosen in the popup: locked and asked for, answered at the unlock.
    let mut waiting = t.browser_from(CHROME, switch);
    assert!(!answered(&mut waiting));
    let status = t.status();
    assert_eq!((status.vault_id, status.state), (Some(a), V::Locked));
    assert_eq!(t.browser_state(CHROME).0, b::State::Locked);
    t.unlock(PASSWORD).unwrap();
    assert!(matches!(waiting.blocking_recv(), Ok(Ok(b::Reply::Done))));
    assert_eq!(logins(&t), 1);

    let id = match t.app(R::Browsers).unwrap() {
        Reply::Browsers(browsers) => browsers[0].id.clone(),
        other => panic!("{other:?}"),
    };
    t.done(R::RemoveBrowser { browser: id });
    t.select(b);
    t.unlock(PASSWORD).unwrap();
    let gone = t.browser(b::Request::Folders).unwrap_err();
    assert_eq!(gone.code, Code::NeedsApproval);
}

#[test]
fn a_browser_switches_as_far_as_it_may() {
    let (mut t, a, b) = two();
    t.approve();
    let switch = |vault| b::Request::SwitchVault { vault };
    let refused = |answer: oneshot::Receiver<Result<b::Reply, Error>>| {
        answer.blocking_recv().unwrap().unwrap_err().code
    };
    // The selected one: as `RequestUnlock`.
    assert!(matches!(t.browser(switch(b)), Ok(b::Reply::Done)));
    assert_eq!(
        t.browser(switch(VaultId([9; 32]))).unwrap_err().code,
        Code::NotFound
    );
    assert_eq!(t.state(), V::Unlocked);

    t.effects();
    let waiting = t.browser_from(CHROME, switch(a));
    let asked = t.effects();
    assert!(
        asked
            .iter()
            .any(|e| matches!(e, Effect::OpenWindow(Window::Unlock)))
    );
    t.command(Command::WindowClosed(Window::Unlock));
    assert_eq!(refused(waiting), Code::Locked);
    assert_eq!(t.vault(), a);

    // Whoever waited for a vault that is left is told.
    let waiting = t.browser_from(CHROME, b::Request::RequestUnlock);
    t.select(b);
    assert_eq!(refused(waiting), Code::Locked);

    // Not while a new vault is being set up in the app.
    t.draft();
    assert_eq!(t.browser_state(CHROME).0, b::State::NoVault);
    assert_eq!(t.browser_state(CHROME).2, None);
    t.prepare_named("Third");
    assert_eq!(t.browser(switch(a)).unwrap_err().code, Code::Busy);
    t.done(R::CommitSetup);
    assert_eq!(t.names(), ["Test", "Work", "Third"]);

    // A draft that nobody is setting up does not hold the browser back.
    t.draft();
    t.command(Command::Closed(APP));
    wait("the vault before", || t.status().vault_id.is_some());
    let waiting = t.browser_from(CHROME, switch(a));
    let _ = t.status();
    t.command(Command::WindowClosed(Window::Unlock));
    assert_eq!(refused(waiting), Code::Locked);
    assert_eq!(t.vault(), a);
}

#[test]
fn a_vault_that_is_not_selected_keeps_syncing_and_says_nothing() {
    let (mut t, file) = T::created();
    let a = t.vault();
    let engine_a = t.peer.clone();
    let device = t.status().this_device.unwrap();
    let other = second(&t, &file);
    t.receive_from(&other);
    other.unlock(PASSWORD).unwrap();
    other.receive_from(&t);
    t.add("Work");
    t.events();
    t.effects();

    let id = other.login("From there", "u", "pw", "https://there.example");
    t.receive_from(&other);
    assert!(t.all_events().is_empty());
    assert!(t.effects().is_empty());

    // What the list shows of it does change.
    other.done(R::RemoveDevice { device });
    block_take(&engine_a, &other);
    assert_eq!(t.all_events(), [Event::VaultsChanged]);
    assert!(t.effects().is_empty());
    let entry = t.entries().into_iter().find(|e| e.id == a).unwrap();
    assert_eq!((entry.state, entry.attention), (V::Removed, true));
    assert_eq!(t.state(), V::Unlocked);

    // What it received while locked and unselected is there when it is opened.
    t.select(a);
    assert_eq!(t.state(), V::Removed);
    let out = t.dir.join("kept.csv");
    t.done(R::Export {
        path: out.to_str().unwrap().into(),
        kind: voult_proto::app::ExportKind::Csv,
        password: Text::new(PASSWORD),
        overwrite: false,
    });
    assert!(
        fs::read_to_string(out).unwrap().contains("From there"),
        "{id}"
    );
}

fn block_take(engine: &Peer, from: &T) {
    crate::engine::tests::block(engine.take("peer".into(), from.frames()))
        .unwrap()
        .unwrap();
}

#[test]
fn settings_belong_to_the_computer() {
    let (mut t, a, _) = two();
    let settings = Settings {
        idle_minutes: Some(3),
        sync_nearby: false,
        clear_clipboard_seconds: 7,
        agents: true,
    };
    t.done(R::SetSettings { settings });
    t.select(a);
    assert_eq!(t.code(R::Settings), Code::Locked);
    t.effects();
    t.unlock(PASSWORD).unwrap();
    assert!(
        t.effects()
            .iter()
            .any(|e| matches!(e, Effect::IdleLimit(Some(3))))
    );
    assert!(matches!(t.app(R::Settings), Ok(Reply::Settings(s)) if s == settings));
    let t = t.restart();
    t.unlock(PASSWORD).unwrap();
    assert!(matches!(t.app(R::Settings), Ok(Reply::Settings(s)) if s == settings));
}

#[test]
fn no_vault_name_is_in_what_the_runtime_is_asked_to_do() {
    let (mut t, _) = T::created();
    let a = t.vault();
    t.add("Verysecretname");
    t.approve();
    t.select(a);
    t.unlock(PASSWORD).unwrap();
    t.done(R::RenameVault {
        name: "Alsosecret".into(),
    });
    assert_eq!(t.names(), ["Alsosecret", "Verysecretname"]);
    t.lock();
    let said = format!("{:?} {:?}", t.effects(), t.all_events());
    assert!(!said.to_lowercase().contains("secretname"), "{said}");
    assert!(!said.contains("Alsosecret"), "{said}");
}

#[test]
fn the_list_on_disk_can_be_lost_without_losing_a_vault() {
    let (t, a, b) = two();
    let T {
        dir,
        handle,
        events,
        _temp,
        ..
    } = t;
    stop(handle, events);
    for name in ["computer.db", "computer.db-wal", "computer.db-shm"] {
        let _ = fs::remove_file(dir.join(name));
    }
    let t = start_on(dir, _temp, PROMPT_TTL);
    assert_eq!(t.names(), ["Vault", "Vault"]);
    for (vault, name) in [(a, "Test"), (b, "Work")] {
        t.select(vault);
        t.unlock(PASSWORD).unwrap();
        assert_eq!(t.status().vault_name.as_deref(), Some(name));
    }
    let t = t.restart();
    let mut names = t.names();
    names.sort();
    assert_eq!(names, ["Test", "Work"]);
    assert_eq!(t.vault(), b);
}

#[test]
fn a_list_that_cannot_be_written_does_not_lose_a_vault() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("data");
    // Something in the way of the file.
    fs::create_dir_all(dir.join("computer.db")).unwrap();
    let t = start_on(dir, Some(temp), PROMPT_TTL);
    t.prepare(APP);
    t.done(R::CommitSetup);
    let a = t.vault();
    assert_eq!(t.state(), V::Unlocked);
    let b = t.add("Work");
    assert_eq!(t.names(), ["Test", "Work"]);
    t.select(a);
    t.unlock(PASSWORD).unwrap();
    let t = t.restart();
    assert_eq!(t.entries().len(), 2);
    t.select(b);
    t.unlock(PASSWORD).unwrap();
}

/// The one vault of an older Voult moves to its place at the start.
#[test]
fn an_old_data_directory_is_taken_over() {
    let (old, _) = T::created();
    let vault = old.vault();
    let id = old.login("Kept", "u", "pw", "https://a.example");
    let T {
        dir,
        handle,
        events,
        _temp,
        ..
    } = old;
    stop(handle, events);
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    fs::create_dir(&data).unwrap();
    let from = voult_store::vault_dir(&dir, vault);
    for name in ["vault.db", "vault.db-wal"] {
        if from.join(name).exists() {
            fs::copy(from.join(name), data.join(name)).unwrap();
        }
    }

    let t = start_on(data, Some(temp), PROMPT_TTL);
    assert!(!t.dir.join("vault.db").exists());
    assert_eq!(voult_store::vault_dirs(&t.dir).unwrap(), [vault]);
    assert_eq!((t.vault(), t.state()), (vault, V::Locked));
    assert_eq!(t.names(), ["Vault"]);
    t.unlock(PASSWORD).unwrap();
    assert_eq!(t.names(), ["Test"]);
    assert_eq!(t.reveal(id, "password", 0), "pw");
}
