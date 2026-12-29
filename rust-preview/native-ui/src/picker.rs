//! Read the selected thread's actual settings. Only a deliberate effort pick
//! submits the pair. Never apply optimistic labels or replay a lost action.
use crate::App;
use crate::display::model_label;
use serde_json::{Value, json};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
type Rpc = Arc<dyn Fn(&Value) -> Result<Value, String> + Send + Sync>;
fn catalog_model_label(row: &Value) -> String {
    let id = row["model"].as_str().unwrap_or_default();
    let advertised = row["name"]
        .as_str()
        .or_else(|| row["display_name"].as_str())
        .filter(|name| !name.trim().is_empty());
    let candidate = advertised.unwrap_or(id);
    // A relay may advertise the id in `name`; always normalize that case too.
    model_label(candidate)
}

fn state_model_label(state: &Value, id: &str) -> String {
    let advertised = state["model_display_name"]
        .as_str()
        .or_else(|| state["model_name"].as_str())
        .filter(|name| !name.trim().is_empty());
    model_label(advertised.unwrap_or(id))
}
pub(crate) fn title(v: &str) -> String {
    if v == "xhigh" {
        return "Extra High".into();
    }
    let mut it = v.chars();
    it.next()
        .map(|c| c.to_uppercase().to_string() + it.as_str())
        .unwrap_or_default()
}
fn strings(rows: Vec<SharedString>) -> ModelRc<SharedString> {
    ModelRc::from(Rc::new(VecModel::from(rows)))
}
fn inspect(rpc: &Rpc, id: &str, action: &str) -> Result<Value, String> {
    let result = rpc(&json!({"action":action,"thread":id}))?;
    if let Some(err) = result["error"].as_str() {
        return Err(err.to_owned());
    }
    if result["thread"] != id {
        return Err("Kết quả không khớp với phiên".into());
    }
    Ok(result)
}
fn set_state(ui: &App, v: &Value) {
    crate::composer::held(ui, &ui.get_selected_id(), &v["held_messages"]);
    if v.is_null() || v.get("context").is_some() {
        crate::context_window::publish(ui, &v["context"]);
    }
    ui.set_turn_active(v["status"] == "active");
    ui.set_picker_worker(v["managed_private"] == true);
    ui.set_resume_turn(
        v["resume_turn"]
            .as_str()
            .filter(|_| v["status"] != "active")
            .unwrap_or_default()
            .into(),
    );
    let g = &v["goal"];
    if g["threadId"] == ui.get_selected_id().as_str() && !g.is_null() {
        ui.set_goal_status(g["status"].as_str().unwrap_or_default().into());
        ui.set_goal_title(g["objective"].as_str().unwrap_or_default().into());
        ui.set_goal_snapshot(g.to_string().into());
    } else {
        ui.set_goal_status("".into());
        ui.set_goal_title("".into());
        ui.set_goal_snapshot("".into());
        ui.set_goal_visible(false);
    }
    show_access(ui, &v["access"]);
    let model = v["model"].as_str().unwrap_or_default();
    let effort = v["effort"].as_str().unwrap_or_default();
    ui.set_actual_model(model.into());
    ui.set_actual_effort(effort.into());
    ui.set_model_name(if model.is_empty() {
        "Model".into()
    } else {
        state_model_label(v, model).into()
    });
    ui.set_effort_name(if effort.is_empty() {
        "Effort".into()
    } else {
        title(effort).into()
    });
}
fn show_access(ui: &App, access: &Value) {
    let text = if access.is_null() {
        String::new()
    } else {
        access.to_string()
    };
    if ui.get_access_snapshot() == text.as_str() {
        return;
    }
    ui.set_access_snapshot(text.into());
    let choices = access["choices"].as_array().cloned().unwrap_or_default();
    let place =
        |test: &dyn Fn(&Value) -> bool| choices.iter().position(test).map_or(-1, |at| at as i32);
    ui.set_access_index(place(&|row| row["id"] == access["now"]));
    let now = choices
        .iter()
        .find(|row| row["id"] == access["now"])
        .map_or(&access["name"], |row| &row["name"]);
    ui.set_access_now(now.as_str().unwrap_or_default().into());
    ui.set_access_note(access["note"].as_str().unwrap_or_default().into());
    let about = |row: &Value| access_about(row["id"].as_str().unwrap_or_default()).into();
    ui.set_access_about(strings(choices.iter().map(about).collect()));
    ui.set_access_choices(strings(
        choices
            .iter()
            .map(|row| row["name"].as_str().unwrap_or_default().into())
            .collect(),
    ));
}
/// Changes it once and reads it back.
fn change_access(rpc: &Rpc, id: &str, mode: &str) -> Result<Value, String> {
    let state = inspect(rpc, id, "state")?;
    let operation = uuid::Uuid::new_v4().to_string();
    let reply = rpc(&json!({"action":"access","thread":id,"operation":operation,
        "epoch":state["epoch"],"goal":state["goal"],"mode":mode}))?;
    if reply["thread"] != id || reply["operation"] != operation || reply["receipt"] != "accepted" {
        let error = reply["error"].as_str().unwrap_or("Chưa xác nhận thay đổi");
        return Err(error.to_owned());
    }
    let after = inspect(rpc, id, "state")?;
    // Claude Desktop asks the person before a session may do more.
    if after["access"]["now"] != mode && after["access"]["asking"] != mode {
        return Err("Chưa xác nhận được chế độ quyền mới".into());
    }
    Ok(after)
}
/// Shows a model with its levels, at the level named or the nearest it has.
fn select(ui: &App, rows: &[Value], index: usize, effort: &str) {
    let Some(row) = rows.get(index) else { return };
    let labels: Vec<_> = rows.iter().map(catalog_model_label).collect();
    ui.set_model_index(index as i32);
    ui.set_model_family(crate::model_family::family_of(&labels, index));
    ui.set_picked_version(crate::model_family::version_of(&labels[index]).into());
    let levels: Vec<_> = row["efforts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v["value"].as_str())
        .map(title)
        .collect();
    let at = levels.iter().position(|level| level == effort);
    let at = at.unwrap_or_else(|| {
        // Another model may count its levels differently.
        let before = ui.get_effort_index().max(0) as usize;
        before.min(levels.len().saturating_sub(1))
    });
    ui.set_effort_choices(strings(levels.into_iter().map(Into::into).collect()));
    ui.set_effort_index(at as i32);
}
/// What each way of asking means, for whoever has to choose one.
fn access_about(id: &str) -> &'static str {
    match id {
        "plan" => "Chỉ đọc và lên kế hoạch, chưa sửa gì",
        "default" => "Hỏi trước khi sửa tệp hay chạy lệnh",
        "acceptEdits" => "Tự sửa tệp, vẫn hỏi trước khi chạy lệnh",
        "auto" => "Tự làm, chỉ dừng ở việc rủi ro",
        "bypassPermissions" | "full" => "Chạy lệnh và sửa tệp mà không hỏi",
        "ask" => "Hỏi bạn khi cần thêm quyền",
        "review" => "Codex tự xét các yêu cầu thêm quyền",
        _ => "",
    }
}
pub fn bind(ui: &App, call: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static) {
    let rpc: Rpc = Arc::new(call);
    bind_goal(ui, rpc.clone());
    bind_turn(ui, rpc.clone());
    bind_unsend(ui, rpc.clone());
    let catalog = Rc::new(std::cell::RefCell::new(Vec::<Value>::new()));
    let weak = ui.as_weak();
    let request = rpc.clone();
    ui.on_read_settings(move || {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id().to_string();
        let seq = ui.get_picker_generation().wrapping_add(1);
        ui.set_picker_generation(seq);
        ui.set_picker_visible(false);
        ui.set_picker_busy(false);
        ui.set_turn_menu(false);
        ui.set_turn_error("".into());
        set_state(&ui, &Value::Null);
        ui.set_seen_access("".into());
        if id.is_empty() {
            return;
        }
        let w = weak.clone();
        let r = request.clone();
        thread::spawn(move || {
            let result = inspect(&r, &id, "state");
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade()
                    && ui.get_picker_generation() == seq
                    && ui.get_selected_id() == id
                    && !ui.get_turn_busy()
                    && let Ok(v) = result
                {
                    set_state(&ui, &v);
                }
            });
        });
    });
    let weak = ui.as_weak();
    let request = rpc.clone();
    let loaded = catalog.clone();
    ui.on_open_picker(move || {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id().to_string();
        if id.is_empty()
            || ui.get_picker_busy()
            || ui.get_turn_busy()
            || ui.get_goal_busy()
            || ui.get_session_readonly()
        {
            return;
        }
        let seq = ui.get_picker_generation().wrapping_add(1);
        ui.set_picker_generation(seq);
        ui.set_picker_visible(true);
        ui.set_picker_busy(true);
        ui.set_picker_error("".into());
        ui.set_model_choices(ModelRc::default());
        ui.set_effort_choices(ModelRc::default());
        ui.set_model_families(ModelRc::default());
        loaded.borrow_mut().clear();
        let w = weak.clone();
        let r = request.clone();
        thread::spawn(move || {
            let result = inspect(&r, &id, "state").and_then(|state| {
                let models = inspect(&r, &id, "models")?;
                let rows: Vec<_> = models["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|v| {
                        v["model"].is_string()
                            && v["efforts"].as_array().is_some_and(|l| {
                                !l.is_empty() && l.iter().all(|e| e["value"].is_string())
                            })
                    })
                    .cloned()
                    .collect();
                if rows.is_empty() {
                    return Err("Không có model khả dụng".into());
                }
                Ok((state, rows))
            });
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = w.upgrade() else { return };
                if ui.get_picker_generation() != seq || ui.get_selected_id() != id {
                    return;
                }
                // Back/Escape can dismiss the picker while the read is still
                // in flight.  Do not publish a late catalog into a closed
                // surface (or leave its busy flag latched); the next explicit
                // open will start a fresh generation.
                if !ui.get_picker_visible() {
                    ui.set_picker_busy(false);
                    return;
                }
                ui.set_picker_busy(false);
                match result {
                    Err(e) => ui.set_picker_error(e.into()),
                    Ok((state, rows)) => {
                        set_state(&ui, &state);
                        let labels: Vec<_> = rows.iter().map(catalog_model_label).collect();
                        ui.set_model_choices(strings(
                            labels.iter().map(|label| label.into()).collect(),
                        ));
                        ui.set_model_families(crate::model_family::families(&labels));
                        let used = rows.iter().position(|v| v["model"] == state["model"]);
                        let effort = title(&ui.get_actual_effort());
                        select(&ui, &rows, used.unwrap_or(0), &effort);
                        ui.set_model_used(used.map_or(-1, |at| at as i32));
                        let levels = ui.get_effort_choices();
                        let level = levels.iter().position(|level| level == effort.as_str());
                        ui.set_effort_used(level.map_or(-1, |at| at as i32));
                        ui.invoke_set_catalog(serde_json::to_string(&rows).unwrap().into());
                    }
                }
            });
        });
    });
    let loaded = catalog.clone();
    ui.on_set_catalog(move |serialized| {
        *loaded.borrow_mut() = serde_json::from_str(&serialized).unwrap_or_default()
    });
    let loaded = catalog.clone();
    let weak = ui.as_weak();
    ui.on_pick_model(move |idx| {
        if let Some(ui) = weak.upgrade()
            && !ui.get_picker_busy()
        {
            let levels = ui.get_effort_choices();
            let effort = levels
                .row_data(ui.get_effort_index().max(0) as usize)
                .unwrap_or_default();
            select(&ui, &loaded.borrow(), idx as usize, &effort);
        }
    });
    let weak = ui.as_weak();
    let request = rpc.clone();
    ui.on_pick_access(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_picker_busy()
            || ui.get_turn_busy()
            || ui.get_goal_busy()
            || ui.get_session_readonly()
            || !ui.get_picker_visible()
        {
            return;
        }
        let snapshot = ui.get_access_snapshot();
        let access: Value = serde_json::from_str(&snapshot).unwrap_or_default();
        let Some(mode) = access["choices"][index as usize]["id"].as_str() else {
            return;
        };
        if access["now"] == mode {
            ui.set_picker_visible(false);
            return;
        }
        let mode = mode.to_owned();
        let id = ui.get_selected_id().to_string();
        let seq = ui.get_picker_generation();
        ui.set_picker_busy(true);
        ui.set_picker_error("".into());
        let w = weak.clone();
        let r = request.clone();
        thread::spawn(move || {
            let result = change_access(&r, &id, &mode);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = w.upgrade() else { return };
                if ui.get_picker_generation() != seq || ui.get_selected_id() != id {
                    return;
                }
                ui.set_picker_busy(false);
                match result {
                    Ok(state) => {
                        set_state(&ui, &state);
                        ui.set_picker_visible(state["access"]["asking"].is_string());
                    }
                    Err(error) => ui.set_picker_error(error.into()),
                }
            });
        });
    });
    let weak = ui.as_weak();
    ui.on_pick_effort(move|idx|{
        let Some(ui)=weak.upgrade() else{return};
        if ui.get_picker_busy() || ui.get_turn_busy() || ui.get_goal_busy() || ui.get_session_readonly() || !ui.get_picker_visible(){return}
        let rows=catalog.borrow();
        let Some(row)=rows.get(ui.get_model_index() as usize) else{return};
        let Some(effort)=row["efforts"][idx as usize]["value"].as_str().map(str::to_owned) else{return};
        let model=row["model"].as_str().unwrap().to_owned();
        let id=ui.get_selected_id().to_string();
        let seq=ui.get_picker_generation();
        if model==ui.get_actual_model().as_str() && effort==ui.get_actual_effort().as_str(){ui.set_picker_visible(false);return}
        let w=weak.clone();let r=rpc.clone();
        ui.set_picker_busy(true);ui.set_picker_error("".into());
        thread::spawn(move||{
            let result=(||->Result<Value,String>{
                let state=inspect(&r,&id,"state")?;
                let op=uuid::Uuid::new_v4().to_string();
                let reply=r(&json!({"action":"configure","thread":id,"operation":op,"epoch":state["epoch"],"goal":state["goal"],"model":model,"effort":effort}))?;
                if reply["thread"]!=id || reply["operation"]!=op || reply["receipt"]!="accepted"{
                    return Err(reply["error"].as_str().unwrap_or("Chưa xác nhận thay đổi").to_owned())
                }
                let v=inspect(&r,&id,"state")?;
                if v["model"]!=model || v["effort"]!=effort{return Err("Chưa xác nhận được cấu hình mới".into())}
                Ok(v)
            })();
            let _=slint::invoke_from_event_loop(move||{
                let Some(ui)=w.upgrade() else{return};
                if ui.get_picker_generation()!=seq || ui.get_selected_id()!=id{return}
                ui.set_picker_busy(false);
                match result{Ok(v)=>{set_state(&ui,&v);ui.set_picker_visible(false);},Err(e)=>ui.set_picker_error(e.into())}
            });
        });
    });
}

