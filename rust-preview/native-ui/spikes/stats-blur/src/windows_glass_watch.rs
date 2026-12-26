//! Keeps the live picture true to where windows are. What a window shows is
//! live by itself, but the picture holds the windows there were, in the places
//! they had, when it was last asked for. A thread that sleeps until Windows
//! tells of one that came, went or moved in front of the picture asks again.
//!
//! To ask takes the compositor several milliseconds, more on a busy computer,
//! and a window that is dragged has gone on by then: it would tremble in the
//! picture. So a window is taken out of the picture as it is taken hold of, and
//! laid on it by itself: then only its place changes until it is let go.
//!
//! Windows over the monitor are not behind it, and are left out altogether.
use super::*;
use std::{
    collections::HashSet,
    sync::{mpsc, Arc, Mutex},
};
use windows::Win32::{
    Foundation::WAIT_TIMEOUT,
    Graphics::{Dwm::*, Gdi::IntersectRect},
    System::Threading::{
        GetCurrentThread, SetThreadPriority, INFINITE, THREAD_PRIORITY_TIME_CRITICAL,
    },
    UI::{Accessibility::*, WindowsAndMessaging::*},
};

/// A window dragged and no longer told of has stood still for some frames.
const STILL: Duration = Duration::from_millis(24);
/// Windows says nothing of when what was laid on the picture is first seen. On
/// a busy computer it took a tenth of a second.
const SEEN_BY: Duration = Duration::from_millis(200);

/// What the window on the move is laid on.
pub(super) struct Layers {
    pub device: IDCompositionDesktopDevice,
    pub all: IDCompositionVisual2,
    pub picture: IDCompositionVisual2,
    pub create: Create,
}

/// The window on the move.
pub(super) struct Held {
    hwnd: HWND,
    visual: IDCompositionVisual2,
    thumbnail: isize,
    size: (i32, i32),
    /// Its shadow lies around it, by no more than this.
    margin: i32,
    all: IDCompositionVisual2,
    /// Until then it may not show yet, and stays in the picture below as well.
    until: Option<Instant>,
}
impl Drop for Held {
    fn drop(&mut self) {
        unsafe {
            let _ = self.all.RemoveVisual(&self.visual);
            let _ = DwmUnregisterThumbnail(self.thumbnail);
        }
    }
}

/// What the picture is asked for with.
pub(super) struct Picture {
    pub id: isize,
    pub update: Update,
    pub hidden: [HWND; 2],
    /// The part that is shown.
    pub from: RECT,
    /// All that the picture was made of.
    pub desk: RECT,
    pub layers: Layers,
    pub held: Option<Held>,
}
// The calls are made under one lock, and these objects belong to no thread.
unsafe impl Send for Picture {}
impl Picture {
    /// Shows another part. Windows goes on showing the one it was asked for
    /// first, whatever it is asked for later: another part takes a new picture.
    /// On the way there it is one of everything, of which only our side moves.
    /// That one is drawn anew for whatever changes anywhere, so it is not for
    /// long. The caller asks, places and commits.
    pub fn look(&mut self, from: RECT, on_the_way: bool) -> Result<()> {
        let desk = if on_the_way { desk() } else { from };
        if self.desk != desk {
            if self.desk != RECT::default() {
                self.anew()?;
            }
            self.desk = desk;
        }
        self.from = from;
        unsafe {
            let picture = &self.layers.picture;
            picture.SetOffsetX2((desk.left - from.left) as f32)?;
            picture.SetOffsetY2((desk.top - from.top) as f32)
        }
    }

    fn anew(&mut self) -> Result<()> {
        let (mut visual, mut id) = (std::ptr::null_mut(), 0);
        unsafe {
            let device = self.layers.device.as_raw();
            (self.layers.create)(self.hidden[1], device, &mut visual, &mut id).ok()?;
            if visual.is_null() {
                return Err(Error::from(E_NOTIMPL));
            }
            let visual = IDCompositionVisual2::from_raw(visual);
            self.held = None;
            self.layers.all.RemoveVisual(&self.layers.picture)?;
            self.layers.all.AddVisual(&visual, true, None)?;
            self.layers.picture = visual;
            let _ = DwmUnregisterThumbnail(std::mem::replace(&mut self.id, id));
        }
        Ok(())
    }

