//! The list only instantiates visible cards. Keep their pages independent of
//! the open conversation and discard replies belonging to a previous pairing.
use crate::{App, CardPage, display};
use slint::{ComponentHandle, Model};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
pub type Row = (String, String, String, String, String);
type Read = dyn Fn(&str, Option<u64>) -> Result<(Vec<Row>, Option<u64>), String> + Send + Sync;

#[cfg(not(target_os = "android"))]
pub fn local(id: &str, cursor: Option<u64>) -> Result<(Vec<Row>, Option<u64>), String> {
    // Keep the result half of a call spanning two backwards reads.
    type Readers = HashMap<String, (u64, Instant, crate::data::Rollout)>;
    static READERS: std::sync::OnceLock<std::sync::Mutex<Readers>> = std::sync::OnceLock::new();
    let readers = READERS.get_or_init(Default::default);
    let cached = readers.lock().unwrap().remove(id);
    let mut reader = match cached {
        Some((edge, _, reader)) if Some(edge) == cursor => reader,
        _ => crate::data::Rollout::open(id).ok_or("Phiên không khả dụng")?,
    };
    let mut pos = match cursor {
        Some(pos) => pos,
        None => reader.tail_boundary().map_err(|e| e.to_string())?,
    };
    let rows = reader
        .earlier(&mut pos)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(a, b, c, d)| (a, b, c, d, String::new()))
        .collect();
    if pos > 0 {
        let mut cache = readers.lock().unwrap();
        if cache.len() >= 20
            && let Some(key) = cache
                .iter()
                .min_by_key(|(_, v)| v.1)
                .map(|(k, _)| k.clone())
        {
            cache.remove(&key);
        }
        cache.insert(id.to_owned(), (pos, Instant::now(), reader));
    }
    Ok((rows, (pos > 0).then_some(pos)))
}
#[cfg(target_os = "android")]
pub fn remote(key: &str, id: &str, before: Option<u64>) -> Result<(Vec<Row>, Option<u64>), String> {
    let mut query = serde_json::json!({"action":"history","thread":id,"session":true,"limit":12});
    if let Some(cursor) = before {
        query["before"] = cursor.into();
    }
    let reply = crate::remote::peer_request(key, &query)?;
    if reply["thread"] != id {
        return Err("Sai phiên".into());
    }
    let items = reply["messages"].as_array().ok_or("Thiếu lịch sử")?;
    let pos = items.iter().filter_map(|v| v["pos"].as_u64()).min();
    if before.is_some()
        && items
            .iter()
            .any(|v| v["pos"].as_u64().is_none_or(|n| n >= before.unwrap()))
    {
        return Err("Trang lặp".into());
    }
    let rows = items.iter().filter_map(display::wire).collect();
    Ok((rows, pos.filter(|_| reply["more"] == true)))
}
struct Entry {
    page: CardPage,
    rows: Vec<Row>,
    cursor: Option<u64>,
    stamp: (i32, i32),
    busy: bool,
    paused: bool,
    last_tail: Option<Instant>,
    touched: Instant,
}
struct Request {
    id: String,
    stamp: (i32, i32),
    older: bool,
    active: bool,
    touched: Instant,
}
#[derive(Default)]
struct Cache {
    entries: HashMap<String, Entry>,
    pending: VecDeque<Request>,
    generation: u64,
    in_flight: usize,
}
fn same_row(a: &Row, b: &Row) -> bool {
    if a == b {
        return true;
    }
    if a.2.starts_with("action") && b.2.starts_with("action")
        || a.2.starts_with("communication") && b.2.starts_with("communication")
    {
        let id = |r: &Row| {
            serde_json::from_str::<serde_json::Value>(&r.3)
                .ok()
                .and_then(|v| v["id"].as_str().map(str::to_owned))
        };
        return id(a).is_some_and(|key| !key.is_empty() && id(b).as_ref() == Some(&key));
    }
    !a.4.is_empty()
        && a.4 == b.4
        && a.0 == b.0
        && a.2 == b.2
        && (a.1.starts_with(&b.1) || b.1.starts_with(&a.1))
}
fn overlap(old: &[Row], incoming: &[Row]) -> usize {
    (1..=old.len().min(incoming.len()))
        .rev()
        .find(|&n| {
            old[old.len() - n..]
                .iter()
                .zip(&incoming[..n])
                .all(|(a, b)| same_row(a, b))
        })
        .unwrap_or(0)
}
fn same_message(a: &crate::Message, b: &crate::Message) -> bool {
    a.communication == b.communication
        && a.sender == b.sender
        && a.recipient == b.recipient
        && a.direction == b.direction
        && a.author == b.author
        && a.body == b.body
        && a.wire_body == b.wire_body
        && a.time == b.time
        && a.duration == b.duration
        && a.status == b.status
        && a.media_kind == b.media_kind
        && a.media_label == b.media_label
        && a.update == b.update
        && a.local_echo == b.local_echo
        && a.actions.iter().eq(b.actions.iter())
        && a.parts.iter().eq(b.parts.iter())
        && a.replies.iter().eq(b.replies.iter())
        && a.media.iter().eq(b.media.iter())
}
// Update the existing model, so unchanged delegates retain expanded groups and
// text selection. A tail refresh keeps all previously prepended history.
fn apply_rows(e: &mut Entry, incoming: Vec<Row>, older: bool) -> bool {
    let older_items =
        older.then(|| display::grouped(incoming.iter().cloned().map(display::message)));
    let mut rows = if older {
        let mut rows = incoming;
        rows.extend(e.rows.iter().cloned());
        rows
    } else if e.rows.is_empty() {
        incoming
    } else if !incoming.is_empty() {
        let count = overlap(&e.rows, &incoming);
        // The caller rebases a disconnected tail with its new cursor.
        if count == 0 {
            return false;
        }
        let mut rows = e.rows[..e.rows.len() - count].to_vec();
        rows.extend(incoming);
        rows
    } else {
        return false;
    };
    if e.page.ready && rows == e.rows {
        return false;
    }
    // Preserve the first existing group's nested delegates while reading.
    // Merging an older page into that group would insert children above the
    // reader without moving the group's own Y, defeating its retained anchor.
    if e.page.ready
        && let Some(items) = older_items
    {
        e.page.anchor_index += items.len() as i32;
        e.page.messages = crate::history_model::prepend(&e.page.messages, items);
        e.rows = rows;
        return true;
    }
    let items = display::grouped(rows.iter().cloned().map(display::message));
    if !e.page.ready {
        e.page.anchor_index = 0;
        e.page.messages = crate::history_model::new(items);
    } else {
        // A following tail may reconcile the current action groups.
        e.page.anchor_index = 0;
        let model = &e.page.messages;
        let count = items.len();
        for (index, item) in items.into_iter().enumerate() {
            if let Some(old) = model.row_data(index) {
                if !same_message(&old, &item) {
                    model.set_row_data(index, item);
                }
            } else {
                let _ = model.insert_row(index, item);
            }
        }
        while model.row_count() > count {
            let _ = model.remove_row(model.row_count() - 1);
        }
    }
    e.rows = std::mem::take(&mut rows);
    true
}
pub fn bind(
    app: &App,
    reader: impl Fn(&str, Option<u64>) -> Result<(Vec<Row>, Option<u64>), String>
    + Send
    + Sync
    + 'static,
) {
    let store = Rc::new(RefCell::new(Cache::default()));
    let view = store.clone();
    app.on_card_page(move |id, _| {
        view.borrow()
            .entries
            .get(id.as_str())
            .map(|e| e.page.clone())
            .unwrap_or_default()
    });
    let reset = store.clone();
    let weak = app.as_weak();
    app.on_reset_cards(move || {
        let mut cache = reset.borrow_mut();
        cache.generation += 1;
        cache.entries.clear();
        cache.pending.clear();
        drop(cache);
        if let Some(ui) = weak.upgrade() {
            ui.set_card_version(ui.get_card_version().wrapping_add(1));
        }
    });
    type Reply = (
        String,
        u64,
        (i32, i32),
        bool,
        Result<(Vec<Row>, Option<u64>), String>,
    );
    let (tx, rx) = std::sync::mpsc::channel::<Reply>();
    let reader: Arc<Read> = Arc::new(reader);
    let weak = app.as_weak();
    let reading = store.clone();
    let pump = Rc::new(slint::Timer::default());
    let pump_weak = Rc::downgrade(&pump);
    // FIFO + one launch per tick prevents the first three visible cards from
    // monopolizing the cap. Stale requests from scrolled-away cards expire.
    let tick: Rc<dyn Fn()> = Rc::new(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let mut cache = store.borrow_mut();
        let mut changed = false;
        while let Ok((id, generation, stamp, older, result)) = rx.try_recv() {
            cache.in_flight = cache.in_flight.saturating_sub(1);
            if generation != cache.generation {
                continue;
            }
            let Some(e) = cache.entries.get_mut(&id) else {
                continue;
            };
            e.busy = false;
            // The user may have scrolled up after this tail request started.
            if !older && e.paused {
                continue;
            }
            match result {
                Ok((rows, next)) => {
                    // A long absence can put the previous tail outside this
                    // page. Rebase only a following card, retaining the new
                    // cursor for seamless backwards paging. Never stitch
                    // disconnected rows together or issue catch-up bursts.
                    if !older && e.page.ready && !e.rows.is_empty() && overlap(&e.rows, &rows) == 0
                    {
                        e.rows.clear();
                        e.cursor = next;
                        e.page.ready = false;
                    }
                    if !older && e.rows.is_empty() {
                        e.cursor = next;
                    }
                    let data_changed = apply_rows(e, rows, older);
                    if !older {
                        e.stamp = stamp;
                        e.last_tail = Some(Instant::now());
                    }
                    // A tail read must not replace the cursor of loaded older pages.
                    if older || !e.page.ready {
                        e.cursor = next;
                    }
                    changed |= data_changed
                        || !e.page.ready
                        || e.page.error
                        || e.page.more != e.cursor.is_some();
                    e.page.ready = true;
                    e.page.error = false;
                    e.page.more = e.cursor.is_some();
                    if data_changed {
                        e.page.serial = e.page.serial.wrapping_add(1);
                    }
                }
                Err(_) => {
                    changed |= !e.page.error;
                    e.page.error = true;
                }
            }
        }
        let now = Instant::now();
        cache
            .pending
            .retain(|r| now.duration_since(r.touched) < Duration::from_secs(3));
        if cache.in_flight < 3 {
            while let Some(req) = cache.pending.pop_front() {
                if cache.entries.len() >= 20 && !cache.entries.contains_key(&req.id) {
                    let victim = cache
                        .entries
                        .iter()
                        .filter(|(_, e)| !e.busy)
                        .min_by_key(|(_, e)| e.touched)
                        .map(|(id, _)| id.clone());
                    if let Some(id) = victim {
                        cache.entries.remove(&id);
                    }
                }
                let generation = cache.generation;
                let e = cache
                    .entries
                    .entry(req.id.clone())
                    .or_insert_with(|| Entry {
                        page: CardPage::default(),
                        rows: Vec::new(),
                        cursor: None,
                        stamp: req.stamp,
                        busy: false,
                        paused: false,
                        last_tail: None,
                        touched: now,
                    });
                e.touched = now;
                if e.busy || (!req.older && e.paused) || (req.older && e.cursor.is_none()) {
                    continue;
                }
                let fresh = e
                    .last_tail
                    .is_some_and(|at| now.duration_since(at) < Duration::from_secs(2));
                if !req.older
                    && e.page.ready
                    && !e.page.error
                    && e.stamp == req.stamp
                    && (!req.active || fresh)
                {
                    continue;
                }
                e.busy = true;
                let before = if req.older { e.cursor } else { None };
                cache.in_flight += 1;
                let reader = reader.clone();
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let result = reader(&req.id, before);
                    let _ = tx.send((req.id, generation, req.stamp, req.older, result));
                });
                break;
            }
        }
        let idle = cache.in_flight == 0 && cache.pending.is_empty();
        drop(cache);
        if idle {
            if let Some(pump) = pump_weak.upgrade() {
                pump.stop();
            }
        }
        if changed {
            ui.set_card_version(ui.get_card_version().wrapping_add(1));
        }
    });
    let wake = pump.clone();
    let requests = reading.clone();
    app.on_load_card(move |session, older| {
        let id = session.id.to_string();
        let now = Instant::now();
        let mut cache = requests.borrow_mut();
        if let Some(queued) = cache
            .pending
            .iter_mut()
            .find(|r| r.id == id && r.older == older)
        {
            queued.touched = now;
            queued.stamp = (session.updated_epoch, session.since);
            queued.active = session.active;
        } else {
            cache.pending.push_back(Request {
                id,
                stamp: (session.updated_epoch, session.since),
                older,
                active: session.active,
                touched: now,
            });
        }
        drop(cache);
        if !wake.running() {
            let tick = tick.clone();
            wake.start(
                slint::TimerMode::Repeated,
                Duration::from_millis(120),
                move || tick(),
            );
        }
    });
    let keeper = pump;
    app.on_card_reading(move |id, paused| {
        let _keep = &keeper;
        let mut cache = reading.borrow_mut();
        if let Some(e) = cache.entries.get_mut(id.as_str()) {
            e.paused = paused;
        }
        if paused {
            cache.pending.retain(|r| r.id != id.as_str() || r.older);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(text: &str) -> Row {
        (
            "Codex".into(),
            text.into(),
            "".into(),
            "".into(),
            "2026-12-21T09:00:00Z".into(),
        )
    }
    fn entry(rows: Vec<Row>) -> Entry {
        Entry {
            page: CardPage::default(),
            rows: Vec::new(),
            cursor: None,
            stamp: (0, 0),
            busy: false,
            paused: false,
            last_tail: None,
            touched: Instant::now(),
        }
        .with_rows(rows)
    }
    impl Entry {
        fn with_rows(mut self, rows: Vec<Row>) -> Self {
            apply_rows(&mut self, rows, false);
            self.page.ready = true;
            self
        }
    }
    #[test]
    fn overlap_uses_longest_sequence_for_repeated_rows() {
        let a = row("A");
        let b = row("B");
        assert_eq!(
            overlap(
                &[a.clone(), b.clone(), a.clone(), b.clone()],
                &[a, b, row("C")]
            ),
            2
        );
    }
    #[test]
    fn identical_tail_keeps_model_and_older_rows() {
        let mut e = entry(vec![row("older"), row("tail")]);
        let model = e.page.messages.clone();
        assert!(!apply_rows(&mut e, vec![row("tail")], false));
        assert_eq!(e.rows.len(), 2);
        assert!(e.page.messages == model);
        assert!(apply_rows(&mut e, vec![row("tail"), row("new")], false));
        assert_eq!(e.rows.len(), 3);
        assert!(e.page.messages == model);
    }
    #[test]
    fn older_page_keeps_existing_nested_action_group() {
        let action = |id: &str| -> Row {
            (
                "Codex".into(),
                id.into(),
                "action".into(),
                serde_json::json!({"id":id,"kind":"read","detail":"expanded detail","status":"ok"})
                    .to_string(),
                "2026-12-21T09:00:00Z".into(),
            )
        };
        let mut e = entry(vec![action("existing-a"), action("existing-b")]);
        let original = e.page.messages.row_data(0).unwrap();
        assert_eq!(original.actions.row_count(), 2);
        let original_actions = original.actions.clone();
        assert!(apply_rows(&mut e, vec![action("older")], true));
        assert_eq!(e.page.anchor_index, 1);
        let retained = e.page.messages.row_data(1).unwrap();
        assert!(
            retained.actions == original_actions,
            "prepend rebuilt nested delegates"
        );
        assert_eq!(retained.actions.row_data(0).unwrap().id, "existing-a");
        assert_eq!(
            e.page
                .messages
                .row_data(0)
                .unwrap()
                .actions
                .row_data(0)
                .unwrap()
                .id,
            "older"
        );
    }
    #[test]
    fn disconnected_snapshot_is_not_appended_across_a_gap() {
        let mut e = entry(vec![row("old")]);
        assert!(!apply_rows(&mut e, vec![row("unrelated")], false));
        assert_eq!(e.rows, vec![row("old")]);
    }
}
