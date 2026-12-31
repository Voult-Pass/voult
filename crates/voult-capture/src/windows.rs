//! `SetWindowDisplayAffinity`. The compositor (DWM) applies it to every way of
//! capturing the screen.

use std::io;

use raw_window_handle::RawWindowHandle;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WDA_NONE,
};

use crate::{Error, Support};

pub fn support() -> Support {
    Support::Full
}

pub fn set_window(handle: RawWindowHandle, hidden: bool) -> Result<(), Error> {
    let RawWindowHandle::Win32(handle) = handle else {
        return Err("not a Win32 window".into());
    };
    let window = handle.hwnd.get() as HWND;
    // SAFETY: takes no pointers to our memory; a stale handle is an error.
    let set = |affinity| unsafe { SetWindowDisplayAffinity(window, affinity) } != 0;
    let done = match hidden {
        // Left out altogether since Windows 10 2004. Before that there is only
        // WDA_MONITOR, which shows a black window.
        true => set(WDA_EXCLUDEFROMCAPTURE) || set(WDA_MONITOR),
        false => set(WDA_NONE),
    };
    match done {
        true => Ok(()),
        false => Err(io::Error::last_os_error().into()),
    }
}
