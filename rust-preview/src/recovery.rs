//! Supported native Desktop adapter for watchdog policy. No work happens on import.
use crate::{
    history, relay,
    watchdog::{self, Adapter, Candidate, Preflight, RecoveryRequest, TickReport, Watchdog},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::{File, Metadata},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, String>;
const MAX_SCAN: u64 = 32 * 1024 * 1024;
const MAX_LINE: usize = 16 * 1024 * 1024;
const MAX_AGE_SECONDS: f64 = 8.0 * 86400.0; // Covers the authoritative weekly reset window.
const TICK_SCAN_BUDGET: u64 = 64 * 1024 * 1024;

/// Caller schedules this on an ordinary background thread and owns the ledger/UI preference.
/// The old Python watchdog must be explicitly disabled; this module never changes it.
pub fn tick(watchdog: &mut Watchdog) -> Result<TickReport> {
    let prefs = crate::preferences::load()?;
    if !watchdog.enabled()? || !prefs.retry {
        return Ok(TickReport::default());
    }
    let adapter = NativeAdapter {
        home: history::home(),
    };
    adapter.conflict_guard()?;
    let client = relay::Client::open()?;
    check_features(&client.call("/v1/status", None)?, &client.epoch)?;
    let mut rows = Vec::new();
    let now = clock()?;
    let mut budget = TICK_SCAN_BUDGET;
    let mut chats = history::list(&adapter.home)?;
    chats.truncate(10000);
    // Retire entries as the visible chat set rotates. A per-miss filesystem sweep
    // at capacity would repeatedly stat thousands of unrelated rollouts.
    {
        let active: HashSet<&Path> = chats.iter().map(|c| c.path.as_path()).collect();
        cache()
            .lock()
            .map_err(|_| "cache_unavailable")?
            .retain(|path, _| active.contains(path.as_path()));
    }
    for chat in chats {
        if let Ok(Some(row)) = discover(&chat.path, &chat.id, &client.epoch, now, &mut budget) {
            // Even an already-finished newer turn supersedes an older queued retry.
            // Absence from a budget-limited scan is never proof of cancellation.
            // Opting in must not revive an old failure from before installation.
            if row["status"] == "failed"
                && row["ended_at"]
                    .as_f64()
                    .is_none_or(|t| t * 1000.0 < prefs.retry_since_ms as f64)
            {
                continue;
            }
            rows.push(row);
        }
    }
    watchdog.tick(clock()?, &rows, &adapter)
}
fn clock() -> Result<f64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "invalid_clock")?
        .as_secs_f64())
}

