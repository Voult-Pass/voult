# voult-app design

Plan sections 11 and 5.2 to 7.5 say what the app does; this file says how it is built and how it looks. The app holds no vault: it shows what `voultd` answers and forgets it on lock. Toolkit facts and pitfalls: `docs/notes/gpui.md`.

## 1. Processes and windows

`voult-app` (main window), `voult-app --unlock`, `voult-app --prompt`. Unlock and prompt are always new processes with one new window (plan 11.2). Each prints `focused` on stdout once its window has focus. Exit codes: 0 done, 1 dismissed.

One main window at a time: the first process listens on `$XDG_RUNTIME_DIR/voult/app.sock` (0600). A second `voult-app` sends its `XDG_ACTIVATION_TOKEN` there and exits; the first one brings its window forward with that token, or opens one if it has none. The socket carries nothing else. If the daemon is not running, the app starts it (`voultd` next to the app binary; a build from `target/` also takes `VOULT_DAEMON`), detached, and waits up to 5 s.

`voult-app --launch` is what the app menu runs. If the user turned off "Open the window when I open Voult", it starts the daemon and tray and exits (`startup.rs`). It opens the window anyway if there is no vault, no daemon or no tray on this desktop. The tray, notifications and a plain `voult-app` always open it. This choice and "Start Voult when I log in" are marker files in `$XDG_CONFIG_HOME/voult` (`no-window`, `no-autostart`), because they are needed before a daemon or password; the systemd unit checks the second.

**Questions** (`prompts.rs`). A computer that wants to join, a browser that wants to use Voult, and a sign-in an agent asks for (plan `agent-access.md`, 5.3), in that order. Each is shown in a `--prompt` window, or as a dialog over the unlocked main window. While locked, the prompt window shows the unlock form first, with a line that says an agent asks and for which site. A sign-in question names the whole host, the program as the kernel names it, and what the agent says of itself, marked as its words and kept to one bounded line. One login and one browser are chosen already; of several, none is. The daemon tells more about the same request as it learns it (the logins after an unlock, a browser that connects), and the view stays, with what was picked. The answers stay at the foot of the window while the rest scrolls, and the window grows for a question with lists.

**The installed app is set-group-id** (group `voult`, plan `agent-access.md`, 6.1), which the daemon can tell and no other program of the user can take on. It holds the group only while it connects to the daemon (`client::put_group_away`, `client::dial`), so nothing it or a library starts gets it, and `VOULT_DAEMON` and `VOULT_TRAY` are ignored (`programs.rs`). Every program it starts goes through `bus::child`, which gives it the real session bus. Addresses are opened by `programs::open_url`, never `cx.open_url`, which starts `xdg-open` with the app's group and environment. The desktop portal refuses a set-group-id program everything, so the app reaches the session bus through a relay process (`bus.rs`), which serves only the app that started it and ends with it. Without the portal's activation token a browser that is already open may not come to the front.

When the vault is locked, the main window shows the unlock form in place. When it locks while open, every view that held vault content is dropped, along with its strings, before the next frame.

**Several vaults** (plan `multiple-vaults.md`, 8). One is selected at a time; the switcher (`vaults.rs`) is at the foot of the sidebar beside the Settings icon, with its menu opening upwards, under the title of the lock screen and in the unlock window. In a window too low for it, the lock screen puts it after the form, so that the password field stays in view. The rule that keeps one vault's content off another's screen (`daemon.rs`): leaving drops the session and every view as a lock does, before `SelectVault` is sent, and views are kept only while both the vault id and the state stay the same. A switch made by another client is handled the same when its event comes. `Unlock` carries the id of the vault its form was made for. Switching with unsaved changes asks first. "Add a vault" is setup with **Back**; closing the window there selects the vault before.

## 2. Structure

| Module | Role |
|---|---|
| `daemon.rs` | One connection. Requests from any view as `cx`-friendly tasks, events as an entity views observe. Reconnects. Replies arriving after a lock are dropped |
| `theme.rs` | The only place with colours, sizes and type |
| `startup.rs` | What opening Voult does, and whether it starts at login |
| `programs.rs`, `bus.rs` | Starting other programs without the group; the session bus relay |
| `scene/` | The door: the logo in scrambled text beside the unlock and first-run forms |
| `ui/` | Small shared pieces: window frame with title bar, `TextField`, `SecretField`, buttons (and who may press them), switch, radio, slider, rows, dialog, toast, empty state, menu, motion, and the centred column that scrolls and follows the keyboard |
| `unlock.rs`, `setup/`, `prompts.rs` | Unlock, first run and adding a vault, the join, browser and sign-in questions |
| `vaults.rs` | The switcher, its menu, `Ctrl+1` to `Ctrl+8` |
| `removed.rs` | A vault this computer was removed from, or one that cannot be read |
| `items/` | Sidebar, list, the sheet with details, editor and history, trash, merge |
| `settings/` | One page per category, devices, recovery file, import, export. Categories are in two groups: This computer, and the vault by its name. Agents holds the switch, the lines that set an agent up, the log of sign-ins, and a warning for an account in the group `input` |

Views never talk to the socket themselves and never keep a secret longer than it is visible. `SecretField` follows plan 11.4. `TextField` may use gpui-component's input (non-secret text only).

## 3. Look

Dark greys in clear steps, with purple only for what is selected, focused, switched on or the one main action. This replaces the palette and sizes of plan 11.3. The values are in `theme.rs`, whose tests hold every text pair to 4.5:1 and the focus ring to 3:1.

