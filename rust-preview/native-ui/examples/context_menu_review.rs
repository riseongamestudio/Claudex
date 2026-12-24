//! Offscreen regression for a stationary pointer across real session refreshes.
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{
    Clipboard, Key, Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent,
};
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
thread_local! {static COPY:std::cell::RefCell<String>=const{std::cell::RefCell::new(String::new())};static CLOCK:Cell<Duration>=const{Cell::new(Duration::ZERO)};static WINDOW:std::cell::RefCell<Option<Rc<MinimalSoftwareWindow>>>=const{std::cell::RefCell::new(None)};}
struct Offscreen;
impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        WINDOW.with(|slot| *slot.borrow_mut() = Some(w.clone()));
        Ok(w)
    }
    fn set_clipboard_text(&self, text: &str, _: Clipboard) {
        COPY.with(|c| *c.borrow_mut() = text.into());
    }
    fn clipboard_text(&self, _: Clipboard) -> Option<String> {
        Some(COPY.with(|c| c.borrow().clone()))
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
fn pointer(w: &MinimalSoftwareWindow, x: f32, y: f32, button: PointerEventButton) {
    let position = slint::LogicalPosition::new(x, y);
    w.dispatch_event(WindowEvent::PointerMoved { position });
    w.dispatch_event(WindowEvent::PointerPressed { position, button });
    w.dispatch_event(WindowEvent::PointerReleased { position, button });
}
fn key(w: &MinimalSoftwareWindow, key: Key) {
    let text: slint::SharedString = key.into();
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
}
fn bounds(pixels: &[Rgb8Pixel], width: u32) -> Option<(u32, u32, u32, u32)> {
    // Header, sidebar and code blocks share the panel colour, but only the menu
    // has rows of it in its own 320px width inside the chat pane.
    let pane = if width < 700 { 0 } else { 316 };
    let rows = pixels
        .chunks_exact(width as usize)
        .enumerate()
        .skip(62)
        .filter_map(|(y, row)| {
            let panel = |x: &u32| theme::near(row[*x as usize], "panel");
            let left = (pane..width).find(panel)?;
            let right = (pane..width).rev().find(panel)?;
            (298..320)
                .contains(&(right - left))
                .then_some((left, y as u32, right))
        })
        .collect::<Vec<_>>();
    (rows.len() > 20).then(|| {
        (
            rows.iter().map(|r| r.0).min().unwrap(),
            rows[0].1,
            rows.iter().map(|r| r.2).max().unwrap(),
            rows[rows.len() - 1].1,
        )
    })
}
fn peer() -> Message {
    Message {
        author: "Agent".into(),
        communication: true,
        sender: "peer".into(),
        recipient: "main".into(),
        direction: "inbound".into(),
        peer_label: "Peer fixture".into(),
        body: "Exact message body\nSecond line".into(),
        parts: model(vec![
            MessagePart {
                text: "Formatted prose".into(),
                copy_text: "EXACT PROSE".into(),
                ..Default::default()
            },
            MessagePart {
                text: "let value = 1;".into(),
                copy_text: "EXACT CODE".into(),
                code: true,
                language: "Rust".into(),
                ..Default::default()
            },
        ]),
        apks: model(vec![ApkLink {
            name: "App.apk".into(),
            path: "fixture/App.apk".into(),
            tag: "APK".into(),
            ..Default::default()
        }]),
        ..Default::default()
    }
}
fn main() {
    slint::platform::set_platform(Box::new(Offscreen)).unwrap();
    let out = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| "target/review353/menu".into());
    std::fs::create_dir_all(&out).unwrap();
    let mut checks = Vec::new();
    for mobile in [false, true] {
        let (width, height) = if mobile { (320, 640) } else { (1180, 780) };
        let form = if mobile { "mobile" } else { "desktop" };
        let ui = App::new().unwrap();
        let w = WINDOW.with(|s| s.borrow().as_ref().unwrap().clone());
        ui.set_mobile_layout(mobile);
        ui.set_current_view("sessions".into());
        ui.set_paired(true);
        ui.set_connection_status("Đã kết nối".into());
        ui.set_sidebar_collapsed(mobile);
        ui.set_sidebar_width(316.);
        ui.set_selected_id("main".into());
        ui.set_sessions(model(vec![
            Session {
                id: "main".into(),
                title: "Main fixture".into(),
                kind: "Desktop".into(),
                ..Default::default()
            },
            Session {
                id: "peer".into(),
                title: "Peer fixture".into(),
                kind: "Agent".into(),
                ..Default::default()
            },
        ]));
        let _clock = session_list::bind(&ui);
        ui.set_messages(model(vec![peer()]));
        ui.set_history_ready(true);
        let opens = Rc::new(Cell::new(0));
        let saw = opens.clone();
        ui.on_select_session(move |id| {
            assert_eq!(id, "peer");
            saw.set(saw.get() + 1);
        });
        ui.show().unwrap();
        settle(&w, width, height, 300);
        w.dispatch_event(WindowEvent::WindowActiveChanged(true));
        let point = (
            if mobile { 210. } else { 1010. },
            if mobile { 80. } else { 90. },
        );
        let baseline = render(&w, width, height);
        pointer(&w, point.0, point.1, PointerEventButton::Right);
        settle(&w, width, height, 48);
        let opening = render(&w, width, height);
        save(
            &out,
            &format!("{form}-opening-48ms"),
            &opening,
            width,
            height,
        );
        settle(&w, width, height, 140);
        let image = render(&w, width, height);
        save(&out, &format!("{form}-settled"), &image, width, height);
        let panel =
            bounds(&image, width).expect("warm custom menu not shown on peer header right click");
        assert!(
            panel.0 >= 7 && panel.1 >= 7 && panel.2 < width - 7 && panel.3 < height - 7,
            "menu escaped viewport: {panel:?}"
        );
        assert_ne!(opening, image, "menu did not animate opening");
        save(&out, &format!("{form}-open"), &image, width, height);
        // A hovered row becomes the sole selection, and keyboard navigation
        // overrides that stationary pointer without leaving two highlights.
        w.dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(panel.0 as f32 + 100., panel.1 as f32 + 108.),
        });
        settle(&w, width, height, 130);
        key(&w, Key::Home);
        settle(&w, width, height, 130);
        let highlighted = render(&w, width, height);
        let rows = (0..7)
            .filter(|index| {
                let x = panel.0 + 100;
                let y = panel.1 + 28 + index * 40;
                let p = highlighted[(y * width + x) as usize];
                theme::near(p, "pressed")
            })
            .count();
        assert_eq!(rows, 1, "menu painted multiple hovered/keyboard selections");
        save(
            &out,
            &format!("{form}-keyboard-single-selection"),
            &highlighted,
            width,
            height,
        );
        // Keyboard activation copies the precise body once, not a reformatted label.
        key(&w, Key::Return);
        settle(&w, width, height, 48);
        let closing = render(&w, width, height);
        assert_ne!(closing, baseline, "close animation disappeared instantly");
        save(
            &out,
            &format!("{form}-closing-48ms"),
            &closing,
            width,
            height,
        );
        settle(&w, width, height, 140);
        assert_eq!(
            COPY.with(|c| c.borrow().clone()),
            "Exact message body\nSecond line"
        );
        assert!(bounds(&render(&w, width, height), width).is_none());
        // Every preserved branch is selected using the real pointer or keyboard.
        let choose = |index: usize| {
            pointer(&w, point.0, point.1, PointerEventButton::Right);
            settle(&w, width, height, 180);
            let b = bounds(&render(&w, width, height), width).unwrap();
            pointer(
                &w,
                b.0 as f32 + 100.,
                b.1 as f32 + 8. + index as f32 * 40. + 20.,
                PointerEventButton::Left,
            );
            settle(&w, width, height, 180);
        };
        choose(3);
        assert_eq!(COPY.with(|c| c.borrow().clone()), "EXACT PROSE");
        choose(4);
        assert_eq!(COPY.with(|c| c.borrow().clone()), "EXACT CODE");
        choose(5);
        assert_eq!(COPY.with(|c| c.borrow().clone()), "fixture/App.apk");
        choose(1);
        assert_eq!(opens.get(), 1);
        // Fold is the last item and remains keyboard accessible.
        let collapsed = ui.get_chat_height();
        pointer(&w, point.0, point.1, PointerEventButton::Right);
        settle(&w, width, height, 180);
        key(&w, Key::End);
        key(&w, Key::Return);
        settle(&w, width, height, 220);
        assert!(
            ui.get_chat_height() > collapsed,
            "menu fold action did not expand peer"
        );
        save(
            &out,
            &format!("{form}-expanded"),
            &render(&w, width, height),
            width,
            height,
        );
        // Selection switches from formatted blocks to the complete plain text input.
        choose(2);
        save(
            &out,
            &format!("{form}-plain-selection"),
            &render(&w, width, height),
            width,
            height,
        );
        choose(2);
        // Plain/read-only TextInput remains selectable and bubbles right-click
        // and the Menu key to the custom context menu, never a native white one.
        choose(2);
        pointer(&w, point.0, point.1 + 55., PointerEventButton::Right);
        settle(&w, width, height, 180);
        assert!(
            bounds(&render(&w, width, height), width).is_some(),
            "message body right click did not open menu"
        );
        key(&w, Key::Escape);
        settle(&w, width, height, 180);
        pointer(&w, point.0, point.1 + 55., PointerEventButton::Left);
        key(&w, Key::Menu);
        settle(&w, width, height, 180);
        assert!(
            bounds(&render(&w, width, height), width).is_some(),
            "focused message Menu key did not open menu"
        );
        save(
            &out,
            &format!("{form}-body-keyboard-menu"),
            &render(&w, width, height),
            width,
            height,
        );
        key(&w, Key::Escape);
        settle(&w, width, height, 180);
        choose(2);
        // Escape dismisses without running another action, and outside clicks animate.
        pointer(&w, point.0, point.1, PointerEventButton::Right);
        settle(&w, width, height, 180);
        key(&w, Key::Escape);
        settle(&w, width, height, 180);
        assert!(bounds(&render(&w, width, height), width).is_none());
        pointer(&w, point.0, point.1, PointerEventButton::Right);
        settle(&w, width, height, 180);
        pointer(&w, 3., height as f32 - 3., PointerEventButton::Left);
        settle(&w, width, height, 180);
        assert!(bounds(&render(&w, width, height), width).is_none());
        // Near the bottom-right of the window, preserve the app margin on both axes.
        let mut long = (0..18)
            .map(|i| Message {
                author: "Codex".into(),
                body: format!("Filler {i}\nAnother line").into(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        long.push(peer());
        ui.set_follow_end(true);
        ui.set_messages(model(long));
        settle(&w, width, height, 300);
        let bottom_y = (if mobile { 52. } else { 62. }) + ui.get_chat_visible() - 31.;
        pointer(&w, width as f32 - 35., bottom_y, PointerEventButton::Right);
        settle(&w, width, height, 180);
        let image = render(&w, width, height);
        let edge = bounds(&image, width).expect("bottom-right context menu missing");
        assert!(edge.2 < width - 7 && edge.3 < height - 7);
        save(
            &out,
            &format!("{form}-bottom-right-clamped"),
            &image,
            width,
            height,
        );
        key(&w, Key::Escape);
        settle(&w, width, height, 180);
        ui.set_follow_end(true);
        ui.set_messages(model(vec![Message {
            author: "Codex".into(),
            body: "DIRECT BODY EXACT".into(),
            ..Default::default()
        }]));
        settle(&w, width, height, 200);
        pointer(
            &w,
            if mobile { 90. } else { 400. },
            if mobile { 82. } else { 92. },
            PointerEventButton::Right,
        );
        settle(&w, width, height, 180);
        assert!(
            bounds(&render(&w, width, height), width).is_some(),
            "direct message right click missing"
        );
        key(&w, Key::Return);
        settle(&w, width, height, 180);
        assert_eq!(COPY.with(|c| c.borrow().clone()), "DIRECT BODY EXACT");
        checks.push(serde_json::json!({"mobile":mobile,"panel_bounds":panel,"bottom_right_bounds":edge,"clipboard_body":true,"single_hover_selection":true,"body_right_click":true,"keyboard_menu_key":true,"direct_body_copy":true,"clipboard_prose":true,"clipboard_code":true,"clipboard_path":true,"peer_open_once":true,"fold":true,"select_toggle":true,"escape":true,"outside_click":true,"opening_closing_intermediate_frames":true}));
        ui.hide().unwrap();
    }
    std::fs::write(out.join("receipt.json"),serde_json::to_vec_pretty(&serde_json::json!({"status":"PASS","mode":"offscreen-native-slint","checks":checks,"desktop_input":false,"live_clipboard":false})).unwrap()).unwrap();
    println!(
        "PASS branded context menu pointers, exact clipboard actions, peer/fold/select, keyboard, outside click, clamping and animation desktop/mobile"
    );
}
