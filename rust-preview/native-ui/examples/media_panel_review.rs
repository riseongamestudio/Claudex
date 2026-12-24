//! Offscreen review of the phone composer: multi-line typing and the media panel.
//! The media library is a fixture; the real one needs a device.
//! No OS window, network or live data. Usage: media_panel_review <out-dir>
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{
    ComponentHandle, Model, ModelRc, PhysicalSize, Rgb8Pixel, SharedPixelBuffer, SharedString,
    VecModel,
};
use std::{cell::Cell, path::PathBuf, rc::Rc, time::Duration};
slint::include_modules!();

thread_local! {
    static CLOCK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static WINDOW: std::cell::RefCell<Option<Rc<MinimalSoftwareWindow>>> =
        const { std::cell::RefCell::new(None) };
}
struct Offscreen;
impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        WINDOW.with(|slot| *slot.borrow_mut() = Some(w.clone()));
        Ok(w)
    }
    fn duration_since_start(&self) -> Duration {
        CLOCK.with(Cell::get)
    }
}

const W: u32 = 393;
const H: u32 = 852;

struct Screen {
    w: Rc<MinimalSoftwareWindow>,
    out: PathBuf,
}
impl Screen {
    fn frame(&self) -> Vec<Rgb8Pixel> {
        self.w.request_redraw();
        let mut pixels = vec![Rgb8Pixel::default(); (W * H) as usize];
        self.w.draw_if_needed(|r| {
            r.render(&mut pixels, W as usize);
        });
        pixels
    }
    fn settle(&self, ms: u64) {
        for _ in 0..ms.div_ceil(16) {
            CLOCK.with(|t| t.set(t.get() + Duration::from_millis(16)));
            slint::platform::update_timers_and_animations();
            let _ = self.frame();
        }
    }
    fn save(&self, name: &str) {
        let bytes: Vec<u8> = self.frame().iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        image::save_buffer(
            self.out.join(format!("{name}.png")),
            &bytes,
            W,
            H,
            image::ColorType::Rgb8,
        )
        .unwrap();
    }
    fn click(&self, x: f32, y: f32) {
        let position = slint::LogicalPosition::new(x, y);
        self.w
            .dispatch_event(WindowEvent::PointerMoved { position });
        self.w.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        self.w.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
        self.w.dispatch_event(WindowEvent::PointerExited);
    }
    fn key(&self, text: impl Into<SharedString>) {
        let text = text.into();
        self.w
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        self.w.dispatch_event(WindowEvent::KeyReleased { text });
    }
    fn type_text(&self, text: &str) {
        for c in text.chars() {
            if c == '\n' {
                self.key(slint::platform::Key::Return);
            } else {
                self.key(SharedString::from(c.to_string()));
            }
            self.settle(32);
        }
    }
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(rows)).into()
}

fn chat(screen_out: PathBuf) -> (App, Screen) {
    let ui = App::new().unwrap();
    let w = WINDOW.with(|slot| slot.borrow().as_ref().unwrap().clone());
    w.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1. });
    w.set_size(PhysicalSize::new(W, H));
    ui.set_mobile_layout(true);
    ui.set_current_view("sessions".into());
    ui.set_paired(true);
    ui.set_connection_status("Đã kết nối".into());
    ui.set_sidebar_collapsed(true);
    ui.set_selected_id("fixture".into());
    ui.set_selected_title("Phiên thử".into());
    ui.set_sessions(model(vec![Session {
        id: "fixture".into(),
        kind: "Desktop".into(),
        title: "Phiên thử".into(),
        ..Default::default()
    }]));
    ui.set_history_ready(true);
    ui.set_messages(model(
        (0..12)
            .map(|i| Message {
                author: "Bạn".into(),
                body: format!("Tin nhắn số {i}").into(),
                ..Default::default()
            })
            .collect(),
    ));
    ui.show().unwrap();
    let screen = Screen { w, out: screen_out };
    screen.settle(400);
    (ui, screen)
}

fn main() {
    slint::platform::set_platform(Box::new(Offscreen)).unwrap();
    let out = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| "target/review-media-panel".into());
    std::fs::create_dir_all(&out).unwrap();
    composer_review(&out);
    panel_review(&out);
    println!("PASS composer lines and media panel: open, select, close paths, denied");
}

fn picture(seed: u8) -> slint::Image {
    let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(96, 96);
    for (i, pixel) in buffer.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i % 96) as u8, (i / 96) as u8);
        *pixel = Rgb8Pixel::new(40 + seed * 17 + x / 2, 60 + y, 150 - seed * 9);
    }
    slint::Image::from_rgb8(buffer)
}

