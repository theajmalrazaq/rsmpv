//! Rune MPV — a native desktop video player.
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

use libmpv2::Mpv;
use rune::native_surface::{ByteFrame, ColorInfo, Format, PlaneRecycler};
use rune::{
    col, el, icon, row, text, App, AppSpec, Color, Cursor, Cx, Drag, El, FileDialogOptions, Icon,
    Key, KeyEvent, NativeSurface, Phase, PointerEvent, ScrollSpec, SurfaceFit, TextStyle, Tx,
    Waker,
};
use std::alloc::{alloc, dealloc, Layout};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------------------------
// Constants, palette & type scale (a dark, cinematic, chrome-over-video look)
// ---------------------------------------------------------------------------------------------

const KNOB: f32 = 10.0;
const TRACK_H: f32 = 3.0;
const SCRUB_H: f32 = 24.0;
const VOL_W: f32 = 88.0;
const VOL_H: f32 = 20.0;

const SEEK_STEP: f64 = 10.0;
const VOLUME_STEP: f64 = 5.0;
const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
const SUB_SCALES: [f64; 4] = [0.9, 1.0, 1.15, 1.3];

const PANEL_W_SPEED: f32 = 384.0;
const PANEL_W_AUDIO: f32 = 440.0;
const PANEL_W_CHAPTERS: f32 = 360.0;
const PANEL_W_SETTINGS: f32 = 392.0;
const PANEL_W_SHORTCUTS: f32 = 640.0;
const PANEL_W_PLAYLIST: f32 = 420.0;

const RECENT_MAX: usize = 8;
const RECENT_SHOWN: usize = 4;
const RESUME_MIN: f64 = 5.0;
const RESUME_END_MARGIN: f64 = 8.0;

const THUMB_W: u32 = 320;
const THUMB_H: u32 = 180;
const HOVER_CARD_W: f32 = 244.0;
const HOVER_IMAGE_H: f32 = 137.0;
const HOVER_FOOTER_H: f32 = 46.0;
const PANEL_RADIUS: f32 = 22.0;
const PANEL_RIGHT: f32 = 26.0;
const PANEL_BOTTOM: f32 = 158.0;

const APP_BG: Color = Color {
    r: 0.02,
    g: 0.022,
    b: 0.028,
    a: 1.0,
};
const DARK_INK: Color = Color {
    r: 0.035,
    g: 0.04,
    b: 0.055,
    a: 1.0,
};
const ERROR_RED: Color = Color {
    r: 0.95,
    g: 0.45,
    b: 0.42,
    a: 1.0,
};

const DISPLAY: TextStyle = TextStyle::new(29.0, 750.0);
const COVER_TITLE: TextStyle = TextStyle::new(44.0, 800.0);
const HERO_TITLE: TextStyle = TextStyle::new(33.0, 760.0);
const DROP_TITLE: TextStyle = TextStyle::new(25.0, 720.0);
const PANEL_TITLE: TextStyle = TextStyle::new(17.5, 700.0);
const BIG_NUMBER: TextStyle = TextStyle::new(38.0, 750.0);
const ROW_LABEL: TextStyle = TextStyle::new(13.5, 560.0);
const BODY_S: TextStyle = TextStyle::new(12.5, 500.0);
const BODY_M: TextStyle = TextStyle::new(13.5, 500.0);
const META: TextStyle = TextStyle::new(11.5, 600.0);
const HINT: TextStyle = TextStyle::new(11.5, 500.0);
const TINY: TextStyle = TextStyle::new(10.5, 600.0);
const TIME_STYLE: TextStyle = TextStyle::new(12.5, 600.0).mono();
const BTN_STYLE: TextStyle = TextStyle::new(14.0, 650.0);

const MEDIA_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "webm", "mov", "m4v", "avi", "wmv", "flv", "ts", "m2ts", "mpg", "mpeg", "3gp",
    "mp3", "flac", "wav", "ogg", "oga", "opus", "m4a", "aac", "aiff", "wma",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    None,
    Speed,
    Audio,
    Chapters,
    Playlist,
    Settings,
    Shortcuts,
}

#[derive(Clone, Debug, PartialEq)]
struct Chapter {
    time: f64,
    title: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Track {
    id: i64,
    label: String,
    selected: bool,
}

#[derive(Default, Clone, PartialEq)]
struct Tracks {
    audio: Vec<Track>,
    subs: Vec<Track>,
    video: bool,
    loaded: bool,
}

#[derive(Clone, Copy)]
enum Pick {
    Audio(i64),
    Sub(Option<i64>),
}

// ---------------------------------------------------------------------------------------------
// Lucide icons (https://lucide.dev, ISC licence) — 24×24 stroke glyphs drawn by Rune's SVG
// rasteriser and tinted with the element colour. A few solid variants (play/pause) match the
// crafted media-control look of the reference.
// ---------------------------------------------------------------------------------------------

mod icons {
    use rune::Icon;

    macro_rules! lucide {
        ($name:ident, $id:literal, $body:literal) => {
            pub static $name: Icon = Icon::svg(
                $id,
                concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body,
                    "</svg>"
                ),
            );
        };
    }

    macro_rules! lucide_solid {
        ($name:ident, $id:literal, $body:literal) => {
            pub static $name: Icon = Icon::svg(
                $id,
                concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body,
                    "</svg>"
                ),
            );
        };
    }

    lucide_solid!(
        PLAY_SOLID,
        "lucide-play-solid",
        r#"<path d="m6 3 14 9-14 9V3Z"/>"#
    );
    lucide_solid!(
        PAUSE_SOLID,
        "lucide-pause-solid",
        r#"<rect x="14" y="4" width="4" height="16" rx="1.1"/><rect x="6" y="4" width="4" height="16" rx="1.1"/>"#
    );
    // Circular arrow with "10" inside (replay / forward 10 seconds).
    lucide!(
        REPLAY_10,
        "lucide-replay-10",
        r#"<path d="M3 12a9 9 0 1 0 9-9c-2.52 0-4.93 1-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M8.6 10.4v3.4"/><rect x="11" y="9.8" width="3" height="4.4" rx="1.5"/>"#
    );
    lucide!(
        FORWARD_10,
        "lucide-forward-10",
        r#"<path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M8.6 10.4v3.4"/><rect x="11" y="9.8" width="3" height="4.4" rx="1.5"/>"#
    );
    lucide!(
        VOLUME_2,
        "lucide-volume-2",
        r#"<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/>"#
    );
    lucide!(
        VOLUME_1,
        "lucide-volume-1",
        r#"<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/>"#
    );
    lucide!(
        VOLUME_X,
        "lucide-volume-x",
        r#"<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><line x1="22" x2="16" y1="9" y2="15"/><line x1="16" x2="22" y1="9" y2="15"/>"#
    );
    lucide!(
        REPEAT,
        "lucide-repeat",
        r#"<path d="m17 2 4 4-4 4"/><path d="M3 11v-1a4 4 0 0 1 4-4h14"/><path d="m7 22-4-4 4-4"/><path d="M21 13v1a4 4 0 0 1-4 4H3"/>"#
    );
    lucide!(
        SHUFFLE,
        "lucide-shuffle",
        r#"<path d="m18 14 4 4-4 4"/><path d="m18 2 4 4-4 4"/><path d="M2 18h1.973a4 4 0 0 0 3.3-1.7l5.454-8.6a4 4 0 0 1 3.3-1.7H22"/><path d="M2 6h1.972a4 4 0 0 1 3.6 2.2"/><path d="M22 18h-6.041a4 4 0 0 1-3.3-1.8l-.359-.45"/>"#
    );
    lucide!(
        ROTATE_CCW,
        "lucide-rotate-ccw",
        r#"<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/>"#
    );
    lucide!(
        MAXIMIZE,
        "lucide-maximize",
        r#"<path d="M8 3H5a2 2 0 0 0-2 2v3"/><path d="M21 8V5a2 2 0 0 0-2-2h-3"/><path d="M3 16v3a2 2 0 0 0 2 2h3"/><path d="M16 21h3a2 2 0 0 0 2-2v-3"/>"#
    );
    lucide!(
        MINIMIZE,
        "lucide-minimize",
        r#"<path d="M8 3v3a2 2 0 0 1-2 2H3"/><path d="M21 8h-3a2 2 0 0 1-2-2V3"/><path d="M3 16h3a2 2 0 0 1 2 2v3"/><path d="M16 21v-3a2 2 0 0 1 2-2h3"/>"#
    );
    lucide!(
        FOLDER_OPEN,
        "lucide-folder-open",
        r#"<path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/>"#
    );
    lucide!(
        LINK,
        "lucide-link",
        r#"<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>"#
    );
    lucide!(
        LIST,
        "lucide-list",
        r#"<line x1="8" x2="21" y1="6" y2="6"/><line x1="8" x2="21" y1="12" y2="12"/><line x1="8" x2="21" y1="18" y2="18"/><line x1="3" x2="3.01" y1="6" y2="6"/><line x1="3" x2="3.01" y1="12" y2="12"/><line x1="3" x2="3.01" y1="18" y2="18"/>"#
    );
    lucide!(
        FILM,
        "lucide-film",
        r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M7 3v18"/><path d="M3 7.5h4"/><path d="M3 12h18"/><path d="M3 16.5h4"/><path d="M17 3v18"/><path d="M17 7.5h4"/><path d="M17 16.5h4"/>"#
    );
    lucide!(
        MUSIC,
        "lucide-music",
        r#"<path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/>"#
    );
    lucide!(
        UPLOAD,
        "lucide-upload",
        r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" x2="12" y1="3" y2="15"/>"#
    );
    lucide!(
        GAUGE,
        "lucide-gauge",
        r#"<path d="m12 14 4-4"/><path d="M3.34 19a10 10 0 1 1 17.32 0"/>"#
    );
    lucide!(
        CAPTIONS,
        "lucide-captions",
        r#"<rect width="18" height="14" x="3" y="5" rx="2" ry="2"/><path d="M7 15h4M15 15h2M7 11h2M13 11h4"/>"#
    );
    lucide!(
        SLIDERS,
        "lucide-sliders-horizontal",
        r#"<line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/><line x1="8" x2="3" y1="12" y2="12"/><line x1="21" x2="16" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/><line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/>"#
    );
    lucide!(
        X,
        "lucide-x",
        r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#
    );
    lucide!(
        CHEVRON_RIGHT,
        "lucide-chevron-right",
        r#"<path d="m9 18 6-6-6-6"/>"#
    );
    lucide!(
        LAYERS,
        "lucide-layers",
        r#"<path d="M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/>"#
    );
    lucide!(
        AUDIO_LINES,
        "lucide-audio-lines",
        r#"<path d="M2 10v3"/><path d="M6 6v11"/><path d="M10 3v18"/><path d="M14 8v7"/><path d="M18 5v13"/><path d="M22 10v3"/>"#
    );
    lucide!(
        TYPE_ICON,
        "lucide-type",
        r#"<polyline points="4 7 4 4 20 4 20 7"/><line x1="9" x2="15" y1="20" y2="20"/><line x1="12" x2="12" y1="4" y2="20"/>"#
    );
    lucide!(CHECK, "lucide-check", r#"<path d="M20 6 9 17l-5-5"/>"#);
    lucide!(
        MONITOR,
        "lucide-monitor",
        r#"<rect width="20" height="14" x="2" y="3" rx="2"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/>"#
    );
    lucide!(
        IMAGE,
        "lucide-image",
        r#"<rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>"#
    );
    lucide!(
        CLOCK,
        "lucide-clock",
        r#"<circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/>"#
    );
    lucide!(
        LOADER,
        "lucide-loader-circle",
        r#"<path d="M21 12a9 9 0 1 1-6.219-8.56"/>"#
    );
    lucide!(
        KEYBOARD,
        "lucide-keyboard",
        r#"<rect width="20" height="16" x="2" y="4" rx="2"/><path d="M6 8h.01"/><path d="M10 8h.01"/><path d="M14 8h.01"/><path d="M18 8h.01"/><path d="M8 12h.01"/><path d="M12 12h.01"/><path d="M16 12h.01"/><path d="M7 16h10"/>"#
    );
    lucide!(
        LIST_VIDEO,
        "lucide-list-video",
        r#"<path d="M21 6H3"/><path d="M10 12H3"/><path d="M10 18H3"/><path d="M16 6v6l4-3-4-3Z"/>"#
    );
    lucide_solid!(
        SKIP_BACK,
        "lucide-skip-back-solid",
        r#"<polygon points="19 20 9 12 19 4 19 20"/><rect x="4" y="4" width="2" height="16" rx="1"/>"#
    );
    lucide_solid!(
        SKIP_FORWARD,
        "lucide-skip-forward-solid",
        r#"<polygon points="5 4 15 12 5 20 5 4"/><rect x="18" y="4" width="2" height="16" rx="1"/>"#
    );
}

// ---------------------------------------------------------------------------------------------
// mpv render worker
//
// Preferred path on Linux: mpv's OpenGL render API renders each frame on the GPU into an FBO
// texture on a surfaceless EGL context. That texture is exported as a dmabuf and handed straight
// to Rune's Vulkan renderer through `NativeSurface::push_dmabuf`, so the decoded frame never
// touches the CPU. Hardware decoding gets the render node so VAAPI/DRM interop can stay on the
// GPU as well.
//
// If the dmabuf export or import is unavailable, the same GL render target is read back once per
// frame (`glReadPixels`) into a pooled buffer. If EGL/OpenGL cannot be initialized at all, the
// worker falls back to libmpv's software render API, rendering directly into pooled/aligned
// buffers.
// ---------------------------------------------------------------------------------------------

/// Shared render-path status for the UI: starting, GPU dmabuf, GPU readback, or software.
const MODE_STARTING: u8 = 0;
const MODE_GPU_DMABUF: u8 = 1;
const MODE_GPU_READBACK: u8 = 2;
const MODE_SOFTWARE: u8 = 3;

fn mode_label(mode: u8) -> &'static str {
    match mode {
        MODE_GPU_DMABUF => "GPU dmabuf",
        MODE_GPU_READBACK => "GPU readback",
        MODE_SOFTWARE => "Software",
        _ => "Starting",
    }
}

/// A tiny mutex+condvar used to wake the render thread from mpv's update callback.
struct Wake {
    pending: Mutex<bool>,
    cv: Condvar,
}

impl Wake {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            pending: Mutex::new(false),
            cv: Condvar::new(),
        })
    }

    fn notify(&self) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        *pending = true;
        self.cv.notify_all();
    }

    /// Waits up to `timeout` for a notification (or `stop`), without blocking past the timeout.
    /// Returns whether a notification was pending.
    fn wait(&self, stop: &AtomicBool, timeout: Duration) -> bool {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if !*pending && !stop.load(Ordering::Acquire) {
            let (guard, _) = self
                .cv
                .wait_timeout(pending, timeout)
                .unwrap_or_else(|e| e.into_inner());
            pending = guard;
        }
        let woken = *pending;
        *pending = false;
        woken
    }
}

/// 64-byte aligned scratch buffer for libmpv's software renderer (SIMD-friendly stride/pointer).
struct AlignedBuf {
    ptr: *mut u8,
    layout: Layout,
}

impl AlignedBuf {
    fn new(len: usize) -> Self {
        let layout = Layout::from_size_align(len.max(64), 64).expect("valid aligned layout");
        // Every byte is written by mpv before it is read, so no zeroing is needed.
        let ptr = unsafe { alloc(layout) };
        assert!(
            !ptr.is_null(),
            "out of memory allocating video render buffer"
        );
        Self { ptr, layout }
    }
}

impl Drop for AlignedBuf {
    fn drop(&mut self) {
        unsafe { dealloc(self.ptr, self.layout) }
    }
}

/// Recycles `Vec<u8>` frame buffers that Rune is done with, avoiding a fresh allocation
/// for every video frame.
#[derive(Default)]
struct PlanePool {
    free: Mutex<Vec<Vec<u8>>>,
}

impl PlanePool {
    fn take(&self, len: usize) -> Vec<u8> {
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        while let Some(mut buf) = free.pop() {
            if buf.capacity() >= len {
                buf.clear();
                return buf;
            }
        }
        Vec::with_capacity(len)
    }

    fn put(&self, mut buf: Vec<u8>) {
        if buf.capacity() == 0 {
            return;
        }
        buf.clear();
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        if free.len() < 8 {
            free.push(buf);
        }
    }
}

impl PlaneRecycler for PlanePool {
    fn recycle(&self, mut planes: [Vec<u8>; 2]) {
        let buf = std::mem::take(&mut planes[0]);
        self.put(buf);
    }
}

/// Signals when the render context is live (or failed to come up).
type RenderReady = Arc<(Mutex<Option<Result<(), String>>>, Condvar)>;

struct RenderWorker {
    stop: Arc<AtomicBool>,
    wake: Arc<Wake>,
    join: Option<JoinHandle<()>>,
    ready: RenderReady,
}

impl Drop for RenderWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        {
            let _guard = self.wake.pending.lock().unwrap_or_else(|e| e.into_inner());
        }
        self.wake.cv.notify_all();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Hover preview thumbnails
//
// A second, headless libmpv instance seeks the current media in the background and renders a
// small software frame into `thumb_surface`. Requests are debounced and coalesced so moving the
// pointer along the timeline only seeks to where it rests, never interrupting playback.
// ---------------------------------------------------------------------------------------------

struct ThumbRequest {
    target: String,
    time: f64,
    generation: u64,
    stop: bool,
}

struct ThumbShared {
    request: Mutex<ThumbRequest>,
    cv: Condvar,
}

impl ThumbShared {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            request: Mutex::new(ThumbRequest {
                target: String::new(),
                time: 0.0,
                generation: 0,
                stop: false,
            }),
            cv: Condvar::new(),
        })
    }

    fn request(&self, target: &str, time: f64, generation: u64) {
        let mut req = self.request.lock().unwrap_or_else(|e| e.into_inner());
        req.target.clear();
        req.target.push_str(target);
        req.time = time;
        req.generation = generation;
        self.cv.notify_all();
    }

    fn stop(&self) {
        let mut req = self.request.lock().unwrap_or_else(|e| e.into_inner());
        req.stop = true;
        self.cv.notify_all();
    }

    fn is_stopped(&self) -> bool {
        self.request.lock().unwrap_or_else(|e| e.into_inner()).stop
    }
}

struct ThumbWorker {
    shared: Arc<ThumbShared>,
    join: Option<JoinHandle<()>>,
}

impl Drop for ThumbWorker {
    fn drop(&mut self) {
        self.shared.stop();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn spawn_thumb_worker(
    surface: NativeSurface,
    shared: Arc<ThumbShared>,
    frames: Arc<AtomicU64>,
) -> ThumbWorker {
    let worker_shared = Arc::clone(&shared);
    let join = thread::Builder::new()
        .name("rune-mpv-thumb".into())
        .spawn(move || {
            if let Err(e) = thumb_loop(surface, shared, frames) {
                eprintln!("rsmpv: thumbnail worker stopped: {e}");
            }
        })
        .ok();
    ThumbWorker {
        shared: worker_shared,
        join,
    }
}

fn thumb_loop(
    surface: NativeSurface,
    shared: Arc<ThumbShared>,
    frames: Arc<AtomicU64>,
) -> Result<(), String> {
    use libmpv2_sys as sys;

    let mpv = Mpv::with_initializer(|init| {
        let _ = init.set_option("terminal", "no");
        let _ = init.set_option("vo", "libmpv");
        let _ = init.set_option("ao", "null");
        let _ = init.set_option("aid", "no");
        let _ = init.set_option("sid", "no");
        let _ = init.set_option("sub-auto", "no");
        let _ = init.set_option("mute", "yes");
        let _ = init.set_option("volume", "0");
        let _ = init.set_option("input-default-bindings", "no");
        let _ = init.set_option("input-vo-keyboard", "no");
        let _ = init.set_option("osc", false);
        let _ = init.set_option("osd-level", 0i64);
        let _ = init.set_option("keep-open", "yes");
        // Thumbnails are small and short-lived; software decoding avoids opening a second VAAPI
        // device and keeps the worker cheap alongside the main hardware-decoded stream.
        let _ = init.set_option("hwdec", "no");
        Ok(())
    })
    .map_err(|e| format!("thumbnail mpv: {e}"))?;

    let client = mpv
        .create_client(Some("rune-mpv-thumb-render"))
        .map_err(|e| format!("thumbnail render client: {e}"))?;
    let wake = Wake::new();
    let mut api = *b"sw\0";
    let mut params = [
        render_param(
            sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
            api.as_mut_ptr() as *mut c_void,
        ),
        render_param(0, ptr::null_mut()),
    ];
    let mut rc: *mut sys::mpv_render_context = ptr::null_mut();
    let create_err = unsafe {
        sys::mpv_render_context_create(&mut rc, client.ctx.as_ptr(), params.as_mut_ptr())
    };
    if create_err < 0 || rc.is_null() {
        return Err(format!(
            "thumbnail software render context: error {create_err}"
        ));
    }
    unsafe {
        sys::mpv_render_context_set_update_callback(
            rc,
            Some(on_mpv_update),
            Arc::as_ptr(&wake) as *mut c_void,
        );
    }

    let (w, h) = (THUMB_W, THUMB_H);
    let stride = row_stride(w);
    let row_bytes = w as usize * 4;
    let total = row_bytes * h as usize;
    let padded = stride * h as usize;
    let debug = std::env::var_os("RSMPV_RENDER_DEBUG").is_some();
    let scratch = AlignedBuf::new(padded);
    let mut current_target = String::new();
    let mut frame_id: u64 = 0;
    let mut last_generation: u64 = 0;
    let local_stop = AtomicBool::new(false);

    loop {
        let request = {
            let mut req = shared.request.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if req.stop {
                    break None;
                }
                if req.generation != last_generation {
                    let generation = req.generation;
                    let (guard, _) = shared
                        .cv
                        .wait_timeout(req, Duration::from_millis(55))
                        .unwrap_or_else(|e| e.into_inner());
                    if guard.stop {
                        break None;
                    }
                    if guard.generation == generation {
                        last_generation = generation;
                        break Some((guard.target.clone(), guard.time, generation));
                    }
                    req = guard;
                    continue;
                }
                let (guard, _) = shared
                    .cv
                    .wait_timeout(req, Duration::from_millis(200))
                    .unwrap_or_else(|e| e.into_inner());
                req = guard;
            }
        };
        let Some((target, time, generation)) = request else {
            break;
        };
        if target.is_empty() || shared.is_stopped() {
            continue;
        }
        if debug {
            eprintln!("rsmpv: thumb request target={target} time={time:.2} gen={generation}");
        }

        if target != current_target {
            current_target = target.clone();
            if mpv.command("loadfile", &[&target, "replace"]).is_err() {
                current_target.clear();
                continue;
            }
            let deadline = Instant::now() + Duration::from_millis(4000);
            loop {
                if shared.is_stopped() {
                    break;
                }
                let loaded = mpv.get_property::<bool>("file-loaded").unwrap_or(false);
                let dw = mpv.get_property::<i64>("dwidth").unwrap_or(0);
                let dh = mpv.get_property::<i64>("dheight").unwrap_or(0);
                if loaded && dw > 0 && dh > 0 {
                    break;
                }
                if Instant::now() >= deadline {
                    break;
                }
                thread::sleep(Duration::from_millis(12));
            }
            let _ = mpv.set_property("pause", true);
            let loaded_dw = mpv.get_property::<i64>("dwidth").unwrap_or(0);
            if debug {
                let loaded = mpv.get_property::<bool>("file-loaded").unwrap_or(false);
                let dh = mpv.get_property::<i64>("dheight").unwrap_or(0);
                eprintln!(
                    "rsmpv: thumb loaded file-loaded={loaded} dims={}x{}",
                    loaded_dw, dh
                );
            }
            if loaded_dw <= 0 {
                current_target.clear();
                continue;
            }
        }

        let duration = mpv.get_property::<f64>("duration").unwrap_or(0.0);
        let target_time = if duration.is_finite() && duration > 0.0 {
            time.clamp(0.0, (duration - 0.05).max(0.0))
        } else {
            time.max(0.0)
        };
        let time_arg = format!("{target_time:.3}");
        let seek_err = mpv.command("seek", &[&time_arg, "absolute+exact"]);
        if debug {
            let duration = mpv.get_property::<f64>("duration").unwrap_or(-1.0);
            let pos = mpv.get_property::<f64>("time-pos").unwrap_or(-1.0);
            let paused = mpv.get_property::<bool>("pause").unwrap_or(false);
            eprintln!(
                "rsmpv: thumb seek {target_time:.2} err={seek_err:?} duration={duration:.2} pos={pos:.2} paused={paused}"
            );
        }

        let deadline = Instant::now() + Duration::from_millis(2500);
        let mut rendered = false;
        let mut polls = 0u32;
        loop {
            polls += 1;
            if shared.is_stopped() {
                break;
            }
            let superseded = {
                let req = shared.request.lock().unwrap_or_else(|e| e.into_inner());
                req.generation != generation
            };
            if superseded {
                break;
            }
            let seeking = mpv.get_property::<bool>("seeking").unwrap_or(false);
            let pos = mpv.get_property::<f64>("time-pos").unwrap_or(-1.0);
            let near_target =
                (pos - target_time).abs() <= 0.75 || (target_time <= 0.05 && pos.abs() <= 0.5);
            let flags = unsafe { sys::mpv_render_context_update(rc) };
            if debug && (flags != 0 || polls <= 3) {
                eprintln!(
                    "rsmpv: thumb poll={polls} flags={flags} seeking={seeking} pos={pos:.2} target={target_time:.2} near={near_target}"
                );
            }
            if flags & (sys::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME as u64) != 0 {
                let render_err =
                    unsafe { render_sw_into(rc, w, h, stride, scratch.ptr as *mut c_void) };
                if debug {
                    eprintln!("rsmpv: thumb render err={render_err} near={near_target}");
                }
                if render_err >= 0 {
                    if near_target {
                        let mut out: Vec<u8> = Vec::with_capacity(total);
                        // SAFETY: the render above initialised every pixel in `scratch`; the
                        // copy below writes exactly `total` tightly packed bytes into `out`.
                        unsafe {
                            out.set_len(total);
                            for y in 0..h as usize {
                                ptr::copy_nonoverlapping(
                                    scratch.ptr.add(y * stride),
                                    out.as_mut_ptr().add(y * row_bytes),
                                    row_bytes,
                                );
                            }
                        }
                        frame_id = frame_id.wrapping_add(1);
                        let frame = ByteFrame {
                            width: w,
                            height: h,
                            format: Format::Bgrx,
                            color: ColorInfo::default(),
                            planes: [out, Vec::new()],
                        };
                        if surface.push_bytes(frame, frame_id).is_ok() {
                            frames.fetch_add(1, Ordering::Relaxed);
                        }
                        rendered = true;
                    }
                    unsafe { sys::mpv_render_context_report_swap(rc) };
                }
            }
            if rendered && !seeking && near_target {
                break;
            }
            if Instant::now() >= deadline {
                break;
            }
            let _ = wake.wait(&local_stop, Duration::from_millis(12));
        }
    }

    unsafe {
        sys::mpv_render_context_set_update_callback(rc, None, ptr::null_mut());
        sys::mpv_render_context_free(rc);
    }
    drop(client);
    Ok(())
}

fn err_slot(msg: &Arc<Mutex<Option<String>>>, text: String) {
    let mut slot = msg.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(text);
    }
}

