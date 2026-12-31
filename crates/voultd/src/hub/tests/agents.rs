//! Sign-ins for agents: what an agent, the user and the browser each may do,
//! and that the agent learns nothing more than how it ended.

use voult_core::ItemId;
use voult_proto::Role;
use voult_proto::agent::{Reply as AgentAnswer, Request as A, SignIn, Vault};
use voult_proto::app::{AgentLogEntry, SignInPrompt};

use super::*;

const AGENT: ConnId = ConnId(20);
const SHOP: &str = "https://shop.example";
const PAGE: &str = "https://shop.example/login?next=/library";

type AgentAnswered = oneshot::Receiver<Result<AgentAnswer, Error>>;

impl T {
    fn agent_later(&self, conn: ConnId, request: A) -> AgentAnswered {
        let (reply, answer) = oneshot::channel();
        self.command(Command::Agent {
            conn,
            request,
            reply,
        });
        answer
    }

    fn agent(&self, request: A) -> Result<AgentAnswer, Error> {
        self.agent_later(AGENT, request).blocking_recv().unwrap()
    }

    fn sign_in(&self, url: &str) -> Result<AgentAnswer, Error> {
        self.agent(A::SignIn {
            url: url.into(),
            reason: Some("list\nyour books".into()),
            name: Some("Claude Code".into()),
        })
    }

    fn agents_on(&self) {
        self.agents(true);
    }

    fn agents(&self, agents: bool) {
        let settings = Settings {
            agents,
            ..Settings::default()
        };
        self.done(R::SetSettings { settings });
    }

    fn how(&self) -> Option<SignIn> {
        match self.agent(A::Status { after: None }).unwrap() {
            AgentAnswer::Status { sign_in, .. } => sign_in,
            other => panic!("{other:?}"),
        }
    }

    fn question(&self) -> SignInPrompt {
        let mut found = None;
        wait("the question with its logins", || {
            found = self.status().sign_in.filter(|q| q.logins.is_some());
            found.is_some()
        });
        found.unwrap()
    }

    fn allow(&self, item: ItemId) -> String {
        let id = self.question().id;
        self.done(R::AnswerSignIn {
            id: id.clone(),
            item: Some(item),
            browser: None,
        });
        id
    }

    fn decline(&self) {
        let id = self.status().sign_in.unwrap().id;
        self.done(R::AnswerSignIn {
            id,
            item: None,
            browser: None,
        });
    }

    fn task(&self) -> Option<b::SignInTask> {
        match self.browser(b::Request::SignInTask).unwrap() {
            b::Reply::SignInTask(task) => task,
            other => panic!("{other:?}"),
        }
    }

    fn step(
        &self,
        conn: ConnId,
        id: &str,
        origin: &str,
        password: bool,
    ) -> Result<(String, String), Code> {
        let request = b::Request::SignInStep {
            id: id.into(),
            origin: origin.into(),
            password,
        };
        match self.browser_from(conn, request).blocking_recv().unwrap() {
            Ok(b::Reply::Credentials { username, password }) => {
                Ok((username, password.expose().to_owned()))
            }
            Err(error) => Err(error.code),
            other => panic!("{other:?}"),
        }
    }

    fn report_sign_in(&self, id: &str, state: b::SignInState) -> Result<b::Reply, Error> {
        self.browser(b::Request::SignInReport {
            id: id.into(),
            state,
        })
    }

    fn agent_log(&self) -> Vec<AgentLogEntry> {
        match self.app(R::AgentLog).unwrap() {
            Reply::AgentLog(log) => log,
            other => panic!("{other:?}"),
        }
    }
}

/// A vault with one login for the shop, an approved browser, agents allowed.
fn shop() -> (T, ItemId) {
    let (t, _) = T::created();
    let item = t.login("Book shop", "reader", "s3cret", SHOP);
    t.approve();
    t.agents_on();
    (t, item)
}

fn said(sign_in: SignIn) -> AgentAnswer {
    AgentAnswer::Status {
        vault: Vault::Unlocked,
        sign_in: Some(sign_in),
    }
}

/// As the agent would get it.
fn bytes(answer: &AgentAnswer) -> Vec<u8> {
    serde_json::to_vec(answer).unwrap()
}

#[test]
fn off_until_the_user_switches_it_on() {
    let (mut t, _) = T::created();
    t.login("Book shop", "reader", "s3cret", SHOP);
    t.approve();
    t.effects();
    for request in [A::Lock, A::Status { after: None }] {
        assert_eq!(t.agent(request).unwrap_err().code, Code::Forbidden);
    }
    assert_eq!(t.sign_in(PAGE).unwrap_err().code, Code::Forbidden);
    assert_eq!(t.state(), V::Unlocked);
    assert!(t.effects().is_empty());

    t.agents_on();
    assert_eq!(
        bytes(&t.sign_in(PAGE).unwrap()),
        bytes(&said(SignIn::Asking))
    );
    // Switching it off withdraws the question.
    t.agents(false);
    assert!(t.status().sign_in.is_none());
}

