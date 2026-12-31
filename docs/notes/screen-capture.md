# Hiding windows from screen captures

Checked December 2026. Code: `crates/voult-capture` (one file per platform), `apps/desktop/src/capture.rs`.

| System | How | What it gives |
|---|---|---|
| Windows 10 2004 and later | `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` | The window is missing from every capture. Older: `WDA_MONITOR`, a black window. Only the process that owns the window may set it |
| macOS | `NSWindow.sharingType = .none` | Older capture APIs leave it out. Since 15.4 ScreenCaptureKit is reported to capture it anyway, and Apple says there is no public API against that ([thread](https://developer.apple.com/forums/thread/792152)) |
| KDE Plasma 6.6 and later, on Wayland | `excludeFromCapture` of a window in KWin, set by a script we hand to KWin over D-Bus | See "KWin" |
| GNOME | Nothing | Mutter has an open merge request (!5466) for a flag, without a way for an app to set it |
| Hyprland, niri | Only rules in the user's own configuration | See "Rules a user can add" |
| Other Wayland desktops | Nothing | There is no Wayland protocol for it |
| X11 | Nothing | Every program can read the screen |

The app itself runs only on Linux so far. The Windows and macOS code compiles for those systems and has not been run on them.

It is a help against accidents and ordinary recorders, not a barrier: malware running as the user, a camera or a capture card see the screen all the same. Secrets still hide after 30 s and nothing is revealed unasked.

The popup of the browser extension is a window of Chrome. An extension cannot hide it.

## KWin

- The script goes by app id, stays loaded until logout and listens to `windowAdded`. So it covers the unlock window and prompts, which are processes of their own, from the moment they appear.
- `org.kde.kwin.Scripting.loadScript(file, name)`, then `start()`. The object `/Scripting/Script<n>` of a single script is not used: `<n>` is the number of loaded scripts, so it is given out twice after one was unloaded.
- KWin reads the file after `start()` has returned. It stays in `$XDG_RUNTIME_DIR/voult`.
- `unloadScript` does not undo what a script did. Showing the windows again takes a second script.
- Plasma 6.6 respects the flag only in recordings and shared screens (`filteredsceneview.cpp`), and screenshots since 6.7 (`screenshot.cpp`). Run on 6.6.7: the flag is set and cleared, and a screenshot still shows the window. The recording side and 6.7 are from source.
- KWin without the flag (before 6.6) would take the script without an error, so the version is read from `supportInformation`.

## Rules a user can add

niri, in `config.kdl`:

```
window-rule {
    match app-id=r#"^dev\.voult\.app$"#
    block-out-from "screen-capture"
}
```

Hyprland has the window rule `no_screen_share`; match the class `dev.voult.app`. Its syntax depends on the version.
