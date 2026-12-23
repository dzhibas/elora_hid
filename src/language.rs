//! Follows the keyboard input language chosen in macOS.

/// Calls `on_change` with a two letter code ("LT", "EN") now and after every switch.
/// Never returns. Must be called on the main thread, macOS requires it.
#[cfg(target_os = "macos")]
pub fn watch(on_change: impl Fn(String)) {
    use std::{ptr, thread, time::Duration};

    unsafe {
        // The observer itself does nothing: its notification wakes the run loop below
        CFNotificationCenterAddObserver(
            CFNotificationCenterGetDistributedCenter(),
            ptr::null(),
            ignore_notification,
            kTISNotifySelectedKeyboardInputSourceChanged,
            ptr::null(),
            DELIVER_IMMEDIATELY,
        );
    }

    let mut last = None;
    loop {
        let language = unsafe { current() };
        if language.is_some() && language != last {
            on_change(language.clone().unwrap());
            last = language;
        }
        // Returns as soon as the layout changes, or after a second as a safety net
        let result = unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 1.0, 1) };
        if result == RUN_LOOP_FINISHED {
            thread::sleep(Duration::from_secs(1));
        }
    }
}

/// Input language is only available on macOS
#[cfg(not(target_os = "macos"))]
pub fn watch(_on_change: impl Fn(String)) {
    loop {
        std::thread::park();
    }
}

/// "lt" and "lt-LT" both become "LT"
#[cfg(any(target_os = "macos", test))]
fn short_code(language: &str) -> Option<String> {
    let code: String = language.chars().take(2).collect();
    (code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic()))
        .then(|| code.to_ascii_uppercase())
}

#[cfg(target_os = "macos")]
use macos::*;

#[cfg(target_os = "macos")]
#[allow(non_upper_case_globals)]
mod macos {
    use std::ffi::{c_char, c_void, CStr};

    type CFRef = *const c_void;
    type NotificationCallback = extern "C" fn(CFRef, *mut c_void, CFRef, CFRef, CFRef);

    const UTF8: u32 = 0x0800_0100;
    pub const DELIVER_IMMEDIATELY: isize = 4;
    pub const RUN_LOOP_FINISHED: i32 = 1;

    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        static kTISPropertyInputSourceLanguages: CFRef;
        pub static kTISNotifySelectedKeyboardInputSourceChanged: CFRef;
        fn TISCopyCurrentKeyboardInputSource() -> CFRef;
        fn TISGetInputSourceProperty(source: CFRef, key: CFRef) -> CFRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        pub static kCFRunLoopDefaultMode: CFRef;
        pub fn CFRunLoopRunInMode(mode: CFRef, seconds: f64, return_after_source: u8) -> i32;
        pub fn CFNotificationCenterGetDistributedCenter() -> CFRef;
        pub fn CFNotificationCenterAddObserver(
            center: CFRef,
            observer: CFRef,
            callback: NotificationCallback,
            name: CFRef,
            object: CFRef,
            behavior: isize,
        );
        fn CFArrayGetCount(array: CFRef) -> isize;
        fn CFArrayGetValueAtIndex(array: CFRef, index: isize) -> CFRef;
        fn CFStringGetCString(s: CFRef, buf: *mut c_char, size: isize, encoding: u32) -> u8;
        fn CFRelease(cf: CFRef);
    }

    pub extern "C" fn ignore_notification(_: CFRef, _: *mut c_void, _: CFRef, _: CFRef, _: CFRef) {}

    /// Main language of the layout in use right now
    pub unsafe fn current() -> Option<String> {
        let source = TISCopyCurrentKeyboardInputSource();
        if source.is_null() {
            return None;
        }
        let languages = TISGetInputSourceProperty(source, kTISPropertyInputSourceLanguages);
        let mut code = None;
        if !languages.is_null() && CFArrayGetCount(languages) > 0 {
            let mut buf = [0 as c_char; 32];
            let first = CFArrayGetValueAtIndex(languages, 0);
            if CFStringGetCString(first, buf.as_mut_ptr(), buf.len() as isize, UTF8) != 0 {
                code = CStr::from_ptr(buf.as_ptr())
                    .to_str()
                    .ok()
                    .and_then(super::short_code);
            }
        }
        CFRelease(source);
        code
    }
}

#[test]
fn testing_short_language_code() {
    assert_eq!(short_code("lt").as_deref(), Some("LT"));
    assert_eq!(short_code("en-US").as_deref(), Some("EN"));
    assert_eq!(short_code(""), None);
}
