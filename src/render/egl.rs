//! Surfaceless EGL + OpenGL helpers with safe wrappers around the raw FFI calls.
//!
//! This is the only module besides `render::ffi` that touches EGL/GL function pointers.

use crate::render::buffer::{flip_rows, set_len_written, PlanePool};
use libc::{c_char, c_void};
use rune::native_surface::linux;
use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::ptr;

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

pub(crate) type EglGetProcAddress = unsafe extern "system" fn(*const c_char) -> *const c_void;
type EglGetPlatformDisplay = unsafe extern "system" fn(u32, *mut c_void, *const i32) -> *mut c_void;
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

pub(crate) struct GlTarget {
    texture: u32,
    fbo: u32,
}

impl GlTarget {
    pub(crate) fn fbo(&self) -> i32 {
        self.fbo as i32
    }
}

pub(crate) struct Exported {
    pub(crate) fourcc: u32,
    pub(crate) modifier: u64,
    pub(crate) fd: OwnedFd,
    pub(crate) stride: u32,
    pub(crate) offset: u32,
}

pub(crate) struct GlEnv {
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

fn load_sym<T: Copy>(lib: *mut c_void, name: &[u8]) -> Option<T> {
    // SAFETY: `lib` is a live dlopen handle and `name` is NUL-terminated.
    let p = unsafe { libc::dlsym(lib, name.as_ptr() as *const c_char) };
    if p.is_null() {
        return None;
    }
    // SAFETY: callers only ask for symbols with the matching function pointer type.
    Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
}

fn gpa_fn<T: Copy>(gpa: EglGetProcAddress, name: &str) -> Option<T> {
    let c = CString::new(name).ok()?;
    // SAFETY: `gpa` is EGL's proc-address entry point; `c` is NUL-terminated.
    let p = unsafe { gpa(c.as_ptr()) };
    if p.is_null() {
        return None;
    }
    // SAFETY: callers only ask for GL/EGL functions with the matching pointer type.
    Some(unsafe { std::mem::transmute_copy::<*const c_void, T>(&p) })
}

fn load_gl(gpa: EglGetProcAddress) -> Result<GlFns, String> {
    macro_rules! req {
        ($name:literal) => {
            gpa_fn(gpa, $name).ok_or_else(|| format!("missing GL function {}", $name))?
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
    Some(ExportFns {
        create_image: gpa_fn(gpa, "eglCreateImageKHR")?,
        destroy_image: gpa_fn(gpa, "eglDestroyImageKHR")?,
        export_query: gpa_fn(gpa, "eglExportDMABUFImageQueryMESA")?,
        export_image: gpa_fn(gpa, "eglExportDMABUFImageMESA")?,
    })
}

fn load_fence(gpa: EglGetProcAddress, get_error: Option<EglGetError>) -> Option<FenceFns> {
    Some(FenceFns {
        create_sync: gpa_fn(gpa, "eglCreateSyncKHR")?,
        destroy_sync: gpa_fn(gpa, "eglDestroySyncKHR")?,
        dup_fd: gpa_fn(gpa, "eglDupNativeFenceFDANDROID")?,
        get_error: get_error.or_else(|| gpa_fn(gpa, "eglGetError"))?,
    })
}

impl Drop for GlEnv {
    fn drop(&mut self) {
        // SAFETY: the context/display are owned by this value and current on this thread.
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

impl GlEnv {
    pub(crate) fn new() -> Result<Self, String> {
        // SAFETY: all EGL calls use handles/types loaded from the live libEGL.so.1 and checked
        // before use; the returned context is kept current on the render thread.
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
                    ctx = create_context(dpy, ptr::null_mut(), ptr::null_mut(), attribs.as_ptr());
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

    pub(crate) fn get_proc_address(&self) -> EglGetProcAddress {
        self.get_proc_address
    }

    pub(crate) fn has_export(&self) -> bool {
        self.export.is_some()
    }

    pub(crate) fn has_fence(&self) -> bool {
        self.fence.is_some()
    }

    pub(crate) fn finish(&self) {
        // SAFETY: a GL context is current on this thread.
        unsafe { (self.gl.finish)() };
    }

    pub(crate) fn create_target(&self, w: u32, h: u32) -> Result<GlTarget, String> {
        // SAFETY: all GL calls use function pointers loaded for the current context.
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

    pub(crate) fn delete_target(&self, target: &GlTarget) {
        // SAFETY: `target` was created by this GL context.
        unsafe {
            (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, 0);
            (self.gl.delete_framebuffers)(1, &target.fbo);
            (self.gl.delete_textures)(1, &target.texture);
        }
    }

    pub(crate) fn export_target(&self, target: &GlTarget) -> Result<Exported, String> {
        let export = self.export.as_ref().ok_or("dmabuf export unavailable")?;
        // SAFETY: EGL image/export calls take the live display/context and a texture owned by
        // the current context; fds are closed on every error path.
        unsafe {
            let image = (export.create_image)(
                self.dpy,
                self.ctx,
                EGL_GL_TEXTURE_2D_KHR,
                target.texture as usize as *mut c_void,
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
    /// signaled, so Rune can sample immediately without blocking.
    pub(crate) fn export_render_fence(&self) -> Result<Option<OwnedFd>, String> {
        let Some(fence) = self.fence.as_ref() else {
            return Err("EGL_ANDROID_native_fence_sync unavailable".into());
        };
        // SAFETY: EGL sync objects/fds are created and destroyed through the live display.
        unsafe {
            (self.gl.flush)();
            let _ = (fence.get_error)();
            let sync = (fence.create_sync)(self.dpy, EGL_SYNC_NATIVE_FENCE_ANDROID, ptr::null());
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
                Ok(None)
            } else {
                Err(format!("eglDupNativeFenceFDANDROID failed ({err:#x})"))
            }
        }
    }

    /// Read the RGBA8 FBO into a pooled, top-down packed RGBA buffer.
    pub(crate) fn read_rgba(&self, target: &GlTarget, w: u32, h: u32, pool: &PlanePool) -> Vec<u8> {
        let len = w as usize * h as usize * 4;
        let mut buf = pool.take(len);
        // SAFETY: the FBO is complete and has `w * h * 4` bytes of RGBA8 data; the buffer has
        // capacity for exactly that many bytes.
        unsafe {
            (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, target.fbo);
            (self.gl.pixel_storei)(GL_PACK_ALIGNMENT, 1);
            (self.gl.read_pixels)(
                0,
                0,
                w as i32,
                h as i32,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                buf.as_mut_ptr() as *mut c_void,
            );
        }
        set_len_written(&mut buf, len);
        flip_rows(&mut buf, h as usize, w as usize * 4);
        buf
    }
}

/// Open a DRM render node for mpv's VAAPI/DRM interop. Without this mpv's direct VAAPI
/// hwdec cannot open a VA display under a surfaceless EGL context and falls back to a copy.
pub(crate) fn open_render_node() -> i32 {
    if let Some(target) = linux::import_target() {
        if let Some(path) = target.render_node {
            if let Ok(c) = CString::new(path) {
                // SAFETY: `c` is a valid NUL-terminated path.
                let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
                if fd >= 0 {
                    return fd;
                }
            }
        }
    }
    for i in 128..136 {
        let path = format!("/dev/dri/renderD{i}\0");
        // SAFETY: the string literal contains a NUL byte at the end.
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

pub(crate) fn wait_fence_ready(fd: &OwnedFd, timeout_ms: i32) -> Result<(), String> {
    let mut pfd = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: `pfd` is a valid single pollfd for the duration of the call.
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
