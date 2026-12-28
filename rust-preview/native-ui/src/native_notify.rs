//! Native desktop notification state and click routing.
//!
//! The UI owns the actual session inventory, but notification policy lives in
//! this small module so every platform applies the same rules.  We deliberately
//! expose only an opaque click token to the operating-system notification
//! layer.  The session id is kept in memory and is returned only after a click
//! is received by the application. Public message previews are prepared on the
//! background inventory thread, never by the UI notification router.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

/// System incidents are independent of chat source and completion preferences.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoticeKind {
    /// A running task changed to a terminal/idle state.
    TaskComplete,
    /// A session acquired a question/attention state.
    Question,
    WorkerFailure,
}

/// The notice mask holds the sources to hear from in its low bits. The rest
/// switch things off, so masks saved before they existed keep everything on.
pub const MUTED: i32 = 32;
#[cfg(any(windows, target_os = "macos"))]
pub const NOTICE_BITS: i32 = 63;

impl NoticeKind {
    pub(crate) fn off(self) -> i32 {
        match self {
            Self::Question => 8,
            Self::TaskComplete => 16,
            Self::WorkerFailure => 0,
        }
    }
    /// Fallback notification title/body labels. The selected session is
    /// intentionally omitted; the click token performs routing.
    pub const fn labels(self) -> (&'static str, &'static str) {
        match self {
            Self::TaskComplete => ("Claudex", "Tác vụ đã hoàn thành"),
            Self::WorkerFailure => ("Claudex", "Phiên làm việc gặp sự cố"),
            Self::Question => ("Claudex", "Claudex cần bạn phản hồi"),
        }
    }
}

/// A minimal snapshot supplied by the real session scanner.  `updated_epoch`
/// must be the scanner's monotonic user-visible update timestamp (seconds are
/// sufficient); it is used to reject stale polling results.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionState {
    pub id: String,
    pub active: bool,
    pub pending: bool,
    pub updated_epoch: i64,
    pub preview: Option<String>,
}

/// A notification request for the platform layer.  `token` is opaque and may
/// safely be put in a toast activation URI or a tray callback. The body uses
/// a bounded public preview when available and generic labels otherwise.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotificationRequest {
    pub token: String,
    pub kind: NoticeKind,
    pub title: String,
    pub body: String,
}

/// Only a paired peer may ask for a foreground fallback. Do not put
/// previews in the session catalog, widget, disk snapshots or FCM hints.
#[cfg(not(target_os = "android"))]
pub fn foreground_preview(id: &str, question: bool, epoch: i64) -> Option<String> {
    if epoch <= 0 || uuid::Uuid::parse_str(id).is_err() {
        return None;
    }
    // The event is newer than any list the phone has seen.
    let session = crate::sessions_within(std::time::Duration::from_millis(250))
        .into_iter()
        .find(|s| s.id.as_str() == id)?;
    if !matches_transition(&session, question, epoch) {
        return None;
    }
    if let Some(row) = crate::data::claude::known(id) {
        let text = if question {
            crate::claude_host::asked(id)
        } else {
            crate::data::claude::ending(&row.path)
        };
        let text = crate::mobile_notices::public_preview(&text?)?;
        return Some(if question {
            format!("Câu hỏi: {text}")
        } else {
            text
        });
    }
    if question {
        let cards = crate::data::async_cards(id).ok()?;
        let text = cards.iter().rev().find_map(|card| {
            card["params"]["questions"]
                .as_array()?
                .iter()
                .find_map(|q| {
                    ["question", "title", "header"]
                        .iter()
                        .find_map(|key| crate::mobile_notices::public_preview(q[*key].as_str()?))
                })
        })?;
        Some(format!("Câu hỏi: {text}"))
    } else {
        completion_preview(id)
    }
}

#[cfg(not(target_os = "android"))]
fn matches_transition(session: &crate::Session, question: bool, epoch: i64) -> bool {
    session.updated_epoch as i64 == epoch
        && session.failure.is_empty()
        && session.pending == question
        && (question || !session.active)
}