fn bind_goal(ui: &App, rpc: Rpc) {
    let w = ui.as_weak();
    let reading = Rc::new(std::cell::Cell::new(false));
    let lock = reading.clone();
    let read = rpc.clone();
    ui.on_refresh_goal(move || {
        let Some(ui) = w.upgrade() else { return };
        let id = ui.get_selected_id().to_string();
        if id.is_empty()
            || ui.get_session_readonly()
            || ui.get_goal_busy()
            || ui.get_picker_busy()
            || ui.get_turn_busy()
            || lock.replace(true)
        {
            return;
        }
        let seq = ui.get_picker_generation();
        let w = w.clone();
        let r = read.clone();
        thread::spawn(move || {
            let reply = inspect(&r, &id, "state");
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = w.upgrade() else { return };
                ui.invoke_goal_read_finished();
                if ui.get_selected_id() == id
                    && ui.get_picker_generation() == seq
                    && !ui.get_goal_busy()
                    && !ui.get_turn_busy()
                    && let Ok(v) = reply
                {
                    set_state(&ui, &v);
                }
            });
        });
    });
    ui.on_goal_read_finished(move || reading.set(false));
    let w = ui.as_weak();
    ui.on_change_goal(move||{
        let Some(ui)=w.upgrade() else{return};
        if ui.get_goal_busy() || ui.get_turn_busy() || ui.get_picker_busy() || !ui.get_goal_visible() || ui.get_session_readonly(){return}
        let id=ui.get_selected_id().to_string();
        let Ok(before)=serde_json::from_str::<Value>(ui.get_goal_snapshot().as_str()) else{return};
        let enabled=match before["status"].as_str(){
            Some("active")=>false,Some("paused"|"blocked"|"usageLimited"|"usage_limited")=>true,_=>return
        };
        if before["threadId"]!=id{return}
        ui.set_goal_busy(true);
        ui.set_goal_error("".into());
        ui.set_picker_generation(ui.get_picker_generation().wrapping_add(1));
        let w=w.clone();
        let r=rpc.clone();
        thread::spawn(move||{
            let result=(||->Result<Value,String>{
                let state=inspect(&r,&id,"state")?;
                if ["threadId","id","createdAt","updatedAt","objective","status","tokenBudget"].iter().any(|k|state["goal"][*k]!=before[*k]){return Err("Mục tiêu đã thay đổi. Hãy kiểm tra lại.".into())}
                let op=uuid::Uuid::new_v4().to_string();
                let reply=r(&json!({"action":"goal","enabled":enabled,"thread":id,"epoch":state["epoch"],"operation":op,"goal":before}))?;
                if reply["thread"]!=id || reply["operation"]!=op || reply["receipt"]!="accepted"{return Err(reply["error"].as_str().unwrap_or("Chưa xác nhận được thay đổi.").to_owned())}
                let v=inspect(&r,&id,"state")?;
                let after=&v["goal"];
                if after["status"]!= (if enabled{"active"}else{"paused"}) || ["threadId","id","createdAt","objective","tokenBudget"].iter().any(|k|after[*k]!=before[*k]) {return Err("Chưa xác nhận được trạng thái mới.".into())}
                Ok(v)
            })();
            let _=slint::invoke_from_event_loop(move||{
                let Some(ui)=w.upgrade() else{return};
                ui.set_goal_busy(false);
                if ui.get_selected_id()!=id{return}
                match result{Ok(v)=>set_state(&ui,&v),Err(e)=>{ui.set_goal_error(e.into());ui.invoke_refresh_goal();}}
            });
        });
    });
}

