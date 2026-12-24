//! Offscreen regression for a stationary pointer across real session refreshes.
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, Model, ModelRc, PhysicalSize, Rgb8Pixel, VecModel};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
slint::include_modules!();
#[path = "../src/chips.rs"]
mod chips;
#[path = "../src/session_list.rs"]
mod session_list;
#[path = "review/theme.rs"]
mod theme;
#[path = "../src/when.rs"]
mod when;
mod avatar {
    pub fn line(item: crate::Session) -> crate::SessionLine {
        crate::SessionLine {
            item,
            ..Default::default()
        }
    }
}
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
fn save(out: &Path, name: &str, pixels: &[Rgb8Pixel], width: u32, height: u32) {
    let bytes = pixels
        .iter()
        .flat_map(|p| [p.r, p.g, p.b])
        .collect::<Vec<_>>();
    image::save_buffer(
        out.join(format!("{name}.png")),
        &bytes,
        width,
        height,
        image::ColorType::Rgb8,
    )
    .unwrap();
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(rows)).into()
}
fn messages() -> ModelRc<Message> {
    model(
        (0..30)
            .map(|i| Message {
                author: "Codex".into(),
                body: format!("Message {i}: stable transcript line\nSecond line of content").into(),
                ..Default::default()
            })
            .collect(),
    )
}
type Area = (std::ops::Range<u32>, u32);
fn jump_bounds(pixels: &[Rgb8Pixel], width: u32, area: &Area) -> Option<(u32, u32, u32, u32)> {
    let points = pixels
        .iter()
        .enumerate()
        .filter(|(_, p)| (p.r, p.g, p.b) == theme::token("pressed"))
        .map(|(i, _)| ((i % width as usize) as u32, (i / width as usize) as u32))
        .filter(|(x, y)| area.0.contains(x) && *y >= area.1)
        .collect::<Vec<_>>();
    (points.len() > 100).then(|| {
        (
            points.iter().map(|p| p.0).min().unwrap(),
            points.iter().map(|p| p.1).min().unwrap(),
            points.iter().map(|p| p.0).max().unwrap(),
            points.iter().map(|p| p.1).max().unwrap(),
        )
    })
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
fn main() {
    slint::platform::set_platform(Box::new(Offscreen)).unwrap();
    let out = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| "target/review352/jump".into());
    std::fs::create_dir_all(&out).unwrap();
    let mut checks = Vec::new();
    for mobile in [false, true] {
        let (width, height) = if mobile { (393, 852) } else { (1180, 780) };
        let form = if mobile { "mobile" } else { "desktop" };
        let ui = App::new().unwrap();
        let w = WINDOW.with(|slot| slot.borrow().as_ref().unwrap().clone());
        ui.set_mobile_layout(mobile);
        ui.set_current_view("sessions".into());
        ui.set_paired(true);
        ui.set_connection_status("Đã kết nối".into());
        ui.set_sidebar_collapsed(mobile);
        ui.set_sidebar_width(316.);
        ui.set_selected_id("fixture".into());
        ui.set_sessions(model(vec![Session {
            id: "fixture".into(),
            kind: "Desktop".into(),
            title: "Jump fixture".into(),
            ..Default::default()
        }]));
        let _clock = session_list::bind(&ui);
        ui.set_messages(messages());
        ui.set_history_ready(true);
        ui.show().unwrap();
        settle(&w, width, height, 400);
        assert!(
            (ui.get_chat_position() - (ui.get_chat_visible() - ui.get_chat_height()).min(0.)).abs()
                < 0.5
        );
        save(
            &out,
            &format!("chat-{form}-tail-before"),
            &render(&w, width, height),
            width,
            height,
        );
        let area: Area = (if mobile { 0 } else { 316 }..width, 62);
        ui.set_follow_end(false);
        ui.set_chat_position(-80.);
        settle(&w, width, height, 160);
        let before = render(&w, width, height);
        let bounds = jump_bounds(&before, width, &area).expect("chat jump missing");
        let center = (
            (bounds.0 + bounds.2 + 1) as f32 / 2.,
            (bounds.1 + bounds.3 + 1) as f32 / 2.,
        );
        let expected = if mobile {
            width as f32 / 2.
        } else {
            (316. + width as f32) / 2.
        };
        assert!(
            (center.0 - expected).abs() <= 0.5,
            "chat jump not centered: {center:?} expected {expected}"
        );
        save(
            &out,
            &format!("chat-{form}-jump-visible"),
            &before,
            width,
            height,
        );
        click(&w, center.0, center.1);
        settle(&w, width, height, 160);
        assert!(ui.get_follow_end());
        assert!(
            (ui.get_chat_position() - (ui.get_chat_visible() - ui.get_chat_height()).min(0.)).abs()
                < 0.5,
            "chat jump did not reach tail"
        );
        let after = render(&w, width, height);
        assert!(
            jump_bounds(&after, width, &area).is_none(),
            "chat jump remained at tail"
        );
        save(
            &out,
            &format!("chat-{form}-after-click"),
            &after,
            width,
            height,
        );
        checks.push(serde_json::json!({"surface":"chat","mobile":mobile,"button_bounds":bounds,"center_x":center.0,"expected_center_x":expected,"click_reached_tail":true,"button_hidden_at_tail":true}));
        // A phone gets the last few rows first. They must already sit where
        // the full transcript puts them, or opening a chat visibly jumps.
        let strip = |pixels: &[Rgb8Pixel]| {
            (height - 260..height - 130) // above the composer and its blinking caret
                .flat_map(|y| (area.0.start..width - 16).map(move |x| (y * width + x) as usize))
                .map(|i| (pixels[i].r, pixels[i].g, pixels[i].b))
                .collect::<Vec<_>>()
        };
        let all = messages();
        ui.set_messages(model(
            (27..30).map(|row| all.row_data(row).unwrap()).collect(),
        ));
        ui.set_history_more(true);
        settle(&w, width, height, 400);
        let partial = render(&w, width, height);
        save(
            &out,
            &format!("chat-{form}-first-rows"),
            &partial,
            width,
            height,
        );
        assert!(
            strip(&partial) == strip(&after),
            "first rows are not at the tail"
        );
        ui.set_history_more(false);
        settle(&w, width, height, 160);
        assert!(
            strip(&render(&w, width, height)) != strip(&after),
            "a complete short chat starts at the top"
        );
        ui.hide().unwrap();
        // A card uses its own nested ScrollView, not the selected chat offset.
        let ui = App::new().unwrap();
        let w = WINDOW.with(|slot| slot.borrow().as_ref().unwrap().clone());
        ui.set_mobile_layout(mobile);
        ui.set_current_view("sessions".into());
        ui.set_paired(true);
        ui.set_connection_status("Đã kết nối".into());
        ui.set_sidebar_collapsed(false);
        ui.set_sidebar_width(316.);
        let mut opts = ui.get_session_options();
        opts.layout = 1;
        opts.density = 1;
        ui.set_session_options(opts);
        ui.set_sessions(model(vec![Session {
            id: "card".into(),
            kind: "Desktop".into(),
            title: "Card jump fixture".into(),
            ..Default::default()
        }]));
        let _clock = session_list::bind(&ui);
        let page = CardPage {
            messages: messages(),
            ready: true,
            ..Default::default()
        };
        ui.on_card_page(move |_, _| page.clone());
        let paused = Rc::new(Cell::new(false));
        let reading = paused.clone();
        ui.on_card_reading(move |_, value| reading.set(value));
        ui.show().unwrap();
        settle(&w, width, height, 400);
        let initial = render(&w, width, height);
        // Find the actual first CardHistory canvas independently of nav height.
        let canvas = |x: u32, y: u32| {
            let p = initial[(y * width + x) as usize];
            (p.r, p.g, p.b) == theme::token("canvas")
        };
        let mut run = None;
        let mut top = None;
        for y in 150..height - 10 {
            if canvas(25, y) {
                top.get_or_insert(y);
            } else if let Some(start) = top.take() {
                if y - start >= 110 {
                    run = Some((start, y));
                    break;
                }
            }
        }
        let (top, bottom) = run.expect("card history bounds missing");
        let mid = (top + bottom) / 2;
        let limit = if mobile { width - 10 } else { 306 };
        let xs = (10..limit).filter(|x| canvas(*x, mid)).collect::<Vec<_>>();
        let left = *xs.first().unwrap();
        let right = *xs.last().unwrap();
        let card_center = (left + right + 1) as f32 / 2.;
        let card_y = mid as f32;
        save(
            &out,
            &format!("card-{form}-tail-before"),
            &initial,
            width,
            height,
        );
        w.dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(card_center, card_y),
        });
        w.dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(card_center, card_y),
            delta_x: 0.,
            delta_y: 250.,
        });
        settle(&w, width, height, 160);
        let before = render(&w, width, height);
        let area: Area = (left..right + 1, top);
        let bounds =
            jump_bounds(&before, width, &area).expect("card jump missing after nested scroll");
        let center = (
            (bounds.0 + bounds.2 + 1) as f32 / 2.,
            (bounds.1 + bounds.3 + 1) as f32 / 2.,
        );
        assert!(
            (center.0 - card_center).abs() <= 0.5,
            "card jump not centered: {} expected {} (card {left}..{right})",
            center.0,
            card_center
        );
        assert!(paused.get(), "card did not leave follow mode");
        save(
            &out,
            &format!("card-{form}-jump-visible"),
            &before,
            width,
            height,
        );
        click(&w, center.0, center.1);
        settle(&w, width, height, 160);
        let after = render(&w, width, height);
        assert!(!paused.get(), "card jump did not restore follow mode");
        assert!(
            jump_bounds(&after, width, &area).is_none(),
            "card jump remained visible at tail"
        );
        for y in top + 10..bottom - 10 {
            for x in left + 10..right - 12 {
                let i = (y * width + x) as usize;
                assert_eq!(
                    initial[i], after[i],
                    "card tail pixels not restored at {x},{y}"
                );
            }
        }
        save(
            &out,
            &format!("card-{form}-after-click"),
            &after,
            width,
            height,
        );
        checks.push(serde_json::json!({"surface":"card","mobile":mobile,"button_bounds":bounds,"center_x":center.0,"expected_center_x":card_center,"card_bounds":[left,top,right,bottom],"click_restored_follow":true,"tail_pixels_restored":true,"button_hidden_at_tail":true}));
        ui.hide().unwrap();
    }
    std::fs::write(out.join("receipt.json"),serde_json::to_vec_pretty(&serde_json::json!({"status":"PASS","mode":"offscreen-native-slint","checks":checks,"desktop_input":false})).unwrap()).unwrap();
    println!(
        "PASS centered chat and nested card jump, desktop/mobile actual pointer click, tail and pixel restoration"
    );
}
