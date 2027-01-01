//! Several vaults on one computer: the switcher that names the selected one and
//! lists them all, and what choosing another does (plan multiple-vaults, 8).
//!
//! The menu is our own and not gpui-component's: each row takes the keyboard
//! itself, so that a screen reader says which one the arrows are on.

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::scroll::ScrollableElement as _;
use voult_core::VaultId;
use voult_proto::app::{MAX_VAULTS, VaultEntry, VaultState};

use crate::daemon;
use crate::settings::common::Follow;
use crate::shell;
use crate::theme::{self, color};
use crate::ui::{self, keys};

/// Said where a name is chosen: it is the one thing kept readable.
pub const NAME_IS_SEEN: &str = "This name can be seen on this computer while the vault is locked.";
/// Said where a ninth vault would be added.
const FULL: &str = "A computer can hold 8 vaults.";

/// A vault's name as it may stand on screen: it may come from another computer.
pub fn display_name(name: &str) -> SharedString {
    let clean: String = voult_proto::shown(name)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    match clean.trim() {
        "" => "Unnamed vault".into(),
        name => name.to_string().into(),
    }
}

/// The selected vault's name, for a sentence or a title.
pub fn selected_name(cx: &App) -> Option<String> {
    let session = daemon::session(cx);
    let name = session.read(cx).status.as_ref()?.vault_name.clone()?;
    Some(ui::short_name(&display_name(&name)))
}

/// One vault of the menu.
#[derive(Debug, PartialEq)]
pub struct Entry {
    pub id: VaultId,
    pub name: SharedString,
    /// Set when another vault has the same name.
    pub added: Option<String>,
    pub selected: bool,
    pub attention: bool,
    pub state: VaultState,
    /// Locked, and not unlocked since Voult started: it cannot sync yet.
    pub waits_to_sync: bool,
}

/// The vaults in the daemon's order.
pub fn entries(vaults: &[VaultEntry], selected: Option<VaultId>) -> Vec<Entry> {
    let names: Vec<SharedString> = vaults.iter().map(|v| display_name(&v.name)).collect();
    vaults
        .iter()
        .zip(&names)
        .map(|(v, name)| Entry {
            id: v.id,
            name: name.clone(),
            added: (names.iter().filter(|n| *n == name).count() > 1).then(|| ui::date(v.added_ms)),
            selected: selected == Some(v.id),
            attention: v.attention,
            state: v.state,
            waits_to_sync: !v.opened && v.state == VaultState::Locked,
        })
        .collect()
}

impl Entry {
    /// The line under the name, if there is something to say.
    pub fn note(&self) -> Option<String> {
        let state = match self.state {
            VaultState::Damaged => Some("Cannot be read"),
            VaultState::Removed => Some("This computer was removed"),
            _ => self.waits_to_sync.then_some("Syncs after you unlock it"),
        };
        let added = self.added.as_ref().map(|date| format!("Added {date}"));
        let parts: Vec<String> = added.into_iter().chain(state.map(Into::into)).collect();
        (!parts.is_empty()).then(|| parts.join(" \u{b7} "))
    }

    /// The name for screen readers: what tells it apart, and what it needs.
    pub fn spoken(&self) -> String {
        let mut spoken = self.name.to_string();
        if let Some(date) = &self.added {
            spoken.push_str(&format!(", added {date}"));
        }
        if self.attention {
            spoken.push_str(", needs attention");
        }
        spoken
    }
}

/// What choosing `target` would do from here.
#[derive(Debug, PartialEq)]
enum Choice {
    Nothing,
    /// A ninth vault.
    Full,
    Switch,
}

fn choice(vaults: usize, current: Option<VaultId>, target: Option<VaultId>) -> Choice {
    match target {
        _ if target == current => Choice::Nothing,
        None if vaults >= MAX_VAULTS => Choice::Full,
        _ => Choice::Switch,
    }
}