unsafe extern "C" fn on_mpv_update(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    // SAFETY: `ctx` is `Arc::as_ptr(&wake)` and the render thread keeps that `Arc` alive
    // until after the render context (and its callback) has been freed.
    let wake = unsafe { &*(ctx as *const Wake) };
    wake.notify();
}

fn render_param(type_: u32, data: *mut c_void) -> libmpv2_sys::mpv_render_param {
    libmpv2_sys::mpv_render_param { type_, data }
}

fn row_stride(width: u32) -> usize {
    let bytes = width as usize * 4;
    (bytes + 63) & !63
}

/// Render target information shared between the UI thread (which knows the physical window
/// size and fit mode) and the render worker (which knows the video dimensions). Keeping this
/// in atomics means the render loop never has to query mpv properties per frame.
struct RenderTargets {
    /// Physical window size packed as `w << 32 | h`.
    display: AtomicU64,
    /// Fit mode: 0 = Fit, 1 = Fill, 2 = Stretch.
    fit: AtomicU8,
    /// Current video display dimensions packed as `w << 32 | h`; 0 until a video is configured.
    source: AtomicU64,
    /// Count of frames successfully published to the native surface.
    frames: AtomicU64,
}

impl RenderTargets {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            display: AtomicU64::new(0),
            fit: AtomicU8::new(0),
            source: AtomicU64::new(0),
            frames: AtomicU64::new(0),
        })
    }

    fn note_frame(&self) {
        self.frames.fetch_add(1, Ordering::Relaxed);
    }

    fn has_frame(&self) -> bool {
        self.frames.load(Ordering::Relaxed) > 0
    }

    fn pack(w: u32, h: u32) -> u64 {
        ((w as u64) << 32) | h as u64
    }

    fn unpack(v: u64) -> (u32, u32) {
        ((v >> 32) as u32, v as u32)
    }

    fn set_display(&self, w: u32, h: u32, fit: u8) {
        self.display.store(Self::pack(w, h), Ordering::Relaxed);
        self.fit.store(fit, Ordering::Relaxed);
    }

    fn display(&self) -> (u32, u32, u8) {
        let (w, h) = Self::unpack(self.display.load(Ordering::Relaxed));
        (w, h, self.fit.load(Ordering::Relaxed))
    }

    fn set_source(&self, w: u32, h: u32) {
        self.source.store(Self::pack(w, h), Ordering::Relaxed);
    }

    fn source(&self) -> (u32, u32) {
        Self::unpack(self.source.load(Ordering::Relaxed))
    }
}

/// Resolve the current video's display dimensions. The UI thread keeps this cached; only if it
/// has not been populated yet does the render worker fall back to querying mpv.
fn source_dims(client: &Mpv, targets: &RenderTargets) -> (u32, u32) {
    let (w, h) = targets.source();
    if w > 0 && h > 0 {
        return (w, h);
    }
    let mut dw = client.get_property::<i64>("dwidth").unwrap_or(0);
    let mut dh = client.get_property::<i64>("dheight").unwrap_or(0);
    if dw <= 0 || dh <= 0 {
        dw = client.get_property::<i64>("width").unwrap_or(0);
        dh = client.get_property::<i64>("height").unwrap_or(0);
    }
    if dw > 0 && dh > 0 {
        let (w, h) = (dw as u32, dh as u32);
        targets.set_source(w, h);
        (w, h)
    } else {
        (0, 0)
    }
}

/// Render resolution for the current preset. Native (0) matches the physical pixel size of the
/// displayed video rectangle, clamped to the source resolution: no arbitrary cap, and no wasted
/// 4K FBO when the video is shown in a smaller window. Presets 1–3 add a hard resolution cap.
fn render_size(dw: u32, dh: u32, quality: u8, win_w: u32, win_h: u32, fit: u8) -> (u32, u32) {
    let dw_f = dw.max(2) as f64;
    let dh_f = dh.max(2) as f64;
    let mut scale = if win_w > 0 && win_h > 0 {
        let sx = win_w as f64 / dw_f;
        let sy = win_h as f64 / dh_f;
        match fit {
            // Fill and Stretch need enough pixels to cover the window.
            1 | 2 => sx.max(sy),
            // Fit / contain needs only the letterboxed video rectangle.
            _ => sx.min(sy),
        }
    } else {
        1.0
    };
    if !scale.is_finite() || scale <= 0.0 {
        scale = 1.0;
    }
    let cap_w = match quality {
        1 => 1920.0,
        2 => 1280.0,
        3 => 854.0,
        _ => dw_f,
    };
    let cap_h = match quality {
        1 => 1080.0,
        2 => 720.0,
        3 => 480.0,
        _ => dh_f,
    };
    // Never upscale above the source or the selected quality cap.
    let cap_scale = (cap_w / dw_f).min(cap_h / dh_f).min(1.0);
    scale = scale.min(cap_scale);
    let w = (((dw_f * scale).round() as u32).max(2)) & !1;
    let h = (((dh_f * scale).round() as u32).max(2)) & !1;
    (w, h)
}

fn signal_ready(ready: &RenderReady, result: Result<(), String>) {
    let (lock, cv) = &**ready;
    let mut slot = lock.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(result);
        cv.notify_all();
    }
}

