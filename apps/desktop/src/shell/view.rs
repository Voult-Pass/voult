//! The unlocked window: title bar with the sync line and Lock, the sidebar, and
//! the raised pane with the screen it points at. In Settings the sidebar turns
//! into the list of its categories.

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::input::{InputEvent, InputState};
use logger::Metadata;
use voult_proto::app::{Notice, Provider, SyncState, SyncStatus};

use super::{Nav, Place, unsaved};
use crate::LOG;
use crate::daemon;
use crate::items::{ItemsScreen, Sidebar};
use crate::settings::common::Opened;
use crate::settings::export::ExportDialog;
use crate::settings::{Categories, DevicesEvent, DevicesScreen, Section, SettingsScreen};
use crate::theme::{self, color};
use crate::ui::{self, keys};

pub(super) struct Shell {
    nav: Entity<Nav>,
    sidebar: Entity<Sidebar>,
    items: Entity<ItemsScreen>,
    devices: Entity<DevicesScreen>,
    settings: Entity<SettingsScreen>,
    /// The categories of Settings, in place of the sidebar.
    categories: Entity<Categories>,
    /// As last drawn, to see that the user has gone from one room to the other.
    in_settings: bool,
    search: Entity<InputState>,
    focus: FocusHandle,
    /// The export offered by a notice.
    export: Option<Opened>,
    /// The "recovery file replaced" notice the computers were last shown for.
    replaced: Option<Notice>,
    _subs: Vec<Subscription>,
    /// Keeps "Synced 2 min ago" true.
    _tick: Task<()>,
}