    pub fn ask(&self) -> Result<()> {
        if self.id == 0 {
            return Ok(());
        }
        let size = SIZE {
            cx: self.desk.right - self.desk.left,
            cy: self.desk.bottom - self.desk.top,
        };
        let apart = self.held.as_ref().filter(|held| held.until.is_none());
        let held = apart.map(|held| held.hwnd);
        let mut hidden: Vec<_> = self.hidden.into_iter().chain(held).collect();
        hidden.extend(over_all(self.hidden[0]).filter(|hwnd| is_visible(*hwnd)));
        unsafe {
            (self.update)(
                self.id,
                std::ptr::null(),
                0,
                hidden.as_ptr(),
                hidden.len() as u32,
                &self.desk,
                &size,
                1,
            )
        }
        .ok()
    }

    /// Where the window on the move is now. The caller commits.
    pub fn place(&self) -> Result<()> {
        let Some(held) = &self.held else {
            return Ok(());
        };
        let mut at = RECT::default();
        unsafe {
            GetWindowRect(held.hwnd, &mut at)?;
            held.visual
                .SetOffsetX2((at.left - held.margin - self.from.left) as f32)?;
            held.visual
                .SetOffsetY2((at.top - held.margin - self.from.top) as f32)
        }
    }

    /// Lays the window on the picture, if nothing is over it there.
    fn hold(&mut self, hwnd: HWND) -> Result<()> {
        let nothing = || Error::from(E_NOTIMPL);
        if self.id == 0 || !self.on_top(hwnd) {
            return Err(nothing());
        }
        // A picture of its own, which stays as it is wherever the window goes.
        let size = size(hwnd)?;
        let mut at = RECT::default();
        let (mut visual, mut thumbnail) = (std::ptr::null_mut(), 0);
        unsafe {
            GetWindowRect(hwnd, &mut at)?;
            let margin = 64 * GetDpiForWindow(hwnd).max(96) as i32 / 96;
            let whole = SIZE {
                cx: size.0 + 2 * margin,
                cy: size.1 + 2 * margin,
            };
            let device = self.layers.device.as_raw();
            (self.layers.create)(self.hidden[1], device, &mut visual, &mut thumbnail).ok()?;
            if visual.is_null() {
                return Err(nothing());
            }
            let held = Held {
                hwnd,
                visual: IDCompositionVisual2::from_raw(visual),
                thumbnail,
                size,
                margin,
                all: self.layers.all.clone(),
                until: Some(Instant::now() + SEEN_BY),
            };
            let from = RECT {
                left: at.left - margin,
                top: at.top - margin,
                right: at.left + size.0 + margin,
                bottom: at.top + size.1 + margin,
            };
            // There is no asking for one alone, only for all but some.
            let others = others(hwnd);
            // The compositor is a frame behind what a window says of its place.
            // Where it is in the picture is known only if it stood still.
            DwmFlush()?;
            (self.update)(
                thumbnail,
                std::ptr::null(),
                0,
                others.as_ptr(),
                others.len() as u32,
                &from,
                &whole,
                1,
            )
            .ok()?;
            let was = at;
            GetWindowRect(hwnd, &mut at)?;
            if at != was {
                return Err(nothing());
            }
            self.layers
                .all
                .AddVisual(&held.visual, true, &self.layers.picture)?;
            self.held = Some(held);
            // It is taken out of the picture only later: it is never missing.
            self.place()?;
            self.layers.device.Commit()
        }
    }

    /// Whether what is laid on the picture is in it as well.
    fn twice(&self) -> bool {
        self.held.as_ref().is_some_and(|held| held.until.is_some())
    }
    fn settle(&mut self) {
        let due = |at: &mut Instant| *at <= Instant::now();
        if let Some(held) = &mut self.held {
            if held.until.take_if(due).is_some() {
                let _ = self.ask();
            }
        }
    }

    /// Makes it part of the picture again, before it is taken off.
    fn release(&mut self) {
        if let Some(held) = self.held.take() {
            let _ = self.ask();
            drop(held);
            let _ = unsafe { self.layers.device.Commit() };
        }
    }

    fn on_top(&self, hwnd: HWND) -> bool {
        for above in over_all(hwnd) {
            if above == self.hidden[0] {
                return true;
            }
            if !self.hidden.contains(&above) && shows(above) && over(above, &self.from) {
                return false;
            }
        }
        // It is over the monitor itself.
        false
    }

