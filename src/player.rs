//! Playback engine state: libmpv configuration, media loading, playlist/resume logic,
//! property polling and key handling. Rendering lives in `render`, drawing in `ui`.

use crate::model::{Chapter, Panel, Track, Tracks};
use crate::persist::{
    load_persisted_state, resume_time_in, serialize_state, set_resume_in, state_dir, RECENT_MAX,
};
use crate::render::{
    err_slot, spawn_render_worker, spawn_thumb_worker, RenderTargets, RenderWorker, ThumbShared,
    ThumbWorker, MODE_STARTING,
};
use crate::util::*;
use libmpv2::Mpv;
use rune::{FileDialogOptions, Key, KeyEvent, NativeSurface, Tx, Waker};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(crate) const SEEK_STEP: f64 = 10.0;
pub(crate) const VOLUME_STEP: f64 = 5.0;
pub(crate) const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
pub(crate) const SUB_SCALES: [f64; 4] = [0.9, 1.0, 1.15, 1.3];
pub(crate) const RESUME_MIN: f64 = 5.0;
pub(crate) const RESUME_END_MARGIN: f64 = 8.0;
/// Clock / scrub-bar refresh cadence while playing. The rendered time is whole seconds, so a
/// 4 Hz tick keeps the bar moving without rebuilding the UI on every video frame.
const FAST_REFRESH: Duration = Duration::from_millis(250);
/// Metadata, track and chapter refresh cadence during uninterrupted playback. Load/open still
/// refreshes every tick until the file is ready.
const FULL_REFRESH: Duration = Duration::from_secs(2);

// ---------------------------------------------------------------------------------------------
// mpv event watcher (reports playback errors to the UI)
// ---------------------------------------------------------------------------------------------

