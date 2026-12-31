//! The unlock form, alone in the `--unlock` window or in place in the main
//! window, and the way back in with a recovery file.

use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use voult_core::VaultId;
use voult_proto::app::{LockedBy, Request, VaultEntry};
use voult_proto::{Code, Error};
use zeroize::Zeroizing;

use crate::daemon;
use crate::scene;
use crate::settings::common::{Opened, PairEvent, PasswordPair};
use crate::settings::files::{just_asked, pick_file};
use crate::settings::remove::RemoveHere;
use crate::setup::{apart, back_button, centre, centred, near, page, says};
use crate::ui::{self, SecretEvent, SecretField, keys::Back};
use crate::vaults::{self, Look, Switcher};

/// A recovery file is under 2 KiB; re-saved by other software, still small.
const MAX_FILE: u64 = 1024 * 1024;

#[derive(PartialEq)]
enum Stage {
    Password,
    /// "Forgot password?": the recovery file, or removing the vault.
    Forgot,
    ChooseFile,
    NewPassword,
}

pub struct UnlockForm {
    /// The vault this form was made for. What is typed here is for no other.
    vault: Option<VaultId>,
    /// Why the password is wanted, where a question waits behind it.
    asked: Option<SharedString>,
    switcher: Entity<Switcher>,
    /// The chosen recovery file is that of another vault on this computer.
    other: Option<(VaultId, SharedString)>,
    stage: Stage,
    password: Entity<SecretField>,
    new: Entity<PasswordPair>,
    /// "Remove from this computer".
    remove: Option<Opened>,
    /// The recovery file opens the vault: wiped when the form goes.
    file: Option<Zeroizing<Vec<u8>>>,
    choose: FocusHandle,
    busy: bool,
    /// Waiting for the file chooser; replaced or dropped, its answer is moot.
    chooser: Option<Task<()>>,
    /// Reading a chosen file and asking the daemon whether it opens the vault.
    checking: Option<Task<()>>,
    error: Option<SharedString>,
    _subs: Vec<Subscription>,
}