const CHANGED: &str = "Trạng thái lượt đã thay đổi. Hãy kiểm tra lại.";

/// The menu says what went wrong. A waiting message was handed over from outside it, and one
/// whose turn ended meanwhile has got there by itself.
fn turn_failed(ui: &App, id: &str, action: &str, error: &str) {
    if action == "now" {
        if error == CHANGED {
            return;
        }
        crate::composer::handing(ui, id, false);
    }
    // Another chat is open by now, and has nothing to do with it.
    if ui.get_selected_id() != id {
        return;
    }
    if action == "now" {
        ui.set_turn_menu(true);
    }
    ui.set_turn_error(error.into());
}

fn validate_turn(state: &Value, action: &str, active: bool, resume: &str) -> Result<(), String> {
    if state["epoch"].as_str().is_none_or(str::is_empty) || !state["status"].is_string() {
        return Err("Chưa đọc được trạng thái phiên.".into());
    }
    if state["pending"].as_str().is_some_and(|s| !s.is_empty()) {
        return Err("Có thao tác chưa rõ kết quả. Kiểm tra trong Codex trước khi thử lại.".into());
    }
    let now_active = state["status"] == "active";
    let valid = match action {
        "stop" | "now" => active && now_active,
        "resume" => {
            !active
                && !now_active
                && !resume.is_empty()
                && state["resume_turn"].as_str() == Some(resume)
        }
        "compact" => !active && !now_active,
        _ => false,
    };
    if valid { Ok(()) } else { Err(CHANGED.into()) }
}

