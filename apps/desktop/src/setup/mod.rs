//! First run: create, join or restore.
//!
//! Shown by the main window while there is no vault, below its title bar. It
//! stays after the vault appears as long as `wants_to_stay` is true (the
//! optional last step).

mod join;
mod restore;
mod steps;

use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::input::InputState;
use logger::Metadata;
use voult_proto::Bytes;
use voult_proto::app::{Reply, Request, VaultState};

use self::join::JoinView;
use self::restore::RestoreView;
use crate::settings::common::{PairEvent, PasswordPair, provider_name};
use crate::settings::files::{just_asked, save_recovery};
use crate::settings::mailbox::{Connected, MailboxConnect};
use crate::theme::{self, color};
use crate::ui::{self, keys::Back};
use crate::{LOG, daemon, vaults};

/// Leaves a view of one of the other two ways in.
pub struct Cancelled;

enum Page {
    Welcome,
    /// Step 1.
    Name,
    /// Step 2: nothing is on disk until Continue.
    Save {
        file: Bytes,
        name: String,
        saved: Option<PathBuf>,
    },
    /// Step 3, with the vault open.
    Done,
    Join(Entity<JoinView>),
    Restore(Entity<RestoreView>),
}

pub struct Setup {
    page: Page,
    vault_name: Entity<InputState>,
    device_name: Entity<InputState>,
    password: Entity<PasswordPair>,
    mailbox: Entity<MailboxConnect>,
    /// Adding a vault beside others, and not setting up Voult.
    adding: bool,
    /// Set from the moment the vault is committed until the user moves on.
    stay: bool,
    busy: bool,
    /// Waiting for the file chooser; replaced or dropped, its answer is moot.
    chooser: Option<Task<()>>,
    error: Option<SharedString>,
    first: FocusHandle,
    subs: Vec<Subscription>,
}

/// This computer's name, as a starting point.
fn host_name() -> String {
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    match name.trim() {
        "" => "My computer".into(),
        name => name.into(),
    }
}

// -- the door --------------------------------------------------------------
//
// Unlocking, first run and a removed computer share one page shape, so that
// going from one step to the next is like turning pages in one place: a head of
// one height (the way out and the step), the title, the rest. The first page of
// a door has no head and is centred.

const DOOR_WIDTH: Rems = theme::at(368.);

/// A page at the door, which [`centred`] puts in one column.
pub(crate) struct Sheet {
    title: SharedString,
    /// The first page of a door.
    landing: bool,
    way_out: Option<ui::Button>,
    step: Option<u8>,
    wrap: Option<Rems>,
    parts: Vec<AnyElement>,
}

impl ParentElement for Sheet {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.parts.extend(elements);
    }
}

pub(crate) fn page(title: impl Into<SharedString>) -> Sheet {
    Sheet {
        title: title.into(),
        landing: false,
        way_out: None,
        step: None,
        wrap: None,
        parts: Vec::new(),
    }
}

impl Sheet {
    pub(crate) fn landing(mut self) -> Self {
        self.landing = true;
        self
    }

    /// "Back" or "Cancel": always a link, always in the same place.
    pub(crate) fn way_out(mut self, button: ui::Button) -> Self {
        self.way_out = Some(button);
        self
    }

    /// Breaks a long title earlier than the column would, so that it does not
    /// leave one word alone on its last line.
    pub(crate) fn wrap_title(mut self, at: Rems) -> Self {
        self.wrap = Some(at);
        self
    }

    /// Of the three that create a vault.
    pub(crate) fn step(mut self, step: u8) -> Self {
        self.step = Some(step);
        self
    }
}

