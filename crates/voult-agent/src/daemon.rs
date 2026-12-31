//! The three requests of `agent.sock` and the waiting around them, shared by
//! the command and the MCP server.
//!
//! Nothing here holds a secret: the daemon never sends one on this socket.

use std::io;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use voult_proto::agent::{MAX_AGENT, MAX_NAME, MAX_REASON, MAX_URL, Reply, Request, SignIn, Vault};
use voult_proto::{
    Envelope, FrameError, Hello, HelloReply, PROTOCOL, Role, ServerMessage, read, write,
};

/// A call answers after this long at most, since Codex ends tool calls after
/// 60 seconds.
const LIMIT: Duration = Duration::from_secs(50);
/// For what the daemon answers at once: a daemon that hangs must not hang us.
const AT_ONCE: Duration = Duration::from_secs(5);
/// Between two waits that were answered at once without news, so that a daemon
/// that misbehaves cannot make us spin.
const PAUSE: Duration = Duration::from_millis(100);

const NOT_RUNNING: &str = "Voult is not running. Ask the user to open Voult.";
const NO_ANSWER: &str =
    "Voult did not answer. Try again in a moment, or ask the user to restart Voult.";
const OTHER_VERSION: &str =
    "Voult and the voult command are different versions. Ask the user to restart Voult.";

/// How long a whole call may take. Debug builds can shorten it for tests.
pub fn limit() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("VOULT_AGENT_LIMIT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return Duration::from_millis(ms);
    }
    LIMIT
}

/// What a command or tool call ends with.
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub text: String,
    /// The exit code of the command: 0 signed in or done, 1 not, 3 still
    /// waiting for the user.
    pub code: u8,
    /// It could not be done at all, as opposed to "not signed in".
    pub failed: bool,
}

impl Outcome {
    fn done(text: impl Into<String>, code: u8) -> Self {
        Self {
            text: text.into(),
            code,
            failed: false,
        }
    }

    pub fn failure(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            code: 1,
            failed: true,
        }
    }
}

/// The text for a state, word for word as the plan has it.
pub fn state_text(state: SignIn) -> &'static str {
    match state {
        SignIn::Asking => "Waiting for the user. Call `voult_status` with `wait`.",
        SignIn::PersonNeeded => "The user has to finish in the Voult window in Chrome.",
        SignIn::SignedIn => "Signed in. Reload your page.",
        SignIn::NoForm => "There is no sign-in form at that address. You may be signed in already.",
        SignIn::NotSignedIn => {
            "Not signed in. Ask the user what to do; do not try again by yourself."
        }
        SignIn::NoBrowser => "Chrome is not running, or the Voult extension is not connected.",
        SignIn::Controlled => {
            "This browser is controlled as a whole. Connect through a browser extension instead."
        }
    }
}

fn state_code(state: SignIn) -> u8 {
    match state {
        SignIn::SignedIn => 0,
        s if s.pending() => 3,
        _ => 1,
    }
}

/// `voult/agent.sock` in `$XDG_RUNTIME_DIR`, absolute only: a relative one
/// would reach whatever lies in the working directory.
///
/// Codex starts MCP servers without that variable. Then it is the place where
/// systemd puts the directory; this process belongs to the user it is for.
fn socket_path() -> Option<PathBuf> {
    let dir = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => {
            let user = std::fs::metadata("/proc/self").ok()?.uid();
            PathBuf::from(format!("/run/user/{user}"))
        }
    };
    dir.is_absolute().then(|| dir.join("voult/agent.sock"))
}

struct Connection {
    stream: UnixStream,
    next: u64,
}

enum Failure {
    /// The time for this request is over.
    Late,
    Said(String),
}

impl From<Failure> for Outcome {
    fn from(failure: Failure) -> Self {
        Self::failure(match failure {
            Failure::Late => NO_ANSWER.to_owned(),
            Failure::Said(text) => text,
        })
    }
}

fn broken(error: FrameError) -> Failure {
    match error {
        FrameError::Io(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) =>
        {
            Failure::Late
        }
        _ => Failure::Said(NO_ANSWER.to_owned()),
    }
}

