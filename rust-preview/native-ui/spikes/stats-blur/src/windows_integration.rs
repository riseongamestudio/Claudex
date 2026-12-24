//! Region-only physical-pixel backdrop for the independent Stats Monitor.
//!
//! `glass` has the compositor draw it. Where that cannot be had, the rest here
//! samples it, as described next.
//!
//! HostBackdropBrush is intentionally NOT used: Windows preblurs that source,
//! so requesting 1px could never remove the baked-in system blur. Only this private
//! magnifier excludes the two monitor HWNDs from its own source. It never sets
//! display affinity or changes another capture application's window policy.
//! Pixels stay in reusable memory, are never saved/transmitted, and are wiped
//! on teardown. The foreground tint/alpha is entirely independent.
#[path = "windows_glass.rs"]
mod glass;
#[path = "windows_sampler.rs"]
mod sampler;
use crate::{blur_opaque_bgra, physical_radius_from_percent};
use std::{
    cell::RefCell,
    ffi::c_void,
    time::{Duration, Instant},
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::{
    core::{w, Error, Result},
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::{
            ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
            SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
        },
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect,
                GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, KillTimer,
                RegisterClassW, SetTimer, SetWindowPos, ShowWindow, UpdateLayeredWindow,
                HTTRANSPARENT, MA_NOACTIVATE, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, ULW_ALPHA, WINDOWPOS,
                WM_ACTIVATE, WM_DESTROY, WM_DPICHANGED, WM_DWMCOMPOSITIONCHANGED, WM_MOUSEACTIVATE,
                WM_MOVE, WM_NCDESTROY, WM_NCHITTEST, WM_SHOWWINDOW, WM_SIZE, WM_TIMER,
                WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING, WNDCLASSW, WS_EX_LAYERED,
                WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
                WS_POPUP,
            },
        },
    },
};

const SUBCLASS_ID: usize = 0x4344_424c;
const TIMER_ID: usize = 0x4344_4250;
const FRAME_READY: u32 = 0x8000 + 0x33b;
// Watch visibility, geometry and desktop transitions. The producer posts each
// changed frame immediately, independently of this maintenance timer.
const REFRESH_MS: u32 = 50;
/// With the compositor at work, only those transitions are left to watch.
const WATCH_MS: u32 = 200;
const CLASS: windows::core::PCWSTR = w!("ClaudexPhysicalPixelBackdrop");
// Refuse unexpectedly large allocations; no desktop-wide/full-monitor source.
const MAX_PIXELS: usize = 2_000_000;
#[link(name = "user32")]
extern "system" {
    fn GetDpiForWindow(hwnd: HWND) -> u32;
    fn GetThreadDesktop(thread_id: u32) -> *mut c_void;
    fn GetUserObjectInformationW(
        handle: *mut c_void,
        index: i32,
        info: *mut c_void,
        length: u32,
        needed: *mut u32,
    ) -> i32;
}
// Desktop DC reads fail while Windows is locked or our desktop is inactive.
// Do not acquire a DC then. A timer remains alive to resume on return.
pub fn on_input_desktop() -> bool {
    const UOI_IO: i32 = 6;
    let mut active = 0i32;
    unsafe {
        let desktop = GetThreadDesktop(GetCurrentThreadId());
        !desktop.is_null()
            && GetUserObjectInformationW(
                desktop,
                UOI_IO,
                (&mut active as *mut i32).cast(),
                4,
                std::ptr::null_mut(),
            ) != 0
            && active != 0
    }
}
thread_local! { static STATE: RefCell<Option<Host>> = const { RefCell::new(None) }; }

