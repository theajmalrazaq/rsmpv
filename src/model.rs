//! Core value types shared by the player and UI.

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    None,
    Speed,
    Audio,
    Chapters,
    Playlist,
    Settings,
    Shortcuts,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Chapter {
    pub(crate) time: f64,
    pub(crate) title: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Track {
    pub(crate) id: i64,
    pub(crate) label: String,
    pub(crate) selected: bool,
}

#[derive(Default, Clone, PartialEq)]
pub(crate) struct Tracks {
    pub(crate) audio: Vec<Track>,
    pub(crate) subs: Vec<Track>,
    pub(crate) video: bool,
    pub(crate) loaded: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum Pick {
    Audio(i64),
    Sub(Option<i64>),
}