fn submit_turn(
    rpc: &Rpc,
    id: &str,
    action: &str,
    resume: &str,
    state: &Value,
) -> Result<Value, String> {
    let operation = uuid::Uuid::new_v4().to_string();
    // Submit exactly once. A lost response only permits a read of this same
    // operation's receipt; it never creates another request or operation ID.
    let reply = rpc(&json!({
        "action":action,"thread":id,"operation":operation,
        "epoch":state["epoch"],"goal":state["goal"],"turn":resume
    }));
    // Refused before anything was done, and only this reply says why: the
    // receipt keeps no more than that it was.
    if let Ok(v) = &reply
        && v["thread"] == id
        && v["operation"] == operation
        && v["receipt"] == "rejected"
    {
        let why = v["error"].as_str().unwrap_or("Thao tác bị từ chối.");
        return Err(why.to_owned());
    }
    let receipt = rpc(&json!({"action":"receipt","thread":id,"operation":operation}));
    let accepted = match &receipt {
        Ok(v) => v["thread"] == id && v["operation"] == operation && v["receipt"] == "accepted",
        // The mutation response itself is also a durable operation receipt.
        Err(_) => reply.as_ref().is_ok_and(|v| {
            v["thread"] == id && v["operation"] == operation && v["receipt"] == "accepted"
        }),
    };
    if !accepted {
        let error = receipt
            .as_ref()
            .ok()
            .and_then(|v| v["error"].as_str())
            .or_else(|| reply.as_ref().ok().and_then(|v| v["error"].as_str()))
            .unwrap_or("Chưa rõ kết quả. Kiểm tra trong Codex trước khi thử lại.");
        return Err(error.to_owned());
    }
    inspect(rpc, id, "state")
        .map_err(|e| format!("Đã nhận thao tác, chưa đọc được trạng thái mới: {e}"))
}

