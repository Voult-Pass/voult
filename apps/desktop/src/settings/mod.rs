//! Settings: one page per category, chosen in the sidebar. The shell creates the
//! screens when the vault is unlocked and drops them on lock.

mod agents;
mod categories;
pub mod common;
mod devices;
pub mod export;
pub mod files;
mod import;
pub mod mailbox;
mod password;
pub mod recovery;
pub mod remove;
mod sections;

use gpui::*;
use gpui_component::input::{InputEvent, InputState};
use logger::Metadata;
use voult_proto::Event;
use voult_proto::app::{Browser, Reply, Request, Settings};

pub use categories::{Categories, Section};
pub use devices::{DevicesEvent, DevicesScreen};

use self::common::{Closed, Follow, Opened, actions, page, page_title, provider_name};
use self::mailbox::{Connected, MailboxConnect};
use crate::LOG;
use crate::daemon;
use crate::startup::Choice;
use crate::ui::{self, DialogFocus};

/// The question before something is taken away.
struct Ask {
    focus: DialogFocus,
    title: SharedString,
    body: &'static str,
    action: &'static str,
    request: Request,
}

pub struct SettingsScreen {
    section: Section,
    name: Entity<InputState>,
    /// What the field was filled with, to follow a rename made elsewhere.
    name_shown: String,
    settings: Option<Settings>,
    opens_window: bool,
    starts_at_login: bool,
    /// The settings as they were when first read, which the sliders keep a
    /// place for.
    loaded: Option<Settings>,
    browsers: Option<Vec<Browser>>,
    /// "Never for this site".
    never: Vec<String>,
    /// The page of Agents.
    agents: agents::Agents,
    mailbox: Entity<MailboxConnect>,
    dialog: Option<Opened>,
    ask: Option<Ask>,
    follow: Follow,
    error: Option<SharedString>,
    _subs: Vec<Subscription>,
}

