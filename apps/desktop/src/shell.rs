//! The main window: which view fills it for the selected vault and its state,
//! and the unlocked shell (title bar with sync line and Lock; sidebar; the pane
//! with the screen).
//!
//! Locking replaces the shell, which drops every view that held vault content.
//! So does selecting another vault, whatever its state.

use gpui::*;
use gpui_component::WindowExt as _;
use voult_core::{FolderId, VaultId};
use voult_proto::app::{Request, VaultState};

use crate::daemon::{self, Link};
use crate::prompts::{Prompt, PromptView};
use crate::removed::{DamagedView, RemovedView};
use crate::scene::{self, Art};
use crate::settings::Section;
use crate::setup::Setup;
use crate::ui::{self, DialogFocus, keys};
use crate::unlock::UnlockForm;
use crate::vaults;

mod view;

use self::view::Shell;

/// Where the user is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    All,
    Folder(FolderId),
    Unfiled,
    Trash,
    Settings(Section),
}

/// Shared by the sidebar and the screens; observe it, change it with `go`.
pub struct Nav {
    pub place: Place,
    /// Where leaving Settings goes back to.
    vault: Place,
}

impl Nav {
    pub fn go(&mut self, place: Place, cx: &mut Context<Self>) {
        self.place = place;
        if !matches!(place, Place::Settings(_)) {
            self.vault = place;
        }
        cx.notify();
    }

    pub fn in_settings(&self) -> bool {
        matches!(self.place, Place::Settings(_))
    }

    /// Out of Settings, to the list the user came from.
    pub fn back_to_vault(&mut self, cx: &mut Context<Self>) {
        self.go(self.vault, cx);
    }
}

/// What the user wanted to do when typed text stood in the way.
#[derive(Clone, Copy)]
enum Next {
    Close,
    /// Select another vault, or with `None` add one.
    Switch(Option<VaultId>),
}

#[derive(Default)]
struct Unsaved {
    typed: bool,
    asked: Option<Next>,
}
impl Global for Unsaved {}

/// Set by an editor while it holds typed text that closing would lose.
pub fn set_unsaved(cx: &mut App, unsaved: bool) {
    let state = cx.default_global::<Unsaved>();
    state.typed = unsaved;
    if !unsaved {
        state.asked = None;
    }
}

pub fn unsaved(cx: &App) -> bool {
    cx.try_global::<Unsaved>().is_some_and(|u| u.typed)
}

/// Whether the window may close now. If not, the main window asks first.
pub fn may_close(cx: &mut App) -> bool {
    let typed = unsaved(cx);
    if typed {
        cx.global_mut::<Unsaved>().asked = Some(Next::Close);
    } else {
        leave_new_vault(cx);
    }
    !typed
}

/// The main window asks before it discards typed text and switches.
pub fn ask_to_switch(cx: &mut App, target: Option<VaultId>) {
    cx.default_global::<Unsaved>().asked = Some(Next::Switch(target));
}

/// Closing the window in the middle of "Add a vault" selects the vault before,
/// so that the computer is not left without one. The daemon does the same when
/// the connection closes. A join under way goes on.
fn leave_new_vault(cx: &mut App) {
    if *cx.global::<crate::Mode>() != crate::Mode::Main {
        return;
    }
    let session = daemon::session(cx);
    let session = session.read(cx);
    let adding = session
        .status
        .as_ref()
        .is_some_and(|s| s.vault_id.is_none() && s.joining.is_none());
    if let Some(vault) = session.previous_vault().filter(|_| adding).map(|v| v.id) {
        daemon::request(cx, Request::SelectVault { vault: Some(vault) }).detach();
    }
}

enum Content {
    Waiting,
    Setup(Entity<Setup>),
    Unlock(Entity<UnlockForm>),
    Shell(Entity<Shell>),
    Removed(Entity<RemovedView>),
    Damaged(Entity<DamagedView>),
}

/// Whether content made for the vault `made` may stay while `now` is selected.
/// Content made while a new vault was being written takes the id it gets.
fn same_vault(made: Option<VaultId>, now: Option<VaultId>) -> bool {
    made.is_none() || made == now
}

