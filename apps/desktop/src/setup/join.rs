//! "I already have Voult on another computer". What is shown follows the
//! daemon's `joining` progress.

use gpui::*;
use gpui_component::input::InputState;
use voult_proto::Code;
use voult_proto::app::{JoinFailure, Joining, Provider, Request};

use super::{Cancelled, Sheet, apart, back_button, centred, field, hugging, near, page, says};
use crate::daemon;
use crate::prompts::number_block;
use crate::settings::common::provider_name;
use crate::settings::mailbox::{Connected, MailboxConnect, another_account};
use crate::theme;
use crate::ui::{self, SecretEvent, SecretField, keys::Back};

pub struct JoinView {
    device_name: Entity<InputState>,
    mailbox: Entity<MailboxConnect>,
    password: Entity<SecretField>,
    /// The way the last attempt went, for "Try again".
    through: Option<Provider>,
    /// The step shown, to move focus when it changes.
    step: Option<Joining>,
    first: FocusHandle,
    busy: bool,
    /// The user saw another number: said why, until they move on.
    denied: bool,
    error: Option<SharedString>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Cancelled> for JoinView {}

fn failure(reason: JoinFailure, through: Option<Provider>) -> &'static str {
    match reason {
        JoinFailure::Refused => {
            "The other computer did not allow it. If that was a mistake, try again."
        }
        JoinFailure::Expired => {
            "The request ran out of time. Try again and choose Allow on the other computer \
             within 10 minutes."
        }
        JoinFailure::Mismatch => {
            "The two computers did not agree, so nothing was copied. Someone on the network \
             may be interfering. Try again on a network you trust."
        }
        JoinFailure::NoVaultFound if through.is_some() => {
            "No Voult vault was found in that account. Check that it is the one your other \
             computer uses."
        }
        JoinFailure::NoVaultFound => {
            "No computer was found. On the other one, open Voult, go to Devices, choose Add a \
             computer, and check both are on the same network."
        }
        JoinFailure::AlreadyHere => {
            "This vault is already on this computer. On your other computer, open the one you \
             want to add, then try again."
        }
        JoinFailure::Offline => "Voult could not reach it. Check your connection and try again.",
    }
}

impl JoinView {
    pub fn new(device: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let device_name = ui::input_state(window, cx, "Computer name", &device);
        let mailbox = cx.new(MailboxConnect::new);
        let password = cx.new(|cx| SecretField::new("Master password", cx).tall());
        let session = daemon::session(cx);
        let subs = vec![
            cx.observe_in(&session, window, |this, _, window, cx| {
                this.sync(window, cx)
            }),
            cx.subscribe(&mailbox, |this, _, connected: &Connected, cx| {
                this.start(Some(connected.0), cx)
            }),
            cx.observe(&mailbox, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &password,
                window,
                |this, _, event, window, cx| match event {
                    SecretEvent::Changed => {
                        this.error = None;
                        cx.notify();
                    }
                    SecretEvent::Submit => this.finish(window, cx),
                },
            ),
        ];
        let first = cx.focus_handle();
        first.focus(window, cx);
        let mut this = Self {
            device_name,
            mailbox,
            password,
            through: None,
            step: None,
            first,
            busy: false,
            denied: false,
            error: None,
            _subs: subs,
        };
        this.sync(window, cx);
        this
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = daemon::session(cx);
        let status = session.read(cx).status.as_ref();
        let step = status.and_then(|s| s.joining.clone());
        if step == self.step {
            return;
        }
        match step {
            Some(Joining::Password) => self.password.focus_handle(cx).focus(window, cx),
            _ => self.first.focus(window, cx),
        }
        // What was typed must not wait around for another attempt.
        if step != Some(Joining::Password) {
            self.password.update(cx, |f, cx| f.clear(cx));
        }
        self.step = step;
        self.error = None;
        cx.notify();
    }

