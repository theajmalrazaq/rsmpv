//! Frame buffers and the small set of memory operations that need `unsafe`.
//!
//! The rest of the render code deals in ordinary slices and `Vec<u8>`.

use rune::native_surface::PlaneRecycler;
use std::alloc::{alloc, dealloc, Layout};
use std::ptr;
use std::sync::Mutex;

/// 64-byte aligned scratch buffer for libmpv's software renderer (SIMD-friendly stride/pointer).
pub(crate) struct AlignedBuf {
    ptr: *mut u8,
    layout: Layout,
}

impl AlignedBuf {
    pub(crate) fn new(len: usize) -> Self {
        let layout = Layout::from_size_align(len.max(64), 64).expect("valid aligned layout");
        // Every byte is written by mpv before it is read, so no zeroing is needed.
        let ptr = unsafe { alloc(layout) };
        assert!(
            !ptr.is_null(),
            "out of memory allocating video render buffer"
        );
        Self { ptr, layout }
    }

    pub(crate) fn as_mut_ptr(&self) -> *mut u8 {
        self.ptr
    }

    /// Copy `rows` tightly packed rows out of this strided scratch buffer.
    pub(crate) fn copy_rows_to(
        &self,
        out: &mut Vec<u8>,
        rows: usize,
        stride: usize,
        row_bytes: usize,
    ) {
        let total = rows * row_bytes;
        // SAFETY: the caller rendered `rows * stride` bytes into this buffer; each row copy
        // reads within that region and writes exactly `total` bytes into `out`'s capacity.
        unsafe {
            out.set_len(total);
            for y in 0..rows {
                ptr::copy_nonoverlapping(
                    self.ptr.add(y * stride),
                    out.as_mut_ptr().add(y * row_bytes),
                    row_bytes,
                );
            }
        }
    }
}

impl Drop for AlignedBuf {
    fn drop(&mut self) {
        unsafe { dealloc(self.ptr, self.layout) }
    }
}

/// Mark `len` bytes of `buf` as initialized after mpv or GL wrote them.
///
/// Call only after the producer (mpv or GL) successfully wrote at least `len` bytes.
pub(crate) fn set_len_written(buf: &mut Vec<u8>, len: usize) {
    debug_assert!(len <= buf.capacity());
    // SAFETY: callers only invoke this after the render call succeeded, so the bytes are
    // initialized; the assertion guards the capacity invariant in debug builds.
    unsafe { buf.set_len(len) };
}

/// Flip rows in place (GL readback is bottom-up; Rune byte frames are top-down).
pub(crate) fn flip_rows(buf: &mut [u8], rows: usize, row_bytes: usize) {
    for y in 0..rows / 2 {
        let (top, bottom) = buf.split_at_mut((rows - 1 - y) * row_bytes);
        let top_row = &mut top[y * row_bytes..(y + 1) * row_bytes];
        let bottom_row = &mut bottom[..row_bytes];
        top_row.swap_with_slice(bottom_row);
    }
}

/// Recycles `Vec<u8>` frame buffers that Rune is done with, avoiding a fresh allocation
/// for every video frame.
#[derive(Default)]
pub(crate) struct PlanePool {
    free: Mutex<Vec<Vec<u8>>>,
}

impl PlanePool {
    pub(crate) fn take(&self, len: usize) -> Vec<u8> {
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        while let Some(mut buf) = free.pop() {
            if buf.capacity() >= len {
                buf.clear();
                return buf;
            }
        }
        Vec::with_capacity(len)
    }

    pub(crate) fn put(&self, mut buf: Vec<u8>) {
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
