//! Read receipts are native-owned metadata, separate from source history.
//! Baseline first observation; only actual assistant messages advance revisions.
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap};
thread_local! { static LOADED: RefCell<HashMap<String, Value>> = RefCell::new(HashMap::new()); }
#[derive(Default)]
struct ReadDisplay {
    acknowledged: HashMap<String, Value>,
    observed: HashMap<String, Value>,
    retired: HashMap<String, std::collections::VecDeque<String>>,
}
static DISPLAY: std::sync::LazyLock<std::sync::Mutex<ReadDisplay>> =
    std::sync::LazyLock::new(Default::default);
fn covers(seen: &Value, revision: &Value) -> bool {
    seen["generation"].is_string()
        && seen["generation"] == revision["generation"]
        && seen["position"]
            .as_u64()
            .zip(revision["position"].as_u64())
            .is_some_and(|(a, b)| a >= b)
}
/// Overlay only a successfully persisted acknowledgement, never selection alone.
/// Revision comparisons keep a stale list/metrics result from restoring orange,
/// while a genuinely newer message remains unread.
pub fn reported_unread(id: &str, reported: bool, revision: &Value) -> bool {
    let mut state = DISPLAY.lock().unwrap_or_else(|p| p.into_inner());
    if revision["generation"].is_string() && revision["position"].is_u64() {
        let generation = revision["generation"].as_str().unwrap();
        if state
            .retired
            .get(id)
            .is_some_and(|q| q.iter().any(|old| old == generation))
        {
            return state.observed.get(id).is_some_and(|latest| {
                state
                    .acknowledged
                    .get(id)
                    .is_none_or(|seen| !covers(seen, latest))
            }) && reported;
        }
        if let Some(old) = state
            .observed
            .get(id)
            .and_then(|v| v["generation"].as_str())
            .filter(|old| *old != generation)
            .map(str::to_owned)
        {
            let retired = state.retired.entry(id.to_owned()).or_default();
            retired.push_back(old);
            if retired.len() > 4 {
                retired.pop_front();
            }
        }
        let old = state.observed.entry(id.to_owned()).or_insert(Value::Null);
        if !covers(old, revision) {
            *old = revision.clone();
        }
    }
    reported
        && !state
            .acknowledged
            .get(id)
            .is_some_and(|seen| covers(seen, revision))
}
/// Reconcile a display row prepared before an acknowledgement finished.
pub fn reconcile_unread(id: &str, reported: bool) -> bool {
    let state = DISPLAY.lock().unwrap_or_else(|p| p.into_inner());
    reported
        && !state
            .acknowledged
            .get(id)
            .zip(state.observed.get(id))
            .is_some_and(|(seen, latest)| covers(seen, latest))
}
/// Called on the UI thread only after host/storage confirms success.
pub fn acknowledged(ui: &crate::App, id: &str, revision: Value) {
    use slint::Model;
    let mut state = DISPLAY.lock().unwrap_or_else(|p| p.into_inner());
    if state
        .observed
        .get(id)
        .is_some_and(|current| current["generation"] != revision["generation"])
    {
        return;
    }
    let seen = state
        .acknowledged
        .entry(id.to_owned())
        .or_insert(Value::Null);
    if !covers(seen, &revision) {
        *seen = revision.clone();
    }
    let current = state
        .observed
        .get(id)
        .is_none_or(|latest| covers(&revision, latest));
    drop(state);
    if !current {
        return;
    }
    let rows = ui.get_sessions();
    if let Some((index, mut row)) = rows
        .iter()
        .enumerate()
        .find(|(_, row)| row.id == id && row.unread)
    {
        row.unread = false;
        rows.set_row_data(index, row);
        ui.invoke_chat_read();
    }
}
pub fn loaded(id: &str, evidence: Value) {
    reported_unread(id, false, &evidence);
    if evidence["generation"].is_string() && evidence["position"].is_u64() {
        LOADED.with(|rows| {
            rows.borrow_mut().insert(id.to_owned(), evidence);
        });
    }
}
pub fn forget(id: &str) {
    LOADED.with(|rows| {
        rows.borrow_mut().remove(id);
    });
}
pub fn bind(
    app: &crate::App,
    foreground: impl Fn() -> bool + 'static,
    mut acknowledge: impl FnMut(String, Value) + 'static,
) -> slint::Timer {
    use slint::{ComponentHandle, Model};
    let weak = app.as_weak();
    let timer = slint::Timer::default();
    let mut last = String::new();
    // Opening a chat reads it, wherever in it one is put. What comes later is
    // read once its end is in sight.
    let mut settled = String::new();
    let mut last_at = std::time::Instant::now();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(400),
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let id = ui.get_selected_id().to_string();
            if !ui.window().is_visible() || !ui.get_chat_exposed() || settled != id {
                settled.clear();
            }
            if !ui.window().is_visible()
                || !foreground()
                || !ui.get_history_ready()
                || (settled == id
                    && !ui.get_follow_end()
                    && ui.get_chat_height() > ui.get_chat_visible())
                || ui.get_history_error()
                || !ui.get_chat_exposed()
                || ui.get_chat_visible() <= 0.0
            {
                return;
            }
            if !ui
                .get_sessions()
                .iter()
                .any(|row| row.id == id && row.unread)
            {
                settled = id;
                return;
            }
            let evidence = LOADED.with(|rows| rows.borrow().get(&id).cloned());
            let Some(evidence) = evidence else { return };
            let signature = format!("{id}:{evidence}");
            if signature == last && last_at.elapsed() < std::time::Duration::from_secs(15) {
                return;
            }
            last = signature;
            last_at = std::time::Instant::now();
            acknowledge(id.clone(), evidence);
        },
    );
    timer
}

