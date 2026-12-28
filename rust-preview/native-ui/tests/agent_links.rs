//! Production Slint peer links, rendered and clicked without an OS window.
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, ModelRc, PhysicalSize, Rgb8Pixel, VecModel};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    time::Duration,
};

slint::include_modules!();

const WIDTH: u32 = 412;
const HEIGHT: u32 = 860;
thread_local! {
    static CLOCK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}
struct Offscreen;
impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        WINDOW.with(|slot| *slot.borrow_mut() = Some(window.clone()));
        Ok(window)
    }
    fn duration_since_start(&self) -> Duration {
        CLOCK.with(Cell::get)
    }
}
fn settle(window: &MinimalSoftwareWindow) -> Vec<u8> {
    let mut pixels = vec![Rgb8Pixel::default(); (WIDTH * HEIGHT) as usize];
    for _ in 0..32 {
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

#[test]
fn unlisted_outbound_agent_names_select_only_the_verified_peer() {
    slint::platform::set_platform(Box::new(Offscreen)).unwrap();
    let ui = App::new().unwrap();
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/agent-links");
    std::fs::create_dir_all(&out).unwrap();
    // Real IDs can be supplied for a local check; no real conversation ID is stored here.
    let pascal =
        std::env::var("CLAUDEX_TEST_PASCAL_ID").unwrap_or_else(|_| "verified-test-pascal".into());
    let kant =
        std::env::var("CLAUDEX_TEST_KANT_ID").unwrap_or_else(|_| "verified-test-kant".into());
    let peers = [("Pascal the 2nd", pascal), ("Kant the 2nd", kant)];
    ui.set_mobile_layout(true);
    ui.set_sidebar_collapsed(true);
    ui.set_paired(true);
    ui.set_current_view("sessions".into());
    ui.set_selected_id("fixture-parent".into());
    ui.set_selected_title("Agent links".into());
    ui.set_history_ready(true);
    ui.set_history_more(false);
    ui.set_follow_end(false);
    ui.set_sessions(ModelRc::new(VecModel::<Session>::default()));
    ui.set_messages(ModelRc::new(VecModel::from(
        peers
            .iter()
            .map(|(name, id)| Message {
                communication: true,
                peer_thread: id.clone().into(),
                recipient: id.clone().into(),
                peer_label: (*name).into(),
                direction: "outbound".into(),
                app: 1,
                author: "Codex".into(),
                body: format!("Message to {name}").into(),
                brief: "Verify agent navigation".into(),
                time: "16:38".into(),
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    let selected = Rc::new(RefCell::new(Vec::<String>::new()));
    let received = selected.clone();
    ui.on_select_session(move |id| received.borrow_mut().push(id.to_string()));
    ui.show().unwrap();
    let window = WINDOW.with(|slot| slot.borrow().clone().unwrap());
    window.set_size(PhysicalSize::new(WIDTH, HEIGHT));
    image(&out, "outbound-unlisted-agents", &window);
    for (index, (_, id)) in peers.iter().enumerate() {
        let y = 87. + index as f32 * 52.;
        click(&ui, 43., y);
        settle(&window);
        assert!(
            selected.borrow().is_empty(),
            "direction label must not navigate"
        );
        click(&ui, 370., y);
        settle(&window);
        assert!(
            selected.borrow().is_empty(),
            "fold control must not navigate"
        );
        click(&ui, 170., y);
        settle(&window);
        assert_eq!(
            &*selected.borrow(),
            &[id.clone()],
            "name must select its exact verified peer"
        );
        assert_eq!(ui.get_worker().id.as_str(), id);
        selected.borrow_mut().clear();
        image(&out, &format!("agent-{index}-clicked"), &window);
    }
}
