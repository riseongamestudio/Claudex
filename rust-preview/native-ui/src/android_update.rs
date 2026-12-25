//! The app's own update on a phone: Java looks for it, downloads, checks and
//! hands it to Android's installer. This only shows it in the settings.
use crate::App;
use slint::ComponentHandle;
use std::time::Duration;

/// Asks what there is to show, after doing `act`.
fn show(app: &slint::android::AndroidApp, ui: &App, act: &str) {
    let Ok(Some(raw)) = crate::android_upgrade::application_call(app, "appUpdate", Some(act))
    else {
        return;
    };
    let Ok(state) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return;
    };
    let text = |name: &str| state[name].as_str().unwrap_or_default().into();
    ui.set_update_current(text("current"));
    ui.set_update_version(text("version"));
    if state["message"] != "" {
        ui.set_update_message(text("message"));
    }
    ui.set_update_ready(state["ready"] == true);
    ui.set_update_busy(state["busy"] == true);
}

/// Follows it while the settings are open, and else only looks now and then
/// whether it is time to ask again. Keep the timer alive.
pub fn bind(ui: &App, app: &slint::android::AndroidApp) -> slint::Timer {
    let (weak, own) = (ui.as_weak(), app.clone());
    ui.on_check_update(move || {
        if let Some(ui) = weak.upgrade() {
            show(&own, &ui, "check");
        }
    });
    let (weak, own) = (ui.as_weak(), app.clone());
    ui.on_take_update(move || {
        if let Some(ui) = weak.upgrade() {
            show(&own, &ui, "go");
        }
    });
    let timer = slint::Timer::default();
    let (weak, own) = (ui.as_weak(), app.clone());
    let mut ticks = 0u32;
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(1),
        move || {
            let Some(ui) = weak.upgrade() else { return };
            if !crate::activity_focused(&own) {
                return;
            }
            ticks = ticks.wrapping_add(1);
            if ui.get_current_view() == "settings" || ticks % 600 == 15 {
                show(&own, &ui, "");
            }
        },
    );
    timer
}
