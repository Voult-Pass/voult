//! The categories of Settings, in the sidebar's place: one flat list.

use gpui::prelude::FluentBuilder as _;
use gpui::*;

use crate::settings::common::Follow;
use crate::shell::{Nav, Place};
use crate::theme;
use crate::ui;

/// The pages, in the order of the sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    /// Starting, and screen captures.
    General,
    /// Locking, the clipboard, the password and the recovery file.
    Security,
    Sync,
    Devices,
    Browsers,
    Vault,
}

impl Section {
    pub const ALL: [Self; 6] = [
        Self::General,
        Self::Security,
        Self::Sync,
        Self::Devices,
        Self::Browsers,
        Self::Vault,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Security => "Security",
            Self::Sync => "Sync and backup",
            Self::Devices => "Devices",
            Self::Browsers => "Browsers",
            Self::Vault => "Vault",
        }
    }

    /// In the sidebar: one word each.
    fn word(self) -> &'static str {
        match self {
            Self::Sync => "Sync",
            other => other.title(),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::General => "settings",
            Self::Security => "shield",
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
    _subs: [Subscription; 1],
}

impl Categories {
    pub fn new(nav: Entity<Nav>, cx: &mut Context<Self>) -> Self {
        let subs = [cx.observe(&nav, |_, _, cx| cx.notify())];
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
        let back = self.nav.clone();
        let mut rows = vec![
            div().flex().flex_col().flex_none().pb_1().child(
                ui::nav_row("back-to-vault", "chevron-left", "Back", None, false)
                    .aria_label("Back to vault")
                    .on_click(move |_, _, cx| back.update(cx, |nav, cx| nav.back_to_vault(cx))),
            ),
        ];
        for (i, section) in Section::ALL.into_iter().enumerate() {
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
