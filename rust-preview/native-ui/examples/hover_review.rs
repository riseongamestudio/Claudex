//! Offscreen regression for a stationary pointer across real session refreshes.
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, WindowAdapter, WindowEvent};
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
fn hovered(pixels: &[Rgb8Pixel], width: u32, color: (u8, u8, u8)) -> usize {
    pixels
        .iter()
        .enumerate()
        .filter(|(i, p)| {
            (*i % width as usize) < 300 && *i / width as usize >= 185 && (p.r, p.g, p.b) == color
        })
        .count()
}
fn model(rows: Vec<Session>) -> ModelRc<Session> {
    Rc::new(VecModel::from(rows)).into()
}
fn main() {
    slint::platform::set_platform(Box::new(Offscreen)).unwrap();
    let out = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| "target/review351/hover".into());
    std::fs::create_dir_all(&out).unwrap();
    let mut checks = Vec::new();
    for layout in [0, 2, 1] {
        let ui = App::new().unwrap();
        let w = WINDOW.with(|s| s.borrow().as_ref().unwrap().clone());
        ui.set_current_view("sessions".into());
        ui.set_paired(true);
        ui.set_connection_status("Đã kết nối".into());
        ui.set_sidebar_collapsed(false);
        ui.set_sidebar_width(316.);
        let mut opts = ui.get_session_options();
        opts.layout = layout;
        opts.density = 1;
        ui.set_session_options(opts);
        let rows = (0..6)
            .map(|i| Session {
                id: format!("hover-{i}").into(),
                title: format!("Session {i}").into(),
                kind: ["Desktop", "CLI", "Agent"][i % 3].into(),
                updated: "vừa xong".into(),
                updated_epoch: 100 - i as i32,
                ..Default::default()
            })
            .collect::<Vec<_>>();
        ui.set_sessions(model(rows.clone()));
        let _clock = session_list::bind(&ui);
        ui.show().unwrap();
        settle(&w, 1180, 780, 400);
        let color = if layout == 1 {
            theme::token("input")
        } else {
            theme::token("input")
        };
        let mut point = None;
        for y in (190..620).step_by(20) {
            w.dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(130., y as f32),
            });
            settle(&w, 1180, 780, 160);
            if hovered(&render(&w, 1180, 780), 1180, color) > 300 {
                point = Some(y);
                break;
            }
        }
        let y = point.expect("could not hover a session row");
        let baseline = render(&w, 1180, 780);
        let count = hovered(&baseline, 1180, color);
        save(
            &out,
            &format!("layout-{layout}-hover-before"),
            &baseline,
            1180,
            780,
        );
        // Exactly the live metrics path: a freshly allocated session model,
        // changed data and filtered model, with no mouse event in between.
        for refresh in 0..6 {
            let mut fresh = rows.clone();
            fresh[0].updated = format!("refresh {refresh}").into();
            fresh[1].unread = refresh % 2 == 0;
            if refresh >= 2 {
                fresh[1].updated_epoch = 200;
            }
            if refresh == 4 {
                fresh.push(Session {
                    id: "new-session".into(),
                    title: "New session".into(),
                    kind: "Desktop".into(),
                    updated_epoch: 300,
                    ..Default::default()
                });
            }
            if refresh == 5 {
                fresh.truncate(5);
            }
            ui.set_sessions(model(fresh));
            ui.set_now(ui.get_now() + 60);
            settle(&w, 1180, 780, 200);
            let current = render(&w, 1180, 780);
            let visible = hovered(&current, 1180, color);
            assert!(
                visible > 300,
                "stationary hover lost after refresh {refresh}, layout {layout}, before={count}, after={visible}"
            );
            save(
                &out,
                &format!("layout-{layout}-refresh-{refresh}"),
                &current,
                1180,
                780,
            );
        }
        // Hover must still obey an actual pointer exit, not become sticky.
        w.dispatch_event(WindowEvent::PointerExited);
        settle(&w, 1180, 780, 200);
        let after = render(&w, 1180, 780);
        // Antialiased text may hit the fill colour in a few pixels.
        assert!(
            hovered(&after, 1180, color) < 100,
            "hover remained after exit"
        );
        save(&out, &format!("layout-{layout}-exit"), &after, 1180, 780);
        checks.push(serde_json::json!({"layout":layout,"pointer":[130,y],"model_refreshes":6,"row_count_grew_and_shrank":true,"new_model_each_refresh":true,"fields_changed":true,"rows_reordered":true,"minute_tick":true,"pointer_moved_during_refresh":false,"exit_cleared":true}));
        ui.hide().unwrap();
    }
    std::fs::write(out.join("receipt.json"),serde_json::to_vec_pretty(&serde_json::json!({"status":"PASS","mode":"offscreen-native-slint","checks":checks,"desktop_input":false,"monitor_rows":"count-based delegates; monitor has no row hover/control affordance"})).unwrap()).unwrap();
    println!(
        "PASS stationary hover survives new session models, changed fields, reorder and minute tick in list/table/cards; actual exit clears"
    );
    say_is_one(&out);
}

/// What a chat just said lights up as one, with the point towards its head.
fn say_is_one(out: &Path) {
    let say = HeadSay::new().unwrap();
    let w = WINDOW.with(|slot| slot.borrow().clone().unwrap());
    say.set_name("Main".into());
    say.set_words("Three lines of what was said, as long as they come to be.".into());
    say.show().unwrap();
    slint::platform::update_timers_and_animations();
    let (width, height) = (say.get_wide() as u32, say.get_tall() as u32);
    settle(&w, width, height, 200);
    let middle = (height / 2 * width) as usize;
    let (inside, point) = (middle + 7, middle + width as usize - 10);
    let before = render(&w, width, height)[inside];
    w.dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(40., 20.),
    });
    let mut shades = std::collections::BTreeSet::new();
    for frame in 0..12 {
        let pixels = render(&w, width, height);
        assert_eq!(pixels[inside], pixels[point], "frame {frame}");
        shades.insert(pixels[inside].r);
        if frame == 3 {
            save(out, "head-say-half-lit", &pixels, width, height);
        }
        settle(&w, width, height, 16);
    }
    assert!(shades.len() > 3, "{before:?} {shades:?}");
}
