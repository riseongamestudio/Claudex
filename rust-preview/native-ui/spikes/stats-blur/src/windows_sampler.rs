//! Private per-control window filtering. Never change the user's capture policy.
//! Windows generates one source image for the monitor's client rect. All
//! sampling and filtering is off the Slint thread, with one latest-frame slot.
use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use windows::{
    core::BOOL,
    Win32::{
        Graphics::Gdi::HRGN,
        UI::{Magnification::*, WindowsAndMessaging::*},
    },
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Request {
    pub rect: RECT,
    pub radius: usize,
    pub dpi: u32,
}
#[derive(Default)]
pub(super) struct Pixels(pub Vec<u8>);
impl Drop for Pixels {
    fn drop(&mut self) {
        self.0.fill(0);
    }
}

#[derive(Default)]
struct Capture {
    armed: bool,
    width: usize,
    height: usize,
    pixels: Pixels,
    received: bool,
}

thread_local! {
    static CAPTURE: RefCell<Capture> = RefCell::new(Capture::default());
}

unsafe extern "system" fn receive(
    _hwnd: HWND,
    data: *mut c_void,
    header: MAGIMAGEHEADER,
    _: *mut c_void,
    _: MAGIMAGEHEADER,
    _: RECT,
    _: RECT,
    _: HRGN,
) -> BOOL {
    // Synchronous, thread-local delivery. Reject stale/partial or unsolicited frames.
    let ok = CAPTURE
        .try_with(|cell| {
            let Ok(mut frame) = cell.try_borrow_mut() else {
                return false;
            };
            if data.is_null()
                || !frame.armed
                || frame.received
                || frame.width == 0
                || frame.height == 0
                || header.width as usize != frame.width
                || header.height as usize != frame.height
            {
                return false;
            }
            let bytes = frame.width * 4;
            let stride = header.stride as usize;
            let offset = header.offset as usize;
            let required = offset + (frame.height - 1) * stride + bytes;
            if stride < bytes || required > header.cbSize {
                return false;
            }
            let source = data.cast::<u8>();
            for (i, line) in frame.pixels.0.chunks_exact_mut(bytes).enumerate() {
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        source.add(offset + i * stride),
                        line.as_mut_ptr(),
                        bytes,
                    );
                }
            }
            frame.received = true;
            true
        })
        .unwrap_or(false);
    BOOL::from(ok)
}

struct Magnifier {
    host: HWND,
    child: HWND,
    size: (i32, i32),
    exclude: [HWND; 3],
    backdrop_visible: bool,
}
impl Drop for Magnifier {
    fn drop(&mut self) {
        unsafe {
            if !self.child.0.is_null() {
                let _ = MagSetImageScalingCallback(self.child, None);
            }
            if !self.host.0.is_null() {
                let _ = DestroyWindow(self.host);
            }
            let _ = MagUninitialize();
        }
    }
}
impl Magnifier {
    fn create(front: HWND, back: HWND) -> Result<Self> {
        unsafe {
            MagInitialize().ok()?;
            let mut ctrl = Self {
                host: HWND::default(),
                child: HWND::default(),
                size: (0, 0),
                exclude: [front, back, HWND::default()],
                backdrop_visible: false,
            };
            ctrl.host = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )?;
            SetLayeredWindowAttributes(ctrl.host, COLORREF(0), 0, LWA_ALPHA)?;
            ctrl.child = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                WC_MAGNIFIER,
                w!(""),
                WS_CHILD | WS_VISIBLE,
                0,
                0,
                1,
                1,
                Some(ctrl.host),
                None,
                None,
                None,
            )?;
            ctrl.exclude[2] = ctrl.host;
            ctrl.refresh_filter()?;
            MagSetImageScalingCallback(ctrl.child, Some(receive)).ok()?;
            Ok(ctrl)
        }
    }
    fn refresh_filter(&mut self) -> Result<()> {
        unsafe {
            MagSetWindowFilterList(
                self.child,
                MW_FILTERMODE_EXCLUDE,
                self.exclude.len() as i32,
                self.exclude.as_mut_ptr(),
            )
            .ok()?;
            self.backdrop_visible = IsWindowVisible(self.exclude[1]).as_bool();
        }
        Ok(())
    }
    fn capture(&mut self, req: Request, image: &mut Pixels) -> Result<bool> {
        let w = req.rect.right - req.rect.left;
        let h = req.rect.bottom - req.rect.top;
        if w <= 0 || h <= 0 || w as usize * h as usize > MAX_PIXELS {
            return Ok(false);
        }
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if self.size != (w, h) {
                // A magnifier wholly outside the virtual screen gets no frames.
                // Its host stays alpha-zero, click-through, and never activates.
                SetWindowPos(
                    self.host,
                    Some(HWND_BOTTOM),
                    0,
                    0,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )?;
                SetWindowPos(self.child, None, 0, 0, w, h, SWP_NOACTIVATE | SWP_NOZORDER)?;
                self.size = (w, h);
            }
        }
        // The compositor ignores hidden HWNDs when the filter is registered.
        // The backdrop is initially hidden until its first complete frame.
        // Rebind on visibility changes, otherwise it feeds its own blur back
        // into the next frame and eventually hides the moving source.
        let visible = unsafe { IsWindowVisible(self.exclude[1]).as_bool() };
        if visible != self.backdrop_visible {
            self.refresh_filter()?;
        }
        CAPTURE.with(|slot| {
            let mut f = slot.borrow_mut();
            f.width = w as usize;
            f.height = h as usize;
            // Windows can supply its internal magnifier child HWND here.
            // This thread owns precisely one control. Accept its callback only
            // during our synchronous request and only for the expected extent.
            f.armed = true;
            f.received = false;
            std::mem::swap(&mut f.pixels, image);
            f.pixels.0.resize(w as usize * h as usize * 4, 0);
        });
        let ok = unsafe { MagSetWindowSource(self.child, req.rect) };
        let received = CAPTURE.with(|slot| {
            let mut f = slot.borrow_mut();
            f.armed = false;
            std::mem::swap(&mut f.pixels, image);
            f.received
        });
        ok.ok()?;
        // A frame can have been acquired concurrently with the first show.
        // Discard that transition and prime the filter before the next frame.
        if unsafe { IsWindowVisible(self.exclude[1]).as_bool() } != visible {
            self.refresh_filter()?;
            return Ok(false);
        }
        Ok(received)
    }
}

