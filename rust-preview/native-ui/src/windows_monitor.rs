//! Persistent frameless chrome for the independent Stats Monitor HWND.
//!
//! Clearing WS_CAPTION once is insufficient: Winit may refresh cached window
//! styles on show/activation/resize. DWM's default non-client paint can then
//! draw a caption over a client area already laid out from y=0. Keep the frame
//! contract on this HWND for its entire lifetime, independent of blur/input.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
#[path = "windows_monitor_policy.rs"]
mod policy;
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, SetLastError, WPARAM},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, STYLESTRUCT, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos,
            WM_DWMCOMPOSITIONCHANGED, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCPAINT,
            WM_STYLECHANGING, WM_THEMECHANGED, WS_CAPTION, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME,
            WS_EX_STATICEDGE, WS_EX_WINDOWEDGE,
        },
    },
};

const SUBCLASS_ID: usize = 0x4344_4d43;
const EDGES: u32 = WS_EX_CLIENTEDGE | WS_EX_DLGMODALFRAME | WS_EX_STATICEDGE | WS_EX_WINDOWEDGE;
// Undocumented theme paint messages used by the native caption implementation.
const WM_NCUAHDRAWCAPTION: u32 = 0x00ae;
const WM_NCUAHDRAWFRAME: u32 = 0x00af;

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: HWND,
        attribute: u32,
        value: *const std::ffi::c_void,
        size: u32,
    ) -> i32;
}

pub fn configure(window: &slint::Window) -> Result<(), &'static str> {
    let handle = window.window_handle();
    let handle = handle.window_handle().map_err(|_| "window-handle")?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err("non-win32-handle");
    };
    configure_hwnd(handle.hwnd.get() as HWND)?;
    // Winit's undecorated-shadow path shifts both client top AND bottom by
    // one physical pixel (winit 0.30 WM_NCCALCSIZE). Do not leave that cached
    // backend flag enabled underneath our full-client NC calculation guard.
    use slint::winit_030::{WinitWindowAccessor, winit::platform::windows::WindowExtWindows};
    window
        .with_winit_window(|w| w.set_undecorated_shadow(false))
        .ok_or("monitor-winit-window")?;
    Ok(())
}

/// Called by input/focus configuration too: the focus ring is client content,
/// so no focus transition may restore Windows' default light one-pixel rim.
pub(crate) fn suppress_system_rim(hwnd: HWND) -> Result<(), &'static str> {
    for (attribute, value) in policy::CLIENT_FRAME {
        let result =
            unsafe { DwmSetWindowAttribute(hwnd, attribute, (&raw const value).cast(), 4) };
        // Border colour/corner preferences are optional before Windows 11.
        if result < 0 && attribute == policy::NC_POLICY {
            return Err("monitor-frame-dwm-policy");
        }
    }
    Ok(())
}

fn frame_style(index: i32, style: u32) -> u32 {
    match index {
        // Keep resize/activation/layered/transparent bits owned by Winit and
        // input configuration; only strip OS caption/border decoration.
        GWL_STYLE => style & !WS_CAPTION,
        GWL_EXSTYLE => style & !EDGES,
        _ => style,
    }
}

fn configure_hwnd(hwnd: HWND) -> Result<(), &'static str> {
    unsafe {
        // Reusing the same callback and ID updates an existing subclass.
        // comctl32 v5 exports GetWindowSubclass by ordinal only; importing it
        // by name prevents even the main window from starting (0xc0000139).
        if SetWindowSubclass(hwnd, Some(chrome_proc), SUBCLASS_ID, 0) == 0 {
            return Err("monitor-frame-subclass");
        }
        for index in [GWL_STYLE, GWL_EXSTYLE] {
            SetLastError(0);
            let current = GetWindowLongPtrW(hwnd, index) as u32;
            if current == 0 && GetLastError() != 0 {
                return Err("monitor-frame-read-style");
            }
            let next = frame_style(index, current);
            if next != current {
                SetLastError(0);
                if SetWindowLongPtrW(hwnd, index, next as isize) == 0 && GetLastError() != 0 {
                    return Err("monitor-frame-write-style");
                }
            }
        }
        // Never restore DWM default frame policy when monitor input is enabled.
        // The Slint toolbar and its resize handling are already client content.
        suppress_system_rim(hwnd)?;
        // Recalculate even if the numeric style was already frameless. The
        // first show may still retain Winit's one-pixel shadow client offset.
        if SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
        ) == 0
        {
            return Err("monitor-frame-refresh");
        }
    }
    Ok(())
}

unsafe extern "system" fn chrome_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass_id: usize,
    _data: usize,
) -> LRESULT {
    match message {
        // Both RECT and NCCALCSIZE_PARAMS variants cover the complete window.
        WM_NCCALCSIZE | WM_NCPAINT | WM_NCUAHDRAWCAPTION | WM_NCUAHDRAWFRAME => 0,
        WM_STYLECHANGING if lparam != 0 => {
            let styles = unsafe { &mut *(lparam as *mut STYLESTRUCT) };
            styles.styleNew = frame_style(wparam as i32, styles.styleNew);
            unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
        }
        WM_NCACTIVATE => {
            // Winit must receive activation for keyboard/focus bookkeeping.
            // lParam=-1 tells DefWindowProc not to repaint non-client pixels.
            let result = unsafe { DefSubclassProc(hwnd, message, wparam, -1) };
            let _ = suppress_system_rim(hwnd);
            result
        }
        WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED => {
            let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
            let _ = suppress_system_rim(hwnd);
            result
        }
        WM_NCDESTROY => {
            unsafe { RemoveWindowSubclass(hwnd, Some(chrome_proc), subclass_id) };
            unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
        }
        // In particular do not consume NCHITTEST, mouse/keyboard input, or
        // sizing messages: resize and click-through retain their own semantics.
        _ => unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT, WS_THICKFRAME,
    };

    #[test]
    fn decoration_filter_preserves_resize_and_click_through() {
        assert_eq!(
            frame_style(GWL_STYLE, WS_CAPTION | WS_THICKFRAME),
            WS_THICKFRAME
        );
        let input = WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        assert_eq!(frame_style(GWL_EXSTYLE, input | EDGES), input);
    }
}