    fn start(&mut self, through: Option<Provider>, cx: &mut Context<Self>) {
        let device_name = self.device_name.read(cx).value().trim().to_string();
        if device_name.is_empty() {
            self.error = Some("Give this computer a name.".into());
            return cx.notify();
        }
        self.through = through;
        self.denied = false;
        self.error = None;
        let request = Request::StartJoin {
            device_name,
            mailbox: through.is_some(),
        };
        let reply = daemon::request(cx, request);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |this, cx| match reply {
                Ok(_) => daemon::session(cx).update(cx, |s, cx| s.refresh(cx)),
                Err(e) => {
                    this.error = Some(e.message.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.password.read(cx).is_empty() {
            return;
        }
        let password = self.password.read(cx).text();
        self.busy = true;
        self.error = None;
        self.password.update(cx, |f, cx| f.set_read_only(true, cx));
        let reply = daemon::request(cx, Request::FinishJoin { password });
        cx.spawn_in(window, async move |this, cx| {
            let reply = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                this.password.update(cx, |f, cx| f.set_read_only(false, cx));
                match reply {
                    Ok(_) => this.password.update(cx, |f, cx| f.clear(cx)),
                    Err(e) => {
                        this.error = Some(match e.code {
                            Code::WrongPassword => {
                                "Wrong password. Use the master password of your other computer."
                                    .into()
                            }
                            _ => e.message.into(),
                        });
                        this.password.update(cx, |f, cx| f.refuse(cx));
                        this.password.focus_handle(cx).focus(window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Both sides confirm: without this, whoever answered first on the network
    /// could lead this computer into a vault of their own.
    fn confirm(&mut self, cx: &mut Context<Self>) {
        let reply = daemon::request(cx, Request::ConfirmJoin);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |this, cx| match reply {
                Ok(_) => daemon::session(cx).update(cx, |s, cx| s.refresh(cx)),
                Err(e) => {
                    this.error = Some(e.message.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Stops looking and goes back one page.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if std::mem::take(&mut self.denied) {
            return cx.notify();
        }
        if self.step.is_none() {
            return cx.emit(Cancelled);
        }
        self.stop(cx);
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        let reply = daemon::request(cx, Request::CancelJoin);
        cx.spawn(async move |_, cx| {
            let _ = reply.await;
            cx.update(|cx| daemon::session(cx).update(cx, |s, cx| s.refresh(cx)));
        })
        .detach();
    }

    fn choose_way(&self, cx: &mut Context<Self>) -> Sheet {
        let session = daemon::session(cx);
        // Already signed in, for example after a first try.
        let connected = session
            .read(cx)
            .status
            .as_ref()
            .and_then(|s| s.sync.mailbox);
        let column = page("Add this computer")
            .way_out(back_button().on_click(cx.listener(|this, _, _, cx| this.cancel(cx))))
            .child(near(says(
                "On your other computer, open the vault you want to add. It has to say yes.",
            )))
            .child(apart(field("This computer's name", &self.device_name)))
            // Right under the name, which is what it is mostly about.
            .children(self.error.clone().map(|e| near(ui::error_line(e))))
            .child(apart(ui::text(
                "Over your network: on the other computer, open Voult, go to Devices and choose \
                 Add a computer. Then:",
            )))
            .child(near(
                ui::button("network", "Connect over this network")
                    .door()
                    .full()
                    .focus(&self.first)
                    .on_click(cx.listener(|this, _, _, cx| this.start(None, cx))),
            ))
            .child(apart(ui::text(
                "Or through the Drive or Dropbox your other computer syncs with:",
            )));
        match connected {
            Some(provider) => column
                .child(near(
                    ui::button(
                        "mailbox",
                        format!("Connect through {}", provider_name(provider)),
                    )
                    .tall()
                    .full()
                    .on_click(cx.listener(move |this, _, _, cx| this.start(Some(provider), cx))),
                ))
                .child(near(hugging(another_account()))),
            None => column.child(near(self.mailbox.clone())),
        }
    }

    /// The user said the numbers differ.
    fn denied_view(&self, cx: &mut Context<Self>) -> Sheet {
        let through = self.through;
        let who = match through {
            Some(_) => "Somebody else may have answered",
            None => "Somebody else on the network may have answered",
        };
        page("This computer was not added")
            .wrap_title(theme::at(320.))
            .way_out(
                back_button()
                    .focus(&self.first)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
            .child(near(ui::text(format!(
                "{who} instead of your computer. Nothing was copied. Try again, and \
                 check that both show the same number."
            ))))
            .child(apart(
                ui::button("retry", "Try again")
                    .door()
                    .full()
                    .on_click(cx.listener(move |this, _, _, cx| this.start(through, cx))),
            ))
    }

    fn progress(&self, step: &Joining, cx: &mut Context<Self>) -> Sheet {
        // Stops the attempt. It stands where "Back" does on the other pages.
        let cancel = |cx: &mut Context<Self>| {
            ui::button("cancel", "Cancel")
                .link()
                .focus(&self.first)
                .disabled(self.busy)
                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
        };
        match step {
            Joining::Searching => page("Looking for your other computer…")
                .wrap_title(theme::at(320.))
                .way_out(cancel(cx))
                .child(near(says(match self.through {
                    Some(_) => {
                        "Open Voult on your other computer and unlock the vault you want to add."
                    }
                    None => {
                        "On the other computer, open Voult, go to Devices and choose Add a \
                         computer."
                    }
                }))),
            Joining::Compare {
                number,
                confirmed: false,
            } => page("Compare the number")
                // Holds the keyboard: a stray Enter must answer nothing.
                .child(near(
                    ui::text(
                        "Does your other computer show this number, and did you press Allow \
                         there?",
                    )
                    .track_focus(&self.first),
                ))
                .child(apart(number_block(number)))
                .children(self.error.clone().map(|e| near(ui::error_line(e))))
                .child(apart(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        // "No" first, so that Tab reaches the safe answer first.
                        // As easy to hit as "Yes": it is the answer that protects.
                        .child(div().flex().flex_col().min_w(theme::at(96.)).child(
                            ui::button("deny", "No").tall().on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.denied = true;
                                    this.stop(cx);
                                },
                            )),
                        ))
                        .child(
                            div().flex_1().child(
                                ui::button("matches", "Yes, it matches")
                                    .door()
                                    .person_only()
                                    .full()
                                    .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                            ),
                        ),
                )),
            Joining::Compare { number, .. } => page("Waiting for the other computer…")
                .way_out(cancel(cx))
                .child(near(says("It is sending your vault.")))
                .child(apart(number_block(number))),
            Joining::Password => page("Enter your master password")
                .way_out(cancel(cx))
                .child(near(says("The same one you use on your other computer.")))
                .child(apart(self.password.clone()))
                .children(self.error.clone().map(|e| near(ui::error_line(e))))
                .child(near(
                    ui::button("finish", if self.busy { "Unlocking…" } else { "Finish" })
                        .door()
                        .full()
                        .disabled(self.password.read(cx).is_empty())
                        .busy(self.busy)
                        .on_click(cx.listener(|this, _, window, cx| this.finish(window, cx))),
                )),
            Joining::Failed { reason } => {
                let through = self.through;
                page("This computer was not added")
                    .wrap_title(theme::at(320.))
                    .way_out(
                        back_button()
                            .focus(&self.first)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                    .child(near(ui::text(failure(*reason, through))))
                    .children(self.error.clone().map(|e| near(ui::error_line(e))))
                    .child(apart(
                        ui::button("retry", "Try again")
                            .door()
                            .full()
                            .on_click(cx.listener(move |this, _, _, cx| this.start(through, cx))),
                    ))
            }
        }
    }
}

impl Render for JoinView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.step.clone() {
            _ if self.denied => self.denied_view(cx),
            None => self.choose_way(cx),
            Some(step) => self.progress(&step, cx),
        };
        div()
            .id("join")
            .key_context("Dialog")
            .on_action(cx.listener(|this, _: &Back, _, cx| this.cancel(cx)))
            .size_full()
            .child(centred("join-page", content, window))
    }
}
