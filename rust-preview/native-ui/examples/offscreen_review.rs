//! Deterministic fixture render; no OS window, network, preferences or live data.
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, Model, ModelRc, PhysicalSize, Rgb8Pixel, VecModel};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
slint::include_modules!();
#[allow(dead_code)]
#[path = "../src/account_list.rs"]
mod account_list;
#[path = "../src/chips.rs"]
mod chips;
#[path = "review/gallery.rs"]
mod gallery;
#[path = "../src/menus.rs"]
mod menus;
#[path = "../src/model_family.rs"]
mod model_family;
#[allow(dead_code)]
#[path = "../src/pools.rs"]
mod pools;
#[path = "../src/sift.rs"]
mod sift;
#[path = "../src/slash.rs"]
mod slash;
#[path = "../src/statistics.rs"]
mod statistics;
#[path = "review/theme.rs"]
mod theme;
#[path = "../src/when.rs"]
mod when;
const FIXTURE_NOW: i32 = 1_700_000_000;
#[path = "../src/avatar.rs"]
mod avatar;
#[allow(dead_code)]
#[path = "../src/composer.rs"]
mod composer;
#[cfg(any(windows, target_os = "macos"))]
#[path = "../src/desktop_video.rs"]
mod desktop_video;
#[allow(dead_code)]
#[path = "../src/display.rs"]
mod display;
#[allow(dead_code)]
#[path = "../src/read_state.rs"]
mod read_state;
#[path = "../src/selection.rs"]
mod selection;
#[path = "../src/session_list.rs"]
mod session_list;
fn settings_root() -> PathBuf {
    std::env::temp_dir().join("claudex-offscreen-read-fixture-unused")
}
thread_local! {
    static CLOCK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static WINDOWS: RefCell<Vec<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(Vec::new()) };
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
        (std::env::var_os("CLAUDEX_AVATAR_REVIEW").is_some()
            || std::env::var_os("CLAUDEX_STANDING_REVIEW").is_some())
        .then(|| Box::new(FixtureProxy) as _)
    }
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        WINDOWS.with(|windows| windows.borrow_mut().push(w.clone()));
        Ok(w)
    }
    fn duration_since_start(&self) -> Duration {
        CLOCK.with(Cell::get)
    }
}
fn advance(ms: u64) {
    loop {
        let event = FIXTURE_EVENTS.lock().unwrap().pop_front();
        let Some(event) = event else {
            break;
        };
        event();
    }
    CLOCK.with(|clock| clock.set(clock.get() + Duration::from_millis(ms)));
    slint::platform::update_timers_and_animations();
}
fn step_frames(w: &MinimalSoftwareWindow, width: u32, height: u32, millis: u64) {
    step_frames_by(w, width, height, millis, 15);
}
/// Only the settled picture matters to some reviews, so they take bigger steps.
fn step_frames_by(w: &MinimalSoftwareWindow, width: u32, height: u32, millis: u64, stride: u64) {
    w.set_size(PhysicalSize::new(width, height));
    let mut buf = vec![Rgb8Pixel::default(); (width * height) as usize];
    let mut left = millis;
    loop {
        w.request_redraw();
        w.draw_if_needed(|renderer| {
            renderer.render(&mut buf, width as usize);
        });
        if left == 0 {
            break;
        }
        let delta = left.min(stride);
        advance(delta);
        left -= delta;
    }
}
fn last_window() -> Rc<MinimalSoftwareWindow> {
    WINDOWS.with(|w| w.borrow().last().unwrap().clone())
}
fn save(w: &MinimalSoftwareWindow, out: &Path, name: &str, width: u32, height: u32) {
    w.set_size(PhysicalSize::new(width, height));
    w.request_redraw();
    let mut buffer = vec![Rgb8Pixel::default(); (width * height) as usize];
    assert!(w.draw_if_needed(|renderer| {
        renderer.render(&mut buffer, width as usize);
    }));
    let bytes: Vec<u8> = buffer.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::save_buffer(
        out.join(format!("{name}.png")),
        &bytes,
        width,
        height,
        image::ColorType::Rgb8,
    )
    .unwrap();
    println!(
        "{} {}x{}",
        out.join(format!("{name}.png")).display(),
        width,
        height
    );
}
fn click(w: &MinimalSoftwareWindow, x: f32, y: f32) {
    w.dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(x, y),
    });
    w.dispatch_event(WindowEvent::PointerPressed {
        position: slint::LogicalPosition::new(x, y),
        button: PointerEventButton::Left,
    });
    w.dispatch_event(WindowEvent::PointerReleased {
        position: slint::LogicalPosition::new(x, y),
        button: PointerEventButton::Left,
    });
}
fn sidebar_review(ui: &App, w: &MinimalSoftwareWindow, out: &Path) {
    let prior = (
        ui.get_sidebar_width(),
        ui.get_sidebar_right(),
        ui.get_sidebar_collapsed(),
    );
    let move_to = |x| {
        w.dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x, 390.),
        });
    };
    let drag = |from, to| {
        move_to(from);
        w.dispatch_event(WindowEvent::PointerPressed {
            position: slint::LogicalPosition::new(from, 390.),
            button: PointerEventButton::Left,
        });
        move_to(to);
        w.dispatch_event(WindowEvent::PointerReleased {
            position: slint::LogicalPosition::new(to, 390.),
            button: PointerEventButton::Left,
        });
    };
    ui.set_sidebar_collapsed(false);
    ui.set_sidebar_right(false);
    ui.set_sidebar_width(316.);
    move_to(590.);
    step_frames(w, 1180, 780, 500);
    drag(316., 436.);
    step_frames(w, 1180, 780, 90);
    save(w, out, "sidebar-left-resize-90ms", 1180, 780);
    step_frames(w, 1180, 780, 500);
    assert!((ui.get_sidebar_width() - 436.).abs() < 1.);
    save(w, out, "sidebar-left-resized", 1180, 780);
    drag(436., 900.);
    step_frames(w, 1180, 780, 500);
    assert!((ui.get_sidebar_width() - 520.).abs() < 1.);

    ui.set_sidebar_width(316.);
    ui.set_sidebar_right(true);
    move_to(590.);
    step_frames(w, 1180, 780, 500);
    drag(864., 744.);
    step_frames(w, 1180, 780, 90);
    save(w, out, "sidebar-right-resize-90ms", 1180, 780);
    step_frames(w, 1180, 780, 500);
    assert!((ui.get_sidebar_width() - 436.).abs() < 1.);
    save(w, out, "sidebar-right-resized", 1180, 780);
    drag(744., 1160.);
    step_frames(w, 1180, 780, 500);
    assert!((ui.get_sidebar_width() - 316.).abs() < 1.);

    const COMPACT: u32 = 46;
    let center = COMPACT as f32 * 0.5;
    for (right, side, hover_x) in [(false, "left", center), (true, "right", 1180. - center)] {
        ui.set_sidebar_right(right);
        ui.set_sidebar_collapsed(true);
        move_to(590.);
        step_frames(w, 1180, 780, 500);
        assert!((ui.get_effective_sidebar_width() - COMPACT as f32).abs() < 1.);
        save(w, out, &format!("sidebar-{side}-compact"), 1180, 780);
        let image = image::open(out.join(format!("sidebar-{side}-compact.png")))
            .unwrap()
            .to_rgb8();
        let origin = if right { 1180 - COMPACT } else { 0 };
        let sample = ui.get_sessions().row_data(0).unwrap();
        let (_, rgb, _) = avatar::identity(sample.id.as_str(), sample.title.as_str());
        let tint = [rgb >> 16 & 255, rgb >> 8 & 255, rgb & 255].map(|part| part as f32);
        let whole: f32 = tint.iter().sum();
        // The avatar darkens towards its foot: any shade of its own tint is it.
        let of_avatar = |pixel: [u8; 3]| {
            let shade = pixel.iter().map(|part| *part as f32).sum::<f32>() / whole;
            (0.45..=1.02).contains(&shade)
                && (0..3).all(|i| (pixel[i] as f32 - tint[i] * shade).abs() <= 2.5)
        };
        let mut min_x = COMPACT;
        let mut max_x = 0;
        let mut avatar_y = 0;
        for y in 70..730 {
            for x in 0..COMPACT {
                let pixel = image.get_pixel(origin + x, y).0;
                if of_avatar(pixel) {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    avatar_y = avatar_y.max(y);
                }
            }
        }
        assert!(max_x > min_x, "collapsed avatar pixels missing");
        assert!(
            ((min_x + max_x + 1) as f32 * 0.5 - COMPACT as f32 * 0.5).abs() <= 0.5,
            "collapsed avatar off center: {min_x}..{max_x}"
        );
        // Aim at an avatar and click at a human pace: the chat opens and the
        // rail stays folded until the pointer has left it.
        let before = ui.get_selected_id();
        ui.set_selected_id("".into());
        move_to(hover_x);
        step_frames(w, 1180, 780, 250);
        assert!((ui.get_effective_sidebar_width() - COMPACT as f32).abs() < 1.);
        click(w, hover_x, avatar_y as f32 - 8.);
        step_frames(w, 1180, 780, 900);
        assert_eq!(
            ui.get_selected_id(),
            sample.id,
            "a click on a folded avatar must open that chat"
        );
        assert!((ui.get_effective_sidebar_width() - COMPACT as f32).abs() < 1.);
        ui.set_selected_id(before);
        move_to(590.);
        step_frames(w, 1180, 780, 100);
        move_to(hover_x);
        step_frames(w, 1180, 780, 450);
        save(
            w,
            out,
            &format!("sidebar-{side}-hover-opening-90ms"),
            1180,
            780,
        );
        move_to(590.);
        step_frames(w, 1180, 780, 60);
        save(w, out, &format!("sidebar-{side}-hover-reverse"), 1180, 780);
        move_to(hover_x);
        step_frames(w, 1180, 780, 900);
        assert!((ui.get_effective_sidebar_width() - 316.).abs() < 1.);
        assert!(
            ui.get_sidebar_collapsed(),
            "hover must preserve compact preference"
        );
        save(w, out, &format!("sidebar-{side}-hover-expanded"), 1180, 780);
        let pin_x = if right { 1180. - center } else { center };
        click(w, pin_x, 37.);
        step_frames(w, 1180, 780, 350);
        assert!(!ui.get_sidebar_collapsed(), "pin must stay at {side} edge");
        click(w, pin_x, 37.);
        step_frames(w, 1180, 780, 350);
        assert!(ui.get_sidebar_collapsed());
        assert!((ui.get_effective_sidebar_width() - COMPACT as f32).abs() < 1.);
        move_to(590.);
        move_to(hover_x);
        step_frames(w, 1180, 780, 800);
        assert!((ui.get_effective_sidebar_width() - 316.).abs() < 1.);
        move_to(590.);
        step_frames(w, 1180, 780, 90);
        save(
            w,
            out,
            &format!("sidebar-{side}-hover-closing-90ms"),
            1180,
            780,
        );
        step_frames(w, 1180, 780, 500);
        assert!((ui.get_effective_sidebar_width() - COMPACT as f32).abs() < 1.);
    }
    move_to(590.);
    ui.set_sidebar_width(prior.0);
    ui.set_sidebar_right(prior.1);
    ui.set_sidebar_collapsed(prior.2);
    step_frames(w, 1180, 780, 500);
    assert_eq!(ui.get_sidebar_width(), prior.0);
    assert_eq!(ui.get_sidebar_right(), prior.1);
    assert_eq!(ui.get_sidebar_collapsed(), prior.2);
    println!(
        "PASS sidebar pointer resize, mirrored bounds, hover open/close and reversal; prior state restored"
    );
}
fn sessions() -> ModelRc<Session> {
    Rc::new(VecModel::from(vec![
        Session {
            id: "fixture-main".into(),
            title: "Claudex · Native UI".into(),
            kind: "Desktop".into(),
            control: true,
            active: true,
            since: 1699999875,
            updated: "Đang chạy".into(),
            updated_epoch: 1700000000,
            ..Default::default()
        },
        Session {
            id: "fixture-abook".into(),
            title: "ABook · giao diện Rust".into(),
            kind: "Desktop".into(),
            control: true,
            pending: true,
            updated: "Vừa xong".into(),
            updated_epoch: 1699999980,
            ..Default::default()
        },
        Session {
            id: "fixture-fish".into(),
            title: "Fish Sort · kiểm giao diện".into(),
            kind: "Desktop".into(),
            control: true,
            active: true,
            since: 1699999945,
            updated: "Đang chạy".into(),
            updated_epoch: 1699999970,
            ..Default::default()
        },
        Session {
            id: "fixture-worker".into(),
            title: "Orchid · review độc lập · giao diện Android và danh sách phiên".into(),
            kind: "Agent".into(),
            updated: "4 phút".into(),
            updated_epoch: 1699999760,
            ..Default::default()
        },
    ]))
    .into()
}
fn messages() -> ModelRc<Message> {
    Rc::new(VecModel::from(vec![
        Message {author:"Bạn".into(),body:"Giữ nguyên bố cục và kiểm tra cả trạng thái mở, đóng của từng thành phần.".into(),time:"21:40".into(), ..Default::default()},
        Message {author:"Codex".into(),body:"Tôi đã kiểm tra giao diện native ở kích thước desktop và điện thoại. Composer, danh sách phiên và vùng bấm đều dùng cùng nguồn Slint.".into(),time:"21:41".into(), ..Default::default()},
        Message {author:"Codex".into(),body:"Đang đối chiếu animation hai chiều và trạng thái cần phản hồi. Đây là dữ liệu fixture cố định, không đọc nội dung chat thật.".into(),time:"21:42".into(), ..Default::default()},
    ])).into()
}
fn app() -> App {
    let ui = App::new().unwrap();
    ui.on_avatar_for(|item, _| avatar::line(item));
    ui.set_monitor_supported(true);
    ui.set_sessions(sessions());
    ui.set_messages(messages());
    ui.set_selected_id("fixture-main".into());
    ui.set_selected_title("Claudex · Native UI".into());
    // Keep the fixture on the same user-facing path as the live picker.  The
    // transport id remains unchanged; only the rendered label is friendly.
    ui.set_model_name(display::model_label("gpt-6.3-astra").into());
    ui.set_effort_name("High".into());
    ui.set_access_now("Toàn quyền".into());
    ui.set_history_ready(true);
    ui.set_turn_active(true);
    ui.set_paired(true);
    ui.set_connection_status("Đã kết nối · fixture".into());
    pools::show(
        ui.global(),
        &pools::told(
            &serde_json::json!({"hours":1445,"week":305,"speed":389.5,"auth":8,
            "claude":{"hours":112,"week":66,"speed":31.4}}),
        ),
    );
    menus::bind(&ui);
    ui.set_goal_status("active".into());
    ui.set_draft("Kiểm tra tiếng Việt: bố cục, bàn phím và vùng bấm.".into());
    ui.on_selected_state(|rows, id| rows.iter().find(|s| s.id == id).unwrap_or_default());
    // Production binding initializes `now` from the real wall clock and starts
    // its refresh timer. Keep its callbacks, but freeze fixture wall time after
    // binding; animation time remains independently controlled by CLOCK.
    let clock_timer = session_list::bind(&ui);
    clock_timer.stop();
    ui.set_now(FIXTURE_NOW);
    assert_eq!(ui.get_now(), FIXTURE_NOW);
    let weak = ui.as_weak();
    ui.on_set_view_option(move |index, value| {
        let ui = weak.unwrap();
        let mut options = ui.get_session_options();
        if index == 1 {
            options.source = value;
        }
        ui.set_session_options(options);
    });
    let weak = ui.as_weak();
    ui.on_switch_view(move |view| {
        weak.unwrap()
            .set_current_view(session_list::view(view.as_str()).into());
    });
    let weak = ui.as_weak();
    ui.on_toggle_login_window(move || {
        let ui = weak.unwrap();
        ui.set_show_at_login(!ui.get_show_at_login());
    });
    let weak = ui.as_weak();
    ui.on_toggle_sidebar(move || {
        let ui = weak.unwrap();
        ui.set_sidebar_collapsed(!ui.get_sidebar_collapsed());
    });
    let weak = ui.as_weak();
    ui.on_select_session(move |id| {
        let ui = weak.unwrap();
        ui.set_selected_id(id);
        if ui.get_mobile_layout() {
            ui.set_sidebar_collapsed(true);
        }
    });
    ui
}

