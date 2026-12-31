//! Sign-ins that agents ask for (DESIGN section 12). An agent can only ask; the
//! user answers in a window of ours, and a browser the user approved does it in
//! a window of its own. Nothing here tells an agent what is in the vault.
//!
//! There is one sign-in per computer at a time: a question ([`Ask`]), then,
//! once allowed, a task for one browser ([`Run`]), then only how it ended.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use logger::{Logger, Metadata, VoultContext, VoultLogger, metadata};
use tokio::sync::oneshot;
use tokio::time::Instant;
use voult_core::ItemId;
use voult_core::matching::{Rank, canonical_origin};
use voult_proto::agent::{MAX_NAME, MAX_REASON, MAX_URL, Reply, Request, SignIn, Vault};
use voult_proto::app::{AgentLogEntry, SignInBrowser, SignInLogin, SignInPrompt, VaultState};
use voult_proto::browser::{self, SignInState, SignInTask};
use voult_proto::{Code, Error, Event, Text};

use super::Hub;
use crate::engine::{
    AgentReply, BrowserReply, Command, ConnId, Effect, LockReason, Window, fail, invalid, no_vault,
    now_ms,
};

const LOG: VoultLogger = Logger::create(VoultContext::Browser);

/// Shorter than the 60 seconds after which Codex gives up on a call.
const HOLD: Duration = Duration::from_secs(50);
/// How long an ended sign-in is still told.
const REMEMBER: Duration = Duration::from_secs(600);
/// A site is not asked about again this soon after a no.
const SITE_PAUSE: Duration = Duration::from_secs(60);
const REFUSALS: usize = 3;
const REFUSAL_WINDOW: Duration = Duration::from_secs(600);
/// Locks for agents that ended an open session, in the same time.
const LOCKS: usize = 3;
/// A browser that says nothing for this long has given up. It gives itself
/// less.
const WORKING: Duration = Duration::from_secs(120);
/// The user finishes by hand: five minutes in the browser, and some room.
const PERSON: Duration = Duration::from_secs(330);
/// How long a window may take to close.
const CLOSING: Duration = Duration::from_secs(2);
/// Agents that wait for a change, at most.
const MAX_WAITING: usize = 16;

/// The question on screen, or about to be.
struct Ask {
    id: String,
    url: String,
    site: String,
    program: Option<String>,
    name: Option<String>,
    reason: Option<String>,
    /// `None` while the vault is locked.
    logins: Option<Vec<SignInLogin>>,
    expires: Instant,
    /// Another question came before it in the same window, whose closing then
    /// says nothing about this one.
    covered: bool,
}

/// Allowed, and handed to one browser connection.
struct Run {
    id: String,
    url: String,
    site: String,
    program: Option<String>,
    item: ItemId,
    conn: ConnId,
    state: SignIn,
    task_given: bool,
    password_given: bool,
    until: Instant,
}

struct Waiting {
    conn: ConnId,
    after: SignIn,
    until: Instant,
    reply: AgentReply,
}

pub(super) struct Agents {
    ask: Option<Ask>,
    run: Option<Run>,
    ended: Option<(SignIn, Instant)>,
    refusals: Vec<Instant>,
    locks: Vec<Instant>,
    refused: HashMap<String, Instant>,
    waiting: Vec<Waiting>,
    programs: HashMap<ConnId, String>,
    serial: u64,
    ttl: Duration,
}

impl Agents {
    pub(super) fn new(ttl: Duration) -> Self {
        Self {
            ask: None,
            run: None,
            ended: None,
            refusals: Vec::new(),
            locks: Vec::new(),
            refused: HashMap::new(),
            waiting: Vec::new(),
            programs: HashMap::new(),
            serial: 0,
            ttl,
        }
    }

    pub(super) fn peer(&mut self, conn: ConnId, program: String) {
        self.programs.insert(conn, program);
    }

    pub(super) fn asking(&self) -> bool {
        self.ask.is_some()
    }

    /// Another question takes the window first.
    pub(super) fn cover(&mut self) {
        if let Some(ask) = &mut self.ask {
            ask.covered = true;
        }
    }

