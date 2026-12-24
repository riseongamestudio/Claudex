//! Read-only, per-thread inspection. Invalidate pending pages on thread or tab changes.
use crate::{App, InspectorRow};
use serde_json::{Value, json};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{rc::Rc, sync::Arc};

pub fn bind(ui: &App, fetch: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static) {
    let fetch = Arc::new(fetch);
    let target = ui.as_weak();
    ui.on_inspect_session(move |tab| {
        let Some(ui) = target.upgrade() else { return };
        if ui.get_selected_id().is_empty() || !(0..3).contains(&tab) {
            return;
        }
        ui.set_inspector_epoch(ui.get_inspector_epoch().wrapping_add(1));
        ui.set_inspector_tab(tab);
        ui.set_inspector_open(true);
        ui.set_inspector_error("".into());
        ui.set_inspector_rows(ModelRc::default());
        ui.set_inspector_more(true);
        ui.set_inspector_busy(false);
        ui.set_inspector_cursor("".into());
        ui.invoke_next_inspector();
    });
    let target = ui.as_weak();
    ui.on_next_inspector(move || {
        let Some(ui) = target.upgrade() else { return };
        if !ui.get_inspector_open() || ui.get_inspector_busy() || !ui.get_inspector_more() {
            return;
        }
        let epoch = ui.get_inspector_epoch();
        let section = ["workers", "schedules", "requests"][ui.get_inspector_tab() as usize];
        let thread = ui.get_selected_id().to_string();
        let mut body =
            json!({"action":"session_inspector","thread":thread,"section":section,"limit":40});
        if let Ok(cursor) = serde_json::from_str(ui.get_inspector_cursor().as_str()) {
            body["cursor"] = cursor;
        }
        ui.set_inspector_busy(true);
        ui.set_inspector_error("".into());
        let fetch = fetch.clone();
        let weak = target.clone();

        std::thread::spawn(move || {
            let result = fetch(&body).and_then(|reply| {
                if let Some(message) = reply["error"].as_str() {
                    return Err(message.to_owned());
                }
                if reply["thread"] != thread
                    || reply["section"] != section
                    || !reply["rows"].is_array()
                {
                    return Err("Dữ liệu phiên không khớp".into());
                }
                if reply["more"] == true
                    && (!reply["next_cursor"].is_object()
                        || reply["next_cursor"] == body["cursor"]
                        || reply["rows"].as_array().unwrap().is_empty())
                {
                    return Err("Trang dữ liệu không hợp lệ".into());
                }
                Ok(reply)
            });
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if !ui.get_inspector_open()
                    || ui.get_inspector_epoch() != epoch
                    || ui.get_selected_id().as_str() != thread
                {
                    return;
                }
                ui.set_inspector_busy(false);
                match result {
                    Err(error) => ui.set_inspector_error(error.into()),
                    Ok(reply) => {
                        let mut rows = ui.get_inspector_rows().iter().collect::<Vec<_>>();
                        for r in reply["rows"].as_array().unwrap() {
                            let field = |k: &str| {
                                slint::SharedString::from(r[k].as_str().unwrap_or_default())
                            };
                            rows.push(InspectorRow {
                                id: field("id"),
                                title: field("title"),
                                subtitle: field("subtitle"),
                                meta: field("meta"),
                                active: r["active"] == true,
                                failed: r["failed"] == true,
                            });
                        }
                        ui.set_inspector_more(reply["more"] == true);
                        ui.set_inspector_cursor(reply["next_cursor"].to_string().into());
                        ui.set_inspector_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
                    }
                }
            });
        });
    });
}