/// Puts a page in the door's column, which scrolls if the window is too low.
/// Parts are 16 apart; [`near`] and [`apart`] make that 12 and 20.
pub(crate) fn centred(id: &'static str, sheet: Sheet, window: &Window) -> ui::Column {
    // A low window keeps no room open above the title: it has none to spare,
    // and there the column is centred, so the titles do not line up anyway.
    let low = window.viewport_size().height < window.rem_size() * 36.;
    // A vault's name in a title may be long, and have nowhere to break.
    let title = ui::door_title(sheet.title)
        .max_w_full()
        .line_clamp(3)
        .text_ellipsis()
        .when_some(sheet.wrap, |t, width| t.max_w(width));
    if sheet.landing {
        return ui::column(id, DOOR_WIDTH)
            .starting_at(0.27)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .child(title),
            )
            .children(sheet.parts);
    }
    let head = div()
        .flex()
        .flex_col()
        .justify_end()
        .when(!low, |d| d.h(theme::at(40.)))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .children(sheet.way_out.map(hugging))
                .children(
                    sheet
                        .step
                        .map(|n| says(format!("Step {n} of 3")).text_size(theme::SMALL)),
                ),
        );
    ui::column(id, DOOR_WIDTH)
        .child(head)
        .child(apart(title))
        .children(sheet.parts)
}

/// 12 below what is above: what belongs together.
pub(crate) fn near(part: impl IntoElement) -> Div {
    div().flex().flex_col().mt(theme::at(-4.)).child(part)
}

/// 20 below what is above: the next group.
pub(crate) fn apart(part: impl IntoElement) -> Div {
    div().flex().flex_col().mt(theme::at(4.)).child(part)
}

/// A button as wide as its words, not as its column.
pub(crate) fn hugging(button: ui::Button) -> Div {
    div().flex().child(button)
}

/// The same in the middle, for a first page.
pub(crate) fn centre(button: ui::Button) -> Div {
    hugging(button).justify_center()
}

/// An explanation.
#[track_caller]
pub(crate) fn says(text: impl Into<SharedString>) -> Stateful<Div> {
    ui::text(text).text_color(color(theme::MUTED))
}

pub(crate) fn back_button() -> ui::Button {
    ui::button("back", "Back").link()
}

/// A labelled text field, as high as the secret fields there.
pub(crate) fn field(label: &'static str, state: &Entity<InputState>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(theme::at(6.))
        .child(
            div()
                .text_size(theme::SMALL)
                .text_color(color(theme::MUTED))
                .child(label),
        )
        .child(Styled::h(ui::input(state), theme::DOOR_CONTROL).aria_label(label))
}

/// One of the two lesser ways in from the first page: a button with a line that
/// says when it is the right one.
fn way(
    id: &'static str,
    name: &'static str,
    about: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .aria_description(about)
        .tab_index(0)
        .flex()
        .items_center()
        .gap(theme::at(12.))
        .px(theme::at(14.))
        .py(theme::at(10.))
        .rounded(theme::RADIUS)
        .bg(color(theme::PANE))
        .cursor_pointer()
        .hover(|s| s.bg(color(theme::LIFT)))
        .active(|s| s.bg(color(theme::CONTROL_DOWN)))
        .focus_visible(ui::focus_ring)
        .on_click(on_click)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::MEDIUM).child(name))
                .child(
                    div()
                        .text_size(theme::SMALL)
                        .text_color(color(theme::MUTED))
                        .child(about),
                ),
        )
        .child(ui::icon("chevron-right", color(theme::MUTED)))
}

