//! Per-thread FIFO for desktop Ctrl+Enter and explicit reconnecting sends. Queue data is private to
//! this installation. Sending always uses the existing ledger and operation ID.
use super::*;
use crate::App;
use rusqlite::params;
use slint::{ComponentHandle, Model, Timer, TimerMode};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::mpsc,
    thread as worker,
    time::Instant,
};

#[derive(Clone)]
struct Item {
    id: String,
    thread: String,
    text: String,
    files: Vec<PathBuf>,
    error: String,
}
struct Queue {
    db: Connection,
    entries: Vec<Item>,
    checking: HashSet<String>,
    sending: HashSet<String>,
    idle: HashMap<String, String>,
}
enum Event {
    Checked(String, Option<String>),
    Finished(String, Result<bool, String>),
}

impl Queue {
    fn open(path: &std::path::Path) -> Result<Self, String> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        let db = Connection::open(path).map_err(|e| e.to_string())?;
        db.busy_timeout(Duration::from_millis(50))
            .map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA secure_delete=ON; CREATE TABLE IF NOT EXISTS queue(id TEXT PRIMARY KEY,thread TEXT NOT NULL,body TEXT NOT NULL,files TEXT NOT NULL,error TEXT NOT NULL DEFAULT '');").map_err(|e|e.to_string())?;
        let mut entries = Vec::new();
        {
            let mut stmt = db
                .prepare("SELECT id,thread,body,files,error FROM queue ORDER BY rowid")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (id, thread, text, paths, error) = row.map_err(|e| e.to_string())?;
                valid_thread(&thread)?;
                operation(&json!({"operation":id}))?;
                let files =
                    serde_json::from_str(&paths).map_err(|_| "Không đọc được tệp chờ gửi")?;
                entries.push(Item {
                    id,
                    thread,
                    text,
                    files,
                    error,
                });
            }
        }
        Ok(Self {
            db,
            entries,
            checking: Default::default(),
            sending: Default::default(),
            idle: Default::default(),
        })
    }
    fn add(&mut self, id: &str, body: String, files: Vec<PathBuf>) -> Result<(), String> {
        valid_thread(id)?;
        if (body.trim().is_empty() && files.is_empty())
            || body.chars().count() > 32000
            || body.contains('\0')
        {
            return Err("Tin trống hoặc vượt 32.000 ký tự".into());
        }
        let item = Item {
            id: uuid::Uuid::new_v4().to_string(),
            thread: id.into(),
            text: body,
            files,
            error: String::new(),
        };
        let paths = serde_json::to_string(&item.files).map_err(|_| "Đường dẫn không hợp lệ")?;
        self.db
            .execute(
                "INSERT INTO queue(id,thread,body,files) VALUES(?,?,?,?)",
                params![item.id, item.thread, item.text, paths],
            )
            .map_err(|_| "Không lưu được hàng đợi")?;
        self.entries.push(item);
        Ok(())
    }
    fn remove(&mut self, id: &str) -> Result<(), String> {
        if self.sending.contains(id) {
            return Err("Tin đang gửi, không thể bỏ".into());
        }
        self.db
            .execute("DELETE FROM queue WHERE id=?", [id])
            .map_err(|_| "Không cập nhật được hàng đợi")?;
        self.entries.retain(|v| v.id != id);
        self.idle.remove(id);
        self.checking.remove(id);
        Ok(())
    }
    fn show(&self, ui: &App) {
        let thread = ui.get_selected_id();
        let mut rows = self.entries.iter().filter(|e| e.thread == thread.as_str());
        let first = rows.next();
        let count = if first.is_some() { 1 + rows.count() } else { 0 };
        let preview = first
            .map(|e| {
                let body = crate::display::preview_text(&e.text);
                let label = if body.trim().is_empty() {
                    format!("{} tệp", e.files.len())
                } else {
                    body.split_whitespace().collect::<Vec<_>>().join(" ")
                };
                let state = if self.sending.contains(&e.id) {
                    "Đang gửi · "
                } else if !e.error.is_empty() {
                    &e.error
                } else {
                    ""
                };
                format!("{state}{}", label.chars().take(120).collect::<String>())
            })
            .unwrap_or_default();
        ui.set_queued_preview(preview.into());
        ui.set_queued_count(count as i32);
    }
    fn next_checks(&mut self) -> Vec<(String, String)> {
        let mut heads = HashSet::new();
        let mut jobs = Vec::new();
        for e in &self.entries {
            if !heads.insert(&e.thread)
                || !e.error.is_empty()
                || self.sending.contains(&e.id)
                || !self.checking.insert(e.id.clone())
            {
                continue;
            }
            jobs.push((e.id.clone(), e.thread.clone()));
        }
        jobs
    }
    fn checked(&mut self, id: &str, epoch: Option<String>) -> Option<(Item, String)> {
        if !self.checking.remove(id) {
            return None;
        }
        let Some(epoch) = epoch else {
            self.idle.remove(id);
            return None;
        };
        if self.idle.insert(id.into(), epoch.clone()).as_ref() != Some(&epoch) {
            return None;
        }
        self.idle.remove(id);
        let item = self.entries.iter().find(|v| v.id == id)?.clone();
        self.sending.insert(id.into());
        Some((item, epoch))
    }
    fn finish(&mut self, id: &str, result: Result<bool, String>) {
        self.sending.remove(id);
        let err = match result {
            Ok(false) => return, // no mutation, newly busy or relay reconnected
            Ok(true) => match self.remove(id) {
                Ok(()) => return,
                Err(_) => "Đã gửi, chưa cập nhật được hàng đợi".into(),
            },
            Err(msg) => msg,
        };
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.error = format!("{err} · ");
            let _ = self
                .db
                .execute("UPDATE queue SET error=? WHERE id=?", params![e.error, id]);
        }
    }
}