// The fixture monitor consumes the actual filtered sidebar model; it must
// never independently republish raw sessions or invent a second stats sample.
fn fixture_monitor(ui: &App) -> StatsMonitor {
    let mon = StatsMonitor::new().unwrap();
    mon.set_now(ui.get_now());
    mon.global::<Pools>()
        .set_rows(ui.global::<Pools>().get_rows());
    session_list::bind_monitor(ui, &mon);
    mon
}

fn assert_monitor_matches(ui: &App, mon: &StatsMonitor, label: &str) {
    let sidebar = ui
        .get_visible_rows()
        .iter()
        .map(|row| row.item)
        .collect::<Vec<_>>();
    let monitor = mon.get_sessions().iter().collect::<Vec<_>>();
    assert_eq!(monitor, sidebar, "monitor/sidebar full rows {label}");
    assert_eq!(mon.get_now(), ui.get_now(), "clock {label}");
    let rows = |model: ModelRc<Pool>| model.iter().collect::<Vec<_>>();
    assert_eq!(
        rows(mon.global::<Pools>().get_rows()),
        rows(ui.global::<Pools>().get_rows()),
        "balances {label}"
    );
}

#[path = "../src/history_model.rs"]
mod history_model;
fn scroll_review(out: &Path) {
    let ui = app();
    let w = last_window();
    ui.set_mobile_layout(true);
    ui.set_sidebar_collapsed(true);
    ui.set_current_view("sessions".into());
    ui.set_history_more(true);
    let action = ActionRow {
        id: "open-1".into(),
        kind: "read".into(),
        title: "Đọc tài liệu".into(),
        detail: "Nội dung mở sẵn để so vị trí khi tải lịch sử.\nDòng thứ hai.".into(),
        status: "ok".into(),
        ..Default::default()
    };
    let mut items = vec![Message {
        actions: Rc::new(VecModel::from(vec![action])).into(),
        ..Default::default()
    }];
    for i in 1..18 {
        items.push(Message {
            author: "Bạn".into(),
            body: format!("Tin nhắn {i} · nội dung cần giữ vị trí khi tải thêm.").into(),
            ..Default::default()
        });
    }
    ui.set_messages(history_model::new(items));
    ui.show().unwrap();
    step_frames(&w, 393, 852, 400);
    println!(
        "initial y={} h={} visible={}",
        ui.get_chat_position(),
        ui.get_chat_height(),
        ui.get_chat_visible()
    );
    assert!(
        (ui.get_chat_position() - (ui.get_chat_visible() - ui.get_chat_height()).min(0.)).abs()
            < 0.5,
        "session did not start at tail"
    );
    ui.set_history_ready(true);
    ui.set_follow_end(false);
    ui.set_chat_position(-3.);
    step_frames(&w, 393, 852, 200);
    save(&w, out, "top", 393, 852);
    let collapsed = ui.get_chat_height();
    click(&w, 120., 85.);
    w.dispatch_event(WindowEvent::PointerExited);
    step_frames(&w, 393, 852, 360);
    save(&w, out, "before", 393, 852);
    // A failed prepend must leave both the reader and the expanded action
    // untouched. Verify the retry uses the same viewport, without reselecting.
    let pos = ui.get_chat_position();
    let height = ui.get_chat_height();
    let retries = Rc::new(Cell::new(0));
    let observed = retries.clone();
    ui.on_chat_scrolled(move |y| {
        assert!((y - pos).abs() < 0.5);
        observed.set(observed.get() + 1);
    });
    ui.set_history_more(false);
    ui.set_older_error(true);
    step_frames(&w, 393, 852, 200);
    save(&w, out, "older-error", 393, 852);
    click(&w, 196., 80.);
    w.dispatch_event(WindowEvent::PointerExited);
    step_frames(&w, 393, 852, 200);
    assert_eq!(retries.get(), 1);
    assert!(!ui.get_older_error() && ui.get_history_more());
    assert_eq!(
        (pos, height),
        (ui.get_chat_position(), ui.get_chat_height())
    );
    ui.on_chat_scrolled(|_| {});
    println!("PASS pagination failure, one retry, unchanged scroll and expanded row");
    let mut older = Vec::new();
    for i in 1..15 {
        older.push(Message {
            author: "Codex".into(),
            body: format!("Tin cũ {i} · Đây là một hàng cao hơn.\nDòng tiếp theo.").into(),
            ..Default::default()
        });
    }
    let initial = ui.get_chat_height() + ui.get_chat_position();
    assert!(ui.get_chat_height() > collapsed, "operation did not open");
    let before_pixels = image::open(out.join("before.png")).unwrap().to_rgb8();
    history_model::insert_older(&ui, older);
    let mut tail_growth = 0.;
    for i in 0..8 {
        if i == 1 {
            let h = ui.get_chat_height();
            let _ = ui.get_messages().push_row(Message {
                author: "Codex".into(),
                body: "New tail below viewport\nSecond line".into(),
                ..Default::default()
            });
            step_frames(&w, 393, 852, 0);
            tail_growth = ui.get_chat_height() - h;
        }
        if i == 4 {
            let model = ui.get_messages();
            let mut first = model.row_data(0).unwrap();
            first.body = format!("{}\nLate wrapped layout after 64ms", first.body).into();
            model.set_row_data(0, first);
        }
        advance(16);
        save(&w, out, &format!("frame-{i}"), 393, 852);
        assert!(
            (ui.get_chat_height() + ui.get_chat_position() - initial - tail_growth).abs() < 0.5,
            "anchor moved at frame {i}"
        );
        let frame_pixels = image::open(out.join(format!("frame-{i}.png")))
            .unwrap()
            .to_rgb8();
        for y in 110..650 {
            for x in 12..370 {
                assert_eq!(
                    before_pixels.get_pixel(x, y),
                    frame_pixels.get_pixel(x, y),
                    "reader pixels moved at frame {i}, ({x},{y})"
                );
            }
        }
        println!(
            "f{i} y={} h={} anchor={}",
            ui.get_chat_position(),
            ui.get_chat_height(),
            ui.get_anchor_height()
        );
    }
    ui.hide().unwrap();

    // Drive the desktop's real thumb, keep it pressed during model growth,
    // then continue and reverse the drag. No desktop input is dispatched.
    let ui = app();
    let w = last_window();
    ui.set_mobile_layout(false);
    ui.set_sidebar_collapsed(true);
    ui.set_current_view("sessions".into());
    ui.set_messages(history_model::new(
        (0..40)
            .map(|i| Message {
                author: "Bạn".into(),
                body: format!("Desktop row {i}\nStable visible content").into(),
                ..Default::default()
            })
            .collect(),
    ));
    ui.show().unwrap();
    step_frames(&w, 1180, 780, 400);
    ui.set_history_ready(true);
    ui.set_history_more(true);
    assert!(
        (ui.get_chat_position() - (ui.get_chat_visible() - ui.get_chat_height()).min(0.)).abs()
            < 0.5
    );
    let fetched = Rc::new(Cell::new(0));
    let seen = fetched.clone();
    let weak = ui.as_weak();
    ui.on_chat_scrolled(move |y| {
        let ui = weak.upgrade().unwrap();
        if -y <= (ui.get_chat_visible() * 1.5).max(480.) && !ui.get_follow_end() {
            seen.set(seen.get() + 1);
        }
    });
    let page = ui.get_chat_visible();
    let extent = ui.get_chat_height();
    let span = page - 6.;
    let thumb = (span * page / extent).max(24.).min(span);
    let travel = span - thumb;
    let start = 62. + 3. + travel;
    let mut pointer = start + thumb * 0.5;
    w.dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(1175., pointer),
    });
    w.dispatch_event(WindowEvent::PointerPressed {
        position: slint::LogicalPosition::new(1175., pointer),
        button: PointerEventButton::Left,
    });
    pointer -= (extent - page - 250.) * travel / (extent - page);
    w.dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(1175., pointer),
    });
    step_frames(&w, 1180, 780, 160);
    assert!(fetched.get() > 0, "thumb did not prefetch before top");
    assert!(ui.get_chat_position() < -1., "prefetch waited until top");
    save(&w, out, "desktop-held-before", 1180, 780);
    let before = image::open(out.join("desktop-held-before.png"))
        .unwrap()
        .to_rgb8();
    let desktop_before_y = ui.get_chat_position();
    let desktop_before_h = ui.get_chat_height();
    history_model::insert_older(
        &ui,
        vec![Message {
            author: "Codex".into(),
            body: "Older page\nwrapped content\nthird line".into(),
            ..Default::default()
        }],
    );
    let mut desktop_tail_growth = 0.;
    for i in 0..8 {
        if i == 1 {
            let old_height = ui.get_chat_height();
            let _ = ui.get_messages().push_row(Message {
                body: "Concurrent tail append".into(),
                ..Default::default()
            });
            step_frames(&w, 1180, 780, 0);
            desktop_tail_growth = ui.get_chat_height() - old_height;
        }
        advance(16);
        save(&w, out, &format!("desktop-held-{i}"), 1180, 780);
        assert!(
            (ui.get_chat_position() - desktop_before_y + ui.get_chat_height()
                - desktop_before_h
                - desktop_tail_growth)
                .abs()
                < 0.01,
            "desktop anchor geometry changed"
        );
        let after = image::open(out.join(format!("desktop-held-{i}.png")))
            .unwrap()
            .to_rgb8();
        for y in 100..600 {
            // Exclude the author status icon (x29..42), whose animation
            // is independent of message anchoring. Validate the full text area.
            for x in 64..1150 {
                // Fractional desktop coordinates can differ by a few channel
                // levels after f32 subtraction; a shifted glyph differs far
                // more. Keep subpixel geometry independently exact below.
                for (a, b) in before
                    .get_pixel(x, y)
                    .0
                    .into_iter()
                    .zip(after.get_pixel(x, y).0)
                {
                    assert!(
                        a.abs_diff(b) <= 4,
                        "desktop held-thumb pixels changed frame {i}, ({x},{y})"
                    );
                }
            }
        }
    }
    let anchored = ui.get_chat_position();
    pointer -= 4.;
    w.dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(1175., pointer),
    });
    step_frames(&w, 1180, 780, 32);
    assert!(
        ui.get_chat_position() > anchored,
        "held thumb stopped after prepend"
    );
    let moved = ui.get_chat_position();
    pointer += 8.;
    w.dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(1175., pointer),
    });
    step_frames(&w, 1180, 780, 32);
    assert!(ui.get_chat_position() < moved, "thumb reversal failed");
    w.dispatch_event(WindowEvent::PointerReleased {
        position: slint::LogicalPosition::new(1175., pointer),
        button: PointerEventButton::Left,
    });
    ui.hide().unwrap();
    println!(
        "PASS initial tail, before-top prefetch, held thumb, concurrent tail and per-frame reader pixels"
    );
    composer_review(out);
}