pub struct MainWindow {
    content: Content,
    /// The vault the content was made for.
    vault: Option<VaultId>,
    prompt: Option<Entity<PromptView>>,
    /// "Discard your changes?"
    closing: Option<DialogFocus>,
    /// The storm beside the form, while there is a door.
    art: Option<Entity<Art>>,
    _subs: [Subscription; 3],
    /// Watches the setup steps while they are the content.
    _setup: Option<Subscription>,
}

impl MainWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = daemon::session(cx);
        let sub = cx.observe_in(&session, window, |this, _, window, cx| {
            this.sync(window, cx)
        });
        window.on_window_should_close(cx, |_, cx| may_close(cx));
        cx.default_global::<Unsaved>();
        let asked = cx.observe_global_in::<Unsaved>(window, |this, window, cx| {
            let asked = cx.global::<Unsaved>().asked.is_some();
            if asked && this.closing.is_none() {
                this.closing = Some(DialogFocus::open(window, cx));
                cx.notify();
            }
        });
        let front = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                daemon::focused(cx);
                this.seen(window, cx);
            }
        });
        let mut this = Self {
            content: Content::Waiting,
            vault: None,
            prompt: None,
            closing: None,
            art: None,
            _subs: [sub, asked, front],
            _setup: None,
        };
        this.sync(window, cx);
        this
    }

    /// Makes the content match the selected vault and its state.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = daemon::session(cx);
        let state = session.read(cx).state();
        let vault = session.read(cx).vault();
        let keep = match (&self.content, state) {
            (Content::Waiting, None) => true,
            (Content::Setup(_), Some(VaultState::None))
            | (Content::Unlock(_), Some(VaultState::Locked))
            | (Content::Shell(_), Some(VaultState::Unlocked))
            | (Content::Removed(_), Some(VaultState::Removed))
            | (Content::Damaged(_), Some(VaultState::Damaged)) => same_vault(self.vault, vault),
            // Setup stays for its last step after the vault exists.
            (Content::Setup(setup), Some(VaultState::Unlocked)) => setup.read(cx).wants_to_stay(),
            _ => false,
        };
        if keep {
            self.vault = vault;
        } else {
            self.vault = vault;
            // Dialogs go first: closing one moves focus back into the content
            // that is being replaced.
            self.close_prompt(window, cx);
            self.keep_editing(window, cx);
            set_unsaved(cx, false);
            if matches!(self.content, Content::Shell(_)) {
                // gpui-component holds on to the focused input, with its text
                // and undo history, until asked while it is not focused.
                window.blur(cx);
                let _ = window.focused_input(cx);
            }
            self.content = match state {
                None => Content::Waiting,
                Some(VaultState::None) => {
                    let setup = cx.new(|cx| Setup::new(window, cx));
                    self._setup =
                        Some(cx.observe_in(&setup, window, |this, _, window, cx| {
                            this.sync(window, cx)
                        }));
                    Content::Setup(setup)
                }
                Some(VaultState::Locked) => {
                    Content::Unlock(cx.new(|cx| UnlockForm::new(window, cx)))
                }
                Some(VaultState::Unlocked) => Content::Shell(cx.new(|cx| Shell::new(window, cx))),
                Some(VaultState::Removed) => {
                    Content::Removed(cx.new(|cx| RemovedView::new(window, cx)))
                }
                Some(VaultState::Damaged) => {
                    Content::Damaged(cx.new(|cx| DamagedView::new(window, cx)))
                }
            };
            // In the vault nothing is left of it.
            if matches!(self.content, Content::Shell(_)) {
                self.art = None;
            }
            cx.notify();
        }
        if self.art.is_none() && !matches!(self.content, Content::Shell(_)) {
            self.art = Some(cx.new(|cx| Art::new(window, cx)));
        }
        self.sync_prompt(window, cx);
    }

    /// Join, browser and sign-in prompts appear over the unlocked window.
    fn sync_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = daemon::session(cx);
        let session = session.read(cx);
        let prompt = session
            .status
            .as_ref()
            .filter(|_| session.unlocked())
            .and_then(Prompt::from_status);
        match (self.prompt.clone(), prompt) {
            (None, None) => {}
            (Some(view), Some(prompt)) if view.read(cx).prompt().same_question(&prompt) => {
                view.update(cx, |view, cx| view.follow(prompt, window, cx));
            }
            (_, prompt) => {
                self.close_prompt(window, cx);
                self.prompt = prompt.map(|p| cx.new(|cx| PromptView::in_dialog(p, window, cx)));
                cx.notify();
            }
        }
        // Every time: the daemon starts waiting anew when a question is raised.
        self.seen(window, cx);
    }

    /// Tells the daemon that the question is in front of the user. Silence makes
    /// it raise a notification.
    fn seen(&self, window: &Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() && window.is_window_active() {
            daemon::request(cx, Request::PromptSeen).detach();
        }
    }

    fn close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(old) = self.prompt.take() {
            old.update(cx, |old, cx| old.close_dialog(window, cx));
        }
    }

    fn keep_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.closing.take() {
            cx.default_global::<Unsaved>().asked = None;
            dialog.close(window, cx);
            cx.notify();
        }
    }

    fn discard_dialog(&self, cx: &mut Context<Self>) -> Option<ui::Dialog> {
        let focus = self.closing.as_ref()?;
        let this = cx.weak_entity();
        let keep = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.keep_editing(window, cx));
        };
        let dismiss = keep.clone();
        let next = cx.global::<Unsaved>().asked.unwrap_or(Next::Close);
        let label = match next {
            Next::Close => "Discard and close",
            Next::Switch(_) => "Discard and switch",
        };
        Some(
            ui::dialog(focus, "Discard your changes?")
                .child(ui::text("What you typed has not been saved."))
                .action(
                    ui::button("keep", "Keep editing")
                        .on_click(move |_, window, cx| keep(window, cx)),
                )
                .action(
                    ui::button("discard", label)
                        .danger()
                        .on_click(move |_, window, cx| {
                            set_unsaved(cx, false);
                            match next {
                                Next::Close => window.defer(cx, |window, _| window.remove_window()),
                                Next::Switch(target) => daemon::select_vault(cx, target),
                            }
                        }),
                )
                .on_dismiss(dismiss)
                .priority(2),
        )
    }

    fn standalone(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.content {
            Content::Setup(setup) => setup.clone().into_any_element(),
            Content::Unlock(form) => form.clone().into_any_element(),
            Content::Removed(view) => view.clone().into_any_element(),
            Content::Damaged(view) => view.clone().into_any_element(),
            Content::Waiting => {
                let session = daemon::session(cx);
                let switching = session.read(cx).switching;
                match session.read(cx).link {
                    Link::Down(why) => ui::empty("Voult is not running", why)
                        .child(ui::button("start", "Start Voult").primary().on_click(
                            move |_, _, cx| session.update(cx, |s, cx| s.start_daemon(cx)),
                        ))
                        .into_any_element(),
                    // Over before it can be read, unless the vault left is busy.
                    _ if switching => ui::empty("Switching vaults…", "").into_any_element(),
                    _ => ui::empty("Starting Voult…", "").into_any_element(),
                }
            }
            Content::Shell(shell) => shell.clone().into_any_element(),
        }
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The frame first: it starts the count of this frame's static texts.
        let frame = ui::frame(window, cx);
        let body = self.standalone(cx);
        let outside = !matches!(self.content, Content::Shell(_));
        // `ctrl-1` to `ctrl-8`, in the shell and where a vault is shut.
        let switches = !matches!(self.content, Content::Setup(_));
        frame
            .on_action(move |action: &keys::SwitchVault, _, cx| {
                if switches {
                    vaults::shortcut(action, cx);
                }
            })
            // The shell has its own title bar.
            .child(match outside {
                true => scene::door(self.art.as_ref(), ui::title_bar(), body, window),
                false => div().flex().flex_col().size_full().child(body),
            })
            // Above the dialogs of the screens, which are deferred too.
            .children(self.prompt.clone())
            .children(self.discard_dialog(cx))
    }
}
