//! GPU render path: mpv's OpenGL render API into an FBO, exported as a dmabuf to Rune.
//!
//! All EGL/GL and libmpv render FFI lives in `render::egl` and `render::ffi`; this module only
//! orchestrates the frame loop using their safe wrappers.

use crate::render::egl::{open_render_node, wait_fence_ready, GlEnv, GlTarget};
use crate::render::ffi::RenderContext;
use crate::render::{
    render_size, signal_ready, source_dims, PlanePool, RenderReady, RenderTargets, Wake,
    MODE_GPU_DMABUF, MODE_GPU_READBACK,
};
use libmpv2::Mpv;
use rune::native_surface::linux::{self, Dmabuf, DmabufBuffer, DmabufPlane};
use rune::native_surface::{GpuFrame, Orient, PlaneRecycler, ProducerFence};
use rune::NativeSurface;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Number of dmabuf-backed textures cycled through. Rune keeps the displayed direct-imported
/// frame alive until it is replaced, so a few buffers in rotation avoid overwriting one that
/// is still being sampled.
const DMABUF_SLOTS: usize = 3;

/// Wait for the requested render size to stop changing before recreating the dmabuf targets.
/// During interactive window resizes (and the initial map/resize sequence) this keeps presenting
/// into the current targets while the compositor settles, instead of rebuilding textures and
/// dmabufs for every intermediate size and starving the frame queue.
const RESIZE_SETTLE: Duration = Duration::from_millis(150);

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

