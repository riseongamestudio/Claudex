#![allow(dead_code)]
#[cfg(windows)]
slint::include_modules!();
#[cfg(windows)]
#[path = "../src/blur.rs"]
mod blur;
#[cfg(windows)]
#[path = "../src/windows_monitor.rs"]
mod windows_monitor;
#[cfg(windows)]
use slint::{ComponentHandle, Timer, TimerMode};
#[cfg(windows)]
use std::{ffi::c_void, time::Duration};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::*,
};
#[cfg(windows)]
fn main() {
    slint::BackendSelector::new()
        .with_winit_window_attributes_hook(|a| a.with_active(false))
        .select()
        .unwrap();
    let monitor = StatsMonitor::new().unwrap();
    monitor.set_surface_color(slint::Color::from_argb_u8(51, 31, 26, 22));
    monitor.global::<Pools>().set_rows(slint::ModelRc::from([
        pool("Codex", false, "1050%", "2100%", "30%", "0"),
        pool("Claude", true, "160%", "120%", "12%", "—"),
    ]));
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmFlush() -> i32;
    }
    let fg = unsafe { GetForegroundWindow() };
    let bg = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!("Claudex test edge"),
            WS_POPUP | WS_VISIBLE,
            6,
            6,
            530,
            510,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    assert!(!bg.is_null());
    monitor
        .window()
        .set_position(slint::PhysicalPosition::new(16, 16));
    monitor
        .window()
        .set_size(slint::PhysicalSize::new(480, 430));
    monitor.show().unwrap();
    let m = monitor.as_weak();
    let mut step = 0;
    let mut anim = 0;
    let mut measured = 0;
    let mut attached_at = std::time::Instant::now();
    let mut last = None;
    let mut started = std::time::Instant::now();
    let mut next = started + Duration::from_millis(400);

    let timer = Timer::default();
    timer.start(TimerMode::Repeated,Duration::from_millis(16),move||{
 if std::time::Instant::now()<next{return;}
 if step<5 { next=std::time::Instant::now()+Duration::from_millis(400); }
 let m=m.upgrade().unwrap();
 use raw_window_handle::{HasWindowHandle,RawWindowHandle};
 let RawWindowHandle::Win32(raw)=m.window().window_handle().window_handle().unwrap().as_raw() else{panic!()};
 let hwnd=raw.hwnd.get() as HWND;
 let mut r=RECT::default();
 unsafe {GetWindowRect(hwnd,&mut r);}
 let width=r.right-r.left;let height=r.bottom-r.top;
 if step==5 {
   // Measure changes to *composed* pixels, rather than calls to the timer.
   // The backdrop is opaque at the sample point, so the source cannot bleed through.
   if anim==0 { started=std::time::Instant::now(); }
   unsafe {
     let dc=GetDC(bg);
     let brush=CreateSolidBrush((30+(anim*19)%200)*0x010101);
     FillRect(dc,&RECT{left:0,top:height-120,right:width+10,bottom:height+10},brush);
     DeleteObject(brush as *mut c_void);ReleaseDC(bg,dc);
     let screen=GetDC(std::ptr::null_mut());
     let sample=GetPixel(screen,r.left+width/2,r.top+height-60)&255;
     ReleaseDC(std::ptr::null_mut(),screen);
     if let Some(old)=last {if old!=sample {measured+=1;}}
     last=Some(sample);
   }
   anim+=1;
   if started.elapsed() >= Duration::from_secs(2) {
     let elapsed=started.elapsed().as_secs_f64();
     let hz=measured as f64/elapsed;
     println!("animated_samples={anim} changed_pixels={measured} elapsed={elapsed:.3} visible_hz={hz:.2}");
     blur::clear();m.hide().unwrap();unsafe{DestroyWindow(bg);}slint::quit_event_loop().unwrap();
     assert!(hz>12.);
   }
   return
 }
 if step==0{
   windows_monitor::configure(m.window()).unwrap();
   blur::configure_diagnostic(m.window(),true).unwrap();
   windows_monitor::configure(m.window()).unwrap();
   unsafe{
   SetWindowPos(bg,hwnd,r.left-5,r.top-5,width+10,height+10,SWP_NOACTIVATE|SWP_SHOWWINDOW);
   let dc=GetDC(bg);
   for (x,w,c) in [(0,width/2+5,0x181818),(width/2+5,width+10,0xeeeeee)]{
      let brush=CreateSolidBrush(c);FillRect(dc,&RECT{left:x,top:0,right:w,bottom:height+10},brush);DeleteObject(brush as *mut c_void);
   }ReleaseDC(bg,dc);}
   m.window().request_redraw();
 }else{
   let preserved=unsafe{GetForegroundWindow()==fg};
   let values:Vec<i32>=unsafe{
     assert!(IsWindowVisible(hwnd)!=0 && IsWindowVisible(bg)!=0);
     // Only the synthetic fixture and its own blur layer. The capture must include
     // both layers without touching either HWND’s capture settings.
     let _host=if step>1 {
       let mut h=GetWindow(hwnd,GW_HWNDNEXT);
       // The IME can interpose invisible helper windows. Check the very next
       // visible surface to avoid mistaking a hidden owner for our backdrop.
       while !h.is_null() && IsWindowVisible(h)==0 { h=GetWindow(h,GW_HWNDNEXT); }
       if h==bg && step==2 && attached_at.elapsed()<Duration::from_secs(3) {
           next=std::time::Instant::now()+Duration::from_millis(20);return
       }
       if step==2 {println!("first_frame_confirmed_ms={}",attached_at.elapsed().as_millis());}
       assert!(!h.is_null());
       let mut pid=0;
       GetWindowThreadProcessId(h,&mut pid);
       assert_eq!(pid,std::process::id());
       let mut class=[0u16;96];
       let n=GetClassNameW(h,class.as_mut_ptr(),96);
       assert_eq!(String::from_utf16_lossy(&class[..n as usize]),"ClaudexPhysicalPixelBackdrop");
       let mut bounds=RECT::default();
       assert_ne!(GetWindowRect(h,&mut bounds),0);
       assert_eq!((bounds.left,bounds.top,bounds.right,bounds.bottom),(r.left,r.top,r.right,r.bottom));
       assert_ne!(IsWindowVisible(h),0);

       for item in [hwnd,h] {
          let mut policy=0;
          assert_ne!(GetWindowDisplayAffinity(item,&mut policy),0);
          assert_eq!(policy,WDA_NONE);
       }
       DwmFlush(); Some(h)
     } else {None};
     let dc=GetDC(std::ptr::null_mut());
     let mem=CreateCompatibleDC(dc);
     let bmp=CreateCompatibleBitmap(dc,width,height);
     let old=SelectObject(mem,bmp);
     BitBlt(mem,0,0,width,height,dc,r.left,r.top,SRCCOPY|CAPTUREBLT);
     let v=(-75..=75).step_by(1).map(|dx|(GetPixel(mem,width/2+dx,height-60)&255) as i32).collect();
     println!("controls={} background={} top={} visible={} w={} h={}", GetPixel(mem,width-34,34)&255,GetPixel(mem,width-50,100)&255,GetPixel(mem,width/2+110,50)&255,IsWindowVisible(hwnd),width,height);
     SelectObject(mem,old); DeleteObject(bmp);DeleteDC(mem);ReleaseDC(std::ptr::null_mut(),dc);
     v
   };
   let lo=values[0];let hi=values[150];let band=values.iter().filter(|v| **v>lo+(hi-lo)/10 && **v<hi-(hi-lo)/10).count();
   println!("step={step} fg_unchanged={preserved} edge_width={band} left={lo} right={hi} samples={:?}",values.iter().collect::<Vec<_>>());
   assert!(preserved && hi-lo > 100);
   let spread=values.iter().filter(|x| **x>lo && **x<hi).count();
   match step {
       1 => assert_eq!(spread,0),
       2 => assert_eq!(spread,2),
       3 => assert!((6..=12).contains(&spread)),
       4 => assert!((36..=80).contains(&spread)),
       _ => unreachable!(),
   }
   if step==4 {
       println!("ordinary_screenshot_includes_monitor=true foreground_unchanged=true");
       step=5;return
   } else {
       attached_at=std::time::Instant::now();
       println!("backend={:?}",blur::apply_diagnostic(m.window(),[0.,2.5,15.,100.][step]));
   }
 }
 step+=1;
 });
    slint::run_event_loop().unwrap();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The physical pixel monitor probe requires Windows.");
}

#[cfg(windows)]
fn pool(name: &str, claude: bool, short: &str, week: &str, rate: &str, auth: &str) -> Pool {
    Pool {
        name: name.into(),
        claude,
        short: short.into(),
        week: week.into(),
        rate: rate.into(),
        auth: auth.into(),
        lasts: "".into(),
    }
}
