//! Theme constants, palette, type scale and small colour helpers.

use rune::{Color, TextStyle};

pub(crate) const KNOB: f32 = 10.0;
pub(crate) const TRACK_H: f32 = 3.0;
pub(crate) const SCRUB_H: f32 = 24.0;
pub(crate) const VOL_W: f32 = 88.0;
pub(crate) const VOL_H: f32 = 20.0;

pub(crate) const PANEL_W_SPEED: f32 = 384.0;
pub(crate) const PANEL_W_AUDIO: f32 = 440.0;
pub(crate) const PANEL_W_CHAPTERS: f32 = 360.0;
pub(crate) const PANEL_W_SETTINGS: f32 = 392.0;
pub(crate) const PANEL_W_SHORTCUTS: f32 = 640.0;
pub(crate) const PANEL_W_PLAYLIST: f32 = 420.0;

pub(crate) const THUMB_W: u32 = 320;
pub(crate) const THUMB_H: u32 = 180;
pub(crate) const HOVER_CARD_W: f32 = 244.0;
pub(crate) const HOVER_IMAGE_H: f32 = 137.0;
pub(crate) const HOVER_FOOTER_H: f32 = 46.0;
pub(crate) const PANEL_RADIUS: f32 = 22.0;
pub(crate) const PANEL_RIGHT: f32 = 26.0;
pub(crate) const PANEL_TOP: f32 = 104.0;
pub(crate) const PANEL_BOTTOM: f32 = 158.0;

pub(crate) const APP_BG: Color = Color {
    r: 0.027,
    g: 0.039,
    b: 0.063,
    a: 1.0,
};
pub(crate) const DARK_INK: Color = Color {
    r: 0.016,
    g: 0.016,
    b: 0.016,
    a: 1.0,
};
pub(crate) const ERROR_RED: Color = Color {
    r: 0.95,
    g: 0.45,
    b: 0.42,
    a: 1.0,
};

pub(crate) const DISPLAY: TextStyle = TextStyle::new(29.0, 750.0);
pub(crate) const COVER_TITLE: TextStyle = TextStyle::new(44.0, 800.0);
pub(crate) const HERO_TITLE: TextStyle = TextStyle::new(33.0, 760.0);
pub(crate) const DROP_TITLE: TextStyle = TextStyle::new(25.0, 720.0);
pub(crate) const PANEL_TITLE: TextStyle = TextStyle::new(17.5, 700.0);
pub(crate) const BIG_NUMBER: TextStyle = TextStyle::new(38.0, 750.0);
pub(crate) const ROW_LABEL: TextStyle = TextStyle::new(13.5, 560.0);
pub(crate) const BODY_S: TextStyle = TextStyle::new(12.5, 500.0);
pub(crate) const BODY_M: TextStyle = TextStyle::new(13.5, 500.0);
pub(crate) const META: TextStyle = TextStyle::new(11.5, 600.0);
pub(crate) const HINT: TextStyle = TextStyle::new(11.5, 500.0);
pub(crate) const TINY: TextStyle = TextStyle::new(10.5, 600.0);
pub(crate) const TIME_STYLE: TextStyle = TextStyle::new(12.5, 600.0).mono();
pub(crate) const BTN_STYLE: TextStyle = TextStyle::new(14.0, 650.0);

pub(crate) fn white(a: f32) -> Color {
    Color::WHITE.alpha(a)
}

pub(crate) fn black(a: f32) -> Color {
    Color::BLACK.alpha(a)
}

pub(crate) fn glass() -> Color {
    Color::srgb(0x0d1420).alpha(0.90)
}

/// Octoplay icon blue used for active toggles, chips and artwork tiles.
pub(crate) fn brand() -> Color {
    Color::srgb(0xadd0ff)
}

/// Deep Octokit/Octodroid blue used for ambient glows and gradient accents.
pub(crate) fn brand_deep() -> Color {
    Color::srgb(0x3a76d8)
}
