//! The categories of Settings, in the sidebar's place, in two groups: what
//! belongs to this computer and what belongs to the selected vault.

use gpui::prelude::FluentBuilder as _;
use gpui::*;

use crate::daemon;
use crate::settings::common::Follow;
use crate::shell::{Nav, Place};
use crate::theme::{self, color};
use crate::ui;
use crate::vaults;

/// The pages, in the order of the sidebar: first those of the computer (locking,
/// screen captures, starting, browsers), then those of the selected vault.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Locking,
    Screen,
    Startup,
    Browsers,
    Password,
    Sync,
    Devices,
    Vault,
}

impl Section {
    pub const ALL: [Self; 8] = [
        Self::Locking,
        Self::Screen,
        Self::Startup,
        Self::Browsers,
        Self::Password,
        Self::Sync,
        Self::Devices,
        Self::Vault,
    ];

    /// The first page of the vault's group.
    const FIRST_OF_VAULT: Self = Self::Password;

    pub fn title(self) -> &'static str {
        match self {
            Self::Locking => "Locking",
            Self::Screen => "Screen",
            Self::Startup => "Startup",
            Self::Password => "Password and recovery",
            Self::Sync => "Sync and backup",
            Self::Devices => "Devices",
            Self::Browsers => "Browsers",
            Self::Vault => "Vault",
        }
    }

    /// In the sidebar: one word each.
    fn word(self) -> &'static str {
        match self {
            Self::Password => "Password",
            Self::Sync => "Sync",
            other => other.title(),
        }
    }

    /// What the page is for, under its title.
    pub fn about(self) -> &'static str {
        match self {
            Self::Locking => "When Voult shuts by itself, and how long a copied password stays.",
            Self::Screen => "Whether screenshots and shared screens can show Voult.",
            Self::Startup => "How Voult opens, and whether it is there when you log in.",
            Self::Password => "The two things that open your vault.",
            Self::Sync => "How your computers stay the same, and where a copy is kept.",
            Self::Devices => "The computers that hold your vault.",
            Self::Browsers => "Where Voult may fill and save logins.",
            Self::Vault => "Its name, its contents and this copy of it.",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Locking => "clock",
            Self::Screen => "eye-off",
            Self::Startup => "power",
            Self::Password => "shield",
            Self::Sync => "cloud",
            Self::Devices => "devices",
            Self::Browsers => "globe",
            Self::Vault => "vault",
        }
    }
}

pub struct Categories {
    nav: Entity<Nav>,
    /// On the row of the open page.
    here: FocusHandle,
    follow: Follow,
    _subs: [Subscription; 2],
}

/// The small title of a group.
fn group(id: &'static str, title: impl Into<SharedString>) -> Div {
    let title = title.into();
    div().flex().flex_col().flex_none().child(
        div()
            .id(id)
            .role(Role::Heading)
            .aria_label(title.clone())
            .px(theme::at(10.))
            .pt(theme::at(10.))
            .pb(theme::at(4.))
            .truncate()
            .text_size(theme::SMALL)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color(theme::MUTED))
            .child(title),
    )
}

impl Categories {
    pub fn new(nav: Entity<Nav>, cx: &mut Context<Self>) -> Self {
        let subs = [
            cx.observe(&nav, |_, _, cx| cx.notify()),
            // The vault may be renamed.
            cx.observe(&daemon::session(cx), |_, _, cx| cx.notify()),
        ];
        Self {
            nav,
            here: cx.focus_handle().tab_stop(true),
            follow: Follow::default(),
            _subs: subs,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.here.focus(window, cx);
    }
}

impl Render for Categories {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let place = self.nav.read(cx).place;
        let tight = theme::tight(window);
        let back = self.nav.clone();
        let label = if tight { "Back" } else { "Back to vault" };
        let vault = vaults::selected_name(cx).unwrap_or_else(|| "Vault".into());
        let mut rows = vec![
            div().flex().flex_col().flex_none().pb_1().child(
                ui::nav_row("back-to-vault", "arrow-left", label, None, false)
                    .aria_label("Back to vault")
                    .on_click(move |_, _, cx| back.update(cx, |nav, cx| nav.back_to_vault(cx))),
            ),
        ];
        rows.push(group("this-computer", "This computer"));
        for (i, section) in Section::ALL.into_iter().enumerate() {
            if section == Section::FIRST_OF_VAULT {
                rows.push(group("this-vault", vault.clone()));
            }
            let here = place == Place::Settings(section);
            let nav = self.nav.clone();
            let row = ui::nav_row(("section", i), section.icon(), section.word(), None, here)
                .when(here, |row| row.track_focus(&self.here))
                .on_click(move |_, _, cx| {
                    nav.update(cx, |nav, cx| nav.go(Place::Settings(section), cx))
                });
            rows.push(div().flex().flex_col().flex_none().child(row));
        }
        let rows = self.follow.parts(rows, window, cx);
        div()
            .id("categories")
            .flex()
            .flex_col()
            .flex_none()
            .w(theme::sidebar_width(window))
            .h_full()
            .px(theme::at(10.))
            .pt_1()
            .pb_2()
            .gap(theme::at(2.))
            .overflow_y_scroll()
            .track_scroll(&self.follow.scroll)
            .children(rows)
    }
}