fn render_ready_signaled(ready: &RenderReady) -> bool {
    let (lock, _) = &**ready;
    lock.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// Blocks until the render worker has created its render context (or failed / timed out).
fn wait_render_ready(ready: &RenderReady) {
    let (lock, cv) = &**ready;
    let mut slot = lock.lock().unwrap_or_else(|e| e.into_inner());
    for _ in 0..100 {
        if slot.is_some() {
            return;
        }
        let (guard, _) = cv
            .wait_timeout(slot, Duration::from_millis(50))
            .unwrap_or_else(|e| e.into_inner());
        slot = guard;
    }
}

fn spawn_render_worker(
    mpv: Arc<Mpv>,
    surface: NativeSurface,
    errors: Arc<Mutex<Option<String>>>,
    budget: Arc<AtomicU8>,
    targets: Arc<RenderTargets>,
    render_mode: Arc<AtomicU8>,
) -> RenderWorker {
    let stop = Arc::new(AtomicBool::new(false));
    let wake = Wake::new();
    let pool = Arc::new(PlanePool::default());
    let ready: RenderReady = Arc::new((Mutex::new(None), Condvar::new()));

    let thread_stop = Arc::clone(&stop);
    let thread_wake = Arc::clone(&wake);
    let thread_errors = Arc::clone(&errors);
    let thread_ready = Arc::clone(&ready);

    let join = thread::Builder::new()
        .name("rune-mpv-render".into())
        .spawn(move || {
            #[cfg(target_os = "linux")]
            let result = {
                let res = if std::env::var_os("RSMPV_SOFTWARE_RENDER").is_some() {
                    Err("software renderer requested".to_string())
                } else {
                    gpu::render_loop_gpu(
                        &mpv,
                        &surface,
                        &thread_wake,
                        &thread_stop,
                        &pool,
                        &budget,
                        &targets,
                        &thread_ready,
                        &render_mode,
                    )
                };
                if res.is_err() && !render_ready_signaled(&thread_ready) {
                    // EGL/OpenGL could not be brought up: use mpv's software renderer.
                    render_loop_sw(
                        &mpv,
                        &surface,
                        &thread_wake,
                        &thread_stop,
                        &pool,
                        &budget,
                        &targets,
                        &thread_ready,
                        &render_mode,
                    )
                } else {
                    res
                }
            };
            #[cfg(not(target_os = "linux"))]
            let result = render_loop_sw(
                &mpv,
                &surface,
                &thread_wake,
                &thread_stop,
                &pool,
                &budget,
                &targets,
                &thread_ready,
                &render_mode,
            );
            signal_ready(&thread_ready, Err("render loop stopped".into()));
            if let Err(e) = result {
                err_slot(&thread_errors, e);
            }
        })
        .ok();

    RenderWorker {
        stop,
        wake,
        join,
        ready,
    }
}

unsafe fn render_sw_into(
    rc: *mut libmpv2_sys::mpv_render_context,
    w: u32,
    h: u32,
    stride: usize,
    ptr: *mut c_void,
) -> i32 {
    use libmpv2_sys as sys;
    let mut size: [i32; 2] = [w as i32, h as i32];
    let mut format = *b"bgr0\0";
    let mut sw_stride: usize = stride;
    let mut render_params = [
        render_param(
            sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_SIZE,
            size.as_mut_ptr() as *mut c_void,
        ),
        render_param(
            sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_FORMAT,
            format.as_mut_ptr() as *mut c_void,
        ),
        render_param(
            sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_STRIDE,
            &mut sw_stride as *mut usize as *mut c_void,
        ),
        render_param(sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_POINTER, ptr),
        render_param(0, ptr::null_mut()),
    ];
    unsafe { sys::mpv_render_context_render(rc, render_params.as_mut_ptr()) }
}

/// libmpv's software render API fallback (when EGL/OpenGL is unavailable).
fn render_loop_sw(
    mpv: &Arc<Mpv>,
    surface: &NativeSurface,
    wake: &Arc<Wake>,
    stop: &Arc<AtomicBool>,
    pool: &Arc<PlanePool>,
    budget: &Arc<AtomicU8>,
    targets: &Arc<RenderTargets>,
    ready: &RenderReady,
    render_mode: &Arc<AtomicU8>,
) -> Result<(), String> {
    use libmpv2_sys as sys;

    // A dedicated client handle for the render context. It shares the player core with the
    // handle the UI uses for commands and property reads.
    let client = mpv
        .create_client(Some("rune-mpv-render"))
        .map_err(|e| format!("mpv render client: {e}"))?;

    let mut api = *b"sw\0";
    let mut params = [
        render_param(
            sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
            api.as_mut_ptr() as *mut c_void,
        ),
        render_param(0, ptr::null_mut()),
    ];

    let mut rc: *mut sys::mpv_render_context = ptr::null_mut();
    let create_err = unsafe {
        sys::mpv_render_context_create(&mut rc, client.ctx.as_ptr(), params.as_mut_ptr())
    };
    if create_err < 0 || rc.is_null() {
        return Err(format!("mpv software render context: error {create_err}"));
    }

    // The callback only flips an atomic and notifies the condvar — no mpv calls allowed here.
    unsafe {
        sys::mpv_render_context_set_update_callback(
            rc,
            Some(on_mpv_update),
            Arc::as_ptr(wake) as *mut c_void,
        );
    }

    // The player must not open a file before the render context exists: with `vo=libmpv`
    // mpv decides at load time whether a video output is available, and without the context
    // already in place it silently falls back to audio-only playback.
    render_mode.store(MODE_SOFTWARE, Ordering::Release);
    signal_ready(ready, Ok(()));
    if std::env::var_os("RSMPV_RENDER_DEBUG").is_some() {
        let reason = if std::env::var_os("RSMPV_SOFTWARE_RENDER").is_some() {
            "requested"
        } else {
            "EGL/OpenGL unavailable"
        };
        eprintln!("rsmpv: software renderer active ({reason})");
    }

    let mut scratch: Option<AlignedBuf> = None;
    let mut scratch_size = (0u32, 0u32);
    let mut frame_id: u64 = 0;

    while !stop.load(Ordering::Acquire) {
        // Wait for mpv's update callback, but never longer than one frame interval: a missed or
        // coalesced callback must not stall the render loop, so update is polled every tick.
        let _ = wake.wait(stop, Duration::from_millis(100));
        if stop.load(Ordering::Acquire) {
            break;
        }

        let flags = unsafe { sys::mpv_render_context_update(rc) };
        if flags & (sys::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME as u64) == 0 {
            continue;
        }

        let (dw, dh) = source_dims(&client, targets);
        if dw == 0 || dh == 0 {
            continue;
        }
        let (win_w, win_h, fit) = targets.display();
        // Before the first UI layout has published the window size, use a modest default rather
        // than allocating a source-resolution (e.g. 4K) target for a single startup frame.
        let (win_w, win_h) = if win_w == 0 || win_h == 0 {
            (1280, 720)
        } else {
            (win_w, win_h)
        };
        let (w, h) = render_size(dw, dh, budget.load(Ordering::Relaxed), win_w, win_h, fit);

        let stride = row_stride(w);
        let row_bytes = w as usize * 4;
        let total = row_bytes * h as usize;
        let padded = stride * h as usize;
        if scratch_size != (w, h) {
            scratch = None;
            scratch_size = (w, h);
        }

        // mpv wants 64-byte aligned stride and pointer for its fast paths. Stride is always a
        // multiple of 64; pooled large buffers are usually page-aligned too, so in the common
        // case mpv renders straight into the pooled Vec with no copy and no zero-fill.
        let mut out = pool.take(padded);
        let aligned = (out.as_ptr() as usize) & 63 == 0;
        let mut pushed = false;

        if aligned {
            let render_err =
                unsafe { render_sw_into(rc, w, h, stride, out.as_mut_ptr() as *mut c_void) };
            if render_err >= 0 {
                // SAFETY: mpv overwrote the full `stride * h` region before returning success.
                unsafe { out.set_len(padded) };
                if stride != row_bytes {
                    for y in 1..h as usize {
                        out.copy_within(y * stride..y * stride + row_bytes, y * row_bytes);
                    }
                    // SAFETY: rows now occupy the exact tightly packed prefix.
                    unsafe { out.set_len(total) };
                }
                pushed = true;
            }
        } else {
            if scratch.is_none() {
                scratch = Some(AlignedBuf::new(padded));
            }
            let scratch_ref = scratch.as_ref().expect("scratch allocated above");
            let render_err =
                unsafe { render_sw_into(rc, w, h, stride, scratch_ref.ptr as *mut c_void) };
            if render_err >= 0 {
                // SAFETY: the copy below initializes every byte of the tightly packed buffer.
                unsafe { out.set_len(total) };
                for y in 0..h as usize {
                    unsafe {
                        ptr::copy_nonoverlapping(
                            scratch_ref.ptr.add(y * stride),
                            out.as_mut_ptr().add(y * row_bytes),
                            row_bytes,
                        );
                    }
                }
                pushed = true;
            }
        }

        if !pushed {
            pool.put(out);
            continue;
        }

        // mpv writes "bgr0" = [B, G, R, 0] bytes; Rune's Bgrx treats the 4th byte as opaque X.
        frame_id = frame_id.wrapping_add(1);
        let frame = ByteFrame {
            width: w,
            height: h,
            format: Format::Bgrx,
            color: ColorInfo::default(),
            planes: [out, Vec::new()],
        };
        // If the surface is gone or rejects the frame, the recycler returns the buffer to the pool.
        let recycler: Arc<dyn PlaneRecycler> = pool.clone();
        if surface
            .push_bytes_with_recycler(frame, frame_id, recycler)
            .is_ok()
        {
            targets.note_frame();
        }
        unsafe { sys::mpv_render_context_report_swap(rc) };
    }

    unsafe {
        sys::mpv_render_context_set_update_callback(rc, None, ptr::null_mut());
        sys::mpv_render_context_free(rc);
    }
    drop(client);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// GPU (OpenGL render API + dmabuf) path
// ---------------------------------------------------------------------------------------------

#[cfg(target_os = "linux")]
mod gpu {
    use super::*;
    use libc::{c_char, c_int, c_void};
    use rune::native_surface::linux::{self, Dmabuf, DmabufBuffer, DmabufPlane};
    use rune::native_surface::{GpuFrame, Orient, ProducerFence};
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    const EGL_PLATFORM_SURFACELESS_MESA: u32 = 0x31DD;
    const EGL_OPENGL_API: u32 = 0x30A2;
    const EGL_SURFACE_TYPE: i32 = 0x3033;
    const EGL_PBUFFER_BIT: i32 = 0x0001;
    const EGL_RENDERABLE_TYPE: i32 = 0x3040;
    const EGL_OPENGL_BIT: i32 = 0x0008;
    const EGL_NONE: i32 = 0x3038;
    const EGL_CONTEXT_MAJOR_VERSION: i32 = 0x3098;
    const EGL_CONTEXT_MINOR_VERSION: i32 = 0x30FB;
    const EGL_CONTEXT_OPENGL_PROFILE_MASK: i32 = 0x30FD;
    const EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT: i32 = 0x0001;
    const EGL_GL_TEXTURE_2D_KHR: u32 = 0x30B1;
    const EGL_SYNC_NATIVE_FENCE_ANDROID: u32 = 0x3144;
    const EGL_SUCCESS: i32 = 0x3000;

    const GL_TEXTURE_2D: u32 = 0x0DE1;
    const GL_RGBA8: i32 = 0x8058;
    const GL_RGBA: u32 = 0x1908;
    const GL_UNSIGNED_BYTE: u32 = 0x1401;
    const GL_TEXTURE_MIN_FILTER: u32 = 0x2801;
    const GL_TEXTURE_MAG_FILTER: u32 = 0x2800;
    const GL_LINEAR: i32 = 0x2601;
    const GL_TEXTURE_WRAP_S: u32 = 0x2802;
    const GL_TEXTURE_WRAP_T: u32 = 0x2803;
    const GL_CLAMP_TO_EDGE: i32 = 0x812F;
    const GL_FRAMEBUFFER: u32 = 0x8D40;
    const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
    const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
    const GL_PACK_ALIGNMENT: u32 = 0x0D05;

    /// Number of dmabuf-backed textures cycled through. Rune keeps the displayed direct-imported
    /// frame alive until it is replaced, so a few buffers in rotation avoid overwriting one that
    /// is still being sampled.
    const DMABUF_SLOTS: usize = 3;

    type EglGetProcAddress = unsafe extern "system" fn(*const c_char) -> *const c_void;
    type EglGetPlatformDisplay =
        unsafe extern "system" fn(u32, *mut c_void, *const i32) -> *mut c_void;
    type EglGetDisplay = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
    type EglInitialize = unsafe extern "system" fn(*mut c_void, *mut i32, *mut i32) -> u32;
    type EglBindApi = unsafe extern "system" fn(u32) -> u32;
    type EglChooseConfig =
        unsafe extern "system" fn(*mut c_void, *const i32, *mut *mut c_void, i32, *mut i32) -> u32;
    type EglCreateContext =
        unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *const i32) -> *mut c_void;
    type EglMakeCurrent =
        unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void) -> u32;
    type EglDestroyContext = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
    type EglTerminate = unsafe extern "system" fn(*mut c_void) -> u32;
    type EglCreateImage = unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        u32,
        *mut c_void,
        *const i32,
    ) -> *mut c_void;
    type EglDestroyImage = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
    type EglExportQuery =
        unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i32, *mut i32, *mut u64) -> u32;
    type EglExportImage =
        unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i32, *mut i32, *mut i32) -> u32;
    type EglCreateSyncKhr = unsafe extern "system" fn(*mut c_void, u32, *const i32) -> *mut c_void;
    type EglDestroySyncKhr = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
    type EglDupNativeFenceFdAndroid = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
    type EglGetError = unsafe extern "system" fn() -> i32;

    type GlGen = unsafe extern "system" fn(i32, *mut u32);
    type GlBindTexture = unsafe extern "system" fn(u32, u32);
    type GlTexImage2D =
        unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void);
    type GlTexParameteri = unsafe extern "system" fn(u32, u32, i32);
    type GlDeleteTextures = unsafe extern "system" fn(i32, *const u32);
    type GlBindFramebuffer = unsafe extern "system" fn(u32, u32);
    type GlFramebufferTexture2D = unsafe extern "system" fn(u32, u32, u32, u32, i32);
    type GlDeleteFramebuffers = unsafe extern "system" fn(i32, *const u32);
    type GlCheckFramebufferStatus = unsafe extern "system" fn(u32) -> u32;
    type GlFinish = unsafe extern "system" fn();
    type GlFlush = unsafe extern "system" fn();
    type GlReadPixels = unsafe extern "system" fn(i32, i32, i32, i32, u32, u32, *mut c_void);
    type GlPixelStorei = unsafe extern "system" fn(u32, i32);

    struct GlFns {
        gen_textures: GlGen,
        bind_texture: GlBindTexture,
        tex_image2d: GlTexImage2D,
        tex_parameteri: GlTexParameteri,
        delete_textures: GlDeleteTextures,
        gen_framebuffers: GlGen,
        bind_framebuffer: GlBindFramebuffer,
        framebuffer_texture2d: GlFramebufferTexture2D,
        delete_framebuffers: GlDeleteFramebuffers,
        check_framebuffer_status: GlCheckFramebufferStatus,
        finish: GlFinish,
        flush: GlFlush,
        read_pixels: GlReadPixels,
        pixel_storei: GlPixelStorei,
    }

    struct ExportFns {
        create_image: EglCreateImage,
        destroy_image: EglDestroyImage,
        export_query: EglExportQuery,
        export_image: EglExportImage,
    }

    /// `EGL_ANDROID_native_fence_sync` entry points used to export a sync_file fence after each
    /// GL render instead of blocking the render thread on `glFinish`.
    struct FenceFns {
        create_sync: EglCreateSyncKhr,
        destroy_sync: EglDestroySyncKhr,
        dup_fd: EglDupNativeFenceFdAndroid,
        get_error: EglGetError,
    }

    struct ProcAddr {
        get_proc_address: EglGetProcAddress,
    }

    struct GlEnv {
        dpy: *mut c_void,
        ctx: *mut c_void,
        get_proc_address: EglGetProcAddress,
        make_current: EglMakeCurrent,
        destroy_context: EglDestroyContext,
        terminate: EglTerminate,
        gl: GlFns,
        export: Option<ExportFns>,
        fence: Option<FenceFns>,
    }

    impl Drop for GlEnv {
        fn drop(&mut self) {
            unsafe {
                (self.make_current)(self.dpy, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
                if !self.ctx.is_null() {
                    (self.destroy_context)(self.dpy, self.ctx);
                }
                if !self.dpy.is_null() {
                    (self.terminate)(self.dpy);
                }
            }
        }
    }

    struct GlTarget {
        texture: u32,
        fbo: u32,
    }

    struct Exported {
        fourcc: u32,
        modifier: u64,
        fd: OwnedFd,
        stride: u32,
        offset: u32,
    }

    struct DmabufSlot {
        target: GlTarget,
        buffer: Arc<DmabufBuffer>,
        /// Set while a pushed frame may still be sampled by Rune; cleared by `on_release`.
        busy: Arc<AtomicBool>,
    }

    /// Wakes the render thread when Rune releases a dmabuf slot, instead of polling `busy`.
    struct SlotReleases {
        generation: Mutex<u64>,
        cv: Condvar,
    }

    impl SlotReleases {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                generation: Mutex::new(0),
                cv: Condvar::new(),
            })
        }

        fn generation(&self) -> u64 {
            *self.generation.lock().unwrap_or_else(|e| e.into_inner())
        }

        fn notify(&self) {
            let mut gen = self.generation.lock().unwrap_or_else(|e| e.into_inner());
            *gen = gen.wrapping_add(1);
            self.cv.notify_all();
        }

        fn wait_until_changed(&self, seen: u64, stop: &AtomicBool) {
            let mut gen = self.generation.lock().unwrap_or_else(|e| e.into_inner());
            while *gen == seen && !stop.load(Ordering::Acquire) {
                let (guard, _) = self
                    .cv
                    .wait_timeout(gen, Duration::from_millis(50))
                    .unwrap_or_else(|e| e.into_inner());
                gen = guard;
            }
        }
    }

    unsafe fn load_sym<T: Copy>(lib: *mut c_void, name: &[u8]) -> Option<T> {
        let p = unsafe { libc::dlsym(lib, name.as_ptr() as *const c_char) };
        if p.is_null() {
            return None;
        }
        Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
    }

    unsafe fn gpa_fn<T: Copy>(gpa: EglGetProcAddress, name: &str) -> Option<T> {
        let c = CString::new(name).ok()?;
        let p = unsafe { gpa(c.as_ptr()) };
        if p.is_null() {
            return None;
        }
        Some(unsafe { std::mem::transmute_copy::<*const c_void, T>(&p) })
    }

    fn load_gl(gpa: EglGetProcAddress) -> Result<GlFns, String> {
        macro_rules! req {
            ($name:literal) => {
                unsafe { gpa_fn(gpa, $name) }
                    .ok_or_else(|| format!("missing GL function {}", $name))?
            };
        }
        Ok(GlFns {
            gen_textures: req!("glGenTextures"),
            bind_texture: req!("glBindTexture"),
            tex_image2d: req!("glTexImage2D"),
            tex_parameteri: req!("glTexParameteri"),
            delete_textures: req!("glDeleteTextures"),
            gen_framebuffers: req!("glGenFramebuffers"),
            bind_framebuffer: req!("glBindFramebuffer"),
            framebuffer_texture2d: req!("glFramebufferTexture2D"),
            delete_framebuffers: req!("glDeleteFramebuffers"),
            check_framebuffer_status: req!("glCheckFramebufferStatus"),
            finish: req!("glFinish"),
            flush: req!("glFlush"),
            read_pixels: req!("glReadPixels"),
            pixel_storei: req!("glPixelStorei"),
        })
    }

    fn load_export(gpa: EglGetProcAddress) -> Option<ExportFns> {
        unsafe {
            Some(ExportFns {
                create_image: gpa_fn(gpa, "eglCreateImageKHR")?,
                destroy_image: gpa_fn(gpa, "eglDestroyImageKHR")?,
                export_query: gpa_fn(gpa, "eglExportDMABUFImageQueryMESA")?,
                export_image: gpa_fn(gpa, "eglExportDMABUFImageMESA")?,
            })
        }
    }

    fn load_fence(gpa: EglGetProcAddress, get_error: Option<EglGetError>) -> Option<FenceFns> {
        unsafe {
            Some(FenceFns {
                create_sync: gpa_fn(gpa, "eglCreateSyncKHR")?,
                destroy_sync: gpa_fn(gpa, "eglDestroySyncKHR")?,
                dup_fd: gpa_fn(gpa, "eglDupNativeFenceFDANDROID")?,
                get_error: get_error.or_else(|| gpa_fn(gpa, "eglGetError"))?,
            })
        }
    }

    impl GlEnv {
        fn new() -> Result<Self, String> {
            unsafe {
                let lib = libc::dlopen(
                    b"libEGL.so.1\0".as_ptr() as *const c_char,
                    libc::RTLD_NOW | libc::RTLD_GLOBAL,
                );
                if lib.is_null() {
                    return Err("libEGL.so.1 is not available".into());
                }
                let get_proc_address: EglGetProcAddress =
                    load_sym(lib, b"eglGetProcAddress\0").ok_or("missing eglGetProcAddress")?;
                let initialize: EglInitialize =
                    load_sym(lib, b"eglInitialize\0").ok_or("missing eglInitialize")?;
                let bind_api: EglBindApi =
                    load_sym(lib, b"eglBindAPI\0").ok_or("missing eglBindAPI")?;
                let choose_config: EglChooseConfig =
                    load_sym(lib, b"eglChooseConfig\0").ok_or("missing eglChooseConfig")?;
                let create_context: EglCreateContext =
                    load_sym(lib, b"eglCreateContext\0").ok_or("missing eglCreateContext")?;
                let make_current: EglMakeCurrent =
                    load_sym(lib, b"eglMakeCurrent\0").ok_or("missing eglMakeCurrent")?;
                let destroy_context: EglDestroyContext =
                    load_sym(lib, b"eglDestroyContext\0").ok_or("missing eglDestroyContext")?;
                let terminate: EglTerminate =
                    load_sym(lib, b"eglTerminate\0").ok_or("missing eglTerminate")?;
                let get_display: Option<EglGetDisplay> = load_sym(lib, b"eglGetDisplay\0");
                let get_error: Option<EglGetError> = load_sym(lib, b"eglGetError\0");

                let gpd: Option<EglGetPlatformDisplay> = {
                    let c = CString::new("eglGetPlatformDisplayEXT").unwrap();
                    let p = get_proc_address(c.as_ptr());
                    if p.is_null() {
                        load_sym(lib, b"eglGetPlatformDisplay\0")
                    } else {
                        Some(std::mem::transmute_copy::<
                            *const c_void,
                            EglGetPlatformDisplay,
                        >(&p))
                    }
                };

                let mut dpy = match gpd {
                    Some(f) => f(EGL_PLATFORM_SURFACELESS_MESA, ptr::null_mut(), ptr::null()),
                    None => ptr::null_mut(),
                };
                let (mut maj, mut min) = (0i32, 0i32);
                let mut ok = !dpy.is_null() && initialize(dpy, &mut maj, &mut min) != 0;
                if !ok {
                    if let Some(gd) = get_display {
                        let d = gd(ptr::null_mut());
                        if !d.is_null() && initialize(d, &mut maj, &mut min) != 0 {
                            dpy = d;
                            ok = true;
                        }
                    }
                }
                if !ok {
                    return Err("could not initialize an EGL display".into());
                }
                if bind_api(EGL_OPENGL_API) == 0 {
                    terminate(dpy);
                    return Err("EGL OpenGL API is unavailable".into());
                }

                let cfg_attribs = [
                    EGL_SURFACE_TYPE,
                    EGL_PBUFFER_BIT,
                    EGL_RENDERABLE_TYPE,
                    EGL_OPENGL_BIT,
                    EGL_NONE,
                ];
                let mut cfg: *mut c_void = ptr::null_mut();
                let mut n = 0i32;
                let have_cfg = choose_config(dpy, cfg_attribs.as_ptr(), &mut cfg, 1, &mut n) != 0
                    && n > 0
                    && !cfg.is_null();
                if !have_cfg {
                    cfg = ptr::null_mut();
                }

                let attempts: [&[i32]; 3] = [
                    &[
                        EGL_CONTEXT_MAJOR_VERSION,
                        3,
                        EGL_CONTEXT_MINOR_VERSION,
                        3,
                        EGL_CONTEXT_OPENGL_PROFILE_MASK,
                        EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT,
                        EGL_NONE,
                    ],
                    &[
                        EGL_CONTEXT_MAJOR_VERSION,
                        3,
                        EGL_CONTEXT_MINOR_VERSION,
                        0,
                        EGL_NONE,
                    ],
                    &[EGL_NONE],
                ];
                let mut ctx = ptr::null_mut();
                for attribs in attempts {
                    ctx = create_context(dpy, cfg, ptr::null_mut(), attribs.as_ptr());
                    if !ctx.is_null() {
                        break;
                    }
                    if !cfg.is_null() {
                        // Mesa's EGL_KHR_no_config_context / EGL_MESA_configless_context.
                        ctx =
                            create_context(dpy, ptr::null_mut(), ptr::null_mut(), attribs.as_ptr());
                        if !ctx.is_null() {
                            break;
                        }
                    }
                }
                if ctx.is_null() {
                    terminate(dpy);
                    return Err("could not create an OpenGL context".into());
                }
                if make_current(dpy, ptr::null_mut(), ptr::null_mut(), ctx) == 0 {
                    destroy_context(dpy, ctx);
                    terminate(dpy);
                    return Err("eglMakeCurrent failed".into());
                }

                let gl = match load_gl(get_proc_address) {
                    Ok(gl) => gl,
                    Err(e) => {
                        make_current(dpy, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
                        destroy_context(dpy, ctx);
                        terminate(dpy);
                        return Err(e);
                    }
                };
                let export = load_export(get_proc_address);
                let fence = load_fence(get_proc_address, get_error);
                Ok(Self {
                    dpy,
                    ctx,
                    get_proc_address,
                    make_current,
                    destroy_context,
                    terminate,
                    gl,
                    export,
                    fence,
                })
            }
        }

        fn create_target(&self, w: u32, h: u32) -> Result<GlTarget, String> {
            unsafe {
                let mut tex = 0u32;
                (self.gl.gen_textures)(1, &mut tex);
                if tex == 0 {
                    return Err("glGenTextures failed".into());
                }
                (self.gl.bind_texture)(GL_TEXTURE_2D, tex);
                (self.gl.tex_image2d)(
                    GL_TEXTURE_2D,
                    0,
                    GL_RGBA8,
                    w as i32,
                    h as i32,
                    0,
                    GL_RGBA,
                    GL_UNSIGNED_BYTE,
                    ptr::null(),
                );
                (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
                (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
                (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);

                let mut fbo = 0u32;
                (self.gl.gen_framebuffers)(1, &mut fbo);
                if fbo == 0 {
                    (self.gl.delete_textures)(1, &tex);
                    return Err("glGenFramebuffers failed".into());
                }
                (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, fbo);
                (self.gl.framebuffer_texture2d)(
                    GL_FRAMEBUFFER,
                    GL_COLOR_ATTACHMENT0,
                    GL_TEXTURE_2D,
                    tex,
                    0,
                );
                let status = (self.gl.check_framebuffer_status)(GL_FRAMEBUFFER);
                if status != GL_FRAMEBUFFER_COMPLETE {
                    (self.gl.delete_framebuffers)(1, &fbo);
                    (self.gl.delete_textures)(1, &tex);
                    return Err(format!("framebuffer incomplete: {status:#x}"));
                }
                Ok(GlTarget { texture: tex, fbo })
            }
        }

        fn delete_target(&self, target: &GlTarget) {
            unsafe {
                (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, 0);
                (self.gl.delete_framebuffers)(1, &target.fbo);
                (self.gl.delete_textures)(1, &target.texture);
            }
        }

        fn export_target(&self, texture: u32) -> Result<Exported, String> {
            let export = self.export.as_ref().ok_or("dmabuf export unavailable")?;
            unsafe {
                let image = (export.create_image)(
                    self.dpy,
                    self.ctx,
                    EGL_GL_TEXTURE_2D_KHR,
                    texture as usize as *mut c_void,
                    ptr::null(),
                );
                if image.is_null() {
                    return Err("eglCreateImageKHR failed".into());
                }
                let mut fourcc: i32 = 0;
                let mut nplanes: i32 = 0;
                let mut modifiers = [0u64; 4];
                let query_ok = (export.export_query)(
                    self.dpy,
                    image,
                    &mut fourcc,
                    &mut nplanes,
                    modifiers.as_mut_ptr(),
                ) != 0;
                let mut fds = [-1i32; 4];
                let mut strides = [0i32; 4];
                let mut offsets = [0i32; 4];
                let mut exported = false;
                if query_ok && nplanes == 1 {
                    exported = (export.export_image)(
                        self.dpy,
                        image,
                        fds.as_mut_ptr(),
                        strides.as_mut_ptr(),
                        offsets.as_mut_ptr(),
                    ) != 0
                        && fds[0] >= 0;
                }
                (export.destroy_image)(self.dpy, image);
                for fd in &fds[1..] {
                    if *fd >= 0 {
                        libc::close(*fd);
                    }
                }
                if !exported || strides[0] <= 0 || offsets[0] < 0 {
                    if fds[0] >= 0 {
                        libc::close(fds[0]);
                    }
                    return Err("dmabuf export failed".into());
                }
                Ok(Exported {
                    fourcc: fourcc as u32,
                    modifier: modifiers[0],
                    fd: OwnedFd::from_raw_fd(fds[0]),
                    stride: strides[0] as u32,
                    offset: offsets[0] as u32,
                })
            }
        }

        /// Flush the GL command stream and export a Linux `sync_file` fence that signals when
        /// this frame's rendering finishes. Returns `Ok(None)` when the fence is already
        /// signaled, so Rune can sample immediately without blocking. On failure the caller
        /// falls back to `glFinish`.
        fn export_render_fence(&self) -> Result<Option<OwnedFd>, String> {
            let Some(fence) = self.fence.as_ref() else {
                return Err("EGL_ANDROID_native_fence_sync unavailable".into());
            };
            unsafe {
                // Submit queued draw commands without blocking; the exported fence tracks their
                // completion.
                (self.gl.flush)();
                // Clear any stale thread-local EGL error before creating the sync object.
                let _ = (fence.get_error)();
                let sync =
                    (fence.create_sync)(self.dpy, EGL_SYNC_NATIVE_FENCE_ANDROID, ptr::null());
                if sync.is_null() {
                    let err = (fence.get_error)();
                    return Err(format!(
                        "eglCreateSyncKHR(EGL_SYNC_NATIVE_FENCE_ANDROID) failed ({err:#x})"
                    ));
                }
                let _ = (fence.get_error)();
                let fd = (fence.dup_fd)(self.dpy, sync);
                let err = if fd >= 0 {
                    EGL_SUCCESS
                } else {
                    (fence.get_error)()
                };
                (fence.destroy_sync)(self.dpy, sync);
                if fd >= 0 {
                    Ok(Some(OwnedFd::from_raw_fd(fd)))
                } else if err == EGL_SUCCESS {
                    // EGL_NO_NATIVE_FENCE_FD_ANDROID with no error means the fence already
                    // signaled: the GPU has finished writing this frame.
                    Ok(None)
                } else {
                    Err(format!("eglDupNativeFenceFDANDROID failed ({err:#x})"))
                }
            }
        }
    }

    unsafe extern "C" fn mpv_get_proc(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
        if ctx.is_null() || name.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: `ctx` is the live `ProcAddr` owned by the render thread for the lifetime of
        // the mpv render context.
        let pa = unsafe { &*(ctx as *const ProcAddr) };
        unsafe { (pa.get_proc_address)(name) as *mut c_void }
    }

    fn wait_fence_ready(fd: &OwnedFd, timeout_ms: i32) -> Result<(), String> {
        let mut pfd = libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if rc > 0 {
                if pfd.revents & libc::POLLNVAL != 0 {
                    return Err("invalid fence descriptor".into());
                }
                if pfd.revents & libc::POLLERR != 0 {
                    return Err("render fence signaled with error".into());
                }
                return Ok(());
            }
            if rc == 0 {
                return Err("timed out waiting for render fence".into());
            }
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(format!("poll render fence: {err}"));
        }
    }

    fn build_dmabuf_slots(
        gl: &GlEnv,
        formats: &[(u32, u64)],
        w: u32,
        h: u32,
    ) -> Result<Vec<DmabufSlot>, String> {
        if gl.export.is_none() {
            return Err("dmabuf export extension unavailable".into());
        }
        let mut slots: Vec<DmabufSlot> = Vec::with_capacity(DMABUF_SLOTS);
        for _ in 0..DMABUF_SLOTS {
            let target = match gl.create_target(w, h) {
                Ok(t) => t,
                Err(e) => {
                    for s in slots.drain(..) {
                        gl.delete_target(&s.target);
                    }
                    return Err(e);
                }
            };
            let exported = match gl.export_target(target.texture) {
                Ok(e) => e,
                Err(e) => {
                    gl.delete_target(&target);
                    for s in slots.drain(..) {
                        gl.delete_target(&s.target);
                    }
                    return Err(e);
                }
            };
            if !formats
                .iter()
                .any(|&(fc, m)| fc == exported.fourcc && m == exported.modifier)
            {
                drop(exported.fd);
                gl.delete_target(&target);
                for s in slots.drain(..) {
                    gl.delete_target(&s.target);
                }
                return Err("dmabuf format is not importable by the window GPU".into());
            }
            let plane = DmabufPlane {
                fd: exported.fd,
                offset: exported.offset,
                stride: exported.stride,
                modifier: exported.modifier,
            };
            let buffer = match DmabufBuffer::new(plane, [w, h], exported.fourcc) {
                Ok(b) => Arc::new(b),
                Err(e) => {
                    gl.delete_target(&target);
                    for s in slots.drain(..) {
                        gl.delete_target(&s.target);
                    }
                    return Err(e);
                }
            };
            slots.push(DmabufSlot {
                target,
                buffer,
                busy: Arc::new(AtomicBool::new(false)),
            });
        }
        Ok(slots)
    }

    /// Open a DRM render node for mpv's VAAPI/DRM interop. Without this mpv's direct VAAPI
    /// hwdec cannot open a VA display under a surfaceless EGL context and falls back to a copy.
    fn open_render_node() -> i32 {
        if let Some(target) = linux::import_target() {
            if let Some(path) = target.render_node {
                if let Ok(c) = CString::new(path) {
                    let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
                    if fd >= 0 {
                        return fd;
                    }
                }
            }
        }
        for i in 128..136 {
            let path = format!("/dev/dri/renderD{i}\0");
            let fd = unsafe {
                libc::open(
                    path.as_ptr() as *const c_char,
                    libc::O_RDWR | libc::O_CLOEXEC,
                )
            };
            if fd >= 0 {
                return fd;
            }
        }
        -1
    }

    fn render_to_target(
        rc: *mut libmpv2_sys::mpv_render_context,
        target: &GlTarget,
        w: u32,
        h: u32,
    ) -> i32 {
        use libmpv2_sys as sys;
        unsafe {
            let mut fbo = sys::mpv_opengl_fbo {
                fbo: target.fbo as i32,
                w: w as i32,
                h: h as i32,
                internal_format: GL_RGBA8,
            };
            // Flip while rendering into the FBO so memory row 0 is the top video row: that is
            // what both glReadPixels (for ByteFrame) and Vulkan sampling of the dmabuf expect.
            let mut flip: c_int = 1;
            let mut params = [
                render_param(
                    sys::mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_FBO,
                    &mut fbo as *mut _ as *mut c_void,
                ),
                render_param(
                    sys::mpv_render_param_type_MPV_RENDER_PARAM_FLIP_Y,
                    &mut flip as *mut _ as *mut c_void,
                ),
                render_param(0, ptr::null_mut()),
            ];
            sys::mpv_render_context_render(rc, params.as_mut_ptr())
        }
    }

    fn readback_to_pool(
        gl: &GlEnv,
        target: &GlTarget,
        w: u32,
        h: u32,
        pool: &PlanePool,
    ) -> Vec<u8> {
        let len = w as usize * h as usize * 4;
        let mut buf = pool.take(len);
        unsafe {
            (gl.gl.bind_framebuffer)(GL_FRAMEBUFFER, target.fbo);
            (gl.gl.pixel_storei)(GL_PACK_ALIGNMENT, 1);
            (gl.gl.read_pixels)(
                0,
                0,
                w as i32,
                h as i32,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                buf.as_mut_ptr() as *mut c_void,
            );
            // SAFETY: glReadPixels just wrote all `w * h * 4` bytes.
            buf.set_len(len);
        }
        // glReadPixels returns rows bottom-up (GL origin), while Rune's ByteFrame expects rows
        // top-down. Flip row order in place by swapping the row pairs from the outside in.
        let row = w as usize * 4;
        let rows = h as usize;
        let base = buf.as_mut_ptr();
        for y in 0..rows / 2 {
            unsafe {
                let top = base.add(y * row);
                let bottom = base.add((rows - 1 - y) * row);
                ptr::swap_nonoverlapping(top, bottom, row);
            }
        }
        buf
    }

    pub(super) fn render_loop_gpu(
        mpv: &Arc<Mpv>,
        surface: &NativeSurface,
        wake: &Arc<Wake>,
        stop: &Arc<AtomicBool>,
        pool: &Arc<PlanePool>,
        budget: &Arc<AtomicU8>,
        targets: &Arc<RenderTargets>,
        ready: &RenderReady,
        render_mode: &Arc<AtomicU8>,
    ) -> Result<(), String> {
        use libmpv2_sys as sys;

        let client = mpv
            .create_client(Some("rune-mpv-render"))
            .map_err(|e| format!("mpv render client: {e}"))?;

        let gl = GlEnv::new()?;

        let render_fd = open_render_node();
        let proc_addr = Box::new(ProcAddr {
            get_proc_address: gl.get_proc_address,
        });

        let mut api = *b"opengl\0";
        let init_params = sys::mpv_opengl_init_params {
            get_proc_address: Some(mpv_get_proc),
            get_proc_address_ctx: &*proc_addr as *const ProcAddr as *mut c_void,
        };
        let mut drm_params = sys::mpv_opengl_drm_params_v2 {
            fd: -1,
            crtc_id: -1,
            connector_id: -1,
            atomic_request_ptr: ptr::null_mut(),
            render_fd,
        };
        let mut params_vec = vec![
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                api.as_mut_ptr() as *mut c_void,
            ),
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                &init_params as *const _ as *mut c_void,
            ),
        ];
        if render_fd >= 0 {
            params_vec.push(render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_DRM_DISPLAY_V2,
                &mut drm_params as *mut _ as *mut c_void,
            ));
        }
        params_vec.push(render_param(0, ptr::null_mut()));

        let mut rc: *mut sys::mpv_render_context = ptr::null_mut();
        let create_err = unsafe {
            sys::mpv_render_context_create(&mut rc, client.ctx.as_ptr(), params_vec.as_mut_ptr())
        };
        if create_err < 0 || rc.is_null() {
            if render_fd >= 0 {
                unsafe { libc::close(render_fd) };
            }
            return Err(format!("mpv OpenGL render context: error {create_err}"));
        }

        unsafe {
            sys::mpv_render_context_set_update_callback(
                rc,
                Some(on_mpv_update),
                Arc::as_ptr(wake) as *mut c_void,
            );
        }

        // The render context must exist before any file is opened (see render_loop_sw).
        render_mode.store(MODE_GPU_READBACK, Ordering::Release);
        signal_ready(ready, Ok(()));

        let mut formats: Option<Vec<(u32, u64)>> = None;
        let debug = std::env::var_os("RSMPV_RENDER_DEBUG").is_some();
        let mut dmabuf_disabled = std::env::var_os("RSMPV_NO_DMABUF").is_some();
        let mut dmabuf_active = false;
        let mut slots: Vec<DmabufSlot> = Vec::new();
        let mut readback_target: Option<GlTarget> = None;
        let mut size = (0u32, 0u32);
        let mut frame_id: u64 = 0;
        let mut push_seq: u64 = 0;
        let mut format_retry: u32 = 0;
        let mut fence_available =
            gl.fence.is_some() && std::env::var_os("RSMPV_NO_FENCE").is_none();
        let mut fence_warned = false;
        let mut fence_in_flight: Option<OwnedFd> = None;
        let mut readback_logged = false;
        let slot_releases = SlotReleases::new();
        let stats = std::env::var_os("RSMPV_RENDER_STATS").is_some();
        let mut stat_t = Instant::now();
        let mut stat_pushes: u64 = 0;
        let mut stat_wait = Duration::ZERO;
        let mut stat_fence_ok: u64 = 0;
        let mut stat_finish: u64 = 0;
        let mut stat_draws = surface.counts().0;
        if debug && !fence_available {
            eprintln!("rsmpv: EGL native fence export unavailable; using glFinish");
        }

        while !stop.load(Ordering::Acquire) {
            let _ = wake.wait(stop, Duration::from_millis(100));
            if stop.load(Ordering::Acquire) {
                break;
            }
            // Bound GL command submission to one frame in flight. Without this, the render
            // thread can queue frames faster than the GPU drains them, making producer fences
            // signal hundreds of ms late and starving the compositor of fresh frames. Waiting
            // here (sleeping in poll, not spinning) keeps presentation low-latency while the
            // fence handed to Rune lets its Vulkan queue wait on the GPU rather than glFinish.
            if let Some(fd) = fence_in_flight.take() {
                if let Err(e) = wait_fence_ready(&fd, 1000) {
                    fence_available = false;
                    if debug && !fence_warned {
                        fence_warned = true;
                        eprintln!(
                            "rsmpv: render fence wait failed ({e}); falling back to glFinish"
                        );
                    }
                }
            }

            if stats && stat_t.elapsed() >= Duration::from_secs(2) {
                let dt = stat_t.elapsed().as_secs_f64();
                let draws = surface.counts().0;
                eprintln!(
                    "rsmpv: stats push={:.1}/s draw={:.1}/s wait={:.1}ms/s fence_ok={} finish={}",
                    stat_pushes as f64 / dt,
                    draws.saturating_sub(stat_draws) as f64 / dt,
                    stat_wait.as_secs_f64() * 1000.0 / dt,
                    stat_fence_ok,
                    stat_finish,
                );
                stat_t = Instant::now();
                stat_pushes = 0;
                stat_wait = Duration::ZERO;
                stat_fence_ok = 0;
                stat_finish = 0;
                stat_draws = draws;
            }

            let flags = unsafe { sys::mpv_render_context_update(rc) };
            if flags & (sys::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME as u64) == 0 {
                continue;
            }

            let (dw, dh) = source_dims(&client, targets);
            if dw == 0 || dh == 0 {
                continue;
            }
            let (win_w, win_h, fit) = targets.display();
            let (win_w, win_h) = if win_w == 0 || win_h == 0 {
                (1280, 720)
            } else {
                (win_w, win_h)
            };
            let (w, h) = render_size(dw, dh, budget.load(Ordering::Relaxed), win_w, win_h, fit);

            if (w, h) != size {
                for s in slots.drain(..) {
                    gl.delete_target(&s.target);
                }
                if let Some(t) = readback_target.take() {
                    gl.delete_target(&t);
                }
                dmabuf_active = false;
                size = (w, h);
            }

            // A failed dmabuf import reported by Rune switches this stream to GPU readback.
            if dmabuf_active && surface.last_error().is_some() {
                if debug {
                    eprintln!(
                        "rsmpv: dmabuf surface error {:?}; switching to GPU readback",
                        surface.last_error()
                    );
                }
                dmabuf_disabled = true;
                dmabuf_active = false;
                for s in slots.drain(..) {
                    gl.delete_target(&s.target);
                }
                render_mode.store(MODE_GPU_READBACK, Ordering::Release);
            }

            if !dmabuf_active && !dmabuf_disabled {
                if formats.is_none() {
                    if format_retry == 0 {
                        let fmts = linux::import_formats();
                        if fmts.is_empty() {
                            format_retry = 12;
                        } else {
                            formats = Some(fmts);
                        }
                    } else {
                        format_retry -= 1;
                    }
                }
                if let Some(fmts) = formats.as_ref() {
                    match build_dmabuf_slots(&gl, fmts, w, h) {
                        Ok(s) => {
                            slots = s;
                            dmabuf_active = true;
                            push_seq = 0;
                            render_mode.store(MODE_GPU_DMABUF, Ordering::Release);
                            if debug {
                                let hwdec = client
                                    .get_property::<String>("hwdec-current")
                                    .unwrap_or_else(|_| "unknown".into());
                                eprintln!("rsmpv: GPU dmabuf active ({}x{}, hwdec={hwdec})", w, h);
                            }
                        }
                        Err(e) => {
                            if debug {
                                eprintln!("rsmpv: dmabuf unavailable ({e}); using GPU readback");
                            }
                            dmabuf_disabled = true;
                            render_mode.store(MODE_GPU_READBACK, Ordering::Release);
                        }
                    }
                }
            }

            if dmabuf_active && !slots.is_empty() {
                // Pick a slot Rune has fully released, waiting on the slot-release signal when
                // all slots are in flight (for example while the window is hidden).
                let n = slots.len();
                let start = (push_seq as usize) % n;
                let mut idx = None;
                let wait_start = Instant::now();
                loop {
                    let gen = slot_releases.generation();
                    for off in 0..n {
                        let cand = (start + off) % n;
                        if !slots[cand].busy.load(Ordering::Acquire) {
                            idx = Some(cand);
                            break;
                        }
                    }
                    if idx.is_some() || stop.load(Ordering::Acquire) {
                        break;
                    }
                    slot_releases.wait_until_changed(gen, stop);
                }
                stat_wait += wait_start.elapsed();
                let Some(idx) = idx else {
                    continue;
                };
                let target = &slots[idx].target;
                let render_err = render_to_target(rc, target, w, h);
                if render_err < 0 {
                    continue;
                }

                // Export an EGL native-fence sync_file for this frame so Rune waits on the GPU
                // (via VK_KHR_external_semaphore_fd when available, otherwise off-thread poll).
                // Keep a dup'd descriptor to bound our own GL queue before the next render.
                let fence = if fence_available {
                    match gl.export_render_fence() {
                        Ok(fd) => {
                            stat_fence_ok += 1;
                            if let Some(f) = fd.as_ref() {
                                if let Ok(clone) = f.try_clone() {
                                    fence_in_flight = Some(clone);
                                }
                            }
                            fd.map(ProducerFence::from_sync_file)
                        }
                        Err(e) => {
                            fence_available = false;
                            if debug && !fence_warned {
                                fence_warned = true;
                                eprintln!(
                                    "rsmpv: native fence export failed ({e}); falling back to glFinish"
                                );
                            }
                            unsafe { (gl.gl.finish)() };
                            stat_finish += 1;
                            None
                        }
                    }
                } else {
                    unsafe { (gl.gl.finish)() };
                    stat_finish += 1;
                    None
                };
                push_seq = push_seq.wrapping_add(1);

                let busy = Arc::clone(&slots[idx].busy);
                busy.store(true, Ordering::Release);
                let buffer = Arc::clone(&slots[idx].buffer);
                let mut dmabuf = Dmabuf::new(buffer);
                if let Some(fence) = fence {
                    dmabuf = dmabuf.with_producer_fence(fence);
                }
                // `on_release` runs for retired, skipped, dropped and errored frames, so a slot
                // never stays stuck in flight. Import errors are observed via `surface.last_error`.
                let releases = Arc::clone(&slot_releases);
                let frame = GpuFrame::from_dmabuf(dmabuf).on_release(move || {
                    busy.store(false, Ordering::Release);
                    releases.notify();
                });
                // Rune samples dmabufs bottom-row-first while our flipped GL FBO has the top
                // row first, so tell Rune to flip vertically while sampling.
                match surface.push_gpu_frame_oriented(
                    frame,
                    frame_id.wrapping_add(1),
                    Orient::FLIP_V,
                ) {
                    Ok(()) => {
                        frame_id = frame_id.wrapping_add(1);
                        stat_pushes += 1;
                        targets.note_frame();
                        unsafe { sys::mpv_render_context_report_swap(rc) };
                    }
                    Err(e) => {
                        if debug {
                            eprintln!(
                                "rsmpv: push_gpu_frame failed ({e:?}); switching to GPU readback"
                            );
                        }
                        dmabuf_disabled = true;
                        dmabuf_active = false;
                        for s in slots.drain(..) {
                            gl.delete_target(&s.target);
                        }
                        render_mode.store(MODE_GPU_READBACK, Ordering::Release);
                    }
                }
            } else {
                if debug && !readback_logged {
                    readback_logged = true;
                    eprintln!("rsmpv: GPU readback active");
                }
                if readback_target.is_none() {
                    match gl.create_target(w, h) {
                        Ok(t) => readback_target = Some(t),
                        Err(e) => return Err(format!("GPU readback target: {e}")),
                    }
                }
                let target = readback_target
                    .as_ref()
                    .expect("readback target created above");
                let render_err = render_to_target(rc, target, w, h);
                if render_err < 0 {
                    continue;
                }
                let buf = readback_to_pool(&gl, target, w, h, pool);
                frame_id = frame_id.wrapping_add(1);
                // GL_RGBA bytes are [R, G, B, A]; Rune's Rgbx reads [R, G, B, X] and forces
                // opaque alpha.
                let frame = ByteFrame {
                    width: w,
                    height: h,
                    format: Format::Rgbx,
                    color: ColorInfo::default(),
                    planes: [buf, Vec::new()],
                };
                let recycler: Arc<dyn PlaneRecycler> = pool.clone();
                if surface
                    .push_bytes_with_recycler(frame, frame_id, recycler)
                    .is_ok()
                {
                    targets.note_frame();
                }
                unsafe { sys::mpv_render_context_report_swap(rc) };
            }
        }

        for s in slots.drain(..) {
            gl.delete_target(&s.target);
        }
        if let Some(t) = readback_target.take() {
            gl.delete_target(&t);
        }
        unsafe {
            sys::mpv_render_context_set_update_callback(rc, None, ptr::null_mut());
            sys::mpv_render_context_free(rc);
        }
        if render_fd >= 0 {
            unsafe { libc::close(render_fd) };
        }
        // Keep the proc-address context alive until after the render context is freed.
        drop(proc_addr);
        drop(client);
        drop(gl);
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// mpv event watcher (reports playback errors to the UI)
// ---------------------------------------------------------------------------------------------