struct NativeAdapter {
    home: PathBuf,
}
impl NativeAdapter {
    fn conflict_guard(&self) -> Result<()> {
        let local = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|h| h.join("AppData/Local")))
            .ok_or("legacy_watchdog_state_unknown")?;
        for name in ["Cockdex", "CodexPoolMonitor"] {
            guard_old_ledger(&local.join(name).join("watchdog.sqlite"))?;
        }
        Ok(())
    }
    fn chat(&self, id: &str) -> Result<history::Chat> {
        history::list(&self.home)?
            .into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| "desktop_metadata_changed".into())
    }
    fn fresh(&self, candidate: &Candidate) -> Result<Preflight> {
        let prefs = crate::preferences::load()?;
        if !prefs.retry
            || candidate.raw["ended_at"]
                .as_f64()
                .is_none_or(|end| end * 1000.0 < prefs.retry_since_ms as f64)
        {
            return Err("retry_disabled".into());
        }
        let now = clock()?;
        let due = watchdog::retry_at(
            candidate.raw["ended_at"]
                .as_f64()
                .ok_or("invalid_failure")?,
            &candidate.raw["error"],
        )
        .ok_or("invalid_failure")?;
        if now < due || now >= due + watchdog::FRESH_SECONDS {
            return Err("retry_window_changed".into());
        }
        self.conflict_guard()?;
        let client = relay::Client::open().map_err(|_| "relay_preflight_unavailable")?;
        let features = client
            .call("/v1/status", None)
            .map_err(|_| "relay_preflight_unavailable")?;
        check_features(&features, candidate.owner_id())?;
        let chat = self.chat(candidate.thread_id())?;
        let observed =
            observe(&chat.path, &chat.id, &client.epoch)?.ok_or("failed_turn_unproven")?;
        if observed.row["status"] != "failed"
            || observed.row["turn_id"] != candidate.turn_id()
            || observed.row["ended_at"] != candidate.raw["ended_at"]
            || observed.row["last_activity_at"] != candidate.raw["last_activity_at"]
            || observed.row["model"] != candidate.raw["model"]
            || observed.row["effort"] != candidate.raw["effort"]
            || observed.row["started_at"] != candidate.raw["started_at"]
            || observed.row["request_observed"] != candidate.raw["request_observed"]
            || observed.row["pending_tool_count"] != 0
        {
            return Err("failed_turn_changed".into());
        }
        let pending = client
            .call("/v1/pending", None)
            .map_err(|_| "relay_preflight_unavailable")?;
        if pending["pending"]
            .as_array()
            .ok_or("pending_state_unavailable")?
            .iter()
            .any(|p| {
                p["thread_id"] == candidate.thread_id()
                    && p.get("state").is_none_or(|s| s == "pending")
            })
        {
            return Err("pending_native_request".into());
        }
        // Never bypass an unresolved application send, even when the native pending list is empty.
        if relay::pending(candidate.thread_id())?.is_some() {
            return Err("pending_uncertain_operation".into());
        }
        let controls = features["native_chat_controls"] == true;
        let state = if controls {
            client
                .state(candidate.thread_id(), false)
                .map_err(|_| "relay_preflight_unavailable")?
        } else {
            json!({"thread_id":candidate.thread_id(),"epoch":client.epoch,"status":{"type":"failed"},"goal":read_goal(&self.home,candidate.thread_id())?})
        };
        if state["thread_id"] != candidate.thread_id() || state["epoch"] != candidate.owner_id() {
            return Err("owner_changed".into());
        }
        let same_turn = state["resume"]["turn_id"] == candidate.turn_id();
        if controls
            && !same_turn
            && !matches!(
                state["resume"]["reason"].as_str(),
                Some("goal_active" | "not_loaded")
            )
        {
            return Err("failed_turn_changed".into());
        }
        let binding = &candidate.raw["terminal_goal"];
        if &observed.row["terminal_goal"] != binding {
            return Err("goal_identity_changed".into());
        }
        if !binding.is_null() {
            let current = &state["goal"];
            if !controls
                || *binding
                    != json!([
                        chat.id,
                        current["createdAt"],
                        current["status"],
                        current["updatedAt"]
                    ])
            {
                return Err("goal_identity_changed".into());
            }
        }
        let goal = (!state["goal"].is_null()).then(|| state["goal"].clone());
        // The model/effort fields are observed, never inserted into a recovery message.
        let guarded_retry = features["guarded_retry"] == true && controls;
        if let Some(g) = goal.as_ref().filter(|g| g["status"] == "paused") {
            if !guarded_retry || !watchdog::independent_turn(&observed.row, g) {
                return Err("goal_not_resumable".into());
            }
            // Keep this operation queued, with its original UUID and expiry,
            // until the owning Desktop can check the turn against the pause.
            if features["paused_goal_turn_retry"] != true {
                return Err("relay_update_pending".into());
            }
        }
        let native_status = state["status"]["type"].as_str().unwrap_or("unknown");
        let fresh = Preflight {
            owner_id: client.epoch,
            thread_id: chat.id,
            failed_turn_id: candidate.turn_id().into(),
            desktop: true,
            is_subagent: false,
            status: native_status.into(),
            guarded_retry,
            pending_approval: false,
            pending_tool_count: 0,
            // A turn interrupted by the user was already excluded in Turn::row.
            // Goal pauses are checked separately against this request's start.
            manual_paused: false,
            goal,
            model: state.get("model").cloned(),
            effort: state.get("effort").cloned(),
        };
        // Source still must be the exact caught-up file after all native/goal reads.
        if stamp(&std::fs::metadata(&chat.path).map_err(|_| "source_changed")?) != observed.stamp {
            return Err("source_changed".into());
        }
        Ok(fresh)
    }
}
impl Adapter for NativeAdapter {
    fn preflight(&self, candidate: &Candidate) -> Result<Preflight> {
        self.fresh(candidate)
    }
    fn send(&self, request: &RecoveryRequest) -> Result<Value> {
        // Core has persisted submitted. Recheck before opening the only supported send route.
        let checked = self.fresh(&request.candidate).and_then(|fresh| {
            watchdog::recovery_request(
                &request.candidate,
                &fresh,
                uuid::Uuid::parse_str(&request.operation_id).map_err(|_| "invalid_operation")?,
            )
        });
        let checked = match checked {
            Ok(v) => v,
            Err(reason)
                if matches!(
                    reason.as_str(),
                    "relay_preflight_unavailable" | "source_changed" | "source_unavailable"
                ) =>
            {
                return Err("not_dispatched".into());
            }
            Err(_) => {
                return Ok(
                    json!({"state":"rejected","reason":"native_preflight_changed","may_have_sent":false}),
                );
            }
        };
        if checked.body != request.body {
            return Ok(
                json!({"state":"rejected","reason":"recovery_payload_changed","may_have_sent":false}),
            );
        }
        let client = relay::Client::open().map_err(|_| "not_dispatched")?;
        if client.epoch != request.candidate.owner_id() {
            return Ok(json!({"state":"rejected","reason":"owner_changed","may_have_sent":false}));
        }
        if !crate::preferences::load()?.retry {
            return Ok(json!({"state":"rejected","reason":"retry_disabled","may_have_sent":false}));
        }
        let now = clock()?;
        let due = watchdog::retry_at(
            request.candidate.raw["ended_at"]
                .as_f64()
                .ok_or("invalid_failure")?,
            &request.candidate.raw["error"],
        )
        .ok_or("invalid_failure")?;
        if now < due || now >= due + watchdog::FRESH_SECONDS {
            return Ok(
                json!({"state":"rejected","reason":"retry_window_changed","may_have_sent":false}),
            );
        }
        // No configure, goal_set(user_action), thread surgery, bridge, or alternate transport.
        client
            .prepare("/v1/message", Some(checked.body))
            .map_err(|_| "not_dispatched")?
            .submit()
    }
}
fn check_features(features: &Value, epoch: &str) -> Result<()> {
    if features["alive"] != true || features["human_messages"] != true || features["epoch"] != epoch
    {
        return Err("native_recovery_unavailable".into());
    }
    Ok(())
}
fn read_goal(home: &Path, id: &str) -> Result<Value> {
    let db = Connection::open_with_flags(
        home.join("goals_1.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|_| "goal_state_unavailable")?;
    db.busy_timeout(Duration::from_millis(150))
        .map_err(|_| "goal_state_unavailable")?;
    let state: Option<String> = db
        .query_row(
            "SELECT status FROM thread_goals WHERE thread_id=?",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| "goal_state_unavailable")?;
    Ok(state
        .map(|status| json!({"threadId":id,"status":status}))
        .unwrap_or(Value::Null))
}
fn guard_old_ledger(path: &Path) -> Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("legacy_watchdog_state_unknown".into()),
    };
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("legacy_watchdog_state_unknown".into());
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "legacy_watchdog_state_unknown")?;
    db.busy_timeout(Duration::from_millis(150))
        .map_err(|_| "legacy_watchdog_state_unknown")?;
    let value: String = db
        .query_row("SELECT value FROM settings WHERE key='enabled'", [], |r| {
            r.get(0)
        })
        .map_err(|_| "legacy_watchdog_state_unknown")?;
    old_enabled(&value)
}
// Called only by the explicit transfer button. Read the very same settings
// row that the previous watchdog consults before each dispatch. A stale file
// alone is never evidence that the previous process is running.
pub(crate) fn transfer_retry() -> Result<crate::preferences::Prefs> {
    if crate::preferences::sandbox() {
        return Err("Chế độ kiểm thử".into());
    }
    let client = relay::Client::open()?;
    let f = client.call("/v1/status", None)?;
    if f["alive"] != true
        || f["epoch"] != client.epoch
        || f["guarded_retry"] != true
        || f["native_chat_controls"] != true
        || f["human_messages"] != true
    {
        return Err("Cần kết nối relay Rust hỗ trợ khôi phục trước khi chuyển.".into());
    }
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or("Không tìm thấy dữ liệu Cockdex cũ.")?;
    let root = relay::base()?.join("rust-preview");
    let mut prefs = crate::preferences::load()?;
    if !prefs.retry {
        return Err("Tự thử lại đã tắt.".into());
    }
    let mut chosen = None;
    for name in ["Cockdex", "CodexPoolMonitor"] {
        let path = local.join(name).join("watchdog.sqlite");
        match guard_old_ledger(&path) {
            Ok(()) => (),
            Err(e) if e == "legacy_watchdog_enabled" && chosen.is_none() => chosen = Some(path),
            _ => {
                return Err("Hãy kiểm tra cài đặt thử lại của các bản cũ trước khi chuyển.".into());
            }
        }
    }
    let path = chosen.ok_or("Trạng thái đã thay đổi. Đang kiểm tra lại.")?;
    transfer_at(&path, || {
        prefs.retry_since_ms = chrono::Utc::now().timestamp_millis();
        crate::preferences::write_at(&root, prefs)
    })?;
    Ok(prefs)
}