impl SettingsScreen {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = daemon::session(cx);
        let status = session.read(cx).status.as_ref();
        let name_shown = status
            .and_then(|s| s.vault_name.clone())
            .unwrap_or_default();
        let name = ui::input_state(window, cx, "Vault name", &name_shown);
        let mailbox = cx.new(|cx| MailboxConnect::new(cx).on_page());
        let subs = vec![
            cx.observe_in(&session, window, |this, _, window, cx| {
                this.follow_name(window, cx);
                cx.notify();
            }),
            cx.subscribe(&session, |this, _, event, cx| match event {
                Event::BrowserApproved | Event::BrowserRequestGone => this.load_browsers(cx),
                Event::SignInRequestGone => this.load_agent_log(cx),
                // The sites are synced: the browser or another computer adds one.
                Event::VaultChanged => this.load_never(cx),
                _ => {}
            }),
            cx.subscribe(&name, |this, _, event, cx| match event {
                InputEvent::PressEnter { .. } => this.rename(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.subscribe(&mailbox, |_, _, connected: &Connected, cx| {
                let name = provider_name(connected.0);
                ui::toast(cx, format!("Connected to {name}."));
            }),
            cx.observe(&mailbox, |_, _, cx| cx.notify()),
            // A sign-in ends in the browser, a while after it was allowed: the
            // log is read again when the user comes back.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() && this.section == Section::Agents {
                    this.load_agent_log(cx);
                }
            }),
        ];
        let mut this = Self {
            section: Section::Locking,
            name,
            name_shown,
            settings: None,
            opens_window: Choice::Window.is_on(),
            starts_at_login: Choice::Login.is_on(),
            loaded: None,
            browsers: None,
            never: Vec::new(),
            agents: agents::Agents::default(),
            mailbox,
            dialog: None,
            ask: None,
            follow: Follow::default(),
            error: None,
            _subs: subs,
        };
        this.load(cx);
        this.load_browsers(cx);
        this.load_never(cx);
        this
    }

    /// Which page is shown. Each starts at its top.
    pub fn turn_to(&mut self, section: Section, cx: &mut Context<Self>) {
        if self.section != section {
            self.section = section;
            self.error = None;
            self.follow = Follow::default();
            if section == Section::Agents {
                self.open_agents(cx);
            }
            cx.notify();
        }
    }

    /// Keeps the field in step with the vault, unless the user is typing in it.
    fn follow_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = daemon::session(cx);
        let status = session.read(cx).status.as_ref();
        let Some(name) = status.and_then(|s| s.vault_name.clone()) else {
            return;
        };
        if name != self.name_shown && self.name.read(cx).value() == self.name_shown {
            self.name_shown = name.clone();
            self.name.update(cx, |f, cx| f.set_value(name, window, cx));
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let reply = daemon::request(cx, Request::Settings);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |this, cx| {
                match reply {
                    Ok(Reply::Settings(settings)) => {
                        this.loaded.get_or_insert(settings);
                        this.settings = Some(settings);
                    }
                    Ok(_) => {}
                    Err(e) => this.error = Some(e.message.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_browsers(&mut self, cx: &mut Context<Self>) {
        let reply = daemon::request(cx, Request::Browsers);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |this, cx| {
                match reply {
                    Ok(Reply::Browsers(browsers)) => this.browsers = Some(browsers),
                    Ok(_) => {}
                    Err(e) => this.error = Some(e.message.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_never(&mut self, cx: &mut Context<Self>) {
        let reply = daemon::request(cx, Request::NeverSites);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |this, cx| {
                match reply {
                    Ok(Reply::NeverSites(sites)) => this.never = sites,
                    Ok(_) => {}
                    Err(e) => this.error = Some(e.message.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.load(cx);
        self.load_browsers(cx);
        self.load_never(cx);
        if self.section == Section::Agents {
            self.open_agents(cx);
        }
        cx.notify();
    }

    /// A request whose failure is shown at the top; `then` runs on success.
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
                    Err(e) => {
                        ui::toast(cx, e.message.clone());
                        this.error = Some(e.message.into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn change(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let Some(mut settings) = self.settings else {
            return;
        };
        change(&mut settings);
        // Shown at once; read back if the daemon refuses it.
        self.settings = Some(settings);
        self.error = None;
        let reply = daemon::request(cx, Request::SetSettings { settings });
        cx.spawn(async move |this, cx| {
            if let Err(e) = reply.await {
                let _ = this.update(cx, |this, cx| {
                    ui::toast(cx, format!("Not saved. {}", e.message));
                    // The daemon's value goes back on the control.
                    this.load(cx);
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Kept on this computer, beside the vault: the daemon has no part in it.
    fn choose(&mut self, choice: Choice, on: bool, cx: &mut Context<Self>) {
        if let Err(error) = choice.set(on) {
            LOG.error(
                format_args!("cannot save {choice:?}: {error}"),
                Metadata::new(),
            );
            ui::toast(cx, format!("Not saved. {error}"));
        }
        // What is really stored, also after a failure.
        self.opens_window = Choice::Window.is_on();
        self.starts_at_login = Choice::Login.is_on();
        cx.notify();
    }

    fn rename(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_string();
        if name.is_empty() || name == self.name_shown {
            return;
        }
        let request = Request::RenameVault { name: name.clone() };
        self.send(request, cx, move |this, cx| {
            this.name_shown = name;
            ui::toast(cx, "Vault renamed.");
        });
    }

    fn open<V: Render + EventEmitter<Closed>>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: fn(&mut Window, &mut Context<V>) -> V,
    ) {
        self.dialog = Some(Opened::open(|this| &mut this.dialog, window, cx, build));
        cx.notify();
    }

    /// The recovery dialog, as asked for from outside this screen.
    pub fn replace_recovery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_none() && self.ask.is_none() {
            self.open(window, cx, recovery::RecoveryDialog::replace);
        }
    }

    fn ask(
        &mut self,
        title: impl Into<SharedString>,
        body: &'static str,
        action: &'static str,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask = Some(Ask {
            focus: DialogFocus::open(window, cx),
            title: title.into(),
            body,
            action,
            request,
        });
        cx.notify();
    }

    fn answer(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.ask.take() else { return };
        ask.focus.close(window, cx);
        if yes {
            self.send(ask.request, cx, |this, cx| {
                this.load_browsers(cx);
                daemon::session(cx).update(cx, |s, cx| s.refresh(cx));
            });
        }
        cx.notify();
    }

    fn question(&self, cx: &mut Context<Self>) -> Option<ui::Dialog> {
        let ask = self.ask.as_ref()?;
        let this = cx.weak_entity();
        Some(
            ui::dialog(&ask.focus, ask.title.clone())
                .on_dismiss(move |window, cx| {
                    let _ = this.update(cx, |this, cx| this.answer(false, window, cx));
                })
                .child(ui::text(ask.body))
                .action(
                    ui::button("keep", "Cancel").on_click(
                        cx.listener(|this, _, window, cx| this.answer(false, window, cx)),
                    ),
                )
                .action(
                    ui::button("do", ask.action)
                        .danger()
                        .on_click(cx.listener(|this, _, window, cx| this.answer(true, window, cx))),
                ),
        )
    }
}

impl Render for SettingsScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows(window, cx);
        let missing = self.settings.is_none() || self.browsers.is_none();
        let mut parts = vec![page_title(self.section)];
        parts.extend(
            self.error
                .clone()
                .map(|e| div().pb_4().child(ui::error_line(e))),
        );
        if missing && self.error.is_some() {
            parts.push(
                actions().pb_4().child(
                    ui::button("reload", "Try again")
                        .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                ),
            );
        }
        parts.extend(rows);
        page("settings", parts, &mut self.follow, window, cx)
            .children(self.question(cx))
            .children(self.dialog.as_ref().map(Opened::view))
    }
}