/// Corner of the window in front, in its own units. Rounded in the pixels: a
/// window rounded by Windows 11 also gets its rim and shadow.
const CORNER: f32 = 8.;

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    width: usize,
    height: usize,
}
impl Surface {
    fn new(width: usize, height: usize) -> Result<Self> {
        if width == 0 || height == 0 || width.checked_mul(height).is_none_or(|n| n > MAX_PIXELS) {
            return Err(Error::new(
                windows::Win32::Foundation::E_INVALIDARG,
                "monitor backdrop extent exceeds bounded region",
            ));
        }
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.0.is_null() {
            return Err(Error::from_win32());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = match unsafe {
            CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        } {
            Ok(bitmap) => bitmap,
            Err(error) => {
                let _ = unsafe { DeleteDC(dc) };
                return Err(error);
            }
        };
        let previous = unsafe { SelectObject(dc, HGDIOBJ(bitmap.0)) };
        if previous.0.is_null() || previous.0 as isize == -1 {
            let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
            let _ = unsafe { DeleteDC(dc) };
            return Err(Error::from_win32());
        }
        Ok(Self {
            dc,
            bitmap,
            previous,
            bits: bits.cast(),
            width,
            height,
        })
    }
    fn publish(&mut self, hwnd: HWND, origin: POINT, frame: &[u8]) -> Result<()> {
        if frame.len() != self.width * self.height * 4 {
            return Err(Error::from(windows::Win32::Foundation::E_INVALIDARG));
        }
        unsafe {
            std::ptr::copy_nonoverlapping(frame.as_ptr(), self.bits, frame.len());
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let publication = unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&origin),
                Some(&SIZE {
                    cx: self.width as i32,
                    cy: self.height as i32,
                }),
                Some(self.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        };
        publication
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            std::ptr::write_bytes(self.bits, 0, self.width * self.height * 4);
        }

        let _ = unsafe { SelectObject(self.dc, self.previous) };
        let _ = unsafe { DeleteObject(HGDIOBJ(self.bitmap.0)) };
        let _ = unsafe { DeleteDC(self.dc) };
    }
}

