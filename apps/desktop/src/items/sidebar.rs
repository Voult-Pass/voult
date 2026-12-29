//! Folders and the other places. At the foot are the sync line, Trash and one
//! row with the vault switcher and Settings. Folders are made, renamed and removed here.

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::input::{InputEvent, InputState};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use voult_core::FolderId;
use voult_proto::app::{FolderRow, Provider, Reply, Request, SyncState, SyncStatus};

use crate::daemon::{self, Listing};
use crate::settings::Section;
use crate::settings::common::Follow;
use crate::shell::{Nav, Place};
use crate::theme::{self, color};
use crate::ui::{self, DialogFocus, DropdownMenu as _, PopupMenuItem};
use crate::vaults::{Look, Switcher};

enum Ask {
    /// A new folder, or the one being renamed.
    Name {
        folder: Option<FolderId>,
        input: Entity<InputState>,
        error: Option<SharedString>,
        _enter: Subscription,
    },
    Remove {
        folder: FolderId,
        name: String,
        items: Vec<String>,
    },
}

pub struct Sidebar {
    nav: Entity<Nav>,
    switcher: Entity<Switcher>,
    ask: Option<(DialogFocus, Ask)>,
    /// A request from the dialog is on its way.
    busy: bool,
    /// Counts dialogs, so that a late answer leaves a newer one alone.
    dialogs: u64,
    /// The folders as last seen.
    folders: Vec<FolderId>,
    follow: Follow,
    _subs: [Subscription; 2],
}

impl Sidebar {
    pub fn new(nav: Entity<Nav>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = daemon::session(cx);
        let subs = [
            cx.observe(&session, |this: &mut Self, session, cx| {
                let list = session.read(cx).list.clone();
                let now: Vec<FolderId> = list.folders.iter().map(|f| f.id).collect();
                // The open folder was removed, here or on another computer. One
                // that was never listed is new and still on its way.
                if session.read(cx).listing == Listing::Ready {
                    if let Place::Folder(open) = this.nav.read(cx).place
                        && this.folders.contains(&open)
                        && !now.contains(&open)
                    {
                        this.nav.update(cx, |nav, cx| nav.go(Place::All, cx));
                    }
                    this.folders = now;
                }
                cx.notify();
            }),
            cx.observe(&nav, |_, _, cx| cx.notify()),
        ];
        Self {
            nav,
            switcher: cx.new(|cx| Switcher::new(Look::Sidebar, true, cx)),
            ask: None,
            busy: false,
            dialogs: 0,
            folders: Vec::new(),
            follow: Follow::default(),
            _subs: subs,
        }
    }

    fn entry(
        &self,
        id: impl Into<ElementId>,
        icon: &'static str,
        label: impl Into<SharedString>,
        count: Option<usize>,
        place: Place,
        cx: &App,
    ) -> Stateful<Div> {
        let selected = self.nav.read(cx).place == place;
        let nav = self.nav.clone();
        ui::nav_row(id, icon, label, count, selected)
            .on_click(move |_, _, cx| nav.update(cx, |nav, cx| nav.go(place, cx)))
    }

    fn name_dialog(
        &mut self,
        folder: Option<FolderId>,
        current: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = DialogFocus::open(window, cx);
        let input = super::common::input(window, cx, "Folder name", current);
        let enter = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.submit(window, cx),
            InputEvent::Change => {
                if let Some((_, Ask::Name { error, .. })) = &mut this.ask
                    && error.take().is_some()
                {
                    cx.notify();
                }
            }
            _ => {}
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.ask = Some((
            focus,
            Ask::Name {
                folder,
                input,
                error: None,
                _enter: enter,
            },
        ));
        cx.notify();
    }