#[test]
fn a_sign_in_from_the_question_to_the_end() {
    let (mut t, item) = shop();
    t.login("Another shop", "me", "other", "https://other.example");
    // One without a password, and one of a related address: not offered.
    t.login("No password", "nobody", "", SHOP);
    t.login("Related", "me", "pw", "https://www.shop.example");
    t.command(Command::Peer {
        conn: AGENT,
        role: Role::Agent,
        program: Some("/usr/bin/claude".into()),
        pid: Some(1),
    });
    t.effects();
    t.all_events();
    t.sign_in(PAGE).unwrap();
    assert!(
        t.effects()
            .iter()
            .any(|e| matches!(e, Effect::OpenWindow(Window::Prompt)))
    );
    let question = t.question();
    assert!(t.all_events().contains(&Event::SignInRequest));
    assert_eq!(question.site, SHOP);
    assert_eq!(question.program.as_deref(), Some("/usr/bin/claude"));
    assert_eq!(question.reason.as_deref(), Some("list your books"));
    assert_eq!(question.browsers.len(), 1);
    let offered: Vec<_> = question.logins.unwrap().iter().map(|l| l.item).collect();
    assert_eq!(offered, [item]);

    // Nothing for the browser before the answer.
    assert!(t.task().is_none());
    assert_eq!(t.step(CHROME, "1", SHOP, true), Err(Code::Forbidden));
    let waiting = t.agent_later(
        AGENT,
        A::Status {
            after: Some(SignIn::Asking),
        },
    );
    let id = t.allow(item);
    // The yes itself is not told.
    assert_eq!(t.how(), Some(SignIn::Asking));
    assert!(t.all_events().contains(&Event::SignInWaiting));
    // Answered twice.
    let again = R::AnswerSignIn {
        id: id.clone(),
        item: Some(item),
        browser: None,
    };
    assert_eq!(t.code(again), Code::NotFound);
    // Not before the browser took the task, which it can once.
    assert_eq!(t.step(CHROME, &id, SHOP, false), Err(Code::Forbidden));
    let task = t.task().unwrap();
    assert_eq!((task.id.as_str(), task.url.as_str()), (id.as_str(), PAGE));
    assert!(t.task().is_none());

    // The name as often as pages ask, the password once, each only for the
    // site, this sign-in and this connection.
    let name = Ok(("reader".to_owned(), String::new()));
    assert_eq!(t.step(CHROME, &id, SHOP, false), name);
    assert_eq!(t.step(CHROME, &id, SHOP, false), name);
    for (conn, id, origin) in [
        (CHROME, id.as_str(), "https://evil.example"),
        (CHROME, id.as_str(), "https://www.shop.example"),
        (CHROME, id.as_str(), "http://localhost:1"),
        (CHROME, "0", SHOP),
    ] {
        assert!(t.step(conn, id, origin, true).is_err(), "{id} {origin}");
    }
    t.connect(ConnId(11), SECRET).unwrap();
    assert_eq!(t.step(ConnId(11), &id, SHOP, true), Err(Code::Forbidden));
    let both = Ok(("reader".to_owned(), "s3cret".to_owned()));
    assert_eq!(t.step(CHROME, &id, SHOP, true), both);
    assert_eq!(t.step(CHROME, &id, SHOP, true), Err(Code::Forbidden));

    t.report_sign_in(&id, b::SignInState::Working).unwrap();
    assert_eq!(t.how(), Some(SignIn::Asking));
    t.report_sign_in(&id, b::SignInState::PersonNeeded).unwrap();
    assert_eq!(
        bytes(&waiting.blocking_recv().unwrap().unwrap()),
        bytes(&said(SignIn::PersonNeeded))
    );
    t.report_sign_in(&id, b::SignInState::SignedIn).unwrap();
    assert_eq!(t.how(), Some(SignIn::SignedIn));
    // It is over, for the browser too.
    assert_eq!(t.step(CHROME, &id, SHOP, false), Err(Code::Forbidden));
    let late = t.report_sign_in(&id, b::SignInState::NoForm);
    assert_eq!(late.unwrap_err().code, Code::Forbidden);

    let log = t.agent_log();
    assert_eq!(log.len(), 1);
    assert_eq!(
        (log[0].site.as_str(), log[0].result),
        (SHOP, SignIn::SignedIn)
    );
    // Sealed on disk, and still there after a restart.
    for path in files(&t.dir) {
        let found = fs::read(&path).unwrap();
        let found = found.windows(12).any(|w| w == b"shop.example");
        assert!(!found, "{}", path.display());
    }
    let t = t.restart();
    assert_eq!(t.code(R::AgentLog), Code::Locked);
    t.unlock(PASSWORD).unwrap();
    assert_eq!(t.agent_log().len(), 1);
}

