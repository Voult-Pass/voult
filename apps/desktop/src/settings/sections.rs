//! What stands on each page of Settings.

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use voult_proto::app::{Request, Settings, SyncState, SyncStatus};

use super::common::{actions, muted, provider_name, row, section, warning};
use super::{Section, SettingsScreen, export, import, password, recovery, remove};
use crate::daemon;
use crate::theme::{self, color};
use crate::ui::{self, Stop};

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

/// The usual values and the one in use, which may have been set elsewhere.
fn stops(usual: &[u32], now: u32) -> (Vec<u32>, usize) {
    let mut values = usual.to_vec();
    let at = values.binary_search(&now).unwrap_or_else(|at| {
        values.insert(at, now);
        at
    });
    (values, at)
}

/// A setting that is a length of time: what it does now as a sentence, with
/// what can be said against it below, then the slider over the whole width.
fn time(sentence: Div, about: &'static str, slider: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(theme::at(18.))
        .pb(theme::at(24.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(theme::at(2.))
                .child(sentence)
                .child(muted(about)),
        )
        .child(div().max_w(theme::at(640.)).child(slider))
}

/// "Locks after **15 minutes** away.", also as one text for a screen reader.
fn sentence(id: &'static str, before: &str, value: String, after: &str) -> Div {
    div().child(
        div()
            .id(id)
            .role(Role::Label)
            .aria_value(format!("{before} {value}{after}"))
            .flex()
            .flex_wrap()
            .gap_x(theme::at(5.))
            .text_size(theme::SECTION)
            .child(before.to_string())
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{value}{after}")),
            ),
    )
}

impl SettingsScreen {
    /// The rows of the page that is open.
    pub(super) fn rows(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        match self.section {
            Section::Locking => match self.settings {
                Some(settings) => self.locking(settings, window, cx),
                None => Vec::new(),
            },
            Section::Password => self.password_page(window, cx),
            Section::Sync => {
                let session = daemon::session(cx);
                let sync = session.read(cx).status.as_ref().map(|s| s.sync.clone());
                sync.map(|sync| self.syncing(&sync, cx))
                    .into_iter()
                    .collect()
            }
            Section::Browsers => std::iter::once(self.browser_list(cx))
                .chain(self.never_list(cx))
                .collect(),
            Section::Vault => self.vault_page(window, cx),
            // A screen of its own.
            Section::Devices => Vec::new(),
        }
    }

    fn locking(&self, settings: Settings, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
        let away = settings.idle_minutes;
        let toggle = row(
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
            window,
        );
        let (minutes, at) = stops(&IDLE, away.unwrap_or(IDLE_USUAL));
        let idle = ui::slider(
            "idle",
            "Lock after",
            minutes
                .iter()
                .map(|&m| Stop {
                    label: short_minutes(m).into(),
                    spoken: long_minutes(m).into(),
                })
                .collect(),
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
                sentence("idle-now", "Locks after", long_minutes(minutes), " away."),
                "Away means that nobody has used this computer.",
                idle,
            ),
            None => time(
                sentence("idle-now", "Stays open", "while you are away".into(), "."),
                "Anyone at this computer can read your passwords until the screen locks.",
                idle,
            ),
        };
        let (seconds, at) = stops(&CLIPBOARD, settings.clear_clipboard_seconds);
        let clear = ui::slider(
            "clear",
            "Clear the clipboard after",
            seconds
                .iter()
                .map(|&s| Stop {
                    label: short_seconds(s).into(),
                    spoken: long_seconds(s).into(),
                })
                .collect(),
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
        let clear = time(
            sentence(
                "clear-now",
                "A copied password is cleared after",
                long_seconds(settings.clear_clipboard_seconds),
                ".",
            ),
            "Clipboard history tools may keep their own copy of what you copy.",
            clear,
        );
        vec![
            toggle,
            idle,
            div()
                .border_t_1()
                .border_color(color(theme::HAIRLINE))
                .pt(theme::at(24.))
                .child(clear),
        ]
    }

