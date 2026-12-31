//! The way to the session bus for the installed app.
//!
//! The package installs the app set-group-id, so that the daemon can tell it
//! from other programs and none of them can look into it. The desktop portal
//! cannot look into it either, and refuses whatever such a program asks: the
//! file chooser, and also the text size and the cursor. So the app reaches the
//! bus through a second process of its own, `voult-app --bus`, that has given
//! the group up. It holds nothing and only passes on what it gets; the bus and
//! the portal see that process. It serves the app that started it and nobody else.

use std::ffi::OsString;
use std::io::{self, IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::os::linux::net::SocketAddrExt as _;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::process::{Command, ExitCode, Stdio};
use std::sync::OnceLock;

use logger::Metadata;
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, recvmsg, sendmsg, sockopt,
};
use rustix::process::{DumpableBehavior, Signal, getgid, getppid, getuid};

use voult_proto::client;

use crate::LOG;

pub const ARGUMENT: &str = "--bus";
const ADDRESS: &str = "DBUS_SESSION_BUS_ADDRESS";
/// More than any program sends with one message; the bus itself takes 16.
const MAX_FDS: usize = 32;

/// The bus as this process was given it, while it goes through the relay.
static GIVEN: OnceLock<Option<OsString>> = OnceLock::new();

/// For every program started here: it gets the real bus. The relay ends with this
/// process, and a web browser would then be left without one. (The group it does
/// not get anyway: `client::put_group_away`.)
pub fn child(command: &mut Command) -> &mut Command {
    match GIVEN.get() {
        Some(Some(address)) => command.env(ADDRESS, address),
        Some(None) => command.env_remove(ADDRESS),
        None => command,
    }
}

/// Starts the relay and points this process at it. Does nothing in a build that
/// runs without the group. Call before any thread is started.
pub fn detour() {
    if !client::installed() {
        return;
    }
    if let Err(error) = start() {
        // Everything else still works; the file chooser says so when asked.
        LOG.warn(
            format_args!("no way to the desktop's file chooser: {error}"),
            Metadata::new(),
        );
    }
}

fn start() -> io::Result<()> {
    let name = format!("voult-bus-{}", std::process::id());
    let listener = UnixListener::bind_addr(&SocketAddr::from_abstract_name(&name)?)?;
    Command::new(std::env::current_exe()?)
        .args([ARGUMENT, &std::process::id().to_string()])
        // The listening socket. It is there before the first connection.
        .stdin(OwnedFd::from(listener))
        .stdout(Stdio::null())
        .spawn()?;
    let _ = GIVEN.set(std::env::var_os(ADDRESS));
    // SAFETY: called at the start of `main`, before there is another thread.
    unsafe { std::env::set_var(ADDRESS, format!("unix:abstract={name}")) };
    Ok(())
}

/// The relay itself: `voult-app --bus PID`, only ever started by [`start`].
pub fn relay() -> ExitCode {
    match serve() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            LOG.warn(format_args!("bus relay: {error}"), Metadata::new());
            ExitCode::FAILURE
        }
    }
}

fn serve() -> io::Result<()> {
    // Real, effective and saved: it cannot be taken back.
    let group = getgid();
    rustix::thread::set_thread_res_gid(group, group, group)?;
    // Changing groups closed `/proc` to others; the portal has to look there.
    rustix::process::set_dumpable_behavior(DumpableBehavior::Dumpable)?;

    // Gone with the app, however that ends. After the groups: changing them
    // takes this back.
    rustix::process::set_parent_process_death_signal(Some(Signal::KILL))?;
    let app_pid = getppid();
    let expected = std::env::args().nth(2).and_then(|pid| pid.parse().ok());
    if app_pid.map(|pid| pid.as_raw_nonzero().get()) != expected {
        // It ended before the line above.
        return Ok(());
    }

    let listener = UnixListener::from(io::stdin().as_fd().try_clone_to_owned()?);
    let bus = std::env::var(ADDRESS).ok();
    let bus = bus
        .as_deref()
        .and_then(parse)
        .ok_or(io::ErrorKind::NotFound)?;
    loop {
        let (app, _) = listener.accept()?;
        // An abstract name is open to every account on this computer, and to
        // sandboxes that are kept from the bus itself.
        let ours = |peer: rustix::net::UCred| peer.uid == getuid() && Some(peer.pid) == app_pid;
        if !sockopt::socket_peercred(&app).is_ok_and(ours) {
            continue;
        }
        let Ok(there) = UnixStream::connect_addr(&bus) else {
            continue;
        };
        for (from, to) in [(app.try_clone()?, there.try_clone()?), (there, app)] {
            std::thread::spawn(move || {
                let _ = pass_on(&from, &to);
                let _ = from.shutdown(std::net::Shutdown::Both);
                let _ = to.shutdown(std::net::Shutdown::Both);
            });
        }
    }
}