fn composer_review(out: &Path) {
    use slint::platform::Key;
    let press = |win: &MinimalSoftwareWindow, key: Key, down: bool| {
        let text: slint::SharedString = key.into();
        win.dispatch_event(if down {
            WindowEvent::KeyPressed { text }
        } else {
            WindowEvent::KeyReleased { text }
        });
    };
    for mobile in [false, true] {
        let ui = app();
        let win = last_window();
        let (width, height) = if mobile { (393, 852) } else { (1180, 780) };
        ui.set_mobile_layout(mobile);
        ui.set_sidebar_collapsed(mobile);
        ui.set_turn_active(false);
        ui.on_has_message(|text| !text.trim().is_empty());
        let saved_sessions = ui.get_sessions();
        let saved_messages = ui.get_messages();
        ui.set_messages(ModelRc::default());
        let selected = ui.get_selected_id();
        let paired = ui.get_paired();
        ui.set_selected_id("".into());
        ui.set_sessions(ModelRc::default());
        ui.set_paired(true);
        ui.set_catalog_loaded(false);
        ui.set_sidebar_collapsed(!mobile);
        step_frames(&win, width, height, 250);
        assert!(ui.get_catalog_loading());
        save(
            &win,
            out,
            if mobile {
                "loading-list-phone"
            } else {
                "loading-list-desktop"
            },
            width,
            height,
        );
        ui.set_catalog_loaded(true);
        step_frames(&win, width, height, 200);
        assert!(!ui.get_catalog_loading());
        save(
            &win,
            out,
            if mobile {
                "empty-list-phone"
            } else {
                "empty-list-desktop"
            },
            width,
            height,
        );
        ui.set_messages(saved_messages);
        ui.set_sessions(saved_sessions);
        ui.set_catalog_loaded(false);
        assert!(!ui.get_catalog_loading());
        ui.set_catalog_loaded(true);
        ui.set_selected_id(selected);
        ui.set_paired(paired);
        ui.set_sidebar_collapsed(mobile);
        ui.set_draft("Kiểm tra Enter".into());
        ui.set_context_used("82.300".into());
        ui.set_context_limit("200.000".into());
        ui.set_context_ratio(0.4115);
        let activity = Message {
            body: "9 thao tác".into(),
            duration: "10.2 s".into(),
            status: "failed".into(),
            actions: Rc::new(VecModel::from(
                (0..9)
                    .map(|i| ActionRow {
                        id: i.to_string().into(),
                        title: format!("Đọc tệp {}", i + 1).into(),
                        status: if i < 3 { "failed" } else { "ok" }.into(),
                        failure: if i == 0 {
                            "Tệp không tồn tại"
                        } else {
                            ""
                        }
                        .into(),
                        detail: format!("Kết quả thao tác {}", i + 1).into(),
                        ..Default::default()
                    })
                    .collect::<Vec<_>>(),
            ))
            .into(),
            ..Default::default()
        };
        // Four still-live jobs in separate groups, not four foreground operations.
        let mut running = Vec::new();
        for (group, count) in [13, 26, 21, 7].into_iter().enumerate() {
            if group > 0 {
                running.push(Message {
                    author: "Codex".into(),
                    body: "Đang kiểm tra kết quả.".into(),
                    ..Default::default()
                });
            }
            running.push(Message {
                body: format!("{count} thao tác · Chạy lệnh").into(),
                duration: "10.7 s".into(),
                status: "running".into(),
                actions: Rc::new(VecModel::from(
                    (0..count)
                        .map(|i| ActionRow {
                            id: format!("job-{group}-{i}").into(),
                            title: "Chạy lệnh".into(),
                            status: if i == 0 { "running" } else { "ok" }.into(),
                            ..Default::default()
                        })
                        .collect::<Vec<_>>(),
                ))
                .into(),
                ..Default::default()
            });
        }
        ui.set_messages(Rc::new(VecModel::from(running)).into());
        ui.set_turn_active(true);
        step_frames(&win, width, height, 400);
        let form = if mobile { "phone" } else { "desktop" };
        for moment in [0, 1] {
            step_frames(&win, width, height, 210);
            save(
                &win,
                out,
                &format!("live-groups-{form}-{moment}"),
                width,
                height,
            );
        }
        ui.set_turn_active(false);
        let exchange = |direction: &str, body: &str, status: &str| {
            display::formatted_message((
            "Agent".into(),body.into(),"communication".into(),
            serde_json::json!({"sender":"fixture-fish","recipient":"fixture-worker","direction":direction,"status":status}).to_string(),String::new()
        ))
        };
        ui.set_messages(
            Rc::new(VecModel::from(vec![
                activity,
                exchange(
                    "outbound",
                    "Bạn xem giúp tôi phần điều hướng trên Android nhé.",
                    "submitted",
                ),
                exchange(
                    "inbound",
                    "Tôi đã kiểm tra cả lúc mở và đóng. Danh sách vẫn ở nguyên vị trí.",
                    "received",
                ),
            ]))
            .into(),
        );
        let events = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
        let sends = events.clone();
        ui.on_send_message(move |text| sends.borrow_mut().push(("send".into(), text.to_string())));
        let queues = events.clone();
        ui.on_queue_message(move |text| {
            queues.borrow_mut().push(("queue".into(), text.to_string()))
        });
        let controls = events.clone();
        ui.on_turn_action(move |action| {
            controls
                .borrow_mut()
                .push(("turn".into(), action.to_string()))
        });
        ui.show().unwrap();
        step_frames(&win, width, height, 300);
        win.dispatch_event(WindowEvent::WindowActiveChanged(true));
        if mobile {
            // Touch the real editor; mobile intentionally keeps Return as a
            // newline. This exercises shared Slint input, not an Android IME.
            click(&win, 110., height as f32 - 80.);
            press(&win, Key::Return, true);
            press(&win, Key::Return, false);
            step_frames(&win, width, height, 80);
            assert!(
                ui.get_draft().contains('\n'),
                "mobile Return must insert a newline"
            );
            assert!(
                events.borrow().is_empty(),
                "mobile Return must not send, queue or stop"
            );
        } else {
            press(&win, Key::Return, true);
            press(&win, Key::Return, false);
            assert_eq!(
                events.borrow().as_slice(),
                &[("send".into(), "Kiểm tra Enter".into())],
                "desktop Enter in newly selected conversation"
            );
            ui.set_turn_active(true);
            ui.set_draft("Enter khi đang phản hồi".into());
            press(&win, Key::Return, true);
            press(&win, Key::Return, false);
            assert_eq!(
                events.borrow().last().unwrap(),
                &("send".into(), "Enter khi đang phản hồi".into())
            );
            assert_eq!(
                events.borrow().len(),
                2,
                "active Enter must send once, never queue or stop"
            );
            let before = events.borrow().len();
            press(&win, Key::Shift, true);
            press(&win, Key::Return, true);
            press(&win, Key::Return, false);
            press(&win, Key::Shift, false);
            step_frames(&win, width, height, 80);
            assert!(
                ui.get_draft().contains('\n'),
                "Shift+Enter must insert a newline"
            );
            assert_eq!(
                events.borrow().len(),
                before,
                "Shift+Enter must not send, queue or stop"
            );
            ui.set_draft("Xếp hàng riêng bằng Ctrl Enter".into());
            press(&win, Key::Control, true);
            press(&win, Key::Return, true);
            press(&win, Key::Return, false);
            press(&win, Key::Control, false);
            assert_eq!(
                events.borrow().len(),
                before + 1,
                "Ctrl+Enter must dispatch exactly one action"
            );
            assert_eq!(
                events.borrow().last().unwrap(),
                &("queue".into(), "Xếp hàng riêng bằng Ctrl Enter".into()),
                "Ctrl+Enter must queue only"
            );
        }
        ui.set_turn_active(true);
        ui.set_draft("Gửi bằng nút khi đang phản hồi".into());
        step_frames(&win, width, height, 240);
        save(
            &win,
            out,
            if mobile {
                "mobile-exchange"
            } else {
                "desktop-exchange"
            },
            width,
            height,
        );
        let before = events.borrow().len();
        // Coordinates are in the real fixture layout, at the composer action
        // center. Use pointer events rather than invoking send callbacks.
        let action_x = width as f32 - if mobile { 40. } else { 35. };
        let action_y = height as f32 - if mobile { 36. } else { 34. };
        click(&win, action_x, action_y);
        assert_eq!(
            events.borrow().len(),
            before + 1,
            "active draft action must fire exactly once"
        );
        assert_eq!(
            events.borrow().last().unwrap(),
            &("send".into(), "Gửi bằng nút khi đang phản hồi".into()),
            "active + draft must send immediately, never stop"
        );
        ui.set_draft("".into());
        step_frames(&win, width, height, 240);
        let before = events.borrow().len();
        click(&win, action_x, action_y);
        assert_eq!(
            events.borrow().len(),
            before + 1,
            "active empty action must fire exactly once"
        );
        assert_eq!(
            events.borrow().last().unwrap(),
            &("turn".into(), "stop".into()),
            "active + empty must stop, never send or queue"
        );
        save(
            &win,
            out,
            if mobile {
                "composer-mobile-active-empty"
            } else {
                "composer-desktop-active-empty"
            },
            width,
            height,
        );
        std::fs::write(out.join(if mobile { "composer-mobile.json" } else { "composer-desktop.json" }), serde_json::to_vec_pretty(&serde_json::json!({
            "status":"PASS", "mode":"offscreen-native-slint", "mobile_layout":mobile,
            "events":&*events.borrow(), "checks": if mobile {
                vec!["return-newline-only","active-click-draft-send-only","active-click-empty-stop-only"]
            } else {
                vec!["idle-enter-send-once","active-enter-send-once","shift-enter-newline-only","ctrl-enter-queue-only","active-click-draft-send-only","active-click-empty-stop-only"]
            }, "native_ime_verified":false
        })).unwrap()).unwrap();
        // Three failures share one compact header. Inspect the first failure
        // through the same two disclosure controls as in the real chat.
        let layout = if mobile { "mobile" } else { "desktop" };
        let header = if mobile { 86. } else { 90. };
        click(&win, width as f32 - 31., header);
        step_frames(&win, width, height, 360);
        save(&win, out, &format!("{layout}-failed-group"), width, height);
        click(
            &win,
            width as f32 - 37.,
            header + if mobile { 48. } else { 36. },
        );
        step_frames(&win, width, height, 360);
        save(&win, out, &format!("{layout}-failed-detail"), width, height);
        click(&win, width as f32 - 31., header);
        step_frames(&win, width, height, 360);
        // Additional review frames use only deterministic fixture messages.
        // Open each direction with its own header so their geometry is directly
        // comparable; normal messages stay expanded without a fold control.
        ui.set_turn_active(false);
        ui.set_draft("Nhập nội dung tiếng Việt…".into());
        ui.set_now(1700000000);
        if !mobile {
            let fixture = sessions();
            let mut short = fixture.row_data(3).unwrap();
            short.title = "Faraday the 2nd".into();
            fixture.set_row_data(3, short);
            ui.set_sessions(fixture);
        }
        for direction in ["outbound", "inbound"] {
            ui.set_messages(history_model::new(vec![
                Message { time:"13:58 · 21/12".into(),..exchange(direction,"Cùng một nội dung để so sánh hai chiều.\nDòng thứ hai giữ nguyên khoảng cách.","received") },
                Message {author:"Bạn".into(),body:"Tin nhắn trực tiếp luôn hiển thị đầy đủ, không cần mở rộng.".into(),..Default::default()},
                Message {author:"Codex".into(),body:"Phản hồi trực tiếp cũng không có nút thu gọn.\nGiữ nguyên bố cục và vùng nhập liệu.".into(),..Default::default()},
            ]));
            step_frames(&win, width, height, 300);
            let header_y = if mobile { 82u32 } else { 92u32 };
            let mut screen = vec![Rgb8Pixel::default(); (width * height) as usize];
            win.request_redraw();
            assert!(win.draw_if_needed(|r| {
                r.render(&mut screen, width as usize);
            }));
            let background = if direction == "outbound" {
                theme::token("input")
            } else {
                theme::token("success-fill")
            };
            // The search field shares the outbound fill, so stay in the chat pane.
            let pane = if mobile { 0 } else { 316 };
            let edges = (pane..width)
                .filter(|x| {
                    let p = screen[(header_y * width + x) as usize];
                    (p.r, p.g, p.b) == background
                })
                .collect::<Vec<_>>();
            assert!(!edges.is_empty(), "peer header not visible");
            let toggle_x = if direction == "outbound" {
                *edges.last().unwrap() as f32 - 16.
            } else {
                edges[0] as f32 + 18.
            };
            // Find the actual painted name, exercise the surrounding inert header
            // and the independent disclosure button before following the link.
            let left = edges[0];
            let right = *edges.last().unwrap();
            let is_out = direction == "outbound";
            let name_pixels: Vec<u32> = (left + 33..right - 32)
                .filter(|x| {
                    (header_y - 7..=header_y + 7).any(|y| {
                        let p = screen[(y * width + *x) as usize];
                        if is_out {
                            p.r > 200 && p.g > 200 && p.b > 200
                        } else {
                            p.g > 150 && p.g.saturating_sub(p.r) > 60
                        }
                    })
                })
                .collect();
            assert!(!name_pixels.is_empty(), "name missing {direction}");
            let first = name_pixels[0];
            let last = *name_pixels.last().unwrap();
            let visited = Rc::new(RefCell::new(Vec::<String>::new()));
            let opened = visited.clone();
            ui.on_select_session(move |id| opened.borrow_mut().push(id.to_string()));
            // Following a name must leave the saved list filter alone.
            ui.on_set_view_option(|_, _| panic!("peer link changed the list filter"));
            let mut desktop = ui.get_session_options();
            desktop.source = 1;
            ui.set_session_options(desktop);
            for x in [
                if is_out { left + 18 } else { right - 18 },
                first - 15,
                if is_out && last + 15 < right - 42 {
                    last + 15
                } else {
                    first - 10
                },
                if is_out { right - 52 } else { left + 52 },
            ] {
                if x >= first && x <= last {
                    continue;
                }
                click(&win, x as f32, header_y as f32);
                assert!(
                    visited.borrow().is_empty(),
                    "header opened at {x} {first}..{last}"
                );
            }
            win.dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(((first + last) / 2) as f32, header_y as f32),
            });
            step_frames(&win, width, height, 240);
            save(
                &win,
                out,
                &format!("name-hover-{mobile}-{direction}"),
                width,
                height,
            );
            click(&win, toggle_x, header_y as f32);
            assert!(visited.borrow().is_empty(), "fold navigated to peer");
            click(&win, ((first + last) / 2) as f32, header_y as f32);
            assert_eq!(
                *visited.borrow(),
                vec![if is_out {
                    "fixture-worker"
                } else {
                    "fixture-fish"
                }]
            );
            println!(
                "PASS peer name only mobile={mobile} direction={direction} bounds={first}..{last}"
            );
            win.dispatch_event(WindowEvent::PointerExited);
            step_frames(&win, width, height, 300);
            save(
                &win,
                out,
                &format!(
                    "peer-{}-{direction}-expanded",
                    if mobile { "mobile" } else { "desktop" }
                ),
                width,
                height,
            );
        }
        ui.set_draft_files(
            Rc::new(VecModel::from(vec![
                DraftFile {
                    name: "Ảnh tham khảo.png".into(),
                    path: "fixture/reference.png".into(),
                    tile: MediaTile {
                        kind: "image".into(),
                        preview: slint::Image::load_from_path(
                            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/claudex.png"),
                        )
                        .unwrap(),
                        label: "Ảnh tham khảo".into(),
                        ..Default::default()
                    },
                },
                DraftFile {
                    name: "Báo cáo kiểm tra.txt".into(),
                    path: "fixture/report.txt".into(),
                    tile: MediaTile {
                        kind: "".into(),
                        label: "Báo cáo kiểm tra".into(),
                        ..Default::default()
                    },
                },
            ]))
            .into(),
        );
        step_frames(&win, width, height, 300);
        save(
            &win,
            out,
            &format!(
                "composer-{}-attachments",
                if mobile { "mobile" } else { "desktop" }
            ),
            width,
            height,
        );
        let mut questions = ui.get_sessions().iter().collect::<Vec<_>>();
        if let Some(row) = questions
            .iter_mut()
            .find(|row| row.id == ui.get_selected_id())
        {
            row.pending = true;
        }
        ui.set_sessions(Rc::new(VecModel::from(questions)).into());
        step_frames(&win, width, height, 80);
        ui.set_question_cards(
            Rc::new(VecModel::from(vec![QuestionCard {
                signature: "fixture-question".into(),
                delivery: "".into(),
                can_answer: true,
                answer_valid: true,
                items: Rc::new(VecModel::from(vec![QuestionItem {
                    id: "choice".into(),
                    title: "Bạn muốn kiểm tra nội dung nào tiếp theo?".into(),
                    header: "Lựa chọn".into(),
                    options: Rc::new(VecModel::from(vec![QuestionOption {
                        label: "Kiểm tra kết nối".into(),
                        ..Default::default()
                    }]))
                    .into(),
                    is_other: true,
                    other_selected: true,
                    answer: "Kiểm tra tiếng Việt và thao tác bàn phím".into(),
                    ..Default::default()
                }]))
                .into(),
            }]))
            .into(),
        );
        step_frames(&win, width, height, 300);
        save(
            &win,
            out,
            &format!(
                "composer-{}-question-input",
                if mobile { "mobile" } else { "desktop" }
            ),
            width,
            height,
        );
        // Enter in the field sends the answer, as the button below it does.
        let sent = Rc::new(std::cell::Cell::new(false));
        let answered = sent.clone();
        ui.on_question_submit(move |id| {
            assert_eq!(id, "fixture-question");
            answered.set(true);
        });
        let entered = (100..height - 120).rev().step_by(12).any(|y| {
            click(&win, width as f32 / 2., y as f32);
            step_frames(&win, width, height, 20);
            sent.set(false);
            press(&win, Key::Return, true);
            press(&win, Key::Return, false);
            sent.get()
        });
        assert!(entered, "Enter did not send the answer");
        let last = Rc::new(RefCell::new(String::new()));
        let received = last.clone();
        ui.on_question_edit(move |_, _, text| *received.borrow_mut() = text.to_string());
        // End navigates the viewport on macOS. Move past the short draft on every platform.
        for _ in 0..48 {
            press(&win, Key::RightArrow, true);
            press(&win, Key::RightArrow, false);
        }
        let long = format!(
            "{}HẾT CÂU TRẢ LỜI",
            " Cần kiểm tra cả phần cuối sau khi nhập tiếng Việt thật dài. ".repeat(18)
        );
        for c in long.chars() {
            win.dispatch_event(WindowEvent::KeyPressed {
                text: c.to_string().into(),
            });
            win.dispatch_event(WindowEvent::KeyReleased {
                text: c.to_string().into(),
            });
        }
        step_frames(&win, width, height, 360);
        assert!(last.borrow().ends_with(&long), "long answer lost text");
        save(&win, out, &format!("question-long-{layout}"), width, height);
        ui.set_question_cards(ModelRc::default());
        ui.set_draft_files(ModelRc::default());
        ui.set_sidebar_collapsed(false);
        let id = if mobile {
            "read-mobile"
        } else {
            "read-desktop"
        };
        ui.set_selected_id(id.into());
        ui.set_sessions(
            Rc::new(VecModel::from(vec![Session {
                id: id.into(),
                kind: "Desktop".into(),
                title: "Unread fixture".into(),
                unread: true,
                updated: "vừa xong".into(),
                ..Default::default()
            }]))
            .into(),
        );
        step_frames(&win, width, height, 300);
        save(
            &win,
            out,
            &format!("read-{}-before", if mobile { "mobile" } else { "desktop" }),
            width,
            height,
        );
        let revision = serde_json::json!({"generation":"offscreen","position":10});
        read_state::loaded(id, revision.clone());
        read_state::acknowledged(&ui, id, revision);
        assert!(!ui.get_sessions().row_data(0).unwrap().unread);
        step_frames(&win, width, height, 32);
        save(
            &win,
            out,
            &format!("read-{}-after", if mobile { "mobile" } else { "desktop" }),
            width,
            height,
        );
        let before = image::open(out.join(format!(
            "read-{}-before.png",
            if mobile { "mobile" } else { "desktop" }
        )))
        .unwrap()
        .to_rgb8();
        let after = image::open(out.join(format!(
            "read-{}-after.png",
            if mobile { "mobile" } else { "desktop" }
        )))
        .unwrap()
        .to_rgb8();
        assert_ne!(
            before, after,
            "in-place acknowledgement did not invalidate visible sidebar"
        );
        println!(
            "PASS {} immediate in-place read badge invalidation",
            if mobile { "mobile" } else { "desktop" }
        );
        println!(
            "PASS {} composer key/pointer routes",
            if mobile { "mobile-layout" } else { "desktop" }
        );
        ui.hide().unwrap();
    }
}

