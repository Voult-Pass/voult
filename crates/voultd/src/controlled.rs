//! Whether a program controls a whole browser by remote debugging (DESIGN
//! section 12). It could then act inside our own extension, which cannot defend
//! itself, so such a browser is not served.

use std::collections::HashSet;
use std::fs;

/// `pid` is the browser's main process. What cannot be read counts as
/// controlled.
pub(crate) fn is(pid: i32) -> bool {
    if cfg!(debug_assertions)
        && std::env::var_os("VOULT_ALLOW_CONTROLLED_BROWSER").is_some_and(|v| v == "1")
    {
        // The end-to-end tests drive Chrome that way.
        return false;
    }
    match fs::read(format!("/proc/{pid}/cmdline")) {
        // `--remote-debugging-port`, `-pipe`, `-address` and `-io-pipes`.
        Ok(line) if !line.is_empty() && !debugging(&line) => {}
        _ => return true,
    }
    // Debugging can also be switched on while the browser runs. It then listens
    // on a TCP port, which an ordinary Chrome never does.
    listens(pid).unwrap_or(true)
}

/// Chrome takes an option with one dash as well as with two. It also writes its
/// command line anew, with spaces where the kernel had zeros.
fn debugging(line: &[u8]) -> bool {
    line.split(|&b| b == 0 || b == b' ').any(|argument| {
        let option = argument.strip_prefix(b"-");
        let option = option.map(|o| o.strip_prefix(b"-").unwrap_or(o));
        option.is_some_and(|o| o.starts_with(b"remote-debugging-"))
    })
}

fn listens(pid: i32) -> std::io::Result<bool> {
    let mut listening = HashSet::new();
    for table in ["tcp", "tcp6"] {
        match fs::read_to_string(format!("/proc/{pid}/net/{table}")) {
            Ok(table) => listening.extend(listeners(&table)),
            // No IPv6 on this computer.
            Err(e) if table == "tcp6" && e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    for entry in fs::read_dir(format!("/proc/{pid}/fd"))? {
        let link = match fs::read_link(entry?.path()) {
            Ok(link) => link,
            // Closed since it was listed.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let link = link.to_string_lossy();
        let inode = link
            .strip_prefix("socket:[")
            .and_then(|l| l.strip_suffix(']'));
        if inode.is_some_and(|inode| listening.contains(inode)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The inodes of listening sockets in a `/proc/net/tcp` table.
fn listeners(table: &str) -> Vec<String> {
    const LISTEN: &str = "0A";
    let rows = table.lines().skip(1);
    rows.map(|row| row.split_whitespace().collect::<Vec<_>>())
        .filter(|row| row.get(3) == Some(&LISTEN))
        .filter_map(|row| row.get(9).map(|inode| (*inode).to_owned()))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::process::Command;

    use super::*;

    #[test]
    fn a_debugging_option_or_an_open_port_gives_it_away() {
        let run = |argument: &str| {
            // `sleep` refuses the option; a shell takes it as `$0`.
            let mut child = Command::new("sh")
                .args(["-c", "sleep 5; :", argument])
                .spawn()
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(100));
            let found = is(child.id() as i32);
            child.kill().unwrap();
            child.wait().unwrap();
            found
        };
        assert!(!run("--password-store=basic"));
        assert!(run("--remote-debugging-port=0"));
        assert!(run("--remote-debugging-pipe"));
        assert!(run("-remote-debugging-pipe"));
        assert!(debugging(
            b"/opt/chrome/chrome --a=b -remote-debugging-pipe about:blank"
        ));
        // Nobody there.
        assert!(is(i32::MAX));

        let me = std::process::id() as i32;
        let port = TcpListener::bind("127.0.0.1:0").unwrap();
        assert!(listens(me).unwrap());
        drop(port);
    }
}
