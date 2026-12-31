//! Process hardening, done before anything else runs (plan 9.1).

use std::io;
use std::sync::OnceLock;

use rustix::fs::Mode;
use rustix::process::{
    DumpableBehavior, Resource, Rlimit, getegid, getgid, set_dumpable_behavior, setrlimit, umask,
};

pub fn process() -> io::Result<()> {
    // Sockets and files are never readable by anyone else, even for the moment
    // between creating them and setting their mode.
    umask(Mode::from_raw_mode(0o077));
    // No core dumps, and no ptrace or /proc/pid/mem from the same user.
    set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    )?;
    Ok(())
}

static INSTALLED: OnceLock<bool> = OnceLock::new();

/// Whether this is the packaged daemon, which starts with a group of its own.
pub fn installed() -> bool {
    INSTALLED.get().copied().unwrap_or(false)
}

/// Checks that the daemon has the group its door asks for.
///
/// It has none when somebody starts it so that the set-group-id bit does not
/// count (`no_new_privs`). The app would turn it away, so it does not start.
pub fn has_group(wanted: Option<u32>) -> bool {
    let own = getegid();
    let _ = INSTALLED.set(own != getgid());
    wanted.is_none_or(|wanted| own.as_raw() == wanted)
}

/// Gives the group up once the sockets are there: the kernel keeps for clients
/// which group made them. Without it the daemon can look at the browser behind
/// a request again, which the kernel refuses between unequal groups. Call before
/// there is another thread.
pub fn drop_group() -> io::Result<()> {
    let group = getgid();
    if getegid() != group {
        rustix::thread::set_thread_res_gid(group, group, group)?;
        // The kernel sets this anew whenever the group changes.
        set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    }
    Ok(())
}
