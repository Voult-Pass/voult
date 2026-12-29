//! How the editor looks: a head with the title, the fields in a column that
//! scrolls and follows the keyboard, and a foot with Cancel and Save.

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::input::{Copy, Cut, IndentInline, InputState, OutdentInline};
use gpui_component::scroll::ScrollableElement as _;
use voult_core::items::{ItemType, SsoProvider, SsoSignIn};
use voult_proto::Text;

use super::{Editor, EditorEvent, Password};
use crate::items::common::{self, COLUMN, caption};
use crate::items::model;
use crate::theme::{self, color};
use crate::ui;

const PROVIDERS: [SsoProvider; 13] = [
    SsoProvider::Google,
    SsoProvider::Github,
    SsoProvider::Apple,
    SsoProvider::Microsoft,
    SsoProvider::Facebook,
    SsoProvider::X,
    SsoProvider::Linkedin,
    SsoProvider::Gitlab,
    SsoProvider::Bitbucket,
    SsoProvider::Discord,
    SsoProvider::Slack,
    SsoProvider::Amazon,
    SsoProvider::Custom,
];

/// Above a part, in pixels at the usual text size.
const BETWEEN_FIELDS: f32 = 16.;
const BETWEEN_GROUPS: f32 = 24.;

/// One step of the form's column: something that scrolls into view as a whole.
fn part(above: f32, content: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w_full()
        .max_w(COLUMN)
        // Also the room for focus rings, which scrolling would clip.
        .px_6()
        .pt(theme::at(above))
        .child(content)
}

/// A field with its remove button inside, so that every field of the form is as
/// wide as every other.
fn removable(
    state: &Entity<InputState>,
    name: String,
    remove: ui::Button,
) -> impl IntoElement + use<> {
    // The input pads its suffix; pull the button to where the eye of the
    // password field stands.
    let remove = div().mr(theme::at(-12.)).child(remove);
    ui::input(state).aria_label(name).suffix(remove)
}

/// "Add website" and the like. The button's icon stands on the fields' left
/// edge; its own padding hangs out to the left.
fn add(button: ui::Button) -> Div {
    div()
        .flex()
        .ml(theme::at(-14.))
        .pt_1()
        .child(button.ghost().icon("plus"))
}

