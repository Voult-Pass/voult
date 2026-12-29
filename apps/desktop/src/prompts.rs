//! "A computer wants to join" and "Allow this browser?". Shown in a `--prompt`
//! window of their own, or as a dialog over the unlocked main window.

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::scroll::ScrollableElement as _;
use voult_proto::app::{BrowserPrompt, JoinPrompt, Request, Status};

use crate::daemon;
use crate::settings::common::{Follow, warning};
use crate::theme::{self, color};
use crate::ui::{self, DialogFocus};
use crate::vaults;

/// An Allow that can be pressed the instant it appears catches stray input.
const ARM_AFTER: Duration = Duration::from_millis(500);

#[derive(Clone, PartialEq, Eq)]
pub enum Prompt {
    Join(JoinPrompt),
    Browser(BrowserPrompt),
}

impl Prompt {
    pub fn from_status(status: &Status) -> Option<Self> {
        let join = status.join.clone().map(Self::Join);
        join.or_else(|| status.browser.clone().map(Self::Browser))
    }
}

/// What the daemon saw of the asker, in a sentence of its own. A long path
/// keeps both ends, where the folder and the program's name are.
fn program_line(program: Option<&str>) -> String {
    const HEAD: usize = 40;
    const TAIL: usize = 80;
    let Some(program) = program else {
        return "Voult could not see which program is asking.".into();
    };
    let clean: Vec<char> = voult_proto::shown(program)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let path: String = match clean.len() > HEAD + TAIL {
        true => (clean[..HEAD].iter().chain(&['\u{2026}']))
            .chain(&clean[clean.len() - TAIL..])
            .collect(),
        false => clean.iter().collect(),
    };
    format!("The program asking is {path}")
}

/// The number to compare between two computers, sunk into the surface: the
/// largest thing wherever it is asked about.
pub fn number_block(number: &str) -> Div {
    div()
        .py_1()
        .rounded(theme::SHEET_RADIUS)
        .bg(color(theme::WELL))
        .child(ui::number(number))
}

/// Who is asking: what kind of thing, the question, and a line about them.
fn header(icon: &'static str, title: String, about: AnyElement) -> Div {
    div()
        .flex()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(theme::at(44.))
                .rounded(theme::SHEET_RADIUS)
                .bg(color(theme::CONTROL))
                .child(ui::icon(icon, color(theme::TEXT)).size(theme::at(22.))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .id("title")
                        .role(Role::Heading)
                        .aria_label(title.clone())
                        .text_size(theme::SECTION)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(about),
        )
}

/// Emitted once the user has answered.
pub struct Answered;

pub struct PromptView {
    prompt: Prompt,
    /// Set when shown over the main window.
    dialog: Option<DialogFocus>,
    /// Holds focus in the small window: nothing is the default button.
    focus: FocusHandle,
    armed: bool,
    busy: bool,
    error: Option<SharedString>,
    /// Counts down while the window has focus.
    arm: Option<Task<()>>,
    _activation: Subscription,
}

impl EventEmitter<Answered> for PromptView {}

impl PromptView {
    pub fn new(prompt: Prompt, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let activation = cx.observe_window_activation(window, Self::arm);
        let mut this = Self {
            prompt,
            dialog: None,
            focus,
            armed: false,
            busy: false,
            error: None,
            arm: None,
            _activation: activation,
        };
        this.arm(window, cx);
        this
    }

