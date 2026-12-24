//! Chats floating at the edge of the desktop. A round head stands for each chat
//! that has something new, and one for Claudex itself; a click opens the chat,
//! or the list, in a small window beside them.
use crate::{App, ChatHeads, HeadBin, HeadRow, Session};
use serde_json::{Value, json};
use slint::{ComponentHandle, Image, LogicalSize, Model, ModelRc, PhysicalPosition, VecModel};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

const HOME: &str = "claudex";
/// More than this would run down the whole edge of a small screen.
const MOST: usize = 5;
const PITCH: f32 = 62.;
const WIDE: f32 = 68.;
const PANEL: (f32, f32) = (400., 640.);

/// When heads are shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Show {
    Never,
    WhenNew,
    Always,
}
impl Show {
    fn of(n: i64) -> Self {
        match n {
            0 => Self::Never,
            1 => Self::WhenNew,
            _ => Self::Always,
        }
    }
}

/// Which chats have a head, the latest first.
#[derive(Default)]
struct Roll {
    ids: Vec<String>,
    /// What was last known of each chat: when it moved, and whether it waited.
    seen: HashMap<String, (i32, bool)>,
    begun: bool,
    home_away: bool,
}
impl Roll {
    /// Takes in the list. `reading` is the chat already before the person.
    fn observe<'a>(&mut self, rows: impl Iterator<Item = &'a Session>, reading: &str) {
        let mut next = HashMap::new();
        for row in rows {
            let waits = row.unread || row.pending;
            let id = row.id.to_string();
            let news = waits
                && match self.seen.get(&id) {
                    Some((at, waited)) => !waited || row.updated_epoch > *at,
                    // What was waiting before the app began is old news, save
                    // for a question.
                    None => self.begun || row.pending,
                };
            // Runs in a terminal and helpers answer to whoever started them.
            let person = !matches!(row.kind.as_str(), "Agent" | "CLI" | "Claude CLI");
            if news && person && id != reading {
                self.bring(&id);
            }
            next.insert(id, (row.updated_epoch, waits));
        }
        // An unreadable list is not an empty one.
        if next.is_empty() {
            return;
        }
        self.begun = true;
        self.ids.retain(|id| next.contains_key(id));
        self.seen = next;
    }
    fn bring(&mut self, id: &str) {
        self.ids.retain(|had| had != id);
        self.ids.insert(0, id.to_owned());
        self.ids.truncate(MOST);
        self.home_away = false;
    }
    fn put_away(&mut self, id: &str) {
        if id == HOME {
            self.home_away = true;
        } else {
            self.ids.retain(|had| had != id);
        }
    }
    fn put_all_away(&mut self) {
        self.ids.clear();
        self.home_away = true;
    }
    /// The ids to draw, in order.
    fn standing(&self, show: Show) -> Vec<String> {
        let home = match show {
            Show::Never => return Vec::new(),
            Show::WhenNew => !self.ids.is_empty(),
            Show::Always => !self.home_away || !self.ids.is_empty(),
        };
        let mut all = self.ids.clone();
        all.extend(home.then(|| HOME.to_owned()));
        all
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Screen {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    scale: f32,
}
impl Screen {
    fn px(&self, n: f32) -> i32 {
        (n * self.scale).round() as i32
    }
    /// The edge a head let go at this centre comes to rest on.
    fn rests_right(&self, centre: i32) -> bool {
        centre >= self.x + self.w / 2
    }
    fn heads(&self, right: bool, y: i32, tall: f32) -> PhysicalPosition {
        let x = if right {
            self.x + self.w - self.px(WIDE)
        } else {
            self.x
        };
        // Clear of a task bar or dock at the bottom.
        let last = self.y + self.h - self.px(tall + 56.);
        PhysicalPosition::new(x, y.min(last).max(self.y + self.px(32.)))
    }
    fn panel(&self, right: bool, top: i32) -> (PhysicalPosition, LogicalSize) {
        let tall = PANEL.1.min(self.h as f32 / self.scale - 112.).max(320.);
        let x = if right {
            self.x + self.w - self.px(WIDE + PANEL.0 + 4.)
        } else {
            self.x + self.px(WIDE + 4.)
        };
        let last = self.y + self.h - self.px(tall + 56.);
        let y = top.min(last).max(self.y + self.px(32.));
        (PhysicalPosition::new(x, y), LogicalSize::new(PANEL.0, tall))
    }
    fn bin(&self) -> PhysicalPosition {
        PhysicalPosition::new(
            self.x + (self.w - self.px(88.)) / 2,
            // Above a Dock of the usual size.
            self.y + self.h - self.px(88. + 100.),
        )
    }
    fn over_bin(&self, x: i32, y: i32) -> bool {
        let bin = self.bin();
        let half = self.px(44.);
        let (dx, dy) = (i64::from(x - bin.x - half), i64::from(y - bin.y - half));
        let reach = i64::from(self.px(84.));
        dx * dx + dy * dy <= reach * reach
    }
}

/// The small window, and what has to live as long as it does.
pub struct Panel {
    pub app: App,
    pub keep: Box<dyn std::any::Any>,
}

fn mark() -> Image {
    let bytes = include_bytes!("../../assets/claudex-mark-dark.png");
    let Ok(image) = image::load_from_memory(bytes) else {
        return Image::default();
    };
    let image = image.into_rgba8();
    let (w, h) = image.dimensions();
    Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(
        image.as_raw(),
        w,
        h,
    ))
}

