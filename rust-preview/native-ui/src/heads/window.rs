//! What the systems' windows need beyond Slint.
use super::{Screen, motion::unfold};
use slint::winit_030::WinitWindowAccessor;

/// Makes a window that never takes the keyboard. Its attributes are read
/// as it is made, not as it is shown.
pub fn quietly<T>(make: impl FnOnce() -> T) -> T {
    of_kind(super::Kind::Quiet, make)
}
/// Makes a window that stands beside the heads and is no app of its own.
pub fn beside<T>(make: impl FnOnce() -> T) -> T {
    of_kind(super::Kind::Beside, make)
}
fn of_kind<T>(kind: super::Kind, make: impl FnOnce() -> T) -> T {
    super::KIND.set(kind);
    let made = make();
    super::KIND.set(super::Kind::App);
    made
}

/// Owns the heads' windows, unseen. Windows gives a button in the task bar to
/// every window without an owner, whatever is changed about it later.
#[cfg(windows)]
pub fn owner() -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    thread_local! {
        static OWNER: isize = {
            let class: Vec<u16> = "Static\0".encode_utf16().collect();
            let none = std::ptr::null_mut();
            unsafe {
                CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), std::ptr::null(), WS_POPUP,
                    0, 0, 0, 0, none, none, none, std::ptr::null()) as isize
            }
        };
    }
    OWNER.with(|owner| *owner)
}

/// Shows a quiet window, or hides it. After the first time the system is
/// asked directly: showing again through winit would take the keyboard.
pub fn stand(component: &impl slint::ComponentHandle, up: bool) -> bool {
    let window = component.window();
    if !window.is_visible() {
        if !up || component.show().is_err() {
            return !up;
        }
        still(window);
        #[cfg(target_os = "macos")]
        float(window, 0.);
    } else {
        #[cfg(windows)]
        if let Some(hwnd) = handle(window) {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            let turn = if up { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
            let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            unsafe { SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, turn | still) };
        }
        self::still(window);
        #[cfg(target_os = "macos")]
        float(window, if up { 0. } else { -1. });
    }
    window.request_redraw();
    true
}

/// Lays windows that are shown over one another, the first on top. Going down
/// from that one, no other is seen over it on the way.
pub fn stack<'a>(windows: impl Iterator<Item = &'a slint::Window>) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let how = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        let mut over = HWND_TOPMOST;
        for hwnd in windows.filter_map(handle) {
            unsafe { SetWindowPos(hwnd, over, 0, 0, 0, 0, how) };
            over = hwnd;
        }
    }
    #[cfg(target_os = "macos")]
    {
        let mut over = std::ptr::null_mut();
        for view in windows.filter_map(handle) {
            // Live Slint NSViews, borrowed only on this UI thread.
            unsafe { crate::mac_notifications::lay_under(view, over) };
            over = view;
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    windows.for_each(drop);
}

/// Keeps a window from being one of the open ones and from taking the keyboard.
/// winit writes its own idea of this over it while a window is first shown.
pub fn still(_window: &slint::Window) {
    #[cfg(windows)]
    if let Some(hwnd) = handle(_window) {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let quiet = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize;
            if style & quiet != quiet {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | quiet);
            }
        }
    }
}

/// Only the place changes, and what the window shows goes along with it as it
/// is: without the last of these the system works out what to draw anew.
#[cfg(windows)]
const ONLY_MOVE: u32 = {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOREDRAW
};

/// Moves a window without having it drawn again.
pub fn shift(window: &slint::Window, x: i32, y: i32) {
    #[cfg(windows)]
    if let Some(hwnd) = handle(window) {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        unsafe { SetWindowPos(hwnd, std::ptr::null_mut(), x, y, 0, 0, ONLY_MOVE) };
        return;
    }
    window.set_position(slint::PhysicalPosition::new(x, y));
}

/// Moves several windows at once, so that they are seen to move together.
pub fn shift_all<'a>(moves: impl Iterator<Item = (&'a slint::Window, (i32, i32))>) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let moves: Vec<_> = moves.collect();
        if moves.len() > 1 {
            let none = std::ptr::null_mut();
            let mut batch = unsafe { BeginDeferWindowPos(moves.len() as i32) };
            for (window, (x, y)) in &moves {
                if let Some(hwnd) = handle(window).filter(|_| !batch.is_null()) {
                    batch = unsafe { DeferWindowPos(batch, hwnd, none, *x, *y, 0, 0, ONLY_MOVE) };
                }
            }
            if !batch.is_null() && unsafe { EndDeferWindowPos(batch) } != 0 {
                return;
            }
        }
        for (window, (x, y)) in moves {
            shift(window, x, y);
        }
    }
    #[cfg(not(windows))]
    for (window, (x, y)) in moves {
        shift(window, x, y);
    }
}

