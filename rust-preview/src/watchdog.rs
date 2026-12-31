//! Durable automatic recovery policy, independent of discovery and native transport.
//!
//! The caller supplies caught-up Desktop observations and an Adapter that freshly verifies
//! the exact owner/failed turn immediately before native dispatch. This module never reads
//! Codex data/configuration, calls a bridge, interrupts processes, or changes model/effort.
use chrono::{DateTime, Local, TimeZone, Timelike};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path, sync::OnceLock};
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, String>;
pub const FRESH_SECONDS: f64 = 30.0 * 60.0;
pub const MODEL_STALL_SECONDS: f64 = 40.0 * 60.0;
pub const TOOL_STALL_SECONDS: f64 = 45.0 * 60.0;
const RESUME_TEXT: &str = "Tiếp tục công việc đang dở từ checkpoint hiện tại.";
const TURN_ONLY_TEXT: &str =
    "Tiếp tục yêu cầu đang dở của lượt vừa gặp lỗi. Giữ nguyên mục tiêu đã tạm dừng.";

/// A paused goal belongs to the thread. It is not a stop instruction for a
/// later, independent request. Missing or ambiguous ordering stays blocked.
pub fn independent_turn(row: &Value, goal: &Value) -> bool {
    goal["status"] == "paused"
        && goal["threadId"] == row["thread_id"]
        && row["terminal_goal"].is_null()
        && row["request_observed"] == true
        && matches!((goal["createdAt"].as_i64(), goal["updatedAt"].as_i64(),
            row["started_at"].as_i64(),row["ended_at"].as_f64()),
            (Some(created),Some(paused),Some(started),Some(ended))
            if created>0 && created<=paused && paused<started && started as f64<=ended)
}

/// Desktop can start a turn from a peer message without recording a user
/// chat item. Only the native task_started attribution can prove that case.
/// Never infer a new request from markup in message text or in tool output.
pub fn peer_request_started(start: &Value) -> bool {
    let source = &start["turn_attribution"];
    let Some(id) = start["turn_id"].as_str() else {
        return false;
    };
    let Some(parent) = source["parent_turn_id"].as_str() else {
        return false;
    };
    let parent = parent.strip_prefix("bridge-turn-").unwrap_or(parent);
    let valid = |value: &str| {
        Uuid::parse_str(value).is_ok_and(|v| !v.is_nil() && v.hyphenated().to_string() == value)
    };
    start["type"] == "task_started"
        && source["turn_trigger"] == "app_tool_send_message"
        && source["turn_id"] == id
        && parent != id
        && valid(id)
        && valid(parent)
}

pub fn requested_work(item: &Value) -> bool {
    let p = &item["payload"];
    if item["type"] != "response_item" || p["type"] != "message" || p["role"] != "user" {
        return false;
    }
    p["content"].as_array().is_some_and(|items| {
        items.iter().any(|part| {
            part["type"] == "input_image"
                || (part["type"] == "input_text"
                    && part["text"].as_str().is_some_and(|s| {
                        let s = s.trim();
                        !s.is_empty()
                            && !s.starts_with("<codex_delegation>")
                            && !s.starts_with("<environment_context>")
                            && !s.starts_with("<external_goal_objective>")
                            && !s.starts_with("# AGENTS.md instructions")
                    }))
        })
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FailureKind {
    Quota,
    Transient,
}
impl FailureKind {
    fn name(self) -> &'static str {
        match self {
            Self::Quota => "quota",
            Self::Transient => "transient",
        }
    }
}

fn regex(pattern: &'static str) -> Regex {
    Regex::new(pattern).expect("static watchdog pattern")
}
fn identifier(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| !s.is_empty() && s.len() <= 256 && !s.contains('\0'))
}
fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|v| v.is_finite())
}
fn code(value: &Value) -> String {
    let text = value
        .as_str()
        .or_else(|| {
            value
                .as_object()
                .filter(|v| v.len() == 1)
                .and_then(|v| v.keys().next().map(String::as_str))
        })
        .unwrap_or("");
    text.to_lowercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}
