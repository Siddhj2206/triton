//! How the C allocator holds memory the program has freed.
//!
//! glibc serves an allocation larger than its mmap threshold with its own
//! mapping, unmapped on free. By default the threshold rises to the size of
//! each such block freed, up to 32 MiB, so once one decoded picture is freed,
//! later pictures and their decoder scratch land in the per-thread heaps,
//! which fragment and are never given back. Trying wallpapers in the picker
//! left a shell at hundreds of megabytes that way. Fixing the threshold keeps
//! every large buffer in a mapping of its own, and fewer heaps leave less
//! free space scattered between threads.

#![allow(
    unsafe_code,
    reason = "FFI to glibc's mallopt and malloc_trim, which have no safe wrapper"
)]

#[cfg(target_env = "gnu")]
mod glibc {
    use std::ffi::c_int;

    // From glibc's <malloc.h>.
    const M_TRIM_THRESHOLD: c_int = -1;
    const M_MMAP_THRESHOLD: c_int = -3;
    const M_ARENA_MAX: c_int = -8;

    unsafe extern "C" {
        fn mallopt(param: c_int, value: c_int) -> c_int;
        fn malloc_trim(pad: usize) -> c_int;
    }

    pub(super) fn tune() {
        // SAFETY: mallopt takes plain integers, is thread-safe, and these
        // parameters only steer where later allocations come from.
        unsafe {
            mallopt(M_MMAP_THRESHOLD, 1024 * 1024);
            mallopt(M_TRIM_THRESHOLD, 1024 * 1024);
            mallopt(M_ARENA_MAX, 4);
        }
    }

    pub(super) fn trim() {
        // SAFETY: malloc_trim only returns free pages to the kernel; it
        // takes the allocator's own locks.
        unsafe {
            malloc_trim(0);
        }
    }
}

/// Keep large buffers out of the allocator's heaps, so what is freed goes
/// back to the system. Call first thing in `main`, before threads start.
pub fn tune_allocator() {
    #[cfg(target_env = "gnu")]
    glibc::tune();
}

/// Give the system back every free page the allocator still holds. Costs a
/// walk over its heaps: for after a burst of work, not every frame.
pub fn trim_allocator() {
    #[cfg(target_env = "gnu")]
    glibc::trim();
}