/// Switches to another vault, or with `None` starts adding one. Asks first if
/// typed text would be lost.
pub fn switch_to(target: Option<VaultId>, cx: &mut App) {
    let session = daemon::session(cx);
    let session = session.read(cx);
    // Already switching.
    if session.status.is_none() {
        return;
    }
    match choice(session.vaults().len(), session.vault(), target) {
        Choice::Nothing => {}
        Choice::Full => ui::toast(cx, FULL),
        Choice::Switch if shell::unsaved(cx) => shell::ask_to_switch(cx, target),
        Choice::Switch => daemon::select_vault(cx, target),
    }
}

/// `Ctrl+1` to `Ctrl+8`. Not inside dialogs, which have to be answered first.
pub fn shortcut(action: &keys::SwitchVault, cx: &mut App) {
    if ui::dialog_open() {
        return;
    }
    let session = daemon::session(cx);
    if let Some(vault) = session.read(cx).vaults().get(action.0).map(|v| v.id) {
        switch_to(Some(vault), cx);
    }
}

// -- the switcher ----------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// At the foot of the sidebar, beside Settings. Its menu opens upwards.
    Sidebar,
    /// Under the title of a screen at the door.
    Door,
}

struct Menu {
    panel: FocusHandle,
    /// One for each row that can be chosen.
    rows: Vec<FocusHandle>,
    follow: Follow,
    /// Closes the menu when the keyboard goes elsewhere.
    _blur: Subscription,
}

pub struct Switcher {
    look: Look,
    /// Whether the menu offers "Add a vault…": the small windows cannot.
    add: bool,
    trigger: FocusHandle,
    menu: Option<Menu>,
    _sub: Subscription,
}

impl Switcher {
    pub fn new(look: Look, add: bool, cx: &mut Context<Self>) -> Self {
        Self {
            look,
            add,
            trigger: cx.focus_handle().tab_stop(true),
            menu: None,
            _sub: cx.observe(&daemon::session(cx), |_, _, cx| cx.notify()),
        }
    }

    /// The button's, for a screen that opens with the keyboard on it.
    pub fn button(&self) -> FocusHandle {
        self.trigger.clone()
    }

    /// The vaults, and "Add a vault…" while there is room for one.
    fn choices(&self, cx: &App) -> Vec<Option<VaultId>> {
        let session = daemon::session(cx);
        let vaults = session.read(cx).vaults();
        let add = (self.add && vaults.len() < MAX_VAULTS).then_some(None);
        vaults.iter().map(|v| Some(v.id)).chain(add).collect()
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = cx.focus_handle();
        let blur = cx.on_focus_out(&panel, window, |this, _, _, cx| {
            this.menu = None;
            cx.notify();
        });
        let choices = self.choices(cx);
        let rows: Vec<FocusHandle> = choices.iter().map(|_| cx.focus_handle()).collect();
        let selected = daemon::session(cx).read(cx).vault();
        let start = choices.iter().position(|c| *c == selected).unwrap_or(0);
        if let Some(row) = rows.get(start) {
            row.focus(window, cx);
        }
        self.menu = Some(Menu {
            panel,
            rows,
            follow: Follow::default(),
            _blur: blur,
        });
        cx.notify();
    }