/// How many looks without a change it takes to call the background at rest.
const SETTLED: u32 = 30;
const RESTING: Duration = Duration::from_millis(48);
/// The least between two pictures shown, short of a whole one of a 120 Hz
/// screen, and between two that are taken.
const FRAME: Duration = Duration::from_micros(7800);
const TAKEN: Duration = Duration::from_micros(15_600);

/// Windows takes a few dozen pictures a second at best of what is behind. The
/// one shown therefore turns into the next over the time there is until the
/// one after that, in step with the screen.
#[derive(Default)]
struct Fade {
    of: Option<Request>,
    from: Pixels,
    to: Pixels,
    begun: Option<Instant>,
    span: Duration,
    /// How much of `to` was last shown.
    part: u16,
    live: bool,
}
impl Fade {
    /// Takes the next picture, and leaves a buffer to be used again. One of
    /// another place or size stands at once.
    fn next(&mut self, of: Request, picture: &mut Pixels) {
        let now = Instant::now();
        let same = self.of == Some(of) && self.to.0.len() == picture.0.len();
        if same {
            blend(&mut self.from.0, &self.to.0, self.part);
            let since = self.begun.map_or(TAKEN, |begun| now - begun);
            self.span = since.clamp(TAKEN, Duration::from_millis(50));
        } else {
            self.from.0.clone_from(&picture.0);
            self.span = Duration::ZERO;
        }
        std::mem::swap(&mut self.to, picture);
        (self.of, self.begun) = (Some(of), Some(now));
        (self.part, self.live) = (0, true);
    }
    /// What is to be seen now.
    fn show(&mut self, out: &mut Pixels) {
        let gone = self.begun.map_or(self.span, |begun| begun.elapsed());
        self.part = if gone >= self.span {
            256
        } else {
            (gone.as_secs_f32() / self.span.as_secs_f32() * 256.) as u16
        };
        self.live = self.part < 256;
        out.0.clone_from(&self.from.0);
        blend(&mut out.0, &self.to.0, self.part);
    }
    fn wipe(&mut self) {
        self.from.0.fill(0);
        self.to.0.fill(0);
        (self.of, self.live) = (None, false);
    }
}
/// Takes `from` on towards `to`, by `part` of 256.
fn blend(from: &mut [u8], to: &[u8], part: u16) {
    for (a, b) in from.iter_mut().zip(to) {
        *a = ((u16::from(*a) * (256 - part) + u16::from(*b) * part) >> 8) as u8;
    }
}
/// Shows each picture turning into the next.
fn present(state: &Shared, back: HWND) {
    while !state.closed.load(Ordering::Acquire) {
        let start = Instant::now();
        let mut fade = state.fade.lock().unwrap();
        let wanted = *state.request.lock().unwrap();
        let mut live = fade.live && fade.of == wanted;
        if let Some(of) = fade.of.filter(|_| live) {
            let mut out = std::mem::take(&mut *state.recycle.lock().unwrap());
            fade.show(&mut out);
            live = fade.live;
            if let Some((_, unseen)) = state.latest.lock().unwrap().replace((of, out)) {
                *state.recycle.lock().unwrap() = unseen;
            }
            let _ = unsafe { PostMessageW(Some(back), FRAME_READY, WPARAM(0), LPARAM(0)) };
        }
        drop(fade);
        if live {
            keep_step(start, FRAME);
        } else {
            std::thread::park_timeout(Duration::from_millis(500));
        }
    }
}

