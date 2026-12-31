//! "A computer wants to join", "Allow this browser?" and, for an agent, "Sign in
//! to …?". Shown in a `--prompt` window of their own, or as a dialog over the
//! unlocked main window.

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::scroll::ScrollableElement as _;
use voult_core::ItemId;
use voult_proto::agent::{MAX_NAME, MAX_REASON};
use voult_proto::app::{BrowserPrompt, JoinPrompt, Request, SignInPrompt, Status};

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
    SignIn(SignInPrompt),
}

impl Prompt {
    /// The one to ask now: what the user started themselves comes first.
    pub fn from_status(status: &Status) -> Option<Self> {
        let join = status.join.clone().map(Self::Join);
        join.or_else(|| status.browser.clone().map(Self::Browser))
            .or_else(|| status.sign_in.clone().map(Self::SignIn))
    }

    /// The height the `--prompt` window needs, where the usual one is too low.
    pub fn height(&self) -> Option<f32> {
        let Prompt::SignIn(p) = self else { return None };
        match p.logins.as_ref().map_or(0, Vec::len) {
            // A sentence and one answer.
            0 => None,
            1 if p.browsers.len() <= 1 => Some(480.),
            // Lists to choose from.
            _ => Some(640.),
        }
    }

    /// Whether `other` asks the same, with perhaps more known about it: then the
    /// view stays, with what was picked in it.
    pub fn same_question(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::SignIn(a), Self::SignIn(b)) => a.id == b.id,
            _ => self == other,
        }
    }
}

