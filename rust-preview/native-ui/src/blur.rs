//! Native physical-pixel blur integration for the independent Stats Monitor.
//!
//! Windows samples only the monitor's rectangle into transient memory and
//! blurs raw pixels behind a separate native window. The foreground Slint
//! window draws tint/controls; radius never changes that tint or alpha.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlurResult {
    Disabled,
    WindowsGaussian,
    MacMaterial,
    Unsupported,
}

pub fn result_name(result: BlurResult) -> &'static str {
    match result {
        BlurResult::Disabled => "disabled",
        BlurResult::WindowsGaussian => "windows-region-finite-gaussian-approximation",
        BlurResult::MacMaterial => "macos-system-material",
        BlurResult::Unsupported => "unsupported",
    }
}

pub fn backend_name() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "Windows region-only raw backdrop + finite physical-pixel Gaussian approximation"
    }
    #[cfg(target_os = "macos")]
    {
        "AppKit NSVisualEffectView system material (OS-controlled radius)"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        "OS compositor blur unavailable"
    }
}

/// Configure only the independent Stats Monitor, on Slint's UI thread.
///
/// Call after `show()` (and again after re-showing), once the native handle is
/// available. `input = false` passes pointer input through to other processes;
/// restore it from the main window/tray, since the monitor cannot receive clicks
/// in that mode. The Windows lock removes native chrome and the in-content
/// toolbar while preserving the session-list viewport. Unlocking restores the
/// in-content toolbar without reopening the settings drawer.
pub fn configure(window: &slint::Window, input: bool) {
    if let Err(reason) = configure_diagnostic(window, input) {
        eprintln!("Stats Monitor platform configuration: {reason}");
    }
}

pub fn configure_diagnostic(window: &slint::Window, input: bool) -> Result<(), &'static str> {
    #[cfg(target_os = "windows")]
    {
        let hwnd = windows_hwnd(window)?;
        // Hiding a live software-rendered window discards its GDI surface.
        // Winit still believes the pixels are valid, leaving only the backdrop.
        // Exclude this window via ITaskbarList, without a native hide/show cycle.
        use slint::winit_030::{WinitWindowAccessor, winit::platform::windows::WindowExtWindows};
        window.with_winit_window(|w| w.set_skip_taskbar(true));
        configure_windows_input(hwnd, input)
    }
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        unsafe extern "C" {
            fn claudex_monitor_input(view: *mut std::ffi::c_void, enabled: i32) -> i32;
        }
        let handle = window.window_handle();
        let RawWindowHandle::AppKit(view) = handle
            .window_handle()
            .map_err(|_| "window-handle")?
            .as_raw()
        else {
            return Err("non-appkit");
        };
        if unsafe { claudex_monitor_input(view.ns_view.as_ptr(), input as i32) } == 0 {
            Err("appkit-input")
        } else {
            Ok(())
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (window, input);
        Err("platform-hook-unavailable")
    }
}

/// The rim and shadow of Windows, for the monitor only while it is in use.
/// Windows 11 draws both around a window it rounds, whatever its frame; the
/// window and its backdrop therefore round their own surfaces.
#[cfg(target_os = "windows")]
pub fn show_rim(window: &slint::Window, on: bool) {
    if let Ok(hwnd) = windows_hwnd(window) {
        rim(hwnd, on);
    }
}
#[cfg(target_os = "windows")]
fn rim(hwnd: windows_sys::Win32::Foundation::HWND, on: bool) {
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: windows_sys::Win32::Foundation::HWND,
            attribute: u32,
            value: *const std::ffi::c_void,
            size: u32,
        ) -> i32;
    }
    const CORNERS: u32 = 33;
    const COLOUR: u32 = 34;
    let (corners, colour) = if on {
        (2u32, 0xffff_ffffu32)
    } else {
        (1, 0xffff_fffe)
    };
    // Both are unknown before Windows 11, which has no such rim either.
    for (what, value) in [(CORNERS, corners), (COLOUR, colour)] {
        unsafe { DwmSetWindowAttribute(hwnd, what, (&raw const value).cast(), 4) };
    }
}