    /// The delay before `Allow` counts from when the window has focus: a window
    /// that opened behind another must not be ready the instant it is raised.
    fn arm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.armed = false;
        self.arm = window.is_window_active().then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(ARM_AFTER).await;
                let _ = this.update(cx, |this, cx| {
                    this.armed = true;
                    cx.notify();
                });
            })
        });
        cx.notify();
    }

    pub fn in_dialog(prompt: Prompt, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let dialog = DialogFocus::open(window, cx);
        let mut this = Self::new(prompt, window, cx);
        dialog.handle.focus(window, cx);
        this.dialog = Some(dialog);
        this
    }

    pub fn prompt(&self) -> &Prompt {
        &self.prompt
    }

    /// The answer is on its way: the request disappearing is expected.
    pub fn answering(&self) -> bool {
        self.busy
    }

    pub fn close_dialog(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(dialog) = self.dialog.take() {
            dialog.close(window, cx);
        }
    }

    fn answer(&mut self, allow: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let request = match &self.prompt {
            Prompt::Join(p) => Request::AnswerJoin {
                session: p.session.clone(),
                allow,
            },
            Prompt::Browser(p) => Request::AnswerBrowser {
                browser: p.browser.clone(),
                allow,
            },
        };
        let reply = daemon::request(cx, request);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |this, cx| match reply {
                Ok(_) => {
                    cx.emit(Answered);
                    daemon::session(cx).update(cx, |s, cx| s.refresh(cx));
                }
                Err(e) => {
                    this.busy = false;
                    this.error = Some(e.message.into());
                    cx.notify();
                    // An expired request is gone from the status: close then.
                    daemon::session(cx).update(cx, |s, cx| s.refresh(cx));
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn title(&self) -> String {
        match &self.prompt {
            // Which vault it would get is the thing to check.
            Prompt::Join(p) => format!(
                "Add {} to {}?",
                ui::short_name(&p.device_name),
                ui::short_name(&vaults::display_name(&p.vault_name))
            ),
            // The name is the asker's own word, so it is not the question.
            Prompt::Browser(_) => "Allow a browser to use Voult?".into(),
        }
    }

    /// The line that says what to check about who asks.
    fn about(&self) -> AnyElement {
        match &self.prompt {
            Prompt::Join(_) => ui::text("Does it show this number?")
                .text_color(color(theme::MUTED))
                .into_any_element(),
            Prompt::Browser(p) => ui::text(format!(
                "It calls itself \u{201c}{}\u{201d}. Voult cannot check that.",
                ui::short_name(&p.name)
            ))
            .text_color(color(theme::MUTED))
            .into_any_element(),
        }
    }

    /// What comes after [`Self::about`]: the thing to check, and what allowing
    /// does.
    fn details(&self) -> Vec<Div> {
        match &self.prompt {
            Prompt::Join(p) => vec![
                number_block(&p.number),
                warning("Only allow this if you're setting up a computer right now."),
            ],
            Prompt::Browser(p) => vec![
                // All of it: the program's name is at the end of the path.
                // `program_line` bounds its length.
                div().child(
                    ui::text(program_line(p.program.as_deref())).text_color(color(theme::WARN)),
                ),
                div().child(ui::text(
                    "It will be able to fill and save logins while Voult is unlocked. Only \
                     allow this if you just set up the extension there.",
                )),
            ],
        }
    }

    fn buttons(&self, cx: &mut Context<Self>) -> [ui::Button; 2] {
        [
            ui::button("deny", "Don't allow")
                .busy(self.busy)
                .on_click(cx.listener(|this, _, _, cx| this.answer(false, cx))),
            ui::button("allow", "Allow")
                .primary()
                .disabled(!self.armed)
                .busy(self.busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.armed {
                        this.answer(true, cx)
                    }
                })),
        ]
    }

    /// The content of the `--prompt` window. It scrolls when text is large,
    /// following the keyboard; the answers are at its foot.
    fn in_window(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let [deny, allow] = self.buttons(cx);
        let icon = match self.prompt {
            Prompt::Join(_) => "devices",
            Prompt::Browser(_) => "globe",
        };
        // Nothing is the default button: the keyboard starts here. The handle
        // sits inside the part, as `Follow` gives the part one of its own.
        let head = header(icon, self.title(), self.about()).track_focus(&self.focus);
        let mut parts = vec![div().child(head)];
        parts.extend(self.details());
        parts.extend(self.error.clone().map(|e| div().child(ui::error_line(e))));
        parts.push(
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .gap_3()
                .mt_auto()
                .child(deny)
                // Wide enough to aim at, and far from the other.
                .child(div().min_w(theme::at(120.)).child(allow.full())),
        );
        let follow = window.use_keyed_state("prompt-scroll", cx, |_, _| Follow::default());
        let (parts, scroll) = follow.update(cx, |follow, cx| {
            (follow.parts(parts, window, cx), follow.scroll.clone())
        });
        div()
            .size_full()
            .child(
                div()
                    .id("prompt-column")
                    .flex()
                    .flex_col()
                    .gap_3()
                    .size_full()
                    .p(theme::at(16.))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .children(parts.into_iter().map(|part| part.flex_none())),
            )
            .vertical_scrollbar(&scroll)
            .into_any_element()
    }
}

impl Render for PromptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(focus) = &self.dialog else {
            return self.in_window(window, cx);
        };
        let [deny, allow] = self.buttons(cx);
        ui::dialog(focus, self.title())
            .priority(1)
            .child(self.about())
            .children(self.details())
            .when_some(self.error.clone(), |d, e| d.child(ui::error_line(e)))
            .action(deny)
            .action(allow)
            .into_any_element()
    }
}
