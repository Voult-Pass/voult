//! Small things the list, details and editor share.

use chrono::TimeZone as _;
use gpui::*;
use gpui_component::Side;
use gpui_component::button::{Button as Trigger, ButtonCustomVariant, ButtonVariants as _};
use gpui_component::input::InputState;
use voult_core::FolderId;
use voult_proto::app::{Reply, Request};
use voult_proto::{Code, Error};

use crate::daemon;
use crate::theme::{self, color};
use crate::ui::{self, DropdownMenu as _, PopupMenuItem};

/// "3 March 2026, 14:05": two versions often share a day.
pub fn when(ms: u64) -> String {
    i64::try_from(ms)
        .ok()
        .and_then(|ms| chrono::Local.timestamp_millis_opt(ms).single())
        .map_or_else(
            || "an unknown date".into(),
            |t| t.format("%-d %B %Y, %H:%M").to_string(),
        )
}

/// Sends `request`; `then` runs with the reply, and a refusal is shown. After a
/// lock there is nothing to say.
pub fn act(cx: &mut App, request: Request, then: impl FnOnce(Reply, &mut App) + 'static) {
    let reply = daemon::request(cx, request);
    cx.spawn(async move |cx| {
        let reply = reply.await;
        cx.update(|cx| match reply {
            Ok(reply) => then(reply, cx),
            Err(error) => refused(cx, &error),
        });
    })
    .detach();
}

pub fn refused(cx: &mut App, error: &Error) {
    if error.code != Code::Locked {
        crate::LOG.warn(
            format_args!("an item request was refused: {:?}", error.code),
            logger::Metadata::new(),
        );
        ui::toast(cx, error.message.clone());
    }
}

pub fn folder_name(cx: &App, folder: Option<FolderId>) -> String {
    let list = daemon::session(cx).read(cx).list.clone();
    let found = list.folders.iter().find(|f| Some(f.id) == folder);
    found.map_or_else(|| "Unfiled".into(), |f| f.name.clone())
}

/// A button that opens a menu of choices, looking like our other controls. It
/// takes the width its parent gives it. The choice whose words the button shows
/// is ticked in the menu.
pub fn choose<T: Clone + 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    name: impl Into<SharedString>,
    choices: Vec<(T, String)>,
    pick: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    Choose {
        id: id.into(),
        label: ui::shown(label),
        name: ui::shown(name),
        choices,
        pick,
    }
}

/// An element of its own, as the button's colours need the `App`.
#[derive(IntoElement)]
struct Choose<T: Clone + 'static, F: Fn(T, &mut Window, &mut App) + Clone + 'static> {
    id: ElementId,
    label: SharedString,
    name: SharedString,
    choices: Vec<(T, String)>,
    pick: F,
}

impl<T: Clone + 'static, F: Fn(T, &mut Window, &mut App) + Clone + 'static> RenderOnce
    for Choose<T, F>
{
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            label,
            name,
            choices,
            pick,
        } = self;
        // Two folders may share a name: then nothing says which one is meant.
        let one = choices
            .iter()
            .filter(|(_, c)| ui::shown(c.clone()) == label);
        let current = (one.count() == 1).then(|| label.clone());
        // The colours of `ui::button`; the theme's own are fainter on a sheet.
        let colours = ButtonCustomVariant::new(cx)
            .hover(color(theme::CONTROL_HOVER))
            .active(color(theme::CONTROL_DOWN));
        Trigger::new(id)
            .custom(colours)
            .bg(color(theme::CONTROL))
            .accessibility_label(name)
            .dropdown_caret(true)
            .h(theme::CONTROL_HEIGHT)
            .max_w_full()
            .px_3()
            .rounded(theme::RADIUS)
            .focus_visible(ui::focus_ring)
            // As a child, not `.label()`, which would fix the text size at 14 px.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme::BODY)
                    .child(label),
            )
            .dropdown_menu(move |mut menu, _, _| {
                for (value, label) in choices.clone() {
                    let pick = pick.clone();
                    let label = ui::shown(label);
                    let words = label.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, _| {
                            div()
                                .flex()
                                .flex_1()
                                .items_center()
                                .min_w(theme::at(180.))
                                .max_w(theme::at(320.))
                                .h(theme::at(32.))
                                .text_size(theme::BODY)
                                .child(div().min_w_0().truncate().child(words.clone()))
                        })
                        .accessibility_label(label.clone())
                        .checked(current.as_ref() == Some(&label))
                        .on_click(move |_, window, cx| pick(value.clone(), window, cx)),
                    );
                }
                // Ticks on the right, so that the words of every row start together.
                menu.check_side(Side::Right)
                    .max_h(px(320.))
                    .scrollable(true)
            })
    }
}

/// Every folder, and "Unfiled", for [`choose`].
pub fn folder_choices(cx: &App) -> Vec<(Option<FolderId>, String)> {
    let list = daemon::session(cx).read(cx).list.clone();
    let folders = list.folders.iter().map(|f| (Some(f.id), f.name.clone()));
    std::iter::once((None, "Unfiled".into()))
        .chain(folders)
        .collect()
}

/// For what is not a secret: the daemon is not asked to clear it.
pub fn copy_plain(cx: &mut App, text: String) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    ui::toast(cx, "Copied.");
}

/// A text field holding `value`, with the caret at its end.
pub fn input(
    window: &mut Window,
    cx: &mut App,
    placeholder: &'static str,
    value: &str,
) -> Entity<InputState> {
    let state = ui::input_state(window, cx, placeholder, "");
    let value = value.to_string();
    state.update(cx, |state, cx| state.set_value(value, window, cx));
    state
}

/// A small muted label.
pub fn caption(label: impl Into<SharedString>) -> impl IntoElement {
    ui::text(label)
        .text_size(theme::SMALL)
        .text_color(color(theme::MUTED))
}

/// The widest the editor's column gets.
pub const COLUMN: Rems = theme::at(600.);