impl Setup {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let adding = !daemon::session(cx).read(cx).vaults().is_empty();
        // A second "Personal" would be of no help.
        let suggested = if adding { "" } else { "Personal" };
        let vault_name = ui::input_state(window, cx, "Vault name", suggested);
        let device_name = ui::input_state(window, cx, "Computer name", &host_name());
        let password = cx
            .new(|cx| PasswordPair::new("Master password", "Repeat password", window, cx).tall(cx));
        let mailbox = cx.new(MailboxConnect::new);
        let subs = vec![
            cx.subscribe_in(
                &password,
                window,
                |this, _, event, window, cx| match event {
                    PairEvent::Changed => {
                        this.error = None;
                        cx.notify();
                    }
                    PairEvent::Submit => this.prepare(window, cx),
                },
            ),
            cx.subscribe(&mailbox, |_, _, connected: &Connected, cx| {
                let name = provider_name(connected.0);
                ui::toast(cx, format!("Connected to {name}."));
            }),
            cx.observe(&mailbox, |_, _, cx| cx.notify()),
        ];
        let first = cx.focus_handle();
        first.focus(window, cx);
        let mut this = Self {
            page: Page::Welcome,
            vault_name,
            device_name,
            password,
            mailbox,
            adding,
            stay: false,
            busy: false,
            chooser: None,
            error: None,
            first,
            subs,
        };
        // A join started before this window was opened is still going.
        let session = daemon::session(cx);
        if session
            .read(cx)
            .status
            .as_ref()
            .is_some_and(|s| s.joining.is_some())
        {
            this.join(window, cx);
        }
        this
    }

    pub fn wants_to_stay(&self) -> bool {
        self.stay
    }

    fn welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::Welcome;
        self.error = None;
        self.subs.truncate(3);
        self.first.focus(window, cx);
        cx.notify();
    }

    fn name_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::Name;
        self.error = None;
        self.password.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn join(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let device = host_name();
        let view = cx.new(|cx| JoinView::new(device, window, cx));
        self.subs.truncate(3);
        self.subs.push(
            cx.subscribe_in(&view, window, |this, _, _: &Cancelled, window, cx| {
                this.welcome(window, cx)
            }),
        );
        self.page = Page::Join(view);
        cx.notify();
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let device = host_name();
        let view = cx.new(|cx| RestoreView::new(device, window, cx));
        self.subs.truncate(3);
        self.subs.push(
            cx.subscribe_in(&view, window, |this, _, _: &Cancelled, window, cx| {
                this.welcome(window, cx)
            }),
        );
        self.page = Page::Restore(view);
        cx.notify();
    }

    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        self.password.update(cx, |p, cx| p.set_read_only(busy, cx));
        cx.notify();
    }

    fn prepare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.password.read(cx).is_empty(cx) {
            return;
        }
        let password = match self.password.read(cx).password(cx) {
            Ok(password) => password,
            Err(why) => {
                self.error = Some(why.into());
                return cx.notify();
            }
        };
        let name = self.vault_name.read(cx).value().trim().to_string();
        let device_name = self.device_name.read(cx).value().trim().to_string();
        if name.is_empty() || device_name.is_empty() {
            self.error = Some("Give the vault and this computer a name.".into());
            return cx.notify();
        }
        self.error = None;
        self.set_busy(true, cx);
        let reply = daemon::request(
            cx,
            Request::PrepareVault {
                name,
                device_name,
                password,
            },
        );
        cx.spawn_in(window, async move |this, cx| {
            let reply = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.set_busy(false, cx);
                match reply {
                    Ok(Reply::RecoveryFile { file, name }) => {
                        this.page = Page::Save {
                            file,
                            name,
                            saved: None,
                        };
                        this.first.focus(window, cx);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        this.error = Some(e.message.into());
                        this.password.focus_handle(cx).focus(window, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Page::Save { file, name, .. } = &self.page else {
            return;
        };
        if self.busy || just_asked() {
            return;
        }
        let writing = |this: &mut Self, cx: &mut Context<Self>| {
            this.busy = true;
            cx.notify();
        };
        let saving = save_recovery(file.clone(), name.clone(), writing, cx);
        self.error = None;
        self.chooser = Some(cx.spawn(async move |this, cx| {
            let result = saving.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match (result, &mut this.page) {
                    (Ok(Some(path)), Page::Save { saved, .. }) => *saved = Some(path),
                    (Err(e), _) => this.error = Some(e),
                    _ => {}
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.chooser = None;
        match self.page {
            // Back to the vault selected before, still locked.
            Page::Welcome if self.adding => {
                let session = daemon::session(cx);
                if let Some(vault) = session.read(cx).previous_vault().map(|v| v.id) {
                    daemon::select_vault(cx, Some(vault));
                }
            }
            Page::Name => {
                self.password.update(cx, |p, cx| p.clear(cx));
                self.welcome(window, cx);
            }
            Page::Save { .. } => {
                daemon::request(cx, Request::CancelSetup).detach();
                self.name_page(window, cx);
            }
            _ => {}
        }
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !matches!(self.page, Page::Save { saved: Some(_), .. }) {
            return;
        }
        self.error = None;
        self.busy = true;
        // Before the request: the daemon reports the vault open before it
        // answers, and the window must not move on without step 3.
        self.stay = true;
        let reply = daemon::request(cx, Request::CommitSetup);
        cx.spawn_in(window, async move |this, cx| {
            let reply = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match reply {
                    Ok(_) => {
                        LOG.log("vault created", Metadata::new());
                        this.password.update(cx, |p, cx| p.clear(cx));
                        this.page = Page::Done;
                        this.first.focus(window, cx);
                    }
                    Err(e) => {
                        this.stay = false;
                        this.error = Some(e.message.into());
                        this.first.focus(window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        self.stay = false;
        cx.notify();
    }

    fn welcome_view(&self, cx: &mut Context<Self>) -> Sheet {
        let head = match self.adding {
            false => page("Welcome to Voult").landing().child(near(
                says("Your passwords, on your own computers.\nNo account needed.").text_center(),
            )),
            true => {
                let session = daemon::session(cx);
                let before = session.read(cx).previous_vault().map(|v| v.name.clone());
                let before = before.map(|name| ui::short_name(&vaults::display_name(&name)));
                page("Add a vault")
                    .way_out(
                        back_button()
                            .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                    )
                    .children(
                        before
                            .map(|name| near(says(format!("{name} is locked while you do this.")))),
                    )
            }
        };
        head.child(apart(
            ui::button("create", "Create a new vault")
                .door()
                .full()
                .focus(&self.first)
                .on_click(cx.listener(|this, _, window, cx| this.name_page(window, cx))),
        ))
        .child(near(way(
            "join",
            "I already have Voult on another computer",
            "Copy it over your network, Drive or Dropbox.",
            cx.listener(|this, _, window, cx| this.join(window, cx)),
        )))
        // The two lesser ways are one group: 8 apart.
        .child(div().mt(theme::at(-8.)).child(way(
            "restore",
            "Restore from a recovery file",
            "No computer left? Uses Drive or Dropbox.",
            cx.listener(|this, _, window, cx| this.restore(window, cx)),
        )))
    }

    fn name_view(&self, cx: &mut Context<Self>) -> Sheet {
        let busy = self.busy;
        // Side by side while there is room for both.
        let half = |label, state| field(label, state).flex_1().min_w(theme::at(150.));
        page("Choose a master password")
            .way_out(
                back_button()
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
            )
            .step(1)
            .child(near(says(
                "It is the one password you have to remember. Voult cannot look it up.",
            )))
            .children(
                self.adding
                    .then(|| near(says("Each vault has its own master password."))),
            )
            .child(apart(self.password.clone()))
            // Under what it is mostly about, and high enough to be seen in a
            // small window.
            .children(self.error.clone().map(|e| near(ui::error_line(e))))
            // Filled in already, so they come after the one thing to choose.
            .child(apart(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(half("Vault name", &self.vault_name))
                    .child(half("This computer", &self.device_name)),
            ))
            .child(near(says(vaults::NAME_IS_SEEN).text_size(theme::SMALL)))
            .child(near(
                ui::button("continue", if busy { "Preparing…" } else { "Continue" })
                    .door()
                    .full()
                    .disabled(self.password.read(cx).is_empty(cx))
                    .busy(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.prepare(window, cx))),
            ))
    }
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Locked during step 3: the window shows the unlock form instead.
        let session = daemon::session(cx);
        if session.read(cx).state() == Some(VaultState::Locked) {
            return div().size_full().into_any_element();
        }
        let content = match &self.page {
            Page::Welcome => centred("welcome", self.welcome_view(cx), window).into_any_element(),
            Page::Name => centred("name", self.name_view(cx), window).into_any_element(),
            Page::Save { saved, .. } => {
                let saved = saved.clone();
                centred("save", self.save_view(saved.as_ref(), cx), window).into_any_element()
            }
            Page::Done => centred("done", self.done_view(cx), window).into_any_element(),
            Page::Join(view) => view.clone().into_any_element(),
            Page::Restore(view) => view.clone().into_any_element(),
        };
        div()
            .id("setup")
            .key_context("Dialog")
            .on_action(cx.listener(|this, _: &Back, window, cx| this.back(window, cx)))
            .size_full()
            .child(content)
            .into_any_element()
    }
}
