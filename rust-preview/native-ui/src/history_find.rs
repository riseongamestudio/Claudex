//! Search uses an isolated snapshot. The live history model and its scroll
//! anchor keep their identity even when inspecting a hit years in the past.
use crate::{App, SearchHit, display};
use serde_json::{Value, json};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{cell::RefCell, rc::Rc, sync::mpsc, time::Duration};

struct Job {
    ticket: u64,
    thread: String,
    query: String,
    before: Option<u64>,
    advance: bool,
    standing: bool,
}

#[derive(Default)]
struct State {
    ticket: u64,
    before: Option<u64>,
    rows: Vec<Value>,
}

fn make_row(who: &str, at: &str, text: &str) -> SearchHit {
    SearchHit {
        who: who.into(),
        at: display::time_label(at).into(),
        snippet: text.into(),
    }
}

fn choose(ui: &App, state: &State, index: i32) {
    let Some(hit) = state.rows.get(index as usize) else {
        return;
    };
    let mut matched = -1;
    let mut context = Vec::new();
    for row in hit["rows"].as_array().into_iter().flatten() {
        let Some((who, text, _, _, at)) = display::wire(row) else {
            continue;
        };
        if row["pos"] == hit["pos"] {
            matched = context.len() as i32;
        }
        context.push(make_row(&who, &at, &text));
    }
    if matched < 0 {
        ui.set_find_error("Không đọc được tin đã chọn".into());
        return;
    }
    ui.set_find_match(matched);
    ui.set_find_context(ModelRc::from(Rc::new(VecModel::from(context))));
    ui.set_find_selected(index);
}

/// The query as shown, including the word an input method is still composing.
fn needle(ui: &App) -> String {
    format!("{}{}", ui.get_find_query(), ui.get_find_preedit())
        .trim()
        .into()
}

