//! Linux. Wayland has no protocol with which an app can hide its windows, and
//! on X11 every program can read the screen. KWin (Plasma 6.6 and later) has a
//! flag for each window, `excludeFromCapture`, which its scripts may set, and
//! takes scripts over D-Bus.

use std::fs;
use std::path::PathBuf;
use std::sync::{OnceLock, mpsc};
use std::time::Duration;

use zbus::Connection;

use crate::{Error, Support};

/// How long KWin gets. A window waits for this, so a stuck bus must not count.
const ANSWER: Duration = Duration::from_secs(1);
const KWIN: &str = "org.kde.KWin";

/// The flag came with 6.6, for recordings and shared screens. Screenshots
/// respect it since 6.7.
fn support_of(kwin: (u32, u32)) -> Support {
    match kwin {
        v if v >= (6, 7) => Support::Full,
        (6, 6) => Support::NotScreenshots,
        _ => Support::None,
    }
}

pub fn support() -> Support {
    static SUPPORT: OnceLock<Support> = OnceLock::new();
    *SUPPORT.get_or_init(|| {
        let on = |name, wanted: &str| {
            std::env::var(name).is_ok_and(|v| v.split(':').any(|v| v.eq_ignore_ascii_case(wanted)))
        };
        // Ask nobody on other desktops. KWin for X11 cannot keep a program from
        // reading the screen.
        if !on("XDG_CURRENT_DESKTOP", "KDE") || std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return Support::None;
        }
        match in_time(kwin_version()) {
            Ok(Some(version)) => support_of(version),
            _ => Support::None,
        }
    })
}

pub fn set_app(app_id: &str, hidden: bool) -> Result<(), Error> {
    if support() == Support::None {
        return Ok(());
    }
    in_time(run_script(app_id.to_string(), hidden))
}

/// Runs a D-Bus conversation on a thread of its own, so that a bus or KWin that
/// never answers cannot hold up the app.
fn in_time<T: Send + 'static>(
    work: impl Future<Output = Result<T, Error>> + Send + 'static,
) -> Result<T, Error> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(zbus::block_on(work)));
    rx.recv_timeout(ANSWER)?
}

async fn kwin_version() -> Result<Option<(u32, u32)>, Error> {
    let bus = Connection::session().await?;
    let reply = bus
        .call_method(Some(KWIN), "/KWin", Some(KWIN), "supportInformation", &())
        .await?;
    let text: String = reply.body().deserialize()?;
    Ok(parse_version(&text))
}

/// From the line "KWin version: 6.6.1".
fn parse_version(text: &str) -> Option<(u32, u32)> {
    let version = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("KWin version:"))?;
    let mut numbers = version.trim().split('.').map(|n| n.parse().ok());
    Some((numbers.next()??, numbers.next()??))
}

/// What KWin runs. The hiding script stays loaded until the user logs out, and
/// so catches each new window of the app, from any of its processes, before
/// anything of it is recorded. It goes by the app id and not the process id,
/// which another program may get later.
fn script(app_id: &str, hidden: bool) -> String {
    // Our own constant, but nothing may ever leave the string literal.
    let app_id: String = app_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let mut script = format!(
        r#"function set(window) {{
    // The class is the app id on Wayland and WM_CLASS under XWayland.
    if (window.desktopFileName == "{app_id}" || window.resourceClass == "{app_id}") {{
        window.excludeFromCapture = {hidden};
    }}
}}
workspace.windowList().forEach(set);
"#
    );
    if hidden {
        script.push_str("workspace.windowAdded.connect(set);\n");
    }
    script
}

async fn run_script(app_id: String, hidden: bool) -> Result<(), Error> {
    let name = |hidden| match hidden {
        true => format!("{app_id}.hide-from-capture"),
        false => format!("{app_id}.show-in-capture"),
    };
    let (wanted, other) = (name(hidden), name(!hidden));
    let bus = Connection::session().await?;
    let scripting = async |method: &'static str, body: &(&str,)| {
        bus.call_method(
            Some(KWIN),
            "/Scripting",
            Some("org.kde.kwin.Scripting"),
            method,
            body,
        )
        .await
    };
    let loaded: bool = scripting("isScriptLoaded", &(&wanted,))
        .await?
        .body()
        .deserialize()?;
    // An earlier window has done it.
    if loaded {
        return Ok(());
    }
    // First, so that it does not hide the next window again.
    scripting("unloadScript", &(&other,)).await?;
    // KWin reads the file some time after `start`, so it stays there. The
    // directory is the user's own and is emptied at logout.
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .ok_or("no XDG_RUNTIME_DIR")?
        .join("voult");
    fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{wanted}.js"));
    fs::write(&file, script(&app_id, hidden))?;
    let file = file.to_str().ok_or("XDG_RUNTIME_DIR is not UTF-8")?;
    // -1 says that another of our processes was faster, which is as good.
    bus.call_method(
        Some(KWIN),
        "/Scripting",
        Some("org.kde.kwin.Scripting"),
        "loadScript",
        &(file, wanted.as_str()),
    )
    .await?;
    // Runs the scripts that do not run yet. The object of a single script is
    // not used: KWin reuses its number after another script was unloaded.
    bus.call_method(
        Some(KWIN),
        "/Scripting",
        Some("org.kde.kwin.Scripting"),
        "start",
        &(),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_version_of_kwin() {
        let text = "KWin Support Information:\n\nVersion\n=======\nKWin version: 6.6.1\nQt Version: 6.10.2\n";
        assert_eq!(parse_version(text), Some((6, 6)));
        assert_eq!(parse_version("KWin version: 6.10.0"), Some((6, 10)));
        assert_eq!(parse_version("KWin version: new"), None);
        assert_eq!(parse_version("Qt Version: 6.10.2"), None);
    }

    #[test]
    fn promises_only_what_the_version_does() {
        assert_eq!(support_of((5, 27)), Support::None);
        assert_eq!(support_of((6, 5)), Support::None);
        assert_eq!(support_of((6, 6)), Support::NotScreenshots);
        assert_eq!(support_of((6, 7)), Support::Full);
        assert_eq!(support_of((6, 10)), Support::Full);
    }

    #[test]
    fn only_hiding_goes_on_for_later_windows() {
        let hide = script("dev.voult.app", true);
        assert!(hide.contains("excludeFromCapture = true") && hide.contains("windowAdded"));
        let show = script("dev.voult.app", false);
        assert!(show.contains("excludeFromCapture = false") && !show.contains("windowAdded"));
    }

    #[test]
    fn an_app_id_stays_inside_its_string() {
        assert!(script("a\"); evil(\"", true).contains("== \"aevil\""));
    }
}
