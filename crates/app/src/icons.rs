//! The app's icons: 24 by 24 shapes, filled and
//! stroked, served as SVG assets that gpui tints with the text color.

use std::borrow::Cow;

use gpui::{AssetSource, Pixels, Rgba, SharedString, Svg, prelude::*, svg};

/// Name, fill path, stroke path.
const PATHS: &[(&str, &str, &str)] = &[
    (
        "now-playing",
        "M5 9h3.5L13 5v14l-4.5-4H5z",
        "M16.5 9a4 4 0 0 1 0 6",
    ),
    (
        "play",
        "M8 5.5v13a1 1 0 0 0 1.5.86l10.5-6.5a1 1 0 0 0 0-1.72L9.5 4.64A1 1 0 0 0 8 5.5z",
        "",
    ),
    (
        "pause",
        "M7 5h2a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM15 5h2a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1h-2a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1z",
        "",
    ),
    (
        "previous",
        "M19 6.3v11.4a1 1 0 0 1-1.53.85L9 13.27a1.5 1.5 0 0 1 0-2.54l8.47-5.28A1 1 0 0 1 19 6.3z",
        "M6 5v14",
    ),
    (
        "next",
        "M5 6.3v11.4a1 1 0 0 0 1.53.85L15 13.27a1.5 1.5 0 0 0 0-2.54L6.53 5.45A1 1 0 0 0 5 6.3z",
        "M18 5v14",
    ),
    ("queue", "", "M4 7h16M4 12h16M4 17h16"),
    ("list", "", "M4 6h16M4 12h16M4 18h16"),
    (
        "grid",
        "M5 4h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zM15 4h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1h-4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zM5 14h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1zM15 14h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1h-4a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1z",
        "",
    ),
    ("clear", "", "M6 6l12 12M18 6L6 18"),
    (
        "help",
        "",
        "M8 8.5a4 4 0 1 1 6 3.5c-1.3.8-2 1.5-2 3M12 19.5v.01",
    ),
    ("check", "", "M5 12.5l4.5 4.5L19 7.5"),
    ("chevron-down", "", "M7 10l5 5 5-5"),
    (
        "shuffle",
        "",
        "M3 7h3.5c2 0 3.2.9 4.3 2.6l2.4 4.8c1.1 1.7 2.3 2.6 4.3 2.6H20M3 17h3.5c1.4 0 2.4-.4 3.2-1.2M13.3 8.2C14.1 7.4 15.1 7 16.5 7H20M17.5 4.5 20 7l-2.5 2.5M17.5 14.5 20 17l-2.5 2.5",
    ),
    (
        "repeat",
        "",
        "M4 11V9.5A3.5 3.5 0 0 1 7.5 6H20M17 3l3 3-3 3M20 13v1.5a3.5 3.5 0 0 1-3.5 3.5H4M7 21l-3-3 3-3",
    ),
    (
        "repeat-one",
        "",
        "M4 11V9.5A3.5 3.5 0 0 1 7.5 6H20M17 3l3 3-3 3M20 13v1.5a3.5 3.5 0 0 1-3.5 3.5H4M7 21l-3-3 3-3M11 10.5l1.5-1v5",
    ),
    (
        "volume-high",
        "M3 9h4l5-4v14l-5-4H3z",
        "M15.5 9a4 4 0 0 1 0 6M18.5 6a8 8 0 0 1 0 12",
    ),
    (
        "volume-low",
        "M3 9h4l5-4v14l-5-4H3z",
        "M15.5 9a4 4 0 0 1 0 6",
    ),
    (
        "volume-muted",
        "M3 9h4l5-4v14l-5-4H3z",
        "M16 9l6 6M22 9l-6 6",
    ),
];

pub struct Icons;

impl Icons {
    fn svg_of(name: &str) -> Option<String> {
        let (_, fill, stroke) = PATHS.iter().find(|(n, _, _)| *n == name)?;
        let mut svg =
            String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">"#);
        if !fill.is_empty() {
            svg.push_str(&format!(r#"<path d="{fill}" fill="black"/>"#));
        }
        if !stroke.is_empty() {
            svg.push_str(&format!(
                r#"<path d="{stroke}" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#
            ));
        }
        svg.push_str("</svg>");
        Some(svg)
    }
}

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let name = path
            .strip_prefix("icons/")
            .and_then(|p| p.strip_suffix(".svg"));
        Ok(name
            .and_then(Self::svg_of)
            .map(|svg| Cow::Owned(svg.into_bytes())))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(PATHS
            .iter()
            .map(|(name, _, _)| format!("icons/{name}.svg").into())
            .collect())
    }
}

/// Icon `name`, `size` square, in `color`: an SVG doesn't take its
/// parent's text color.
pub fn icon(name: &str, size: Pixels, color: Rgba) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(size)
        .flex_none()
        .text_color(color)
}
