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
