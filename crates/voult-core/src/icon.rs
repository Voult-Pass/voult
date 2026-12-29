//! Site icons kept in the vault. `DESIGN.md` section 5.
//!
//! An icon is a small PNG in base64, one for each origin, under the vault setting
//! `icon/<origin>`. It belongs to the vault and not to an item: setting a field
//! counts as an edit, which would bring back an item another computer trashed.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use crate::fold::{Item, State};
use crate::matching::canonical_origin;
use crate::ops::{Op, Value};

/// Width and height of every icon, in pixels.
pub const SIDE: u32 = 32;
/// Largest PNG taken, in bytes: 32 x 32 pixels that do not compress, and a little.
pub const MAX_ICON: usize = 5 * 1024;

const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
/// Short chunks that say how to read the colours. Everything else is refused,
/// above all chunks that hold compressed data or more frames.
const HARMLESS: [&[u8]; 5] = [b"sRGB", b"gAMA", b"cHRM", b"sBIT", b"pHYs"];

fn key(origin: &str) -> String {
    format!("icon/{origin}")
}

/// The PNG inside `text`, if it is one that every program here may show. Icons
/// come from web pages and other computers, so this is checked on the way in
/// and again on the way out.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    // Before decoding: base64 makes four characters of three bytes.
    if text.len() > MAX_ICON.div_ceil(3) * 4 {
        return None;
    }
    let png = STANDARD.decode(text).ok()?;
    (png.len() <= MAX_ICON && is_plain_png(&png)).then_some(png)
}

/// 32 x 32, 8 bits, not interlaced, no unusual chunks, nothing after the end.
/// The fixed size bounds what decoding the pixels can take.
fn is_plain_png(png: &[u8]) -> bool {
    let Some(mut rest) = png.strip_prefix(SIGNATURE) else {
        return false;
    };
    let (mut header, mut pixels) = (false, false);
    while let Some((kind, data, after)) = chunk(rest) {
        rest = after;
        match kind {
            b"IHDR" if !header => {
                let [size @ .., depth, colour, 0, 0, 0] = data else {
                    return false;
                };
                let side = SIDE.to_be_bytes();
                // Colour type 2 is RGB, 6 is RGB with transparency.
                header = size == [side, side].concat() && *depth == 8 && matches!(colour, 2 | 6);
                if !header {
                    return false;
                }
            }
            b"IDAT" if header => pixels = true,
            b"IEND" => return pixels && data.is_empty() && rest.is_empty(),
            _ if header && data.len() <= 32 && HARMLESS.contains(&kind.as_slice()) => {}
            _ => return false,
        }
    }
    false
}

/// `u32 BE length ‖ kind ‖ data ‖ checksum`, and what follows it. The checksum is
/// left to the decoder: a wrong one is damage, not a danger.
fn chunk(bytes: &[u8]) -> Option<(&[u8; 4], &[u8], &[u8])> {
    let (len, rest) = bytes.split_first_chunk::<4>()?;
    let (kind, rest) = rest.split_first_chunk::<4>()?;
    let (data, rest) = rest.split_at_checked(usize::try_from(u32::from_be_bytes(*len)).ok()?)?;
    Some((kind, data, rest.get(4..)?))
}

/// The write that keeps `icon` for `origin`; `None` if either is not usable.
pub fn set(origin: &str, icon: String) -> Option<Op> {
    decode(&icon)?;
    Some(Op::VaultSet {
        key: key(&canonical_origin(origin)?),
        value: Value::Text(icon),
    })
}

impl State {
    /// The icon kept for a canonical origin, in base64.
    pub fn icon(&self, origin: &str) -> Option<&str> {
        match self.settings.get(&key(origin)) {
            Some(Value::Text(icon)) if decode(icon).is_some() => Some(icon),
            _ => None,
        }
    }

    /// The origin whose icon stands for this item: its first address with one.
    pub fn icon_origin(&self, item: &Item) -> Option<String> {
        let mut origins = item.urls().iter().filter_map(|url| canonical_origin(url));
        origins.find(|origin| self.icon(origin).is_some())
    }
}

#[cfg(test)]
#[path = "icon_tests.rs"]
mod tests;
