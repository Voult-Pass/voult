//! `SecretField` (plan 11.4): a password input written on GPUI's input handler.
//! No undo, no copy, no input-method suggestions, nothing readable by assistive
//! technology, wiped on drop.
//!
//! What cannot be wiped: each typed character passes through GPUI's keystroke
//! strings, and a revealed secret through its text layout.

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use voult_proto::Text;
use zeroize::Zeroize as _;

use super::button::icon_button;
use super::secret_buf::{Move, SecretBuf};
use crate::theme::{self, color};

actions!(
    secret_field,
    [
        Backspace,
        Delete,
        WordBackspace,
        WordDelete,
        Left,
        Right,
        WordLeft,
        WordRight,
        Home,
        End,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectHome,
        SelectEnd,
        SelectAll,
        Paste,
        Submit,
        Swallow,
    ]
);

const HIDE_AFTER: Duration = Duration::from_secs(30);

pub(super) fn bind_keys(cx: &mut App) {
    let c = Some("SecretField");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("shift-backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("ctrl-backspace", WordBackspace, c),
        KeyBinding::new("ctrl-delete", WordDelete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("ctrl-left", WordLeft, c),
        KeyBinding::new("ctrl-right", WordRight, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, c),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, c),
        KeyBinding::new("shift-home", SelectHome, c),
        KeyBinding::new("shift-end", SelectEnd, c),
        KeyBinding::new("ctrl-a", SelectAll, c),
        KeyBinding::new("ctrl-v", Paste, c),
        KeyBinding::new("shift-insert", Paste, c),
        KeyBinding::new("enter", Submit, c),
        // A secret is never copied from here, and these must not reach a
        // binding further out that copies something else.
        KeyBinding::new("ctrl-c", Swallow, c),
        KeyBinding::new("ctrl-x", Swallow, c),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretEvent {
    Changed,
    /// Enter was pressed.
    Submit,
}

struct Painted {
    /// The text as shown: bullets, unless it is revealed.
    line: ShapedLine,
    /// Where its first character begins, in the window.
    left: Pixels,
}

const BULLET: &str = "\u{2022}";

pub struct SecretField {
    label: SharedString,
    focus: FocusHandle,
    buf: SecretBuf,
    revealed: bool,
    /// While set, keys are ignored (an unlock is running).
    read_only: bool,
    /// As high as the controls at the door.
    tall: bool,
    /// Refused until something else is typed, and how often: each time the
    /// field shakes its head once.
    wrong: bool,
    refusals: usize,
    /// How the text was last laid out, to find what is under the pointer.
    painted: Option<Painted>,
    /// How far a long secret is moved to the left, so that the caret shows.
    scroll: Pixels,
    /// A press in the text is being pulled out into a selection.
    dragging: bool,
    _hide: Option<Task<()>>,
}

impl EventEmitter<SecretEvent> for SecretField {}

impl Focusable for SecretField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SecretField {
    /// `label` is the placeholder and the name for screen readers. Create it
    /// with `cx.new`, and `cx.subscribe` to [`SecretEvent`].
    pub fn new(label: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            label: label.into(),
            focus: cx.focus_handle().tab_stop(true),
            buf: SecretBuf::default(),
            revealed: false,
            read_only: false,
            tall: false,
            wrong: false,
            refusals: 0,
            painted: None,
            scroll: px(0.),
            dragging: false,
            _hide: None,
        }
    }

    /// For the door.
    pub fn tall(mut self) -> Self {
        self.tall = true;
        self
    }

    /// A copy to send to the daemon; wiped when dropped.
    pub fn text(&self) -> Text {
        Text::new(self.buf.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn chars(&self) -> usize {
        self.buf.as_str().chars().count()
    }

    pub fn matches(&self, other: &Self) -> bool {
        self.buf.as_str() == other.buf.as_str()
    }

    /// Fills the field (editing an item, a generated password). Emits no event.
    pub fn set(&mut self, text: &str, cx: &mut Context<Self>) {
        self.buf.clear();
        self.buf.insert(text);
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.buf.clear();
        self.wrong = false;
        self.reveal(false, cx);
    }

    /// A wrong password: the text stays, selected, so typing replaces it.
    pub fn refuse(&mut self, cx: &mut Context<Self>) {
        self.wrong = true;
        self.refusals += 1;
        self.select_all(cx);
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        self.buf.select_all();
        cx.notify();
    }

    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.read_only = read_only;
        cx.notify();
    }

    /// Shows or hides the characters. Shown ones hide again after 30 s.
    pub fn reveal(&mut self, revealed: bool, cx: &mut Context<Self>) {
        self.revealed = revealed;
        self._hide = revealed.then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HIDE_AFTER).await;
                let _ = this.update(cx, |this, cx| this.reveal(false, cx));
            })
        });
        cx.notify();
    }

    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut SecretBuf, bool)) {
        if !self.read_only {
            change(&mut self.buf, self.revealed);
            self.wrong = false;
            cx.emit(SecretEvent::Changed);
            cx.notify();
        }
    }

    fn go(&mut self, to: Move, extend: bool, cx: &mut Context<Self>) {
        self.buf.go(to, extend, self.revealed);
        cx.notify();
    }

    fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        self.edit(cx, |buf, _| {
            if !buf.insert(text) {
                crate::LOG.warn("secret field is full", logger::Metadata::new());
            }
        });
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        // Take ownership of the clipboard strings so these copies are wiped too.
        for entry in item.into_entries() {
            if let ClipboardEntry::String(string) = entry {
                let mut text = string.into_text();
                self.insert(&text, cx);
                text.zeroize();
            }
        }
    }

    /// What is shown: the secret, or a bullet for each of its characters.
    fn shown(&self) -> SharedString {
        match self.revealed {
            true => self.buf.as_str().to_owned().into(),
            false => BULLET.repeat(self.chars()).into(),
        }
    }

    /// An offset in the secret, as one in what is shown.
    fn to_shown(&self, at: usize) -> usize {
        match self.revealed {
            true => at,
            false => self.buf.as_str()[..at].chars().count() * BULLET.len(),
        }
    }

    /// The other way round.
    fn to_secret(&self, at: usize) -> usize {
        if self.revealed {
            return at;
        }
        let text = self.buf.as_str();
        let nth = text.char_indices().nth(at / BULLET.len());
        nth.map_or(text.len(), |(i, _)| i)
    }

    /// The character boundary nearest to `x`, or with `under` the start of the
    /// character that `x` is on.
    fn offset_at(&self, x: Pixels, under: bool) -> Option<usize> {
        let painted = self.painted.as_ref()?;
        let x = x - painted.left;
        let at = match under {
            true => painted.line.index_for_x(x.max(px(0.))),
            false => Some(painted.line.closest_index_for_x(x)),
        };
        // Past the end there is no character.
        Some(at.map_or(self.buf.as_str().len(), |at| self.to_secret(at)))
    }

    /// One click places the caret (with Shift, selects up to it) and can be
    /// dragged, two select a word, three everything.
    fn press(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let twice = event.click_count == 2;
        let Some(at) = self.offset_at(event.position.x, twice) else {
            return;
        };
        match event.click_count {
            1 => {
                self.buf.place(at, event.modifiers.shift);
                self.dragging = true;
            }
            2 => self.buf.select_word(at, self.revealed),
            _ => self.buf.select_all(),
        }
        cx.notify();
    }

    fn drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        // The button can come up where nobody tells us.
        if event.pressed_button != Some(MouseButton::Left) {
            self.dragging = false;
        } else if let Some(at) = self.offset_at(event.position.x, false) {
            self.buf.place(at, true);
            cx.notify();
        }
    }

    /// Shapes the text for `area` and says where to paint it.
    fn lay_out(&mut self, area: Bounds<Pixels>, window: &mut Window) -> (ShapedLine, Pixels) {
        let shown = self.shown();
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let run = style.to_run(shown.len());
        let line = window.text_system().shape_line(shown, size, &[run], None);
        // Moved only as far as it takes to keep the caret, one pixel wide, in.
        let room = area.size.width - px(1.);
        let caret = line.x_for_index(self.to_shown(self.buf.caret()));
        self.scroll = (self.scroll)
            .min(line.width - room)
            .max(caret - room)
            .min(caret)
            .max(px(0.));
        let left = area.left() - self.scroll;
        self.painted = Some(Painted {
            line: line.clone(),
            left,
        });
        (line, left)
    }

    /// The text, the selection and the caret. Painted here and not built of
    /// elements, so that the pointer can be mapped back to a character.
    fn text_line(&self, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let selection = self.buf.selection();
        let [from, to, caret] =
            [selection.start, selection.end, self.buf.caret()].map(|at| self.to_shown(at));
        canvas(
            {
                let entity = entity.clone();
                move |area, window, cx| entity.update(cx, |this, _| this.lay_out(area, window))
            },
            move |area, (line, left), window, cx| {
                let height = window.line_height();
                let top = area.top() + (area.size.height - height) / 2.;
                let x = |at| left + line.x_for_index(at);
                if from != to {
                    let marked =
                        Bounds::from_corners(point(x(from), top), point(x(to), top + height));
                    window.paint_quad(fill(marked, color(theme::PLUM)));
                }
                let _ = line.paint(point(left, top), height, TextAlign::Left, None, window, cx);
                if focused {
                    let tall = theme::at(16.).to_pixels(window.rem_size());
                    let top = area.top() + (area.size.height - tall) / 2.;
                    let bar = Bounds::new(point(x(caret), top), size(px(1.), tall));
                    window.paint_quad(fill(bar, color(theme::TEXT)));
                }
                // Anywhere in the window, so that a drag can leave the field.
                let dragged = entity.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        dragged.update(cx, |this, cx| this.drag(event, cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        entity.update(cx, |this, _| this.dragging = false);
                    }
                });
            },
        )
        .size_full()
    }
}

