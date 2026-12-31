//! Read-only, per-thread inspection. Invalidate pending pages on thread or tab changes.
use crate::{App, InspectorRow};
use serde_json::{Value, json};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{cell::RefCell, rc::Rc, sync::Arc};

thread_local! {
    /// What was loaded, whatever is being looked for in it.
    static LOADED: RefCell<(Vec<InspectorRow>, crate::sift::Sift)> = RefCell::default();
    static REFRESHING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
fn show(ui: &App) {
    let further = LOADED.with_borrow_mut(|(rows, sift)| {
        let only = ui.get_inspector_only();
        let requests = ui.get_inspector_tab() == 2;
        let kept = rows
            .iter()
            .filter(|row| !only || if requests { row.failed } else { row.active })
            .filter(|row| sift.keeps(&[&row.title, &row.subtitle, &row.meta]))
            .cloned()
            .collect::<Vec<_>>();
        let found = kept.len();
        // The same rows told anew stay where they are.
        let shown = ui.get_inspector_rows();
        if shown.row_count() == found && shown.iter().zip(&kept).all(|(a, b)| a.id == b.id) {
            for (at, row) in kept.into_iter().enumerate() {
                if shown.row_data(at).as_ref() != Some(&row) {
                    shown.set_row_data(at, row);
                }
            }
        } else {
            ui.set_inspector_rows(ModelRc::from(Rc::new(VecModel::from(kept))));
        }
        sift.further(found, only)
    });
    if further && ui.get_inspector_error().is_empty() {
        ui.invoke_next_inspector();
    }
}

pub fn bind(ui: &App, fetch: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static) {
    let fetch: Fetch = Arc::new(fetch);
    watch(ui, fetch.clone());
    let target = ui.as_weak();
    ui.on_inspect_session(move |tab| {
        let Some(ui) = target.upgrade() else { return };
        if ui.get_selected_id().is_empty() || !(0..4).contains(&tab) {
            return;
        }
        ui.set_inspector_epoch(ui.get_inspector_epoch().wrapping_add(1));
        // Another list, or the same one opened anew, shows everything.
        if !ui.get_inspector_open() || ui.get_inspector_tab() != tab {
            ui.set_inspector_query("".into());
            ui.set_inspector_only(false);
            ui.set_inspector_reverse(false);
        }
        LOADED.with_borrow_mut(|(rows, sift)| {
            rows.clear();
            sift.look_for(&ui.get_inspector_query());
        });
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
    ui.on_search_inspector(move |query| {
        let Some(ui) = target.upgrade() else { return };
        LOADED.with_borrow_mut(|(_, sift)| sift.look_for(&query));
        show(&ui);
    });
    let target = ui.as_weak();
    let more = fetch.clone();
    ui.on_next_inspector(move || {
        let Some(ui) = target.upgrade() else { return };
        if ui.get_inspector_open() && !ui.get_inspector_busy() && ui.get_inspector_more() {
            ui.set_inspector_busy(true);
            ui.set_inspector_error("".into());
            ask(&ui, more.clone(), false);
        }
    });
    let target = ui.as_weak();
    let asking = Rc::new(std::cell::Cell::new(None::<std::time::Instant>));
    ui.on_refresh_inspector(move || {
        let Some(ui) = target.upgrade() else { return };
        // One question at a time, however slow the way is.
        let waits = |at: std::time::Instant| at.elapsed().as_secs() < 20;
        if ui.get_inspector_busy()
            || LOADED.with_borrow(|(rows, _)| rows.len() > 100)
            || (REFRESHING.get() && asking.get().is_some_and(waits))
        {
            return;
        }
        asking.set(Some(std::time::Instant::now()));
        REFRESHING.set(true);
        ask(&ui, fetch.clone(), true);
    });
}

/// How many of the rows are at work, and the first of them.
fn at_work(reply: &Value) -> Option<(i32, String)> {
    let rows = reply["error"]
        .is_null()
        .then(|| reply["rows"].as_array())??;
    let mut busy = rows.iter().filter(|row| row["active"] == true);
    let first = busy.next();
    let name = first.map_or("", |row| {
        crate::display::agent_wire_title(
            row["kind"].as_str().unwrap_or_default(),
            row["title"].as_str().unwrap_or_default(),
            row["task"].as_str().unwrap_or_default(),
        )
    });
    Some((first.map_or(0, |_| 1 + busy.count() as i32), name.into()))
}

/// Keeps count of what a chat has running, for the line at its end.
fn watch(ui: &App, fetch: Fetch) {
    let weak = ui.as_weak();
    let asking = Arc::new(std::sync::atomic::AtomicBool::new(false));
    ui.on_watch_running(move || {
        use std::sync::atomic::Ordering::AcqRel;
        let Some(ui) = weak.upgrade() else { return };
        let thread = ui.get_selected_id().to_string();
        if thread.is_empty() || !ui.window().is_visible() || asking.swap(true, AcqRel) {
            return;
        }
        let (weak, fetch, asking) = (weak.clone(), fetch.clone(), asking.clone());
        std::thread::spawn(move || {
            let count = |section: &str| {
                let body = json!({"action":"session_inspector","thread":thread,"section":section,
                    "limit":40,"reverse":false,"only":true});
                let reply = fetch(&body).ok()?;
                Some((at_work(&reply)?, reply["at_work"].as_bool()))
            };
            let mut itself = None;
            let tasks = count("tasks").map(|(found, _)| found);
            let agents = count("workers").map(|(found, at_work)| {
                itself = at_work;
                found
            });
            asking.store(false, std::sync::atomic::Ordering::Release);
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if ui.get_selected_id() != thread.as_str() {
                    // Another chat was opened meanwhile and could not ask.
                    return ui.invoke_watch_running();
                }
                let mut worker = ui.get_worker();
                if let Some(active) = itself
                    && worker.id == thread.as_str()
                    && worker.active != active
                {
                    worker.active = active;
                    ui.set_worker(worker);
                }
                if let Some((many, name)) = tasks {
                    ui.set_running_tasks(many);
                    ui.set_running_task(name.into());
                }
                if let Some((many, name)) = agents {
                    ui.set_running_agents(many);
                    ui.set_running_agent(name.into());
                }
            });
        });
    });
}

type Fetch = Arc<dyn Fn(&Value) -> Result<Value, String> + Send + Sync>;

/// Asks for the next page, or once more for all that is shown.
fn ask(ui: &App, fetch: Fetch, again: bool) {
    let target = ui.as_weak();
    let epoch = ui.get_inspector_epoch();
    let section = ["workers", "schedules", "requests", "tasks"][ui.get_inspector_tab() as usize];
    let thread = ui.get_selected_id().to_string();
    let mut body = json!({"action":"session_inspector","thread":thread,"section":section,"limit":if again {LOADED.with_borrow(|(rows, _)| rows.len().clamp(40, 100))} else {40},
                "reverse":ui.get_inspector_reverse(),"only":ui.get_inspector_only()});
    if let Ok(cursor) = serde_json::from_str(ui.get_inspector_cursor().as_str())
        && !again
    {
        body["cursor"] = cursor;
    }
    let weak = target;

    std::thread::spawn(move || {
        let result = fetch(&body).and_then(|reply| {
            if let Some(message) = reply["error"].as_str() {
                return Err(message.to_owned());
            }
            if reply["thread"] != thread || reply["section"] != section || !reply["rows"].is_array()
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
            if again {
                REFRESHING.set(false);
            }
            if !ui.get_inspector_open()
                || ui.get_inspector_epoch() != epoch
                || ui.get_selected_id().as_str() != thread
            {
                return;
            }
            if !again {
                ui.set_inspector_busy(false);
            } else if ui.get_inspector_busy() {
                return; // The next page is on its way.
            }
            match result {
                // What is shown stays; the next one may get through.
                Err(_) if again => {}
                Err(error) => ui.set_inspector_error(error.into()),
                Ok(reply) => {
                    let mut rows = Vec::new();
                    for r in reply["rows"].as_array().unwrap() {
                        let field =
                            |k: &str| slint::SharedString::from(r[k].as_str().unwrap_or_default());
                        rows.push(InspectorRow {
                            id: field("id"),
                            title: crate::display::agent_wire_title(
                                r["kind"].as_str().unwrap_or_default(),
                                r["title"].as_str().unwrap_or_default(),
                                r["task"].as_str().unwrap_or_default(),
                            )
                            .into(),
                            subtitle: if r["kind"] == "Agent" && r["chat"] == true {
                                "Agent".into()
                            } else {
                                field("subtitle")
                            },
                            meta: field("meta"),
                            began: r["began"].as_i64().unwrap_or(0).div_euclid(1000) as i32,
                            when: field("when"),
                            active: r["active"] == true,
                            failed: r["failed"] == true,
                            output: field("output"),
                            chat: r["chat"] == true,
                            kind: field("kind"),
                            updated: r["updated"].as_i64().unwrap_or(0).div_euclid(1000) as i32,
                        });
                    }
                    ui.set_inspector_more(reply["more"] == true);
                    ui.set_inspector_cursor(reply["next_cursor"].to_string().into());
                    LOADED.with_borrow_mut(|(all, _)| {
                        if again {
                            all.clear();
                        }
                        all.extend(rows);
                    });
                    show(&ui);
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_what_is_at_work_is_counted() {
        let reply = json!({"rows":[{"title":"xong","active":false},
            {"title":"dựng","active":true},{"title":"thử","active":true}]});
        assert_eq!(at_work(&reply), Some((2, "dựng".into())));
        assert_eq!(at_work(&json!({"rows":[]})), Some((0, String::new())));
        // Not known is not none.
        assert_eq!(at_work(&json!({"error":"x","rows":[]})), None);
    }
}
