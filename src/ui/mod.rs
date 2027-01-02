//! Rune UI: theme, reusable widgets, popover panels, landing/cover screens and headless scenes.

pub(crate) mod panels;
pub(crate) mod scenes;
pub(crate) mod screens;
pub(crate) mod theme;
pub(crate) mod widgets;

#[allow(unused_imports)]
pub(crate) use panels::*;
pub(crate) use scenes::*;
pub(crate) use screens::*;
pub(crate) use theme::*;
#[allow(unused_imports)]
pub(crate) use widgets::*;
#[allow(unused_imports)]
pub(crate) use widgets::*;

use crate::clock::ends_at;
use crate::icons;
use crate::model::{Chapter, Panel, Pick, Track};
use crate::persist::{resume_time_in, RECENT_SHOWN};
use crate::player::{
    open_dialog, open_subtitle_dialog, open_url_from_clipboard, State, RESUME_MIN, SEEK_STEP,
    SPEEDS, VOLUME_STEP,
};
use crate::render::mode_label;
use crate::util::*;
use rune::{
    col, el, icon, row, text, Color, Cursor, Cx, Drag, El, Icon, Phase, PointerEvent, ScrollSpec,
    SurfaceFit, Tx,
};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