    fn state(&self) -> Option<SignIn> {
        if self.ask.is_some() {
            return Some(SignIn::Asking);
        }
        let ended = self.ended.filter(|(_, at)| at.elapsed() < REMEMBER);
        let run = self.run.as_ref().map(|run| run.state);
        run.or(ended.map(|(state, _)| state))
    }

    /// When [`Hub::agents_tick`] has something to do next.
    pub(super) fn expires(&self) -> Option<Instant> {
        let ask = self.ask.iter().map(|a| a.expires);
        let run = self.run.iter().map(|r| r.until);
        let waiting = self.waiting.iter().map(|w| w.until);
        ask.chain(run).chain(waiting).min()
    }
}

/// The canonical origin of a sign-in page an agent names.
fn site(url: &str) -> Result<String, Error> {
    let unusable = || invalid("Give the https address of the page with the sign-in form.");
    // Browsers read a backslash as a slash, other programs do not.
    let odd = |c: char| c.is_control() || c.is_whitespace() || c == '\\';
    if url.len() > MAX_URL || url.chars().any(odd) {
        return Err(unusable());
    }
    let (_, rest) = url.split_once("://").ok_or_else(unusable)?;
    // `https://bank.example@evil.example` reads as another site than it is.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if authority.contains('@') {
        return Err(unusable());
    }
    let site = canonical_origin(url).ok_or_else(unusable)?;
    if on_this_computer(&site) {
        // The agent could be the one that answers there, and get the password.
        return Err(invalid(
            "Voult does not sign in to sites on this computer for agents. Ask the user to do it.",
        ));
    }
    Ok(site)
}

/// Whether any program here could be behind this canonical origin.
fn on_this_computer(site: &str) -> bool {
    let Some(host) = site.strip_prefix("https://") else {
        // `http` is only ever taken for such hosts.
        return true;
    };
    if let Some(v6) = host.strip_prefix('[') {
        let ip = v6
            .split(']')
            .next()
            .and_then(|ip| ip.parse::<Ipv6Addr>().ok());
        return ip.is_none_or(|ip| local(ip.to_canonical()));
    }
    let host = host.split(':').next().unwrap_or(host).trim_end_matches('.');
    match host.parse::<Ipv4Addr>() {
        Ok(ip) => local(ip.into()),
        Err(_) => {
            let last = host.rsplit('.').next();
            matches!(last, Some("localhost" | "test"))
        }
    }
}

fn local(ip: IpAddr) -> bool {
    ip.is_loopback() || ip.is_unspecified()
}

