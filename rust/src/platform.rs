//! Per-platform window behaviour: only the main window shows up in the window
//! switcher / taskbar, the equalizer and playlist are auxiliary windows, like
//! in Winamp itself.

use winit::window::{Window, WindowAttributes};

use crate::ui::Kind;

/// Attributes applied before the window is created.
#[allow(unused_variables, unused_mut)]
pub fn auxiliary_attributes(mut attrs: WindowAttributes, kind: Kind, main: Option<&Window>) -> WindowAttributes {
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::WindowAttributesExtMacOS;
        // Winamp windows have no drop shadow; it would also smear across docked neighbours.
        attrs = attrs.with_has_shadow(false);
    }
    if kind == Kind::Main {
        return attrs;
    }

    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::WindowAttributesExtWindows;
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        // Owned windows get no taskbar button or Alt+Tab entry and stay above their owner.
        attrs = attrs.with_skip_taskbar(true);
        if let Some(Ok(handle)) = main.map(|m| m.window_handle()) {
            if let RawWindowHandle::Win32(h) = handle.as_raw() {
                attrs = attrs.with_owner_window(h.hwnd.get());
            }
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use winit::platform::x11::{WindowAttributesExtX11, WindowType};
        // Utility windows are skipped by taskbars and pagers
        attrs = attrs.with_x11_window_type(vec![WindowType::Utility]);
    }

    attrs
}

/// Dialogs (File Info, Preferences) belong to the main window and stay above it.
/// On macOS `raise` does this instead.
#[allow(unused_variables, unused_mut)]
pub fn dialog_attributes(mut attrs: WindowAttributes, main: &Window) -> WindowAttributes {
    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::WindowAttributesExtWindows;
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(RawWindowHandle::Win32(h)) = main.window_handle().map(|h| h.as_raw()) {
            attrs = attrs.with_owner_window(h.hwnd.get());
        }
    }
    attrs
}

/// Adjustments after the window exists.
#[allow(unused_variables)]
pub fn after_create(window: &Window, kind: Kind) {
    if kind == Kind::Main {
        return;
    }

    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::{NSView, NSWindowCollectionBehavior};
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

        if let Ok(handle) = window.window_handle() {
            if let RawWindowHandle::AppKit(h) = handle.as_raw() {
                // SAFETY: the pointer is the live NSView of a window we just created.
                let view: &NSView = unsafe { h.ns_view.cast::<NSView>().as_ref() };
                if let Some(ns_window) = view.window() {
                    // Transient: not listed in Mission Control / Expose. IgnoresCycle: skipped by Cmd+`.
                    unsafe {
                        ns_window.setCollectionBehavior(
                            NSWindowCollectionBehavior::Transient | NSWindowCollectionBehavior::IgnoresCycle,
                        );
                    }
                }
            }
        }
    }
}

/// Brings the window in front of other apps' windows without taking keyboard focus
/// (Winamp raises all its windows together; macOS only raises the one that was clicked).
#[allow(unused_variables)]
pub fn raise(window: &Window) {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSView;
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

        if let Ok(handle) = window.window_handle() {
            if let RawWindowHandle::AppKit(h) = handle.as_raw() {
                // SAFETY: the pointer is the live NSView of one of our windows.
                let view: &NSView = unsafe { h.ns_view.cast::<NSView>().as_ref() };
                if let Some(ns_window) = view.window() {
                    unsafe { ns_window.orderFrontRegardless() };
                }
            }
        }
    }
}

/// Whether the wheel event being handled was flipped by macOS "natural scrolling". That suits moving
/// content, but not a level like the volume, where fingers up should mean more. Always false elsewhere.
pub fn scroll_inverted() -> bool {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::{NSApplication, NSEventType};
        use objc2_foundation::MainThreadMarker;

        // winit does not pass the flag on, but it calls us while AppKit is still delivering the event
        let Some(mtm) = MainThreadMarker::new() else { return false };
        let Some(event) = NSApplication::sharedApplication(mtm).currentEvent() else { return false };
        // SAFETY: plain getters; the flag is only read from a scroll event, where it is valid.
        unsafe { event.r#type() == NSEventType::ScrollWheel && event.isDirectionInvertedFromDevice() }
    }
    #[cfg(not(target_os = "macos"))]
    false
}

/// Files the system asked us to open ("Open with", double-click in the Finder), waiting for the UI to pick them up.
static OPENED: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());

pub fn take_opened() -> Vec<std::path::PathBuf> {
    std::mem::take(&mut *OPENED.lock().unwrap())
}

/// macOS hands opened files over as an Apple event, not on the command line; winit does not forward it.
/// Teach its application delegate `application:openFiles:`.
#[cfg(target_os = "macos")]
pub fn install_open_handler() {
    use objc2::{
        ffi::class_addMethod,
        runtime::{AnyObject, Imp, Sel},
        sel,
    };
    use objc2_app_kit::{NSApplication, NSApplicationDelegateReply};
    use objc2_foundation::{MainThreadMarker, NSArray, NSString};

    extern "C" fn open_files(_this: &AnyObject, _sel: Sel, app: &NSApplication, files: &NSArray<NSString>) {
        if let Ok(mut v) = OPENED.lock() {
            for f in files.iter() {
                v.push(std::path::PathBuf::from(f.to_string()));
            }
        }
        unsafe { app.replyToOpenOrPrint(NSApplicationDelegateReply::Success) };
    }

    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let Some(delegate) = (unsafe { app.delegate() }) else {
        eprintln!("open handler: no application delegate yet");
        return;
    };
    let obj: &AnyObject = unsafe { &*(objc2::rc::Retained::as_ptr(&delegate) as *const AnyObject) };
    let cls = obj.class();
    unsafe {
        let imp: Imp = std::mem::transmute(open_files as extern "C" fn(&AnyObject, Sel, &NSApplication, &NSArray<NSString>));
        class_addMethod(cls as *const _ as *mut _, sel!(application:openFiles:).as_ptr(), Some(imp), c"v@:@@".as_ptr());
    }
}

#[cfg(not(target_os = "macos"))]
pub fn install_open_handler() {}