/// Keeps one window above another, even when that is clicked.
pub fn above(window: &slint::Window, under: &slint::Window) {
    #[cfg(windows)]
    if let (Some(hwnd), Some(under)) = (handle(window), handle(under)) {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, under as isize);
            // The new owner counts only from the next time it is raised.
            let how = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, how);
        }
    }
    #[cfg(not(windows))]
    let _ = (window, under);
}

/// Where the pointer is on the whole desktop.
pub fn pointer(_window: &slint::Window) -> Option<(f32, f32)> {
    // A check moves a pointer of its own, not the person's.
    #[cfg(debug_assertions)]
    if let Some(file) = std::env::var_os("CLAUDEX_TEST_POINTER") {
        let text = std::fs::read_to_string(file).ok()?;
        let (x, y) = text.trim().split_once(' ')?;
        return x.parse().ok().zip(y.parse().ok());
    }
    #[cfg(windows)]
    {
        let mut at = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        let known =
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&raw mut at) };
        (known != 0).then_some((at.x as f32, at.y as f32))
    }
    #[cfg(target_os = "macos")]
    {
        let (x, y) = crate::mac_notifications::pointer();
        let scale = _window.scale_factor();
        Some((x as f32 * scale, y as f32 * scale))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    None
}

#[cfg(windows)]
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: windows_sys::Win32::Foundation::HWND,
        key: u32,
        value: *const std::ffi::c_void,
        size: u32,
    ) -> i32;
    fn DwmRegisterThumbnail(
        on: windows_sys::Win32::Foundation::HWND,
        of: windows_sys::Win32::Foundation::HWND,
        thumb: *mut isize,
    ) -> i32;
    fn DwmUpdateThumbnailProperties(thumb: isize, how: *const Thumb) -> i32;
    fn DwmUnregisterThumbnail(thumb: isize) -> i32;
}

pub fn bring(window: &slint::Window) {
    #[cfg(windows)]
    if let Some(hwnd) = handle(window) {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        const CORNERS: u32 = 33;
        const RIM: u32 = 34;
        let round = 2u32;
        unsafe {
            DwmSetWindowAttribute(hwnd, CORNERS, (&raw const round).cast(), 4);
            // Blue, green, red.
            let rim = 0x0056_5a5e_u32;
            DwmSetWindowAttribute(hwnd, RIM, (&raw const rim).cast(), 4);
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_TOOLWINDOW as isize);
            SetForegroundWindow(hwnd);
        }
    }
    #[cfg(target_os = "macos")]
    float(window, 12.);
    window.with_winit_window(|w| w.focus_window());
    window.request_redraw();
}

#[cfg(target_os = "macos")]
pub fn float(window: &slint::Window, corner: f64) {
    if let Some(view) = handle(window) {
        // Live Slint NSView, borrowed only on this UI thread.
        unsafe { crate::mac_notifications::float_window(view, corner) };
    }
}

#[cfg(windows)]
fn handle(window: &slint::Window) -> Option<windows_sys::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(raw) => Some(raw.hwnd.get() as _),
        _ => None,
    }
}
#[cfg(target_os = "macos")]
fn handle(window: &slint::Window) -> Option<*mut std::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::AppKit(raw) => Some(raw.ns_view.as_ptr()),
        _ => None,
    }
}

#[cfg(windows)]
#[repr(C)]
struct Thumb {
    flags: u32,
    to: windows_sys::Win32::Foundation::RECT,
    from: windows_sys::Win32::Foundation::RECT,
    alpha: u8,
    visible: i32,
    client_only: i32,
}

