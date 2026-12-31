//! One item, read only: a toolbar, the item's name, the password as the centre,
//! the rest grouped by meaning, "Two versions", the duplicate hint and history.
//! A new entity per item opened, so revealed secrets never carry over.

mod secret;
mod versions;

use std::collections::HashMap;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::scroll::ScrollableElement as _;
use voult_core::ItemId;
use voult_core::items::{self, ItemType};
use voult_proto::app::{ItemRow, ItemView, Reply, Request};
use voult_proto::{Event, Text};

use super::common::{self, act};
use super::model;
use crate::daemon;
use crate::programs;
use crate::settings::common::Follow;
use crate::theme::{self, color};
use crate::ui;

const HIDE_AFTER: Duration = Duration::from_secs(30);
/// The sweep from dots to characters. Hiding takes no time at all.
const REVEAL: Duration = Duration::from_millis(120);
/// In a wide pane the sheet's content stays a column.
const COLUMN: Rems = theme::at(560.);

pub enum DetailEvent {
    /// Back to the list.
    Close,
    Edit,
    Trash,
    Restore,
    Purge,
    Merge {
        from: ItemId,
    },
}

pub struct Detail {
    pub item: ItemId,
    pub view: Option<ItemView>,
    failed: Option<SharedString>,
    pub history: bool,
    /// By field and version, each with the timer that hides it again.
    revealed: HashMap<(&'static str, u32), (Text, Task<()>)>,
    /// The Edit (or Restore, or history's Back) button, where Enter in the
    /// list lands.
    pub first: FocusHandle,
    follow: Follow,
    asked: u64,
    /// `ctrl-e` was pressed before the item had arrived.
    edit_wanted: bool,
    _subs: [Subscription; 2],
}

impl EventEmitter<DetailEvent> for Detail {}

/// The item's row in the list, and whether that is the Trash's: enough to draw
/// the top of the sheet and to copy before the item itself has arrived.
fn listed(item: ItemId, cx: &App) -> Option<(ItemRow, bool)> {
    let list = daemon::session(cx).read(cx).list.clone();
    let live = list.items.iter().map(|row| (row, false));
    let mut rows = live.chain(list.trash.iter().map(|row| (row, true)));
    let found = rows.find(|(row, _)| row.id == item);
    found.map(|(row, trashed)| (row.clone(), trashed))
}

impl Detail {
    pub fn new(item: ItemId, cx: &mut Context<Self>) -> Self {
        let session = daemon::session(cx);
        let subs = [
            cx.observe(&session, |_, _, cx| cx.notify()),
            cx.subscribe(&session, |this, _, event, cx| {
                if *event == Event::VaultChanged {
                    // Version numbers may have moved under what is shown.
                    this.revealed.clear();
                    this.load(cx);
                }
            }),
        ];
        let mut this = Self {
            item,
            view: None,
            failed: None,
            history: false,
            revealed: HashMap::new(),
            first: cx.focus_handle(),
            follow: Follow::default(),
            asked: 0,
            edit_wanted: false,
            _subs: subs,
        };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let asked = self.asked;
        let reply = daemon::request(cx, Request::Item { item: self.item });
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                match reply {
                    Ok(Reply::Item(view)) => {
                        this.view = Some(*view);
                        this.failed = None;
                        if std::mem::take(&mut this.edit_wanted) {
                            cx.emit(DetailEvent::Edit);
                        }
                    }
                    Ok(_) => return,
                    Err(error) => this.failed = Some(error.message.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the editor as soon as there is something to edit.
    pub fn edit_when_loaded(&mut self) {
        self.edit_wanted = true;
    }

    /// Fetches one secret and hands it to `then`.
    fn fetch(
        &self,
        field: &'static str,
        version: u32,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Text, &mut Context<Self>) + 'static,
    ) {
        let this = cx.weak_entity();
        let request = Request::Reveal {
            item: self.item,
            field: field.into(),
            version,
        };
        act(cx, request, move |reply, cx| {
            if let Reply::Secret(secret) = reply {
                let _ = this.update(cx, |this, cx| then(this, secret, cx));
            }
        });
    }

    fn toggle(&mut self, field: &'static str, version: u32, cx: &mut Context<Self>) {
        if self.revealed.remove(&(field, version)).is_some() {
            return cx.notify();
        }
        let loaded = self.asked;
        self.fetch(field, version, cx, move |this, secret, cx| {
            // The vault changed meanwhile: the number may name another version.
            if this.asked != loaded {
                return;
            }
            let hide = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HIDE_AFTER).await;
                let _ = this.update(cx, |this, cx| {
                    this.revealed.remove(&(field, version));
                    cx.notify();
                });
            });
            this.revealed.insert((field, version), (secret, hide));
            cx.notify();
        });
    }