/// The first address of the list that is a Unix socket.
fn parse(list: &str) -> Option<SocketAddr> {
    list.split(';').find_map(|address| {
        address.strip_prefix("unix:")?.split(',').find_map(|part| {
            let (key, value) = part.split_once('=')?;
            let value = unescape(value)?;
            match key {
                "path" => SocketAddr::from_pathname(value).ok(),
                "abstract" => SocketAddr::from_abstract_name(value).ok(),
                _ => None,
            }
        })
    })
}

/// `%2f` and the like, as the D-Bus specification has it.
fn unescape(value: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = value.bytes();
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'%' => {
                let digits = [bytes.next()?, bytes.next()?];
                u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?
            }
            byte => byte,
        });
    }
    String::from_utf8(out).ok()
}

/// Bytes and file descriptors, in their order, until one side ends.
fn pass_on(from: &UnixStream, to: &UnixStream) -> io::Result<()> {
    let mut bytes = vec![0; 64 * 1024];
    loop {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MAX_FDS))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let got = recvmsg(
            from,
            &mut [IoSliceMut::new(&mut bytes)],
            &mut control,
            RecvFlags::CMSG_CLOEXEC,
        )?;
        if got.bytes == 0 {
            return Ok(());
        }
        let mut fds: Vec<OwnedFd> = Vec::new();
        for message in control.drain() {
            if let RecvAncillaryMessage::ScmRights(more) = message {
                fds.extend(more);
            }
        }
        let mut sent = 0;
        while sent < got.bytes {
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MAX_FDS))];
            let mut control = SendAncillaryBuffer::new(&mut space);
            let borrowed: Vec<_> = fds.iter().map(AsFd::as_fd).collect();
            // With the first byte they came with, and once.
            if sent == 0 && !borrowed.is_empty() {
                control.push(SendAncillaryMessage::ScmRights(&borrowed));
            }
            sent += sendmsg(
                to,
                &[IoSlice::new(&bytes[sent..got.bytes])],
                &mut control,
                SendFlags::NOSIGNAL,
            )?;
        }
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: see `daemon.rs`.
    use std::fs::File;
    use std::io::{Read as _, Seek as _, Write as _};
    use std::os::unix::net::{SocketAddr, UnixStream};

    use super::{parse, pass_on};

    #[test]
    fn the_address_is_read_as_the_bus_writes_it() {
        let path = |list: &str| parse(list).and_then(|a| Some(a.as_pathname()?.to_owned()));
        assert_eq!(
            path("unix:path=/run/user/1000/bus"),
            Some("/run/user/1000/bus".into())
        );
        assert_eq!(
            path("tcp:host=x;unix:path=/tmp/a%20b,guid=00ff"),
            Some("/tmp/a b".into())
        );
        let named = parse("unix:abstract=/tmp/dbus-x,guid=1").unwrap();
        assert!(named.is_unnamed() || named.as_pathname().is_none());
        for none in ["", "unix:", "unix:path=%zz", "unixexec:path=/bin/x"] {
            assert!(parse(none).is_none(), "{none}");
        }
        let _: Option<SocketAddr> = parse("unix:tmpdir=/tmp");
    }

    #[test]
    fn bytes_and_descriptors_arrive() {
        let (mut left, from) = UnixStream::pair().unwrap();
        let (to, right) = UnixStream::pair().unwrap();
        let relay = std::thread::spawn(move || pass_on(&from, &to));
        // More than one buffer.
        let sent: Vec<u8> = (0..200_000u32).map(|n| n as u8).collect();
        let expected = sent.clone();
        let writer = std::thread::spawn(move || {
            left.write_all(&sent).unwrap();
            left
        });
        let mut got = vec![0; expected.len()];
        (&right).read_exact(&mut got).unwrap();
        assert!(got == expected);
        let left = writer.join().unwrap();

        let mut file = tempfile();
        file.write_all(b"through").unwrap();
        file.rewind().unwrap();
        send_with(&left, &file);
        assert_eq!(receive_with(&right), "through");
        drop(left);
        relay.join().unwrap().unwrap();
    }

    fn tempfile() -> File {
        let path = std::env::temp_dir().join(format!("voult-bus-{}", std::process::id()));
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file
    }

    fn send_with(to: &UnixStream, file: &File) {
        use super::*;
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = SendAncillaryBuffer::new(&mut space);
        let fds = [file.as_fd()];
        assert!(control.push(SendAncillaryMessage::ScmRights(&fds)));
        sendmsg(to, &[IoSlice::new(b"x")], &mut control, SendFlags::empty()).unwrap();
    }

    fn receive_with(from: &UnixStream) -> String {
        use super::*;
        let mut byte = [0; 1];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let mut into = [IoSliceMut::new(&mut byte)];
        recvmsg(from, &mut into, &mut control, RecvFlags::empty()).unwrap();
        let mut text = String::new();
        for message in control.drain() {
            if let RecvAncillaryMessage::ScmRights(fds) = message {
                for fd in fds {
                    File::from(fd).read_to_string(&mut text).unwrap();
                }
            }
        }
        text
    }
}