fn transfer_at(path: &Path, save_cutoff: impl FnOnce() -> Result<()>) -> Result<()> {
    const BUSY: &str = "Chưa thể chuyển. Bản cũ vẫn giữ cài đặt thử lại.";
    let meta = std::fs::symlink_metadata(path).map_err(|_| BUSY)?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(BUSY.into());
    }
    let mut db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| BUSY)?;
    db.busy_timeout(Duration::from_millis(250))
        .map_err(|_| BUSY)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| BUSY)?;
    let pending: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM operations WHERE state='submitted'
            OR (state='queued' AND due_at + ?1 > ?2))",
            rusqlite::params![watchdog::FRESH_SECONDS, clock()?],
            |row| row.get(0),
        )
        .map_err(|_| BUSY)?;
    if pending {
        return Err("Bản cũ còn lượt đang chờ hoặc đang gửi. Hãy đợi xử lý xong.".into());
    }
    if tx
        .execute(
            "UPDATE settings SET value='false' WHERE key='enabled' AND value='true'",
            [],
        )
        .map_err(|_| BUSY)?
        != 1
    {
        return Err(BUSY.into());
    }
    save_cutoff()?;
    tx.commit().map_err(|_| BUSY)?;
    guard_old_ledger(path).map_err(|_| "Chưa xác nhận được trạng thái sau khi chuyển.".to_string())
}