fn files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.push(path);
        }
    }
    found
}

#[test]
fn every_no_reads_the_same() {
    let mut answers = Vec::new();
    // Declined.
    let (t, item) = shop();
    t.sign_in(PAGE).unwrap();
    t.question();
    t.decline();
    answers.push(t.agent(A::Status { after: None }).unwrap());
    // Asked again too soon, without a window.
    let (mut t, _) = (t, item);
    t.effects();
    answers.push(t.sign_in(PAGE).unwrap());
    assert!(t.effects().is_empty());
    assert!(t.status().sign_in.is_none());

    // Nothing saved for it: the user sees that and declines.
    let (t, _) = shop();
    t.sign_in("https://unknown.example/").unwrap();
    assert!(t.question().logins.unwrap().is_empty());
    t.decline();
    answers.push(t.agent(A::Status { after: None }).unwrap());

    // The window is closed.
    let (t, _) = shop();
    t.sign_in(PAGE).unwrap();
    t.command(Command::WindowClosed(Window::Prompt));
    answers.push(t.agent(A::Status { after: None }).unwrap());

    // Allowed, and the browser window closed.
    let (t, item) = shop();
    t.sign_in(PAGE).unwrap();
    let id = t.allow(item);
    t.task().unwrap();
    t.report_sign_in(&id, b::SignInState::Closed).unwrap();
    answers.push(t.agent(A::Status { after: None }).unwrap());

    // Nobody answers.
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("data");
    let t = start_on(dir, Some(temp), Duration::from_millis(300));
    t.prepare(APP);
    t.done(R::CommitSetup);
    t.approve();
    t.agents_on();
    t.sign_in(PAGE).unwrap();
    let waiting = t.agent_later(
        AGENT,
        A::Status {
            after: Some(SignIn::Asking),
        },
    );
    answers.push(waiting.blocking_recv().unwrap().unwrap());

    let no = bytes(&said(SignIn::NotSignedIn));
    for answer in &answers {
        assert_eq!(bytes(answer), no);
    }
}

#[test]
fn after_three_refusals_no_window_opens() {
    let (mut t, _) = shop();
    for site in ["a", "b", "c"] {
        t.sign_in(&format!("https://{site}.example/")).unwrap();
        assert_eq!(t.how(), Some(SignIn::Asking));
        t.decline();
    }
    t.effects();
    let refused = t.sign_in("https://d.example/").unwrap();
    assert_eq!(bytes(&refused), bytes(&said(SignIn::NotSignedIn)));
    assert!(t.effects().is_empty());
}

#[test]
fn one_question_at_a_time() {
    let (t, item) = shop();
    for bad in [
        "shop.example",
        "http://localhost:1",
        "https://x@shop.example",
    ] {
        assert_eq!(t.sign_in(bad).unwrap_err().code, Code::Invalid);
    }
    t.sign_in(PAGE).unwrap();
    let id = t.question().id;
    // The same again is the same question; another one has to wait.
    t.sign_in(PAGE).unwrap();
    assert_eq!(t.question().id, id);
    let other = t.sign_in("https://other.example/").unwrap_err();
    assert_eq!(other.code, Code::Busy);
    // Not one of those offered.
    let foreign = t.login("Other", "me", "pw", "https://other.example");
    let wrong = R::AnswerSignIn {
        id: id.clone(),
        item: Some(foreign),
        browser: None,
    };
    assert_eq!(t.code(wrong), Code::Invalid);
    t.allow(item);
    assert_eq!(t.sign_in(PAGE).unwrap_err().code, Code::Busy);
    // The agent goes: that withdraws nothing. The browser goes: that does.
    t.command(Command::Closed(AGENT));
    assert_eq!(t.how(), Some(SignIn::Asking));
    t.command(Command::Closed(CHROME));
    assert_eq!(t.how(), Some(SignIn::NotSignedIn));
}

