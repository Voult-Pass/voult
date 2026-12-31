//! `voult`: what a coding agent may ask of Voult, as a command and as an MCP
//! server. It can ask for a sign-in, look how far it is and lock. It never gets
//! a password, a user name or a list of logins (plan `agent-access`).
//!
//! Nothing is logged: addresses and reasons pass through here. Output is
//! written with `writeln!`, not `println!`, which panics when the reader is gone.

#![forbid(unsafe_code)]

mod daemon;
mod mcp;

use std::ffi::OsString;
use std::io::Write;
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "\
Usage:
  voult login <address> [--reason TEXT]   ask the user to let Voult sign in there
  voult status [--wait]                   is Voult locked, how far is the sign-in
  voult lock                              lock Voult
  voult mcp                               serve the same as an MCP server on stdio
  voult --help | --version

<address> is that of the page with the sign-in form. The user has to allow each
sign-in in a Voult window. No password is ever shown to you.
Exit codes: 0 signed in or done, 1 not, 2 wrong usage, 3 still waiting for the user.
";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Login { url: String, reason: Option<String> },
    Status { wait: bool },
    Lock,
    Mcp,
    Help,
    Version,
}

/// `None` for anything not understood, which then does nothing at all.
fn parse(args: impl IntoIterator<Item = OsString>) -> Option<Command> {
    let args: Vec<String> = args
        .into_iter()
        .map(|a| a.into_string().ok())
        .collect::<Option<_>>()?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    Some(match args.as_slice() {
        ["--help" | "-h"] => Command::Help,
        ["--version"] => Command::Version,
        ["status"] => Command::Status { wait: false },
        ["status", "--wait"] => Command::Status { wait: true },
        ["lock"] => Command::Lock,
        ["mcp"] => Command::Mcp,
        ["login", rest @ ..] => {
            let (mut url, mut reason) = (None, None);
            let mut rest = rest.iter();
            while let Some(&arg) = rest.next() {
                if arg == "--reason" && reason.is_none() {
                    reason = Some((*rest.next()?).to_owned());
                } else if !arg.starts_with('-') && url.is_none() {
                    url = Some(arg.to_owned());
                } else {
                    return None;
                }
            }
            Command::Login { url: url?, reason }
        }
        _ => return None,
    })
}

fn main() -> ExitCode {
    let Some(command) = parse(std::env::args_os().skip(1)) else {
        let _ = std::io::stderr().write_all(USAGE.as_bytes());
        return ExitCode::from(2);
    };
    let deadline = Instant::now() + daemon::limit();
    let never = || false;
    let outcome = match command {
        Command::Help => return print(USAGE.trim_end(), 0),
        Command::Version => return print(concat!("voult ", env!("CARGO_PKG_VERSION")), 0),
        Command::Mcp => {
            mcp::serve();
            return ExitCode::SUCCESS;
        }
        // Only MCP clients have a name to send.
        Command::Login { url, reason } => {
            daemon::sign_in(&url, reason.as_deref(), None, deadline, &never)
        }
        Command::Status { wait } => daemon::status(wait, deadline, &never),
        Command::Lock => daemon::lock(),
    };
    if outcome.failed {
        let _ = writeln!(std::io::stderr(), "{}", outcome.text);
        return ExitCode::from(outcome.code);
    }
    print(&outcome.text, outcome.code)
}

/// The exit code stands even if nobody reads the text.
fn print(text: &str, code: u8) -> ExitCode {
    let _ = writeln!(std::io::stdout(), "{text}");
    ExitCode::from(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Option<Command> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn commands() {
        assert_eq!(
            parsed(&["login", "--reason", "-x", "https://a.example"]),
            Some(Command::Login {
                url: "https://a.example".into(),
                reason: Some("-x".into())
            })
        );
        assert_eq!(
            parsed(&["status", "--wait"]),
            Some(Command::Status { wait: true })
        );
        for wrong in [
            &[][..],
            &["login"],
            &["login", "a", "b"],
            &["login", "a", "--reason"],
            &["login", "a", "--yes"],
            &["login", "--help"],
            &["lock", "--force"],
            &["status", "--wait", "--wait"],
            &["mcp", "--port=1"],
            &["unlock"],
        ] {
            assert_eq!(parsed(wrong), None, "{wrong:?}");
        }
    }
}
