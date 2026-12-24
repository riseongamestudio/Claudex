use crate::{Account, App};
use serde_json::{Value, json};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{collections::BTreeSet, path::PathBuf, rc::Rc};

fn rows(items: &[Value], now: i64) -> Vec<Account> {
    items
        .iter()
        .map(|a| {
            let space = a["workspace"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Chưa rõ workspace");
            let quota = |i: usize| {
                a["quota"][i].as_f64().filter(|v| {
                    (0.0..=100.0).contains(v)
                        && a["reset"][i].as_i64().is_none_or(|r| r <= 0 || r > now)
                })
            };
            let short = quota(0).unwrap_or(0.);
            // A week of Codex holds seven five-hour allowances.
            let usable = quota(1).map_or(short, |week| short.min(week * 7.));
            let remaining = |i| {
                quota(i)
                    .map(|v| format!("{v:.1}%"))
                    .unwrap_or_else(|| "—".into())
            };
            Account {
                id: a["id"].as_str().unwrap_or_default().into(),
                name: a["name"].as_str().unwrap_or_default().into(),
                workspace: space.into(),
                status: remaining(0).into(),
                week: remaining(1).into(),
                usable: (usable / 100.) as f32,
                locked: ((short - usable) / 100.) as f32,
                weekly: (quota(1).unwrap_or(0.) / 100.) as f32,
                short_known: quota(0).is_some(),
                week_known: quota(1).is_some(),
                auth_error: a["auth"] == true && a["auth_until"].as_i64().is_some_and(|t| t > now),
                current: a["current"] == true,
            }
        })
        .collect()
}

/// Claude's accounts, or nothing where the computer has no Cockpit Tools.
fn publish_claude(ui: &App, reply: &Value) {
    ui.set_claude_known(reply["accounts"].is_array() || reply["error"].is_string());
    let busy = reply["busy"] == true;
    ui.set_claude_busy(busy);
    ui.set_claude_notice(
        if busy {
            "Đang chuyển tài khoản, Claude Desktop sẽ mở lại…"
        } else {
            reply["failure"]
                .as_str()
                .filter(|text| !text.is_empty())
                .or(reply["error"].as_str())
                .unwrap_or_default()
        }
        .into(),
    );
    let Some(items) = reply["accounts"].as_array() else {
        return;
    };
    let mut rows = rows(items, crate::session_list::now() as i64);
    for row in &mut rows {
        // Claude does not say how its week and its five hours compare.
        row.usable += row.locked;
        row.locked = 0.;
    }
    rows.sort_by_key(|row| !row.current);
    if rows.is_empty() {
        ui.set_claude_notice("Cockpit Tools chưa có tài khoản Claude nào".into());
    }
    if !ui.get_claude_accounts().iter().eq(rows.iter().cloned()) {
        ui.set_claude_accounts(ModelRc::from(Rc::new(VecModel::from(rows))));
    }
}

/// Ask for Claude's accounts when the screen opens, while it stays open, and
/// closely while Claude Desktop changes to another.
pub fn bind_claude(
    app: &App,
    fetch: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static,
) -> slint::Timer {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let fetch = Arc::new(fetch);
    let asking = Arc::new(AtomicBool::new(false));
    let ask = move |ui: slint::Weak<App>, body: Value| {
        // A change the person asked for never gives way to a refresh.
        if asking.swap(true, Ordering::AcqRel) && body["action"] != "claude_switch" {
            return;
        }
        let (fetch, asking) = (fetch.clone(), asking.clone());
        std::thread::spawn(move || {
            let mut failure = None;
            if body["action"] == "claude_switch" {
                failure = match fetch(&body) {
                    Ok(reply) => reply["error"].as_str().map(str::to_owned),
                    Err(error) => Some(error),
                };
            }
            let reply = fetch(&json!({"action":"claude_accounts"}));
            let _ = slint::invoke_from_event_loop(move || {
                asking.store(false, Ordering::Release);
                let Some(ui) = ui.upgrade() else { return };
                // A dropped connection says nothing about the accounts.
                if let Ok(reply) = reply {
                    publish_claude(&ui, &reply);
                }
                if let Some(failure) = failure {
                    ui.set_claude_notice(failure.into());
                }
            });
        });
    };
    let ask = Rc::new(ask);
    let weak = app.as_weak();
    let read = ask.clone();
    app.on_refresh_claude(move || read(weak.clone(), json!({"action":"claude_accounts"})));
    let weak = app.as_weak();
    let change = ask.clone();
    app.on_switch_claude(move |id| {
        if let Some(ui) = weak.upgrade() {
            ui.set_claude_busy(true);
        }
        change(
            weak.clone(),
            json!({"action":"claude_switch","account":id.as_str()}),
        );
    });
    let weak = app.as_weak();
    let mut waited = 0;
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(3),
        move || {
            let Some(ui) = weak.upgrade() else { return };
            waited += 1;
            let shown = ui.window().is_visible()
                && ui.get_current_view() == "accounts"
                && ui.get_account_service() == 1;
            if ui.get_claude_busy() || (shown && waited >= 10) {
                waited = 0;
                ask(weak.clone(), json!({"action":"claude_accounts"}));
            }
        },
    );
    timer
}