/// Takes a message back that Claude has not read yet, to be written again.
fn unsend_receipt(reply: &Value, operation: &str) -> Result<(), String> {
    if reply["operation"] == operation && reply["receipt"] == "accepted" {
        return match reply["native"]["queue_status"].as_str() {
            Some("removed") => Ok(()),
            Some("already_delivered") => Err("claudex:already_delivered".into()),
            // An accepted operation alone does not prove it removed a message.
            // A recovered receipt may have lost the typed plugin result.
            _ => Err("claudex:unsend_unconfirmed".into()),
        };
    }
    Err(reply["error"]
        .as_str()
        .unwrap_or("Chưa rút lại được tin này.")
        .to_owned())
}
fn bind_unsend(ui: &App, rpc: Rpc) {
    let weak = ui.as_weak();
    ui.on_unsend(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id().to_string();
        let Some(said) = crate::composer::leaving(&ui, index) else {
            return;
        };
        let (weak, rpc) = (weak.clone(), rpc.clone());
        thread::spawn(move || {
            let done = inspect(&rpc, &id, "state").and_then(|state| {
                let operation = uuid::Uuid::new_v4().to_string();
                let reply = rpc(&json!({"action":"unsend","thread":id,"operation":operation,
                    "epoch":state["epoch"],"message_id":said}))?;
                unsend_receipt(&reply, &operation)
            });
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    let error = done.err().unwrap_or_default();
                    ui.invoke_unsent(id.into(), said.into(), error.into());
                }
            });
        });
    });
}

