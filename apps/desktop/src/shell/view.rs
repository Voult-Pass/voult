//! The unlocked window: title bar with Lock, the sidebar, and
//! the raised pane with the screen it points at. In Settings the sidebar turns
//! into the list of its categories.

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::input::{InputEvent, InputState};
use logger::Metadata;
use voult_proto::app::Notice;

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

    fn title_bar(&self) -> impl IntoElement + use<> {
        // Everything here but the window's own buttons; a dialog covers it.
        let bar = div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap_1()
            .child(crate::scene::mark(theme::LOGO))
            .child(div().flex_1())
            .child(
                ui::icon_button("lock", "window-lock", "Lock")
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
                            .update(cx, |nav, cx| nav.go(Place::Settings(Section::Security), cx));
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.nav.read(cx).in_settings();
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
            .child(self.title_bar())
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
                                // Settings stands on the ground: its groups are
                                // cards of their own.
                                .when(!settings, |d| {
                                    d.bg(color(theme::PANE))
                                        .border_1()
                                        .border_color(color(theme::RIM))
                                })
                                .child(screen),
                        ),
                ),
            )
            .children(self.sidebar.update(cx, |sidebar, cx| sidebar.dialog(cx)))
            .children(self.items.update(cx, |items, cx| items.dialog(cx)))
            .children(self.export.as_ref().map(Opened::view))
    }
}