    fn remove_dialog(&mut self, folder: FolderId, window: &mut Window, cx: &mut Context<Self>) {
        let list = daemon::session(cx).read(cx).list.clone();
        let Some(found) = list.folders.iter().find(|f| f.id == folder) else {
            return;
        };
        let inside = list.items.iter().filter(|i| i.folder == Some(folder));
        let ask = Ask::Remove {
            folder,
            name: ui::short_name(&found.name),
            items: inside.map(|i| ui::short_name(&i.title)).collect(),
        };
        self.ask = Some((DialogFocus::open(window, cx), ask));
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((focus, _)) = self.ask.take() {
            focus.close(window, cx);
            self.busy = false;
            self.dialogs += 1;
            cx.notify();
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, ask)) = &self.ask else { return };
        if self.busy {
            return;
        }
        let (request, go) = match ask {
            Ask::Name { folder, input, .. } => {
                let name = input.read(cx).value().to_string();
                (
                    Request::SaveFolder {
                        folder: *folder,
                        name,
                    },
                    None,
                )
            }
            Ask::Remove { folder, .. } => {
                (Request::TrashFolder { folder: *folder }, Some(Place::All))
            }
        };
        self.busy = true;
        let dialog = self.dialogs;
        let reply = daemon::request(cx, request);
        cx.spawn_in(window, async move |this, cx| {
            let reply = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.dialogs != dialog {
                    // Given up on; only a refusal is still worth saying.
                    if let Err(refusal) = reply {
                        super::common::refused(cx, &refusal);
                    }
                    return;
                }
                this.busy = false;
                match reply {
                    Ok(reply) => {
                        let go = match reply {
                            Reply::Folder(id) => Some(Place::Folder(id)),
                            _ => go,
                        };
                        this.close(window, cx);
                        if let Some(place) = go {
                            this.nav.update(cx, |nav, cx| nav.go(place, cx));
                        }
                    }
                    Err(refusal) => match &mut this.ask {
                        Some((_, Ask::Name { error, .. })) => {
                            *error = Some(refusal.message.into());
                        }
                        _ => ui::toast(cx, refusal.message),
                    },
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Drawn by the shell, over the whole window.
    pub fn dialog(&self, cx: &mut Context<Self>) -> Option<ui::Dialog> {
        let (focus, ask) = self.ask.as_ref()?;
        let this = cx.weak_entity();
        let cancel = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.close(window, cx));
        };
        let dismiss = cancel.clone();
        let cancel =
            ui::button("folder-cancel", "Cancel").on_click(move |_, window, cx| cancel(window, cx));
        let yes = |label: &'static str| {
            ui::button("folder-yes", label)
                .busy(self.busy)
                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
        };
        let dialog = match ask {
            Ask::Name {
                folder,
                input,
                error,
                ..
            } => {
                let (title, label) = match folder {
                    Some(_) => ("Rename folder", "Rename"),
                    None => ("New folder", "Create folder"),
                };
                ui::dialog(focus, title)
                    .child(ui::text_field("Folder name", input))
                    .children(error.clone().map(ui::error_line))
                    .action(cancel)
                    .action(yes(label).primary())
            }
            Ask::Remove { name, items, .. } => {
                let what = match items.len() {
                    0 => "The folder is empty.".to_string(),
                    1 => "The item in it moves to Trash too:".into(),
                    n => format!("The {n} items in it move to Trash too:"),
                };
                let body = std::iter::once(what).chain(super::named(items.clone()));
                ui::dialog(
                    focus,
                    format!("Move the folder \u{201c}{name}\u{201d} to Trash?"),
                )
                .children(body.map(|line| ui::text(line).truncate()))
                .action(cancel)
                .action(yes("Move to Trash").danger())
            }
        };
        Some(dialog.on_dismiss(dismiss))
    }

    /// "…" beside the folder that is open.
    fn folder_menu(
        &self,
        folder: FolderId,
        name: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let this = cx.weak_entity();
        ui::menu_button("folder-menu", "Folder actions").dropdown_menu(move |menu, _, _| {
            let (rename, remove, name) = (this.clone(), this.clone(), name.clone());
            menu.item(
                PopupMenuItem::new("Rename\u{2026}").on_click(move |_, window, cx| {
                    let (this, name) = (rename.clone(), name.clone());
                    // After the menu has given focus back, or it would take it
                    // from the dialog.
                    window.defer(cx, move |window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.name_dialog(Some(folder), &name, window, cx)
                        });
                    });
                }),
            )
            .item(
                PopupMenuItem::new("Move to Trash\u{2026}").on_click(move |_, window, cx| {
                    let this = remove.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = this.update(cx, |this, cx| this.remove_dialog(folder, window, cx));
                    });
                }),
            )
        })
    }
}

/// From one row's top to the next one's: the same everywhere.
const BETWEEN: Rems = theme::at(4.);

/// A window too low for the rows above and below the folders: then they all
/// scroll together.
fn low(window: &Window) -> bool {
    window.viewport_size().height < window.rem_size() * 24.
}

/// A part of the sidebar's column.
fn part(row: impl IntoElement) -> Div {
    div().flex().flex_col().flex_none().child(row)
}