fn navigation_review(out: &Path) {
    let ui = app();
    let win = last_window();
    ui.set_mobile_layout(true);
    ui.set_sidebar_collapsed(false);
    ui.on_has_message(|text| !text.trim().is_empty());
    // Match Android's navigation callback, including its drawer state change.
    let weak = ui.as_weak();
    ui.on_switch_view(move |view| {
        let ui = weak.unwrap();
        ui.set_sidebar_collapsed(session_list::view(view.as_str()) != "sessions");
        ui.set_current_view(session_list::view(view.as_str()).into());
    });
    let pixels = || {
        let mut buffer = vec![Rgb8Pixel::default(); 393 * 852];
        win.request_redraw();
        assert!(win.draw_if_needed(|r| {
            r.render(&mut buffer, 393);
        }));
        buffer
    };
    let assert_home = |before: &[Rgb8Pixel], current: &[Rgb8Pixel], width: usize| {
        assert!(width > 0);
        for y in 0..852 {
            for x in 0..width {
                let a = before[y * 393 + x];
                let b = current[y * 393 + x];
                assert_eq!(
                    (a.r, a.g, a.b),
                    (b.r, b.g, b.b),
                    "Home moved/changed at {x},{y}"
                );
            }
        }
    };
    let back = || {
        let text: slint::SharedString = slint::platform::Key::Back.into();
        win.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        win.dispatch_event(WindowEvent::KeyReleased { text });
    };
    ui.show().unwrap();
    win.dispatch_event(WindowEvent::WindowActiveChanged(true));
    step_frames(&win, 393, 852, 300);
    let home = pixels();
    save(&win, out, "navigation-home", 393, 852);
    ui.invoke_select_session("fixture-main".into());
    step_frames(&win, 393, 852, 300);
    assert!(ui.get_sidebar_collapsed());
    back();
    step_frames(&win, 393, 852, 300);
    assert!(!ui.get_sidebar_collapsed());
    // A selected chat must not insert a Back button into the Home nav row.
    assert_home(&home, &pixels(), 160);
    save(&win, out, "navigation-home-after-chat-back", 393, 852);
    // The list has the menu of each of its chats, and opens none of them.
    let hold = |x: f32, y: f32, button, wait: u64, (w, h): (u32, u32)| {
        let position = slint::LogicalPosition::new(x, y);
        win.dispatch_event(WindowEvent::PointerMoved { position });
        win.dispatch_event(WindowEvent::PointerPressed { position, button });
        step_frames(&win, w, h, wait);
        win.dispatch_event(WindowEvent::PointerReleased { position, button });
        step_frames(&win, w, h, 300);
    };
    ui.global::<ApkActions>().set_mobile(true);
    let open = ui.get_selected_id();
    let row = (150..800).step_by(20).find(|y| {
        hold(150., *y as f32, PointerEventButton::Left, 100, (393, 852));
        let opened = ui.get_sidebar_collapsed();
        if opened {
            back();
            step_frames(&win, 393, 852, 300);
        }
        opened
    });
    let row = row.expect("no chat in the list") as f32;
    ui.set_selected_id(open.clone());
    step_frames(&win, 393, 852, 300);
    hold(150., row, PointerEventButton::Left, 700, (393, 852));
    assert!(ui.get_turn_menu() && !ui.get_acted_id().is_empty());
    assert!(!ui.get_sidebar_collapsed() && ui.get_selected_id() == open);
    save(&win, out, "list-menu", 393, 852);
    back();
    step_frames(&win, 393, 852, 300);
    assert!(!ui.get_turn_menu());
    // Lifting the finger was that press's own: the next tap opens the chat.
    hold(150., row, PointerEventButton::Left, 100, (393, 852));
    assert!(ui.get_sidebar_collapsed());
    back();
    step_frames(&win, 393, 852, 300);
    ui.global::<ApkActions>().set_mobile(false);
    ui.set_mobile_layout(false);
    step_frames(&win, 1100, 800, 400);
    let menu = (100..700).step_by(20).find(|y| {
        hold(110., *y as f32, PointerEventButton::Right, 30, (1100, 800));
        ui.get_turn_menu()
    });
    assert!(menu.is_some() && !ui.get_acted_id().is_empty());
    save(&win, out, "list-menu-desktop", 1100, 800);
    ui.set_turn_menu(false);
    ui.set_mobile_layout(true);
    ui.set_selected_id(open);
    step_frames(&win, 393, 852, 400);
    // Keep the same shell and pointer/back behavior as the session menu.
    let mut failed = sessions().iter().collect::<Vec<_>>();
    failed[0].compacting = true;
    ui.set_sessions(Rc::new(VecModel::from(failed.clone())).into());
    step_frames(&win, 393, 852, 300);
    save(&win, out, "compacting-list", 393, 852);
    ui.invoke_select_session("fixture-main".into());
    step_frames(&win, 393, 852, 300);
    save(&win, out, "compacting-thread", 393, 852);
    failed[0].compacting = false;
    failed[0].active = false;
    failed[0].failure = "Luồng phản hồi bị gián đoạn".into();
    ui.set_sessions(Rc::new(VecModel::from(failed)).into());
    ui.set_turn_active(false);
    ui.set_draft("".into());
    ui.invoke_select_session("fixture-main".into());
    step_frames(&win, 393, 852, 300);
    save(&win, out, "error-thread", 393, 852);
    click(&win, 366., 26.);
    step_frames(&win, 393, 852, 280);
    assert!(ui.get_turn_menu());
    save(&win, out, "inspect-menu", 393, 852);
    let weak = ui.as_weak();
    ui.on_inspect_session(move |tab| {
        let ui = weak.unwrap();
        ui.set_inspector_tab(tab);
        ui.set_inspector_open(true);
        ui.set_inspector_rows(
            Rc::new(VecModel::from(vec![InspectorRow {
                id: "fixture-agent".into(),
                title: "Orchid".into(),
                subtitle: "Kiểm tra giao diện".into(),
                meta: "10:12 · 21/12/2026".into(),
                active: true,
                failed: false,
                chat: true,
                kind: "Claude Agent".into(),
                ..Default::default()
            }]))
            .into(),
        );
    });
    ui.set_turn_menu(false);
    ui.invoke_inspect_session(0);
    step_frames(&win, 393, 852, 300);
    save(&win, out, "inspect-workers", 393, 852);
    back();
    assert!(!ui.get_inspector_open());
    // A worker opens as the chat it is, and goes back to the one it is of.
    let of = ui.get_selected_id();
    ui.invoke_inspect_session(0);
    step_frames(&win, 393, 852, 300);
    click(&win, 150., 368.);
    step_frames(&win, 393, 852, 300);
    assert!(!ui.get_inspector_open());
    assert_eq!(ui.get_worker().id, "fixture-agent");
    ui.set_selected_id("fixture-agent".into());
    step_frames(&win, 393, 852, 300);
    save(&win, out, "worker-chat", 393, 852);
    ui.set_selected_id(of);
    step_frames(&win, 393, 852, 300);
    ui.invoke_inspect_session(3);
    ui.set_inspector_seen("".into());
    ui.set_inspector_rows(Rc::new(VecModel::from(vec![InspectorRow {
        id:"fixture-process".into(),
        title:"python -X utf8 -B tools/check_release.py --verify-current-state --keep-existing-results --report-file output/verification/current-release-report.json".into(),
        subtitle:"C:/Workspace/Project".into(),
        meta:"Đang chạy".into(),active:true,..Default::default()
    }])).into());
    step_frames(&win, 393, 852, 300);
    save(&win, out, "background-command-folded", 393, 852);
    click(&win, 150., 368.);
    step_frames(&win, 393, 852, 300);
    assert_eq!(
        ui.get_inspector_seen(),
        "fixture-process",
        "task did not expand"
    );
    save(&win, out, "background-command-expanded", 393, 852);
    ui.set_mobile_layout(false);
    step_frames(&win, 1180, 780, 300);
    save(&win, out, "background-command-expanded-desktop", 1180, 780);
    ui.set_mobile_layout(true);
    step_frames(&win, 393, 852, 300);
    click(&win, 150., 368.);
    step_frames(&win, 393, 852, 300);
    assert!(ui.get_inspector_seen().is_empty(), "task did not collapse");
    back();

    ui.set_sidebar_collapsed(false);
    step_frames(&win, 393, 852, 300);
    save(&win, out, "error-list", 393, 852);
    ui.set_sessions(sessions());
    step_frames(&win, 393, 852, 300);
    let mut evidence = Vec::new();
    for (page, x) in [("accounts", 150.), ("stats", 242.), ("settings", 334.)] {
        click(&win, x, 38.);
        win.dispatch_event(WindowEvent::PointerExited);
        step_frames(&win, 393, 852, 90);
        assert_eq!(ui.get_current_view(), page);
        let opening = ui.get_mobile_page_progress();
        assert!(
            opening > 0. && opening < 1.,
            "missing intermediate opening frame"
        );
        let exposed = (((1. - opening) * 393.) as usize)
            .saturating_sub(2)
            .min(160);
        assert_home(&home, &pixels(), exposed);
        save(
            &win,
            out,
            &format!("navigation-{page}-opening-90ms"),
            393,
            852,
        );
        step_frames(&win, 393, 852, 180);
        assert!((ui.get_mobile_page_progress() - 1.).abs() < 0.001);
        save(&win, out, &format!("navigation-{page}-open"), 393, 852);
        // Exercise the visible header Back, not a direct close callback.
        click(&win, 30., 24.);
        win.dispatch_event(WindowEvent::PointerExited);
        step_frames(&win, 393, 852, 90);
        let closing = ui.get_mobile_page_progress();
        assert!(
            closing > 0. && closing < 1.,
            "missing intermediate closing frame"
        );
        assert_eq!(
            ui.get_current_view(),
            page,
            "page unmounted before close finished"
        );
        let exposed = (((1. - closing) * 393.) as usize)
            .saturating_sub(2)
            .min(160);
        assert_home(&home, &pixels(), exposed);
        save(
            &win,
            out,
            &format!("navigation-{page}-closing-90ms"),
            393,
            852,
        );
        step_frames(&win, 393, 852, 180);
        assert_eq!(ui.get_current_view(), "sessions");
        assert!(!ui.get_sidebar_collapsed());
        assert_home(&home, &pixels(), 160);
        evidence.push(serde_json::json!({"page":page,"opening_progress":opening,"closing_progress":closing,"home_pixels_unchanged":true}));
    }
    click(&win, 343., 38.);
    win.dispatch_event(WindowEvent::PointerExited);
    step_frames(&win, 393, 852, 90);
    back();
    step_frames(&win, 393, 852, 40);
    let reversing = ui.get_mobile_page_progress();
    assert!(reversing > 0. && reversing < 0.5);
    // Accounts remains exposed on the stationary Home during this reversal.
    click(&win, 150., 38.);
    win.dispatch_event(WindowEvent::PointerExited);
    step_frames(&win, 393, 852, 90);
    assert_eq!(ui.get_current_view(), "accounts");
    assert!(ui.get_mobile_page_progress() > reversing);
    save(&win, out, "navigation-reverse-retarget", 393, 852);
    step_frames(&win, 393, 852, 250);
    back();
    step_frames(&win, 393, 852, 250);
    assert_eq!(ui.get_current_view(), "sessions");
    assert_home(&home, &pixels(), 160);
    std::fs::write(
        out.join("navigation.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "status":"PASS","mode":"offscreen-native-slint","pages":evidence,
            "chat_back_home_no_back_icon":true,"reverse_retarget":true,"device_verified":false
        }))
        .unwrap(),
    )
    .unwrap();
    println!(
        "PASS mobile utility push/pop, stationary Home pixels, chat Back, interrupted reverse"
    );
    ui.invoke_switch_view("agents".into());
    assert_eq!(
        ui.get_current_view(),
        "sessions",
        "legacy route created a separate Agent tab"
    );
    let mut all: Vec<_> = sessions().iter().collect();
    all.push(Session {
        id: "fixture-cli".into(),
        kind: "CLI".into(),
        title: "CLI fixture".into(),
        ..Default::default()
    });
    ui.set_sessions(Rc::new(VecModel::from(all)).into());
    for mobile in [true, false] {
        ui.set_mobile_layout(mobile);
        ui.set_sidebar_collapsed(false);
        let (width, height) = if mobile { (393, 852) } else { (1180, 780) };
        for layout in 0..=2 {
            let mut opts = ui.get_session_options();
            opts.layout = layout;
            opts.source = 0;
            ui.set_session_options(opts);
            step_frames(&win, width, height, 300);
            assert_eq!(
                ui.invoke_filtered_sessions(
                    ui.get_sessions(),
                    "".into(),
                    ui.get_session_options(),
                    0
                )
                .row_count(),
                5
            );
            save(
                &win,
                out,
                &format!(
                    "unified-{}-layout-{layout}",
                    if mobile { "mobile" } else { "desktop" }
                ),
                width,
                height,
            );
            ui.invoke_set_view_option(1, 3);
            step_frames(&win, width, height, 300);
            let result = ui.invoke_filtered_sessions(
                ui.get_sessions(),
                "".into(),
                ui.get_session_options(),
                0,
            );
            assert_eq!(result.row_count(), 1);
            assert_eq!(result.row_data(0).unwrap().item.kind, "Agent");
        }
    }
    ui.invoke_set_view_option(1, 0);
    sidebar_review(&ui, &win, out);
    println!(
        "PASS unified Desktop/CLI/Agent default, source filters all layouts, legacy route and compact rail"
    );
    ui.hide().unwrap();
}