impl Connection {
    fn open() -> Result<Self, Failure> {
        let not_running = || Failure::Said(NOT_RUNNING.to_owned());
        let path = socket_path().ok_or_else(not_running)?;
        let mut stream = UnixStream::connect(path).map_err(|_| not_running())?;
        let timeouts = stream
            .set_read_timeout(Some(AT_ONCE))
            .and_then(|()| stream.set_write_timeout(Some(AT_ONCE)));
        timeouts.map_err(|e| broken(e.into()))?;
        let hello = Hello {
            protocol: PROTOCOL,
            role: Role::Agent,
        };
        write(&mut stream, &hello).map_err(broken)?;
        match read::<HelloReply>(&mut stream, MAX_AGENT).map_err(broken)? {
            Some(reply) if reply.protocol == PROTOCOL => Ok(Self { stream, next: 0 }),
            Some(_) => Err(Failure::Said(OTHER_VERSION.to_owned())),
            None => Err(Failure::Said(NO_ANSWER.to_owned())),
        }
    }

    fn ask(&mut self, body: Request, within: Duration) -> Result<Reply, Failure> {
        self.next += 1;
        // A timeout of zero is refused by the system.
        self.stream
            .set_read_timeout(Some(within.max(Duration::from_millis(1))))
            .map_err(|e| broken(e.into()))?;
        let id = self.next;
        write(&mut self.stream, &Envelope { id, body }).map_err(broken)?;
        loop {
            match read::<ServerMessage<Reply>>(&mut self.stream, MAX_AGENT).map_err(broken)? {
                Some(ServerMessage::Reply { id: got, result }) if got == id => {
                    // The daemon's messages are plain language without secrets.
                    return result.map_err(|e| Failure::Said(e.message));
                }
                // Nobody subscribed, but an event or a stray reply is no harm.
                Some(_) => {}
                None => return Err(Failure::Said(NO_ANSWER.to_owned())),
            }
        }
    }

    fn status(
        &mut self,
        after: Option<SignIn>,
        within: Duration,
    ) -> Result<(Vault, Option<SignIn>), Failure> {
        match self.ask(Request::Status { after }, within)? {
            Reply::Status { vault, sign_in } => Ok((vault, sign_in)),
            Reply::Done => Err(Failure::Said(NO_ANSWER.to_owned())),
        }
    }

    /// Waits from `state` until `over` says so, or until `deadline`, and
    /// returns the last state seen.
    fn wait(
        &mut self,
        mut vault: Vault,
        mut state: Option<SignIn>,
        deadline: Instant,
        over: impl Fn(Option<SignIn>) -> bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Vault, Option<SignIn>), Failure> {
        while !over(state) && !cancelled() {
            let asked = Instant::now();
            let left = deadline.saturating_duration_since(asked);
            if left.is_zero() {
                break;
            }
            match self.status(state, left) {
                Ok((v, next)) => {
                    let news = next != state;
                    (vault, state) = (v, next);
                    if !news && asked.elapsed() < PAUSE {
                        thread::sleep(PAUSE.min(left));
                    }
                }
                Err(Failure::Late) => break,
                Err(other) => return Err(other),
            }
        }
        Ok((vault, state))
    }
}

/// Control characters become spaces and the text is cut to `max` characters.
/// These are claims shown to the user, so cutting is better than refusing.
fn claim(text: &str, max: usize) -> Option<String> {
    let clean: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect();
    let clean = clean.trim();
    (!clean.is_empty()).then(|| clean.to_owned())
}

