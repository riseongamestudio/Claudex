//! Desktop-only deterministic native renderer regression. No OS windows/live data.
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, WindowAdapter};
use slint::{ComponentHandle, Model, PhysicalSize, Rgb8Pixel};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
slint::include_modules!();
#[allow(dead_code)]
#[path = "../src/composer.rs"]
mod composer;
#[allow(dead_code)]
#[path = "../src/desktop_reading.rs"]
mod desktop_reading;
#[allow(dead_code)]
#[path = "../src/display.rs"]
mod display;
#[path = "../src/history_model.rs"]
mod history_model;
thread_local! {
    static CLOCK:Cell<Duration>=const {Cell::new(Duration::ZERO)};
    static WINDOW:RefCell<Option<Rc<MinimalSoftwareWindow>>>=const {RefCell::new(None)};
}
struct Offscreen;
impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        WINDOW.with(|w| *w.borrow_mut() = Some(window.clone()));
        Ok(window)
    }
    fn duration_since_start(&self) -> Duration {
        CLOCK.with(Cell::get)
    }
}
fn frames(w: &MinimalSoftwareWindow, width: u32, height: u32) {
    w.set_size(PhysicalSize::new(width, height));
    let mut buf = vec![Rgb8Pixel::default(); (width * height) as usize];
    for _ in 0..24 {
        CLOCK.with(|clock| clock.set(clock.get() + Duration::from_millis(16)));
        slint::platform::update_timers_and_animations();
        w.request_redraw();
        w.draw_if_needed(|r| {
            r.render(&mut buf, width as usize);
        });
    }
}
fn save(w: &MinimalSoftwareWindow, out: &Path, name: &str, width: u32, height: u32) {
    let mut buf = vec![Rgb8Pixel::default(); (width * height) as usize];
    w.request_redraw();
    w.draw_if_needed(|r| {
        r.render(&mut buf, width as usize);
    });
    let bytes: Vec<_> = buf.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::save_buffer(
        out.join(format!("{name}.png")),
        &bytes,
        width,
        height,
        image::ColorType::Rgb8,
    )
    .unwrap();
}
fn rows(from: i32, to: i32) -> Vec<Message> {
    (from..to).map(|n|Message {author:if n%2==0 {"Bạn"}else{"Codex"}.into(),
        time:format!("10:{n:02}").into(),
        media_label:serde_json::json!({"source_pos":n as u64 * 512,"at":format!("fixture-original-{n}")}).to_string().into(),
        body:format!("Mốc đọc {n:02} · giữ nguyên dòng này khi quay lại phiên.\n{}", "Nội dung tiếng Việt với dấu, xuống dòng và thay đổi chiều rộng để kiểm tra reflow. ".repeat(7)).into(),
        ..Default::default()}).collect()
}
fn operations(from: usize, to: usize) -> Vec<Message> {
    display::grouped((from..to).map(|n| display::message((
        "Codex".into(),
        format!("Đọc tệp {n}"),
        "action".into(),
        serde_json::json!({"id":format!("call-{n}"),"kind":"read","seconds":1.25,"status":"ok"}).to_string(),
        String::new(),
    ))))
}

// The reader keeps turning the wheel while an older page arrives: steps that
// land before the new rows are laid out must move the text like any other.
fn wheel_during_prepend(ui: &App, reading: &desktop_reading::Reading, w: &MinimalSoftwareWindow) {
    select(ui, reading, "Wheel", rows(20, 40), false);
    frames(w, 1180, 780);
    ui.set_follow_end(false);
    let wheel = |step: f32| {
        ui.set_chat_position(ui.get_chat_position() + step);
        ui.invoke_desktop_reading_scrolled();
    };
    ui.set_chat_position(-800.);
    ui.invoke_desktop_reading_scrolled();
    frames(w, 1180, 780);
    let before = reading.viewport_anchor(ui).unwrap();
    // A smooth step reports itself once, then keeps moving on its own.
    let glide = |step: f32| ui.set_chat_position(ui.get_chat_position() + step);
    glide(13.);
    reading.before_prepend(ui, 20);
    wheel(50.);
    history_model::insert_older(ui, rows(0, 20));
    reading.model_changed(ui);
    wheel(50.);
    glide(37.);
    frames(w, 1180, 780);
    let after = reading.viewport_anchor(ui).unwrap();
    assert_eq!(after.0, before.0 + 20);
    assert!(
        (after.1 - before.1 - 150.).abs() < 1.,
        "wheel steps lost while older rows arrived: {before:?} -> {after:?}"
    );
    // The anchored row grows after another silent glide: nothing jumps back.
    glide(40.);
    let model = ui.get_messages();
    let mut row = model.row_data(after.0).unwrap();
    row.body = format!("{}\nthêm một dòng\nthêm dòng nữa", row.body).into();
    model.set_row_data(after.0, row);
    let mut above = model.row_data(2).unwrap();
    above.body = format!("{}\ndòng chèn phía trên", above.body).into();
    model.set_row_data(2, above);
    reading.model_changed(ui);
    frames(w, 1180, 780);
    let grown = reading.viewport_anchor(ui).unwrap();
    assert_eq!(grown.0, after.0);
    assert!(
        (grown.1 - after.1 - 40.).abs() < 1.,
        "silent glide lost: {after:?} -> {grown:?}"
    );
}