    fn row(&self, cx: &App) -> Option<ItemRow> {
        match &self.view {
            Some(view) => Some(view.row.clone()),
            None => listed(self.item, cx).map(|(row, _)| row),
        }
    }

    pub fn copy_password(&mut self, cx: &mut Context<Self>) {
        if self.row(cx).is_some_and(|row| row.has_password) {
            self.copy(items::PASSWORD, 0, cx);
        }
    }

    fn copy(&mut self, field: &'static str, version: u32, cx: &mut Context<Self>) {
        self.fetch(field, version, cx, |_, secret, cx| {
            ui::copy_secret(cx, secret)
        });
    }

    pub fn copy_username(&mut self, cx: &mut Context<Self>) {
        let name = self.row(cx).map(|row| row.username);
        if let Some(name) = name.filter(|n| !n.is_empty()) {
            common::copy_plain(cx, name);
        }
    }

    fn use_version(
        &mut self,
        field: &'static str,
        version: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The button may go with the version it settles.
        self.first.focus(window, cx);
        let request = Request::UseVersion {
            item: self.item,
            field: field.into(),
            version,
        };
        act(cx, request, |_, cx| ui::toast(cx, "Saved."));
    }

    /// Dots, or the secret drawn character by character.
    fn secret(
        &self,
        field: &'static str,
        version: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        match self.revealed.get(&(field, version)) {
            Some((value, _)) => {
                let id = ElementId::NamedInteger(format!("sweep-{field}").into(), version.into());
                let reached = ui::glide(id, 1., Some(0.), REVEAL, window, cx);
                secret::view(Some(value.expose()), reached)
            }
            None => secret::view(None, 0.),
        }
    }

    /// Dots, or a revealed text that is read and not typed: notes, old names.
    fn prose(&self, field: &'static str, version: u32) -> Div {
        match self.revealed.get(&(field, version)) {
            Some((value, _)) => div().min_w_0().child(value.expose().to_string()),
            None => div()
                .text_color(color(theme::MUTED))
                .child("\u{2022}".repeat(12)),
        }
    }