fn old_enabled(value: &str) -> Result<()> {
    match value {
        "false" => Ok(()),
        "true" => Err("legacy_watchdog_enabled".into()),
        _ => Err("legacy_watchdog_state_unknown".into()),
    }
}

#[derive(Clone, PartialEq, Debug)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
}
fn stamp(meta: &Metadata) -> Stamp {
    Stamp {
        len: meta.len(),
        modified: meta.modified().ok(),
        created: meta.created().ok(),
    }
}
struct Observation {
    row: Value,
    stamp: Stamp,
}
struct Cached {
    stamp: Stamp,
    row: Option<Value>,
}
fn cache() -> &'static Mutex<HashMap<PathBuf, Cached>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Cached>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}
fn discover(
    path: &Path,
    id: &str,
    epoch: &str,
    now: f64,
    budget: &mut u64,
) -> Result<Option<Value>> {
    let metadata = std::fs::symlink_metadata(path).map_err(|_| "source_unavailable")?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Ok(None);
    }
    let current = stamp(&metadata);
    if current
        .modified
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .is_some_and(|t| now - t.as_secs_f64() > MAX_AGE_SECONDS)
    {
        return Ok(None);
    }
    if let Some(saved) = cache()
        .lock()
        .map_err(|_| "cache_unavailable")?
        .get(path)
        .filter(|v| v.stamp == current)
    {
        let mut row = saved.row.clone();
        if let Some(row) = &mut row {
            row["owner_id"] = json!(epoch)
        }
        return Ok(row);
    }
    if *budget < 65536 {
        return Err("scan_budget_exhausted".into());
    }
    let observed = observe_budget(path, id, epoch, budget)?;
    let row = observed.map(|o| o.row);
    let mut cache = cache().lock().map_err(|_| "cache_unavailable")?;
    if cache.len() >= 10000 && !cache.contains_key(path) {
        return Ok(row);
    }
    cache.insert(
        path.to_path_buf(),
        Cached {
            stamp: current,
            row: row.clone(),
        },
    );
    Ok(row)
}
fn timestamp(value: &Value) -> Option<f64> {
    chrono::DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|t| t.timestamp_millis() as f64 / 1000.0)
}
fn observe(path: &Path, id: &str, epoch: &str) -> Result<Option<Observation>> {
    observe_budget(path, id, epoch, &mut (MAX_SCAN + 262144))
}
fn observe_budget(
    path: &Path,
    id: &str,
    epoch: &str,
    budget: &mut u64,
) -> Result<Option<Observation>> {
    let before = std::fs::symlink_metadata(path).map_err(|_| "source_unavailable")?;
    if !before.is_file() || before.file_type().is_symlink() {
        return Err("source_unavailable".into());
    }
    let initial = stamp(&before);
    let mut file = File::open(path).map_err(|_| "source_unavailable")?;
    if stamp(&file.metadata().map_err(|_| "source_unavailable")?) != initial {
        return Err("source_changed".into());
    }
    let mut header = Vec::new();
    let header_len = initial.len.min(262144);
    if *budget < header_len {
        return Err("scan_budget_exhausted".into());
    }
    *budget -= header_len;
    Read::by_ref(&mut file)
        .take(header_len)
        .read_to_end(&mut header)
        .map_err(|_| "source_unavailable")?;
    let trusted = header
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .find(|v| v["type"] == "session_meta" && v["payload"]["id"] == id);
    let Some(meta) = trusted else { return Ok(None) };
    if !desktop_header(&meta["payload"], id) {
        return Ok(None);
    }
    // Read backwards in 64KiB chunks and stop at the newest complete task_started.
    // Completed/negative observations are cached too, so unchanged histories are stat-only.
    let Some(bytes) = task_tail(&mut file, initial.len, budget)? else {
        return Ok(None);
    };
    let mut state = Turn::default();
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        if line.len() > MAX_LINE || line.last() != Some(&b'\n') {
            return Ok(None);
        }
        // Validate compaction snapshots but skip their nested history without
        // allocating a second copy of the conversation or inline images.
        if line.len() > 256 * 1024 {
            #[derive(serde::Deserialize)]
            struct Header {
                r#type: String,
            }
            let header: Header =
                serde_json::from_slice(line).map_err(|_| "source_record_invalid")?;
            if header.r#type == "compacted" {
                continue;
            }
        }
        let item: Value = serde_json::from_slice(line).map_err(|_| "source_record_invalid")?;
        // Desktop can reapply its current settings while a quota retry is
        // waiting. This snapshot alone is neither user input nor a new turn.
        // Require the same thread and both effective settings. A mismatch
        // cancels this retry even if a subsequent snapshot changes back.
        let p = &item["payload"];
        if state.status == "failed"
            && item["type"] == "event_msg"
            && p["type"] == "thread_settings_applied"
        {
            let settings = &p["thread_settings"];
            if p["thread_id"] != id
                || state
                    .model
                    .as_deref()
                    .is_none_or(|m| settings["model"] != m)
                || state
                    .effort
                    .as_deref()
                    .is_none_or(|e| settings["reasoning_effort"] != e)
            {
                state.blocked_by_input = true;
            }
            continue;
        }
        state.feed(&item);
    }
    if stamp(&file.metadata().map_err(|_| "source_unavailable")?) != initial
        || stamp(&std::fs::metadata(path).map_err(|_| "source_unavailable")?) != initial
    {
        return Err("source_changed".into());
    }
    Ok(state.row(id, epoch).map(|row| Observation {
        row,
        stamp: initial,
    }))
}
fn task_tail(file: &mut File, len: u64, budget: &mut u64) -> Result<Option<Vec<u8>>> {
    let minimum = len.saturating_sub(MAX_SCAN);
    let mut end = len;
    // Grow backwards in a single buffer. A long image or compaction line
    // spanning many reads must not be copied again on every 64 KiB boundary.
    let mut bytes = Vec::new();
    let mut completed = 0;
    let mut marker = *b"task_started";
    marker.reverse();
    let finder = memchr::memmem::Finder::new(&marker);
    while end > minimum {
        let start = end.saturating_sub(65536).max(minimum);
        let count = end - start;
        if *budget < count {
            return Err("scan_budget_exhausted".into());
        }
        *budget -= count;
        file.seek(SeekFrom::Start(start))
            .map_err(|_| "source_unavailable")?;
        let old = bytes.len();
        bytes.resize(old + count as usize, 0);
        file.read_exact(&mut bytes[old..])
            .map_err(|_| "source_unavailable")?;
        bytes[old..].reverse();
        if bytes.first() != Some(&b'\n') {
            return Ok(None);
        }
        // In reverse order each newline begins a record. Only examine
        // complete records, retaining the unfinished prefix for the next read.
        let mut cursor = old.max(1);
        loop {
            let boundary = match memchr::memchr(b'\n', &bytes[cursor..]) {
                Some(at) => cursor + at,
                None if start == 0 => bytes.len(),
                None => break,
            };
            let line = &mut bytes[completed..boundary];
            if line.len() > MAX_LINE {
                return Ok(None);
            }
            if finder.find(line).is_some() {
                line.reverse();
                let found = serde_json::from_slice::<Value>(line).is_ok_and(|item| {
                    item["type"] == "event_msg" && item["payload"]["type"] == "task_started"
                });
                line.reverse();
                if found {
                    bytes.truncate(boundary);
                    bytes.reverse();
                    return Ok(Some(bytes));
                }
            }
            completed = boundary;
            if boundary == bytes.len() {
                break;
            }
            cursor = boundary + 1;
        }
        if bytes.len() - completed > MAX_LINE {
            return Ok(None);
        }
        end = start;
    }
    Ok(None)
}
fn desktop_header(p: &Value, id: &str) -> bool {
    p["id"] == id
        && p["source"] == "vscode"
        && p["originator"]
            .as_str()
            .is_some_and(|v| v.starts_with("Codex Desktop"))
        && p.get("forked_from_id").is_none_or(Value::is_null)
        && !matches!(
            p["thread_source"].as_str(),
            Some("agent_forked_thread" | "subagent")
        )
}
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
struct Turn {
    id: Option<String>,
    status: String,
    ended: f64,
    last: f64,
    error: Value,
    pending: HashSet<String>,
    blocked_by_input: bool,
    terminal_goal: Option<Value>,
    started_at: Option<i64>,
    request_observed: bool,
    model: Option<String>,
    effort: Option<String>,
}
impl Turn {
    fn feed(&mut self, item: &Value) {
        let Some(at) = timestamp(&item["timestamp"]) else {
            return;
        };
        let p = &item["payload"];
        // Only the failed turn's own context is evidence of its effective
        // configuration. Never inherit a preceding turn or write these values.
        if item["type"] == "turn_context"
            && self.status == "running"
            && self.id.is_some()
            && p["turn_id"].as_str() == self.id.as_deref()
        {
            let field = |v: &Value| {
                v.as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 256)
                    .map(str::to_owned)
            };
            self.model = field(&p["model"]);
            self.effort = field(&p["effort"]);
        }
        if self.status == "running" && watchdog::requested_work(item) {
            self.request_observed = true;
        }
        if self.status == "running"
            && item["type"] == "event_msg"
            && p["type"] == "thread_goal_updated"
            && p["goal"]["status"] == "paused"
        {
            self.blocked_by_input = true;
        }
        // Desktop may persist the automatic goal transition after task_complete.
        // This is metadata, not a newer user turn. Keep its identity for native
        // readback, without caching the goal objective or budget.
        if self.status == "failed"
            && item["type"] == "event_msg"
            && p["type"] == "thread_goal_updated"
        {
            let goal = &p["goal"];
            if matches!(
                goal["status"].as_str(),
                Some("blocked" | "usageLimited" | "usage_limited")
            ) && goal["threadId"] == p["threadId"]
                && goal["createdAt"]
                    .as_i64()
                    .is_some_and(|t| t > 0 && t as f64 <= self.ended)
                && goal["updatedAt"].is_i64()
            {
                self.terminal_goal = Some(json!([
                    goal["threadId"],
                    goal["createdAt"],
                    goal["status"],
                    goal["updatedAt"]
                ]));
                return;
            }
            self.blocked_by_input = true;
        }
        if item["type"] == "event_msg"
            && matches!(
                p["type"].as_str(),
                Some(
                    "task_complete"
                        | "task_failed"
                        | "turn_failed"
                        | "turn_aborted"
                        | "task_aborted"
                        | "shutdown_complete"
                )
            )
        {
            if p["turn_id"]
                .as_str()
                .is_some_and(|id| self.id.as_deref() != Some(id))
            {
                return;
            }
            let (status, error) = terminal(p);
            // A final task_complete envelope can follow a more specific error.
            // Do not advance the activity clock for a redundant envelope: that
            // would invalidate the failed turn. Never undo a manual interruption.
            if matches!(self.status.as_str(), "cancelled" | "blocked" | "stopped")
                || (self.status == "failed" && status == "completed")
            {
                return;
            }
            self.last = self.last.max(at);
            self.status = status.into();
            self.error = error;
            self.ended = at;
            return;
        }
        self.last = self.last.max(at);
        if item["type"] == "event_msg" {
            match p["type"].as_str().unwrap_or("") {
                "task_started" => {
                    self.id = p["turn_id"].as_str().map(str::to_string);
                    self.status = "running".into();
                    self.started_at = p["started_at"]
                        .as_i64()
                        .filter(|start| *start > 0 && *start <= at.ceil() as i64);
                    self.request_observed = watchdog::peer_request_started(p);
                    self.error = Value::Null;
                    self.ended = 0.0;
                    self.pending.clear();
                    self.blocked_by_input = false;
                    self.terminal_goal = None;
                    self.model = None;
                    self.effort = None;
                }
                "user_message" if self.status == "failed" => self.blocked_by_input = true,
                _ => (),
            }
        } else if item["type"] == "response_item" {
            if let Some(call) = p["call_id"].as_str() {
                match p["type"].as_str() {
                    Some("function_call" | "custom_tool_call") => {
                        self.pending.insert(call.into());
                    }
                    Some("function_call_output" | "custom_tool_call_output") => {
                        self.pending.remove(call);
                    }
                    _ => (),
                }
            }
        }
    }
    fn row(self, id: &str, epoch: &str) -> Option<Value> {
        let turn = self.id?;
        if self.blocked_by_input
            || matches!(
                self.status.as_str(),
                "cancelled" | "completed" | "blocked" | "stopped"
            )
        {
            return Some(json!({"thread_id":id,"turn_id":turn,"status":"superseded"}));
        }
        if !matches!(self.status.as_str(), "failed" | "running") {
            return None;
        }
        let mut row = json!({"terminal_goal":self.terminal_goal,"owner_id":epoch,"thread_id":id,"turn_id":turn,"source":"desktop","is_subagent":false,"pending_approval":false,"pending_tool_count":self.pending.len(),"status":self.status,"ended_at":self.ended,"last_activity_at":self.last,"error":self.error});
        row["started_at"] = json!(self.started_at);
        row["request_observed"] = json!(self.request_observed);
        if let Some(model) = self.model {
            row["model"] = json!(model);
        }
        if let Some(effort) = self.effort {
            row["effort"] = json!(effort);
        }
        Some(row)
    }
}
fn terminal(p: &Value) -> (&'static str, Value) {
    let event = p["type"].as_str().unwrap_or("");
    let status = p["status"].as_str().unwrap_or("").to_ascii_lowercase();
    // Explicit interruption wins even if a provider also attached a stale error.
    if ["turn_aborted", "task_aborted"].contains(&event)
        || ["cancelled", "canceled", "interrupted", "aborted"].contains(&status.as_str())
    {
        return ("cancelled", Value::Null);
    }
    if event == "shutdown_complete" {
        return ("stopped", Value::Null);
    }
    if p.get("error")
        .is_some_and(|e| !e.is_null() && e != &Value::Bool(false))
    {
        let error = &p["error"];
        let code = error
            .get("codex_error_info")
            .or_else(|| error.get("codexErrorInfo"))
            .or_else(|| error.get("code"))
            .cloned()
            .unwrap_or(json!("native_error"));
        return (
            "failed",
            json!({"code":code,"message":error["message"].as_str().unwrap_or("Native turn failed."),"reset_at":error.get("reset_at").cloned().unwrap_or(Value::Null)}),
        );
    }
    if ["failed", "error", "systemerror"].contains(&status.as_str())
        || ["task_failed", "turn_failed"].contains(&event)
    {
        return (
            "failed",
            json!({"code":"native_error","message":"Native turn failed."}),
        );
    }
    if status == "blocked" {
        return ("blocked", json!({"code":"blocked"}));
    }
    if status.is_empty() || ["completed", "done", "success"].contains(&status.as_str()) {
        return ("completed", Value::Null);
    }
    ("blocked", json!({"code":"unknown_terminal_status"}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(kind: &str, turn: &str, seconds: u32) -> Value {
        json!({"type":"event_msg","timestamp":format!("2026-12-16T10:00:{seconds:02}Z"),"payload":{"type":kind,"turn_id":turn}})
    }
    #[test]
    fn interruption_never_becomes_provider_failure() {
        let mut p = json!({"type":"turn_aborted","error":{"code":"serverOverloaded"}});
        assert_eq!(terminal(&p).0, "cancelled");
        p["type"] = json!("task_complete");
        p["status"] = json!("interrupted");
        assert_eq!(terminal(&p).0, "cancelled");
    }
    #[test]
    fn new_turn_and_user_input_invalidate_old_failure() {
        let mut state = Turn::default();
        state.feed(&event("task_started", "a", 1));
        let context = json!({"timestamp":"2026-12-16T10:00:01Z","type":"turn_context",
            "payload":{"turn_id":"a","model":"chosen","effort":"xhigh"}});
        state.feed(&context);
        assert_eq!(state.model.as_deref(), Some("chosen"));
        let mut failed = event("task_failed", "a", 2);
        failed["payload"]["error"] = json!({"code":"serverOverloaded"});
        state.feed(&failed);
        state.feed(&event("task_complete", "a", 3));
        assert_eq!(state.status, "failed");
        assert_eq!(state.last, state.ended);
        assert!(Candidate::parse(&state.clone().row("t", "o").unwrap()).is_some());
        state.feed(&event("task_started", "b", 4));
        state.feed(&context);
        assert!(state.model.is_none() && state.effort.is_none());
        let mut same = context.clone();
        same["payload"]["turn_id"] = json!("b");
        state.feed(&same);
        state.feed(&failed);
        assert_eq!(state.id.as_deref(), Some("b"));
        assert_eq!(state.status, "running");
        let mut current_failed = event("task_failed", "b", 4);
        current_failed["payload"]["error"] = json!({"code":"serverOverloaded"});
        state.feed(&current_failed);
        let mut lifecycle = event("thread_goal_updated", "b", 5);
        lifecycle["payload"]["threadId"] = json!("t");
        lifecycle["payload"]["goal"] = json!({
            "threadId":"t", "status":"blocked", "createdAt":100, "updatedAt":200
        });
        state.feed(&lifecycle);
        assert_eq!(state.last, state.ended);
        assert_eq!(state.terminal_goal, Some(json!(["t", 100, "blocked", 200])));
        // Cross the former 2 MiB cutoff and a chunk boundary. A nested
        // task_started marker in compacted history is not a new turn.
        let path = std::env::temp_dir().join(format!("watch-{}.jsonl", uuid::Uuid::new_v4()));
        let snapshot = json!({"type":"compacted","payload":{"nested":event("task_started","x",3),
            "padding":"x".repeat(2 * 1024 * 1024)}});
        let header = json!({"type":"session_meta","payload":{"id":"t","source":"vscode","originator":"Codex Desktop"}});
        let mut bytes = Vec::new();
        for item in [
            header,
            event("task_started", "a", 1),
            event("task_started", "b", 1),
            same,
            snapshot,
            current_failed,
            lifecycle,
        ] {
            serde_json::to_writer(&mut bytes, &item).unwrap();
            bytes.push(b'\n');
        }
        std::fs::write(&path, &bytes).unwrap();
        let observed = observe(&path, "t", "o").unwrap().unwrap().row;
        assert_eq!(observed["turn_id"], "b");
        assert_eq!(observed["terminal_goal"][2], "blocked");
        assert!(Candidate::parse(&observed).is_some());
        let mut settings = json!({"timestamp":"2026-12-16T10:00:06Z","type":"event_msg",
            "payload":{"type":"thread_settings_applied","thread_id":"t",
            "thread_settings":{"model":"chosen","reasoning_effort":"xhigh"}}});
        serde_json::to_writer(&mut bytes, &settings).unwrap();
        bytes.push(b'\n');
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(observe(&path, "t", "o").unwrap().unwrap().row, observed);
        settings["payload"]["thread_settings"]["reasoning_effort"] = json!("medium");
        serde_json::to_writer(&mut bytes, &settings).unwrap();
        bytes.push(b'\n');
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(
            observe(&path, "t", "o").unwrap().unwrap().row["status"],
            "superseded"
        );
        bytes.pop();
        std::fs::write(&path, bytes).unwrap();
        assert!(observe(&path, "t", "o").unwrap().is_none());
        std::fs::remove_file(path).unwrap();
        assert_eq!(observed["model"], "chosen");
        assert_eq!(observed["effort"], "xhigh");
        state.feed(&event("user_message", "b", 6));
        let row = state.row("t", "o").unwrap();
        assert_eq!(row["status"], "superseded");
        assert!(Candidate::parse(&row).is_none());
    }
    #[test]
    fn pending_tool_is_preserved_across_failure() {
        let mut state = Turn::default();
        state.feed(&event("task_started", "a", 1));
        state.feed(&json!({"timestamp":"2026-12-16T10:00:02Z","type":"response_item","payload":{"type":"function_call","call_id":"native-job"}}));
        let mut fail = event("task_failed", "a", 3);
        fail["payload"]["error"] = json!({"code":"serverOverloaded"});
        state.feed(&fail);
        let row = state.row("t", "o").unwrap();
        assert_eq!(row["pending_tool_count"], 1);
        assert!(Candidate::parse(&row).is_none());
    }
    #[test]
    fn old_config_and_subagent_are_fail_closed() {
        assert!(old_enabled("false").is_ok());
        assert_eq!(old_enabled("true").unwrap_err(), "legacy_watchdog_enabled");
        assert!(old_enabled("unknown").is_err());
        let path = std::env::temp_dir().join(format!("{}.sqlite", uuid::Uuid::new_v4()));
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT);
            INSERT INTO settings VALUES('enabled','true');
            CREATE TABLE operations(state TEXT,due_at REAL);
            INSERT INTO operations VALUES('submitted',0);",
        )
        .unwrap();
        assert!(transfer_at(&path, || panic!("busy transfer")).is_err());
        db.execute(
            "UPDATE operations SET state='queued',due_at=?1",
            [clock().unwrap()],
        )
        .unwrap();
        assert!(transfer_at(&path, || panic!("queued transfer")).is_err());
        db.execute("UPDATE operations SET due_at=0", []).unwrap();
        assert!(transfer_at(&path, || Err("write failed".into())).is_err());
        assert_eq!(
            guard_old_ledger(&path).unwrap_err(),
            "legacy_watchdog_enabled"
        );
        transfer_at(&path, || Ok(())).unwrap();
        assert!(guard_old_ledger(&path).is_ok());
        drop(db);
        std::fs::remove_file(path).unwrap();
        let p = json!({"id":"t","source":"vscode","originator":"Codex Desktop"});
        assert!(desktop_header(&p, "t"));
        let mut p = p;
        p["source"] = json!({"subagent":{}});
        assert!(!desktop_header(&p, "t"));
    }
}
