//! Isolated owned-HWND layering/lifecycle candidate.
//!
//! The backdrop owns a *separate* foreground HWND, keeping composition effects
//! out of the foreground window's render tree. The runtime probe keeps both
//! hidden and offscreen throughout: no desktop capture or window activation.
//! This is not integrated with a Slint window.

use super::windows_composition::GaussianBackdrop;
use windows::{
    core::{w, Interface, Result, BOOL},
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH},
        System::{LibraryLoader::GetModuleHandleW, WinRT::Composition::ICompositorDesktopInterop},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GetForegroundWindow, GetWindow,
            GetWindowLongPtrW, GetWindowRect, IsWindow, IsWindowVisible, RegisterClassW,
            SendMessageW, SetWindowPos, UnregisterClassW, GWL_EXSTYLE, GW_OWNER, HTTRANSPARENT,
            MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOZORDER, WINDOW_EX_STYLE, WM_MOUSEACTIVATE,
            WM_NCHITTEST, WNDCLASSW, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
    UI::Composition::{Compositor, Desktop::DesktopWindowTarget},
};
use windows_numerics::Vector2;

unsafe extern "system" fn fixture_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

struct OwnedWindow(HWND);
impl Drop for OwnedWindow {
    fn drop(&mut self) {
        if unsafe { IsWindow(Some(self.0)).as_bool() } {
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }
}

struct OwnedPair {
    // Drop foreground first; owned windows must not outlive their owner.
    foreground: OwnedWindow,
    backdrop: OwnedWindow,
    target: DesktopWindowTarget,
    graph: GaussianBackdrop,
}

impl OwnedPair {
    fn new(compositor: &Compositor, instance: HINSTANCE) -> Result<Self> {
        // Layered + transparent is required for cross-process pointer pass
        // through. HTTRANSPARENT alone only searches same-thread windows.
        // A visible integration must still verify that this combination with
        // NOREDIRECTIONBITMAP renders on the target Windows/DWM versions.
        let base = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED;
        let backdrop = OwnedWindow(unsafe {
            CreateWindowExW(
                base | WS_EX_NOREDIRECTIONBITMAP,
                w!("ClaudexStatsBlurIsolated"),
                w!("Claudex blur hidden fixture backdrop"),
                WS_POPUP,
                -24000,
                -24000,
                360,
                336,
                None,
                None,
                Some(instance),
                None,
            )?
        });
        let enabled = BOOL(1);
        unsafe {
            DwmSetWindowAttribute(
                backdrop.0,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                &enabled as *const BOOL as *const core::ffi::c_void,
                size_of::<BOOL>() as u32,
            )?
        };
        // An owned top-level window stays above its owner, avoiding the
        // production bug where the backdrop visual covers Slint controls.
        let foreground = OwnedWindow(unsafe {
            CreateWindowExW(
                base,
                w!("ClaudexStatsBlurIsolated"),
                w!("Claudex blur hidden fixture foreground"),
                WS_POPUP,
                -24000,
                -24000,
                360,
                336,
                Some(backdrop.0),
                None,
                Some(instance),
                None,
            )?
        });
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(backdrop.0, false)? };
        let graph = GaussianBackdrop::new(compositor, 16.0, 0.2)?;
        graph.visual().SetSize(Vector2 { X: 360.0, Y: 336.0 })?;
        target.SetRoot(graph.visual())?;
        Ok(Self {
            foreground,
            backdrop,
            target,
            graph,
        })
    }

    fn set_rect(&self, x: i32, y: i32, width: i32, height: i32) -> Result<()> {
        assert!(width > 0 && height > 0);
        for hwnd in [self.backdrop.0, self.foreground.0] {
            unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    x,
                    y,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )?;
            }
        }
        self.graph.visual().SetSize(Vector2 {
            X: width as f32,
            Y: height as f32,
        })?;
        Ok(())
    }

    fn assert_rect(&self, expected: (i32, i32, i32, i32)) -> Result<()> {
        for hwnd in [self.backdrop.0, self.foreground.0] {
            let mut rect = RECT::default();
            unsafe { GetWindowRect(hwnd, &mut rect)? };
            assert_eq!((rect.left, rect.top, rect.right, rect.bottom), expected);
        }
        let size = self.graph.visual().Size()?;
        assert_eq!(size.X as i32, expected.2 - expected.0);
        assert_eq!(size.Y as i32, expected.3 - expected.1);
        Ok(())
    }
}

impl Drop for OwnedPair {
    fn drop(&mut self) {
        // Detach and close the composition target before native window Drop.
        // Do not leave a target referring to a destroyed HWND.
        let _ = self.target.Close();
    }
}

fn assert_styles(hwnd: HWND, extra: WINDOW_EX_STYLE) {
    let styles = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32);
    let required = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | extra;
    assert_eq!(styles & required, required);
    assert_eq!((styles & WS_EX_APPWINDOW).0, 0);
    assert!(!unsafe { IsWindowVisible(hwnd).as_bool() });
    assert_eq!(
        unsafe { SendMessageW(hwnd, WM_NCHITTEST, None, None) }.0,
        HTTRANSPARENT as isize
    );
    assert_eq!(
        unsafe { SendMessageW(hwnd, WM_MOUSEACTIVATE, None, None) }.0,
        MA_NOACTIVATE as isize
    );
}

/// Run one hidden, offscreen owned-window lifecycle, on an initialized STA/UI
/// thread with a DispatcherQueue. No `ShowWindow` or foreground mutation.
pub fn probe(compositor: &Compositor) -> Result<()> {
    let before = unsafe { GetForegroundWindow() };
    let instance = HINSTANCE(unsafe { GetModuleHandleW(None)? }.0);
    let class = WNDCLASSW {
        lpfnWndProc: Some(fixture_proc),
        hInstance: instance,
        lpszClassName: w!("ClaudexStatsBlurIsolated"),
        ..Default::default()
    };
    let atom = unsafe { RegisterClassW(&class) };
    if atom == 0 {
        return Err(windows::core::Error::from_win32());
    }
    // A closure ensures all owned windows drop even if an operation fails.
    let result = (|| {
        let pair = OwnedPair::new(compositor, instance)?;
        let backdrop = pair.backdrop.0;
        let foreground = pair.foreground.0;
        assert_styles(backdrop, WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED);
        assert_styles(foreground, WS_EX_LAYERED);
        assert_eq!(unsafe { GetWindow(foreground, GW_OWNER)? }, backdrop);
        pair.assert_rect((-24000, -24000, -23640, -23664))?;
        pair.set_rect(-23000, -22000, 480, 420)?;
        pair.assert_rect((-23000, -22000, -22520, -21580))?;
        pair.graph.set_sigma(32.0)?;
        pair.graph.set_opacity(0.65)?;
        assert_eq!(pair.graph.readback()?, (32.0, 0.65));
        assert_eq!(unsafe { GetForegroundWindow() }, before);
        drop(pair);
        assert!(!unsafe { IsWindow(Some(foreground)).as_bool() });
        assert!(!unsafe { IsWindow(Some(backdrop)).as_bool() });
        assert_eq!(unsafe { GetForegroundWindow() }, before);
        println!("owned_hwnd=PASS hidden=true noactivate=true toolwindow=true clickthrough_styles=true hit_test_messages=true foreground_owned_by_backdrop=true resize_sync=true composition_target=true destroyed=true foreground_unchanged=true visible_hit_test=UNRUN");
        Ok(())
    })();
    unsafe { UnregisterClassW(w!("ClaudexStatsBlurIsolated"), Some(instance))? };
    result
}
