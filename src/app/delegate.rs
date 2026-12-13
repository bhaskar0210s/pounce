//! The application: what happens at launch and on reopen, and the objects that live for the whole
//! run (the catalog and the window).

use alloc::string::String;
use core::cell::OnceCell;
use core::ffi::c_void;
use core::ptr;

use crate::catalog::{Catalog, home};
use crate::defaults;
#[cfg(not(feature = "harness"))]
use crate::defaults::Key;
use crate::popup::Popup;
#[cfg(not(feature = "harness"))]
use crate::popup::ICON_POINTS;
use crate::sys::appkit::*;
#[cfg(not(feature = "harness"))]
use crate::sys::dispatch::Queue;
use crate::sys::objc::*;
use crate::MainThread;
#[cfg(not(feature = "harness"))]
use crate::hotkey;

pub struct App {
    pub popup: Popup,
    /// The application's delegate, also the delegate of the window.
    pub delegate: Obj,
}

static APP: MainThread<OnceCell<App>> = MainThread(OnceCell::new());

/// The application's objects, once it has finished launching.
pub fn app() -> &'static App {
    APP.0.get().unwrap_or_else(|| unsafe { pounce::os::abort() })
}

pub fn try_app() -> Option<&'static App> {
    APP.0.get()
}

fn bundle() -> Id {
    unsafe { msg![cls!(NSBundle), mainBundle] }
}

/// A string from the app's Info.plist.
pub fn info_value(key: &str) -> Option<String> {
    unsafe {
        let key = ns_string(key);
        let value: Id = msg![bundle(), objectForInfoDictionaryKey: key.id()];
        if value.is_null() {
            return None;
        }
        let is_string: bool = msg![value, isKindOfClass: cls!(NSString)];
        is_string.then(|| rust_string(value))
    }
}

pub fn bundle_version() -> String {
    info_value("CFBundleShortVersionString").unwrap_or_default()
}

pub fn bundle_path() -> String {
    unsafe { rust_string(msg![bundle(), bundlePath]) }
}

fn installed_in_applications() -> bool {
    let path = bundle_path();
    let mut user_applications = home();
    user_applications.push_str("/Applications/");
    path.starts_with("/Applications/") || path.starts_with(&user_applications)
}

fn main_app_service() -> Id {
    unsafe { msg![cls!(SMAppService), mainAppService] }
}

pub fn login_item_status() -> isize {
    unsafe { msg![main_app_service(), status] }
}

/// Turns launch at login on or off; asks for approval in System Settings when macOS wants it.
pub fn set_login_item(on: bool) {
    unsafe {
        let service = main_app_service();
        let ok: bool = if on {
            msg![service, registerAndReturnError: ptr::null_mut::<Id>()]
        } else {
            msg![service, unregisterAndReturnError: ptr::null_mut::<Id>()]
        };
        if !ok && login_item_status() == SM_APP_SERVICE_STATUS_REQUIRES_APPROVAL {
            call![cls!(SMAppService), openSystemSettingsLoginItems];
        }
    }
}

pub fn terminate() {
    unsafe {
        let app: Id = msg![cls!(NSApplication), sharedApplication];
        call![app, terminate: NIL];
    }
}

/// The sharpest screen's scale, for drawing icons ahead of time.
fn largest_scale() -> f64 {
    unsafe {
        let screens: Id = msg![cls!(NSScreen), screens];
        let count: usize = msg![screens, count];
        let mut largest: Option<f64> = None;
        for i in 0..count {
            let screen: Id = msg![screens, objectAtIndex: i];
            let scale: f64 = msg![screen, backingScaleFactor];
            largest = Some(largest.map_or(scale, |l: f64| l.max(scale)));
        }
        largest.unwrap_or(2.0)
    }
}

unsafe extern "C" fn did_finish_launching(delegate: Id, _: Sel, _: Id) {
    if try_app().is_some() {
        return;
    }
    defaults::register();
    let mut catalog = Catalog::new();
    catalog.load();
    let app = App {
        popup: Popup::new(catalog),
        delegate: unsafe { Obj::from_borrowed(delegate) }.unwrap_or_else(|| unsafe { pounce::os::abort() }),
    };
    if APP.0.set(app).is_err() {
        unsafe { pounce::os::abort() };
    }

    #[cfg(feature = "harness")]
    {
        crate::harness::start();
    }
    #[cfg(not(feature = "harness"))]
    {
        let app = crate::app();
        let (key_code, modifiers) = hotkey::saved();
        hotkey::register(key_code, modifiers);

        // Launch at login is on unless it was turned off in Settings. A new version can lose its
        // login item (macOS ties it to the app's signature and then reports it as not found), so
        // Pounce asks again when it's missing.
        let status = login_item_status();
        let missing = status == SM_APP_SERVICE_STATUS_NOT_REGISTERED || status == SM_APP_SERVICE_STATUS_NOT_FOUND;
        if installed_in_applications() && defaults::bool(Key::LaunchAtLogin) && missing {
            let _: bool = unsafe { msg![main_app_service(), registerAndReturnError: ptr::null_mut::<Id>()] };
        }
        let no_apps = app.popup.catalog.borrow().apps.is_empty();
        if !defaults::bool(Key::LaunchedBefore) || no_apps || !hotkey::registered() {
            defaults::set_bool(Key::LaunchedBefore, true);
            app.popup.show_settings(); // there is no menu bar icon: show how to add apps
        }
        // The icons are drawn ahead of time, so the first search is as quick as any other.
        Queue::main().run(|| {
            crate::app().popup.catalog.borrow_mut().prepare_icons(ICON_POINTS, largest_scale());
        });
    }
}

// Opening Pounce again (from Finder, for example) shows its settings.
unsafe extern "C" fn should_handle_reopen(_: Id, _: Sel, _: Id, _: bool) -> bool {
    if let Some(app) = try_app() {
        app.popup.show_settings();
    }
    false
}

unsafe extern "C" fn window_did_resign_key(_: Id, _: Sel, _: Id) {
    if let Some(app) = try_app() {
        app.popup.close();
    }
}

fn delegate_class() -> Id {
    static CLASS: MainThread<OnceCell<usize>> = MainThread(OnceCell::new());
    *CLASS.0.get_or_init(|| register_delegate_class() as usize) as Id
}

fn register_delegate_class() -> Id {
    unsafe {
        let mut d = ClassDecl::new(c"PNAppDelegate", cls!(NSObject));
        d.protocol(c"NSApplicationDelegate");
        d.protocol(c"NSWindowDelegate");
        d.method(sel!("applicationDidFinishLaunching:"), did_finish_launching as *const c_void, c"v@:@");
        d.method(
            sel!("applicationShouldHandleReopen:hasVisibleWindows:"),
            should_handle_reopen as *const c_void,
            c"B@:@B",
        );
        d.method(sel!("windowDidResignKey:"), window_did_resign_key as *const c_void, c"v@:@");
        d.register()
    }
}

/// Runs the application until it quits.
pub fn run() -> i32 {
    let _pool = Pool::new();
    unsafe {
        let app: Id = msg![cls!(NSApplication), sharedApplication];
        let delegate = Obj::from_owned(msg![delegate_class(), new]).unwrap_or_else(|| pounce::os::abort());
        call![app, setDelegate: delegate.id()];
        let _: bool = msg![app, setActivationPolicy: NS_APPLICATION_ACTIVATION_POLICY_ACCESSORY];
        call![app, run];
        drop(delegate);
    }
    0
}
