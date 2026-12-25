//! Remembers where the main window and the Stats Monitor were, whether the
//! main window was maximized, and which conversation was open.
//!
//! A single UI-thread timer owns both directions. A window is restored each
//! time it becomes visible, and only observed after that has settled, so the
//! default placement of a fresh native window never overwrites the saved one.
use crate::{App, StatsMonitor};
use serde_json::{Value, json};
use slint::{
    ComponentHandle, Model, PhysicalPosition, PhysicalSize, winit_030::WinitWindowAccessor,
};
use std::{cell::RefCell, path::PathBuf, time::Duration};

const TICK: Duration = Duration::from_millis(250);
/// Ticks between restoring a window and trusting what it reports.
const SETTLE: u8 = 3;
/// Sessions arrive from a background scan. Stop waiting after a minute.
const SESSION_TICKS: u16 = 240;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
}

impl Bounds {
    fn read(v: &Value) -> Option<Self> {
        let int = |key: &str| v[key].as_i64().and_then(|n| i32::try_from(n).ok());
        let (w, h) = (int("w")?, int("h")?);
        ((100..=16_384).contains(&w) && (100..=16_384).contains(&h)).then_some(Self {
            x: int("x")?,
            y: int("y")?,
            w: w as u32,
            h: h as u32,
        })
    }
    fn json(self) -> Value {
        json!({"x":self.x,"y":self.y,"w":self.w,"h":self.h})
    }
    /// Enough of the top edge has to be on a screen to grab the window again.
    fn reachable(self, screens: &[Bounds]) -> bool {
        screens.iter().any(|s| {
            let left = self.x.max(s.x);
            let right = (self.x + self.w as i32).min(s.x + s.w as i32);
            right - left >= 80 && self.y >= s.y - 16 && self.y + 40 <= s.y + s.h as i32
        })
    }
    /// The same window slid fully onto the screen that shows most of it. One
    /// that spans two screens, with every corner on either, stays where it is.
    fn inside(self, screens: &[Bounds]) -> Self {
        let (right, bottom) = (self.x + self.w as i32, self.y + self.h as i32);
        let on = |x: i32, y: i32| {
            screens.iter().any(|s| {
                (s.x..s.x + s.w as i32).contains(&x) && (s.y..s.y + s.h as i32).contains(&y)
            })
        };
        if on(self.x, self.y)
            && on(right - 1, self.y)
            && on(self.x, bottom - 1)
            && on(right - 1, bottom - 1)
        {
            return self;
        }
        let shared = |s: &&Bounds| {
            let w = right.min(s.x + s.w as i32) - self.x.max(s.x);
            let h = bottom.min(s.y + s.h as i32) - self.y.max(s.y);
            i64::from(w.max(0)) * i64::from(h.max(0))
        };
        let Some(s) = screens.iter().max_by_key(shared) else {
            return self;
        };
        Self {
            x: self.x.min(s.x + s.w as i32 - self.w as i32).max(s.x),
            y: self.y.min(s.y + s.h as i32 - self.h as i32).max(s.y),
            ..self
        }
    }
    /// A maximized window reports the screen's size. Keep the previous normal
    /// size, but on the screen where the window is maximized now.
    fn on_screen(self, screen: Bounds) -> Self {
        let (cx, cy) = (self.x + self.w as i32 / 2, self.y + self.h as i32 / 2);
        if (screen.x..screen.x + screen.w as i32).contains(&cx)
            && (screen.y..screen.y + screen.h as i32).contains(&cy)
        {
            return self;
        }
        let w = self.w.min(screen.w.saturating_sub(80)).max(100);
        let h = self.h.min(screen.h.saturating_sub(120)).max(100);
        Self {
            x: screen.x + 40,
            y: screen.y + 40,
            w,
            h,
        }
    }
}

#[derive(Default)]
struct Track {
    bounds: Option<Bounds>,
    maximized: bool,
    /// Never maximized, and must never be asked: on macOS winit answers for a
    /// borderless window by rebuilding its whole native frame, which costs CPU
    /// on every tick and drops the blur view placed behind the content.
    frameless: bool,
    shown: bool,
    settle: u8,
}