pub fn publish(ui: &App, reply: &Value) {
    let Some(items) = reply["accounts"].as_array() else {
        ui.set_account_notice("Không đọc được tài khoản".into());
        return;
    };
    let now = reply["now"]
        .as_i64()
        .unwrap_or_else(|| crate::session_list::now() as i64);
    let rows = rows(items, now);
    let spaces = rows
        .iter()
        .map(|row| row.workspace.to_string())
        .collect::<BTreeSet<_>>();
    ui.set_account_notice(
        if rows.is_empty() {
            "Không có tài khoản"
        } else {
            ""
        }
        .into(),
    );
    let spaces = std::iter::once(String::new())
        .chain(spaces)
        .map(slint::SharedString::from)
        .collect::<Vec<_>>();
    if !ui.get_workspaces().iter().eq(spaces.iter().cloned()) {
        ui.set_workspaces(ModelRc::from(Rc::new(VecModel::from(spaces))));
    }
    if !ui.get_accounts().iter().eq(rows.iter().cloned()) {
        ui.set_accounts(ModelRc::from(Rc::new(VecModel::from(rows))));
    }
}
fn sorted_accounts(
    rows: ModelRc<Account>,
    workspace: slint::SharedString,
    auth: bool,
    query: slint::SharedString,
    order: i32,
    descending: bool,
) -> ModelRc<Account> {
    let needle = query.trim().to_lowercase();
    let mut matched = rows
        .iter()
        .filter(|a| {
            (!auth || a.auth_error)
                && (workspace.is_empty() || workspace == a.workspace)
                && (needle.is_empty()
                    || a.name.to_lowercase().contains(&needle)
                    || a.workspace.to_lowercase().contains(&needle))
        })
        .collect::<Vec<_>>();
    // Sort numeric percentages, keep unknown values last in either direction,
    // and give duplicate email addresses a deterministic order across refreshes.
    matched.sort_by(|a, b| {
        let direction = |v: std::cmp::Ordering| if descending { v.reverse() } else { v };
        let numeric = |ak: bool, bk: bool, av: f32, bv: f32| {
            bk.cmp(&ak).then_with(|| {
                if ak {
                    direction(av.total_cmp(&bv))
                } else {
                    std::cmp::Ordering::Equal
                }
            })
        };
        match order {
            1 => direction(a.workspace.to_lowercase().cmp(&b.workspace.to_lowercase())),
            2 => numeric(
                a.short_known,
                b.short_known,
                a.usable + a.locked,
                b.usable + b.locked,
            ),
            3 => numeric(a.week_known, b.week_known, a.weekly, b.weekly),
            4 => numeric(
                a.short_known && a.week_known,
                b.short_known && b.week_known,
                a.usable,
                b.usable,
            ),
            _ => direction(a.name.to_lowercase().cmp(&b.name.to_lowercase())),
        }
        .then_with(|| a.name.as_str().cmp(b.name.as_str()))
        .then_with(|| a.workspace.as_str().cmp(b.workspace.as_str()))
        .then_with(|| a.id.as_str().cmp(b.id.as_str()))
    });
    ModelRc::from(Rc::new(VecModel::from(matched)))
}
fn save_view(ui: &App, path: &std::path::Path) {
    let value = json!({"workspace":ui.get_workspace().as_str(),"auth_only":ui.get_auth_only(),"order":ui.get_account_order(),"descending":ui.get_account_descending()});
    let tmp = path.with_extension("tmp");
    let save = || -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&tmp, value.to_string())?;
        std::fs::rename(&tmp, path)
    };
    if save().is_err() {
        ui.set_account_notice("Không lưu được tùy chỉnh tài khoản".into());
    }
}

