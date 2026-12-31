//! Opt-in PeerLink adapter for the native desktop surface.
//!
//! Nothing is opened unless `CLAUDEX_PAIRING_KEY` is present. The adapter uses
//! the same stable identity and relay selection as the other Claudex clients.
use peerlink::{PairKey, RemoteHost};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    path::PathBuf,
    time::Duration,
};

#[path = "apk_host.rs"]
mod apk_host;
pub(crate) fn document_summary(path: &str) -> String {
    apk_host::summary(path).unwrap_or_default()
}
pub(crate) fn document_image_bytes(path: &str) -> Result<Vec<u8>, String> {
    apk_host::image_bytes(path)
}
pub(crate) fn linked_image_bytes(thread: &str, reference: &str) -> Result<Vec<u8>, String> {
    apk_host::linked_image_bytes(thread, reference)
}
#[path = "history_search_host.rs"]
mod history_search_host;
#[path = "host.rs"]
mod host;
#[path = "managed_worker.rs"]
mod managed_worker;
#[path = "media_host.rs"]
pub(crate) mod media_host;
#[path = "outbox.rs"]
pub(crate) mod outbox;
#[path = "question_host.rs"]
mod question_host;
#[path = "remote_history.rs"]
mod remote_history;
pub(crate) use remote_history::{action_source, expire_idle as expire_idle_history};
pub(crate) fn source_of(id: &str) -> Option<std::path::PathBuf> {
    remote_history::source(id).ok()
}

pub fn start_with_key(key: &str) -> peerlink::Result<RemoteHost> {
    if key.trim().is_empty() {
        return Err("Thiếu mã ghép nối".into());
    }
    let pair = PairKey::new("com.riseon.cockdex", key.trim())?;
    let hub = crate::mobile_push::Hub::start(key.trim());
    RemoteHost::start(&pair, move |request| match request["action"].as_str() {
        Some("push_register" | "push_event") => hub
            .as_ref()
            .and_then(|hub| hub.answer(&request))
            .unwrap_or_else(|| json!({"ok":false})),
        _ => answer(&request),
    })
}

const OFF: &str = "Chưa kết nối được với Codex Desktop";
const CLAUDE_OFF: &str = "Chưa kết nối được với phiên Claude này";
const UNKNOWN: &str = "Chưa rõ kết quả. Kiểm tra trong phiên trước khi thử lại.";

fn base() -> Result<PathBuf, String> {
    home(".claudex")
}
/// Codex's relay announces itself where it always has.
fn relay_home() -> Result<PathBuf, String> {
    home(".cockdex")
}
fn home(name: &str) -> Result<PathBuf, String> {
    // Match the legacy fixture isolation; production never trusts a test-home
    // environment variable without the explicit fixture command line.
    if std::env::args().any(|a| matches!(a.as_str(), "--smoke" | "--sync-fixture")) {
        return std::env::var_os("CLAUDEX_TEST_HOME")
            .map(PathBuf::from)
            .ok_or_else(|| OFF.to_owned());
    }
    std::env::home_dir()
        .map(|home| home.join(name))
        .ok_or_else(|| OFF.to_owned())
}

#[derive(PartialEq)]
struct Relay {
    port: u16,
    token: String,
    epoch: String,
    claude: bool,
    worker: Option<managed_worker::Owner>,
}

struct Prepared {
    stream: Option<TcpStream>,
    request: Vec<u8>,
    epoch: String,
    worker: Option<(managed_worker::Owner, String, Value)>,
}

/// Say which app could not be reached.
fn named(claude: bool, error: String) -> String {
    if claude && error == OFF {
        CLAUDE_OFF.into()
    } else {
        error
    }
}

impl Relay {
    /// The relay that answers for this session: Codex Desktop's, or our own
    /// for Claude, which speaks the same way.
    fn of(thread: &str) -> Result<Self, String> {
        if let Some(owner) = managed_worker::find(thread)? {
            return Ok(Self {
                port: 0,
                token: String::new(),
                epoch: owner.epoch.clone(),
                claude: false,
                worker: Some(owner),
            });
        }
        Self::at(crate::data::claude::find(thread).is_some())
    }

    fn open() -> Result<Self, String> {
        Self::at(false)
    }

    fn at(claude: bool) -> Result<Self, String> {
        Self::locate(claude).map_err(|error| named(claude, error))
    }

    fn locate(claude: bool) -> Result<Self, String> {
        let path = if claude {
            base()?.join("claude-relay/active.json")
        } else {
            relay_home()?.join("desktop-relay/active.json")
        };
        let metadata = fs::symlink_metadata(&path).map_err(|_| OFF)?;
        if !metadata.is_file() || metadata.len() > 8192 {
            return Err(OFF.into());
        }
        let raw = fs::read(path).map_err(|_| OFF)?;
        if raw.len() > 8192 {
            return Err(OFF.into());
        }
        let descriptor: Value = serde_json::from_slice(&raw).map_err(|_| OFF)?;
        let port = descriptor["url"]
            .as_str()
            .and_then(|url| url.strip_prefix("http://127.0.0.1:"))
            .and_then(|port| port.parse::<u16>().ok())
            .filter(|port| *port != 0)
            .ok_or(OFF)?;
        let token = descriptor["token"]
            .as_str()
            .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or(OFF)?;
        let epoch = descriptor["epoch"]
            .as_str()
            .filter(|epoch| !epoch.is_empty())
            .ok_or(OFF)?;
        if descriptor["schemaVersion"] != 1 {
            return Err(OFF.into());
        }
        Ok(Self {
            port,
            token: token.into(),
            epoch: epoch.into(),
            claude,
            worker: None,
        })
    }

    fn prepare(&self, path: &str, body: Value) -> Result<Prepared, String> {
        self.prepare_http(path, Some(body))
    }

    fn prepare_http(&self, path: &str, body: Option<Value>) -> Result<Prepared, String> {
        if let Some(owner) = &self.worker {
            owner.validate(path, body.as_ref().unwrap_or(&Value::Null))?;
            return Ok(Prepared {
                stream: None,
                request: Vec::new(),
                epoch: self.epoch.clone(),
                worker: Some((owner.clone(), path.into(), body.unwrap_or(Value::Null))),
            });
        }
        self.connect(path, body)
            .map_err(|error| named(self.claude, error))
    }

    fn connect(&self, path: &str, body: Option<Value>) -> Result<Prepared, String> {
        let address = SocketAddr::from(([127, 0, 0, 1], self.port));
        let stream =
            TcpStream::connect_timeout(&address, Duration::from_secs(2)).map_err(|_| OFF)?;
        stream
            .set_read_timeout(Some(Duration::from_secs(match (&body, self.claude) {
                // Claude Desktop may have to start first, and then the session.
                (Some(_), true) => 60,
                (Some(_), false) => 16,
                (None, _) => 3,
            })))
            .map_err(|_| OFF)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .map_err(|_| OFF)?;
        if Self::at(self.claude)? != *self {
            return Err("Relay vừa kết nối lại. Thao tác chưa gửi.".into());
        }
        let method = if body.is_some() { "POST" } else { "GET" };
        let payload = body.map(|v| v.to_string()).unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nX-Relay-CSRF: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            self.port, self.token, self.token, payload.len()
        ).into_bytes();
        Ok(Prepared {
            stream: Some(stream),
            request,
            epoch: self.epoch.clone(),
            worker: None,
        })
    }

    fn state(&self, thread: &str) -> Result<Value, String> {
        self.read(thread, false)
    }

    fn read(&self, thread: &str, models: bool) -> Result<Value, String> {
        valid_thread(thread)?;
        let state = self
            .prepare(
                if models {
                    "/v1/chat-controls/models"
                } else {
                    "/v1/chat-controls/read"
                },
                json!({"epoch":self.epoch,"thread_id":thread}),
            )?
            .submit()?;
        if let Some(error) = state["error"].as_str().filter(|_| self.claude) {
            return Err(error.into());
        }
        if state["thread_id"] != thread {
            return Err("Phiên đã thay đổi".into());
        }
        Ok(state)
    }
}

impl Prepared {
    fn submit(mut self) -> Result<Value, String> {
        if let Some((owner, path, body)) = self.worker {
            return owner.submit(&path, body);
        }
        let mut stream = self.stream.take().ok_or(UNKNOWN)?;
        stream.write_all(&self.request).map_err(|_| UNKNOWN)?;
        let mut bytes = Vec::new();
        stream
            .take(2_100_001)
            .read_to_end(&mut bytes)
            .map_err(|_| UNKNOWN)?;
        decode_response(&bytes, &self.epoch)
    }
}