    /// The eye of one secret. `of` names it for screen readers.
    fn eye(
        &self,
        field: &'static str,
        version: u32,
        of: &str,
        cx: &mut Context<Self>,
    ) -> ui::Button {
        let (word, icon) = match self.revealed.contains_key(&(field, version)) {
            true => ("Hide", "eye-off"),
            false => ("Reveal", "eye"),
        };
        let id = SharedString::from(format!("reveal-{field}-{version}"));
        ui::icon_button(id, icon, word)
            .name(format!("{word} {of}"))
            .person_only()
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(field, version, cx)))
    }

    fn copy_icon(
        &self,
        field: &'static str,
        version: u32,
        of: &str,
        cx: &mut Context<Self>,
    ) -> ui::Button {
        let id = SharedString::from(format!("copy-{field}-{version}"));
        ui::icon_button(id, "copy", "Copy")
            .name(format!("Copy {of}"))
            .person_only()
            .on_click(cx.listener(move |this, _, _, cx| this.copy(field, version, cx)))
    }

    /// The block in the middle of the sheet: a caption, its buttons on the
    /// right where they stay while the value under them grows, and the value.
    fn block(&self, field: &'static str, label: &'static str, cx: &mut Context<Self>) -> Div {
        let shown = self.revealed.contains_key(&(field, 0));
        let (word, icon) = match shown {
            true => ("Hide", "eye-off"),
            false => ("Reveal", "eye"),
        };
        let of = label.to_lowercase();
        let id = SharedString::from(format!("reveal-{field}-0"));
        let reveal = ui::button(id, word)
            .ghost()
            .icon(icon)
            .name(format!("{word} {of}"))
            .person_only()
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(field, 0, cx)));
        let copy = (field == items::PASSWORD).then(|| {
            ui::button("copy-password-0", "Copy")
                .primary()
                .icon("copy")
                .name("Copy password")
                .person_only()
                .on_click(cx.listener(|this, _, _, cx| this.copy(items::PASSWORD, 0, cx)))
        });
        well().child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme::at(4.))
                .child(muted(label).flex_1().min_w_0())
                // As wide as "Reveal", so that the button does not move away
                // from under the pointer when it turns into "Hide".
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_end()
                        .min_w(theme::at(108.))
                        .child(reveal),
                )
                .children(copy),
        )
    }

    fn toolbar(&self, trashed: bool, narrow: bool, cx: &mut Context<Self>) -> Div {
        let back = if self.history {
            Some(
                ui::button("history-back", "Back")
                    .ghost()
                    .icon("arrow-left")
                    .focus(&self.first)
                    .on_click(cx.listener(|this, _, window, cx| this.close_history(window, cx))),
            )
        } else {
            narrow.then(|| {
                ui::button("to-list", "Back to the list")
                    .ghost()
                    .icon("arrow-left")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DetailEvent::Close)))
            })
        };
        let mut actions = Vec::new();
        if !self.history {
            if trashed {
                actions.push(
                    ui::button("restore", "Restore")
                        .icon("restore")
                        .focus(&self.first)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DetailEvent::Restore))),
                );
                actions.push(
                    ui::button("purge", "Delete for good")
                        .careful()
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DetailEvent::Purge))),
                );
            } else {
                actions.push(
                    ui::button("edit", "Edit")
                        .icon("edit")
                        .focus(&self.first)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DetailEvent::Edit))),
                );
                actions.push(
                    ui::icon_button("trash-item", "trash", "Move to Trash").on_click(cx.listener(
                        |_, event, _, cx| {
                            // The next item's button appears under the pointer.
                            if single(event) {
                                cx.emit(DetailEvent::Trash);
                            }
                        },
                    )),
                );
            }
        }
        // In a small window "Back" is the way out.
        if !narrow {
            actions.push(
                ui::icon_button("close-item", "close", "Close (Esc)")
                    .name("Close item")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DetailEvent::Close))),
            );
        }
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(theme::at(4.))
            .w_full()
            .max_w(COLUMN)
            .mx_auto()
            .pt(theme::at(12.))
            .pb(theme::at(8.))
            // The arrow of a ghost button then stands over the tile.
            .pl(theme::at(10.))
            .pr(theme::at(15.))
            .children(back)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .flex_1()
                    .gap(theme::at(4.))
                    .children(actions),
            )
    }

    /// The groups under the name.
    fn body(&self, view: &ItemView, window: &mut Window, cx: &mut Context<Self>) -> Vec<Div> {
        let row = &view.row;
        let login = row.kind == ItemType::Login;
        let mut parts = Vec::new();
        let live = daemon::session(cx).read(cx).list.clone();
        let other = view.duplicate_of.filter(|_| !view.trashed);
        if let Some(other) = other.and_then(|id| live.items.iter().find(|r| r.id == id)) {
            parts.push(part(self.duplicate(other, cx)));
        }
        if login && !view.password_rivals.is_empty() {
            parts.push(part(self.two_versions(view, window, cx)));
        } else if login && row.has_password {
            let block = self.block(items::PASSWORD, "Password", cx);
            parts.push(part(block.child(self.secret(
                items::PASSWORD,
                0,
                window,
                cx,
            ))));
        }
        if login {
            let lines = self.sign_in(row);
            if !lines.is_empty() {
                parts.push(part(group("Sign in", lines)));
            }
        }
        if view.has_notes && !login {
            // A note is its notes: they are the centre.
            let block = self.block(items::NOTES, "Notes", cx);
            parts.push(part(block.child(self.prose(items::NOTES, 0))));
        } else if view.has_notes {
            let eye = self.eye(items::NOTES, 0, "notes", cx);
            let value = self.prose(items::NOTES, 0);
            parts.push(part(group(
                "Notes",
                vec![line(None, value, vec![eye.into_any_element()])],
            )));
        }
        parts.push(part(self.foot(view, cx)));
        parts
    }

    /// Username, websites and the other ways in, each with what to do with it.
    fn sign_in(&self, row: &ItemRow) -> Vec<Div> {
        let mut lines = Vec::new();
        if !row.username.is_empty() {
            let name = row.username.clone();
            let copy = ui::icon_button("copy-username", "copy", "Copy username")
                .on_click(move |_, _, cx| common::copy_plain(cx, name.clone()));
            lines.push(line(
                Some("Username".into()),
                value(&row.username),
                vec![copy.into_any_element()],
            ));
        }
        for (i, url) in row.urls.iter().enumerate() {
            let open = model::web_address(url).map(|address| {
                ui::icon_button(("open", i), "external-link", "Open website")
                    .name(format!("Open {url}"))
                    .on_click(move |_, _, cx| programs::open_url(cx, &address))
                    .into_any_element()
            });
            let address = url.clone();
            let copy = ui::icon_button(("copy-url", i), "copy", "Copy address")
                .name(format!("Copy address {url}"))
                .on_click(move |_, _, cx| common::copy_plain(cx, address.clone()));
            lines.push(line(
                Some("Website".into()),
                value(url),
                open.into_iter().chain([copy.into_any_element()]).collect(),
            ));
        }
        for (i, sso) in row.sso.iter().enumerate() {
            let account = sso.account.clone();
            let copy = (!account.is_empty()).then(|| {
                let account = account.clone();
                ui::icon_button(("copy-sso", i), "copy", "Copy account")
                    .name(format!("Copy {} account", model::provider(sso.provider)))
                    .on_click(move |_, _, cx| common::copy_plain(cx, account.clone()))
                    .into_any_element()
            });
            let account = if account.is_empty() {
                "Account not known".into()
            } else {
                account
            };
            lines.push(line(
                Some(model::sso_line(sso).into()),
                value(&account),
                copy.into_iter().collect(),
            ));
        }
        lines
    }

    /// Where it is kept, when it last changed, and the way to what it was.
    fn foot(&self, view: &ItemView, cx: &mut Context<Self>) -> Div {
        let newest = view.history.values().filter_map(|v| v.first());
        let changed = match newest.max_by_key(|v| v.created_ms) {
            Some(v) => format!(
                "Changed {} on {}",
                ui::date(v.created_ms),
                ui::short_name(&v.device_name)
            ),
            None => format!("Changed {}", ui::date(view.row.modified_ms)),
        };
        let folder = common::folder_name(cx, view.row.folder);
        let history = ui::button("history", "History")
            .icon("restore")
            .on_click(cx.listener(|this, _, window, cx| {
                this.history = true;
                this.top();
                this.first.focus(window, cx);
                cx.notify();
            }));
        div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap(theme::at(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(theme::at(200.))
                    .gap(theme::at(6.))
                    .text_size(theme::SMALL)
                    .text_color(color(theme::MUTED))
                    .child(fact("folder", format!("Folder: {folder}"), folder))
                    .child(fact("clock", changed.clone(), changed)),
            )
            .child(history)
    }

    fn duplicate(&self, other: &ItemRow, cx: &mut Context<Self>) -> Div {
        let (id, title) = (other.id, ui::short_name(&other.title));
        let merge = ui::button("merge", "Merge\u{2026}")
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(DetailEvent::Merge { from: id })));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme::at(10.))
            .child(ui::icon("triangle-alert", color(theme::WARN)))
            .child(
                ui::text(format!(
                    "Same address and username as \u{201c}{title}\u{201d}"
                ))
                .flex_1()
                .min_w(theme::at(180.))
                .text_color(color(theme::WARN)),
            )
            .child(merge)
    }

    /// A page of the sheet starts at its top.
    fn top(&self) {
        self.follow.scroll.set_offset(point(px(0.), px(0.)));
    }

    pub fn close_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history = false;
        self.top();
        self.first.focus(window, cx);
        cx.notify();
    }
}