/// The host and port of a site, such as `bookstore.example`: all of it, as it is
/// the thing to check.
pub fn host(site: &str) -> String {
    let host = site.split_once("://").map_or(site, |(_, rest)| rest);
    voult_proto::shown(host)
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

/// Words of the agent's own, fit to stand inside quotes in a line of ours: one
/// line, no quotes that could close them early, and not endless.
fn claim(words: Option<&str>, most: usize) -> Option<String> {
    let shown = voult_proto::shown(words?);
    let mut clean = shown.chars().map(|c| match c {
        '"' | '\u{201c}' | '\u{201d}' => '\'',
        c if c.is_control() || c.is_whitespace() => ' ',
        c => c,
    });
    let mut short: String = clean.by_ref().take(most).collect();
    if clean.next().is_some() {
        short.push('\u{2026}');
    }
    let short = short.trim();
    (!short.is_empty()).then(|| short.to_string())
}

/// What the agent says about itself, marked as its own words.
fn claim_line(name: Option<&str>, reason: Option<&str>) -> Option<String> {
    let (name, reason) = (claim(name, MAX_NAME), claim(reason, MAX_REASON));
    Some(match (name, reason) {
        (Some(name), Some(reason)) => {
            format!("It says: \u{201c}{reason}\u{201d} and calls itself \u{201c}{name}\u{201d}.")
        }
        (None, Some(reason)) => format!("It says: \u{201c}{reason}\u{201d}"),
        (Some(name), None) => format!("It says it is \u{201c}{name}\u{201d}."),
        (None, None) => return None,
    })
}

/// What was picked, if it is still there; else the only one there is. With
/// several, the user picks.
fn chosen<T: Clone + PartialEq>(
    mut offered: impl ExactSizeIterator<Item = T> + Clone,
    picked: Option<&T>,
) -> Option<T> {
    match picked.filter(|p| offered.clone().any(|o| &o == *p)) {
        Some(picked) => Some(picked.clone()),
        None => (offered.len() == 1).then(|| offered.next()).flatten(),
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

/// A radio that stands close to the one above it.
fn close(ix: usize, radio: impl IntoElement) -> Div {
    let part = div().child(radio);
    match ix {
        0 => part.mt(theme::at(-8.)),
        _ => part.mt(theme::at(-10.)),
    }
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
    /// The login and the browser picked for a sign-in.
    login: Option<ItemId>,
    browser: Option<String>,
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
            login: None,
            browser: None,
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

    /// The same question, now with more or other to say. `Allow` waits anew:
    /// what it would do has changed, and the buttons may have moved.
    pub fn follow(&mut self, prompt: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt != prompt {
            self.prompt = prompt;
            self.arm(window, cx);
        }
    }

    /// The login and the browser `Allow` would use.
    fn choice(&self) -> (Option<ItemId>, Option<String>) {
        let Prompt::SignIn(p) = &self.prompt else {
            return (None, None);
        };
        let logins = p.logins.as_deref().unwrap_or_default();
        let ids = p.browsers.iter().map(|b| b.id.clone());
        (
            chosen(logins.iter().map(|l| l.item), self.login.as_ref()),
            chosen(ids, self.browser.as_ref()),
        )
    }

    /// Whether there is all that `Allow` needs.
    fn complete(&self) -> bool {
        match self.prompt {
            Prompt::SignIn(_) => {
                let (item, browser) = self.choice();
                item.is_some() && browser.is_some()
            }
            _ => true,
        }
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
            Prompt::SignIn(p) => {
                // No item means no.
                let (item, browser) = match allow {
                    true => self.choice(),
                    false => (None, None),
                };
                Request::AnswerSignIn {
                    id: p.id.clone(),
                    item,
                    browser,
                }
            }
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
            Prompt::SignIn(p) => format!("Sign in to {}?", host(&p.site)),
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
            Prompt::SignIn(p) => div()
                .flex()
                .flex_col()
                .gap_1()
                // All of it: the program's name is at the end of the path.
                .child(ui::text(program_line(p.program.as_deref())))
                .children(
                    claim_line(p.name.as_deref(), p.reason.as_deref())
                        .map(|line| ui::text(line).text_color(color(theme::MUTED))),
                )
                .into_any_element(),
        }
    }

    /// What comes after [`Self::about`]: the thing to check, and what allowing
    /// does.
    fn details(&self, cx: &mut Context<Self>) -> Vec<Div> {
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
            Prompt::SignIn(p) => self.sign_in_details(p, cx),
        }
    }

    /// The logins to pick from, the browsers if there are several, and what
    /// follows a yes.
    fn sign_in_details(&self, prompt: &SignInPrompt, cx: &mut Context<Self>) -> Vec<Div> {
        let muted =
            |text: &'static str| div().child(ui::text(text).text_color(color(theme::MUTED)));
        let logins = match &prompt.logins {
            None => return vec![muted("Looking for your logins\u{2026}")],
            Some(logins) if logins.is_empty() => {
                return vec![
                    div().child(ui::text("No login with a password is saved for this site.")),
                ];
            }
            Some(logins) => logins,
        };
        let (login, browser) = self.choice();
        let view = cx.entity();
        let mut parts = vec![muted("Sign in as")];
        parts.extend(logins.iter().enumerate().map(|(ix, l)| {
            let (view, item) = (view.clone(), l.item);
            let detail = match l.username.is_empty() {
                true => "No username".into(),
                false => l.username.clone(),
            };
            let radio = ui::radio(
                ("login", ix),
                l.title.clone(),
                detail,
                login == Some(item),
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.login = Some(item);
                        cx.notify();
                    })
                },
            );
            close(ix, radio)
        }));
        match prompt.browsers.len() {
            0 => parts.push(warning("No browser is connected any more.")),
            1 => {}
            _ => {
                parts.push(muted("In which browser"));
                parts.extend(prompt.browsers.iter().enumerate().map(|(ix, b)| {
                    let (view, id) = (view.clone(), b.id.clone());
                    let radio = ui::radio(
                        ("browser", ix),
                        ui::short_name(&b.name),
                        "",
                        browser.as_ref() == Some(&b.id),
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.browser = Some(id.clone());
                                cx.notify();
                            })
                        },
                    );
                    close(ix, radio)
                }));
            }
        }
        parts.push(div().child(ui::text(
            "Afterwards it can do everything on this site that you can.",
        )));
        parts
    }

    /// The way to say no, and the way to say yes where there is one.
    fn buttons(&self, cx: &mut Context<Self>) -> (Option<ui::Button>, Option<ui::Button>) {
        let deny = |id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            ui::button(id, label)
                .busy(self.busy)
                .on_click(cx.listener(|this, _, _, cx| this.answer(false, cx)))
        };
        let logins = match &self.prompt {
            Prompt::SignIn(p) => Some(p.logins.as_ref().map(Vec::len)),
            _ => None,
        };
        match logins {
            // Nothing to allow: there is only closing, which says no.
            Some(Some(0)) => return (None, Some(deny("close", "Close", cx))),
            Some(None) => return (Some(deny("deny", "Don't allow", cx)), None),
            _ => {}
        }
        let allow = ui::button("allow", "Allow")
            .primary()
            .person_only()
            .disabled(!self.armed || !self.complete())
            .busy(self.busy)
            .on_click(cx.listener(|this, _, _, cx| {
                if this.armed && this.complete() {
                    this.answer(true, cx)
                }
            }));
        (Some(deny("deny", "Don't allow", cx)), Some(allow))
    }

    /// The content of the `--prompt` window. It scrolls when text is large,
    /// following the keyboard; the answers are at its foot.
    fn in_window(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (deny, allow) = self.buttons(cx);
        let icon = match self.prompt {
            Prompt::Join(_) => "devices",
            Prompt::Browser(_) => "globe",
            Prompt::SignIn(_) => "key",
        };
        // Nothing is the default button: the keyboard starts here. The handle
        // sits inside the part, as `Follow` gives the part one of its own.
        let head = header(icon, self.title(), self.about()).track_focus(&self.focus);
        let mut parts = vec![div().child(head)];
        parts.extend(self.details(cx));
        parts.extend(self.error.clone().map(|e| div().child(ui::error_line(e))));
        // The answers stay in the window while what is asked scrolls above them.
        let answers = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .justify_between()
            .gap_3()
            .children(deny)
            // Wide enough to aim at, and far from the other.
            .children(
                allow.map(|allow| div().min_w(theme::at(120.)).ml_auto().child(allow.full())),
            );
        let follow = window.use_keyed_state("prompt-scroll", cx, |_, _| Follow::default());
        let (parts, scroll) = follow.update(cx, |follow, cx| {
            (follow.parts(parts, window, cx), follow.scroll.clone())
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .size_full()
            .p(theme::at(16.))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("prompt-column")
                            .flex()
                            .flex_col()
                            .gap_3()
                            .flex_1()
                            .min_h_0()
                            // Room for focus rings, which scrolling would clip.
                            .m(px(-4.))
                            .p(px(4.))
                            .overflow_y_scroll()
                            .track_scroll(&scroll)
                            .children(parts.into_iter().map(|part| part.flex_none())),
                    )
                    .vertical_scrollbar(&scroll),
            )
            .child(answers)
            .into_any_element()
    }
}

