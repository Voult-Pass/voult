//! What happens when Voult is started: opening it without its window, and the
//! choices of the user that are needed that early.
//!
//! The choices belong to this account, not to the vault, and are needed before
//! there is a daemon or a password. Each is an empty file in
//! `$XDG_CONFIG_HOME/voult` that is there while the choice is off. systemd
//! reads the second one itself (`ConditionPathExists` in `voultd.service`).

use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use logger::Metadata;
use voult_proto::app::{Reply, Request, VaultState};
use voult_proto::{Envelope, MAX_APP, ServerMessage};
use zbus::OwnedVariant;

use crate::{LOG, daemon, instance};

/// How long the desktop gets to say whether it shows tray icons.
const TRAY_ANSWER: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    /// Opening Voult from the app menu opens its window.
    Window,
    /// Voult starts at login, and so after a restart.
    Login,
    /// The windows are kept out of screenshots and shared screens.
    Hidden,
}

impl Choice {
    fn off_file(self) -> Option<PathBuf> {
        let absolute = |name| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let config =
            absolute("XDG_CONFIG_HOME").or_else(|| Some(absolute("HOME")?.join(".config")))?;
        Some(config.join("voult").join(match self {
            Self::Window => "no-window",
            // Also named in packaging/linux/voultd.service.
            Self::Login => "no-autostart",
            Self::Hidden => "allow-capture",
        }))
    }

    pub fn is_on(self) -> bool {
        !self.off_file().is_some_and(|file| file.exists())
    }

    pub fn set(self, on: bool) -> io::Result<()> {
        let file = self.off_file().ok_or(ErrorKind::NotFound)?;
        if on {
            return match fs::remove_file(file) {
                Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(file, "")
    }
}

/// Opened from the app menu. True if that is all: the user wants no window, and
/// Voult is in the tray. Wherever that would leave them with nothing to click,
/// the window opens after all.
pub fn stay_in_tray() -> bool {
    if Choice::Window.is_on() {
        return false;
    }
    // A window that is open already is what they are looking for.
    if instance::forward() {
        return true;
    }
    // Without a vault there is something to set up first.
    if !has_vault() {
        return false;
    }
    if !tray_is_shown() {
        LOG.log(
            "no tray on this desktop, opening the window",
            Metadata::new(),
        );
        return false;
    }
    start_tray()
}

/// Starts the daemon if need be and asks it. It starts the tray by itself.
fn has_vault() -> bool {
    let Some(mut stream) = daemon::reach() else {
        return false;
    };
    let ask = Envelope {
        id: 1,
        body: Request::Status,
    };
    let answer = stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(Into::into)
        .and_then(|()| voult_proto::write(&mut stream, &ask))
        .and_then(|()| voult_proto::read::<ServerMessage<Reply>>(&mut stream, MAX_APP));
    matches!(
        answer,
        Ok(Some(ServerMessage::Reply { result: Ok(Reply::Status(status)), .. }))
            if matches!(status.state, VaultState::Locked | VaultState::Unlocked)
    )
}

/// Whether the desktop has a place for tray icons. GNOME needs an extension.
fn tray_is_shown() -> bool {
    async fn ask() -> zbus::Result<bool> {
        const WATCHER: &str = "org.kde.StatusNotifierWatcher";
        let bus = zbus::Connection::session().await?;
        let reply = bus
            .call_method(
                Some(WATCHER),
                "/StatusNotifierWatcher",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(WATCHER, "IsStatusNotifierHostRegistered"),
            )
            .await?;
        let value: OwnedVariant = reply.body().deserialize()?;
        bool::try_from(value)
    }
    // On a thread of its own, so that a stuck bus cannot hold up the window.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(zbus::block_on(ask()).unwrap_or(false)));
    rx.recv_timeout(TRAY_ANSWER).unwrap_or(false)
}

/// For a daemon that has lost its tray. A second one leaves at once.
fn start_tray() -> bool {
    let path = std::env::var_os("VOULT_TRAY")
        .map(Into::into)
        .or_else(|| Some(std::env::current_exe().ok()?.with_file_name("voult-tray")));
    let started = path.ok_or(ErrorKind::NotFound.into()).and_then(|path| {
        Command::new(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .process_group(0)
            .spawn()
    });
    if let Err(error) = &started {
        LOG.warn(
            format_args!("cannot start the tray: {error}"),
            Metadata::new(),
        );
    }
    started.is_ok()
}