fn bind_turn(ui: &App, rpc: Rpc) {
    let weak = ui.as_weak();
    // This lock survives changing the selected thread. Do not clear it on a
    // navigation callback while an operation may still be in flight.
    let in_flight = Arc::new(AtomicBool::new(false));
    ui.on_turn_action(move |action| {
        let Some(ui) = weak.upgrade() else { return };
        let action = action.to_string();
        let id = ui.get_selected_id().to_string();
        if !matches!(action.as_str(), "stop" | "now" | "resume" | "compact")
            || id.is_empty()
            || ui.get_session_readonly()
            || ui.get_turn_busy()
            || ui.get_goal_busy()
            || ui.get_picker_busy()
            || in_flight.load(Ordering::Acquire)
        {
            return;
        }
        let active = ui.get_turn_active();
        let resume = ui.get_resume_turn().to_string();
        let seq = ui.get_picker_generation();
        in_flight.store(true, Ordering::Release);
        ui.set_turn_busy(true);
        // Handing a waiting message over is asked for beside it, not in the menu.
        ui.set_turn_menu(action != "now");
        if action == "now" {
            crate::composer::handing(&ui, &id, true);
            // Should it never get there, it can be asked for again.
            let (weak, id) = (weak.clone(), id.clone());
            slint::Timer::single_shot(crate::composer::HANDING, move || {
                if let Some(ui) = weak.upgrade() {
                    crate::composer::handing(&ui, &id, false);
                }
            });
        }
        ui.set_turn_error("".into());
        let w = weak.clone();
        let r = rpc.clone();
        let lock = in_flight.clone();
        thread::spawn(move || {
            let state = inspect(&r, &id, "state").and_then(|state| {
                validate_turn(&state, &action, active, &resume)?;
                Ok(state)
            });
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = w.upgrade() else { return };
                // What was asked for in a chat is done there, whichever is open by then;
                // its own state, just read, says whether it still can be.
                let here = ui.get_selected_id() == id && ui.get_picker_generation() == seq;
                let state = match state {
                    Ok(state) => state,
                    Err(error) => {
                        lock.store(false, Ordering::Release);
                        ui.set_turn_busy(false);
                        turn_failed(&ui, &id, &action, &error);
                        ui.invoke_refresh_goal();
                        return;
                    }
                };
                // Validate on the UI thread after the read, immediately before
                // dispatch: what the open chat shows may have moved on.
                if here
                    && (ui.get_turn_active() != active
                        || (action == "resume" && ui.get_resume_turn() != resume)
                        || ui.get_goal_busy()
                        || ui.get_picker_busy())
                {
                    lock.store(false, Ordering::Release);
                    ui.set_turn_busy(false);
                    turn_failed(&ui, &id, &action, CHANGED);
                    ui.invoke_refresh_goal();
                    return;
                }
                let w = w.clone();
                thread::spawn(move || {
                    let result = submit_turn(&r, &id, &action, &resume, &state);
                    let _ = slint::invoke_from_event_loop(move || {
                        lock.store(false, Ordering::Release);
                        let Some(ui) = w.upgrade() else { return };
                        ui.set_turn_busy(false);
                        if ui.get_selected_id() != id || ui.get_picker_generation() != seq {
                            if let Err(error) = result {
                                turn_failed(&ui, &id, &action, &error);
                            }
                            ui.invoke_read_settings();
                            return;
                        }
                        match result {
                            Ok(state) => {
                                set_state(&ui, &state);
                                ui.set_turn_menu(false);
                            }
                            Err(error) => {
                                turn_failed(&ui, &id, &action, &error);
                                ui.invoke_refresh_goal();
                            }
                        }
                    });
                });
            });
        });
    });
}