struct EventWatcher {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Drop for EventWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn spawn_event_watcher(mpv: Arc<Mpv>, errors: Arc<Mutex<Option<String>>>) -> EventWatcher {
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let join = thread::Builder::new()
        .name("rune-mpv-events".into())
        .spawn(move || {
            let Ok(client) = mpv.create_client(Some("rune-mpv-events")) else {
                return;
            };
            let _ = client.enable_event(libmpv2::events::mpv_event_id::EndFile);
            while !thread_stop.load(Ordering::Acquire) {
                match client.wait_event(0.15) {
                    Some(Err(e)) => err_slot(&errors, format!("Playback error: {e}")),
                    Some(Ok(_)) | None => {}
                }
            }
            drop(client);
        })
        .ok();
    EventWatcher { stop, join }
}

// ---------------------------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------------------------

struct State {
    // Engine handles
    mpv: Arc<Mpv>,
    surface: NativeSurface,
    _render: Option<RenderWorker>,
    _events: Option<EventWatcher>,
    thumb_surface: NativeSurface,
    thumb_shared: Arc<ThumbShared>,
    thumb_frames: Arc<AtomicU64>,
    _thumb: Option<ThumbWorker>,
    current_target: String,
    playlist: Vec<String>,
    playlist_index: usize,
    shuffle: bool,
    repeat_all: bool,
    shuffle_played: Vec<bool>,
    rng: u64,
    recent: Vec<String>,
    resume: Vec<(String, f64)>,
    pending_resume: Option<f64>,
    resume_prompt: Option<f64>,
    last_persist: Instant,
    errors: Arc<Mutex<Option<String>>>,
    waker: Option<Waker>,
    /// Shared render resolution preset: 0 = Native (display resolution), 1 = 1080p, 2 = 720p, 3 = 480p.
    budget: Arc<AtomicU8>,
    /// Shared physical display size / fit mode / cached video dimensions.
    targets: Arc<RenderTargets>,
    /// Current render path reported by the render worker (`MODE_*`).
    render_mode: Arc<AtomicU8>,
    /// When `poll` last did a full mpv property/track refresh.
    last_full_refresh: Instant,
    /// When `poll` last refreshed fast-changing mpv properties (clock/EOF/buffering).
    last_fast_refresh: Instant,

    // Snapshot of mpv properties, refreshed in `poll`
    idle: bool,
    paused: bool,
    eof: bool,
    buffering: bool,
    time: f64,
    duration: f64,
    volume: f64,
    muted: bool,
    speed: f64,
    loop_file: bool,
    has_video: bool,
    video_w: i64,
    video_h: i64,
    title: String,
    year: String,
    video_track: bool,
    tracks_loaded: bool,
    audio_tracks: Vec<Track>,
    sub_tracks: Vec<Track>,
    chapters: Vec<Chapter>,
    auto_sync: bool,
    sub_scale: f64,

    // UI-only state
    panel: Panel,
    fit_mode: u8,
    quality: u8,
    scrub_target: Option<f64>,
    scrub_x: f32,
    scrub_y: f32,
    scrub_w: f32,
    hover_time: Option<f64>,
    hover_x: f32,
    thumb_generation: u64,
    drag_over: bool,
    pending_open: bool,
    status_msg: Option<String>,
    status_seen: Option<String>,
    status_at: Instant,
    /// Set by headless preview scenes so `poll` doesn't overwrite the staged state.
    preview: bool,
}

fn parse_cli_targets() -> Vec<String> {
    let args = rune::extra_args();
    let mut targets = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        if arg == "--" {
            continue;
        }
        if arg.starts_with('-') {
            // Skip a value for common flags when the target is not one of Rune's own.
            if matches!(
                arg.as_str(),
                "--watch-later-dir" | "--script" | "--snap" | "--tree" | "--scene"
            ) {
                i += 1;
            }
            continue;
        }
        targets.push(arg.clone());
    }
    targets
}

// ---------------------------------------------------------------------------------------------
// Persisted state: recent files and resume positions
// ---------------------------------------------------------------------------------------------

fn state_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir).join("rsmpv"));
        }
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state/rsmpv"))
}

fn escape_field(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '\t' => out.push_str("%09"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            _ => out.push(ch),
        }
    }
    out
}

fn unescape_field(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v as char);
                    i += 3;
                    continue;
                }
            }
        }
        // Re-decode the remainder as UTF-8-safe chars by stepping one char.
        let rest = &raw[i..];
        let ch = rest.chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn resume_time_in(resume: &[(String, f64)], target: &str) -> f64 {
    resume
        .iter()
        .find(|(t, _)| t == target)
        .map(|(_, secs)| *secs)
        .unwrap_or(0.0)
}

fn set_resume_in(resume: &mut Vec<(String, f64)>, target: &str, secs: f64) {
    if let Some(pos) = resume.iter().position(|(t, _)| t == target) {
        if secs <= 0.0 {
            resume.remove(pos);
        } else {
            resume[pos].1 = secs;
        }
    } else if secs > 0.0 {
        resume.push((target.to_string(), secs));
    }
    if resume.len() > 64 {
        let drop_n = resume.len() - 64;
        resume.drain(0..drop_n);
    }
}

fn parse_state_text(text: &str) -> (Vec<String>, Vec<(String, f64)>) {
    let mut recent: Vec<String> = Vec::new();
    let mut resume: Vec<(String, f64)> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("recent ") {
            let target = unescape_field(rest.trim_end());
            if !target.is_empty() && !recent.contains(&target) {
                recent.push(target);
            }
        } else if let Some(rest) = line.strip_prefix("resume ") {
            let mut parts = rest.splitn(2, ' ');
            let (Some(secs), Some(path)) = (parts.next(), parts.next()) else {
                continue;
            };
            let Ok(secs) = secs.parse::<f64>() else {
                continue;
            };
            let target = unescape_field(path.trim_end());
            if secs.is_finite() && secs > 0.0 && !target.is_empty() {
                set_resume_in(&mut resume, &target, secs);
            }
        }
    }
    recent.truncate(RECENT_MAX);
    (recent, resume)
}

fn serialize_state(recent: &[String], resume: &[(String, f64)]) -> String {
    let mut out = String::from("version 1\n");
    for target in recent.iter().take(RECENT_MAX) {
        out.push_str("recent ");
        out.push_str(&escape_field(target));
        out.push('\n');
    }
    for (target, secs) in resume {
        if *secs > 0.0 && secs.is_finite() {
            out.push_str(&format!("resume {secs:.3} {}\n", escape_field(target)));
        }
    }
    out
}

fn load_persisted_state() -> (Vec<String>, Vec<(String, f64)>) {
    let Some(dir) = state_dir() else {
        return (Vec::new(), Vec::new());
    };
    match std::fs::read_to_string(dir.join("state.tsv")) {
        Ok(text) => parse_state_text(&text),
        Err(_) => (Vec::new(), Vec::new()),
    }
}

fn state() -> State {
    let mpv = Mpv::with_initializer(|init| {
        // Each option is best-effort: a missing option must never prevent the player starting.
        let _ = init.set_option("terminal", "no");
        // Hand video output to the render API (our worker) instead of letting mpv open its own window.
        let _ = init.set_option("vo", "libmpv");
        let _ = init.set_option("input-default-bindings", "no");
        let _ = init.set_option("input-vo-keyboard", "no");
        let _ = init.set_option("osc", false);
        let _ = init.set_option("osd-level", 0i64);
        let _ = init.set_option("hwdec", "auto-safe");
        // Do not set `fbo-format`: with the render API, the target format comes from
        // `mpv_opengl_fbo.internal_format` (GL_RGBA8 here). Forcing `fbo-format=rgba8` makes
        // mpv's GPU pipeline crush dark tones and shift shadows toward green.
        let _ = init.set_option("keep-open", "yes");
        let _ = init.set_option("audio-client-name", "Rune MPV");
        let _ = init.set_option("title", "Rune MPV");
        Ok(())
    })
    .unwrap_or_else(|e| panic!("failed to initialize libmpv: {e}"));

    // A few runtime defaults after init (same best-effort rule).
    let _ = mpv.set_property("pause", false);
    let _ = mpv.set_property("volume", 100.0f64);
    let _ = mpv.set_property("mute", false);

    let mpv = Arc::new(mpv);
    let surface = NativeSurface::new();
    let thumb_surface = NativeSurface::new();
    let thumb_shared = ThumbShared::new();
    let thumb_frames = Arc::new(AtomicU64::new(0));
    let thumb = spawn_thumb_worker(
        thumb_surface.clone(),
        Arc::clone(&thumb_shared),
        Arc::clone(&thumb_frames),
    );
    let errors = Arc::new(Mutex::new(None));
    let budget = Arc::new(AtomicU8::new(0));
    let targets = RenderTargets::new();
    let render_mode = Arc::new(AtomicU8::new(MODE_STARTING));

    let render = spawn_render_worker(
        Arc::clone(&mpv),
        surface.clone(),
        Arc::clone(&errors),
        Arc::clone(&budget),
        Arc::clone(&targets),
        Arc::clone(&render_mode),
    );
    let events = spawn_event_watcher(Arc::clone(&mpv), Arc::clone(&errors));

    let cli_targets = parse_cli_targets();
    let (recent, resume) = load_persisted_state();

    let mut state = State {
        mpv,
        surface,
        _render: Some(render),
        _events: Some(events),
        thumb_surface,
        thumb_shared,
        thumb_frames,
        _thumb: Some(thumb),
        current_target: String::new(),
        playlist: Vec::new(),
        playlist_index: 0,
        shuffle: false,
        repeat_all: false,
        shuffle_played: Vec::new(),
        rng: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x1234_5678)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            | 1,
        recent,
        resume,
        pending_resume: None,
        resume_prompt: None,
        last_persist: Instant::now(),
        errors,
        waker: None,
        budget,
        targets,
        render_mode,
        last_full_refresh: Instant::now(),
        last_fast_refresh: Instant::now(),
        idle: true,
        paused: false,
        eof: false,
        buffering: false,
        time: 0.0,
        duration: 0.0,
        volume: 100.0,
        muted: false,
        speed: 1.0,
        loop_file: false,
        has_video: false,
        video_w: 0,
        video_h: 0,
        title: "Nothing playing".into(),
        year: String::new(),
        video_track: false,
        tracks_loaded: false,
        audio_tracks: Vec::new(),
        sub_tracks: Vec::new(),
        chapters: Vec::new(),
        auto_sync: true,
        sub_scale: 1.0,
        panel: Panel::None,
        fit_mode: 0,
        quality: 0,
        scrub_target: None,
        scrub_x: 0.0,
        scrub_y: 0.0,
        scrub_w: 720.0,
        hover_time: None,
        hover_x: 0.0,
        thumb_generation: 0,
        drag_over: false,
        pending_open: false,
        status_msg: None,
        status_seen: None,
        status_at: Instant::now(),
        preview: false,
    };

    // Make sure the software render context is live *before* the first file is opened.
    if let Some(render) = state._render.as_ref() {
        wait_render_ready(&render.ready);
    }

    if !cli_targets.is_empty() {
        state.open_targets(cli_targets);
    }
    state
}

fn setup(s: &mut State, waker: Waker) {
    s.surface.set_waker(waker.clone());
    s.thumb_surface.set_waker(waker.clone());
    s.waker = Some(waker);
}

fn read_tracks(mpv: &Mpv) -> Tracks {
    let mut out = Tracks::default();
    let Ok(count) = mpv.get_property::<i64>("track-list/count") else {
        return out;
    };
    let count = count.max(0);
    let mut complete = count > 0;
    for i in 0..count {
        let ty = mpv
            .get_property::<String>(&format!("track-list/{i}/type"))
            .unwrap_or_default();
        if ty.is_empty() {
            complete = false;
        }
        let id = mpv
            .get_property::<i64>(&format!("track-list/{i}/id"))
            .unwrap_or(0);
        let selected = mpv
            .get_property::<bool>(&format!("track-list/{i}/selected"))
            .unwrap_or(false);
        let title = mpv
            .get_property::<String>(&format!("track-list/{i}/title"))
            .unwrap_or_default();
        let lang = mpv
            .get_property::<String>(&format!("track-list/{i}/lang"))
            .unwrap_or_default();
        let external = mpv
            .get_property::<bool>(&format!("track-list/{i}/external"))
            .unwrap_or(false);
        let albumart = mpv
            .get_property::<bool>(&format!("track-list/{i}/albumart"))
            .unwrap_or(false);
        let label = if !title.trim().is_empty() {
            title
        } else if !lang.trim().is_empty() {
            lang.to_uppercase()
        } else if external {
            format!("External {id}")
        } else if ty == "video" {
            format!("Video {id}")
        } else {
            format!("Track {id}")
        };
        match ty.as_str() {
            "audio" => out.audio.push(Track {
                id,
                label,
                selected,
            }),
            "sub" => out.subs.push(Track {
                id,
                label,
                selected,
            }),
            "video" if !albumart => out.video = true,
            _ => {}
        }
    }
    out.loaded = complete;
    out
}

fn read_chapters(mpv: &Mpv) -> Vec<Chapter> {
    let Ok(count) = mpv.get_property::<i64>("chapter-list/count") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..count.max(0) {
        let time = mpv
            .get_property::<f64>(&format!("chapter-list/{i}/time"))
            .unwrap_or(0.0);
        if !time.is_finite() || time < 0.0 {
            continue;
        }
        let title = mpv
            .get_property::<String>(&format!("chapter-list/{i}/title"))
            .unwrap_or_default();
        let title = title.trim();
        let title = if title.is_empty() {
            format!("Chapter {}", out.len() + 1)
        } else {
            title.to_string()
        };
        out.push(Chapter { time, title });
    }
    out.sort_by(|a, b| a.time.total_cmp(&b.time));
    out
}

/// Best-effort release year from mpv metadata (`date`, `year`, `creation_time`).
fn read_media_year(mpv: &Mpv) -> String {
    for key in [
        "metadata/by-key/date",
        "metadata/by-key/year",
        "metadata/by-key/creation_time",
    ] {
        let Ok(value) = mpv.get_property::<String>(key) else {
            continue;
        };
        for token in value.split(|c: char| !c.is_ascii_digit()) {
            if token.len() == 4 {
                if let Ok(year) = token.parse::<u32>() {
                    if (1900..=2099).contains(&year) {
                        return year.to_string();
                    }
                }
            }
        }
    }
    String::new()
}

impl Drop for State {
    fn drop(&mut self) {
        if self.preview {
            return;
        }
        self.note_position(true);
    }
}

impl State {
    fn open_path(&mut self, path: PathBuf) {
        let target = path.to_string_lossy().into_owned();
        if target.is_empty() {
            return;
        }
        self.open_targets(vec![target]);
    }

    fn open_url(&mut self, url: String) {
        let url = url.trim().to_string();
        if !looks_like_url(&url) {
            self.status_msg = Some("Clipboard does not contain a playable URL".into());
            return;
        }
        self.open_targets(vec![url]);
    }

    /// Replace the queue with `targets` (expanding folders) and start playing the first item.
    fn open_targets(&mut self, targets: Vec<String>) {
        let had_input = !targets.is_empty();
        let items = expand_targets(targets);
        if items.is_empty() {
            if had_input {
                self.status_msg = Some("No media files found".into());
            }
            return;
        }
        self.playlist = items;
        self.playlist_index = 0;
        self.shuffle_played = vec![false; self.playlist.len()];
        if !self.shuffle_played.is_empty() {
            self.shuffle_played[0] = true;
        }
        self.play_playlist_index(0);
    }

    fn play_playlist_index(&mut self, idx: usize) {
        if idx >= self.playlist.len() {
            return;
        }
        self.playlist_index = idx;
        if self.shuffle_played.len() != self.playlist.len() {
            self.shuffle_played.resize(self.playlist.len(), false);
        }
        self.shuffle_played[idx] = true;
        let target = self.playlist[idx].clone();
        let name = target_loading_name(&target);
        self.load_target(target, name);
    }

    fn next_rand(&mut self) -> u64 {
        let mut x = self.rng;
        if x == 0 {
            x = 0x9e37_79b9_7f4a_7c15;
        }
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x
    }

    fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        self.shuffle_played = vec![false; self.playlist.len()];
        if self.playlist_index < self.shuffle_played.len() {
            self.shuffle_played[self.playlist_index] = true;
        }
        self.status_msg = Some(
            if self.shuffle {
                "Shuffle on"
            } else {
                "Shuffle off"
            }
            .into(),
        );
    }

    fn toggle_repeat_all(&mut self) {
        self.repeat_all = !self.repeat_all;
        self.status_msg = Some(
            if self.repeat_all {
                "Repeat playlist on"
            } else {
                "Repeat playlist off"
            }
            .into(),
        );
    }

    /// Pick the next random unplayed item. Returns `None` when the queue has been exhausted and
    /// repeat-all is off; with repeat-all on a fresh cycle begins.
    fn pick_shuffle_next(&mut self) -> Option<usize> {
        let len = self.playlist.len();
        if len <= 1 {
            return None;
        }
        if self.shuffle_played.len() != len {
            self.shuffle_played.resize(len, false);
        }
        let mut unplayed: Vec<usize> = (0..len)
            .filter(|&i| i != self.playlist_index && !self.shuffle_played[i])
            .collect();
        if unplayed.is_empty() {
            if !self.repeat_all {
                return None;
            }
            self.shuffle_played = vec![false; len];
            self.shuffle_played[self.playlist_index] = true;
            unplayed = (0..len).filter(|&i| i != self.playlist_index).collect();
        }
        if unplayed.is_empty() {
            return None;
        }
        let pick = (self.next_rand() as usize) % unplayed.len();
        Some(unplayed[pick])
    }

    fn playlist_next(&mut self) {
        let len = self.playlist.len();
        if len == 0 {
            return;
        }
        if self.shuffle && len > 1 {
            match self.pick_shuffle_next() {
                Some(idx) => self.play_playlist_index(idx),
                None => self.status_msg = Some("End of playlist".into()),
            }
            return;
        }
        if self.playlist_index + 1 < len {
            self.play_playlist_index(self.playlist_index + 1);
        } else if self.repeat_all {
            self.play_playlist_index(0);
        } else if len > 1 {
            self.status_msg = Some("End of playlist".into());
        }
    }

    fn playlist_prev(&mut self) {
        let len = self.playlist.len();
        if len == 0 {
            return;
        }
        if self.playlist_index > 0 {
            self.play_playlist_index(self.playlist_index - 1);
        } else if self.repeat_all && len > 1 {
            self.play_playlist_index(len - 1);
        } else if len > 1 {
            self.status_msg = Some("Start of playlist".into());
        }
    }

    fn advance_after_eof(&mut self) -> bool {
        let len = self.playlist.len();
        if len == 0 {
            return false;
        }
        if self.shuffle && len > 1 {
            if let Some(idx) = self.pick_shuffle_next() {
                self.play_playlist_index(idx);
                return true;
            }
            return false;
        }
        if self.playlist_index + 1 < len {
            self.play_playlist_index(self.playlist_index + 1);
            true
        } else if self.repeat_all {
            self.play_playlist_index(0);
            true
        } else {
            false
        }
    }

    fn add_recent(&mut self, target: &str) {
        if target.is_empty() {
            return;
        }
        self.recent.retain(|t| t != target);
        self.recent.insert(0, target.to_string());
        self.recent.truncate(RECENT_MAX);
    }

    fn persist_now(&self) {
        if self.preview {
            return;
        }
        let Some(dir) = state_dir() else {
            return;
        };
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let path = dir.join("state.tsv");
        let tmp = dir.join("state.tsv.tmp");
        let text = serialize_state(&self.recent, &self.resume);
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    /// Save the current playback position for resume, writing to disk at most every few seconds
    /// (or immediately when `force` is set).
    fn note_position(&mut self, force: bool) {
        if self.preview
            || self.current_target.is_empty()
            || self.pending_open
            || self.resume_prompt.is_some()
            || self.duration <= 0.0
        {
            return;
        }
        let saved =
            if self.idle || self.time < RESUME_MIN || self.duration - self.time < RESUME_END_MARGIN
            {
                0.0
            } else {
                self.time
            };
        let old = resume_time_in(&self.resume, &self.current_target);
        let changed = if saved <= 0.0 {
            old > 0.0
        } else {
            (old - saved).abs() > 0.25
        };
        if changed {
            set_resume_in(&mut self.resume, &self.current_target, saved);
        }
        if force || (changed && self.last_persist.elapsed() >= Duration::from_secs(3)) {
            self.persist_now();
            self.last_persist = Instant::now();
        }
    }

    fn apply_pending_resume(&mut self) -> bool {
        let Some(pos) = self.pending_resume else {
            return false;
        };
        if self.pending_open || self.idle || self.duration <= 0.0 || !self.tracks_loaded {
            return false;
        }
        self.pending_resume = None;
        let max = (self.duration - RESUME_END_MARGIN).max(0.0);
        let target = pos.clamp(0.0, max);
        if target < RESUME_MIN {
            set_resume_in(&mut self.resume, &self.current_target, 0.0);
            let _ = self.mpv.set_property("pause", false);
            self.paused = false;
            return false;
        }
        self.seek(target, false);
        self.time = target;
        self.eof = false;
        if self.video_track {
            // Pause on the resume position and let the paused cover offer Resume / Start over.
            let _ = self.mpv.set_property("pause", true);
            self.paused = true;
            self.resume_prompt = Some(target);
            self.clear_hover_preview();
        } else {
            // Audio-only playback has no cover, so resume directly.
            let _ = self.mpv.set_property("pause", false);
            self.paused = false;
            self.status_msg = Some(format!("Resumed from {}", fmt_time(target)));
        }
        true
    }

    fn resume_from_prompt(&mut self) {
        if let Some(pos) = self.resume_prompt.take() {
            self.time = pos;
        }
        self.pending_resume = None;
        let _ = self.mpv.set_property("pause", false);
        self.paused = false;
        self.eof = false;
        self.clear_hover_preview();
        self.note_position(true);
    }

    fn start_over(&mut self) {
        self.resume_prompt = None;
        self.pending_resume = None;
        if !self.current_target.is_empty() {
            set_resume_in(&mut self.resume, &self.current_target, 0.0);
            self.persist_now();
            self.last_persist = Instant::now();
        }
        self.seek(0.0, false);
        self.time = 0.0;
        self.eof = false;
        let _ = self.mpv.set_property("pause", false);
        self.paused = false;
        self.clear_hover_preview();
    }

    fn jump_to_start(&mut self) {
        self.resume_prompt = None;
        self.pending_resume = None;
        if !self.current_target.is_empty() {
            set_resume_in(&mut self.resume, &self.current_target, 0.0);
            self.persist_now();
            self.last_persist = Instant::now();
        }
        self.seek(0.0, false);
        self.time = 0.0;
        self.eof = false;
    }

    fn load_target(&mut self, target: String, name: String) {
        // Remember where the previous item was before switching away from it.
        self.note_position(true);
        self.preview = false;
        // New file should always start playing, even if the previous one was paused.
        let _ = self.mpv.set_property("pause", false);
        match self.mpv.command("loadfile", &[&target, "replace"]) {
            Ok(()) => {
                self.status_msg = None;
                self.scrub_target = None;
                self.hover_time = None;
                self.hover_x = 0.0;
                self.current_target = target.clone();
                self.add_recent(&target);
                let saved = resume_time_in(&self.resume, &target);
                let has_saved = saved >= RESUME_MIN;
                self.pending_resume = has_saved.then_some(saved);
                self.resume_prompt = None;
                if has_saved {
                    // Hold the file paused while metadata loads so the resume prompt can appear
                    // without playing a moment of the file first.
                    let _ = self.mpv.set_property("pause", true);
                }
                self.persist_now();
                self.last_persist = Instant::now();
                self.thumb_generation = self.thumb_generation.wrapping_add(1);
                self.thumb_shared.request("", 0.0, self.thumb_generation);
                self.thumb_surface.clear();
                self.thumb_frames.store(0, Ordering::Relaxed);
                self.pending_open = true;
                self.eof = false;
                self.idle = false;
                self.paused = has_saved;
                self.has_video = false;
                self.video_track = false;
                self.tracks_loaded = false;
                self.video_w = 0;
                self.video_h = 0;
                self.targets.set_source(0, 0);
                self.time = 0.0;
                self.duration = 0.0;
                self.title = name;
                self.audio_tracks.clear();
                self.sub_tracks.clear();
                self.chapters.clear();
                self.panel = Panel::None;
            }
            Err(e) => {
                self.pending_open = false;
                self.pending_resume = None;
                self.resume_prompt = None;
                self.status_msg = Some(format!("Could not open {name}: {e}"));
            }
        }
    }

    fn current_chapter_index(&self) -> Option<usize> {
        chapter_index_at(&self.chapters, self.time)
    }

    fn jump_chapter(&mut self, dir: i32) {
        if self.chapters.is_empty() {
            return;
        }
        let cur = self.current_chapter_index().unwrap_or(0);
        let next = if dir < 0 {
            if cur == 0 {
                0
            } else if self.time - self.chapters[cur].time > 2.5 {
                cur
            } else {
                cur - 1
            }
        } else {
            (cur + 1).min(self.chapters.len() - 1)
        };
        let target = self.chapters[next].time;
        let max = if self.duration > 0.0 {
            self.duration
        } else {
            target
        };
        let target = target.clamp(0.0, max);
        self.seek(target, false);
        self.time = target;
        self.eof = false;
        self.resume_prompt = None;
    }

    fn request_thumb(&mut self, time: f64) {
        if self.preview || !self.has_video || self.current_target.is_empty() || self.duration <= 0.0
        {
            return;
        }
        let time = time.clamp(0.0, self.duration.max(0.0));
        self.thumb_generation = self.thumb_generation.wrapping_add(1);
        self.thumb_shared
            .request(&self.current_target, time, self.thumb_generation);
    }

    fn clear_hover_preview(&mut self) {
        self.hover_time = None;
        self.hover_x = 0.0;
    }

    fn save_screenshot(&mut self) {
        if self.idle {
            return;
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let pictures = home.join("Pictures");
        let dir = if pictures.is_dir() { pictures } else { home };
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let path = dir.join(format!("rsmpv-{secs}.png"));
        let path_str = path.to_string_lossy().into_owned();
        match self
            .mpv
            .command("screenshot-to-file", &[&path_str, "video"])
        {
            Ok(()) => {
                self.status_msg = Some(format!("Saved screenshot: {}", path.display()));
            }
            Err(e) => {
                self.status_msg = Some(format!("Screenshot failed: {e}"));
            }
        }
    }

    fn seek(&self, secs: f64, fast: bool) {
        if self.idle {
            return;
        }
        let t = secs.max(0.0);
        let target = format!("{t:.3}");
        let mode = if fast {
            "absolute+keyframes"
        } else {
            "absolute+exact"
        };
        let _ = self.mpv.command("seek", &[&target, mode]);
    }

    fn nudge(&mut self, delta: f64) {
        if self.idle || self.duration <= 0.0 {
            return;
        }
        let target = (self.time + delta).clamp(0.0, self.duration);
        self.seek(target, false);
        self.time = target;
        self.resume_prompt = None;
    }

    fn toggle_play(&mut self) {
        if self.idle {
            return;
        }
        if self.eof {
            self.seek(0.0, false);
            let _ = self.mpv.set_property("pause", false);
            self.eof = false;
            self.paused = false;
            self.resume_prompt = None;
            self.time = 0.0;
            return;
        }
        let next_paused = !self.paused;
        let _ = self.mpv.set_property("pause", next_paused);
        self.paused = next_paused;
        if next_paused {
            self.clear_hover_preview();
        } else {
            self.resume_prompt = None;
        }
        self.note_position(true);
    }

    fn set_volume(&mut self, v: f64) {
        let v = v.clamp(0.0, 100.0);
        let _ = self.mpv.set_property("volume", v);
        self.volume = v;
        if self.muted && v > 0.0 {
            let _ = self.mpv.set_property("mute", false);
            self.muted = false;
        }
    }

    fn change_volume(&mut self, delta: f64) {
        self.set_volume(self.volume + delta);
    }

    fn toggle_mute(&mut self) {
        let next = !self.muted;
        let _ = self.mpv.set_property("mute", next);
        self.muted = next;
    }

    fn set_speed(&mut self, v: f64) {
        let _ = self.mpv.set_property("speed", v);
        self.speed = v;
    }

    fn nearest_speed_index(&self) -> usize {
        let mut idx = 0;
        let mut best = f64::MAX;
        for (i, s) in SPEEDS.iter().enumerate() {
            let d = (self.speed - *s).abs();
            if d < best {
                best = d;
                idx = i;
            }
        }
        idx
    }

    fn cycle_speed(&mut self) {
        let next = SPEEDS[(self.nearest_speed_index() + 1) % SPEEDS.len()];
        self.set_speed(next);
    }

    fn step_speed(&mut self, dir: i32) {
        let idx = self.nearest_speed_index();
        let next = if dir > 0 {
            (idx + 1).min(SPEEDS.len() - 1)
        } else {
            idx.saturating_sub(1)
        };
        self.set_speed(SPEEDS[next]);
    }

    fn toggle_loop(&mut self) {
        let next = !self.loop_file;
        let _ = self
            .mpv
            .set_property("loop-file", if next { "inf" } else { "no" });
        self.loop_file = next;
    }

    fn cycle_quality(&mut self) {
        self.quality = (self.quality + 1) % 4;
        self.budget.store(self.quality, Ordering::Relaxed);
    }

    fn cycle_fit(&mut self) {
        self.fit_mode = (self.fit_mode + 1) % 3;
    }

    fn select_audio(&mut self, id: i64) {
        if self.idle {
            return;
        }
        let ids = id.to_string();
        let _ = self.mpv.set_property("aid", ids.as_str());
        for t in &mut self.audio_tracks {
            t.selected = t.id == id;
        }
    }

    fn select_sub(&mut self, id: Option<i64>) {
        if self.idle {
            return;
        }
        match id {
            Some(id) => {
                let ids = id.to_string();
                let _ = self.mpv.set_property("sid", ids.as_str());
            }
            None => {
                let _ = self.mpv.set_property("sid", "no");
            }
        }
        for t in &mut self.sub_tracks {
            t.selected = Some(t.id) == id;
        }
    }

    fn toggle_auto_sync(&mut self) {
        let next = !self.auto_sync;
        let _ = self
            .mpv
            .set_property("sub-auto", if next { "exact" } else { "no" });
        self.auto_sync = next;
    }

    fn cycle_sub_scale(&mut self) {
        let mut idx = 0;
        let mut best = f64::MAX;
        for (i, s) in SUB_SCALES.iter().enumerate() {
            let d = (self.sub_scale - *s).abs();
            if d < best {
                best = d;
                idx = i;
            }
        }
        let next = SUB_SCALES[(idx + 1) % SUB_SCALES.len()];
        let _ = self.mpv.set_property("sub-scale", next);
        self.sub_scale = next;
    }

    fn add_subtitle(&mut self, path: PathBuf) {
        let target = path.to_string_lossy().into_owned();
        if let Err(e) = self.mpv.command("sub-add", &[&target, "select"]) {
            self.status_msg = Some(format!("Could not load subtitle: {e}"));
        } else {
            self.status_msg = None;
        }
    }

    /// Lightweight per-tick refresh while playing: only the properties that change on their own
    /// during playback (clock, EOF, buffering, errors). Tracks/titles/etc. refresh at 1 Hz in
    /// `refresh_full`, and UI actions update the local state directly.
    fn refresh_fast(&mut self) -> bool {
        let mut changed = false;
        let idle = self.mpv.get_property::<bool>("idle-active").unwrap_or(true);
        changed |= set_if_changed(&mut self.idle, idle);
        let paused = self.mpv.get_property::<bool>("pause").unwrap_or(true);
        changed |= set_if_changed(&mut self.paused, paused);
        let eof = self
            .mpv
            .get_property::<bool>("eof-reached")
            .unwrap_or(false);
        changed |= set_if_changed(&mut self.eof, eof);
        let buffering = self
            .mpv
            .get_property::<bool>("paused-for-cache")
            .unwrap_or(false);
        changed |= set_if_changed(&mut self.buffering, buffering);
        let time = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
        let time = if time.is_finite() { time.max(0.0) } else { 0.0 };
        if (self.time - time).abs() > 1e-4 {
            self.time = time;
            changed = true;
        }
        let duration = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
        let duration = if duration.is_finite() {
            duration.max(0.0)
        } else {
            0.0
        };
        if (self.duration - duration).abs() > 1e-4 {
            self.duration = duration;
            changed = true;
        }
        changed |= self.apply_pending_resume();
        if let Some(msg) = take_slot(&self.errors) {
            self.status_msg = Some(msg);
            self.pending_open = false;
            changed = true;
        }
        changed
    }

    fn refresh_full(&mut self) -> bool {
        if self.preview {
            return false;
        }
        let mut changed = false;

        let idle = self.mpv.get_property::<bool>("idle-active").unwrap_or(true);
        changed |= set_if_changed(&mut self.idle, idle);

        let paused = self.mpv.get_property::<bool>("pause").unwrap_or(true);
        changed |= set_if_changed(&mut self.paused, paused);

        let eof = self
            .mpv
            .get_property::<bool>("eof-reached")
            .unwrap_or(false);
        changed |= set_if_changed(&mut self.eof, eof);

        let buffering = self
            .mpv
            .get_property::<bool>("paused-for-cache")
            .unwrap_or(false);
        changed |= set_if_changed(&mut self.buffering, buffering);

        let time = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
        let time = if time.is_finite() { time.max(0.0) } else { 0.0 };
        let duration = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
        let duration = if duration.is_finite() {
            duration.max(0.0)
        } else {
            0.0
        };
        // `time-pos` ticks continuously while playing, so compare with a small tolerance.
        if (self.time - time).abs() > 1e-4 {
            self.time = time;
            changed = true;
        }
        if (self.duration - duration).abs() > 1e-4 {
            self.duration = duration;
            changed = true;
        }

        let volume = self.mpv.get_property::<f64>("volume").unwrap_or(100.0);
        changed |= set_if_changed(&mut self.volume, volume.clamp(0.0, 100.0));

        let muted = self.mpv.get_property::<bool>("mute").unwrap_or(false);
        changed |= set_if_changed(&mut self.muted, muted);

        let speed = self.mpv.get_property::<f64>("speed").unwrap_or(1.0);
        if (self.speed - speed).abs() > 1e-4 && speed.is_finite() {
            self.speed = speed;
            changed = true;
        }

        let loop_file = self
            .mpv
            .get_property::<String>("loop-file")
            .map(|v| v != "no")
            .unwrap_or(false);
        changed |= set_if_changed(&mut self.loop_file, loop_file);

        let mut dw = self.mpv.get_property::<i64>("dwidth").unwrap_or(0);
        let mut dh = self.mpv.get_property::<i64>("dheight").unwrap_or(0);
        if dw <= 0 || dh <= 0 {
            dw = self.mpv.get_property::<i64>("width").unwrap_or(0);
            dh = self.mpv.get_property::<i64>("height").unwrap_or(0);
        }

        // Track list (audio / subtitle selection, and whether the file has a real video track).
        let tracks = if idle {
            Tracks::default()
        } else {
            read_tracks(&self.mpv)
        };
        let tracks_loaded = tracks.loaded;
        let video_track = tracks.video;
        let has_video = dw > 0 && dh > 0 && video_track;
        changed |= set_if_changed(&mut self.has_video, has_video);
        changed |= set_if_changed(&mut self.video_w, dw.max(0));
        changed |= set_if_changed(&mut self.video_h, dh.max(0));
        self.targets.set_source(dw.max(0) as u32, dh.max(0) as u32);
        if tracks.audio != self.audio_tracks {
            self.audio_tracks = tracks.audio;
            changed = true;
        }
        if tracks.subs != self.sub_tracks {
            self.sub_tracks = tracks.subs;
            changed = true;
        }
        changed |= set_if_changed(&mut self.video_track, video_track);
        changed |= set_if_changed(&mut self.tracks_loaded, tracks_loaded);

        let chapters = if idle {
            Vec::new()
        } else {
            read_chapters(&self.mpv)
        };
        changed |= set_if_changed(&mut self.chapters, chapters);

        let auto_sync = self
            .mpv
            .get_property::<String>("sub-auto")
            .map(|v| v != "no")
            .unwrap_or(true);
        changed |= set_if_changed(&mut self.auto_sync, auto_sync);

        let sub_scale = self.mpv.get_property::<f64>("sub-scale").unwrap_or(1.0);
        if sub_scale > 0.0 && (self.sub_scale - sub_scale).abs() > 1e-4 {
            self.sub_scale = sub_scale;
            changed = true;
        }

        let path = self.mpv.get_property::<String>("path").unwrap_or_default();
        let media_title = self
            .mpv
            .get_property::<String>("media-title")
            .unwrap_or_default();
        let title = if idle {
            "Nothing playing".to_string()
        } else if !media_title.is_empty() {
            media_title
        } else if !path.is_empty() {
            file_name_of(&path)
        } else if self.pending_open {
            "Opening…".to_string()
        } else {
            "Untitled".to_string()
        };
        changed |= set_if_changed(&mut self.title, title);
        let year = if idle {
            String::new()
        } else {
            read_media_year(&self.mpv)
        };
        changed |= set_if_changed(&mut self.year, year);

        if idle {
            self.pending_open = false;
        } else if has_video {
            // Video is configured: switch from the splash screen to the player.
            self.pending_open = false;
        } else if self.pending_open && duration > 0.0 && tracks_loaded && !video_track {
            // Audio-only file: no video track, safe to leave the splash screen.
            self.pending_open = false;
            changed = true;
        }

        changed |= self.apply_pending_resume();

        if let Some(msg) = take_slot(&self.errors) {
            self.status_msg = Some(msg);
            self.pending_open = false;
            changed = true;
        }

        changed
    }
}

fn set_if_changed<T: PartialEq>(dst: &mut T, value: T) -> bool {
    if *dst != value {
        *dst = value;
        true
    } else {
        false
    }
}

fn take_slot(slot: &Arc<Mutex<Option<String>>>) -> Option<String> {
    slot.lock().unwrap_or_else(|e| e.into_inner()).take()
}

fn poll(s: &mut State, _t: f64, tx: &mut Tx) -> bool {
    if s.preview {
        return false;
    }
    // Pushed video frames wake Rune's native surface and trigger a redraw on their own; `poll`
    // only refreshes the surrounding UI (clock, scrub bar, mpv metadata) at 10 Hz / 1 Hz. It
    // deliberately returns `false` for video-only updates so Rune can present the new surface
    // without rebuilding the whole view tree every frame.
    let playing = !s.idle && !s.paused && !s.eof;
    let now = Instant::now();
    let due_full = s.pending_open
        || !playing
        || now.duration_since(s.last_full_refresh) >= Duration::from_millis(1000);
    let due_fast =
        due_full || now.duration_since(s.last_fast_refresh) >= Duration::from_millis(100);
    let mut changed = false;
    if due_full {
        changed |= s.refresh_full();
        s.last_full_refresh = now;
        s.last_fast_refresh = now;
    } else if due_fast {
        changed |= s.refresh_fast();
        s.last_fast_refresh = now;
    }
    // Auto-advance to the next playlist item when the current one finishes.
    if !s.preview && s.eof && !s.loop_file && !s.playlist.is_empty() {
        changed |= s.advance_after_eof();
    }
    if !s.preview && !s.idle {
        s.note_position(false);
    }
    // Auto-dismiss toasts after a few seconds.
    if s.status_msg != s.status_seen {
        s.status_seen = s.status_msg.clone();
        s.status_at = now;
    } else if s.status_msg.is_some() && now.duration_since(s.status_at) > Duration::from_secs(4) {
        s.status_msg = None;
        s.status_seen = None;
        changed = true;
    }
    if playing {
        // Keep the clock/scrub bar moving even for audio-only playback (no video frames).
        // Scheduled relative to the last fast refresh so frequent surface-driven polls don't
        // keep pushing the deadline out.
        let next = s.last_fast_refresh + Duration::from_millis(100);
        tx.wake_after(next.saturating_duration_since(Instant::now()));
    }
    changed
}

fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let text = match &event.key {
        Key::Text(t) => Some(t.as_str()),
        _ => None,
    };

    // Primary-modifier shortcuts (Cmd on macOS, Ctrl elsewhere).
    if event.mods.cmd {
        if let Some(t) = text {
            if t.eq_ignore_ascii_case("o") {
                open_dialog(s, tx);
                return true;
            }
            if t.eq_ignore_ascii_case("u") {
                open_url_from_clipboard(tx);
                return true;
            }
            if t.eq_ignore_ascii_case("p") {
                s.save_screenshot();
                return true;
            }
        }
        return false;
    }

    match &event.key {
        Key::Text(t) if t == " " => {
            if s.idle {
                open_dialog(s, tx);
            } else {
                s.toggle_play();
            }
        }
        Key::Text(t) if t.eq_ignore_ascii_case("m") => s.toggle_mute(),
        Key::Text(t) if t.eq_ignore_ascii_case("f") => tx.toggle_full_screen(),
        Key::Text(t) if t.eq_ignore_ascii_case("l") => s.toggle_loop(),
        Key::Text(t) if t.eq_ignore_ascii_case("r") => s.toggle_repeat_all(),
        Key::Text(t) if t.eq_ignore_ascii_case("x") => s.toggle_shuffle(),
        Key::Text(t) if t.eq_ignore_ascii_case("n") => s.playlist_next(),
        Key::Text(t) if t.eq_ignore_ascii_case("b") => s.playlist_prev(),
        Key::Text(t) if t.eq_ignore_ascii_case("o") => open_dialog(s, tx),
        Key::Text(t) if t.eq_ignore_ascii_case("u") => open_url_from_clipboard(tx),
        Key::Text(t) if t.eq_ignore_ascii_case("p") => s.save_screenshot(),
        Key::Text(t) if t.eq_ignore_ascii_case("s") => s.cycle_speed(),
        Key::Text(t) if t == "<" || t == "[" => s.step_speed(-1),
        Key::Text(t) if t == ">" || t == "]" => s.step_speed(1),
        Key::Text(t) if t.eq_ignore_ascii_case("c") => {
            s.panel = toggle_panel(s.panel, Panel::Audio);
        }
        Key::Text(t) if t == "?" => {
            s.panel = toggle_panel(s.panel, Panel::Shortcuts);
        }
        Key::Text(t) if t == "0" => {
            s.jump_to_start();
        }
        Key::Text(t) if t == "," => {
            let _ = s.mpv.command("frame-back-step", &[]);
        }
        Key::Text(t) if t == "." => {
            let _ = s.mpv.command("frame-step", &[]);
        }
        Key::Left => s.nudge(-SEEK_STEP),
        Key::Right => s.nudge(SEEK_STEP),
        Key::Up => s.change_volume(VOLUME_STEP),
        Key::Down => s.change_volume(-VOLUME_STEP),
        Key::PageUp => s.jump_chapter(-1),
        Key::PageDown => s.jump_chapter(1),
        Key::Escape => {
            if s.panel != Panel::None {
                s.panel = Panel::None;
            } else {
                tx.set_full_screen(false);
            }
            return true;
        }
        _ => return false,
    }
    true
}

// ---------------------------------------------------------------------------------------------
// Small formatting helpers
// ---------------------------------------------------------------------------------------------

fn white(a: f32) -> Color {
    Color::WHITE.alpha(a)
}

fn black(a: f32) -> Color {
    Color::BLACK.alpha(a)
}

fn glass() -> Color {
    Color::srgb(0x111218).alpha(0.88)
}

/// Warm "ember" accent used for the ambient glows, active toggles and artwork tiles.
fn ember() -> Color {
    Color::srgb(0xe5a25e)
}

fn fmt_time(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "0:00".into();
    }
    let total = secs.floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn fmt_speed(v: f64) -> String {
    let mut s = format!("{v:.2}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    format!("{s}x")
}

fn file_name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| path.to_string())
}

fn looks_like_url(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    [
        "http://", "https://", "rtsp://", "rtsps://", "rtmp://", "rtmps://", "mms://", "ftp://",
        "file://",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

fn url_display_name(url: &str) -> String {
    let no_frag = url.split('#').next().unwrap_or(url);
    let no_query = no_frag.split('?').next().unwrap_or(no_frag);
    let rest = no_query
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(no_query);
    let mut parts = rest.split('/').filter(|p| !p.is_empty());
    let host = parts.next().unwrap_or(rest);
    let path_name = parts.last();
    match path_name {
        Some(seg) if !seg.is_empty() => seg.to_string(),
        _ => host.to_string(),
    }
}

fn chapter_index_at(chapters: &[Chapter], time: f64) -> Option<usize> {
    if chapters.is_empty() {
        return None;
    }
    let mut idx = 0;
    for (i, ch) in chapters.iter().enumerate() {
        if ch.time <= time + 0.05 {
            idx = i;
        } else {
            break;
        }
    }
    Some(idx)
}

fn ellipsize(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Display title with a trailing media extension stripped ("Movie.mp4" → "Movie").
fn pretty_title(raw: &str) -> String {
    if let Some(dot) = raw.rfind('.') {
        let ext = &raw[dot + 1..];
        if MEDIA_EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
            let stem = raw[..dot].trim();
            if !stem.is_empty() {
                return stem.to_string();
            }
        }
    }
    raw.to_string()
}

fn is_media_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| MEDIA_EXTENSIONS.iter().any(|m| m.eq_ignore_ascii_case(ext)))
        .unwrap_or(false)
}

