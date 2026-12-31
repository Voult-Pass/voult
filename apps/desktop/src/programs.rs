//! The programs the app starts. Installed, the app is set-group-id (group
//! `voult`): that is how the daemon knows it from a script that says it is the
//! app. Whatever it starts goes through [`bus::child`], which gives it the real
//! session bus, and no caller may name the program that is started (plan
//! `agent-access` 6.1).

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use gpui::App;
use logger::Metadata;
use voult_proto::client;

use crate::{LOG, bus};

/// The program `name` beside this one. A build from `target/` also takes
/// another from the variable, which tests use; the installed app does not.
pub fn path(variable: &str, name: &str) -> Option<PathBuf> {
    let given = std::env::var_os(variable);
    chosen(given, client::installed())
        .or_else(|| Some(std::env::current_exe().ok()?.with_file_name(name).into()))
        .map(PathBuf::from)
}

/// What the variable says, unless this process has a group to give away.
fn chosen(given: Option<OsString>, installed: bool) -> Option<OsString> {
    given.filter(|_| !installed)
}

/// Opens an address with the desktop's own program for it. In place of
/// `cx.open_url`, which starts `xdg-open` itself, with a bus that
/// ends with us.
pub fn open_url(cx: &mut App, url: &str) {
    // Also keeps an address from being read as an option.
    if !has_scheme(url) {
        LOG.warn("not opened: an address without a scheme", Metadata::new());
        return;
    }
    let url = url.to_owned();
    // It may run as long as the browser it starts.
    cx.background_executor()
        .spawn(async move {
            std::thread::spawn(move || run(&url));
        })
        .detach();
}

fn has_scheme(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    })
}

/// `xdg-open`, or `gio` where that is not installed. Never logs the address.
fn run(url: &str) {
    for (program, first) in [("xdg-open", None), ("gio", Some("open"))] {
        let mut command = Command::new(program);
        command
            .args(first)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            // Some launchers print the address they were given.
            .stderr(Stdio::null());
        match bus::child(&mut command).status() {
            Ok(status) if status.success() => return,
            Ok(status) => LOG.warn(
                format_args!("{program} could not open a link: {status}"),
                Metadata::new(),
            ),
            Err(error) => LOG.warn(
                format_args!("cannot start {program}: {error}"),
                Metadata::new(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: see `daemon.rs`.
    use std::ffi::OsString;

    use super::{chosen, has_scheme};

    #[test]
    fn an_installed_app_takes_no_program_from_its_caller() {
        let given = || Some(OsString::from("/tmp/x"));
        assert_eq!(chosen(given(), false), given());
        assert_eq!(chosen(given(), true), None);
    }

    #[test]
    fn only_addresses_are_opened() {
        for yes in ["https://a.example", "http://localhost:3000/x", "mailto:a@b"] {
            assert!(has_scheme(yes), "{yes}");
        }
        for no in ["", "a.example", "--help", "/etc/passwd", "-x:y", ":x"] {
            assert!(!has_scheme(no), "{no}");
        }
    }
}
