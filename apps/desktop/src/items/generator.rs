//! The password generator: its button, choices and the strength line, which the
//! editor places around the password field. The daemon generates and rates;
//! this only holds the choices.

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
const NUMBERED: [u8; 6] = [8, 12, 16, 20, 32, 128];

pub enum GeneratorEvent {
    /// The choices are shown from now on.
    Opened,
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

    /// Back to the closed panel, when the password field itself goes away.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.score = None;
        self.asked += 1;
        cx.notify();
    }

    /// Stands beside the password field.
    pub fn button(&self, cx: &mut Context<Self>) -> ui::Button {
        ui::button("generate", "Generate")
            .icon("refresh")
            .on_click(cx.listener(|this, _, _, cx| {
                if !this.open {
                    this.open = true;
                    cx.emit(GeneratorEvent::Opened);
                    cx.notify();
                }
                this.generate(cx);
            }))
    }

    /// The word and the bars for what is in the password field. The word says
    /// it all; the colour only warns.
    pub fn strength(&self) -> Option<Div> {
        let score = self.score?;
        let (word, tone) = match score {
            0 => ("Very weak", theme::DANGER),
            1 => ("Weak", theme::DANGER),
            2 => ("Fair", theme::WARN),
            3 => ("Good", theme::MUTED),
            _ => ("Strong", theme::MUTED),
        };
        // One bar even for the weakest: none would read as "not judged".
        let filled = score.max(1);
        let bars = (0..4).map(|i| {
            div()
                .w(theme::at(20.))
                .h(theme::at(4.))
                .rounded(px(2.))
                .bg(color(if i < filled { tone } else { theme::EDGE }))
        });
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .children(bars)
                .child(div().pl_1().child(caption(format!("Strength: {word}")))),
        )
    }

    /// The choices, once Generate has been used: the length and the character
    /// sets. Two pieces, so that the form can scroll to either with the
    /// keyboard; they are drawn as one block.
    pub fn panel(&self, cx: &mut Context<Self>) -> Option<[Div; 2]> {
        if !self.open {
            return None;
        }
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
            .gap_1()
            .px_4()
            .pt_3()
            .pb_1()
            .rounded_t(theme::RADIUS)
            .bg(color(theme::PANE))
            .child(ui::text(format!("{} characters", o.length)).font_weight(FontWeight::MEDIUM))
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
            // Two to a row; one where the words would not fit two.
            div()
                .flex()
                .w(relative(0.5))
                .min_w(theme::at(150.))
                .child(ui::checkbox(label, label, on, move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| this.set(cx, |o| flip(o, !on)));
                }))
        });
        let sets = div()
            .flex()
            .flex_wrap()
            .px_4()
            .pb_2()
            .rounded_b(theme::RADIUS)
            .bg(color(theme::PANE))
            .children(boxes);
        Some([length, sets])
    }
}
