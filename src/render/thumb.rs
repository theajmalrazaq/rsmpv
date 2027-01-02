//! Hover preview thumbnails.
//!
//! A second, headless libmpv instance seeks the current media in the background and renders a
//! small software frame into `thumb_surface`. Requests are debounced and coalesced so moving the
//! pointer along the timeline only seeks to where it rests, never interrupting playback.

use crate::render::buffer::{set_len_written, AlignedBuf};
use crate::render::ffi::RenderContext;
use crate::render::{row_stride, Wake};
use libmpv2::Mpv;
use rune::native_surface::{ByteFrame, ColorInfo, Format};
use rune::NativeSurface;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const THUMB_W: u32 = 320;
const THUMB_H: u32 = 180;

struct ThumbRequest {
    target: String,
    time: f64,
    generation: u64,
    stop: bool,
}

pub(crate) struct ThumbShared {
    request: Mutex<ThumbRequest>,
    cv: Condvar,
}

impl ThumbShared {
    pub(crate) fn new() -> Arc<Self> {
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

    pub(crate) fn request(&self, target: &str, time: f64, generation: u64) {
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

pub(crate) struct ThumbWorker {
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

pub(crate) fn spawn_thumb_worker(
    surface: NativeSurface,
    shared: Arc<ThumbShared>,
    frames: Arc<AtomicU64>,
) -> ThumbWorker {
    let worker_shared = Arc::clone(&shared);
    let join = thread::Builder::new()
        .name("rune-mpv-thumb".into())
        .spawn(move || {
            if let Err(e) = thumb_loop(surface, shared, frames) {
                eprintln!("octoplay: thumbnail worker stopped: {e}");
            }
        })
        .ok();
    ThumbWorker {
        shared: worker_shared,
        join,
    }
}

/// The second libmpv instance used for hover previews. It is created only when the first
/// preview is actually requested, so ordinary playback does not pay for another mpv instance's
/// decoders, script threads and software renderer.
struct ThumbEngine {
    mpv: Mpv,
    rc: RenderContext,
    scratch: AlignedBuf,
}

impl ThumbEngine {
    fn new(wake: &Arc<Wake>) -> Result<Self, String> {
        let mpv = Mpv::with_initializer(|init| {
            let _ = init.set_option("terminal", "no");
            let _ = init.set_option("config", "no");
            let _ = init.set_option("vo", "libmpv");
            let _ = init.set_option("ao", "null");
            let _ = init.set_option("aid", "no");
            let _ = init.set_option("sid", "no");
            let _ = init.set_option("sub-auto", "no");
            let _ = init.set_option("mute", "yes");
            let _ = init.set_option("volume", "0");
            let _ = init.set_option("input-default-bindings", "no");
            let _ = init.set_option("input-builtin-bindings", "no");
            let _ = init.set_option("input-vo-keyboard", "no");
            let _ = init.set_option("osc", false);
            let _ = init.set_option("osd-level", 0i64);
            let _ = init.set_option("keep-open", "yes");
            let _ = init.set_option("load-stats-overlay", "no");
            let _ = init.set_option("load-osd-console", "no");
            let _ = init.set_option("load-select", "no");
            let _ = init.set_option("load-commands", "no");
            let _ = init.set_option("load-context-menu", "no");
            let _ = init.set_option("load-positioning", "no");
            let _ = init.set_option("load-auto-profiles", "no");
            // Thumbnails are small and short-lived; software decoding avoids opening a second
            // VAAPI device and keeps the worker cheap alongside the main hardware-decoded stream.
            let _ = init.set_option("hwdec", "no");
            Ok(())
        })
        .map_err(|e| format!("thumbnail mpv: {e}"))?;

        let client = mpv
            .create_client(Some("rune-mpv-thumb-render"))
            .map_err(|e| format!("thumbnail render client: {e}"))?;
        let rc = RenderContext::new_software(&client, wake)
            .map_err(|e| format!("thumbnail software render context: {e}"))?;
        let padded = row_stride(THUMB_W) * THUMB_H as usize;
        Ok(Self {
            mpv,
            rc,
            scratch: AlignedBuf::new(padded),
        })
    }
}

fn thumb_loop(
    surface: NativeSurface,
    shared: Arc<ThumbShared>,
    frames: Arc<AtomicU64>,
) -> Result<(), String> {
    let (w, h) = (THUMB_W, THUMB_H);
    let stride = row_stride(w);
    let row_bytes = w as usize * 4;
    let total = row_bytes * h as usize;
    let debug = std::env::var_os("OCTOPLAY_RENDER_DEBUG").is_some();
    let wake = Wake::new();
    let mut engine: Option<ThumbEngine> = None;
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
            eprintln!("octoplay: thumb request target={target} time={time:.2} gen={generation}");
        }

        if engine.is_none() {
            engine = Some(ThumbEngine::new(&wake)?);
        }
        let engine = engine.as_ref().expect("thumbnail engine initialized above");
        let mpv = &engine.mpv;
        let rc = &engine.rc;
        let scratch = &engine.scratch;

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
                    "octoplay: thumb loaded file-loaded={loaded} dims={}x{}",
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
                "octoplay: thumb seek {target_time:.2} err={seek_err:?} duration={duration:.2} pos={pos:.2} paused={paused}"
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
            let flags = rc.update();
            if debug && (flags != 0 || polls <= 3) {
                eprintln!(
                    "octoplay: thumb poll={polls} flags={flags} seeking={seeking} pos={pos:.2} target={target_time:.2} near={near_target}"
                );
            }
            if flags & (libmpv2_sys::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME as u64) != 0 {
                let render_err = rc.render_software(w, h, stride, scratch.as_mut_ptr());
                if debug {
                    eprintln!("octoplay: thumb render err={render_err} near={near_target}");
                }
                if render_err >= 0 {
                    if near_target {
                        let mut out: Vec<u8> = Vec::with_capacity(total);
                        scratch.copy_rows_to(&mut out, h as usize, stride, row_bytes);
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
                    rc.report_swap();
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

    // `rc` drops before `client` (declared later), freeing the render context first.
    let _ = set_len_written;
    Ok(())
}