#[derive(Clone)]
struct Carry {
    id: String,
    /// Where in the window the button went down, and whether it has moved far
    /// enough since to be a drag.
    from: (f32, f32),
    dragged: bool,
}

pub struct Heads {
    main: slint::Weak<App>,
    heads: ChatHeads,
    bin: HeadBin,
    /// Whether the heads are on the screen.
    up: Cell<bool>,
    file: PathBuf,
    mark: Image,
    make: Box<dyn Fn() -> Option<Panel>>,
    panel: RefCell<Option<Rc<Panel>>>,
    roll: RefCell<Roll>,
    show: Cell<Show>,
    right: Cell<bool>,
    /// Top of the folded heads, in screen pixels; none until first placed.
    top: Cell<Option<(i32, i32)>>,
    expanded: Cell<bool>,
    carry: RefCell<Option<Carry>>,
    closed: Cell<Option<Instant>>,
    /// Pictures at the size they are drawn: a renderer without a graphics
    /// card picks single dots out of a larger one.
    fitted: RefCell<HashMap<String, (Image, u32, Image)>>,
}

impl Heads {
    pub fn new(
        main: &App,
        file: PathBuf,
        make: impl Fn() -> Option<Panel> + 'static,
    ) -> Result<Rc<Self>, slint::PlatformError> {
        let saved = std::fs::read(&file)
            .ok()
            .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
            .unwrap_or_default();
        let int = |key: &str| saved[key].as_i64().and_then(|n| i32::try_from(n).ok());
        let this = Rc::new(Self {
            main: main.as_weak(),
            heads: window::quietly(ChatHeads::new)?,
            bin: window::quietly(HeadBin::new)?,
            up: Cell::new(false),
            file,
            mark: mark(),
            make: Box::new(make),
            panel: Default::default(),
            roll: Default::default(),
            show: Cell::new(Show::of(saved["show"].as_i64().unwrap_or(2))),
            right: Cell::new(saved["right"].as_bool().unwrap_or(true)),
            top: Cell::new(int("x").zip(int("y"))),
            expanded: Default::default(),
            carry: Default::default(),
            closed: Default::default(),
            fitted: Default::default(),
        });
        main.set_heads_show(this.show.get() as i32);
        let weak = Rc::downgrade(&this);
        let on = weak.clone();
        main.on_show_heads(move |show| {
            if let Some(this) = on.upgrade() {
                this.show.set(Show::of(show.into()));
                this.roll.borrow_mut().home_away = false;
                if let Some(ui) = this.main.upgrade() {
                    ui.set_heads_show(show);
                }
                this.save();
                if this.show.get() == Show::Never {
                    this.fold();
                }
                this.draw();
            }
        });
        let on = weak.clone();
        this.heads.on_pressed(move |id, x, y| {
            if let Some(this) = on.upgrade() {
                *this.carry.borrow_mut() = Some(Carry {
                    id: id.into(),
                    from: (x, y),
                    dragged: false,
                });
            }
        });
        let on = weak.clone();
        this.heads.on_moved(move |x, y| {
            if let Some(this) = on.upgrade() {
                this.carried(x, y);
            }
        });
        let on = weak.clone();
        this.heads.on_released(move || {
            if let Some(this) = on.upgrade() {
                this.let_go();
            }
        });
        this.heads.on_put_away(move |id| {
            if let Some(this) = weak.upgrade() {
                this.roll.borrow_mut().put_away(&id);
                this.draw();
            }
        });
        Ok(this)
    }

