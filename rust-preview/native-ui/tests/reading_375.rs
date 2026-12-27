//! Deterministic mobile reading/cache regression using production Slint and modules.
//! Run: cargo test --release --locked --test reading_375 -- --nocapture --test-threads=1
//! No OS window, network, live preferences, devices or transcript files are used.
use sha2::{Digest, Sha256};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, WindowAdapter};
use slint::{ComponentHandle, Model, ModelRc, PhysicalSize, Rgb8Pixel};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

slint::include_modules!();
#[allow(dead_code)]
#[path = "../src/desktop_reading.rs"]
mod desktop_reading;
#[allow(dead_code)]
#[path = "../src/history_model.rs"]
mod history_model;
#[allow(dead_code)]
#[path = "../src/mobile_reading.rs"]
mod mobile_reading;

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

fn frame(window: &MinimalSoftwareWindow) -> Vec<u8> {
    CLOCK.with(|clock| clock.set(clock.get() + Duration::from_millis(16)));
    slint::platform::update_timers_and_animations();
    let mut pixels = vec![Rgb8Pixel::default(); (WIDTH * HEIGHT) as usize];
    window.request_redraw();
    assert!(window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, WIDTH as usize);
    }));
    pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect()
}
fn settle(window: &MinimalSoftwareWindow) -> Vec<u8> {
    let mut pixels = Vec::new();
    for _ in 0..32 {
        pixels = frame(window);
    }
    pixels
}
fn image(out: &Path, name: &str, pixels: &[u8]) {
    image::save_buffer(
        out.join(format!("{name}.png")),
        pixels,
        WIDTH,
        HEIGHT,
        image::ColorType::Rgb8,
    )
    .unwrap();
}
fn crop(pixels: &[u8]) -> Vec<u8> {
    // Exclude the header, composer and scrollbar; retain the visible transcript.
    (160..680usize)
        .flat_map(|y| {
            let from = (y * WIDTH as usize + 18) * 3;
            pixels[from..from + (WIDTH as usize - 36) * 3]
                .iter()
                .copied()
        })
        .collect()
}
fn pixel_difference(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len());
    a.chunks_exact(3)
        .zip(b.chunks_exact(3))
        .filter(|(a, b)| a != b)
        .count()
}
fn rows(from: u64, to: u64) -> Vec<Message> {
    (from..to)
        .map(|id| Message {
            author: "Codex".into(),
            body: format!(
                "Mốc đọc {id:02} · tiếng Việt giữ nguyên.\n{}",
                "Một hàng đủ dài để kiểm tra vị trí đọc và xuống dòng. ".repeat(4)
            )
            .into(),
            media_label: serde_json::json!({"source_pos":id * 1024,"at":format!("fixture-{id}")})
                .to_string()
                .into(),
            ..Default::default()
        })
        .collect()
}
fn install(
    ui: &App,
    reading: &desktop_reading::Reading,
    id: &str,
    model: ModelRc<Message>,
    ready: bool,
) {
    ui.set_history_ready(false);
    ui.set_selected_id(id.into());
    ui.set_selected_title(format!("Phiên {id}").into());
    ui.set_messages(model);
    reading.loaded(128);
    reading.model_changed(ui);
    ui.set_history_more(false);
    ui.set_history_ready(ready);
    reading.restore_ready(ui);
}
fn anchor(ui: &App, reading: &desktop_reading::Reading) -> (String, f32) {
    let (index, y) = reading
        .viewport_anchor(ui)
        .expect("missing geometry anchor");
    let row = ui.get_messages().row_data(index).unwrap();
    (row.media_label.to_string(), y)
}
fn same_anchor(before: &(String, f32), after: &(String, f32), stage: &str) {
    assert_eq!(before.0, after.0, "{stage}: wrong message identity");
    assert!(
        (before.1 - after.1).abs() < 1.,
        "{stage}: viewport moved from {} to {}",
        before.1,
        after.1
    );
}
fn source_hashes() -> serde_json::Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut hashes = serde_json::Map::new();
    for file in [
        "tests/reading_375.rs",
        "src/desktop_reading.rs",
        "src/mobile_reading.rs",
        "src/history_model.rs",
        "ui/app.slint",
    ] {
        let bytes = std::fs::read(root.join(file)).unwrap();
        let digest: String = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        hashes.insert(file.into(), digest.into());
    }
    hashes.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_retention_removal_and_preview_native_pixels() {
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/review375/extra");
        std::fs::create_dir_all(&out).unwrap();
        let mut cases = Vec::<serde_json::Value>::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            mobile_reading::clear();
            slint::platform::set_platform(Box::new(Offscreen)).unwrap();
            let ui = App::new().unwrap();
            ui.set_mobile_layout(true);
            ui.set_sidebar_collapsed(true);
            ui.set_paired(true);
            ui.set_current_view("sessions".into());
            let reading = desktop_reading::Reading::bind(&ui);
            let owner = "review375-host-a";
            assert!(mobile_reading::take(owner, "A").is_none());
            assert_eq!(reading.select(&ui, "A", false), None);
            let original = history_model::new(rows(0, 24));
            install(&ui, &reading, "A", original.clone(), true);
            mobile_reading::set_generation(Some("a-v1".into()));
            ui.show().unwrap();
            let window = WINDOW.with(|slot| slot.borrow().clone().unwrap());
            window.set_size(PhysicalSize::new(WIDTH, HEIGHT));
            settle(&window);
            ui.set_follow_end(false);
            ui.set_chat_position(-760.);
            ui.invoke_desktop_reading_scrolled();
            settle(&window);
            reading.capture(&ui);
            let before = anchor(&ui, &reading);
            let before_pixels = settle(&window);
            image(&out, "mobile-A-before", &before_pixels);

            mobile_reading::save(&ui, owner, Some(128), Some(4096));
            assert_eq!(reading.select(&ui, "B", false), None);
            install(&ui, &reading, "B", history_model::new(rows(70, 82)), true);
            mobile_reading::set_generation(Some("b-v1".into()));
            image(&out, "mobile-B", &settle(&window));
            mobile_reading::save(&ui, owner, Some(256), Some(8192));
            assert_eq!(reading.select(&ui, "A", false), Some(128));
            let cached = mobile_reading::take(owner, "A").expect("A not retained");
            assert!(
                cached.messages == original,
                "cache replaced the retained ModelRc"
            );
            assert_eq!(cached.before, Some(128));
            assert_eq!(cached.after, 4096);
            assert_eq!(cached.generation, "a-v1");
            mobile_reading::set_generation(Some(cached.generation));
            install(&ui, &reading, "A", cached.messages, true);
            let first = frame(&window);
            image(&out, "mobile-A-return-first", &first);
            same_anchor(&before, &anchor(&ui, &reading), "cached first frame");
            let changed_first = pixel_difference(&crop(&before_pixels), &crop(&first));
            assert!(
                changed_first <= 8,
                "cached first frame changed {changed_first} rendered pixels"
            );
            let returned = settle(&window);
            image(&out, "mobile-A-return-settled", &returned);
            same_anchor(&before, &anchor(&ui, &reading), "cached settled");
            let changed = pixel_difference(&crop(&before_pixels), &crop(&returned));
            assert!(
                changed <= 8,
                "cached transcript changed {changed} rendered pixels"
            );
            cases.push(serde_json::json!({"case":"mobile-A-B-A-retained-model","status":"PASS","anchor":before.1,"changed_pixels":changed,"first_frame_changed_pixels":changed_first,"first_frame_anchor":anchor(&ui,&reading).1}));

            assert!(!mobile_reading::generation_changed(
                &serde_json::json!({"session":{"read_revision":{"generation":"a-v1"}}})
            ));
            assert!(mobile_reading::generation_changed(
                &serde_json::json!({"session":{"read_revision":{"generation":"a-v2"}}})
            ));
            assert!(mobile_reading::generation_changed(
                &serde_json::json!({"session":{}})
            ));
            cases
                .push(serde_json::json!({"case":"actual-generation-change-guard","status":"PASS"}));

            // Remove one source row above the current anchor without resetting the model.
            let before_remove = anchor(&ui, &reading);
            let pixels_before_remove = settle(&window);
            ui.get_messages().remove_row(0).unwrap();
            reading.model_changed(&ui);
            let first_remove = frame(&window);
            image(&out, "remove-above-first", &first_remove);
            same_anchor(
                &before_remove,
                &anchor(&ui, &reading),
                "live removal first frame",
            );
            let changed_first =
                pixel_difference(&crop(&pixels_before_remove), &crop(&first_remove));
            assert!(
                changed_first <= 8,
                "live removal first frame changed {changed_first} rendered pixels"
            );
            let after_remove = settle(&window);
            image(&out, "remove-above-settled", &after_remove);
            let changed = pixel_difference(&crop(&pixels_before_remove), &crop(&after_remove));
            assert!(
                changed <= 8,
                "live removal changed {changed} visible pixels"
            );
            cases.push(serde_json::json!({"case":"live-removal-above-anchor","status":"PASS","changed_pixels":changed,"first_frame_changed_pixels":changed_first}));

            // A preview is intentionally not history-ready. Its canonical replacement
            // must retain the user's reading position before becoming actionable.
            assert_eq!(reading.select(&ui, "Preview", false), None);
            install(
                &ui,
                &reading,
                "Preview",
                history_model::new(rows(30, 54)),
                false,
            );
            settle(&window);
            ui.set_follow_end(false);
            ui.set_chat_position(-740.);
            settle(&window);
            reading.before_replace(&ui);
            let preview_anchor = anchor(&ui, &reading);
            let preview_pixels = settle(&window);
            image(&out, "preview-before", &preview_pixels);
            let mut canonical = rows(26, 30);
            canonical.extend(rows(30, 58));
            ui.set_messages(history_model::new(canonical));
            reading.model_changed(&ui);
            ui.set_history_ready(true);
            reading.restore_ready(&ui);
            let first_preview = frame(&window);
            image(&out, "preview-canonical-first", &first_preview);
            same_anchor(
                &preview_anchor,
                &anchor(&ui, &reading),
                "preview first frame",
            );
            let changed_first = pixel_difference(&crop(&preview_pixels), &crop(&first_preview));
            assert!(
                changed_first <= 8,
                "preview first frame changed {changed_first} rendered pixels"
            );
            let canonical_pixels = settle(&window);
            image(&out, "preview-canonical-settled", &canonical_pixels);
            same_anchor(&preview_anchor, &anchor(&ui, &reading), "preview settled");
            let changed = pixel_difference(&crop(&preview_pixels), &crop(&canonical_pixels));
            assert!(
                changed <= 8,
                "preview replacement changed {changed} visible pixels"
            );
            cases.push(serde_json::json!({"case":"preview-to-canonical","status":"PASS","changed_pixels":changed,"first_frame_changed_pixels":changed_first}));

            mobile_reading::set_generation(Some("preview-v1".into()));
            mobile_reading::save(&ui, owner, Some(256), Some(9000));
            assert!(mobile_reading::take("review375-host-b", "Preview").is_none());
            assert!(mobile_reading::take(owner, "Preview").is_none());
            cases.push(serde_json::json!({"case":"host-scope-discards-models","status":"PASS"}));

            // A tall last row folds while its end is on screen. A fling is
            // reported only as it starts, so nothing said the end was reached.
            assert_eq!(reading.select(&ui, "Fold", false), None);
            let mut tall = rows(0, 8);
            let folded = tall[7].clone();
            tall[7].body = "Một dòng của thao tác đang mở.\n".repeat(90).into();
            install(&ui, &reading, "Fold", history_model::new(tall), true);
            settle(&window);
            ui.set_follow_end(false);
            ui.set_chat_position(ui.get_chat_visible() - ui.get_chat_height() + 200.);
            ui.invoke_desktop_reading_scrolled();
            ui.set_chat_position(ui.get_chat_visible() - ui.get_chat_height());
            settle(&window);
            assert!(!ui.get_follow_end());
            ui.get_messages().set_row_data(7, folded);
            let left = settle(&window);
            image(&out, "fold-at-the-end", &left);
            let blank = ui.get_chat_visible() - ui.get_chat_height() - ui.get_chat_position();
            assert!(
                blank.abs() < 1.5,
                "{blank} px of nothing under the last row"
            );
            assert!(ui.get_follow_end());
            cases.push(serde_json::json!({"case":"fold-leaves-no-gap","status":"PASS"}));

            // Exercise public save()/take() for the decoded/string byte guard.
            mobile_reading::set_generation(Some("large-v1".into()));
            ui.set_selected_id("Large".into());
            ui.set_messages(history_model::new(vec![Message {
                body: "x".repeat(8 * 1024 * 1024 + 1).into(),
                ..Default::default()
            }]));
            mobile_reading::save(&ui, owner, None, Some(1));
            assert!(mobile_reading::take(owner, "Large").is_none());
            ui.set_messages(history_model::new(vec![Message {
                local_echo: true,
                body: "pending".into(),
                ..Default::default()
            }]));
            mobile_reading::save(&ui, owner, None, Some(1));
            assert!(mobile_reading::take(owner, "Large").is_none());
            cases.push(
                serde_json::json!({"case":"byte-budget-and-local-echo-guards","status":"PASS"}),
            );
            ui.hide().unwrap();
            mobile_reading::clear();
        }));
        let error = result.as_ref().err().map(|error| {
            error
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| error.downcast_ref::<&str>().map(|text| (*text).to_owned()))
                .unwrap_or_else(|| "non-string panic".into())
        });
        std::fs::write(out.join("reading-375-receipt.json"),serde_json::to_vec_pretty(&serde_json::json!({"status":if result.is_ok(){"PASS"}else{"FAIL"},"renderer":"Slint MinimalSoftwareWindow native software","os_window":false,"layout":"mobile 412x860","source_sha256":source_hashes(),"cases":cases,"error":error})).unwrap()).unwrap();
        if let Err(error) = result {
            std::panic::resume_unwind(error);
        }
    }

    #[test]
    fn pixel_comparison_detects_changed_rendered_pixel() {
        let a = vec![0; 12];
        let mut b = a.clone();
        b[4] = 255;
        assert_eq!(pixel_difference(&a, &b), 1);
    }
}
