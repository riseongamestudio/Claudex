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
    // Empty for explicit Ctrl+Enter. A nonempty seal binds a normal Send
    // to its original route and body after a proven pre-dispatch outage.
    seal: String,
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
    /// History may settle a lost ACK only when it carries our exact operation
    /// UUID. Text, timestamps, source offsets and attachment names are not a
    /// receipt: two deliberate sends can have all of those in common.
    fn reconcile_history(&mut self, thread: &str, operations: &HashSet<String>) -> usize {
        let accepted: Vec<_> = self
            .entries
            .iter()
            .filter(|item| item.thread == thread && operations.contains(&item.id))
            .map(|item| item.id.clone())
            .collect();
        let mut retired = 0;
        for id in accepted {
            // This is positive delivery evidence even if a worker is still
            // awaiting its transport response. Its late result must not revive
            // or mutate a retired entry.
            self.sending.remove(&id);
            if self.remove(&id).is_ok() {
                retired += 1;
            }
        }
        retired
    }

    fn open(path: &std::path::Path) -> Result<Self, String> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        let db = Connection::open(path).map_err(|e| e.to_string())?;
        db.busy_timeout(Duration::from_millis(50))
            .map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA secure_delete=ON; CREATE TABLE IF NOT EXISTS queue(id TEXT PRIMARY KEY,thread TEXT NOT NULL,body TEXT NOT NULL,files TEXT NOT NULL,error TEXT NOT NULL DEFAULT '');").map_err(|e|e.to_string())?;
        if db.prepare("SELECT seal FROM queue LIMIT 0").is_err() {
            db.execute(
                "ALTER TABLE queue ADD COLUMN seal TEXT NOT NULL DEFAULT ''",
                [],
            )
            .map_err(|_| "Không cập nhật được hàng đợi")?;
        }
        let mut entries = Vec::new();
        {
            let mut stmt = db
                .prepare("SELECT id,thread,body,files,error,seal FROM queue ORDER BY rowid")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (id, thread, text, paths, error, seal) = row.map_err(|e| e.to_string())?;
                valid_thread(&thread)?;
                operation(&json!({"operation":id}))?;
                let files =
                    serde_json::from_str(&paths).map_err(|_| "Không đọc được tệp chờ gửi")?;
                entries.push(Item {
                    id,
                    thread,
                    text,
                    files,
                    seal,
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
        self.enqueue(
            id,
            uuid::Uuid::new_v4().to_string(),
            body,
            files,
            String::new(),
        )
    }
    fn enqueue(
        &mut self,
        id: &str,
        op: String,
        body: String,
        files: Vec<PathBuf>,
        seal: String,
    ) -> Result<(), String> {
        valid_thread(id)?;
        let op = operation(&json!({"operation":op}))?;
        if !seal.is_empty()
            && (seal.len() != 64 || !seal.as_bytes().iter().all(u8::is_ascii_hexdigit))
        {
            return Err("Thông tin tin chờ không hợp lệ.".into());
        }
        if (body.trim().is_empty() && files.is_empty())
            || body.chars().count() > 32000
            || body.contains('\0')
        {
            return Err("Tin trống hoặc vượt 32.000 ký tự".into());
        }
        let item = Item {
            id: op,
            seal,
            thread: id.into(),
            text: body,
            files,
            error: String::new(),
        };
        let paths = serde_json::to_string(&item.files).map_err(|_| "Đường dẫn không hợp lệ")?;
        self.db
            .execute(
                "INSERT INTO queue(id,thread,body,files,seal) VALUES(?,?,?,?,?)",
                params![item.id, item.thread, item.text, paths, item.seal],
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
        let item = self.entries.iter().find(|v| v.id == id)?;
        if !item.error.is_empty()
            || self.sending.contains(id)
            || self.entries.iter().find(|v| v.thread == item.thread)?.id != id
        {
            self.idle.remove(id);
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
        self.checking.remove(id);
        self.idle.remove(id);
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

const UNCONFIRMED: &str = "Chưa rõ kết quả, hãy kiểm tra lịch sử";

fn known_result(state: &str) -> Result<bool, String> {
    match state {
        "accepted" => Ok(true),
        "rejected" => Err("Tin bị từ chối".into()),
        _ => Err(UNCONFIRMED.into()),
    }
}

/// A receipt can finish a queue entry even while its relay is offline. Failed
/// entries only read their receipt; neither a restart nor a late check retries
/// a rejected or uncertain write.
fn check_item(item: &Item) -> Event {
    check_with(
        item,
        ledger().and_then(|db| reconcile_receipt(&db, &item.thread, &item.id)),
        || available_epoch(&item.thread, !item.seal.is_empty()),
    )
}

fn check_with(
    item: &Item,
    prior: Result<Option<String>, String>,
    ready: impl FnOnce() -> Option<String>,
) -> Event {
    match prior {
        Ok(Some(state)) if state == "accepted" => {
            return Event::Finished(item.id.clone(), Ok(true));
        }
        Ok(_) if !item.error.is_empty() => return Event::Checked(item.id.clone(), None),
        Ok(Some(state)) => return Event::Finished(item.id.clone(), known_result(&state)),
        Err(_) => return Event::Checked(item.id.clone(), None),
        Ok(None) => {}
    }
    Event::Checked(item.id.clone(), ready())
}

fn delivery_result(
    item: &Item,
    result: Result<Value, String>,
    prior: Result<Option<String>, String>,
) -> Result<bool, String> {
    let bound = result
        .as_ref()
        .is_ok_and(|reply| reply["thread"] == item.thread && reply["operation"] == item.id);
    // The bound accepted reply remains sufficient if a later ledger read
    // fails. Conversely, a lost reply must not hide an accepted receipt.
    if bound
        && result
            .as_ref()
            .is_ok_and(|reply| reply["receipt"] == "accepted")
    {
        return Ok(true);
    }
    match prior {
        Ok(Some(state)) => known_result(&state),
        Err(_) => Err(UNCONFIRMED.into()),
        Ok(None) => match result {
            Ok(reply) if bound && reply["receipt"] == "rejected" => {
                Err(reply["error"].as_str().unwrap_or("Tin bị từ chối").into())
            }
            Ok(reply)
                if bound
                    && reply["receipt"].is_null()
                    && reply["retryable"] == true
                    && reply["may_have_sent"] == false =>
            {
                Ok(false)
            }
            Err(reason) if transient_before_write(&reason) || reason == "Đợi phiên rảnh" => {
                Ok(false)
            }
            Err(reason) => Err(reason),
            _ => Err(UNCONFIRMED.into()),
        },
    }
}

fn available_epoch(id: &str, direct: bool) -> Option<String> {
    let relay = Relay::of(id).ok()?;
    // A running Claude without its plugin is reconnecting, not a sleeping
    // Desktop session that the established wake route may control.
    if relay.claude && !crate::claude_host::linked(id) && crate::data::claude::asleep(id).is_none()
    {
        return None;
    }
    let state = relay.state(id).ok()?;
    ((direct || state["status"]["type"] == "idle") && state["epoch"] == relay.epoch)
        .then_some(relay.epoch)
}

fn deliver(item: &Item, epoch: &str) -> Result<bool, String> {
    let db = ledger()?;
    if let Some(prior) = reconcile_receipt(&db, &item.thread, &item.id)? {
        return known_result(&prior);
    }
    let local = host::local_files(&item.files)?;
    let mut body = host::local_body(&item.text, &local)?;
    let Ok(relay) = Relay::of(&item.thread) else {
        return Ok(false);
    };
    if relay.epoch != epoch {
        return Ok(false);
    }
    let direct = !item.seal.is_empty();
    if direct
        && composer_delivery::seal(
            composer_delivery::owner(&relay),
            &body.to_string(),
            &item.files,
        )? != item.seal
    {
        return Err("Phiên hoặc tệp đã thay đổi. Tin chưa gửi.".into());
    }
    if !direct
        && relay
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
        !direct,
    );
    let result = delivery_result(item, result, reconcile_receipt(&db, &item.thread, &item.id));
    #[cfg(any(windows, target_os = "macos"))]
    if result == Ok(true) && !item.files.is_empty() {
        crate::desktop_media::remember(&item.thread, &item.files);
    }
    result
}

/// The one queue of this computer, and the windows that show it.
#[derive(Clone)]
pub struct Outbox {
    timer: Rc<Timer>,
    queue: Option<Rc<RefCell<Queue>>>,
    windows: Rc<RefCell<Vec<slint::Weak<App>>>>,
}

/// Call after installing or appending the selected thread's authoritative
/// history. It is safe to call repeatedly and after restart. A legacy/native
/// history ID which is different from the composer operation is deliberately
/// not enough: that route must expose an authoritative operation receipt.
pub fn reconcile_history(outbox: &Outbox, ui: &App) -> usize {
    let Some(queue) = &outbox.queue else {
        return 0;
    };
    let Ok(view) = queue.try_borrow() else {
        return 0;
    };
    if !view
        .entries
        .iter()
        .any(|item| item.thread == ui.get_selected_id().as_str())
    {
        return 0;
    }
    drop(view);
    let operations = history_operations(ui.get_messages().iter());
    if operations.is_empty() {
        return 0;
    }
    let mut queue = queue.borrow_mut();
    let retired = queue.reconcile_history(&ui.get_selected_id(), &operations);
    if retired > 0 {
        outbox.windows.borrow_mut().retain(|window| {
            if let Some(window) = window.upgrade() {
                queue.show(&window);
                true
            } else {
                false
            }
        });
    }
    retired
}

fn history_operations(rows: impl Iterator<Item = crate::Message>) -> HashSet<String> {
    rows.filter(|row| {
        row.author == "Bạn" && !row.local_echo && !row.communication && !row.automatic
    })
    .filter_map(|row| {
        let metadata: Value = serde_json::from_str(&row.media_label).ok()?;
        operation(&json!({"operation":metadata["message_id"]})).ok()
    })
    .collect()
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
    let owner = outbox.clone();
    let here = ui.as_weak();
    ui.on_reconcile_queue_history(move || {
        if let Some(app) = here.upgrade() {
            reconcile_history(&owner, &app);
        }
    });
    let store = shared.clone();
    ui.on_has_deferred_send(move |thread| {
        store
            .borrow()
            .entries
            .iter()
            .any(|item| item.thread == thread.as_str() && !item.seal.is_empty())
    });
    let wake = outbox.timer.clone();
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_queue_unwritten(move |thread, op, text, paths, seal| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        let Ok(files) = serde_json::from_str::<Vec<PathBuf>>(&paths) else {
            return false;
        };
        if seal.is_empty()
            || store
                .borrow_mut()
                .enqueue(
                    &thread,
                    op.to_string(),
                    text.to_string(),
                    files,
                    seal.to_string(),
                )
                .is_err()
        {
            return false;
        }
        if !wake.running() {
            wake.restart();
        }
        store.borrow().show(&ui);
        true
    });
    let wake = outbox.timer.clone();
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_queue_message(move |text| {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id();
        let reconnecting = ui
            .get_sessions()
            .iter()
            .any(|session| session.id == id && session.reconnecting && !session.control);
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
            for (id, _) in q.next_checks() {
                let Some(item) = q.entries.iter().find(|e| e.id == id).cloned() else {
                    continue;
                };
                let tx = tx.clone();
                worker::spawn(move || {
                    let _ = tx.send(check_item(&item));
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
    fn history_receipt_requires_a_real_person_and_exact_operation_identity() {
        let id = uuid::Uuid::new_v4().to_string();
        let mut accepted = crate::display::sent("identical input");
        accepted.media_label = json!({"message_id":id,"source_pos":31}).to_string().into();
        let mut wrong_id = accepted.clone();
        wrong_id.media_label = json!({"message_id":uuid::Uuid::new_v4().to_string()})
            .to_string()
            .into();
        let mut rows = vec![wrong_id];
        for flag in 0..4 {
            let mut wrong = accepted.clone();
            match flag {
                0 => wrong.local_echo = true,
                1 => wrong.communication = true,
                2 => wrong.automatic = true,
                _ => wrong.author = "Codex".into(),
            }
            rows.push(wrong);
        }
        assert!(!history_operations(rows.into_iter()).contains(&id));
        assert_eq!(
            history_operations([accepted.clone(), accepted].into_iter()),
            HashSet::from([id])
        );
    }

    #[test]
    fn exact_history_settles_a_restored_lost_ack_without_consuming_identical_follower() {
        let path =
            std::env::temp_dir().join(format!("claudex-history-{}.sqlite", uuid::Uuid::new_v4()));
        let item = queued_item();
        let second = uuid::Uuid::new_v4().to_string();
        let mut q = Queue::open(&path).unwrap();
        for id in [&item.id, &second] {
            q.enqueue(
                &item.thread,
                id.clone(),
                item.text.clone(),
                vec![],
                item.seal.clone(),
            )
            .unwrap();
        }
        q.finish(&item.id, Err(UNCONFIRMED.into()));
        drop(q);
        let mut q = Queue::open(&path).unwrap();
        // An older or a different relay's message with the same words is no
        // proof for either of these operation UUIDs.
        assert_eq!(
            q.reconcile_history(
                &item.thread,
                &HashSet::from([uuid::Uuid::new_v4().to_string()])
            ),
            0
        );
        assert_eq!(
            q.reconcile_history("other-thread", &HashSet::from([item.id.clone()])),
            0
        );
        let proof = HashSet::from([item.id.clone()]);
        assert_eq!(q.reconcile_history(&item.thread, &proof), 1);
        assert_eq!(q.reconcile_history(&item.thread, &proof), 0);
        assert_eq!(q.entries.len(), 1);
        assert_eq!(q.entries[0].id, second);
        // A transport response already in flight cannot resurrect the head.
        q.finish(&item.id, Err(UNCONFIRMED.into()));
        assert_eq!(q.next_checks(), [(second.clone(), item.thread.clone())]);
        drop(q);
        let q = Queue::open(&path).unwrap();
        assert_eq!(q.entries.len(), 1);
        assert_eq!(q.entries[0].id, second);
        drop(q);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn authoritative_history_can_retire_an_inflight_item_and_ignore_late_check() {
        let path =
            std::env::temp_dir().join(format!("claudex-history-{}.sqlite", uuid::Uuid::new_v4()));
        let item = queued_item();
        let mut q = Queue::open(&path).unwrap();
        q.enqueue(&item.thread, item.id.clone(), item.text, vec![], item.seal)
            .unwrap();
        q.sending.insert(item.id.clone());
        q.checking.insert(item.id.clone());
        assert_eq!(
            q.reconcile_history(&item.thread, &HashSet::from([item.id.clone()])),
            1
        );
        assert!(q.checked(&item.id, Some("late-epoch".into())).is_none());
        q.finish(&item.id, Ok(false));
        assert!(q.entries.is_empty());
        drop(q);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn outage_reuses_uuid_and_migrates_an_existing_fifo_without_reordering() {
        let path =
            std::env::temp_dir().join(format!("claudex-queue-{}.sqlite", uuid::Uuid::new_v4()));
        let thread = uuid::Uuid::new_v4().to_string();
        let op = uuid::Uuid::new_v4().to_string();
        let old = uuid::Uuid::new_v4().to_string();
        let seal = composer_delivery::seal("claude", "hello", &[]).unwrap();
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE queue(id TEXT PRIMARY KEY,thread TEXT NOT NULL,body TEXT NOT NULL,files TEXT NOT NULL,error TEXT NOT NULL DEFAULT '');").unwrap();
        db.execute(
            "INSERT INTO queue(id,thread,body,files) VALUES(?,?,?,?)",
            params![old, thread, "previous", "[]"],
        )
        .unwrap();
        drop(db);
        let mut q = Queue::open(&path).unwrap();
        q.enqueue(&thread, op.clone(), "hello".into(), vec![], seal.clone())
            .unwrap();
        assert!(
            q.enqueue(&thread, op.clone(), "hello".into(), vec![], seal.clone())
                .is_err()
        );
        drop(q);
        let mut q = Queue::open(&path).unwrap();
        assert_eq!(q.entries.len(), 2);
        assert!(q.entries[0].seal.is_empty());
        assert_eq!(q.entries[1].seal, seal);
        assert_eq!(q.entries[1].id, op);
        assert_eq!(q.next_checks(), [(old.clone(), thread.clone())]);
        q.remove(&old).unwrap();
        assert_eq!(q.next_checks(), [(op.clone(), thread.clone())]);
        q.remove(&op).unwrap();
        assert!(q.checked(&op, Some("new".into())).is_none());
        drop(q);
        fs::remove_file(path).unwrap();
    }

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
        assert_eq!(q.next_checks(), [(second.clone(), thread.clone())]);
        q.finish(&second, Err("Chưa rõ".into()));
        drop(q);
        let mut q = Queue::open(&path).unwrap();
        assert_eq!(q.next_checks(), [(second.clone(), thread)]);
        assert!(q.checked(&second, Some("ready".into())).is_none());
        assert_eq!(q.entries[0].id, second);
        drop(q);
        fs::remove_file(path).unwrap();
    }

    fn queued_item() -> Item {
        Item {
            id: uuid::Uuid::new_v4().to_string(),
            thread: uuid::Uuid::new_v4().to_string(),
            text: "fixture".into(),
            files: vec![],
            seal: "a".repeat(64),
            error: String::new(),
        }
    }

    #[test]
    fn only_proven_unwritten_transient_failures_retry() {
        let item = queued_item();
        for reason in [OFF, CLAUDE_OFF, "Đợi phiên rảnh"] {
            assert_eq!(
                delivery_result(&item, Err(reason.into()), Ok(None)),
                Ok(false)
            );
        }
        for reason in ["Tệp đã đổi", "Mã thao tác đã dùng cho yêu cầu khác"] {
            assert_eq!(
                delivery_result(&item, Err(reason.into()), Ok(None)),
                Err(reason.into())
            );
        }
        let retry = retry_reply(&item.thread, &item.id, OFF);
        assert_eq!(
            delivery_result(&item, Ok(retry.clone()), Ok(None)),
            Ok(false)
        );
        for state in ["uncertain", "inspected", "rejected"] {
            assert!(delivery_result(&item, Ok(retry.clone()), Ok(Some(state.into()))).is_err());
        }
        let mut wrong = retry.clone();
        wrong["operation"] = json!(uuid::Uuid::new_v4().to_string());
        assert!(delivery_result(&item, Ok(wrong), Ok(None)).is_err());
        let mut wrong = retry;
        wrong["receipt"] = json!("uncertain");
        assert!(delivery_result(&item, Ok(wrong), Ok(None)).is_err());
    }

    #[test]
    fn accepted_receipt_wins_over_lost_reply_without_resending() {
        let item = queued_item();
        assert_eq!(
            delivery_result(&item, Err(UNKNOWN.into()), Ok(Some("accepted".into()))),
            Ok(true)
        );
        assert_eq!(
            delivery_result(&item, Err(UNKNOWN.into()), Ok(Some("uncertain".into()))),
            Err(UNCONFIRMED.into())
        );
        assert!(delivery_result(&item, Err(OFF.into()), Err("locked".into())).is_err());
        let accepted = receipt_reply(&item.thread, &item.id, Some("accepted"));
        assert_eq!(
            delivery_result(&item, Ok(accepted), Err("locked".into())),
            Ok(true)
        );
        let wrong = receipt_reply(&item.thread, "other", Some("accepted"));
        assert!(delivery_result(&item, Ok(wrong), Ok(None)).is_err());
    }

    #[test]
    fn late_sqlite_receipt_clears_a_restored_head_without_a_live_relay() {
        let path =
            std::env::temp_dir().join(format!("claudex-queue-{}.sqlite", uuid::Uuid::new_v4()));
        let item = queued_item();
        let db = Connection::open_in_memory().unwrap();
        init_ledger(&db).unwrap();
        db.execute(
            "INSERT INTO ops(id,thread,kind,state) VALUES(?,?,?,'uncertain')",
            params![item.id, item.thread, "/v1/message"],
        )
        .unwrap();
        let mut q = Queue::open(&path).unwrap();
        q.enqueue(&item.thread, item.id.clone(), item.text, vec![], item.seal)
            .unwrap();
        q.finish(&item.id, Err(UNCONFIRMED.into()));
        drop(q);
        let mut q = Queue::open(&path).unwrap();
        let head = q.entries[0].clone();
        let prior = receipt(&db, &head.thread, &head.id);
        assert!(matches!(
            check_with(&head, prior, || panic!("uncertain must not contact relay")),
            Event::Checked(_, None)
        ));
        db.execute("UPDATE ops SET state='accepted' WHERE id=?", [&item.id])
            .unwrap();
        let Event::Finished(id, result) =
            check_with(&head, receipt(&db, &head.thread, &head.id), || {
                panic!("accepted needs no relay")
            })
        else {
            panic!("late acceptance must settle the queue");
        };
        q.finish(&id, result);
        assert!(q.entries.is_empty());
        drop(q);
        assert!(Queue::open(&path).unwrap().entries.is_empty());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn failed_head_only_reconciles_receipts_and_allows_user_cancellation() {
        let path =
            std::env::temp_dir().join(format!("claudex-queue-{}.sqlite", uuid::Uuid::new_v4()));
        let item = queued_item();
        let mut q = Queue::open(&path).unwrap();
        q.enqueue(
            &item.thread,
            item.id.clone(),
            item.text.clone(),
            vec![],
            item.seal.clone(),
        )
        .unwrap();
        q.add(&item.thread, "idle follower".into(), vec![]).unwrap();
        let next = q.entries[1].id.clone();
        q.finish(&item.id, Err(UNCONFIRMED.into()));
        drop(q);
        let mut q = Queue::open(&path).unwrap();
        let failed = q.entries[0].clone();
        for state in [None, Some("uncertain"), Some("rejected")] {
            assert!(matches!(
                check_with(&failed, Ok(state.map(str::to_owned)), || panic!(
                    "no relay for failed write"
                )),
                Event::Checked(_, None)
            ));
        }
        assert!(matches!(
            check_with(&failed, Ok(Some("accepted".into())), || panic!(
                "accepted while offline"
            )),
            Event::Finished(_, Ok(true))
        ));
        assert_eq!(q.next_checks(), [(item.id.clone(), item.thread.clone())]);
        q.remove(&item.id).unwrap();
        // An in-flight availability result cannot revive a cancelled item.
        assert!(q.checked(&item.id, Some("ready".into())).is_none());
        q.finish(&item.id, Ok(true));
        assert_eq!(q.entries.len(), 1);
        assert_eq!(q.next_checks(), [(next, item.thread)]);
        drop(q);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn deferred_direct_and_idle_items_keep_fifo_after_safe_retry_and_restart() {
        let path =
            std::env::temp_dir().join(format!("claudex-queue-{}.sqlite", uuid::Uuid::new_v4()));
        let item = queued_item();
        let mut q = Queue::open(&path).unwrap();
        q.enqueue(
            &item.thread,
            item.id.clone(),
            item.text.clone(),
            vec![],
            item.seal.clone(),
        )
        .unwrap();
        q.add(&item.thread, "idle".into(), vec![]).unwrap();
        let idle = q.entries[1].id.clone();
        let third = uuid::Uuid::new_v4().to_string();
        q.enqueue(
            &item.thread,
            third.clone(),
            "direct follower".into(),
            vec![],
            item.seal,
        )
        .unwrap();
        assert_eq!(q.next_checks(), [(item.id.clone(), item.thread.clone())]);
        assert!(q.checked(&item.id, Some("relay".into())).is_none());
        q.next_checks();
        assert!(q.checked(&item.id, Some("relay".into())).is_some());
        q.finish(&item.id, Ok(false));
        assert!(q.entries[0].error.is_empty());
        drop(q);
        let mut q = Queue::open(&path).unwrap();
        assert_eq!(
            q.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            [&item.id, &idle, &third]
        );
        q.finish(&item.id, Ok(true));
        assert_eq!(q.next_checks(), [(idle.clone(), item.thread.clone())]);
        assert!(q.checked(&idle, None).is_none());
        assert_eq!(q.next_checks(), [(idle.clone(), item.thread.clone())]);
        q.remove(&idle).unwrap();
        assert_eq!(q.next_checks(), [(third, item.thread)]);
        drop(q);
        fs::remove_file(path).unwrap();
    }
}