    fn save(&self) {
        let (x, y) = self.top.get().unzip();
        let state = json!({"show":self.show.get() as i32,"right":self.right.get(),"x":x,"y":y});
        if let Err(error) = crate::write_pref(self.file.clone(), state.to_string()) {
            eprintln!("claudex_native_ui: chat heads not saved: {error}");
        }
    }

    /// The chat in front of the person, in either window.
    pub fn reading(&self) -> Option<String> {
        let before = |ui: &App| {
            (ui.get_chat_exposed() && crate::read_state::foreground(ui))
                .then(|| ui.get_selected_id().to_string())
        };
        self.main.upgrade().as_ref().and_then(before).or_else(|| {
            let panel = self.panel.borrow().clone();
            panel.and_then(|panel| before(&panel.app))
        })
    }

    /// The list was read again.
    pub fn observe(&self, rows: &ModelRc<Session>) {
        let main = self.main.upgrade();
        let reading = self.reading();
        let rows: Vec<_> = rows.iter().collect();
        let mut roll = self.roll.borrow_mut();
        roll.observe(rows.iter(), reading.as_deref().unwrap_or_default());
        drop(roll);
        if let Some(panel) = self.panel.borrow().clone()
            && let Some(ui) = main
        {
            panel.app.set_sessions(ui.get_sessions());
        }
        self.draw();
    }

    fn fit(&self, id: &str, source: Image, side: f32) -> Image {
        let side = (side * self.heads.window().scale_factor()).round() as u32;
        let mut fitted = self.fitted.borrow_mut();
        if let Some((had, at, image)) = fitted.get(id)
            && *had == source
            && *at == side
        {
            return image.clone();
        }
        let Some(pixels) = source.to_rgba8().filter(|p| p.width() > side) else {
            return source;
        };
        let size = (pixels.width(), pixels.height());
        let raw = pixels.as_bytes().to_vec();
        let Some(large) = image::RgbaImage::from_raw(size.0, size.1, raw) else {
            return source;
        };
        let small =
            image::imageops::resize(&large, side, side, image::imageops::FilterType::Lanczos3);
        let small = slint::SharedPixelBuffer::clone_from_slice(small.as_raw(), side, side);
        let image = Image::from_rgba8(small);
        fitted.insert(id.to_owned(), (source, side, image.clone()));
        image
    }

    fn rows(&self) -> Vec<HeadRow> {
        let Some(ui) = self.main.upgrade() else {
            return Vec::new();
        };
        let chats = ui.get_sessions();
        let standing = self.roll.borrow().standing(self.show.get());
        let unread = chats
            .iter()
            .filter(|row| {
                (row.unread || row.pending)
                    && !matches!(row.kind.as_str(), "Agent" | "CLI" | "Claude CLI")
            })
            .count();
        let head = |id: &String| {
            if id == HOME {
                return Some(HeadRow {
                    id: HOME.into(),
                    home: true,
                    photo: self.fit(HOME, self.mark.clone(), 30.),
                    count: unread as i32,
                    ..Default::default()
                });
            }
            let row = chats.iter().find(|row| row.id == id.as_str())?;
            let line = ui.invoke_avatar_for(row.clone(), 0);
            Some(HeadRow {
                id: row.id,
                title: row.title,
                initial: line.initial,
                tint: line.tint,
                flip: line.flip,
                photo: self.fit(id, line.photo, 52.),
                claude: row.kind.starts_with("Claude"),
                home: false,
                active: row.active,
                pending: row.pending,
                count: i32::from(row.unread),
            })
        };
        standing.iter().filter_map(head).collect()
    }

    fn draw(&self) {
        let rows = self.rows();
        if rows.is_empty() {
            if self.up.replace(false) {
                window::stand(&self.heads, false);
            }
            return;
        }
        let same = {
            let now = self.heads.get_rows();
            now.row_count() == rows.len() && now.iter().eq(rows.iter().cloned())
        };
        if !same {
            self.heads
                .set_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
        }
        if self.carry.borrow().as_ref().is_some_and(|c| c.dragged) {
            return;
        }
        let first = !self.up.get();
        self.size();
        if first {
            if !window::stand(&self.heads, true) {
                return;
            }
            self.up.set(true);
            self.size();
        }
        self.place();
    }