impl Editor {
    /// What "Change", "Remove" and the ways back do.
    fn set_mode(
        cx: &mut Context<Self>,
        to: Password,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _, window, cx| {
            this.mode = to;
            this.generator.update(cx, |g, cx| g.reset(cx));
            this.password.update(cx, |field, cx| {
                field.clear(cx);
                match to {
                    Password::Replace => field.focus_handle(cx).focus(window, cx),
                    _ => this.password_part.focus(window, cx),
                }
            });
            this.changed(cx);
        })
    }

    /// The login's password: kept, removed, or typed and generated.
    fn password_parts(&self, parts: &mut Vec<Div>, cx: &mut Context<Self>) {
        // What stands in the field's place while nothing is typed.
        let fixed = |words: &'static str| {
            div()
                .flex()
                .flex_1()
                .items_center()
                .min_w(theme::at(160.))
                .h(theme::CONTROL_HEIGHT)
                .px_3()
                .rounded(theme::RADIUS)
                .bg(color(theme::WELL))
                .text_color(color(theme::MUTED))
                .child(ui::text(words).truncate())
        };
        let row = || div().flex().flex_wrap().items_center().gap_2();
        let labelled =
            |control: Div| ui::labelled("Password", control).track_focus(&self.password_part);
        match self.mode {
            Password::Keep => parts.push(part(
                BETWEEN_FIELDS,
                labelled(
                    row()
                        .child(fixed("Unchanged"))
                        .child(
                            ui::button("new-password", "Change")
                                .name("Change password")
                                .on_click(Self::set_mode(cx, Password::Replace)),
                        )
                        .child(
                            ui::button("remove-password", "Remove")
                                .ghost()
                                .name("Remove password")
                                .on_click(Self::set_mode(cx, Password::Remove)),
                        ),
                ),
            )),
            Password::Remove => parts.push(part(
                BETWEEN_FIELDS,
                labelled(
                    row().child(fixed("Removed when you save")).child(
                        ui::button("keep-password", "Keep it")
                            .on_click(Self::set_mode(cx, Password::Keep)),
                    ),
                ),
            )),
            Password::Replace => {
                let button = self.generator.update(cx, |g, cx| g.button(cx));
                let field = div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(self.password.clone()))
                    .child(button);
                let strength = self.generator.read(cx).strength();
                let keep = self.before.has_password.then(|| {
                    ui::button("keep-password", "Keep the current one")
                        .link()
                        .on_click(Self::set_mode(cx, Password::Keep))
                });
                // Under the field: how strong it is, and the way back.
                let under = (strength.is_some() || keep.is_some()).then(|| {
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_x_4()
                        .pt_1()
                        // The link sticks out by its padding; keep it on the edge.
                        .pr(theme::at(6.))
                        .child(strength.unwrap_or_else(div))
                        .children(keep)
                });
                parts.push(part(
                    BETWEEN_FIELDS,
                    labelled(div().flex().flex_col().child(field).children(under)),
                ));
                if let Some(panel) = self.generator.update(cx, |g, cx| g.panel(cx)) {
                    let [length, sets] = panel;
                    parts.push(part(8., length));
                    parts.push(part(0., sets));
                }
            }
        }
    }

    fn notes_copied(&self, cx: &mut Context<Self>) {
        let selected = self.notes.read(cx).selected_value();
        if !selected.is_empty() {
            let text = Text::new(selected.to_string());
            // After the input has put it on the clipboard.
            cx.defer(move |cx| ui::clear_later(cx, text));
        }
    }

    fn urls_part(&self, cx: &mut Context<Self>) -> Div {
        let rows = self.urls.iter().enumerate().map(|(i, (state, _))| {
            let remove = ui::icon_button(
                ("remove-url", i),
                "close",
                format!("Remove website {}", i + 1),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                drop(this.urls.remove(i));
                if this.urls.is_empty() {
                    this.add_url("", window, cx);
                }
                let (next, _) = &this.urls[i.min(this.urls.len() - 1)];
                next.update(cx, |s, cx| s.focus(window, cx));
                this.changed(cx);
            }));
            removable(state, format!("Website {}", i + 1), remove)
        });
        let rows = div().flex().flex_col().gap_2().children(rows);
        let more = add(ui::button("add-url", "Add website").on_click(cx.listener(
            |this, _, window, cx| {
                this.add_url("", window, cx);
                if let Some((state, _)) = this.urls.last() {
                    state.update(cx, |s, cx| s.focus(window, cx));
                }
                cx.notify();
            },
        )));
        ui::labelled("Websites", div().flex().flex_col().child(rows).child(more))
    }

    fn sso_part(&self, cx: &mut Context<Self>) -> Div {
        let this = cx.weak_entity();
        let rows = self.sso.iter().enumerate().map(|(i, s)| {
            let this = this.clone();
            let choices = PROVIDERS
                .map(|p| (p, model::provider(p).to_string()))
                .to_vec();
            let picker = common::choose(
                ("provider", i),
                model::provider(s.provider),
                format!("Sign-in {} provider", i + 1),
                choices,
                move |provider, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(s) = this.sso.get_mut(i) {
                            s.provider = provider;
                            this.changed(cx);
                        }
                    });
                },
            );
            let remove = ui::icon_button(
                ("remove-sso", i),
                "close",
                format!("Remove sign-in {}", i + 1),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.sso.remove(i);
                this.sso_part.focus(window, cx);
                this.changed(cx);
            }));
            div()
                .flex()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .w(theme::at(132.))
                        .child(picker),
                )
                .child(div().flex_1().min_w_0().child(removable(
                    &s.account,
                    format!("Sign-in {} account", i + 1),
                    remove,
                )))
        });
        let rows = rows.collect::<Vec<_>>();
        let rows = div().flex().flex_col().gap_2().children(rows);
        let more = add(ui::button("add-sso", "Add sign-in").on_click(cx.listener(
            |this, _, window, cx| {
                let new = SsoSignIn {
                    provider: SsoProvider::Google,
                    account: String::new(),
                };
                this.add_sso(new, window, cx);
                this.changed(cx);
            },
        )));
        ui::labelled(
            "Sign in with another account",
            div().flex().flex_col().child(rows).child(more),
        )
        .track_focus(&self.sso_part)
    }

    fn notes_part(&self, cx: &mut Context<Self>) -> Div {
        match self.notes_ready {
            // Tab moves on: a note needs no indentation, and the keyboard must
            // be able to leave it.
            true => ui::text_area("Notes", &self.notes)
                // Notes are secret: what leaves them by keys or menu is cleared
                // from the clipboard like a password.
                .capture_action(cx.listener(|this, _: &Copy, _, cx| this.notes_copied(cx)))
                .capture_action(cx.listener(|this, _: &Cut, _, cx| this.notes_copied(cx)))
                .capture_action(|_: &IndentInline, window, cx| {
                    cx.stop_propagation();
                    window.focus_next(cx);
                })
                .capture_action(|_: &OutdentInline, window, cx| {
                    cx.stop_propagation();
                    window.focus_prev(cx);
                }),
            false if self.notes_failed => ui::labelled(
                "Notes",
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(self.notes_error.clone().map(ui::error_line))
                    .child(caption("Left as they are.")),
            ),
            false => ui::labelled("Notes", caption("Loading\u{2026}")),
        }
    }

    fn folder_part(&self, cx: &mut Context<Self>) -> Div {
        let this = cx.weak_entity();
        let name = common::folder_name(cx, self.folder);
        let folder = common::choose(
            "folder-choice",
            name.clone(),
            format!("Folder, {name}"),
            common::folder_choices(cx),
            move |folder, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.folder = folder;
                    this.changed(cx);
                });
            },
        );
        // A column, so that it is as wide as the fields.
        ui::labelled("Folder", div().flex().flex_col().child(folder))
    }

    /// Login or note, for a new item: two halves of one control.
    fn kinds(&self, cx: &mut Context<Self>) -> Div {
        let kinds = [(ItemType::Login, "Login"), (ItemType::Note, "Note")];
        let halves = kinds.map(|(kind, label)| {
            let chosen = self.kind == kind;
            let name: SharedString = match chosen {
                true => format!("{label}, chosen").into(),
                false => label.into(),
            };
            let choose = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                this.kind = kind;
                this.changed(cx);
            });
            div()
                .id(label)
                .role(Role::Button)
                .aria_label(name)
                .tab_index(0)
                .flex()
                .items_center()
                .h(theme::at(30.))
                .px(theme::at(14.))
                .rounded(px(6.))
                .cursor_pointer()
                .font_weight(FontWeight::MEDIUM)
                .map(|d| match chosen {
                    // Every state needs a hover style, or GPUI leaves it lit.
                    true => d
                        .bg(color(theme::CONTROL))
                        .hover(|s| s.bg(color(theme::CONTROL))),
                    false => d
                        .text_color(color(theme::MUTED))
                        .hover(|s| s.text_color(color(theme::TEXT))),
                })
                .focus_visible(ui::focus_ring)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(choose)
                .child(label)
        });
        div()
            .flex()
            .flex_none()
            .gap_1()
            .p(theme::at(3.))
            .rounded(theme::RADIUS)
            .bg(color(theme::WELL))
            .children(halves)
    }

    fn head(&self, cx: &mut Context<Self>) -> Div {
        let title = match self.item {
            Some(_) => "Edit item",
            None => "New item",
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x_4()
            .gap_y_2()
            .min_h(theme::CONTROL_HEIGHT)
            .child(
                ui::text(title)
                    .text_size(theme::SECTION)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .when(self.item.is_none(), |d| d.child(self.kinds(cx)))
    }

    fn parts(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let name = Styled::h(ui::input(&self.title), theme::DOOR_CONTROL)
            .aria_label("Name")
            .text_size(theme::SECTION);
        let missing = self
            .name_missing
            .then(|| ui::error_line("Give it a name first."));
        let name = ui::labelled(
            "Name",
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(name)
                .children(missing),
        );
        let mut parts = vec![part(4., name)];
        if self.kind == ItemType::Login {
            let username = ui::text_field("Username", &self.username);
            parts.push(part(BETWEEN_FIELDS, username));
            self.password_parts(&mut parts, cx);
            parts.push(part(BETWEEN_GROUPS, self.urls_part(cx)));
            parts.push(part(BETWEEN_FIELDS, self.sso_part(cx)));
        }
        parts.push(part(BETWEEN_GROUPS, self.notes_part(cx)));
        parts.push(part(BETWEEN_FIELDS, self.folder_part(cx)));
        parts
    }

    fn foot(&self, cx: &mut Context<Self>) -> Div {
        let state = match (self.saving, self.item) {
            (true, _) => Some("Saving\u{2026}"),
            (false, Some(_)) if !self.dirty(cx) => Some("No changes"),
            _ => None,
        };
        let buttons = div()
            .flex()
            .gap_2()
            .child(
                ui::button("cancel", "Cancel")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Close))),
            )
            .child(
                ui::button("save", "Save")
                    .primary()
                    .busy(self.saving)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            );
        let content = div()
            .flex()
            .flex_col()
            .gap_2()
            .max_w(COLUMN)
            .px_6()
            .py_3()
            .children(self.error.clone().map(ui::error_line))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(div().flex_1().children(state.map(caption)))
                    .child(buttons),
            );
        div()
            .flex_none()
            .border_t_1()
            .border_color(color(theme::HAIRLINE))
            .child(content)
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Where the window is very low for its text, the head scrolls with the
        // form, which would otherwise hardly be seen.
        let low = window.viewport_size().height < window.rem_size() * 25.;
        // A line appears under the head once fields have gone up beneath it.
        let under = self.follow.scroll.offset().y < px(0.);
        let head = part(16., self.head(cx)).pb_2();
        let (head, mut parts) = match low {
            true => (None, vec![head]),
            false => (Some(head), Vec::new()),
        };
        parts.extend(self.parts(cx));
        if let Some(last) = parts.pop() {
            parts.push(last.pb_4());
        }
        // The generator's choices have just appeared below the password.
        if std::mem::take(&mut self.reveal_panel) {
            // Name, username and password come first, then its two pieces.
            self.follow.scroll.scroll_to_item(usize::from(low) + 4);
        }
        let parts = self.follow.parts(parts, window, cx);
        let form = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .id("editor")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.follow.scroll)
                    .children(parts),
            )
            .vertical_scrollbar(&self.follow.scroll);
        div()
            .flex()
            .flex_col()
            .size_full()
            .children(head.map(|head| {
                div()
                    .flex_none()
                    .border_b_1()
                    .border_color(color(theme::HAIRLINE).opacity(f32::from(u8::from(under))))
                    .child(head)
            }))
            .child(form)
            .child(self.foot(cx))
    }
}