/// Whether a session came to rest without finishing a turn: it was stopped, it
/// failed, it only shortened its context, or it asked for silence. The phone sees the rest alone.
#[cfg(not(target_os = "android"))]
pub fn cut_short(id: &str) -> bool {
    let rows = crate::sessions_within(std::time::Duration::from_millis(250));
    let resting = |s: &crate::Session| s.id.as_str() == id && !s.active && !s.pending;
    if !rows.iter().any(resting) {
        return false;
    }
    if let Some(row) = crate::data::claude::known(id) {
        return crate::data::claude::ending(&row.path).is_none();
    }
    completion_tail(id).is_some_and(|tail| stopped(&tail))
}
#[cfg(not(target_os = "android"))]
fn stopped(tail: &[u8]) -> bool {
    let last = tail.split(|byte| *byte == b'\n').rev().find_map(|line| {
        let record = serde_json::from_slice::<serde_json::Value>(line).ok()?;
        let kind = record["payload"]["type"].as_str()?;
        if record["type"] != "event_msg" {
            return None;
        }
        match kind {
            "turn_aborted" | "task_failed" | "error" => Some(true),
            // A scheduled check may say itself that it is no news.
            "task_complete" => Some(
                record["payload"]["last_agent_message"]
                    .as_str()
                    .is_some_and(crate::display::history_filter::asks_silence),
            ),
            "task_started" => Some(false),
            _ => None,
        }
    });
    last == Some(true)
}

