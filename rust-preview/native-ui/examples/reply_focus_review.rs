//! What is typed must land in the field a tap or a reply has just opened.
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, Model, ModelRc, PhysicalSize, Rgb8Pixel, VecModel};
use std::{cell::Cell, rc::Rc, time::Duration};
slint::include_modules!();
thread_local! {static CLOCK:Cell<Duration>=const{Cell::new(Duration::ZERO)};static WINDOW:std::cell::RefCell<Option<Rc<MinimalSoftwareWindow>>>=const{std::cell::RefCell::new(None)};}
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
fn render(w: &MinimalSoftwareWindow, width: u32, height: u32) -> Vec<Rgb8Pixel> {
    w.set_size(PhysicalSize::new(width, height));
    w.request_redraw();
    let mut pixels = vec![Rgb8Pixel::default(); (width * height) as usize];
    assert!(w.draw_if_needed(|r| {
        r.render(&mut pixels, width as usize);
    }));
    pixels
}
fn settle(w: &MinimalSoftwareWindow, width: u32, height: u32, ms: u64) {
    for _ in 0..ms.div_ceil(16) {
        CLOCK.with(|t| t.set(t.get() + Duration::from_millis(16)));
        slint::platform::update_timers_and_animations();
        let _ = render(w, width, height);
    }
}
fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(rows)).into()
}
fn click(w: &MinimalSoftwareWindow, x: f32, y: f32) {
    let position = slint::LogicalPosition::new(x, y);
    w.dispatch_event(WindowEvent::PointerMoved { position });
    w.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    w.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    w.dispatch_event(WindowEvent::PointerExited);
}
fn key(w: &MinimalSoftwareWindow, text: &str) {
    for c in text.chars() {
        let text: slint::SharedString = c.into();
        w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        w.dispatch_event(WindowEvent::KeyReleased { text });
    }
}
fn main() {
    slint::platform::set_platform(Box::new(Offscreen)).unwrap();
    let mut bad = 0;
    for (name, mobile, lw, lh, late) in [
        ("desktop", false, 1180u32, 780u32, 400u64),
        ("mobile", true, 393, 852, 400),
        ("mobile-at-once", true, 393, 852, 0),
        ("landscape", true, 852, 393, 400),
    ] {
        let ui = App::new().unwrap();
        let w = WINDOW.with(|slot| slot.borrow().as_ref().unwrap().clone());
        ui.set_mobile_layout(mobile);
        ui.set_current_view("sessions".into());
        ui.set_paired(true);
        ui.set_sidebar_collapsed(mobile);
        ui.set_selected_id("fixture".into());
        ui.set_sessions(model(vec![Session {
            id: "fixture".into(),
            kind: "Desktop".into(),
            title: "Fixture".into(),
            ..Default::default()
        }]));
        ui.show().unwrap();
        settle(&w, lw, lh, 600);
        let weak = ui.as_weak();
        ui.on_edit_reply(move |i, value| {
            let ui = weak.unwrap();
            let rows = ui.get_draft_replies();
            let mut row = rows.row_data(i as usize).unwrap();
            row.answer = value;
            rows.set_row_data(i as usize, row);
        });
        ui.set_draft_replies(model(vec![ReplyPair {
            quote: "chữ đã chọn".into(),
            answer: "".into(),
        }]));
        ui.set_reply_index(0);
        settle(&w, lw, lh, late);
        if late == 0 {
            slint::platform::update_timers_and_animations();
        }
        key(&w, "xyz");
        settle(&w, lw, lh, 400);
        let answer = ui.get_draft_replies().row_data(0).unwrap().answer;
        // "Xong" stands at the right of the field, over the composer.
        let x = lw as f32 - 45.;
        let mut done = false;
        for y in (0..lh).rev().step_by(6) {
            if mobile && ui.get_reply_index() == 0 && y as f32 > lh as f32 * 0.3 && y < lh - 110 {
                click(&w, x, y as f32);
                done = ui.get_reply_index() < 0;
            }
        }
        if !mobile {
            key(&w, "\n");
            done = ui.get_reply_index() < 0;
        }
        settle(&w, lw, lh, late);
        key(&w, "def");
        settle(&w, lw, lh, 100);
        // One that is opened again goes on after what it already says.
        ui.set_reply_index(0);
        settle(&w, lw, lh, late.max(16));
        key(&w, "w");
        settle(&w, lw, lh, 100);
        let again = ui.get_draft_replies().row_data(0).unwrap().answer;
        let ok = answer == "xyz" && again == "xyzw" && done && ui.get_draft() == "def";
        bad += !ok as i32;
        println!(
            "{name}: answer {answer:?}, then {again:?}, closed {done}, draft {:?}",
            ui.get_draft()
        );
        ui.hide().unwrap();
    }
    assert_eq!(bad, 0);
}
