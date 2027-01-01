//! What stands on each page of Settings.

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use voult_proto::app::{Request, Settings, SyncState, SyncStatus};

use super::common::{
    INSET, actions, card, entry, muted, provider_name, row, row_with, ruled, section, warning,
};
use super::{Section, SettingsScreen, export, import, password, recovery, remove};
use crate::capture;
use crate::daemon;
use crate::startup::Choice;
use crate::theme;
use crate::ui::{self, Stop};
use crate::vaults;
use voult_capture::Support;

/// Idle lock in minutes.
const IDLE: [u32; 6] = [1, 5, 15, 30, 60, 240];
/// Where the slider stands when "Never" is taken back.
const IDLE_USUAL: u32 = 15;
/// In seconds.
const CLIPBOARD: [u32; 4] = [10, 30, 60, 120];

/// "15 minutes", "1 hour", for a sentence.
fn long_minutes(minutes: u32) -> String {
    let (n, unit) = match minutes {
        m if m >= 60 && m.is_multiple_of(60) => (m / 60, "hour"),
        m => (m, "minute"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

fn short_minutes(minutes: u32) -> String {
    match minutes {
        m if m >= 60 && m.is_multiple_of(60) => format!("{} h", m / 60),
        m => format!("{m} min"),
    }
}

fn long_seconds(seconds: u32) -> String {
    match seconds {
        s if s >= 60 && s.is_multiple_of(60) => long_minutes(s / 60),
        s => format!("{s} seconds"),
    }
}

fn short_seconds(seconds: u32) -> String {
    match seconds {
        s if s >= 60 && s.is_multiple_of(60) => format!("{} min", s / 60),
        s => format!("{s} s"),
    }
}

/// The places of a slider: the usual values, the one in use and the one that
/// was in use when the page was made, either of which may have been set
/// elsewhere. The second keeps the places from moving while the thumb is
/// dragged away from an unusual value, and lets the user go back to it.
fn stops(usual: &[u32], now: u32, before: Option<u32>) -> (Vec<u32>, usize) {
    let mut values = usual.to_vec();
    values.extend(before);
    values.push(now);
    values.sort_unstable();
    values.dedup();
    let at = values.iter().position(|&value| value == now).unwrap_or(0);
    (values, at)
}

/// The stops of a slider. Where the labels would run into each other, only the
/// ends are named: the sentence above says the value anyway.
fn marks(
    values: &[u32],
    short: fn(u32) -> String,
    long: fn(u32) -> String,
    window: &Window,
) -> Vec<Stop> {
    let rem = window.rem_size();
    // The window less the sidebar, the edges of the pane, the page's padding
    // and the card's.
    let padding = if theme::tight(window) { 96. } else { 136. };
    let room = window.viewport_size().width
        - theme::sidebar_width(window).to_pixels(rem)
        - theme::at(padding).to_pixels(rem);
    let crowded = room < theme::at(56. * values.len() as f32).to_pixels(rem);
    values
        .iter()
        .enumerate()
        .map(|(i, &value)| Stop {
            label: match crowded && i != 0 && i + 1 != values.len() {
                true => "".into(),
                false => short(value).into(),
            },
            spoken: long(value).into(),
        })
        .collect()
}

/// A setting that is a length of time: what it does now as a sentence, with
/// what can be said against it below, then the slider over the whole width.
fn time(sentence: Div, about: &'static str, slider: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(theme::at(16.))
        .px(INSET)
        .pt(theme::at(16.))
        .pb(theme::at(20.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(sentence)
                .child(muted(about)),
        )
        .child(div().max_w(theme::at(640.)).child(slider))
}

/// "Locks after **15 minutes** away.", also as one text for a screen reader.
/// In a small window the value always has a line of its own, so that the page
/// does not move up and down while the slider is dragged.
fn sentence(id: &'static str, before: &str, value: String, window: &Window) -> Div {
    let tight = theme::tight(window);
    div().child(
        div()
            .id(id)
            .role(Role::Label)
            .aria_value(format!("{before} {value}."))
            .flex()
            .map(|d| match tight {
                true => d.flex_col(),
                false => d.gap_x(theme::at(5.)),
            })
            .text_size(theme::SECTION)
            .child(before.to_string())
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{value}.")),
            ),
    )
}

/// A row with a switch, which stays at the right also in a small window.
#[track_caller]
fn toggle_row(
    title: &'static str,
    about: impl Into<SharedString>,
    switch: impl IntoElement,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_5()
        .px(INSET)
        .py(theme::at(16.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(theme::at(2.))
                .child(ui::text(title).font_weight(FontWeight::MEDIUM))
                .child(muted(about).max_w(theme::at(520.))),
        )
        .child(switch)
}

impl SettingsScreen {
    /// The cards of the page that is open, each under its title.
    pub(super) fn rows(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        match self.section {
            Section::General => self.general_page(cx),
            Section::Security => self.security_page(window, cx),
            Section::Sync => self.sync_page(cx),
            Section::Browsers => {
                let mut rows = self.browser_list(cx);
                rows.extend(self.never_list(cx));
                rows
            }
            Section::Vault => self.vault_page(window, cx),
            // A screen of its own.
            Section::Devices => Vec::new(),
        }
    }

    fn general_page(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let mut rows = vec![section("Startup")];
        rows.extend(card(self.startup_rows(cx)));
        rows.push(section("Privacy"));
        rows.extend(card(vec![self.capture_row(cx)]));
        rows
    }

    fn security_page(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        let mut rows = Vec::new();
        // Nothing to set until the daemon has said how things are.
        if let Some(settings) = self.settings {
            rows.push(section("Locking"));
            rows.extend(card(vec![self.locking(settings, window, cx)]));
            rows.push(section("Clipboard"));
            rows.extend(card(vec![self.clipboard(settings, window, cx)]));
        }
        rows.push(section("Password and recovery"));
        rows.extend(card(self.password_rows(window, cx)));
        rows
    }

    /// The switch and, under it, how long.
    fn locking(&self, settings: Settings, window: &Window, cx: &mut Context<Self>) -> Div {
        let away = settings.idle_minutes;
        let toggle = toggle_row(
            "Lock when I am away",
            "Voult always locks with the screen and before sleep.",
            ui::switch(
                "idle-on",
                "Lock when I am away",
                away.is_some(),
                cx.listener(move |this, _, _, cx| {
                    this.change(
                        |s| s.idle_minutes = away.is_none().then_some(IDLE_USUAL),
                        cx,
                    )
                }),
            ),
        );
        let before = self.loaded.and_then(|s| s.idle_minutes);
        let (minutes, at) = stops(&IDLE, away.unwrap_or(IDLE_USUAL), before);
        let idle = ui::slider(
            "idle",
            "Lock after",
            marks(&minutes, short_minutes, long_minutes, window),
            at,
            {
                let this = cx.weak_entity();
                let minutes = minutes.clone();
                move |stop, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.change(|s| s.idle_minutes = Some(minutes[stop]), cx)
                    });
                }
            },
        )
        .disabled(away.is_none());
        let idle = match away {
            Some(minutes) => time(
                sentence(
                    "idle-now",
                    "Locks after",
                    format!("{} away", long_minutes(minutes)),
                    window,
                ),
                "Away means that nobody has used this computer.",
                idle,
            ),
            None => time(
                sentence(
                    "idle-now",
                    "Stays open",
                    "while you are away".into(),
                    window,
                ),
                "Anyone at this computer can read your passwords until the screen locks.",
                idle,
            ),
        };
        div()
            .flex()
            .flex_col()
            .child(toggle)
            .child(ruled().child(idle))
    }

    fn clipboard(&self, settings: Settings, window: &Window, cx: &mut Context<Self>) -> Div {
        let before = self.loaded.map(|s| s.clear_clipboard_seconds);
        let (seconds, at) = stops(&CLIPBOARD, settings.clear_clipboard_seconds, before);
        let clear = ui::slider(
            "clear",
            "Clear the clipboard after",
            marks(&seconds, short_seconds, long_seconds, window),
            at,
            {
                let this = cx.weak_entity();
                let seconds = seconds.clone();
                move |stop, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.change(|s| s.clear_clipboard_seconds = seconds[stop], cx)
                    });
                }
            },
        );
        time(
            sentence(
                "clear-now",
                "A copied password is cleared after",
                long_seconds(settings.clear_clipboard_seconds),
                window,
            ),
            "Clipboard history tools may keep their own copy of what you copy.",
            clear,
        )
    }

    /// Without a switch where it would do nothing: the user must not believe
    /// that they are covered.
    fn capture_row(&self, cx: &mut Context<Self>) -> Div {
        let title = "Hide Voult from screen captures";
        let about = match voult_capture::support() {
            Support::Full => {
                "Screenshots, recordings and shared screens leave out Voult's windows. \
                 Turn this off to show Voult to somebody on a call."
            }
            Support::NotScreenshots => {
                "Recordings and shared screens leave out Voult's windows. Screenshots can still \
                 show them on this version of your desktop."
            }
            Support::Partial => {
                "Leaves Voult's windows out of some screenshots and recordings. Many apps on \
                 this system can still see them, so lock Voult before you share your screen."
            }
            Support::None => {
                return div()
                    .flex()
                    .flex_col()
                    .gap(theme::at(2.))
                    .px(INSET)
                    .py(theme::at(16.))
                    .child(
                        ui::text("Screen captures can show Voult").font_weight(FontWeight::MEDIUM),
                    )
                    .child(
                        muted(
                            "Voult cannot hide its windows on this desktop. Lock it before you \
                             share or record your screen, or share a single window instead.",
                        )
                        .max_w(theme::at(520.)),
                    );
            }
        };
        let hidden = self.hidden_from_capture;
        toggle_row(
            title,
            about,
            ui::switch(
                "hide-from-capture",
                title,
                hidden,
                cx.listener(move |this, _, window, cx| {
                    this.choose(Choice::Hidden, !hidden, cx);
                    capture::apply(window, cx);
                }),
            ),
        )
    }

    fn startup_rows(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let (window, login) = (self.opens_window, self.starts_at_login);
        let open = "Open the window when I open Voult";
        let start = "Start Voult when I log in";
        vec![
            toggle_row(
                open,
                "When this is off, opening Voult from the app menu only puts it in the tray. \
                 The tray icon opens the window.",
                ui::switch(
                    "open-window",
                    open,
                    window,
                    cx.listener(move |this, _, _, cx| this.choose(Choice::Window, !window, cx)),
                ),
            ),
            toggle_row(
                start,
                "Also after a restart. It starts locked, in the tray, without its window.",
                ui::switch(
                    "start-at-login",
                    start,
                    login,
                    cx.listener(move |this, _, _, cx| this.choose(Choice::Login, !login, cx)),
                ),
            ),
        ]
    }

    fn password_rows(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        let session = daemon::session(cx);
        let status = session.read(cx).status.as_ref();
        let lost = status.is_some_and(|s| s.recovery_file_lost);
        let replace = ui::button(
            "replace",
            if lost {
                "Make a new recovery file…"
            } else {
                "Replace recovery file…"
            },
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.open(window, cx, recovery::RecoveryDialog::replace)
        }));
        let file = match lost {
            // The one thing to do on this page until it is done.
            true => row_with(
                "Recovery file",
                Some(warning(ui::RECOVERY_LOST).into_any_element()),
                replace.primary(),
                window,
            ),
            false => row(
                "Recovery file",
                "It opens your vault if you forget your password. Replace it if someone else \
                 may have seen it.",
                replace,
                window,
            ),
        };
        vec![
            row(
                "Master password",
                "Your other computers take the new one when they next sync.",
                ui::button("password", "Change master password…").on_click(cx.listener(
                    |this, _, window, cx| this.open(window, cx, password::ChangePassword::new),
                )),
                window,
            ),
            file,
            row(
                "Take back control",
                "For when somebody else has changed your vault. It needs your recovery file.",
                ui::button("take-back", "Take back control…").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.open(window, cx, recovery::RecoveryDialog::take_back)
                    },
                )),
                window,
            ),
        ]
    }

    fn vault_page(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        let typed = self.name.read(cx).value().trim().to_string();
        let name = row(
            "Name",
            format!("Shown on all your computers. {}", vaults::NAME_IS_SEEN),
            div()
                .flex()
                .gap_2()
                .max_w_full()
                .child(
                    div()
                        .w(theme::at(220.))
                        .min_w_0()
                        .child(ui::input(&self.name).aria_label("Name")),
                )
                .child(
                    ui::button("rename", "Rename")
                        .disabled(typed.is_empty() || typed == self.name_shown)
                        .on_click(cx.listener(|this, _, _, cx| this.rename(cx))),
                ),
            window,
        );
        let import = row(
            "Import",
            "Bring logins from a browser, another password manager or a Voult export.",
            ui::button("import", "Import…").on_click(
                cx.listener(|this, _, window, cx| this.open(window, cx, import::ImportDialog::new)),
            ),
            window,
        );
        let export = row(
            "Export",
            "Save a copy of everything in the vault to a file.",
            ui::button("export", "Export…").on_click(
                cx.listener(|this, _, window, cx| this.open(window, cx, export::ExportDialog::new)),
            ),
            window,
        );
        let remove = row(
            "Remove from this computer",
            "Delete the vault from this computer, for example before giving it away.",
            ui::button("remove-vault", "Remove from this computer\u{2026}")
                .careful()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open(window, cx, remove::RemoveHere::new)
                })),
            window,
        );
        let mut rows = vec![section("This vault")];
        rows.extend(card(vec![name]));
        rows.push(section("Your data"));
        rows.extend(card(vec![import, export]));
        rows.push(section("Removal"));
        rows.extend(card(vec![remove]));
        rows
    }

    /// The local network first, then the mailbox in Drive or Dropbox.
    fn sync_page(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let session = daemon::session(cx);
        let Some(sync) = session.read(cx).status.as_ref().map(|s| s.sync.clone()) else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        if let Some(settings) = self.settings {
            let mut about =
                String::from("Changes go straight from one to the other while both are on.");
            if settings.sync_nearby && sync.nearby > 0 {
                about.push_str(&match sync.nearby {
                    1 => " 1 is connected now.".into(),
                    n => format!(" {n} are connected now."),
                });
            }
            let nearby = toggle_row(
                "Sync with my computers on the same network",
                about,
                ui::switch(
                    "nearby",
                    "Sync with my computers on the same network",
                    settings.sync_nearby,
                    cx.listener(|this, _, _, cx| {
                        this.change(|s| s.sync_nearby = !s.sync_nearby, cx)
                    }),
                ),
            );
            rows.push(section("Your network"));
            rows.extend(card(vec![nearby]));
        }
        let head = section("Drive or Dropbox");
        let mailbox =
            match sync.mailbox {
                Some(_) => {
                    rows.push(head);
                    let mut parts = vec![self.connected(&sync, cx)];
                    // Signing in again: how far the browser is.
                    if self.mailbox.read(cx).waiting(cx) {
                        parts.push(div().child(self.mailbox.clone()));
                    }
                    parts.push(div().px(INSET).py_3().child(
                        muted("It only ever holds encrypted data.").text_size(theme::SMALL),
                    ));
                    parts
                }
                None => {
                    rows.push(
                        head.child(
                            muted(
                                "Connect your own Drive or Dropbox to back up your vault and sync \
                             computers that are not on together. It only ever holds encrypted \
                             data.",
                            )
                            .max_w(theme::at(560.)),
                        ),
                    );
                    vec![div().child(self.mailbox.clone())]
                }
            };
        rows.extend(card(mailbox));
        rows
    }

    /// The account in use: how it is doing and what can be done with it.
    fn connected(&self, sync: &SyncStatus, cx: &mut Context<Self>) -> Div {
        let Some(provider) = sync.mailbox else {
            return div();
        };
        let name = provider_name(provider);
        // Re-read on every frame, and the shell draws one now and then.
        let state = match sync.state {
            SyncState::Syncing => "Syncing…".into(),
            SyncState::Waiting => "Trying again by itself.".into(),
            SyncState::SignInNeeded => "The sign-in has expired.".into(),
            _ => match sync.last_ms {
                Some(ms) => format!("Synced {}", ui::ago(ms)),
                None => "Synced".into(),
            },
        };
        let expired = sync.state == SyncState::SignInNeeded;
        let state = match expired {
            true => warning(state),
            false => div().child(muted(state)),
        }
        .text_size(theme::SMALL);
        let title = ui::text(format!("Connected to {name}")).font_weight(FontWeight::MEDIUM);
        // While the browser is being waited for, the row below has the buttons.
        if self.mailbox.read(cx).waiting(cx) {
            return entry("cloud", title, state, div());
        }
        let mailbox = self.mailbox.clone();
        let buttons = actions()
            .child(match expired {
                true => {
                    ui::button("again", "Sign in again")
                        .primary()
                        .on_click(move |_, window, cx| {
                            mailbox.update(cx, |m, cx| m.connect(provider, window, cx))
                        })
                }
                false => ui::button("sync", "Sync now")
                    // Stays focusable while it runs.
                    .busy(sync.state == SyncState::Syncing)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.send(Request::SyncNow, cx, |_, _| {})),
                    ),
            })
            .child(
                ui::button("disconnect", "Disconnect")
                    .careful()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ask(
                            format!("Disconnect {name}?"),
                            "This computer stops syncing through it, and changes made here are \
                             no longer backed up.",
                            "Disconnect",
                            Request::DisconnectMailbox,
                            window,
                            cx,
                        )
                    })),
            );
        entry("cloud", title, state, buttons)
    }

    /// Only once there is one: the browser's "Never for this site" makes them.
    fn never_list(&self, cx: &mut Context<Self>) -> Vec<Div> {
        if self.never.is_empty() {
            return Vec::new();
        }
        let head = section("Never for this site");
        let sites = self.never.iter().enumerate().map(|(i, origin)| {
            let shown = ui::shown(origin.clone());
            let origin = origin.clone();
            div()
                .flex()
                .items_center()
                .gap_3()
                .px(INSET)
                .py_2()
                .child(ui::text(shown.clone()).flex_1().min_w_0().truncate())
                .child(
                    ui::button(("forget-never", i), "Remove")
                        .name(format!("Remove {shown}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let origin = origin.clone();
                            this.send(Request::ForgetNeverSite { origin }, cx, |this, cx| {
                                this.load_never(cx)
                            });
                        })),
                )
        });
        std::iter::once(head).chain(card(sites.collect())).collect()
    }

    fn browser_list(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let mut rows = vec![section("Allowed browsers")];
        rows.extend(crate::sandboxed::warning().map(|text| warning(text).pb_4()));
        let Some(browsers) = &self.browsers else {
            rows.extend(card(vec![div().px(INSET).py_4().child(muted("Loading…"))]));
            return rows;
        };
        if browsers.is_empty() {
            rows.extend(card(vec![div().flex().py(theme::at(40.)).child(
                ui::empty_with(
                    "globe",
                    "No browser can use Voult yet",
                    "Add the Voult extension; it asks here the first time.",
                ),
            )]));
            return rows;
        }
        let listed = browsers.iter().enumerate().map(|(i, b)| {
            let name = ui::short_name(&b.name);
            let (id, title) = (b.id.clone(), format!("Remove {name}?"));
            let remove = ui::button(("remove-browser", i), "Remove…")
                .name(format!("Remove {name}"))
                .careful()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.ask(
                        title.clone(),
                        "It can no longer fill or save logins. It has to ask again.",
                        "Remove",
                        Request::RemoveBrowser {
                            browser: id.clone(),
                        },
                        window,
                        cx,
                    )
                }));
            entry(
                "globe",
                ui::text(name.clone())
                    .truncate()
                    .font_weight(FontWeight::MEDIUM),
                muted(format!("Allowed {}", ui::date(b.approved_ms))).text_size(theme::SMALL),
                div().child(remove),
            )
        });
        rows.extend(card(listed.collect()));
        rows
    }
}