pub(crate) struct EventWatcher {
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

pub(crate) fn spawn_event_watcher(
    mpv: Arc<Mpv>,
    errors: Arc<Mutex<Option<String>>>,
) -> EventWatcher {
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

pub(crate) struct State {
    // Engine handles
    pub(crate) mpv: Arc<Mpv>,
    pub(crate) surface: NativeSurface,
    pub(crate) _render: Option<RenderWorker>,
    pub(crate) _events: Option<EventWatcher>,
    pub(crate) thumb_surface: NativeSurface,
    pub(crate) thumb_shared: Arc<ThumbShared>,
    pub(crate) thumb_frames: Arc<AtomicU64>,
    pub(crate) _thumb: Option<ThumbWorker>,
    pub(crate) current_target: String,
    pub(crate) playlist: Vec<String>,
    pub(crate) playlist_index: usize,
    pub(crate) shuffle: bool,
    pub(crate) repeat_all: bool,
    pub(crate) shuffle_played: Vec<bool>,
    pub(crate) rng: u64,
    pub(crate) recent: Vec<String>,
    pub(crate) resume: Vec<(String, f64)>,
    pub(crate) pending_resume: Option<f64>,
    pub(crate) resume_prompt: Option<f64>,
    pub(crate) last_persist: Instant,
    pub(crate) errors: Arc<Mutex<Option<String>>>,
    pub(crate) waker: Option<Waker>,
    /// Shared render resolution preset: 0 = Native (display resolution), 1 = 1080p, 2 = 720p, 3 = 480p.
    pub(crate) budget: Arc<AtomicU8>,
    /// Shared physical display size / fit mode / cached video dimensions.
    pub(crate) targets: Arc<RenderTargets>,
    /// Current render path reported by the render worker (`MODE_*`).
    pub(crate) render_mode: Arc<AtomicU8>,
    /// When `poll` last did a full mpv property/track refresh.
    pub(crate) last_full_refresh: Instant,
    /// When `poll` last refreshed fast-changing mpv properties (clock/EOF/buffering).
    pub(crate) last_fast_refresh: Instant,

    // Snapshot of mpv properties, refreshed in `poll`
    pub(crate) idle: bool,
    pub(crate) paused: bool,
    pub(crate) eof: bool,
    pub(crate) buffering: bool,
    pub(crate) time: f64,
    pub(crate) duration: f64,
    pub(crate) volume: f64,
    pub(crate) muted: bool,
    pub(crate) speed: f64,
    pub(crate) loop_file: bool,
    pub(crate) has_video: bool,
    pub(crate) video_w: i64,
    pub(crate) video_h: i64,
    pub(crate) title: String,
    pub(crate) year: String,
    pub(crate) video_track: bool,
    pub(crate) tracks_loaded: bool,
    pub(crate) audio_tracks: Vec<Track>,
    pub(crate) sub_tracks: Vec<Track>,
    pub(crate) chapters: Vec<Chapter>,
    pub(crate) auto_sync: bool,
    pub(crate) sub_scale: f64,

    // UI-only state
    pub(crate) panel: Panel,
    pub(crate) fit_mode: u8,
    pub(crate) quality: u8,
    pub(crate) scrub_target: Option<f64>,
    pub(crate) scrub_x: f32,
    pub(crate) scrub_y: f32,
    pub(crate) scrub_w: f32,
    pub(crate) hover_time: Option<f64>,
    pub(crate) hover_x: f32,
    pub(crate) thumb_generation: u64,
    pub(crate) drag_over: bool,
    pub(crate) pending_open: bool,
    pub(crate) status_msg: Option<String>,
    pub(crate) status_seen: Option<String>,
    pub(crate) status_at: Instant,
    /// Set by headless preview scenes so `poll` doesn't overwrite the staged state.
    pub(crate) preview: bool,
}

pub(crate) fn parse_cli_targets() -> Vec<String> {
    parse_cli_args(&rune::extra_args())
}

pub(crate) fn state() -> State {
    let mpv = Mpv::with_initializer(|init| {
        // Each option is best-effort: a missing option must never prevent the player starting.
        let _ = init.set_option("terminal", "no");
        // Octoplay owns its UI, input handling and settings; ignore user mpv configs/scripts that
        // would add unknown overlays or startup work.
        let _ = init.set_option("config", "no");
        // Hand video output to the render API (our worker) instead of letting mpv open its own window.
        let _ = init.set_option("vo", "libmpv");
        let _ = init.set_option("input-default-bindings", "no");
        let _ = init.set_option("input-builtin-bindings", "no");
        let _ = init.set_option("input-vo-keyboard", "no");
        let _ = init.set_option("osc", false);
        let _ = init.set_option("osd-level", 0i64);
        // Skip built-in mpv scripts that only serve the CLI/OSD; keep ytdl_hook for stream URLs.
        let _ = init.set_option("load-stats-overlay", "no");
        let _ = init.set_option("load-osd-console", "no");
        let _ = init.set_option("load-select", "no");
        let _ = init.set_option("load-commands", "no");
        let _ = init.set_option("load-context-menu", "no");
        let _ = init.set_option("load-positioning", "no");
        let _ = init.set_option("load-auto-profiles", "no");
        let _ = init.set_option("hwdec", "auto-safe");
        // Do not set `fbo-format`: with the render API, the target format comes from
        // `mpv_opengl_fbo.internal_format` (GL_RGBA8 here). Forcing `fbo-format=rgba8` makes
        // mpv's GPU pipeline crush dark tones and shift shadows toward green.
        let _ = init.set_option("keep-open", "yes");
        let _ = init.set_option("audio-client-name", "Octoplay");
        let _ = init.set_option("title", "Octoplay");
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
        render.wait_ready();
    }

    if !cli_targets.is_empty() {
        state.open_targets(cli_targets);
    }
    state
}

pub(crate) fn setup(s: &mut State, waker: Waker) {
    s.surface.set_waker(waker.clone());
    s.thumb_surface.set_waker(waker.clone());
    s.waker = Some(waker);
}

pub(crate) fn read_tracks(mpv: &Mpv) -> Tracks {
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

pub(crate) fn read_chapters(mpv: &Mpv) -> Vec<Chapter> {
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
pub(crate) fn read_media_year(mpv: &Mpv) -> String {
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
    pub(crate) fn open_path(&mut self, path: PathBuf) {
        let target = path.to_string_lossy().into_owned();
        if target.is_empty() {
            return;
        }
        self.open_targets(vec![target]);
    }

    pub(crate) fn open_url(&mut self, url: String) {
        let url = url.trim().to_string();
        if !looks_like_url(&url) {
            self.status_msg = Some("Clipboard does not contain a playable URL".into());
            return;
        }
        self.open_targets(vec![url]);
    }

    /// Replace the queue with `targets` (expanding folders) and start playing the first item.
    pub(crate) fn open_targets(&mut self, targets: Vec<String>) {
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

    pub(crate) fn play_playlist_index(&mut self, idx: usize) {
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

    pub(crate) fn next_rand(&mut self) -> u64 {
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

    pub(crate) fn toggle_shuffle(&mut self) {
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

    pub(crate) fn toggle_repeat_all(&mut self) {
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
    pub(crate) fn pick_shuffle_next(&mut self) -> Option<usize> {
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

    pub(crate) fn playlist_next(&mut self) {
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

    pub(crate) fn playlist_prev(&mut self) {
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

    pub(crate) fn advance_after_eof(&mut self) -> bool {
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

    pub(crate) fn add_recent(&mut self, target: &str) {
        if target.is_empty() {
            return;
        }
        self.recent.retain(|t| t != target);
        self.recent.insert(0, target.to_string());
        self.recent.truncate(RECENT_MAX);
    }

    pub(crate) fn persist_now(&self) {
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
    pub(crate) fn note_position(&mut self, force: bool) {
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

    pub(crate) fn apply_pending_resume(&mut self) -> bool {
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

    pub(crate) fn resume_from_prompt(&mut self) {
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

    pub(crate) fn start_over(&mut self) {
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

    pub(crate) fn jump_to_start(&mut self) {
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

    pub(crate) fn load_target(&mut self, target: String, name: String) {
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

    pub(crate) fn jump_chapter(&mut self, dir: i32) {
        let Some(target) = chapter_nav_target(&self.chapters, self.time, dir, self.duration) else {
            return;
        };
        self.seek(target, false);
        self.time = target;
        self.eof = false;
        self.resume_prompt = None;
    }

    pub(crate) fn request_thumb(&mut self, time: f64) {
        if self.preview || !self.has_video || self.current_target.is_empty() || self.duration <= 0.0
        {
            return;
        }
        let time = time.clamp(0.0, self.duration.max(0.0));
        self.thumb_generation = self.thumb_generation.wrapping_add(1);
        self.thumb_shared
            .request(&self.current_target, time, self.thumb_generation);
    }

    pub(crate) fn clear_hover_preview(&mut self) {
        self.hover_time = None;
        self.hover_x = 0.0;
    }

    pub(crate) fn save_screenshot(&mut self) {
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
        let path = dir.join(format!("octoplay-{secs}.png"));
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

    pub(crate) fn seek(&self, secs: f64, fast: bool) {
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

    pub(crate) fn nudge(&mut self, delta: f64) {
        if self.idle || self.duration <= 0.0 {
            return;
        }
        let target = (self.time + delta).clamp(0.0, self.duration);
        self.seek(target, false);
        self.time = target;
        self.resume_prompt = None;
    }

    pub(crate) fn toggle_play(&mut self) {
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

    pub(crate) fn set_volume(&mut self, v: f64) {
        let v = v.clamp(0.0, 100.0);
        let _ = self.mpv.set_property("volume", v);
        self.volume = v;
        if self.muted && v > 0.0 {
            let _ = self.mpv.set_property("mute", false);
            self.muted = false;
        }
    }

    pub(crate) fn change_volume(&mut self, delta: f64) {
        self.set_volume(self.volume + delta);
    }

    pub(crate) fn toggle_mute(&mut self) {
        let next = !self.muted;
        let _ = self.mpv.set_property("mute", next);
        self.muted = next;
    }

    pub(crate) fn set_speed(&mut self, v: f64) {
        let _ = self.mpv.set_property("speed", v);
        self.speed = v;
    }

    pub(crate) fn nearest_speed_index(&self) -> usize {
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

    pub(crate) fn cycle_speed(&mut self) {
        let next = SPEEDS[(self.nearest_speed_index() + 1) % SPEEDS.len()];
        self.set_speed(next);
    }

    pub(crate) fn step_speed(&mut self, dir: i32) {
        let idx = self.nearest_speed_index();
        let next = if dir > 0 {
            (idx + 1).min(SPEEDS.len() - 1)
        } else {
            idx.saturating_sub(1)
        };
        self.set_speed(SPEEDS[next]);
    }

    pub(crate) fn toggle_loop(&mut self) {
        let next = !self.loop_file;
        let _ = self
            .mpv
            .set_property("loop-file", if next { "inf" } else { "no" });
        self.loop_file = next;
    }

    pub(crate) fn cycle_quality(&mut self) {
        self.quality = (self.quality + 1) % 4;
        self.budget.store(self.quality, Ordering::Relaxed);
    }

    pub(crate) fn cycle_fit(&mut self) {
        self.fit_mode = (self.fit_mode + 1) % 3;
    }

    pub(crate) fn select_audio(&mut self, id: i64) {
        if self.idle {
            return;
        }
        let ids = id.to_string();
        let _ = self.mpv.set_property("aid", ids.as_str());
        for t in &mut self.audio_tracks {
            t.selected = t.id == id;
        }
    }

    pub(crate) fn select_sub(&mut self, id: Option<i64>) {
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

    pub(crate) fn toggle_auto_sync(&mut self) {
        let next = !self.auto_sync;
        let _ = self
            .mpv
            .set_property("sub-auto", if next { "exact" } else { "no" });
        self.auto_sync = next;
    }

    pub(crate) fn cycle_sub_scale(&mut self) {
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

    pub(crate) fn add_subtitle(&mut self, path: PathBuf) {
        let target = path.to_string_lossy().into_owned();
        if let Err(e) = self.mpv.command("sub-add", &[&target, "select"]) {
            self.status_msg = Some(format!("Could not load subtitle: {e}"));
        } else {
            self.status_msg = None;
        }
    }

    /// Lightweight per-tick refresh while playing: only the properties that change on their own
    /// during playback (clock, EOF, buffering, errors). Tracks/titles/etc. refresh at 2 s in
    /// `refresh_full`, and UI actions update the local state directly.
    pub(crate) fn refresh_fast(&mut self) -> bool {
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

    pub(crate) fn refresh_full(&mut self) -> bool {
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

pub(crate) fn set_if_changed<T: PartialEq>(dst: &mut T, value: T) -> bool {
    if *dst != value {
        *dst = value;
        true
    } else {
        false
    }
}

pub(crate) fn take_slot(slot: &Arc<Mutex<Option<String>>>) -> Option<String> {
    slot.lock().unwrap_or_else(|e| e.into_inner()).take()
}

pub(crate) fn poll(s: &mut State, _t: f64, tx: &mut Tx) -> bool {
    if s.preview {
        return false;
    }
    // Pushed video frames wake Rune's native surface and trigger a redraw on their own; `poll`
    // only refreshes the surrounding UI (clock, scrub bar, mpv metadata) at 4 Hz / 2 s. It
    // deliberately returns `false` for video-only updates so Rune can present the new surface
    // without rebuilding the whole view tree every frame.
    let playing = !s.idle && !s.paused && !s.eof;
    let now = Instant::now();
    let due_full =
        s.pending_open || !playing || now.duration_since(s.last_full_refresh) >= FULL_REFRESH;
    let due_fast = due_full || now.duration_since(s.last_fast_refresh) >= FAST_REFRESH;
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
        let next = s.last_fast_refresh + FAST_REFRESH;
        tx.wake_after(next.saturating_duration_since(Instant::now()));
    }
    changed
}

pub(crate) fn on_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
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

pub(crate) fn open_dialog(_s: &mut State, tx: &mut Tx) {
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

pub(crate) fn open_url_from_clipboard(tx: &mut Tx) {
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

pub(crate) fn open_subtitle_dialog(tx: &mut Tx) {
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
