//! The actions and key bindings of plan 11.1. Contexts keep them out of the way
//! while the user types:
//!
//! | Context | Put it on | Keys |
//! |---|---|---|
//! | `Shell` | the main window's content | `ctrl-f`, `ctrl-n`, `escape` |
//! | `Items` | list and details | `ctrl-e`, `ctrl-c`, `ctrl-shift-c`, `ctrl-s` |
//! | `ItemList` | the focused list | `up`, `down`, `home`, `end`, `enter`, shift variants, `ctrl-a`, `delete` |
//! | `Dialog` | set by `ui::dialog` | `escape` |
//! | `VaultMenu` | the open vault switcher | `up`, `down`, `home`, `end`, `escape`, `tab` |
//!
//! `ctrl-l` locks from anywhere, and `ctrl-1` to `ctrl-8` switch vaults outside dialogs.
//! Text inputs have their own deeper contexts, so their `ctrl-c` and arrows win.

use gpui::{Action, App, KeyBinding, actions};

/// Switches to the vault at this place in the list, from 0.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = voult, no_json)]
pub struct SwitchVault(pub usize);

actions!(
    voult,
    [
        Search,
        NewItem,
        Lock,
        Back,
        Edit,
        Open,
        CopyPassword,
        CopyUsername,
        SelectPrevious,
        SelectNext,
        SelectFirst,
        SelectLast,
        ExtendPrevious,
        ExtendNext,
        SelectAllRows,
        TrashSelected,
        Save,
        // Sent by a view inside the shell; no key.
        ShowDevices,
    ]
);

pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-f", Search, Some("Shell")),
        KeyBinding::new("ctrl-n", NewItem, Some("Shell")),
        // Everywhere, dialogs included.
        KeyBinding::new("ctrl-l", Lock, None),
        KeyBinding::new("escape", Back, Some("Shell")),
        KeyBinding::new("escape", Back, Some("Dialog")),
        // A dialog is drawn inside the shell; its shortcuts stop at the dialog.
        KeyBinding::new("ctrl-f", gpui::NoAction, Some("Dialog")),
        KeyBinding::new("ctrl-n", gpui::NoAction, Some("Dialog")),
        KeyBinding::new("ctrl-e", Edit, Some("Items")),
        KeyBinding::new("ctrl-c", CopyPassword, Some("Items")),
        KeyBinding::new("ctrl-shift-c", CopyUsername, Some("Items")),
        KeyBinding::new("enter", Open, Some("ItemList")),
        KeyBinding::new("up", SelectPrevious, Some("ItemList")),
        KeyBinding::new("down", SelectNext, Some("ItemList")),
        KeyBinding::new("home", SelectFirst, Some("ItemList")),
        KeyBinding::new("end", SelectLast, Some("ItemList")),
        KeyBinding::new("shift-up", ExtendPrevious, Some("ItemList")),
        KeyBinding::new("shift-down", ExtendNext, Some("ItemList")),
        KeyBinding::new("ctrl-a", SelectAllRows, Some("ItemList")),
        KeyBinding::new("delete", TrashSelected, Some("ItemList")),
        KeyBinding::new("ctrl-s", Save, Some("Items")),
        KeyBinding::new("up", SelectPrevious, Some("VaultMenu")),
        KeyBinding::new("down", SelectNext, Some("VaultMenu")),
        KeyBinding::new("home", SelectFirst, Some("VaultMenu")),
        KeyBinding::new("end", SelectLast, Some("VaultMenu")),
        // Leaving the menu, not a walk through it.
        KeyBinding::new("escape", Back, Some("VaultMenu")),
        KeyBinding::new("tab", Back, Some("VaultMenu")),
        KeyBinding::new("shift-tab", Back, Some("VaultMenu")),
    ]);
    // Everywhere; the windows that have no switcher do not listen.
    let digits: [&str; voult_proto::app::MAX_VAULTS] = [
        "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8",
    ];
    let digits = digits.into_iter().enumerate();
    cx.bind_keys(digits.map(|(i, key)| KeyBinding::new(key, SwitchVault(i), None)));
}