fn receive(ui: &App, state: &mut State, job: Job, response: Result<Value, String>) {
    if state.ticket != job.ticket
        || ui.get_selected_id() != job.thread
        || !ui.get_find_open()
        || needle(ui) != job.query
    {
        return;
    }
    ui.set_find_busy(false);
    let fail = |msg: &str| {
        ui.set_find_error(msg.into());
        ui.set_find_more(false);
    };
    let reply = match response {
        Ok(reply) => reply,
        Err(msg) => return fail(&msg),
    };
    if let Some(error) = reply["error"].as_str() {
        return fail(error);
    }
    let Some(rows) = reply["hits"]
        .as_array()
        .filter(|_| reply["thread"] == job.thread)
    else {
        return fail("Máy tính chưa hỗ trợ tìm kiếm trong phiên");
    };
    ui.set_find_only_recent(reply["only_recent"] == true);
    let mut last = job.before.unwrap_or(u64::MAX);
    for hit in rows {
        let Some(pos) = hit["pos"].as_u64().filter(|n| *n < last) else {
            return fail("Lịch sử đã thay đổi. Hãy tìm lại.");
        };
        if !hit["rows"]
            .as_array()
            .is_some_and(|r| r.iter().any(|v| v["pos"] == pos))
        {
            return fail("Thiếu nội dung tin nhắn");
        }
        last = pos;
    }
    let more = reply["more"] == true;
    let cursor = reply["before"]
        .as_u64()
        .filter(|c| *c > 0 && *c <= last && Some(*c) != job.before);
    if more && (cursor.is_none() || rows.is_empty()) {
        return fail("Không thể đọc trang kết quả tiếp theo");
    }
    let first = state.rows.len();
    let list = ui.get_find_hits();
    let summaries = rows
        .iter()
        .map(|row| {
            make_row(
                row["who"].as_str().unwrap_or_default(),
                row["at"].as_str().unwrap_or_default(),
                row["snippet"].as_str().unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    state.rows.extend(rows.iter().cloned());
    state.before = cursor.filter(|_| more);
    if let Some(model) = list.as_any().downcast_ref::<VecModel<SearchHit>>() {
        model.extend(summaries);
    } else {
        ui.set_find_hits(ModelRc::from(Rc::new(VecModel::from(summaries))));
    }
    ui.set_find_more(more);
    if job.advance && ui.get_find_selected() == first as i32 - 1 {
        choose(ui, state, first as i32);
    }
    if job.standing && !state.rows.is_empty() {
        choose(ui, state, 0);
    }
}

pub fn bind(app: &App, read: impl Fn(&Value) -> Result<Value, String> + Send + 'static) {
    // Coalesce obsolete queries. Only one reader can hold a history snapshot
    // for this window, even during fast typing or a slow remote connection.
    let (submit, jobs) = mpsc::channel::<Job>();
    let (finish, replies) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(mut job) = jobs.recv() {
            for newer in jobs.try_iter() {
                job = newer;
            }
            let mut req = json!({"action":"search_history","thread":job.thread,"session":true,"query":job.query});
            if job.standing {
                req["standing"] = true.into();
            }
            if let Some(cursor) = job.before {
                req["before"] = cursor.into();
            }
            let result = read(&req);
            if finish.send((job, result)).is_err() {
                break;
            }
        }
    });
    let state = Rc::new(RefCell::new(State::default()));
    let view = app.as_weak();
    let store = state.clone();
    let poll = Rc::new(slint::Timer::default());
    let timer = poll.clone();
    let pending = Rc::new(replies);
    let start = Rc::new(move |advance: bool, standing: bool| {
        let Some(ui) = view.upgrade() else { return };
        if !ui.get_find_open()
            || ui.get_selected_id().is_empty()
            || (!standing && needle(&ui).is_empty())
        {
            return;
        }
        let mut s = store.borrow_mut();
        s.ticket += 1;
        let job = Job {
            ticket: s.ticket,
            thread: ui.get_selected_id().to_string(),
            query: needle(&ui),
            before: s.before,
            advance,
            standing,
        };
        ui.set_find_busy(true);
        ui.set_find_error("".into());
        if submit.send(job).is_err() {
            ui.set_find_busy(false);
            ui.set_find_error("Không khởi động được tìm kiếm".into());
            return;
        }
        let (view, store, pending, stop) = (
            view.clone(),
            store.clone(),
            pending.clone(),
            Rc::downgrade(&timer),
        );
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(32),
            move || {
                let Some(ui) = view.upgrade() else { return };
                while let Ok((job, result)) = pending.try_recv() {
                    receive(&ui, &mut store.borrow_mut(), job, result);
                }
                if !ui.get_find_busy()
                    && let Some(timer) = stop.upgrade()
                {
                    timer.stop();
                }
            },
        );
    });
    let store = state.clone();
    let view = app.as_weak();
    let submit = start.clone();
    let delay = slint::Timer::default();
    app.on_find_edited(move |value| {
        let Some(ui) = view.upgrade() else { return };
        delay.stop();
        poll.stop();
        let mut s = store.borrow_mut();
        s.ticket += 1;
        s.rows.clear();
        s.before = None;
        ui.set_find_standing_view(false);
        ui.set_find_query(value.clone());
        ui.set_find_error("".into());
        ui.set_find_hits(ModelRc::default());
        ui.set_find_selected(-1);
        ui.set_find_context(ModelRc::default());
        ui.set_find_match(-1);
        ui.set_find_more(false);
        ui.set_find_only_recent(false);
        ui.set_find_busy(!needle(&ui).is_empty());
        if ui.get_find_busy() {
            let submit = submit.clone();
            delay.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(220),
                move || submit(false, false),
            );
        }
    });
    let view = app.as_weak();
    let load = start.clone();
    app.on_find_next_page(move || {
        if let Some(ui) = view.upgrade()
            && ui.get_find_more()
            && !ui.get_find_busy()
        {
            load(false, false);
        }
    });
    let view = app.as_weak();
    let question = start.clone();
    let view_question = app.as_weak();
    app.on_find_standing(move || {
        if let Some(ui) = view_question.upgrade() {
            // Reuse the isolated context viewer; preserve the live chat's
            // reading position and cancel any pending ordinary query.
            ui.invoke_find_edited("".into());
            ui.set_find_standing_view(true);
            question(false, true);
        }
    });
    app.on_find_choose(move |index| {
        let Some(ui) = view.upgrade() else { return };
        if index == ui.get_find_hits().row_count() as i32
            && ui.get_find_more()
            && !ui.get_find_busy()
        {
            start(true, false);
        } else if index >= 0 {
            choose(&ui, &state.borrow(), index);
        }
    });
}