/// Waits for the first picture of the screen that is `least` after `start`.
fn keep_step(start: Instant, least: Duration) {
    loop {
        let begun = Instant::now();
        let told = unsafe { windows::Win32::Graphics::Dwm::DwmFlush() }.is_ok();
        if !told || begun.elapsed() < Duration::from_micros(100) {
            // Without a screen it returns at once.
            std::thread::sleep(Duration::from_millis(8));
        }
        if start.elapsed() >= least {
            return;
        }
    }
}

#[derive(Default)]
struct Shared {
    closed: AtomicBool,
    request: Mutex<Option<Request>>,
    latest: Mutex<Option<(Request, Pixels)>>,
    recycle: Mutex<Pixels>,
    fade: Mutex<Fade>,
    failed: AtomicBool,
    invalidate: AtomicBool,
}
pub(super) struct Worker {
    shared: Arc<Shared>,
    handle: std::thread::JoinHandle<()>,
}
impl Worker {
    pub fn start(front: HWND, back: HWND) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let state = shared.clone();
        let shown = shared.clone();
        let screen = back.0 as usize;
        let presenter = std::thread::Builder::new()
            .name("claudex-monitor-show".into())
            .spawn(move || present(&shown, HWND(screen as _)))
            .map_err(|_| Error::from(windows::Win32::Foundation::E_FAIL))?;
        let (front, back) = (front.0 as usize, back.0 as usize);
        let handle = std::thread::Builder::new()
            .name("claudex-monitor-blur".into())
            .spawn(move || {
                let front = HWND(front as _);
                let back = HWND(back as _);
                let mut mag = None;
                let mut src = Pixels::default();
                let mut old = Pixels::default();
                let mut scratch = Pixels::default();
                let mut out = Pixels::default();
                let mut previous = None;
                let mut idle = 0u32;
                let mut missing = 0;
                while !state.closed.load(Ordering::Acquire) {
                    let start = Instant::now();
                    let request = *state.request.lock().unwrap();
                    let Some(q) = request else {
                        if mag.take().is_some() {
                            src.0.fill(0);
                            old.0.fill(0);
                            scratch.0.fill(0);
                            out.0.fill(0);
                            state.fade.lock().unwrap().wipe();
                            previous = None;
                        }
                        std::thread::park_timeout(Duration::from_millis(150));
                        continue;
                    };
                    if !on_input_desktop()
                        || !unsafe {
                            IsWindowVisible(front).as_bool() && IsWindow(Some(back)).as_bool()
                        }
                    {
                        previous = None;
                        std::thread::park_timeout(Duration::from_millis(100));
                        continue;
                    }
                    let mut live = RECT::default();
                    let mut origin = POINT::default();
                    if unsafe {
                        GetClientRect(front, &mut live).is_err()
                            || !ClientToScreen(front, &mut origin).as_bool()
                    } || (origin.x, origin.y, live.right, live.bottom)
                        != (
                            q.rect.left,
                            q.rect.top,
                            q.rect.right - q.rect.left,
                            q.rect.bottom - q.rect.top,
                        )
                    {
                        std::thread::park_timeout(Duration::from_millis(8));
                        continue;
                    }
                    if mag.is_none() {
                        mag = Magnifier::create(front, back).ok();
                    }
                    let captured = mag
                        .as_mut()
                        .is_some_and(|ctrl| ctrl.capture(q, &mut src).unwrap_or(false));
                    if !captured {
                        missing += 1;
                        if missing >= 4 {
                            state.failed.store(true, Ordering::Release);
                            mag.take();
                            previous = None;
                        }
                        std::thread::park_timeout(Duration::from_millis(if missing >= 4 {
                            500
                        } else {
                            24
                        }));
                        continue;
                    }
                    missing = 0;
                    let moved = previous != Some(q);
                    if state.invalidate.swap(false, Ordering::AcqRel)
                        || previous != Some(q)
                        || old.0 != src.0
                    {
                        let w = (q.rect.right - q.rect.left) as usize;
                        let h = (q.rect.bottom - q.rect.top) as usize;
                        out.0.clone_from(&src.0);
                        // On some screens, a turned one for instance, Windows
                        // hands over nothing at all. Left clear, that shows
                        // what is behind as it is; blurred, it would be black.
                        if out.0.iter().any(|byte| *byte != 0) {
                            if blur_opaque_bgra(&mut out.0, &mut scratch.0, w, h, q.radius).is_err()
                            {
                                break;
                            }
                            clip_corners(&mut out.0, w, h, CORNER * q.dpi as f32 / 96.);
                        }
                        if state.closed.load(Ordering::Acquire) {
                            break;
                        }
                        if *state.request.lock().unwrap() == Some(q) {
                            state.fade.lock().unwrap().next(q, &mut out);
                            state.failed.store(false, Ordering::Release);
                            presenter.thread().unpark();
                            previous = Some(q);
                            std::mem::swap(&mut src, &mut old);
                        } else {
                            previous = None;
                        }
                        idle = 0;
                    } else {
                        idle += 1;
                    }
                    // What moves behind is followed in step with the screen, or
                    // it is seen to stutter; what rests is only looked at now
                    // and then.
                    let spent = start.elapsed();
                    if moved || idle < SETTLED {
                        // Taking the picture has mostly waited for the screen.
                        if spent < TAKEN {
                            keep_step(start, TAKEN);
                        }
                    } else {
                        std::thread::park_timeout(RESTING.saturating_sub(spent));
                    }
                }
                state.closed.store(true, Ordering::Release);
                presenter.thread().unpark();
            })
            .map_err(|_| Error::from(windows::Win32::Foundation::E_FAIL))?;
        Ok(Self { shared, handle })
    }
    pub fn request(&self, request: Option<Request>) {
        let mut current = self.shared.request.lock().unwrap();
        if *current != request {
            self.shared.invalidate.store(true, Ordering::Release);
            self.shared.latest.lock().unwrap().take();
            *current = request;
            self.handle.thread().unpark();
        }
    }
    pub fn take(&self) -> Option<(Request, Pixels)> {
        self.shared.latest.lock().unwrap().take()
    }
    pub fn recycle(&self, buf: Pixels) {
        *self.shared.recycle.lock().unwrap() = buf;
    }
    pub fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Acquire) || self.handle.is_finished()
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        self.handle.thread().unpark();
        // No join on the UI thread: a driver can be waiting for the compositor.
    }
}