- **Elevation:** the higher something lies, the lighter it is. The title bar and sidebar stand on `GROUND`. The list or a page of Settings is a raised `PANE`. An open item, dialogs, menus and messages lie on a `SHEET`. Text fields and passwords are cut into a `WELL`.
- **Rooms:** the vault and Settings. In Settings the sidebar becomes the list of categories, with "Back to vault" on top. The title bar has only the logo, Lock and the window's buttons. The sync status stands above Trash in the sidebar; below them, one row holds the vault switcher and Settings, an icon.
- **Items:** the list fills the pane, with the search above it. The open item, its history and the editor slide over its right side, and the list makes room.
- **Door:** unlocking, first run and a removed computer have the form on the left and the logo in scrambled text on the right. It answers the pointer and typing, and rests after 40 s without either. The one main action there is white.
- **Type:** Inter 400/500/600. 15 px body, 13 px secondary, 17 px section titles, 25 px one title per screen, 24 px a revealed password. Digits and symbols in a revealed password are marked by shape, not colour.
- **Sizes:** controls 36 px, at the door 46 px, rows 60 px, the sheet 480 px wide, 8 px around the pane.
- **Text size:** the sizes above are at the desktop's factor 1. Type, spacing and control sizes are rems, so they follow its text scaling; corners and hairlines stay in px. Below 64 rem of width the sheet takes the list's place. At 640x480 and at 200% nothing may be cut off or out of the keyboard's reach (`scripts/test-desktop/test_keyboard.py`).
- **Lines:** a hairline only between rows of one group, never around anything.
- **Corners:** 8 px on controls, 12 px on sheets and dialogs, 14 px on the pane and the window.
- **Focus** is always visible, for the keyboard only.
- **Motion:** at most 150 ms, only to explain a change. None when reduced motion is on.
- **Item icons:** the site icon kept in the vault; without one, a letter tile in a muted colour derived from the title. No network requests for icons. Decoded icons live in the `Session` and leave it, and the windows' textures, with a lock.

## 4. Words

Plain and short, sentence case. Buttons say what happens ("Move to Trash", "Remove computer"). Errors say what to do next. No jargon: never epoch, frame, sync conflict, daemon, node, vault id. "Computer", "recovery file", "master password", "Trash". Dangerous actions name their consequence once, without exclamation marks. Relative times ("2 min ago") with the full date on hover.

## 5. Behaviour that is easy to get wrong

- Search is focused on open. Typing filters titles, usernames and addresses as you type; Down moves into the results; nothing is selected until then.
- Moving through the list only selects; `Enter` or a click opens. `Ctrl+E` edits. `Esc` goes back one step and never discards edits without asking; in the search field it clears the search first. `Ctrl+C` copies the password only when no text is selected.
- Revealed secrets hide again after 30 s, on lock, and when another item is opened. Copy does not reveal.
- **Only a person presses what gives something away or cannot be undone** (`ui/person.rs`, `.person_only()`, which `.danger()` implies): Allow, showing and copying a secret, export, the recovery file, removing a computer or a vault, deleting for good, taking back control, turning agents on, and the choices a sign-in is made with. Another program of the user can use the accessibility interface, where a click is a made-up mouse press in the middle of the control. So an accessibility click only moves the keyboard there, and a screen reader user presses `Enter`, which is a real key. A mouse press counts only where the pointer was seen to be, as a made-up press on something larger can land on the control too. New buttons of this kind need the same.
- Copying sends `Copied` to the daemon and shows "Copied. Clears in 30 s."
- "Two versions": the detail view shows both, when and on which computer each was saved, each can be revealed and copied, and **Use this one** settles it.
- Every icon-only control has a tooltip and a name for screen readers. Every action is reachable by keyboard; dialogs trap focus and give it back.
- Lists update in place when `VaultChanged` arrives: selection, scroll position and unsaved edits survive.
- Setup: 1 name the vault and computer (sensible defaults filled in), choose the master password twice with a strength line, 2 save the recovery file (Continue stays off until it is saved), 3 done, with the browser extension and Drive/Dropbox offered as optional next steps. Closing before step 2 is finished leaves nothing behind, and says so.
- File choices use the desktop portal through GPUI. Recovery files are also accepted by drag and drop. A chooser may never answer: it does not make a form busy, choosing again drops the old request with its late answer, and Cancel or Back stay usable. GPUI reports a chooser that failed as cancelled.
- A recovery file is checked (`CheckRecoveryFile`) as soon as it is chosen, before any password is asked.
- "Take back control" lists members to keep and removed computers to count again, nothing ticked. It asks for the computer's master password, not a new one; a removed computer asks for it before it can list them.
- A warning about the vault (the file replaced by somebody else, "Take back control" undone) leads to Devices and the export. A replacement also shows Devices by itself, unless something typed or a dialog is open.
- Text that came from a vault, a browser or another computer is shown without bidirectional control characters (`voult_proto::shown`); the stored value, copy and revealed secrets and notes are as they are.
- Toasts are a polite live region, so screen readers say "Copied".

## 6. Tests

`scripts/test-desktop/test_app.py` drives the real binaries in the private GNOME session with real key and pointer events. State is checked through `voult-cli` and AT-SPI, not through screenshots; screenshots are for people. All data directories are temporary.

Debug builds only: `VOULT_GROUP_FILE` stands in for `/etc/group` on the Agents page, and `VOULT_TEST_MADE_UP_PRESS` lets an accessibility click press a person-only control as the toolkit makes it up, to check that the pointer is still asked for.