#[test]
fn a_locked_vault_is_unlocked_by_the_user_only() {
    let (mut t, a, b) = two();
    t.approve();
    t.agents_on();
    t.select(a);
    assert_eq!(t.state(), V::Locked);
    t.sign_in(PAGE).unwrap();
    assert!(t.status().sign_in.unwrap().logins.is_none());
    // The login is in the other vault: the question stays.
    t.select(b);
    assert!(t.status().sign_in.is_some());
    t.unlock(PASSWORD).unwrap();
    assert!(t.question().logins.unwrap().is_empty());
    // Saved while the question is there.
    let item = t.login("Book shop", "reader", "s3cret", SHOP);
    wait("the new login", || {
        let logins = t.status().sign_in.unwrap().logins.unwrap();
        logins.iter().any(|l| l.item == item)
    });

    // A switch ends what is under way, and gives nothing out any more.
    let id = t.allow(item);
    t.task().unwrap();
    t.select(a);
    t.unlock(PASSWORD).unwrap();
    assert_eq!(t.how(), Some(SignIn::NotSignedIn));
    assert_eq!(t.step(CHROME, &id, SHOP, true), Err(Code::Forbidden));

    // So does a lock, also the agent's own.
    t.select(b);
    t.unlock(PASSWORD).unwrap();
    t.sign_in(PAGE).unwrap();
    let id = t.allow(item);
    t.task().unwrap();
    t.agent(A::Lock).unwrap();
    assert_eq!(t.state(), V::Locked);
    assert!(t.step(CHROME, &id, SHOP, true).is_err());
    t.unlock(PASSWORD).unwrap();
    assert_eq!(t.step(CHROME, &id, SHOP, true), Err(Code::Forbidden));
    assert_eq!(t.agent_log().len(), 2);
    t.effects();
}

#[test]
fn a_browser_must_be_there_and_not_controlled() {
    let (t, _) = T::created();
    let item = t.login("Book shop", "reader", "s3cret", SHOP);
    t.agents_on();
    t.sign_in(PAGE).unwrap();
    assert_eq!(t.how(), Some(SignIn::NoBrowser));
    t.approve();
    // Its process cannot be looked at, which counts as controlled.
    t.command(Command::Peer {
        conn: CHROME,
        role: Role::Browser,
        program: None,
        pid: None,
    });
    let origin = SHOP.to_owned();
    for request in [
        b::Request::LoginsFor {
            origin: origin.clone(),
        },
        b::Request::Fill { item, origin },
        b::Request::SignInTask,
    ] {
        assert_eq!(t.browser(request).unwrap_err().code, Code::Forbidden);
    }
    assert!(matches!(
        t.browser(b::Request::State),
        Ok(b::Reply::State {
            controlled: true,
            ..
        })
    ));
    t.sign_in(PAGE).unwrap();
    assert_eq!(t.how(), Some(SignIn::Controlled));
}

#[test]
fn an_agent_question_stands_alone() {
    let (mut t, _) = shop();
    t.sign_in(PAGE).unwrap();
    // A second browser is not asked about meanwhile: the click could hit it.
    let other = format!("x{SECRET}");
    let code = |t: &T| t.connect(OTHER, &other).unwrap_err().code;
    assert_eq!(code(&t), Code::NeedsApproval);
    assert!(t.status().browser.is_none());
    t.decline();
    assert_eq!(code(&t), Code::NeedsApproval);
    let browser = t.status().browser.unwrap().browser;
    // Nor does an agent ask over that, or lock it away.
    let asked = t.sign_in("https://other.example/").unwrap_err();
    assert_eq!(asked.code, Code::Busy);
    assert_eq!(t.agent(A::Lock).unwrap_err().code, Code::Busy);
    assert_eq!(t.status().browser.unwrap().browser, browser);
    t.effects();
}

#[test]
fn a_question_that_another_covered_comes_back() {
    let (mut t, _) = shop();
    t.sign_in(PAGE).unwrap();
    // A computer that wants to join is asked about in the same window.
    let prompt = voult_proto::app::JoinPrompt {
        session: "s".into(),
        vault_name: "Test".into(),
        device_name: "Desk".into(),
        number: "123456".into(),
        expires_ms: 0,
    };
    t.job(move |engine| engine.emit(Event::JoinRequest(prompt)));
    t.effects();
    t.command(Command::WindowClosed(Window::Prompt));
    let opened = |e: &Effect| matches!(e, Effect::OpenWindow(Window::Prompt));
    assert!(t.effects().iter().any(opened));
    assert_eq!(t.how(), Some(SignIn::Asking));
    t.command(Command::WindowClosed(Window::Prompt));
    assert_eq!(t.how(), Some(SignIn::NotSignedIn));
}

#[test]
fn locking_or_waiting_does_not_buy_more_questions() {
    let (mut t, _) = shop();
    for site in ["a", "b", "c"] {
        t.sign_in(&format!("https://{site}.example/")).unwrap();
        assert!(t.status().sign_in.is_some());
        t.agent(A::Lock).unwrap();
        assert_eq!(t.state(), V::Locked);
        t.unlock(PASSWORD).unwrap();
    }
    t.effects();
    t.sign_in("https://d.example/").unwrap();
    assert!(t.effects().is_empty());
    // And it cannot keep the user out.
    assert_eq!(t.agent(A::Lock).unwrap_err().code, Code::Busy);
    assert_eq!(t.state(), V::Unlocked);
}