impl Render for Detail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = theme::narrow(window);
        let view = self.view.take();
        let shown = match &view {
            Some(view) => Some((view.row.clone(), view.trashed)),
            // Drawn at once from the list: opening never says "Loading".
            None => listed(self.item, cx),
        };
        let trashed = shown.as_ref().is_some_and(|(_, trashed)| *trashed);
        let toolbar = self.toolbar(trashed, narrow, cx);
        let parts = match &view {
            Some(view) if self.history => self.history_parts(view, window, cx),
            _ => {
                let mut parts: Vec<Div> = shown
                    .iter()
                    .map(|(row, _)| div().child(header(row, cx)))
                    .collect();
                match (&view, &self.failed) {
                    (Some(view), _) => parts.extend(self.body(view, window, cx)),
                    (None, Some(why)) => parts.push(part(
                        ui::empty("This item did not load", why.clone()).flex_none(),
                    )),
                    // It is on its way.
                    (None, None) => {}
                }
                parts
            }
        };
        self.view = view;
        let parts: Vec<Div> = parts
            .into_iter()
            .map(|part| {
                part.flex_none()
                    .w_full()
                    .max_w(COLUMN)
                    .mx_auto()
                    // Room for focus rings, which scrolling would clip.
                    .px(theme::at(24.))
            })
            .collect();
        let parts = self.follow.parts(parts, window, cx);
        div().flex().flex_col().size_full().child(toolbar).child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .id("detail")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .pt(theme::at(4.))
                        .pb(theme::at(24.))
                        .overflow_y_scroll()
                        .track_scroll(&self.follow.scroll)
                        .children(parts),
                )
                .vertical_scrollbar(&self.follow.scroll),
        )
    }
}