    /// The keyboard goes back to the button.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            self.trigger.focus(window, cx);
            cx.notify();
        }
    }

    fn pick(&mut self, target: Option<VaultId>, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        // After this update: switching drops the view that holds this menu.
        cx.defer(move |cx| switch_to(target, cx));
    }

    /// Moves the keyboard `by` rows, around the ends.
    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &self.menu else { return };
        let count = menu.rows.len() as isize;
        let at = menu.rows.iter().position(|row| row.is_focused(window));
        let next = (at.unwrap_or(0) as isize + by).rem_euclid(count.max(1));
        if let Some(row) = menu.rows.get(next as usize) {
            row.focus(window, cx);
        }
        cx.notify();
    }

    fn end(&mut self, last: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &self.menu else { return };
        let row = if last {
            menu.rows.last()
        } else {
            menu.rows.first()
        };
        if let Some(row) = row {
            row.focus(window, cx);
        }
        cx.notify();
    }

    /// The button: the selected vault's name.
    fn trigger(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let session = daemon::session(cx);
        let session = session.read(cx);
        let selected = session.vault();
        let name = session
            .status
            .as_ref()
            .and_then(|s| s.vault_name.as_deref());
        let name = name.map_or_else(|| "New vault".into(), display_name);
        // Something elsewhere needs the user, who would not see it otherwise.
        let other = (session.vaults().iter()).any(|v| v.attention && Some(v.id) != selected);
        let open = self.menu.is_some();
        let trigger = div()
            .id("vault-switcher")
            .role(Role::Button)
            .aria_label(format!("Vault: {name}"))
            .aria_expanded(open)
            .when(other, |d| {
                d.aria_description("Another vault needs attention")
            })
            .track_focus(&self.trigger)
            .flex()
            .flex_none()
            .items_center()
            .h(theme::CONTROL_HEIGHT)
            .rounded(theme::RADIUS)
            .cursor_pointer()
            .focus_visible(ui::focus_ring)
            .on_click(cx.listener(|this, _, window, cx| match this.menu {
                Some(_) => this.close(window, cx),
                None => this.open(window, cx),
            }))
            .map(|d| match self.look {
                // Flat at rest and lit as the rows above are; it stays lifted
                // while its menu is open.
                Look::Sidebar => d
                    .w_full()
                    .gap(theme::at(10.))
                    .px(theme::at(10.))
                    .when(open, |d| d.bg(color(theme::LIFT)))
                    .when(!open, |d| d.text_color(color(theme::MUTED)))
                    .hover(move |s| {
                        s.bg(color(if open { theme::LIFT } else { theme::GLOW }))
                            .text_color(color(theme::TEXT))
                    })
                    .active(|s| s.bg(color(theme::LIFT))),
                Look::Door => d
                    .max_w_full()
                    .gap(theme::at(8.))
                    .px(theme::at(12.))
                    .bg(color(theme::GLOW))
                    .hover(|s| s.bg(color(theme::LIFT)))
                    .child(ui::icon("vault", color(theme::MUTED))),
            })
            .child(
                div()
                    .min_w_0()
                    .when(self.look == Look::Sidebar, |d| d.flex_1())
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(name),
            );
        // Close together: in a narrow sidebar the name needs the room.
        trigger.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(theme::at(4.))
                .when(other, |d| d.child(dot()))
                .child(ui::icon(
                    // Where its menu opens.
                    match self.look {
                        Look::Sidebar => "chevron-up",
                        Look::Door => "chevron-down",
                    },
                    color(theme::MUTED),
                )),
        )
    }

    /// The list of vaults, over everything else.
    fn panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let choices = self.choices(cx);
        let session = daemon::session(cx);
        let session = session.read(cx);
        let list = entries(session.vaults(), session.vault());
        let full = self.add && list.len() >= MAX_VAULTS;
        let menu = self.menu.as_mut()?;
        // A vault came or went while the menu was open.
        menu.rows.resize_with(choices.len(), || cx.focus_handle());
        let size = choices.len();
        let mut parts: Vec<Div> = Vec::new();
        for (i, entry) in list.iter().enumerate() {
            let id = entry.id;
            let row = item(("vault", i), entry.spoken(), i, &menu.rows[i])
                .aria_selected(entry.selected)
                .when_some(entry.note(), |row, note| row.aria_description(note))
                .on_click(cx.listener(move |this, _, window, cx| this.pick(Some(id), window, cx)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(entry.name.clone()))
                        .children(entry.note().map(|note| {
                            div()
                                .text_size(theme::SMALL)
                                .text_color(color(theme::MUTED))
                                .truncate()
                                .child(note)
                        })),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(theme::SMALL)
                        .text_color(color(theme::MUTED))
                        .child(format!("Ctrl+{}", i + 1)),
                )
                // Both marks keep their place, so that the keys line up.
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_center()
                        .w(theme::at(18.))
                        .children(
                            entry
                                .selected
                                .then(|| ui::icon("check", color(theme::RING))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_center()
                        .w(theme::at(8.))
                        .children(entry.attention.then(dot)),
                );
            parts.push(div().flex().flex_col().flex_none().child(row));
        }
        let rule = div()
            .flex_none()
            .my(theme::at(4.))
            .h(px(1.))
            .bg(color(theme::EDGE));
        if choices.len() > list.len() {
            let i = list.len();
            let row = item("add-vault", "Add a vault\u{2026}".into(), i, &menu.rows[i])
                .on_click(cx.listener(|this, _, window, cx| this.pick(None, window, cx)))
                .child(ui::icon("plus", color(theme::MUTED)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child("Add a vault\u{2026}"),
                );
            parts.push(rule);
            parts.push(div().flex().flex_col().flex_none().child(row));
        } else if full {
            parts.push(rule);
            parts.push(
                div()
                    .flex_none()
                    .px(theme::at(10.))
                    .py(theme::at(6.))
                    .child(
                        ui::text(FULL)
                            .text_size(theme::SMALL)
                            .text_color(color(theme::MUTED)),
                    ),
            );
        }
        let parts = menu.follow.parts(parts, window, cx);
        // Inside the window's own shadow, with a little room.
        let inset = gpui_component::window_paddings(window);
        let room = window.viewport_size();
        let edge = theme::at(8.).to_pixels(window.rem_size());
        let width = room.width - inset.left - inset.right - edge * 2.;
        let height = room.height - inset.top - inset.bottom - edge * 2.;
        Some(
            div()
                .id("vault-menu")
                .role(Role::Menu)
                .aria_label("Vaults")
                .aria_size_of_set(size)
                .key_context("VaultMenu")
                .track_focus(&menu.panel)
                .on_action(cx.listener(|this, _: &keys::Back, window, cx| this.close(window, cx)))
                .on_action(cx.listener(|this, _: &keys::SelectPrevious, window, cx| {
                    this.step(-1, window, cx)
                }))
                .on_action(
                    cx.listener(|this, _: &keys::SelectNext, window, cx| this.step(1, window, cx)),
                )
                .on_action(cx.listener(|this, _: &keys::SelectFirst, window, cx| {
                    this.end(false, window, cx)
                }))
                .on_action(
                    cx.listener(|this, _: &keys::SelectLast, window, cx| {
                        this.end(true, window, cx)
                    }),
                )
                .relative()
                .flex()
                .flex_col()
                .w(theme::at(296.).to_pixels(window.rem_size()).min(width))
                .max_h(height)
                .rounded(theme::SHEET_RADIUS)
                .bg(color(theme::SHEET))
                .border_1()
                .border_color(color(theme::EDGE))
                .shadow(theme::shadow())
                .text_color(color(theme::TEXT))
                .text_size(theme::BODY)
                .occlude()
                .child(
                    div()
                        .id("vault-rows")
                        .flex()
                        .flex_col()
                        .min_h_0()
                        .p(theme::at(6.))
                        .overflow_y_scroll()
                        .track_scroll(&menu.follow.scroll)
                        .children(parts),
                )
                .vertical_scrollbar(&menu.follow.scroll)
                .into_any_element(),
        )
    }
}

