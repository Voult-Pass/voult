//! Keeps the app's windows out of screenshots, recordings and shared screens,
//! as far as each platform allows. Background: `docs/notes/screen-capture.md`.
//!
//! Platforms differ in who hides a window. Windows and macOS hide one window at
//! a time, from the process that owns it: [`set_window`]. On Linux only the
//! compositor can do it, for every window of an app id: [`set_app`]. A caller
//! uses both; the one that does not apply does nothing.
//!
//! This is a courtesy of the system against accidents and ordinary recorders.
//! It does not stop malware, a camera, or a program that reads the screen below
//! the compositor.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(windows)]
use windows as platform;

use raw_window_handle::HasWindowHandle;

/// What this system can do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Support {
    /// Hidden windows are left out of captures.
    Full,
    /// Left out of recordings and shared screens, but not of screenshots.
    NotScreenshots,
    /// Only some ways of capturing respect it.
    Partial,
    /// Apps have no way to hide a window here.
    None,
}

pub type Error = Box<dyn std::error::Error + Send + Sync>;

/// What this system can do. The first call on KDE asks KWin and may take a
/// moment; the answer is kept.
pub fn support() -> Support {
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    return platform::support();
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    Support::None
}

/// Hides one window or shows it again. Call it on the thread of the UI, before
/// the window is first drawn. Does nothing on Linux.
pub fn set_window(window: &impl HasWindowHandle, hidden: bool) -> Result<(), Error> {
    #[cfg(any(target_os = "macos", windows))]
    return platform::set_window(window.window_handle()?.as_raw(), hidden);
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (window, hidden);
        Ok(())
    }
}

/// Hides every window of an app, those of its other processes and later ones
/// too, or shows them again. Call it before opening a window. Does nothing
/// except on KDE, where it blocks for a moment.
pub fn set_app(app_id: &str, hidden: bool) -> Result<(), Error> {
    #[cfg(target_os = "linux")]
    return platform::set_app(app_id, hidden);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (app_id, hidden);
        Ok(())
    }
}
