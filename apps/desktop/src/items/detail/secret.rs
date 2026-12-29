//! A secret as it is drawn: one cell to a character, without gaps: a gap
//! would read as a space. Digits and symbols are told from letters by a line
//! under them and a tile behind them, so that no colour is needed. Plain GPUI text: none of it is in the accessibility tree.

use std::sync::Arc;

use gpui::*;

use crate::theme::{self, color};

/// Dots shown while hidden, whatever the length is.
const MASK: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Letter,
    Digit,
    Symbol,
    /// Any blank: drawn as a mark, as it could not be seen or counted.
    Space,
}

pub fn kind(cell: &str) -> Kind {
    match cell.chars().next() {
        Some(c) if c.is_whitespace() => Kind::Space,
        Some(c) if c.is_numeric() => Kind::Digit,
        Some(c) if c.is_alphabetic() => Kind::Letter,
        _ => Kind::Symbol,
    }
}

const JOINER: char = '\u{200D}';

/// Whether `c` belongs in the cell of the character before it: accents, the
/// selectors and tones of emoji, and what joins two of them.
fn joins(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}'
        | '\u{0591}'..='\u{05C7}'
        | '\u{064B}'..='\u{065F}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{3099}' | '\u{309A}'
        | '\u{FE00}'..='\u{FE0F}'
        | '\u{FE20}'..='\u{FE2F}'
        | '\u{1F3FB}'..='\u{1F3FF}'
        | '\u{E0100}'..='\u{E01EF}'
        | JOINER)
}

/// The secret cut into what is drawn as one character each. Slices of the
/// secret: nothing is copied.
pub fn cells(secret: &str) -> impl Iterator<Item = &str> {
    let mut rest = secret;
    std::iter::from_fn(move || {
        let mut chars = rest.char_indices();
        let (_, first) = chars.next()?;
        let mut held = first == JOINER;
        let next = chars.find(|&(_, c)| {
            let stays = held || joins(c);
            held = c == JOINER;
            !stays
        });
        let (cell, tail) = rest.split_at(next.map_or(rest.len(), |(at, _)| at));
        rest = tail;
        Some(cell)
    })
}

/// What stands in a cell.
fn glyph(cell: &str) -> SharedString {
    // Printable ASCII from a table of our own: the usual password then leaves
    // no copy of itself in the elements drawn from it.
    const ASCII: &str = "!\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ\
                         [\\]^_`abcdefghijklmnopqrstuvwxyz{|}~";
    if let [byte @ b'!'..=b'~'] = cell.as_bytes() {
        let at = usize::from(byte - b'!');
        return SharedString::new_static(&ASCII[at..at + 1]);
    }
    match cell.chars().next() {
        Some('\t') => "\u{21E5}".into(),
        Some('\n' | '\r') => "\u{21B5}".into(),
        Some(c) if c.is_whitespace() => "\u{2423}".into(),
        // Would be invisible, or would reorder what stands around it.
        Some(c) if c.is_control() || voult_proto::shown(cell).is_empty() => "\u{25A1}".into(),
        _ => cell.to_string().into(),
    }
}

/// The room of one character.
fn cell() -> Div {
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(theme::at(32.))
}

fn dot() -> Div {
    cell().w(theme::at(16.)).child(
        div()
            .size(theme::at(8.))
            .rounded_full()
            .bg(color(theme::TEXT)),
    )
}

fn character(part: &str) -> Div {
    let kind = kind(part);
    // Behind the glyph, inside the cell: two tiles side by side stay two.
    let tile = matches!(kind, Kind::Symbol | Kind::Space).then(|| {
        div()
            .absolute()
            .top(theme::at(1.))
            .bottom(theme::at(1.))
            .left(px(1.))
            .right(px(1.))
            .rounded(px(5.))
            .bg(color(theme::CONTROL))
    });
    let line = (kind == Kind::Digit).then(|| {
        div()
            .absolute()
            .bottom(theme::at(1.))
            .left(px(2.))
            .right(px(2.))
            .h(px(1.5))
            .bg(color(theme::MUTED))
    });
    // A tile needs air around its sign, a letter only enough to stand alone.
    cell()
        .px(theme::at(if tile.is_some() { 4. } else { 1.5 }))
        .children(tile)
        .children(line)
        .child(glyph(part))
}

/// The dots of a hidden secret, or the secret. `reached` goes from 0 to 1 while
/// it is revealed: the characters take the places of the dots from the left.
pub fn view(secret: Option<&str>, reached: f32) -> Div {
    let count = secret.map_or(MASK, |s| cells(s).count());
    let until = (reached * count as f32).ceil() as usize;
    let mut rest = secret.map(cells);
    let parts: Vec<Div> = (0..count)
        .map(|i| match rest.as_mut().and_then(Iterator::next) {
            Some(part) if i < until => character(part),
            _ if i < MASK => dot(),
            // Past the dots there is nothing until it is reached.
            _ => cell(),
        })
        .collect();
    div()
        .flex()
        .flex_wrap()
        .gap_y(theme::at(4.))
        .min_w_0()
        .text_size(theme::SECRET)
        .line_height(theme::at(32.))
        // Even figures, a struck zero and the letters that are told apart.
        .font_features(FontFeatures(Arc::new(vec![
            ("tnum".into(), 1),
            ("zero".into(), 1),
            ("ss02".into(), 1),
        ])))
        .children(parts)
}
