//! The app's colors and sizes, in light and dark.

use std::sync::atomic::{AtomicU8, Ordering};

use gpui::{
    App, Font, FontFallbacks, Global, Pixels, Rgba, Window, WindowAppearance, px, rgb, rgba,
};
use lune_core::ColorScheme;

use crate::lune::LuneEntity;

pub const ROW_HEIGHT: f32 = 24.;
pub const COVER_SIZE: f32 = 160.;
pub const ALBUM_PADDING: f32 = 12.;
/// Between a track row's edges and its first and last cells.
pub const CELL_INSET: f32 = 6.;
pub const TEXT_SIZE: f32 = 13.;

#[derive(Clone, Copy)]
pub struct Theme {
    /// Panes and bars.
    pub window: Rgba,
    /// Text fields.
    pub base: Rgba,
    pub text: Rgba,
    pub highlight: Rgba,
    pub highlighted_text: Rgba,
    /// Lines between panes.
    pub border: Rgba,
    pub warning: Rgba,
}

/// The color scheme chosen in Preferences, as [`ColorScheme`] in order.
static SCHEME: AtomicU8 = AtomicU8::new(0);

/// The font the app is drawn in.
struct AppFont(Font);

impl Global for AppFont {}

pub fn font(cx: &App) -> Font {
    cx.try_global::<AppFont>()
        .map_or_else(Font::default, |font| font.0.clone())
}

/// Draws the app in the color scheme and font chosen in Preferences from
/// the next frame on.
pub fn apply_preferences(lune: &LuneEntity, cx: &mut App) {
    let preferences = lune.read(cx).preferences();
    set_scheme(preferences.color_scheme());
    let font = font_of(preferences.font());
    cx.set_global(AppFont(font));
}

/// The system's font draws what `family` can't: the characters it lacks
/// (such as a menu's ✓), or everything when it isn't installed.
fn font_of(family: Option<&str>) -> Font {
    let system = Font::default();
    match family {
        None => system,
        Some(family) => Font {
            family: family.to_owned().into(),
            fallbacks: Some(FontFallbacks::from_fonts(vec![system.family.to_string()])),
            ..system
        },
    }
}

fn set_scheme(scheme: ColorScheme) {
    let index = ColorScheme::ALL
        .iter()
        .position(|s| *s == scheme)
        .unwrap_or(0);
    SCHEME.store(index as u8, Ordering::Relaxed);
}

fn dark(window: &Window) -> bool {
    match ColorScheme::ALL.get(SCHEME.load(Ordering::Relaxed) as usize) {
        Some(ColorScheme::Light) => false,
        Some(ColorScheme::Dark) => true,
        _ => matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    }
}

impl Theme {
    pub fn of(window: &Window) -> Self {
        match dark(window) {
            true => Self {
                window: rgb(0x353535),
                base: rgb(0x2a2a2a),
                text: rgb(0xffffff),
                highlight: rgb(0x2a82da),
                highlighted_text: rgb(0xffffff),
                border: rgb(0x202020),
                warning: rgb(0xd93025),
            },
            false => Self {
                window: rgb(0xefefef),
                base: rgb(0xffffff),
                text: rgb(0x000000),
                highlight: rgb(0x308cc6),
                highlighted_text: rgb(0xffffff),
                border: rgb(0xc4c4c4),
                warning: rgb(0xd93025),
            },
        }
    }

    /// The text color at `alpha`.
    pub fn tint(&self, alpha: f32) -> Rgba {
        let mut color = self.text;
        color.alpha = alpha;
        color
    }

    /// Text that says less: details, counts, times.
    pub fn muted(&self) -> Rgba {
        self.tint(0.7)
    }

    pub fn stripe(&self) -> Rgba {
        self.tint(0.05)
    }

    pub fn hover(&self) -> Rgba {
        self.tint(0.1)
    }

    /// The error banner's background.
    pub fn warning_tint(&self) -> Rgba {
        let mut color = self.warning;
        color.alpha = 0.18;
        color
    }

    /// The highlight as a foreground (toggled buttons, the playing track).
    pub fn accent(&self) -> Rgba {
        self.highlight
    }
}

/// A size relative to the text size.
pub fn scaled(factor: f32) -> Pixels {
    px(TEXT_SIZE * factor)
}

/// Unused colors stay out of the lint.
pub fn transparent() -> Rgba {
    rgba(0x00000000)
}

#[cfg(test)]
#[path = "tests/theme_test.rs"]
mod tests;
