//! libSystem: the C library and maths calls Pounce makes.

use core::ffi::{c_char, c_int, c_void};

#[link(name = "System")]
unsafe extern "C" {
    pub fn malloc(size: usize) -> *mut c_void;
    pub fn calloc(count: usize, size: usize) -> *mut c_void;
    pub fn realloc(ptr: *mut c_void, size: usize) -> *mut c_void;
    pub fn free(ptr: *mut c_void);
    pub fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
    pub fn posix_memalign(out: *mut *mut c_void, alignment: usize, size: usize) -> i32;
    pub fn abort() -> !;
    pub fn exit(status: i32) -> !;

    pub fn snprintf(buffer: *mut c_char, size: usize, format: *const c_char, ...) -> c_int;
    pub fn getenv(name: *const c_char) -> *const c_char;
    pub fn getpid() -> i32;
    pub fn clock_gettime_nsec_np(clock: u32) -> u64;

    pub fn open(path: *const c_char, flags: i32, ...) -> i32;
    pub fn close(fd: i32) -> i32;
    pub fn read(fd: i32, buffer: *mut c_void, count: usize) -> isize;
    pub fn write(fd: i32, buffer: *const c_void, count: usize) -> isize;
    pub fn access(path: *const c_char, mode: i32) -> i32;
    pub fn usleep(microseconds: u32) -> i32;
    pub fn __error() -> *mut i32;

    pub safe fn floor(x: f64) -> f64;
    pub safe fn ceil(x: f64) -> f64;
    pub safe fn round(x: f64) -> f64;
    pub safe fn fabs(x: f64) -> f64;
    pub safe fn fmod(x: f64, y: f64) -> f64;
    pub safe fn sqrt(x: f64) -> f64;
    pub safe fn cbrt(x: f64) -> f64;
    pub safe fn pow(x: f64, y: f64) -> f64;
    pub safe fn exp(x: f64) -> f64;
    pub safe fn log(x: f64) -> f64;
    pub safe fn log10(x: f64) -> f64;
    pub safe fn log2(x: f64) -> f64;
    pub safe fn sin(x: f64) -> f64;
    pub safe fn cos(x: f64) -> f64;
    pub safe fn asin(x: f64) -> f64;
    pub safe fn acos(x: f64) -> f64;
    pub safe fn atan(x: f64) -> f64;
    pub safe fn sinh(x: f64) -> f64;
    pub safe fn cosh(x: f64) -> f64;
    pub safe fn tanh(x: f64) -> f64;
    pub safe fn asinh(x: f64) -> f64;
    pub safe fn acosh(x: f64) -> f64;
    pub safe fn atanh(x: f64) -> f64;
    pub safe fn tgamma(x: f64) -> f64;
}

pub const O_RDONLY: i32 = 0;
pub const F_OK: i32 = 0;
pub const EPERM: i32 = 1;
pub const ENOENT: i32 = 2;
pub const EINTR: i32 = 4;
pub const EACCES: i32 = 13;
pub const CLOCK_UPTIME_RAW: u32 = 8;

pub fn errno() -> i32 {
    unsafe { *__error() }
}

/// Seconds on the clock that stops while the Mac sleeps (CACurrentMediaTime's).
pub fn uptime_seconds() -> f64 {
    unsafe { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) as f64 / 1e9 }
}

/// A NUL-terminated copy of `s`, for C calls.
pub fn c_path(s: &str) -> alloc::vec::Vec<u8> {
    let mut out = alloc::vec::Vec::with_capacity(s.len() + 1);
    out.extend_from_slice(s.as_bytes());
    out.push(0);
    out
}

/// Whether a file exists at `path` (following symbolic links, like FileManager.fileExists).
pub fn file_exists(path: &str) -> bool {
    let path = c_path(path);
    unsafe { access(path.as_ptr().cast(), F_OK) == 0 }
}
