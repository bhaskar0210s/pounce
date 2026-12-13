//! AppKit, Foundation and ServiceManagement: constants and the few C functions. The values were
//! checked against the macOS 27 SDK headers.

use super::cg::CGRect;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NSRange {
    pub location: usize,
    pub length: usize,
}
use super::objc::Id;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    pub static NSFontAttributeName: Id;
    pub static NSForegroundColorAttributeName: Id;
    pub static NSFontWeightRegular: f64;
    pub static NSFontWeightMedium: f64;
    pub static NSFontWeightSemibold: f64;
    pub static NSFontWeightBold: f64;

    pub static NSPasteboardNameGeneral: Id;
    pub static NSPasteboardTypeString: Id;
    pub static NSPasteboardTypeRTF: Id;
    pub static NSPasteboardTypeHTML: Id;
    pub static NSPasteboardTypePNG: Id;
    pub static NSPasteboardTypeTIFF: Id;
    pub static NSPasteboardTypeFileURL: Id;

    pub static NSAccessibilityButtonRole: Id;
    pub static NSAccessibilityStaticTextRole: Id;
    pub static NSAccessibilityListRole: Id;
    pub static NSAccessibilityTextFieldRole: Id;
    pub static NSAccessibilitySearchFieldSubrole: Id;
    pub static NSAccessibilityCheckBoxRole: Id;
    pub static NSAccessibilitySwitchSubrole: Id;
    pub static NSAccessibilityIncrementorRole: Id;
    pub static NSAccessibilityGroupRole: Id;
    pub static NSAccessibilityImageRole: Id;
    pub static NSAccessibilitySelectedChildrenChangedNotification: Id;
    pub static NSAccessibilitySelectedTextChangedNotification: Id;
    pub static NSAccessibilityAnnouncementRequestedNotification: Id;
    pub static NSAccessibilityAnnouncementKey: Id;
    pub static NSAccessibilityPriorityKey: Id;

    pub fn NSRectFill(rect: CGRect);
    pub fn NSRectFillUsingOperation(rect: CGRect, operation: usize);
    pub fn NSBeep();
    pub fn NSAccessibilityPostNotification(element: Id, notification: Id);
    pub fn NSAccessibilityPostNotificationWithUserInfo(element: Id, notification: Id, info: Id);
}

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    pub static NSRunLoopCommonModes: Id;
    pub fn NSLog(format: Id, ...);
    pub static NSURLLocalizedNameKey: Id;
    pub fn NSHomeDirectory() -> Id;
    pub fn NSIntersectionRange(a: NSRange, b: NSRange) -> NSRange;
    pub fn NSSearchPathForDirectoriesInDomains(directory: usize, domains: usize, expand: bool) -> Id;
}

// SMAppService lives here; linking makes the class available.
#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

pub const NS_UTF8_STRING_ENCODING: usize = 4;
pub const NS_ORDERED_ASCENDING: isize = -1;
pub const NS_NUMBER_FORMATTER_DECIMAL_STYLE: usize = 1;
pub const NS_ORDERED_DESCENDING: isize = 1;
pub const NS_COMPOSITING_OPERATION_COPY: usize = 1;
pub const NS_ISO_LATIN1_STRING_ENCODING: usize = 5;
pub const NS_APPLICATION_ACTIVATION_POLICY_ACCESSORY: isize = 1;
pub const NS_TERMINATE_NOW: usize = 1;
pub const NS_TERMINATE_LATER: usize = 2;

pub const NS_WINDOW_STYLE_MASK_BORDERLESS: usize = 0;
pub const NS_WINDOW_STYLE_MASK_NONACTIVATING_PANEL: usize = 1 << 7;
pub const NS_BACKING_STORE_BUFFERED: usize = 2;
pub const NS_WINDOW_DEPTH_TWENTYFOUR_BIT_RGB: i32 = 0x208;
pub const NS_POP_UP_MENU_WINDOW_LEVEL: isize = 101;
pub const NS_WINDOW_ANIMATION_BEHAVIOR_NONE: isize = 2;
pub const NS_WINDOW_COLLECTION_BEHAVIOR_MOVE_TO_ACTIVE_SPACE: usize = 1 << 1;
pub const NS_WINDOW_COLLECTION_BEHAVIOR_TRANSIENT: usize = 1 << 3;
pub const NS_WINDOW_COLLECTION_BEHAVIOR_IGNORES_CYCLE: usize = 1 << 6;
pub const NS_WINDOW_COLLECTION_BEHAVIOR_FULL_SCREEN_AUXILIARY: usize = 1 << 8;
pub const NS_VISUAL_EFFECT_MATERIAL_MENU: isize = 5;
pub const NS_VISUAL_EFFECT_STATE_ACTIVE: isize = 1;
pub const NS_VISUAL_EFFECT_BLENDING_MODE_BEHIND_WINDOW: isize = 0;
pub const NS_IMAGE_RESIZING_MODE_STRETCH: isize = 1;
pub const NS_VIEW_WIDTH_SIZABLE: usize = 2;
pub const NS_VIEW_HEIGHT_SIZABLE: usize = 16;
pub const NS_VIEW_LAYER_CONTENTS_REDRAW_ON_SET_NEEDS_DISPLAY: isize = 1;