fn idle_epoch(id: &str) -> Option<String> {
    let relay = Relay::of(id).ok()?;
    // A running Claude without its plugin is reconnecting, not a sleeping
    // Desktop session that the established wake route may control.
    if relay.claude && !crate::claude_host::linked(id) && crate::data::claude::asleep(id).is_none()
    {
        return None;
    }
    let state = relay.state(id).ok()?;
    (state["status"]["type"] == "idle" && state["epoch"] == relay.epoch).then_some(relay.epoch)
}

fn deliver(item: &Item, epoch: &str) -> Result<bool, String> {
    let db = ledger()?;
    if let Some(prior) = receipt(&db, &item.thread, &item.id)? {
        return match prior.as_str() {
            "accepted" => Ok(true),
            "rejected" => Err("Tin bị từ chối".into()),
            _ => Err("Chưa rõ kết quả, hãy kiểm tra lịch sử".into()),
        };
    }
    let local = host::local_files(&item.files)?;
    let mut body = host::local_body(&item.text, &local)?;
    let Ok(relay) = Relay::of(&item.thread) else {
        return Ok(false);
    };
    if relay.epoch != epoch {
        return Ok(false);
    }
    if relay
        .prepare_http("/v1/status", None)
        .and_then(Prepared::submit)
        .is_ok_and(|s| s["idle_preflight_messages"] == true)
    {
        body["idle_only"] = json!(true);
    }
    let payload = body.to_string();
    let result = perform_inner(
        &item.thread,
        &item.id,
        epoch,
        "/v1/message",
        body,
        &payload,
        true,
    );
    match result {
        Ok(reply) if reply["receipt"] == "accepted" => {
            #[cfg(any(windows, target_os = "macos"))]
            if !item.files.is_empty() {
                crate::desktop_media::remember(&item.thread, &item.files);
            }
            Ok(true)
        }
        Ok(reply) if reply["receipt"] == "rejected" => {
            Err(reply["error"].as_str().unwrap_or("Tin bị từ chối").into())
        }
        Err(_) if receipt(&db, &item.thread, &item.id)?.is_none() => Ok(false),
        _ => Err("Chưa rõ kết quả, hãy kiểm tra lịch sử".into()),
    }
}

/// The one queue of this computer, and the windows that show it.
pub struct Outbox {
    timer: Rc<Timer>,
    queue: Option<Rc<RefCell<Queue>>>,
    windows: Rc<RefCell<Vec<slint::Weak<App>>>>,
}

pub fn bind(ui: &App, path: PathBuf, after_enqueue: impl Fn(&App) + 'static) -> Outbox {
    let queue = Queue::open(&path).ok();
    let restored = queue.as_ref().is_some_and(|q| !q.entries.is_empty());
    let outbox = Outbox {
        timer: Rc::new(Timer::default()),
        queue: queue.map(|q| Rc::new(RefCell::new(q))),
        windows: Default::default(),
    };
    join(ui, &outbox, after_enqueue);
    if let Some(queue) = &outbox.queue {
        deliver_waiting(&outbox, queue.clone());
    }
    if !restored {
        outbox.timer.stop();
    }
    outbox
}