impl Track {
    fn read(v: &Value) -> Self {
        Self {
            bounds: Bounds::read(v),
            maximized: v["maximized"].as_bool().unwrap_or(false),
            ..Default::default()
        }
    }

    fn json(&self) -> Value {
        let mut v = self.bounds.map_or_else(|| json!({}), Bounds::json);
        v["maximized"] = self.maximized.into();
        v
    }

    fn place(&self, window: &slint::Window) {
        if let Some(b) = self.bounds {
            window.set_size(PhysicalSize::new(b.w, b.h));
            window.set_position(PhysicalPosition::new(b.x, b.y));
        }
        if self.maximized {
            window.set_maximized(true);
        }
    }

    /// Whether a window that just appeared must be placed again. While it is
    /// maximized its frame never equals the saved normal size, so comparing the
    /// two would shrink a window that is already right.
    fn misplaced(&self, now: Bounds, maximized: bool, screen: Option<Bounds>) -> bool {
        if self.maximized && maximized {
            return self
                .bounds
                .zip(screen)
                .is_some_and(|(b, s)| b.on_screen(s) != b);
        }
        self.maximized != maximized || self.bounds.is_some_and(|b| b != now)
    }

    fn tick(&mut self, window: &slint::Window) {
        let frameless = self.frameless;
        if !window.is_visible() {
            self.shown = false;
            return;
        }
        if window.is_minimized() {
            return;
        }
        let native = window.with_winit_window(|w| {
            let screen = |m: slint::winit_030::winit::monitor::MonitorHandle| Bounds {
                x: m.position().x,
                y: m.position().y,
                w: m.size().width,
                h: m.size().height,
            };
            let position = w.outer_position().ok()?;
            let size = w.inner_size();
            Some((
                Bounds {
                    x: position.x,
                    y: position.y,
                    w: size.width,
                    h: size.height,
                },
                !frameless && w.is_maximized(),
                w.fullscreen().is_some(),
                w.current_monitor().map(screen),
                w.available_monitors().map(screen).collect::<Vec<_>>(),
            ))
        });
        let Some(Some((now, maximized, fullscreen, current, screens))) = native else {
            return;
        };
        if !self.shown {
            self.shown = true;
            self.settle = SETTLE;
            // A screen may have been unplugged since the last run.
            if self.bounds.is_some_and(|b| !b.reachable(&screens)) {
                self.bounds = current.and_then(|s| self.bounds.map(|b| b.on_screen(s)));
            }
            // The Stats Monitor has no frame to grab, so none of it may hang
            // off the desktop.
            if frameless {
                self.bounds = self.bounds.map(|b| b.inside(&screens));
            }
            if self.misplaced(now, maximized, current) {
                if maximized {
                    window.set_maximized(false);
                }
                self.place(window);
            }
            #[cfg(windows)]
            if maximized && self.maximized {
                if let Some(bounds) = self.bounds {
                    window.with_winit_window(|w| keep_normal_size(w, bounds));
                }
            }
            return;
        }
        if self.settle > 0 {
            self.settle -= 1;
            return;
        }
        if fullscreen {
            return;
        }
        self.maximized = maximized;
        if !maximized {
            self.bounds = Some(now);
        } else if let (Some(b), Some(s)) = (self.bounds, current) {
            self.bounds = Some(b.on_screen(s));
        }
    }
}

