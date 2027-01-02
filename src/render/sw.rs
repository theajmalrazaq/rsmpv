//! libmpv's software render API fallback (when EGL/OpenGL is unavailable).

use crate::render::buffer::{set_len_written, AlignedBuf, PlanePool};
use crate::render::ffi::RenderContext;
use crate::render::{
    render_size, row_stride, signal_ready, source_dims, RenderReady, RenderTargets, Wake,
    MODE_SOFTWARE,
};
use libmpv2::Mpv;
use rune::native_surface::{ByteFrame, ColorInfo, Format, PlaneRecycler};
use rune::NativeSurface;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;

pub(super) fn render_loop_sw(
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
    // A dedicated client handle for the render context. It shares the player core with the
    // handle the UI uses for commands and property reads.
    let client = mpv
        .create_client(Some("rune-mpv-render"))
        .map_err(|e| format!("mpv render client: {e}"))?;

    let rc = RenderContext::new_software(&client, wake)?;

    // The player must not open a file before the render context exists: with `vo=libmpv`
    // mpv decides at load time whether a video output is available, and without the context
    // already in place it silently falls back to audio-only playback.
    render_mode.store(MODE_SOFTWARE, Ordering::Release);
    signal_ready(ready, Ok(()));
    if std::env::var_os("OCTOPLAY_RENDER_DEBUG").is_some() {
        let reason = if std::env::var_os("OCTOPLAY_SOFTWARE_RENDER").is_some() {
            "requested"
        } else {
            "EGL/OpenGL unavailable"
        };
        eprintln!("octoplay: software renderer active ({reason})");
    }

    let mut scratch: Option<AlignedBuf> = None;
    let mut scratch_size = (0u32, 0u32);
    let mut frame_id: u64 = 0;

    while !stop.load(Ordering::Acquire) {
        // Wait for mpv's update callback, but never longer than one frame interval: a missed or
        // coalesced callback must not stall the render loop, so update is polled every tick.
        let _ = wake.wait(stop, std::time::Duration::from_millis(100));
        if stop.load(Ordering::Acquire) {
            break;
        }

        let flags = rc.update();
        if flags & (libmpv2_sys::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME as u64) == 0 {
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
            let render_err = rc.render_software(w, h, stride, out.as_mut_ptr());
            if render_err >= 0 {
                set_len_written(&mut out, padded);
                if stride != row_bytes {
                    for y in 1..h as usize {
                        out.copy_within(y * stride..y * stride + row_bytes, y * row_bytes);
                    }
                    set_len_written(&mut out, total);
                }
                pushed = true;
            }
        } else {
            if scratch.is_none() {
                scratch = Some(AlignedBuf::new(padded));
            }
            let scratch_ref = scratch.as_ref().expect("scratch allocated above");
            let render_err = rc.render_software(w, h, stride, scratch_ref.as_mut_ptr());
            if render_err >= 0 {
                scratch_ref.copy_rows_to(&mut out, h as usize, stride, row_bytes);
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
        rc.report_swap();
    }

    Ok(())
}
