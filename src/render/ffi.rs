//! Safe wrapper around libmpv's render C API.
//!
//! Every raw `mpv_render_*` call and the update callback trampoline live in this module.

use crate::render::egl::EglGetProcAddress;
use crate::render::Wake;
use libmpv2::Mpv;
use libmpv2_sys as sys;
use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;

const GL_RGBA8: i32 = 0x8058;

fn render_param(type_: u32, data: *mut c_void) -> sys::mpv_render_param {
    sys::mpv_render_param { type_, data }
}

struct ProcAddr {
    get_proc_address: EglGetProcAddress,
}

unsafe extern "C" fn mpv_get_proc(ctx: *mut c_void, name: *const libc::c_char) -> *mut c_void {
    if ctx.is_null() || name.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `ctx` is the live `ProcAddr` owned by the render context for its lifetime.
    let pa = unsafe { &*(ctx as *const ProcAddr) };
    // SAFETY: the EGL entry point is called with mpv's valid C string.
    unsafe { (pa.get_proc_address)(name) as *mut c_void }
}

/// Owns a live `mpv_render_context` and frees it (and its callback) on drop.
pub(crate) struct RenderContext {
    rc: *mut sys::mpv_render_context,
    _proc_addr: Option<Box<ProcAddr>>,
    render_fd: i32,
}

impl RenderContext {
    pub(crate) fn new_software(client: &Mpv, wake: &Arc<Wake>) -> Result<Self, String> {
        let mut api = *b"sw\0";
        let mut params = [
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                api.as_mut_ptr() as *mut c_void,
            ),
            render_param(0, ptr::null_mut()),
        ];
        let mut rc: *mut sys::mpv_render_context = ptr::null_mut();
        // SAFETY: `client` is live and `params` is a valid null-terminated parameter array.
        let err = unsafe {
            sys::mpv_render_context_create(&mut rc, client.ctx.as_ptr(), params.as_mut_ptr())
        };
        if err < 0 || rc.is_null() {
            return Err(format!("mpv software render context: error {err}"));
        }
        let ctx = Self {
            rc,
            _proc_addr: None,
            render_fd: -1,
        };
        ctx.set_update_callback(wake);
        Ok(ctx)
    }

    pub(crate) fn new_opengl(
        client: &Mpv,
        get_proc_address: EglGetProcAddress,
        render_fd: i32,
        wake: &Arc<Wake>,
    ) -> Result<Self, String> {
        let proc_addr = Box::new(ProcAddr { get_proc_address });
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
        // SAFETY: the GL context is current on this thread and all parameter pointers stay
        // valid for the duration of the call.
        let err = unsafe {
            sys::mpv_render_context_create(&mut rc, client.ctx.as_ptr(), params_vec.as_mut_ptr())
        };
        if err < 0 || rc.is_null() {
            if render_fd >= 0 {
                // SAFETY: we own the descriptor passed in by the caller.
                unsafe { libc::close(render_fd) };
            }
            return Err(format!("mpv OpenGL render context: error {err}"));
        }
        let ctx = Self {
            rc,
            _proc_addr: Some(proc_addr),
            render_fd,
        };
        ctx.set_update_callback(wake);
        Ok(ctx)
    }

    fn set_update_callback(&self, wake: &Arc<Wake>) {
        // SAFETY: `wake` outlives the context (the render thread owns the Arc until after
        // `RenderContext` is dropped and clears the callback).
        unsafe {
            sys::mpv_render_context_set_update_callback(
                self.rc,
                Some(on_mpv_update),
                Arc::as_ptr(wake) as *mut c_void,
            );
        }
    }

    pub(crate) fn update(&self) -> u64 {
        // SAFETY: `self.rc` is a live render context owned by this value.
        unsafe { sys::mpv_render_context_update(self.rc) }
    }

    pub(crate) fn report_swap(&self) {
        // SAFETY: called after a successful render on the owning thread.
        unsafe { sys::mpv_render_context_report_swap(self.rc) }
    }

    /// Render into a caller-provided `bgr0` buffer of `stride * h` bytes.
    pub(crate) fn render_software(&self, w: u32, h: u32, stride: usize, dst: *mut u8) -> i32 {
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
            render_param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_POINTER,
                dst as *mut c_void,
            ),
            render_param(0, ptr::null_mut()),
        ];
        // SAFETY: `dst` points to at least `stride * h` writable bytes (caller contract).
        unsafe { sys::mpv_render_context_render(self.rc, render_params.as_mut_ptr()) }
    }

    /// Render into an OpenGL FBO (RGBA8, vertically flipped so row 0 is the top video row).
    pub(crate) fn render_opengl(&self, fbo: i32, w: u32, h: u32) -> i32 {
        let mut fbo = sys::mpv_opengl_fbo {
            fbo,
            w: w as i32,
            h: h as i32,
            internal_format: GL_RGBA8,
        };
        let mut flip: libc::c_int = 1;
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
        // SAFETY: the GL context is current on this thread and `fbo` is a complete FBO.
        unsafe { sys::mpv_render_context_render(self.rc, params.as_mut_ptr()) }
    }
}

impl Drop for RenderContext {
    fn drop(&mut self) {
        // SAFETY: we own the render context; clear the callback before freeing it.
        unsafe {
            sys::mpv_render_context_set_update_callback(self.rc, None, ptr::null_mut());
            sys::mpv_render_context_free(self.rc);
        }
        if self.render_fd >= 0 {
            // SAFETY: `render_fd` was opened by us and is owned by this value.
            unsafe { libc::close(self.render_fd) };
        }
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