/// A window on the queue. However many there are, only the one queue sends.
pub fn join(ui: &App, outbox: &Outbox, after_enqueue: impl Fn(&App) + 'static) {
    ui.set_durable_queue(true);
    let Some(shared) = outbox.queue.clone() else {
        let weak = ui.as_weak();
        ui.on_queue_message(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.set_attachment_notice("Không mở được hàng đợi".into())
            }
        });
        return;
    };
    outbox.windows.borrow_mut().push(ui.as_weak());
    let wake = outbox.timer.clone();
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_queue_message(move |text| {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id();
        let reconnecting = ui.get_sessions().iter().any(|session| {
            session.id == id
                && session.reconnecting
                && !session.control
                && matches!(session.kind.as_str(), "Claude" | "Claude CLI")
        });
        let allowed = reconnecting
            || ui
                .get_sessions()
                .iter()
                .any(|session| session.id == id && session.control);
        if !allowed
            || !ui.get_history_ready()
            || !ui.get_outgoing().is_empty()
            || (ui.get_session_readonly() && !reconnecting)
        {
            return;
        }
        let files = ui
            .get_draft_files()
            .iter()
            .map(|f| PathBuf::from(f.path.as_str()))
            .collect();
        let result = store.borrow_mut().add(
            ui.get_selected_id().as_str(),
            crate::composer::wire_text(&ui, &text),
            files,
        );
        match result {
            Ok(()) => {
                after_enqueue(&ui);
                if !wake.running() {
                    wake.restart();
                }
                store.borrow().show(&ui);
            }
            Err(error) => ui.set_attachment_notice(error.into()),
        }
    });
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_refresh_queue(move |_| {
        if let Some(ui) = weak.upgrade() {
            store.borrow().show(&ui)
        }
    });
    let store = shared;
    let weak = ui.as_weak();
    ui.on_cancel_queued(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut q = store.borrow_mut();
        let head = q
            .entries
            .iter()
            .find(|item| item.thread == ui.get_selected_id().as_str())
            .map(|e| e.id.clone());
        if let Some(id) = head {
            if let Err(err) = q.remove(&id) {
                ui.set_attachment_notice(err.into());
            }
            q.show(&ui);
        }
    });
}

fn deliver_waiting(outbox: &Outbox, shared: Rc<RefCell<Queue>>) {
    let (tx, rx) = mpsc::channel();
    let windows = outbox.windows.clone();
    let mut check_at = Instant::now();
    let timer_stop = Rc::downgrade(&outbox.timer);
    let tick = move || {
        let mut q = shared.borrow_mut();
        if q.entries.is_empty() {
            if let Some(t) = timer_stop.upgrade() {
                t.stop();
            }
            return;
        }
        for event in rx.try_iter() {
            match event {
                Event::Checked(id, epoch) => {
                    if let Some((item, epoch)) = q.checked(&id, epoch) {
                        let tx = tx.clone();
                        worker::spawn(move || {
                            let result = deliver(&item, &epoch);
                            let _ = tx.send(Event::Finished(id, result));
                        });
                    }
                }
                Event::Finished(id, result) => {
                    q.finish(&id, result);
                    check_at = Instant::now() + Duration::from_millis(900);
                }
            }
            windows.borrow_mut().retain(|ui| {
                let ui = ui.upgrade();
                if let Some(ui) = &ui {
                    q.show(ui);
                }
                ui.is_some()
            });
        }
        if Instant::now() >= check_at {
            check_at = Instant::now() + Duration::from_millis(1100);
            for (id, thread) in q.next_checks() {
                let tx = tx.clone();
                worker::spawn(move || {
                    let _ = tx.send(Event::Checked(id, idle_epoch(&thread)));
                });
            }
        }
    };
    let pace = Duration::from_millis(300);
    outbox.timer.start(TimerMode::Repeated, pace, tick);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifo_survives_restart_but_never_resends_an_uncertain_head() {
        let path =
            std::env::temp_dir().join(format!("claudex-queue-{}.sqlite", uuid::Uuid::new_v4()));
        let thread = uuid::Uuid::new_v4().to_string();
        let other = uuid::Uuid::new_v4().to_string();
        let mut q = Queue::open(&path).unwrap();
        q.add(&thread, "Một".into(), vec!["ảnh.png".into()])
            .unwrap();
        q.add(&thread, "Hai".into(), vec![]).unwrap();
        q.add(&other, "Khác".into(), vec![]).unwrap();
        let first = q.entries[0].id.clone();
        let second = q.entries[1].id.clone();
        let third = q.entries[2].id.clone();
        drop(q);
        let mut q = Queue::open(&path).unwrap();
        assert_eq!(
            q.next_checks(),
            [(first.clone(), thread.clone()), (third.clone(), other)]
        );
        q.remove(&third).unwrap();
        assert!(q.checked(&third, Some("a".into())).is_none());
        for epoch in [Some("a"), None, Some("a"), Some("b")] {
            assert!(q.checked(&first, epoch.map(str::to_owned)).is_none());
            assert_eq!(q.next_checks().len(), 1);
        }
        let (item, _) = q.checked(&first, Some("b".into())).unwrap();
        assert_eq!(item.text, "Một");
        assert_eq!(item.files, [PathBuf::from("ảnh.png")]);
        assert!(q.remove(&first).is_err());
        assert!(q.next_checks().is_empty());
        q.finish(&first, Ok(true));
        assert_eq!(q.next_checks(), [(second.clone(), thread)]);
        q.finish(&second, Err("Chưa rõ".into()));
        drop(q);
        let mut q = Queue::open(&path).unwrap();
        assert!(q.next_checks().is_empty());
        assert_eq!(q.entries[0].id, second);
        drop(q);
        fs::remove_file(path).unwrap();
    }
}