/// Read at most the current rollout's final 256 KiB, only after completion.
/// Missing, oversized, partial, or unrelated final records use the fallback.
#[cfg(not(target_os = "android"))]
fn completion_preview(id: &str) -> Option<String> {
    preview_from_tail(id, &completion_tail(id)?)
}
#[cfg(not(target_os = "android"))]
fn completion_tail(id: &str) -> Option<Vec<u8>> {
    use rusqlite::{Connection, OpenFlags};
    use std::io::{Read, Seek, SeekFrom};
    use std::path::PathBuf;

    uuid::Uuid::parse_str(id).ok()?;
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".codex")))?;
    let root = home.join("sessions").canonicalize().ok()?;
    let db = Connection::open_with_flags(
        home.join("state_5.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    db.busy_timeout(Duration::from_millis(150)).ok()?;
    let path: String = db
        .query_row(
            "SELECT rollout_path FROM threads WHERE id=?1 AND archived=0",
            [id],
            |row| row.get(0),
        )
        .ok()?;
    let path = PathBuf::from(path).canonicalize().ok()?;
    if !path.starts_with(&root)
        || !path
            .file_name()?
            .to_str()?
            .ends_with(&format!("-{id}.jsonl"))
    {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(256 * 1024);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(len - start).read_to_end(&mut bytes).ok()?;
    let end = bytes.iter().rposition(|byte| *byte == b'\n')? + 1;
    bytes.truncate(end);
    Some(bytes)
}
#[cfg(not(target_os = "android"))]
fn preview_from_tail(id: &str, bytes: &[u8]) -> Option<String> {
    use serde_json::Value;
    let mut complete = false;
    let mut turn = None;
    for line in bytes.split(|byte| *byte == b'\n').rev() {
        let Ok(record) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let payload = &record["payload"];
        if payload["thread_id"]
            .as_str()
            .is_some_and(|thread| thread != id)
        {
            continue;
        }
        if record["type"] == "event_msg" {
            if matches!(
                payload["type"].as_str(),
                Some("task_started" | "turn_aborted" | "task_failed" | "error")
            ) {
                break;
            }
            if payload["type"] == "task_complete" {
                if complete
                    || payload.get("error").is_some_and(|v| !v.is_null())
                    || ["status", "state", "outcome"].iter().any(|k| {
                        matches!(
                            payload[*k].as_str(),
                            Some(
                                "failed"
                                    | "error"
                                    | "systemError"
                                    | "aborted"
                                    | "interrupted"
                                    | "cancelled"
                                    | "canceled"
                            )
                        )
                    })
                {
                    break;
                }
                complete = true;
                turn = payload["turn_id"]
                    .as_str()
                    .or(payload["turnId"].as_str())
                    .map(str::to_owned);
                if payload["last_agent_message"]
                    .as_str()
                    .is_some_and(crate::display::history_filter::asks_silence)
                {
                    break;
                }
                if let Some(value) = payload.get("last_agent_message") {
                    if let Some(preview) = message_preview(value) {
                        return Some(preview);
                    }
                }
            }
        }
        if complete
            && record["type"] == "response_item"
            && payload["type"] == "message"
            && payload["role"] == "assistant"
            && (payload["channel"] == "final" || payload["phase"] == "final_answer")
            && !["channel", "phase"]
                .iter()
                .any(|k| matches!(payload[*k].as_str(), Some("analysis" | "commentary")))
            && turn.as_deref().is_none_or(|turn| {
                payload["turn_id"]
                    .as_str()
                    .or(payload["turnId"].as_str())
                    .or(record["turn_id"].as_str())
                    .or(record["turnId"].as_str())
                    .is_none_or(|v| v == turn)
            })
        {
            return message_preview(payload);
        }
    }
    None
}

#[cfg(not(target_os = "android"))]
fn message_preview(value: &serde_json::Value) -> Option<String> {
    if let Some(text) = value.as_str().or_else(|| value["text"].as_str()) {
        return crate::mobile_notices::public_preview(text);
    }
    let text = value["content"]
        .as_array()?
        .iter()
        .filter(|part| matches!(part["type"].as_str(), Some("text" | "output_text")))
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    crate::mobile_notices::public_preview(&text)
}

#[derive(Clone, Debug)]
struct PendingClick {
    session_id: String,
    created: Instant,
}

const CLICK_TTL: Duration = Duration::from_secs(30 * 60);

/// Applies notification preferences, de-duplicates poll transitions, plays
/// the platform sound, and resolves opaque click tokens back to session IDs.
///
/// A router must be retained for the lifetime of the desktop process.  Call
/// [`observe`](Self::observe) after each *real* session inventory refresh; do
/// not call it with fixture rows in production.
#[derive(Debug)]
pub struct NotificationRouter {
    enabled: bool,
    sources: i32,
    seeded: bool,
    states: HashMap<String, SessionState>,
    clicks: HashMap<String, PendingClick>,
    event_ids: HashSet<(String, String, String)>,
    event_order: VecDeque<(String, String, String)>,
}

impl NotificationRouter {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            sources: 1,
            seeded: false,
            states: HashMap::new(),
            clicks: HashMap::new(),
            event_ids: HashSet::new(),
            event_order: VecDeque::new(),
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub fn set_sources(&mut self, mask: i32) {
        self.sources = mask & NOTICE_BITS;
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Consume the bounded, no-backfill rollout feed. Unlike inventory edges,
    /// a whole turn between two polls is retained. Consume disabled events too:
    /// enabling notifications must never replay what happened while muted.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn observe_events(&mut self, batch: &serde_json::Value) -> Vec<NotificationRequest> {
        self.expire_clicks();
        if batch["reset"].as_bool() != Some(false) {
            return Vec::new();
        }
        let mut requests = Vec::new();
        for event in batch["events"].as_array().into_iter().flatten().take(64) {
            let (Some(id), Some(thread), Some(kind)) = (
                event["id"].as_str(),
                event["thread"].as_str(),
                event["kind"].as_str(),
            ) else {
                continue;
            };
            if id.is_empty() || id.len() > 256 || uuid::Uuid::parse_str(thread).is_err() {
                continue;
            }
            let kind_value = match kind {
                "completed" => NoticeKind::TaskComplete,
                "worker_failure" => NoticeKind::WorkerFailure,
                "question" => NoticeKind::Question,
                _ => continue,
            };
            let key = (thread.to_owned(), kind.to_owned(), id.to_owned());
            if !self.event_ids.insert(key.clone()) {
                continue;
            }
            self.event_order.push_back(key);
            while self.event_order.len() > 2048 {
                if let Some(old) = self.event_order.pop_front() {
                    self.event_ids.remove(&old);
                }
            }
            // Consume suppressed events, including their IDs, before sound
            // or click allocation. Enabling a source never replays old alerts.
            let source = match event["source_kind"].as_str() {
                Some("Desktop" | "Claude") => 1,
                Some("CLI" | "Claude CLI") => 2,
                Some("Agent") => 4,
                _ => 0,
            };
            if !self.enabled
                || (kind_value != NoticeKind::WorkerFailure && self.sources & source == 0)
                || self.sources & kind_value.off() != 0
            {
                continue;
            }
            let mut request = self.request(
                &SessionState {
                    id: thread.to_owned(),
                    active: false,
                    pending: kind_value == NoticeKind::Question,
                    updated_epoch: 0,
                    preview: None,
                },
                kind_value,
            );
            if let Some(title) = event["session_name"]
                .as_str()
                .and_then(crate::mobile_notices::public_preview)
            {
                request.title = title.chars().take(120).collect();
            }
            if let Some(body) = event["body"]
                .as_str()
                .and_then(crate::mobile_notices::public_preview)
            {
                request.body = body;
            }
            requests.push(request);
        }
        requests
    }

    /// Change the user's notification preference.  Turning notifications off
    /// also invalidates old activation tokens, preventing a stale click from
    /// unexpectedly opening a session after the user opted out.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.clicks.clear();
        }
    }

    /// Compare a fresh inventory with the previous one and return at most one
    /// request per state transition.  The first inventory only seeds state;
    /// it never emits a notification.  A question and a completion can both
    /// be emitted when a session changes through both states in one poll.
    pub fn observe<I>(&mut self, sessions: I) -> Vec<NotificationRequest>
    where
        I: IntoIterator<Item = SessionState>,
    {
        self.expire_clicks();
        let current: Vec<SessionState> = sessions.into_iter().collect();
        if !self.seeded {
            self.seeded = true;
            self.states = current.into_iter().map(|s| (s.id.clone(), s)).collect();
            return Vec::new();
        }

        let mut requests = Vec::new();
        for state in current {
            let previous = self.states.get(&state.id).cloned();
            if let Some(previous) = previous {
                // Poll results can arrive out of order.  Ignore stale updates
                // and keep the newer state for the next comparison.
                if state.updated_epoch < previous.updated_epoch {
                    continue;
                }
                if self.enabled
                    && previous.active
                    && !state.active
                    && !state.pending
                    && state.updated_epoch >= previous.updated_epoch
                {
                    requests.push(self.request(&state, NoticeKind::TaskComplete));
                }
                if self.enabled
                    && state.pending
                    && !previous.pending
                    && state.updated_epoch >= previous.updated_epoch
                {
                    requests.push(self.request(&state, NoticeKind::Question));
                }
            } else if self.enabled && state.pending {
                // A newly created chat can already need input on its first poll.
                requests.push(self.request(&state, NoticeKind::Question));
            }
            self.states.insert(state.id.clone(), state);
        }
        requests
    }

    /// Resolve a platform activation token to the target session.  The token
    /// is one-shot and expires after [`CLICK_TTL`].
    pub fn click(&mut self, token: &str) -> Option<String> {
        self.expire_clicks();
        self.clicks.remove(token).map(|pending| pending.session_id)
    }

    /// The chat a request is about, leaving its click in place.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn about(&self, token: &str) -> Option<&str> {
        self.clicks
            .get(token)
            .map(|click| click.session_id.as_str())
    }

    /// Number of live activation tokens; useful for diagnostics and tests.
    pub fn pending_clicks(&mut self) -> usize {
        self.expire_clicks();
        self.clicks.len()
    }

    fn request(&mut self, session: &SessionState, kind: NoticeKind) -> NotificationRequest {
        // UUIDs are opaque, non-guessable activation handles.  They do not
        // contain the target id or any private text.
        let token = uuid::Uuid::new_v4().simple().to_string();
        self.clicks.insert(
            token.clone(),
            PendingClick {
                session_id: session.id.clone(),
                created: Instant::now(),
            },
        );
        let (title, body) = kind.labels();
        let body = session
            .preview
            .as_deref()
            .filter(|text| !text.trim().is_empty())
            .map(|text| match kind {
                NoticeKind::TaskComplete | NoticeKind::WorkerFailure => text.to_owned(),
                NoticeKind::Question => format!("Câu hỏi: {text}"),
            })
            .unwrap_or_else(|| body.to_owned());
        #[cfg(not(test))]
        if self.sources & MUTED == 0 {
            play_sound(kind);
        }
        NotificationRequest {
            token,
            kind,
            title: title.to_owned(),
            body,
        }
    }

    fn expire_clicks(&mut self) {
        let now = Instant::now();
        self.clicks
            .retain(|_, pending| now.duration_since(pending.created) < CLICK_TTL);
    }
}

