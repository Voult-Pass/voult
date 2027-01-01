//! The icons the app draws, so no asset crate is needed. Names follow
//! gpui-component's (`icons/<name>.svg`), which its menus also load.

use std::borrow::Cow;

use gpui::{AssetSource, Hsla, SharedString, Styled as _, Svg, svg};

pub struct Assets;

/// One family: strokes on a 24 x 24 grid, 1.7 wide with round ends, corners
/// rounded by about 2, 2 to 3 free on every side.
const ICONS: &[(&str, &str)] = &[
    ("window-minimize", "M6 12.5h12"),
    (
        "window-maximize",
        "M8 6h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2z",
    ),
    (
        "window-restore",
        "M8 9.5h5.5A1.5 1.5 0 0 1 15 11v5.5a1.5 1.5 0 0 1-1.5 1.5H8a1.5 1.5 0 0 1-1.5-1.5V11A1.5 1.5 0 0 1 8 9.5z M9.5 6h6.5a2 2 0 0 1 2 2v6.5",
    ),
    ("window-close", "M7 7l10 10 M17 7L7 17"),
    // Lock in the title bar: smaller than `lock`, to sit with the window buttons.
    (
        "window-lock",
        "M7 10.5h10a1.5 1.5 0 0 1 1.5 1.5v5.5A1.5 1.5 0 0 1 17 19H7a1.5 1.5 0 0 1-1.5-1.5V12A1.5 1.5 0 0 1 7 10.5z M8.5 10.5v-2a3.5 3.5 0 0 1 7 0v2",
    ),
    ("close", "M7 7l10 10 M17 7L7 17"),
    (
        "eye",
        "M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z M12 9.2a2.8 2.8 0 1 0 0 5.6a2.8 2.8 0 0 0 0-5.6z",
    ),
    (
        "eye-off",
        "M4 4l16 16 M10 5.7a9 9 0 0 1 2-.2c6 0 9.5 6.5 9.5 6.5a17 17 0 0 1-2.8 3.5 M6.5 7.3A16 16 0 0 0 2.5 12S6 18.5 12 18.5a9.5 9.5 0 0 0 4.2-1 M10 10a2.8 2.8 0 0 0 4 4",
    ),
    (
        "copy",
        "M11 9h7a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-7a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2z M15 5.5A1.5 1.5 0 0 0 13.5 4H6a2 2 0 0 0-2 2v7.5A1.5 1.5 0 0 0 5.5 15",
    ),
    ("plus", "M12 5v14 M5 12h14"),
    ("minus", "M5 12h14"),
    (
        "search",
        "M10.5 4a6.5 6.5 0 1 0 0 13a6.5 6.5 0 0 0 0-13z M20 20l-4.9-4.9",
    ),
    (
        "lock",
        "M7 11h10a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2v-5a2 2 0 0 1 2-2z M8 11V8a4 4 0 0 1 8 0v3",
    ),
    ("ellipsis", "M5.5 12h.01 M12 12h.01 M18.5 12h.01"),
    (
        "trash",
        "M4 6.5h16 M9 6.5V5a1.5 1.5 0 0 1 1.5-1.5h3A1.5 1.5 0 0 1 15 5v1.5 M6 6.5l.8 11.7A2 2 0 0 0 8.8 20h6.4a2 2 0 0 0 2-1.8L18 6.5",
    ),
    ("restore", "M4 12a8 8 0 1 0 2.5-5.8 M4 4v5h5"),
    (
        "settings",
        "M10.3 5.6 L10.6 3.3 L13.4 3.3 L13.7 5.6 L15.3 6.3 L17.2 4.9 L19.1 6.8 L17.7 8.7 L18.4 10.3 L20.7 10.6 L20.7 13.4 L18.4 13.7 L17.7 15.3 L19.1 17.2 L17.2 19.1 L15.3 17.7 L13.7 18.4 L13.4 20.7 L10.6 20.7 L10.3 18.4 L8.7 17.7 L6.8 19.1 L4.9 17.2 L6.3 15.3 L5.6 13.7 L3.3 13.4 L3.3 10.6 L5.6 10.3 L6.3 8.7 L4.9 6.8 L6.8 4.9 L8.7 6.3z M12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z",
    ),
    (
        "devices",
        "M6.5 5h11a2 2 0 0 1 2 2v8.5h-15V7a2 2 0 0 1 2-2z M2.5 19h19",
    ),
    (
        "folder",
        "M3.5 7.5a2 2 0 0 1 2-2h3.3a2 2 0 0 1 1.4.6l1.2 1.2a2 2 0 0 0 1.4.6h5.7a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z",
    ),
    (
        "unfiled",
        "M4 13.5l2.4-6.9A2 2 0 0 1 8.3 5.2h7.4a2 2 0 0 1 1.9 1.4L20 13.5 M4 13.5V17a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-3.5h-4.5a3.5 3.5 0 0 1-7 0z",
    ),
    (
        "items",
        "M6 4.5h12a2 2 0 0 1 2 2V9a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6.5a2 2 0 0 1 2-2z M6 14h12a2 2 0 0 1 2 2v1.5a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V16a2 2 0 0 1 2-2z M7.5 7.8h.01",
    ),
    (
        "external-link",
        "M14 4.5h5.5V10 M19.5 4.5L11 13 M18 14v3.5a2 2 0 0 1-2 2H6.5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2H10",
    ),
    (
        "edit",
        "M4.5 19.5l.9-4.1L15.8 5a2 2 0 0 1 2.8 0l.4.4a2 2 0 0 1 0 2.8L8.6 18.6z M14 7l3 3",
    ),
    ("check", "M5 12.5l4.5 4.5L19 7.5"),
    ("chevron-down", "M7 10l5 5 5-5"),
    ("chevron-up", "M7 14l5-5 5 5"),
    ("chevron-right", "M10 7l5 5-5 5"),
    ("chevron-left", "M14 7l-5 5 5 5"),
    ("arrow-left", "M19 12H5 M11 6l-6 6 6 6"),
    (
        "triangle-alert",
        "M10.3 5l-6.8 11.5A2 2 0 0 0 5.2 19.5h13.6a2 2 0 0 0 1.7-3L13.7 5a2 2 0 0 0-3.4 0z M12 9.5v4 M12 16.5h.01",
    ),
    (
        "info",
        "M12 3.5a8.5 8.5 0 1 0 0 17a8.5 8.5 0 0 0 0-17z M12 11.5V16 M12 8.3h.01",
    ),
    ("refresh", "M20 12a8 8 0 1 1-2.5-5.8 M20 4v5h-5"),
    (
        "key",
        "M8.5 10.5a5 5 0 1 0 0 10a5 5 0 0 0 0-10z M12 12L20 4 M16.5 7.5l2.5 2.5",
    ),
    (
        "user",
        "M12 4a4 4 0 1 0 0 8a4 4 0 0 0 0-8z M4.5 20a7.5 7.5 0 0 1 15 0",
    ),
    (
        "note",
        "M7 4h7l4.5 4.5V18a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z M13.5 4.2V9h4.8 M8.5 13h6.5 M8.5 16.3h4",
    ),
    (
        "clock",
        "M12 3.5a8.5 8.5 0 1 0 0 17a8.5 8.5 0 0 0 0-17z M12 7.5V12l3 2",
    ),
    ("power", "M12 3.5v8 M7.2 6.8a7.5 7.5 0 1 0 9.6 0"),
    (
        "shield",
        "M12 3.5l7 2.5v5.5c0 4.3-2.9 7.4-7 9-4.1-1.6-7-4.7-7-9V6z M9 12l2.2 2.2L15 10.3",
    ),
    (
        "cloud",
        "M7.5 18.5a4 4 0 0 1-.6-7.950A5.5 5.5 0 0 1 17.5 10a4.3 4.3 0 0 1-.5 8.5z",
    ),
    (
        "globe",
        "M12 3.5a8.5 8.5 0 1 0 0 17a8.5 8.5 0 0 0 0-17z M3.5 12h17 M12 3.5c2.5 2.3 3.5 5.3 3.5 8.5s-1 6.2-3.5 8.5c-2.5-2.3-3.5-5.3-3.5-8.5s1-6.2 3.5-8.5z",
    ),
    (
        "vault",
        "M6 4h12a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z M12 8a3.5 3.5 0 1 0 0 7a3.5 3.5 0 0 0 0-7z M12 8V6.5 M12 16.5V15 M8.5 11.5H7 M17 11.5h-1.5 M7 19v1.5 M17 19v1.5",
    ),
    (
        "file",
        "M7 4h7l4.5 4.5V18a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z M13.5 4.2V9h4.8",
    ),
];

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let name = path
            .strip_prefix("icons/")
            .and_then(|p| p.strip_suffix(".svg"));
        let found = ICONS.iter().find(|(n, _)| Some(*n) == name);
        Ok(found.map(|(_, d)| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="{d}"/></svg>"#
            );
            Cow::Owned(svg.into_bytes())
        }))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// An 18 px icon from the table above.
pub fn icon(name: &str, color: Hsla) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(crate::theme::at(18.))
        .flex_none()
        .text_color(color)
}

#[cfg(test)]
mod tests {
    use super::ICONS;

    #[test]
    fn every_name_is_there_once() {
        for (i, (name, _)) in ICONS.iter().enumerate() {
            assert!(!ICONS[..i].iter().any(|(n, _)| n == name), "{name}");
        }
    }
}