pub const NS_EVENT_MODIFIER_FLAG_SHIFT: usize = 1 << 17;
pub const NS_EVENT_MODIFIER_FLAG_CONTROL: usize = 1 << 18;
pub const NS_EVENT_MODIFIER_FLAG_OPTION: usize = 1 << 19;
pub const NS_EVENT_MODIFIER_FLAG_COMMAND: usize = 1 << 20;
pub const NS_EVENT_TYPE_KEY_DOWN: usize = 10;

pub const NS_PASTEBOARD_ACCESS_BEHAVIOR_ASK: isize = 1;
pub const NS_PASTEBOARD_ACCESS_BEHAVIOR_ALWAYS_DENY: isize = 3;

pub const NS_TRACKING_MOUSE_ENTERED_AND_EXITED: usize = 0x01;
pub const NS_TRACKING_MOUSE_MOVED: usize = 0x02;
pub const NS_TRACKING_ACTIVE_ALWAYS: usize = 0x80;
pub const NS_TRACKING_IN_VISIBLE_RECT: usize = 0x200;

pub const NS_LINE_CAP_STYLE_ROUND: usize = 1;
pub const NS_LINE_JOIN_STYLE_ROUND: usize = 1;
pub const NS_TEXT_INPUT_TRAIT_TYPE_NO: isize = 1;
pub const NS_WRITING_TOOLS_BEHAVIOR_NONE: isize = -1;
pub const NS_ACCESSIBILITY_PRIORITY_HIGH: isize = 90;
pub const NS_NOT_FOUND: isize = isize::MAX;

pub const NS_APPLICATION_SUPPORT_DIRECTORY: usize = 14;
pub const NS_ITEM_REPLACEMENT_DIRECTORY: usize = 99;
pub const NS_USER_DOMAIN_MASK: usize = 1;

pub const SM_APP_SERVICE_STATUS_NOT_REGISTERED: isize = 0;
pub const SM_APP_SERVICE_STATUS_ENABLED: isize = 1;
pub const SM_APP_SERVICE_STATUS_REQUIRES_APPROVAL: isize = 2;
pub const SM_APP_SERVICE_STATUS_NOT_FOUND: isize = 3;

// Virtual key codes (Carbon's kVK_…).
pub const KVK_ANSI_A: u16 = 0;
pub const KVK_ANSI_D: u16 = 2;
pub const KVK_ANSI_F: u16 = 3;
pub const KVK_ANSI_H: u16 = 4;
pub const KVK_ANSI_X: u16 = 7;
pub const KVK_ANSI_C: u16 = 8;
pub const KVK_ANSI_V: u16 = 9;
pub const KVK_ANSI_B: u16 = 11;
pub const KVK_ANSI_Q: u16 = 12;
pub const KVK_ANSI_W: u16 = 13;
pub const KVK_ANSI_E: u16 = 14;
pub const KVK_ANSI_K: u16 = 40;
pub const KVK_ANSI_COMMA: u16 = 43;
pub const KVK_ANSI_N: u16 = 45;
pub const KVK_ANSI_P: u16 = 35;
pub const KVK_DIGITS: [u16; 9] = [18, 19, 20, 21, 23, 22, 26, 28, 25];
pub const KVK_KEYPAD_DIGITS: [u16; 9] = [83, 84, 85, 86, 87, 88, 89, 91, 92];
pub const KVK_ANSI_KEYPAD_ENTER: u16 = 76;
pub const KVK_RETURN: u16 = 36;
pub const KVK_TAB: u16 = 48;
pub const KVK_SPACE: u16 = 49;
pub const KVK_DELETE: u16 = 51;
pub const KVK_FORWARD_DELETE: u16 = 117;
pub const KVK_ESCAPE: u16 = 53;
pub const KVK_LEFT_ARROW: u16 = 123;
pub const KVK_RIGHT_ARROW: u16 = 124;
pub const KVK_DOWN_ARROW: u16 = 125;
pub const KVK_UP_ARROW: u16 = 126;
pub const KVK_HOME: u16 = 115;
pub const KVK_END: u16 = 119;
pub const KVK_PAGE_UP: u16 = 116;
pub const KVK_PAGE_DOWN: u16 = 121;
/// F1…F20 in order.
pub const KVK_FUNCTION_KEYS: [u16; 20] =
    [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90];
