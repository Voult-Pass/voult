//! The computers in the vault: rename, remove, add.

mod removed;

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::input::{InputEvent, InputState};
use gpui_component::tooltip::Tooltip;
use voult_core::{ItemId, PrincipalId};
use voult_proto::Event;
use voult_proto::app::{Device, Reply, Request};

use super::common::{
    Follow, INSET, Opened, actions, card, entry, muted, page, page_title, row, section, warning,
};
use crate::daemon;
use crate::settings::Section;
use crate::theme::{self, color};
use crate::ui::{self, DialogFocus};

/// Show this login among the items.
pub enum DevicesEvent {
    Show(ItemId),
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Seconds for which other computers can still find this one.
fn joinable(cx: &App) -> Option<u64> {
    let session = daemon::session(cx);
    let until = session.read(cx).status.as_ref()?.sync.joinable_until_ms?;
    let left = until.checked_sub(now_ms())?;
    Some(left.div_ceil(1000))
}

fn ids(devices: &[Device]) -> Vec<PrincipalId> {
    devices.iter().map(|d| d.id).collect()
}

/// Whether `devices` has one that `before` did not.
fn joined(devices: &[Device], before: &[PrincipalId]) -> bool {
    devices.iter().any(|d| !before.contains(&d.id))
}

/// "Add a computer" was pressed: until when, and who was here then.
struct Waiting {
    until: u64,
    before: Vec<PrincipalId>,
}

/// A computer is asking to join; the question itself is the shell's dialog.
struct Asked {
    session: String,
    name: String,
    before: Vec<PrincipalId>,
}

enum Dialog {
    Rename {
        focus: DialogFocus,
        device: PrincipalId,
        name: Entity<InputState>,
        _sub: Subscription,
    },
    Remove {
        focus: DialogFocus,
        device: PrincipalId,
        name: String,
        added_ms: u64,
        last_seen_ms: Option<u64>,
    },
}

pub struct DevicesScreen {
    devices: Option<Vec<Device>>,
    error: Option<SharedString>,
    dialog: Option<Dialog>,
    /// A computer was just removed, by name and by when it joined: what is left
    /// to do about it.
    removed: Option<(String, u64)>,
    /// The list of what it could read: one tab stop, arrows move in it.
    readable: FocusHandle,
    readable_scroll: UniformListScrollHandle,
    selected: usize,
    /// Give the list the keyboard when it is first drawn.
    grab: bool,
    /// On "Add a computer" and on the "Stop" that takes its place.
    add: FocusHandle,
    waiting: Option<Waiting>,
    asked: Option<Asked>,
    /// How the last try at adding a computer ended, if not with one more.
    outcome: Option<SharedString>,
    follow: Follow,
    /// Redraws the countdown of "Add a computer".
    _tick: Task<()>,
    /// "Replace recovery file", offered after a removal.
    replace: Option<Opened>,
    _subs: Vec<Subscription>,
}

impl DevicesScreen {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = daemon::session(cx);
        let subs = vec![
            cx.observe(&session, |this, _, cx| {
                this.watch(cx);
                cx.notify();
            }),
            cx.subscribe(&session, |this, _, event, cx| match event {
                Event::VaultChanged | Event::SyncStatus(_) => this.load(cx),
                // Someone joined, or was turned away: the request is over, and
                // the list asked for now says which.
                Event::JoinRequestGone => this.load_then(cx, Self::settle),
                _ => {}
            }),
        ];
        let mut this = Self {
            devices: None,
            error: None,
            dialog: None,
            removed: None,
            readable: cx.focus_handle().tab_stop(true),
            readable_scroll: UniformListScrollHandle::new(),
            selected: 0,
            grab: false,
            add: cx.focus_handle().tab_stop(true),
            waiting: None,
            asked: None,
            outcome: None,
            follow: Follow::default(),
            _tick: cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let alive = this.update(cx, |this, cx| {
                        let session = daemon::session(cx);
                        let status = session.read(cx).status.as_ref();
                        // Once more after it ran out, to draw the button again.
                        if this.waiting.is_some()
                            || status.is_some_and(|s| s.sync.joinable_until_ms.is_some())
                        {
                            this.watch(cx);
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        return;
                    }
                }
            }),
            replace: None,
            _subs: subs,
        };
        this.load(cx);
        this
    }

    /// Follows "Add a computer" and requests to join, to say how they ended.
    fn watch(&mut self, cx: &mut Context<Self>) {
        let session = daemon::session(cx);
        let Some(status) = session.read(cx).status.as_ref() else {
            return;
        };
        let Some(devices) = &self.devices else {
            return;
        };
        if let Some(join) = &status.join
            && self
                .asked
                .as_ref()
                .is_none_or(|a| a.session != join.session)
        {
            self.outcome = None;
            self.asked = Some(Asked {
                session: join.session.clone(),
                name: ui::short_name(&join.device_name),
                before: ids(devices),
            });
        }
        let now = now_ms();
        match status.sync.joinable_until_ms {
            Some(until) if until > now => {
                let before = match self.waiting.take() {
                    Some(waiting) => waiting.before,
                    None => ids(devices),
                };
                self.waiting = Some(Waiting { until, before });
            }
            // Over before its time: the user stopped it.
            _ => {
                if let Some(waiting) = self.waiting.take()
                    && now >= waiting.until
                    && !joined(devices, &waiting.before)
                    && status.join.is_none()
                {
                    self.outcome = Some("The time ran out. No computer was added.".into());
                }
            }
        }
    }

    fn settle(&mut self) {
        if let (Some(asked), Some(devices)) = (self.asked.take(), &self.devices)
            && !joined(devices, &asked.before)
        {
            self.outcome = Some(format!("{} was not added.", asked.name).into());
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.load_then(cx, |_| {});
    }

    /// Reads the computers again; `then` sees the new list.
    fn load_then(&mut self, cx: &mut Context<Self>, then: fn(&mut Self)) {
        let reply = daemon::request(cx, Request::Devices);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |this, cx| {
                match reply {
                    Ok(Reply::Devices(mut devices)) => {
                        devices.sort_by_key(|d| !d.this);
                        this.devices = Some(devices);
                        this.error = None;
                        then(this);
                        this.watch(cx);
                    }
                    Ok(_) => {}
                    Err(e) => this.error = Some(e.message.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn send(
        &mut self,
        request: Request,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        self.error = None;
        let reply = daemon::request(cx, request);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |this, cx| {
                match reply {
                    Ok(_) => then(this, cx),
                    Err(e) => this.error = Some(e.message.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn rename_dialog(&mut self, device: &Device, window: &mut Window, cx: &mut Context<Self>) {
        let focus = DialogFocus::open(window, cx);
        let name = ui::input_state(window, cx, "Computer name", &device.name);
        let sub = cx.subscribe_in(&name, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.confirm(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        name.focus_handle(cx).focus(window, cx);
        self.dialog = Some(Dialog::Rename {
            focus,
            device: device.id,
            name,
            _sub: sub,
        });
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.dialog.take() {
            Some(Dialog::Rename { focus, .. } | Dialog::Remove { focus, .. }) => {
                focus.close(window, cx)
            }
            None => {}
        }
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.dialog {
            Some(Dialog::Rename { device, name, .. }) => {
                let name = name.read(cx).value().trim().to_string();
                if name.is_empty() {
                    return;
                }
                let device = *device;
                self.send(Request::RenameDevice { device, name }, cx, |this, cx| {
                    this.load(cx)
                });
            }
            Some(Dialog::Remove {
                device,
                name,
                added_ms,
                ..
            }) => {
                let (device, removed) = (*device, (name.clone(), *added_ms));
                self.send(Request::RemoveDevice { device }, cx, |this, cx| {
                    this.removed = Some(removed);
                    this.selected = 0;
                    this.grab = true;
                    this.load(cx);
                });
            }
            None => return,
        }
        self.close(window, cx);
    }

    fn computer(&self, i: usize, d: &Device, cx: &mut Context<Self>) -> Div {
        let name = ui::short_name(&d.name);
        let seen: SharedString = match (d.this, d.nearby, d.last_seen_ms) {
            (true, ..) => "This computer".into(),
            (_, true, _) => "Nearby now".into(),
            (_, false, Some(ms)) => format!("Last synced {}", ui::ago(ms)).into(),
            (_, false, None) => "Not synced yet".into(),
        };
        let when = d.last_seen_ms.filter(|_| !d.this).map(ui::date);
        let (rename, remove, id) = (d.clone(), name.clone(), d.id);
        let (last_seen_ms, added_ms) = (d.last_seen_ms, d.added_ms);
        let detail = muted(seen)
            .text_size(theme::SMALL)
            .when_some(when, |d, when| {
                d.tooltip(move |window, cx| Tooltip::new(when.clone()).build(window, cx))
            });
        let buttons = actions()
            .when(!d.this, |row| {
                row.child(
                    ui::button(("remove", i), "Remove…")
                        .name(format!("Remove {name}"))
                        .careful()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.dialog = Some(Dialog::Remove {
                                focus: DialogFocus::open(window, cx),
                                device: id,
                                name: remove.clone(),
                                added_ms,
                                last_seen_ms,
                            });
                            cx.notify();
                        })),
                )
            })
            // Out by its own padding: the word ends where the lines end.
            .child(
                div().mr(theme::at(-14.)).child(
                    ui::button(("rename", i), "Rename")
                        .name(format!("Rename {name}"))
                        .ghost()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.rename_dialog(&rename, window, cx)
                        })),
                ),
            );
        entry(
            "devices",
            ui::text(name).truncate().font_weight(FontWeight::MEDIUM),
            detail,
            buttons,
        )
    }

    /// The page's one main action, and, once taken, what to do on the other
    /// computer while this one can be found.
    fn add_computer(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let allow = |on| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                this.outcome = None;
                this.send(Request::AllowNearby { on }, cx, |_, _| {})
            })
        };
        match joinable(cx) {
            None => row(
                "Another computer",
                "Install Voult on the other computer and choose \"I already have Voult on \
                 another computer\". To connect over your network, allow it here first.",
                ui::button("add", "Add a computer")
                    .primary()
                    .icon("plus")
                    .focus(&self.add)
                    .on_click(allow(true)),
                window,
            ),
            Some(left) => div().p(INSET).child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .rounded(theme::SHEET_RADIUS)
                    .bg(color(theme::SHEET))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                ui::text("Waiting for the other computer")
                                    .text_size(theme::SECTION)
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                ui::text(format!(
                                    "This computer can be found for {}:{:02}.",
                                    left / 60,
                                    left % 60
                                ))
                                .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)]))),
                            ),
                    )
                    .child(
                        muted(
                            "On the new computer, choose \"I already have Voult on another \
                             computer\", then \"Connect over this network\". You will be asked to \
                             compare a number.",
                        )
                        .max_w(theme::at(560.)),
                    )
                    .child(
                        actions().child(
                            ui::button("stop", "Stop")
                                .focus(&self.add)
                                .on_click(allow(false)),
                        ),
                    ),
            ),
        }
    }

    fn dialog_view(&self, cx: &mut Context<Self>) -> Option<ui::Dialog> {
        let this = cx.weak_entity();
        let dismiss = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.close(window, cx));
        };
        let cancel = ui::button("cancel", "Cancel")
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let confirm = cx.listener(|this, _, window, cx| this.confirm(window, cx));
        let dialog = match self.dialog.as_ref()? {
            Dialog::Rename { focus, name, .. } => ui::dialog(focus, "Rename computer")
                .child(muted("Your other computers see this name too."))
                .child(ui::text_field("Name", name))
                .action(cancel)
                .action(
                    ui::button("save", "Rename")
                        .primary()
                        .disabled(name.read(cx).value().trim().is_empty())
                        .on_click(confirm),
                ),
            Dialog::Remove {
                focus,
                name,
                last_seen_ms,
                ..
            } => ui::dialog(focus, format!("Remove {name}?"))
                .child(ui::text(
                    "It stops syncing and gets nothing new from your vault.",
                ))
                .child(ui::text(match last_seen_ms {
                    Some(ms) => format!(
                        "Last synced {}. Changes made on it since then are lost.",
                        ui::ago(*ms)
                    ),
                    None => "It has never synced. Changes made on it are lost.".into(),
                }))
                .child(warning(
                    "It keeps everything it already has. Voult then lists the passwords to \
                     change.",
                ))
                .action(cancel)
                .action(
                    ui::button("confirm", "Remove computer")
                        .danger()
                        .on_click(confirm),
                ),
        };
        Some(dialog.on_dismiss(dismiss))
    }
}

