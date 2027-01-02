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

/// Starts another mormiAmp. `own` is for a player next to this one; otherwise macOS only starts it if none runs.
pub fn start_player(args: &[std::ffi::OsString], own: bool) -> Result<(), String> {
    use std::process::Command;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bundle = exe.ancestors().nth(3).filter(|a| a.extension().is_some_and(|e| e == "app"));
    let mut cmd = match bundle {
        Some(app) if cfg!(target_os = "macos") => {
            let mut c = Command::new("/usr/bin/open");
            c.arg(if own { "-n" } else { "-g" }).arg(app);
            if !args.is_empty() {
                c.arg("--args");
            }
            c
        }
        _ => Command::new(&exe),
    };
    cmd.args(args);
    // the player goes on when whoever started this process ends it and its group
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    crate::updater::spawn_detached(&mut cmd)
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

    use crate::instance::{from_system, Mode};

    extern "C" fn open_files(_this: &AnyObject, _sel: Sel, app: &NSApplication, files: &NSArray<NSString>) {
        from_system(Mode::Open, files.iter().map(|f| f.to_string().into()).collect());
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
        // AppKit would also open what is on the command line, which the app reads itself
        let (key, no) = (NSString::from_str("NSTreatUnknownArgumentsAsOpen"), NSString::from_str("NO"));
        let off: objc2::rc::Retained<AnyObject> = objc2::msg_send_id![objc2::class!(NSDictionary), dictionaryWithObject: &*no, forKey: &*key];
        let defaults: objc2::rc::Retained<AnyObject> = objc2::msg_send_id![objc2::class!(NSUserDefaults), standardUserDefaults];
        let _: () = objc2::msg_send![&defaults, registerDefaults: &*off];
        class_addMethod(cls as *const _ as *mut _, sel!(application:openFiles:).as_ptr(), Some(imp), c"v@:@@".as_ptr());
    }
}

#[cfg(not(target_os = "macos"))]
pub fn install_open_handler() {}

/// The entries of Finder's right-click menu are services, declared in the app's Info.plist. macOS calls
/// `<message>:userData:error:` on the object given here. To be called once the app has started.
#[cfg(target_os = "macos")]
pub fn provide_services() {
    use objc2::{
        ffi::class_addMethod,
        msg_send, msg_send_id,
        rc::Retained,
        runtime::{AnyObject, Imp, Sel},
        sel,
    };
    use objc2_app_kit::{NSApplication, NSPasteboard};
    use objc2_foundation::{MainThreadMarker, NSArray, NSString};

    use crate::instance::{from_system, Mode};

    #[link(name = "AppKit", kind = "framework")]
    extern "C" {
        fn NSUpdateDynamicServices();
    }

    fn take(mode: Mode, files: &NSPasteboard) {
        let kind = NSString::from_str("NSFilenamesPboardType");
        // SAFETY: a list of this type is an array of strings.
        let list: Option<Retained<NSArray<NSString>>> = unsafe { msg_send_id![files, propertyListForType: &*kind] };
        if let Some(l) = list.filter(|l| l.len() > 0) {
            from_system(mode, l.iter().map(|f| f.to_string().into()).collect());
        }
    }
    extern "C" fn open(_this: &AnyObject, _sel: Sel, files: &NSPasteboard, _data: *mut AnyObject, _error: *mut *mut AnyObject) {
        take(Mode::Open, files);
    }
    extern "C" fn add(_this: &AnyObject, _sel: Sel, files: &NSPasteboard, _data: *mut AnyObject, _error: *mut *mut AnyObject) {
        take(Mode::Add, files);
    }

    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: winit's delegate lives as long as the app; the methods get the signature services have.
    unsafe {
        let Some(delegate) = app.delegate() else { return };
        let target: Retained<AnyObject> = Retained::cast(delegate);
        let cls = target.class() as *const _ as *mut _;
        for (name, f) in [(sel!(openInMormiAmp:userData:error:), open as extern "C" fn(&AnyObject, Sel, &NSPasteboard, *mut AnyObject, *mut *mut AnyObject)), (sel!(addToMormiAmp:userData:error:), add)] {
            let imp: Imp = std::mem::transmute(f);
            class_addMethod(cls, name.as_ptr(), Some(imp), c"v@:@@^@".as_ptr());
        }
        let _: () = msg_send![&app, setServicesProvider: &*target];
        // after an update the system learns about new entries
        NSUpdateDynamicServices();
    }
}
