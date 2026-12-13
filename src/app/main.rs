//! Pounce: a small, fast app launcher for macOS. Press ⌘Space, type a few letters of an app you
//! added, press Return.
//!
//! The calculator, matching and line editing are the `pounce` library; this is the AppKit app
//! around it, reached through the small hand-written bindings in `sys`. Like the library, it runs
//! without Rust's standard library.

#![no_std]
#![no_main]
// The bindings in `sys` cover a little more than the app uses.
#![allow(dead_code)]

extern crate alloc;
extern crate pounce;

#[macro_use]
mod sys;
mod catalog;
mod defaults;
mod delegate;
mod draw;
mod field;
#[cfg(feature = "harness")]
mod harness;
mod hotkey;
mod list;
mod popup;
mod settings;

use core::cell::OnceCell;

pub use delegate::app;

/// A value only the main thread touches.
pub struct MainThread<T>(pub T);
unsafe impl<T> Sync for MainThread<T> {}

/// Whether POUNCE_TRACE is set: timings and shortcut changes go to the system log.
pub fn tracing() -> bool {
    static TRACING: MainThread<OnceCell<bool>> = MainThread(OnceCell::new());
    *TRACING.0.get_or_init(|| !unsafe { pounce::os::getenv(c"POUNCE_TRACE".as_ptr()) }.is_null())
}

/// One line on standard output, for the test copy.
pub fn harness_reply(text: &str) {
    let mut line = alloc::vec::Vec::with_capacity(text.len() + 1);
    line.extend_from_slice(text.as_bytes());
    line.push(b'\n');
    let mut written = 0;
    while written < line.len() {
        let n = unsafe { pounce::os::write(1, line[written..].as_ptr().cast(), line.len() - written) };
        if n <= 0 {
            break;
        }
        written += n as usize;
    }
}

#[unsafe(no_mangle)]
extern "C" fn main(_: i32, _: *const *const core::ffi::c_char) -> i32 {
    delegate::run()
}
