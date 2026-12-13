//! Pounce: a small, fast app launcher for macOS.
//!
//! This library is the part of Pounce that knows nothing about AppKit: the calculator, the fuzzy
//! matching and ranking of names, the order of past choices, reading notes from Notes' database,
//! and the editing of the search line. It runs without Rust's standard library: the C library is
//! reached through the bindings in `os`, and memory comes from the system allocator.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod calc;
pub mod editor;
pub mod fuzzy;
pub mod notes;
pub mod os;
pub mod rank;
pub mod text;

#[cfg(test)]
mod tests;

#[cfg(not(test))]
mod runtime {
    use core::alloc::{GlobalAlloc, Layout};
    use core::ffi::c_void;
    use core::ptr;

    use crate::os;

    /// The system malloc, which already aligns to 16 bytes.
    struct Malloc;

    const MALLOC_ALIGN: usize = 16;

    unsafe impl GlobalAlloc for Malloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            unsafe {
                if layout.align() <= MALLOC_ALIGN {
                    return os::malloc(layout.size()).cast();
                }
                let mut out: *mut c_void = ptr::null_mut();
                if os::posix_memalign(&mut out, layout.align(), layout.size()) != 0 {
                    return ptr::null_mut();
                }
                out.cast()
            }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            unsafe {
                if layout.align() <= MALLOC_ALIGN {
                    return os::calloc(1, layout.size()).cast();
                }
                let p = self.alloc(layout);
                if !p.is_null() {
                    ptr::write_bytes(p, 0, layout.size());
                }
                p
            }
        }

        unsafe fn dealloc(&self, p: *mut u8, _: Layout) {
            unsafe { os::free(p.cast()) }
        }

        unsafe fn realloc(&self, p: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            unsafe {
                if layout.align() <= MALLOC_ALIGN {
                    return os::realloc(p.cast(), new_size).cast();
                }
                let new = self.alloc(Layout::from_size_align_unchecked(new_size, layout.align()));
                if !new.is_null() {
                    ptr::copy_nonoverlapping(p, new, layout.size().min(new_size));
                    os::free(p.cast());
                }
                new
            }
        }
    }

    #[global_allocator]
    static ALLOCATOR: Malloc = Malloc;

    #[panic_handler]
    fn panic(_: &core::panic::PanicInfo) -> ! {
        unsafe { os::abort() }
    }

    /// The prebuilt `alloc` refers to this even though nothing unwinds (panics abort); release
    /// builds optimise the reference away, debug builds need it.
    #[unsafe(no_mangle)]
    extern "C" fn rust_eh_personality() {}
}
