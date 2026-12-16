use crate::history::Res;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    path::PathBuf,
    time::Duration,
};
use uuid::Uuid;

const OFF: &str = "Chưa kết nối được với Codex Desktop";
const UNKNOWN: &str = "Chưa rõ kết quả. Kiểm tra trong Codex trước khi thử lại.";
pub(crate) fn base() -> Res<PathBuf> {
    if std::env::args().any(|a| matches!(a.as_str(), "--smoke" | "--sync-fixture")) {
        return Ok(PathBuf::from(
            std::env::var_os("COCKDEX_TEST_HOME").ok_or(OFF)?,
        ));
    }
    Ok(PathBuf::from(std::env::home_dir().ok_or(OFF)?).join(".cockdex"))
}
pub(crate) struct Prepared {
    socket: TcpStream,
    request: Vec<u8>,
    epoch: String,
}
pub(crate) struct Client {
    port: u16,
    token: String,
    pub(crate) epoch: String,
}
impl Client {
    pub(crate) fn open() -> Res<Self> {
        let path = base()?.join("desktop-relay/active.json");
        let m = fs::symlink_metadata(&path).map_err(|_| OFF)?;
        if !m.is_file() || m.len() > 8192 {
            return Err(OFF.into());
        }
        let v: Value =
            serde_json::from_slice(&fs::read(path).map_err(|_| OFF)?).map_err(|_| OFF)?;
        let port = v["url"]
            .as_str()
            .and_then(|url| url.strip_prefix("http://127.0.0.1:"))
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|p| *p != 0)
            .ok_or(OFF)?;
        let token = v["token"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or(OFF)?;
        let epoch = v["epoch"].as_str().filter(|s| !s.is_empty()).ok_or(OFF)?;
        if v["schemaVersion"] != 1 {
            return Err(OFF.into());
        }
        Ok(Self {
            port,
            token: token.into(),
            epoch: epoch.into(),
        })
    }
    pub(crate) fn call(&self, path: &str, body: Option<Value>) -> Res<Value> {
        self.prepare(path, body)?.submit()
    }
    // Establish the loopback connection before reserving an operation. A failed
    // connect cannot have delivered a byte and must never strand the chat.
    pub(crate) fn prepare(&self, path: &str, body: Option<Value>) -> Res<Prepared> {
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let socket = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).map_err(|_| OFF)?;
        socket
            .set_read_timeout(Some(Duration::from_secs(if body.is_some() {
                16
            } else {
                3
            })))
            .map_err(|_| OFF)?;
        socket
            .set_write_timeout(Some(Duration::from_secs(3)))
            .map_err(|_| OFF)?;
        let current = Self::open()?;
        if current.epoch != self.epoch || current.port != self.port || current.token != self.token {
            return Err("Relay vừa kết nối lại. Thao tác chưa gửi.".into());
        }
        let method = if body.is_some() { "POST" } else { "GET" };
        let data = body.map(|b| b.to_string()).unwrap_or_default();
        let request = format!("{method} {path} HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nX-Relay-CSRF: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",self.port,self.token,self.token,data.len()).into_bytes();
        Ok(Prepared {
            socket,
            request,
            epoch: self.epoch.clone(),
        })
    }
}
impl Prepared {
    pub(crate) fn submit(self) -> Res<Value> {
        let mut s = self.socket;
        s.write_all(&self.request).map_err(|_| UNKNOWN)?;
        let mut buf = Vec::new();
        s.take(2_100_001)
            .read_to_end(&mut buf)
            .map_err(|_| UNKNOWN)?;
        if buf.len() > 2_100_000 {
            return Err(UNKNOWN.into());
        }
        let raw = std::str::from_utf8(&buf).map_err(|_| UNKNOWN)?;
        let (head, payload) = raw.split_once("\r\n\r\n").ok_or(UNKNOWN)?;
        // A partial body can itself be valid JSON. Never settle an operation
        // based on that prefix, or on a response with ambiguous framing.
        let mut lines = head.lines();
        let mut first = lines.next().ok_or(UNKNOWN)?.split_whitespace();
        if !matches!(first.next(), Some("HTTP/1.0" | "HTTP/1.1")) {
            return Err(UNKNOWN.into());
        }
        let status = first.next().ok_or(UNKNOWN)?;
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
        if length.is_some_and(|size| size != payload.len()) {
            return Err(UNKNOWN.into());
        }
        if status != "200" {
            return Err(if matches!(status, "400" | "401" | "403" | "413") {
                "Codex từ chối thao tác."
            } else {
                UNKNOWN
            }
            .into());
        }
        let v: Value = serde_json::from_str(payload).map_err(|_| UNKNOWN)?;
        if v["epoch"] != self.epoch {
            return Err(UNKNOWN.into());
        }
        Ok(v)
    }
}
impl Client {
    pub(crate) fn state(&self, id: &str, models: bool) -> Res<Value> {
        Uuid::parse_str(id).map_err(|_| OFF)?;
        let body = json!({"epoch":self.epoch,"thread_id":id});
        let result = self.call(
            if models {
                "/v1/chat-controls/models"
            } else {
                "/v1/chat-controls/read"
            },
            Some(body),
        )?;
        if result["thread_id"] != id {
            return Err(OFF.into());
        }
        Ok(result)
    }
}
/// Only public capability bits cross the UI boundary. No registry or thread data.
pub fn status() -> Res<String> {
    let c = Client::open()?;
    let f = c.call("/v1/status", None)?;
    if f["alive"] != true {
        return Err(OFF.into());
    }
    let mut missing = Vec::new();
    for (key, label) in [
        ("human_messages", "gửi tin"),
        ("native_chat_controls", "điều khiển chat"),
        ("async_questions", "trả lời câu hỏi"),
    ] {
        if f[key] != true {
            missing.push(label)
        }
    }
    Ok(if missing.is_empty() {
        if f["rust_host"] == true {
            "Đã kết nối với Codex Desktop · Rust".into()
        } else {
            "Đã kết nối với Codex Desktop".into()
        }
    } else {
        format!("Đã kết nối · Chưa hỗ trợ {}", missing.join(", "))
    })
}
pub fn read(id: &str, models: bool) -> Res<Value> {
    Client::open()?.state(id, models)
}
#[derive(Clone)]
pub enum Action {
    Send(String, Vec<std::sync::Arc<crate::attachments::Attached>>),
    Stop,
    Goal(bool),
    GoalSet { changes: Value, baseline: Value },
    GoalClear { baseline: Value, confirmed: bool },
    Configure(String, String),
    Compact,
    Resume(String),
}
fn request(action: Action, state: &Value) -> Res<(&'static str, Value)> {
    let active = state["status"]["type"] == "active";
    let goal = &state["goal"];
    let pair = match action {
        Action::Send(s, files) => ("/v1/message", crate::attachments::body(s, &files)?),
        Action::Stop if active => ("/v1/interrupt", json!({})),
        Action::Goal(enable)
            if goal["threadId"] == state["thread_id"]
                && ((!enable && goal["status"] == "active")
                    || (enable
                        && matches!(
                            goal["status"].as_str(),
                            Some("paused" | "blocked" | "usage_limited" | "usageLimited")
                        ))) =>
        {
            (
                "/v1/chat-controls/action",
                json!({"action":"goal_set","user_action":true,"status":if enable{"active"}else{"paused"}}),
            )
        }
        Action::GoalSet { changes, .. } => {
            if !goal.is_null() && goal["threadId"] != state["thread_id"] {
                return Err("Goal không thuộc chat này.".into());
            }
            let mut body = goal_changes(&changes)?;
            body["action"] = json!("goal_set");
            body["user_action"] = json!(true);
            ("/v1/chat-controls/action", body)
        }
        Action::GoalClear {
            confirmed: true, ..
        } if goal.is_object() && goal["threadId"] == state["thread_id"] => (
            "/v1/chat-controls/action",
            json!({"action":"goal_clear","user_action":true}),
        ),
        Action::Configure(model, effort) => (
            "/v1/chat-controls/action",
            json!({"action":"configure","model":model,"effort":effort,"user_action":true}),
        ),
        Action::Resume(turn)
            if !active
                && state["resume"]["available"] == true
                && state["resume"]["turn_id"] == turn
                && !turn.is_empty()
                && turn.len() <= 256
                && state["resume"]["epoch"] == state["epoch"] =>
        {
            (
                "/v1/chat-controls/action",
                json!({"action":"resume_interrupted","user_action":true,"expected_turn_id":turn}),
            )
        }
        Action::Compact if !active => (
            "/v1/chat-controls/action",
            json!({"action":"compact","user_action":true}),
        ),
        _ => return Err("Trạng thái đã thay đổi. Hãy kiểm tra lại.".into()),
    };
    Ok(pair)
}
fn ledger() -> Res<rusqlite::Connection> {
    let dir = base()?.join("rust-preview");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let db =
        rusqlite::Connection::open(dir.join("operations.sqlite")).map_err(|e| e.to_string())?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS ops(id TEXT PRIMARY KEY,thread TEXT,kind TEXT,state TEXT,created INTEGER DEFAULT(unixepoch())); CREATE UNIQUE INDEX IF NOT EXISTS outstanding ON ops(thread) WHERE state='uncertain';").map_err(|e|e.to_string())?;
    Ok(db)
}
pub fn pending(id: &str) -> Res<Option<String>> {
    use rusqlite::OptionalExtension;
    ledger()?
        .query_row(
            "SELECT id FROM ops WHERE thread=? AND state='uncertain'",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
}
pub fn acknowledge(id: &str, op: &str) -> Res<()> {
    ledger()?
        .execute(
            "UPDATE ops SET state='inspected' WHERE thread=? AND id=? AND state='uncertain'",
            [id, op],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn perform(id: &str, expected: &Value, action: Action) -> Res<()> {
    perform_with_id(id, expected, action, Uuid::new_v4())
}
/// Explicit user edit/create. Omitted fields are preserved; token_budget:null clears the limit.
pub fn goal_update(id: &str, expected: &Value, changes: &Value, operation: Uuid) -> Res<()> {
    goal_changes(changes)?;
    perform_with_id(
        id,
        expected,
        Action::GoalSet {
            changes: changes.clone(),
            baseline: expected.clone(),
        },
        operation,
    )
}
/// Requires a separate human confirmation from the caller; never an automatic recovery action.
pub fn goal_clear(id: &str, expected: &Value, confirmed: bool, operation: Uuid) -> Res<()> {
    if !confirmed {
        return Err("Cần xác nhận xóa goal này.".into());
    }
    perform_with_id(
        id,
        expected,
        Action::GoalClear {
            baseline: expected.clone(),
            confirmed,
        },
        operation,
    )
}
fn goal_changes(changes: &Value) -> Res<Value> {
    let fields = changes
        .as_object()
        .filter(|v| !v.is_empty())
        .ok_or("Chưa chọn thay đổi goal.")?;
    if fields
        .keys()
        .any(|k| !matches!(k.as_str(), "objective" | "status" | "token_budget"))
    {
        return Err("Tham số goal không hợp lệ.".into());
    }
    if let Some(value) = fields.get("objective") {
        let text = value.as_str().ok_or("Mục tiêu phải là văn bản.")?;
        if text.trim().is_empty() || text.chars().count() > 4000 || text.contains('\0') {
            return Err("Mục tiêu phải có từ 1 đến 4000 ký tự.".into());
        }
    }
    if fields
        .get("status")
        .is_some_and(|v| !matches!(v.as_str(), Some("active" | "paused" | "complete")))
    {
        return Err("Trạng thái goal không hợp lệ.".into());
    }
    if fields.get("token_budget").is_some_and(|v| {
        !v.is_null() && !v.as_u64().is_some_and(|n| n > 0 && n <= 1_000_000_000_000)
    }) {
        return Err("Giới hạn token phải là số nguyên dương, tối đa 10¹².".into());
    }
    Ok(changes.clone())
}
fn goal_version(state: &Value) -> Value {
    let goal = &state["goal"];
    if goal.is_null() {
        Value::Null
    } else {
        json!([
            goal["threadId"],
            goal["id"],
            goal["createdAt"],
            goal["updatedAt"],
            goal["objective"],
            goal["status"],
            goal["tokenBudget"]
        ])
    }
}
fn guard_goal(expected: &Value, current: &Value, id: &str) -> Res<()> {
    if expected["thread_id"] != id
        || expected["epoch"] != current["epoch"]
        || goal_version(expected) != goal_version(current)
    {
        return Err("Goal đã thay đổi. Tải lại goal trước khi chỉnh sửa.".into());
    }
    Ok(())
}
pub fn receipt(id: &str, op: Uuid) -> Res<Option<String>> {
    use rusqlite::OptionalExtension;
    ledger()?
        .query_row(
            "SELECT state FROM ops WHERE thread=? AND id=?",
            [id, &op.to_string()],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
}
pub fn perform_with_id(id: &str, expected: &Value, action: Action, operation: Uuid) -> Res<()> {
    let c = Client::open()?;
    let state = c.state(id, false)?;
    if state["epoch"] != expected["epoch"] || expected["thread_id"] != id {
        return Err("Kết nối đã thay đổi.".into());
    }
    match &action {
        Action::Goal(_) => guard_goal(expected, &state, id)?,
        Action::GoalSet { baseline, .. } | Action::GoalClear { baseline, .. } => {
            guard_goal(baseline, &state, id)?
        }
        _ => (),
    }
    let (path, mut body) = request(action, &state)?;
    let op = operation.to_string();
    body["operation_id"] = json!(op);
    body["epoch"] = json!(c.epoch);
    body["thread_id"] = json!(id);
    let prepared = c.prepare(path, Some(body))?;
    let db = ledger()?;
    db.execute(
        "INSERT INTO ops(id,thread,kind,state) VALUES(?,?,?,'uncertain')",
        [&op[..], id, path],
    )
    .map_err(|_| "Còn thao tác chưa xác nhận hoặc không thể lưu biên nhận.")?;
    let reply = prepared.submit()?;
    if reply["thread_id"] != id || reply["operation_id"] != op {
        return Err(UNKNOWN.into());
    }
    let result = if reply["accepted"] == true || reply["state"] == "accepted" {
        "accepted"
    } else if reply["state"] == "rejected" && reply["may_have_sent"] != true {
        "rejected"
    } else {
        return Err(UNKNOWN.into());
    };
    db.execute("UPDATE ops SET state=? WHERE id=?", [result, &op])
        .map_err(|_| UNKNOWN)?;
    if result == "accepted" {
        Ok(())
    } else {
        Err(match reply["reason"].as_str() {
            Some("unsupported_selection") => {
                "Model hoặc mức suy luận này không có trong danh sách hiện tại."
            }
            Some("turn_changed" | "active_turn_changed" | "failed_turn_changed") => {
                "Lượt chat đã thay đổi. Hãy kiểm tra lượt mới nhất."
            }
            Some("turn_active") => "Chờ lượt đang chạy kết thúc rồi thu gọn ngữ cảnh.",
            Some("configuration_unavailable") => {
                "Chưa đọc được cấu hình hiện tại. Model và mức suy luận chưa được đổi."
            }
            Some("invalid_goal") => "Không thể áp dụng mục tiêu này cho phiên hiện tại.",
            _ => "Codex đã từ chối thao tác.",
        }
        .into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_config() {
        let s = json!({"status":{"type":"active"}});
        let (_, v) = request(Action::Send("xin chào".into(), vec![]), &s).unwrap();
        assert!(v.get("model").is_none() && v.get("effort").is_none());
        assert_eq!(v["resume_goal"], false);
        assert!(request(Action::Send("  ".into(), vec![]), &s).is_err());
        assert!(request(Action::Stop, &json!({})).is_err());
    }
    #[test]
    fn scoped_goals() {
        let mut s = json!({"thread_id":"abc","goal":{"threadId":"xyz","status":"blocked"}});
        assert!(request(Action::Goal(true), &s).is_err());
        s["goal"]["threadId"] = json!("abc");
        let (_, body) = request(Action::Goal(true), &s).unwrap();
        assert_eq!(
            body,
            json!({"user_action":true,"action":"goal_set","status":"active"})
        );
    }
}
