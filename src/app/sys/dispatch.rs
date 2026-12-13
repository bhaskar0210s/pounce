//! libdispatch: the main queue, background queues, repeating timers, and work at a chosen quality
//! of service.

use alloc::boxed::Box;
use core::ffi::{CStr, c_char, c_void};

use super::objc::{Block, Pool, _Block_release};

pub const QOS_CLASS_USER_INITIATED: u32 = 0x19;
pub const QOS_CLASS_UTILITY: u32 = 0x11;
pub const QOS_CLASS_BACKGROUND: u32 = 0x09;
const DISPATCH_BLOCK_ENFORCE_QOS_CLASS: usize = 0x20;

unsafe extern "C" {
    static _dispatch_main_q: u8;
    fn dispatch_async_f(queue: *mut c_void, context: *mut c_void, work: unsafe extern "C" fn(*mut c_void));
    fn dispatch_sync_f(queue: *mut c_void, context: *mut c_void, work: unsafe extern "C" fn(*mut c_void));
    fn dispatch_after_f(when: u64, queue: *mut c_void, context: *mut c_void, work: unsafe extern "C" fn(*mut c_void));
    fn dispatch_async(queue: *mut c_void, block: *const c_void);
    fn dispatch_time(when: u64, delta: i64) -> u64;
    fn dispatch_queue_create(label: *const c_char, attributes: *mut c_void) -> *mut c_void;
    fn dispatch_queue_attr_make_with_qos_class(attributes: *mut c_void, qos: u32, priority: i32) -> *mut c_void;
    fn dispatch_block_create_with_qos_class(flags: usize, qos: u32, priority: i32, block: *const c_void) -> *mut c_void;
    fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
    static _dispatch_source_type_timer: u8;
    fn dispatch_source_create(kind: *const c_void, handle: usize, mask: usize, queue: *mut c_void) -> *mut c_void;
    fn dispatch_source_set_timer(source: *mut c_void, start: u64, interval: u64, leeway: u64);
    fn dispatch_source_set_event_handler_f(source: *mut c_void, handler: unsafe extern "C" fn(*mut c_void));
    fn dispatch_set_context(object: *mut c_void, context: *mut c_void);
    fn dispatch_resume(object: *mut c_void);
}

/// A dispatch queue. Queues made here live for the rest of the process.
#[derive(Clone, Copy)]
pub struct Queue(*mut c_void);

unsafe impl Send for Queue {}

impl Queue {
    pub fn main() -> Queue {
        Queue(&raw const _dispatch_main_q as *mut c_void)
    }

    /// The shared concurrent queue at `qos`.
    pub fn global(qos: u32) -> Queue {
        Queue(unsafe { dispatch_get_global_queue(qos as isize, 0) })
    }

    /// A serial queue at `qos`.
    pub fn serial(label: &'static CStr, qos: u32) -> Queue {
        unsafe {
            let attributes = dispatch_queue_attr_make_with_qos_class(core::ptr::null_mut(), qos, 0);
            Queue(dispatch_queue_create(label.as_ptr(), attributes))
        }
    }

    /// Runs `work` on this queue, inside an autorelease pool.
    pub fn run<F: FnOnce() + Send + 'static>(self, work: F) {
        let context = Box::into_raw(Box::new(work));
        unsafe { dispatch_async_f(self.0, context.cast(), trampoline::<F>) }
    }

    /// Runs `work` on this queue and waits for it.
    pub fn run_sync<F: FnOnce()>(self, work: F) {
        let context = Box::into_raw(Box::new(work));
        unsafe { dispatch_sync_f(self.0, context.cast(), trampoline::<F>) }
    }

    /// Runs `work` on this queue after `seconds`.
    pub fn run_after<F: FnOnce() + Send + 'static>(self, seconds: f64, work: F) {
        let context = Box::into_raw(Box::new(work));
        unsafe {
            let when = dispatch_time(0, (seconds * 1e9) as i64);
            dispatch_after_f(when, self.0, context.cast(), trampoline::<F>)
        }
    }

    /// Runs `work` on this queue at `qos`, even if the queue's own QoS is lower. Waiting work on
    /// a serial queue also lifts whatever runs ahead of it to this QoS.
    pub fn run_at<F: FnOnce() + Send + 'static>(self, qos: u32, work: F) {
        let context = Box::into_raw(Box::new(work));
        unsafe extern "C" fn invoke<F: FnOnce()>(block: *const Block<*mut c_void>) {
            unsafe { trampoline::<F>(Block::captured(block)) }
        }
        let literal = Block::on_stack(invoke::<F> as *const c_void, context.cast::<c_void>());
        unsafe {
            let block = dispatch_block_create_with_qos_class(
                DISPATCH_BLOCK_ENFORCE_QOS_CLASS,
                qos,
                0,
                (&raw const literal).cast(),
            );
            dispatch_async(self.0, block);
            _Block_release(block);
        }
    }
}

unsafe extern "C" fn trampoline<F: FnOnce()>(context: *mut c_void) {
    let work = unsafe { Box::from_raw(context.cast::<F>()) };
    let _pool = Pool::new();
    work();
}

/// A dispatch timer that runs for the rest of the process.
pub struct Timer(*mut c_void);

/// Calls `tick` on the main queue every `interval_ms`, starting now, for the rest of the process.
pub fn repeat_on_main(interval_ms: u64, leeway_ms: u64, tick: fn()) -> Timer {
    unsafe extern "C" fn fire(context: *mut c_void) {
        let tick: fn() = unsafe { core::mem::transmute(context) };
        let _pool = Pool::new();
        tick();
    }
    unsafe {
        let source = dispatch_source_create(
            (&raw const _dispatch_source_type_timer).cast(),
            0,
            0,
            Queue::main().0,
        );
        dispatch_set_context(source, tick as *mut c_void);
        dispatch_source_set_event_handler_f(source, fire);
        dispatch_source_set_timer(source, dispatch_time(0, 0), interval_ms * 1_000_000, leeway_ms * 1_000_000);
        dispatch_resume(source);
        Timer(source)
    }
}
