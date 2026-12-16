//! macOS: read the selection with the Accessibility API, fall back to a synthetic ⌘C, and paste
//! with a synthetic ⌘V. Raw FFI to system frameworks, so no extra crates.
//!
//! Status: written against Apple's documented C APIs and type-checked for
//! `aarch64-apple-darwin`, but not yet run on a Mac.

#![allow(non_upper_case_globals, non_snake_case)]

use std::ffi::{CString, c_char, c_void};
use std::time::{Duration, Instant};

use super::{CaptureError, Captured};

type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFIndex = isize;
type AXUIElementRef = *const c_void;
type AXError = i32;
type CGEventRef = *mut c_void;
type Id = *mut c_void;
type Sel = *mut c_void;

const kAXErrorSuccess: AXError = 0;
const kCFStringEncodingUTF8: u32 = 0x0800_0100;
const kCGHIDEventTap: u32 = 0;
const kCGEventFlagMaskCommand: u64 = 0x0010_0000;
/// ANSI key positions. On non-QWERTY layouts macOS still maps ⌘ + these to Copy/Paste in most apps.
const kVK_ANSI_C: u16 = 0x08;
const kVK_ANSI_V: u16 = 0x09;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: *mut CFTypeRef) -> AXError;
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> u8;
    static kAXTrustedCheckOptionPrompt: CFStringRef;

    fn CGEventCreateKeyboardEvent(source: *mut c_void, key: u16, key_down: bool) -> CGEventRef;
    fn CGEventSetFlags(event: CGEventRef, flags: u64);
    fn CGEventPost(tap: u32, event: CGEventRef);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, encoding: u32) -> CFStringRef;
    fn CFStringGetLength(s: CFStringRef) -> CFIndex;
    fn CFStringGetMaximumSizeForEncoding(length: CFIndex, encoding: u32) -> CFIndex;
    fn CFStringGetCString(s: CFStringRef, buffer: *mut c_char, size: CFIndex, encoding: u32) -> u8;
    fn CFStringGetTypeID() -> usize;
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFRelease(cf: CFTypeRef);
    fn CFDictionaryCreate(
        alloc: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        count: CFIndex,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    static kCFBooleanTrue: CFTypeRef;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSPasteboardTypeString: Id;
}

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

/// Owns one CF object and releases it on drop.
struct Cf(CFTypeRef);

impl Drop for Cf {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: we hold the only reference returned by a Create/Copy function.
            unsafe { CFRelease(self.0) }
        }
    }
}

fn cf_string(s: &str) -> Cf {
    let c = CString::new(s).expect("attribute names have no NUL");
    // SAFETY: valid NUL-terminated UTF-8; returns +1 retained CFString or null.
    Cf(unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), kCFStringEncodingUTF8) })
}

/// Copies a CFString (or toll-free bridged NSString) into a Rust String.
fn string_from_cf(s: CFStringRef) -> Option<String> {
    if s.is_null() {
        return None;
    }
    // SAFETY: `s` is a live CF object; we check its type before treating it as a string.
    unsafe {
        if CFGetTypeID(s) != CFStringGetTypeID() {
            return None;
        }
        let len = CFStringGetLength(s);
        let cap = CFStringGetMaximumSizeForEncoding(len, kCFStringEncodingUTF8) + 1;
        let mut buf = vec![0u8; cap.max(1) as usize];
        if CFStringGetCString(s, buf.as_mut_ptr().cast(), cap, kCFStringEncodingUTF8) == 0 {
            return None;
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        buf.truncate(end);
        String::from_utf8(buf).ok()
    }
}

/// `element[attribute]`, retained. Null when missing.
fn ax_copy(element: AXUIElementRef, attribute: &str) -> Cf {
    let name = cf_string(attribute);
    let mut value: CFTypeRef = std::ptr::null();
    // SAFETY: element and name are live; value receives a +1 reference on success.
    let err = unsafe { AXUIElementCopyAttributeValue(element, name.0, &mut value) };
    if err == kAXErrorSuccess { Cf(value) } else { Cf(std::ptr::null()) }
}

/// Whether the app may use Accessibility. With `prompt`, macOS shows its "allow in System
/// Settings" dialog the first time.
pub fn is_trusted(prompt: bool) -> bool {
    // SAFETY: standard CFDictionary creation with CF type callbacks; released by `Cf`.
    unsafe {
        let keys = [kAXTrustedCheckOptionPrompt as *const c_void];
        let values = [if prompt { kCFBooleanTrue } else { std::ptr::null() }];
        if !prompt {
            return AXIsProcessTrustedWithOptions(std::ptr::null()) != 0;
        }
        let dict = Cf(CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            (&raw const kCFTypeDictionaryKeyCallBacks).cast(),
            (&raw const kCFTypeDictionaryValueCallBacks).cast(),
        ));
        AXIsProcessTrustedWithOptions(dict.0) != 0
    }
}