    fn tall(&self) -> f32 {
        let count = self.heads.get_rows().row_count();
        if self.expanded.get() {
            16. + PITCH * count as f32
        } else {
            68. + 4. * count.saturating_sub(1).min(2) as f32
        }
    }
    fn size(&self) {
        let window = self.heads.window();
        let want = LogicalSize::new(WIDE, self.tall());
        if window.size().to_logical(window.scale_factor()) != want {
            window.set_size(want);
        }
    }
    fn screen(&self) -> Option<Screen> {
        window::screen(self.heads.window(), self.top.get())
    }
    fn place(&self) {
        let Some(screen) = self.screen() else { return };
        let y = self.top.get().map_or(screen.y + screen.h / 3, |(_, y)| y);
        let at = screen.heads(self.right.get(), y, self.tall());
        let window = self.heads.window();
        if window.position() != at {
            window.set_position(at);
        }
    }

    fn carried(&self, x: f32, y: f32) {
        let mut carry = self.carry.borrow_mut();
        let Some(held) = carry.as_mut() else { return };
        let (dx, dy) = (x - held.from.0, y - held.from.1);
        if !held.dragged && dx.hypot(dy) < 5. {
            return;
        }
        let starts = !std::mem::replace(&mut held.dragged, true);
        drop(carry);
        if starts {
            self.close_panel();
            if let Some(screen) = self.screen() {
                let window = self.bin.window();
                window.set_position(screen.bin());
                window::stand(&self.bin, true);
                // What is carried passes over it.
                window::stand(&self.heads, true);
                window.set_position(screen.bin());
            }
        }
        let window = self.heads.window();
        let scale = window.scale_factor();
        let at = window.position();
        window.set_position(PhysicalPosition::new(
            at.x + (dx * scale).round() as i32,
            at.y + (dy * scale).round() as i32,
        ));
        self.bin.set_near(self.over_bin());
    }

    /// Where the carried head is, as opposed to the window holding them all.
    fn held_at(&self) -> Option<(i32, i32)> {
        let carry = self.carry.borrow();
        let held = carry.as_ref()?;
        let window = self.heads.window();
        let (at, scale) = (window.position(), window.scale_factor());
        let near = |n: f32| (n * scale).round() as i32;
        Some((at.x + near(held.from.0), at.y + near(held.from.1)))
    }
    fn over_bin(&self) -> bool {
        self.held_at()
            .zip(window::screen(self.bin.window(), None))
            .is_some_and(|((x, y), screen)| screen.over_bin(x, y))
    }

    fn let_go(&self) {
        let dropped = self.over_bin();
        let Some(held) = self.carry.borrow_mut().take() else {
            return;
        };
        if !held.dragged {
            self.clicked(&held.id);
            return;
        }
        window::stand(&self.bin, false);
        self.bin.set_near(false);
        if dropped {
            let mut roll = self.roll.borrow_mut();
            if self.expanded.get() {
                roll.put_away(&held.id);
            } else {
                roll.put_all_away();
            }
        } else {
            let window = self.heads.window();
            let at = window.position();
            self.top.set(Some((at.x, at.y)));
            if let Some(screen) = self.screen() {
                let centre = at.x + screen.px(WIDE) / 2;
                self.right.set(screen.rests_right(centre));
            }
            self.save();
        }
        self.fold();
        self.draw();
    }

    fn clicked(&self, id: &str) {
        // The click that took the focus from the small window also closed it.
        let just = self
            .closed
            .take()
            .is_some_and(|at| at.elapsed() < Duration::from_millis(350));
        let open = self.heads.get_open();
        if self.expanded.get() && (just || self.panel_visible()) && open == id {
            self.fold();
            self.draw();
            return;
        }
        self.expanded.set(true);
        self.heads.set_expanded(true);
        self.open(id);
        self.draw();
    }

