//! Supported native Desktop adapter for watchdog policy. No work happens on import.
use super::{
    history, relay,
    watchdog::{self, Adapter, Candidate, Preflight, RecoveryRequest, TickReport, Watchdog},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::{File, Metadata},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, String>;
// Per-record bound, never a limit on the length of a Desktop turn.
const MAX_LINE: usize = 64 * 1024 * 1024;
const MAX_AGE_SECONDS: f64 = 8.0 * 86400.0; // Covers the authoritative weekly reset window.
const TICK_SCAN_BUDGET: u64 = 64 * 1024 * 1024;

/// Caller schedules this on an ordinary background thread and owns the ledger/UI preference.
/// The old Python watchdog must be explicitly disabled; this module never changes it.
pub fn tick(watchdog: &mut Watchdog) -> Result<TickReport> {
    let prefs = super::preferences::load()?;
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
        let local = super::legacy_root()?;
        for name in ["Claudex", "CodexPoolMonitor"] {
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
        let prefs = super::preferences::load()?;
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
        if !super::preferences::load()?.retry {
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
// Called only when the user switches retry on. Read the very same settings
// row that the previous watchdog consults before each dispatch. A stale file
// alone is never evidence that the previous process is running.
pub(crate) fn transfer_retry() -> Result<super::preferences::Prefs> {
    if super::preferences::sandbox() {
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
    let local = super::legacy_root()?;
    let root = relay::base()?.join("rust-preview");
    let mut prefs = super::preferences::load()?;
    if !prefs.retry {
        return Err("Tự thử lại đã tắt.".into());
    }
    let mut chosen = None;
    for name in ["Claudex", "CodexPoolMonitor"] {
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
        super::preferences::write_at(&root, prefs)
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
    observe_budget(path, id, epoch, &mut { u64::MAX })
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
    // A single task can contain many compactions, including snapshots larger
    // than 16 MiB. Locate its start without retaining the history, then fold
    // one record at a time. A budget miss resumes the scan on the next tick.
    let Some(start) = latest_start(&mut file, path, &initial, budget)? else {
        return Ok(None);
    };
    file.seek(SeekFrom::Start(start))
        .map_err(|_| "source_unavailable")?;
    let mut reader = BufReader::with_capacity(65536, file.by_ref().take(initial.len - start));
    let mut state = Turn::default();
    let mut record = Vec::new();
    loop {
        record.clear();
        let count = Read::by_ref(&mut reader)
            .take((MAX_LINE + 1) as u64)
            .read_until(b'\n', &mut record)
            .map_err(|_| "source_unavailable")?;
        if count == 0 {
            break;
        }
        if count > MAX_LINE || record.last() != Some(&b'\n') {
            return Ok(None);
        }
        let line = record.as_slice();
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
        let p = &item["payload"];
        if item["type"] == "event_msg"
            && p["type"] == "thread_settings_applied"
            && matches!(state.status.as_str(), "running" | "failed")
        {
            let settings = &p["thread_settings"];
            if state.status == "running" {
                // The in-flight request can still report Persistent in its
                // context after Desktop has already applied a different effort
                // for the next turn. Compare with that exact, pre-failure
                // snapshot, never a guessed mapping between effort names.
                if p["thread_id"] == id
                    && p.get("turn_id")
                        .is_none_or(|t| t.as_str() == state.id.as_deref())
                    && state
                        .model
                        .as_deref()
                        .is_some_and(|m| settings["model"] == m)
                    && state.effort.is_some()
                    && timestamp(&item["timestamp"]).is_some_and(|at| at >= state.last)
                    && let Some(effort) = settings["reasoning_effort"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty() && s.len() <= 256)
                {
                    state.effort = Some(effort.to_owned());
                }
                state.feed(&item);
                continue;
            }
            // After failure, an identical reapplication is metadata. A real
            // change cancels this attempt even if later changed back.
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
// Keep only offsets between ticks, never prompts, images or tool results.
// A changed file invalidates the cursor. Preflight always starts from EOF.
fn latest_start(
    file: &mut File,
    path: &Path,
    stamp: &Stamp,
    budget: &mut u64,
) -> Result<Option<u64>> {
    static CURSORS: OnceLock<Mutex<HashMap<PathBuf, (Stamp, u64)>>> = OnceLock::new();
    let cursors = CURSORS.get_or_init(Mutex::default);
    let preflight = *budget > TICK_SCAN_BUDGET;
    let mut end = stamp.len;
    if !preflight {
        if let Some((prior, offset)) = cursors
            .lock()
            .map_err(|_| "cache_unavailable")?
            .remove(path)
        {
            if prior == *stamp {
                end = offset;
            }
        }
    }
    let mut block = vec![0u8; 65536];
    let mut suffix = Vec::new();
    while end > 0 {
        let start = end.saturating_sub(block.len() as u64);
        let count = (end - start) as usize;
        if *budget < count as u64 && suffix.len() < 65536 {
            // Re-read the split record's prefix on the next tick. Do not
            // discard a task_started spanning this particular block boundary.
            let mut pending = cursors.lock().map_err(|_| "cache_unavailable")?;
            if pending.len() < 10000 {
                pending.insert(path.to_owned(), (stamp.clone(), end + suffix.len() as u64));
            }
            return Err("scan_budget_exhausted".into());
        }
        *budget = budget.saturating_sub(count as u64);
        file.seek(SeekFrom::Start(start))
            .map_err(|_| "source_unavailable")?;
        file.read_exact(&mut block[..count])
            .map_err(|_| "source_unavailable")?;
        let mut right = count;
        for pos in memchr::memrchr_iter(b'\n', &block[..count]) {
            let prefix = &block[pos + 1..right];
            if let Some(offset) = start_record(prefix, &suffix, start + pos as u64 + 1)? {
                return Ok(Some(offset));
            }
            suffix.clear();
            right = pos;
        }
        if right + suffix.len() > MAX_LINE {
            return Err("source_record_invalid".into());
        }
        // The suffix is held in reverse order to avoid quadratic copying.
        suffix.extend(block[..right].iter().rev());
        end = start;
    }
    start_record(&[], &suffix, 0)
}
fn start_record(prefix: &[u8], reversed: &[u8], offset: u64) -> Result<Option<u64>> {
    // Desktop task_started is a small envelope. Only parse complete marker
    // records. An apparent marker in a quoted or compacted history is inert.
    let mut joined;
    let line = if reversed.is_empty() {
        prefix
    } else {
        joined = Vec::with_capacity(prefix.len() + reversed.len());
        joined.extend_from_slice(prefix);
        joined.extend(reversed.iter().rev());
        &joined
    };
    if memchr::memmem::find(line, b"task_started").is_none() {
        return Ok(None);
    }
    #[derive(serde::Deserialize)]
    struct Record {
        payload: serde_json::Value,
    }
    // Avoid building a Value tree for compacted histories.
    #[derive(serde::Deserialize)]
    struct Header {
        r#type: String,
    }
    let header: Header = serde_json::from_slice(line).map_err(|_| "source_record_invalid")?;
    if header.r#type != "event_msg" {
        return Ok(None);
    }
    let item: Record = serde_json::from_slice(line).map_err(|_| "source_record_invalid")?;
    Ok((item.payload["type"] == "task_started").then_some(offset))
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
mod turn_retry_tests {
    use super::*;
    #[test]
    fn long_turn_survives_compactions_budget_boundaries_and_newer_input() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("claudex-turn-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("turn.jsonl");
        let mut out = std::fs::File::create(&path).unwrap();
        let record = |kind: &str, p: Value| json!({"timestamp":"2026-12-30T11:04:53.081Z","type":kind,"payload":p});
        writeln!(
            out,
            "{}",
            record(
                "session_meta",
                json!({"id":"root","source":"vscode","originator":"Codex Desktop"})
            )
        )
        .unwrap();
        writeln!(
            out,
            "{}",
            record(
                "event_msg",
                json!({"type":"task_started","turn_id":"work","started_at":1798610967})
            )
        )
        .unwrap();
        writeln!(
            out,
            "{}",
            record(
                "turn_context",
                json!({"turn_id":"work","model":"astra","effort":"high"})
            )
        )
        .unwrap();
        writeln!(out,"{}",record("response_item",json!({"type":"message","role":"user","content":[{"type":"input_text","text":"continue"}]}))).unwrap();
        writeln!(
            out,
            "{}",
            record(
                "response_item",
                json!({"type":"custom_tool_call","call_id":"a"})
            )
        )
        .unwrap();
        let block = vec![b'x'; 1024 * 1024];
        for _ in 0..4 {
            out.write_all(br#"{"type":"compacted","payload":{"nested":"task_started","history":""#)
                .unwrap();
            for _ in 0..18 {
                out.write_all(&block).unwrap();
            }
            out.write_all(b"\"}}\n").unwrap();
        }
        writeln!(
            out,
            "{}",
            record(
                "response_item",
                json!({"type":"custom_tool_call_output","call_id":"a"})
            )
        )
        .unwrap();
        writeln!(out,"{}",record("event_msg",json!({"type":"task_complete","turn_id":"work","error":{"codex_error_info":{"http_connection_failed":{"http_status_code":504}},"message":"unexpected status 504 Gateway Timeout"}}))).unwrap();
        // With only half a tick left, discovery must resume within a
        // compaction-heavy turn rather than caching a negative observation.
        let mut budget = TICK_SCAN_BUDGET / 2;
        let result = observe_budget(&path, "root", "epoch", &mut budget);
        assert!(matches!(result,Err(ref e) if e=="scan_budget_exhausted"));
        let row = observe_budget(&path, "root", "epoch", &mut { TICK_SCAN_BUDGET })
            .unwrap()
            .unwrap()
            .row;
        assert_eq!(row["turn_id"], "work");
        assert_eq!(row["pending_tool_count"], 0);
        assert_eq!(row["request_observed"], true);
        assert_eq!(row["model"], "astra");
        assert!(Candidate::parse(&row).is_some());
        assert_eq!(observe(&path, "root", "epoch").unwrap().unwrap().row, row);
        writeln!(
            out,
            "{}",
            record("event_msg", json!({"type":"user_message"}))
        )
        .unwrap();
        assert_eq!(
            observe(&path, "root", "epoch").unwrap().unwrap().row["status"],
            "superseded"
        );
        drop(out);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "read-only replay of a caller-selected local rollout range"]
    fn replay_desktop_failure() {
        use std::io::Write;
        let id = std::env::var("REVIEW_THREAD").unwrap();
        let path = history::list(&history::home())
            .unwrap()
            .into_iter()
            .find(|c| c.id == id)
            .unwrap()
            .path;
        let end = std::env::var("REVIEW_END").unwrap().parse::<u64>().unwrap();
        let start = std::env::var("REVIEW_START")
            .unwrap()
            .parse::<u64>()
            .unwrap();
        let mut f = File::open(path).unwrap();
        let mut bytes = Vec::new();
        BufReader::new(&mut f)
            .read_until(b'\n', &mut bytes)
            .unwrap();
        let temp =
            std::env::temp_dir().join(format!("claudex-replay-{}.jsonl", uuid::Uuid::new_v4()));
        let mut out = File::create_new(&temp).unwrap();
        out.write_all(&bytes).unwrap();
        f.seek(SeekFrom::Start(start)).unwrap();
        std::io::copy(&mut f.take(end - start), &mut out).unwrap();
        drop(out);
        let result = observe(&temp, &id, "review");
        std::fs::remove_file(temp).unwrap();
        let row = result.unwrap().unwrap().row;
        eprintln!(
            "turn={} status={} pending={} request={} model={} effort={} retry={}",
            row["turn_id"],
            row["status"],
            row["pending_tool_count"],
            row["request_observed"],
            row["model"],
            row["effort"],
            Candidate::parse(&row).is_some()
        );
        match std::env::var("REVIEW_EXPECT").as_deref().unwrap_or("retry") {
            "retry" => {
                assert_eq!(row["status"], "failed");
                assert!(Candidate::parse(&row).is_some());
            }
            "superseded" => {
                assert_eq!(row["status"], "superseded");
                assert!(Candidate::parse(&row).is_none());
            }
            other => panic!("invalid REVIEW_EXPECT: {other}"),
        }
    }
    #[test]
    fn applied_effort_before_the_504_is_the_baseline_for_retry_only() {
        let path =
            std::env::temp_dir().join(format!("claudex-applied-{}.jsonl", uuid::Uuid::new_v4()));
        let rec = |kind: &str, payload: Value| {
            format!(
                "{}\n",
                json!({
                    "timestamp":"2026-12-31T12:29:00Z","type":kind,"payload":payload
                })
            )
        };
        let context = rec(
            "turn_context",
            json!({"turn_id":"work","model":"astra","effort":"persistent"}),
        );
        let start = [
            rec("session_meta", json!({"id":"root","source":"vscode","originator":"Codex Desktop"})),
            rec("event_msg", json!({"type":"task_started","turn_id":"work","started_at":1798704234})),
            context.clone(),
            rec("response_item",json!({"type":"message","role":"user","content":[{"type":"input_text","text":"continue"}]})),
        ].concat();
        let applied = |id: &str, model: &str, effort: &str| {
            rec(
                "event_msg",
                json!({
                    "thread_id":id,"type":"thread_settings_applied",
                    "thread_settings":{"model":model,"reasoning_effort":effort}
                }),
            )
        };
        let failed = rec(
            "event_msg",
            json!({"type":"task_complete","turn_id":"work","error":{"message":"unexpected status 504 Gateway Timeout"}}),
        );
        let high = applied("root", "astra", "high");
        let read = |before: &str, after: &str| {
            std::fs::write(&path, format!("{start}{before}{failed}{after}")).unwrap();
            observe(&path, "root", "epoch").unwrap().unwrap().row
        };
        let row = read(&format!("{high}{context}{high}"), &high);
        assert_eq!(row["effort"], "high");
        let candidate = Candidate::parse(&row).unwrap();
        let mut fresh = Preflight {
            owner_id: "epoch".into(),
            thread_id: "root".into(),
            failed_turn_id: "work".into(),
            desktop: true,
            is_subagent: false,
            status: "systemError".into(),
            pending_approval: false,
            pending_tool_count: 0,
            manual_paused: false,
            guarded_retry: true,
            goal: Some(json!({"threadId":"root","status":"paused","createdAt":1,"updatedAt":2})),
            model: Some(json!("astra")),
            effort: Some(json!("high")),
        };
        let op = uuid::Uuid::new_v4();
        let request = watchdog::recovery_request(&candidate, &fresh, op).unwrap();
        assert_eq!(request.body["resume_goal"], false);
        assert!(request.body.get("model").is_none() && request.body.get("effort").is_none());
        fresh.effort = Some(json!("low"));
        assert_eq!(
            watchdog::recovery_request(&candidate, &fresh, op).unwrap_err(),
            "configuration_changed"
        );
        for before in [
            "".to_owned(),
            applied("other", "astra", "high"),
            applied("root", "sol", "high"),
            applied("root", "astra", ""),
            format!("{high}{context}"),
        ] {
            assert_eq!(read(&before, "")["effort"], "persistent");
        }
        assert_eq!(read("", &high)["status"], "superseded");
        let changed = applied("root", "astra", "low");
        assert_eq!(
            read(&high, &format!("{changed}{high}"))["status"],
            "superseded"
        );
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn desktop_retry_honours_reapplied_settings_and_cancels_on_a_real_change() {
        let path =
            std::env::temp_dir().join(format!("claudex-settings-{}.jsonl", uuid::Uuid::new_v4()));
        let record = |kind: &str, payload: Value| {
            format!(
                "{}\n",
                json!({"timestamp":"2026-12-30T11:04:53.081Z","type":kind,"payload":payload})
            )
        };
        let initial = [
            record("session_meta", json!({"id":"root","source":"vscode","originator":"Codex Desktop"})),
            record("event_msg", json!({"type":"task_started","turn_id":"work","started_at":1798610967})),
            record("turn_context", json!({"turn_id":"work","model":"astra","effort":"high"})),
            record("response_item", json!({"type":"message","role":"user","content":[{"type":"input_text","text":"continue"}]})),
            record("event_msg", json!({"type":"task_complete","turn_id":"work","error":{"message":"unexpected status 504 Gateway Timeout"}})),
        ].concat();
        let settings = |id: &str, model: &str, effort: &str| {
            record(
                "event_msg",
                json!({"type":"thread_settings_applied","thread_id":id,
                "thread_settings":{"model":model,"reasoning_effort":effort}}),
            )
        };
        let same = settings("root", "astra", "high");
        let observe_tail = |tail: &str| {
            std::fs::write(&path, format!("{initial}{tail}")).unwrap();
            observe(&path, "root", "epoch").unwrap().unwrap().row
        };
        let unchanged = observe_tail(&same);
        assert_eq!(unchanged["status"], "failed");
        assert!(Candidate::parse(&unchanged).is_some());
        for change in [
            settings("root", "sol", "high"),
            settings("root", "astra", "xhigh"),
            settings("other", "astra", "high"),
            record(
                "event_msg",
                json!({"type":"thread_settings_applied","thread_id":"root","thread_settings":{"model":"astra"}}),
            ),
            record("event_msg", json!({"type":"user_message"})),
        ] {
            // A later matching snapshot must not resurrect the failed turn.
            let row = observe_tail(&format!("{same}{change}{same}"));
            assert_eq!(row["status"], "superseded");
            assert!(Candidate::parse(&row).is_none());
        }
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn native_peer_turn_after_a_pause_is_independent_even_without_a_user_item() {
        let id = "01234567-89ab-7abc-8def-111111111111";
        let parent = "01234567-89ab-7abc-8def-222222222222";
        let event = |p: Value| json!({"timestamp":"2026-12-31T06:40:15.711Z","type":"event_msg","payload":p});
        let start = |trigger: &str, attributed: &str, parent: &str| {
            json!({"type":"task_started","turn_id":id,"started_at":500,
                "turn_attribution":{"turn_id":attributed,"turn_trigger":trigger,"parent_turn_id":parent}})
        };
        let paused =
            |at: i64| json!({"threadId":"chat","status":"paused","createdAt":100,"updatedAt":at});
        let eligible = |p, goal: Value, later: Option<Value>| {
            let mut turn = Turn::default();
            turn.feed(&event(p));
            turn.feed(&json!({"timestamp":"2026-12-31T06:40:15.711Z","type":"response_item","payload":{
                "type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>local</environment_context>"}]}}));
            if let Some(stop) = later {
                turn.feed(&event(stop));
            }
            turn.feed(&event(json!({"type":"task_complete","turn_id":id,"started_at":500,
                "error":{"message":"unexpected status 504 Gateway Timeout","codex_error_info":{"http_connection_failed":{"http_status_code":504}}}})));
            turn.row("chat", "desktop").as_ref().is_some_and(|r| {
                Candidate::parse(r).is_some() && watchdog::independent_turn(r, &goal)
            })
        };
        let trigger = "app_tool_send_message";
        for p in [parent.to_string(), format!("bridge-turn-{parent}")] {
            let sent = start(trigger, id, &p);
            assert!(eligible(sent.clone(), paused(499), None));
            assert!(!eligible(sent.clone(), paused(500), None));
            assert!(!eligible(sent.clone(), paused(501), None));
            for stop in [
                json!({"type":"turn_aborted","turn_id":id}),
                json!({"type":"thread_goal_updated","goal":{"status":"paused"}}),
            ] {
                assert!(!eligible(sent.clone(), paused(499), Some(stop)));
            }
        }
        for unknown in [
            start("goal_continuation", id, parent),
            start(trigger, parent, parent),
            start(trigger, id, "bridge-turn-untrusted"),
            start(trigger, id, id),
            json!({"type":"task_started","turn_id":id,"started_at":500}),
        ] {
            assert!(!eligible(unknown, paused(499), None));
        }
    }
    #[test]
    fn old_pause_does_not_block_an_independent_request_but_a_new_stop_does() {
        let mut turn = Turn::default();
        let goal = json!({"threadId":"chat","createdAt":100,"updatedAt":120,"status":"paused"});
        let record = |kind: &str, payload: Value| json!({"timestamp":"2026-12-29T10:12:36.000Z","type":kind,"payload":payload});
        turn.feed(&record(
            "event_msg",
            json!({"type":"task_started","turn_id":"one","started_at":140}),
        ));
        let failure = record(
            "event_msg",
            json!({"type":"task_complete","turn_id":"one",
            "error":{"message":"unexpected status 504 Gateway Timeout"}}),
        );
        let eligible = |mut t: Turn| {
            t.feed(&failure);
            t.row("chat", "desktop").as_ref().is_some_and(|r| {
                Candidate::parse(r).is_some() && watchdog::independent_turn(r, &goal)
            })
        };
        assert!(!eligible(turn.clone()));
        turn.feed(&record("response_item",json!({"type":"message","role":"user","content":[{"type":"input_text","text":"new request"}]})));
        assert!(eligible(turn.clone()));
        for stop in [
            json!({"type":"turn_aborted","turn_id":"one"}),
            json!({"type":"thread_goal_updated","goal":{"status":"paused"}}),
            json!({"type":"task_started","turn_id":"two","started_at":150}),
        ] {
            let mut t = turn.clone();
            t.feed(&record("event_msg", stop));
            assert!(!eligible(t));
        }
    }
}
