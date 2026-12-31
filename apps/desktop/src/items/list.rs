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
use crate::programs;
use crate::shell::Place;
use crate::theme::{self, color};
use crate::ui::{self, keys};

// A row's measures, shared with the names of the columns above it.
const INSET: f32 = 12.;
const TILE: f32 = 38.;
const GAP: f32 = 14.;
const FOLDER: f32 = 190.;
const CHANGED: f32 = 120.;

/// What the rows of one frame share.
#[derive(Clone, Copy)]
struct Look {
    /// The list itself has focus.
    focused: bool,
    /// Focus is in the list, a row's button included, and keys are what is in
    /// use.
    keyboard: bool,
    /// There is room for the date, and for the folder.
    wide: bool,
    folder: bool,
}

fn cell(width: f32, tone: Hsla) -> Div {
    div()
        .flex_none()
        .w(theme::at(width))
        .truncate()
        .text_size(theme::SMALL)
        .text_color(tone)
}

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
        self.show_cursor();
    }

    pub fn show_cursor(&self) {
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
        self.show_cursor();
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
        // The bar that comes with a second row may cover the one clicked.
        self.show_cursor();
    }

    fn step(&mut self, by: isize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.shown.ids.len();
        if count == 0 {
            return;
        }
        // From a row's own button: its row may stop showing it.
        self.list.focus(window, cx);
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

    /// What can be done with a row without opening it. Laid over the right of
    /// the row, on the row's own colour, under the pointer and on the row the
    /// keyboard is on.
    fn row_actions(&self, row: &ItemRow, cx: &mut Context<Self>) -> Div {
        let item = row.id;
        let title = ui::short_name(&row.title);
        let id = |what: &str| SharedString::from(format!("row-{what}"));
        let name = row.username.clone();
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(theme::at(8.))
            .flex()
            .items_center()
            .justify_end()
            .gap(theme::at(2.))
            // Wide enough to cover the date it lies on.
            .min_w(theme::at(CHANGED + 8.))
            .pl(theme::at(4.))
            .when(!name.is_empty(), |d| {
                d.child(
                    ui::icon_button(id("username"), "user", "Copy username (Ctrl+Shift+C)")
                        .name(format!("Copy username of {title}"))
                        .on_click(move |_, _, cx| common::copy_plain(cx, name.clone())),
                )
            })
            .when(row.has_password, |d| {
                d.child(
                    ui::icon_button(id("password"), "key", "Copy password (Ctrl+C)")
                        .name(format!("Copy password of {title}"))
                        .person_only()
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
                            .on_click(move |_, _, cx| programs::open_url(cx, &url))
                    }),
            )
    }

    fn row(&self, ix: usize, look: Look, cx: &mut Context<Self>) -> Option<Div> {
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
        // Built only where they show: what is merely invisible would still be
        // read out on every row. Several selected rows are acted on together,
        // from the bar below.
        let keys = cursor && look.keyboard;
        let acts =
            !self.trash_place() && self.selected.len() < 2 && (keys || self.hovered == Some(item));
        let actions = acts.then(|| {
            // Hides what it lies on, in the colour the row has under it.
            let under = color(match selected {
                true => theme::VIOLET,
                false => theme::PANE,
            });
            let over = color(match selected {
                true => theme::VIOLET,
                false => theme::LIFT,
            });
            self.row_actions(row, cx)
                .rounded(theme::RADIUS)
                .bg(under)
                .group_hover("row", move |s| s.bg(over))
        });
        let element = div()
            .id(("row", ix))
            .group("row")
            .relative()
            .flex()
            .items_center()
            .gap(theme::at(GAP))
            .w_full()
            .h_full()
            .px(theme::at(INSET))
            .rounded(theme::at(10.))
            .cursor_pointer()
            .map(|d| match selected {
                // A hover style in both cases, see `ui::nav_row`.
                true => d
                    .bg(color(theme::VIOLET))
                    .hover(|s| s.bg(color(theme::VIOLET))),
                false => d.hover(|s| s.bg(color(theme::LIFT))),
            })
            .child(ui::item_tile(&title, icon, TILE))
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
            .when(look.folder, |d| {
                d.child(
                    cell(FOLDER, quiet)
                        .child(model::one_line(&common::folder_name(cx, row.folder))),
                )
            })
            .when(look.wide, |d| {
                d.child(
                    cell(CHANGED, quiet)
                        .text_right()
                        .child(ui::ago(row.modified_ms)),
                )
            })
            .children(actions)
            // Drawn over the row, so that the keyboard's place among several
            // selected rows stays visible.
            .when(look.focused && keys, |d| {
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
            .when(look.focused && cursor, |d| d.aria_active_descendant())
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

    /// The names of the columns. It stays when the sheet narrows the list, so
    /// that no row changes its height on screen.
    fn columns(&self, look: Look) -> Div {
        let label = |text: &'static str| div().child(text);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::at(GAP))
            .h(theme::at(24.))
            // As the rows: the list's padding and theirs.
            .px(theme::at(8. + INSET))
            .mx(px(2.))
            .text_size(theme::SMALL)
            .text_color(color(theme::MUTED))
            .child(label("Name").flex_1().min_w_0().pl(theme::at(TILE + GAP)))
            .when(look.folder, |d| {
                d.child(label("Folder").flex_none().w(theme::at(FOLDER)))
            })
            .when(look.wide, |d| {
                d.child(
                    label("Changed")
                        .flex_none()
                        .w(theme::at(CHANGED))
                        .text_right(),
                )
            })
    }

    fn look(&self, window: &Window, cx: &App) -> Look {
        let wide = !theme::narrow(window) && !self.sheet_open();
        let in_folder = matches!(self.shown.place, Some(Place::Folder(_) | Place::Unfiled));
        Look {
            focused: self.list.is_focused(window),
            keyboard: self.list.contains_focused(window, cx) && window.last_input_was_keyboard(),
            wide,
            folder: wide && !in_folder,
        }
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
            return self.nothing(cx).into_any_element();
        }
        let look = self.look(window, cx);
        uniform_list(
            "rows",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|ix| this.row(ix, look, cx)).collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full()
        .into_any_element()
    }

    /// Why there is no row, and what leads on from here.
    fn nothing(&self, cx: &mut Context<Self>) -> Div {
        let searched = !self.shown.query.trim().is_empty();
        let place = self.shown.place;
        let (picture, title, body) = match place {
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
            Some(Place::Unfiled) => (
                "unfiled",
                "Nothing is unfiled",
                "Items that are in no folder show here.",
            ),
            _ => (
                "key",
                "Your vault is ready for its first login",
                "Add one here, or bring what you have from your browser: Settings, Vault, \
                 Import.",
            ),
        };
        let button = if searched {
            // What was not found here may be elsewhere.
            matches!(
                place,
                Some(Place::Folder(_) | Place::Unfiled | Place::Trash)
            )
            .then(|| {
                ui::button("search-all", "Search all items").on_click(cx.listener(
                    |this, _, _, cx| this.nav.update(cx, |nav, cx| nav.go(Place::All, cx)),
                ))
            })
        } else {
            (place != Some(Place::Trash)).then(|| {
                ui::button("first-item", "New item")
                    .icon("plus")
                    .on_click(cx.listener(|this, _, window, cx| this.new_item(window, cx)))
            })
        };
        ui::empty_with(picture, title, body)
            .children(button.map(|button| div().pt_4().child(button)))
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

    pub fn column(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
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
            // The rows move from under a pointer that rests.
            .on_scroll(cx.listener(|this, _, _, cx| {
                if this.hovered.take().is_some() {
                    cx.notify();
                }
            }))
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
        on!(
            rows,
            Open,
            |t: &mut Self, w: &mut Window, cx: &mut Context<Self>| {
                // `Enter` on a row's own button is that button's.
                match t.list.is_focused(w) {
                    true => t.open(w, cx),
                    false => cx.propagate(),
                }
            }
        );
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
        let ready = daemon::session(cx).read(cx).listing == Listing::Ready;
        let titled = ready && !self.shown.ids.is_empty() && !theme::narrow(window);
        let columns = titled.then(|| self.columns(self.look(window, cx)));
        let several = (self.selected.len() > 1).then(|| self.several(window, cx));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .children(columns)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(rows)
                    .vertical_scrollbar(&self.scroll),
            )
            .children(several)
    }
}