/// Play a distinct, asynchronous Windows system sound.  `PlaySoundW` honours
/// Windows volume and mute settings and uses system aliases instead of adding
/// a bundled audio dependency.  Other platforms currently leave sound policy
/// to their native notification integration.
#[cfg(windows)]
fn play_sound(kind: NoticeKind) {
    use std::ffi::c_void;
    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_ALIAS: u32 = 0x0001_0000;
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(sound: *const u16, module: *const c_void, flags: u32) -> i32;
    }
    let alias: Vec<u16> = match kind {
        NoticeKind::WorkerFailure => "SystemExclamation\0".encode_utf16().collect(),
        NoticeKind::TaskComplete => "SystemAsterisk\0".encode_utf16().collect(),
        NoticeKind::Question => "SystemQuestion\0".encode_utf16().collect(),
    };
    // SAFETY: `alias` is NUL terminated and lives through the synchronous FFI
    // call; the system only schedules the sound by alias.
    unsafe {
        let _ = PlaySoundW(
            alias.as_ptr(),
            std::ptr::null(),
            SND_ALIAS | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

#[cfg(not(windows))]
fn play_sound(_kind: NoticeKind) {}

#[cfg(windows)]
#[path = "windows_toast.rs"]
pub mod windows_sink;

#[cfg(not(windows))]
pub mod windows_sink {
    use super::NotificationRequest;

    /// Non-Windows builds use their platform notification integration.  This
    /// stub keeps the parent wiring platform-neutral without pretending a
    /// Windows balloon exists on another OS.
    pub struct WindowsNotificationSink;
    impl WindowsNotificationSink {
        pub fn new() -> Result<Self, String> {
            Err("Windows notifications unavailable".into())
        }
        pub fn show(&self, _request: NotificationRequest) -> Result<(), String> {
            Err("Windows notifications unavailable".into())
        }
        pub fn poll_click(&self) -> Option<String> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_binds_to_the_exact_terminal_revision_and_public_answer() {
        let mut row = crate::Session {
            updated_epoch: 71,
            ..Default::default()
        };
        assert!(matches_transition(&row, false, 71));
        assert!(!matches_transition(&row, false, 70));
        row.failure = "Lỗi".into();
        assert!(!matches_transition(&row, false, 71));
        row.failure = "".into();
        row.active = true;
        assert!(!matches_transition(&row, false, 71));
        row.pending = true;
        assert!(matches_transition(&row, true, 71));
        let answer = serde_json::json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"Đã kiểm thử"}]}});
        let done = serde_json::json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"turn"}});
        let tail = |a: &serde_json::Value, b: &serde_json::Value| {
            preview_from_tail("t", format!("{a}\n{b}\n").as_bytes())
        };
        assert_eq!(tail(&answer, &done).as_deref(), Some("Đã kiểm thử"));
        let mut wrong = answer.clone();
        wrong["payload"]["turn_id"] = "other".into();
        assert!(tail(&wrong, &done).is_none());
        wrong = answer.clone();
        wrong["payload"]["channel"] = "analysis".into();
        assert!(tail(&wrong, &done).is_none());
        wrong = answer.clone();
        wrong["payload"]["content"][0]["text"] = "token=private".into();
        assert!(tail(&wrong, &done).is_none());
        let mut failed = done.clone();
        failed["payload"]["status"] = "failed".into();
        assert!(tail(&answer, &failed).is_none());
        let start = serde_json::json!({"type":"event_msg","payload":{"type":"task_started"}});
        assert!(
            preview_from_tail("t", format!("{answer}\n{done}\n{start}\n").as_bytes()).is_none()
        );
        let cut = serde_json::json!({"type":"event_msg","payload":{"type":"turn_aborted"}});
        let stops = |a: &serde_json::Value, b: &serde_json::Value| {
            stopped(format!("{a}\n{b}\n{answer}\n").as_bytes())
        };
        assert!(stops(&start, &cut));
        assert!(!stops(&cut, &start) && !stops(&start, &done) && !stopped(b""));
        let quiet = serde_json::json!({"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"<heartbeat>\n<decision>DONT_NOTIFY</decision>\n<message>Yên.</message>\n</heartbeat>"}}).to_string();
        assert!(
            stopped(quiet.as_bytes())
                && preview_from_tail("t", format!("{quiet}\n").as_bytes()).is_none()
        );
    }
    #[test]
    fn worker_incident_retains_the_error_and_opens_the_right_thread_once() {
        let thread = uuid::Uuid::new_v4().to_string();
        let batch = serde_json::json!({"reset":false,"events":[
            {"id":"worker-dead-instance","session_name":"Worker","thread":thread,"source_kind":"CLI","kind":"worker_failure","body":"Tiến trình giữ phiên đã dừng."}
        ]});
        let mut router = NotificationRouter::new(true);
        assert!(
            NotificationRouter::new(false)
                .observe_events(&batch)
                .is_empty()
        );
        for mask in [1, 1 | 8 | 16, 32, 0] {
            let mut r = NotificationRouter::new(true);
            r.set_sources(mask);
            assert_eq!(r.observe_events(&batch)[0].kind, NoticeKind::WorkerFailure);
        }
        let requests = router.observe_events(&batch);
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].body, "Tiến trình giữ phiên đã dừng.");
        assert_eq!(router.click(&requests[0].token), Some(thread));
        assert!(router.observe_events(&batch).is_empty());
    }

    #[test]
    fn exact_event_feed_retains_a_whole_turn_between_idle_snapshots_once() {
        let thread = uuid::Uuid::new_v4().to_string();
        let batch = serde_json::json!({"reset":false,"events":[
            {"id":"short-turn","session_name":"Nghiên cứu","thread":thread,"source_kind":"Desktop","kind":"completed","body":"Xong"},
            {"id":"hidden-cli","thread":thread,"source_kind":"CLI","kind":"completed"},
            {"id":"hidden-agent","thread":thread,"source_kind":"Agent","kind":"question"},
            {"id":"question","thread":thread,"source_kind":"Desktop","kind":"question","body":"Câu hỏi: Tiếp tục?"}
        ]});
        let mut router = NotificationRouter::new(true);
        let requests = router.observe_events(&batch);
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].title, "Nghiên cứu");
        assert_eq!(requests[1].title, "Claudex");
        assert_eq!(requests[0].body, "Xong");
        assert_eq!(requests[0].kind, NoticeKind::TaskComplete);
        assert_eq!(requests[1].kind, NoticeKind::Question);
        assert_eq!(router.click(&requests[0].token), Some(thread.clone()));
        assert_eq!(router.click(&requests[1].token), Some(thread.clone()));
        router.set_sources(6);
        assert!(router.observe_events(&batch).is_empty());
        let mixed = serde_json::json!({"reset":false,"events":[
            {"id":"new-d","thread":thread,"source_kind":"Desktop","kind":"completed"},
            {"id":"new-c","thread":thread,"source_kind":"CLI","kind":"completed"},
            {"id":"new-a","thread":thread,"source_kind":"Agent","kind":"question"}
        ]});
        assert_eq!(router.observe_events(&mixed).len(), 2);
        let mut kinds = |mask: i32, tag: &str| {
            router.set_sources(mask);
            let batch = serde_json::json!({"reset":false,"events":[
                {"id":format!("q{tag}"),"thread":thread,"source_kind":"Desktop","kind":"question"},
                {"id":format!("c{tag}"),"thread":thread,"source_kind":"Desktop","kind":"completed"}
            ]});
            let sent = router.observe_events(&batch);
            sent.iter().map(|x| x.kind).collect::<Vec<_>>()
        };
        assert_eq!(kinds(1 | 8, "a"), [NoticeKind::TaskComplete]);
        assert_eq!(kinds(1 | 16, "b"), [NoticeKind::Question]);
        assert!(kinds(1 | 8 | 16, "c").is_empty());
        assert_eq!(kinds(1 | MUTED, "d").len(), 2);
    }

    #[test]
    fn feed_reset_muting_and_invalid_records_never_backfill_or_duplicate() {
        let thread = uuid::Uuid::new_v4().to_string();
        let mut batch = serde_json::json!({"reset":true,"events":[
            {"id":"old","thread":thread,"source_kind":"Desktop","kind":"completed"}
        ]});
        let mut router = NotificationRouter::new(true);
        assert!(router.observe_events(&batch).is_empty());
        batch["reset"] = false.into();
        router.set_enabled(false);
        assert!(router.observe_events(&batch).is_empty());
        router.set_enabled(true);
        assert!(router.observe_events(&batch).is_empty());
        assert!(
            router
                .observe_events(&serde_json::json!({"reset":false,"events":[
                    {"id":"bad","thread":"../../other","kind":"completed"},
                    {"id":"bad","thread":thread,"kind":"unknown"},
                    {"id":"","thread":thread,"kind":"question"}
                ]}))
                .is_empty()
        );
    }

    fn state(id: &str, active: bool, pending: bool, epoch: i64) -> SessionState {
        SessionState {
            id: id.into(),
            active,
            pending,
            updated_epoch: epoch,
            preview: None,
        }
    }

    #[test]
    fn first_poll_seeds_without_notification_and_transitions_once() {
        let mut router = NotificationRouter::new(true);
        assert!(router.observe([state("s", true, false, 1)]).is_empty());
        let notices = router.observe([state("s", false, false, 2)]);
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind, NoticeKind::TaskComplete);
        assert_eq!(router.pending_clicks(), 1);
        let target = router.click(&notices[0].token);
        assert_eq!(target.as_deref(), Some("s"));
        assert!(router.click(&notices[0].token).is_none());
        assert!(router.observe([state("s", false, false, 2)]).is_empty());
        let fresh = state("new", false, true, 3);
        let first = router.observe([fresh.clone()]);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].kind, NoticeKind::Question);
        assert!(router.observe([fresh]).is_empty());
    }

    #[test]
    fn question_and_completion_are_distinct_and_disabled_suppresses() {
        let mut router = NotificationRouter::new(false);
        router.observe([state("s", true, false, 1)]);
        assert!(router.observe([state("s", false, true, 2)]).is_empty());
        router.set_enabled(true);
        assert!(router.observe([state("s", false, true, 3)]).is_empty());
        router.observe([state("q", true, false, 1)]);
        let notices = router.observe([state("q", false, true, 2)]);
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind, NoticeKind::Question);
    }

    #[test]
    fn stale_poll_does_not_rearm_notification() {
        let mut router = NotificationRouter::new(true);
        router.observe([state("s", true, false, 10)]);
        assert!(router.observe([state("s", false, false, 9)]).is_empty());
        assert!(router.observe([state("s", true, false, 10)]).is_empty());
        assert_eq!(router.observe([state("s", false, false, 11)]).len(), 1);
    }
}