fn collect_media_files(dir: &Path, out: &mut Vec<String>, depth: usize) {
    if depth > 8 || out.len() >= 2000 {
        return;
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = read.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort_by_key(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    for path in entries {
        if out.len() >= 2000 {
            break;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            let symlink = std::fs::symlink_metadata(&path)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false);
            if !symlink {
                collect_media_files(&path, out, depth + 1);
            }
        } else if is_media_file(&path) {
            out.push(path.to_string_lossy().into_owned());
        }
    }
}

/// Expand dropped/CLI folders into their media files (sorted, depth-limited), keeping files and
/// URLs in the order they were given.
fn expand_targets(targets: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for target in targets {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            continue;
        }
        if looks_like_url(trimmed) {
            out.push(trimmed.to_string());
            continue;
        }
        let path = Path::new(trimmed);
        if path.is_dir() {
            collect_media_files(path, &mut out, 0);
        } else {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn target_loading_name(target: &str) -> String {
    if looks_like_url(target) {
        url_display_name(target)
    } else {
        file_name_of(target)
    }
}

fn target_display_name(target: &str) -> String {
    if looks_like_url(target) {
        url_display_name(target)
    } else {
        pretty_title(&file_name_of(target))
    }
}

fn file_ext_of(raw: &str) -> String {
    Path::new(raw)
        .extension()
        .map(|e| e.to_string_lossy().to_uppercase())
        .unwrap_or_default()
}

fn source_resolution(w: i64, h: i64) -> String {
    if w <= 0 || h <= 0 {
        return "—".into();
    }
    if h >= 2000 {
        "4K".into()
    } else if h >= 1000 {
        "1080p".into()
    } else if h >= 700 {
        "720p".into()
    } else if h >= 400 {
        "480p".into()
    } else {
        format!("{h}p")
    }
}

fn quality_label(q: u8) -> &'static str {
    match q {
        0 => "Native",
        1 => "1080p",
        2 => "720p",
        _ => "480p",
    }
}

fn fit_of(mode: u8) -> SurfaceFit {
    match mode {
        1 => SurfaceFit::Fill,
        2 => SurfaceFit::Stretch,
        _ => SurfaceFit::Fit,
    }
}

fn fit_label(mode: u8) -> &'static str {
    match mode {
        1 => "Fill",
        2 => "Stretch",
        _ => "Fit",
    }
}

fn toggle_panel(current: Panel, next: Panel) -> Panel {
    if current == next {
        Panel::None
    } else {
        next
    }
}

/// Local wall-clock time `remaining` seconds from now, e.g. "Ends at 12:27 AM".
fn ends_at(remaining: f64) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let t = (now + remaining.max(0.0).round() as i64) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
    if !ok {
        return String::new();
    }
    let h = tm.tm_hour;
    let m = tm.tm_min;
    let ampm = if h < 12 { "AM" } else { "PM" };
    let h12 = match h % 12 {
        0 => 12,
        v => v,
    };
    format!("Ends at {h12}:{m:02} {ampm}")
}

fn open_dialog(_s: &mut State, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Open media".into(),
        ..Default::default()
    }
    .filter("Media files", MEDIA_EXTENSIONS);
    tx.open_file(options, |s: &mut State, result, _| match result {
        Ok(Some(path)) => s.open_path(path),
        Ok(None) => {}
        Err(e) => s.status_msg = Some(format!("Open dialog failed: {e}")),
    });
}

fn open_url_from_clipboard(tx: &mut Tx) {
    tx.read_clipboard(|s: &mut State, content, _| {
        let url = if let Some(url) = content.url() {
            Some(url.to_string())
        } else {
            let text = content.text().trim();
            if looks_like_url(text) {
                Some(text.to_string())
            } else {
                None
            }
        };
        match url {
            Some(url) => s.open_url(url),
            None => {
                s.status_msg = Some("Clipboard does not contain a playable URL".into());
            }
        }
    });
}

fn open_subtitle_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Load subtitle".into(),
        ..Default::default()
    }
    .filter("Subtitles", &["srt", "vtt", "ass", "ssa", "sub"]);
    tx.open_file(options, |s: &mut State, result, _| match result {
        Ok(Some(path)) => s.add_subtitle(path),
        Ok(None) => {}
        Err(e) => s.status_msg = Some(format!("Subtitle dialog failed: {e}")),
    });
}

// ---------------------------------------------------------------------------------------------
// Reusable UI pieces
// ---------------------------------------------------------------------------------------------

/// 42-point circular icon button. Open panels use a solid white circle with a dark glyph, just
/// like the reference player; toggles such as Loop use a tinted accent state.
fn icon_button(
    key: &str,
    glyph: &'static Icon,
    a11y: impl Into<String>,
    active: bool,
    solid_when_active: bool,
    icon_size: f32,
    accent: Color,
) -> El {
    let (fill, tint) = if active && solid_when_active {
        (Color::WHITE, DARK_INK)
    } else if active {
        (accent.alpha(0.22), accent)
    } else {
        (Color::TRANSPARENT, white(0.95))
    };
    let hover = if active && solid_when_active {
        white(0.92)
    } else if active {
        accent.alpha(0.32)
    } else {
        white(0.10)
    };
    let press = if active && solid_when_active {
        white(0.82)
    } else if active {
        accent.alpha(0.40)
    } else {
        white(0.17)
    };
    let mut b = el()
        .key(key)
        .role("button")
        .label(a11y)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(42.0, 42.0)
        .center()
        .radius(21.0)
        .fill(fill)
        .hover(hover)
        .press(press)
        .child(icon(glyph, icon_size).color(tint));
    if active && !solid_when_active {
        b = b.border(1.0, accent.alpha(0.55));
    }
    b
}

fn primary_pill(key: &str, glyph: &'static Icon, caption: &'static str, a11y: &'static str) -> El {
    row()
        .key(key)
        .role("button")
        .label(a11y)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .items_center()
        .gap(8.0)
        .px(22.0)
        .py(12.0)
        .radius(999.0)
        .fill(Color::WHITE)
        .hover(white(0.90))
        .press(white(0.80))
        .child(icon(glyph, 18.0).color(DARK_INK))
        .child(text(caption).font(BTN_STYLE).color(DARK_INK))
}

fn ghost_pill(key: &str, glyph: &'static Icon, caption: &'static str, a11y: &'static str) -> El {
    row()
        .key(key)
        .role("button")
        .label(a11y)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .items_center()
        .gap(8.0)
        .px(20.0)
        .py(11.0)
        .radius(999.0)
        .fill(white(0.10))
        .hover(white(0.16))
        .press(white(0.22))
        .border(1.0, white(0.14))
        .child(icon(glyph, 17.0).color(Color::WHITE))
        .child(text(caption).font(BTN_STYLE).color(Color::WHITE))
}

fn keycap(label: &'static str) -> El {
    el().px(6.0)
        .py(2.0)
        .radius(5.0)
        .fill(white(0.12))
        .child(text(label).font(TINY).color(white(0.8)))
}

fn hint_pair(key: &'static str, label: &'static str) -> El {
    row()
        .items_center()
        .gap(6.0)
        .child(keycap(key))
        .child(text(label).font(HINT).color(white(0.42)))
}

// ---------------------------------------------------------------------------------------------
// Top & bottom chrome
// ---------------------------------------------------------------------------------------------

fn top_bar(s: &State, accent: Color) -> El {
    let idle = s.idle && !s.pending_open;
    let title = if idle {
        "Rune MPV".to_string()
    } else {
        ellipsize(&pretty_title(&s.title), 34)
    };
    let res = source_resolution(s.video_w, s.video_h);
    let state_label = if s.drag_over {
        "Drop to open".to_string()
    } else if idle {
        "Local media player".to_string()
    } else {
        let st = if s.pending_open && !s.has_video && s.video_track {
            "Starting playback"
        } else if s.buffering {
            "Buffering"
        } else if s.eof {
            "Finished"
        } else if s.paused {
            "Paused"
        } else {
            "Playing"
        };
        if res == "—" {
            st.to_string()
        } else {
            format!("{st} · {res}")
        }
    };

    row()
        .key("top-bar")
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .h(132.0)
        .px(26.0)
        .pt(18.0)
        .gap(14.0)
        .items_center()
        .gradient(black(0.82), black(0.0))
        .on_press(|_s: &mut State| {})
        .child(
            col()
                .key("title-block")
                .grow(1.0)
                .gap(1.0)
                .child(text(state_label).font(META).color(white(0.62)))
                .child(text(title).font(DISPLAY).color(Color::WHITE)),
        )
        .child(
            row()
                .key("top-actions")
                .items_center()
                .gap(4.0)
                .child(
                    icon_button(
                        "playlist",
                        &icons::LIST_VIDEO,
                        "Playlist",
                        s.panel == Panel::Playlist,
                        true,
                        21.0,
                        accent,
                    )
                    .on_press(|s: &mut State| s.panel = toggle_panel(s.panel, Panel::Playlist)),
                )
                .child(
                    icon_button(
                        "shortcuts",
                        &icons::KEYBOARD,
                        "Keyboard shortcuts (?)",
                        s.panel == Panel::Shortcuts,
                        true,
                        21.0,
                        accent,
                    )
                    .on_press(|s: &mut State| s.panel = toggle_panel(s.panel, Panel::Shortcuts)),
                ),
        )
}

fn scrub_bar(s: &State, _accent: Color) -> El {
    let duration = if s.duration.is_finite() && s.duration > 0.0 {
        s.duration
    } else {
        0.0
    };
    let shown = s
        .scrub_target
        .unwrap_or(s.time)
        .clamp(0.0, duration.max(0.0));
    let progress = if duration > 0.0 {
        (shown / duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let w = s.scrub_w.max(KNOB * 2.0);
    let travel = w - KNOB;
    let fill_w = KNOB * 0.5 + progress * travel;
    let remaining = (duration - shown).max(0.0);
    let step = if duration > 0.0 {
        (duration / 20.0).clamp(1.0, 30.0)
    } else {
        1.0
    };
    let a11y = format!("{} / {}", fmt_time(shown), fmt_time(duration));
    let current_idx = chapter_index_at(&s.chapters, shown);

    let mut seek = el()
        .key("seek")
        .role("slider")
        .label("Playback position")
        .range_value(shown, 0.0, duration.max(1e-6))
        .range_step(step)
        .a11y_value(a11y)
        .grow(1.0)
        .h(SCRUB_H)
        .on_layout(|s: &mut State, [x, y, width, _]| {
            if (s.scrub_x - x).abs() > 0.5
                || (s.scrub_y - y).abs() > 0.5
                || (s.scrub_w - width).abs() > 0.5
            {
                s.scrub_x = x;
                s.scrub_y = y;
                s.scrub_w = width;
            }
        })
        .on_hover_change(|s: &mut State, inside: bool, tx: &mut Tx| {
            if !inside && s.hover_time.is_some() {
                s.clear_hover_preview();
                tx.instant();
            }
        })
        .on_pointer_move_local(|s: &mut State, p: PointerEvent, tx: &mut Tx| {
            if s.duration <= 0.0 || s.idle {
                return;
            }
            let w = p.w.max(KNOB * 2.0);
            let travel = w - KNOB;
            let frac = ((p.x - KNOB * 0.5) / travel).clamp(0.0, 1.0) as f64;
            let time = frac * s.duration;
            let old_time = s.hover_time;
            let old_x = s.hover_x;
            let moved = (old_x - p.x).abs() > 0.25;
            let time_changed = old_time.is_none_or(|old| (old - time).abs() > 0.02);
            if moved || time_changed {
                s.hover_time = Some(time);
                s.hover_x = p.x.clamp(0.0, w);
                if old_time.is_none_or(|old| (old - time).abs() > 0.08) {
                    s.request_thumb(time);
                }
                tx.instant();
            }
        })
        .on_step(move |s: &mut State, steps: i32, _| {
            if s.duration > 0.0 {
                let next = (s.time + steps as f64 * step).clamp(0.0, s.duration);
                s.seek(next, false);
                s.time = next;
            }
        })
        .on_set_value(|s: &mut State, value: f64, _| {
            if s.duration > 0.0 {
                let next = value.clamp(0.0, s.duration);
                s.seek(next, false);
                s.time = next;
            }
        })
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            if s.duration <= 0.0 {
                return;
            }
            let w = d.w.max(KNOB * 2.0);
            let travel = w - KNOB;
            let frac = ((d.x - KNOB * 0.5) / travel).clamp(0.0, 1.0) as f64;
            let target = frac * s.duration;
            match d.phase {
                Phase::Down => {
                    d.data = s.time as f32;
                    s.scrub_target = Some(target);
                    s.hover_time = Some(target);
                    s.hover_x = d.x.clamp(0.0, w);
                    s.request_thumb(target);
                    s.seek(target, true);
                    tx.instant();
                }
                Phase::Move => {
                    s.scrub_target = Some(target);
                    s.hover_time = Some(target);
                    s.hover_x = d.x.clamp(0.0, w);
                    s.request_thumb(target);
                    s.seek(target, true);
                    tx.instant();
                }
                Phase::Up => {
                    s.scrub_target = None;
                    s.clear_hover_preview();
                    let final_time = if d.cancelled() {
                        f64::from(d.data)
                    } else {
                        target
                    };
                    s.seek(final_time, false);
                    s.time = final_time;
                    tx.instant();
                }
            }
        });

    let active_end = KNOB * 0.5 + progress * travel;
    let mut bounds: Vec<f64> = Vec::new();
    if duration > 0.0 {
        bounds.push(0.0);
        for ch in &s.chapters {
            if ch.time > 0.05
                && ch.time < duration - 0.05
                && bounds.last().is_none_or(|last| ch.time - *last > 0.25)
            {
                bounds.push(ch.time);
            }
        }
        bounds.push(duration);
    }
    let segment_count = if duration > 0.0 {
        bounds.len().saturating_sub(1)
    } else {
        0
    };
    if segment_count > 1 {
        let gap = 3.0;
        for k in 0..segment_count {
            let x0 = (bounds[k] / duration) as f32 * w;
            let x1 = (bounds[k + 1] / duration) as f32 * w;
            let left_trim = if k > 0 { gap * 0.5 } else { 0.0 };
            let right_trim = if k + 1 < segment_count {
                gap * 0.5
            } else {
                0.0
            };
            let x = x0 + left_trim;
            let seg_w = (x1 - x0 - left_trim - right_trim).max(0.0);
            if seg_w < 0.5 {
                continue;
            }
            let base = if current_idx == Some(k) {
                white(0.30)
            } else {
                white(0.22)
            };
            seek = seek.child(
                el().key(format!("seek-chapter-{k}"))
                    .size(seg_w, TRACK_H)
                    .absolute(x, (SCRUB_H - TRACK_H) / 2.0)
                    .radius(TRACK_H / 2.0)
                    .fill(base)
                    .a11y_hidden(),
            );
            let filled = (active_end - x).clamp(0.0, seg_w);
            if filled > 0.25 {
                seek = seek.child(
                    el().key(format!("seek-chapter-fill-{k}"))
                        .size(filled, TRACK_H)
                        .absolute(x, (SCRUB_H - TRACK_H) / 2.0)
                        .radius(TRACK_H / 2.0)
                        .fill(white(0.94))
                        .a11y_hidden(),
                );
            }
        }
    } else {
        seek = seek
            .child(
                el().key("seek-track")
                    .size(w, TRACK_H)
                    .absolute(0.0, (SCRUB_H - TRACK_H) / 2.0)
                    .radius(TRACK_H / 2.0)
                    .fill(white(0.22))
                    .a11y_hidden(),
            )
            .child(
                el().key("seek-fill")
                    .size(fill_w, TRACK_H)
                    .absolute(0.0, (SCRUB_H - TRACK_H) / 2.0)
                    .radius(TRACK_H / 2.0)
                    .fill(white(0.94))
                    .a11y_hidden(),
            );
    }
    seek = seek.child(
        el().key("seek-knob")
            .size(KNOB, KNOB)
            .absolute(progress * travel, (SCRUB_H - KNOB) / 2.0)
            .radius(KNOB / 2.0)
            .fill(Color::WHITE)
            .shadow(0.0, 4.0, black(0.5))
            .a11y_hidden(),
    );

    row()
        .key("seek-row")
        .w_full()
        .items_center()
        .gap(14.0)
        .child(
            text(fmt_time(shown))
                .key("time-current")
                .w(58.0)
                .font(TIME_STYLE)
                .color(Color::WHITE),
        )
        .child(seek)
        .child(
            text(format!("-{}", fmt_time(remaining)))
                .key("time-remaining")
                .w(58.0)
                .align(rune::Align::End)
                .font(TIME_STYLE)
                .color(white(0.8)),
        )
}

/// Floating timeline preview card: a small frame rendered by the background mpv instance,
/// with the chapter title and timestamp for the hovered position.
fn hover_preview(s: &State, vw: f32) -> Option<El> {
    let hover = s.hover_time?;
    let duration = if s.duration.is_finite() && s.duration > 0.0 {
        s.duration
    } else {
        0.0
    };
    let time = hover.clamp(0.0, duration.max(0.0));
    let card_h = HOVER_IMAGE_H + HOVER_FOOTER_H;
    let cursor_x = s.scrub_x + s.hover_x;
    let max_x = (vw - HOVER_CARD_W - 12.0).max(12.0);
    let x = (cursor_x - HOVER_CARD_W * 0.5).clamp(12.0, max_x);
    let y = (s.scrub_y - card_h - 12.0).max(12.0);

    let chapter_idx = chapter_index_at(&s.chapters, time);
    let chapter = chapter_idx.and_then(|i| s.chapters.get(i));
    let title = chapter
        .map(|ch| ch.title.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| pretty_title(&s.title));
    let subtitle = match chapter_idx {
        Some(i) => format!("Chapter {} · {}", i + 1, fmt_time(time)),
        None => format!("Preview · {}", fmt_time(time)),
    };

    let ready = s.thumb_frames.load(Ordering::Relaxed) > 0;
    let mut image = el()
        .key("hover-thumb")
        .w_full()
        .h(HOVER_IMAGE_H)
        .corners([15.0, 15.0, 0.0, 0.0])
        .fill(Color::srgb(0x08090d));
    if ready {
        image = image.native_surface(&s.thumb_surface, SurfaceFit::Fill);
    } else {
        image = image.center().child(
            col()
                .items_center()
                .gap(6.0)
                .child(icon(&icons::LOADER, 20.0).color(white(0.55)))
                .child(text("Loading preview…").font(TINY).color(white(0.5))),
        );
    }

    let footer = col()
        .key("hover-info")
        .w_full()
        .h(HOVER_FOOTER_H)
        .px(12.0)
        .justify_center()
        .gap(1.0)
        .child(
            text(ellipsize(&title, 30))
                .font(ROW_LABEL)
                .color(Color::WHITE),
        )
        .child(text(subtitle).font(TINY).color(white(0.55)));

    Some(
        col()
            .key("hover-preview")
            .absolute(x, y)
            .w(HOVER_CARD_W)
            .radius(16.0)
            .fill(glass())
            .border(1.0, white(0.14))
            .shadow(16.0, 34.0, black(0.55))
            .child(image)
            .child(footer),
    )
}

fn volume_slider(s: &State) -> El {
    let vol = (s.volume / 100.0).clamp(0.0, 1.0) as f32;
    let travel = VOL_W - KNOB;
    let fill_color = if s.muted { white(0.35) } else { white(0.90) };
    el().key("volume")
        .role("slider")
        .label("Volume")
        .range_value(s.volume, 0.0, 100.0)
        .range_step(VOLUME_STEP)
        .a11y_value(format!("{:.0}%", s.volume))
        .size(VOL_W, VOL_H)
        .on_step(|s: &mut State, steps: i32, _| {
            s.set_volume(s.volume + steps as f64 * VOLUME_STEP);
        })
        .on_set_value(|s: &mut State, value: f64, _| s.set_volume(value))
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            let w = d.w.max(KNOB * 2.0);
            let travel = w - KNOB;
            let frac = ((d.x - KNOB * 0.5) / travel).clamp(0.0, 1.0) as f64;
            s.set_volume(frac * 100.0);
            tx.instant();
        })
        .child(
            el().key("volume-track")
                .size(VOL_W, TRACK_H)
                .absolute(0.0, (VOL_H - TRACK_H) / 2.0)
                .radius(TRACK_H / 2.0)
                .fill(white(0.22))
                .a11y_hidden(),
        )
        .child(
            el().key("volume-fill")
                .size(KNOB * 0.5 + vol * travel, TRACK_H)
                .absolute(0.0, (VOL_H - TRACK_H) / 2.0)
                .radius(TRACK_H / 2.0)
                .fill(fill_color)
                .a11y_hidden(),
        )
        .child(
            el().key("volume-knob")
                .size(KNOB, KNOB)
                .absolute(vol * travel, (VOL_H - KNOB) / 2.0)
                .radius(KNOB / 2.0)
                .fill(Color::WHITE)
                .a11y_hidden(),
        )
}

fn center_status(s: &State) -> String {
    let base = if s.eof {
        "Finished".to_string()
    } else if s.buffering {
        "Buffering…".to_string()
    } else if s.idle {
        String::new()
    } else if s.duration > 0.0 {
        let remaining = (s.duration - s.time).max(0.0);
        if remaining > 0.5 {
            ends_at(remaining)
        } else {
            "Ended".into()
        }
    } else if s.pending_open {
        "Starting playback".into()
    } else if s.paused {
        "Paused".into()
    } else {
        String::new()
    };
    if let Some(idx) = chapter_index_at(&s.chapters, s.time) {
        let title = ellipsize(s.chapters[idx].title.trim(), 24);
        if !title.is_empty() {
            return if base.is_empty() {
                title
            } else {
                format!("{title}  ·  {base}")
            };
        }
    }
    base
}

fn bottom_bar(s: &State, accent: Color, fullscreen: bool) -> El {
    let has_media = !s.idle;
    let playing_now = !s.paused && !s.eof && !s.idle;
    let play_icon = if playing_now {
        &icons::PAUSE_SOLID
    } else {
        &icons::PLAY_SOLID
    };
    let play_label = if s.idle {
        "Open a media file"
    } else if s.paused || s.eof {
        "Play"
    } else {
        "Pause"
    };
    let play = el()
        .key("play")
        .role("button")
        .label(play_label)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(46.0, 46.0)
        .center()
        .radius(23.0)
        .fill(Color::TRANSPARENT)
        .hover(white(0.12))
        .press(white(0.20))
        .child(icon(play_icon, 30.0).color(if has_media { Color::WHITE } else { white(0.55) }))
        .on_press(|s: &mut State, tx: &mut Tx| {
            if s.idle {
                open_dialog(s, tx);
            } else {
                s.toggle_play();
            }
        });

    let back = icon_button(
        "back-10",
        &icons::REPLAY_10,
        "Back 10 seconds",
        false,
        false,
        23.0,
        accent,
    )
    .on_press(|s: &mut State| s.nudge(-SEEK_STEP));
    let forward = icon_button(
        "forward-10",
        &icons::FORWARD_10,
        "Forward 10 seconds",
        false,
        false,
        23.0,
        accent,
    )
    .on_press(|s: &mut State| s.nudge(SEEK_STEP));

    let vol_icon = if s.muted || s.volume <= 0.0 {
        &icons::VOLUME_X
    } else if s.volume < 50.0 {
        &icons::VOLUME_1
    } else {
        &icons::VOLUME_2
    };
    let vol_btn = icon_button(
        "volume-btn",
        vol_icon,
        if s.muted { "Unmute" } else { "Mute" },
        false,
        false,
        21.0,
        accent,
    )
    .on_press(|s: &mut State| s.toggle_mute());

    let mut left = row()
        .key("transport-left")
        .items_center()
        .gap(2.0)
        .child(play);
    if s.playlist.len() > 1 {
        let prev_btn = icon_button(
            "prev-item",
            &icons::SKIP_BACK,
            "Previous in playlist (B)",
            false,
            false,
            18.0,
            accent,
        )
        .on_press(|s: &mut State| s.playlist_prev());
        let next_btn = icon_button(
            "next-item",
            &icons::SKIP_FORWARD,
            "Next in playlist (N)",
            false,
            false,
            18.0,
            accent,
        )
        .on_press(|s: &mut State| s.playlist_next());
        left = left.child(prev_btn).child(next_btn);
    }
    let left = left
        .child(back)
        .child(forward)
        .child(vol_btn)
        .child(volume_slider(s));

    let center_text = center_status(s);
    let center = row()
        .key("transport-center")
        .grow(1.0)
        .justify_center()
        .items_center()
        .child(text(center_text).font(BODY_S).color(white(0.82)));

    let loop_btn = icon_button(
        "loop",
        &icons::REPEAT,
        if s.loop_file {
            "Loop file: on"
        } else {
            "Loop file: off"
        },
        s.loop_file,
        false,
        20.0,
        accent,
    )
    .on_press(|s: &mut State| s.toggle_loop());

    let chapters_btn = (!s.chapters.is_empty()).then(|| {
        icon_button(
            "chapters",
            &icons::LIST,
            "Chapters",
            s.panel == Panel::Chapters,
            true,
            21.0,
            accent,
        )
        .on_press(|s: &mut State| s.panel = toggle_panel(s.panel, Panel::Chapters))
    });

    let cap_btn = icon_button(
        "captions",
        &icons::CAPTIONS,
        "Audio and subtitles",
        s.panel == Panel::Audio,
        true,
        21.0,
        accent,
    )
    .on_press(|s: &mut State| s.panel = toggle_panel(s.panel, Panel::Audio));

    let speed_btn = icon_button(
        "speed",
        &icons::GAUGE,
        "Playback speed",
        s.panel == Panel::Speed,
        true,
        21.0,
        accent,
    )
    .on_press(|s: &mut State| s.panel = toggle_panel(s.panel, Panel::Speed));

    let settings_btn = icon_button(
        "settings",
        &icons::SLIDERS,
        "Settings",
        s.panel == Panel::Settings,
        true,
        21.0,
        accent,
    )
    .on_press(|s: &mut State| s.panel = toggle_panel(s.panel, Panel::Settings));

    let full_btn = icon_button(
        "fullscreen",
        if fullscreen {
            &icons::MINIMIZE
        } else {
            &icons::MAXIMIZE
        },
        if fullscreen {
            "Exit fullscreen"
        } else {
            "Fullscreen"
        },
        false,
        false,
        20.0,
        accent,
    )
    .on_press(|_s: &mut State, tx: &mut Tx| tx.toggle_full_screen());

    let mut right = row()
        .key("transport-right")
        .items_center()
        .gap(4.0)
        .child(loop_btn);
    if let Some(chapters) = chapters_btn {
        right = right.child(chapters);
    }
    let right = right
        .child(cap_btn)
        .child(speed_btn)
        .child(settings_btn)
        .child(full_btn);

    let controls = row()
        .key("transport")
        .w_full()
        .items_center()
        .gap(8.0)
        .child(left)
        .child(center)
        .child(right);

    col()
        .key("bottom-bar")
        .pin(Some(0.0), None, Some(0.0), Some(0.0))
        .gap(2.0)
        .px(26.0)
        .pt(104.0)
        .pb(16.0)
        .linear_gradient(
            std::f32::consts::PI,
            [
                (0.0, black(0.0)),
                (0.42, black(0.38)),
                (0.74, black(0.82)),
                (1.0, black(0.96)),
            ],
        )
        .on_press(|_s: &mut State| {})
        .child(scrub_bar(s, accent))
        .child(controls)
}