impl UnlockForm {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| SecretField::new("Master password", cx).tall());
        let new = cx.new(|cx| {
            PasswordPair::new("New master password", "Repeat new password", window, cx).tall(cx)
        });
        let subs = vec![
            cx.subscribe(&password, |this: &mut Self, _, event, cx| match event {
                SecretEvent::Changed => {
                    scene::charge(cx);
                    this.error = None;
                    cx.notify();
                }
                SecretEvent::Submit => this.unlock(cx),
            }),
            cx.subscribe_in(&new, window, |this, _, event, window, cx| match event {
                PairEvent::Changed => {
                    this.error = None;
                    cx.notify();
                }
                PairEvent::Submit => this.reset(window, cx),
            }),
            // Why it is locked arrives with the status, after the form.
            cx.observe(&daemon::session(cx), |_, _, cx| cx.notify()),
        ];
        password.focus_handle(cx).focus(window, cx);
        // Only the main window has a place to add one.
        let add = *cx.global::<crate::Mode>() == crate::Mode::Main;
        Self {
            vault: daemon::session(cx).read(cx).vault(),
            asked: None,
            switcher: cx.new(|cx| Switcher::new(Look::Door, add, cx)),
            other: None,
            stage: Stage::Password,
            password,
            new,
            remove: None,
            file: None,
            choose: cx.focus_handle(),
            busy: false,
            chooser: None,
            checking: None,
            error: None,
            _subs: subs,
        }
    }

    pub fn vault(&self) -> Option<VaultId> {
        self.vault
    }

    /// Says what the password is wanted for.
    pub fn asked(&mut self, why: Option<SharedString>, cx: &mut Context<Self>) {
        if self.asked != why {
            self.asked = why;
            cx.notify();
        }
    }

    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        self.password.update(cx, |f, cx| f.set_read_only(busy, cx));
        self.new.update(cx, |p, cx| p.set_read_only(busy, cx));
        cx.notify();
    }

    fn unlock(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.password.read(cx).is_empty() {
            return;
        }
        let Some(vault) = self.vault else { return };
        let password = self.password.read(cx).text();
        self.error = None;
        self.set_busy(true, cx);
        let reply = daemon::request(cx, Request::Unlock { vault, password });
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            let _ = this.update(cx, |this, cx| {
                this.set_busy(false, cx);
                match reply {
                    Ok(_) => this.password.update(cx, |f, cx| f.clear(cx)),
                    Err(e) => {
                        this.fail(e, cx);
                        this.password.update(cx, |f, cx| f.refuse(cx));
                        scene::shake(cx);
                    }
                }
            });
        })
        .detach();
    }

    fn fail(&mut self, error: Error, cx: &mut Context<Self>) {
        self.error = Some(match error.code {
            // A locked computer still has the old password after a change elsewhere.
            Code::WrongPassword => "Wrong password. If you changed it on another computer, \
                                    use the old one here once."
                .into(),
            _ => error.message.into(),
        });
        cx.notify();
    }

    fn show(&mut self, stage: Stage, window: &mut Window, cx: &mut Context<Self>) {
        (self.error, self.other) = (None, None);
        // Leaving the step abandons what it was waiting for.
        (self.chooser, self.checking) = (None, None);
        match stage {
            Stage::Password => self.password.focus_handle(cx).focus(window, cx),
            Stage::Forgot | Stage::ChooseFile => self.choose.focus(window, cx),
            Stage::NewPassword => self.new.focus_handle(cx).focus(window, cx),
        }
        if stage != Stage::NewPassword {
            self.file = None;
            self.new.update(cx, |p, cx| p.clear(cx));
        }
        self.stage = stage;
        cx.notify();
    }

    /// `Esc`: one step back, never discarding typed text. On the first step it
    /// is not ours, and closes the small window.
    fn back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        if self.stage == Stage::Password {
            return cx.propagate();
        }
        let typed = self.new.read(cx).typed(cx);
        if !self.busy && !typed {
            self.show(Stage::Password, window, cx);
        }
    }

    fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Pressing again opens a new chooser: the last may never answer.
        if just_asked() {
            return;
        }
        let path = pick_file("Open recovery file", cx);
        self.chooser = Some(cx.spawn_in(window, async move |this, cx| {
            let chosen = path.await;
            let _ = this.update_in(cx, |this, window, cx| match chosen {
                Ok(Some(path)) => this.load(vec![path], window, cx),
                Ok(None) => {}
                Err(_) => {
                    this.error =
                        Some("The file chooser did not open. Drop the file here instead.".into());
                    cx.notify();
                }
            });
        }));
    }

    /// Reads a chosen or dropped file and asks whether it opens this computer,
    /// before asking for a new password.
    fn load(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        if self.busy {
            return;
        }
        // Without this a file dropped on the password step would keep the old
        // one in place while the new one is checked.
        self.show(Stage::ChooseFile, window, cx);
        let read = cx.background_spawn(async move {
            if std::fs::metadata(&path).ok()?.len() > MAX_FILE {
                return None;
            }
            let file = std::fs::read(&path).ok().map(Zeroizing::new)?;
            // Which vault it opens is written in it. The key is dropped, wiped,
            // at once.
            let vault = voult_core::recovery::parse(&file).ok().map(|f| f.vault_id);
            Some((file, vault))
        });
        let selected = self.vault;
        self.checking = Some(cx.spawn_in(window, async move |this, cx| {
            let checked = async {
                let unreadable = || Error {
                    code: Code::RecoveryFile,
                    message: "That file could not be read as a recovery file.".into(),
                };
                let (file, of) = read.await.ok_or_else(unreadable)?;
                // Said by name instead of "not the file for this vault".
                let elsewhere = this.update(cx, |this, cx| {
                    let session = daemon::session(cx);
                    let found = of_another(of, selected, session.read(cx).vaults());
                    this.other = found.map(|v| (v.id, vaults::display_name(&v.name)));
                    this.other.as_ref().map(|(_, name)| {
                        let name = ui::short_name(name);
                        Error {
                            code: Code::RecoveryFile,
                            message: format!("This recovery file is for {name}."),
                        }
                    })
                });
                if let Ok(Some(error)) = elsewhere {
                    return Err(error);
                }
                let asked = this.update(cx, |_, cx| {
                    let file = voult_proto::Bytes::new(file.to_vec());
                    daemon::request(cx, Request::CheckRecoveryFile { file })
                });
                asked.map_err(|_| unreadable())?.await.map(|_| file)
            }
            .await;
            let _ = this.update_in(cx, |this, window, cx| match checked {
                Ok(file) => {
                    this.show(Stage::NewPassword, window, cx);
                    this.file = Some(file);
                }
                Err(e) => {
                    this.checking = None;
                    this.fail(e, cx);
                }
            });
        }));
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.new.read(cx).is_empty(cx) {
            return;
        }
        let new = match self.new.read(cx).password(cx) {
            Ok(new) => new,
            Err(why) => {
                self.error = Some(why.into());
                return cx.notify();
            }
        };
        let Some(file) = &self.file else { return };
        let request = Request::ResetPassword {
            file: voult_proto::Bytes::new(file.to_vec()),
            new,
        };
        self.error = None;
        self.set_busy(true, cx);
        let reply = daemon::request(cx, request);
        cx.spawn_in(window, async move |this, cx| {
            let reply = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.set_busy(false, cx);
                match reply {
                    Ok(_) => ui::toast(cx, "Master password changed."),
                    Err(e) if e.code == Code::RecoveryFile => {
                        this.show(Stage::ChooseFile, window, cx);
                        this.fail(e, cx);
                    }
                    Err(e) => this.fail(e, cx),
                }
            });
        })
        .detach();
    }
}

