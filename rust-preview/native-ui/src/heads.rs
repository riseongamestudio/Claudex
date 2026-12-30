//! Chats floating at the edge of the desktop. A round head stands for each chat
//! that has something new, and one for Claudex itself; a click opens the chat,
//! or the list, in a small window beside them.
use crate::{App, ChatHead, HeadBin, HeadRow, HeadSay, HeadTip, Session};
use motion::{Body, Held, REST, ROW, Spot, TRAIL};
use serde_json::{Value, json};
use slint::{ComponentHandle, Image, LogicalSize, Model, ModelRc, PhysicalPosition};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

mod motion;
mod pulse;
mod window;

const HOME: &str = "claudex";
/// More than this would run down the whole edge of a small screen.
const MOST: usize = 5;
const PITCH: f32 = 62.;
const WIDE: f32 = 68.;
/// How much of each head behind the front one shows.
const PEEK: f32 = 4.;
const BIN: f32 = 88.;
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
    /// The head put in front of the others by having been open last.
    first: String,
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
        self.first.clear();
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
            Show::Always => !self.ids.is_empty(),
        };
        let mut all = self.ids.clone();
        all.extend(home.then(|| HOME.to_owned()));
        if let Some(at) = all.iter().position(|id| *id == self.first) {
            all[..=at].rotate_right(1);
        }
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
    hertz: f32,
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
    fn holds(&self, (x, y): (i32, i32)) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
    /// Whether the bin has a head. It lets go later than it catches.
    fn over_bin(&self, x: i32, y: i32, caught: bool) -> bool {
        let bin = self.bin();
        let half = self.px(44.);
        let (dx, dy) = (i64::from(x - bin.x - half), i64::from(y - bin.y - half));
        let reach = i64::from(self.px(if caught { 120. } else { 90. }));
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

/// A window on its way out of its head, or back into it.
#[derive(Default)]
struct Drape {
    timer: slint::Timer,
    /// Which run is the one that counts.
    turn: Cell<u32>,
    /// How far out it is: nothing, or all of it.
    part: Cell<f32>,
    curtain: RefCell<Option<window::Curtain>>,
}
impl Drape {
    fn stop(&self) -> u32 {
        self.timer.stop();
        self.turn.set(self.turn.get().wrapping_add(1));
        self.turn.get()
    }
    /// Back to nothing at once, for a window that is not being seen.
    fn cut(&self) {
        self.stop();
        self.part.set(0.);
        self.curtain.take();
    }
    fn run(
        self: &Rc<Self>,
        window: &slint::Window,
        tip: (f32, f32),
        out: bool,
        then: impl FnOnce() + 'static,
    ) {
        let turn = self.stop();
        let from = self.part.get();
        let to = if out { 1. } else { 0. };
        if self.curtain.borrow().is_none() {
            *self.curtain.borrow_mut() = window::Curtain::new(window, tip, from);
        }
        if self.curtain.borrow().is_none() {
            self.part.set(to);
            then();
            return;
        }
        let (weak, begun) = (Rc::downgrade(self), Instant::now());
        let long = if out { 0.24 } else { 0.17 };
        let then = Cell::new(Some(then));
        let hertz = window::screen(window, None).map_or(0., |screen| screen.hertz);
        pulse::each(hertz, move || {
            let Some(this) = weak.upgrade() else {
                return false;
            };
            if this.turn.get() != turn {
                return false;
            }
            let gone = begun.elapsed().as_secs_f32() / long;
            this.part.set(from + (to - from) * motion::ease(gone));
            if let Some(curtain) = this.curtain.borrow().as_ref() {
                curtain.draw(this.part.get());
            }
            if gone < 1. {
                return true;
            }
            if !out && let Some(then) = then.take() {
                then();
            }
            if let Some(curtain) = this.curtain.borrow().as_ref() {
                curtain.reveal();
            }
            if !out {
                this.curtain.take();
                return false;
            }
            // Until the window itself has been drawn again.
            let weak = Rc::downgrade(&this);
            this.timer.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(40),
                move || {
                    if let Some(this) = weak.upgrade() {
                        this.curtain.take();
                    }
                },
            );
            if let Some(then) = then.take() {
                then();
            }
            false
        });
    }
}

