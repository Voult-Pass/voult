//! The only place with colours, sizes and type. DESIGN 3 says what each is for.
//!
//! Text colours may only be used on the backgrounds listed in `text_pairs`;
//! a test holds every pair to 4.5:1 and the focus ring to 3:1.

use gpui::{App, Hsla, Pixels, Rems, Window, px, rgb};
use gpui_component::{Theme, ThemeMode};

// -- elevation: the higher something lies, the lighter it is ----------------

/// The window itself: title bar and sidebar stand directly on it.
pub const GROUND: u32 = 0x08070D;
/// Cut into a surface: text fields, tracks, the place of a password.
pub const WELL: u32 = 0x0A0A0D;
/// The room: the raised pane that holds the list or a page of Settings.
pub const PANE: u32 = 0x0F0F12;
/// The thin line around a pane or a card, which is hardly lighter than the
/// ground, and between the rows of a card.
pub const RIM: u32 = 0x1E1E22;
/// On the table: an opened item, dialogs, menus, messages.
pub const SHEET: u32 = 0x18181B;
/// A flat row on the ground, under the pointer.
pub const GLOW: u32 = 0x17171A;
/// Under the pointer, and the place in the sidebar where the user is.
pub const LIFT: u32 = 0x2A2A2F;
/// What can be pressed.
pub const CONTROL: u32 = 0x2F2F35;
pub const CONTROL_HOVER: u32 = 0x3A3A41;
pub const CONTROL_DOWN: u32 = 0x26262B;
/// What cannot be pressed now.
pub const CONTROL_OFF: u32 = 0x232327;
/// The rim of a well.
pub const EDGE: u32 = 0x3A3A41;
/// Between rows of one group. Never around anything.
pub const HAIRLINE: u32 = 0x2A2A2E;

// -- text -------------------------------------------------------------------

pub const TEXT: u32 = 0xF1F1F3;
/// The place in the sidebar where the user is: its icon and its name.
pub const WHITE: u32 = 0xFFFFFF;
/// Second in rank: labels, explanations, counts. Not on `CONTROL_HOVER`.
pub const MUTED: u32 = 0xA2A2AC;
/// `MUTED` on the selected row.
pub const MUTED_ON_VIOLET: u32 = 0xC9BCCF;
/// The label of what cannot be pressed now.
pub const TEXT_OFF: u32 = 0x8E8E98;
pub const DANGER: u32 = 0xFF8B80;
pub const DANGER_FILL: u32 = 0x5A2120;
pub const DANGER_FILL_HOVER: u32 = 0x6E2A28;
pub const WARN: u32 = 0xE3B862;

// -- violet: inside the vault, only for selected, focused and switched on ---

/// The selected row, selected text.
pub const VIOLET: u32 = 0x290F33;
/// The one main action of a view inside the vault.
pub const PLUM: u32 = 0x481A5C;
pub const PLUM_HOVER: u32 = 0x57236E;
/// Switched on: tracks of switches and sliders, ticks.
pub const ON: u32 = 0x642080;
/// Focus rings and links.
pub const RING: u32 = 0xC094D4;

// -- the door: the white of the logo ----------------------------------------

/// The one main action there, with `GROUND` for its label.
pub const BRIGHT: u32 = 0xF2F4F7;
pub const BRIGHT_HOVER: u32 = 0xFFFFFF;
pub const BRIGHT_DOWN: u32 = 0xCFD0D6;

/// Fills of the letter tiles: greys that lean to a colour.
pub const TILES: [u32; 7] = [
    0x40343D, 0x303946, 0x2E3D38, 0x423B2F, 0x443432, 0x383742, 0x2D3D42,
];

pub const FONT: &str = "Inter";

/// 1 rem at 100%. Every size is in rems, so the whole window grows with the
/// desktop's text size. gpui-component's own sizes expect this value.
pub const REM: f32 = 16.;

/// A length given in pixels at the usual text size.
pub const fn at(pixels: f32) -> Rems {
    Rems(pixels / REM)
}

// Type: five sizes, and nothing between them.
pub const SMALL: Rems = at(13.);
pub const BODY: Rems = at(15.);
pub const SECTION: Rems = at(17.);
pub const TITLE: Rems = at(25.);
pub const DOOR_TITLE: Rems = at(28.);
/// A revealed password.
pub const SECRET: Rems = at(24.);

pub const CONTROL_HEIGHT: Rems = at(36.);
/// Controls at the door.
pub const DOOR_CONTROL: Rems = at(46.);
pub const ROW: Rems = at(60.);
pub const TITLE_BAR: Rems = at(44.);
/// The height of the bolt in the title bar, the same in every window.
pub const LOGO: Rems = at(24.);
/// The band above the list and the sheet.
pub const HEADER: Rems = at(68.);
/// Around the pane, and between it and what lies on it.
pub const GAP: Rems = at(8.);
pub const SHEET_WIDTH: Rems = at(480.);

pub const RADIUS: Pixels = px(8.);
pub const SHEET_RADIUS: Pixels = px(12.);
pub const PANE_RADIUS: Pixels = px(14.);
pub const WINDOW_RADIUS: Pixels = px(14.);

/// No room for the list beside an open item: a small window, or large text.
pub fn narrow(window: &Window) -> bool {
    window.viewport_size().width < window.rem_size() * 64.
}

/// Not even room for long names in the sidebar.
pub fn tight(window: &Window) -> bool {
    window.viewport_size().width < window.rem_size() * 50.
}

