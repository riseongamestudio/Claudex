//! The backdrop drawn by Windows itself: a live picture of every window but
//! ours, blurred by the compositor on the graphics card at the pace of the
//! screen. No pixel comes through this process and nothing runs in it meanwhile.
//!
//! The picture is what Windows uses for its own previews of desktops. It is not
//! documented, so anything unexpected is an error, and the sampler takes over.
#[path = "windows_glass_watch.rs"]
mod watch;
use super::{sampler::Request, *};
use std::sync::{Arc, Mutex};
use watch::{Layers, Picture, Watch};
use windows::{
    core::{s, Interface, BOOL, HRESULT, PCSTR},
    Win32::{
        Foundation::E_NOTIMPL,
        Graphics::{
            Direct2D::Common::D2D1_BORDER_MODE_HARD, DirectComposition::*,
            Dwm::DwmUnregisterThumbnail, Gdi::*,
        },
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
    },
};

type Create = unsafe extern "system" fn(HWND, *mut c_void, *mut *mut c_void, *mut isize) -> HRESULT;
type Update = unsafe extern "system" fn(
    isize,
    *const HWND,
    u32,
    *const HWND,
    u32,
    *const RECT,
    *const SIZE,
    u32,
) -> HRESULT;
#[repr(C)]
struct Attribute {
    which: u32,
    value: *mut c_void,
    size: usize,
}
type SetAttribute = unsafe extern "system" fn(HWND, *mut Attribute) -> BOOL;

/// The first Windows whose picture takes these arguments; the same numbers
/// stood for others before.
const SINCE: u32 = 22_000;

fn build() -> u32 {
    #[repr(C)]
    struct Version {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        pack: [u16; 128],
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(version: *mut Version) -> i32;
    }
    let mut version = Version {
        size: size_of::<Version>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        pack: [0; 128],
    };
    unsafe { RtlGetVersion(&mut version) };
    version.build
}