/// The tile, the name and under it who signs in.
fn header(row: &ItemRow, cx: &App) -> Div {
    let title = match row.title.is_empty() {
        true => "Untitled".into(),
        false => model::one_line(&row.title),
    };
    let tile_title = model::one_line(&row.title);
    div()
        .flex()
        .items_center()
        .gap(theme::at(14.))
        .child(ui::item_tile(
            &tile_title,
            daemon::session(cx).read(cx).icon(row),
            48.,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    ui::text(title)
                        .text_size(theme::TITLE)
                        .line_height(relative(1.2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_clamp(2)
                        .text_ellipsis(),
                )
                .child(
                    ui::text(model::one_line(&model::subtitle(row)))
                        .truncate()
                        .text_color(color(theme::MUTED)),
                ),
        )
}

/// A group of the sheet, set off from what is above it.
fn part(child: impl IntoElement) -> Div {
    div().pt(theme::at(24.)).child(child)
}

/// The sunk block a secret lies in.
fn well() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(theme::at(10.))
        .pt(theme::at(10.))
        .pb(theme::at(14.))
        .pl(theme::at(16.))
        .pr(theme::at(10.))
        .rounded(theme::SHEET_RADIUS)
        .bg(color(theme::WELL))
}

fn muted(text: impl Into<SharedString>) -> Stateful<Div> {
    ui::text(text)
        .text_size(theme::SMALL)
        .text_color(color(theme::MUTED))
}

/// The lines of one group, under its caption, with a hairline between them.
fn group(caption: &'static str, lines: Vec<Div>) -> Div {
    let lines = lines.into_iter().enumerate().map(|(i, line)| {
        line.when(i > 0, |line| {
            line.border_t_1().border_color(color(theme::HAIRLINE))
        })
    });
    div()
        .flex()
        .flex_col()
        .child(
            ui::text(caption)
                .text_size(theme::SMALL)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .children(lines)
}

/// One value and its buttons. The buttons of all lines stand in one column, the
/// last one's glyph as far in as the edge of "Copy" in the block above.
fn line(label: Option<SharedString>, value: impl IntoElement, actions: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(theme::at(8.))
        .py(theme::at(8.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .children(label.map(muted))
                .child(value),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .gap(theme::at(2.))
                .mr(theme::at(1.))
                .children(actions),
        )
}

/// A value from the vault: two lines of it at most.
#[track_caller]
fn value(text: &str) -> impl IntoElement + use<> {
    ui::text(model::one_line(text))
        .line_clamp(2)
        .text_ellipsis()
}

/// A quiet line of the foot. `name` says what the icon shows.
fn fact(icon: &'static str, name: String, text: String) -> Div {
    div()
        .flex()
        .gap(theme::at(8.))
        .child(
            div()
                .pt(px(2.))
                .child(ui::icon(icon, color(theme::MUTED)).size(theme::at(15.))),
        )
        .child(
            div()
                .id(icon)
                .role(Role::Label)
                .aria_value(ui::shown(name))
                .flex_1()
                .min_w_0()
                .child(ui::shown(text)),
        )
}

/// False for the second click of a double click, on a button that puts
/// something else in its own place.
fn single(event: &ClickEvent) -> bool {
    event.click_count() < 2
}