/// The mark of what needs the user.
fn dot() -> Div {
    div()
        .flex_none()
        .size(theme::at(8.))
        .rounded_full()
        .bg(color(theme::WARN))
}

/// A row of the menu that can be chosen.
fn item(id: impl Into<ElementId>, name: String, at: usize, focus: &FocusHandle) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::MenuItem)
        .aria_label(name)
        // Counted from 0 here; screen readers say it from 1.
        .aria_position_in_set(at)
        .track_focus(focus)
        .flex()
        .items_center()
        .gap(theme::at(10.))
        .min_h(theme::CONTROL_HEIGHT)
        .py(theme::at(4.))
        .px(theme::at(10.))
        .rounded(theme::RADIUS)
        .cursor_pointer()
        .hover(|s| s.bg(color(theme::LIFT)))
        .focus(|s| s.bg(color(theme::LIFT)))
}

impl Render for Switcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trigger = self.trigger(cx);
        let panel = self.panel(window, cx);
        let menu = panel.map(|panel| {
            let room = window.viewport_size();
            let inset = gpui_component::window_paddings(window);
            let edge = theme::at(8.).to_pixels(window.rem_size());
            let margins = Edges {
                top: inset.top + edge,
                right: inset.right + edge,
                bottom: inset.bottom + edge,
                left: inset.left + edge,
            };
            // Under the menu: a press beside it closes it and does nothing else.
            let behind = div().w(room.width).h(room.height).occlude().on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close(window, cx);
                }),
            );
            let anchor = match self.look {
                Look::Sidebar => Anchor::BottomLeft,
                Look::Door => Anchor::TopCenter,
            };
            div()
                .absolute()
                .map(|d| match self.look {
                    Look::Sidebar => d.top_0().left_0(),
                    Look::Door => d.top_full().left(relative(0.5)),
                })
                .child(
                    deferred(anchored().position(point(px(0.), px(0.))).child(behind))
                        .with_priority(3),
                )
                .child(
                    deferred(
                        anchored()
                            .anchor(anchor)
                            .snap_to_window_with_margin(margins)
                            .child(div().py(theme::at(4.)).child(panel)),
                    )
                    .with_priority(4),
                )
        });
        let switcher = div().relative().flex().child(trigger).children(menu);
        match self.look {
            Look::Sidebar => switcher.w_full(),
            Look::Door => div().flex().justify_center().child(switcher.max_w_full()),
        }
    }
}

