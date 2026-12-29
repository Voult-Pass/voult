//! The categories of Settings, in the sidebar's place.

use gpui::prelude::FluentBuilder as _;
use gpui::*;

use crate::settings::common::Follow;
use crate::shell::{Nav, Place};
use crate::theme;
use crate::ui;

/// The pages, in the order of the sidebar: how the vault opens and shuts, where
/// it lives, who may use it, and the vault itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Locking,
    Startup,
    Password,
    Sync,
    Devices,
    Browsers,
    Vault,
}

impl Section {
    pub const ALL: [Self; 7] = [
        Self::Locking,
        Self::Startup,
        Self::Password,
        Self::Sync,
        Self::Devices,
        Self::Browsers,
        Self::Vault,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Locking => "Locking",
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
    _sub: Subscription,
}

impl Categories {
    pub fn new(nav: Entity<Nav>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&nav, |_, _, cx| cx.notify());
        Self {
            nav,
            here: cx.focus_handle().tab_stop(true),
            follow: Follow::default(),
            _sub: sub,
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
        let mut rows = vec![
            div().flex().flex_col().flex_none().pb_3().child(
                ui::nav_row("back-to-vault", "arrow-left", label, None, false)
                    .aria_label("Back to vault")
                    .on_click(move |_, _, cx| back.update(cx, |nav, cx| nav.back_to_vault(cx))),
            ),
        ];
        rows.extend(Section::ALL.into_iter().enumerate().map(|(i, section)| {
            let here = place == Place::Settings(section);
            let nav = self.nav.clone();
            let row = ui::nav_row(("section", i), section.icon(), section.word(), None, here)
                .when(here, |row| row.track_focus(&self.here))
                .on_click(move |_, _, cx| {
                    nav.update(cx, |nav, cx| nav.go(Place::Settings(section), cx))
                });
            div().flex().flex_col().flex_none().child(row)
        }));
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