// ---------------------------------------------------------------------------------------------
// Popover panels
// ---------------------------------------------------------------------------------------------

fn panel_shell(key: &str, width: f32) -> El {
    col()
        .key(key)
        .pin(None, None, Some(PANEL_RIGHT), Some(PANEL_BOTTOM))
        .w(width)
        .gap(6.0)
        .px(18.0)
        .pt(14.0)
        .pb(14.0)
        .radius(PANEL_RADIUS)
        .fill(glass())
        .border(1.0, white(0.10))
        .shadow(14.0, 30.0, black(0.48))
        .on_press(|_s: &mut State| {})
}

fn close_btn() -> El {
    el().key("panel-close")
        .role("button")
        .label("Close panel")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(30.0, 30.0)
        .center()
        .radius(15.0)
        .fill(white(0.10))
        .hover(white(0.18))
        .press(white(0.26))
        .child(icon(&icons::X, 15.0).color(Color::WHITE))
        .on_press(|s: &mut State| s.panel = Panel::None)
}

fn panel_header(title: &'static str) -> El {
    row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(text(title).font(PANEL_TITLE).color(Color::WHITE).grow(1.0))
        .child(close_btn())
}

fn speed_panel(s: &State) -> El {
    let current = s.speed;
    let mut seg = row()
        .key("speed-seg")
        .w_full()
        .items_center()
        .gap(2.0)
        .padding(4.0)
        .radius(999.0)
        .fill(white(0.08));

    for &v in SPEEDS.iter() {
        let selected = (current - v).abs() < 0.005;
        let label = fmt_speed(v);
        let b = el()
            .key(format!("speed-opt-{v}"))
            .role("button")
            .label(format!("{} speed", fmt_speed(v)))
            .checked(selected)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .grow(1.0)
            .h(32.0)
            .center()
            .radius(999.0)
            .fill(if selected {
                Color::WHITE
            } else {
                Color::TRANSPARENT
            })
            .hover(if selected { white(0.92) } else { white(0.10) })
            .press(if selected { white(0.82) } else { white(0.18) })
            .child(
                text(label)
                    .font(ROW_LABEL)
                    .color(if selected { DARK_INK } else { white(0.86) }),
            )
            .on_press(move |s: &mut State| s.set_speed(v));
        seg = seg.child(b);
    }

    let caption = if (current - 1.0).abs() < 0.005 {
        "Normal speed"
    } else if current < 1.0 {
        "Slower than normal"
    } else {
        "Faster than normal"
    };

    panel_shell("speed-panel", PANEL_W_SPEED)
        .child(panel_header("Playback speed"))
        .child(
            col()
                .w_full()
                .items_center()
                .gap(2.0)
                .pt(6.0)
                .pb(4.0)
                .child(
                    text(fmt_speed(current))
                        .font(BIG_NUMBER)
                        .color(Color::WHITE),
                )
                .child(text(caption).font(BODY_S).color(white(0.6))),
        )
        .child(seg)
}

fn toggle_switch(on: bool, accent: Color) -> El {
    let knob = el()
        .size(15.0, 15.0)
        .radius(7.5)
        .fill(Color::WHITE)
        .shadow(0.0, 3.0, black(0.35));
    let mut tr = row()
        .size(38.0, 22.0)
        .radius(11.0)
        .px(3.5)
        .items_center()
        .fill(if on { accent } else { white(0.14) });
    tr = if on {
        tr.justify_end()
    } else {
        tr.justify_start()
    };
    tr.child(knob)
}

fn section_label(glyph: &'static Icon, title: &'static str) -> El {
    row()
        .w_full()
        .items_center()
        .gap(7.0)
        .px(2.0)
        .child(icon(glyph, 15.0).color(white(0.85)))
        .child(text(title).font(META).color(white(0.85)))
}

fn track_row(key: String, label: String, selected: bool, pick: Option<Pick>) -> El {
    let mut r = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .checked(selected)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .items_center()
        .gap(8.0)
        .px(11.0)
        .py(9.0)
        .radius(12.0)
        .fill(if selected {
            white(0.11)
        } else {
            Color::TRANSPARENT
        })
        .hover(if selected { white(0.14) } else { white(0.07) })
        .press(white(0.16))
        .child(
            text(label)
                .font(ROW_LABEL)
                .color(if selected { Color::WHITE } else { white(0.82) })
                .grow(1.0),
        );
    if selected {
        r = r.child(
            el().size(22.0, 22.0)
                .radius(11.0)
                .fill(Color::WHITE)
                .center()
                .child(icon(&icons::CHECK, 13.0).color(DARK_INK)),
        );
    } else {
        r = r.child(el().size(22.0, 22.0));
    }
    if let Some(p) = pick {
        r = r.on_press(move |s: &mut State| match p {
            Pick::Audio(id) => s.select_audio(id),
            Pick::Sub(id) => s.select_sub(id),
        });
    }
    r
}

fn sub_action_row(
    key: &'static str,
    glyph: &'static Icon,
    title: &'static str,
    caption: &'static str,
    detail: String,
    a11y: &'static str,
) -> El {
    let mut txt = col().gap(1.0).grow(1.0).child(
        text(title)
            .font(if caption.is_empty() { BODY_M } else { BODY_S })
            .color(Color::WHITE),
    );
    if !caption.is_empty() {
        txt = txt.child(text(caption).font(TINY).color(white(0.5)));
    }
    let mut r = row()
        .key(key)
        .role("button")
        .label(a11y)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .items_center()
        .gap(9.0)
        .px(9.0)
        .py(8.0)
        .radius(10.0)
        .fill(Color::TRANSPARENT)
        .hover(white(0.07))
        .press(white(0.12))
        .child(icon(glyph, 16.0).color(white(0.85)))
        .child(txt);
    if !detail.is_empty() {
        r = r.child(text(detail).font(BODY_S).color(white(0.52)));
    }
    r
}

fn audio_panel(s: &State, accent: Color) -> El {
    let mut audio_list = col().key("audio-list").w_full().gap(4.0);
    if s.audio_tracks.is_empty() {
        audio_list = audio_list.child(track_row(
            "track-audio-default".into(),
            "Original".into(),
            true,
            None,
        ));
    } else {
        for (i, tr) in s.audio_tracks.iter().enumerate() {
            audio_list = audio_list.child(track_row(
                format!("track-audio-{i}"),
                tr.label.clone(),
                tr.selected,
                Some(Pick::Audio(tr.id)),
            ));
        }
    }

    let sub_selected = s.sub_tracks.iter().any(|t| t.selected);
    let mut sub_list = col().key("sub-list").w_full().gap(4.0);
    for (i, tr) in s.sub_tracks.iter().enumerate() {
        sub_list = sub_list.child(track_row(
            format!("track-sub-{i}"),
            tr.label.clone(),
            tr.selected,
            Some(Pick::Sub(Some(tr.id))),
        ));
    }
    sub_list = sub_list.child(track_row(
        "track-sub-off".into(),
        "Off".into(),
        !sub_selected,
        Some(Pick::Sub(None)),
    ));

    let auto_hint = if sub_selected {
        "Keep subtitles in sync with playback."
    } else {
        "Select a subtitle track first."
    };
    let auto_row = row()
        .key("auto-sync")
        .role("button")
        .label("Auto-sync subtitles")
        .checked(s.auto_sync)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .items_center()
        .gap(8.0)
        .px(11.0)
        .py(9.0)
        .radius(12.0)
        .fill(white(0.07))
        .hover(white(0.10))
        .press(white(0.14))
        .child(
            col()
                .gap(1.0)
                .grow(1.0)
                .child(text("Auto-sync").font(ROW_LABEL).color(Color::WHITE))
                .child(text(auto_hint).font(TINY).color(white(0.5))),
        )
        .child(toggle_switch(s.auto_sync, accent))
        .on_press(|s: &mut State| s.toggle_auto_sync());

    let left = col()
        .key("audio-col")
        .grow(1.0)
        .gap(8.0)
        .child(section_label(&icons::AUDIO_LINES, "Audio"))
        .child(audio_list);

    let style_row = sub_action_row(
        "sub-style",
        &icons::TYPE_ICON,
        "Style and timing",
        "",
        format!("{:.0}%", s.sub_scale * 100.0),
        "Subtitle style and timing",
    )
    .on_press(|s: &mut State| s.cycle_sub_scale());

    let upload_row = sub_action_row(
        "sub-upload",
        &icons::UPLOAD,
        "Upload a file",
        ".srt, .vtt or .ass",
        String::new(),
        "Load a subtitle file",
    )
    .on_press(|_s: &mut State, tx: &mut Tx| open_subtitle_dialog(tx));

    let subs_note = if s.sub_tracks.is_empty() {
        "No subtitle tracks found"
    } else {
        "Choose a track or load a file"
    };

    let right = col()
        .key("subs-col")
        .grow(1.0)
        .gap(8.0)
        .child(section_label(&icons::CAPTIONS, "Subtitles"))
        .child(auto_row)
        .child(sub_list)
        .child(
            row()
                .key("subs-note")
                .w_full()
                .items_center()
                .gap(6.0)
                .px(4.0)
                .py(2.0)
                .child(icon(&icons::LOADER, 13.0).color(white(0.45)))
                .child(text(subs_note).font(TINY).color(white(0.45))),
        )
        .child(el().key("subs-divider").w_full().h(1.0).fill(white(0.08)))
        .child(style_row)
        .child(upload_row);

    panel_shell("audio-panel", PANEL_W_AUDIO)
        .child(panel_header("Audio and subtitles"))
        .child(
            row()
                .key("audio-cols")
                .w_full()
                .items_start()
                .gap(16.0)
                .child(left)
                .child(right),
        )
}

fn menu_row(
    key: &str,
    glyph: &'static Icon,
    label: &'static str,
    detail: String,
    a11y: &'static str,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(a11y)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .items_center()
        .gap(12.0)
        .px(10.0)
        .py(7.0)
        .radius(12.0)
        .fill(Color::TRANSPARENT)
        .hover(white(0.07))
        .press(white(0.12))
        .child(icon(glyph, 18.0).color(white(0.88)))
        .child(text(label).font(ROW_LABEL).color(Color::WHITE).grow(1.0))
        .child(text(detail).font(BODY_S).color(white(0.52)))
        .child(icon(&icons::CHEVRON_RIGHT, 15.0).color(white(0.36)))
}

fn settings_panel(s: &State, accent: Color, fullscreen: bool) -> El {
    let audio_detail = s
        .audio_tracks
        .iter()
        .find(|t| t.selected)
        .map(|t| t.label.clone())
        .unwrap_or_else(|| "Original".into());
    let sub_detail = s
        .sub_tracks
        .iter()
        .find(|t| t.selected)
        .map(|t| t.label.clone())
        .unwrap_or_else(|| "Off".into());
    let res = source_resolution(s.video_w, s.video_h);
    let raw_title = pretty_title(&s.title);
    let title = if s.idle || raw_title.is_empty() {
        "No media".to_string()
    } else {
        ellipsize(&raw_title, 24)
    };
    let renderer = mode_label(s.render_mode.load(Ordering::Relaxed));
    let renderer_line = if s.preview {
        "mpv".to_string()
    } else if s.idle {
        format!("mpv · {renderer}")
    } else {
        format!("mpv · {res} · {renderer}")
    };

    let profile = row()
        .key("profile")
        .role("button")
        .label("Open a different file")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .items_center()
        .gap(11.0)
        .padding(7.0)
        .radius(15.0)
        .fill(white(0.05))
        .hover(white(0.09))
        .press(white(0.13))
        .border(1.0, white(0.06))
        .child(
            el().size(44.0, 44.0)
                .radius(11.0)
                .fill(Color::srgb(0x151a2c))
                .radial_gradient(
                    [0.28, 0.22],
                    44.0,
                    [
                        (0.0, accent.alpha(0.95)),
                        (0.55, Color::srgb(0x3d2f78).alpha(0.9)),
                        (1.0, Color::srgb(0x0d0e15).alpha(0.0)),
                    ],
                )
                .center()
                .child(icon(&icons::FILM, 20.0).color(white(0.92))),
        )
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .child(text(title).font(ROW_LABEL).color(Color::WHITE))
                .child(
                    row()
                        .items_center()
                        .gap(5.0)
                        .child(icon(&icons::LAYERS, 12.0).color(white(0.5)))
                        .child(text(renderer_line).font(TINY).color(white(0.52))),
                ),
        )
        .child(icon(&icons::CHEVRON_RIGHT, 16.0).color(white(0.4)))
        .on_press(|s: &mut State, tx: &mut Tx| open_dialog(s, tx));

    let quality = menu_row(
        "set-quality",
        &icons::MONITOR,
        "Quality",
        quality_label(s.quality).to_string(),
        "Render quality",
    )
    .on_press(|s: &mut State| s.cycle_quality());

    let audio = menu_row(
        "set-audio",
        &icons::CAPTIONS,
        "Audio and subtitles",
        format!("{audio_detail} · {sub_detail}"),
        "Audio and subtitles",
    )
    .on_press(|s: &mut State| s.panel = Panel::Audio);

    let speed = menu_row(
        "set-speed",
        &icons::GAUGE,
        "Playback speed",
        fmt_speed(s.speed),
        "Playback speed",
    )
    .on_press(|s: &mut State| s.panel = Panel::Speed);

    let picture = menu_row(
        "set-picture",
        &icons::IMAGE,
        "Picture",
        fit_label(s.fit_mode).to_string(),
        "Picture fit mode",
    )
    .on_press(|s: &mut State| s.cycle_fit());

    let sound_detail = if s.muted {
        "Muted".to_string()
    } else {
        format!("{:.0}%", s.volume)
    };
    let sound = menu_row(
        "set-sound",
        &icons::VOLUME_2,
        "Sound",
        sound_detail,
        "Sound volume and mute",
    )
    .on_press(|s: &mut State| s.toggle_mute());

    let playback = menu_row(
        "set-playback",
        &icons::CLOCK,
        "Playback",
        if s.loop_file { "Loop on" } else { "Loop off" }.to_string(),
        "Loop playback",
    )
    .on_press(|s: &mut State| s.toggle_loop());

    let window = menu_row(
        "set-window",
        if fullscreen {
            &icons::MINIMIZE
        } else {
            &icons::MAXIMIZE
        },
        "Window",
        if fullscreen { "Fullscreen" } else { "Windowed" }.to_string(),
        "Toggle fullscreen",
    )
    .on_press(|_s: &mut State, tx: &mut Tx| tx.toggle_full_screen());

    let open = menu_row(
        "set-open",
        &icons::FOLDER_OPEN,
        "Open media",
        "Browse".to_string(),
        "Open a media file",
    )
    .on_press(|s: &mut State, tx: &mut Tx| open_dialog(s, tx));

    panel_shell("settings-panel", PANEL_W_SETTINGS)
        .child(panel_header("Settings"))
        .child(profile)
        .child(quality)
        .child(audio)
        .child(speed)
        .child(
            el().key("settings-divider")
                .w_full()
                .h(1.0)
                .fill(white(0.08)),
        )
        .child(picture)
        .child(sound)
        .child(playback)
        .child(window)
        .child(open)
}