fn build_dmabuf_slots(
    gl: &GlEnv,
    formats: &[(u32, u64)],
    w: u32,
    h: u32,
) -> Result<Vec<DmabufSlot>, String> {
    if !gl.has_export() {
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
        let exported = match gl.export_target(&target) {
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
    use rune::native_surface::{ByteFrame, ColorInfo, Format};

    let client = mpv
        .create_client(Some("rune-mpv-render"))
        .map_err(|e| format!("mpv render client: {e}"))?;

    let gl = GlEnv::new()?;
    let render_fd = open_render_node();
    let rc = RenderContext::new_opengl(&client, gl.get_proc_address(), render_fd, wake)?;

    // The render context must exist before any file is opened (see render_loop_sw).
    render_mode.store(MODE_GPU_READBACK, Ordering::Release);
    signal_ready(ready, Ok(()));

    let mut formats: Option<Vec<(u32, u64)>> = None;
    let debug = std::env::var_os("OCTOPLAY_RENDER_DEBUG").is_some();
    let mut dmabuf_disabled = std::env::var_os("OCTOPLAY_NO_DMABUF").is_some();
    let mut dmabuf_active = false;
    let mut slots: Vec<DmabufSlot> = Vec::new();
    let mut readback_target: Option<GlTarget> = None;
    let mut size = (0u32, 0u32);
    let mut resize_pending: Option<((u32, u32), Instant)> = None;
    let mut force_render = false;
    let mut frame_id: u64 = 0;
    let mut push_seq: u64 = 0;
    let mut format_retry: u32 = 0;
    let mut fence_available = gl.has_fence() && std::env::var_os("OCTOPLAY_NO_FENCE").is_none();
    let mut fence_warned = false;
    let mut fence_in_flight: Option<OwnedFd> = None;
    let mut readback_logged = false;
    let slot_releases = SlotReleases::new();
    let stats = std::env::var_os("OCTOPLAY_RENDER_STATS").is_some();
    let mut stat_t = Instant::now();
    let mut stat_pushes: u64 = 0;
    let mut stat_wait = Duration::ZERO;
    let mut stat_fence_ok: u64 = 0;
    let mut stat_finish: u64 = 0;
    let mut stat_draws = surface.counts().0;
    if debug && !fence_available {
        eprintln!("octoplay: EGL native fence export unavailable; using glFinish");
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
                    eprintln!("octoplay: render fence wait failed ({e}); falling back to glFinish");
                }
            }
        }

        if stats && stat_t.elapsed() >= Duration::from_secs(2) {
            let dt = stat_t.elapsed().as_secs_f64();
            let draws = surface.counts().0;
            let drops = client.get_property::<i64>("frame-drop-count").unwrap_or(-1);
            let dec_drops = client
                .get_property::<i64>("decoder-frame-drop-count")
                .unwrap_or(-1);
            eprintln!(
                "octoplay: stats push={:.1}/s draw={:.1}/s wait={:.1}ms/s fence_ok={} finish={} drop={} dec_drop={}",
                stat_pushes as f64 / dt,
                draws.saturating_sub(stat_draws) as f64 / dt,
                stat_wait.as_secs_f64() * 1000.0 / dt,
                stat_fence_ok,
                stat_finish,
                drops,
                dec_drops,
            );
            stat_t = Instant::now();
            stat_pushes = 0;
            stat_wait = Duration::ZERO;
            stat_fence_ok = 0;
            stat_finish = 0;
            stat_draws = draws;
        }

        // Resolve the render target even when mpv has no new frame (paused playback, or right
        // after a window resize), so paused video still follows the window after the settle delay.
        let (dw, dh) = source_dims(&client, targets);
        if dw > 0 && dh > 0 {
            let (win_w, win_h, fit) = targets.display();
            let (win_w, win_h) = if win_w == 0 || win_h == 0 {
                (1280, 720)
            } else {
                (win_w, win_h)
            };
            let desired = render_size(dw, dh, budget.load(Ordering::Relaxed), win_w, win_h, fit);
            let changed = desired != size;
            let apply_now = changed
                && (size == (0, 0) || {
                    match resize_pending {
                        Some((pending, since)) if pending == desired => {
                            since.elapsed() >= RESIZE_SETTLE
                        }
                        _ => {
                            resize_pending = Some((desired, Instant::now()));
                            false
                        }
                    }
                });
            if !changed {
                resize_pending = None;
            }
            if apply_now {
                for s in slots.drain(..) {
                    gl.delete_target(&s.target);
                }
                if let Some(t) = readback_target.take() {
                    gl.delete_target(&t);
                }
                dmabuf_active = false;
                size = desired;
                resize_pending = None;
                // Re-render the existing frame into the new targets even when mpv has no new
                // frame to decode (paused playback).
                force_render = true;
            }
        }

        let flags = rc.update();
        if flags & (libmpv2_sys::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME as u64) == 0
            && !force_render
        {
            continue;
        }
        force_render = false;
        let (w, h) = size;
        if w == 0 || h == 0 {
            continue;
        }

        // A failed dmabuf import reported by Rune switches this stream to GPU readback.
        if dmabuf_active && surface.last_error().is_some() {
            if debug {
                eprintln!(
                    "octoplay: dmabuf surface error {:?}; switching to GPU readback",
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
                            eprintln!("octoplay: GPU dmabuf active ({}x{}, hwdec={hwdec})", w, h);
                        }
                    }
                    Err(e) => {
                        if debug {
                            eprintln!("octoplay: dmabuf unavailable ({e}); using GPU readback");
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
            if rc.render_opengl(target.fbo(), w, h) < 0 {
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
                                "octoplay: native fence export failed ({e}); falling back to glFinish"
                            );
                        }
                        gl.finish();
                        stat_finish += 1;
                        None
                    }
                }
            } else {
                gl.finish();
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
            match surface.push_gpu_frame_oriented(frame, frame_id.wrapping_add(1), Orient::FLIP_V) {
                Ok(()) => {
                    frame_id = frame_id.wrapping_add(1);
                    stat_pushes += 1;
                    targets.note_frame();
                    rc.report_swap();
                }
                Err(e) => {
                    if debug {
                        eprintln!(
                            "octoplay: push_gpu_frame failed ({e:?}); switching to GPU readback"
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
                eprintln!("octoplay: GPU readback active");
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
            if rc.render_opengl(target.fbo(), w, h) < 0 {
                continue;
            }
            let buf = gl.read_rgba(target, w, h, pool);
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
            rc.report_swap();
        }
    }

    for s in slots.drain(..) {
        gl.delete_target(&s.target);
    }
    if let Some(t) = readback_target.take() {
        gl.delete_target(&t);
    }
    // Keep the proc-address context alive until after the render context is freed.
    drop(rc);
    drop(client);
    drop(gl);
    Ok(())
}