impl EntityInputHandler for SecretField {
    /// The platform can never read the secret back.
    fn text_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        _: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.insert(text, cx);
    }

    /// Preedit (dead keys, input methods) is discarded; the composed result
    /// arrives through `replace_text_in_range`.
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        _: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    /// `false` makes GPUI disable the Wayland input method while this field has
    /// focus, so no candidates or learning. Plain keys still arrive.
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        false
    }
}

impl Render for SecretField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let entity = cx.entity();
        let focus = self.focus.clone();
        let empty = self.buf.is_empty();
        let caret = || {
            div()
                .flex_none()
                .w(px(1.))
                .h(crate::theme::at(16.))
                .when(focused, |d| d.bg(color(theme::TEXT)))
        };
        let (eye, name) = match self.revealed {
            true => ("eye-off", "Hide"),
            false => ("eye", "Show"),
        };

        macro_rules! on {
            ($el:ident, $action:ident, $f:expr) => {
                $el = $el.on_action(cx.listener(move |this, _: &$action, _, cx| $f(this, cx)));
            };
        }
        let mut input = div()
            .id("secret")
            .key_context("SecretField")
            .track_focus(&self.focus)
            // No value and no text runs: screen readers get name and role only.
            .role(Role::PasswordInput)
            .aria_label(self.label.clone())
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .pl_3()
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event, _, cx| this.press(event, cx)),
            )
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(|_, _: &Swallow, _, _| {}))
            .on_action(cx.listener(|_, _: &Submit, _, cx| cx.emit(SecretEvent::Submit)));
        on!(input, Backspace, |t: &mut Self, cx| t
            .edit(cx, |b, w| b.delete(Move::Left, w)));
        on!(input, Delete, |t: &mut Self, cx| t
            .edit(cx, |b, w| b.delete(Move::Right, w)));
        on!(input, WordBackspace, |t: &mut Self, cx| t
            .edit(cx, |b, w| b.delete(Move::WordLeft, w)));
        on!(input, WordDelete, |t: &mut Self, cx| t
            .edit(cx, |b, w| b.delete(Move::WordRight, w)));
        on!(input, Left, |t: &mut Self, cx| t.go(Move::Left, false, cx));
        on!(input, Right, |t: &mut Self, cx| t.go(
            Move::Right,
            false,
            cx
        ));
        on!(input, WordLeft, |t: &mut Self, cx| t.go(
            Move::WordLeft,
            false,
            cx
        ));
        on!(input, WordRight, |t: &mut Self, cx| t.go(
            Move::WordRight,
            false,
            cx
        ));
        on!(input, Home, |t: &mut Self, cx| t.go(Move::Home, false, cx));
        on!(input, End, |t: &mut Self, cx| t.go(Move::End, false, cx));
        on!(input, SelectLeft, |t: &mut Self, cx| t.go(
            Move::Left,
            true,
            cx
        ));
        on!(input, SelectRight, |t: &mut Self, cx| t.go(
            Move::Right,
            true,
            cx
        ));
        on!(input, SelectWordLeft, |t: &mut Self, cx| t.go(
            Move::WordLeft,
            true,
            cx
        ));
        on!(input, SelectWordRight, |t: &mut Self, cx| t.go(
            Move::WordRight,
            true,
            cx
        ));
        on!(input, SelectHome, |t: &mut Self, cx| t.go(
            Move::Home,
            true,
            cx
        ));
        on!(input, SelectEnd, |t: &mut Self, cx| t.go(
            Move::End,
            true,
            cx
        ));
        on!(input, SelectAll, |t: &mut Self, cx| t.select_all(cx));

        let text = div()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap();
        let text = match empty {
            true => text.child(caret()).child(
                div()
                    .text_color(color(theme::MUTED))
                    .truncate()
                    .child(self.label.clone()),
            ),
            false => text.child(self.text_line(focused, cx)),
        };
        let input = input
            .child(text)
            // Text input is registered during paint; an invisible canvas does that.
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                    },
                )
                .absolute()
                .size_full(),
            );

        let rim = match (self.wrong, focused) {
            (true, _) => theme::DANGER,
            (_, true) => theme::RING,
            _ => theme::EDGE,
        };
        let field = div()
            .relative()
            .flex()
            .items_center()
            .w_full()
            .h(if self.tall {
                theme::DOOR_CONTROL
            } else {
                theme::CONTROL_HEIGHT
            })
            .pr(theme::at(if self.tall { 5. } else { 0. }))
            .rounded(theme::RADIUS)
            .bg(color(theme::WELL))
            .border_1()
            .border_color(color(rim))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.focus.clone().focus(window, cx)),
            )
            .child(input)
            .child(
                icon_button(
                    "reveal",
                    eye,
                    format!("{name} {}", self.label.to_lowercase()),
                )
                .on_click(cx.listener(|this, _, _, cx| this.reveal(!this.revealed, cx))),
            );
        if self.refusals == 0 {
            return field.into_any_element();
        }
        // A new id for each refusal, so that each one is seen.
        field
            .with_animation(
                ("refused", self.refusals),
                Animation::new(Duration::from_millis(170)),
                |field, t| {
                    let swing = (t * std::f32::consts::TAU * 1.5).sin() * (1. - t);
                    field.left(theme::at(5. * swing))
                },
            )
            .into_any_element()
    }
}
