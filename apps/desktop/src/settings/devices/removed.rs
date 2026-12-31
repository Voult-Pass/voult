//! What is left to do once a computer has been removed (plan 7.4).

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use voult_proto::app::{ItemRow, Provider};

use super::super::common::{Opened, actions, muted, page, warning};
use super::super::recovery::RecoveryDialog;
use super::{DevicesEvent, DevicesScreen};
use crate::daemon;
use crate::programs;
use crate::theme::{self, color};
use crate::ui;
use crate::ui::keys::{Open, SelectFirst, SelectLast, SelectNext, SelectPrevious};

/// Where the password can be changed: only web addresses are opened.
fn address(row: &ItemRow) -> Option<String> {
    let url = row.urls.first();
    url.filter(|u| u.starts_with("https://") || u.starts_with("http://"))
        .cloned()
}

impl DevicesScreen {
    /// Moves the keyboard's row among `count` of them.
    fn move_to(&mut self, ix: usize, count: usize, cx: &mut Context<Self>) {
        self.selected = ix.min(count.saturating_sub(1));
        self.readable_scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Plan 7.4: what the removed computer could read, and what to do about it.
    pub(super) fn after_removal(
        &mut self,
        name: &str,
        added_ms: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if std::mem::take(&mut self.grab) {
            self.readable.focus(window, cx);
        }
        let session = daemon::session(cx);
        let session = session.read(cx);
        let status = session.status.as_ref();
        let mailbox = status.and_then(|s| s.sync.mailbox);
        // Lost, the banner above says so. Else a file made while the computer
        // was a member is one it may have seen.
        let lost = status.is_some_and(|s| s.recovery_file_lost);
        let made_then = status
            .and_then(|s| s.recovery_made_ms)
            .is_some_and(|made| made >= added_ms);
        let list = session.list.clone();
        // What is in the trash was readable too.
        let logins: Arc<[ItemRow]> = list
            .items
            .iter()
            .chain(&list.trash)
            .filter(|row| row.has_password)
            .cloned()
            .collect();
        let count = logins.len();
        let change = match count {
            0 => "It had no passwords to read.".into(),
            1 => "Change this password.".into(),
            n => format!("Change these {n} passwords."),
        };
        let selected = self.selected.min(count.saturating_sub(1));
        let marked = self.readable.is_focused(window) && window.last_input_was_keyboard();
        // In a small window the long button is its icon alone.
        let tight = theme::tight(window);
        // As many rows as leave room for the words around them; the page
        // scrolls when even that is too much.
        let height = window.viewport_size().height / window.rem_size();
        let shown = count.min(match height {
            h if h > 46. => 6,
            h if h > 36. => 4,
            _ => 3,
        });
        // Enter goes where the password is changed, else to the login here.
        let chosen = logins.get(selected).map(|row| (row.id, address(row)));
        let this = cx.weak_entity();
        let rows = uniform_list("readable", count, move |range, _, cx| {
            range
                .map(|ix| {
                    let row = &logins[ix];
                    let here = marked && ix == selected;
                    let fill = if here { theme::VIOLET } else { theme::LIFT };
                    let detail = muted(row.username.clone())
                        .text_size(theme::SMALL)
                        .truncate()
                        .when(here, |d| d.text_color(color(theme::MUTED_ON_VIOLET)));
                    // Two logins may share a title or a username.
                    div()
                        .id(("readable-row", ix))
                        .flex()
                        .items_center()
                        .gap_3()
                        .w_full()
                        .h(theme::ROW)
                        .px_3()
                        .rounded(theme::RADIUS)
                        .when(here, |d| d.bg(color(fill)))
                        // In both states: GPUI bug, see `ui::nav_row`.
                        .hover(move |s| s.bg(color(fill)))
                        .child(ui::item_tile(
                            &row.title,
                            daemon::session(cx).read(cx).icon(row),
                            38.,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    ui::text(row.title.clone())
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM),
                                )
                                .child(detail),
                        )
                        .child({
                            let (this, id) = (this.clone(), row.id);
                            ui::button(("show", ix), "Open")
                                .name(format!("Open {}", row.title))
                                .ghost()
                                .on_click(move |_, _, cx| {
                                    let _ =
                                        this.update(cx, |_, cx| cx.emit(DevicesEvent::Show(id)));
                                })
                        })
                        .children(address(row).map(|url| {
                            let name = format!("Change password for {}", row.title);
                            let change = match tight {
                                true => ui::icon_button(("open", ix), "external-link", name),
                                false => ui::button(("open", ix), "Change password")
                                    .name(name)
                                    .link()
                                    .icon("external-link"),
                            };
                            change.on_click(move |_, _, cx| programs::open_url(cx, &url))
                        }))
                })
                .collect()
        })
        .track_scroll(&self.readable_scroll)
        .size_full();
        let rows = div()
            .id("readable-list")
            .role(Role::List)
            .aria_label("Passwords to change")
            .key_context("ItemList")
            .track_focus(&self.readable)
            .on_action(cx.listener(move |this, _: &SelectNext, _, cx| {
                this.move_to(this.selected + 1, count, cx)
            }))
            .on_action(cx.listener(move |this, _: &SelectPrevious, _, cx| {
                this.move_to(this.selected.saturating_sub(1), count, cx)
            }))
            .on_action(cx.listener(move |this, _: &SelectFirst, _, cx| this.move_to(0, count, cx)))
            .on_action(
                cx.listener(move |this, _: &SelectLast, _, cx| this.move_to(count, count, cx)),
            )
            .on_action(cx.listener(move |_, _: &Open, _, cx| match &chosen {
                Some((_, Some(url))) => programs::open_url(cx, url),
                Some((id, None)) => cx.emit(DevicesEvent::Show(*id)),
                None => {}
            }))
            // Out by the rows' padding, so that the tiles stand under the title.
            .mx(theme::at(-12.))
            .h(theme::at(60. * shown as f32))
            .child(rows);
        let signed_in = mailbox.filter(|p| *p != Provider::Folder).map(|p| {
            let (name, account) = match p {
                Provider::Dropbox => ("Dropbox", "your Dropbox account"),
                _ => ("Google Drive", "your Google account"),
            };
            warning(format!(
                "It may still be signed in to {name}. To stop that, remove Voult's access in \
                 {account}. That signs out every computer, this one too, so connect each one \
                 again in Settings."
            ))
        });
        let mut parts = vec![
            div()
                .flex()
                .flex_col()
                .gap_1()
                .pb_5()
                .child(ui::heading(format!("{name} was removed")))
                .child(muted(format!(
                    "It gets nothing new, but keeps what it had. {change}"
                ))),
            div().pb_4().child(rows),
        ];
        parts.extend(signed_in.map(|warning| warning.pb_3()));
        parts.push(div().pb_3().child(muted(
            "If it was unlocked, or someone knew your master password, change that as well.",
        )));
        if !lost {
            parts.push(match made_then {
                true => warning(format!(
                    "Your recovery file was made while {name} was in your vault. If it could \
                     have seen the file, make a new one."
                ))
                .pb_3(),
                false => div().pb_3().child(muted(
                    "If your recovery file was saved or opened on it, make a new one.",
                )),
            });
        }
        parts.push(
            actions()
                .justify_end()
                .pt_3()
                .child(
                    ui::button("replace", "Replace recovery file…").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.replace = Some(Opened::open(
                                |this: &mut Self| &mut this.replace,
                                window,
                                cx,
                                RecoveryDialog::replace,
                            ));
                            cx.notify();
                        },
                    )),
                )
                .child(ui::button("done", "Done").primary().on_click(cx.listener(
                    |this, _, _, cx| {
                        this.removed = None;
                        cx.notify();
                    },
                ))),
        );
        page("removed", parts, &mut self.follow, window, cx)
    }
}