/// A claim of the agent, as one short line without characters that could
/// change how the text around it reads.
fn claim(text: Option<String>, max: usize) -> Option<String> {
    let text: String = voult_proto::shown(&text?)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

impl Hub {
    pub(super) fn agent(&mut self, conn: ConnId, request: Request, reply: AgentReply) {
        if !self.settings.borrow().agents {
            let off = "The user has not switched on agents. They can do so in Voult, under \
                       Settings, Agents.";
            drop(reply.send(Err(fail(Code::Forbidden, off))));
            return;
        }
        let answer = match request {
            Request::Lock => {
                if let Err(error) = self.agent_may_lock() {
                    drop(reply.send(Err(error)));
                    return;
                }
                return self.lock_all(LockReason::Manual, move |_| {
                    let _ = reply.send(Ok(Reply::Done));
                });
            }
            Request::Status { after: Some(after) }
                if self.agents.state() == Some(after)
                    && after.pending()
                    && self.agents.waiting.len() < MAX_WAITING =>
            {
                self.agents.waiting.push(Waiting {
                    conn,
                    after,
                    until: Instant::now() + HOLD,
                    reply,
                });
                return;
            }
            Request::Status { .. } => Ok(self.agent_status()),
            Request::SignIn { url, reason, name } => self
                .ask_sign_in(conn, url, reason, name)
                .map(|()| self.agent_status()),
        };
        let _ = reply.send(answer);
    }

    /// Locking is safe, but it must not take away the user's own questions or
    /// keep them out by being repeated.
    fn agent_may_lock(&mut self) -> Result<(), Error> {
        if self.browsers.asking() || self.join_prompt {
            let asking = "Voult is asking the user something else. Try again in a minute.";
            return Err(fail(Code::Busy, asking));
        }
        if self.selected_state() != VaultState::Unlocked {
            return Ok(());
        }
        let locks = &mut self.agents.locks;
        locks.retain(|at| at.elapsed() < REFUSAL_WINDOW);
        if locks.len() >= LOCKS {
            let often = "Voult was locked for agents several times. Ask the user to lock it.";
            return Err(fail(Code::Busy, often));
        }
        locks.push(Instant::now());
        Ok(())
    }

    fn agent_status(&self) -> Reply {
        Reply::Status {
            vault: match self.selected_state() {
                VaultState::Unlocked => Vault::Unlocked,
                VaultState::Locked => Vault::Locked,
                _ => Vault::None,
            },
            sign_in: self.agents.state(),
        }
    }

    fn ask_sign_in(
        &mut self,
        conn: ConnId,
        url: String,
        reason: Option<String>,
        name: Option<String>,
    ) -> Result<(), Error> {
        let site = site(&url)?;
        let busy = |message: &str| Err(fail(Code::Busy, message));
        if let Some(ask) = &self.agents.ask {
            return match ask.site == site {
                // The same agent again, more likely than another one.
                true => Ok(()),
                false => busy("Voult is asking the user about another sign-in. Wait for it."),
            };
        }
        if self.agents.run.is_some() {
            return busy("Another sign-in is under way. Wait for it.");
        }
        if !matches!(
            self.selected_state(),
            VaultState::Locked | VaultState::Unlocked
        ) {
            return Err(no_vault());
        }
        let now = Instant::now();
        let agents = &mut self.agents;
        agents.refusals.retain(|at| at.elapsed() < REFUSAL_WINDOW);
        agents.refused.retain(|_, at| at.elapsed() < SITE_PAUSE);
        // Without a window, and with the answer that any refusal gives.
        if agents.refusals.len() >= REFUSALS || agents.refused.contains_key(&site) {
            LOG.log("a sign-in was refused without asking", Metadata::new());
            agents.ended = Some((SignIn::NotSignedIn, now));
            return Ok(());
        }
        if self.browsers.asking() || self.join_prompt || self.switching.is_some() {
            return busy("Voult is asking the user something else. Try again in a minute.");
        }
        let (free, controlled) = self.sign_in_browsers();
        if free.is_empty() {
            let why = match controlled {
                true => SignIn::Controlled,
                false => SignIn::NoBrowser,
            };
            self.agents.ended = Some((why, now));
            return Ok(());
        }
        let agents = &mut self.agents;
        // The window of the question before may still be closing, which must not
        // answer this one.
        let closing = agents.ended.is_some_and(|(_, at)| at.elapsed() < CLOSING);
        agents.serial += 1;
        agents.ask = Some(Ask {
            id: agents.serial.to_string(),
            url,
            site,
            program: agents.programs.get(&conn).cloned(),
            name: claim(name, MAX_NAME),
            reason: claim(reason, MAX_REASON),
            logins: None,
            expires: now + agents.ttl,
            covered: closing,
        });
        LOG.log("an agent asks for a sign-in", Metadata::new());
        self.emit(Event::SignInRequest);
        self.load_sign_in_logins();
        self.effect(Effect::OpenWindow(Window::Prompt));
        Ok(())
    }

    /// The approved browsers that are connected and not controlled, the newest
    /// connection of each, and whether one was left out for being controlled.
    fn sign_in_browsers(&mut self) -> (Vec<(ConnId, SignInBrowser)>, bool) {
        let known = match self.computer().map(|c| c.browsers()) {
            Some(Ok(known)) => known,
            _ => return (Vec::new(), false),
        };
        let mut free = Vec::new();
        let mut controlled = false;
        for browser in known {
            for conn in self.browsers.connections(&browser.secret_hash) {
                if self.browsers.controlled(conn) {
                    controlled = true;
                    continue;
                }
                let shown = SignInBrowser {
                    id: browser.id.clone(),
                    name: browser.name.clone(),
                };
                free.push((conn, shown));
                break;
            }
        }
        (free, controlled)
    }

    pub(super) fn sign_in_prompt(&mut self) -> Option<SignInPrompt> {
        self.agents.ask.as_ref()?;
        let browsers = self.sign_in_browsers().0;
        let ask = self.agents.ask.as_ref()?;
        Some(SignInPrompt {
            id: ask.id.clone(),
            site: ask.site.clone(),
            program: ask.program.clone(),
            name: ask.name.clone(),
            reason: ask.reason.clone(),
            logins: ask.logins.clone(),
            browsers: browsers.into_iter().map(|(_, shown)| shown).collect(),
        })
    }

    /// Reads which logins there are to choose from, once the vault is open.
    pub(super) fn load_sign_in_logins(&mut self) {
        let Some(ask) = &self.agents.ask else { return };
        if self.selected_state() != VaultState::Unlocked {
            return;
        }
        let Some(engine) = self.slot(self.selected).and_then(|s| s.engine.as_ref()) else {
            return;
        };
        let (reply, answer) = oneshot::channel();
        let _ = engine.commands.send(Command::Browser {
            conn: ConnId(0),
            request: browser::Request::LoginsFor {
                origin: ask.site.clone(),
            },
            reply,
        });
        let (id, serial) = (ask.id.clone(), self.selected);
        self.after(answer, move |hub, answer| {
            // Of the vault that is still selected and still open, or nothing.
            if hub.selected != serial || hub.selected_state() != VaultState::Unlocked {
                return;
            }
            let Some(ask) = hub.agents.ask.as_mut().filter(|a| a.id == id) else {
                return;
            };
            let Ok(Ok(browser::Reply::Logins(logins))) = answer else {
                return;
            };
            let exact = logins
                .into_iter()
                .filter(|l| l.rank == Some(Rank::Exact) && l.has_password)
                .map(|l| SignInLogin {
                    item: l.item,
                    title: l.title,
                    username: l.username,
                })
                .collect();
            if ask.logins.as_ref() != Some(&exact) {
                ask.logins = Some(exact);
                hub.emit(Event::SignInRequest);
            }
        });
    }

    /// The user's answer. No `item` is a no.
    pub(super) fn answer_sign_in(
        &mut self,
        id: &str,
        item: Option<ItemId>,
        browser: Option<&str>,
    ) -> Result<(), Error> {
        let expired = || fail(Code::NotFound, "That request has expired.");
        let ask = self.agents.ask.as_ref().filter(|a| a.id == id);
        let ask = ask.ok_or_else(expired)?;
        let Some(item) = item else {
            self.end_sign_in(SignIn::NotSignedIn);
            return Ok(());
        };
        let offered = |l: &SignInLogin| l.item == item;
        let offered = ask.logins.as_ref().is_some_and(|l| l.iter().any(offered));
        self.need_open()?;
        if !offered {
            return Err(invalid("Choose one of the logins."));
        }
        let (free, _) = self.sign_in_browsers();
        let chosen = match browser {
            Some(id) => free.iter().find(|(_, b)| b.id == id),
            None if free.len() == 1 => free.first(),
            None => return Err(invalid("Choose a browser.")),
        };
        let gone = || fail(Code::Offline, "That browser is not connected any more.");
        let conn = chosen.ok_or_else(gone)?.0;
        let Some(ask) = self.agents.ask.take() else {
            return Err(expired());
        };
        self.agents.run = Some(Run {
            id: ask.id,
            url: ask.url,
            site: ask.site,
            program: ask.program,
            item,
            conn,
            // An agent is not told of the yes: with a site that then refuses, it
            // would know that there is a login.
            state: SignIn::Asking,
            task_given: false,
            password_given: false,
            until: Instant::now() + WORKING,
        });
        LOG.log("the user allowed a sign-in", Metadata::new());
        self.question_gone();
        self.emit(Event::SignInWaiting);
        self.wake_agents();
        Ok(())
    }

    fn question_gone(&self) {
        if !self.join_prompt && !self.browsers.asking() {
            self.effect(Effect::PromptGone);
        }
        self.emit(Event::SignInRequestGone);
    }

    /// Ends whatever is under way, and notes how. Nothing happens without one.
    pub(super) fn end_sign_in(&mut self, how: SignIn) {
        let ask = self.agents.ask.take();
        let run = self.agents.run.take();
        if let Some(ask) = &ask {
            // Every question without a yes counts, whatever ended it: an agent
            // could else go on by locking or by waiting it out.
            let now = Instant::now();
            self.agents.refused.insert(ask.site.clone(), now);
            self.agents.refusals.push(now);
        }
        let (site, program) = match (&ask, run) {
            (Some(ask), _) => (ask.site.clone(), ask.program.clone()),
            (None, Some(run)) => (run.site, run.program),
            (None, None) => return,
        };
        self.agents.ended = Some((how, Instant::now()));
        LOG.log(
            "a sign-in for an agent ended",
            metadata! { "state" => format!("{how:?}") },
        );
        // Written before the clients are told, as they read it again then.
        // While locked it is not kept: there is no key to seal it with.
        if let Some(engine) = self.slot(self.selected).and_then(|s| s.engine.as_ref()) {
            let entry = AgentLogEntry {
                at_ms: now_ms(),
                site,
                program,
                result: how,
            };
            let _ = engine.commands.send(Command::SignInEnded(entry));
        }
        // Also after a run: Settings shows the list.
        if ask.is_some() {
            self.question_gone();
        } else {
            self.emit(Event::SignInRequestGone);
        }
        self.wake_agents();
    }

    /// Answers those who waited for another state than there was.
    fn wake_agents(&mut self) {
        let state = self.agents.state();
        let waiting = std::mem::take(&mut self.agents.waiting);
        let (still, done): (Vec<_>, Vec<_>) =
            waiting.into_iter().partition(|w| state == Some(w.after));
        self.agents.waiting = still;
        for waiting in done {
            let _ = waiting.reply.send(Ok(self.agent_status()));
        }
    }

    /// What has run out of time by now.
    pub(super) fn agents_tick(&mut self) {
        let now = Instant::now();
        let ask = self.agents.ask.as_ref().is_some_and(|a| a.expires <= now);
        let run = self.agents.run.as_ref().is_some_and(|r| r.until <= now);
        if ask || run {
            self.end_sign_in(SignIn::NotSignedIn);
        }
        let waiting = std::mem::take(&mut self.agents.waiting);
        let (done, still): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|w| w.until <= now);
        self.agents.waiting = still;
        for waiting in done {
            let _ = waiting.reply.send(Ok(self.agent_status()));
        }
    }

    pub(super) fn agents_closed(&mut self, conn: ConnId) {
        self.agents.programs.remove(&conn);
        self.agents.waiting.retain(|w| w.conn != conn);
        // The browser went. An agent that goes withdraws nothing: `voult login`
        // ends after 50 seconds, and the user may just be reading.
        if self.agents.run.as_ref().is_some_and(|r| r.conn == conn) {
            self.end_sign_in(SignIn::NotSignedIn);
        }
    }

    /// The window that shows questions was closed.
    pub(super) fn sign_in_window_closed(&mut self) {
        let Some(ask) = &mut self.agents.ask else {
            return;
        };
        if std::mem::take(&mut ask.covered) {
            self.effect(Effect::OpenWindow(Window::Prompt));
        } else {
            self.end_sign_in(SignIn::NotSignedIn);
        }
    }

    // -- the browser that does it

    /// The run that `conn` was given, if `id` is its.
    fn run_of(&mut self, conn: ConnId, id: &str) -> Result<&mut Run, Error> {
        let run = self.agents.run.as_mut();
        run.filter(|r| r.conn == conn && r.id == id && r.task_given)
            .ok_or_else(|| fail(Code::Forbidden, "There is no such sign-in."))
    }

    pub(super) fn sign_in_task(&mut self, conn: ConnId) -> Option<SignInTask> {
        let run = self.agents.run.as_mut().filter(|r| r.conn == conn)?;
        (!std::mem::replace(&mut run.task_given, true)).then(|| SignInTask {
            id: run.id.clone(),
            url: run.url.clone(),
        })
    }

    pub(super) fn sign_in_step(
        &mut self,
        conn: ConnId,
        id: String,
        origin: String,
        password: bool,
        reply: BrowserReply,
    ) {
        let run = match self.run_of(conn, &id) {
            Ok(run) => run,
            Err(error) => return drop(reply.send(Err(error))),
        };
        if password && std::mem::replace(&mut run.password_given, true) {
            let twice = fail(Code::Forbidden, "The password was given already.");
            return drop(reply.send(Err(twice)));
        }
        let item = run.item;
        let Some(engine) = self.slot(self.selected).and_then(|s| s.engine.as_ref()) else {
            return drop(reply.send(Err(super::damaged())));
        };
        // `Fill` checks that the page is exactly one the login is saved for.
        let (sender, answer) = oneshot::channel();
        let _ = engine.commands.send(Command::Browser {
            conn,
            request: browser::Request::Fill { item, origin },
            reply: sender,
        });
        self.after(answer, move |hub, answer| {
            let answer = match answer {
                Ok(Ok(browser::Reply::Credentials { username, .. })) if !password => {
                    Ok(browser::Reply::Credentials {
                        username,
                        password: Text::new(""),
                    })
                }
                Ok(answer) => answer,
                Err(_) => return,
            };
            // It may have ended meanwhile: then nothing is given out any more.
            match hub.run_of(conn, &id) {
                Err(error) => drop(reply.send(Err(error))),
                Ok(run) => {
                    if password && answer.is_err() {
                        run.password_given = false;
                    }
                    let _ = reply.send(answer);
                }
            }
        });
    }

    pub(super) fn sign_in_report(
        &mut self,
        conn: ConnId,
        id: &str,
        state: SignInState,
    ) -> Result<(), Error> {
        let run = self.run_of(conn, id)?;
        let (state, room) = match state {
            SignInState::Working => (SignIn::Asking, WORKING),
            SignInState::PersonNeeded => (SignIn::PersonNeeded, PERSON),
            SignInState::SignedIn => return self.sign_in_over(SignIn::SignedIn),
            SignInState::NoForm => return self.sign_in_over(SignIn::NoForm),
            SignInState::Controlled => return self.sign_in_over(SignIn::Controlled),
            SignInState::Closed => return self.sign_in_over(SignIn::NotSignedIn),
        };
        // Saying the same again does not buy time.
        if run.state != state {
            run.state = state;
            run.until = Instant::now() + room;
            self.wake_agents();
        }
        Ok(())
    }

    fn sign_in_over(&mut self, how: SignIn) -> Result<(), Error> {
        self.end_sign_in(how);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{claim, site};

    #[test]
    fn only_plain_web_addresses_are_sites() {
        assert_eq!(
            site("https://Shop.example:443/login?next=/a@b#c").unwrap(),
            "https://shop.example"
        );
        assert_eq!(site("https://10.0.0.1/x").unwrap(), "https://10.0.0.1");
        let long = format!("https://a.example/{}", "x".repeat(2100));
        for bad in [
            "shop.example",
            "http://shop.example",
            "http://localhost:8080/x",
            "https://localhost",
            "https://dev.localhost.:8443/",
            "https://shop.test",
            "https://127.0.0.2",
            "https://0x7f.1/",
            "https://0.0.0.0",
            "https://[::1]:8443/",
            "https://[::ffff:127.0.0.1]/",
            "https://shop.example@evil.example/",
            "https://shop.example:pw@evil.example",
            "https://a.example\\@evil.example",
            "https://a.example/ x",
            "https://a.example/\n",
            "javascript://a.example/%0aalert(1)",
            "file:///etc/passwd",
            "chrome://settings",
            "https://",
            "",
            &long,
        ] {
            assert!(site(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn claims_are_one_short_line() {
        assert_eq!(claim(Some(" a\nb ".into()), 60).as_deref(), Some("a b"));
        assert_eq!(claim(Some("\u{202e}\n".into()), 60), None);
        assert_eq!(claim(Some("x".repeat(99)), 60).unwrap().len(), 60);
        assert_eq!(claim(None, 60), None);
    }
}