/// Exercise the actual Slint composer while both orders of ACK/history are
/// simulated. No app sessions, network or real messages are used.
fn delivery_review(out: &Path) {
    for (tag, w, h) in [("desk", 1080, 760), ("phone", 393, 852)] {
        let ui = app();
        let win = last_window();
        ui.set_mobile_layout(w < 600);
        ui.set_sidebar_collapsed(false);
        let sessions = vec![Session {
            id: "one-name".into(),
            title: display::agent_wire_title("Agent", "Zeno the 2nd", "Đối chiếu chuyển giao")
                .into(),
            kind: "Agent".into(),
            active: true,
            since: 1699999995,
            ..Default::default()
        }];
        ui.set_sessions(Rc::new(VecModel::from(sessions)).into());
        ui.invoke_switch_view("sessions".into());
        ui.invoke_set_view_option(1, 3);
        ui.show().unwrap();
        step_frames(&win, w, h, 500);
        save(&win, out, &format!("agent-single-name-{tag}"), w, h);
        ui.hide().unwrap();
    }
    for (tag, w, h) in [
        ("desktop", 1180, 780),
        ("mobile", 393, 852),
        ("small", 320, 568),
    ] {
        let mobile = w < 600;
        let dir = out.join(uuid::Uuid::new_v4().to_string());
        let ui = app();
        let win = last_window();
        let _writer = composer::bind(&ui, dir);
        let id = ui.get_selected_id();
        ui.set_mobile_layout(mobile);
        ui.set_sidebar_collapsed(mobile);
        ui.set_turn_active(false);
        ui.set_messages(ModelRc::new(VecModel::from(Vec::<Message>::new())));
        ui.invoke_open_draft(id.clone());
        let sessions = ui.get_sessions();
        let n = sessions.iter().position(|item| item.id == id).unwrap();
        let mut session = sessions.row_data(n).unwrap();
        session.kind = "Claude".into();
        session.control = false;
        session.reconnecting = true;
        sessions.set_row_data(n, session.clone());
        ui.on_has_message(|text| !text.trim().is_empty());
        let weak = ui.as_weak();
        let count = Rc::new(Cell::new(0));
        let calls = count.clone();
        ui.on_send_message(move |text| {
            let ui = weak.upgrade().unwrap();
            assert!(ui.invoke_begin_send(ui.get_selected_id(), text));
            calls.set(calls.get() + 1);
        });
        ui.show().unwrap();
        win.dispatch_event(WindowEvent::WindowActiveChanged(true));
        let say = "Kiểm tra gửi đúng một lần";
        let send = || {
            ui.set_draft(say.into());
            ui.invoke_edit_draft(id.clone(), say.into());
            step_frames(&win, w, h, 300);
            if mobile {
                click(&win, w as f32 - 35., h as f32 - 34.);
            } else {
                click(&win, 120., h as f32 - 81.);
                let key: slint::SharedString = slint::platform::Key::Return.into();
                win.dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
                win.dispatch_event(WindowEvent::KeyReleased { text: key });
            }
            step_frames(&win, w, h, 280);
            ui.get_outgoing_operation()
        };
        let incoming = |offset: u64| {
            let mut row = display::sent(say);
            let now = chrono::Utc::now();
            row.time = now
                .with_timezone(&chrono::Local)
                .format("%H:%M · %d/%m")
                .to_string()
                .into();
            row.media_label=serde_json::json!({"at":now.to_rfc3339(),"images":0,"files":[], "source_pos":offset}).to_string().into();
            display::arrive(&ui.get_messages(), row);
            composer::settle(&ui);
        };
        let shot = |step: &str| {
            step_frames(&win, w, h, 400);
            save(&win, out, &format!("delivery-{tag}-{step}"), w, h);
        };
        let first = send();
        shot("sending");
        assert!(
            !first.is_empty(),
            "{tag} did not accept Send while reconnecting"
        );
        assert_eq!(count.get(), 1);
        assert!(ui.get_send_error().is_empty());
        // Input may arrive while a previous write awaits confirmation.
        // Neither an old edit, a different session, nor the late receipt may
        // restore the previous text or consume the draft that follows it.
        ui.invoke_native_edited(id.clone(), "Tin đang gõ tiếp".into(), 31);
        ui.invoke_native_edited(id.clone(), "Bản cũ".into(), 30);
        ui.invoke_native_edited("other".into(), "Khác phiên".into(), 32);
        assert_eq!(
            ui.get_draft(),
            "Tin đang gõ tiếp",
            "{tag} pending text loss"
        );
        assert_eq!(ui.get_outgoing_operation(), first);
        assert_eq!(ui.get_outgoing(), say);
        assert_eq!(count.get(), 1);
        shot("next-draft");
        session.control = true;
        session.reconnecting = false;
        sessions.set_row_data(n, session);
        incoming(10);
        ui.invoke_finish_send(id.clone(), first.clone(), "late transport error".into());
        assert_eq!(ui.get_messages().row_count(), 1);
        assert!(ui.get_outgoing().is_empty() && ui.get_send_error().is_empty());
        assert_eq!(ui.get_draft(), "Tin đang gõ tiếp");
        ui.invoke_open_draft(id.clone());
        assert_eq!(
            ui.get_draft(),
            "Tin đang gõ tiếp",
            "{tag} failed to keep next draft"
        );
        shot("confirmed");
        let second = send();
        assert_ne!(first, second);
        ui.invoke_finish_send(id.clone(), first, "obsolete".into());
        assert_eq!(ui.get_outgoing_operation(), second);
        ui.invoke_finish_send(id.clone(), second, "claudex:unconfirmed:unverified".into());
        assert!(ui.get_outgoing().is_empty() && ui.get_send_error().is_empty());
        assert_eq!(ui.get_messages().row_count(), 2);
        assert_eq!(ui.get_messages().row_data(1).unwrap().status, "confirming");
        shot("checking");
        incoming(100);
        assert_eq!(ui.get_messages().row_count(), 2);
        assert!(ui.get_messages().iter().all(|m| !m.local_echo));
        let third = send();
        ui.invoke_finish_send(id.clone(), third, "Bị từ chối".into());
        assert!(!ui.get_send_error().is_empty());
        incoming(200);
        assert!(ui.get_send_error().is_empty() && ui.get_outgoing().is_empty());
        assert_eq!(ui.get_messages().row_count(), 3);
        assert_eq!(count.get(), 3);
        shot("three");
        ui.hide().unwrap();
        println!("PASS {tag} one tap, late ACK, repeated messages, stale callback, late history");
    }
}

fn reply_review(out: &Path) {
    let dir = out.join(uuid::Uuid::new_v4().to_string());
    let ui = app();
    selection::bind(&ui);
    ui.set_turn_active(false);
    let win = last_window();
    let writer = composer::bind(&ui, dir.clone());
    let id = ui.get_selected_id();
    ui.invoke_open_draft(id.clone());
    ui.show().unwrap();
    step_frames(&win, 1180, 780, 300);
    win.dispatch_event(WindowEvent::WindowActiveChanged(true));
    let body = "Nội dung riêng";
    ui.set_draft(body.into());
    ui.invoke_edit_draft(id.clone(), body.into());
    let send_keys = |s: &str| {
        win.dispatch_event(WindowEvent::KeyPressed { text: s.into() });
        win.dispatch_event(WindowEvent::KeyReleased { text: s.into() });
        step_frames(&win, 1180, 780, 40);
    };
    let paste_count = Rc::new(Cell::new(0));
    let pc = paste_count.clone();
    ui.on_paste_image(move || {
        pc.set(pc.get() + 1);
        true
    });
    let ctrl: slint::SharedString = slint::platform::Key::Control.into();
    win.dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
    send_keys("v");
    win.dispatch_event(WindowEvent::KeyReleased { text: ctrl });
    assert_eq!(paste_count.get(), 1);
    assert_eq!(ui.get_draft(), body);
    let start = slint::LogicalPosition::new(381., 159.);
    let end = slint::LogicalPosition::new(535., 159.);
    win.dispatch_event(WindowEvent::PointerPressed {
        position: start,
        button: PointerEventButton::Left,
    });
    win.dispatch_event(WindowEvent::PointerMoved { position: end });
    win.dispatch_event(WindowEvent::PointerReleased {
        position: end,
        button: PointerEventButton::Left,
    });
    step_frames(&win, 1180, 780, 180);
    save(&win, out, "reply-selection", 1180, 780);
    // The bar floats over the middle of what is selected.
    click(&win, 458., 124.);
    step_frames(&win, 1180, 780, 220);
    assert_eq!(
        ui.get_draft_replies().row_count(),
        1,
        "Selected text reply affordance must work"
    );
    assert!(
        ui.get_draft_replies()
            .row_data(0)
            .unwrap()
            .quote
            .contains("kiểm")
    );
    ui.invoke_remove_reply(0);
    step_frames(&win, 1180, 780, 190);
    let q = "📎 Chọn đoạn tiếng Việt";
    ui.invoke_add_reply(q.into(), q.len() as i32, 5);
    step_frames(&win, 1180, 780, 300);
    send_keys("Đồng ý");
    assert_eq!(ui.get_draft_replies().row_data(0).unwrap().answer, "Đồng ý");
    let q2 = "Chọn phần khác có nhiều dòng để kiểm tra toàn bộ phần trích dẫn trước khi gửi.";
    ui.invoke_add_reply(q2.into(), 0, q2.len() as i32);
    step_frames(&win, 1180, 780, 300);
    send_keys("Bổ sung");
    assert_eq!(
        ui.get_draft_replies().row_data(1).unwrap().answer,
        "Bổ sung"
    );
    assert_eq!(ui.get_draft(), body);
    save(&win, out, "reply-desktop", 1180, 780);
    ui.set_reply_index(0);
    step_frames(&win, 1180, 780, 240);
    save(&win, out, "reply-first", 1180, 780);
    ui.set_mobile_layout(true);
    ui.set_sidebar_collapsed(true);
    step_frames(&win, 360, 720, 320);
    save(&win, out, "reply-phone", 360, 720);
    let encoded = composer::wire_text(&ui, body);
    assert!(ui.invoke_begin_send(id.clone(), encoded.clone().into()));
    assert!(!ui.get_outgoing().contains("<response-annotations>"));
    assert_eq!(ui.get_outgoing_message().replies.row_count(), 2);
    step_frames(&win, 360, 720, 320);
    save(&win, out, "reply-on-its-way", 360, 720);
    ui.invoke_finish_send(id.clone(), ui.get_outgoing_operation(), "Offline".into());
    ui.set_selected_id("other".into());
    ui.invoke_open_draft("other".into());
    assert_eq!(ui.get_draft_replies().row_count(), 0);
    ui.hide().unwrap();
    drop(writer);
    let ui = app();
    let win = last_window();
    let _writer = composer::bind(&ui, dir);
    ui.invoke_open_draft(id.clone());
    ui.invoke_recover_text();
    assert_eq!(ui.get_draft(), body);
    assert_eq!(ui.get_draft_replies().row_count(), 2);
    assert_eq!(composer::wire_text(&ui, &ui.get_draft()), encoded);
    ui.show().unwrap();
    ui.set_mobile_layout(true);
    ui.set_sidebar_collapsed(true);
    assert!(ui.invoke_begin_send(id.clone(), encoded.into()));
    ui.invoke_finish_send(id, ui.get_outgoing_operation(), "".into());
    assert_eq!(ui.get_draft_replies().row_count(), 0);
    assert_eq!(
        ui.get_messages().row_data(3).unwrap().replies.row_count(),
        2
    );
    step_frames(&win, 360, 720, 340);
    save(&win, out, "reply-sent", 360, 720);
    ui.invoke_add_reply(q.into(), 5, q.len() as i32);
    ui.invoke_edit_reply(0, "A".into());
    ui.invoke_add_reply(q2.into(), 0, q2.len() as i32);
    ui.invoke_edit_reply(1, "B".into());
    step_frames(&win, 360, 720, 240);
    ui.invoke_remove_reply(0);
    step_frames(&win, 360, 720, 240);
    win.dispatch_event(WindowEvent::KeyPressed { text: "!".into() });
    win.dispatch_event(WindowEvent::KeyReleased { text: "!".into() });
    step_frames(&win, 360, 720, 150);
    assert_eq!(ui.get_reply_index(), 0);
    let active = ui.get_draft_replies().row_data(0).unwrap();
    assert!(
        active.answer.contains("B") && active.answer.contains("!") && !active.answer.contains("A"),
        "{}",
        active.answer
    );
    save(&win, out, "reply-remove-earlier", 360, 720);
    // Only a picture: never its name, not even on its way.
    ui.invoke_remove_reply(0);
    let id = ui.get_selected_id();
    ui.invoke_attach_path(id.clone(), "C:/x/anh.png".into());
    assert!(ui.invoke_begin_send(id.clone(), "".into()));
    let going = ui.get_outgoing_message();
    assert_eq!((going.body.as_str(), going.media.row_count()), ("", 1));
    ui.invoke_finish_send(id, ui.get_outgoing_operation(), "".into());
    let rows = ui.get_messages();
    let echo = rows.row_data(rows.row_count() - 1).unwrap();
    assert!(echo.local_echo && echo.media == going.media);
    // Asked for at once, a waiting message stays "on its way" until it arrives.
    let chats = ui.get_sessions();
    let at = (0..chats.row_count())
        .find(|&i| {
            chats
                .row_data(i)
                .is_some_and(|c| c.id == ui.get_selected_id())
        })
        .unwrap();
    let mut chat = chats.row_data(at).unwrap();
    chat.kind = "Claude".into();
    chats.set_row_data(at, chat);
    ui.set_turn_active(true);
    let id = ui.get_selected_id();
    assert!(ui.invoke_begin_send(id.clone(), "Dừng lại, làm cách khác".into()));
    let queued_id = ui.get_outgoing_operation().to_string();
    composer::held(
        &ui,
        &id,
        &serde_json::json!({"instance":"review","revision":1,"ids":[queued_id]}),
    );
    ui.invoke_finish_send(id.clone(), queued_id.clone().into(), "".into());
    let status = || {
        let rows = ui.get_messages();
        rows.row_data(rows.row_count() - 1).unwrap().status
    };
    assert_eq!(status(), "queued");
    step_frames(&win, 360, 720, 400);
    save(&win, out, "send-now-waiting", 360, 720);
    composer::handing(&ui, &id, true);
    assert_eq!(status(), "handed");
    ui.set_turn_active(false);
    step_frames(&win, 360, 720, 400);
    save(&win, out, "send-now-going", 360, 720);
    composer::handing(&ui, &id, false);
    assert_eq!(status(), "queued");
    composer::held(
        &ui,
        &id,
        &serde_json::json!({"instance":"review","revision":2,"ids":[]}),
    );
    composer::handing(&ui, &id, false);
    assert_eq!(status(), "");
    ui.invoke_unsent(id, queued_id.into(), "claudex:already_delivered".into());
    assert!(ui.get_draft().is_empty());
    assert!(ui.get_attachment_notice().is_empty());
    println!(
        "PASS reply pairs, UTF-8, editor input, independent draft, failed send, restart, echo"
    );
    ui.hide().unwrap();
}
#[path = "../src/history_find.rs"]
mod history_find;

