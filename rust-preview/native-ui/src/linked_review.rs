use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, WindowAdapter};
use slint::{ComponentHandle, ModelRc, PhysicalSize, Rgb8Pixel, VecModel};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    time::Duration,
};

use crate::{App, Session};
use slint::Model;
use slint::{
    LogicalPosition,
    platform::{PointerEventButton, WindowEvent},
};

const WIDTH: u32 = 1060;
const HEIGHT: u32 = 800;
thread_local! {
    static CLOCK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}
struct Offscreen;
type FixtureEvent = Box<dyn FnOnce() + Send>;
static FIXTURE_EVENTS: std::sync::Mutex<std::collections::VecDeque<FixtureEvent>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());
struct FixtureProxy;
impl slint::platform::EventLoopProxy for FixtureProxy {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        Ok(())
    }
    fn invoke_from_event_loop(&self, event: FixtureEvent) -> Result<(), slint::EventLoopError> {
        FIXTURE_EVENTS.lock().unwrap().push_back(event);
        Ok(())
    }
}
impl Platform for Offscreen {
    fn new_event_loop_proxy(&self) -> Option<Box<dyn slint::platform::EventLoopProxy>> {
        Some(Box::new(FixtureProxy))
    }
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        WINDOW.with(|slot| *slot.borrow_mut() = Some(window.clone()));
        Ok(window)
    }
    fn duration_since_start(&self) -> Duration {
        CLOCK.with(Cell::get)
    }
}
fn click(ui: &App, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    ui.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    ui.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    ui.window().dispatch_event(WindowEvent::PointerExited);
}

fn settle(window: &MinimalSoftwareWindow) -> Vec<u8> {
    let mut pixels = vec![Rgb8Pixel::default(); (WIDTH * HEIGHT) as usize];
    for _ in 0..12 {
        CLOCK.with(|clock| clock.set(clock.get() + Duration::from_millis(16)));
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        assert!(window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, WIDTH as usize);
        }));
    }
    pixels
        .iter()
        .flat_map(|pixel| [pixel.r, pixel.g, pixel.b])
        .collect()
}
fn image(out: &Path, name: &str, window: &MinimalSoftwareWindow) {
    image::save_buffer(
        out.join(format!("{name}.png")),
        &settle(window),
        WIDTH,
        HEIGHT,
        image::ColorType::Rgb8,
    )
    .unwrap();
}

/// Isolated software surface for tests that exercise the real history parser.
pub(crate) fn render_test_history(out: &Path, messages: Vec<crate::Message>) {
    slint::platform::set_platform(Box::new(Offscreen)).unwrap();
    let ui = App::new().unwrap();
    ui.set_mobile_layout(false);
    ui.set_sidebar_collapsed(true);
    ui.set_paired(true);
    ui.set_current_view("sessions".into());
    ui.set_selected_id("notice-test".into());
    ui.set_selected_title("Claudex".into());
    ui.set_history_ready(true);
    ui.set_sessions(ModelRc::new(VecModel::from(vec![Session {
        id: "notice-test".into(),
        title: "Claudex".into(),
        kind: "Desktop".into(),
        control: true,
        ..Default::default()
    }])));
    ui.set_messages(crate::history_model::new(messages));
    ui.show().unwrap();
    let window = WINDOW.with(|s| s.borrow().clone().unwrap());
    window.set_size(PhysicalSize::new(WIDTH, HEIGHT));
    image(out, "notice-desktop", &window);
    ui.hide().unwrap();
}

#[test]
#[ignore = "requires an explicitly supplied local chat and two image links"]
fn local_linked_image_render() {
    let id = std::env::var("CLAUDEX_REVIEW_ID").unwrap();
    let raw = std::env::var("CLAUDEX_REVIEW_TEXT").unwrap();
    let out = std::path::PathBuf::from(std::env::var_os("CLAUDEX_REVIEW_DIR").unwrap());
    slint::platform::set_platform(Box::new(Offscreen)).unwrap();
    let ui = App::new().unwrap();
    ui.set_mobile_layout(false);
    ui.set_sidebar_collapsed(true);
    ui.set_paired(true);
    ui.set_current_view("sessions".into());
    ui.set_selected_id(id.clone().into());
    ui.set_selected_title("Ảnh đính kèm".into());
    ui.set_history_ready(true);
    ui.set_sessions(ModelRc::new(VecModel::from(vec![Session {
        id: id.clone().into(),
        title: "Ảnh đính kèm".into(),
        kind: "Desktop".into(),
        control: true,
        ..Default::default()
    }])));
    let paths = crate::display::apk_paths("Codex", &raw, "");
    let notes = paths
        .iter()
        .map(|p| crate::transport::document_summary(p))
        .collect::<Vec<_>>();
    assert_eq!(paths.len(), 3);
    assert!(notes[2].contains("Bản dựng"), "{notes:?}");
    let mut msg = crate::display::message_with_media(
        (
            "Codex".into(),
            raw,
            String::new(),
            String::new(),
            String::new(),
        ),
        vec![],
    );
    crate::display::attach_documents(&mut msg, paths, notes);
    super::bind(&ui);
    ui.show().unwrap();
    let window = WINDOW.with(|s| s.borrow().clone().unwrap());
    window.set_size(PhysicalSize::new(WIDTH, HEIGHT));
    let msg = super::attach(&ui, msg, vec![]);
    let tiles = msg.media.clone();
    assert_eq!(tiles.row_count(), 2);
    ui.set_messages(ModelRc::new(VecModel::from(vec![msg])));
    for _ in 0..1200 {
        CLOCK.with(|c| c.set(c.get() + Duration::from_millis(12)));
        slint::platform::update_timers_and_animations();
        if tiles.iter().all(|t| t.preview.size().width > 0) {
            break;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    for t in tiles.iter() {
        let full = super::decode_linked(&t.ref_id, 2048, false).unwrap();
        eprintln!("decoded {:?} -> {:?}", t.preview.size(), full.dimensions());
        assert!(t.label.ends_with(".png"));
        let size = t.preview.size();
        assert!(size.height > size.width * 2, "portrait preview was cropped");
        assert!(
            t.preview.size().width > 0,
            "timed out, queue={}, running={}, selection={}",
            super::QUEUE.with_borrow(|q| q.len()),
            super::RUNNING.get(),
            ui.get_selected_id() == id
        );
    }
    image(&out, "linked-preview", &window);
    for (index, x) in [169., 373.].into_iter().enumerate() {
        click(&ui, x, 192.);
        assert_eq!(
            ui.get_media_viewer_label(),
            tiles.row_data(index).unwrap().ref_id
        );
        for _ in 0..1500 {
            let jobs = std::mem::take(&mut *FIXTURE_EVENTS.lock().unwrap());
            for job in jobs {
                job();
            }
            CLOCK.with(|c| c.set(c.get() + Duration::from_millis(10)));
            slint::platform::update_timers_and_animations();
            if ui.get_media_viewer_ready() {
                break;
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        assert!(ui.get_media_viewer_ready() && ui.get_media_viewer_visible());
        assert!(ui.get_media_viewer_error().is_empty());
        assert!(ui.get_media_viewer_image().size().height > 0);
        image(&out, &format!("linked-open-{index}"), &window);
        ui.invoke_close_media();
        // Wait for the actual close animation and the image release timer.
        for _ in 0..3 {
            settle(&window);
        }
        assert!(ui.get_media_viewer_label().is_empty());
    }
}