struct Host {
    foreground: HWND,
    hwnd: HWND,
    glass: Option<glass::Glass>,
    worker: Option<sampler::Worker>,
    subclass: bool,
    radius: usize,
    surface: Option<Surface>,
    last_geometry: Option<(i32, i32, i32, i32, u32)>,
    retry_after: Option<Instant>,
}
unsafe extern "system" fn host_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        m if m == FRAME_READY || (m == WM_TIMER && wparam.0 == TIMER_ID) => {
            STATE.with(|state| {
                if let Ok(mut state) = state.try_borrow_mut() {
                    if let Some(host) = state.as_mut().filter(|h| h.hwnd == hwnd) {
                        if host.retry_after.is_none_or(|until| Instant::now() >= until) {
                            if let Err(error) = host.sync(false) {
                                if host.retry_after.is_none() {
                                    eprintln!("Stats Monitor backdrop paused: {error}");
                                }
                                host.hide();
                                host.retry_after = Some(Instant::now() + Duration::from_secs(1));
                            } else {
                                host.retry_after = None;
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        // The compositor began anew and knows nothing of the old picture.
        WM_DWMCOMPOSITIONCHANGED => {
            STATE.with(|state| {
                if let Ok(mut state) = state.try_borrow_mut() {
                    if let Some(host) = state.as_mut().filter(|h| h.hwnd == hwnd) {
                        if host.glass.take().is_some() {
                            host.hide();
                            host.glass = glass::Glass::new(host.foreground, hwnd).ok();
                        }
                    }
                }
            });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}
impl Host {
    /// Drawn by the compositor where it can be, else from samples.
    fn new(foreground: HWND, radius: usize) -> Result<Self> {
        Self::with(foreground, radius, true).or_else(|error| {
            eprintln!("Stats Monitor backdrop is sampled: {error}");
            Self::with(foreground, radius, false)
        })
    }
    fn with(foreground: HWND, radius: usize, composed: bool) -> Result<Self> {
        let instance = HINSTANCE(unsafe { GetModuleHandleW(None)? }.0);
        unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(host_proc),
                hInstance: instance,
                lpszClassName: CLASS,
                ..Default::default()
            });
        }
        let surface = if composed {
            WS_EX_NOREDIRECTIONBITMAP
        } else {
            Default::default()
        };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED | surface,
                CLASS,
                w!(""),
                WS_POPUP,
                -32000,
                -32000,
                1,
                1,
                None,
                None,
                Some(instance),
                None,
            )?
        };
        let mut host = Self {
            foreground,
            hwnd,
            glass: None,
            worker: None,
            subclass: false,
            radius,
            surface: None,
            last_geometry: None,
            retry_after: None,
        };
        if composed {
            host.glass = Some(glass::Glass::new(foreground, hwnd)?);
        }
        unsafe {
            SetWindowSubclass(foreground, Some(foreground_proc), SUBCLASS_ID, 0).ok()?;
        }
        host.subclass = true;
        let every = if composed { WATCH_MS } else { REFRESH_MS };
        if unsafe { SetTimer(Some(hwnd), TIMER_ID, every, None) } == 0 {
            return Err(Error::from_win32());
        }
        Ok(host)
    }
    fn hide(&self) {
        if let Some(w) = &self.worker {
            w.request(None);
        }
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
    }
    fn visible(&self) -> bool {
        let mut cloaked = 0u32;
        unsafe {
            on_input_desktop()
                && IsWindowVisible(self.foreground).as_bool()
                && !IsIconic(self.foreground).as_bool()
                && DwmGetWindowAttribute(
                    self.foreground,
                    DWMWA_CLOAKED,
                    (&mut cloaked as *mut u32).cast(),
                    4,
                )
                .is_ok()
                && cloaked == 0
        }
    }
    // WM_MOVE, WM_SIZE and WM_WINDOWPOSCHANGED can all arrive for one drag
    // sample. Follow the position immediately, and only resample on a tick.
    fn follow(&mut self) -> Result<()> {
        if self.glass.is_some() {
            return self.sync(true);
        }
        if !self.visible() {
            self.hide();
            return Ok(());
        }
        let mut rect = RECT::default();
        let mut origin = POINT::default();
        unsafe {
            GetClientRect(self.foreground, &mut rect)?;
            ClientToScreen(self.foreground, &mut origin).ok()?;
        }
        if self
            .last_geometry
            .is_none_or(|(_, _, w, h, _)| w != rect.right || h != rect.bottom)
        {
            self.hide();
            self.retry_after = None;
        } else if unsafe { IsWindowVisible(self.hwnd).as_bool() } {
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(self.foreground),
                    origin.x,
                    origin.y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                )?;
            }
        }
        Ok(())
    }
    fn sync(&mut self, force: bool) -> Result<()> {
        if !self.visible() {
            self.hide();
            self.surface.take();
            self.last_geometry = None;
            return Ok(());
        }
        let mut rect = RECT::default();
        unsafe {
            GetClientRect(self.foreground, &mut rect)?;
        }
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        if width <= 0 || height <= 0 {
            self.hide();
            return Ok(());
        }
        let mut origin = POINT {
            x: rect.left,
            y: rect.top,
        };
        unsafe {
            ClientToScreen(self.foreground, &mut origin).ok()?;
        }
        let dpi = unsafe { GetDpiForWindow(self.foreground) }.max(96);
        if (width as usize) * (height as usize) > MAX_PIXELS {
            return Err(Error::from(windows::Win32::Foundation::E_INVALIDARG));
        }
        let request = sampler::Request {
            rect: RECT {
                left: origin.x,
                top: origin.y,
                right: origin.x + width,
                bottom: origin.y + height,
            },
            radius: self.radius,
            dpi,
        };
        if let Some(glass) = &mut self.glass {
            let shown = unsafe { IsWindowVisible(self.hwnd).as_bool() };
            glass.show(request, !shown)?;
            if force || !shown {
                unsafe {
                    SetWindowPos(
                        self.hwnd,
                        Some(self.foreground),
                        origin.x,
                        origin.y,
                        width,
                        height,
                        SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
                    )?;
                }
            }
            return if shown {
                Ok(())
            } else {
                glass.show(request, true)
            };
        }
        if self.worker.is_none() {
            self.worker = Some(sampler::Worker::start(self.foreground, self.hwnd)?);
        }
        let worker = self.worker.as_ref().unwrap();
        worker.request(Some(request));
        if worker.failed() {
            self.worker.take();
            return Err(Error::new(
                windows::Win32::Foundation::E_FAIL,
                "monitor background producer unavailable",
            ));
        }
        let Some((captured, frame)) = worker.take() else {
            return Ok(());
        };
        if captured != request {
            worker.recycle(frame);
            return Ok(());
        }
        let geometry = (origin.x, origin.y, width, height, dpi);
        let changed = self.last_geometry != Some(geometry)
            || !unsafe { IsWindowVisible(self.hwnd).as_bool() };
        if self
            .surface
            .as_ref()
            .is_none_or(|s| s.width != width as usize || s.height != height as usize)
        {
            self.surface = Some(Surface::new(width as usize, height as usize)?);
        }
        let result = self
            .surface
            .as_mut()
            .unwrap()
            .publish(self.hwnd, origin, &frame.0);
        worker.recycle(frame);
        if result.is_err() {
            self.worker.take();
            result?;
        }
        if changed || force {
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(self.foreground),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
                )?;
            }
        }
        self.last_geometry = Some(geometry);
        Ok(())
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.hide();
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_ID) };
        if self.subclass {
            let _ = unsafe {
                RemoveWindowSubclass(self.foreground, Some(foreground_proc), SUBCLASS_ID)
            };
        }
        self.surface.take();
        self.worker.take();
        self.glass.take();
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}
unsafe extern "system" fn foreground_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let hiding = message == WM_DESTROY
        || message == WM_NCDESTROY
        || (message == WM_SHOWWINDOW && wparam.0 == 0)
        || (message == WM_WINDOWPOSCHANGING
            && lparam.0 != 0
            && unsafe {
                (*(lparam.0 as *const WINDOWPOS))
                    .flags
                    .contains(SWP_HIDEWINDOW)
            });
    if hiding {
        STATE.with(|state| {
            if let Ok(state) = state.try_borrow() {
                if let Some(host) = state.as_ref().filter(|h| h.foreground == hwnd) {
                    host.hide();
                }
            }
        });
    }
    if message == WM_NCDESTROY {
        clear_backdrop();
    }
    let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    if matches!(
        message,
        WM_WINDOWPOSCHANGED | WM_SHOWWINDOW | WM_SIZE | WM_MOVE | WM_DPICHANGED | WM_ACTIVATE
    ) {
        STATE.with(|state| {
            if let Ok(mut state) = state.try_borrow_mut() {
                if let Some(host) = state.as_mut().filter(|h| h.foreground == hwnd) {
                    if host.follow().is_err() {
                        host.hide();
                    }
                }
            }
        });
    }
    result
}