#[allow(dead_code)]
#[path = "../src/questions.rs"]
mod questions;
fn standing_review(out: &Path) {
    use serde_json::json;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let ui = app();
    let win = last_window();
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    questions::bind(&ui, move |request| {
        assert_eq!(
            request["action"], "questions",
            "viewing a prose question must never submit an answer"
        );
        seen.fetch_add(1, Ordering::SeqCst);
        Ok(
            json!({"thread_id":request["thread"],"requests":[],"has_other_pending":true,
            "standing_id":"22222222-2222-4222-8222-222222222222"}),
        )
    });
    history_find::bind(&ui, |request| {
        assert_eq!(request["standing"], true);
        Ok(json!({"thread":request["thread"],"more":false,"hits":[{
            "pos":50,"who":"Codex","snippet":"Bạn muốn tiếp tục việc này theo cách nào?",
            "rows":[{"pos":50,"who":"Codex","at":"14:52 · 30/12",
                "text":"Tôi đã kiểm tra thông tin. Bạn muốn tiếp tục việc này theo cách nào? Bạn có thể trả lời ngay trong cuộc chat."}]
        }]}))
    });
    let mut rows = ui.get_sessions().iter().collect::<Vec<_>>();
    let row = rows
        .iter_mut()
        .find(|v| v.id.as_str() == "fixture-main")
        .unwrap();
    row.kind = "Claude".into();
    row.pending = true;
    row.active = false;
    ui.set_sessions(Rc::new(VecModel::from(rows)).into());
    ui.set_turn_active(false);
    ui.set_sidebar_collapsed(true);
    ui.show().unwrap();
    step_frames(&win, 1180, 780, 230);
    let draft = ui.get_draft();
    let settle = || {
        for _ in 0..75 {
            std::thread::sleep(Duration::from_millis(3));
            advance(40);
        }
    };
    settle();
    for _ in 0..5 {
        let before = calls.load(Ordering::SeqCst);
        for _ in 0..250 {
            ui.invoke_question_refresh();
            std::thread::sleep(Duration::from_millis(4));
            advance(40);
            if calls.load(Ordering::SeqCst) > before {
                break;
            }
        }
        settle();
        assert!(
            calls.load(Ordering::SeqCst) > before,
            "a fresh background question read is required"
        );
        assert!(!ui.get_find_open(), "background polling stole the chat");
    }
    save(&win, out, "standing-chat", 1180, 780);
    ui.invoke_open_standing();
    settle();
    step_frames(&win, 1180, 780, 240);
    assert!(ui.get_find_open() && ui.get_find_standing_view());
    assert_eq!(ui.get_find_selected(), 0);
    save(&win, out, "standing-question", 1180, 780);
    let key = |text: slint::SharedString| {
        win.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        win.dispatch_event(WindowEvent::KeyReleased { text });
    };
    key(slint::platform::Key::Escape.into());
    step_frames(&win, 1180, 780, 240);
    assert!(
        !ui.get_find_open(),
        "Escape should return directly to the chat"
    );
    for _ in 0..5 {
        let before = calls.load(Ordering::SeqCst);
        for _ in 0..250 {
            ui.invoke_question_refresh();
            std::thread::sleep(Duration::from_millis(4));
            advance(40);
            if calls.load(Ordering::SeqCst) > before {
                break;
            }
        }
        settle();
        assert!(
            calls.load(Ordering::SeqCst) > before,
            "a fresh background question read is required"
        );
        assert!(!ui.get_find_open(), "dismissed question reopened");
    }
    ui.invoke_open_standing();
    settle();
    step_frames(&win, 1180, 780, 240);
    click(&win, 590., 740.);
    step_frames(&win, 1180, 780, 240);
    assert!(
        !ui.get_find_open(),
        "the reply button must return to the composer"
    );
    assert_eq!(
        ui.get_draft(),
        draft,
        "viewing a question must preserve the unsent draft"
    );
    ui.set_mobile_layout(true);
    step_frames(&win, 360, 780, 320);
    ui.invoke_open_standing();
    settle();
    step_frames(&win, 360, 780, 240);
    save(&win, out, "standing-question-phone", 360, 780);
    key(slint::platform::Key::Back.into());
    step_frames(&win, 360, 780, 240);
    assert!(
        !ui.get_find_open(),
        "Android Back should return to the chat once"
    );
    for _ in 0..5 {
        let before = calls.load(Ordering::SeqCst);
        for _ in 0..250 {
            ui.invoke_question_refresh();
            std::thread::sleep(Duration::from_millis(4));
            advance(40);
            if calls.load(Ordering::SeqCst) > before {
                break;
            }
        }
        settle();
        assert!(
            calls.load(Ordering::SeqCst) > before,
            "a fresh background question read is required"
        );
        assert!(!ui.get_find_open(), "phone view reopened after Back");
    }
    ui.invoke_open_standing();
    settle();
    step_frames(&win, 360, 780, 240);
    click(&win, 180., 742.);
    step_frames(&win, 360, 780, 240);
    assert!(
        !ui.get_find_open(),
        "phone reply button must return to the composer"
    );
    assert_eq!(ui.get_draft(), draft);
    assert!(calls.load(Ordering::SeqCst) >= 15);
    println!(
        "PASS pending Claude question stays in chat, explicit open, one Back/Escape, repeated polling, reply buttons, desktop/phone, unsent draft and no answer submission"
    );
    ui.hide().unwrap();
}

fn find_review(out: &Path) {
    use serde_json::json;
    let ui = app();
    let win = last_window();
    let (delay, wait) = std::sync::mpsc::channel();
    let (started, begin) = std::sync::mpsc::channel();
    history_find::bind(&ui, move |request| {
        let q = request["query"].as_str().unwrap();
        if q == "delay" {
            started.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(8)).unwrap();
        }
        let hits: Vec<_> = if q == "missing" {
            vec![]
        } else {
            let start = request["before"].as_u64().unwrap_or(120);
            (1..=if start == 120 { 12 } else { 1 })
                .map(|i| {
                    let pos = start - i;
                    let text = format!(
                        "{q} · Tin nhắn {pos} — Tiếp tục kiểm tra kết nối khi chuyển mạng."
                    );
                    json!({"pos":pos,"who":"Bạn","at":"08:24 · 21/12","snippet":text,
                    "rows":[{"pos":pos-1,"who":"Codex","text":"Nội dung trước đó. ".repeat(65)},
                    {"pos":pos,"who":"Bạn","text":text,"at":"08:24 · 21/12"},
                    {"pos":pos+1,"who":"Codex","text":"Đã kiểm tra lại trên máy thật."}]})
                })
                .collect()
        };
        Ok(
            json!({"thread":request["thread"],"hits":hits,"more":q!="missing" && request["before"].is_null(),"before":108}),
        )
    });
    ui.show().unwrap();
    step_frames(&win, 1180, 780, 320);
    win.dispatch_event(WindowEvent::WindowActiveChanged(true));
    let original = ui.get_chat_position();
    let draft = ui.get_draft();
    let key = |text: slint::SharedString| {
        win.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        win.dispatch_event(WindowEvent::KeyReleased { text });
    };
    let ctrl: slint::SharedString = slint::platform::Key::Control.into();
    win.dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
    key("f".into());
    win.dispatch_event(WindowEvent::KeyReleased { text: ctrl });
    step_frames(&win, 1180, 780, 220);
    assert!(ui.get_find_open());
    for ch in "Kết nối".chars() {
        key(ch.to_string().into());
    }
    assert_eq!(ui.get_find_query(), "Kết nối");
    let settle = |w, h| {
        advance(240);
        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(3));
            advance(40);
            if !ui.get_find_busy() {
                break;
            }
        }
        step_frames(&win, w, h, 160);
        assert!(!ui.get_find_busy());
    };
    settle(1180, 780);
    assert_eq!(ui.get_find_hits().row_count(), 12);
    save(&win, out, "find-list", 1180, 780);
    click(&win, 540., 158.);
    step_frames(&win, 1180, 780, 160);
    assert_eq!(ui.get_find_selected(), 0);
    assert_eq!(ui.get_find_match(), 1);
    assert!(
        ui.get_find_context()
            .row_data(1)
            .unwrap()
            .snippet
            .contains("119")
    );
    save(&win, out, "find-detail", 1180, 780);
    ui.invoke_find_choose(11);
    ui.invoke_find_choose(12);
    settle(1180, 780);
    assert_eq!(ui.get_find_selected(), 12);
    assert_eq!(ui.get_find_hits().row_count(), 13);
    assert!(!ui.get_find_more());
    key(slint::platform::Key::Escape.into());
    assert_eq!(ui.get_find_selected(), -1);
    key(slint::platform::Key::Escape.into());
    step_frames(&win, 1180, 780, 230);
    assert!(!ui.get_find_open());
    assert_eq!(original, ui.get_chat_position());
    assert_eq!(draft, ui.get_draft());
    ui.set_mobile_layout(true);
    ui.set_sidebar_collapsed(true);
    step_frames(&win, 360, 720, 350);
    save(&win, out, "find-phone-header", 360, 720);
    click(&win, 224., 26.);
    step_frames(&win, 360, 720, 200);
    assert!(ui.get_find_open(), "mobile find button");
    ui.invoke_find_edited("Kết nối".into());
    settle(360, 720);
    save(&win, out, "find-phone", 360, 720);
    click(&win, 124., 144.);
    step_frames(&win, 360, 720, 180);
    assert_eq!(ui.get_find_selected(), 0);
    save(&win, out, "find-phone-context", 360, 720);
    key(slint::platform::Key::Back.into());
    assert_eq!(ui.get_find_selected(), -1);
    ui.invoke_find_edited("delay".into());
    advance(240);
    begin.recv_timeout(Duration::from_secs(2)).unwrap();
    ui.set_selected_id("fixture-abook".into());
    advance(16);
    delay.send(()).unwrap();
    step_frames(&win, 360, 720, 260);
    assert!(!ui.get_find_open());
    ui.set_find_open(true);
    ui.invoke_find_edited("missing".into());
    settle(360, 720);
    assert_eq!(ui.get_find_hits().row_count(), 0);
    assert_eq!(ui.get_find_error(), "");
    save(&win, out, "find-empty", 360, 720);
    println!(
        "PASS Ctrl+F, typing, result/context taps, 12+1 pagination, Escape/Back, original position and draft, stale thread, empty"
    );
    ui.hide().unwrap();
}

