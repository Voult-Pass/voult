//! Creating a vault, steps 2 and 3: the recovery file, then what else to do.

use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::*;

use super::{Setup, Sheet, apart, back_button, near, page, says};
use crate::daemon;
use crate::settings::common::{provider_name, warning};
use crate::theme::{self, color};
use crate::ui;

impl Setup {
    pub(super) fn save_view(&self, saved: Option<&PathBuf>, cx: &mut Context<Self>) -> Sheet {
        let busy = self.busy;
        // The storm's colours mark the next thing to do: first saving, then
        // going on. Neither button moves when they change hands.
        let save = ui::button(
            "save",
            match saved {
                Some(_) => "Save another copy…",
                None => "Save recovery file…",
            },
        )
        .tall()
        .full()
        .busy(busy)
        .focus(&self.first)
        .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        page("Save your recovery file")
            .way_out(
                back_button()
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
            )
            .step(2)
            .child(near(ui::text(
                "It opens your vault if you forget your password. Keep it somewhere safe, or \
                 print it and keep the file too.",
            )))
            .child(near(says(
                "If you lose every computer and never connected Drive or Dropbox, your \
                 passwords cannot be brought back.",
            )))
            .child(near(warning(
                "Do not keep it in the Drive or Dropbox you sync with: together they open your \
                 vault.",
            )))
            .child(apart(if saved.is_some() { save } else { save.door() }))
            .children(saved.map(|path| {
                near(
                    div()
                        .flex()
                        .gap_2()
                        .p_3()
                        .rounded(theme::RADIUS)
                        .bg(color(theme::WELL))
                        .child(div().pt_0p5().child(ui::icon("check", color(theme::RING))))
                        .child(
                            ui::text(format!("Saved and checked: {}", path.display()))
                                .flex_1()
                                .min_w_0(),
                        ),
                )
            }))
            .children(self.error.clone().map(|e| near(ui::error_line(e))))
            .child(near(
                ui::button("continue", "Continue")
                    .map(|b| match saved {
                        Some(_) => b.door(),
                        None => b.tall(),
                    })
                    .full()
                    .disabled(saved.is_none())
                    .busy(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.commit(window, cx))),
            ))
            .child(near(
                says("Nothing is saved on this computer until you press Continue.")
                    .text_size(theme::SMALL),
            ))
    }

    pub(super) fn done_view(&self, cx: &mut Context<Self>) -> Sheet {
        let session = daemon::session(cx);
        let mailbox = session
            .read(cx)
            .status
            .as_ref()
            .and_then(|s| s.sync.mailbox);
        let part = |title: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(ui::text(title).font_weight(FontWeight::SEMIBOLD))
        };
        let backup = part("Back up and sync");
        let backup = match mailbox {
            Some(provider) => {
                backup.child(says(format!("Connected to {}.", provider_name(provider))))
            }
            None => backup
                .child(says(
                    "Use your own Drive or Dropbox. It only gets encrypted data.",
                ))
                .child(self.mailbox.clone()),
        };
        page("Your vault is ready")
            .step(3)
            .child(near(says(
                "Two things you can do now, or later in Settings.",
            )))
            .child(apart(backup))
            // Two separate offers: a wider step between them than within.
            .child(
                div().mt(theme::at(12.)).child(
                    part("Fill passwords in your browser")
                        .child(says(
                            "Add the Voult extension to Chrome. It asks you here before it can see \
                         anything.",
                        ))
                        .children(crate::sandboxed::warning().map(warning)),
                ),
            )
            .child(
                div().mt(theme::at(12.)).child(
                    ui::button("open", "Open Voult")
                        .door()
                        .full()
                        .focus(&self.first)
                        .on_click(cx.listener(|this, _, _, cx| this.finish(cx))),
                ),
            )
    }
}