fn chapters_panel(s: &State, accent: Color) -> El {
    let current = chapter_index_at(&s.chapters, s.time);
    let mut list = col().key("chapter-list").w_full().gap(3.0);
    for (i, ch) in s.chapters.iter().enumerate() {
        let selected = current == Some(i);
        let row = row()
            .key(format!("chapter-{i}"))
            .role("button")
            .label(format!("Chapter {}: {}", i + 1, ch.title))
            .checked(selected)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .w_full()
            .items_center()
            .gap(10.0)
            .px(10.0)
            .py(8.0)
            .radius(11.0)
            .fill(if selected {
                white(0.12)
            } else {
                Color::TRANSPARENT
            })
            .hover(if selected { white(0.15) } else { white(0.07) })
            .press(white(0.16))
            .child(
                text(format!("{:02}", i + 1))
                    .w(22.0)
                    .font(TINY)
                    .color(if selected { accent } else { white(0.45) }),
            )
            .child(
                col()
                    .gap(1.0)
                    .grow(1.0)
                    .child(
                        text(ellipsize(ch.title.trim(), 32))
                            .font(ROW_LABEL)
                            .color(if selected { Color::WHITE } else { white(0.84) }),
                    )
                    .child(text(fmt_time(ch.time)).font(TINY).color(white(0.45))),
            );
        let row = if selected {
            row.child(icon(&icons::CHECK, 14.0).color(accent))
        } else {
            row
        };
        let row = row.on_press(move |s: &mut State| {
            if let Some(ch) = s.chapters.get(i) {
                let t = ch.time;
                s.seek(t, false);
                s.time = t;
                s.eof = false;
            }
        });
        list = list.child(row);
    }
    let list_h = (s.chapters.len() as f32 * 50.0).clamp(64.0, 300.0);
    panel_shell("chapters-panel", PANEL_W_CHAPTERS)
        .child(panel_header("Chapters"))
        .child(
            text(format!(
                "{} chapters · click to jump · PageUp / PageDown",
                s.chapters.len()
            ))
            .font(TINY)
            .color(white(0.52)),
        )
        .child(
            col()
                .key("chapters-scroll")
                .w_full()
                .h(list_h)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
}

fn playlist_toggle(
    key: &str,
    glyph: &'static Icon,
    caption: &'static str,
    a11y: &'static str,
    active: bool,
    accent: Color,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(a11y)
        .checked(active)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .items_center()
        .gap(7.0)
        .px(11.0)
        .py(7.0)
        .radius(10.0)
        .fill(if active {
            accent.alpha(0.18)
        } else {
            white(0.06)
        })
        .border(
            1.0,
            if active {
                accent.alpha(0.55)
            } else {
                white(0.10)
            },
        )
        .hover(if active {
            accent.alpha(0.26)
        } else {
            white(0.12)
        })
        .press(white(0.18))
        .child(icon(glyph, 14.0).color(if active { accent } else { white(0.78) }))
        .child(
            text(caption)
                .font(TINY)
                .color(if active { Color::WHITE } else { white(0.72) }),
        )
}

fn playlist_panel(s: &State, accent: Color) -> El {
    let mut list = col().key("playlist-list").w_full().gap(3.0);
    if s.playlist.is_empty() {
        list = list.child(
            text("The queue is empty. Open files or drop several videos to build a playlist.")
                .font(BODY_S)
                .color(white(0.55))
                .wrap(),
        );
    }
    for (i, target) in s.playlist.iter().enumerate() {
        let selected = i == s.playlist_index;
        let title = target_display_name(target);
        let detail = if looks_like_url(target) {
            "Stream".to_string()
        } else {
            let ext = file_ext_of(target);
            if ext.is_empty() {
                "Media".to_string()
            } else {
                ext
            }
        };
        let row = row()
            .key(format!("playlist-{i}"))
            .role("button")
            .label(format!("Playlist item {}: {}", i + 1, title))
            .checked(selected)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .w_full()
            .items_center()
            .gap(10.0)
            .px(10.0)
            .py(8.0)
            .radius(11.0)
            .fill(if selected {
                white(0.12)
            } else {
                Color::TRANSPARENT
            })
            .hover(if selected { white(0.15) } else { white(0.07) })
            .press(white(0.16))
            .child(
                text(format!("{:02}", i + 1))
                    .w(22.0)
                    .font(TINY)
                    .color(if selected { accent } else { white(0.45) }),
            )
            .child(
                col()
                    .gap(1.0)
                    .grow(1.0)
                    .child(
                        text(ellipsize(&title, 36))
                            .font(ROW_LABEL)
                            .color(if selected { Color::WHITE } else { white(0.84) }),
                    )
                    .child(text(detail).font(TINY).color(white(0.45))),
            );
        let row = if selected {
            row.child(icon(&icons::PLAY_SOLID, 12.0).color(accent))
        } else {
            row
        };
        let row = row.on_press(move |s: &mut State| s.play_playlist_index(i));
        list = list.child(row);
    }
    let list_h = (s.playlist.len() as f32 * 52.0).clamp(64.0, 320.0);
    let position = if s.playlist.is_empty() {
        "0 items".to_string()
    } else {
        format!(
            "{} items · playing {} of {}",
            s.playlist.len(),
            s.playlist_index + 1,
            s.playlist.len()
        )
    };
    panel_shell("playlist-panel", PANEL_W_PLAYLIST)
        .child(panel_header("Playlist"))
        .child(
            text(format!("{position} · click to play · N next · B previous"))
                .font(TINY)
                .color(white(0.52)),
        )
        .child(
            row()
                .key("playlist-modes")
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    playlist_toggle(
                        "playlist-shuffle",
                        &icons::SHUFFLE,
                        "Shuffle",
                        "Shuffle playlist (X)",
                        s.shuffle,
                        accent,
                    )
                    .on_press(|s: &mut State| s.toggle_shuffle()),
                )
                .child(
                    playlist_toggle(
                        "playlist-repeat",
                        &icons::REPEAT,
                        "Repeat",
                        "Repeat playlist (R)",
                        s.repeat_all,
                        accent,
                    )
                    .on_press(|s: &mut State| s.toggle_repeat_all()),
                ),
        )
        .child(
            col()
                .key("playlist-scroll")
                .w_full()
                .h(list_h)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
}

fn shortcut_row(keys: &[&'static str], label: &'static str) -> El {
    let mut keys_row = row().items_center().gap(4.0);
    for (i, key) in keys.iter().enumerate() {
        if i > 0 {
            keys_row = keys_row.child(text("/").font(TINY).color(white(0.28)));
        }
        keys_row = keys_row.child(keycap(key));
    }
    row()
        .w_full()
        .items_center()
        .gap(8.0)
        .py(3.0)
        .child(keys_row.w(112.0))
        .child(text(label).font(BODY_S).color(white(0.80)).grow(1.0))
}

fn shortcuts_panel(accent: Color) -> El {
    let left = col()
        .key("shortcuts-playback")
        .grow(1.0)
        .gap(2.0)
        .child(section_label(&icons::PLAY_SOLID, "Playback"))
        .child(shortcut_row(&["Space"], "Play / pause"))
        .child(shortcut_row(&["←", "→"], "Seek ∓10 seconds"))
        .child(shortcut_row(&["↑", "↓"], "Volume ±5%"))
        .child(shortcut_row(&["<", ">"], "Speed down / up"))
        .child(shortcut_row(&["S"], "Cycle playback speed"))
        .child(shortcut_row(&["M"], "Mute / unmute"))
        .child(shortcut_row(&["L"], "Toggle loop"))
        .child(shortcut_row(&["N", "B"], "Next / previous in playlist"))
        .child(shortcut_row(&["R", "X"], "Repeat / shuffle playlist"))
        .child(shortcut_row(&["0"], "Jump to start"))
        .child(shortcut_row(&[",", "."], "Previous / next frame"))
        .child(shortcut_row(&["PgUp", "PgDn"], "Previous / next chapter"));

    let right = col()
        .key("shortcuts-media")
        .grow(1.0)
        .gap(2.0)
        .child(section_label(&icons::KEYBOARD, "Interface & media"))
        .child(shortcut_row(&["C"], "Audio & subtitles"))
        .child(shortcut_row(&["F"], "Toggle fullscreen"))
        .child(shortcut_row(&["?"], "Keyboard shortcuts"))
        .child(shortcut_row(&["Esc"], "Close panel / fullscreen"))
        .child(shortcut_row(&["O", "Ctrl+O"], "Open media file"))
        .child(shortcut_row(&["U", "Ctrl+U"], "Paste streaming link"))
        .child(shortcut_row(&["P", "Ctrl+P"], "Save screenshot"))
        .child(
            col()
                .key("shortcuts-tip")
                .w_full()
                .gap(4.0)
                .mt(8.0)
                .padding(10.0)
                .radius(12.0)
                .fill(accent.alpha(0.10))
                .border(1.0, accent.alpha(0.22))
                .child(
                    text("Hover the timeline")
                        .font(ROW_LABEL)
                        .color(Color::WHITE),
                )
                .child(
                    text("Preview frames and chapter titles appear above the scrub bar.")
                        .font(TINY)
                        .color(white(0.62))
                        .wrap(),
                ),
        );

    panel_shell("shortcuts-panel", PANEL_W_SHORTCUTS)
        .child(panel_header("Keyboard shortcuts"))
        .child(
            text("Press ? anytime to toggle this panel · Esc to close")
                .font(TINY)
                .color(white(0.52)),
        )
        .child(
            el().key("shortcuts-divider")
                .w_full()
                .h(1.0)
                .fill(white(0.08)),
        )
        .child(
            row()
                .key("shortcuts-cols")
                .w_full()
                .items_start()
                .gap(22.0)
                .child(left)
                .child(right),
        )
}

fn panel(s: &State, accent: Color, fullscreen: bool) -> Option<El> {
    match s.panel {
        Panel::None => None,
        Panel::Speed => Some(speed_panel(s)),
        Panel::Audio => Some(audio_panel(s, accent)),
        Panel::Chapters => Some(chapters_panel(s, accent)),
        Panel::Playlist => Some(playlist_panel(s, accent)),
        Panel::Settings => Some(settings_panel(s, accent, fullscreen)),
        Panel::Shortcuts => Some(shortcuts_panel(accent)),
    }
}

// ---------------------------------------------------------------------------------------------
// Backdrops, landing, splash, audio-only view
// ---------------------------------------------------------------------------------------------

/// Full-window ambient backdrop: a dark base with two soft radial glows and a bottom scrim.
fn backdrop(key: &str, accent: Color, warm: bool) -> El {
    let (base, glow_a, glow_b, radius_a, radius_b) = if warm {
        (
            Color::srgb(0x0b0809),
            Color::srgb(0xd0874a).alpha(0.50),
            Color::srgb(0x3a49c8).alpha(0.32),
            560.0,
            600.0,
        )
    } else {
        (
            Color::srgb(0x07080d),
            accent.alpha(0.42),
            Color::srgb(0xc17a3a).alpha(0.26),
            620.0,
            520.0,
        )
    };
    el().key(key)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(base)
        .child(
            el().key("glow-a")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(Color::TRANSPARENT)
                .radial_gradient(
                    [0.78, 0.10],
                    radius_a,
                    [
                        (0.0, glow_a),
                        (0.45, glow_a.alpha(glow_a.a * 0.32)),
                        (1.0, glow_a.alpha(0.0)),
                    ],
                ),
        )
        .child(
            el().key("glow-b")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(Color::TRANSPARENT)
                .radial_gradient(
                    [0.10, 0.96],
                    radius_b,
                    [
                        (0.0, glow_b),
                        (0.50, glow_b.alpha(glow_b.a * 0.30)),
                        (1.0, glow_b.alpha(0.0)),
                    ],
                ),
        )
        .child(
            el().key("scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(Color::TRANSPARENT)
                .linear_gradient(
                    std::f32::consts::PI,
                    [(0.0, black(0.10)), (0.45, black(0.16)), (1.0, black(0.66))],
                ),
        )
}

fn landing(s: &State, accent: Color) -> El {
    let mut hero = col()
        .key("landing-hero")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .gap(12.0)
        .px(28.0)
        .child(
            el().size(84.0, 84.0)
                .radius(28.0)
                .fill(white(0.06))
                .border(1.0, white(0.12))
                .center()
                .shadow(12.0, 28.0, black(0.40))
                .child(icon(&icons::UPLOAD, 34.0).color(Color::WHITE)),
        )
        .child(
            text("Drop a video to play")
                .font(HERO_TITLE)
                .color(Color::WHITE),
        )
        .child(
            text("mpv decodes the media · Rune draws the interface")
                .font(BODY_M)
                .color(white(0.58)),
        )
        .child(
            row()
                .pt(8.0)
                .gap(10.0)
                .items_center()
                .child(
                    primary_pill(
                        "open-hero",
                        &icons::FOLDER_OPEN,
                        "Open file",
                        "Open a media file",
                    )
                    .on_press(|s: &mut State, tx: &mut Tx| open_dialog(s, tx)),
                )
                .child(
                    ghost_pill(
                        "open-link-hero",
                        &icons::LINK,
                        "Paste link",
                        "Open a streaming URL from the clipboard",
                    )
                    .on_press(|_s: &mut State, tx: &mut Tx| open_url_from_clipboard(tx)),
                ),
        );

    if !s.recent.is_empty() {
        let mut recent_list = col().key("recent-list").w_full().gap(2.0);
        for (i, target) in s.recent.iter().take(RECENT_SHOWN).enumerate() {
            let title = target_display_name(target);
            let is_url = looks_like_url(target);
            let ext = if is_url {
                "Stream".to_string()
            } else {
                let ext = file_ext_of(target);
                if ext.is_empty() {
                    "Media".to_string()
                } else {
                    ext
                }
            };
            let saved = resume_time_in(&s.resume, target);
            let detail = if saved >= RESUME_MIN {
                format!("{ext} · Resume {}", fmt_time(saved))
            } else {
                ext
            };
            let target_owned = target.clone();
            let row = row()
                .key(format!("recent-{i}"))
                .role("button")
                .label(format!("Recent: {title}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .items_center()
                .gap(9.0)
                .px(9.0)
                .py(7.0)
                .radius(11.0)
                .fill(Color::TRANSPARENT)
                .hover(white(0.08))
                .press(white(0.14))
                .child(
                    icon(if is_url { &icons::LINK } else { &icons::CLOCK }, 15.0)
                        .color(white(0.55)),
                )
                .child(
                    text(ellipsize(&title, 34))
                        .font(ROW_LABEL)
                        .color(Color::WHITE)
                        .grow(1.0),
                )
                .child(text(detail).font(TINY).color(white(0.46)))
                .on_press(move |s: &mut State| s.open_targets(vec![target_owned.clone()]));
            recent_list = recent_list.child(row);
        }
        let recent_card = col()
            .key("recent-card")
            .w(460.0)
            .gap(2.0)
            .px(10.0)
            .py(10.0)
            .radius(18.0)
            .fill(glass())
            .border(1.0, white(0.10))
            .shadow(12.0, 26.0, black(0.35))
            .child(
                row()
                    .key("recent-head")
                    .w_full()
                    .items_center()
                    .gap(7.0)
                    .px(7.0)
                    .py(3.0)
                    .child(icon(&icons::CLOCK, 14.0).color(accent))
                    .child(text("Recent").font(META).color(white(0.80))),
            )
            .child(recent_list);
        hero = hero.child(recent_card);
    }

    let hints = row()
        .key("landing-hints")
        .pin(Some(0.0), None, Some(0.0), Some(24.0))
        .justify_center()
        .items_center()
        .gap(16.0)
        .child(hint_pair("Space", "Play / pause"))
        .child(hint_pair("← →", "Seek 10s"))
        .child(hint_pair("F", "Fullscreen"))
        .child(hint_pair("O", "Open"))
        .child(hint_pair("U", "Paste link"))
        .child(hint_pair("P", "Screenshot"));

    backdrop("landing-bg", accent, false)
        .on_press(|s: &mut State, tx: &mut Tx| open_dialog(s, tx))
        .child(hero)
        .child(hints)
}

fn cover_meta(s: &State, loading: bool) -> String {
    if !s.year.is_empty() {
        return s.year.clone();
    }
    let ext = file_ext_of(&s.title);
    if loading {
        return if ext.is_empty() {
            "Local media".to_string()
        } else {
            format!("{ext} · Local media")
        };
    }
    let res = source_resolution(s.video_w, s.video_h);
    if res != "—" && !ext.is_empty() {
        format!("{res} · {ext}")
    } else if res != "—" {
        res
    } else if !ext.is_empty() {
        format!("{ext} · Local media")
    } else {
        "Local media".to_string()
    }
}

/// Full-window cinematic cover over the paused frame or loading thumbnail. The frame/thumbnail
/// stays visible underneath a dark gradient; title, metadata and a resume/play button sit on top.
fn cover(s: &State, loading: bool) -> El {
    let title = ellipsize(&pretty_title(&s.title), 36);
    let mut meta = cover_meta(s, loading);
    if s.playlist.len() > 1 {
        meta = format!("{meta} · {} of {}", s.playlist_index + 1, s.playlist.len());
    }

    let play_button = el()
        .key("cover-play")
        .role("button")
        .label("Resume playback")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(40.0, 40.0)
        .fill(Color::TRANSPARENT)
        .child(icon(&icons::PLAY_SOLID, 40.0).color(white(0.95)))
        .on_press(|s: &mut State| s.toggle_play());

    let loading_button = el()
        .key("cover-play")
        .role("status")
        .label("Starting playback")
        .size(88.0, 88.0)
        .center()
        .radius(44.0)
        .fill(black(0.38))
        .border(1.0, white(0.16))
        .shadow(10.0, 26.0, black(0.45))
        .child(icon(&icons::PLAY_SOLID, 34.0).color(white(0.86)));

    let resume_actions = s.resume_prompt.map(|pos| {
        row()
            .key("cover-resume-actions")
            .items_center()
            .gap(10.0)
            .child(
                row()
                    .key("cover-resume")
                    .role("button")
                    .label(format!("Resume from {}", fmt_time(pos)))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .items_center()
                    .gap(8.0)
                    .px(20.0)
                    .py(11.0)
                    .radius(999.0)
                    .fill(Color::WHITE)
                    .hover(white(0.90))
                    .press(white(0.80))
                    .child(icon(&icons::PLAY_SOLID, 16.0).color(DARK_INK))
                    .child(
                        text(format!("Resume from {}", fmt_time(pos)))
                            .font(BTN_STYLE)
                            .color(DARK_INK),
                    )
                    .on_press(|s: &mut State| s.resume_from_prompt()),
            )
            .child(
                row()
                    .key("cover-start-over")
                    .role("button")
                    .label("Start over")
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .items_center()
                    .gap(8.0)
                    .px(18.0)
                    .py(11.0)
                    .radius(999.0)
                    .fill(white(0.10))
                    .hover(white(0.16))
                    .press(white(0.22))
                    .border(1.0, white(0.14))
                    .child(icon(&icons::ROTATE_CCW, 16.0).color(Color::WHITE))
                    .child(text("Start over").font(BTN_STYLE).color(Color::WHITE))
                    .on_press(|s: &mut State| s.start_over()),
            )
    });

    let mut info = col()
        .key("cover-info")
        .pin(Some(42.0), None, None, Some(40.0))
        .gap(4.0)
        .child(text(title).font(COVER_TITLE).color(Color::WHITE))
        .child(text(meta).font(BODY_M).color(white(0.72)));
    if loading {
        info = info.child(text("Starting playback").font(ROW_LABEL).color(white(0.86)));
    } else if let Some(actions) = resume_actions {
        info = info.child(el().key("cover-action").mt(12.0).child(actions));
    } else {
        info = info.child(el().key("cover-action").mt(12.0).child(play_button));
    }

    let scrim = el()
        .key("cover-scrim")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::TRANSPARENT)
        .linear_gradient(
            std::f32::consts::PI,
            [
                (0.0, black(0.22)),
                (0.32, black(0.30)),
                (0.58, black(0.66)),
                (0.82, black(0.93)),
                (1.0, black(0.98)),
            ],
        )
        .child(
            el().key("cover-warm")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(Color::TRANSPARENT)
                .radial_gradient(
                    [0.18, 0.86],
                    760.0,
                    [
                        (0.0, Color::srgb(0xc7773a).alpha(0.14)),
                        (0.55, Color::srgb(0xc7773a).alpha(0.05)),
                        (1.0, Color::srgb(0xc7773a).alpha(0.0)),
                    ],
                ),
        );

    if loading {
        let button_center = el()
            .key("cover-center")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .child(loading_button);
        scrim.child(info).child(button_center)
    } else {
        scrim.child(info)
    }
}

fn audio_stage(_s: &State, accent: Color) -> El {
    let art = el()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("audio-art")
                .size(210.0, 210.0)
                .radius(34.0)
                .fill(Color::srgb(0x17130f))
                .radial_gradient(
                    [0.30, 0.25],
                    180.0,
                    [
                        (0.0, Color::srgb(0xd99455).alpha(0.85)),
                        (0.45, Color::srgb(0x6b3d2a).alpha(0.75)),
                        (1.0, Color::srgb(0x0b0a0c).alpha(0.95)),
                    ],
                )
                .center()
                .shadow(16.0, 40.0, black(0.50))
                .border(1.0, white(0.10))
                .child(icon(&icons::MUSIC, 78.0).color(Color::WHITE)),
        );

    let _ = accent;
    backdrop("audio-bg", accent, true).child(art)
}

fn drop_overlay(accent: Color) -> El {
    el().key("drop-overlay")
        .pin(Some(14.0), Some(14.0), Some(14.0), Some(14.0))
        .radius(24.0)
        .fill(accent.alpha(0.12))
        .border(2.0, accent.alpha(0.85))
        .center()
        .child(
            col()
                .center()
                .gap(10.0)
                .child(icon(&icons::UPLOAD, 34.0).color(Color::WHITE))
                .child(text("Drop to play").font(DROP_TITLE).color(Color::WHITE)),
        )
}

fn toast(msg: &str) -> El {
    let positive = msg.starts_with("Resumed")
        || msg.starts_with("Saved")
        || msg.starts_with("Shuffle on")
        || msg.starts_with("Repeat playlist on");
    let tint = if positive {
        Color::srgb(0xd9a066)
    } else {
        ERROR_RED
    };
    row()
        .key("toast-wrap")
        .pin(Some(0.0), Some(122.0), Some(0.0), None)
        .justify_center()
        .child(
            row()
                .key("toast")
                .role("status")
                .items_center()
                .gap(8.0)
                .px(14.0)
                .py(8.0)
                .radius(999.0)
                .fill(black(0.78))
                .border(1.0, tint.alpha(0.35))
                .child(icon(if positive { &icons::CHECK } else { &icons::X }, 14.0).color(tint))
                .child(text(msg.to_string()).font(BODY_S).color(Color::WHITE)),
        )
}

// ---------------------------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------------------------

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let accent = ember();
    let fullscreen = cx.is_full_screen();
    let (vw, vh) = cx.window_size();
    let scale = cx.env().scale;
    if scale.is_finite() && scale > 0.0 && vw.is_finite() && vh.is_finite() && vw > 0.0 && vh > 0.0
    {
        let pw = (vw * scale).round().clamp(0.0, 16384.0) as u32;
        let ph = (vh * scale).round().clamp(0.0, 16384.0) as u32;
        s.targets.set_display(pw, ph, s.fit_mode);
    }
    let idle = s.idle && !s.pending_open;
    let loading = !idle && !s.has_video && s.pending_open;
    let audio_only = !idle && !s.has_video && !s.pending_open;
    let paused_cover = s.has_video && s.paused && !s.eof && s.panel == Panel::None;
    let cover_mode = loading || paused_cover;

    let mut root = el().key("root").w_full().h_full().fill(APP_BG);

    if cover_mode {
        root = root.child(backdrop("cover-bg", accent, true));
        if s.has_video || (loading && s.targets.has_frame()) {
            root = root.child(
                el().key("video")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .fill(Color::BLACK)
                    .native_surface(&s.surface, fit_of(s.fit_mode)),
            );
        }
        root = root.child(cover(s, loading));
    } else if s.has_video {
        root = root.child(
            el().key("video")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(Color::BLACK)
                .native_surface(&s.surface, fit_of(s.fit_mode))
                .on_press(|s: &mut State| s.toggle_play()),
        );
    } else if idle {
        root = root.child(landing(s, accent));
    } else {
        root = root.child(audio_stage(s, accent).on_press(|s: &mut State| s.toggle_play()));
    }

    if idle || cover_mode {
        // Landing and cover screens carry their own chrome.
    } else {
        root = root.child(top_bar(s, accent));
        root = root.child(bottom_bar(s, accent, fullscreen));
        if let Some(hover) = hover_preview(s, vw) {
            root = root.child(hover);
        }
        if let Some(p) = panel(s, accent, fullscreen) {
            root = root.child(p);
        }
    }

    if let Some(msg) = &s.status_msg {
        root = root.child(toast(msg));
    }
    if s.drag_over {
        root = root.child(drop_overlay(accent));
    }

    let _ = audio_only;
    root.on_drop_files(|s: &mut State, files: &[PathBuf], _: &mut Tx| {
        if files.is_empty() {
            return;
        }
        let targets: Vec<String> = files
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        s.open_targets(targets);
    })
    .on_drop_hover_within(|s: &mut State, over: bool, tx: &mut Tx| {
        if s.drag_over != over {
            s.drag_over = over;
            tx.instant();
        }
    })
}

// ---------------------------------------------------------------------------------------------
// Headless preview scenes (for `--scene playing --snap preview.png` and visual tests)
// ---------------------------------------------------------------------------------------------

fn demo_chapters() -> Vec<Chapter> {
    [
        (0.0, "Opening"),
        (420.0, "The Cyclops"),
        (1620.0, "Circe's Island"),
        (2580.0, "The Underworld"),
        (4020.0, "Sirens and Scylla"),
        (6030.0, "Calypso"),
        (8460.0, "Homecoming"),
    ]
    .into_iter()
    .map(|(time, title)| Chapter {
        time,
        title: title.to_string(),
    })
    .collect()
}

fn demo_tracks() -> (Vec<Track>, Vec<Track>) {
    (
        vec![Track {
            id: 1,
            label: "Original".into(),
            selected: true,
        }],
        vec![Track {
            id: 2,
            label: "English".into(),
            selected: false,
        }],
    )
}

fn scene_paused(s: &mut State) {
    use rune::native_surface::synthetic;
    s.preview = true;
    s.idle = false;
    s.paused = true;
    s.eof = false;
    s.buffering = false;
    s.pending_open = false;
    s.has_video = true;
    s.video_track = true;
    s.tracks_loaded = true;
    s.video_w = 1920;
    s.video_h = 1080;
    s.time = 8.0;
    s.duration = 10227.0;
    s.volume = 100.0;
    s.muted = false;
    s.speed = 1.0;
    s.loop_file = false;
    s.fit_mode = 0;
    s.quality = 0;
    s.auto_sync = false;
    s.sub_scale = 1.0;
    s.panel = Panel::None;
    s.title = "The Odyssey".into();
    s.year = "2026".into();
    let (a, subs) = demo_tracks();
    s.audio_tracks = a;
    s.sub_tracks = subs;
    s.chapters = demo_chapters();
    s.playlist = vec!["/home/theajmalrazaq/Videos/The Odyssey (2026).mkv".into()];
    s.playlist_index = 0;
    let _ = s.surface.push_bytes(synthetic(640, 360, 0), 1);
}

fn scene_playing(s: &mut State) {
    scene_paused(s);
    s.paused = false;
    s.time = 83.0;
    s.duration = 10227.0;
    s.volume = 72.0;
}

fn scene_speed(s: &mut State) {
    scene_paused(s);
    s.panel = Panel::Speed;
    s.speed = 1.0;
}

fn scene_audio(s: &mut State) {
    scene_paused(s);
    s.panel = Panel::Audio;
}

fn scene_settings(s: &mut State) {
    scene_paused(s);
    s.panel = Panel::Settings;
}

fn scene_chapters(s: &mut State) {
    scene_paused(s);
    s.panel = Panel::Chapters;
}

fn scene_playlist(s: &mut State) {
    scene_playing(s);
    s.playlist = vec![
        "/home/theajmalrazaq/Videos/The Odyssey (2026).mkv".into(),
        "/home/theajmalrazaq/Videos/Interstellar (2014).mp4".into(),
        "/home/theajmalrazaq/Videos/Arrival (2016).mkv".into(),
        "https://example.com/live/stream.m3u8".into(),
        "/home/theajmalrazaq/Videos/Blade Runner 2049.mkv".into(),
    ];
    s.playlist_index = 1;
    s.shuffle_played = vec![false; s.playlist.len()];
    s.shuffle_played[1] = true;
    s.repeat_all = true;
    s.panel = Panel::Playlist;
}

fn scene_resume(s: &mut State) {
    scene_paused(s);
    s.time = 742.0;
    s.resume_prompt = Some(742.0);
    s.resume = vec![(
        "/home/theajmalrazaq/Videos/The Odyssey (2026).mkv".into(),
        742.0,
    )];
}

fn scene_shortcuts(s: &mut State) {
    scene_playing(s);
    s.panel = Panel::Shortcuts;
}

fn scene_hover(s: &mut State) {
    use rune::native_surface::synthetic;
    scene_playing(s);
    s.hover_time = Some(1710.0);
    s.hover_x = 480.0;
    s.scrub_x = 98.0;
    s.scrub_y = 672.0;
    let _ = s
        .thumb_surface
        .push_bytes(synthetic(THUMB_W, THUMB_H, 1), 1);
    s.thumb_frames.store(1, Ordering::Relaxed);
}

fn scene_empty(s: &mut State) {
    s.preview = true;
    s.idle = true;
    s.pending_open = false;
    s.has_video = false;
    s.panel = Panel::None;
    s.recent.clear();
    s.resume.clear();
    s.playlist.clear();
    s.pending_resume = None;
    s.resume_prompt = None;
    s.shuffle = false;
    s.repeat_all = false;
    s.shuffle_played.clear();
}

fn scene_recent(s: &mut State) {
    scene_empty(s);
    s.recent = vec![
        "/home/theajmalrazaq/Videos/The Odyssey (2026).mkv".into(),
        "/home/theajmalrazaq/Videos/Interstellar (2014).mp4".into(),
        "https://example.com/live/stream.m3u8".into(),
        "/home/theajmalrazaq/Videos/Arrival (2016).mkv".into(),
    ];
    s.resume = vec![
        (
            "/home/theajmalrazaq/Videos/The Odyssey (2026).mkv".into(),
            742.0,
        ),
        (
            "/home/theajmalrazaq/Videos/Interstellar (2014).mp4".into(),
            1910.0,
        ),
    ];
}

fn scene_loading(s: &mut State) {
    s.preview = true;
    s.idle = false;
    s.pending_open = true;
    s.has_video = false;
    s.video_track = true;
    s.tracks_loaded = false;
    s.time = 0.0;
    s.duration = 0.0;
    s.title = "The Odyssey.mkv".into();
    s.year = "2026".into();
}

fn scene_audioonly(s: &mut State) {
    s.preview = true;
    s.idle = false;
    s.pending_open = false;
    s.has_video = false;
    s.video_track = false;
    s.tracks_loaded = true;
    s.time = 42.0;
    s.duration = 245.0;
    s.volume = 88.0;
    s.speed = 1.0;
    s.title = "Moonlight Sonata.flac".into();
    s.audio_tracks = vec![Track {
        id: 1,
        label: "Original".into(),
        selected: true,
    }];
    s.sub_tracks = Vec::new();
}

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
        ..AppSpec::new("Rune MPV", (1280.0, 760.0), state, view)
    };
    App::new(spec).run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_roundtrip_escapes_special_paths() {
        let recent = vec![
            "/home/me/Videos/My Film (2026).mkv".to_string(),
            "https://example.com/a?b=1&c=2".to_string(),
            "/tmp/tab\tnewline\npercent%.mp4".to_string(),
        ];
        let resume = vec![
            ("/home/me/Videos/My Film (2026).mkv".to_string(), 742.5),
            ("https://example.com/a?b=1&c=2".to_string(), 12.0),
        ];
        let text = serialize_state(&recent, &resume);
        let (recent2, resume2) = parse_state_text(&text);
        assert_eq!(recent, recent2);
        assert_eq!(resume, resume2);
    }

    #[test]
    fn state_parser_dedupes_and_truncates_recent() {
        let mut text = String::from("version 1\n");
        for i in 0..(RECENT_MAX + 4) {
            text.push_str(&format!("recent /tmp/file-{i}.mp4\n"));
        }
        text.push_str("recent /tmp/file-0.mp4\n");
        text.push_str("resume not-a-number /tmp/x.mp4\n");
        let (recent, resume) = parse_state_text(&text);
        assert_eq!(recent.len(), RECENT_MAX);
        assert_eq!(recent[0], "/tmp/file-0.mp4");
        assert!(resume.is_empty());
    }

    #[test]
    fn resume_entries_update_and_clear() {
        let mut resume = Vec::new();
        set_resume_in(&mut resume, "/tmp/a.mp4", 30.0);
        set_resume_in(&mut resume, "/tmp/b.mp4", 50.0);
        assert_eq!(resume_time_in(&resume, "/tmp/a.mp4"), 30.0);
        set_resume_in(&mut resume, "/tmp/a.mp4", 45.0);
        assert_eq!(resume_time_in(&resume, "/tmp/a.mp4"), 45.0);
        set_resume_in(&mut resume, "/tmp/a.mp4", 0.0);
        assert_eq!(resume_time_in(&resume, "/tmp/a.mp4"), 0.0);
        assert_eq!(resume.len(), 1);
    }

    #[test]
    fn expand_targets_walks_folders_and_keeps_urls() {
        let base = std::env::temp_dir().join(format!("rsmpv-expand-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let nested = base.join("Season 1");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(base.join("b.mp4"), b"x").unwrap();
        std::fs::write(base.join("a.MKV"), b"x").unwrap();
        std::fs::write(base.join("notes.txt"), b"x").unwrap();
        std::fs::write(nested.join("c.webm"), b"x").unwrap();
        std::fs::write(base.join(".hidden.mp4"), b"x").unwrap();
        let out = expand_targets(vec![
            base.to_string_lossy().into_owned(),
            "https://example.com/live.m3u8".into(),
            "/tmp/single.flac".into(),
        ]);
        let names: Vec<String> = out
            .iter()
            .map(|t| {
                if t.starts_with("http") || !Path::new(t).exists() {
                    t.clone()
                } else {
                    Path::new(t)
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                }
            })
            .collect();
        assert_eq!(
            names,
            vec![
                "a.MKV",
                "b.mp4",
                "c.webm",
                "https://example.com/live.m3u8",
                "/tmp/single.flac"
            ]
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn cli_targets_parse_multiple_and_skip_flag_values() {
        // Pure helper check mirrors parse_cli_targets logic without touching global args.
        let args = vec![
            "--watch-later-dir".to_string(),
            "/tmp/wl".to_string(),
            "/tmp/a.mp4".to_string(),
            "https://example.com/b.m3u8".to_string(),
        ];
        let mut targets = Vec::new();
        let mut i = 0;
        while i < args.len() {
            let arg = &args[i];
            i += 1;
            if arg.starts_with('-') {
                if matches!(arg.as_str(), "--watch-later-dir") {
                    i += 1;
                }
                continue;
            }
            targets.push(arg.clone());
        }
        assert_eq!(
            targets,
            vec![
                "/tmp/a.mp4".to_string(),
                "https://example.com/b.m3u8".to_string()
            ]
        );
    }
}
