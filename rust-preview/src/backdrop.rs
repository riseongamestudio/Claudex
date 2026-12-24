#[cfg(windows)]
mod native {
    use dioxus::desktop::{self, tao::platform::windows::WindowExtWindows};
    use windows::{
        System::{DispatcherQueue, DispatcherQueueController},
        UI::Composition::{Compositor, Desktop::DesktopWindowTarget, SpriteVisual},
        Win32::{
            Foundation::HWND,
            Graphics::Dwm::*,
            System::WinRT::{Composition::ICompositorDesktopInterop, *},
        },
        core::Interface,
    };
    thread_local! {static QUEUE:Option<DispatcherQueueController>=if DispatcherQueue::GetForCurrentThread().is_ok(){None}else{
        unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:std::mem::size_of::<DispatcherQueueOptions>() as u32,threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA}).ok()}
    };}
    pub struct Backdrop {
        visual: SpriteVisual,
        _target: DesktopWindowTarget,
        _compositor: Compositor,
    }
    impl Backdrop {
        pub fn new() -> Option<Self> {
            QUEUE.with(|_| ());
            let hwnd = HWND(desktop::window().window.hwnd() as _);
            let flag = 1i32;
            let system_backdrop = DWMSBT_TRANSIENTWINDOW;
            unsafe {
                DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &flag as *const _ as _, 4)
                    .ok()?;
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    &system_backdrop as *const _ as _,
                    std::mem::size_of_val(&system_backdrop) as u32,
                )
                .ok()?;
            }
            let compositor = Compositor::new().ok()?;
            let interop: ICompositorDesktopInterop = compositor.cast().ok()?;
            let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false).ok()? };
            let visual = compositor.CreateSpriteVisual().ok()?;
            visual
                .SetRelativeSizeAdjustment(windows_numerics::Vector2 { X: 1., Y: 1. })
                .ok()?;
            visual
                .SetBrush(&compositor.CreateHostBackdropBrush().ok()?)
                .ok()?;
            target.SetRoot(&visual).ok()?;
            Some(Self {
                visual,
                _target: target,
                _compositor: compositor,
            })
        }
        pub fn apply(&self, enabled: bool) -> bool {
            let opacity_ok = self
                .visual
                .SetOpacity(if enabled { 1. } else { 0. })
                .is_ok();
            // The host backdrop is a fixed system blur.  The requested CSS
            // radius remains the source of truth for the slider; this native
            // path intentionally reports variable-radius support as absent
            // until a real Composition Gaussian effect is wired in.
            opacity_ok && !enabled
        }
    }
}
#[cfg(windows)]
pub use native::Backdrop;
#[cfg(not(any(windows, target_os = "macos")))]
pub struct Backdrop;
#[cfg(not(any(windows, target_os = "macos")))]
impl Backdrop {
    pub fn new() -> Option<Self> {
        None
    }
    pub fn apply(&self, _: bool) -> bool {
        false
    }
}

#[cfg(target_os = "macos")]
pub struct Backdrop(objc2::rc::Retained<objc2_app_kit::NSVisualEffectView>);
#[cfg(target_os = "macos")]
impl Backdrop {
    pub fn new() -> Option<Self> {
        use dioxus::desktop::{self, tao::platform::macos::WindowExtMacOS};
        use objc2::{MainThreadMarker, MainThreadOnly};
        use objc2_app_kit::*;
        let mtm = MainThreadMarker::new()?;
        let ctx = desktop::window();
        // The desktop context owns this NSWindow throughout the main-thread call.
        let window = unsafe { (ctx.window.ns_window() as *const NSWindow).as_ref()? };
        let parent = window.contentView()?;
        let effect =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), parent.bounds());
        effect.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
        effect.setState(NSVisualEffectState::Active);
        effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        effect.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        effect.setAlphaValue(0.);
        parent.addSubview_positioned_relativeTo(&effect, NSWindowOrderingMode::Below, None);
        Some(Self(effect))
    }
    pub fn apply(&self, enabled: bool) -> bool {
        self.0.setAlphaValue(if enabled { 1. } else { 0. });
        true
    }
}
