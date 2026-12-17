#[cfg(windows)]
mod native {
    use windows::{core::Interface, System::{DispatcherQueue,DispatcherQueueController},UI::Composition::{Compositor,SpriteVisual,Desktop::DesktopWindowTarget}, Win32::{Foundation::HWND,Graphics::Dwm::*,System::WinRT::{*,Composition::ICompositorDesktopInterop}}};
    use dioxus::desktop::{self,tao::platform::windows::WindowExtWindows};
    thread_local!{static QUEUE:Option<DispatcherQueueController>=if DispatcherQueue::GetForCurrentThread().is_ok(){None}else{
        unsafe{CreateDispatcherQueueController(DispatcherQueueOptions{dwSize:std::mem::size_of::<DispatcherQueueOptions>() as u32,threadType:DQTYPE_THREAD_CURRENT,apartmentType:DQTAT_COM_STA}).ok()}
    };}
    pub struct Backdrop { visual:SpriteVisual,_target:DesktopWindowTarget,_compositor:Compositor }
    impl Backdrop {
        pub fn new()->Option<Self>{
            QUEUE.with(|_|());
            let hwnd=HWND(desktop::window().window.hwnd() as _);
            let flag=1i32;
            unsafe{DwmSetWindowAttribute(hwnd,DWMWA_USE_HOSTBACKDROPBRUSH,&flag as *const _ as _,4).ok()?;}
            let compositor=Compositor::new().ok()?;
            let interop:ICompositorDesktopInterop=compositor.cast().ok()?;
            let target=unsafe{interop.CreateDesktopWindowTarget(hwnd,false).ok()?};
            let visual=compositor.CreateSpriteVisual().ok()?;
            visual.SetRelativeSizeAdjustment(windows_numerics::Vector2{X:1.,Y:1.}).ok()?;
            visual.SetBrush(&compositor.CreateHostBackdropBrush().ok()?).ok()?;
            target.SetRoot(&visual).ok()?;
            Some(Self{visual,_target:target,_compositor:compositor})
        }
        pub fn apply(&self,n:usize)->bool{self.visual.SetOpacity(n as f32/100.).is_ok()}
    }
}
#[cfg(windows)]pub use native::Backdrop;
#[cfg(not(any(windows,target_os="macos")))]pub struct Backdrop;
#[cfg(not(any(windows,target_os="macos")))]impl Backdrop{
    pub fn new()->Option<Self>{None}
    pub fn apply(&self,_:usize)->bool{false}
}

#[cfg(target_os="macos")]
pub struct Backdrop(objc2::rc::Retained<objc2_app_kit::NSVisualEffectView>);
#[cfg(target_os="macos")]
impl Backdrop {
    pub fn new()->Option<Self>{
        use dioxus::desktop::{self,tao::platform::macos::WindowExtMacOS};
        use objc2::{MainThreadMarker,MainThreadOnly};
        use objc2_app_kit::*;
        let mtm=MainThreadMarker::new()?;
        let ctx=desktop::window();
        // The desktop context owns this NSWindow throughout the main-thread call.
        let window=unsafe{(ctx.window.ns_window() as *const NSWindow).as_ref()?};
        let parent=window.contentView()?;
        let effect=NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm),parent.bounds());
        effect.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
        effect.setState(NSVisualEffectState::Active);
        effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        effect.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable|NSAutoresizingMaskOptions::ViewHeightSizable);
        effect.setAlphaValue(0.);
        parent.addSubview_positioned_relativeTo(&effect,NSWindowOrderingMode::Below,None);
        Some(Self(effect))
    }
    pub fn apply(&self,n:usize)->bool{self.0.setAlphaValue(n as f64/100.);true}
}
