//! The content of the `--unlock` and `--prompt` windows. Each is a process of
//! its own that ends when its job is done: exit 0 done, 1 dismissed.

use gpui::*;
use voult_proto::app::VaultState;

use crate::daemon::{self, Link};
use crate::prompts::{self, Answered, Prompt, PromptView};
use crate::scene::{self, Art};
use crate::setup::{centred, near, page, says};
use crate::theme::{self, color};
use crate::ui::{self, keys, keys::Back};
use crate::unlock::UnlockForm;
use crate::vaults::{self, Look, Switcher};

enum Content {
    Waiting,
    Unlock(Entity<UnlockForm>),
    Prompt(Entity<PromptView>),
    /// The user switched, from the form here, to a vault that no password opens.
    Shut(Entity<Switcher>),
}

pub struct SmallWindow {
    /// Answer a prompt, unlocking first if need be. Otherwise only unlock.
    prompt: bool,
    content: Content,
    /// Another vault was chosen here.
    switched: bool,
    /// Beside the form, in the window that only unlocks.
    art: Option<Entity<Art>>,
    answered: bool,
    _subs: Vec<Subscription>,
}

impl SmallWindow {
    pub fn new(prompt: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = daemon::session(cx);
        let sub = cx.observe_in(&session, window, |this, _, window, cx| {
            this.sync(window, cx)
        });
        let mut this = Self {
            prompt,
            content: Content::Waiting,
            switched: false,
            art: (!prompt).then(|| cx.new(|cx| Art::new(window, cx))),
            answered: false,
            _subs: vec![sub],
        };
        this.sync(window, cx);
        this
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = daemon::session(cx);
        let session = session.read(cx);
        let vault = session.vault();
        // Answering finishes through `Answered`, not through the status: the
        // daemon reports the request gone before it replies.
        let answering = matches!(&self.content, Content::Prompt(p) if p.read(cx).answering());
        if self.answered || answering {
            return;
        }
        self.switched |= session.switching;
        let Some(status) = &session.status else {
            if matches!(session.link, Link::Down(_)) {
                finish(false, window, cx);
            } else if session.switching {
                // The form of the vault before goes, with what was typed.
                self.content = Content::Waiting;
                cx.notify();
            }
            return;
        };
        let locked = status.state == VaultState::Locked;
        if !self.prompt {
            match status.state {
                VaultState::Unlocked => return finish(true, window, cx),
                VaultState::Locked => {}
                // Only switching from here leads to one, and there is a way back.
                VaultState::Removed | VaultState::Damaged if self.switched => {
                    if !matches!(self.content, Content::Shut(_)) {
                        let switcher = cx.new(|cx| Switcher::new(Look::Door, false, cx));
                        self.content = Content::Shut(switcher);
                        cx.notify();
                    }
                    return;
                }
                _ => return finish(false, window, cx),
            }
        }
        let wanted = self.prompt.then(|| Prompt::from_status(status)).flatten();
        // A prompt that expired or was answered elsewhere.
        if self.prompt && wanted.is_none() {
            return finish(false, window, cx);
        }
        if locked {
            // What for, when an agent's question waits behind the password.
            let asked = self
                .prompt
                .then_some(status.sign_in.as_ref())
                .flatten()
                .map(|s| format!("An agent asks to sign in to {}.", prompts::host(&s.site)));
            // A form of its own for each vault.
            if !matches!(&self.content, Content::Unlock(f) if f.read(cx).vault() == vault) {
                self.content = Content::Unlock(cx.new(|cx| UnlockForm::new(window, cx)));
                cx.notify();
            }
            if let Content::Unlock(form) = &self.content {
                form.update(cx, |form, cx| form.asked(asked.map(Into::into), cx));
            }
        } else if let Some(wanted) = wanted {
            if let Some(height) = wanted.height() {
                crate::grow_prompt(height, cx);
            }
            if let Content::Prompt(view) = &self.content
                && view.read(cx).prompt().same_question(&wanted)
            {
                view.update(cx, |view, cx| view.follow(wanted, window, cx));
                return;
            }
            let view = cx.new(|cx| PromptView::new(wanted, window, cx));
            self._subs.truncate(1);
            self._subs.push(
                cx.subscribe_in(&view, window, |this, _, _: &Answered, window, cx| {
                    this.answered = true;
                    finish(true, window, cx);
                }),
            );
            self.content = Content::Prompt(view);
            cx.notify();
        }
    }
}

/// Records the exit code and closes the window, which ends the process.
fn finish(done: bool, window: &mut Window, cx: &mut App) {
    if done {
        crate::succeed();
    }
    window.defer(cx, |window, _| window.remove_window());
}

impl Render for SmallWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = ui::frame(window, cx);
        let body = match &self.content {
            Content::Waiting => None,
            Content::Unlock(form) => Some(form.clone().into_any_element()),
            Content::Prompt(prompt) => Some(prompt.clone().into_any_element()),
            Content::Shut(switcher) => Some(
                centred(
                    "shut",
                    page("This vault cannot be opened")
                        .landing()
                        .child(near(switcher.clone()))
                        .child(near(says("Open Voult to see why.").text_center())),
                    window,
                )
                .into_any_element(),
            ),
        };
        let frame = frame
            .key_context("Dialog")
            .on_action(|action: &keys::SwitchVault, _, cx| vaults::shortcut(action, cx))
            .on_action(|_: &Back, window, cx| finish(false, window, cx));
        let bar = ui::title_bar().close_only();
        // Unlocking is the door. A question is asked in a plain room.
        if !matches!(self.content, Content::Prompt(_)) {
            let form = div().flex().flex_col().flex_1().min_h_0().children(body);
            return frame.child(scene::door(self.art.as_ref(), bar, form, window));
        }
        let room = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .mx(theme::GAP)
            .mb(theme::GAP)
            .rounded(theme::PANE_RADIUS)
            .bg(color(theme::PANE))
            .children(body);
        frame.child(bar.child(div().flex_1())).child(room)
    }
}