/// Asks for a sign-in and waits until it ends, needs the user, or the time is
/// over.
pub fn sign_in(
    url: &str,
    reason: Option<&str>,
    name: Option<&str>,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Outcome {
    // The daemon judges the address. These two only keep the message within
    // the frame limit, past which the daemon would just hang up.
    if url.len() > MAX_URL {
        return Outcome::failure("That address is too long.");
    }
    if url.is_empty() || url.chars().any(char::is_control) {
        return Outcome::failure("That is not an address.");
    }
    let request = Request::SignIn {
        url: url.to_owned(),
        reason: reason.and_then(|r| claim(r, MAX_REASON)),
        name: name.and_then(|n| claim(n, MAX_NAME)),
    };
    let run = || -> Result<Outcome, Failure> {
        let mut daemon = Connection::open()?;
        let Reply::Status { vault, sign_in } = daemon.ask(request, AT_ONCE)? else {
            return Err(Failure::Said(NO_ANSWER.to_owned()));
        };
        let over = |s: Option<SignIn>| s != Some(SignIn::Asking);
        let (_, state) = daemon.wait(vault, sign_in, deadline, over, cancelled)?;
        Ok(match state {
            Some(state) => Outcome::done(state_text(state), state_code(state)),
            None => Outcome::failure("Voult no longer knows about this sign-in."),
        })
    };
    run().unwrap_or_else(Outcome::from)
}

/// The vault and the latest sign-in. With `wait`, first waits for a sign-in that
/// is under way to end, or to newly need the user.
pub fn status(wait: bool, deadline: Instant, cancelled: &dyn Fn() -> bool) -> Outcome {
    let run = || -> Result<Outcome, Failure> {
        let mut daemon = Connection::open()?;
        let (mut vault, mut state) = daemon.status(None, AT_ONCE)?;
        if wait {
            // Who already knows that the user is needed waits for what follows.
            let first = state;
            let over = move |s: Option<SignIn>| match s {
                Some(SignIn::PersonNeeded) => first != s,
                Some(s) => !s.pending(),
                None => true,
            };
            (vault, state) = daemon.wait(vault, state, deadline, over, cancelled)?;
        }
        let mut text = match vault {
            Vault::None => "Voult has no vault yet.",
            Vault::Locked => "Voult is locked.",
            Vault::Unlocked => "Voult is unlocked.",
        }
        .to_owned();
        if let Some(state) = state {
            text.push_str("\nLatest sign-in: ");
            text.push_str(state_text(state));
        }
        // Without `wait` this is only a look, which always succeeds.
        let code = match state {
            Some(state) if wait => state_code(state),
            _ => 0,
        };
        Ok(Outcome::done(text, code))
    };
    run().unwrap_or_else(Outcome::from)
}

pub fn lock() -> Outcome {
    let run = || -> Result<Outcome, Failure> {
        match Connection::open()?.ask(Request::Lock, AT_ONCE)? {
            Reply::Done => Ok(Outcome::done("Voult is locked.", 0)),
            Reply::Status { .. } => Err(Failure::Said(NO_ANSWER.to_owned())),
        }
    };
    run().unwrap_or_else(Outcome::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_say_whether_to_wait() {
        assert_eq!(state_code(SignIn::SignedIn), 0);
        for s in [SignIn::Asking, SignIn::PersonNeeded] {
            assert_eq!(state_code(s), 3);
        }
        for s in [
            SignIn::NoForm,
            SignIn::NotSignedIn,
            SignIn::NoBrowser,
            SignIn::Controlled,
        ] {
            assert_eq!(state_code(s), 1);
        }
    }

    #[test]
    fn claims_are_cut_and_cleaned() {
        assert_eq!(claim("a\nb\u{1b}[2J", 60).unwrap(), "a b [2J");
        assert_eq!(
            claim(&"é".repeat(100), MAX_NAME).unwrap().chars().count(),
            60
        );
        assert_eq!(claim(" \n ", 60), None);
    }

    /// The longest request we send fits the daemon's frame limit.
    #[test]
    fn the_longest_request_fits() {
        let request = Envelope {
            id: u64::MAX,
            body: Request::SignIn {
                url: "\"".repeat(MAX_URL),
                reason: claim(&"\"".repeat(1000), MAX_REASON),
                name: claim(&"\\".repeat(1000), MAX_NAME),
            },
        };
        assert!(serde_json::to_vec(&request).unwrap().len() <= MAX_AGENT);
    }

    #[test]
    fn a_bad_address_is_not_sent() {
        let later = Instant::now() + LIMIT;
        for url in ["", "https://a.example/\n", &"a".repeat(MAX_URL + 1)] {
            assert!(sign_in(url, None, None, later, &|| false).failed, "{url}");
        }
    }
}
