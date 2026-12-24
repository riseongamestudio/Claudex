//! Pure logic of the media panel: selection, paging and the thumbnail budget
//! (tests inside `media_grid`), and the grid maths declared in Slint.
use slint::ComponentHandle;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, WindowAdapter};
use std::rc::Rc;
slint::include_modules!();
#[allow(dead_code)]
#[path = "../src/media_grid.rs"]
mod media_grid;

struct Offscreen;
impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }
}

#[test]
fn grid_columns_window_and_height() {
    slint::platform::set_platform(Box::new(Offscreen)).unwrap();
    let ui = App::new().unwrap();
    let metrics = ui.global::<MediaMetrics>();
    // Never fewer than three columns, then one for every 110px.
    for (width, columns) in [(240., 3), (393., 3), (439., 3), (440., 4), (852., 7)] {
        assert_eq!(metrics.invoke_columns(width), columns, "{width}");
    }
    // Cells and their 2px gaps fill the row exactly.
    let cell = metrics.invoke_cell(393.);
    assert!((cell * 3. + 4. - 393.).abs() < 0.01);
    assert_eq!(metrics.invoke_first_cell(0., 130., 3), 0);
    assert_eq!(metrics.invoke_first_cell(-20., 130., 3), 0, "overscroll");
    assert_eq!(metrics.invoke_first_cell(265., 130., 3), 6);
    assert_eq!(metrics.invoke_cell_count(270., 130., 3), 12);
    // The last keyboard height, else 40% of the window, never under 240px.
    assert_eq!(metrics.invoke_panel_height(300., 850.), 300.);
    assert_eq!(metrics.invoke_panel_height(0., 850.), 340.);
    assert_eq!(metrics.invoke_panel_height(0., 390.), 240.);
    assert_eq!(metrics.invoke_panel_height(180., 850.), 240.);
    assert_eq!(metrics.invoke_panel_height(700., 850.), 510.);
}