#[cfg(test)]
mod display_tests {
    use super::*;
    #[test]
    fn successful_ack_clears_stale_refresh_but_not_new_message_or_generation() {
        let id = "read-display-regression";
        let revision =
            |generation: &str, position: u64| json!({"generation":generation,"position":position});
        let old = revision("a", 10);
        assert!(reported_unread(id, true, &old));
        // A click/loaded page alone must not clear unread before host success.
        assert!(reconcile_unread(id, true));
        DISPLAY
            .lock()
            .unwrap()
            .acknowledged
            .insert(id.into(), old.clone());
        assert!(!reported_unread(id, true, &old));
        assert!(!reconcile_unread(id, true));
        assert!(reported_unread(id, true, &revision("a", 20)));
        // A late successful ACK for10 cannot hide the newer20 already observed.
        assert!(reconcile_unread(id, true));
        assert!(!reported_unread(id, true, &old));
        assert!(reconcile_unread(id, true));
        assert!(reported_unread(id, true, &revision("b", 1)));
        reported_unread(id, true, &old);
        assert_eq!(DISPLAY.lock().unwrap().observed[id]["generation"], "b");
        assert!(reconcile_unread(id, true));
    }
}

#[cfg(not(target_os = "android"))]
mod host {
    use super::*;
    use std::{
        fs::{self, File},
        io::{Read, Seek, SeekFrom},
        sync::{
            LazyLock, Mutex,
            atomic::{AtomicBool, Ordering},
        },
        time::SystemTime,
    };
    #[derive(Clone)]
    struct Scan {
        path: std::path::PathBuf,
        len: u64,
        modified: Option<SystemTime>,
        created: Option<SystemTime>,
        cursor: u64,
        prefix: RecordShape,
        skip: bool,
        marker: Value,
    }
    static SOURCES: LazyLock<Mutex<HashMap<String, std::path::PathBuf>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    pub fn sources(rows: impl Iterator<Item = (String, std::path::PathBuf)>) {
        *SOURCES.lock().unwrap_or_else(|p| p.into_inner()) = rows.collect();
    }
    static SCANS: LazyLock<Mutex<HashMap<String, Scan>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    static DIRTY: AtomicBool = AtomicBool::new(false);
    static STORE: LazyLock<Mutex<Value>> = LazyLock::new(|| {
        Mutex::new(
            fs::read(crate::settings_root().join("session-read-state.json"))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({})),
        )
    });
    fn save(store: &Value) -> bool {
        let path = crate::settings_root().join("session-read-state.json");
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("tmp");
        let ok = fs::write(&tmp, store.to_string())
            .and_then(|_| fs::rename(tmp, path))
            .is_ok();
        if ok {
            DIRTY.store(false, Ordering::Release);
        }
        ok
    }
    fn marker(path: &std::path::Path, old: Option<&Scan>) -> Option<Scan> {
        // A complete, unchanged source needs no read handle. Never short-cut an
        // incremental scan, missing timestamp, symlink or replaced generation.
        if let Some(old) = old
            && old.path == path
            && old.cursor == old.len
            && old.modified.is_some()
            && old.created.is_some()
            && let Ok(current) = fs::symlink_metadata(path)
            && current.is_file()
            && current.len() == old.len
            && current.modified().ok() == old.modified
            && current.created().ok() == old.created
        {
            return Some(old.clone());
        }
        let mut file = File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        let len = meta.len();
        let modified = meta.modified().ok();
        let created = meta.created().ok();
        let mut head = vec![0; len.min(256) as usize];
        file.read_exact(&mut head).ok()?;
        use sha2::{Digest, Sha256};
        let generation = format!("{created:?}:{:x?}", Sha256::digest(&head));
        let prior = old.filter(|s| {
            s.marker["generation"] == generation
                && len >= s.len
                && (len > s.len || modified == s.modified)
        });
        let mut cursor = prior.map_or_else(|| len.saturating_sub(256 * 1024), |s| s.cursor);
        let mut prefix = prior.map_or_else(RecordShape::default, |s| s.prefix.clone());
        let mut skip = prior.map_or(cursor > 0, |s| s.skip);
        let mut position = prior
            .and_then(|s| s.marker["position"].as_u64())
            .unwrap_or(0);
        // Incremental bounded scan keeps only a record header. Large messages
        // are recognized when their newline arrives without retaining the body.
        file.seek(SeekFrom::Start(cursor)).ok()?;
        let mut bytes = Vec::new();
        file.take(256 * 1024).read_to_end(&mut bytes).ok()?;
        for byte in bytes {
            cursor += 1;
            if byte == b'\n' {
                if !skip && assistant_header(&prefix.bytes) {
                    position = cursor;
                }
                prefix.reset();
                skip = false;
            } else if !skip {
                skip = !prefix.push(byte);
            }
        }
        Some(Scan {
            path: path.to_owned(),
            len,
            modified,
            created,
            cursor,
            prefix,
            skip,
            marker: json!({"generation":generation,"position":position}),
        })
    }
    // Preserve the whole JSON structure across chunks, including metadata
    // following a large message. Discard long string bodies instead of
    // guessing the channel from the start of an incomplete record.
    #[derive(Default, Clone)]
    struct RecordShape {
        bytes: Vec<u8>,
        start: Option<usize>,
        escape: bool,
        discarding: bool,
    }
    impl RecordShape {
        fn reset(&mut self) {
            self.bytes.clear();
            self.start = None;
            self.escape = false;
            self.discarding = false;
        }
        fn push(&mut self, byte: u8) -> bool {
            if self.bytes.len() >= 8192 {
                return false;
            }
            if let Some(start) = self.start {
                let closing = !self.escape && byte == b'"';
                self.escape = !self.escape && byte == b'\\';
                if closing {
                    self.start = None;
                    self.discarding = false;
                } else if self.discarding {
                    return true;
                } else if self.bytes.len() - start >= 128 {
                    self.bytes.truncate(start);
                    self.bytes.push(b'~');
                    self.discarding = true;
                    return true;
                }
            } else if byte == b'"' {
                self.start = Some(self.bytes.len() + 1);
            }
            self.bytes.push(byte);
            true
        }
    }
    fn assistant_header(line: &[u8]) -> bool {
        // A history of Claude's.
        if line.windows(18).any(|w| w == b"\"type\":\"assistant\"") {
            return serde_json::from_slice::<Value>(line).is_ok_and(|record| {
                record["type"] == "assistant"
                    && record["isSidechain"] != true
                    && record["message"]["content"][0]["type"] == "text"
            });
        }
        if !line.windows(15).any(|w| w == b"\"response_item\"") {
            return false;
        }
        serde_json::from_slice::<Value>(line).is_ok_and(|record| {
            record["payload"]["content"].is_array() && visible_assistant(&record)
        })
    }
    fn visible_assistant(record: &Value) -> bool {
        record["type"] == "response_item"
            && record["payload"]["type"] == "message"
            && record["payload"]["role"] == "assistant"
            && record["payload"]["channel"] != "analysis"
            && record["payload"]["phase"] != "analysis"
    }
    /// The evidence of the very file a reader opened. The catalog is refreshed
    /// every few seconds, and a cleared Claude session writes another file at once.
    pub fn evidence_of(id: &str, path: &std::path::Path) -> Value {
        SOURCES
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id.to_owned(), path.to_owned());
        evidence(id)
    }
    pub fn evidence(id: &str) -> Value {
        let Some(path) = SOURCES
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .cloned()
        else {
            return Value::Null;
        };
        let mut scans = SCANS.lock().unwrap_or_else(|p| p.into_inner());
        let Some(next) = marker(&path, scans.get(id)) else {
            return Value::Null;
        };
        let result = next.marker.clone();
        scans.insert(id.to_owned(), next);
        result
    }
    pub fn observe(id: &str, evidence: &Value) -> bool {
        if !evidence["generation"].is_string() || !evidence["position"].is_u64() {
            return false;
        }
        let mut store = STORE.lock().unwrap_or_else(|p| p.into_inner());
        let changed = observe_entry(&mut store, id, evidence);
        if changed {
            DIRTY.store(true, Ordering::Release);
        }
        unread_entry(&store[id])
    }
    pub fn cached_evidence(id: &str) -> Value {
        SCANS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .map(|s| s.marker.clone())
            .unwrap_or(Value::Null)
    }
    pub fn flush() {
        if DIRTY.load(Ordering::Acquire) {
            let _ = save(&STORE.lock().unwrap_or_else(|p| p.into_inner()));
        }
    }
    pub fn acknowledge(id: &str, evidence: &Value) -> bool {
        let current = self::evidence(id);
        if current.is_null() {
            return false;
        }
        observe(id, &current);
        let mut store = STORE.lock().unwrap_or_else(|p| p.into_inner());
        let row = &mut store[id];
        if row["generation"] != evidence["generation"] || evidence["position"].as_u64().is_none() {
            return false;
        }
        let pos = evidence["position"].as_u64().unwrap();
        if pos > row["latest"].as_u64().unwrap_or(0) {
            return false;
        }
        let seen = row["seen"].as_u64().unwrap_or(0).max(pos);
        if row["seen"] != seen {
            row["seen"] = json!(seen);
            DIRTY.store(true, Ordering::Release);
        }
        !DIRTY.load(Ordering::Acquire) || save(&store)
    }
    fn observe_entry(store: &mut Value, id: &str, evidence: &Value) -> bool {
        let pos = evidence["position"].as_u64().unwrap_or(0);
        let row = &mut store[id];
        if row["generation"] != evidence["generation"] {
            *row = json!({"generation":evidence["generation"],"seen":pos,"latest":pos});
            return true;
        }
        if pos > row["latest"].as_u64().unwrap_or(0) {
            row["latest"] = json!(pos);
            return true;
        }
        false
    }
    fn unread_entry(row: &Value) -> bool {
        row["latest"].as_u64().unwrap_or(0) > row["seen"].as_u64().unwrap_or(0)
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn first_observation_stale_refresh_and_new_message() {
            let mut s = json!({});
            let a = json!({"generation":"a","position":10});
            assert!(observe_entry(&mut s, "id", &a));
            assert!(!unread_entry(&s["id"]));
            observe_entry(&mut s, "id", &json!({"generation":"a","position":20}));
            assert!(unread_entry(&s["id"]));
            observe_entry(&mut s, "id", &a);
            assert_eq!(s["id"]["latest"], 20);
            assert!(unread_entry(&s["id"]));
            observe_entry(&mut s, "id", &json!({"generation":"b","position":3}));
            assert!(!unread_entry(&s["id"]));
        }
        #[test]
        fn marker_refreshes_on_replacement_and_truncation() {
            let path =
                std::env::temp_dir().join(format!("claudex-marker-{}.jsonl", uuid::Uuid::new_v4()));
            let row = br#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[]}}"#;
            fs::write(&path, [row.as_slice(), b"\n"].concat()).unwrap();
            let first = marker(&path, None).unwrap();
            assert_eq!(marker(&path, Some(&first)).unwrap().marker, first.marker);
            assert!(first.marker["position"].as_u64().unwrap() > 0);
            let mut stale = first.clone();
            stale.created = Some(SystemTime::UNIX_EPOCH);
            stale.marker["generation"] = json!("prior generation");
            assert_eq!(marker(&path, Some(&stale)).unwrap().marker, first.marker);
            fs::write(&path, b"{}\n").unwrap();
            let shorter = marker(&path, Some(&first)).unwrap();
            assert_eq!(shorter.marker["position"], 0);
            assert_ne!(shorter.marker["generation"], first.marker["generation"]);
            fs::remove_file(&path).unwrap();
            assert!(marker(&path, Some(&shorter)).is_none());
        }
        #[test]
        fn a_reader_reports_the_file_it_read_before_the_catalog_knows() {
            let id = uuid::Uuid::new_v4().to_string();
            let (old, new) = (
                std::env::temp_dir().join(format!("claudex-old-{id}.jsonl")),
                std::env::temp_dir().join(format!("claudex-new-{id}.jsonl")),
            );
            fs::write(&old, b"{\"a\":1}\n").unwrap();
            fs::write(&new, b"{\"b\":1}\n").unwrap();
            // Two files can share a size and both times.
            let at = fs::metadata(&old).unwrap().modified().unwrap();
            File::options()
                .write(true)
                .open(&new)
                .unwrap()
                .set_modified(at)
                .unwrap();
            let before = evidence_of(&id, &old);
            let after = evidence_of(&id, &new);
            assert!(before["generation"].is_string());
            assert_ne!(before["generation"], after["generation"]);
            fs::remove_file(&old).unwrap();
            fs::remove_file(&new).unwrap();
        }
        #[test]
        fn bounded_scanner_ignores_refresh_and_waits_for_complete_large_message() {
            use std::io::Write;
            let path = std::env::temp_dir().join(format!(
                "claudex-unread-{}-{}.jsonl",
                std::process::id(),
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let mut file = File::create(&path).unwrap();
            writeln!(
                file,
                "{}",
                json!({"type":"session_meta","payload":{"padding":"x".repeat(300)}})
            )
            .unwrap();
            writeln!(file,"{}",r#"{"timestamp":"t","type":"response_item","payload":{"type":"message","role":"assistant","content":[]}}"#).unwrap();
            let first = marker(&path, None).unwrap();
            let pos = first.marker["position"].as_u64().unwrap();
            assert!(pos > 0);
            writeln!(
                file,
                "{}",
                json!({"timestamp":"t","type":"event_msg","payload":{"type":"token_count"}})
            )
            .unwrap();
            let metadata = marker(&path, Some(&first)).unwrap();
            assert_eq!(metadata.marker["position"], pos);
            write!(file,"{{\"timestamp\":\"t\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"assistant\",\"content\":[\"").unwrap();
            file.write_all(&vec![b'x'; 300_000]).unwrap();
            let partial = marker(&path, Some(&metadata)).unwrap();
            assert_eq!(partial.marker["position"], pos);
            let partial = marker(&path, Some(&partial)).unwrap();
            assert_eq!(partial.marker["position"], pos);
            writeln!(file, "\"]}}}}").unwrap();
            let complete = marker(&path, Some(&partial)).unwrap();
            assert!(complete.marker["position"].as_u64().unwrap() > pos);
            let mut current = complete;
            for field in ["channel", "phase"] {
                let before = current.marker["position"].clone();
                writeln!(file,r#"{{"type":"response_item","payload":{{"type":"message","role":"assistant","content":[{{"text":{}}}],"{}":"analysis"}}}}"#,json!("Đây là \"trích dẫn\" \\\\ ".repeat(16000)),field).unwrap();
                while current.cursor < file.metadata().unwrap().len() {
                    current = marker(&path, Some(&current)).unwrap();
                }
                assert_eq!(current.marker["position"], before);
            }
            drop(file);
            std::fs::remove_file(path).unwrap();
        }
        #[test]
        fn only_real_assistant_message_header_counts() {
            assert!(!assistant_header(br#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[],"channel":"analysis"}}"#));
            assert!(assistant_header(br#"{"timestamp":"t","ordinal":1,"type":"response_item","payload":{"type":"message","status":"completed","id":"m","role":"assistant","content":[],"phase":"final_answer"}}"#));
            assert!(assistant_header(br#"{"timestamp":"t","type":"response_item","payload":{"type":"message","role":"assistant","channel":"final","content":[]}}"#));
            assert!(!assistant_header(br#"{"timestamp":"t","type":"response_item","payload":{"type":"message","role":"assistant","channel":"analysis","content":[]}}"#));
            assert!(!assistant_header(
                br#"{"timestamp":"t","type":"event_msg","payload":{"type":"token_count"}}"#
            ));
            assert!(!assistant_header(br#"{"timestamp":"t","type":"response_item","payload":{"type":"message","role":"user","content":[]}}"#));
        }
    }
}
#[cfg(not(target_os = "android"))]
pub use host::{acknowledge, cached_evidence, evidence, evidence_of, flush, observe, sources};

#[cfg(not(target_os = "android"))]
pub fn foreground(ui: &crate::App) -> bool {
    use slint::{ComponentHandle, winit_030::WinitWindowAccessor};
    ui.window()
        .with_winit_window(|w| w.has_focus() && !w.is_minimized().unwrap_or(false))
        .unwrap_or(false)
}