// An older page can end in actions while the page already on screen starts
// with actions. A combined read groups both runs into a single bubble.
fn regrouped_actions(
    ui: &App,
    reading: &desktop_reading::Reading,
    w: &MinimalSoftwareWindow,
    out: &Path,
) -> serde_json::Value {
    let mut recent = operations(2, 4);
    recent.extend(rows(7, 20));
    assert_eq!(select(ui, reading, "Actions", recent, false), None);
    frames(w, 1180, 780);
    let mut older = rows(0, 6);
    older.extend(operations(0, 2));
    reading.before_prepend(ui, older.len());
    history_model::insert_older(ui, older);
    reading.model_changed(ui);
    reading.loaded(50);
    frames(w, 1180, 780);
    ui.set_follow_end(false);
    ui.set_desktop_reading_index(7);
    let (_, visible_y) = reading.viewport_anchor(ui).unwrap();
    ui.set_chat_position(ui.get_chat_position() - visible_y - 6.);
    ui.invoke_desktop_reading_scrolled();
    frames(w, 1180, 780);
    let before = reading.viewport_anchor(ui).unwrap();
    assert_eq!(before.0, 7);
    assert!((before.1 + 6.).abs() < 1.);
    save(w, out, "actions-before", 1180, 780);
    select(ui, reading, "B", rows(70, 78), false);
    frames(w, 940, 680);
    // Shift the page start and reflow the rows above the saved action.
    let mut combined = rows(40, 43);
    combined.extend(rows(0, 6));
    combined.extend(operations(0, 4));
    combined.extend(rows(7, 22));
    assert_eq!(select(ui, reading, "Actions", combined, false), Some(50));
    frames(w, 940, 680);
    save(w, out, "actions-return", 940, 680);
    let after = reading.viewport_anchor(ui);
    let result = serde_json::json!({"before":before,"after":after,"expected_index":9,"expected_y":before.1,"position":ui.get_chat_position()});
    std::fs::write(
        out.join("action-anchor.json"),
        serde_json::to_vec_pretty(&result).unwrap(),
    )
    .unwrap();
    let after = after.expect("lost reading anchor when the two action groups merged");
    assert_eq!(after.0, 9);
    assert!(
        (before.1 - after.1).abs() < 1.,
        "action header moved {before:?} -> {after:?}"
    );
    let group = ui.get_messages().row_data(after.0).unwrap();
    assert_eq!(group.actions.row_count(), 4);
    assert_eq!(group.actions.row_data(2).unwrap().id.as_str(), "call-2");
    result
}
fn select(
    ui: &App,
    reading: &desktop_reading::Reading,
    id: &str,
    messages: Vec<Message>,
    notice: bool,
) -> Option<u64> {
    let boundary = reading.select(ui, id, notice);
    ui.set_history_ready(false);
    ui.set_anchor_height(0.);
    ui.set_selected_id(id.into());
    ui.set_selected_title(format!("Phiên {id}").into());
    ui.invoke_open_draft(id.into());
    ui.set_messages(history_model::new(messages));
    reading.loaded(100);
    ui.set_history_more(true);
    ui.set_history_ready(true);
    reading.model_changed(ui);
    boundary
}
fn main() {
    let out = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| "target/review374/desktop".into());
    std::fs::create_dir_all(&out).unwrap();
    slint::platform::set_platform(Box::new(Offscreen)).unwrap();
    let ui = App::new().unwrap();
    ui.set_mobile_layout(false);
    ui.set_paired(true);
    ui.set_current_view("sessions".into());
    let reading = desktop_reading::Reading::bind(&ui);
    let _drafts = composer::bind(&ui, out.join("fixture-drafts"));
    assert_eq!(select(&ui, &reading, "A", rows(20, 40), false), None);
    ui.show().unwrap();
    let w = WINDOW.with(|w| w.borrow().clone().unwrap());
    frames(&w, 1180, 780);
    assert!(ui.get_follow_end());
    assert!(
        (ui.get_chat_position() - (ui.get_chat_visible() - ui.get_chat_height()).min(0.)).abs()
            < 1.
    );
    save(&w, &out, "first-open-tail", 1180, 780);
    ui.set_follow_end(false);
    ui.set_chat_position(-800.);
    ui.invoke_desktop_reading_scrolled();
    let before_prepend = reading.viewport_anchor(&ui).unwrap();
    reading.before_prepend(&ui, 20);
    history_model::insert_older(&ui, rows(0, 20));
    reading.model_changed(&ui);
    reading.loaded(42);
    frames(&w, 1180, 780);
    let after_prepend = reading.viewport_anchor(&ui).unwrap();
    assert_eq!(after_prepend.0, before_prepend.0 + 20);
    assert!((after_prepend.1 - before_prepend.1).abs() < 1.);
    // Move into the paged range and retain an intra-message offset.
    ui.set_chat_position(-1733.);
    ui.invoke_desktop_reading_scrolled();
    frames(&w, 1180, 780);
    reading.capture(&ui);
    let anchor = reading.viewport_anchor(&ui).unwrap();
    let position = ui.get_chat_position();
    ui.set_draft("Bản nháp A · tiếng Việt".into());
    ui.invoke_edit_draft("A".into(), ui.get_draft());
    save(&w, &out, "A-before-switch", 1180, 780);
    assert_eq!(select(&ui, &reading, "B", rows(70, 78), false), None);
    frames(&w, 1180, 780);
    ui.set_draft("Bản nháp B".into());
    ui.invoke_edit_draft("B".into(), ui.get_draft());
    save(&w, &out, "B-first-open-tail", 1180, 780);
    assert_eq!(select(&ui, &reading, "A", rows(0, 43), false), Some(42));
    frames(&w, 1180, 780);
    assert!(!ui.get_follow_end());
    assert_eq!(ui.get_draft().as_str(), "Bản nháp A · tiếng Việt");
    let restored = reading.viewport_anchor(&ui).unwrap();
    assert_eq!(anchor.0, restored.0);
    assert!(
        (anchor.1 - restored.1).abs() < 1.,
        "anchor shifted on return: {anchor:?} -> {restored:?}"
    );
    assert!((ui.get_chat_position() - position).abs() < 1.);
    save(&w, &out, "A-return-with-incoming", 1180, 780);
    let _ = ui.get_messages().push_row(rows(43, 44).pop().unwrap());
    reading.model_changed(&ui);
    frames(&w, 1180, 780);
    assert!((reading.viewport_anchor(&ui).unwrap().1 - anchor.1).abs() < 1.);
    frames(&w, 940, 680);
    let resized = reading.viewport_anchor(&ui).unwrap();
    assert!(
        (resized.1 - anchor.1).abs() < 1.,
        "resize shifted anchor: {anchor:?} -> {resized:?}"
    );
    save(&w, &out, "A-resized", 940, 680);
    assert_eq!(select(&ui, &reading, "B", rows(70, 78), false), None);
    frames(&w, 940, 680);
    assert_eq!(ui.get_draft().as_str(), "Bản nháp B");
    // Reflow while another chat is selected must restore the same viewport Y.
    frames(&w, 1180, 780);
    assert!(select(&ui, &reading, "A", rows(0, 44), false).is_some());
    frames(&w, 1180, 780);
    assert!((reading.viewport_anchor(&ui).unwrap().1 - anchor.1).abs() < 1.);
    // Explicit scroll intent wins over an asynchronously pending restoration.
    select(&ui, &reading, "B", rows(70, 78), false);
    frames(&w, 1180, 780);
    assert!(select(&ui, &reading, "A", rows(0, 44), false).is_some());
    ui.set_chat_position(-2500.);
    ui.invoke_desktop_reading_scrolled();
    frames(&w, 1180, 780);
    assert!(
        (ui.get_chat_position() + 2500.).abs() < 1.,
        "pending restore ignored user scroll"
    );
    save(&w, &out, "user-scroll-cancels-pending", 1180, 780);
    let notice_called = Rc::new(Cell::new(false));
    let called = notice_called.clone();
    let route = reading.clone();
    let weak = ui.as_weak();
    ui.on_select_session(move |id| {
        let ui = weak.upgrade().unwrap();
        assert!(ui.get_notice_tail());
        assert_eq!(
            select(&ui, &route, id.as_str(), rows(0, 44), ui.get_notice_tail()),
            None
        );
        called.set(true);
    });
    ui.invoke_reveal_notice("A".into());
    assert!(notice_called.get() && !ui.get_notice_tail());
    frames(&w, 940, 680);
    assert!(ui.get_follow_end());
    assert!(
        (ui.get_chat_position() - (ui.get_chat_visible() - ui.get_chat_height()).min(0.)).abs()
            < 1.
    );
    assert_eq!(ui.get_draft().as_str(), "Bản nháp A · tiếng Việt");
    save(&w, &out, "notification-opens-tail", 940, 680);
    wheel_during_prepend(&ui, &reading, &w);
    let regrouped = regrouped_actions(&ui, &reading, &w, &out);
    std::fs::write(out.join("offscreen-receipt.json"),serde_json::to_vec_pretty(&serde_json::json!({
        "status":"PASS","renderer":"Slint MinimalSoftwareWindow (native software)","os_window":false,
        "cases":["first-open-tail","paged-A-B-A","incoming-while-away","incoming-while-reading","resize-anchor","resize-while-away","user-scroll-cancels-pending","per-chat-drafts","explicit-notification-tail","immediate-prepend","notice-intent-reset","regrouped-action-anchor"],
        "regrouped":regrouped,
        "anchor_before":{"index":anchor.0,"viewport_y":anchor.1},"anchor_return":{"index":restored.0,"viewport_y":restored.1},"anchor_resized":{"index":resized.0,"viewport_y":resized.1}
    })).unwrap()).unwrap();
    println!(
        "PASS desktop reading/drafts/notification native offscreen: {}",
        out.display()
    );
    ui.hide().unwrap();
}