/// The size was given before the window knew the scale of its screen, and was
/// scaled again. A window that opens maximized shows it once it is restored.
#[cfg(windows)]
fn keep_normal_size(window: &slint::winit_030::winit::window::Window, bounds: Bounds) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::RECT,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    };
    let Ok(RawWindowHandle::Win32(raw)) = window.window_handle().map(|h| h.as_raw()) else {
        return;
    };
    let hwnd = raw.hwnd.get() as windows_sys::Win32::Foundation::HWND;
    // A live window of this thread, and structures that outlast the calls.
    unsafe {
        let mut place: WINDOWPLACEMENT = std::mem::zeroed();
        place.length = size_of::<WINDOWPLACEMENT>() as u32;
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: bounds.w as i32,
            bottom: bounds.h as i32,
        };
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & !WS_MAXIMIZE;
        let more = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if GetWindowPlacement(hwnd, &raw mut place) == 0
            || AdjustWindowRectExForDpi(&raw mut frame, style, 0, more, GetDpiForWindow(hwnd)) == 0
        {
            return;
        }
        let normal = &mut place.rcNormalPosition;
        normal.right = normal.left + frame.right - frame.left;
        normal.bottom = normal.top + frame.bottom - frame.top;
        // As it is now, and without taking the keyboard.
        place.showCmd = SW_SHOWNA as u32;
        SetWindowPlacement(hwnd, &raw const place);
    }
}

/// The first window Windows tells of a change between light and dark still
/// gets the old answer when it asks which it is, and so keeps the old title
/// bar. It asks once more after the app has changed.
#[cfg(windows)]
fn match_title(app: &App, asked: &mut Option<bool>) {
    use slint::winit_030::winit::window::Theme as Title;
    let light = app.global::<crate::Theme>().get_light();
    if asked.replace(light) != Some(light) {
        app.window().with_winit_window(|w| {
            if w.theme() != Some(if light { Title::Light } else { Title::Dark }) {
                w.set_theme(None);
            }
        });
    }
}

struct State {
    main: Track,
    monitor: Track,
    monitor_open: bool,
    session: String,
    waiting: u16,
    saved: String,
    pending: String,
}

impl State {
    fn text(&self) -> String {
        let mut monitor = self.monitor.json();
        monitor["open"] = self.monitor_open.into();
        json!({"main":self.main.json(),"monitor":monitor,"session":self.session}).to_string()
    }
}

/// Returns the timer that must stay alive as long as the windows, and whether
/// the Stats Monitor was open when the app last ran.
pub fn bind(app: &App, monitor: &StatsMonitor, file: PathBuf) -> (slint::Timer, bool) {
    let old = std::fs::read(&file)
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .unwrap_or_default();
    let mut state = State {
        main: Track::read(&old["main"]),
        monitor: Track::read(&old["monitor"]),
        monitor_open: old["monitor"]["open"].as_bool().unwrap_or(false),
        session: old["session"].as_str().unwrap_or("").to_owned(),
        waiting: SESSION_TICKS,
        saved: String::new(),
        pending: String::new(),
    };
    state.saved = state.text();
    state.pending = state.saved.clone();
    // `deploy_windows.py --park` checks the installed app on a desktop someone
    // is using: the main window opens beyond every screen, nothing is saved.
    let parked = std::env::var_os("CLAUDEX_PARK").is_some();
    // Before the native windows exist, so they normally open in place.
    state.main.place(app.window());
    if parked {
        app.window().set_maximized(false);
        app.window().set_position(PhysicalPosition::new(-9000, 100));
    }
    state.monitor.maximized = false;
    state.monitor.frameless = true;
    state.monitor.place(monitor.window());
    let open = state.monitor_open;
    let state = RefCell::new(state);
    let (app, monitor) = (app.as_weak(), monitor.as_weak());
    let timer = slint::Timer::default();
    #[cfg(windows)]
    let mut asked = None;
    timer.start(slint::TimerMode::Repeated, TICK, move || {
        let (Some(app), Some(monitor)) = (app.upgrade(), monitor.upgrade()) else {
            return;
        };
        #[cfg(windows)]
        match_title(&app, &mut asked);
        let mut reopen = None;
        {
            let mut state = state.borrow_mut();
            if !parked {
                state.main.tick(app.window());
            }
            state.monitor.tick(monitor.window());
            state.monitor_open = monitor.window().is_visible();
            let selected = app.get_selected_id();
            if !selected.is_empty() {
                // A click or a notification always wins over the saved chat.
                state.waiting = 0;
                state.session = selected.into();
            } else if state.waiting > 0 && app.window().is_visible() {
                state.waiting -= 1;
                if state.session.is_empty() {
                    state.waiting = 0;
                } else if app
                    .get_sessions()
                    .iter()
                    .any(|row| row.id.as_str() == state.session)
                {
                    state.waiting = 0;
                    reopen = Some(state.session.clone());
                }
            }
            let text = state.text();
            // Write once the value has stopped changing, not during a drag.
            if !parked && text != state.saved && text == state.pending {
                match write(&file, &text) {
                    Ok(()) => state.saved = text.clone(),
                    Err(error) => eprintln!("Could not save the window state: {error}"),
                }
            }
            state.pending = text;
        }
        // Selecting runs UI callbacks, so no borrow may be held here.
        if let Some(id) = reopen {
            app.invoke_select_session(id.into());
        }
    });
    (timer, open)
}

