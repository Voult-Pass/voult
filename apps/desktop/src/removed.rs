//! The vaults that cannot be opened: one this computer was removed from, where
//! what it still holds can be saved and it can start over, and one whose file
//! cannot be read, which can only be removed.

use gpui::*;
use voult_proto::app::Request;

use crate::daemon;
use crate::settings::common::{Closed, Opened, warning};
use crate::settings::export::ExportDialog;
use crate::settings::recovery::RecoveryDialog;
use crate::settings::remove::RemoveHere;
use crate::setup::{apart, centred, hugging, near, page, says};
use crate::theme;
use crate::ui::{self, DialogFocus};
use crate::vaults::{self, Look, Switcher};

pub struct RemovedView {
    switcher: Entity<Switcher>,
    /// The export, or "Take back control".
    dialog: Option<Opened>,
    /// "Start over?"
    confirm: Option<DialogFocus>,
    /// The safe choice, focused when the screen or the question opens.
    first: FocusHandle,
    cancel: FocusHandle,
    busy: bool,
    error: Option<SharedString>,
}

impl RemovedView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let first = cx.focus_handle();
        first.focus(window, cx);
        cx.observe(&daemon::session(cx), |_, _, cx| cx.notify())
            .detach();
        Self {
            switcher: cx.new(|cx| Switcher::new(Look::Door, true, cx)),
            dialog: None,
            confirm: None,
            first,
            cancel: cx.focus_handle(),
            busy: false,
            error: None,
        }
    }

    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm = Some(DialogFocus::open(window, cx));
        self.cancel.focus(window, cx);
        self.error = None;
        cx.notify();
    }

    fn keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(dialog) = self.confirm.take() {
            dialog.close(window, cx);
            cx.notify();
        }
    }

    /// Deletes the copy here. The daemon then reports that there is no vault,
    /// which brings back the first screen.
    fn start_over(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let reply = daemon::request(cx, Request::StartOver);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match reply {
                    Ok(_) => daemon::session(cx).update(cx, |s, cx| s.refresh(cx)),
                    Err(e) => this.error = Some(e.message.into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open<V: Render + EventEmitter<Closed>>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: fn(&mut Window, &mut Context<V>) -> V,
    ) {
        self.dialog = Some(Opened::open(|this| &mut this.dialog, window, cx, build));
        cx.notify();
    }

    fn question(&self, cx: &mut Context<Self>) -> Option<ui::Dialog> {
        let focus = self.confirm.as_ref()?;
        let this = cx.weak_entity();
        Some(
            ui::dialog(focus, "Start over?")
                .child(ui::text(
                    "This deletes every login, note and folder still held on this computer, and \
                     its sign-in to Drive or Dropbox. Your other computers are not affected. \
                     Export first if you may need any of it.",
                ))
                .children(self.error.clone().map(ui::error_line))
                .action(
                    ui::button("cancel", "Cancel")
                        .focus(&self.cancel)
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, window, cx| this.keep(window, cx))),
                )
                .action(
                    ui::button("start-over-confirm", "Delete and start over")
                        .danger()
                        .busy(self.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.start_over(cx))),
                )
                .on_dismiss(move |window, cx| {
                    let _ = this.update(cx, |this, cx| this.keep(window, cx));
                }),
        )
    }
}

impl Render for RemovedView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session = daemon::session(cx);
        // The way to the other vaults, where there are any.
        let several = session.read(cx).vaults().len() > 1;
        let status = session.read(cx).status.as_ref();
        let undone = status.is_some_and(|s| s.take_back_undone).then(|| {
            near(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(warning(
                        "\u{201c}Take back control\u{201d} was undone. Export a copy.",
                    ))
                    .child(hugging(
                        ui::button("dismiss-undone", "Dismiss")
                            .link()
                            .on_click(move |_, _, cx| {
                                session.update(cx, |s, cx| s.dismiss_take_back_undone(cx))
                            }),
                    )),
            )
        });
        let sheet = page("This computer was removed from your vault");
        // With the switcher on it the page is centred, as the lock screen is.
        let sheet = if several { sheet.landing() } else { sheet };
        let said = says(
            "Voult here can no longer open or sync it. It still holds a copy of what it had. \
             If you did not remove it, take back control with your recovery file.",
        );
        let content = sheet
            .wrap_title(theme::at(340.))
            .children(several.then(|| near(self.switcher.clone())))
            .children(undone)
            .child(near(if several { said.text_center() } else { said }))
            .child(apart(
                ui::button("export-held", "Export what it holds…")
                    .door()
                    .full()
                    .focus(&self.first)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open(window, cx, ExportDialog::new)),
                    ),
            ))
            .child(near(
                ui::button("take-back", "Take back control…")
                    .tall()
                    .full()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open(window, cx, RecoveryDialog::take_back)
                    })),
            ))
            // Only asks. The button that deletes is in the question.
            .child(near(
                ui::button("start-over", "Start over…")
                    .careful()
                    .tall()
                    .full()
                    .on_click(cx.listener(|this, _, window, cx| this.ask(window, cx))),
            ));
        div()
            .size_full()
            .child(centred("removed", content, window))
            .children(self.dialog.as_ref().map(Opened::view))
            .children(self.question(cx))
    }
}

/// A vault whose file cannot be read.
pub struct DamagedView {
    switcher: Entity<Switcher>,
    /// "Remove from this computer".
    remove: Option<Opened>,
    first: FocusHandle,
}

impl DamagedView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let first = cx.focus_handle();
        let switcher = cx.new(|cx| Switcher::new(Look::Door, true, cx));
        // The way elsewhere has the keyboard, not the button that deletes.
        if daemon::session(cx).read(cx).vaults().len() > 1 {
            let button = switcher.read(cx).button();
            button.focus(window, cx);
        } else {
            first.focus(window, cx);
        }
        cx.observe(&daemon::session(cx), |_, _, cx| cx.notify())
            .detach();
        Self {
            switcher,
            remove: None,
            first,
        }
    }
}

impl Render for DamagedView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let several = daemon::session(cx).read(cx).vaults().len() > 1;
        let name = vaults::selected_name(cx);
        let content = page("This vault cannot be read")
            // Centred, as the lock screen it stands in for.
            .landing()
            .wrap_title(theme::at(240.))
            // Which one: the switcher names it, or a line does.
            .children(several.then(|| near(self.switcher.clone())))
            .children(
                name.filter(|_| !several)
                    .map(|name| near(says(format!("Vault: {name}")).text_center())),
            )
            .child(near(
                says("Another computer or your recovery file may still have it.").text_center(),
            ))
            // Only asks. The button that deletes is in the question.
            .child(apart(
                ui::button("remove-vault", "Remove from this computer\u{2026}")
                    .careful()
                    .tall()
                    .full()
                    .focus(&self.first)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.remove = Some(Opened::open(
                            |this: &mut Self| &mut this.remove,
                            window,
                            cx,
                            RemoveHere::new,
                        ));
                        cx.notify();
                    })),
            ));
        div()
            .size_full()
            .child(centred("damaged", content, window))
            .children(self.remove.as_ref().map(Opened::view))
    }
}