// Opt-in only: exercise the production callbacks and native decoder without an
// OS window. The sample should contain at least one second of visible video.
#[cfg(any(windows, target_os = "macos"))]
fn video_review(out: &Path, sample: PathBuf) {
    use std::time::Instant;
    let sample = sample.canonicalize().expect("existing local video sample");
    assert!(sample.is_file(), "video sample must be a regular file");
    let ui = app();
    let win = last_window();
    desktop_video::bind(&ui);
    ui.set_turn_active(false);
    ui.set_draft("".into());
    ui.show().unwrap();
    step_frames(&win, 1180, 780, 300);

    let wait = |label: &str, seconds: u64, ready: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        loop {
            #[cfg(target_os = "macos")]
            unsafe {
                #[link(name = "CoreFoundation", kind = "framework")]
                unsafe extern "C" {
                    static kCFRunLoopDefaultMode: *const std::ffi::c_void;
                    fn CFRunLoopRunInMode(
                        mode: *const std::ffi::c_void,
                        seconds: f64,
                        return_after_source: u8,
                    ) -> i32;
                }
                CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.02, 0);
            }
            #[cfg(not(target_os = "macos"))]
            std::thread::sleep(Duration::from_millis(20));
            step_frames(&win, 1180, 780, 33);
            assert_eq!(ui.get_media_viewer_error(), "", "{label}: decoder error");
            if ready() {
                break;
            }
            if Instant::now() >= deadline {
                let diagnostic = serde_json::json!({
                    "status":"FAIL", "step":label, "sample":sample,
                    "position":ui.get_media_viewer_position(),
                    "duration":ui.get_media_viewer_duration(),
                    "playing":ui.get_media_viewer_playing()
                });
                std::fs::write(out.join("video-review.json"), diagnostic.to_string()).unwrap();
                save(&win, out, "video-timeout", 1180, 780);
                panic!("{label}: bounded wait expired {diagnostic}");
            }
        }
    };
    ui.invoke_open_media("video".into(), sample.to_string_lossy().as_ref().into());
    // Opening is paused; mute before the first play action, including audio MP4s.
    ui.invoke_media_volume_changed(0.);
    assert!(ui.get_media_viewer_visible());
    assert!(
        !ui.get_media_viewer_playing(),
        "opening must never autoplay"
    );
    wait("poster", 15, &|| {
        ui.get_media_viewer_ready()
            && ui.get_media_viewer_image().size().width > 0
            && ui.get_media_viewer_duration() >= 1.
    });
    assert_eq!(ui.get_media_viewer_volume(), 0.);
    assert!(!ui.get_media_viewer_playing(), "poster remains paused");
    let poster = ui.get_media_viewer_image();
    let duration = ui.get_media_viewer_duration();
    // At 1180x780 the film may take 1132x608 from (24,40); what works it lies
    // 12px below, between 360 and 760px wide.
    let size = poster.size();
    let aspect = size.width as f32 / size.height as f32;
    let (wide, tall) = (1132f32.min(608. * aspect), 608f32.min(1132. / aspect));
    let tools = wide.clamp(360., 760.);
    let (left, top) = (590. - tools / 2., 40. + (608. + tall) / 2. + 12.);
    let (play, play_y, line_y) = (left + 32., top + 66., top + 21.);
    save(&win, out, "video-poster-paused", 1180, 780);

    // Verify pixels in the actual screenshot, rather than only an image property.
    // Clearing the image for one offscreen draw provides the identical viewer
    // chrome/overlay as a baseline; restore it before any timer is advanced.
    let rendered = image::open(out.join("video-poster-paused.png"))
        .unwrap()
        .to_rgb8();
    ui.set_media_viewer_image(Default::default());
    win.request_redraw();
    let mut blank = vec![Rgb8Pixel::default(); 1180 * 780];
    assert!(win.draw_if_needed(|renderer| {
        renderer.render(&mut blank, 1180);
    }));
    ui.set_media_viewer_image(poster.clone());
    let mut frame_pixels = 0usize;
    for y in 120..590usize {
        for x in 100..1080usize {
            let a = rendered.get_pixel(x as u32, y as u32).0;
            let b = blank[y * 1180 + x];
            if a[0].abs_diff(b.r) > 3 || a[1].abs_diff(b.g) > 3 || a[2].abs_diff(b.b) > 3 {
                frame_pixels += 1;
            }
        }
    }
    assert!(
        frame_pixels > 128,
        "screenshot must contain decoded video pixels"
    );

    click(&win, play, play_y);
    wait("play click", 4, &|| ui.get_media_viewer_playing());
    let start = ui.get_media_viewer_position();
    wait("playback advances", 4, &|| {
        ui.get_media_viewer_position() > start + 0.08
    });
    save(&win, out, "video-playing", 1180, 780);
    click(&win, play, play_y);
    wait("pause click", 4, &|| !ui.get_media_viewer_playing());
    let paused = ui.get_media_viewer_position();
    std::thread::sleep(Duration::from_millis(180));
    step_frames(&win, 1180, 780, 66);
    assert!((ui.get_media_viewer_position() - paused).abs() < 0.1);

    // The OS decoder advances while the software renderer writes the PNG.
    // Choose the far quarter so a successful seek cannot land at the pause point.
    let paused_frame = ui.get_media_viewer_image();
    let (target, x) = if paused > duration * 0.5 {
        (0.25, left + 10. + (tools - 20.) * 0.25)
    } else {
        (0.75, left + 10. + (tools - 20.) * 0.75)
    };
    eprintln!("timeline paused={paused} duration={duration} target={target} x={x}");
    click(&win, x, line_y);
    wait("timeline seek click", 4, &|| {
        (ui.get_media_viewer_position() - paused).abs() > 0.15
            && (ui.get_media_viewer_position() / duration - target).abs() < 0.05
            && ui.get_media_viewer_image() != paused_frame
    });
    assert!(!ui.get_media_viewer_playing(), "seek must preserve pause");
    save(&win, out, "video-seek-paused", 1180, 780);
    let sought = ui.get_media_viewer_position();
    click(&win, 1150., 30.);
    assert!(
        !ui.get_media_viewer_visible(),
        "close button must close viewer"
    );
    step_frames(&win, 1180, 780, 250);
    assert_eq!(ui.get_media_viewer_image().size().width, 0);
    assert!(!ui.get_media_viewer_playing());

    // Populate a real attachment tile with the decoder's poster, not a synthetic
    // icon or a generated image, and retain it after the viewer is closed.
    ui.set_messages(
        Rc::new(VecModel::from(vec![Message {
            author: "Codex".into(),
            media: Rc::new(VecModel::from(vec![MediaTile {
                kind: "video".into(),
                ref_id: sample.to_string_lossy().as_ref().into(),
                preview: poster,
                label: "Native MP4 sample".into(),
            }]))
            .into(),
            ..Default::default()
        }]))
        .into(),
    );
    step_frames(&win, 1180, 780, 250);
    save(&win, out, "video-thumbnail", 1180, 780);
    ui.set_mobile_layout(true);
    ui.set_sidebar_collapsed(true);
    step_frames(&win, 393, 852, 300);
    save(&win, out, "video-thumbnail-phone", 393, 852);
    std::fs::write(
        out.join("video-review.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "status":"PASS", "sample":sample, "duration":duration,
            "poster_size":[ui.get_messages().row_data(0).unwrap().media.row_data(0).unwrap().preview.size().width,
                ui.get_messages().row_data(0).unwrap().media.row_data(0).unwrap().preview.size().height],
            "screenshot_frame_pixels":frame_pixels, "muted":true,
            "paused_position":paused, "seek_position":sought,
            "seek_fraction":target, "fresh_decoded_frame":true,
            "steps":["open-paused","decoded-poster-pixels","click-play","position-advances",
                "click-pause","paused-position-stable","click-seek","click-close","poster-thumbnail"],
            "os_window":false
        }))
        .unwrap(),
    )
    .unwrap();
    println!("PASS native video poster, muted playback, pause, seek, close and thumbnail");
    ui.hide().unwrap();
}

fn avatar_review(out: &Path) {
    let base = out.join(format!("private-avatar-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&base).unwrap();
    let source = base.join("fixture-avatar.png");
    let mut image = image::RgbaImage::new(192, 192);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        // Clear in the middle, where the letters would show through.
        *pixel = if x.abs_diff(96) < 50 && y.abs_diff(96) < 50 {
            image::Rgba([0, 0, 0, 0])
        } else if (x < 96) == (y < 96) {
            image::Rgba([19, 221, 241, 255])
        } else {
            image::Rgba([232, 31, 181, 255])
        };
    }
    image.save(&source).unwrap();
    let read_pixels = |win: &MinimalSoftwareWindow, width: u32, height: u32| {
        let mut pixels = vec![Rgb8Pixel::default(); (width * height) as usize];
        win.request_redraw();
        assert!(win.draw_if_needed(|r| {
            r.render(&mut pixels, width as usize);
        }));
        pixels
    };
    let custom_pixels = |pixels: &[Rgb8Pixel]| {
        pixels
            .iter()
            .filter(|p| {
                (p.r == 19 && p.g == 221 && p.b == 241) || (p.r == 232 && p.g == 31 && p.b == 181)
            })
            .count()
    };
    let wait_saved = |ui: &App, win: &MinimalSoftwareWindow| {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while ui.get_avatar_busy() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            step_frames(win, 1180, 780, 30);
        }
        assert!(!ui.get_avatar_busy(), "avatar worker did not settle");
        assert!(
            ui.get_avatar_error().is_empty(),
            "avatar save failed: {}",
            ui.get_avatar_error()
        );
    };
    let ui = app();
    let win = last_window();
    let selected = ui.get_selected_id();
    let changes = Rc::new(Cell::new(0));
    let changed = changes.clone();
    avatar::bind(&ui, base.clone(), move |_| changed.set(changed.get() + 1));
    let weak = ui.as_weak();
    let chosen = source.clone();
    ui.on_choose_avatar(move || {
        avatar::save(&weak.unwrap(), selected.to_string(), Some(chosen.clone()))
    });
    ui.show().unwrap();
    win.dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_turn_menu(true);
    step_frames(&win, 1180, 780, 300);
    save(&win, out, "avatar-default-menu", 1180, 780);
    click(&win, 950., 424.);
    wait_saved(&ui, &win);
    let session = ui.get_sessions().row_data(0).unwrap();
    assert_eq!(
        ui.invoke_avatar_for(session.clone(), ui.get_avatar_revision())
            .photo
            .size()
            .width,
        192
    );
    assert_eq!(
        changes.get(),
        1,
        "choose-avatar pointer did not save exactly once"
    );
    step_frames(&win, 1180, 780, 200);
    assert!(
        custom_pixels(&read_pixels(&win, 1180, 780)) > 100,
        "custom image absent from menu"
    );
    save(&win, out, "avatar-custom-menu", 1180, 780);
    ui.set_turn_menu(false);
    step_frames(&win, 1180, 780, 240);
    assert!(
        custom_pixels(&read_pixels(&win, 1180, 780)) > 300,
        "custom image absent from sidebar"
    );
    save(&win, out, "avatar-custom-sidebar", 1180, 780);
    ui.hide().unwrap();

    // Reload real avatar storage through a fresh App and a fresh Photos cache.
    let ui = app();
    let win = last_window();
    avatar::bind(&ui, base.clone(), |_| {});
    assert_eq!(
        ui.invoke_avatar_for(session.clone(), 0).photo.size().width,
        192
    );
    ui.show().unwrap();
    step_frames(&win, 1180, 780, 240);
    save(&win, out, "avatar-custom-reopened", 1180, 780);
    let raw = "[Bản Android](/C:/Build%20QA/Claudex%20review.apk)\n`/Users/fixture/My Builds/Claudex-mac.apk`\nhttps://cdn.example.invalid/Claudex.apk?download=1";
    let message = display::message_with_media(
        (
            "Codex".into(),
            raw.into(),
            "".into(),
            "".into(),
            "10:45".into(),
        ),
        vec![],
    );
    let expected = vec![
        "C:/Build QA/Claudex review.apk",
        "/Users/fixture/My Builds/Claudex-mac.apk",
        "https://cdn.example.invalid/Claudex.apk?download=1",
    ];
    assert_eq!(
        message
            .apks
            .iter()
            .map(|a| a.path.to_string())
            .collect::<Vec<_>>(),
        expected
    );
    assert!(
        display::message_with_media(
            ("Bạn".into(), raw.into(), "".into(), "".into(), "".into()),
            vec![]
        )
        .apks
        .row_count()
            == 0,
        "user text became an APK action"
    );
    ui.set_messages(Rc::new(VecModel::from(vec![message])).into());
    ui.set_draft("".into());
    ui.set_turn_active(false);
    let activations = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
    let seen = activations.clone();
    ui.global::<ApkActions>().on_activate(move |thread, path| {
        seen.borrow_mut()
            .push((thread.to_string(), path.to_string()))
    });
    for mobile in [false, true] {
        ui.set_mobile_layout(mobile);
        ui.set_sidebar_collapsed(mobile);
        ui.global::<ApkActions>().set_mobile(mobile);
        let (width, height, x) = if mobile {
            (393, 852, 300usize)
        } else {
            (1180, 780, 600usize)
        };
        step_frames(&win, width, height, 300);
        let pixels = read_pixels(&win, width, height);
        let mut bands = Vec::new();
        let mut start = None;
        for y in 52..height as usize - 120 {
            let p = pixels[y * width as usize + x];
            let background = (p.r, p.g, p.b) == theme::token("elevated");
            if background {
                start.get_or_insert(y);
            } else if let Some(first) = start.take()
                && y - first >= 40
            {
                bands.push((first, y));
            }
        }
        assert_eq!(
            bands.len(),
            3,
            "expected exactly three rendered APK hit regions: {bands:?}"
        );
        let prefix = if mobile { "apk-mobile" } else { "apk-desktop" };
        save(&win, out, prefix, width, height);
        for (index, (top, bottom)) in bands.iter().enumerate() {
            let before = activations.borrow().len();
            click(&win, x as f32, ((top + bottom) / 2) as f32);
            assert_eq!(
                activations.borrow().len(),
                before + 1,
                "APK pointer missed or double-activated"
            );
            assert_eq!(
                activations.borrow().last().unwrap(),
                &("fixture-main".into(), expected[index].into()),
                "wrong thread/path from APK control"
            );
        }
        if !mobile {
            // Pointer activation does not own native keyboard focus. Tab until
            // the APK group gets its visible accent focus ring, then use Return.
            win.dispatch_event(WindowEvent::PointerExited);
            step_frames(&win, width, height, 240);
            let mut focused = false;
            for _ in 0..96 {
                let text: slint::SharedString = slint::platform::Key::Tab.into();
                win.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                win.dispatch_event(WindowEvent::KeyReleased { text });
                step_frames(&win, width, height, 20);
                let current = read_pixels(&win, width, height);
                let changed = current
                    .iter()
                    .enumerate()
                    .filter(|(i, a)| {
                        let y = i / width as usize;
                        let x = i % width as usize;
                        bands
                            .iter()
                            .any(|(top, bottom)| y.abs_diff(*top) <= 2 || y.abs_diff(*bottom) <= 2)
                            && x > 390
                            && x < 1050
                            && a.r == 238
                            && a.g == 143
                            && a.b == 86
                    })
                    .count();
                if changed > 20 {
                    focused = true;
                    save(&win, out, "apk-desktop-keyboard-focus", width, height);
                    break;
                }
            }
            assert!(focused, "APK keyboard focus ring was not visible");
            let before = activations.borrow().len();
            let text: slint::SharedString = slint::platform::Key::Return.into();
            win.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            win.dispatch_event(WindowEvent::KeyReleased { text });
            assert_eq!(
                activations.borrow().len(),
                before + 1,
                "Return did not activate focused APK"
            );
            assert!(expected.contains(&activations.borrow().last().unwrap().1.as_str()));
        }
    }
    ui.set_mobile_layout(false);
    ui.set_sidebar_collapsed(false);
    ui.set_turn_menu(true);
    step_frames(&win, 1180, 780, 280);
    click(&win, 950., 424.);
    wait_saved(&ui, &win);
    assert_eq!(
        ui.invoke_avatar_for(session.clone(), ui.get_avatar_revision())
            .photo
            .size()
            .width,
        0,
        "reset did not clear photo"
    );
    ui.hide().unwrap();
    let reset = app();
    avatar::bind(&reset, base.clone(), |_| {});
    assert_eq!(
        reset.invoke_avatar_for(session, 0).photo.size().width,
        0,
        "reset did not survive reopen"
    );
    std::fs::write(out.join("receipt.json"),serde_json::to_vec_pretty(&serde_json::json!({
        "status":"PASS","mode":"offscreen-native-slint","private_storage":base,
        "checks":["choose-pointer-save","custom-menu-pixels","custom-sidebar-pixels","reopen-readback","markdown-and-absolute-and-https-apk","user-text-no-action","desktop-and-mobile-three-pointer-targets","keyboard-focus-and-return","reset-pointer","reset-reopen"],
        "apk_activations":&*activations.borrow(),"native_ime_verified":false,"device_used":false
    })).unwrap()).unwrap();
    println!("PASS avatar save/menu/sidebar/reopen/reset and exact APK pointer/keyboard routes");
}