fn decode_response(bytes: &[u8], epoch: &str) -> Result<Value, String> {
    if bytes.len() > 2_100_000 {
        return Err(UNKNOWN.into());
    }
    let raw = std::str::from_utf8(bytes).map_err(|_| UNKNOWN)?;
    let (head, payload) = raw.split_once("\r\n\r\n").ok_or(UNKNOWN)?;
    let mut lines = head.lines();
    let mut status_line = lines.next().ok_or(UNKNOWN)?.split_whitespace();
    if !matches!(status_line.next(), Some("HTTP/1.0" | "HTTP/1.1")) {
        return Err(UNKNOWN.into());
    }
    let status = status_line.next().ok_or(UNKNOWN)?;
    let mut length = None;
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(UNKNOWN)?;
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(UNKNOWN.into());
        }
        if name.eq_ignore_ascii_case("content-length") {
            let size = value.trim().parse::<usize>().map_err(|_| UNKNOWN)?;
            if length.replace(size).is_some() {
                return Err(UNKNOWN.into());
            }
        }
    }
    if length.is_some_and(|length| length != payload.len()) {
        return Err(UNKNOWN.into());
    }
    if status != "200" {
        return Err(if matches!(status, "400" | "401" | "403" | "413") {
            "Thao tác bị từ chối."
        } else {
            UNKNOWN
        }
        .into());
    }
    let reply: Value = serde_json::from_str(payload).map_err(|_| UNKNOWN)?;
    if reply["epoch"] != epoch {
        return Err(UNKNOWN.into());
    }
    Ok(reply)
}

static COMPACTING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

/// Whether Codex Desktop was shortening this session's context when last
/// asked. Its own store tells of a compaction only once that is over.
pub(crate) fn compacting(id: &str) -> bool {
    COMPACTING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(id)
}

/// None from a relay that is gone, or too old to say.
fn shortening(snapshot: &Value) -> std::collections::HashSet<String> {
    let rows = snapshot["compacting"].as_array();
    rows.filter(|_| snapshot["alive"] == true)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| valid_thread(id).is_ok())
        .map(str::to_owned)
        .collect()
}

/// Only project identifiers from the authenticated desktop. No request bodies
/// or answers are exported with the session inventory.
pub fn attention() -> (std::collections::HashSet<String>, bool) {
    let mut claude = crate::claude_host::asking();
    let snapshot =
        Relay::open().and_then(|client| client.prepare_http("/v1/pending", None)?.submit());
    let snapshot = snapshot.unwrap_or_default();
    *COMPACTING.lock().unwrap_or_else(|e| e.into_inner()) = shortening(&snapshot);
    if snapshot["alive"] != true {
        return (claude, false);
    }
    let ids = snapshot["pending"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item.get("state").is_none_or(|s| s == "pending"))
        .filter_map(|item| item["thread_id"].as_str())
        .filter(|id| valid_thread(id).is_ok())
        .map(str::to_owned);
    claude.extend(ids);
    (claude, snapshot["async_questions"] == true)
}

// Confirm only Desktop turns. A CLI process can be running while its
// thread is not loaded in Desktop, so a Desktop status cannot override it.
pub fn reconcile(rows: &mut [crate::Session]) {
    // A Desktop-created chat can now have a private owner. Its origin
    // stays visible, but only that owner can answer for the live turn.
    let managed = managed_worker::apply(rows);
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex, OnceLock},
        time::Instant,
    };
    #[derive(Default)]
    struct Cache {
        epoch: String,
        busy: bool,
        checks: HashMap<String, ((i32, i32), Instant, Option<bool>)>,
    }
    static CACHE: OnceLock<Arc<Mutex<Cache>>> = OnceLock::new();
    let Ok(client) = Relay::open() else {
        return;
    };
    let shared = CACHE.get_or_init(Default::default).clone();
    let mut cache = shared.lock().unwrap_or_else(|e| e.into_inner());
    if cache.epoch != client.epoch {
        *cache = Cache {
            epoch: client.epoch.clone(),
            ..Default::default()
        };
    }
    let mut queue = Vec::new();
    for row in rows
        .iter_mut()
        .filter(|r| r.active && r.kind == "Desktop" && !managed.contains(r.id.as_str()))
    {
        let key = (row.updated_epoch, row.since);
        let checked = cache.checks.get(row.id.as_str());
        if let Some((stamp, at, status)) = checked
            && *stamp == key
            && at.elapsed() < Duration::from_secs(20)
        {
            if *status == Some(false) {
                row.active = false;
                row.since = 0;
            }
            continue;
        }
        queue.push((checked.map(|v| v.1), row.id.to_string(), key));
    }
    if cache.busy || queue.is_empty() {
        return;
    }
    queue.sort_by_key(|v| v.0);
    queue.truncate(4);
    cache.busy = true;
    drop(cache);
    std::thread::spawn(move || {
        for (_, id, stamp) in queue {
            let live = client
                .state(&id)
                .ok()
                .and_then(|s| match s["status"]["type"].as_str() {
                    Some("active") => Some(true),
                    Some("idle" | "systemError") => Some(false),
                    // Creation in Desktop does not imply it still owns the turn.
                    Some("notLoaded") => None,
                    _ => None,
                });
            let mut cache = shared.lock().unwrap_or_else(|e| e.into_inner());
            if cache.epoch != client.epoch {
                return;
            }
            cache.checks.insert(id, (stamp, Instant::now(), live));
        }
        let mut cache = shared.lock().unwrap_or_else(|e| e.into_inner());
        if cache.epoch == client.epoch {
            cache.busy = false;
        }
    });
}

fn valid_thread(id: &str) -> Result<(), String> {
    let bytes = id.as_bytes();
    if bytes.len() != 36
        || !bytes.iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return Err("Mã phiên không hợp lệ".into());
    }
    Ok(())
}

fn operation(request: &Value) -> Result<String, String> {
    let id = request["operation"].as_str().ok_or("Thiếu mã thao tác")?;
    valid_thread(id).map_err(|_| "Mã thao tác không hợp lệ")?;
    if id.as_bytes()[14] != b'4'
        || !matches!(id.as_bytes()[19], b'8' | b'9' | b'a' | b'b' | b'A' | b'B')
    {
        return Err("Cần mã UUID v4".into());
    }
    Ok(id.to_ascii_lowercase())
}

fn init_ledger(db: &Connection) -> Result<(), String> {
    db.busy_timeout(Duration::from_secs(3))
        .map_err(|e| e.to_string())?;
    // Share the existing ledger and outstanding-operation constraint with the
    // legacy UI. Native metadata binds idempotent actions to their exact request.
    db.execute_batch("CREATE TABLE IF NOT EXISTS ops(id TEXT PRIMARY KEY,thread TEXT,kind TEXT,state TEXT,created INTEGER DEFAULT(unixepoch())); CREATE UNIQUE INDEX IF NOT EXISTS outstanding ON ops(thread) WHERE state='uncertain'; CREATE TABLE IF NOT EXISTS native_send_ops(id TEXT PRIMARY KEY,epoch TEXT NOT NULL,text TEXT NOT NULL);")
        .map_err(|e| e.to_string())
}

fn ledger() -> Result<Connection, String> {
    let directory = base()?.join("rust-preview");
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let db = Connection::open(directory.join("operations.sqlite")).map_err(|e| e.to_string())?;
    init_ledger(&db)?;
    Ok(db)
}