impl Render for UnlockForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error = self.error.clone().map(|e| near(ui::error_line(e)));
        let busy = self.busy;
        let back = back_button()
            .disabled(busy)
            .on_click(cx.listener(|this, _, window, cx| this.show(Stage::Password, window, cx)));
        let session = daemon::session(cx);
        let session = session.read(cx);
        let locked_by = session.status.as_ref().and_then(|s| s.locked_by);
        let several = session.vaults().len() > 1;
        let waits = (session.vaults().iter()).any(|v| Some(v.id) == self.vault && !v.opened);
        let name = vaults::selected_name(cx);
        // A window too low for it all (large text in a small one) must still
        // show the password field: nothing scrolls there by itself. The name
        // is cut shorter and the switcher goes to the end.
        let low = window.viewport_size().height < window.rem_size() * 24.;
        let title: SharedString = match &name {
            Some(name) if low && name.chars().count() > 18 => {
                let short: String = name.chars().take(18).collect();
                format!("Unlock {short}\u{2026}").into()
            }
            Some(name) => format!("Unlock {name}").into(),
            None => "Unlock Voult".into(),
        };
        let name = name.unwrap_or_else(|| "your vault".into());
        let sheet = match self.stage {
            Stage::Password => page(title)
                .landing()
                .children((several && !low).then(|| near(self.switcher.clone())))
                .children(locked_by.map(|why| near(says(why_locked(why)).text_center())))
                .children(
                    (self.asked.clone().filter(|_| !low))
                        .map(|why| near(ui::text(why).text_center())),
                )
                .children(waits.then(|| near(says("Syncs after you unlock it.").text_center())))
                .child(apart(self.password.clone()))
                .children(error)
                .child(near(
                    ui::button("unlock", if busy { "Unlocking…" } else { "Unlock" })
                        .door()
                        .full()
                        .disabled(self.password.read(cx).is_empty())
                        .busy(busy)
                        .on_click(cx.listener(|this, _, _, cx| this.unlock(cx))),
                ))
                .child(centre(
                    ui::button("forgot", "Forgot password?")
                        .link()
                        .disabled(busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.show(Stage::Forgot, window, cx)),
                        ),
                ))
                .children((self.asked.clone().filter(|_| low)).map(|why| near(ui::text(why))))
                .children((several && low).then(|| near(self.switcher.clone()))),
            Stage::Forgot => page("Forgot password?")
                .way_out(back)
                .child(near(says(format!(
                    "Your recovery file opens {name} and lets you choose a new password. \
                     Without it, {name} on this computer cannot be opened.",
                ))))
                .child(apart(
                    ui::button("recover", "Use recovery file")
                        .door()
                        .full()
                        .focus(&self.choose)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.show(Stage::ChooseFile, window, cx)
                        })),
                ))
                .child(near(
                    ui::button("remove-vault", "Remove from this computer\u{2026}")
                        .careful()
                        .tall()
                        .full()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.remove = Some(Opened::open(
                                |this: &mut Self| &mut this.remove,
                                window,
                                cx,
                                RemoveHere::new,
                            ));
                            cx.notify();
                        })),
                )),
            Stage::ChooseFile => page("Use your recovery file")
                .way_out(back)
                .child(near(says(
                    "Choose your newest recovery file, or drop it on this window.",
                )))
                .children(error)
                .children(self.other.as_ref().map(|(id, name)| {
                    let id = *id;
                    let name = ui::short_name(name);
                    // A long name would not fit on the button.
                    let label = match name.chars().count() <= 24 {
                        true => format!("Switch to {name}"),
                        false => "Switch to that vault".into(),
                    };
                    near(
                        ui::button("switch-to", label)
                            .name(format!("Switch to {name}"))
                            .tall()
                            .full()
                            .on_click(move |_, _, cx| vaults::switch_to(Some(id), cx)),
                    )
                }))
                .child(apart(
                    ui::button("choose", "Choose file…")
                        .door()
                        .full()
                        .focus(&self.choose)
                        .on_click(cx.listener(|this, _, window, cx| this.choose_file(window, cx))),
                ))
                .children(
                    self.checking
                        .is_some()
                        .then(|| near(says("Checking the file\u{2026}"))),
                ),
            Stage::NewPassword => page("Choose a new password")
                .way_out(back)
                .child(apart(self.new.clone()))
                .children(error)
                .child(near(
                    ui::button(
                        "reset",
                        if busy {
                            "Changing…"
                        } else {
                            "Change password"
                        },
                    )
                    .door()
                    .full()
                    .disabled(self.new.read(cx).is_empty(cx))
                    .busy(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.reset(window, cx))),
                )),
        };
        div()
            .id("unlock")
            .key_context("Dialog")
            .on_action(cx.listener(Self::back))
            .size_full()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.load(paths.paths().to_vec(), window, cx)
            }))
            .when(busy, |d| d.cursor(CursorStyle::Arrow))
            .child(centred("unlock-column", sheet, window))
            .children(self.remove.as_ref().map(Opened::view))
    }
}