    /// Something changed: the window on the move may stay on the picture, if it
    /// is as it was but for its place.
    fn renew(&mut self) {
        let fits = |held: &Held| size(held.hwnd).ok() == Some(held.size);
        let held = self.held.as_ref().filter(|held| fits(held));
        if held.is_some_and(|held| shows(held.hwnd) && self.on_top(held.hwnd)) {
            let _ = self.ask();
        } else if self.held.is_some() {
            self.release();
        } else {
            let _ = self.ask();
        }
    }

    /// What is laid on the picture would be shown a frame before the window
    /// itself when both are moved late in a frame, so its place is the one the
    /// window has as a frame begins.
    fn in_step(&self) -> bool {
        unsafe { DwmFlush() }.is_ok() && self.place().is_ok()
    }

    /// True when it was enough to move the window that lies on the picture.
    fn moved(&self, hwnd: HWND) -> bool {
        self.held
            .as_ref()
            .is_some_and(|held| held.hwnd == hwnd && size(hwnd).ok() == Some(held.size))
            && self.in_step()
            && unsafe { self.layers.device.Commit() }.is_ok()
            && (!self.twice() || self.ask().is_ok())
    }
}

/// The windows over this one, from the nearest up.
fn over_all(hwnd: HWND) -> impl Iterator<Item = HWND> {
    let next = |hwnd: &HWND| {
        let next = unsafe { GetWindow(*hwnd, GW_HWNDPREV) };
        next.ok().filter(|next| !next.0.is_null())
    };
    // No more than there can be, should they change places meanwhile.
    std::iter::successors(next(&hwnd), next).take(2_000)
}
fn is_visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd) }.as_bool()
}

/// All screens together.
fn desk() -> RECT {
    let of = |index| unsafe { GetSystemMetrics(index) };
    let (left, top) = (of(SM_XVIRTUALSCREEN), of(SM_YVIRTUALSCREEN));
    RECT {
        left,
        top,
        right: left + of(SM_CXVIRTUALSCREEN),
        bottom: top + of(SM_CYVIRTUALSCREEN),
    }
}
/// Every window there is but this.
fn others(than: HWND) -> Vec<HWND> {
    unsafe extern "system" fn each(hwnd: HWND, to: LPARAM) -> windows::core::BOOL {
        (*(to.0 as *mut Vec<HWND>)).push(hwnd);
        true.into()
    }
    let mut all: Vec<HWND> = Vec::with_capacity(512);
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
    all.retain(|hwnd| *hwnd != than && unsafe { IsWindowVisible(*hwnd) }.as_bool());
    all
}
fn size(hwnd: HWND) -> Result<(i32, i32)> {
    let mut at = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut at)? };
    Ok((at.right - at.left, at.bottom - at.top))
}
fn shows(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        IsWindowVisible(hwnd).as_bool()
            && (DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4).is_err()
                || cloaked == 0)
    }
}
fn over(hwnd: HWND, from: &RECT) -> bool {
    let mut at = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut at).is_ok()
            && IntersectRect(&mut RECT::default(), &at, from).as_bool()
    }
}

struct Seen {
    picture: Arc<Mutex<Picture>>,
    /// Those that were over the picture when they last moved.
    near: HashSet<isize>,
    changed: bool,
    /// The one that did no more than move.
    moved: Option<HWND>,
    /// The one somebody has hold of.
    dragged: Option<HWND>,
    let_go: bool,
}
impl Seen {
    fn wake(&self) {
        // The wait for a message goes on after these calls by itself.
        let _ = unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_NULL, WPARAM(0), LPARAM(0)) };
    }
}
thread_local! { static SEEN: RefCell<Option<Seen>> = const { RefCell::new(None) }; }