impl Shell {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let nav = cx.new(|_| Nav {
            place: Place::All,
            vault: Place::All,
        });
        let search = ui::input_state(window, cx, "Search", "");
        // What was typed must not outlive a lock; the tests watch for this.
        search.update(cx, |_, cx| {
            cx.on_release(|_, _| LOG.debug("search field released", Metadata::new()))
                .detach();
        });
        let sidebar = cx.new(|cx| Sidebar::new(nav.clone(), window, cx));
        let items = cx.new(|cx| ItemsScreen::new(nav.clone(), search.clone(), window, cx));
        let devices = cx.new(|cx| DevicesScreen::new(window, cx));
        let settings = cx.new(|cx| SettingsScreen::new(window, cx));
        let categories = cx.new(|cx| Categories::new(nav.clone(), cx));
        let focus = cx.focus_handle();
        let session = daemon::session(cx);
        let subs = vec![
            cx.observe_in(&nav, window, Self::moved),
            cx.observe(&session, |this, _, cx| {
                this.show_replaced(cx);
                cx.notify();
            }),
            cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.focus_results(window, cx),
                InputEvent::Change => this.show_items(cx),
                _ => {}
            }),
            cx.subscribe_in(&devices, window, |this, _, event, window, cx| {
                let DevicesEvent::Show(item) = *event;
                this.nav.update(cx, |nav, cx| nav.go(Place::All, cx));
                this.search
                    .update(cx, |search, cx| search.set_value("", window, cx));
                this.items
                    .update(cx, |items, cx| items.show(item, window, cx));
            }),
            // Keys keep working when the focused element goes away.
            cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx)),
        ];
        search.update(cx, |search, cx| search.focus(window, cx));
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        let mut this = Self {
            nav,
            sidebar,
            items,
            devices,
            settings,
            categories,
            in_settings: false,
            search,
            focus,
            export: None,
            replaced: None,
            _subs: subs,
            _tick: tick,
        };
        this.show_replaced(cx);
        this
    }

    /// The control that was pressed goes when the rooms change, so the keyboard
    /// is given a place in the new one.
    fn moved(&mut self, _: Entity<Nav>, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.nav.read(cx).place;
        if let Place::Settings(section) = place {
            self.settings.update(cx, |s, cx| s.turn_to(section, cx));
        }
        let inside = self.nav.read(cx).in_settings();
        if inside != std::mem::replace(&mut self.in_settings, inside) && !ui::dialog_open() {
            match inside {
                true => self
                    .categories
                    .update(cx, |categories, cx| categories.focus(window, cx)),
                false => self
                    .search
                    .update(cx, |search, cx| search.focus(window, cx)),
            }
        }
        cx.notify();
    }

    /// Somebody else replaced the recovery file: the computers are shown, once,
    /// unless that would take the user away from something half done.
    fn show_replaced(&mut self, cx: &mut Context<Self>) {
        let session = daemon::session(cx);
        let replaced = |n: &Notice| matches!(n, Notice::RecoveryFileReplaced { .. });
        let notice = session.read(cx).notices().into_iter().rfind(replaced);
        if notice.is_some() && notice != self.replaced && !unsaved(cx) && !ui::dialog_open() {
            self.replaced = notice;
            self.go(Place::Settings(Section::Devices), cx);
        }
    }

    fn go(&mut self, place: Place, cx: &mut Context<Self>) {
        self.nav.update(cx, |nav, cx| nav.go(place, cx));
    }

    /// What a warning about the vault leads to.
    fn warning_buttons(&self, bar: Div, id: usize, cx: &mut Context<Self>) -> Div {
        bar.child(
            ui::button(("devices", id), "Show devices").on_click(
                cx.listener(|this, _, _, cx| this.go(Place::Settings(Section::Devices), cx)),
            ),
        )
        .child(ui::button(("export", id), "Export…").on_click(cx.listener(
            |this, _, window, cx| {
                this.export = Some(Opened::open(
                    |this: &mut Self| &mut this.export,
                    window,
                    cx,
                    ExportDialog::new,
                ));
                cx.notify();
            },
        )))
    }

    /// Kept until dismissed, also over a restart.
    fn take_back_undone(&self, cx: &mut Context<Self>) -> Option<Div> {
        let session = daemon::session(cx);
        let undone = session.read(cx).status.as_ref()?.take_back_undone;
        undone.then(|| {
            let bar = self.warning_buttons(ui::notice(ui::TAKE_BACK_UNDONE), usize::MAX, cx);
            bar.child(
                ui::button("dismiss-undone", "Dismiss")
                    .ghost()
                    .on_click(move |_, _, cx| {
                        session.update(cx, |s, cx| s.dismiss_take_back_undone(cx))
                    }),
            )
        })
    }

    /// Searching or adding from Settings goes back to the items.
    fn show_items(&mut self, cx: &mut Context<Self>) {
        self.nav.update(cx, |nav, cx| {
            if nav.in_settings() {
                nav.go(Place::All, cx);
            }
        });
    }

    fn focus_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_items(cx);
        self.items
            .update(cx, |items, cx| items.focus_list(window, cx));
    }

    /// Narrow windows have room for its icon and a few words of it at most.
    fn sync_line(&self, sync: &SyncStatus, narrow: bool) -> impl IntoElement + use<> {
        let provider = match sync.mailbox {
            Some(Provider::Drive) => "Drive",
            Some(Provider::Dropbox) => "Dropbox",
            _ => "the backup folder",
        };
        let (text, warn): (String, bool) = match sync.state {
            SyncState::NotBackedUp => ("Not backed up".into(), false),
            SyncState::Synced => match sync.last_ms {
                Some(ms) => (format!("Synced {}", ui::ago(ms)), false),
                None => ("Synced".into(), false),
            },
            SyncState::Syncing => ("Syncing…".into(), false),
            SyncState::Waiting => (format!("Waiting for {provider}"), false),
            SyncState::SignInNeeded => (format!("Sign in to {provider} again"), true),
        };
        let nav = self.nav.clone();
        let tone = color(if warn { theme::WARN } else { theme::MUTED });
        div()
            .id("sync-line")
            .role(Role::Button)
            .aria_label(text.clone())
            .tab_index(0)
            .flex()
            .flex_none()
            .when(narrow, |d| d.max_w(theme::at(190.)))
            .items_center()
            .gap_2()
            .h(theme::CONTROL_HEIGHT)
            .px_3()
            .rounded(theme::RADIUS)
            .text_size(theme::SMALL)
            .text_color(tone)
            .cursor_pointer()
            .hover(|s| s.bg(color(theme::LIFT)).text_color(color(theme::TEXT)))
            .focus_visible(ui::focus_ring)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                nav.update(cx, |nav, cx| nav.go(Place::Settings(Section::Sync), cx))
            })
            .child(ui::icon(
                if warn { "triangle-alert" } else { "cloud" },
                tone,
            ))
            .child(div().min_w_0().truncate().child(text))
    }

    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tight = theme::tight(window);
        let session = daemon::session(cx);
        let sync = session.read(cx).status.as_ref().map(|s| s.sync.clone());
        // Everything here but the window's own buttons; a dialog covers it.
        let bar = div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap_1()
            .child(crate::scene::mark(theme::at(20.)))
            .child(
                div()
                    .pl(theme::at(6.))
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Voult"),
            )
            .children(sync.map(|sync| self.sync_line(&sync, tight)))
            .child(
                match tight {
                    true => ui::icon_button("lock", "lock", "Lock"),
                    false => ui::button("lock", "Lock").icon("lock").ghost(),
                }
                .on_click(|_, _, cx| daemon::lock(cx)),
            )
            .when(ui::dialog_open(), |bar| {
                // Over the title bar's own padding too.
                bar.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .left(theme::at(-18.))
                        .occlude()
                        .bg(rgba(ui::SCRIM)),
                )
            });
        ui::title_bar().child(bar)
    }

    /// Stays until a new file is made: without one, a forgotten password
    /// cannot be recovered from.
    fn recovery_lost(&self, cx: &mut Context<Self>) -> Option<Div> {
        let session = daemon::session(cx);
        let status = session.read(cx).status.as_ref()?;
        status.recovery_file_lost.then(|| {
            ui::notice(ui::RECOVERY_LOST).child(
                ui::button("new-recovery", "Make a new one").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.nav
                            .update(cx, |nav, cx| nav.go(Place::Settings(Section::Password), cx));
                        this.settings
                            .update(cx, |settings, cx| settings.replace_recovery(window, cx));
                    },
                )),
            )
        })
    }

    fn notices(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let session = daemon::session(cx);
        let notices = session.read(cx).notices();
        notices
            .into_iter()
            .enumerate()
            .map(|(i, n)| {
                let text = match &n {
                    Notice::PasswordChangedElsewhere { device_name } => {
                        let name = ui::short_name(device_name);
                        format!("Your Voult password was changed on {name}.")
                    }
                    Notice::RecoveryFileReplaced { device_name, at_ms } => {
                        let name = ui::short_name(device_name);
                        format!(
                            "The recovery file was replaced on {name} ({}). If this was not \
                             you, start a new vault from an export.",
                            ui::ago(*at_ms)
                        )
                    }
                    Notice::DeviceAdded { device_name } => {
                        format!("{} was added to your vault.", ui::short_name(device_name))
                    }
                    Notice::RemovedHere => "This computer was removed from your vault.".into(),
                };
                let session = session.clone();
                let mut bar = ui::notice(text);
                if matches!(n, Notice::RecoveryFileReplaced { .. }) {
                    bar = self.warning_buttons(bar, i, cx);
                }
                bar.child(
                    ui::button(("dismiss", i), "Dismiss")
                        .ghost()
                        .on_click(move |_, _, cx| {
                            session.update(cx, |s, cx| s.dismiss(n.clone(), cx))
                        }),
                )
            })
            .collect()
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen: AnyElement = match self.nav.read(cx).place {
            Place::Settings(Section::Devices) => self.devices.clone().into_any_element(),
            Place::Settings(_) => self.settings.clone().into_any_element(),
            _ => self.items.clone().into_any_element(),
        };
        let sidebar: AnyElement = match self.in_settings {
            true => self.categories.clone().into_any_element(),
            false => self.sidebar.clone().into_any_element(),
        };
        div()
            .key_context("Shell")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &keys::Search, window, cx| {
                this.show_items(cx);
                this.search
                    .update(cx, |search, cx| search.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &keys::NewItem, window, cx| {
                this.show_items(cx);
                this.items
                    .update(cx, |items, cx| items.new_item(window, cx));
            }))
            // One step back: an unused Esc leaves Settings, or clears the search.
            .on_action(cx.listener(|this, _: &keys::Back, window, cx| {
                if this.nav.read(cx).in_settings() {
                    return this.nav.update(cx, |nav, cx| nav.back_to_vault(cx));
                }
                this.search.update(cx, |search, cx| {
                    search.set_value("", window, cx);
                    search.focus(window, cx);
                });
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &keys::ShowDevices, _, cx| {
                this.go(Place::Settings(Section::Devices), cx)
            }))
            .flex()
            .flex_col()
            .size_full()
            .child(self.title_bar(window, cx))
            .child(
                div().flex().flex_1().min_h_0().child(sidebar).child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        // Said on the ground, above the pane it is about.
                        .children(self.recovery_lost(cx))
                        .children(self.take_back_undone(cx))
                        .children(self.notices(cx))
                        .child(
                            div()
                                .relative()
                                .flex()
                                .flex_1()
                                .min_h_0()
                                .mr(theme::GAP)
                                .mb(theme::GAP)
                                .rounded(theme::PANE_RADIUS)
                                .overflow_hidden()
                                .bg(color(theme::PANE))
                                .child(screen),
                        ),
                ),
            )
            .children(self.sidebar.update(cx, |sidebar, cx| sidebar.dialog(cx)))
            .children(self.items.update(cx, |items, cx| items.dialog(cx)))
            .children(self.export.as_ref().map(Opened::view))
    }
}