    fn panel_visible(&self) -> bool {
        let panel = self.panel.borrow().clone();
        panel.is_some_and(|panel| panel.app.window().is_visible())
    }
    fn close_panel(&self) {
        let panel = self.panel.borrow().clone();
        if let Some(panel) = panel
            && panel.app.window().is_visible()
        {
            let _ = panel.app.hide();
        }
    }
    pub fn fold(&self) {
        self.close_panel();
        self.expanded.set(false);
        self.heads.set_expanded(false);
        self.heads.set_open("".into());
    }

    /// The small window lost the keyboard to something else.
    pub fn left(&self) {
        let Some(panel) = self.panel.borrow().clone() else {
            return;
        };
        // A file is being chosen in a window of the system's.
        if panel.app.get_choosing_file()
            || !panel.app.window().is_visible()
            || crate::read_state::foreground(&panel.app)
        {
            return;
        }
        self.closed.set(Some(Instant::now()));
        let _ = panel.app.hide();
        let this = self.main.clone();
        // Unless that was one of the heads, which will say what to do itself.
        slint::Timer::single_shot(Duration::from_millis(360), move || {
            if let Some(ui) = this.upgrade() {
                ui.invoke_rest_heads();
            }
        });
    }
    /// Folds again once the small window has stayed closed.
    pub fn rest(&self) {
        if !self.panel_visible() && self.carry.borrow().is_none() && self.expanded.get() {
            self.fold();
            self.draw();
        }
    }

    /// The chat shown in the small window changed; it gets a head of its own.
    pub fn opened(&self, id: &str) {
        if !self.panel_visible() {
            return;
        }
        if id.is_empty() {
            self.heads.set_open(HOME.into());
        } else {
            let mut roll = self.roll.borrow_mut();
            if !roll.ids.iter().any(|had| had == id) {
                roll.bring(id);
            }
            drop(roll);
            self.heads.set_open(id.into());
            self.draw();
        }
    }

    fn open(&self, id: &str) {
        if self.panel.borrow().is_none() {
            let made = (self.make)().map(Rc::new);
            *self.panel.borrow_mut() = made;
        }
        let Some(panel) = self.panel.borrow().clone() else {
            return;
        };
        let app = &panel.app;
        if let Some(ui) = self.main.upgrade() {
            app.set_sessions(ui.get_sessions());
            app.set_avatar_revision(app.get_avatar_revision().wrapping_add(1));
        }
        if id == HOME {
            app.set_sidebar_collapsed(false);
        } else {
            if app.get_selected_id() != id {
                app.invoke_select_session(id.into());
            }
            app.invoke_show_chat();
        }
        self.heads.set_open(id.into());
        let place = |app: &App| {
            if let Some(screen) = self.screen() {
                let top = self.top.get().map_or(screen.y + screen.h / 3, |(_, y)| y);
                let (at, size) = screen.panel(self.right.get(), top);
                app.window().set_size(size);
                app.window().set_position(at);
            }
        };
        place(app);
        if app.show().is_ok() {
            place(app);
            window::bring(app.window());
            // The first time, the system's window is only made after this.
            let weak = app.as_weak();
            slint::Timer::single_shot(Duration::from_millis(80), move || {
                let Some(app) = weak.upgrade().filter(|app| app.window().is_visible()) else {
                    return;
                };
                if !crate::read_state::foreground(&app) {
                    window::bring(app.window());
                }
                #[cfg(target_os = "macos")]
                window::float(app.window(), 12.);
            });
        }
    }
}

/// What the systems' windows need beyond Slint.
mod window {
    use super::Screen;
    use slint::winit_030::WinitWindowAccessor;

    /// Makes a window that never takes the keyboard. Its attributes are read
    /// as it is made, not as it is shown.
    pub fn quietly<T>(make: impl FnOnce() -> T) -> T {
        super::QUIET.set(true);
        let made = make();
        super::QUIET.set(false);
        made
    }

