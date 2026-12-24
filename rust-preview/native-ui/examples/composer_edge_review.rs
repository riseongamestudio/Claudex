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
fn color(pixel: Rgb8Pixel) -> (u8, u8, u8) {
    (pixel.r, pixel.g, pixel.b)
}
fn bounds(pixels: &[Rgb8Pixel], width: u32) -> Option<(u32, u32, u32, u32)> {
    let points = pixels
        .iter()
        .enumerate()
        .filter(|(i, _)| (*i as f32) >= width as f32 * 90.)
        .filter(|(_, p)| color(**p) == theme::token("pressed"))
        .map(|(i, _)| ((i % width as usize) as u32, (i / width as usize) as u32))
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
        .unwrap_or_else(|| "target/review354/composer-edge".into());
    std::fs::create_dir_all(&out).unwrap();
    let mut checks = Vec::new();
    for (name, mobile, compact, lw, lh, scale) in [
        ("desktop-140", false, false, 1180u32, 780u32, 1.4f32),
        ("compact-140", false, true, 1180, 780, 1.4),
        ("desktop-narrow", false, false, 784, 510, 1.),
        ("mobile", true, true, 393, 852, 1.),
        ("landscape", true, true, 852, 393, 1.),
    ] {
        let width = (lw as f32 * scale).round() as u32;
        let height = (lh as f32 * scale).round() as u32;
        let ui = App::new().unwrap();
        let w = WINDOW.with(|slot| slot.borrow().as_ref().unwrap().clone());
        w.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
        });
        ui.set_mobile_layout(mobile);
        ui.set_current_view("sessions".into());
        ui.set_paired(true);
        ui.set_connection_status("Đã kết nối".into());
        ui.set_sidebar_collapsed(compact);
        ui.set_sidebar_width(316.);
        ui.set_selected_id("fixture".into());
        ui.set_sessions(model(vec![Session {
            id: "fixture".into(),
            kind: "Desktop".into(),
            title: "Composer edge fixture".into(),
            ..Default::default()
        }]));
        let _clock = session_list::bind(&ui);
        ui.set_draft("COMPOSER ONLY".into());
        ui.set_history_ready(true);
        ui.set_messages(model((0..20).map(|i|Message{author:"Bạn".into(),body:format!("{} {i}\n{}\n{}",if i==19{"LAST MESSAGE REACHABLE"}else{"MESSAGE"},"0123456789 abcdefghijklmnopqrstuvwxyz 0123456789 abcdefghijklmnopqrstuvwxyz 0123456789", "0123456789 abcdefghijklmnopqrstuvwxyz 0123456789 abcdefghijklmnopqrstuvwxyz 0123456789").into(),..Default::default()}).collect()));
        ui.show().unwrap();
        settle(&w, width, height, 300);
        assert!(ui.get_chat_exposed(), "{name}");
        if mobile {
            ui.set_sidebar_collapsed(false);
            settle(&w, width, height, 300);
            assert_eq!(ui.get_chat_exposed(), lw > lh, "{name}");
            ui.set_sidebar_collapsed(true);
            settle(&w, width, height, 300);
        }
        ui.set_turn_menu(true);
        assert!(!ui.get_chat_exposed());
        ui.set_turn_menu(false);
        ui.set_find_open(true);
        assert!(!ui.get_chat_exposed());
        ui.set_find_open(false);
        ui.set_context_open(true);
        assert!(!ui.get_chat_exposed());
        ui.set_context_open(false);
        settle(&w, width, height, 300);
        assert!(ui.get_chat_exposed());
        let header = if mobile { 52. } else { 62. };
        let boundary = (header + ui.get_chat_visible()) * scale;
        let pane_left = if mobile {
            0.
        } else {
            ui.get_effective_sidebar_width()
        };
        let logical_center = (pane_left + lw as f32) / 2.;
        let center_x = (logical_center * scale).round() as u32;
        ui.set_follow_end(false);
        // A colored message crosses the clip edge, proving that an empty canvas
        // strip cannot be mistaken for ordinary padding inside the last message.
        let mut crossing = None;
        for step in 0..12 {
            ui.set_chat_position(-((step * 13 + 10) as f32));
            let pixels = render(&w, width, height);
            let y = boundary.floor() as u32 - 1;
            if color(pixels[(y * width + center_x) as usize]) == theme::token("input") {
                crossing = Some(pixels);
                break;
            }
        }
        let pixels = crossing.expect("could not place a message through the history clip edge");
        let first_panel = (boundary.ceil() as u32..(boundary.ceil() as u32 + 14).min(height))
            .find(|y| color(pixels[(y * width + center_x) as usize]) != theme::token("canvas"))
            .expect("composer panel missing below history");
        let empty_band = first_panel as f32 - boundary;
        assert!(
            empty_band <= 1.1,
            "opaque band remains: {empty_band}px physical, {name}"
        );
        let left = ((pane_left + 38.) * scale).round() as u32;
        let right = ((lw as f32 - 38.) * scale).round() as u32;
        // Bubbles and the composer share a fill, so compare two scroll positions:
        // nothing below the edge may depend on what is scrolled above it.
        let place = ui.get_chat_position();
        ui.set_chat_position(place - 37.);
        let moved = render(&w, width, height);
        ui.set_chat_position(place);
        assert!(moved != pixels, "history did not scroll");
        for y in boundary.ceil() as u32 + 5..height - (12. * scale).ceil() as u32 {
            for x in left..right {
                assert_eq!(
                    color(pixels[(y * width + x) as usize]),
                    color(moved[(y * width + x) as usize]),
                    "message pixels bled into composer {name} ({x},{y})"
                );
            }
        }
        save(&out, &format!("{name}-clip-edge"), &pixels, width, height);
        let bytes = pixels
            .iter()
            .flat_map(|p| [p.r, p.g, p.b])
            .collect::<Vec<_>>();
        let image = image::RgbImage::from_raw(width, height, bytes).unwrap();
        let crop_y = (boundary as u32).saturating_sub((70. * scale) as u32);
        image::imageops::crop_imm(
            &image,
            (pane_left * scale) as u32,
            crop_y,
            width - (pane_left * scale) as u32,
            ((150. * scale) as u32).min(height - crop_y),
        )
        .to_image()
        .save(out.join(format!("{name}-edge-crop.png")))
        .unwrap();
        let jump = bounds(&pixels, width).expect("centered jump missing");
        let jump_center = (jump.0 + jump.2 + 1) as f32 / 2.;
        assert!(
            (jump_center - logical_center * scale).abs() <= 1.,
            "jump moved off center"
        );
        click(
            &w,
            jump_center / scale,
            (jump.1 + jump.3 + 1) as f32 / 2. / scale,
        );
        settle(&w, width, height, 100);
        assert!(ui.get_follow_end());
        assert!(
            (ui.get_chat_position() - (ui.get_chat_visible() - ui.get_chat_height()).min(0.)).abs()
                < 0.5,
            "last message no longer reachable"
        );
        let tail = render(&w, width, height);
        assert!(bounds(&tail, width).is_none());
        save(
            &out,
            &format!("{name}-tail-reachable"),
            &tail,
            width,
            height,
        );
        checks.push(serde_json::json!({"name":name,"logical_size":[lw,lh],"scale":scale,"physical_size":[width,height],"history_bottom_physical":boundary,"first_composer_pixel_physical":first_panel,"empty_band_physical_px":empty_band,"message_crosses_clip_edge":true,"composer_input_isolated":true,"jump_centered":true,"last_content_reachable":true}));
        ui.hide().unwrap();
    }
    std::fs::write(out.join("receipt.json"),serde_json::to_vec_pretty(&serde_json::json!({"status":"PASS","mode":"offscreen-native-slint","checks":checks,"desktop_input":false})).unwrap()).unwrap();
    println!(
        "PASS no opaque composer band, exact clip boundary, isolated input and reachable tail with centered jump across expanded/compact/140%/mobile/landscape"
    );
}