fn panel_review(out: &std::path::Path) {
    let (ui, screen) = chat(out.to_owned());
    let media = ui.global::<MediaState>();
    media.set_supported(true);
    let cells = Rc::new(VecModel::from(
        (0..23)
            .map(|i| MediaCell {
                id: i.to_string().into(),
                thumb: picture(i % 7),
                duration: if i % 4 == 1 { "0:12" } else { "" }.into(),
                video: i % 4 == 1,
                order: 0,
                busy: false,
            })
            .collect::<Vec<_>>(),
    ));
    media.set_cells(cells.clone().into());
    let shown = Rc::new(Cell::new(0));
    let count = shown.clone();
    media.on_shown(move || count.set(count.get() + 1));
    let windows = Rc::new(Cell::new((0, 0, 0)));
    let seen = windows.clone();
    media.on_window(move |first, count, px| seen.set((first, count, px)));
    let model = cells.clone();
    let order = Rc::new(Cell::new(0));
    media.on_toggle(move |id| {
        let row = id.parse::<usize>().unwrap();
        let mut cell = model.row_data(row).unwrap();
        cell.order = if cell.order == 0 {
            order.set(order.get() + 1);
            order.get()
        } else {
            0
        };
        model.set_row_data(row, cell);
    });

    let photo = |screen: &Screen| screen.click(27., H as f32 - 35.);
    photo(&screen);
    screen.settle(400);
    assert!(media.get_open() && shown.get() == 1, "photo button opens");
    assert!(windows.get().1 >= 9, "{:?}", windows.get());
    screen.save("panel-open");

    // 40% of the window, cells 3 across; the header is 40px under a 1px line.
    let top = H as f32 - (H as f32 * 0.4).max(240.);
    let pitch = (W as f32 + 2.) / 3.;
    let at = |column: f32, row: f32| (column * pitch + 60., top + 41. + row * pitch + 60.);
    for (column, row) in [(1., 0.), (1., 1.)] {
        let (x, y) = at(column, row);
        screen.click(x, y);
        screen.settle(200);
    }
    assert_eq!(cells.row_data(0).unwrap().order, 1);
    assert_eq!(cells.row_data(3).unwrap().order, 2);
    ui.set_draft_files(model_of_files(&[0, 3]));
    screen.settle(400);
    screen.save("panel-selected");

    screen.key(slint::platform::Key::Back);
    screen.settle(400);
    assert!(!media.get_open(), "Back closes the panel");
    assert!(ui.get_chat_exposed(), "Back left the chat open");
    screen.save("panel-closed");

    photo(&screen);
    screen.settle(400);
    // The composer row is now above the panel.
    screen.click(W as f32 / 2., top - 75.);
    screen.settle(900);
    screen.save("panel-typing");
    assert!(!media.get_open(), "tapping the text box closes the panel");

    photo(&screen);
    screen.settle(400);
    ui.set_selected_id("other".into());
    screen.settle(400);
    assert!(!media.get_open(), "switching chats closes the panel");
    ui.set_selected_id("fixture".into());
    screen.settle(400);

    photo(&screen);
    screen.settle(400);
    ui.set_sidebar_collapsed(false);
    screen.settle(400);
    assert!(!media.get_open(), "leaving the chat closes the panel");
    ui.set_sidebar_collapsed(true);
    ui.set_draft_files(Default::default());
    screen.settle(400);

    media.set_access(0);
    media.set_cells(Default::default());
    photo(&screen);
    screen.settle(400);
    screen.save("panel-denied");
    ui.hide().unwrap();
}

fn model_of_files(seeds: &[u8]) -> ModelRc<DraftFile> {
    model(
        seeds
            .iter()
            .map(|seed| DraftFile {
                name: "anh.jpg".into(),
                path: format!("media-{seed}-a/anh.jpg").into(),
                tile: MediaTile {
                    kind: "image".into(),
                    preview: picture(*seed),
                    ..Default::default()
                },
            })
            .collect(),
    )
}

fn composer_review(out: &std::path::Path) {
    let (ui, screen) = chat(out.to_owned());
    // The editor row sits just above the 44px tool row.
    screen.click(W as f32 / 2., H as f32 - 75.);
    screen.settle(100);
    screen.type_text("dong 1");
    screen.save("draft-1-line");
    screen.type_text("\ndong 2");
    screen.settle(400);
    screen.save("draft-2-lines");
    screen.key(slint::platform::Key::Return);
    screen.settle(16);
    screen.save("draft-3rd-line-first-frame");
    screen.settle(400);
    screen.type_text("dong 3\ndong 4\ndong 5\ndong 6");
    screen.settle(400);
    screen.save("draft-6-lines");
    screen.type_text("\ndong 7\ndong 8\ndong 9\ndong 10");
    screen.settle(400);
    screen.save("draft-10-lines");
    // Edit in the middle of a scrolled draft.
    for _ in 0..3 {
        screen.key(slint::platform::Key::UpArrow);
        screen.settle(32);
    }
    screen.save("draft-10-caret-up");
    screen.type_text("x");
    screen.settle(400);
    screen.save("draft-10-edit-middle");
    println!("draft = {:?}", ui.get_draft());
    ui.hide().unwrap();
}