/// One head and the window it is in.
struct Seat {
    id: RefCell<String>,
    window: ChatHead,
    body: Cell<Body>,
    /// Where the system last put it.
    put: Cell<Option<(i32, i32)>>,
}
impl Seat {
    fn put(&self) {
        if let Some(at) = self.due() {
            window::shift(self.window.window(), at.0, at.1);
        }
    }
    /// Where the system has yet to put it.
    fn due(&self) -> Option<(i32, i32)> {
        let at = self.body.get().at;
        let at = (at.0.round() as i32, at.1.round() as i32);
        (self.put.replace(Some(at)) != Some(at)).then_some(at)
    }
}

struct Carry {
    id: String,
    /// Where the button went down, and that point within the head.
    down: Spot,
    grip: Spot,
    dragged: bool,
    held: Held,
    screen: Option<Screen>,
}

pub struct Heads {
    me: Weak<Self>,
    main: slint::Weak<App>,
    /// Those on the screen, the front one first, and those not in use.
    seats: RefCell<Vec<Rc<Seat>>>,
    spare: RefCell<Vec<Rc<Seat>>>,
    bin: HeadBin,
    file: PathBuf,
    mark: Image,
    make: Box<dyn Fn() -> Option<Panel>>,
    panel: RefCell<Option<Rc<Panel>>>,
    /// Whether the small window is out, or on its way out.
    out: Cell<bool>,
    drape: Rc<Drape>,
    tip: HeadTip,
    tip_body: Cell<Body>,
    turn: slint::Timer,
    say: HeadSay,
    said: RefCell<String>,
    say_drape: Rc<Drape>,
    say_timer: slint::Timer,
    roll: RefCell<Roll>,
    show: Cell<Show>,
    right: Cell<bool>,
    /// Top of the folded heads, in screen pixels; none until first placed.
    top: Cell<Option<(i32, i32)>>,
    known_screen: Cell<Option<(Instant, Option<(i32, i32)>, Screen)>>,
    expanded: Cell<bool>,
    /// Whose chat the small window shows.
    open: RefCell<String>,
    carry: RefCell<Option<Carry>>,
    /// When a head was last pressed.
    touched: Cell<Option<Instant>>,
    moving: Cell<bool>,
    last: Cell<Option<Instant>>,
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
        let bin = window::quietly(HeadBin::new)?;
        let tip = window::quietly(HeadTip::new)?;
        tip.set_mac(cfg!(target_os = "macos"));
        let say = window::quietly(HeadSay::new)?;
        let this = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            main: main.as_weak(),
            seats: Default::default(),
            spare: Default::default(),
            bin,
            file,
            mark: mark(),
            make: Box::new(make),
            panel: Default::default(),
            out: Default::default(),
            drape: Default::default(),
            tip,
            tip_body: Default::default(),
            turn: Default::default(),
            say,
            said: Default::default(),
            say_drape: Default::default(),
            say_timer: Default::default(),
            roll: Default::default(),
            show: Cell::new(Show::of(saved["show"].as_i64().unwrap_or(2))),
            right: Cell::new(saved["right"].as_bool().unwrap_or(true)),
            top: Cell::new(int("x").zip(int("y"))),
            known_screen: Default::default(),
            expanded: Default::default(),
            open: Default::default(),
            carry: Default::default(),
            touched: Default::default(),
            moving: Default::default(),
            last: Default::default(),
            fitted: Default::default(),
        });
        main.set_heads_show(this.show.get() as i32);
        let on = this.me.clone();
        main.on_show_heads(move |show| {
            if let Some(this) = on.upgrade() {
                this.show.set(Show::of(show.into()));
                this.roll.borrow_mut().home_away = false;
                if let Some(ui) = this.main.upgrade() {
                    ui.set_heads_show(show);
                }
                this.save();
                if this.show.get() == Show::Never {
                    this.hush();
                    this.fold();
                }
                this.draw();
            }
        });
        let on = this.me.clone();
        main.on_fold_heads(move || {
            if let Some(this) = on.upgrade() {
                this.fold();
                this.draw();
            }
        });
        let on = this.me.clone();
        main.on_say_chat(move |id, words| on.upgrade().is_some_and(|this| this.say(&id, &words)));
        let on = this.me.clone();
        this.say.on_clicked(move || {
            if let Some(this) = on.upgrade() {
                let id = this.said.borrow().clone();
                this.hush();
                this.clicked(&id);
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

    /// Does something a little later, if this is still there.
    fn after(&self, wait: u64, what: impl FnOnce(&Self) + 'static) {
        let me = self.me.clone();
        slint::Timer::single_shot(Duration::from_millis(wait), move || {
            if let Some(this) = me.upgrade() {
                what(&this);
            }
        });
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

    /// A chat has been noted as read, in either window.
    pub fn noted(&self) {
        self.draw();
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
        let scale = self.screen().map_or(1., |screen| screen.scale);
        let side = (side * scale).round() as u32;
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
        // A chat is read as it is opened, though that is written down only once
        // its history is there.
        let open = self.open.borrow().clone();
        let new = |row: &Session| row.unread && !(self.out.get() && row.id == open.as_str());
        let unread = chats
            .iter()
            .filter(|row| {
                (new(row) || row.pending)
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
            let count = i32::from(new(&row));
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
                behind: row.behind,
                pending: row.pending,
                count,
            })
        };
        standing.iter().filter_map(head).collect()
    }

    /// A window for a head: one put aside before, or a new one.
    fn seat(&self) -> Option<Rc<Seat>> {
        if let Some(seat) = self.spare.borrow_mut().pop() {
            return Some(seat);
        }
        let window = window::quietly(ChatHead::new)
            .map_err(|error| eprintln!("claudex_native_ui: no chat head: {error}"))
            .ok()?;
        let seat = Rc::new(Seat {
            id: Default::default(),
            window,
            body: Default::default(),
            put: Default::default(),
        });
        let (me, of) = (self.me.clone(), Rc::downgrade(&seat));
        seat.window.on_pressed(move || {
            if let Some((this, seat)) = me.upgrade().zip(of.upgrade()) {
                this.pressed(&seat);
            }
        });
        let me = self.me.clone();
        seat.window.on_moved(move || {
            if let Some(this) = me.upgrade() {
                this.carried();
            }
        });
        let me = self.me.clone();
        seat.window.on_released(move || {
            if let Some(this) = me.upgrade() {
                this.let_go();
            }
        });
        let (me, of) = (self.me.clone(), Rc::downgrade(&seat));
        seat.window.on_put_away(move || {
            if let Some((this, seat)) = me.upgrade().zip(of.upgrade()) {
                let id = seat.id.borrow().clone();
                this.dismiss(&id);
            }
        });
        Some(seat)
    }
    /// Shrinks a head to nothing and puts its window aside.
    fn unseat(&self, seat: Rc<Seat>) {
        seat.window.set_here(false);
        self.after(190, move |this| {
            window::stand(&seat.window, false);
            seat.id.borrow_mut().clear();
            this.spare.borrow_mut().push(seat);
        });
    }
    fn dragging(&self) -> bool {
        self.carry.borrow().as_ref().is_some_and(|c| c.dragged)
    }

    fn draw(&self) {
        let rows = self.rows();
        let had = self.seats.borrow().clone();
        if self.dragging() {
            for (seat, row) in had.iter().filter_map(|seat| {
                let id = seat.id.borrow();
                let row = rows.iter().find(|row| row.id == id.as_str())?;
                Some((seat, row))
            }) {
                seat.tell(row);
            }
            return;
        }
        let mut fresh = Vec::new();
        let seats: Vec<_> = rows
            .iter()
            .filter_map(|row| {
                let known = had.iter().find(|seat| *seat.id.borrow() == row.id.as_str());
                let seat = known.cloned().or_else(|| {
                    let seat = self.seat()?;
                    *seat.id.borrow_mut() = row.id.to_string();
                    // Nothing to be seen of it yet.
                    window::stand(&seat.window, true).then(|| {
                        fresh.push(seat.clone());
                        seat
                    })
                })?;
                seat.tell(row);
                Some(seat)
            })
            .collect();
        let same =
            seats.len() == had.len() && seats.iter().zip(&had).all(|(a, b)| Rc::ptr_eq(a, b));
        *self.seats.borrow_mut() = seats.clone();
        for gone in had {
            if !seats.iter().any(|seat| Rc::ptr_eq(seat, &gone)) {
                self.unseat(gone);
            }
        }
        if seats.is_empty() {
            self.hush();
            self.close_panel();
            self.expanded.set(false);
            self.open.take();
            return;
        }
        let slots = self.slots();
        for (seat, slot) in seats.iter().zip(&slots) {
            if fresh.iter().any(|new| Rc::ptr_eq(new, seat)) {
                seat.body.set(Body::still(*slot));
                seat.put.take();
                seat.put();
                let seat = seat.clone();
                // Once it has been drawn at nothing, so that it grows.
                self.after(30, move |_| {
                    window::still(seat.window.window());
                    seat.window.set_here(true);
                });
            }
        }
        if !same {
            self.stack(None);
        }
        self.mark();
        self.wake();
    }
    /// Lays the heads over one another, the first on top.
    fn stack(&self, last: Option<&slint::Window>) {
        let seats = self.seats.borrow();
        window::stack(seats.iter().map(|seat| seat.window.window()).chain(last));
    }
    /// Which head is open, and which only show an edge.
    fn mark(&self) {
        let (open, expanded) = (self.open.borrow(), self.expanded.get());
        for (i, seat) in self.seats.borrow().iter().enumerate() {
            seat.window.set_open(expanded && *seat.id.borrow() == *open);
            seat.window.set_bare(!expanded && i > 0);
        }
    }

    fn screen(&self) -> Option<Screen> {
        // Asked for many times a frame, and the system takes its time to say.
        let at = self.top.get();
        if let Some((when, of, screen)) = self.known_screen.get()
            && of == at
            && when.elapsed() < Duration::from_secs(1)
        {
            return Some(screen);
        }
        let screen = self.screen_at(at)?;
        self.known_screen.set(Some((Instant::now(), at, screen)));
        Some(screen)
    }
    fn screen_at(&self, at: Option<(i32, i32)>) -> Option<Screen> {
        let seats = self.seats.borrow();
        let known = seats.iter().map(|seat| seat.window.window());
        known
            .chain([self.bin.window()])
            .find_map(|window| window::screen(window, at))
            .or_else(|| window::screen(self.main.upgrade()?.window(), at))
    }
    /// Where each head belongs.
    fn slots(&self) -> Vec<Spot> {
        let count = self.seats.borrow().len();
        let Some(screen) = self.screen() else {
            return vec![(0., 0.); count];
        };
        let step = if self.expanded.get() { PITCH } else { PEEK };
        let deep = |i: usize| (if self.expanded.get() { i } else { i.min(2) }) as f32;
        let tall = WIDE + step * deep(count.saturating_sub(1));
        let y = self.top.get().map_or(screen.y + screen.h / 3, |(_, y)| y);
        let at = screen.heads(self.right.get(), y, tall);
        (0..count)
            .map(|i| (at.x as f32, at.y as f32 + deep(i) * step * screen.scale))
            .collect()
    }

    /// Sees to it that whatever is out of place moves there.
    fn wake(&self) {
        if self.moving.replace(true) {
            return;
        }
        self.last.set(Some(Instant::now()));
        let me = self.me.clone();
        let hertz = self.screen().map_or(0., |screen| screen.hertz);
        pulse::each(hertz, move || me.upgrade().is_some_and(|this| this.tick()));
    }
    /// Whether there is more to move.
    fn tick(&self) -> bool {
        let now = Instant::now();
        let last = self.last.replace(Some(now)).unwrap_or(now);
        let dt = (now - last).as_secs_f32().min(0.05);
        let seats = self.seats.borrow().clone();
        let slots = self.slots();
        let expanded = self.expanded.get();
        let scale = self.screen().map_or(1., |screen| screen.scale);
        let held = self.dragging().then(|| self.held_seat()).flatten();
        let mut moving = held.is_some();
        for (i, (seat, slot)) in seats.iter().zip(&slots).enumerate() {
            let mut body = seat.body.get();
            if held == Some(i) {
                self.carry_on(&mut body, dt);
            } else if i == 0 || expanded {
                body.goal = *slot;
                moving |= body.step(if expanded { ROW } else { REST }, dt);
            } else {
                // Folded, each goes after the one in front of it.
                let front = seats[i - 1].body.get().at;
                let lower = if i <= 2 { PEEK * scale } else { 0. };
                body.goal = (front.0, front.1 + lower);
                moving |= body.step(TRAIL, dt);
            }
            seat.body.set(body);
        }
        window::shift_all(
            seats
                .iter()
                .filter_map(|seat| Some((seat.window.window(), seat.due()?))),
        );
        moving |= self.point(&slots, dt);
        self.moving.set(moving);
        moving
    }

    /// Keeps the small window's pointer at the head it speaks for.
    fn point(&self, slots: &[Spot], dt: f32) -> bool {
        if !self.out.get() {
            return false;
        }
        let Some((at, size)) = self.panel_place() else {
            return false;
        };
        let Some(screen) = self.screen() else {
            return false;
        };
        let open = self.open.borrow();
        let seats = self.seats.borrow();
        let Some(i) = seats.iter().position(|seat| *seat.id.borrow() == *open) else {
            return false;
        };
        let half = 13. * screen.scale;
        let top = at.y as f32 + 16. * screen.scale;
        let bottom = at.y as f32 + (size.height - 42.) * screen.scale;
        let y = (slots[i].1 + WIDE / 2. * screen.scale - half).clamp(top, bottom);
        let x = if self.right.get() {
            at.x + screen.px(size.width) - 2
        } else {
            at.x - screen.px(12.)
        };
        let mut body = self.tip_body.get();
        body.goal = (x as f32, y);
        if !self.tip.get_here() {
            body = Body::still(body.goal);
        }
        let moving = body.step(ROW, dt);
        self.tip_body.set(body);
        self.tip.set_right(self.right.get());
        self.tip
            .set_high(*open == HOME || body.at.1 + half < at.y as f32 + 52. * screen.scale);
        let at = (body.at.0.round() as i32, body.at.1.round() as i32);
        window::shift(self.tip.window(), at.0, at.1);
        moving
    }

    fn pressed(&self, seat: &Seat) {
        self.touched.set(Some(Instant::now()));
        let Some(down) = window::pointer(seat.window.window()) else {
            return;
        };
        // What shows of a folded stack is carried by its front.
        let front = self.seats.borrow().first().cloned();
        let body = match front {
            Some(front) if !self.expanded.get() => front.body.get(),
            _ => seat.body.get(),
        };
        *self.carry.borrow_mut() = Some(Carry {
            id: seat.id.borrow().clone(),
            down,
            grip: (down.0 - body.at.0, down.1 - body.at.1),
            dragged: false,
            held: Held::default(),
            screen: None,
        });
    }
    /// Which head is in the hand.
    fn held_seat(&self) -> Option<usize> {
        if !self.expanded.get() {
            return Some(0);
        }
        let carry = self.carry.borrow();
        let id = &carry.as_ref()?.id;
        let seats = self.seats.borrow();
        seats.iter().position(|seat| *seat.id.borrow() == *id)
    }
    fn carried(&self) {
        let Some(at) = window::pointer(self.bin.window()) else {
            return;
        };
        let scale = self.screen().map_or(1., |screen| screen.scale);
        let mut carry = self.carry.borrow_mut();
        let Some(held) = carry.as_mut() else { return };
        let far = (at.0 - held.down.0).hypot(at.1 - held.down.1);
        if held.dragged || far < 5. * scale {
            return;
        }
        held.dragged = true;
        drop(carry);
        self.hush();
        self.wake();
    }
    /// One frame of being carried.
    fn carry_on(&self, body: &mut Body, dt: f32) {
        let Some(hand) = window::pointer(self.bin.window()) else {
            return;
        };
        let mut carry = self.carry.borrow_mut();
        let Some(carry) = carry.as_mut() else { return };
        let spot = (hand.0 as i32, hand.1 as i32);
        if !carry.screen.is_some_and(|screen| screen.holds(spot)) {
            carry.screen = self.screen_at(Some(spot)).or(carry.screen);
            let Some(screen) = carry.screen else { return };
            let at = screen.bin();
            let window = self.bin.window();
            window.set_position(at);
            window::stand(&self.bin, true);
            window.set_position(at);
            // What is carried passes over it.
            self.stack(Some(window));
            self.after(20, |this| this.bin.set_here(this.dragging()));
        }
        let Some(screen) = carry.screen else { return };
        let caught = screen.over_bin(spot.0, spot.1, carry.held.caught);
        let bin = screen.bin();
        let inset = (BIN - WIDE) / 2. * screen.scale;
        let bin = caught.then_some((bin.x as f32 + inset, bin.y as f32 + inset));
        let hand = (hand.0 - carry.grip.0, hand.1 - carry.grip.1);
        carry.held.step(body, hand, bin, dt);
        self.bin.set_near(caught);
    }

    fn let_go(&self) {
        let held = self.held_seat();
        let Some(carry) = self.carry.borrow_mut().take() else {
            return;
        };
        if !carry.dragged {
            self.clicked(&carry.id);
            return;
        }
        // Taking hold of the head took the keyboard from the small window.
        if self.out.get()
            && let Some(panel) = self.panel()
            && !crate::read_state::foreground(&panel.app)
        {
            window::bring(panel.app.window());
        }
        self.bin.set_here(false);
        self.after(170, |this| {
            if !this.dragging() {
                window::stand(&this.bin, false);
                this.bin.set_near(false);
            }
        });
        if carry.held.caught {
            if self.expanded.get() {
                self.dismiss(&carry.id);
            } else {
                self.roll.borrow_mut().put_all_away();
                self.draw();
            }
            return;
        }
        let seat = held.and_then(|i| self.seats.borrow().get(i).cloned());
        if !self.expanded.get()
            && let Some((seat, screen)) = seat.zip(carry.screen)
        {
            // Thrown, it lands where it was heading.
            let mut body = seat.body.get();
            let most = 3200. * screen.scale;
            body.speed.0 = body.speed.0.clamp(-most, most);
            body.speed.1 = body.speed.1.clamp(-most, most);
            seat.body.set(body);
            let x = body.at.0 + body.speed.0 * 0.14 + (screen.px(WIDE) / 2) as f32;
            let x = (x as i32).clamp(screen.x, screen.x + screen.w - 1);
            let y = (body.at.1 + body.speed.1 * 0.1) as i32;
            self.right.set(screen.rests_right(x));
            self.top
                .set(Some((x, y.clamp(screen.y, screen.y + screen.h - 1))));
            self.save();
        }
        // Its window went while it was carried.
        self.rest();
        self.draw();
        self.wake();
    }
    fn dismiss(&self, id: &str) {
        self.roll.borrow_mut().put_away(id);
        if *self.said.borrow() == id {
            self.hush();
        }
        if self.expanded.get() && *self.open.borrow() == id {
            self.fold();
        }
        self.draw();
    }

    fn clicked(&self, id: &str) {
        self.hush();
        if self.expanded.get() && self.out.get() && *self.open.borrow() == id {
            self.fold();
            return;
        }
        self.expanded.set(true);
        self.open(id);
        self.draw();
    }

    fn panel(&self) -> Option<Rc<Panel>> {
        self.panel.borrow().clone()
    }
    fn panel_place(&self) -> Option<(PhysicalPosition, LogicalSize)> {
        let screen = self.screen()?;
        let top = self.top.get().map_or(screen.y + screen.h / 3, |(_, y)| y);
        Some(screen.panel(self.right.get(), top))
    }
    /// Where the pointer touches the small window, from its corner.
    fn panel_tip(&self) -> (f32, f32) {
        let (Some((at, size)), Some(screen)) = (self.panel_place(), self.screen()) else {
            return (0., 0.);
        };
        let slots = self.slots();
        let seats = self.seats.borrow();
        let open = self.open.borrow();
        let i = seats.iter().position(|seat| *seat.id.borrow() == *open);
        let y = slots.get(i.unwrap_or(0)).map_or(at.y as f32, |slot| slot.1);
        let x = if self.right.get() {
            size.width * screen.scale
        } else {
            0.
        };
        let tall = size.height * screen.scale;
        (
            x,
            (y + WIDE / 2. * screen.scale - at.y as f32).clamp(0., tall),
        )
    }
    fn close_panel(&self) {
        if !self.out.replace(false) {
            return;
        }
        self.tip.set_here(false);
        self.after(80, |this| {
            if !this.out.get() {
                window::stand(&this.tip, false);
            }
        });
        if let Some(panel) = self.panel() {
            let app = panel.app.as_weak();
            let tip = self.panel_tip();
            self.drape.run(panel.app.window(), tip, false, move || {
                if let Some(app) = app.upgrade() {
                    let _ = app.hide();
                }
            });
        }
    }
    fn fold(&self) {
        self.close_panel();
        self.expanded.set(false);
        // It lies on top already, so it leads the others too.
        self.roll.borrow_mut().first = self.open.take();
        self.draw();
        // Another may have been taken in hand since, which put it on top.
        self.stack(None);
        self.mark();
        self.wake();
    }

    /// The small window lost the keyboard to something else. Where that is one
    /// of the heads, the head says what to do: it turns the window to its own
    /// chat, which is no reason to close and open it.
    pub fn left(&self) {
        self.after(60, |this| {
            let touched = this.touched.get();
            let touched = touched.is_some_and(|at| at.elapsed() < Duration::from_millis(200));
            if !touched && this.carry.borrow().is_none() {
                this.go();
            }
        });
    }
    fn go(&self) {
        let Some(panel) = self.panel() else { return };
        // A file is being chosen in a window of the system's.
        if panel.app.get_choosing_file()
            || !self.out.get()
            || crate::read_state::foreground(&panel.app)
        {
            return;
        }
        // The heads go back together as the window goes, as when one is clicked.
        self.fold();
    }
    /// Folds again once the small window has stayed closed.
    fn rest(&self) {
        if !self.out.get() && self.carry.borrow().is_none() && self.expanded.get() {
            self.fold();
        }
    }

    /// The chat shown in the small window changed; it gets a head of its own.
    pub fn opened(&self, id: &str) {
        if !self.out.get() || self.turn.running() {
            return;
        }
        let id = if id.is_empty() { HOME } else { id };
        if id != HOME {
            let mut roll = self.roll.borrow_mut();
            if !roll.ids.iter().any(|had| had == id) {
                roll.bring(id);
            }
        }
        *self.open.borrow_mut() = id.to_owned();
        self.draw();
    }

    /// Has the small window show a chat, or the list.
    fn turn_to(app: &App, id: &str) {
        if id == HOME {
            app.set_sidebar_collapsed(false);
            return;
        }
        if app.get_selected_id() != id {
            app.invoke_select_session(id.into());
        }
        app.set_sidebar_collapsed(true);
        app.invoke_show_chat();
    }

    fn open(&self, id: &str) {
        if self.panel.borrow().is_none() {
            let made = window::beside(|| (self.make)()).map(Rc::new);
            *self.panel.borrow_mut() = made;
        }
        let Some(panel) = self.panel() else { return };
        let app = &panel.app;
        if let Some(ui) = self.main.upgrade() {
            app.set_sessions(ui.get_sessions());
            app.set_avatar_revision(app.get_avatar_revision().wrapping_add(1));
        }
        let last = self.open.replace(id.to_owned());
        self.turn.stop();
        if self.out.get() && !crate::read_state::foreground(app) {
            window::bring(app.window());
        }
        if self.out.get() {
            self.draw();
        }
        if self.out.get() && id != HOME && last != HOME && last != id {
            self.turn_page(app, id);
            return;
        }
        app.set_turning(false);
        Self::turn_to(app, id);
        if self.out.replace(true) {
            return;
        }
        // The heads are where they will be, though not all there yet.
        self.draw();
        if self.drape.curtain.borrow().is_some() {
            // Called back on its way in.
            window::bring(app.window());
            self.unfurl(app);
            return;
        }
        let Some((at, size)) = self.panel_place() else {
            return;
        };
        self.drape.cut();
        app.window().set_size(size);
        let known = window::hold_back(app.window());
        let aside = PhysicalPosition::new(at.x - 30_000, at.y);
        app.window().set_position(if known { at } else { aside });
        if app.show().is_err() {
            self.out.set(false);
            return;
        }
        window::hold_back(app.window());
        app.window().set_size(size);
        app.window().set_position(at);
        window::bring(app.window());
        // Once it has been drawn.
        self.after(35, |this| {
            if let Some(panel) = this.panel()
                && this.out.get()
            {
                if !crate::read_state::foreground(&panel.app) {
                    window::bring(panel.app.window());
                }
                #[cfg(target_os = "macos")]
                window::float(panel.app.window(), 12.);
                this.unfurl(&panel.app);
            }
        });
    }
    fn unfurl(&self, app: &App) {
        let me = self.me.clone();
        self.drape
            .run(app.window(), self.panel_tip(), true, move || {
                let Some(this) = me.upgrade().filter(|this| this.out.get()) else {
                    return;
                };
                let Some(panel) = this.panel() else { return };
                if !crate::read_state::foreground(&panel.app) {
                    window::bring(panel.app.window());
                }
                window::stand(&this.tip, true);
                window::above(this.tip.window(), panel.app.window());
                this.wake();
                this.after(20, |this| {
                    this.tip.set_here(this.out.get());
                });
            });
    }
    /// From one chat to another: the old one fades, and the new one comes.
    fn turn_page(&self, app: &App, id: &str) {
        app.set_turning(true);
        self.mark();
        self.wake();
        let (weak, begun) = (app.as_weak(), Instant::now());
        let (id, chosen, me) = (id.to_owned(), Cell::new(false), self.me.clone());
        let step = Duration::from_millis(16);
        self.turn.start(slint::TimerMode::Repeated, step, move || {
            let Some(app) = weak.upgrade() else { return };
            let gone = begun.elapsed().as_millis();
            if gone < 95 {
                return;
            }
            if !chosen.replace(true) {
                Self::turn_to(&app, &id);
                return;
            }
            app.set_turning(false);
            if let Some(this) = me.upgrade() {
                this.turn.stop();
                this.draw();
            }
        });
    }

    /// Puts what a chat has just said out beside its head. False where that
    /// cannot be, for a notification to say it instead.
    fn say(&self, id: &str, words: &str) -> bool {
        if self.show.get() == Show::Never || self.expanded.get() || self.dragging() {
            return false;
        }
        let Some(ui) = self.main.upgrade() else {
            return false;
        };
        let Some(row) = ui.get_sessions().iter().find(|row| row.id == id) else {
            return false;
        };
        self.roll.borrow_mut().bring(id);
        self.draw();
        let Some((slot, screen)) = self.slots().first().copied().zip(self.screen()) else {
            return false;
        };
        self.say_drape.cut();
        *self.said.borrow_mut() = id.to_owned();
        let words: Vec<_> = words.split_whitespace().take(60).collect();
        let right = self.right.get();
        self.say.set_name(row.title);
        self.say.set_words(words.join(" ").into());
        self.say.set_claude(row.kind.starts_with("Claude"));
        self.say.set_right(right);
        let (wide, tall) = (self.say.get_wide(), self.say.get_tall());
        let window = self.say.window();
        window::hold_back(window);
        window.set_size(LogicalSize::new(wide, tall));
        let x = if right {
            slot.0 as i32 + screen.px(7. - wide)
        } else {
            slot.0 as i32 + screen.px(WIDE - 7.)
        };
        let y = slot.1 as i32 + screen.px((WIDE - tall) / 2.);
        let at = PhysicalPosition::new(x, y);
        window.set_position(at);
        window::stand(&self.say, true);
        window::hold_back(window);
        window.set_position(at);
        let tip = (
            if right { wide } else { 0. } * screen.scale,
            tall / 2. * screen.scale,
        );
        let me = self.me.clone();
        // A moment for the head to come out first.
        self.say_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(140),
            move || {
                let Some(this) = me.upgrade() else { return };
                this.say_drape.run(this.say.window(), tip, true, || {});
                let me = this.me.clone();
                let left = Cell::new(12);
                this.say_timer.start(
                    slint::TimerMode::Repeated,
                    Duration::from_millis(500),
                    move || {
                        let Some(this) = me.upgrade() else { return };
                        // Not while it is being looked at.
                        if this.say.get_watched() {
                            left.set(4);
                        }
                        left.set(left.get() - 1);
                        if left.get() <= 0 {
                            this.hush();
                        }
                    },
                );
            },
        );
        true
    }
    /// Takes back what was being said.
    fn hush(&self) {
        if self.said.take().is_empty() {
            return;
        }
        self.say_timer.stop();
        let me = self.me.clone();
        let away = move || {
            if let Some(this) = me.upgrade()
                && this.said.borrow().is_empty()
            {
                window::stand(&this.say, false);
            }
        };
        if self.say_drape.part.get() <= 0. {
            away();
            return;
        }
        let window = self.say.window();
        let size = window.size();
        let x = if self.say.get_right() { size.width } else { 0 };
        let tip = (x as f32, size.height as f32 / 2.);
        self.say_drape.run(window, tip, false, away);
    }
}

impl Seat {
    fn tell(&self, row: &HeadRow) {
        if self.window.get_who() != *row {
            self.window.set_who(row.clone());
        }
    }
}

/// How the window being made now is to stand among the system's.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    App,
    /// Never comes to the front, nor takes the keyboard.
    Quiet,
    Beside,
}
thread_local! {
    static KIND: Cell<Kind> = const { Cell::new(Kind::App) };
}
pub fn quiet() -> bool {
    KIND.get() == Kind::Quiet
}
#[cfg(windows)]
pub fn owner() -> Option<isize> {
    (KIND.get() != Kind::App).then(window::owner)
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
        assert!(
            roll.standing(Show::Always).is_empty(),
            "a list head never exists without a chat"
        );
        assert!(roll.standing(Show::WhenNew).is_empty());
        for n in 0..7 {
            roll.bring(&n.to_string());
        }
        let all = roll.standing(Show::WhenNew);
        assert_eq!(all, ["6", "5", "4", "3", "2", HOME]);
        assert!(roll.standing(Show::Never).is_empty());
        roll.first = "4".into();
        let all = roll.standing(Show::WhenNew);
        assert_eq!(all, ["4", "6", "5", "3", "2", HOME], "the one open last");
        roll.first = HOME.into();
        assert_eq!(roll.standing(Show::WhenNew)[..2], [HOME, "6"]);
        roll.bring("7");
        assert_eq!(roll.standing(Show::WhenNew)[..2], ["7", "6"], "news");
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
            hertz: 60.,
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
        assert!(screen.over_bin(bin.x + 66, bin.y + 66, false));
        assert!(!screen.over_bin(bin.x + 300, bin.y, true));
        assert!(!screen.over_bin(bin.x + 66 + 150, bin.y + 66, false));
        assert!(screen.over_bin(bin.x + 66 + 150, bin.y + 66, true));
    }
}
