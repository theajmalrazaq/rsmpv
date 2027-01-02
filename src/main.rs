//! Octoplay — a native desktop video player.
//!
//! * **mpv** (via `libmpv`) does the heavy lifting: demuxing, decoding, audio output,
//!   subtitles, seeking and timing.
//! * **Rune** draws the entire interface (GPU-rendered) and delivers input.
//! * The render bridge prefers mpv's OpenGL render API on a surfaceless EGL context: each frame
//!   is rendered on the GPU into an FBO texture, exported as a dmabuf, and handed zero-copy to
//!   Rune's Vulkan [`NativeSurface`]. If dmabuf is unavailable the frame is read back once per
//!   frame; if EGL/OpenGL cannot start, libmpv's software render API is used instead. The UI
//!   thread talks to mpv through the client API.
//!
//! Run it with a file:
//! ```text
//! cargo run --release -- /path/to/video.mp4
//! ```
//! or open the window and drop a file / press **Open**.

mod clock;
mod icons;
mod model;
mod persist;
mod player;
mod render;
mod ui;
mod util;

use player::{on_key, poll, setup, state};
use rune::{App, AppSpec};
use ui::{
    scene_audio, scene_audioonly, scene_chapters, scene_empty, scene_hover, scene_loading,
    scene_paused, scene_playing, scene_playlist, scene_recent, scene_resume, scene_settings,
    scene_shortcuts, scene_speed, view,
};

fn main() {
    let spec = AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        min_size: Some((960.0, 620.0)),
        scenes: &[
            ("empty", scene_empty),
            ("playing", scene_playing),
            ("paused", scene_paused),
            ("speed", scene_speed),
            ("audio", scene_audio),
            ("chapters", scene_chapters),
            ("playlist", scene_playlist),
            ("resume", scene_resume),
            ("recent", scene_recent),
            ("settings", scene_settings),
            ("shortcuts", scene_shortcuts),
            ("hover", scene_hover),
            ("loading", scene_loading),
            ("audioonly", scene_audioonly),
        ],
        ..AppSpec::new("Octoplay", (1280.0, 760.0), state, view)
    };
    App::new(spec).run();
}
