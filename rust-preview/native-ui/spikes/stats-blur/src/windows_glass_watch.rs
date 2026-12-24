//! Keeps the live picture true to where windows are. What a window shows is
//! live by itself, but the picture holds the windows there were, in the places
//! they had, when it was last asked for. A thread that sleeps until Windows
//! tells of one that came, went or moved in front of the picture asks again.
use super::*;
use std::{
    collections::HashSet,
    sync::{mpsc, Arc, Mutex},
};
use windows::Win32::{
    Graphics::{Dwm::DwmFlush, Gdi::IntersectRect},
    UI::{Accessibility::*, WindowsAndMessaging::*},
};

/// What the picture is asked for with.
pub(super) struct Picture {
    pub id: isize,
    pub update: Update,
    pub hidden: [HWND; 2],
    pub from: RECT,
}
// Only the numbers go across; the calls are made under one lock.
unsafe impl Send for Picture {}
impl Picture {
    pub fn ask(&self) -> Result<()> {
        if self.id == 0 {
            return Ok(());
        }
        let size = SIZE {
            cx: self.from.right - self.from.left,
            cy: self.from.bottom - self.from.top,
        };
        unsafe {
            (self.update)(
                self.id,
                std::ptr::null(),
                0,
                self.hidden.as_ptr(),
                self.hidden.len() as u32,
                &self.from,
                &size,
                1,
            )
        }
        .ok()
    }
}

struct Seen {
    picture: Arc<Mutex<Picture>>,
    /// Those that were over the picture when they last moved.
    near: HashSet<isize>,
    changed: bool,
}
impl Seen {
    fn change(&mut self) {
        self.changed = true;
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
        let Some(seen) = seen.as_mut().filter(|seen| !seen.changed) else {
            return;
        };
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
                seen.change();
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
        let over = unsafe { IntersectRect(&mut RECT::default(), &at, &from) }.as_bool();
        let was = if over {
            !seen.near.insert(hwnd.0 as isize)
        } else {
            seen.near.remove(&(hwnd.0 as isize))
        };
        if over || was {
            seen.change();
        }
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
    }));
    let hooks = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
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
        'life: while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
            while SEEN.with_borrow(|seen| seen.as_ref().is_some_and(|seen| seen.changed)) {
                SEEN.with_borrow_mut(|seen| seen.as_mut().unwrap().changed = false);
                let begun = Instant::now();
                let _ = picture.lock().unwrap().ask();
                // In step with the screen, about a hundred times a second.
                while begun.elapsed() < Duration::from_micros(7800) {
                    if DwmFlush().is_err() {
                        std::thread::sleep(Duration::from_millis(8));
                    }
                }
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    if message.message == WM_QUIT {
                        break 'life;
                    }
                    DispatchMessageW(&message);
                }
            }
        }
        for hook in hooks {
            let _ = UnhookWinEvent(hook);
        }
    }
    SEEN.set(None);
}
