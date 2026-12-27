//! The list: which rows are shown, which are selected, and the keys that move
//! between them.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::scroll::ScrollableElement as _;
use voult_core::ItemId;
use voult_core::items::PASSWORD;
use voult_proto::app::{ItemRow, Reply, Request};

use super::model::{self, Index};
use super::{ItemsScreen, Then, common};
use crate::daemon::{self, Listing};
use crate::shell::Place;
use crate::theme::{self, color};
use crate::ui::{self, keys};

/// What the list was last built from.
#[derive(Default)]
pub struct Shown {
    list: Arc<voult_proto::app::List>,
    live: Index,
    trashed: Index,
    place: Option<Place>,
    query: String,
    /// Ids in the order shown, and each one's position in the list it is from.
    pub ids: Rc<Vec<ItemId>>,
    rows: Rc<Vec<usize>>,
}

impl ItemsScreen {
    pub fn trash_place(&self) -> bool {
        self.shown.place == Some(Place::Trash)
    }

    /// Recomputes the rows if the list, the place or the search changed, and
    /// drops selected items that are no longer there.
    pub fn refilter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = daemon::session(cx);
        let (list, ready) = {
            let session = session.read(cx);
            (session.list.clone(), session.listing == Listing::Ready)
        };
        let place = self.nav.read(cx).place;
        let query = self.search.read(cx).value().to_string();
        let new_list = !Arc::ptr_eq(&list, &self.shown.list);
        let moved = self.shown.place != Some(place);
        if !new_list && !moved && query == self.shown.query {
            return;
        }
        let start = Instant::now();
        if new_list {
            self.shown.live = Index::new(&list.items);
            self.shown.trashed = Index::new(&list.trash);
            self.shown.list = list.clone();
        }
        let trash = place == Place::Trash;
        let (rows, index) = match trash {
            true => (&list.trash, &self.shown.trashed),
            false => (&list.items, &self.shown.live),
        };
        let found = index.search(&query, |i| match place {
            Place::Folder(id) => rows[i].folder == Some(id),
            Place::Unfiled => rows[i].folder.is_none(),
            _ => true,
        });
        crate::LOG.debug(
            format_args!(
                "filtered {} of {} rows in {} us",
                found.len(),
                rows.len(),
                start.elapsed().as_micros()
            ),
            logger::Metadata::new(),
        );
        self.shown.ids = Rc::new(found.iter().map(|&i| rows[i].id).collect());
        self.shown.rows = Rc::new(found);
        // A new item that the search or the folder hides: show it all the same.
        let hidden = self
            .coming
            .filter(|id| self.reveal && ready && !self.shown.ids.contains(id))
            .and_then(|id| rows.iter().find(|r| r.id == id));
        let elsewhere = hidden.map(|row| row.folder.map_or(Place::All, Place::Folder));
        let narrowed = moved || query != self.shown.query;
        // Going somewhere else shows its list, unless an item is on its way.
        if moved && self.coming.is_none() {
            self.open = false;
        }
        self.shown.place = Some(place);
        self.shown.query = query;
        if let Some(there) = elsewhere {
            // Once. Both changes come back here.
            self.reveal = false;
            self.search
                .update(cx, |search, cx| search.set_value("", window, cx));
            self.nav.update(cx, |nav, cx| nav.go(there, cx));
            return;
        }
        if narrowed {
            // Nothing that is out of sight stays selected.
            let ids = self.shown.ids.clone();
            self.selected.retain(|id| ids.contains(id));
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        } else if ready {
            // Trashed, restored or removed, here or on another computer.
            let there: std::collections::HashSet<ItemId> = rows.iter().map(|r| r.id).collect();
            let coming = self.coming;
            self.selected
                .retain(|id| there.contains(id) || Some(*id) == coming);
            // Arrived, even if the search hides it: stop waiting for it.
            if self.shown.ids.iter().all(|&id| Some(id) != coming)
                && coming.is_some_and(|id| there.contains(&id))
            {
                self.coming = None;
            }
        }
        if let Some(coming) = self.coming
            && let Some(ix) = self.shown.ids.iter().position(|&id| id == coming)
        {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
            self.coming = None;
        }
        if self.cursor.is_some_and(|c| !self.selected.contains(&c)) {
            self.cursor = self.selected.last().copied();
        }
        self.show_selected(window, cx);
    }

    fn cursor_index(&self) -> Option<usize> {
        let cursor = self.cursor?;
        self.shown.ids.iter().position(|&id| id == cursor)
    }

    /// Selects only `item`, as a click or an arrow key does.
    pub fn select(&mut self, item: ItemId, window: &mut Window, cx: &mut Context<Self>) {
        if self.cursor != Some(item) || self.selected.len() != 1 {
            if self.keep_edits(Then::Show(item), window, cx) {
                return;
            }
            self.close_editor(cx);
        }
        self.selected = vec![item];
        self.cursor = Some(item);
        self.anchor = Some(item);
        self.show_selected(window, cx);
        if let Some(ix) = self.cursor_index() {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
    }

    /// Selects from the anchor to `item` (Shift).
    fn extend(&mut self, item: ItemId, window: &mut Window, cx: &mut Context<Self>) {
        if self.keep_edits(Then::Show(item), window, cx) {
            return;
        }
        self.close_editor(cx);
        let anchor = self.anchor.unwrap_or(item);
        self.selected = model::range(&self.shown.ids, anchor, item);
        self.anchor = Some(anchor);
        self.cursor = Some(item);
        self.show_selected(window, cx);
        if let Some(ix) = self.cursor_index() {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
    }

    /// Adds or removes one row (Ctrl).
    fn toggle(&mut self, item: ItemId, window: &mut Window, cx: &mut Context<Self>) {
        if self.keep_edits(Then::Show(item), window, cx) {
            return;
        }
        self.close_editor(cx);
        match self.selected.iter().position(|&id| id == item) {
            Some(at) => {
                self.selected.remove(at);
            }
            None => self.selected.push(item),
        }
        self.cursor = Some(item);
        self.anchor = Some(item);
        self.show_selected(window, cx);
    }

    fn step(&mut self, by: isize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.shown.ids.len();
        if count == 0 {
            return;
        }
        let at = match self.cursor_index() {
            Some(at) => at.saturating_add_signed(by).min(count - 1),
            None if by < 0 => count - 1,
            None => 0,
        };
        let item = self.shown.ids[at];
        match extend {
            true => self.extend(item, window, cx),
            false => self.select(item, window, cx),
        }
    }

    /// Down or Enter in the search field: into the results.
    pub fn focus_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refilter(window, cx);
        self.list.focus(window, cx);
        if self.cursor_index().is_none() {
            self.step(1, false, window, cx);
        }
        cx.notify();
    }

    /// What can be done with a row without opening it. On the row under the
    /// pointer and on the one the keyboard is on.
    fn row_actions(&self, row: &ItemRow, cx: &mut Context<Self>) -> Div {
        let item = row.id;
        let title = ui::short_name(&row.title);
        let id = |what: &str| SharedString::from(format!("row-{what}"));
        let name = row.username.clone();
        div()
            .flex()
            .flex_none()
            .gap(theme::at(2.))
            .when(!name.is_empty(), |d| {
                d.child(
                    ui::icon_button(id("username"), "user", "Copy username")
                        .name(format!("Copy username of {title}"))
                        .on_click(move |_, _, cx| common::copy_plain(cx, name.clone())),
                )
            })
            .when(row.has_password, |d| {
                d.child(
                    ui::icon_button(id("password"), "key", "Copy password")
                        .name(format!("Copy password of {title}"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            let request = Request::Reveal {
                                item,
                                field: PASSWORD.into(),
                                version: 0,
                            };
                            common::act(cx, request, |reply, cx| {
                                if let Reply::Secret(secret) = reply {
                                    ui::copy_secret(cx, secret);
                                }
                            });
                        })),
                )
            })
            .children(
                row.urls
                    .first()
                    .and_then(|u| model::web_address(u))
                    .map(|url| {
                        ui::icon_button(id("open"), "external-link", "Open website")
                            .name(format!("Open website of {title}"))
                            .on_click(move |_, _, cx| cx.open_url(&url))
                    }),
            )
    }

    /// `focused`: the list has focus. `keyboard`: and keys are what is in use.
    /// `wide`: there is room for the folder and the date.
    fn row(
        &self,
        ix: usize,
        focused: bool,
        keyboard: bool,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let rows: &[ItemRow] = match self.trash_place() {
            true => &self.shown.list.trash,
            false => &self.shown.list.items,
        };
        let row = rows.get(*self.shown.rows.get(ix)?)?;
        let item = row.id;
        let selected = self.selected.contains(&item);
        let title = model::one_line(&row.title);
        let subtitle = model::one_line(&model::subtitle(row));
        let mut name = format!("{title}, {subtitle}");
        if row.two_versions {
            name.push_str(", two versions");
        }
        let cursor = self.cursor == Some(item);
        let icon = daemon::session(cx).read(cx).icon(row);
        let quiet = color(match selected {
            true => theme::MUTED_ON_VIOLET,
            false => theme::MUTED,
        });
        // Several selected rows are acted on together, from the bar below.
        let acts = !self.trash_place()
            && self.selected.len() < 2
            && (self.hovered == Some(item) || (focused && cursor && keyboard));
        let in_folder = matches!(self.shown.place, Some(Place::Folder(_) | Place::Unfiled));
        let cell = |width: f32| {
            div()
                .flex_none()
                .w(theme::at(width))
                .truncate()
                .text_size(theme::SMALL)
                .text_color(quiet)
        };
        let element = div()
            .id(("row", ix))
            .relative()
            .flex()
            .items_center()
            .gap(theme::at(14.))
            .w_full()
            .h_full()
            .px(theme::at(12.))
            .rounded(theme::at(10.))
            .cursor_pointer()
            .map(|d| match selected {
                // A hover style in both cases, see `ui::nav_row`.
                true => d
                    .bg(color(theme::VIOLET))
                    .hover(|s| s.bg(color(theme::VIOLET))),
                false => d.hover(|s| s.bg(color(theme::LIFT))),
            })
            .child(ui::item_tile(&title, icon, 38.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(title),
                            )
                            .when(row.two_versions, |d| {
                                d.child(
                                    ui::icon("triangle-alert", color(theme::WARN))
                                        .size(theme::at(15.)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(theme::SMALL)
                            .text_color(quiet)
                            .child(subtitle),
                    ),
            )
            .when(wide && !in_folder, |d| {
                d.child(cell(190.).child(model::one_line(&common::folder_name(cx, row.folder))))
            })
            // The actions take the date's place, so nothing moves.
            .when(wide || acts, |d| {
                d.child(match acts {
                    true => div()
                        .flex()
                        .flex_none()
                        .justify_end()
                        .when(wide, |d| d.w(theme::at(120.)))
                        .child(self.row_actions(row, cx)),
                    false => cell(120.).text_right().child(ui::ago(row.modified_ms)),
                })
            })
            // Drawn over the row, so that the keyboard's place among several
            // selected rows stays visible.
            .when(focused && cursor && keyboard, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(theme::at(10.))
                        .border_2()
                        .border_color(color(theme::RING)),
                )
            })
            .role(Role::ListBoxOption)
            .aria_label(name)
            .aria_selected(selected)
            .aria_position_in_set(ix)
            .when(focused && cursor, |d| d.aria_active_descendant())
            .on_hover(cx.listener(move |this, over, _, cx| {
                let now = match over {
                    true => Some(item),
                    false => this.hovered.filter(|h| *h != item),
                };
                if this.hovered != now {
                    this.hovered = now;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.list.focus(window, cx);
                if event.modifiers().shift {
                    this.extend(item, window, cx);
                } else if event.modifiers().control {
                    this.toggle(item, window, cx);
                } else {
                    this.select(item, window, cx);
                    if this.selected == [item] {
                        this.open = true;
                        if theme::narrow(window) {
                            this.pane.focus(window, cx);
                        }
                        cx.notify();
                    }
                }
            }));
        Some(
            div()
                .w_full()
                .h(theme::ROW)
                .py(theme::at(1.))
                .child(element),
        )
    }

    fn rows(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let session = daemon::session(cx);
        match &session.read(cx).listing {
            Listing::Loading => return ui::empty("Loading\u{2026}", "").into_any_element(),
            Listing::Failed(why) => {
                return ui::empty("Your items did not load", why.clone())
                    .child(
                        ui::button("reload", "Try again")
                            .on_click(move |_, _, cx| session.update(cx, |s, cx| s.load_list(cx))),
                    )
                    .into_any_element();
            }
            Listing::Ready => {}
        }
        let count = self.shown.ids.len();
        if count == 0 {
            let searched = !self.shown.query.trim().is_empty();
            let (picture, title, body) = match self.shown.place {
                _ if searched => (
                    "search",
                    "No matches",
                    "Search looks at names, usernames and addresses.",
                ),
                Some(Place::Trash) => (
                    "trash",
                    "Trash is empty",
                    "What you move here can be restored until you delete it for good.",
                ),
                Some(Place::Folder(_)) => (
                    "folder",
                    "This folder is empty",
                    "New items made here start in it.",
                ),
                _ => (
                    "key",
                    "Your vault is ready for its first login",
                    "Add one here, or bring what you have from your browser: Settings, Vault, \
                     Import.",
                ),
            };
            let nothing = ui::empty_with(picture, title, body);
            let add = !searched && !self.trash_place();
            return nothing
                .when(add, |d| {
                    d.child(
                        div().pt_4().child(
                            ui::button("first-item", "New item").icon("plus").on_click(
                                cx.listener(|this, _, window, cx| this.new_item(window, cx)),
                            ),
                        ),
                    )
                })
                .into_any_element();
        }
        let wide = !theme::narrow(window) && !self.sheet_open();
        let focused = self.list.is_focused(window);
        uniform_list(
            "rows",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let keyboard = window.last_input_was_keyboard();
                range
                    .filter_map(|ix| this.row(ix, focused, keyboard, wide, cx))
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full()
        .into_any_element()
    }

    /// Where the user is, the search, and what they can add. It stays above an
    /// open item, so the next search is always one click away.
    pub fn header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tight = theme::tight(window);
        let name: SharedString = match self.shown.place {
            Some(Place::Trash) => "Trash".into(),
            Some(Place::Unfiled) => "Unfiled".into(),
            Some(Place::Folder(id)) => common::folder_name(cx, Some(id)).into(),
            _ => "All items".into(),
        };
        let search = div()
            .when(tight, |d| d.w_full())
            .when(!tight, |d| d.w(theme::at(300.)).flex_none())
            // Down moves into the results.
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "down" {
                    cx.stop_propagation();
                    this.focus_list(window, cx);
                }
            }))
            .child(
                ui::input(&self.search)
                    .aria_label("Search")
                    .prefix(ui::icon("search", color(theme::MUTED)))
                    .cleanable(true),
            );
        let new = (!self.trash_place()).then(|| {
            match tight {
                true => ui::icon_button("new-item", "plus", "New item"),
                false => ui::button("new-item", "New item").icon("plus"),
            }
            .on_click(cx.listener(|this, _, window, cx| this.new_item(window, cx)))
        });
        let title = ui::heading(name).flex_1().min_w_0();
        let bar = div().flex_none().px(theme::at(20.));
        match tight {
            true => bar
                .px(theme::at(12.))
                .py(theme::at(10.))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(title.text_size(theme::SECTION))
                        .children(new),
                )
                .child(search),
            false => bar
                .flex()
                .items_center()
                .gap_3()
                .h(theme::HEADER)
                .child(title)
                .child(search)
                .children(new),
        }
    }

    pub fn column(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        macro_rules! on {
            ($el:ident, $action:ident, $f:expr) => {
                $el = $el.on_action(
                    cx.listener(move |this, _: &keys::$action, window, cx| $f(this, window, cx)),
                );
            };
        }
        let mut rows = div()
            .id("item-list")
            .key_context("ItemList")
            .track_focus(&self.list)
            .role(Role::ListBox)
            .aria_label("Items")
            .aria_size_of_set(self.shown.ids.len())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px(theme::at(8.))
            .rounded(theme::PANE_RADIUS)
            .border_2()
            .border_color(transparent_black())
            // With no row to mark, the list itself shows where focus is.
            .when(self.cursor.is_none(), |d| {
                d.focus_visible(|s| s.border_color(color(theme::RING)))
            });
        on!(rows, SelectPrevious, |t: &mut Self, w, cx| t
            .step(-1, false, w, cx));
        on!(rows, SelectNext, |t: &mut Self, w, cx| t
            .step(1, false, w, cx));
        on!(rows, ExtendPrevious, |t: &mut Self, w, cx| t
            .step(-1, true, w, cx));
        on!(rows, ExtendNext, |t: &mut Self, w, cx| t
            .step(1, true, w, cx));
        on!(rows, SelectFirst, |t: &mut Self, w, cx| t.step(
            isize::MIN,
            false,
            w,
            cx
        ));
        on!(rows, SelectLast, |t: &mut Self, w, cx| t.step(
            isize::MAX,
            false,
            w,
            cx
        ));
        on!(rows, Open, |t: &mut Self, w, cx| t.open(w, cx));
        on!(rows, TrashSelected, |t: &mut Self, w, cx| t
            .remove_selected(w, cx));
        on!(
            rows,
            SelectAllRows,
            |t: &mut Self, w: &mut Window, cx: &mut Context<Self>| {
                if !t.keep_edits(Then::Close, w, cx) {
                    t.close_editor(cx);
                    t.selected = t.shown.ids.to_vec();
                    t.cursor = t.selected.first().copied();
                    t.anchor = t.cursor;
                    t.show_selected(w, cx);
                }
            }
        );
        let rows = rows.child(self.rows(window, cx));
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(rows)
            .vertical_scrollbar(&self.scroll)
    }
}