impl EventEmitter<DevicesEvent> for DevicesScreen {}

impl Render for DevicesScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().size_full();
        if let Some((name, added_ms)) = self.removed.clone() {
            return root
                .child(self.after_removal(&name, added_ms, window, cx))
                .children(self.replace.as_ref().map(Opened::view));
        }
        let mut parts = vec![page_title(Section::Devices)];
        match (&self.devices, &self.error) {
            (None, None) => parts.push(div().pt_4().child(muted("Loading…"))),
            (None, Some(why)) => parts.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .pt_4()
                    .child(ui::error_line(why.clone()))
                    .child(
                        actions().child(
                            ui::button("reload", "Try again")
                                .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                        ),
                    ),
            ),
            (Some(devices), error) => {
                let devices = devices.clone();
                parts.extend(error.clone().map(|e| div().pt_4().child(ui::error_line(e))));
                parts.push(section("Your computers"));
                let mut listed: Vec<Div> = devices
                    .iter()
                    .enumerate()
                    .map(|(i, d)| self.computer(i, d, cx))
                    .collect();
                // The last row of the card: one more.
                listed.push(self.add_computer(window, cx));
                parts.extend(card(listed));
                if devices.len() > 1 {
                    parts.push(
                        div().pt_3().px(theme::at(2.)).child(
                            muted("If you do not know one of these computers, remove it.")
                                .text_size(theme::SMALL),
                        ),
                    );
                }
                parts.extend(self.outcome.clone().map(|outcome| {
                    div().pt_3().child(
                        div()
                            .id("outcome")
                            .role(Role::Status)
                            .aria_label(outcome.clone())
                            .flex()
                            .gap_2()
                            .child(div().pt_0p5().child(ui::icon("info", color(theme::MUTED))))
                            .child(muted(outcome)),
                    )
                }));
            }
        }
        root.child(page("devices", parts, &mut self.follow, window, cx))
            .children(self.dialog_view(cx))
    }
}