/// UI percent 0..100 -> rounded physical radius 0..40; opacity is never changed.
/// Only the monitor client rectangle is sampled, only while visible. No pixels
/// leave transient process memory. The user capture policy is never modified.
pub fn configure_backdrop(hwnd: isize, percent: f32) -> std::result::Result<(), String> {
    let radius =
        physical_radius_from_percent(percent).map_err(|_| "invalid physical blur radius")?;
    let foreground = HWND(hwnd as *mut c_void);
    if !unsafe { IsWindow(Some(foreground)).as_bool() }
        || unsafe { GetWindowThreadProcessId(foreground, None) != GetCurrentThreadId() }
    {
        return Err("configure_backdrop requires own UI-thread HWND".into());
    }
    if radius == 0 {
        clear_backdrop();
        return Ok(());
    }
    STATE.with(|state| {
        let mut state = state
            .try_borrow_mut()
            .map_err(|_| "reentrant backdrop configuration")?;
        if state.as_ref().is_none_or(|h| h.foreground != foreground) {
            state.take();
            *state = Some(Host::new(foreground, radius).map_err(|e| e.to_string())?);
        }
        let host = state.as_mut().unwrap();
        let changed = host.radius != radius;
        host.radius = radius;
        host.sync(changed)
            .inspect_err(|_| host.hide())
            .map_err(|e| e.to_string())
    })
}
pub fn clear_backdrop() {
    STATE.with(|state| {
        if let Ok(mut state) = state.try_borrow_mut() {
            state.take();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_corners_are_cut_and_all_alike() {
        let (w, h) = (40, 30);
        let mut pixels = vec![200u8; w * h * 4];
        sampler::clip_corners(&mut pixels, w, h, 12.);
        let at = |x: usize, y: usize| pixels[(y * w + x) * 4 + 3];
        for (x, y) in [(0, 0), (39, 0), (0, 29), (39, 29)] {
            assert_eq!(at(x, y), 0);
        }
        for (x, y) in [(12, 0), (0, 12), (20, 15), (27, 29), (5, 5)] {
            assert_eq!(at(x, y), 200);
        }
        assert!((1..200).contains(&at(3, 3)));
        assert_eq!(at(3, 3), at(36, 26));
    }
    #[test]
    fn hidden_host_lifecycle_preserves_affinity_without_sampling_or_activation() {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowDisplayAffinity,
        };
        let before = unsafe { GetForegroundWindow() };
        let instance = HINSTANCE(unsafe { GetModuleHandleW(None).unwrap() }.0);
        unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(host_proc),
                hInstance: instance,
                lpszClassName: w!("ClaudexPixelBlurHiddenFixture"),
                ..Default::default()
            });
        }
        let foreground = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("ClaudexPixelBlurHiddenFixture"),
                w!(""),
                WS_POPUP,
                -32000,
                -32000,
                360,
                336,
                None,
                None,
                Some(instance),
                None,
            )
            .unwrap()
        };
        let mut original = 0;
        unsafe {
            GetWindowDisplayAffinity(foreground, &mut original).unwrap();
        }
        assert_eq!(
            original, 0,
            "new fixture HWND must have unrestricted capture policy"
        );
        configure_backdrop(foreground.0 as isize, 2.5).unwrap();
        STATE.with(|state| {
            let state = state.borrow();
            let host = state.as_ref().unwrap();
            assert_eq!(host.radius, 1);
            assert!(
                host.surface.is_none(),
                "hidden windows must not sample anything"
            );
            assert!(!unsafe { IsWindowVisible(host.hwnd).as_bool() });
            let mut affinity = 0;
            unsafe {
                GetWindowDisplayAffinity(host.hwnd, &mut affinity).unwrap();
            }
            assert_eq!(affinity, original);
            unsafe {
                GetWindowDisplayAffinity(foreground, &mut affinity).unwrap();
            }
            assert_eq!(affinity, original);
        });
        // Slider reconfiguration must retain the private sampler strategy,
        // not switch to global display-affinity exclusion at another radius.
        // Keep the fixture hidden throughout: no sampler or pixels are needed
        // to inspect the actual front/back native capture policy.
        for (percent, radius) in [(25., 10), (100., 40), (2.5, 1)] {
            configure_backdrop(foreground.0 as isize, percent).unwrap();
            STATE.with(|state| {
                let state = state.borrow();
                let host = state.as_ref().unwrap();
                assert_eq!(host.radius, radius);
                assert!(host.worker.is_none());
                assert!(host.surface.is_none());
                for hwnd in [foreground, host.hwnd] {
                    let mut affinity = u32::MAX;
                    unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity).unwrap() };
                    assert_eq!(
                        affinity, 0,
                        "blur must not exclude either HWND from screenshots"
                    );
                    assert!(!unsafe { IsWindowVisible(hwnd).as_bool() });
                }
            });
        }
        clear_backdrop();
        clear_backdrop();
        let mut restored = 0;
        unsafe {
            GetWindowDisplayAffinity(foreground, &mut restored).unwrap();
        }
        assert_eq!(restored, original);
        assert!(unsafe { IsWindow(Some(foreground)).as_bool() });
        assert_eq!(unsafe { GetForegroundWindow() }, before);
        unsafe {
            DestroyWindow(foreground).unwrap();
        }
    }
}