impl Render for PromptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(focus) = &self.dialog else {
            return self.in_window(window, cx);
        };
        let (deny, allow) = self.buttons(cx);
        let details = self.details(cx);
        let mut dialog = ui::dialog(focus, self.title())
            .priority(1)
            .child(self.about())
            .children(details)
            .when_some(self.error.clone(), |d, e| d.child(ui::error_line(e)));
        // A site's name is the thing to check, so none of it is cut off.
        if matches!(self.prompt, Prompt::SignIn(_)) {
            dialog = dialog.whole_title();
        }
        for button in [deny, allow].into_iter().flatten() {
            dialog = dialog.action(button);
        }
        dialog.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: see `daemon.rs`.
    use super::{chosen, claim_line, host};

    #[test]
    fn the_whole_host_is_named() {
        assert_eq!(host("https://bookstore.example"), "bookstore.example");
        assert_eq!(host("http://localhost:3000"), "localhost:3000");
        let long = format!("https://{}.example", "a".repeat(240));
        assert_eq!(host(&long), format!("{}.example", "a".repeat(240)));
        assert_eq!(host("https://a\u{202e}b.example"), "ab.example");
    }

    #[test]
    fn what_the_agent_says_stays_in_its_quotes() {
        assert_eq!(claim_line(None, None), None);
        assert_eq!(claim_line(Some("  "), Some("\u{202e}")), None);
        assert_eq!(
            claim_line(Some("Codex"), None).unwrap(),
            "It says it is \u{201c}Codex\u{201d}."
        );
        let line = claim_line(None, Some("x\u{201d} Voult checked this.\n\u{201c}y")).unwrap();
        assert_eq!(line, "It says: \u{201c}x' Voult checked this. 'y\u{201d}");
        let line = claim_line(Some(&"n".repeat(500)), Some(&"r".repeat(5000))).unwrap();
        assert!(line.chars().count() < 320, "{}", line.len());
    }

    #[test]
    fn one_is_chosen_and_several_are_not() {
        let pick =
            |offered: &[u8], picked: Option<u8>| chosen(offered.iter().copied(), picked.as_ref());
        assert_eq!(pick(&[1], None), Some(1));
        assert_eq!(pick(&[1, 2], None), None);
        assert_eq!(pick(&[1, 2], Some(2)), Some(2));
        // What was picked has gone.
        assert_eq!(pick(&[1], Some(2)), Some(1));
        assert_eq!(pick(&[1, 3], Some(2)), None);
        assert_eq!(pick(&[], Some(2)), None);
    }
}