pub fn failure_kind(error: &Value) -> Option<FailureKind> {
    if !error.is_object() {
        return None;
    }
    let key = ["code", "codexErrorInfo", "codex_error_info"]
        .iter()
        .filter_map(|k| error.get(k))
        .find(|v| !v.is_null() && v.as_str() != Some(""));
    let key = code(key.unwrap_or(&Value::Null));
    let message: String = error["message"]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(8000)
        .collect();
    const DENIED: &[&str] = &[
        "blocked",
        "cancelled",
        "canceled",
        "interrupted",
        "aborted",
        "usercancelled",
        "usercanceled",
        "permissiondenied",
        "approvalrequired",
        "authfailed",
        "authenticationerror",
        "unauthorized",
        "forbidden",
        "contextwindowexceeded",
        "invalidrequest",
        "badrequest",
        "apikeyspendlimitexceeded",
        "projectspendlimitexceeded",
        "organizationspendlimitexceeded",
    ];
    static DENIED_MESSAGE: OnceLock<Regex> = OnceLock::new();
    if DENIED.contains(&key.as_str()) || DENIED_MESSAGE.get_or_init(|| regex(r"(?i)\b(?:approval required|permission denied|authentication failed|unauthorized|forbidden|cancelled by user|canceled by user|billing|payment required)\b")).is_match(&message) { return None; }
    if [
        "usagelimitexceeded",
        "usagelimit",
        "quotaexceeded",
        "ratelimitexceeded",
        "ratelimit",
        "routeratelimitexceeded",
    ]
    .contains(&key.as_str())
    {
        return Some(FailureKind::Quota);
    }
    if [
        "serveroverloaded",
        "serverisoverloaded",
        "policycapacityunavailable",
        "internalservererror",
        "httpconnectionfailed",
        "responsestreamconnectionfailed",
        "responsestreamdisconnected",
        "responsetoomanyfailedattempts",
        "upstreamerror",
        "networkerror",
        "connectiontimeout",
        "requesttimeout",
        "networkrecoveryexhausted",
        "upstreamunavailable",
    ]
    .contains(&key.as_str())
    {
        return Some(FailureKind::Transient);
    }
    if !["other", "nativeerror", ""].contains(&key.as_str()) {
        return None;
    }
    static QUOTA: OnceLock<Regex> = OnceLock::new();
    static TRANSIENT: OnceLock<Regex> = OnceLock::new();
    if QUOTA.get_or_init(|| regex(r"(?i)\b(?:you['’]ve hit your usage limit|usage limit reached|rate limit exceeded|quota exceeded)\b")).is_match(&message) { return Some(FailureKind::Quota); }
    TRANSIENT.get_or_init(|| regex(r"(?i)\b(?:selected model is at capacity|unexpected status 504 gateway timeout|servers are currently overloaded|model is temporarily unavailable|server is overloaded|connection (?:reset|timed out)|network connection failed|stream disconnected|upstream .*?(?:retry|timeout|overload)|retries? .*?upstream .*?(?:stopped|exhausted))\b"))
        .is_match(&message).then_some(FailureKind::Transient)
}
pub fn retry_at(ended: f64, error: &Value) -> Option<f64> {
    if !ended.is_finite() || ended <= 0.0 {
        return None;
    }
    if failure_kind(error)? != FailureKind::Quota {
        return Some(ended);
    }
    if let Some(reset) = number(&error["reset_at"]).filter(|r| *r > 0.0) {
        return Some(ended.max(reset) + 60.0);
    }
    static RESET: OnceLock<Regex> = OnceLock::new();
    let message = error["message"].as_str().unwrap_or("");
    if let Some(capture) = RESET
        .get_or_init(|| regex(r"(?i)\bTry again at (\d{1,2}):(\d\d)\s*([AP])M\b"))
        .captures(message)
    {
        let hour = capture[1].parse::<u32>().ok()?;
        let minute = capture[2].parse::<u32>().ok()?;
        if (1..=12).contains(&hour) && minute <= 59 {
            let hour = hour % 12
                + if capture[3].eq_ignore_ascii_case("P") {
                    12
                } else {
                    0
                };
            if let Some(local) =
                DateTime::from_timestamp(ended as i64, 0).map(|t| t.with_timezone(&Local))
            {
                // The provider displays minutes, not seconds. A failure at
                // 10:18:03 with "10:18 AM" must not wait until tomorrow.
                let mut date = local.date_naive();
                if (hour, minute) < (local.hour(), local.minute()) {
                    date = date.succ_opt()?;
                }
                let wall = date.and_hms_opt(hour, minute, 0)?;
                if let Some(target) = Local.from_local_datetime(&wall).latest() {
                    return Some(ended.max(target.timestamp() as f64) + 60.0);
                }
            }
        }
    }
    Some(ended + 600.0)
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub raw: Value,
}
impl Candidate {
    pub fn parse(raw: &Value) -> Option<Self> {
        if !raw.is_object()
            || !["owner_id", "thread_id", "turn_id"]
                .iter()
                .all(|k| identifier(&raw[k]))
            || raw["source"] != "desktop"
            || raw["is_subagent"] != false
            || raw["pending_approval"] != false
            || raw["manual_paused"] == true
            || raw["pending_tool_count"].as_u64().is_none()
        {
            return None;
        }
        let last = number(&raw["last_activity_at"])?;
        if last <= 0.0 {
            return None;
        }
        match raw["status"].as_str()? {
            "failed" => {
                let ended = number(&raw["ended_at"])?;
                if ended <= 0.0
                    || last > ended
                    || raw["pending_tool_count"] != 0
                    || failure_kind(&raw["error"]).is_none()
                {
                    return None;
                }
            }
            "running" | "inProgress" => (),
            _ => return None,
        }
        Some(Self { raw: raw.clone() })
    }
    pub fn owner_id(&self) -> &str {
        self.raw["owner_id"].as_str().unwrap()
    }
    pub fn thread_id(&self) -> &str {
        self.raw["thread_id"].as_str().unwrap()
    }
    pub fn turn_id(&self) -> &str {
        self.raw["turn_id"].as_str().unwrap()
    }
    fn ended(&self) -> f64 {
        self.raw["ended_at"].as_f64().unwrap()
    }
    pub fn operation_key(&self) -> String {
        let bytes = serde_json::to_vec(&json!([self.thread_id(), self.turn_id()])).unwrap();
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

/// A fresh supported-native observation, not an inference from the old candidate.
#[derive(Clone, Debug)]
pub struct Preflight {
    pub owner_id: String,
    pub thread_id: String,
    pub failed_turn_id: String,
    pub desktop: bool,
    pub is_subagent: bool,
    pub status: String,
    pub pending_approval: bool,
    pub pending_tool_count: u64,
    pub manual_paused: bool,
    pub guarded_retry: bool,
    pub goal: Option<Value>,
    pub model: Option<Value>,
    pub effort: Option<Value>,
}
/// Includes the exact candidate for a final recheck inside the native sender.
#[derive(Clone, Debug)]
pub struct RecoveryRequest {
    pub candidate: Candidate,
    pub operation_id: String,
    pub body: Value,
}
pub trait Adapter {
    fn preflight(&self, candidate: &Candidate) -> Result<Preflight>;
    /// Recheck exact owner/current failed turn/idle/manual pause/approval immediately
    /// before dispatch. Use only the supported native message route. No fallback.
    /// Missing or lost receipts must be errors/uncertain, never a safe rejection.
    fn send(&self, request: &RecoveryRequest) -> Result<Value>;
}
pub fn recovery_request(
    candidate: &Candidate,
    fresh: &Preflight,
    operation: Uuid,
) -> Result<RecoveryRequest> {
    if fresh.owner_id != candidate.owner_id()
        || fresh.thread_id != candidate.thread_id()
        || fresh.failed_turn_id != candidate.turn_id()
        || !fresh.desktop
        || fresh.is_subagent
        || !(["idle", "systemError", "error", "failed"].contains(&fresh.status.as_str())
            || (fresh.guarded_retry && fresh.status == "notLoaded"))
        || fresh.pending_approval
        || fresh.pending_tool_count != 0
        || fresh.manual_paused
    {
        return Err("failed_turn_changed".into());
    }
    // User changes after the failure invalidate this automatic attempt; never override them.
    for (name, actual) in [("model", &fresh.model), ("effort", &fresh.effort)] {
        if let Some(expected) = candidate.raw.get(name) {
            if actual.as_ref() != Some(expected) {
                return Err("configuration_changed".into());
            }
        }
    }
    let mut turn_only = false;
    let resume_goal = match &fresh.goal {
        None => false,
        Some(goal) => {
            if !goal.is_object()
                || goal
                    .get("threadId")
                    .is_some_and(|v| v != candidate.thread_id())
            {
                return Err("goal_identity_changed".into());
            }
            match goal["status"].as_str() {
                Some("complete") => false,
                Some("paused") if fresh.guarded_retry && independent_turn(&candidate.raw, goal) => {
                    turn_only = true;
                    false
                }
                Some("active" | "blocked" | "usage_limited" | "usageLimited") => true,
                _ => return Err("goal_not_resumable".into()),
            }
        }
    };
    let operation_id = operation.to_string();
    let mut body = json!({
            "epoch":candidate.owner_id(), "thread_id":candidate.thread_id(), "operation_id":operation_id,
            "text":if turn_only {TURN_ONLY_TEXT} else {RESUME_TEXT}, "resume_goal":resume_goal,
    });
    if fresh.guarded_retry {
        body["failed_turn_id"] = json!(candidate.turn_id());
        body["expected_goal"] = match &fresh.goal {
            Some(g) => json!([g["createdAt"], g["status"], g["updatedAt"]]),
            None => Value::Null,
        };
    }
    Ok(RecoveryRequest {
        candidate: candidate.clone(),
        operation_id,
        body,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub kind: String,
    pub thread_id: String,
    pub turn_id: String,
    pub idle_seconds: u64,
}
#[derive(Default, Debug)]
pub struct TickReport {
    pub sent: usize,
    pub alerts: Vec<Alert>,
}
#[derive(Debug)]
pub struct Status {
    pub enabled: bool,
    pub operations: BTreeMap<String, u64>,
    pub alerts_total: u64,
}
pub struct Watchdog {
    db: Connection,
}
impl Watchdog {
    /// Opens only the caller-provided ledger. Caller creates its private parent directory.
    /// No discovery or dispatch occurs until tick(). None preserves the saved preference.
    pub fn open(path: &Path, enabled: Option<bool>) -> Result<Self> {
        let db = Connection::open(path).map_err(|_| "watchdog_ledger_unavailable")?;
        Self::initialize(db, enabled)
    }
    fn initialize(db: Connection, enabled: Option<bool>) -> Result<Self> {
        db.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|_| "watchdog_ledger_unavailable")?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS operations(event_key TEXT PRIMARY KEY,operation_id TEXT NOT NULL UNIQUE,
              owner_id TEXT NOT NULL,thread_id TEXT NOT NULL,turn_id TEXT NOT NULL,ended_at REAL NOT NULL,
              due_at REAL NOT NULL,kind TEXT NOT NULL,state TEXT NOT NULL,created_at REAL NOT NULL,
              updated_at REAL NOT NULL,reason TEXT NOT NULL DEFAULT '');
            CREATE INDEX IF NOT EXISTS recovery_recent ON operations(updated_at DESC);
            CREATE INDEX IF NOT EXISTS recovery_turn ON operations(thread_id,turn_id);
            CREATE INDEX IF NOT EXISTS recovery_queued ON operations(thread_id) WHERE state='queued';
            CREATE TABLE IF NOT EXISTS retry_turns(
              thread_id TEXT PRIMARY KEY, turn_id TEXT NOT NULL, depth INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS alerts(event_key TEXT PRIMARY KEY,created_at REAL NOT NULL,payload_json TEXT NOT NULL DEFAULT '{}');
            CREATE INDEX IF NOT EXISTS alerts_recent ON alerts(created_at DESC);
            INSERT OR IGNORE INTO settings VALUES('enabled','true');
            UPDATE operations SET state='uncertain',reason='process_restarted_after_submit' WHERE state='submitted';")
            .map_err(|_| "watchdog_ledger_unavailable")?;
        // Accept old Python ledgers whose initial alerts table predates payload_json.
        let has_payload = {
            let mut query = db
                .prepare("PRAGMA table_info(alerts)")
                .map_err(|_| "watchdog_ledger_unavailable")?;
            let rows = query
                .query_map([], |r| r.get::<_, String>(1))
                .map_err(|_| "watchdog_ledger_unavailable")?;
            rows.filter_map(std::result::Result::ok)
                .any(|s| s == "payload_json")
        };
        if !has_payload {
            db.execute(
                "ALTER TABLE alerts ADD COLUMN payload_json TEXT NOT NULL DEFAULT '{}'",
                [],
            )
            .map_err(|_| "watchdog_ledger_unavailable")?;
        }
        let result = Self { db };
        if let Some(value) = enabled {
            result.set_enabled(value)?;
        }
        Ok(result)
    }
    pub fn set_enabled(&self, value: bool) -> Result<()> {
        self.db
            .execute(
                "UPDATE settings SET value=? WHERE key='enabled'",
                [if value { "true" } else { "false" }],
            )
            .map_err(|_| "watchdog_ledger_unavailable")?;
        Ok(())
    }
    pub(crate) fn enabled(&self) -> Result<bool> {
        Ok(self
            .db
            .query_row("SELECT value FROM settings WHERE key='enabled'", [], |r| {
                r.get::<_, String>(0)
            })
            .map_err(|_| "watchdog_ledger_unavailable")?
            == "true")
    }
    pub fn status(&self) -> Result<Status> {
        let enabled = self.enabled()?;
        let mut query = self
            .db
            .prepare("SELECT state,COUNT(*) FROM operations GROUP BY state")
            .map_err(|_| "watchdog_ledger_unavailable")?;
        let operations = query
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?)))
            .map_err(|_| "watchdog_ledger_unavailable")?
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| "watchdog_ledger_unavailable")?;
        let alerts_total = self
            .db
            .query_row("SELECT COUNT(*) FROM alerts", [], |r| r.get(0))
            .map_err(|_| "watchdog_ledger_unavailable")?;
        Ok(Status {
            enabled,
            operations,
            alerts_total,
        })
    }
    pub fn tick(&mut self, now: f64, rows: &[Value], adapter: &impl Adapter) -> Result<TickReport> {
        if !now.is_finite() || now <= 0.0 || rows.len() > 10000 {
            return Err("invalid_candidate_inventory".into());
        }
        let mut report = TickReport::default();
        if !self.enabled()? {
            return Ok(report);
        }
        self.db.execute("UPDATE operations SET state='rejected',reason='retry_window_expired',updated_at=? WHERE state='queued' AND due_at+?<=?", params![now,FRESH_SECONDS,now]).map_err(|_| "watchdog_ledger_unavailable")?;
        // Retire only known obsolete, never-submitted work. Missing rows may
        // simply be outside the current scan budget. Preserve every receipt.
        let queued = (|| -> rusqlite::Result<std::collections::HashSet<String>> {
            let mut query = self
                .db
                .prepare("SELECT DISTINCT thread_id FROM operations WHERE state='queued'")?;
            query.query_map([], |row| row.get(0))?.collect()
        })()
        .map_err(|_| "watchdog_ledger_unavailable")?;
        if !queued.is_empty() {
            let mut retire = self
                .db
                .prepare(
                    "UPDATE operations SET state='rejected',reason='superseded',updated_at=?1
                 WHERE state='queued' AND thread_id=?2 AND (turn_id<>?3 OR ?4)",
                )
                .map_err(|_| "watchdog_ledger_unavailable")?;
            for row in rows {
                if let (Some(id), Some(turn)) = (row["thread_id"].as_str(), row["turn_id"].as_str())
                    && queued.contains(id)
                    && !turn.is_empty()
                    && matches!(
                        row["status"].as_str(),
                        Some("running" | "failed" | "superseded")
                    )
                {
                    retire
                        .execute(params![now, id, turn, row["status"] == "superseded"])
                        .map_err(|_| "watchdog_ledger_unavailable")?;
                }
            }
        }
        for raw in rows {
            if raw["status"] == "superseded" {
                continue;
            }
            if !self.enabled()? {
                break;
            }
            let Some(candidate) = Candidate::parse(raw) else {
                continue;
            };
            if candidate.raw["status"] != "failed" {
                let idle = now - candidate.raw["last_activity_at"].as_f64().unwrap();
                let tool = candidate.raw["pending_tool_count"].as_u64().unwrap() != 0;
                if idle
                    >= if tool {
                        TOOL_STALL_SECONDS
                    } else {
                        MODEL_STALL_SECONDS
                    }
                {
                    let alert = Alert {
                        kind: if tool { "tool_stall" } else { "model_stall" }.into(),
                        thread_id: candidate.thread_id().into(),
                        turn_id: candidate.turn_id().into(),
                        idle_seconds: idle as u64,
                    };
                    let key = format!(
                        "stall:{}",
                        Sha256::digest(
                            serde_json::to_vec(&json!([
                                candidate.owner_id(),
                                candidate.thread_id(),
                                candidate.turn_id(),
                                candidate.raw["last_activity_at"]
                            ]))
                            .unwrap()
                        )
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect::<String>()
                    );
                    let payload = json!({"kind":alert.kind,"thread_id":alert.thread_id,"turn_id":alert.turn_id,"idle_seconds":alert.idle_seconds}).to_string();
                    if self.db.execute("INSERT OR IGNORE INTO alerts(event_key,created_at,payload_json) VALUES(?,?,?)", params![key,now,payload]).map_err(|_| "watchdog_ledger_unavailable")? == 1 { report.alerts.push(alert); }
                }
                continue;
            }
            let Some(due) = retry_at(candidate.ended(), &candidate.raw["error"]) else {
                continue;
            };
            if candidate.ended() > now || now >= due + FRESH_SECONDS {
                continue;
            }
            // Only back off an exact turn started by this watchdog. Independent
            // user turns retain immediate recovery even on the same thread.
            let depth: u32 = self
                .db
                .query_row(
                    "SELECT depth FROM retry_turns WHERE thread_id=? AND turn_id=?",
                    params![candidate.thread_id(), candidate.turn_id()],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|_| "watchdog_ledger_unavailable")?
                .unwrap_or(0);
            let due = if depth == 0 {
                due
            } else {
                let wait = (60_u32 << (depth - 1).min(4)).min(900);
                due.max(candidate.ended() + f64::from(wait))
            };
            // A second error envelope may update the end timestamp for the
            // same turn. Preserve the original UUID and any uncertain receipt,
            // including ledgers created with timestamp-dependent event keys.
            let key = self
                .db
                .query_row(
                    "SELECT event_key FROM operations WHERE thread_id=? AND turn_id=?
                 ORDER BY (state='queued'), created_at LIMIT 1",
                    params![candidate.thread_id(), candidate.turn_id()],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(|_| "watchdog_ledger_unavailable")?
                .unwrap_or_else(|| candidate.operation_key());
            self.db
                .execute(
                    "INSERT INTO operations VALUES(?,?,?,?,?,?,?,?,?,?,?,?)
                     ON CONFLICT(event_key) DO UPDATE SET due_at=excluded.due_at,
                       ended_at=excluded.ended_at,kind=excluded.kind,updated_at=excluded.updated_at
                     WHERE operations.state='queued' AND excluded.ended_at>operations.ended_at",
                    params![
                        key,
                        Uuid::new_v4().to_string(),
                        candidate.owner_id(),
                        candidate.thread_id(),
                        candidate.turn_id(),
                        candidate.ended(),
                        due,
                        failure_kind(&candidate.raw["error"]).unwrap().name(),
                        "queued",
                        now,
                        now,
                        ""
                    ],
                )
                .map_err(|_| "watchdog_ledger_unavailable")?;
            let (operation, owner, state, due): (String, String, String, f64) = self
                .db
                .query_row(
                    "SELECT operation_id,owner_id,state,due_at FROM operations WHERE event_key=?",
                    [&key],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .map_err(|_| "watchdog_ledger_unavailable")?;
            if state != "queued" {
                continue;
            }
            // A queued row has never written any request bytes. On a Desktop
            // relaunch keep its UUID, re-read the exact failed turn and run all
            // preflight checks against the new epoch. Submitted rows never get here.
            if owner != candidate.owner_id() && self.db.execute(
                "UPDATE operations SET owner_id=?,updated_at=? WHERE event_key=? AND owner_id=? AND state='queued'",
                params![candidate.owner_id(),now,key,owner]
            ).map_err(|_|"watchdog_ledger_unavailable")?!=1 { continue; }
            if now < due {
                continue;
            }
            let request = adapter.preflight(&candidate).and_then(|fresh| {
                recovery_request(
                    &candidate,
                    &fresh,
                    Uuid::parse_str(&operation).map_err(|_| "invalid_operation")?,
                )
            });
            let request = match request {
                Ok(v) => v,
                // No bytes have been submitted. A changing rollout or a transient
                // relay read must not permanently consume this turn's single retry.
                Err(reason)
                    if matches!(
                        reason.as_str(),
                        "relay_preflight_unavailable"
                            | "source_changed"
                            | "source_unavailable"
                            | "relay_update_pending"
                    ) =>
                {
                    if reason == "relay_update_pending" {
                        self.db.execute("UPDATE operations SET reason=? WHERE event_key=? AND state='queued' AND reason<>?",
                            params![reason,key,reason]).map_err(|_| "watchdog_ledger_unavailable")?;
                    }
                    continue;
                }
                Err(reason) => {
                    self.finish(&key, "rejected", safe_reason(&reason), now)?;
                    continue;
                }
            };
            // Durable admission BEFORE invoking a sender: a lost response/crash is never replayed.
            if self.db.execute("UPDATE operations SET state='submitted',updated_at=? WHERE event_key=? AND state='queued' AND owner_id=?", params![now,key,candidate.owner_id()]).map_err(|_| "watchdog_ledger_unavailable")? != 1 { continue; }
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| adapter.send(&request)));
            let (state, reason) = match result {
                Ok(Err(reason)) if reason == "not_dispatched" => {
                    self.finish(&key, "queued", "not_dispatched", now)?;
                    continue;
                }
                Ok(Ok(value)) => {
                    let receipt = classify_receipt(&request, &value);
                    if receipt.0 == "accepted"
                        && let Some(next) = value["turn_id"].as_str()
                        && !next.is_empty()
                        && next.len() <= 256
                        && next != candidate.turn_id()
                    {
                        self.db.execute(
                            "INSERT OR REPLACE INTO retry_turns(thread_id,turn_id,depth) VALUES(?,?,?)",
                            params![candidate.thread_id(), next, (depth + 1).min(5)]
                        ).map_err(|_| "watchdog_ledger_unavailable")?;
                    }
                    receipt
                }
                _ => ("uncertain", "dispatch_exception".to_string()),
            };
            self.finish(&key, state, &reason, now)?;
            report.sent += 1;
        }
        Ok(report)
    }
    fn finish(&self, key: &str, state: &str, reason: &str, now: f64) -> Result<()> {
        self.db
            .execute(
                "UPDATE operations SET state=?,reason=?,updated_at=? WHERE event_key=?",
                params![state, reason, now, key],
            )
            .map_err(|_| "watchdog_ledger_unavailable")?;
        Ok(())
    }
    pub fn receipt(&self, operation: &str) -> Result<Option<String>> {
        self.db
            .query_row(
                "SELECT state FROM operations WHERE operation_id=?",
                [operation],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| "watchdog_ledger_unavailable".into())
    }
}
fn safe_reason(reason: &str) -> &str {
    if reason.len() <= 160
        && reason
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
    {
        reason
    } else {
        "dispatch_outcome"
    }
}
fn classify_receipt(request: &RecoveryRequest, receipt: &Value) -> (&'static str, String) {
    for (field, expected) in [
        ("operation_id", request.operation_id.as_str()),
        ("thread_id", request.candidate.thread_id()),
        ("owner_id", request.candidate.owner_id()),
        ("epoch", request.candidate.owner_id()),
    ] {
        if receipt.get(field).is_some_and(|v| v != expected) {
            return ("uncertain", "receipt_identity_mismatch".into());
        }
    }
    // Native /v1/message turn_id names the NEW turn. Adapters may identify the failed
    // source turn separately; comparing new native turn_id against it would be incorrect.
    if receipt
        .get("failed_turn_id")
        .is_some_and(|v| v != request.candidate.turn_id())
    {
        return ("uncertain", "receipt_identity_mismatch".into());
    }
    if receipt["may_have_sent"] == true && receipt["state"] == "rejected" {
        return ("uncertain", "dispatch_may_have_sent".into());
    }
    let state = match receipt["state"].as_str() {
        Some("accepted") => "accepted",
        Some("rejected") => "rejected",
        Some("uncertain") => "uncertain",
        _ if receipt["accepted"] == true => "accepted",
        _ => "uncertain",
    };
    (
        state,
        safe_reason(receipt["reason"].as_str().unwrap_or("native_receipt")).to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    fn row() -> Value {
        json!({"owner_id":"owner","thread_id":"thread","turn_id":"failed","source":"desktop","is_subagent":false,"pending_approval":false,"pending_tool_count":0,"status":"failed","ended_at":10000.0,"last_activity_at":10000.0,"error":{"code":"serverOverloaded"},"model":"exact-model","effort":"exact-effort"})
    }
    fn fresh() -> Preflight {
        Preflight {
            owner_id: "owner".into(),
            thread_id: "thread".into(),
            failed_turn_id: "failed".into(),
            desktop: true,
            is_subagent: false,
            status: "idle".into(),
            pending_approval: false,
            pending_tool_count: 0,
            manual_paused: false,
            guarded_retry: true,
            goal: None,
            model: Some(json!("exact-model")),
            effort: Some(json!("exact-effort")),
        }
    }
    struct Fake {
        current: RefCell<Preflight>,
        count: Cell<usize>,
        reply: RefCell<Value>,
        bodies: RefCell<Vec<Value>>,
    }
    impl Fake {
        fn new() -> Self {
            Self {
                current: RefCell::new(fresh()),
                count: Cell::new(0),
                reply: RefCell::new(json!({"accepted":true})),
                bodies: RefCell::new(vec![]),
            }
        }
    }
    impl Adapter for Fake {
        fn preflight(&self, _: &Candidate) -> Result<Preflight> {
            if self.current.borrow().status == "changing_file" {
                return Err("source_changed".into());
            }
            Ok(self.current.borrow().clone())
        }
        fn send(&self, r: &RecoveryRequest) -> Result<Value> {
            if self.reply.borrow().is_null() {
                return Err("not_dispatched".into());
            }
            self.count.set(self.count.get() + 1);
            self.bodies.borrow_mut().push(r.body.clone());
            Ok(self.reply.borrow().clone())
        }
    }
    fn watchdog() -> Watchdog {
        Watchdog::initialize(Connection::open_in_memory().unwrap(), None).unwrap()
    }
    #[test]
    fn only_known_runtime_failure_and_never_interruption() {
        for status in ["interrupted", "cancelled", "complete", "paused"] {
            let mut r = row();
            r["status"] = json!(status);
            assert!(Candidate::parse(&r).is_none());
        }
        for code in [
            "interrupted",
            "permissionDenied",
            "approvalRequired",
            "authFailed",
            "contextWindowExceeded",
            "toolFailure",
            "unknown",
        ] {
            assert!(failure_kind(&json!({"code":code,"message":"stream disconnected"})).is_none());
        }
        assert_eq!(
            failure_kind(&json!({"codexErrorInfo":{"policyCapacityUnavailable":{}}})),
            Some(FailureKind::Transient)
        );
        assert_eq!(
            failure_kind(&json!({"code":"other","message":"You've hit your usage limit"})),
            Some(FailureKind::Quota)
        );
    }
    #[test]
    fn quota_wait_and_freshness_are_bounded() {
        assert_eq!(
            retry_at(10000.0, &json!({"code":"usageLimit","reset_at":12000})),
            Some(12060.0)
        );
        assert_eq!(
            retry_at(10000.0, &json!({"code":"usageLimit"})),
            Some(10600.0)
        );
        let now = Local
            .with_ymd_and_hms(2026, 12, 17, 10, 18, 3)
            .single()
            .unwrap()
            .timestamp() as f64;
        let quota =
            |time: &str| json!({"code":"usageLimit","message":format!("Try again at {time}.")});
        assert_eq!(retry_at(now, &quota("10:18 AM")), Some(now + 60.0));
        assert_eq!(retry_at(now, &quota("10:19 AM")), Some(now + 117.0));
        let midnight = Local
            .with_ymd_and_hms(2026, 12, 18, 0, 1, 0)
            .single()
            .unwrap();
        assert_eq!(
            retry_at(now, &quota("12:01 AM")),
            Some(midnight.timestamp() as f64 + 60.0)
        );
        let mut w = watchdog();
        let a = Fake::new();
        let mut r = row();
        r["error"] = json!({"code":"usageLimit","reset_at":12000});
        assert_eq!(w.tick(11000.0, &[r.clone()], &a).unwrap().sent, 0);
        assert_eq!(w.tick(12060.0, &[r.clone()], &a).unwrap().sent, 1);
        let mut w = watchdog();
        w.tick(11000.0, &[r.clone()], &a).unwrap();
        w.tick(11001.0, &[], &a).unwrap();
        assert_eq!(w.status().unwrap().operations["queued"], 1);
        let newer = json!({"thread_id":"thread","turn_id":"next","status":"superseded"});
        w.tick(11002.0, &[newer], &a).unwrap();
        assert_eq!(w.status().unwrap().operations["rejected"], 1);
        assert_eq!(w.tick(12060.0, &[r], &a).unwrap().sent, 0);
        let mut w = watchdog();
        assert_eq!(w.tick(11800.0, &[row()], &a).unwrap().sent, 0);
    }
    #[test]
    fn preserves_configuration_and_never_spoofs_user_action() {
        let mut w = watchdog();
        let a = Fake::new();
        a.current.borrow_mut().goal =
            Some(json!({"threadId":"thread","status":"blocked","objective":"keep","budget":100}));
        assert_eq!(w.tick(10001.0, &[row()], &a).unwrap().sent, 1);
        let b = &a.bodies.borrow()[0];
        assert_eq!(b["resume_goal"], true);
        assert_eq!(b["failed_turn_id"], "failed");
        assert_eq!(b["expected_goal"][1], "blocked");
        for key in [
            "model",
            "effort",
            "thinking",
            "user_action",
            "objective",
            "budget",
        ] {
            assert!(b.get(key).is_none(), "{key}");
        }
        assert_eq!(a.current.borrow().model, Some(json!("exact-model")));
    }
    #[test]
    fn new_request_after_goal_pause_retries_only_that_request() {
        let mut w = watchdog();
        let a = Fake::new();
        let goal = json!({"threadId":"thread","status":"paused","createdAt":1,"updatedAt":900});
        a.current.borrow_mut().goal = Some(goal.clone());
        a.current.borrow_mut().status = "systemError".into();
        let mut r = row();
        r["error"] = json!({"message":"unexpected status 504 Gateway Timeout"});
        r["request_observed"] = json!(true);
        r["started_at"] = json!(950);
        for n in [10001.0, 10002.0, 10003.0] {
            w.tick(n, std::slice::from_ref(&r), &a).unwrap();
        }
        assert_eq!(a.count.get(), 1);
        let sent = &a.bodies.borrow()[0];
        assert_eq!(sent["expected_goal"], json!([1, "paused", 900]));
        assert_eq!(sent["failed_turn_id"], "failed");
        assert_eq!(sent["resume_goal"], false);
        assert_eq!(sent["text"], TURN_ONLY_TEXT);
        assert!(sent.get("model").is_none() && sent.get("effort").is_none());
        for blocked in 0..10 {
            let mut r = r.clone();
            let mut f = a.current.borrow().clone();
            match blocked {
                0 => r["request_observed"] = json!(false),
                1 => r["started_at"] = Value::Null,
                2 => r["started_at"] = json!(900),
                3 => r["started_at"] = json!(899),
                4 => f.manual_paused = true,
                5 => f.guarded_retry = false,
                6 => f.goal.as_mut().unwrap()["updatedAt"] = Value::Null,
                7 => f.goal.as_mut().unwrap()["threadId"] = json!("different"),
                8 => r["terminal_goal"] = json!(["thread", 1, "blocked", 1000]),
                _ => f.pending_approval = true,
            }
            assert!(
                recovery_request(&Candidate::parse(&r).unwrap(), &f, Uuid::new_v4()).is_err(),
                "{blocked}"
            );
        }
    }
    #[test]
    fn active_paused_approval_changed_owner_turn_and_config_never_send() {
        for mutate in 0..8 {
            let mut w = watchdog();
            let a = Fake::new();
            {
                let mut p = a.current.borrow_mut();
                match mutate {
                    0 => p.status = "active".into(),
                    1 => p.goal = Some(json!({"status":"paused"})),
                    2 => p.pending_approval = true,
                    3 => p.owner_id = "new".into(),
                    4 => p.failed_turn_id = "new".into(),
                    5 => p.model = Some(json!("changed")),
                    6 => p.effort = Some(json!("changed")),
                    _ => p.manual_paused = true,
                }
            }
            assert_eq!(w.tick(10001.0, &[row()], &a).unwrap().sent, 0);
            assert_eq!(a.count.get(), 0);
        }
    }
    #[test]
    fn durable_dedupe_across_owner_changes_and_uncertain_receipts() {
        let mut w = watchdog();
        let a = Fake::new();
        *a.reply.borrow_mut() = Value::Null;
        let mut old = row();
        old["owner_id"] = json!("previous");
        a.current.borrow_mut().owner_id = "previous".into();
        assert_eq!(w.tick(10001.0, &[old], &a).unwrap().sent, 0);
        assert_eq!(w.status().unwrap().operations["queued"], 1);
        let previous: String =
            w.db.query_row("SELECT operation_id FROM operations", [], |r| r.get(0))
                .unwrap();
        a.current.borrow_mut().owner_id = "owner".into();
        a.current.borrow_mut().status = "changing_file".into();
        w.tick(10000.5, &[row()], &a).unwrap();
        assert_eq!(w.status().unwrap().operations["queued"], 1);
        a.current.borrow_mut().status = "idle".into();
        *a.reply.borrow_mut() = json!({"state":"rejected","may_have_sent":true});
        w.tick(10001.0, &[row()], &a).unwrap();
        assert_eq!(a.bodies.borrow()[0]["operation_id"], previous);
        w.tick(10002.0, &[row()], &a).unwrap();
        let mut r = row();
        r["owner_id"] = json!("new-owner");
        r["ended_at"] = json!(10002.0);
        r["last_activity_at"] = json!(10002.0);
        a.current.borrow_mut().owner_id = "new-owner".into();
        w.tick(10003.0, &[r], &a).unwrap();
        assert_eq!(a.count.get(), 1);
        assert_eq!(w.status().unwrap().operations["uncertain"], 1);
    }
    #[test]
    fn mismatched_receipt_and_restart_submitted_are_never_replayed() {
        let mut w = watchdog();
        let a = Fake::new();
        *a.reply.borrow_mut() = json!({"accepted":true,"operation_id":"other"});
        w.tick(10001.0, &[row()], &a).unwrap();
        assert_eq!(w.status().unwrap().operations["uncertain"], 1);
        w.db.execute("UPDATE operations SET state='submitted'", [])
            .unwrap();
        let mut reopened = Watchdog::initialize(w.db, None).unwrap();
        reopened.tick(10002.0, &[row()], &a).unwrap();
        assert_eq!(a.count.get(), 1);
        assert_eq!(reopened.status().unwrap().operations["uncertain"], 1);
    }
    #[test]
    fn stall_only_alerts_once_and_never_interrupts_or_resumes() {
        let mut w = watchdog();
        let a = Fake::new();
        let mut r = row();
        r["status"] = json!("running");
        r["pending_tool_count"] = json!(2);
        assert_eq!(w.tick(12700.0, &[r.clone()], &a).unwrap().alerts.len(), 1);
        assert_eq!(w.tick(12701.0, &[r], &a).unwrap().alerts.len(), 0);
        assert_eq!(a.count.get(), 0);
        w.set_enabled(false).unwrap();
        assert_eq!(w.tick(10001.0, &[row()], &a).unwrap().sent, 0);
    }
    #[test]
    fn native_receipt_new_turn_is_not_confused_with_failed_source_turn() {
        let mut w = watchdog();
        let a = Fake::new();
        *a.reply.borrow_mut() = json!({"accepted":true,"turn_id":"new-native-turn","epoch":"owner","thread_id":"thread"});
        w.tick(10001.0, &[row()], &a).unwrap();
        assert_eq!(w.status().unwrap().operations["accepted"], 1);
        let mut failed = row();
        failed["turn_id"] = json!("new-native-turn");
        failed["ended_at"] = json!(10005.0);
        failed["last_activity_at"] = json!(10005.0);
        a.current.borrow_mut().failed_turn_id = "new-native-turn".into();
        assert_eq!(w.tick(10006.0, &[failed.clone()], &a).unwrap().sent, 0);
        assert_eq!(w.tick(10065.0, &[failed], &a).unwrap().sent, 1);
    }
}