#[cfg(test)]
mod turn_tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn a_draft_is_restored_only_for_a_typed_removed_delivery_receipt() {
        let receipt = |status: Option<&str>| json!({"operation":"op","receipt":"accepted","native":{"queue_status":status}});
        assert!(unsend_receipt(&receipt(Some("removed")), "op").is_ok());
        assert_eq!(
            unsend_receipt(&receipt(Some("already_delivered")), "op").unwrap_err(),
            "claudex:already_delivered"
        );
        assert_eq!(
            unsend_receipt(&receipt(None), "op").unwrap_err(),
            "claudex:unsend_unconfirmed"
        );
        assert!(unsend_receipt(&receipt(Some("removed")), "another-operation").is_err());
    }

    #[test]
    fn turn_preflight_rejects_changed_resume_active_compact_and_uncertain_operation() {
        let state = json!({"epoch":"e","status":"idle","resume_turn":"old"});
        assert!(validate_turn(&state, "resume", false, "old").is_ok());
        assert!(validate_turn(&state, "resume", false, "new").is_err());
        assert!(validate_turn(&state, "stop", true, "").is_err());
        assert!(validate_turn(&state, "compact", false, "").is_ok());
        let active = json!({"epoch":"e","status":"active"});
        assert!(validate_turn(&active, "stop", true, "").is_ok());
        assert!(validate_turn(&active, "compact", false, "").is_err());
        let pending = json!({"epoch":"e","status":"idle","pending":"unresolved"});
        assert!(validate_turn(&pending, "compact", false, "").is_err());
        assert!(validate_turn(&Value::Null, "compact", false, "").is_err());
    }

    #[test]
    fn lost_action_response_only_reads_same_operation_receipt_and_state() {
        let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
        let recorded = calls.clone();
        let rpc: Rpc = Arc::new(move |request| {
            recorded.lock().unwrap().push(request.clone());
            match request["action"].as_str().unwrap() {
                "resume" => Err("lost response".into()),
                "receipt" => Ok(json!({"thread":request["thread"],
                    "operation":request["operation"],"receipt":"accepted"})),
                "state" => Ok(json!({"thread":"thread","epoch":"e","status":"active"})),
                _ => panic!("unexpected request"),
            }
        });
        let result = submit_turn(
            &rpc,
            "thread",
            "resume",
            "interrupted",
            &json!({"epoch":"e","goal":null}),
        )
        .unwrap();
        assert_eq!(result["status"], "active");
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0]["action"], "resume");
        assert_eq!(calls[0]["turn"], "interrupted");
        assert_eq!(calls[1]["action"], "receipt");
        assert_eq!(calls[0]["operation"], calls[1]["operation"]);
        assert_eq!(calls[2]["action"], "state");
    }

    #[test]
    fn access_is_sent_once_and_read_back() {
        for (now, asking, changed) in [
            ("full", Value::Null, true),
            ("ask", Value::Null, false),
            ("ask", json!("full"), true),
        ] {
            let sent = Arc::new(Mutex::new(0));
            let count = sent.clone();
            let rpc: Rpc = Arc::new(move |request| {
                Ok(match request["action"].as_str().unwrap() {
                    "state" => {
                        json!({"thread":"t","epoch":"e","access":{"now":now,"asking":asking}})
                    }
                    "access" => {
                        *count.lock().unwrap() += 1;
                        assert_eq!(request["mode"], "full");
                        json!({"thread":"t","operation":request["operation"],"receipt":"accepted"})
                    }
                    other => panic!("unexpected {other}"),
                })
            });
            let result = change_access(&rpc, "t", "full");
            assert_eq!(result.is_ok(), changed);
            assert_eq!(*sent.lock().unwrap(), 1);
        }
    }

    #[test]
    fn a_refusal_says_why() {
        let rpc: Rpc = Arc::new(|request| {
            let mut reply = json!({"thread":request["thread"],
                "operation":request["operation"],"receipt":"rejected"});
            reply["error"] = json!(match request["action"].as_str().unwrap() {
                "compact" => "Phiên đang ngủ.",
                _ => "Thao tác bị từ chối.",
            });
            Ok(reply)
        });
        let state = json!({"epoch":"e","goal":null});
        let error = submit_turn(&rpc, "thread", "compact", "", &state).unwrap_err();
        assert_eq!(error, "Phiên đang ngủ.");
    }

    #[test]
    fn uncertain_receipt_never_resends_and_says_so_plainly() {
        let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
        let recorded = calls.clone();
        let rpc: Rpc = Arc::new(move |request| {
            recorded.lock().unwrap().push(request.clone());
            match request["action"].as_str().unwrap() {
                "compact" => Err("lost response".into()),
                "receipt" => Ok(json!({"thread":request["thread"],
                    "operation":request["operation"],"receipt":"uncertain"})),
                _ => panic!("uncertain operation must not be retried"),
            }
        });
        let error = submit_turn(
            &rpc,
            "thread",
            "compact",
            "",
            &json!({"epoch":"e","goal":null}),
        )
        .unwrap_err();
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["operation"], calls[1]["operation"]);
        assert!(error.starts_with("Chưa rõ kết quả"));
        assert!(!error.contains(calls[0]["operation"].as_str().unwrap()));
    }
}