fn why_locked(by: LockedBy) -> &'static str {
    match by {
        LockedBy::User => "You locked Voult.",
        LockedBy::Idle => "Locked after a while without use.",
        LockedBy::Screen => "Locked with your screen.",
        LockedBy::Sleep => "Locked when the computer went to sleep.",
        LockedBy::Switched => "Locked when you switched to another vault.",
    }
}

/// The vault here that a recovery file opens, if it is not the selected one.
fn of_another(
    file: Option<VaultId>,
    selected: Option<VaultId>,
    vaults: &[VaultEntry],
) -> Option<&VaultEntry> {
    let file = file.filter(|_| file != selected)?;
    vaults.iter().find(|v| v.id == file)
}

#[cfg(test)]
mod tests {
    // Not `super::*`: `gpui::*` brings in a `test` macro that shadows the built-in one.
    use voult_core::VaultId;

    use super::of_another;
    use crate::vaults::tests::vault;

    #[test]
    fn a_file_of_another_vault_here_is_known() {
        let vaults = [vault(1, "Personal"), vault(2, "Work")];
        let (a, b) = (Some(VaultId([1; 32])), Some(VaultId([2; 32])));
        assert_eq!(of_another(a, b, &vaults), Some(&vaults[0]));
        assert_eq!(of_another(b, b, &vaults), None);
        // Of a vault that is not here, or not readable: the daemon says.
        assert_eq!(of_another(Some(VaultId([9; 32])), b, &vaults), None);
        assert_eq!(of_another(None, b, &vaults), None);
    }
}