    /// Shows a quiet window, or hides it. After the first time the system is
    /// asked directly: showing again through winit would take the keyboard.
    pub fn stand(component: &impl slint::ComponentHandle, up: bool) -> bool {
        let window = component.window();
        if !window.is_visible() {
            if !up || component.show().is_err() {
                return !up;
            }
            #[cfg(windows)]
            if let Some(hwnd) = handle(window) {
                use windows_sys::Win32::UI::WindowsAndMessaging::*;
                unsafe {
                    // Neither in the task bar nor able to take the keyboard.
                    let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    let quiet = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize;
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | quiet);
                }
            }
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
            #[cfg(target_os = "macos")]
            float(window, if up { 0. } else { -1. });
        }
        window.request_redraw();
        true
    }

    pub fn bring(window: &slint::Window) {
        #[cfg(windows)]
        if let Some(hwnd) = handle(window) {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            #[link(name = "dwmapi")]
            unsafe extern "system" {
                fn DwmSetWindowAttribute(
                    hwnd: windows_sys::Win32::Foundation::HWND,
                    key: u32,
                    value: *const std::ffi::c_void,
                    size: u32,
                ) -> i32;
            }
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
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = window.window_handle().window_handle()
            && let RawWindowHandle::AppKit(raw) = handle.as_raw()
        {
            // Live Slint NSView, borrowed only on this UI thread.
            unsafe { crate::mac_notifications::float_window(raw.ns_view.as_ptr(), corner) };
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
            })
        });
        found.flatten()
    }
}

thread_local! {
    /// A window being made now is not to come to the front.
    static QUIET: Cell<bool> = const { Cell::new(false) };
}
pub fn quiet() -> bool {
    QUIET.get()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn chat(id: &str, at: i32, unread: bool, pending: bool) -> Session {
        Session {
            id: id.into(),
            kind: "Claude".into(),
            updated_epoch: at,
            unread,
            pending,
            ..Default::default()
        }
    }
    #[test]
    fn a_head_stands_for_what_is_new_and_stays_until_put_away() {
        let mut roll = Roll::default();
        let see = |roll: &mut Roll, rows: &[Session], reading: &str| {
            roll.observe(rows.iter(), reading);
            roll.ids.join(" ")
        };
        let old = [chat("a", 1, true, false), chat("b", 1, false, true)];
        assert_eq!(see(&mut roll, &old, ""), "b", "only the question");
        let next = [chat("a", 2, true, false), chat("b", 1, false, false)];
        assert_eq!(see(&mut roll, &next, ""), "a b", "read ones stay");
        assert_eq!(see(&mut roll, &next, ""), "a b");
        roll.put_away("a");
        assert_eq!(see(&mut roll, &next, ""), "b", "until it moves again");
        let moved = [chat("a", 3, true, false), chat("b", 1, false, false)];
        assert_eq!(see(&mut roll, &moved, "a"), "b", "not while being read");
        assert_eq!(see(&mut roll, &[], ""), "b", "an unreadable list");
        assert_eq!(see(&mut roll, &moved[..1], ""), "", "gone with its chat");
        let mut run = chat("c", 9, true, false);
        run.kind = "CLI".into();
        assert_eq!(see(&mut roll, &[run], ""), "");
    }
    #[test]
    fn claudex_itself_stands_last_and_comes_back_with_news() {
        let mut roll = Roll::default();
        assert_eq!(roll.standing(Show::Always), [HOME]);
        assert!(roll.standing(Show::WhenNew).is_empty());
        for n in 0..7 {
            roll.bring(&n.to_string());
        }
        let all = roll.standing(Show::WhenNew);
        assert_eq!(all, ["6", "5", "4", "3", "2", HOME]);
        assert!(roll.standing(Show::Never).is_empty());
        roll.put_all_away();
        assert!(roll.standing(Show::Always).is_empty());
        roll.bring("x");
        assert_eq!(roll.standing(Show::Always), ["x", HOME]);
    }
    #[test]
    fn heads_and_their_window_stay_on_the_screen() {
        let screen = Screen {
            x: -1920,
            y: 0,
            w: 1920,
            h: 1080,
            scale: 1.5,
        };
        assert!(!screen.rests_right(-1500) && screen.rests_right(-100));
        let at = screen.heads(true, 5000, 68.);
        assert_eq!((at.x, at.y), (-102, 1080 - 186));
        assert_eq!(
            screen.heads(false, -50, 68.),
            PhysicalPosition::new(-1920, 48)
        );
        let (at, size) = screen.panel(true, 900);
        assert!(at.x + screen.px(size.width) <= -102);
        assert!(at.y >= 0 && at.y + screen.px(size.height) <= 1080);
        let bin = screen.bin();
        assert!(screen.over_bin(bin.x + 66, bin.y + 66));
        assert!(!screen.over_bin(bin.x + 300, bin.y));
    }
}