pub fn bind(app: &App, path: PathBuf) {
    if let Some(v) = std::fs::read(&path)
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
    {
        app.set_workspace(v["workspace"].as_str().unwrap_or_default().into());
        app.set_auth_only(v["auth_only"] == true);
        app.set_account_order(
            v["order"]
                .as_i64()
                .filter(|v| (0..=4).contains(v))
                .unwrap_or(0) as i32,
        );
        app.set_account_descending(v["descending"] == true);
    }
    app.on_filtered_accounts(sorted_accounts);
    let weak = app.as_weak();
    let sort_path = path.clone();
    app.on_choose_account_order(move |order, descending| {
        let Some(ui) = weak.upgrade() else { return };
        if !(0..=4).contains(&order) {
            return;
        }
        ui.set_account_order(order);
        ui.set_account_descending(descending);
        save_view(&ui, &sort_path);
    });
    let weak = app.as_weak();
    app.on_choose_filter(move |space, auth| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        ui.set_workspace(space);
        ui.set_auth_only(auth);
        ui.set_filter_open(false);
        save_view(&ui, &path);
    });
}

pub fn bind_requests(
    app: &App,
    fetch: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static,
) {
    use std::sync::Arc;
    use std::sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    };
    let fetch = Arc::new(fetch);
    let epoch = Arc::new(AtomicU64::new(0));
    let cursor = Arc::new(Mutex::new(None::<(i64, i64)>));
    let weak = app.as_weak();
    let generation = epoch.clone();
    let position = cursor.clone();
    app.on_open_requests(move |account| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        generation.fetch_add(1, Ordering::AcqRel);
        *position.lock().unwrap() = None;
        ui.set_request_account(account);
        ui.set_request_rows(ModelRc::from(Rc::new(VecModel::from(Vec::<
            crate::RequestRow,
        >::new()))));
        ui.set_request_error("".into());
        ui.set_request_busy(false);
        ui.set_request_more(true);
        ui.set_requests_open(true);
        ui.invoke_next_requests();
    });
    let weak = app.as_weak();
    app.on_next_requests(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if !ui.get_requests_open() || ui.get_request_busy() || !ui.get_request_more() {
            return;
        }
        let id = ui.get_request_account().id.to_string();
        let mut body = json!({"action":"accounts","account":id});
        let before = *cursor.lock().unwrap();
        if let Some((stamp, k)) = before {
            body["before_stamp"] = stamp.into();
            body["before_id"] = k.into();
        }
        let ticket = epoch.load(Ordering::Acquire);
        ui.set_request_busy(true);
        ui.set_request_error("".into());
        let weak = weak.clone();
        let fetch = fetch.clone();
        let generation = epoch.clone();
        let next = cursor.clone();
        std::thread::spawn(move || {
            let result = fetch(&body).and_then(|reply| {
                let items = reply["requests"]
                    .as_array()
                    .ok_or("Không đọc được nhật ký")?;
                let mut previous = before;
                let mut rows = Vec::new();
                for r in items {
                    let key = (
                        r["stamp"].as_i64().ok_or("Thiếu thời gian")?,
                        r["rowid"].as_i64().ok_or("Thiếu mã yêu cầu")?,
                    );
                    if previous.is_some_and(|v| v <= key)
                        || r["account"].as_str().is_some_and(|v| v != id)
                    {
                        return Err("Trang yêu cầu không khớp".into());
                    }
                    previous = Some(key);
                    let t = r["time"].as_str().unwrap_or_default();
                    let time = t
                        .split_once(" · ")
                        .filter(|(d, _)| d.contains('/'))
                        .map_or_else(|| t.to_string(), |(d, h)| format!("{h} · {d}"));
                    rows.push(crate::RequestRow {
                        time: time.into(),
                        chat: r["chat"].as_str().unwrap_or("Chưa xác định phiên").into(),
                        detail: r["detail"].as_str().unwrap_or_default().into(),
                        code: r["code"].as_str().unwrap_or("—").into(),
                        ok: r["ok"] == true,
                    });
                }
                Ok((rows, previous))
            });
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                if !ui.get_requests_open()
                    || ui.get_request_account().id != id.as_str()
                    || generation.load(std::sync::atomic::Ordering::Acquire) != ticket
                {
                    return;
                }
                ui.set_request_busy(false);
                match result {
                    Ok((rows, position)) => {
                        *next.lock().unwrap() = position;
                        ui.set_request_more(rows.len() == 100);
                        let model = ui.get_request_rows();
                        for row in rows {
                            let _ = model.push_row(row);
                        }
                    }
                    Err(_) => ui.set_request_error("Không tải được lịch sử yêu cầu".into()),
                }
            });
        });
    });
}