#[cfg(target_os = "windows")]
fn configure_windows_input(
    hwnd: windows_sys::Win32::Foundation::HWND,
    input: bool,
) -> Result<(), &'static str> {
    use std::cell::Cell;
    use windows_sys::Win32::{
        Foundation::{GetLastError, SetLastError},
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_CAPTION,
            WS_EX_APPWINDOW, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_EX_LAYERED,
            WS_EX_NOACTIVATE, WS_EX_STATICEDGE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
            WS_EX_WINDOWEDGE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
        },
    };
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: windows_sys::Win32::Foundation::HWND,
            attribute: u32,
            value: *mut std::ffi::c_void,
            size: u32,
        ) -> i32;
        fn DwmSetWindowAttribute(
            hwnd: windows_sys::Win32::Foundation::HWND,
            attribute: u32,
            value: *const std::ffi::c_void,
            size: u32,
        ) -> i32;
    }
    #[derive(Clone, Copy)]
    struct State {
        hwnd: isize,
        ex_style: u32,
        nc_enabled: bool,
    }
    thread_local! {
        static STATE: Cell<Option<State>> = const { Cell::new(None) };
    }
    const DECORATIONS: u32 =
        WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU;
    const EDGES: u32 = WS_EX_DLGMODALFRAME | WS_EX_WINDOWEDGE | WS_EX_CLIENTEDGE | WS_EX_STATICEDGE;
    // Non-client rendering policy controls DWM's frame/shadow, independently
    // of Slint's translucent client surface. Do not change the shared Win32
    // window class (CS_DROPSHADOW), which would affect the main window too.
    const DWMWA_NCRENDERING_ENABLED: u32 = 1;
    const DWMWA_NCRENDERING_POLICY: u32 = 2;
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    unsafe {
        SetLastError(0);
        let old_ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if old_ex == 0 && GetLastError() != 0 {
            return Err("get-extended-style");
        }
        SetLastError(0);
        let old_style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        if old_style == 0 && GetLastError() != 0 {
            return Err("get-style");
        }
        let mut nc_enabled = 1i32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_ENABLED,
            (&mut nc_enabled as *mut i32).cast(),
            4,
        );
        let mut corner = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&mut corner as *mut u32).cast(),
            4,
        );
        let state = STATE
            .with(Cell::get)
            .filter(|state| state.hwnd == hwnd as isize)
            .unwrap_or(State {
                hwnd: hwnd as isize,
                ex_style: old_ex,
                nc_enabled: nc_enabled != 0,
            });
        let mut next_ex = (state.ex_style | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
        let next_style = old_style & !DECORATIONS;
        // The size is not touched here: the bar that comes and goes with the
        // input changes it, in one place, and by its own height.
        if input {
            next_ex &= !(WS_EX_TRANSPARENT | WS_EX_NOACTIVATE);
        } else {
            // WS_EX_TRANSPARENT alone only changes paint order. Layered plus
            // transparent also passes OS hit testing to other processes.
            next_ex = (next_ex & !EDGES) | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE;
        }
        let mut failed = None;
        for (index, value, reason) in [
            (GWL_STYLE, next_style, "set-style"),
            (GWL_EXSTYLE, next_ex, "set-extended-style"),
        ] {
            SetLastError(0);
            if SetWindowLongPtrW(hwnd, index, value as isize) == 0 && GetLastError() != 0 {
                failed = Some(reason);
                break;
            }
        }
        let policy = if input && state.nc_enabled {
            0u32
        } else {
            1u32
        };
        if failed.is_none()
            && DwmSetWindowAttribute(
                hwnd,
                DWMWA_NCRENDERING_POLICY,
                (&policy as *const u32).cast(),
                4,
            ) < 0
        {
            failed = Some("set-nonclient-rendering");
        }
        let front = windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
        rim(hwnd, input && front == hwnd);
        let flags = SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
        if failed.is_none() && SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, flags) == 0 {
            failed = Some("refresh-window-frame");
        }
        if let Some(reason) = failed {
            // A failed lock must leave the UI's input state unchanged. Restore
            // only this HWND's native properties before reporting the error.
            SetWindowLongPtrW(hwnd, GWL_STYLE, old_style as isize);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, old_ex as isize);
            let old_policy = if nc_enabled != 0 { 0u32 } else { 1u32 };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_NCRENDERING_POLICY,
                (&old_policy as *const u32).cast(),
                4,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner as *const u32).cast(),
                4,
            );
            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, flags);
            return Err(reason);
        }
        STATE.with(|slot| slot.set(Some(state)));
        Ok(())
    }
}

