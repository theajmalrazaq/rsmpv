//! Video render bridge: mpv's render API → Rune's `NativeSurface`.
//!
//! Preferred path on Linux: mpv's OpenGL render API renders each frame on the GPU into an FBO
//! texture on a surfaceless EGL context. That texture is exported as a dmabuf and handed straight
//! to Rune's Vulkan renderer through `NativeSurface::push_gpu_frame`, so the decoded frame never
//! touches the CPU. Hardware decoding gets the render node so VAAPI/DRM interop can stay on the
//! GPU as well.
//!
//! If the dmabuf export or import is unavailable, the same GL render target is read back once per
//! frame (`glReadPixels`) into a pooled buffer. If EGL/OpenGL cannot be initialized at all, the
//! worker falls back to libmpv's software render API, rendering directly into pooled/aligned
//! buffers.

mod buffer;
mod egl;
mod ffi;
#[cfg(target_os = "linux")]
mod gpu;
mod sw;
mod thumb;

pub(crate) use buffer::PlanePool;
pub(crate) use thumb::{spawn_thumb_worker, ThumbShared, ThumbWorker};

use libmpv2::Mpv;
use rune::NativeSurface;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Shared render-path status for the UI: starting, GPU dmabuf, GPU readback, or software.
pub(crate) const MODE_STARTING: u8 = 0;
pub(crate) const MODE_GPU_DMABUF: u8 = 1;
pub(crate) const MODE_GPU_READBACK: u8 = 2;
pub(crate) const MODE_SOFTWARE: u8 = 3;

pub(crate) fn mode_label(mode: u8) -> &'static str {
    match mode {
        MODE_GPU_DMABUF => "GPU dmabuf",
        MODE_GPU_READBACK => "GPU readback",
        MODE_SOFTWARE => "Software",
        _ => "Starting",
    }
}

/// A tiny mutex+condvar used to wake the render thread from mpv's update callback.
pub(crate) struct Wake {
    pending: Mutex<bool>,
    cv: Condvar,
}

impl Wake {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            pending: Mutex::new(false),
            cv: Condvar::new(),
        })
    }

    pub(crate) fn notify(&self) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        *pending = true;
        self.cv.notify_all();
    }

    /// Waits up to `timeout` for a notification (or `stop`), without blocking past the timeout.
    /// Returns whether a notification was pending.
    pub(crate) fn wait(&self, stop: &AtomicBool, timeout: Duration) -> bool {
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

/// Signals when the render context is live (or failed to come up).
type RenderReady = Arc<(Mutex<Option<Result<(), String>>>, Condvar)>;

pub(crate) struct RenderWorker {
    stop: Arc<AtomicBool>,
    wake: Arc<Wake>,
    join: Option<JoinHandle<()>>,
    ready: RenderReady,
}

impl RenderWorker {
    pub(crate) fn wait_ready(&self) {
        wait_render_ready(&self.ready);
    }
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

pub(crate) fn err_slot(msg: &Arc<Mutex<Option<String>>>, text: String) {
    let mut slot = msg.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(text);
    }
}

pub(crate) fn row_stride(width: u32) -> usize {
    let bytes = width as usize * 4;
    (bytes + 63) & !63
}

/// Render target information shared between the UI thread (which knows the physical window
/// size and fit mode) and the render worker (which knows the video dimensions). Keeping this
/// in atomics means the render loop never has to query mpv properties per frame.
pub(crate) struct RenderTargets {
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
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            display: AtomicU64::new(0),
            fit: AtomicU8::new(0),
            source: AtomicU64::new(0),
            frames: AtomicU64::new(0),
        })
    }

    pub(crate) fn note_frame(&self) {
        self.frames.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn has_frame(&self) -> bool {
        self.frames.load(Ordering::Relaxed) > 0
    }

    fn pack(w: u32, h: u32) -> u64 {
        ((w as u64) << 32) | h as u64
    }

    fn unpack(v: u64) -> (u32, u32) {
        ((v >> 32) as u32, v as u32)
    }

    pub(crate) fn set_display(&self, w: u32, h: u32, fit: u8) {
        self.display.store(Self::pack(w, h), Ordering::Relaxed);
        self.fit.store(fit, Ordering::Relaxed);
    }

    pub(crate) fn display(&self) -> (u32, u32, u8) {
        let (w, h) = Self::unpack(self.display.load(Ordering::Relaxed));
        (w, h, self.fit.load(Ordering::Relaxed))
    }

    pub(crate) fn set_source(&self, w: u32, h: u32) {
        self.source.store(Self::pack(w, h), Ordering::Relaxed);
    }

    pub(crate) fn source(&self) -> (u32, u32) {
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
pub(crate) fn render_size(
    dw: u32,
    dh: u32,
    quality: u8,
    win_w: u32,
    win_h: u32,
    fit: u8,
) -> (u32, u32) {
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

pub(crate) fn spawn_render_worker(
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
                let res = if std::env::var_os("OCTOPLAY_SOFTWARE_RENDER").is_some() {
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
                    sw::render_loop_sw(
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
            let result = sw::render_loop_sw(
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

#[cfg(test)]
mod tests {
    use super::render_size;

    #[test]
    fn native_matches_window_without_upscaling() {
        assert_eq!(render_size(1920, 1080, 0, 1280, 720, 0), (1280, 720));
        assert_eq!(render_size(1920, 1080, 0, 3840, 2160, 0), (1920, 1080));
    }

    #[test]
    fn fit_and_fill_pick_the_right_axis() {
        // 16:9 video in a square window: Fit fits width, Fill covers height.
        assert_eq!(render_size(1920, 1080, 0, 1000, 1000, 0), (1000, 562));
        assert_eq!(render_size(1920, 1080, 0, 1000, 1000, 1), (1778, 1000));
        assert_eq!(render_size(1920, 1080, 0, 1000, 1000, 2), (1778, 1000));
    }

    #[test]
    fn quality_caps_limit_4k_source() {
        assert_eq!(render_size(3840, 2160, 0, 3840, 2160, 0), (3840, 2160));
        assert_eq!(render_size(3840, 2160, 1, 3840, 2160, 0), (1920, 1080));
        assert_eq!(render_size(3840, 2160, 2, 3840, 2160, 0), (1280, 720));
        assert_eq!(render_size(3840, 2160, 3, 3840, 2160, 0), (852, 480));
    }

    #[test]
    fn output_is_always_even_and_minimum_two() {
        for (dw, dh, win_w, win_h, fit) in [
            (0, 0, 1280, 720, 0),
            (1919, 1079, 1200, 675, 0),
            (640, 360, 0, 0, 0),
            (853, 480, 1000, 1000, 1),
        ] {
            let (w, h) = render_size(dw, dh, 0, win_w, win_h, fit);
            assert!(w >= 2 && h >= 2);
            assert_eq!(w % 2, 0);
            assert_eq!(h % 2, 0);
        }
    }
}