pub fn sidebar_width(window: &Window) -> Rems {
    at(if tight(window) { 164. } else { 232. })
}

pub fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// The shadow under a sheet, a dialog or a message.
pub fn shadow() -> Vec<gpui::BoxShadow> {
    let layer = |y, blur, much| {
        gpui::BoxShadow::new(px(0.), px(y), gpui::black().opacity(much)).blur_radius(px(blur))
    };
    vec![layer(1., 2., 0.35), layer(12., 32., 0.42)]
}

/// Loads Inter and points gpui-component's theme at our tokens.
pub fn load(cx: &mut App) {
    let fonts = vec![
        include_bytes!("../assets/fonts/Inter-Regular.ttf")
            .as_slice()
            .into(),
        include_bytes!("../assets/fonts/Inter-Medium.ttf")
            .as_slice()
            .into(),
        include_bytes!("../assets/fonts/Inter-SemiBold.ttf")
            .as_slice()
            .into(),
    ];
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        crate::LOG.error(
            format_args!("bundled font not loaded: {error:#}"),
            logger::Metadata::new(),
        );
    }
    apply(cx);
}

/// Again whenever the desktop's text size changes.
pub fn apply(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    let size = px(REM * cx.text_scale_factor());
    Theme::update(cx, |t| {
        t.font_family = FONT.into();
        // Root makes this the rem size of every window.
        t.font_size = size;
        t.radius = RADIUS;
        t.window_radius = WINDOW_RADIUS;
        // A field shows focus by its rim alone, as `SecretField` does.
        t.focus_ring = false;
        t.shadow = true;
        let c = &mut t.colors;
        c.background = color(PANE);
        c.foreground = color(TEXT);
        c.muted = color(LIFT);
        c.muted_foreground = color(MUTED);
        c.border = color(HAIRLINE);
        c.window_border = color(EDGE);
        c.input = color(EDGE);
        c.ring = color(RING);
        c.caret = color(TEXT);
        c.selection = color(PLUM);
        c.link = color(RING);
        c.popover = color(SHEET);
        c.popover_foreground = color(TEXT);
        // What gpui-component calls accent is the row under the pointer.
        c.accent = color(CONTROL_HOVER);
        c.accent_foreground = color(TEXT);
        c.primary = color(PLUM);
        c.primary_hover = color(PLUM_HOVER);
        c.primary_active = color(PLUM);
        c.primary_foreground = color(TEXT);
        c.secondary = color(CONTROL);
        c.secondary_hover = color(CONTROL_HOVER);
        c.secondary_active = color(CONTROL_DOWN);
        c.secondary_foreground = color(TEXT);
        c.danger = color(DANGER);
        c.danger_foreground = color(GROUND);
        c.warning = color(WARN);
        c.scrollbar_thumb = color(CONTROL_HOVER);
        c.scrollbar_thumb_hover = color(TEXT_OFF);
    });
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const SURFACES: [u32; 5] = [GROUND, WELL, PANE, SHEET, GLOW];
    const FILLS: [u32; 5] = [LIFT, CONTROL, CONTROL_HOVER, CONTROL_DOWN, VIOLET];

    /// Every text colour with every background it is drawn on.
    fn text_pairs() -> Vec<(u32, u32)> {
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        let all = || SURFACES.into_iter().chain(FILLS);
        pairs.extend(all().map(|bg| (TEXT, bg)));
        pairs.extend(all().map(|bg| (RING, bg)));
        for bg in SURFACES.into_iter().chain([LIFT]) {
            pairs.extend([MUTED, WARN, DANGER].map(|fg| (fg, bg)));
        }
        pairs.extend([(DANGER, CONTROL), (DANGER, CONTROL_HOVER), (WARN, VIOLET)]);
        pairs.extend([(TEXT, DANGER_FILL), (TEXT, DANGER_FILL_HOVER)]);
        pairs.push((MUTED_ON_VIOLET, VIOLET));
        pairs.extend([VIOLET, PLUM, PLUM_HOVER].map(|bg| (TEXT, bg)));
        pairs.push((TEXT_OFF, CONTROL_OFF));
        pairs.extend([BRIGHT, BRIGHT_HOVER, BRIGHT_DOWN].map(|bg| (GROUND, bg)));
        pairs.extend(TILES.map(|bg| (TEXT, bg)));
        // The close button under the pointer.
        pairs.push((GROUND, DANGER));
        pairs
    }

    pub fn luminance(hex: u32) -> f64 {
        let channel = |shift: u32| {
            let c = f64::from((hex >> shift) & 0xFF) / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    pub fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_text_pair_is_readable() {
        for (fg, bg) in text_pairs() {
            let ratio = contrast(fg, bg);
            assert!(ratio >= 4.5, "{fg:06X} on {bg:06X} is {ratio:.2}:1");
        }
    }

    #[test]
    fn the_focus_ring_stands_out() {
        for bg in SURFACES.into_iter().chain(FILLS) {
            let ratio = contrast(RING, bg);
            assert!(ratio >= 3., "ring on {bg:06X} is {ratio:.2}:1");
        }
    }

    /// What tells a control's state apart must be seen without its text: the
    /// light thumb or tick on the fill says it, and the fill, a deep purple,
    /// only has to stand off the surface.
    #[test]
    fn switched_on_is_seen() {
        for bg in [WELL, PANE, SHEET] {
            let ratio = contrast(ON, bg);
            assert!(ratio >= 1.5, "on {bg:06X} is {ratio:.2}:1");
        }
        assert!(contrast(TEXT, ON) >= 4.5);
    }
}