fn write(file: &std::path::Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, file)
}

#[cfg(test)]
mod tests {
    use super::*;
    const WIDE: Bounds = Bounds {
        x: 0,
        y: 0,
        w: 2560,
        h: 1600,
    };
    const TALL: Bounds = Bounds {
        x: 2560,
        y: -185,
        w: 1080,
        h: 1920,
    };

    #[test]
    fn a_maximized_window_is_not_shrunk_to_its_normal_size_when_shown() {
        let normal = Bounds {
            x: 100,
            y: 100,
            w: 1180,
            h: 792,
        };
        let mut track = Track {
            bounds: Some(normal),
            maximized: true,
            ..Default::default()
        };
        assert!(!track.misplaced(WIDE, true, Some(WIDE)));
        assert!(track.misplaced(TALL, true, Some(TALL)));
        assert!(track.misplaced(normal, false, Some(WIDE)));
        track.maximized = false;
        assert!(track.misplaced(WIDE, true, Some(WIDE)));
        assert!(!track.misplaced(normal, false, Some(WIDE)));
    }
    #[test]
    fn a_window_on_an_unplugged_screen_moves_to_a_connected_one() {
        let saved = Bounds {
            x: 2535,
            y: -185,
            w: 1090,
            h: 1110,
        };
        assert!(saved.reachable(&[WIDE, TALL]));
        assert!(!saved.reachable(&[WIDE]));
        let moved = saved.on_screen(WIDE);
        assert!(moved.reachable(&[WIDE]));
        assert_eq!((moved.w, moved.h), (1090, 1110));
    }

    #[test]
    fn a_monitor_hanging_off_the_desktop_slides_back_on() {
        let saved = Bounds {
            x: 2218,
            y: 200,
            w: 360,
            h: 336,
        };
        assert_eq!(saved.inside(&[WIDE]).x, 2200);
        // The part past the edge is on the next screen.
        assert_eq!(saved.inside(&[WIDE, TALL]), saved);
        let inner = Bounds { x: 2026, ..saved };
        assert_eq!(inner.inside(&[WIDE]), inner);
        let huge = Bounds { w: 3000, ..saved };
        assert_eq!(huge.inside(&[WIDE]).x, 0);
        assert_eq!(saved.inside(&[]), saved);
    }

    #[test]
    fn maximizing_on_another_screen_keeps_the_normal_size_there() {
        let normal = Bounds {
            x: 300,
            y: 200,
            w: 1400,
            h: 900,
        };
        assert_eq!(normal.on_screen(WIDE), normal);
        let moved = normal.on_screen(TALL);
        assert_eq!(
            (moved.x, moved.y, moved.w, moved.h),
            (2600, -145, 1000, 900)
        );
    }

    #[test]
    fn damaged_or_tiny_bounds_are_ignored() {
        assert_eq!(Bounds::read(&json!({"x":1,"y":2,"w":0,"h":500})), None);
        assert_eq!(Bounds::read(&json!({"x":1,"w":900,"h":500})), None);
        let good = Bounds {
            x: -5,
            y: 2,
            w: 900,
            h: 500,
        };
        assert_eq!(Bounds::read(&good.json()), Some(good));
    }
}