fn front_app_name(system: AXUIElementRef) -> Option<String> {
    let app = ax_copy(system, "AXFocusedApplication");
    if app.0.is_null() {
        return None;
    }
    let title = ax_copy(app.0, "AXTitle");
    string_from_cf(title.0).filter(|t| !t.is_empty())
}

fn ax_selected_text(system: AXUIElementRef) -> Option<String> {
    let focused = ax_copy(system, "AXFocusedUIElement");
    if focused.0.is_null() {
        return None;
    }
    let selected = ax_copy(focused.0, "AXSelectedText");
    string_from_cf(selected.0).filter(|t| !t.trim().is_empty())
}

/// Read the selection in the front app: Accessibility first, then ⌘C with the clipboard put back.
pub fn capture_selection() -> Result<Captured, CaptureError> {
    if !is_trusted(true) {
        return Err(CaptureError::NeedsPermission);
    }
    let _pool = Pool::new();
    // SAFETY: returns a +1 system-wide AX element.
    let system = Cf(unsafe { AXUIElementCreateSystemWide() });
    let source_app = front_app_name(system.0);
    if let Some(text) = ax_selected_text(system.0) {
        return Ok(Captured { text, source_app });
    }
    copy_via_keystroke().map(|text| Captured { text, source_app }).ok_or(CaptureError::NothingSelected)
}

fn copy_via_keystroke() -> Option<String> {
    let pb = Pasteboard::general();
    let before_count = pb.change_count();
    let saved = pb.string();
    post_command_key(kVK_ANSI_C);
    let deadline = Instant::now() + Duration::from_millis(400);
    while pb.change_count() == before_count {
        if Instant::now() > deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let copied = pb.string().filter(|t| !t.trim().is_empty());
    // Put back what was there. Only plain text survives; rich content and files on the
    // clipboard before the capture are lost (a known limitation for now).
    if let Some(old) = saved {
        pb.set_string(&old);
    }
    copied
}

/// Put `text` on the clipboard and press ⌘V in the front app. Returns false without
/// Accessibility, so the caller can fall back to copy-only.
pub fn paste_text(text: &str) -> bool {
    if !is_trusted(false) {
        return false;
    }
    let _pool = Pool::new();
    Pasteboard::general().set_string(text);
    // Give the popup a moment to hand focus back to the app underneath.
    std::thread::sleep(Duration::from_millis(120));
    post_command_key(kVK_ANSI_V);
    true
}

fn post_command_key(key: u16) {
    // SAFETY: creates, posts and releases two keyboard events.
    unsafe {
        for down in [true, false] {
            let ev = CGEventCreateKeyboardEvent(std::ptr::null_mut(), key, down);
            if ev.is_null() {
                return;
            }
            CGEventSetFlags(ev, kCGEventFlagMaskCommand);
            CGEventPost(kCGHIDEventTap, ev);
            CFRelease(ev as CFTypeRef);
        }
    }
}

struct Pool(*mut c_void);

impl Pool {
    fn new() -> Self {
        // SAFETY: balanced by Drop on the same thread.
        Pool(unsafe { objc_autoreleasePoolPush() })
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // SAFETY: pops the pool pushed in `new`.
        unsafe { objc_autoreleasePoolPop(self.0) }
    }
}

fn sel(name: &str) -> Sel {
    let c = CString::new(name).expect("selector names have no NUL");
    // SAFETY: registers or looks up a selector by name.
    unsafe { sel_registerName(c.as_ptr()) }
}

/// The minimum of NSPasteboard the capture needs, through objc_msgSend.
struct Pasteboard(Id);

impl Pasteboard {
    fn general() -> Self {
        let class = CString::new("NSPasteboard").unwrap();
        // SAFETY: `+[NSPasteboard generalPasteboard]` takes no arguments and returns an object.
        unsafe {
            let send: unsafe extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            Pasteboard(send(objc_getClass(class.as_ptr()), sel("generalPasteboard")))
        }
    }

    fn change_count(&self) -> isize {
        // SAFETY: `-changeCount` returns NSInteger.
        unsafe {
            let send: unsafe extern "C" fn(Id, Sel) -> isize = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            send(self.0, sel("changeCount"))
        }
    }

    fn string(&self) -> Option<String> {
        // SAFETY: `-stringForType:` returns an autoreleased NSString or nil; NSString is
        // toll-free bridged to CFString.
        unsafe {
            let send: unsafe extern "C" fn(Id, Sel, Id) -> Id = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let s = send(self.0, sel("stringForType:"), NSPasteboardTypeString);
            string_from_cf(s as CFStringRef)
        }
    }

    fn set_string(&self, text: &str) {
        let s = cf_string(text);
        // SAFETY: `-clearContents` returns NSInteger; `-setString:forType:` returns BOOL.
        unsafe {
            let clear: unsafe extern "C" fn(Id, Sel) -> isize = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            clear(self.0, sel("clearContents"));
            let set: unsafe extern "C" fn(Id, Sel, Id, Id) -> i8 = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            set(self.0, sel("setString:forType:"), s.0 as Id, NSPasteboardTypeString);
        }
    }
}