pub(super) fn clip_corners(px: &mut [u8], w: usize, h: usize, r: f32) {
    let r = r.min(w as f32 / 2.).min(h as f32 / 2.);
    for y in 0..(r.ceil() as usize).min(h / 2) {
        for x in 0..(r.ceil() as usize).min(w / 2) {
            let alpha = (r + 0.5 - (r - x as f32 - 0.5).hypot(r - y as f32 - 0.5)).clamp(0., 1.);
            for at in [
                y * w + x,
                y * w + w - 1 - x,
                (h - 1 - y) * w + x,
                (h - y) * w - 1 - x,
            ] {
                for channel in &mut px[at * 4..at * 4 + 4] {
                    *channel = (*channel as f32 * alpha).round() as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_picture_turns_into_the_next_without_a_jump() {
        let of = |left| Request {
            rect: RECT {
                left,
                top: 0,
                right: left + 1,
                bottom: 1,
            },
            radius: 9,
            dpi: 96,
        };
        let (mut fade, mut out) = (Fade::default(), Pixels::default());
        fade.next(of(0), &mut Pixels(vec![200; 4]));
        fade.show(&mut out);
        assert!(out.0 == [200; 4] && !fade.live, "the first stands at once");
        fade.next(of(0), &mut Pixels(vec![100; 4]));
        fade.show(&mut out);
        assert!(out.0[0] > 150 && fade.live, "{:?}", out.0);
        std::thread::sleep(Duration::from_millis(60));
        fade.show(&mut out);
        assert!(out.0 == [100; 4] && !fade.live);
        fade.next(of(7), &mut Pixels(vec![0; 4]));
        fade.show(&mut out);
        assert!(
            out.0 == [0; 4] && !fade.live,
            "elsewhere there is no turning"
        );
    }
}
