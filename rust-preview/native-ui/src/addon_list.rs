//! The list of what Claudex works with on the computer, on that computer's own
//! screen and on the phone that controls it.
use crate::{Addon, App};
use serde_json::{Value, json};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const COCKPIT: i32 = 2;

fn publish(ui: &App, reply: &Value) {
    let Some(items) = reply["addons"].as_array() else {
        // An older computer knows nothing of this.
        ui.set_addons(ModelRc::default());
        return;
    };
    let text = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().to_owned();
    let phone = ui.get_mobile_layout();
    let rows = items.iter().enumerate().map(|(at, row)| {
        // Cockpit is an app to download and open: that takes the computer.
        let away = phone && at as i32 == COCKPIT;
        let installed = row["installed"] == true;
        Addon {
            title: text(row, "title").into(),
            detail: if away && !installed {
                "Tải và cài trên máy tính".into()
            } else {
                text(row, "detail").into()
            },
            installed,
            action: if away {
                String::new()
            } else {
                text(row, "action")
            }
            .into(),
            enabled: row["enabled"] == true,
        }
    });
    let rows: Vec<_> = rows.collect();
    ui.set_addons_ready(
        !rows.is_empty()
            && rows
                .iter()
                .all(|row| row.installed && !row.action.contains("Cập nhật")),
    );
    if !ui.get_addons().iter().eq(rows.iter().cloned()) {
        ui.set_addons(ModelRc::from(Rc::new(VecModel::from(rows))));
    }
    ui.set_addon_busy(reply["busy"] == true);
    ui.set_addon_failed(reply["failed"] == true);
    ui.set_addon_notice(text(reply, "notice").into());
}

pub fn bind(
    app: &App,
    fetch: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static,
) -> slint::Timer {
    let fetch = Arc::new(fetch);
    let asking = Arc::new(AtomicBool::new(false));
    let ask = Rc::new(move |ui: slint::Weak<App>, press: Option<Value>| {
        // A press never gives way to a refresh.
        if asking.swap(true, Ordering::AcqRel) && press.is_none() {
            return;
        }
        let (fetch, asking) = (fetch.clone(), asking.clone());
        std::thread::spawn(move || {
            let pressed = press.is_some();
            let reply = fetch(&press.unwrap_or_else(|| json!({"action":"addons"})));
            let _ = slint::invoke_from_event_loop(move || {
                asking.store(false, Ordering::Release);
                let Some(ui) = ui.upgrade() else { return };
                let error = match &reply {
                    Ok(reply) => reply["error"].as_str().map(str::to_owned),
                    Err(error) => Some(error.clone()),
                };
                match (reply, error) {
                    (Ok(reply), None) => publish(&ui, &reply),
                    (_, Some(error)) if pressed => {
                        ui.set_addon_failed(true);
                        ui.set_addon_notice(error.into());
                    }
                    (Ok(reply), _) => publish(&ui, &reply),
                    // A dropped connection says nothing about the computer.
                    _ => {}
                }
            });
        });
    });
    let (weak, read) = (app.as_weak(), ask.clone());
    app.on_read_addons(move || read(weak.clone(), None));
    let (weak, press) = (app.as_weak(), ask.clone());
    app.on_use_addon(move |at| {
        let Some(ui) = weak.upgrade() else { return };
        let Some(row) = ui.get_addons().row_data(at as usize) else {
            return;
        };
        ui.set_addon_notice("".into());
        ui.set_addon_busy(at != COCKPIT);
        // What the person saw says whether this puts it there or takes it away.
        press(
            weak.clone(),
            Some(json!({"action":"addon_use","addon":at,"installed":row.installed})),
        );
    });
    let weak = app.as_weak();
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(2),
        move || {
            if let Some(ui) = weak.upgrade()
                && ui.get_addon_busy()
            {
                ask(weak.clone(), None);
            }
        },
    );
    timer
}