#[cfg(test)]
pub mod tests {
    // Not `super::*`: `gpui::*` brings in a `test` macro that shadows the built-in one.
    use voult_core::VaultId;
    use voult_proto::app::{VaultEntry, VaultState};

    use super::{Choice, choice, display_name, entries};

    pub fn vault(n: u8, name: &str) -> VaultEntry {
        VaultEntry {
            id: VaultId([n; 32]),
            name: name.into(),
            added_ms: u64::from(n) * 86_400_000,
            state: VaultState::Locked,
            attention: false,
            opened: true,
        }
    }

    #[test]
    fn the_menu_marks_the_selected_one() {
        let mut vaults = [vault(1, "Personal"), vault(2, "Work")];
        vaults[1].attention = true;
        let list = entries(&vaults, Some(VaultId([1; 32])));
        assert!(list[0].selected && !list[1].selected);
        assert_eq!(list[0].spoken(), "Personal");
        assert_eq!(list[0].note(), None);
        assert_eq!(list[1].spoken(), "Work, needs attention");
        // While a new vault is being added none is.
        assert!(entries(&vaults, None).iter().all(|e| !e.selected));
    }

    #[test]
    fn the_same_name_twice_is_told_apart_by_the_date() {
        let vaults = [vault(1, "Work"), vault(2, "Home"), vault(3, "Work\u{202e}")];
        let list = entries(&vaults, None);
        assert!(list[0].added.is_some() && list[2].added.is_some());
        assert_eq!(list[1].added, None);
        assert_ne!(list[0].spoken(), list[2].spoken());
        assert!(list[0].note().unwrap().starts_with("Added "));
    }

    #[test]
    fn the_line_under_a_name() {
        let mut waiting = vault(1, "Work");
        waiting.opened = false;
        let note = |v: &VaultEntry| entries(std::slice::from_ref(v), None)[0].note();
        assert_eq!(note(&waiting).as_deref(), Some("Syncs after you unlock it"));
        waiting.state = VaultState::Damaged;
        assert_eq!(note(&waiting).as_deref(), Some("Cannot be read"));
        waiting.state = VaultState::Removed;
        assert_eq!(note(&waiting).as_deref(), Some("This computer was removed"));
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(display_name("  Work\n2\u{202e} ").as_ref(), "Work 2");
        assert_eq!(display_name(" \u{202e} ").as_ref(), "Unnamed vault");
    }

    #[test]
    fn what_choosing_does() {
        let (a, b) = (Some(VaultId([1; 32])), Some(VaultId([2; 32])));
        assert_eq!(choice(2, a, a), Choice::Nothing);
        assert_eq!(choice(2, a, b), Choice::Switch);
        assert_eq!(choice(2, a, None), Choice::Switch);
        // Already adding one.
        assert_eq!(choice(2, None, None), Choice::Nothing);
        assert_eq!(choice(8, a, None), Choice::Full);
    }
}
