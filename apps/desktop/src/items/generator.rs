//! The password generator panel and the strength line. The daemon generates and
//! rates; this only holds the choices.

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use voult_core::generator::Options;
use voult_proto::Text;
use voult_proto::app::{Reply, Request};

use super::common::{act, caption};
use crate::theme::{self, color};
use crate::ui;

/// In characters. The daemon takes 8 to 128.
const LENGTHS: [u8; 14] = [8, 10, 12, 14, 16, 18, 20, 24, 28, 32, 40, 48, 64, 128];
/// The ones that carry a number; the others are marks between them.
const NUMBERED: [u8; 7] = [8, 12, 16, 20, 32, 64, 128];

pub enum GeneratorEvent {
    Made(Text),
}

#[derive(Default)]
pub struct Generator {
    open: bool,
    options: Options,
    score: Option<u8>,
    asked: u64,
}

impl EventEmitter<GeneratorEvent> for Generator {}

impl Generator {
    /// Scores what is in the password field; an empty one has no line.
    pub fn rate(&mut self, password: Text, context: Vec<String>, cx: &mut Context<Self>) {
        self.asked += 1;
        if password.expose().is_empty() {
            self.score = None;
            return cx.notify();
        }
        let (this, asked) = (cx.weak_entity(), self.asked);
        act(
            cx,
            Request::Strength { password, context },
            move |reply, cx| {
                let Reply::Strength(strength) = reply else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    if this.asked == asked {
                        this.score = Some(strength.score);
                        cx.notify();
                    }
                });
            },
        );
    }

    fn generate(&mut self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let request = Request::Generate {
            options: self.options,
        };
        act(cx, request, move |reply, cx| {
            if let Reply::Password(made) = reply {
                let _ = this.update(cx, |_, cx| cx.emit(GeneratorEvent::Made(made)));
            }
        });
    }

    /// Changes a choice and makes a new password with it.
    fn set(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Options)) {
        change(&mut self.options);
        cx.notify();
        self.generate(cx);
    }

    fn panel(&self, cx: &mut Context<Self>) -> Div {
        let o = self.options;
        // The lengths people choose; the arrow keys and a click reach each.
        let mut lengths = LENGTHS.to_vec();
        let at = lengths.binary_search(&o.length).unwrap_or_else(|at| {
            lengths.insert(at, o.length);
            at
        });
        let stops = lengths
            .iter()
            .map(|n| ui::Stop {
                label: match NUMBERED.contains(n) {
                    true => n.to_string().into(),
                    false => "".into(),
                },
                spoken: format!("{n} characters").into(),
            })
            .collect();
        let this = cx.weak_entity();
        let length = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(ui::text(format!("{} characters", o.length)))
            .child(ui::slider(
                "length",
                "Password length",
                stops,
                at,
                move |stop, _, cx| {
                    let length = lengths[stop];
                    let _ = this.update(cx, |this, cx| this.set(cx, |o| o.length = length));
                },
            ));
        type Flip = fn(&mut Options, bool);
        let sets: [(&str, bool, Flip); 5] = [
            ("Lower case", o.lowercase, |o, on| o.lowercase = on),
            ("Upper case", o.uppercase, |o, on| o.uppercase = on),
            ("Digits", o.digits, |o, on| o.digits = on),
            ("Symbols", o.symbols, |o, on| o.symbols = on),
            ("No look-alikes", o.avoid_ambiguous, |o, on| {
                o.avoid_ambiguous = on
            }),
        ];
        let boxes = sets.map(|(label, on, flip)| {
            let this = cx.weak_entity();
            div()
                .w(theme::at(150.))
                .child(ui::checkbox(label, label, on, move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| this.set(cx, |o| flip(o, !on)));
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(length)
            .child(div().flex().flex_wrap().gap_2().children(boxes))
    }
}

impl Render for Generator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let strength = self.score.map(|score| {
            let (word, tone) = match score {
                0 => ("Very weak", theme::DANGER),
                1 => ("Weak", theme::DANGER),
                2 => ("Fair", theme::WARN),
                3 => ("Good", theme::MUTED),
                _ => ("Strong", theme::MUTED),
            };
            let bars = (0..4).map(|i| {
                div()
                    .w(theme::at(24.))
                    .h(theme::at(4.))
                    .rounded(px(2.))
                    .bg(color(if i < score { tone } else { theme::EDGE }))
            });
            div()
                .flex()
                .items_center()
                .gap_1()
                .children(bars)
                .child(div().pl_2().child(caption(format!("Strength: {word}"))))
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .pt_1()
            .children(strength)
            .child(
                div()
                    .flex()
                    .child(ui::button("generate", "Generate").icon("refresh").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.open = true;
                            this.generate(cx);
                        }),
                    )),
            )
            .when(self.open, |d| d.child(self.panel(cx)))
    }
}