/// Draws a window larger or smaller than it is, on its way out of a head. On
/// Windows the window itself is hidden meanwhile and the system draws a live
/// picture of it; a Mac can do that to the window as it stands.
pub struct Curtain {
    #[cfg(windows)]
    stage: windows_sys::Win32::Foundation::HWND,
    #[cfg(windows)]
    thumb: isize,
    #[cfg(windows)]
    of: windows_sys::Win32::Foundation::HWND,
    #[cfg(windows)]
    size: (i32, i32),
    #[cfg(target_os = "macos")]
    view: *mut std::ffi::c_void,
    /// The point everything shrinks to, from the window's corner.
    tip: (f32, f32),
}
#[cfg(windows)]
fn cloak(hwnd: windows_sys::Win32::Foundation::HWND, on: bool) {
    const CLOAK: u32 = 13;
    let on = i32::from(on);
    unsafe { DwmSetWindowAttribute(hwnd, CLOAK, (&raw const on).cast(), 4) };
}
/// Keeps a window that is shown from being seen yet. False if the system has
/// not made it so far.
pub fn hold_back(window: &slint::Window) -> bool {
    #[cfg(windows)]
    if let Some(hwnd) = handle(window) {
        cloak(hwnd, true);
        return true;
    }
    #[cfg(target_os = "macos")]
    if let Some(view) = handle(window) {
        unsafe { crate::mac_notifications::scale_window(view, 1., (0., 0.), 0.) };
        return true;
    }
    let _ = window;
    false
}
impl Curtain {
    /// The window has to be shown and in its place.
    pub fn new(window: &slint::Window, tip: (f32, f32), part: f32) -> Option<Self> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
            let of = handle(window)?;
            let mut at = RECT::default();
            unsafe { GetWindowRect(of, &raw mut at) };
            let size = (at.right - at.left, at.bottom - at.top);
            let class: Vec<u16> = "Static\0".encode_utf16().collect();
            let none = std::ptr::null_mut();
            // Nothing of its own to draw, and nothing to click.
            let style = WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_TRANSPARENT
                | WS_EX_LAYERED
                | WS_EX_TOPMOST;
            let mut this = unsafe {
                let stage = CreateWindowExW(
                    style,
                    class.as_ptr(),
                    std::ptr::null(),
                    WS_POPUP,
                    at.left,
                    at.top,
                    size.0,
                    size.1,
                    none,
                    none,
                    none,
                    std::ptr::null(),
                );
                if stage.is_null() {
                    cloak(of, false);
                    return None;
                }
                SetLayeredWindowAttributes(stage, 0, 255, LWA_ALPHA);
                Self {
                    stage,
                    thumb: 0,
                    of,
                    size,
                    tip,
                }
            };
            if unsafe { DwmRegisterThumbnail(this.stage, of, &raw mut this.thumb) } < 0 {
                cloak(of, false);
                return None;
            }
            this.draw(part);
            unsafe { ShowWindow(this.stage, SW_SHOWNOACTIVATE) };
            cloak(of, true);
            Some(this)
        }
        #[cfg(target_os = "macos")]
        {
            let this = Self {
                view: handle(window)?,
                tip,
            };
            this.draw(part);
            Some(this)
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = (window, tip, part);
            None
        }
    }
    pub fn draw(&self, part: f32) {
        let now = unfold(part);
        #[cfg(windows)]
        {
            let along = |tip: f32, size: i32| {
                let near = tip * (1. - now.scale);
                (
                    near.round() as i32,
                    (near + size as f32 * now.scale).round() as i32,
                )
            };
            let ((left, right), (top, bottom)) = (
                along(self.tip.0, self.size.0),
                along(self.tip.1, self.size.1),
            );
            let how = Thumb {
                // Where, how solid, and that it is seen.
                flags: 0x1 | 0x4 | 0x8,
                to: windows_sys::Win32::Foundation::RECT {
                    left,
                    top,
                    right,
                    bottom,
                },
                from: Default::default(),
                alpha: (now.alpha * 255.) as u8,
                visible: 1,
                client_only: 0,
            };
            unsafe { DwmUpdateThumbnailProperties(self.thumb, &raw const how) };
        }
        #[cfg(target_os = "macos")]
        unsafe {
            crate::mac_notifications::scale_window(self.view, now.scale, self.tip, now.alpha)
        };
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = now;
    }
    /// The window is itself again; the picture goes a moment later.
    pub fn reveal(&self) {
        #[cfg(windows)]
        cloak(self.of, false);
        #[cfg(target_os = "macos")]
        unsafe {
            crate::mac_notifications::scale_window(self.view, 1., self.tip, 1.)
        };
    }
}
#[cfg(windows)]
impl Drop for Curtain {
    fn drop(&mut self) {
        unsafe {
            if self.thumb != 0 {
                DwmUnregisterThumbnail(self.thumb);
            }
            windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(self.stage);
        }
    }
}

/// The screen that holds `at`, or else the one the window is on.
pub fn screen(window: &slint::Window, at: Option<(i32, i32)>) -> Option<Screen> {
    let found = window.with_winit_window(|w| {
        let holds = |m: &slint::winit_030::winit::monitor::MonitorHandle| {
            let (p, s) = (m.position(), m.size());
            at.is_some_and(|(x, y)| {
                (p.x..p.x + s.width as i32).contains(&x)
                    && (p.y..p.y + s.height as i32).contains(&y)
            })
        };
        let on = w.available_monitors().find(holds);
        let on = on.or_else(|| w.primary_monitor());
        on.or_else(|| w.current_monitor()).map(|m| Screen {
            x: m.position().x,
            y: m.position().y,
            w: m.size().width as i32,
            h: m.size().height as i32,
            scale: m.scale_factor() as f32,
            hertz: m.refresh_rate_millihertz().unwrap_or_default() as f32 / 1000.,
        })
    });
    found.flatten()
}