pub(super) struct Glass {
    device: IDCompositionDesktopDevice,
    _target: IDCompositionTarget,
    _root: IDCompositionVisual2,
    whole: IDCompositionVisual2,
    bounds: IDCompositionRectangleClip,
    blur: IDCompositionGaussianBlurEffect,
    clip: IDCompositionRectangleClip,
    asked: Arc<Mutex<Picture>>,
    _watch: Watch,
    last: Option<Request>,
}
impl Glass {
    /// `back` has to be a window without a surface of its own.
    pub fn new(front: HWND, back: HWND) -> Result<Self> {
        if build() < SINCE {
            return Err(Error::from(E_NOTIMPL));
        }
        let missing = || Error::from(E_NOTIMPL);
        unsafe {
            let user = LoadLibraryW(w!("user32.dll"))?;
            let set = GetProcAddress(user, s!("SetWindowCompositionAttribute"));
            let set: SetAttribute = std::mem::transmute(set.ok_or_else(missing)?);
            // Without this the picture would hold the window it is shown in.
            const NOT_IN_PREVIEWS: u32 = 13;
            let mut on = 1i32;
            set(
                back,
                &mut Attribute {
                    which: NOT_IN_PREVIEWS,
                    value: (&raw mut on).cast(),
                    size: 4,
                },
            )
            .ok()?;
            let dwm = LoadLibraryW(w!("dwmapi.dll"))?;
            let numbered = |n: usize| GetProcAddress(dwm, PCSTR(n as *const u8));
            let create: Create = std::mem::transmute(numbered(163).ok_or_else(missing)?);
            let update: Update = std::mem::transmute(numbered(164).ok_or_else(missing)?);
            // It draws nothing itself, and so needs no graphics device.
            let device: IDCompositionDesktopDevice =
                DCompositionCreateDevice3(None::<&windows::core::IUnknown>)?;
            let (mut picture, mut id) = (std::ptr::null_mut(), 0);
            create(back, device.as_raw(), &mut picture, &mut id).ok()?;
            if picture.is_null() {
                return Err(missing());
            }
            let picture = IDCompositionVisual2::from_raw(picture);
            let blur = device
                .cast::<IDCompositionDevice3>()?
                .CreateGaussianBlurEffect()?;
            blur.SetBorderMode(D2D1_BORDER_MODE_HARD)?;
            // A window on the move lies on the picture, and both are blurred as
            // one, no farther than the picture goes.
            let layers = device.CreateVisual()?;
            let bounds = device.CreateRectangleClip()?;
            layers.SetClip(&bounds)?;
            layers.AddVisual(&picture, true, None)?;
            let whole = device.CreateVisual()?;
            whole.AddVisual(&layers, true, None)?;
            whole.SetEffect(&blur)?;
            let root = device.CreateVisual()?;
            root.AddVisual(&whole, true, None)?;
            let clip = device.CreateRectangleClip()?;
            root.SetClip(&clip)?;
            let target = device.CreateTargetForHwnd(back, false)?;
            target.SetRoot(&root)?;
            let asked = Arc::new(Mutex::new(Picture {
                id,
                update,
                hidden: [front, back],
                from: RECT::default(),
                desk: RECT::default(),
                layers: Layers {
                    device: device.clone(),
                    all: layers,
                    picture,
                    create,
                },
                held: None,
            }));
            let watch = Watch::start(asked.clone())?;
            Ok(Self {
                device,
                _target: target,
                _root: root,
                whole,
                bounds,
                blur,
                clip,
                asked,
                _watch: watch,
                last: None,
            })
        }
    }
    /// Shows what is behind this place. `again` after a window was shown: only
    /// those there are can be left out.
    pub fn show(&mut self, of: Request, again: bool) -> Result<()> {
        let blur = deviation(of.radius);
        let from = around(of.rect, (blur * 3.).ceil() as i32, screen(of.rect));
        let (wide, tall) = (
            (of.rect.right - of.rect.left) as f32,
            (of.rect.bottom - of.rect.top) as f32,
        );
        let stands = self.last.is_none_or(|last| last == of);
        if stands && !again && self.asked.lock().unwrap().desk == from {
            return Ok(());
        }
        let corner = CORNER * of.dpi as f32 / 96.;
        {
            let mut asked = self.asked.lock().unwrap();
            asked.look(from, !stands)?;
            asked.ask()?;
            asked.place()?;
        }
        unsafe {
            self.whole.SetOffsetX2((from.left - of.rect.left) as f32)?;
            self.whole.SetOffsetY2((from.top - of.rect.top) as f32)?;
            self.bounds.SetLeft2(0.)?;
            self.bounds.SetTop2(0.)?;
            self.bounds.SetRight2((from.right - from.left) as f32)?;
            self.bounds.SetBottom2((from.bottom - from.top) as f32)?;
            self.blur.SetStandardDeviation2(blur)?;
            self.clip.SetLeft2(0.)?;
            self.clip.SetTop2(0.)?;
            self.clip.SetRight2(wide)?;
            self.clip.SetBottom2(tall)?;
            self.clip.SetTopLeftRadiusX2(corner)?;
            self.clip.SetTopLeftRadiusY2(corner)?;
            self.clip.SetTopRightRadiusX2(corner)?;
            self.clip.SetTopRightRadiusY2(corner)?;
            self.clip.SetBottomLeftRadiusX2(corner)?;
            self.clip.SetBottomLeftRadiusY2(corner)?;
            self.clip.SetBottomRightRadiusX2(corner)?;
            self.clip.SetBottomRightRadiusY2(corner)?;
            self.device.Commit()?;
        }
        self.last = Some(of);
        Ok(())
    }
}
impl Drop for Glass {
    fn drop(&mut self) {
        let mut asked = self.asked.lock().unwrap();
        asked.held = None;
        let id = std::mem::take(&mut asked.id);
        drop(asked);
        let _ = unsafe { DwmUnregisterThumbnail(id) };
    }
}

/// The Gaussian that three boxes of this reach together come to.
fn deviation(radius: usize) -> f32 {
    let wide = 2. * radius as f32 / 3. + 1.;
    ((wide * wide - 1.) / 4.).sqrt()
}
/// What lies around is blurred in at the edges, as far as there is a screen.
fn around(rect: RECT, by: i32, screen: Option<RECT>) -> RECT {
    let Some(screen) = screen else { return rect };
    RECT {
        left: rect.left.min((rect.left - by).max(screen.left)),
        top: rect.top.min((rect.top - by).max(screen.top)),
        right: rect.right.max((rect.right + by).min(screen.right)),
        bottom: rect.bottom.max((rect.bottom + by).min(screen.bottom)),
    }
}
fn screen(rect: RECT) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let on = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(on, &mut info)
            .as_bool()
            .then_some(info.rcMonitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_blur_is_as_wide_as_that_of_the_sampler() {
        assert_eq!(deviation(0), 0.);
        assert!((deviation(40) - 13.8).abs() < 0.1, "{}", deviation(40));
    }
    #[test]
    fn edges_take_in_what_is_around_them_on_the_screen_alone() {
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let screen = Some(rect(0, 0, 100, 100));
        assert_eq!(
            around(rect(20, 5, 60, 99), 10, screen),
            rect(10, 0, 70, 100)
        );
        let beyond = around(rect(-30, 5, 60, 50), 10, screen);
        assert_eq!(beyond, rect(-30, 0, 70, 60), "never less than itself");
    }
}
