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
#[allow(dead_code)]
#[path = "../src/account_list.rs"]
mod account_list;
#[path = "../src/session_list.rs"]
mod session_list;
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

fn fixture() -> serde_json::Value {
    serde_json::json!({"now":1000,"accounts":[
{"id":"a","name":"zeta@riseon.test","workspace":"Alpha","quota":[75,8],"auth":true,"auth_until":9999},
{"id":"b","name":"alpha@riseon.test","workspace":"Beta","quota":[10,100]},
{"id":"c","name":"beta@riseon.test","workspace":"Alpha","quota":[90,3],"auth":true,"auth_until":9999},
{"id":"d","name":"eta@riseon.test","workspace":"Alpha","quota":[0,50]},
{"id":"e","name":"unknown@riseon.test","workspace":"Gamma workspace with a long name","quota":[null,null],"auth":true,"auth_until":9999}]})
}
fn ids(ui: &App) -> Vec<String> {
    ui.get_account_rows()
        .iter()
        .map(|a| a.id.to_string())
        .collect()
}
fn expected(order: i32, desc: bool) -> Vec<String> {
    let v = match (order, desc) {
        (0, false) => vec!["b", "c", "d", "e", "a"],
        (0, true) => vec!["a", "e", "d", "c", "b"],
        (1, false) => vec!["c", "d", "a", "b", "e"],
        (1, true) => vec!["e", "b", "c", "d", "a"],
        (2, false) => vec!["d", "b", "a", "c", "e"],
        (2, true) => vec!["c", "a", "b", "d", "e"],
        (3, false) => vec!["c", "a", "d", "b", "e"],
        (3, true) => vec!["b", "d", "a", "c", "e"],
        (4, false) => vec!["d", "b", "c", "a", "e"],
        (4, true) => vec!["a", "c", "b", "d", "e"],
        _ => unreachable!(),
    };
    v.into_iter().map(str::to_owned).collect()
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
fn prepare(mobile: bool, width: u32, height: u32, path: &Path) -> (App, Rc<MinimalSoftwareWindow>) {
    let ui = App::new().unwrap();
    let w = WINDOW.with(|slot| slot.borrow().as_ref().unwrap().clone());
    ui.set_mobile_layout(mobile);
    ui.set_paired(true);
    ui.set_connection_status("Đã kết nối".into());
    ui.set_sidebar_collapsed(false);
    ui.set_sidebar_width(316.);
    account_list::bind(&ui, path.into());
    account_list::publish(&ui, &fixture());
    let weak = ui.as_weak();
    ui.on_switch_view(move |v| weak.unwrap().set_current_view(v));
    ui.show().unwrap();
    settle(&w, width, height, 240);
    click(&w, if mobile { width as f32 * 0.37 } else { 142. }, 35.);
    settle(&w, width, height, 280);
    assert_eq!(
        ui.get_current_view(),
        "accounts",
        "account navigation click missed"
    );
    (ui, w)
}
fn main() {
    slint::platform::set_platform(Box::new(Offscreen)).unwrap();
    let out = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| "target/review355/accounts-sort".into());
    std::fs::create_dir_all(&out).unwrap();
    let mut checks = Vec::new();
    for (name, mobile, width, height) in [
        ("desktop", false, 1180u32, 780u32),
        ("desktop-narrow", false, 784, 510),
        ("android-narrow", true, 280, 568),
    ] {
        let prefs = out
            .join("prefs")
            .join(format!("{name}-{}.json", uuid::Uuid::new_v4()));
        let (ui, w) = prepare(mobile, width, height, &prefs);
        let header = if mobile { 48. } else { 62. };
        let left = if mobile { 0. } else { 316. };
        let pane_width = width as f32 - left;
        let sort_x = width as f32 - if mobile { 51. } else { 59. };
        let filter_x = width as f32 - if mobile { 132. } else { 155. };
        let toolbar_y = header + 30.;
        click(&w, sort_x, toolbar_y);
        settle(&w, width, height, 220);
        assert!(ui.get_account_sort_open(), "sort toggle hit missed");
        save(
            &out,
            &format!("{name}-sort-open"),
            &render(&w, width, height),
            width,
            height,
        );
        let option_x = |n: f32, index: f32| {
            let available = pane_width - 40.;
            let cell = (available - (n - 1.) * 4.) / n;
            left + 20. + index * (cell + 4.) + cell / 2.
        };
        let mut orders = Vec::new();
        for order in 0..=4 {
            let (n, index, y) = if order < 2 {
                (2., order as f32, header + 81.)
            } else {
                (3., (order - 2) as f32, header + 121.)
            };
            click(&w, option_x(n, index), y);
            settle(&w, width, height, 90);
            assert_eq!(
                ui.get_account_order(),
                order,
                "sort field pointer missed {name} {order}"
            );
            for descending in [false, true] {
                click(
                    &w,
                    option_x(2., if descending { 1. } else { 0. }),
                    header + 161.,
                );
                settle(&w, width, height, 90);
                assert_eq!(
                    ui.get_account_descending(),
                    descending,
                    "sort direction pointer missed"
                );
                let actual = ids(&ui);
                assert_eq!(
                    actual,
                    expected(order, descending),
                    "visible sort order wrong {name} {order} {descending}"
                );
                let saved: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&prefs).unwrap()).unwrap();
                assert_eq!(saved["order"], order);
                assert_eq!(saved["descending"], descending);
                orders.push(serde_json::json!({"field":order,"descending":descending,"ids":actual,"prefs_saved":true}));
            }
            save(
                &out,
                &format!("{name}-field-{order}-descending"),
                &render(&w, width, height),
                width,
                height,
            );
        }
        // Refreshing account data must preserve the explicitly selected order.
        account_list::publish(&ui, &fixture());
        settle(&w, width, height, 60);
        assert_eq!(ids(&ui), vec!["a", "c", "b", "d", "e"]);
        // Exercise actual workspace and auth controls, without calling their callbacks.
        click(&w, filter_x, toolbar_y);
        settle(&w, width, height, 220);
        assert!(ui.get_filter_open());
        assert!(!ui.get_account_sort_open());
        save(
            &out,
            &format!("{name}-filters-open"),
            &render(&w, width, height),
            width,
            height,
        );
        click(&w, left + 20. + (pane_width - 48.) / 4., header + 79.);
        settle(&w, width, height, 220);
        assert!(ui.get_auth_only(), "auth filter pointer missed");
        assert_eq!(ids(&ui), vec!["a", "c", "e"]);
        click(&w, filter_x, toolbar_y);
        settle(&w, width, height, 220);
        click(&w, left + 80., header + 154.);
        settle(&w, width, height, 220);
        assert_eq!(ui.get_workspace(), "Alpha", "workspace pointer missed");
        assert_eq!(ids(&ui), vec!["a", "c"]);
        assert_eq!(ui.get_account_order(), 4);
        assert!(ui.get_account_descending());
        save(
            &out,
            &format!("{name}-workspace-auth-sorted"),
            &render(&w, width, height),
            width,
            height,
        );
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&prefs).unwrap()).unwrap();
        assert_eq!(saved["workspace"], "Alpha");
        assert_eq!(saved["auth_only"], true);
        ui.hide().unwrap();
        let (restored, rw) = prepare(mobile, width, height, &prefs);
        assert_eq!(restored.get_workspace(), "Alpha");
        assert!(restored.get_auth_only());
        assert_eq!(restored.get_account_order(), 4);
        assert!(restored.get_account_descending());
        assert_eq!(ids(&restored), vec!["a", "c"]);
        save(
            &out,
            &format!("{name}-persisted-restore"),
            &render(&rw, width, height),
            width,
            height,
        );
        restored.hide().unwrap();
        checks.push(serde_json::json!({"name":name,"size":[width,height],"orders":orders,"workspace_auth_combination":true,"refresh_preserved_order":true,"new_app_restored_prefs":true,"prefs":prefs}));
    }
    std::fs::write(out.join("receipt.json"),serde_json::to_vec_pretty(&serde_json::json!({"status":"PASS","mode":"offscreen-native-slint","checks":checks,"live_preferences_touched":false,"desktop_input":false})).unwrap()).unwrap();
    println!(
        "PASS actual account-sort field/direction clicks, numeric unknown-last ordering, workspace/auth and isolated persisted restore on desktop/narrow Android"
    );
}