unsafe extern "system" fn told(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    // The pointer and the caret tell of themselves in the same way.
    if object != OBJID_WINDOW.0 || child != 0 || hwnd.0.is_null() {
        return;
    }
    SEEN.with(|seen| {
        let Ok(mut seen) = seen.try_borrow_mut() else {
            return;
        };
        let Some(seen) = seen.as_mut() else {
            return;
        };
        if event == EVENT_SYSTEM_MOVESIZESTART {
            seen.dragged = Some(hwnd);
            return seen.wake();
        }
        if event == EVENT_SYSTEM_MOVESIZEEND {
            seen.let_go = true;
            return seen.wake();
        }
        let (hidden, from) = {
            let picture = seen.picture.lock().unwrap();
            (picture.hidden, picture.from)
        };
        if hidden.contains(&hwnd) {
            return;
        }
        let gone = matches!(event, EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE);
        if gone {
            if seen.near.remove(&(hwnd.0 as isize)) {
                seen.changed = true;
                seen.wake();
            }
            return;
        }
        let mut at = RECT::default();
        unsafe {
            // Of windows only, not of what is in them.
            if GetAncestor(hwnd, GA_ROOT) != hwnd
                || !IsWindowVisible(hwnd).as_bool()
                || GetWindowRect(hwnd, &mut at).is_err()
            {
                return;
            }
        }
        let over = unsafe { IntersectRect(&mut RECT::default(), &at, &from) }.as_bool()
            && !over_all(hidden[0]).any(|above| above == hwnd);
        let was = if over {
            !seen.near.insert(hwnd.0 as isize)
        } else {
            seen.near.remove(&(hwnd.0 as isize))
        };
        if !over && !was {
            return;
        }
        // A second one, or anything else about it, needs a new picture.
        let one = seen.moved.is_none_or(|before| before == hwnd);
        if event == EVENT_OBJECT_LOCATIONCHANGE && one {
            seen.moved = Some(hwnd);
        } else {
            seen.changed = true;
        }
        seen.wake();
    });
}

pub(super) struct Watch(u32);
impl Watch {
    pub fn start(picture: Arc<Mutex<Picture>>) -> Result<Self> {
        let failed = || Error::from(windows::Win32::Foundation::E_FAIL);
        let (send, ready) = mpsc::channel();
        std::thread::Builder::new()
            .name("claudex-monitor-watch".into())
            .spawn(move || run(picture, send))
            .map_err(|_| failed())?;
        ready.recv().map(Self).map_err(|_| failed())
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}
fn run(picture: Arc<Mutex<Picture>>, ready: mpsc::Sender<u32>) {
    let mut message = MSG::default();
    SEEN.set(Some(Seen {
        picture: picture.clone(),
        near: HashSet::new(),
        changed: false,
        moved: None,
        dragged: None,
        let_go: false,
    }));
    let hooks = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
        (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
        (EVENT_OBJECT_DESTROY, EVENT_OBJECT_REORDER),
        (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
        (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
    ]
    .map(|(first, last)| unsafe {
        SetWinEventHook(first, last, None, Some(told), 0, 0, WINEVENT_OUTOFCONTEXT)
    });
    unsafe {
        // Makes the queue that the end is posted to.
        let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
        let _ = ready.send(GetCurrentThreadId());
        // It sleeps all but always, and what it does is due in this very frame.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let mut dragged = None;
        // The compositor may have been a frame behind when it was asked last.
        let mut again = false;
        'life: loop {
            // One that could not be taken out at once, as it moved already, is
            // when it next stands still.
            let (apart, twice) = {
                let picture = picture.lock().unwrap();
                (picture.held.is_some(), picture.twice())
            };
            let wait = if again || twice || (dragged.is_some() && !apart) {
                STILL.as_millis() as u32
            } else {
                INFINITE
            };
            let idle = MsgWaitForMultipleObjects(None, false, wait, QS_ALLINPUT) == WAIT_TIMEOUT;
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                if message.message == WM_QUIT {
                    break 'life;
                }
                DispatchMessageW(&message);
            }
            let (changed, moved, taken, let_go) = SEEN.with_borrow_mut(|seen| {
                let seen = seen.as_mut().unwrap();
                (
                    std::mem::take(&mut seen.changed),
                    seen.moved.take(),
                    seen.dragged.take(),
                    std::mem::take(&mut seen.let_go),
                )
            });
            let mut picture = picture.lock().unwrap();
            if let Some(hwnd) = taken.filter(|hwnd| !picture.hidden.contains(hwnd)) {
                picture.release();
                let _ = picture.hold(hwnd);
                dragged = Some(hwnd);
            } else if let Some(hwnd) = dragged.filter(|_| idle && !apart) {
                // Standing still for good, it needs nothing until it moves.
                if picture.hold(hwnd).is_err() {
                    dragged = None;
                }
            }
            if changed || moved.is_some_and(|hwnd| !picture.moved(hwnd)) {
                picture.renew();
                again = true;
            } else if idle && std::mem::take(&mut again) {
                let _ = picture.ask();
            }
            picture.settle();
            if let_go {
                dragged = None;
                let _ = DwmFlush();
                picture.release();
                again = true;
            }
        }
        for hook in hooks {
            let _ = UnhookWinEvent(hook);
        }
    }
    SEEN.set(None);
}