    fn password_page(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Div> {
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
        vec![
            row(
                "Master password",
                "Your other computers take the new one when they next sync.",
                ui::button("password", "Change master password…").on_click(cx.listener(
                    |this, _, window, cx| this.open(window, cx, password::ChangePassword::new),
                )),
                window,
            ),
            row(
                "Recovery file",
                "It opens your vault if you forget your password. Replace it if someone else \
                 may have seen it.",
                if lost { replace.primary() } else { replace },
                window,
            )
            .when(lost, |d| d.child(warning(ui::RECOVERY_LOST))),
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
        vec![
            row(
                "Name",
                "Shown on all your computers.",
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .w(theme::at(220.))
                            .child(ui::input(&self.name).aria_label("Name")),
                    )
                    .child(
                        ui::button("rename", "Rename")
                            .disabled(typed.is_empty() || typed == self.name_shown)
                            .on_click(cx.listener(|this, _, _, cx| this.rename(cx))),
                    ),
                window,
            ),
            row(
                "Import",
                "Bring logins from a browser, another password manager or a Voult export.",
                ui::button("import", "Import…").on_click(cx.listener(|this, _, window, cx| {
                    this.open(window, cx, import::ImportDialog::new)
                })),
                window,
            ),
            row(
                "Export",
                "Save a copy of everything in the vault to a file.",
                ui::button("export", "Export…").on_click(cx.listener(|this, _, window, cx| {
                    this.open(window, cx, export::ExportDialog::new)
                })),
                window,
            ),
            row(
                "Remove from this computer",
                "Delete the vault from this computer, for example before giving it away.",
                ui::button("remove-vault", "Remove from this computer\u{2026}")
                    .careful()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open(window, cx, remove::RemoveHere::new)
                    })),
                window,
            ),
        ]
    }

    pub(super) fn syncing(&self, sync: &SyncStatus, cx: &mut Context<Self>) -> Div {
        let part = section("Sync");
        let part = match self.settings {
            Some(settings) => part.child(ui::switch(
                "nearby",
                "Sync with my computers on the same network",
                settings.sync_nearby,
                cx.listener(|this, _, _, cx| this.change(|s| s.sync_nearby = !s.sync_nearby, cx)),
            )),
            None => part,
        };
        let Some(provider) = sync.mailbox else {
            return part
                .child(muted(
                    "Connect your own Drive or Dropbox to back up your vault and sync \
                     computers that are not on together. It only ever holds encrypted data.",
                ))
                .child(self.mailbox.clone());
        };
        let name = provider_name(provider);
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
        let part = part
            .child(ui::text(format!("Connected to {name}")))
            .child(match expired {
                true => warning(state).into_any_element(),
                false => muted(state).into_any_element(),
            });
        if self.mailbox.read(cx).waiting(cx) {
            return part.child(self.mailbox.clone());
        }
        let mailbox = self.mailbox.clone();
        part.child(
            actions()
                .child(match expired {
                    true => ui::button("again", "Sign in again").primary().on_click(
                        move |_, window, cx| {
                            mailbox.update(cx, |m, cx| m.connect(provider, window, cx))
                        },
                    ),
                    false => ui::button("sync", "Sync now").on_click(
                        cx.listener(|this, _, _, cx| this.send(Request::SyncNow, cx, |_, _| {})),
                    ),
                })
                .child(ui::button("disconnect", "Disconnect").on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.ask(
                            format!("Disconnect {name}?"),
                            "This computer stops syncing through it, and changes made here \
                                 are no longer backed up.",
                            "Disconnect",
                            Request::DisconnectMailbox,
                            window,
                            cx,
                        )
                    },
                ))),
        )
    }

    /// Only once there is one: the browser's "Never for this site" makes them.
    pub(super) fn never_list(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.never.is_empty() {
            return None;
        }
        let part = section("Never for this site")
            .child(muted("Voult does not offer to save logins on these sites."));
        Some(
            part.children(self.never.iter().enumerate().map(|(i, origin)| {
                let shown = ui::shown(origin.clone());
                let origin = origin.clone();
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_3()
                    .min_h(theme::CONTROL_HEIGHT)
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
            })),
        )
    }

    pub(super) fn browser_list(&self, cx: &mut Context<Self>) -> Div {
        let part = section("Browsers").children(crate::sandboxed::warning().map(warning));
        let Some(browsers) = &self.browsers else {
            return part.child(muted("Loading…"));
        };
        if browsers.is_empty() {
            return part.child(muted(
                "No browser can use Voult yet. Add the Voult extension; it asks here the \
                 first time.",
            ));
        }
        part.children(browsers.iter().enumerate().map(|(i, b)| {
            let name = ui::short_name(&b.name);
            let (id, title) = (b.id.clone(), format!("Remove {name}?"));
            // An id of its own: two browsers may read the same.
            div()
                .id(("browser", i))
                .flex()
                .items_center()
                .gap_3()
                .h(theme::ROW)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(ui::text(name.clone()).truncate())
                        .child(
                            muted(format!("Allowed {}", ui::date(b.approved_ms)))
                                .text_size(theme::SMALL),
                        ),
                )
                .child(
                    ui::button(("remove-browser", i), "Remove")
                        .name(format!("Remove {name}"))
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
                        })),
                )
        }))
    }
}