pub fn clear() {
    #[cfg(windows)]
    stats_backdrop::clear_backdrop();
    #[cfg(target_os = "macos")]
    unsafe {
        unsafe extern "C" {
            fn claudex_monitor_backdrop_clear();
        }
        claudex_monitor_backdrop_clear();
    }
}

fn blur_disabled(radius: f32) -> bool {
    !radius.is_finite() || radius <= 0.0
}

pub fn apply_diagnostic(window: &slint::Window, radius: f32) -> (BlurResult, &'static str) {
    if blur_disabled(radius) {
        clear();
        return (BlurResult::Disabled, "radius-zero");
    }
    #[cfg(windows)]
    {
        // A subpixel slider position can round to zero on the integer-pixel
        // label. Match the displayed radius rather than enabling a zero blur.
        if stats_backdrop::physical_radius_from_percent(radius) == Ok(0) {
            clear();
            return (BlurResult::Disabled, "physical-radius-zero");
        }
        let hwnd = match windows_hwnd(window) {
            Ok(hwnd) => hwnd,
            Err(reason) => return (BlurResult::Unsupported, reason),
        };
        match stats_backdrop::configure_backdrop(hwnd as isize, radius) {
            Ok(()) => (BlurResult::WindowsGaussian, "ok"),
            Err(error) => {
                clear();
                eprintln!("Stats Monitor backdrop unavailable: {error}");
                (BlurResult::Unsupported, "region-backdrop-unavailable")
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        unsafe extern "C" {
            fn claudex_monitor_backdrop(view: *mut std::ffi::c_void) -> i32;
        }
        let handle = window.window_handle();
        let view = match handle.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::AppKit(view)) => view.ns_view,
            Ok(_) => {
                clear();
                return (BlurResult::Unsupported, "non-appkit");
            }
            Err(_) => {
                clear();
                return (BlurResult::Unsupported, "window-handle");
            }
        };
        // AppKit exposes materials, not a Gaussian radius. A positive radius
        // enables the system material; its alpha and blur strength stay under
        // OS control. The foreground must use the material-specific UI mode.
        let status = unsafe { claudex_monitor_backdrop(view.as_ptr()) };
        if status == 1 {
            return (
                BlurResult::MacMaterial,
                "appkit-system-material-radius-unavailable",
            );
        }
        clear();
        (
            BlurResult::Unsupported,
            match status {
                -1 => "appkit-main-thread-required",
                -2 => "appkit-window-unavailable",
                -3 => "appkit-parent-unavailable",
                -4 => "accessibility-reduce-transparency",
                -5 => "appkit-opaque-foreground",
                _ => "appkit-material-unavailable",
            },
        )
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = window;
        (BlurResult::Unsupported, "platform-hook-unavailable")
    }
}

#[cfg(target_os = "windows")]
fn windows_hwnd(
    window: &slint::Window,
) -> Result<windows_sys::Win32::Foundation::HWND, &'static str> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let window_handle = window.window_handle();
    let Ok(handle) = window_handle.window_handle() else {
        return Err("window-handle");
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return Err("non-win32-handle");
    };
    Ok(win32.hwnd.get() as _)
}

#[cfg(test)]
mod tests {
    #[test]
    fn zero_radius_disables_blur() {
        assert!(super::blur_disabled(0.0));
        assert!(super::blur_disabled(f32::NAN));
        assert!(!super::blur_disabled(0.1));
        assert!(!super::blur_disabled(100.0));
    }

    #[test]
    fn backend_name_is_non_empty() {
        assert!(!super::backend_name().is_empty());
    }
}
