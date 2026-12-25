//! What `vendor/slint-core` changes in Slint itself.
use i_slint_core::input::TouchPhase;
use i_slint_core::platform::InternalEvent;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

slint::slint! {
    export component Nested inherits Window {
        width: 200px;
        height: 400px;
        in-out property <length> page <=> outer.content-y;
        in-out property <length> list <=> inner.content-y;
        in-out property <string> words <=> field.text;
        out property <length> tall: field.preferred-height;
        in property <bool> shown: true;
        out property <int> taps;
        out property <bool> down: tap.pressed;
        outer := Flickable {
            mouse-drag-pan-enabled: true;
            content-height: 1000px;
            Rectangle {
                y: 100px;
                height: 200px;
                // As in the chat: shown by a condition, which Slint puts in an item of no size.
                inner := Flickable {
                    visible: root.shown;
                    mouse-drag-pan-enabled: true;
                    content-height: 600px;
                    TextInput { read-only: true; text: "words"; height: 600px; }
                }
            }
            tap := TouchArea { y: 0px; height: 90px; clicked => { root.taps += 1; } }
            field := TextInput { y: 320px; width: 100px; height: self.preferred-height; wrap: word-wrap; font-size: 15px; }
        }
    }
}

thread_local!(static WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) });
struct Offscreen(Instant);
impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        WINDOW.set(Some(window.clone()));
        Ok(window)
    }
    fn duration_since_start(&self) -> Duration {
        self.0.elapsed()
    }
}

fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
    slint::platform::update_timers_and_animations();
}

/// Drags from `from` to `to` and tells how far the page and the list went.
fn drag(ui: &Nested, from: f32, to: f32, rest: u64) -> (f32, f32) {
    let before = (ui.get_page(), ui.get_list());
    let at = |y| LogicalPosition::new(50., y);
    let button = PointerEventButton::Left;
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: at(from),
        button,
    });
    wait(rest);
    for step in 1..=10 {
        let position = at(from + (to - from) * step as f32 / 10.);
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        wait(8);
    }
    let moved = (ui.get_page() - before.0, ui.get_list() - before.1);
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: at(to),
        button,
    });
    ui.window().dispatch_event(WindowEvent::PointerExited);
    wait(700);
    moved
}

#[test]
fn a_list_in_a_page_scrolls_first_and_text_is_measured_after_the_background() {
    slint::platform::set_platform(Box::new(Offscreen(Instant::now()))).unwrap();
    let ui = Nested::new().unwrap();
    ui.show().unwrap();
    let window = WINDOW.with_borrow(|w| w.clone().unwrap());
    window.set_size(LogicalSize::new(200., 400.));
    // Touched, a text stays where it is, though its beginning is out of view.
    ui.set_words("line\n".repeat(12).into());
    ui.set_page(-360.);
    let (position, button) = (LogicalPosition::new(60., 60.), PointerEventButton::Left);
    let surface = ui.window();
    surface.dispatch_event(WindowEvent::PointerPressed { position, button });
    surface.dispatch_event(WindowEvent::PointerReleased { position, button });
    for _ in 0..5 {
        wait(100);
    }
    assert_eq!(ui.get_page(), -360.);

    // A quick drag, and one after the finger rested long enough for the words to take it.
    for rest in [0, 150] {
        ui.set_page(0.);
        ui.set_list(0.);
        let (page, list) = drag(&ui, 280., 220., rest);
        assert_eq!(page, 0., "the page stays, rest {rest}");
        assert!(list < -40., "the list goes, rest {rest}: {list}");
    }
    // At its end the page takes over.
    ui.set_page(0.);
    ui.set_list(-400.);
    let (page, list) = drag(&ui, 280., 220., 0);
    assert!(page < -40. && list == 0., "{page} {list}");
    ui.set_page(-50.);
    ui.set_list(0.);
    let (page, list) = drag(&ui, 120., 170., 0);
    assert!(page > 30. && list == 0., "{page} {list}");
    // Beside the list nothing changes.
    ui.set_page(0.);
    ui.set_list(-100.);
    let (page, list) = drag(&ui, 90., 30., 0);
    assert!(page < -40. && list == 0., "{page} {list}");

    // A touch the system takes away is no tap, held back by the page or not.
    ui.set_page(0.);
    let touch = |phase| {
        ui.window()
            .dispatch_event(WindowEvent::internal(InternalEvent::Touch {
                id: 0,
                position: i_slint_core::lengths::LogicalPoint::new(50., 40.),
                phase,
                event_time: None,
                history: Default::default(),
            }))
    };
    for (end, rest, taps) in [
        (TouchPhase::Cancelled, 0, 0),
        (TouchPhase::Cancelled, 150, 0),
        (TouchPhase::Ended, 150, 1),
        (TouchPhase::Ended, 0, 2),
    ] {
        touch(TouchPhase::Started);
        wait(rest);
        touch(end);
        wait(300);
        assert_eq!(ui.get_taps(), taps, "{end:?} after {rest} ms");
        assert!(!ui.get_down(), "{end:?} after {rest} ms");
    }

    // The app comes back from the background with every shaped text thrown away.
    ui.set_words("one".into());
    let one = ui.get_tall();
    let adapter: Rc<dyn WindowAdapter> = window.clone();
    adapter.renderer().set_window_adapter(&adapter);
    ui.set_words("one two three four five six seven eight nine ten".into());
    assert!(ui.get_tall() > one * 2., "{one} {}", ui.get_tall());
}