fn pending(db: &Connection, thread: &str) -> Result<Option<String>, String> {
    db.query_row(
        "SELECT id FROM ops WHERE thread=? AND state='uncertain'",
        [thread],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}

/// The chats something is being done to right now. Only that holds up what is
/// asked next: an answer that never came must not close a chat for good. Each
/// operation has its own number, by which it is never done twice.
static AT_WORK: std::sync::Mutex<std::collections::BTreeSet<String>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

struct Turn(String);
impl Drop for Turn {
    fn drop(&mut self) {
        let mut all = AT_WORK.lock().unwrap_or_else(|e| e.into_inner());
        all.remove(&self.0);
    }
}

fn at_work(thread: &str) -> bool {
    let all = AT_WORK.lock().unwrap_or_else(|e| e.into_inner());
    all.contains(thread)
}

/// Waits for what is being done to this chat, but not for ever.
fn take_turn(thread: &str, patience: Duration) -> Result<Turn, String> {
    let end = std::time::Instant::now() + patience;
    loop {
        {
            let mut all = AT_WORK.lock().unwrap_or_else(|e| e.into_inner());
            if all.insert(thread.to_owned()) {
                return Ok(Turn(thread.to_owned()));
            }
        }
        if std::time::Instant::now() >= end {
            return Err("Thao tác trước đó còn đang chạy. Thử lại sau giây lát.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn receipt(db: &Connection, thread: &str, operation: &str) -> Result<Option<String>, String> {
    let row: Option<(String, String)> = db
        .query_row(
            "SELECT thread,state FROM ops WHERE id=?",
            [operation],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    match row {
        Some((owner, state)) if owner == thread => Ok(Some(state)),
        Some(_) => Err("Mã thao tác thuộc phiên khác".into()),
        None => Ok(None),
    }
}

fn fingerprint(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
#[cfg(test)]
fn existing_send(
    db: &Connection,
    thread: &str,
    operation: &str,
    epoch: &str,
    text: &str,
) -> Result<Option<String>, String> {
    existing_action(db, thread, operation, epoch, "/v1/message", text)
}

fn existing_action(
    db: &Connection,
    thread: &str,
    operation: &str,
    epoch: &str,
    kind: &str,
    payload: &str,
) -> Result<Option<String>, String> {
    let Some(state) = receipt(db, thread, operation)? else {
        return Ok(None);
    };
    let prior: Option<(String, String, String)> = db
        .query_row(
            "SELECT o.kind,n.epoch,n.text FROM ops o JOIN native_send_ops n ON n.id=o.id WHERE o.id=?",
            [operation],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if prior
        .as_ref()
        .is_none_or(|(old_kind, old_epoch, old_payload)| {
            old_kind != kind || old_epoch != epoch || old_payload != &fingerprint(payload)
        })
    {
        return Err("Mã thao tác đã dùng cho yêu cầu khác. Không gửi lại.".into());
    }
    Ok(Some(state))
}

#[cfg(test)]
fn reserve_send(
    db: &mut Connection,
    thread: &str,
    operation: &str,
    epoch: &str,
    text: &str,
) -> Result<Option<String>, String> {
    reserve_action(db, thread, operation, epoch, "/v1/message", text)
}

fn reserve_action(
    db: &mut Connection,
    thread: &str,
    operation: &str,
    epoch: &str,
    kind: &str,
    payload: &str,
) -> Result<Option<String>, String> {
    let transaction = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    if let Some(state) = existing_action(&transaction, thread, operation, epoch, kind, payload)? {
        return Ok(Some(state));
    }
    // Whoever asks for the next thing has been told that the last is not known.
    transaction
        .execute(
            "UPDATE ops SET state='inspected' WHERE thread=? AND state='uncertain'",
            [thread],
        )
        .map_err(|e| e.to_string())?;
    transaction
        .execute(
            "INSERT INTO ops(id,thread,kind,state) VALUES(?,?,?,'uncertain')",
            [operation, thread, kind],
        )
        .map_err(|_| "Còn thao tác chưa xác nhận hoặc không thể lưu biên nhận.")?;
    transaction
        .execute(
            "INSERT INTO native_send_ops(id,epoch,text) VALUES(?,?,?)",
            [operation, epoch, &fingerprint(payload)],
        )
        .map_err(|e| e.to_string())?;
    transaction.commit().map_err(|e| e.to_string())?;
    Ok(None)
}

fn receipt_reply(thread: &str, operation: &str, state: Option<&str>) -> Value {
    let mut reply = json!({"thread":thread,"operation":operation,"receipt":state});
    if let Some(state) = state.filter(|state| *state != "accepted") {
        reply["error"] = json!(if state == "rejected" {
            "Thao tác bị từ chối."
        } else {
            UNKNOWN
        });
    }
    reply
}

fn reply_state(reply: &Value, thread: &str, operation: &str) -> &'static str {
    if reply["thread_id"] != thread || reply["operation_id"] != operation {
        "uncertain"
    } else if reply["accepted"] == true || reply["state"] == "accepted" {
        "accepted"
    } else if reply["state"] == "rejected" && reply["may_have_sent"] != true {
        "rejected"
    } else {
        "uncertain"
    }
}

fn send(thread: &str, request: &Value) -> Result<Value, String> {
    valid_thread(thread)?;
    let operation = operation(request)?;
    let epoch = request["epoch"]
        .as_str()
        .filter(|epoch| !epoch.is_empty())
        .ok_or("Cần tải lại phiên")?;
    // Attachments-only messages are valid; an omitted text field is treated as
    // an empty request and the body builder still requires at least one file.
    let text = request["text"].as_str().unwrap_or("");
    let body = if let Some(files) = request.get("files") {
        // Peer callers may supply only `{name,upload,image}` references. The
        // host resolves those UUIDs to its own staged files; a caller path is
        // rejected by `host::references` before any read occurs.
        host::remote_body(&base()?, thread, &operation, text, files)?
    } else {
        if text.trim().is_empty() || text.chars().count() > 32_000 || text.contains('\0') {
            return Err("Nội dung trống hoặc vượt 32.000 ký tự.".into());
        }
        if request
            .get("images")
            .is_some_and(|value| !value.is_null() && !value.as_array().is_some_and(Vec::is_empty))
        {
            return Err("Ảnh native phải được gửi qua tệp đã ghép nối.".into());
        }
        json!({"text":text,"images":[],"resume_goal":false})
    };
    let payload = body.to_string();
    perform(thread, &operation, epoch, "/v1/message", body, &payload)
}

#[path = "composer_delivery.rs"]
mod composer_delivery;
pub use composer_delivery::send_composed;
#[path = "send_receipts.rs"]
mod send_receipts;
pub use send_receipts::message_receipt;
use send_receipts::reconcile_receipt;

fn transient_before_write(error: &str) -> bool {
    crate::claude_host::not_ready(error)
        || matches!(
            error,
            OFF | CLAUDE_OFF
                | managed_worker::UNAVAILABLE
                | UNKNOWN
                | "Relay vừa kết nối lại. Thao tác chưa gửi."
                | "Kết nối đã thay đổi. Thao tác chưa gửi."
                | "Thao tác trước đó còn đang chạy. Thử lại sau giây lát."
        )
}

fn worker_reconnecting(state: &Value) -> bool {
    state["managed_private"] == true
        && state["control"] == false
        && state["status"]["type"] == "notLoaded"
        && state["host_closed"] != true
        && matches!(
            state["owner_status"].as_str(),
            Some("starting" | "disconnected" | "degraded")
        )
}

// A positive or ambiguous result always keeps the reservation. Older worker
// hosts predate reason_code and have one exact refusal before IPC send.
fn pre_dispatch_reconnect(reply: &Value, thread: &str, op: &str, worker: bool) -> bool {
    if reply_state(reply, thread, op) != "rejected" || reply["may_have_sent"] != false {
        return false;
    }
    if reply["retry_before_dispatch"] == true && reply["accepted"] == false {
        return !worker || reply["reason_code"] == "worker_not_ready";
    }
    worker
        && reply.get("retry_before_dispatch").is_none()
        && reply.get("reason_code").is_none()
        && reply.get("accepted").is_none()
        && reply["reason"] == "Phiên làm việc chưa kết nối; tin chưa gửi."
}

fn retry_reply(thread: &str, op: &str, error: &str) -> Value {
    json!({"thread":thread,"operation":op,"retryable":true,"may_have_sent":false,"error":error})
}

fn goal(thread: &str, request: &Value) -> Result<Value, String> {
    let op = operation(request)?;
    let epoch = request["epoch"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("Cần tải lại phiên")?;
    let enabled = request["enabled"]
        .as_bool()
        .ok_or("Thiếu trạng thái mục tiêu")?;
    let before = &request["goal"];
    let valid = match before["status"].as_str() {
        Some("active") => !enabled,
        Some("paused" | "blocked" | "usageLimited" | "usage_limited") => enabled,
        _ => false,
    };
    if !valid || before["threadId"] != thread {
        return Err("Không thể đổi mục tiêu này".into());
    }
    let body =
        json!({"action":"goal_set","user_action":true,"status":if enabled{"active"}else{"paused"}});
    let payload = json!([body, before]).to_string();
    perform(
        thread,
        &op,
        epoch,
        "/v1/chat-controls/action",
        body,
        &payload,
    )
}

fn configure(thread: &str, request: &Value) -> Result<Value, String> {
    valid_thread(thread)?;
    let operation = operation(request)?;
    let epoch = request["epoch"]
        .as_str()
        .filter(|epoch| !epoch.is_empty())
        .ok_or("Cần tải lại phiên")?;
    let model = request["model"].as_str().ok_or("Thiếu model")?;
    let effort = request["effort"].as_str().ok_or("Thiếu mức suy luận")?;
    if [model, effort]
        .iter()
        .any(|value| value.trim().is_empty() || value.chars().count() > 256 || value.contains('\0'))
    {
        return Err("Chọn model và mức suy luận hợp lệ.".into());
    }
    // The official relay validates the selection against the current provider's
    // catalog. The native surface never invents models or rewrites other settings.
    let body = json!({"action":"configure","model":model,"effort":effort,"user_action":true});
    let payload = body.to_string();
    perform(
        thread,
        &operation,
        epoch,
        "/v1/chat-controls/action",
        body,
        &payload,
    )
}

/// What a session may do without asking, and what the person may change it to.
/// Null when whoever runs the session cannot change it.
fn access(thread: &str, state: &Value) -> Value {
    if state["access"].is_object() {
        return state["access"].clone();
    }
    if state["access_control"] != true {
        return Value::Null;
    }
    let now = match state["observed"].get("access") {
        Some(now) => now.clone(),
        // Only full access can be told from what Codex wrote down.
        None => crate::data::thread_access(thread)
            .filter(|(policy, sandbox)| {
                policy == "never"
                    && matches!(
                        sandbox["type"].as_str(),
                        Some("disabled" | "danger-full-access")
                    )
            })
            .map_or(Value::Null, |_| json!("full")),
    };
    json!({"now":now,"choices":[
        {"id":"ask","name":"Hỏi khi cần"},
        {"id":"review","name":"Tự xét duyệt"},
        {"id":"full","name":"Toàn quyền"}]})
}

/// Takes back a message that Claude has not read yet.
fn unsend(thread: &str, request: &Value) -> Result<Value, String> {
    let operation = operation(request)?;
    let epoch = request["epoch"]
        .as_str()
        .filter(|epoch| !epoch.is_empty())
        .ok_or("Cần tải lại phiên")?;
    let message = request["message_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("Thiếu mã tin cần rút lại")?;
    let body = json!({"action":"unsend","message_id":message,"user_action":true});
    let payload = body.to_string();
    let path = "/v1/chat-controls/action";
    perform(thread, &operation, epoch, path, body, &payload)
}

fn set_access(thread: &str, request: &Value) -> Result<Value, String> {
    let operation = operation(request)?;
    let epoch = request["epoch"]
        .as_str()
        .filter(|epoch| !epoch.is_empty())
        .ok_or("Cần tải lại phiên")?;
    let mode = request["mode"]
        .as_str()
        .filter(|mode| !mode.is_empty() && mode.len() <= 32)
        .ok_or("Thiếu chế độ quyền")?;
    let body = json!({"action":"access","mode":mode,"user_action":true});
    let payload = body.to_string();
    perform(
        thread,
        &operation,
        epoch,
        "/v1/chat-controls/action",
        body,
        &payload,
    )
}

const OLD_RELAY: &str =
    "Codex Desktop đang chạy bản cũ của phần nối. Mở lại Codex một lần rồi thử lại.";

/// A page of what a session keeps beside its words, whoever asks for it.
pub fn inspect(request: &Value) -> Value {
    let codex = |id: &&str| crate::data::claude::find(id).is_none();
    match request["thread"].as_str().filter(codex) {
        Some(id) if request["section"] == "tasks" => terminals(id).unwrap_or_else(
            |error| json!({"thread":id,"section":"tasks","rows":[],"more":false,"error":error}),
        ),
        _ => crate::data::inspector_host::page(request),
    }
}

/// Whether a Codex chat has commands running; not when that cannot be learnt.
pub fn has_terminals(thread: &str) -> bool {
    terminals(thread).is_ok_and(|said| said["rows"].as_array().is_some_and(|rows| !rows.is_empty()))
}

/// The commands a Codex chat has running, which only Codex itself knows.
fn terminals(thread: &str) -> Result<Value, String> {
    let relay = Relay::open()?;
    let state = relay.state(thread)?;
    if state["terminals"] != true {
        return Err(OLD_RELAY.into());
    }
    if state["status"]["type"] == "notLoaded" {
        // Not opened since Codex started, so nothing of it runs.
        return Ok(json!({"thread":thread,"section":"tasks","rows":[],"more":false}));
    }
    let body = json!({"epoch":relay.epoch,"thread_id":thread});
    let said = relay
        .prepare("/v1/chat-controls/terminals", body)?
        .submit()?;
    let running = said["terminals"].as_array().ok_or("Codex chưa trả lời")?;
    let rows = running.iter().map(|row| {
        let word = |key: &str| row[key].as_str().unwrap_or_default();
        let mut meta = "Đang chạy".to_owned();
        if let Some(cpu) = row["cpu"].as_f64() {
            meta += &format!(" · CPU {cpu:.0}%");
        }
        if let Some(memory) = row["rss_kb"].as_u64() {
            meta += &format!(" · {} MB", memory / 1024);
        }
        json!({"id":word("id"),"title":word("command"),"subtitle":word("cwd"),
            "meta":meta,"active":true,"failed":false,"output":""})
    });
    Ok(
        json!({"thread":thread,"section":"tasks","rows":rows.collect::<Vec<_>>(),
        "more":false,"next_cursor":null}),
    )
}

/// Renames, archives or deletes a chat, in the app it belongs to.
fn chat_change(thread: &str, request: &Value) -> Result<Value, String> {
    let operation = operation(request)?;
    let action = request["action"].as_str().unwrap_or_default();
    let mut body =
        json!({"action":action.strip_prefix("chat_").unwrap_or_default(),"user_action":true});
    if action == "chat_rename" {
        let name = request["name"].as_str().unwrap_or_default();
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() || name.chars().count() > 200 || name.contains('\0') {
            return Err("Tên cần từ 1 đến 200 ký tự".into());
        }
        body["name"] = json!(name);
    }
    let relay = Relay::of(thread)?;
    if !relay.claude && relay.state(thread)?["chat_control"] != true {
        return Err(OLD_RELAY.into());
    }
    let payload = body.to_string();
    let path = "/v1/chat-controls/action";
    let leaves = !relay.claude && action != "chat_rename";
    if leaves {
        crate::data::set_leaving(thread, true);
    }
    let mut done = perform(thread, &operation, &relay.epoch, path, body, &payload);
    if leaves {
        let unsure = matches!(&done, Ok(reply) if reply["receipt"] == "uncertain");
        if unsure {
            done = Ok(see_out(thread, &operation));
        } else if !matches!(&done, Ok(reply) if reply["receipt"] == "accepted") {
            crate::data::set_leaving(thread, false);
        }
    }
    crate::wake_list();
    done
}

/// Codex took the request and has not answered: it shuts the chat down first,
/// which can take longer than anyone waits. Its own list tells when it is done.
fn see_out(thread: &str, operation: &str) -> Value {
    for _ in 0..14 {
        if crate::data::has_left(thread) {
            if let Ok(db) = ledger() {
                let _ = db.execute(
                    "UPDATE ops SET state='accepted' WHERE id=? AND thread=? AND state='uncertain'",
                    [operation, thread],
                );
            }
            return receipt_reply(thread, operation, Some("accepted"));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    json!({"thread":thread,"operation":operation,"receipt":"uncertain","leaving":true})
}

/// Begins a chat with the person's first message. It is asked for once; a
/// lost answer is told as such and never repeated.
fn chat_new(request: &Value) -> Result<Value, String> {
    let operation = operation(request)?;
    let claude = request["claude"] == true;
    let text = request["text"].as_str().unwrap_or_default().trim();
    if text.is_empty() || text.chars().count() > 100_000 || text.contains('\0') {
        return Err("Viết tin nhắn đầu tiên trước".into());
    }
    let relay = Relay::at(claude)?;
    if !claude && relay.prepare_http("/v1/status", None)?.submit()?["chat_control"] != true {
        return Err(OLD_RELAY.into());
    }
    let folder = match request["folder"].as_str().unwrap_or_default() {
        "" => crate::chats::fresh_folder(text)?,
        folder => folder.to_owned(),
    };
    let path = std::path::Path::new(&folder);
    if !path.is_absolute() || !path.is_dir() {
        return Err("Không thấy thư mục này trên máy tính".into());
    }
    let body = json!({"action":"create","user_action":true,"cwd":folder,"text":text,
        "epoch":relay.epoch,"thread_id":operation,"operation_id":operation});
    let reply = relay
        .prepare("/v1/chat-controls/action", body)?
        .submit()
        .map_err(|_| UNSEEN)?;
    match reply_state(&reply, &operation, &operation) {
        "accepted" => {
            crate::wake_list();
            let made = reply["native"]["created"].as_str().unwrap_or_default();
            Ok(json!({"created":made.strip_prefix("local_").unwrap_or(made)}))
        }
        "rejected" if claude => Err(reply["reason"].as_str().unwrap_or(UNSEEN).into()),
        "rejected" => Err("Codex không nhận chat mới này.".into()),
        _ => Err(UNSEEN.into()),
    }
}
const UNSEEN: &str = "Chưa rõ chat đã mở chưa. Xem trong danh sách trước khi thử lại.";

fn turn_action(thread: &str, request: &Value) -> Result<Value, String> {
    valid_thread(thread)?;
    let operation = operation(request)?;
    let epoch = request["epoch"]
        .as_str()
        .filter(|epoch| !epoch.is_empty())
        .ok_or("Cần tải lại phiên")?;
    let (path, body) = match request["action"].as_str() {
        // Claude moves what runs to the background and reads what waits.
        Some("now") if crate::data::claude::find(thread).is_some() => (
            "/v1/chat-controls/action",
            json!({"action":"now","user_action":true}),
        ),
        // Codex reads it once the turn has ended.
        Some("stop" | "now") => ("/v1/interrupt", json!({})),
        Some("resume") => {
            let turn = request["turn"]
                .as_str()
                .filter(|turn| !turn.is_empty() && turn.len() <= 256 && !turn.contains('\0'))
                .ok_or("Thiếu lượt cần tiếp tục")?;
            (
                "/v1/chat-controls/action",
                json!({"action":"resume_interrupted","user_action":true,"expected_turn_id":turn}),
            )
        }
        Some("compact") => (
            "/v1/chat-controls/action",
            json!({"action":"compact","user_action":true}),
        ),
        _ => return Err("Không hỗ trợ thao tác này".into()),
    };
    let payload = body.to_string();
    perform(thread, &operation, epoch, path, body, &payload)
}

fn resume_turn(state: &Value) -> Option<&str> {
    if state["resume"]["available"] == true
        && state["resume"]["epoch"] == state["epoch"]
        && state["status"]["type"] != "active"
    {
        state["resume"]["turn_id"]
            .as_str()
            .filter(|turn| !turn.is_empty() && turn.len() <= 256 && !turn.contains('\0'))
    } else {
        None
    }
}

fn validate_turn_action(path: &str, body: &Value, fresh: &Value) -> Result<(), String> {
    let active = fresh["status"]["type"] == "active";
    if active && fresh["managed_private"] == true && body["action"] == "configure" {
        return Err("Có thể đổi model và mức suy luận khi lượt này kết thúc.".into());
    }
    let valid = if path == "/v1/interrupt" {
        active
    } else {
        match body["action"].as_str() {
            Some("resume_interrupted") => resume_turn(fresh)
                .is_some_and(|turn| body["expected_turn_id"].as_str() == Some(turn)),
            Some("compact" | "archive" | "delete") => !active,
            // Claude's plugin owns the held queue and returns already_delivered
            // if it crossed the boundary while this deliberate action travelled.
            Some("now") => true,
            _ => true,
        }
    };
    if valid {
        Ok(())
    } else {
        Err("Trạng thái đã thay đổi. Hãy kiểm tra lại.".into())
    }
}

fn perform(
    thread: &str,
    operation: &str,
    epoch: &str,
    path: &str,
    body: Value,
    payload: &str,
) -> Result<Value, String> {
    perform_inner(thread, operation, epoch, path, body, payload, false)
}

fn perform_inner(
    thread: &str,
    operation: &str,
    epoch: &str,
    path: &str,
    mut body: Value,
    payload: &str,
    require_idle: bool,
) -> Result<Value, String> {
    let mut db = ledger()?;
    if let Some(state) = existing_action(&db, thread, operation, epoch, path, payload)? {
        return Ok(receipt_reply(thread, operation, Some(&state)));
    }
    let _turn = take_turn(thread, Duration::from_secs(10))?;
    let relay = Relay::of(thread)?;
    if relay.epoch != epoch {
        return Err("Kết nối đã thay đổi. Thao tác chưa gửi.".into());
    }
    let fresh = relay.state(thread)?;
    if path == "/v1/message" && relay.worker.is_some() && worker_reconnecting(&fresh) {
        return Err(managed_worker::UNAVAILABLE.into());
    }
    if require_idle && fresh["status"]["type"] != "idle" {
        return Err("Đợi phiên rảnh".into());
    }
    validate_turn_action(path, &body, &fresh)?;
    if body["action"] == "goal_set" {
        let snapshot: Value =
            serde_json::from_str(payload).map_err(|_| "Thiếu mục tiêu ban đầu")?;
        if [
            "threadId",
            "id",
            "createdAt",
            "updatedAt",
            "objective",
            "status",
            "tokenBudget",
        ]
        .iter()
        .any(|k| fresh["goal"][*k] != snapshot[1][*k])
        {
            return Err("Mục tiêu đã thay đổi. Hãy mở lại để kiểm tra.".into());
        }
    }
    // Connect and revalidate the descriptor before reserving an operation.
    // Every failure from submit onward remains uncertain and is never retried.
    body["epoch"] = json!(epoch);
    body["thread_id"] = json!(thread);
    body["operation_id"] = json!(operation);
    let prepared = relay.prepare(path, body)?;
    if let Some(state) = reserve_action(&mut db, thread, operation, epoch, path, payload)? {
        return Ok(receipt_reply(thread, operation, Some(&state)));
    }
    let reply = match prepared.submit() {
        Ok(reply) => reply,
        Err(error) => {
            let mut reply = receipt_reply(thread, operation, Some("uncertain"));
            reply["error"] = json!(error);
            return Ok(reply);
        }
    };
    let state = reply_state(&reply, thread, operation);
    let busy_queue = require_idle && reply["reason"] == "queued_thread_active";
    let reconnect = path == "/v1/message"
        && pre_dispatch_reconnect(&reply, thread, operation, relay.worker.is_some());
    if (busy_queue || reconnect) && state == "rejected" && reply["may_have_sent"] == false {
        // Preflight explicitly rejected before a native call. Preserve the
        // operation UUID, clearing only this proven pre-dispatch reservation.
        let tx = db.transaction().map_err(|_| UNKNOWN)?;
        tx.execute("DELETE FROM native_send_ops WHERE id=?", [operation])
            .map_err(|_| UNKNOWN)?;
        tx.execute(
            "DELETE FROM ops WHERE id=? AND thread=? AND state='uncertain'",
            [operation, thread],
        )
        .map_err(|_| UNKNOWN)?;
        tx.commit().map_err(|_| UNKNOWN)?;
        if reconnect {
            return Ok(retry_reply(
                thread,
                operation,
                if relay.worker.is_some() {
                    managed_worker::UNAVAILABLE
                } else if relay.claude {
                    CLAUDE_OFF
                } else {
                    OFF
                },
            ));
        }
        return Err("Đợi phiên rảnh".into());
    }
    db.execute(
        "UPDATE ops SET state=? WHERE id=? AND thread=? AND state='uncertain'",
        [state, operation, thread],
    )
    .map_err(|_| UNKNOWN)?;
    let mut settled = receipt_reply(thread, operation, Some(state));
    if relay.claude && reply["native"].is_object() {
        settled["native"] = reply["native"].clone();
    }
    if (relay.claude || relay.worker.is_some())
        && state == "rejected"
        && reply["reason"].is_string()
    {
        settled["error"] = reply["reason"].clone();
    }
    // Claude Desktop has put a question of its own to the person.
    if relay.claude && reply["native"]["asking"] == true {
        settled["asking"] = json!(true);
    }
    Ok(settled)
}

/// Where in its file the record with the pictures or files of a row begins.
fn media_place(who: &str, kind: &str, label: &str) -> Option<u64> {
    let (field, count) = match (who, kind) {
        ("Bạn", "") => ("source_pos", "files"),
        ("Codex", "action") => ("image_pos", "images"),
        _ => return None,
    };
    let label: Value = serde_json::from_str(label).ok()?;
    let any = label["images"].as_u64() > Some(0)
        || label[count]
            .as_array()
            .is_some_and(|files| !files.is_empty());
    label[field].as_u64().filter(|_| any)
}

fn history_row(pos: usize, who: &str, text: &str, kind: &str, label: &str) -> Value {
    let mut row = json!({"pos":pos,"who":who,"text":text,"images":0,"files":[]});
    // The number of a row changes with how a history is read. What a phone keeps
    // of a picture has to be known by the place of its record, which never does.
    if let Some(at) = media_place(who, kind, label) {
        row["media_at"] = json!(at);
    }
    if matches!(kind, "communication" | "communication_update") {
        if let Ok(metadata) = serde_json::from_str::<Value>(label) {
            row["communication"] = metadata;
            row["communication_update"] = json!(kind == "communication_update");
        }
        return row;
    }
    if kind == "action" {
        // Export only the public action schema, never the serialized label or
        // extra internal fields that may have been added to it.
        let action: Value = serde_json::from_str(label).unwrap_or(Value::Null);
        for (wire, field) in [
            ("tool", "kind"),
            ("status", "status"),
            ("detail", "detail"),
            ("at", "at"),
            ("call_id", "id"),
        ] {
            row[wire] = json!(action[field].as_str().unwrap_or_default());
        }
        if let Some(brief) = action["brief"].as_str() {
            row["brief"] = json!(brief);
        }
        // The row can be opened; `pos` is all a phone needs to ask for it.
        if action["call_pos"].is_u64() {
            row["inspect"] = json!(true);
        }
        // Not `images`: installed clients draw that one as a user attachment.
        if let Some(shots) = action["images"].as_u64().filter(|n| *n > 0) {
            row["shots"] = json!(shots);
        }
        row["seconds"] = action["seconds"]
            .as_f64()
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
            .map_or(Value::Null, |seconds| json!(seconds));
    } else if kind.is_empty() {
        if let Ok(metadata) = serde_json::from_str::<Value>(label) {
            if let Some(at) = metadata["at"].as_str() {
                row["at"] = json!(crate::display::time_label(at));
                if who == "Bạn" {
                    row["history_at"] = json!(at);
                    row["history_source"] = json!(metadata["source_pos"].as_u64());
                    if let Some(id) = metadata["message_id"]
                        .as_str()
                        .filter(|s| uuid::Uuid::parse_str(s).is_ok())
                    {
                        row["history_id"] = json!(id);
                    }
                }
            }
            row["images"] = json!(metadata["images"].as_u64().unwrap_or(0));
            if metadata["files"].is_array() {
                row["files"] = metadata["files"].clone();
            }
        }
    } else {
        row["media_kind"] = json!(kind);
        row["media_label"] = json!(label);
    }
    row
}

/// Search the exact validated desktop conversation, using its parsed cache.
pub fn search_history(request: &Value) -> Value {
    history_search_host::search(request)
}

// Compact metrics retain evidence for every row whose activity or unread
// badge can need reconciliation. Legacy callers still receive the full map.
// Keep collection lazy: excluded rows must not lock the evidence cache.
fn metrics_read_revisions(
    rows: &[crate::Session],
    compact: bool,
    mut evidence: impl FnMut(&str) -> Value,
) -> serde_json::Map<String, Value> {
    rows.iter()
        .filter(|row| !compact || row.unread || row.active || row.pending)
        .map(|row| (row.id.to_string(), evidence(row.id.as_str())))
        .collect()
}

pub fn answer(request: &Value) -> Value {
    match request.get("action").and_then(Value::as_str) {
        // Reached only after PeerLink authenticates the stream. Probe the
        // transport without quota, inventory, relay or filesystem collection.
        Some("probe") => json!({"ok":true}),
        Some("context") => {
            let Some(id) = request["thread"]
                .as_str()
                .filter(|id| valid_thread(id).is_ok())
            else {
                return json!({"thread":request["thread"],"context":null,"error":"Thiếu phiên hợp lệ"});
            };
            // A native token notification can precede its saved JSONL record.
            // Do not replace a live context snapshot with an empty tail read.
            let state = Relay::of(id)
                .and_then(|relay| relay.state(id))
                .unwrap_or(Value::Null);
            let (context, facts) = crate::context_host::seen(id, &state, &access(id, &state));
            json!({"thread":id,"context":context,"facts":facts})
        }
        Some("changes") => crate::changes::wait(request),
        Some("search_history") => search_history(request),
        Some("session_inspector") => inspect(request),
        Some("apk_chunk") => {
            apk_host::dispatch(request).unwrap_or_else(|error| json!({"error":error}))
        }
        Some("action_detail") => crate::data::action_detail::dispatch(request)
            .unwrap_or_else(|error| json!({"error":error})),
        Some("photo" | "video") => {
            media_host::dispatch(request).unwrap_or_else(|error| json!({"error":error}))
        }
        Some("notice_preview") => {
            let (Some(id), Some(question), Some(epoch)) = (
                request["thread"].as_str(),
                request["question"].as_bool(),
                request["epoch"].as_i64(),
            ) else {
                return json!({"error":"Thiếu phiên hợp lệ"});
            };
            if valid_thread(id).is_err() || epoch <= 0 {
                return json!({"error":"Thiếu phiên hợp lệ"});
            }
            let body = crate::native_notify::foreground_preview(id, question, epoch);
            let cut = !question && body.is_none() && crate::native_notify::cut_short(id);
            json!({"thread":id,"question":question,"epoch":epoch,"body":body,"cut":cut})
        }
        Some("notices") => crate::mobile_notices::poll(request["cursor"].as_str().unwrap_or(""))
            .unwrap_or_else(|error| json!({"error":error})),
        Some(
            "state" | "models" | "send" | "stop" | "now" | "resume" | "compact" | "configure"
            | "access" | "unsend" | "goal" | "receipt" | "upload" | "upload_status" | "chat_rename"
            | "chat_archive" | "chat_delete",
        ) => {
            let result = (|| -> Result<Value, String> {
                let id = request["thread"].as_str().ok_or("Thiếu phiên")?;
                valid_thread(id)?;
                match request["action"].as_str().unwrap_or_default() {
                    "state" => {
                        let state = Relay::of(id)?.state(id)?;
                        let pending = if at_work(id) {
                            pending(&ledger()?, id)?
                        } else {
                            None
                        };
                        let context = crate::context_host::read(id, &state);
                        Ok(
                            json!({"thread":id,"epoch":state["epoch"],"status":state["status"]["type"],
                            "managed_private":state["managed_private"] == true,
                            "model":state["model"],"effort":state["effort"],"goal":state["goal"],"resume_turn":resume_turn(&state),"pending":pending,"context":context,"access":access(id, &state),"held_messages":state["held_messages"]}),
                        )
                    }
                    "send" => send(id, request),
                    "stop" | "now" | "resume" | "compact" => turn_action(id, request),
                    "upload" => host::upload(&base()?, id, request),
                    "upload_status" => host::upload_status(&base()?, id, request),
                    "models" => {
                        let models = Relay::of(id)?.read(id, true)?;
                        Ok(json!({"thread":id,"epoch":models["epoch"],"models":models["models"]}))
                    }
                    "configure" => configure(id, request),
                    "access" => set_access(id, request),
                    "unsend" => unsend(id, request),
                    "chat_rename" | "chat_archive" | "chat_delete" => chat_change(id, request),
                    "goal" => goal(id, request),
                    "receipt" => {
                        let operation = operation(request)?;
                        let state = message_receipt(id, &operation)?;
                        Ok(receipt_reply(id, &operation, state.as_deref()))
                    }
                    _ => unreachable!(),
                }
            })();
            result.unwrap_or_else(|error| {
                let mut reply = json!({"thread":request["thread"],"operation":request["operation"],"error":error});
                if request["action"] == "state" && transient_before_write(&error) {
                    reply["retryable"] = json!(true);
                } else if request["action"] == "send"
                    && let (Some(thread),Ok(op)) = (request["thread"].as_str(),operation(request))
                    && let Ok(db) = ledger()
                    && matches!(receipt(&db,thread,&op),Ok(None))
                {
                    // All writes require a durable reservation. Only absence
                    // after this completed handler proves a pre-write failure.
                    reply["may_have_sent"] = json!(false);
                    reply["retryable"] = json!(transient_before_write(&error));
                }
                reply
            })
        }
        Some("questions" | "answer" | "question_answer") => {
            question_host::dispatch(request).unwrap_or_else(|e| json!({"error":e}))
        }
        Some("mark_read") => {
            let Some(id) = request["thread"].as_str() else {
                return json!({"ok":false});
            };
            json!({"thread":id,"ok":crate::read_state::acknowledge(id,&request["read_revision"])})
        }
        Some("list") => {
            let rows = crate::actual_sessions();
            let chats = rows
                .iter()
                .map(|r| {
                    json!({"id":r.id.as_str(),"name":r.title.as_str(),"task":r.task.as_str(),
             "updated":r.updated.as_str(),"updated_epoch":r.updated_epoch,"since":r.since,
             "read_revision":crate::read_state::cached_evidence(r.id.as_str()),"unread":r.unread,
             "active":r.active,"pending":r.pending,"kind":r.kind.as_str(),"app_owner":crate::avatar::app_owner(&r.kind),"failure":r.failure.as_str(),"retry":r.retry.as_str(),"compacting":r.compacting,"control":r.control,"reconnecting":r.reconnecting})
                })
                .collect::<Vec<_>>();
            crate::list_delta::reply(chats, request)
        }
        Some("history") => {
            let Some(id) = request.get("thread").and_then(Value::as_str) else {
                return json!({"error":"Thiếu phiên"});
            };
            if let Some(preview) = remote_history::quick_tail(id, request) {
                return preview;
            }
            // The revision and the rows are of one file: positions mean nothing in another.
            let read = remote_history::source(id).and_then(|path| {
                let revision = crate::read_state::evidence_of(id, &path);
                Ok((revision, remote_history::rows_of(id, &path)?))
            });
            let Ok((revision, all)) = read else {
                // A transient read error must not become an empty final page.
                return json!({"thread":id,"error":"Không đọc được lịch sử phiên"});
            };
            let compacting = crate::data::session_compacting(id);
            let (active, since) = crate::history_turn(id);
            let session = json!({"id":id,"compacting":compacting,"read_revision":revision});
            if let Some(after) = request["after"].as_u64() {
                let watch = match request.get("watch") {
                    None => Vec::new(),
                    Some(Value::Array(ids))
                        if ids.len() <= 32
                            && ids
                                .iter()
                                .all(|id| id.as_str().is_some_and(|id| !id.is_empty())) =>
                    {
                        ids.iter().filter_map(Value::as_str).collect::<Vec<_>>()
                    }
                    Some(_) => return json!({"thread":id,"error":"watch cần tối đa 32 mã call"}),
                };
                let start = usize::try_from(after)
                    .unwrap_or(usize::MAX)
                    .saturating_add(1)
                    .min(all.len());
                let limit = request["limit"].as_u64().unwrap_or(32).clamp(1, 500) as usize;
                let mut rows = Vec::new();
                let mut bytes = 0;
                for (pos, (who, text, kind, label)) in
                    all.iter().enumerate().skip(start).take(limit)
                {
                    bytes += text.len() + label.len();
                    if bytes > 1_000_000 && !rows.is_empty() {
                        break;
                    }
                    rows.push(history_row(pos, who, text, kind, label));
                }
                let mut updates = Vec::new();
                let mut seen = std::collections::HashSet::new();
                for (pos, (who, text, kind, label)) in all[..start].iter().enumerate().rev() {
                    if watch.is_empty() {
                        break;
                    }
                    if kind != "action" {
                        continue;
                    }
                    let row = history_row(pos, who, text, kind, label);
                    let call = row["call_id"].as_str().unwrap_or_default();
                    if watch.contains(&call) && seen.insert(call.to_owned()) {
                        updates.push(row);
                    }
                    if seen.len() == watch.len() {
                        break;
                    }
                }
                updates.reverse();
                return json!({"thread":id,"session":session,"compacting":compacting,"active":active,"since":since,"more":start+rows.len()<all.len(),"messages":rows,"updates":updates});
            }
            let end = request["before"]
                .as_u64()
                .map(|n| n as usize)
                .unwrap_or(all.len())
                .min(all.len());
            let count = request["limit"].as_u64().unwrap_or(40).clamp(1, 500) as usize;
            let mut start = end.saturating_sub(count);
            let mut budget = 0;
            for i in (start..end).rev() {
                budget += all[i].1.len() + all[i].3.len();
                if budget > 1_000_000 && i + 1 < end {
                    start = i + 1;
                    break;
                }
            }
            let rows = all[start..end]
                .iter()
                .enumerate()
                .map(|(n, (who, text, kind, label))| history_row(start + n, who, text, kind, label))
                .collect::<Vec<_>>();
            json!({"thread":id,"session":session,"compacting":compacting,"active":active,"since":since,"messages":rows,"more":start>0})
        }
        Some("accounts") if request.get("account").is_some() => {
            crate::data::request_page(request).unwrap_or_else(|e| json!({"error":e}))
        }
        Some("accounts") => crate::data::account_reply(),
        Some("claude_accounts") => crate::claude_accounts::reply(),
        Some("chat_places") => crate::chats::places(),
        Some("chat_new") => chat_new(request).unwrap_or_else(|e| json!({"error":e})),
        Some("avatars") => crate::avatar::share::reply(request),
        Some("avatar_set") => {
            let kept = crate::avatar::share::accept(request);
            if kept["ok"] == true {
                let _ = slint::invoke_from_event_loop(crate::avatar::reread);
            }
            kept
        }
        Some("addons") => crate::addons::reply(),
        Some("addon_use") => crate::addons::press(request),
        Some("claude_switch") => {
            crate::claude_accounts::switch(request["account"].as_str().unwrap_or_default())
        }
        Some("overview") if request["page"] == "statistics" => crate::data::statistics(request)
            .unwrap_or_else(|_| json!({"error":"Không đọc được thống kê"})),
        Some("metrics") => {
            let quota = crate::data::quota_values();
            let claude = crate::data::claude_quota().map(|left| {
                json!({"hours":left.hours,"week":left.week,"speed":left.speed,"auth":left.auth})
            });
            let rows = crate::actual_sessions();
            let active: Vec<_> = rows.iter().filter(|r| r.active).collect();
            let computer = std::env::var("COMPUTERNAME")
                .ok()
                .or_else(|| {
                    #[cfg(target_os = "macos")]
                    {
                        static NAME: std::sync::OnceLock<Option<String>> =
                            std::sync::OnceLock::new();
                        return NAME
                            .get_or_init(|| {
                                std::process::Command::new("/usr/sbin/scutil")
                                    .args(["--get", "ComputerName"])
                                    .output()
                                    .ok()
                                    .filter(|o| o.status.success())
                                    .and_then(|o| String::from_utf8(o.stdout).ok())
                            })
                            .clone();
                    }
                    #[cfg(not(target_os = "macos"))]
                    None
                })
                .unwrap_or_default();
            json!({"computer":computer.trim(),"avatars":crate::avatar::share::kept_mark(),"hours":quota.hours,"week":quota.week,"speed":quota.speed,"auth":quota.auth,"claude":claude,
              "reported_hours":quota.reported_hours,"hours_partial":quota.hours_partial,"week_partial":quota.week_partial,
              "auth_partial":quota.auth_partial,"depletion_partial":quota.depletion_partial,
              "attention_titles":rows.iter().filter(|r|r.pending || r.behind || (r.unread && !r.active)).map(|r|(r.id.to_string(),json!(r.title.as_str()))).collect::<serde_json::Map<String,Value>>(),
              "unread_ids":rows.iter().filter(|r|r.unread).map(|r|r.id.as_str()).collect::<Vec<_>>(),
              "read_revisions":metrics_read_revisions(&rows, request["compact"] == true, crate::read_state::cached_evidence),
              "retries":rows.iter().filter(|r|!r.retry.is_empty()).map(|r|(r.id.to_string(),json!(r.retry.as_str()))).collect::<serde_json::Map<String,Value>>(),
              "failures":rows.iter().filter(|r|!r.failure.is_empty()).map(|r|(r.id.to_string(),json!(r.failure.as_str()))).collect::<serde_json::Map<String,Value>>(),
              "pending_ids":rows.iter().filter(|r|r.pending).map(|r|r.id.as_str()).collect::<Vec<_>>(),
              "claude_ids":rows.iter().filter(|r|(r.active || r.behind || r.pending || r.unread) && r.kind.starts_with("Claude")).map(|r|r.id.as_str()).collect::<Vec<_>>(),
              "claude_control":rows.iter().filter(|r|matches!(r.kind.as_str(), "Claude" | "Claude CLI"))
                  .map(|r|(r.id.to_string(),json!(if r.control { "ready" } else if r.reconnecting { "reconnecting" } else { "readonly" }))).collect::<serde_json::Map<String,Value>>(),
              "active_ids":active.iter().map(|r|r.id.as_str()).collect::<Vec<_>>(),
              "behind_ids":rows.iter().filter(|r|r.behind).map(|r|r.id.as_str()).collect::<Vec<_>>(),
              "compacting_ids":rows.iter().filter(|r|r.compacting).map(|r|r.id.as_str()).collect::<Vec<_>>(),
              "active":active.iter().map(|r|r.title.as_str()).collect::<Vec<_>>(),
              "active_since":active.iter().filter(|r|r.since>0).map(|r|(r.id.to_string(),json!(r.since))).collect::<serde_json::Map<String,Value>>(),
              "active_source":"rollout_lifecycle"})
        }
        _ => json!({"error":"Thao tác native chưa được hỗ trợ"}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const THREAD: &str = "00000000-0000-7000-8000-000000000001";
    const OTHER_THREAD: &str = "00000000-0000-7000-8000-000000000002";
    const OP: &str = "00000000-0000-4000-8000-000000000003";
    const SECOND_OP: &str = "00000000-0000-4000-8000-000000000004";

    #[test]
    fn async_notice_reaches_mobile_as_chat_text_not_an_action() {
        let row = history_row(
            2,
            "Codex",
            "Tệp đã lưu\nĐã kiểm tra",
            "",
            r#"{"at":"2026-12-31T04:27:04.518Z","message_id":"call_notice","source_pos":58}"#,
        );
        assert!(row.get("tool").is_none() && row.get("call_id").is_none());
        let msg = crate::display::message(crate::display::wire(&row).unwrap());
        assert_eq!(msg.author.as_str(), "Codex");
        assert_eq!(msg.body.as_str(), "Tệp đã lưu\nĐã kiểm tra");
        assert!(msg.media_kind.is_empty());
    }

    #[test]
    fn a_compaction_is_known_only_from_a_living_relay_that_tells() {
        let told = |v: Value| shortening(&v).into_iter().collect::<Vec<_>>();
        assert_eq!(
            told(json!({"alive":true,"compacting":[THREAD,"not a thread",3]})),
            [THREAD]
        );
        assert!(told(json!({"alive":false,"compacting":[THREAD]})).is_empty());
        assert!(told(json!({"alive":true})).is_empty());
        assert!(told(Value::Null).is_empty());
    }

    #[test]
    fn probe_does_not_need_inventory_or_thread_context() {
        assert_eq!(answer(&json!({"action":"probe"})), json!({"ok":true}));
        assert_eq!(
            answer(&json!({"action":"probe","thread":"invalid","compact":true})),
            json!({"ok":true})
        );
    }

    #[test]
    fn compact_metrics_revisions_keep_unread_active_and_pending_only() {
        let rows = [
            crate::Session {
                id: "idle".into(),
                ..Default::default()
            },
            crate::Session {
                id: "unread".into(),
                unread: true,
                ..Default::default()
            },
            crate::Session {
                id: "active".into(),
                active: true,
                ..Default::default()
            },
            crate::Session {
                id: "pending".into(),
                pending: true,
                ..Default::default()
            },
            crate::Session {
                id: "all".into(),
                unread: true,
                active: true,
                pending: true,
                ..Default::default()
            },
            crate::Session {
                id: "failed-idle".into(),
                failure: "Lỗi kết nối".into(),
                ..Default::default()
            },
        ];
        let mut fetched = Vec::new();
        let compact = metrics_read_revisions(&rows, true, |id| {
            fetched.push(id.to_owned());
            json!({"generation":"fixture","position":id.len()})
        });
        assert_eq!(fetched, ["unread", "active", "pending", "all"]);
        assert_eq!(compact.len(), 4);
        assert!(!compact.contains_key("idle"));
        assert!(!compact.contains_key("failed-idle"));
        let legacy = metrics_read_revisions(
            &rows,
            false,
            |id| json!({"generation":"fixture","position":id.len()}),
        );
        assert_eq!(legacy.len(), rows.len());
        for (id, revision) in compact {
            assert_eq!(Some(&revision), legacy.get(&id));
        }
        assert!(legacy.contains_key("idle") && legacy.contains_key("failed-idle"));
        assert!(metrics_read_revisions(&[], true, |_| panic!("no evidence expected")).is_empty());
    }

    fn database() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        init_ledger(&db).unwrap();
        db
    }

    #[test]
    fn invalid_requests_are_rejected_before_io() {
        assert!(
            answer(&json!({"action":"unexpected"}))
                .get("error")
                .is_some()
        );
        assert!(answer(&json!({"action":"send"})).get("error").is_some());
        assert!(
            answer(&json!({"action":"state","thread":"wrong"}))
                .get("error")
                .is_some()
        );
        assert!(valid_thread(THREAD).is_ok());
        assert_eq!(
            operation(&json!({"operation":OP.to_ascii_uppercase()})).unwrap(),
            OP
        );
        assert!(operation(&json!({"operation":THREAD})).is_err());
        assert!(operation(&json!({"operation":"not-an-operation"})).is_err());
        assert!(send(THREAD, &json!({"operation":OP,"epoch":"e","text":" "})).is_err());
        assert!(
            send(
                THREAD,
                &json!({"operation":OP,"epoch":"e","text":"hi","files":[{"path":"x"}]})
            )
            .is_err()
        );
    }

    #[test]
    fn turn_controls_require_fresh_status_and_exact_resumable_turn() {
        let mut state = json!({
            "epoch":"current", "status":{"type":"idle"},
            "resume":{"available":true,"epoch":"current","turn_id":"turn-1"}
        });
        let resume = json!({"action":"resume_interrupted","expected_turn_id":"turn-1"});
        let controls = "/v1/chat-controls/action";
        assert_eq!(resume_turn(&state), Some("turn-1"));
        assert!(validate_turn_action(controls, &resume, &state).is_ok());
        assert!(validate_turn_action(controls, &json!({"action":"compact"}), &state).is_ok());
        assert!(validate_turn_action("/v1/interrupt", &json!({}), &state).is_err());
        state["resume"]["turn_id"] = json!("turn-2");
        assert!(validate_turn_action(controls, &resume, &state).is_err());
        state["resume"]["epoch"] = json!("old");
        assert!(resume_turn(&state).is_none());
        state["resume"]["epoch"] = json!("current");
        state["status"]["type"] = json!("active");
        assert!(resume_turn(&state).is_none());
        assert!(validate_turn_action(controls, &resume, &state).is_err());
        assert!(validate_turn_action(controls, &json!({"action":"compact"}), &state).is_err());
        assert!(validate_turn_action("/v1/interrupt", &json!({}), &state).is_ok());
        for action in ["stop", "resume", "compact"] {
            assert!(turn_action(THREAD, &json!({"action":action,"operation":OP})).is_err());
        }
    }

    #[test]
    fn turn_action_ledger_does_not_replay_or_rebind_operations() {
        let mut db = database();
        let path = "/v1/chat-controls/action";
        let payload =
            r#"{"action":"resume_interrupted","user_action":true,"expected_turn_id":"turn-1"}"#;
        assert!(
            reserve_action(&mut db, THREAD, OP, "epoch", path, payload)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            existing_action(&db, THREAD, OP, "epoch", path, payload)
                .unwrap()
                .as_deref(),
            Some("uncertain")
        );
        assert!(existing_action(&db, THREAD, OP, "epoch", "/v1/interrupt", payload).is_err());
        assert!(existing_action(&db, THREAD, OP, "epoch", path, "different-turn").is_err());
        // To ask once more is another operation; the first is still not repeated.
        assert!(
            reserve_action(&mut db, THREAD, SECOND_OP, "epoch", path, payload)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            reserve_action(&mut db, THREAD, OP, "epoch", path, payload)
                .unwrap()
                .as_deref(),
            Some("inspected")
        );
    }

    #[test]
    fn only_complete_correctly_bound_responses_settle_operations() {
        let payload = json!({"epoch":"current","accepted":true}).to_string();
        let response = format!(
            "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        );
        assert!(decode_response(response.as_bytes(), "current").is_ok());
        assert!(decode_response(response.as_bytes(), "old").is_err());
        let partial = format!(
            "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len() + 1
        );
        assert!(decode_response(partial.as_bytes(), "current").is_err());
        let duplicate = format!(
            "HTTP/1.0 200 OK\r\nContent-Length: {}\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len(),
            payload.len()
        );
        assert!(decode_response(duplicate.as_bytes(), "current").is_err());
        let chunked = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{payload}");
        assert!(decode_response(chunked.as_bytes(), "current").is_err());
        let reply = json!({"thread_id":THREAD,"operation_id":OP,"accepted":true});
        assert_eq!(reply_state(&reply, THREAD, OP), "accepted");
        assert_eq!(reply_state(&reply, OTHER_THREAD, OP), "uncertain");
        assert_eq!(reply_state(&reply, THREAD, SECOND_OP), "uncertain");
        let rejected =
            json!({"thread_id":THREAD,"operation_id":OP,"state":"rejected","may_have_sent":false});
        assert_eq!(reply_state(&rejected, THREAD, OP), "rejected");
        let maybe_sent =
            json!({"thread_id":THREAD,"operation_id":OP,"state":"rejected","may_have_sent":true});
        assert_eq!(reply_state(&maybe_sent, THREAD, OP), "uncertain");
    }

    #[test]
    fn private_worker_reconnect_is_not_a_terminal_refusal_or_an_ipc_replay() {
        let mut state =
            json!({"managed_private":true,"control":false,"status":{"type":"notLoaded"}});
        for status in ["starting", "degraded", "disconnected", "closed", "unknown"] {
            state["owner_status"] = json!(status);
            assert_eq!(
                worker_reconnecting(&state),
                !matches!(status, "closed" | "unknown")
            );
        }
        state["owner_status"] = json!("disconnected");
        state["host_closed"] = json!(true);
        assert!(!worker_reconnecting(&state));
        let mut reply = json!({"thread_id":THREAD, "operation_id":OP, "state":"rejected",
            "may_have_sent":false,"reason":"Phiên làm việc chưa kết nối; tin chưa gửi."});
        assert!(pre_dispatch_reconnect(&reply, THREAD, OP, true));
        assert!(!pre_dispatch_reconnect(&reply, THREAD, OP, false));
        reply["reason"] = json!("Phiên đang dùng bản cũ chưa hỗ trợ ảnh. Tin chưa gửi.");
        assert!(!pre_dispatch_reconnect(&reply, THREAD, OP, true));
        reply["reason_code"] = json!("worker_not_ready");
        reply["retry_before_dispatch"] = json!(true);
        reply["accepted"] = json!(false);
        assert!(pre_dispatch_reconnect(&reply, THREAD, OP, true));
        assert!(!pre_dispatch_reconnect(&reply, THREAD, SECOND_OP, true));
        assert!(!pre_dispatch_reconnect(&reply, OTHER_THREAD, OP, true));
        for (key, value) in [
            ("accepted", json!(true)),
            ("may_have_sent", json!(true)),
            ("may_have_sent", Value::Null),
            ("reason_code", json!("worker_closed")),
            ("retry_before_dispatch", json!(false)),
            ("state", json!("uncertain")),
        ] {
            let mut bad = reply.clone();
            bad[key] = value;
            assert!(!pre_dispatch_reconnect(&bad, THREAD, OP, true), "{key}");
        }
    }

    #[test]
    fn durable_dedup_and_legacy_uncertainty_prevent_resending() {
        let mut db = database();
        assert_eq!(
            reserve_send(&mut db, THREAD, OP, "epoch", "hello").unwrap(),
            None
        );
        assert_eq!(pending(&db, THREAD).unwrap().as_deref(), Some(OP));
        assert_eq!(
            reserve_send(&mut db, THREAD, OP, "epoch", "hello")
                .unwrap()
                .as_deref(),
            Some("uncertain")
        );
        assert!(existing_send(&db, THREAD, OP, "other-epoch", "hello").is_err());
        assert!(existing_send(&db, THREAD, OP, "epoch", "other-text").is_err());
        assert!(receipt(&db, OTHER_THREAD, OP).is_err());
        db.execute("UPDATE ops SET state='accepted' WHERE id=?", [OP])
            .unwrap();
        assert_eq!(
            reserve_send(&mut db, THREAD, OP, "epoch", "hello")
                .unwrap()
                .as_deref(),
            Some("accepted")
        );
        assert!(pending(&db, THREAD).unwrap().is_none());
        assert_eq!(
            db.query_row("SELECT count(*) FROM ops", [], |row| row.get::<_, u64>(0))
                .unwrap(),
            1
        );
        // An outstanding operation from the legacy UI has the same protection.
        let mut db = database();
        db.execute(
            "INSERT INTO ops(id,thread,kind,state) VALUES(?,?,?,'uncertain')",
            [OP, THREAD, "/v1/message"],
        )
        .unwrap();
        assert!(existing_send(&db, THREAD, OP, "epoch", "hello").is_err());
    }

    #[test]
    fn an_answer_that_never_came_closes_no_chat_and_is_not_done_again() {
        let mut db = database();
        let mut reserve = |op| reserve_send(&mut db, THREAD, op, "epoch", "hello").unwrap();
        assert_eq!(reserve(OP), None);
        assert_eq!(reserve(SECOND_OP), None);
        // The first stays what it was: known, and never sent once more.
        assert_eq!(reserve(OP).as_deref(), Some("inspected"));
        assert_eq!(pending(&db, THREAD).unwrap().as_deref(), Some(SECOND_OP));
        assert!(receipt_reply(THREAD, OP, Some("inspected"))["error"].is_string());
    }

    #[test]
    fn what_is_asked_of_one_chat_at_once_is_done_in_turn() {
        let first = take_turn("in-turn", Duration::ZERO).unwrap();
        assert!(at_work("in-turn"));
        assert!(take_turn("in-turn", Duration::ZERO).is_err());
        drop(take_turn("in-turn-other", Duration::ZERO).unwrap());
        let next = std::thread::spawn(|| take_turn("in-turn", Duration::from_secs(5)).is_ok());
        std::thread::sleep(Duration::from_millis(120));
        drop(first);
        assert!(next.join().unwrap());
        assert!(!at_work("in-turn"));
    }
}