impl Sidebar {
    /// A folder's row. The open one carries its menu inside it.
    fn folder(&self, i: usize, folder: &FolderRow, window: &Window, cx: &mut Context<Self>) -> Div {
        let id = folder.id;
        let open = self.nav.read(cx).place == Place::Folder(id);
        let name = ui::shown(folder.name.clone());
        // Longer than what fits beside its count.
        let cut = name.chars().count() > if theme::tight(window) { 10 } else { 18 };
        let row = self
            .entry(
                ("folder", i),
                "folder",
                name.clone(),
                Some(folder.count as usize),
                Place::Folder(id),
                cx,
            )
            .when(open, |d| d.pr(theme::at(40.)))
            .when(cut, |d| {
                d.tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
            });
        let menu = open.then(|| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right(theme::at(6.))
                .flex()
                .items_center()
                // A press on the menu is not one on the row under it.
                .occlude()
                .child(self.folder_menu(id, folder.name.clone(), cx))
        });
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .child(row)
            .children(menu)
    }

    /// How the backup stands, in line with the rows around it. It leads to the
    /// sync settings.
    fn sync_line(&self, sync: &SyncStatus) -> impl IntoElement + use<> {
        let provider = match sync.mailbox {
            Some(Provider::Drive) => "Drive",
            Some(Provider::Dropbox) => "Dropbox",
            _ => "the backup folder",
        };
        let (text, warn): (SharedString, bool) = match sync.state {
            SyncState::NotBackedUp => ("Not backed up".into(), false),
            SyncState::Synced => match sync.last_ms {
                Some(ms) => (format!("Synced {}", ui::ago(ms)).into(), false),
                None => ("Synced".into(), false),
            },
            SyncState::Syncing => ("Syncing…".into(), false),
            SyncState::Waiting => (format!("Waiting for {provider}").into(), false),
            SyncState::SignInNeeded => (format!("Sign in to {provider} again").into(), true),
        };
        let nav = self.nav.clone();
        let tone = color(if warn { theme::WARN } else { theme::MUTED });
        let full = text.clone();
        div()
            .id("sync-line")
            .role(Role::Button)
            .aria_label(text.clone())
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::at(10.))
            .h(theme::CONTROL_HEIGHT)
            .px(theme::at(10.))
            .rounded(theme::RADIUS)
            .text_size(theme::SMALL)
            .text_color(tone)
            .cursor_pointer()
            .hover(|s| s.bg(color(theme::PANE)).text_color(color(theme::TEXT)))
            .focus_visible(ui::focus_ring)
            // The longer ones are cut off in a narrow sidebar.
            .when(text.chars().count() > 16, |d| {
                d.tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
            })
            .on_click(move |_, _, cx| {
                nav.update(cx, |nav, cx| nav.go(Place::Settings(Section::Sync), cx))
            })
            .child(ui::icon(
                if warn { "triangle-alert" } else { "cloud" },
                tone,
            ))
            .child(div().flex_1().min_w_0().truncate().child(text))
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session = daemon::session(cx);
        let session = session.read(cx);
        let ready = session.listing == Listing::Ready;
        let list = session.list.clone();
        let sync = session.status.as_ref().map(|s| s.sync.clone());
        let unfiled = list.items.iter().filter(|i| i.folder.is_none()).count();
        let mut folders: Vec<Div> = list
            .folders
            .iter()
            .enumerate()
            .map(|(i, folder)| self.folder(i, folder, window, cx))
            .collect();
        if unfiled > 0 && !list.folders.is_empty() {
            let row = self.entry(
                "unfiled",
                "unfiled",
                "Unfiled",
                Some(unfiled),
                Place::Unfiled,
                cx,
            );
            folders.push(div().flex().flex_col().flex_none().child(row));
        }
        if ready {
            // A row like the others, so that its icon stands under theirs.
            let new = ui::nav_row("new-folder", "plus", "New folder", None, false).on_click(
                cx.listener(|this, _, window, cx| this.name_dialog(None, "", window, cx)),
            );
            folders.push(div().flex().flex_col().flex_none().child(new));
        }
        let all = self.entry(
            "all",
            "items",
            "All items",
            ready.then_some(list.items.len()),
            Place::All,
            cx,
        );
        let sync = sync.map(|sync| self.sync_line(&sync));
        let trash = self.entry(
            "trash",
            "trash",
            "Trash",
            ready.then_some(list.trash.len()),
            Place::Trash,
            cx,
        );
        let nav = self.nav.clone();
        let settings = ui::icon_button("settings", "settings", "Settings")
            .filled()
            .on_click(move |_, _, cx| {
                nav.update(cx, |nav, cx| nav.go(Place::Settings(Section::Locking), cx))
            });
        // What is about the vault as a whole, set apart from the places in it.
        let foot = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::at(8.))
            .pt(theme::at(8.))
            .child(div().flex_1().min_w_0().child(self.switcher.clone()))
            .child(settings);
        let column = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(theme::sidebar_width(window))
            .h_full()
            .px(theme::at(10.))
            .pt_1()
            .pb_2()
            .gap(BETWEEN);
        if low(window) {
            let mut parts = vec![part(all)];
            parts.extend(folders);
            parts.extend(sync.map(part));
            parts.extend([part(trash), foot]);
            let parts = self.follow.parts(parts, window, cx);
            return column
                .id("sidebar")
                .overflow_y_scroll()
                .track_scroll(&self.follow.scroll)
                .children(parts)
                .into_any_element();
        }
        let folders = self.follow.parts(folders, window, cx);
        column
            .child(all)
            .child(
                // The folders scroll between "All items" and the foot.
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    // Room for the focus ring, which scrolling would clip, and a
                    // step before the foot when a row is cut off there.
                    .mx(px(-4.))
                    .mt(px(-4.))
                    .mb(theme::at(8.))
                    .child(
                        div()
                            .id("folders")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .gap(BETWEEN)
                            .p(px(4.))
                            .overflow_y_scroll()
                            .track_scroll(&self.follow.scroll)
                            .children(folders),
                    )
                    .vertical_scrollbar(&self.follow.scroll),
            )
            .children(sync)
            .child(trash)
            .child(foot)
            .into_any_element()
    }
}