fn monitor_filter_review(out: &Path) {
    let ui = app();
    let w = last_window();
    let mon = fixture_monitor(&ui);
    let mw = last_window();
    mon.set_surface_color(slint::Color::from_argb_u8(51, 33, 24, 16));
    ui.show().unwrap();
    mon.show().unwrap();
    let mut rows: Vec<_> = sessions().iter().collect();
    rows.push(Session {
        id: "fixture-cli".into(),
        title: "Local CLI".into(),
        kind: "CLI".into(),
        unread: true,
        updated_epoch: 1699999888,
        ..Default::default()
    });
    let rows = Rc::new(VecModel::from(rows));
    ui.set_sessions(rows.clone().into());
    let check = |label: &str, ids: &[&str]| {
        step_frames(&mw, 360, 336, 90);
        assert_monitor_matches(&ui, &mon, label);
        let actual = mon
            .get_sessions()
            .iter()
            .map(|r| r.id.to_string())
            .collect::<Vec<_>>();
        assert_eq!(actual, ids, "monitor {label}");
        let reference = ui
            .get_visible_rows()
            .iter()
            .map(|r| r.item.id.to_string())
            .collect::<Vec<_>>();
        assert_eq!(actual, reference, "sidebar {label}");
        println!("PASS {label}: {actual:?}");
    };
    step_frames(&w, 1180, 780, 240);
    check(
        "all",
        &[
            "fixture-abook",
            "fixture-fish",
            "fixture-main",
            "fixture-cli",
            "fixture-worker",
        ],
    );
    save(&mw, out, "monitor-all", 360, 336);
    save(&w, out, "sidebar-all", 1180, 780);
    for (source, ids) in [
        (1, vec!["fixture-abook", "fixture-fish", "fixture-main"]),
        (2, vec!["fixture-cli"]),
        (3, vec!["fixture-worker"]),
    ] {
        ui.set_session_options(ViewOptions {
            source,
            ..Default::default()
        });
        check("source", &ids);
    }
    ui.set_query("orchid".into());
    check("search", &["fixture-worker"]);
    step_frames(&w, 1180, 780, 300);
    save(&mw, out, "monitor-agent", 360, 336);
    save(&w, out, "sidebar-agent", 1180, 780);
    ui.set_query("absent".into());
    check("empty", &[]);
    ui.set_query("".into());
    ui.set_session_options(ViewOptions {
        status: 1,
        order: 1,
        reverse: true,
        sections: true,
        ..Default::default()
    });
    check(
        "active sorted reverse group",
        &["fixture-fish", "fixture-main"],
    );
    ui.set_sidebar_collapsed(true);
    ui.set_session_options(ViewOptions {
        status: 6,
        ..Default::default()
    });
    check("unread collapsed", &["fixture-cli"]);
    ui.hide().unwrap();
    let mut item = rows.row_data(4).unwrap();
    item.unread = false;
    rows.set_row_data(4, item);
    check("read acknowledgement, hidden", &[]);
    let mut items: Vec<_> = rows.iter().collect();
    items[3].unread = true;
    ui.set_sessions(Rc::new(VecModel::from(items)).into());
    check("full refresh, hidden", &["fixture-worker"]);
    mon.hide().unwrap();
    std::fs::write(
        out.join("monitor-filter-pass.txt"),
        "PASS full-row order/values, clock/stats/auth parity; source/status/query/order/reverse/group/empty/hidden read/refresh",
    )
    .unwrap();
}
#[cfg(any(windows, target_os = "macos"))]
fn review_photos(out: &Path, path: &Path) {
    let source = image::open(path).unwrap();
    let ui = app();
    let win = last_window();
    ui.set_turn_active(false);
    ui.set_draft("".into());
    ui.set_sidebar_collapsed(true);
    ui.show().unwrap();
    let reload = Rc::new(Cell::new(0usize));
    let copy = reload.clone();
    ui.on_refresh_tiles(move |echo| {
        if !echo {
            copy.set(copy.get() + 1);
        }
    });
    let opened = Rc::new(Cell::new(0usize));
    let seen = opened.clone();
    ui.on_open_media(move |kind, id| {
        assert_eq!(kind, "image");
        assert_eq!(id, "fixture-reference");
        seen.set(seen.get() + 1);
    });
    for dpi in [96u32, 134, 144, 192] {
        let scale = dpi as f32 / 96.;
        let (w, h) = (
            (1060. * scale).round() as u32,
            (710. * scale).round() as u32,
        );
        win.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
        });
        step_frames(&win, w, h, 60);
        let edge = desktop_video::tiles::physical_edge(186, ui.window().scale_factor());
        for mode in ["before", "after"] {
            let pixels = if mode == "before" {
                source.thumbnail(360, 360).into_rgba8()
            } else {
                desktop_video::tiles::square(&source.to_rgba8(), edge)
            };
            let media = Rc::new(VecModel::from(vec![MediaTile {
                kind: "image".into(),
                ref_id: "fixture-reference".into(),
                label: "Ảnh".into(),
                preview: desktop_video::rgba(pixels),
            }]));
            ui.set_messages(
                Rc::new(VecModel::from(vec![Message {
                    author: "Bạn".into(),
                    body: "Ảnh đính kèm".into(),
                    media: media.into(),
                    ..Default::default()
                }]))
                .into(),
            );
            step_frames(&win, w, h, 240);
            let name = format!("thumb-{dpi}-{mode}");
            save(&win, out, &name, w, h);
            let pixels = image::open(out.join(format!("{name}.png")))
                .unwrap()
                .into_rgb8();
            let white: Vec<_> = pixels
                .enumerate_pixels()
                .filter(|(_, _, p)| {
                    p.0 == [249, 249, 249] || (p[0] > 242 && p[1] > 242 && p[2] > 242)
                })
                .map(|(x, y, _)| (x, y))
                .collect();
            if white.len() > 800 {
                let at = white[white.len() / 2];
                let n = opened.get();
                click(&win, at.0 as f32 / scale, at.1 as f32 / scale);
                assert_eq!(opened.get(), n + 1);
            }
            println!(
                "Rendered dpi={dpi} scale={} edge={edge} mode={mode}",
                ui.window().scale_factor()
            );
        }
    }
    assert!(reload.get() >= 3, "DPI changes must invalidate preview");
    println!(
        "PASS {} media openings, {} scale refreshes",
        opened.get(),
        reload.get()
    );
}

fn main() {
    let out = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target/offscreen-review"));
    std::fs::create_dir_all(&out).unwrap();
    let modes = [
        "CLAUDEX_PHOTO_REVIEW",
        "CLAUDEX_VIDEO_SAMPLE",
        "CLAUDEX_MONITOR_FILTER_REVIEW",
        "CLAUDEX_FIND_REVIEW",
        "CLAUDEX_STANDING_REVIEW",
        "CLAUDEX_REPLY_REVIEW",
        "CLAUDEX_DELIVERY_REVIEW",
        "CLAUDEX_SCROLL_REVIEW",
        "CLAUDEX_COMPOSER_REVIEW",
        "CLAUDEX_NAVIGATION_REVIEW",
        "CLAUDEX_AVATAR_REVIEW",
    ]
    .into_iter()
    .filter(|key| std::env::var_os(key).is_some())
    .collect::<Vec<_>>();
    assert!(modes.len() <= 1, "Conflicting review modes: {modes:?}");
    slint::platform::set_platform(Box::new(Offscreen)).unwrap();
    #[cfg(any(windows, target_os = "macos"))]
    if std::env::var_os("CLAUDEX_GALLERY_REVIEW").is_some() {
        return gallery::run(&out);
    }
    if let Some(path) = std::env::var_os("CLAUDEX_PHOTO_REVIEW") {
        return review_photos(&out, Path::new(&path));
    }
    if std::env::var_os("CLAUDEX_MONITOR_FILTER_REVIEW").is_some() {
        return monitor_filter_review(&out);
    }
    if std::env::var_os("CLAUDEX_AVATAR_REVIEW").is_some() {
        return avatar_review(&out);
    }
    if let Some(sample) = std::env::var_os("CLAUDEX_VIDEO_SAMPLE") {
        #[cfg(any(windows, target_os = "macos"))]
        return video_review(&out, sample.into());
        #[cfg(not(any(windows, target_os = "macos")))]
        panic!("native video review is supported on Windows/macOS only: {sample:?}");
    }
    if std::env::var_os("CLAUDEX_STANDING_REVIEW").is_some() {
        return standing_review(&out);
    }
    if std::env::var_os("CLAUDEX_FIND_REVIEW").is_some() {
        return find_review(&out);
    }
    if std::env::var_os("CLAUDEX_DELIVERY_REVIEW").is_some() {
        return delivery_review(&out);
    }
    if std::env::var_os("CLAUDEX_REPLY_REVIEW").is_some() {
        return reply_review(&out);
    }
    if std::env::var_os("CLAUDEX_NAVIGATION_REVIEW").is_some() {
        return navigation_review(&out);
    }
    if std::env::var_os("CLAUDEX_COMPOSER_REVIEW").is_some() {
        return composer_review(&out);
    }
    if std::env::var_os("CLAUDEX_SCROLL_REVIEW").is_some() {
        return scroll_review(&out);
    }
    let ui = app();
    let w = last_window();
    let mon = fixture_monitor(&ui);
    let mw = last_window();
    mon.show().unwrap();
    advance(1000);
    assert_monitor_matches(&ui, &mon, "default monitor");
    assert_eq!(
        mon.get_sessions()
            .iter()
            .map(|row| row.id.to_string())
            .collect::<Vec<_>>(),
        [
            "fixture-abook",
            "fixture-fish",
            "fixture-main",
            "fixture-worker"
        ]
    );
    println!(
        "PASS default monitor/sidebar full-row order, values, fixed clock and shared stats/auth"
    );
    save(&mw, &out, "monitor-min", 320, 266);
    save(&mw, &out, "monitor-small", 360, 336);
    click(&mw, 272.0, 24.0);
    step_frames(&mw, 360, 450, 90);
    save(&mw, &out, "monitor-opening-90ms", 360, 450);
    advance(300);
    save(&mw, &out, "monitor-expanded", 360, 450);
    save(&mw, &out, "monitor-expanded-min", 320, 380);
    click(&mw, 232., 24.);
    step_frames(&mw, 320, 380, 90);
    save(&mw, &out, "monitor-closing", 320, 380);
    mon.set_monitor_input(false);
    mon.set_bar_shown(false);
    advance(300);
    save(&mw, &out, "monitor-click-through-ui", 320, 232);
    mon.hide().unwrap();
    ui.show().unwrap();
    advance(1000);
    sidebar_review(&ui, &w, &out);
    save(&w, &out, "desktop-narrow-chat", 784, 620);
    save(&w, &out, "desktop-chat", 1180, 780);
    assert_monitor_matches(&ui, &mon, "default sidebar images");
    click(&w, 280., 35.);
    step_frames(&w, 1180, 780, 45);
    save(&w, &out, "page-exit", 1180, 780);
    click(&w, 74., 35.);
    step_frames(&w, 1180, 780, 210);
    assert_eq!(ui.get_current_view().as_str(), "sessions");
    click(&w, 280., 35.);
    step_frames(&w, 1180, 780, 145);
    save(&w, &out, "page-enter", 1180, 780);
    step_frames(&w, 1180, 780, 200);
    save(&w, &out, "desktop-settings", 1180, 780);
    assert_eq!(ui.get_current_view().as_str(), "settings");
    let before = ui.get_show_at_login();
    // The preferences column is centered and capped at 660 logical pixels.
    click(&w, 515., 193.);
    assert_ne!(ui.get_show_at_login(), before, "label click must toggle");
    ui.set_current_view("sessions".into());
    ui.set_mobile_layout(true);
    ui.set_sidebar_collapsed(true);
    step_frames(&w, 393, 852, 500);
    save(&w, &out, "mobile-paired-chat", 393, 852);
    save(&w, &out, "rotate", 852, 393);
    advance(300);
    save(&w, &out, "mobile-landscape-chat", 852, 393);
    save(&w, &out, "return-portrait", 393, 852);
    advance(300);
    ui.set_sidebar_collapsed(false);
    step_frames(&w, 393, 852, 90);
    save(&w, &out, "mobile-drawer-opening-90ms", 393, 852);
    ui.set_sidebar_collapsed(true);
    step_frames(&w, 393, 852, 70);
    save(&w, &out, "mobile-drawer-reverse", 393, 852);
    ui.set_sidebar_collapsed(false);
    step_frames(&w, 393, 852, 500);
    save(&w, &out, "mobile-paired-sessions", 393, 852);
    let mut agents: Vec<_> = sessions().iter().collect();
    agents.push(Session {
        id: "short".into(),
        title: "Kiểm tra thông báo".into(),
        kind: "Agent".into(),
        active: true,
        since: 1699999995,
        ..Default::default()
    });
    ui.set_sessions(Rc::new(VecModel::from(agents)).into());
    ui.invoke_switch_view("sessions".into());
    ui.invoke_set_view_option(1, 3);
    step_frames(&w, 320, 640, 500);
    save(&w, &out, "mobile-source-agent-narrow", 320, 640);
    step_frames(&w, 393, 852, 500);
    save(&w, &out, "mobile-source-agent", 393, 852);
    // Reuse the existing agent fixture to review the read-only transcript
    // at the narrowest supported width and the desktop layout.
    ui.set_session_readonly(true);
    ui.set_selected_id("fixture-worker".into());
    ui.set_selected_title("Orchid · review độc lập · giao diện Android".into());
    ui.set_sidebar_collapsed(true);
    ui.set_messages(Rc::new(VecModel::from(vec![display::message((
        "Codex".into(),
        "Đọc thông tin bản dựng\n\n```powershell\n$target = 'Claudex'\nGet-Process -Name $target | Select-Object Id, Path\n```\n\nĐã kiểm tra xong.".into(),
        String::new(), String::new(), "08:15".into()
    ))])).into());
    step_frames(&w, 320, 640, 480);
    save(&w, &out, "agent-transcript-narrow", 320, 640);
    ui.set_mobile_layout(false);
    ui.set_sidebar_collapsed(false);
    step_frames(&w, 1180, 780, 480);
    save(&w, &out, "agent-transcript-desktop", 1180, 780);
    assert_eq!(
        ui.get_now(),
        FIXTURE_NOW,
        "fixture clock changed during rendering"
    );
    println!("PASS fixed fixture wall clock {FIXTURE_NOW} after animation advances");
    ui.hide().unwrap();
    let fresh = App::new().unwrap();
    let fw = last_window();
    fresh.set_mobile_layout(true);
    fresh.set_paired(false);
    fresh.set_current_view("sessions".into());
    fresh.set_selected_id("".into());
    fresh.set_sidebar_collapsed(false);
    fresh.show().unwrap();
    step_frames(&fw, 320, 298, 1000);
    save(&fw, &out, "mobile-unpaired-sessions-320x298", 320, 298);
    save(&fw, &out, "mobile-unpaired-sessions-320x412", 320, 412);
    save(&fw, &out, "mobile-unpaired-sessions", 393, 852);
    fresh.set_current_view("settings".into());
    fresh.set_pairing_open(true);
    advance(500);
    save(&fw, &out, "mobile-unpaired-pairing", 393, 852);
    fresh.hide().unwrap();
}
