//! "Two versions" and the history of each field.

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use voult_core::items;
use voult_proto::app::{ItemView, Version};

use super::{Detail, group, muted, part, single, well};
use crate::items::common::when;
use crate::theme::{self, color};
use crate::ui;

/// Fields with a history worth showing, and whether their old values can be read.
const HISTORY: [(&str, &str, bool); 7] = [
    (items::PASSWORD, "Password", true),
    (items::USERNAME, "Username", true),
    (items::TITLE, "Name", true),
    (items::NOTES, "Notes", true),
    (items::URLS, "Websites", false),
    (items::SSO, "Sign-ins", false),
    (items::FOLDER, "Folder", false),
];

impl Detail {
    /// Stands where the password would: two blocks alike, to compare.
    pub(super) fn two_versions(
        &self,
        view: &ItemView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let versions = view.history.get(items::PASSWORD);
        let mut block = div()
            .flex()
            .flex_col()
            .gap(theme::at(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::at(8.))
                    .child(ui::icon("triangle-alert", color(theme::WARN)))
                    .child(
                        ui::text("Two versions of this password")
                            .flex_1()
                            .min_w_0()
                            .text_size(theme::SECTION)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color(theme::WARN)),
                    ),
            )
            .child(
                muted(
                    "It was changed on two computers before they could sync. \
                     Keep the one that works.",
                )
                .mb(theme::at(4.)),
            );
        for version in std::iter::once(0).chain(view.password_rivals.iter().copied()) {
            let Some(saved) = versions.and_then(|v| v.get(version as usize)) else {
                continue;
            };
            let device = ui::short_name(&saved.device_name);
            let of = format!("version from {device}");
            let choose = ui::button(("use", version as usize), "Use this one")
                .name(format!("Use this one, {of}"))
                .on_click(cx.listener(move |this, event, window, cx| {
                    if single(event) {
                        this.use_version(items::PASSWORD, version, window, cx)
                    }
                }));
            let head = div()
                .flex()
                .items_center()
                .gap(theme::at(2.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(ui::text(device).truncate().font_weight(FontWeight::MEDIUM))
                        .child(muted(format!("Saved {}", when(saved.created_ms)))),
                )
                .child(self.eye(items::PASSWORD, version, &of, cx))
                .child(
                    // Its glyph in the column of the others further down.
                    div().mr(theme::at(-8.)).child(self.copy_icon(
                        items::PASSWORD,
                        version,
                        &of,
                        cx,
                    )),
                );
            block = block.child(
                well()
                    .child(head)
                    .child(self.secret(items::PASSWORD, version, window, cx))
                    .child(div().flex().child(choose)),
            );
        }
        block
    }

    pub(super) fn history_parts(
        &self,
        view: &ItemView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let title = match view.row.title.is_empty() {
            true => "Untitled".into(),
            false => ui::short_name(&view.row.title),
        };
        let mut parts = vec![
            div().child(
                ui::text(format!("History of {title}"))
                    .text_size(theme::SECTION)
                    .font_weight(FontWeight::SEMIBOLD),
            ),
        ];
        for (name, label, readable) in HISTORY {
            let Some(versions) = view.history.get(name).filter(|v| v.len() > 1) else {
                continue;
            };
            let lines = versions
                .iter()
                .enumerate()
                .map(|(version, saved)| {
                    let version = version as u32;
                    self.old(view, name, label, readable, version, saved, window, cx)
                })
                .collect();
            parts.push(part(group(label, lines)));
        }
        if parts.len() == 1 {
            parts.push(part(muted("Nothing has been changed yet.")));
        }
        parts
    }

    /// One saved value of a field: when and where, what can be done with it,
    /// and under that the value once revealed.
    #[expect(clippy::too_many_arguments)]
    fn old(
        &self,
        view: &ItemView,
        name: &'static str,
        label: &str,
        readable: bool,
        version: u32,
        saved: &Version,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let of = format!("{} {}", label.to_lowercase(), version + 1);
        let shown = self.revealed.contains_key(&(name, version));
        let eye = readable.then(|| self.eye(name, version, &of, cx));
        let copy = (name == items::PASSWORD).then(|| self.copy_icon(name, version, &of, cx));
        let restore = (version > 0 && !view.trashed).then(|| {
            ui::button(
                SharedString::from(format!("back-{name}-{version}")),
                "Restore",
            )
            .name(format!("Restore {of}"))
            .on_click(cx.listener(move |this, event, window, cx| {
                if single(event) {
                    this.use_version(name, version, window, cx)
                }
            }))
        });
        let device = ui::short_name(&saved.device_name);
        let where_from = match version {
            0 => format!("Current, on {device}"),
            _ => format!("on {device}"),
        };
        let value = shown.then(|| match name {
            items::PASSWORD => self.secret(name, version, window, cx),
            _ => self.prose(name, version),
        });
        div()
            .flex()
            .flex_col()
            .py(theme::at(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme::at(2.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(theme::at(190.))
                            .child(ui::text(format!("Saved {}", when(saved.created_ms))))
                            .child(muted(where_from).truncate()),
                    )
                    .children(eye)
                    .children(copy)
                    .children(restore.map(|restore| div().ml(theme::at(6.)).child(restore))),
            )
            .when_some(value, |d, value| {
                d.child(
                    well()
                        .mt(theme::at(8.))
                        .pt(theme::at(10.))
                        .pb(theme::at(10.))
                        .child(value),
                )
            })
    }
}
