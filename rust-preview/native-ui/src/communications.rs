//! Display-only, literal conversation traffic. Never executes a stored tool,
//! treats a dispatch receipt as a recipient reply, or scans arbitrary stdout.
use serde_json::{Value, json};
use std::collections::HashMap;

#[path = "bridge_origin.rs"]
mod bridge_origin;

#[derive(Clone, Default)]
struct EndpointNames {
    by_id: HashMap<String, String>,
    by_path: HashMap<String, Option<String>>,
    scope: String,
}

impl EndpointNames {
    fn read(current: &str) -> Option<Self> {
        use rusqlite::{Connection, OpenFlags};
        let db = Connection::open_with_flags(
            super::home().join("state_5.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .ok()?;
        db.busy_timeout(std::time::Duration::from_millis(100))
            .ok()?;
        // Agent paths are namespaced by their root conversation, never global.
        let root: String = db.query_row(
            "WITH RECURSIVE ancestors(id,depth) AS (SELECT ?1,0 UNION ALL SELECT e.parent_thread_id,a.depth+1 FROM thread_spawn_edges e JOIN ancestors a ON e.child_thread_id=a.id WHERE a.depth<32) SELECT id FROM ancestors ORDER BY depth DESC LIMIT 1",
            [current], |r| r.get(0),
        ).ok()?;
        let mut query = db.prepare(
            "WITH RECURSIVE family(id) AS (SELECT ?1 UNION SELECT e.child_thread_id FROM thread_spawn_edges e JOIN family f ON e.parent_thread_id=f.id) SELECT t.id,coalesce(t.agent_path,''),coalesce(nullif(t.agent_nickname,''),nullif(t.name,''),nullif(substr(t.title,1,90),''),'Phiên') FROM threads t JOIN family f ON t.id=f.id",
        ).ok()?;
        let rows = query
            .query_map([&root], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .ok()?;
        let mut names = Self::default();
        for (id, mut path, label) in rows.flatten() {
            if id == root {
                path = "/root".into();
            }
            if id == current {
                names.scope = path.clone();
            }
            names.by_id.insert(id.clone(), label);
            if !path.is_empty() {
                names
                    .by_path
                    .entry(path)
                    .and_modify(|previous| {
                        if previous.as_deref() != Some(&id) {
                            *previous = None;
                        }
                    })
                    .or_insert(Some(id));
            }
        }
        Some(names)
    }
}

/// Replace the chat a bridge borrowed for transport with the real sender.
pub fn resolve_origin(metadata: &mut Value, body: &str, current: &str) {
    if metadata["direction"] != "inbound" {
        return;
    }
    if metadata["message_type"] == "codex_delegation" {
        apply_origin(metadata, bridge_origin::origin(current, body), current);
    } else if metadata["transport"] == "bridge" {
        // A session of Claude has another name in the bridge's book than here.
        let went_to = metadata["recipient"].as_str().unwrap_or_default();
        apply_origin(metadata, bridge_origin::origin(went_to, body), current);
    }
}

fn apply_origin(metadata: &mut Value, origin: Option<bridge_origin::Origin>, current: &str) {
    use bridge_origin::Origin;
    match origin {
        Some(Origin::Service) => {}
        Some(Origin::Codex(id)) => {
            metadata["sender"] = json!(id);
            metadata["sender_app"] = json!("codex");
        }
        Some(Origin::Claude(id, name)) => {
            metadata["sender"] = json!(id);
            metadata["sender_label"] = json!(claude_label(&name));
            metadata["sender_app"] = json!("claude");
        }
        // No chat writes to itself: this is only where the bridge passed through.
        None if metadata["sender"] == current => {
            metadata["sender"] = json!("");
            metadata["sender_label"] = json!("chat khác");
        }
        None => {}
    }
}

/// A chat is called what its owner calls it, whichever app it is of.
fn claude_label(name: &str) -> &str {
    if name.is_empty() { "Claude" } else { name }
}

/// Add display names without changing the transport identities or navigation.
/// Exported by the host, so paired Android never needs the local thread database.
pub fn resolve_metadata(metadata: &mut Value, current: &str) {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    for field in ["sender", "recipient"] {
        let Some(said) = metadata[field].as_str().filter(|said| !said.is_empty()) else {
            continue;
        };
        if let Some((id, title)) = super::claude::address(said) {
            metadata[format!("{field}_label")] = json!(title);
            metadata[format!("{field}_thread_id")] = json!(id);
            metadata[format!("{field}_app")] = json!("claude");
        } else if field == "recipient"
            && metadata["transport"] == "claude"
            && metadata["direction"] == "outbound"
        {
            let name = uuid::Uuid::parse_str(said).map(|_| bridge_origin::name(said));
            let label = claude_label(&name.unwrap_or_default()).to_owned();
            metadata["recipient_label"] = json!(label);
        }
    }
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, EndpointNames)>>> = OnceLock::new();
    let Ok(mut cache) = CACHE.get_or_init(Mutex::default).lock() else {
        return;
    };
    let stale = cache
        .get(current)
        .is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(3));
    if stale {
        if cache.len() >= 32 {
            cache.clear();
        }
        if let Some(names) = EndpointNames::read(current) {
            cache.insert(current.into(), (Instant::now(), names));
        }
    }
    let Some((_, names)) = cache.get_mut(current) else {
        return;
    };
    for field in ["sender", "recipient"] {
        if metadata[format!("{field}_thread_id")].is_string() {
            continue;
        }
        let Some(endpoint) = metadata[field].as_str() else {
            continue;
        };
        let id = if names.by_id.contains_key(endpoint) {
            Some(endpoint.to_owned())
        } else {
            let path = if endpoint.starts_with('/') {
                endpoint.to_owned()
            } else {
                format!("{}/{}", names.scope, endpoint)
            };
            names.by_path.get(&path).and_then(Clone::clone)
        };
        if let Some(id) = id {
            if let Some(label) = names.by_id.get(&id) {
                metadata[format!("{field}_label")] = json!(label);
                metadata[format!("{field}_thread_id")] = json!(id);
            }
        } else if uuid::Uuid::parse_str(endpoint).is_ok() {
            // Desktop-to-desktop messages can cross conversation families.
            if let Some(label) = rusqlite::Connection::open_with_flags(super::home().join("state_5.sqlite"),rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok().and_then(|db| {
                    db.busy_timeout(Duration::from_millis(100)).ok()?;
                    db.query_row("SELECT coalesce(nullif(agent_nickname,''),nullif(name,''),nullif(substr(title,1,90),''),'Phiên') FROM threads WHERE id=?1",[endpoint],|r|r.get::<_,String>(0)).ok()
                })
            {
                let id = endpoint.to_owned();
                names.by_id.insert(id.clone(),label.clone());
                metadata[format!("{field}_label")] = json!(label);
                metadata[format!("{field}_thread_id")] = json!(id);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Communication {
    pub body: String,
    pub sender: String,
    pub recipient: String,
    pub direction: &'static str,
    pub transport: &'static str,
    pub message_type: String,
    pub status: &'static str,
    pub id: String,
    /// Who sent it, when the record says so itself: a name, and Claude
    /// Desktop's id if it is a session there.
    pub from: Option<(String, String)>,
}

impl Communication {
    pub fn metadata(&self) -> Value {
        let mut metadata = json!({"id":self.id,"sender":self.sender,"recipient":self.recipient,
            "direction":self.direction,"transport":self.transport,
            "message_type":self.message_type,"status":self.status});
        if self.transport == "agent" && self.from.is_none() {
            let peer = if self.direction == "inbound" {
                "sender_app"
            } else {
                "recipient_app"
            };
            metadata[peer] = json!("codex");
        }
        if let Some((name, claude)) = &self.from {
            if self.transport == "agent" {
                metadata["sender_app"] = json!("claude");
            }
            metadata["sender_label"] = json!(name);
            if !claude.is_empty() {
                metadata["sender_label"] = json!(claude_label(name));
                metadata["sender"] = json!(claude);
            }
        }
        metadata
    }
    pub fn author(&self) -> &'static str {
        if self.direction == "inbound" {
            "Tin nhận"
        } else if self.status == "failed" {
            "Gửi lỗi"
        } else if self.status == "submitted" {
            "Đã gửi yêu cầu"
        } else {
            "Chưa xác nhận gửi"
        }
    }
}

pub fn method(name: &str) -> &str {
    name.rsplit('.')
        .next()
        .unwrap_or(name)
        .rsplit("__")
        .next()
        .unwrap_or(name)
}

fn endpoint(value: &str) -> Option<String> {
    (!value.trim().is_empty() && value.len() <= 512 && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

/// Tools whose call is a message to another chat.
pub fn sends(name: &str) -> bool {
    matches!(
        method(name),
        "send_message"
            | "followup_task"
            | "send_message_to_thread"
            | "send_to_claude"
            | "send_to_codex"
            | "start_worker"
            | "spawn_agent"
    )
}

pub fn outgoing(name: &str, args: &Value, current: &str, id: &str) -> Option<Communication> {
    let name = method(name);
    if !sends(name) {
        return None;
    }
    let body = ["message", "prompt", "input"]
        .iter()
        .find_map(|key| args[*key].as_str())?;
    if body.trim().is_empty() {
        return None;
    }
    let recipient = if name == "spawn_agent" {
        args["task_name"].as_str().and_then(endpoint)?
    } else if name == "start_worker" {
        let id = args["operation_id"].as_str()?;
        bridge_origin::worker_target(current, id, body)
            .or_else(|| {
                super::claude::known(current).and_then(|session| {
                    bridge_origin::worker_target(session.path.file_stem()?.to_str()?, id, body)
                })
            })
            .or_else(|| args["name"].as_str().and_then(endpoint))?
    } else {
        ["target", "threadId", "thread_id", "session_id", "recipient"]
            .iter()
            .find_map(|key| args[*key].as_str().and_then(endpoint))?
    };
    Some(Communication {
        body: body.into(),
        sender: current.into(),
        recipient,
        direction: "outbound",
        transport: match name {
            "send_message_to_thread" | "send_to_codex" | "start_worker" => "desktop",
            "send_to_claude" => "claude",
            "send_message" if args["peer_app"] == "claude" => "claude",
            _ => "agent",
        },
        message_type: name.into(),
        status: "unconfirmed",
        id: id.into(),
        from: None,
    })
}

fn text(value: &Value) -> Option<String> {
    if let Some(s) = value.as_str() {
        return Some(s.into());
    }
    let rows = value.as_array()?;
    Some(
        rows.iter()
            .filter(|p| {
                matches!(
                    p["type"].as_str(),
                    Some("input_text" | "output_text" | "text")
                )
            })
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn header(body: &str) -> Option<(&str, &str, &str, &str)> {
    let mut fields = body.splitn(5, '\n');
    let kind = fields
        .next()?
        .trim_end_matches('\r')
        .strip_prefix("Message Type: ")?;
    if !matches!(kind, "NEW_TASK" | "MESSAGE" | "FINAL_ANSWER") {
        return None;
    }
    let recipient = fields
        .next()?
        .trim_end_matches('\r')
        .strip_prefix("Task name: ")?;
    let sender = fields
        .next()?
        .trim_end_matches('\r')
        .strip_prefix("Sender: ")?;
    if fields.next()?.trim_end_matches('\r') != "Payload:" {
        return None;
    }
    Some((kind, sender, recipient, fields.next()?))
}

fn delegation(raw: &str) -> Option<(String, String)> {
    let raw = raw.trim();
    let raw = raw
        .strip_prefix("<codex_delegation>")?
        .strip_suffix("</codex_delegation>")?
        .trim();
    let (source, rest) = raw
        .strip_prefix("<source_thread_id>")?
        .split_once("</source_thread_id>")?;
    let source = uuid::Uuid::parse_str(source).ok()?.to_string();
    let body = rest
        .trim()
        .strip_prefix("<input>")?
        .strip_suffix("</input>")?;
    Some((
        source,
        body.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#x27;", "'")
            .replace("&#39;", "'")
            .replace("&amp;", "&"),
    ))
}

pub fn incoming(record: &Value, current: &str) -> Option<Communication> {
    incoming_payload(&record["payload"], current)
}

pub fn incoming_payload(p: &Value, current: &str) -> Option<Communication> {
    let typ = p["type"].as_str()?;
    let id = p["id"]
        .as_str()
        .or_else(|| p["call_id"].as_str())
        .unwrap_or_default();
    if matches!(typ, "function_call_output" | "custom_tool_call_output")
        && method(p["name"].as_str().unwrap_or_default()) == "send_message_to_thread"
    {
        let (sender, body) = delegation(p["output"].as_str()?)?;
        return Some(Communication {
            body,
            sender,
            recipient: current.into(),
            direction: "inbound",
            transport: "desktop",
            message_type: "codex_delegation".into(),
            status: "received",
            id: id.into(),
            from: None,
        });
    }
    if typ == super::claude::PEER {
        let said = |key: &str| p[key].as_str().unwrap_or_default().to_owned();
        let (codex, claude) = (said("sender"), said("claude"));
        return Some(Communication {
            body: said("content"),
            transport: if p["bridged_to"].is_string() {
                "bridge"
            } else if !codex.is_empty() {
                "desktop"
            } else if p["helper"] == true {
                "agent"
            } else {
                "claude"
            },
            from: codex.is_empty().then(|| (said("name"), claude)),
            sender: codex,
            recipient: p["bridged_to"].as_str().unwrap_or(current).into(),
            direction: "inbound",
            message_type: typ.into(),
            status: "received",
            id: id.into(),
        });
    }
    if typ == "message" && p["role"] == "user" {
        let raw = text(&p["content"])?;
        if let Some((origin, peer_id, body)) = bridge_origin::terminal(&raw, current) {
            let (sender, transport, from) = match origin {
                bridge_origin::Origin::Claude(id, name) => (id.clone(), "claude", Some((name, id))),
                bridge_origin::Origin::Service => (
                    String::new(),
                    "service",
                    Some(("Sự kiện nền".into(), String::new())),
                ),
                bridge_origin::Origin::Codex(id) => (id, "desktop", None),
            };
            return Some(Communication {
                body,
                sender,
                recipient: current.into(),
                direction: "inbound",
                transport,
                message_type: "terminal_peer".into(),
                status: "received",
                id: peer_id,
                from,
            });
        }
        let raw = raw
            .strip_prefix("Tool output from codex_app__send_message_to_thread:")
            .and_then(|rest| {
                rest.strip_prefix("\r\n")
                    .or_else(|| rest.strip_prefix('\n'))
            })
            .unwrap_or(&raw);
        if let Some((sender, body)) = delegation(raw) {
            return Some(Communication {
                body,
                sender,
                recipient: current.into(),
                direction: "inbound",
                transport: "desktop",
                message_type: "codex_delegation".into(),
                status: "received",
                id: id.into(),
                from: None,
            });
        }
    }
    if !matches!(
        typ,
        "agent_message"
            | "agent_status"
            | "agent_status_update"
            | "collaboration_message"
            | "message"
    ) {
        return None;
    }
    let body = text(&p["content"]).or_else(|| {
        p["message"]
            .as_str()
            .or_else(|| p["text"].as_str())
            .map(str::to_owned)
    })?;
    let declared_sender = p["author"].as_str().or_else(|| p["sender"].as_str());
    let declared_recipient = p["recipient"].as_str().or_else(|| p["target"].as_str());
    // A user's quotation of a transport header remains ordinary user prose.
    if typ == "message" && (declared_sender.is_none() || declared_recipient.is_none()) {
        return None;
    }
    let (kind, sender, recipient, body) = if let Some((kind, sender, recipient, content)) =
        header(&body)
    {
        if declared_sender.is_some_and(|v| v != sender)
            || declared_recipient.is_some_and(|v| v != recipient)
        {
            (typ, declared_sender?, declared_recipient?, body.as_str())
        } else if typ == "message" && !matches!(p["role"].as_str(), Some("user" | "developer")) {
            return None;
        } else {
            (kind, sender, recipient, content)
        }
    } else {
        (typ, declared_sender?, declared_recipient?, body.as_str())
    };
    if body.trim().is_empty() {
        return None;
    }
    Some(Communication {
        body: body.into(),
        sender: endpoint(sender)?,
        recipient: endpoint(recipient)?,
        direction: "inbound",
        transport: "agent",
        message_type: kind.into(),
        status: "received",
        id: id.into(),
        from: None,
    })
}

fn receipt_status(value: &Value) -> &'static str {
    let decoded = value
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let value = decoded.as_ref().unwrap_or(value);
    if value.as_str().is_some_and(|text| {
        ["Error:", "Rejected", "Tool execution failed", "NoThread"]
            .iter()
            .any(|prefix| text.trim_start().starts_with(prefix))
    }) {
        return "failed";
    }
    if value
        .as_str()
        .is_some_and(|text| text.trim_start().starts_with("Accepted into the recipient"))
    {
        return "submitted";
    }
    if value["isError"] == true
        || value["success"] == false
        || value["status"] == "failed"
        || value
            .get("error")
            .is_some_and(|v| !v.is_null() && v != false && v != "")
    {
        return "failed";
    }
    if value["success"] == true
        || value["status"] == "sent"
        || value["status"] == "queued"
        || value["threadId"].is_string()
        || value["message_id"].is_string()
        || value["delivery"]["message_id"].is_string()
    {
        return "submitted";
    }
    if let Some(parts) = value["content"].as_array().or_else(|| value.as_array()) {
        for part in parts {
            if matches!(part["type"].as_str(), Some("text" | "input_text")) {
                let result = receipt_status(&part["text"]);
                if result != "unconfirmed" {
                    return result;
                }
            }
        }
    }
    "unconfirmed"
}

// Read only the structured receipt for this exact launch. Claude tool results
// wrap JSON in `output`; MCP results may instead carry it in a text part.
// Never infer the worker address from its human-readable name or stdout prose.
fn worker_receipt(value: &Value, operation: &str, depth: u8) -> Option<String> {
    if depth > 8 || value["isError"] == true || value["success"] == false {
        return None;
    }
    if let Some(raw) = value.as_str() {
        return worker_receipt(
            &serde_json::from_str::<Value>(raw).ok()?,
            operation,
            depth + 1,
        );
    }
    if !value.is_object() && !value.is_array() {
        return None;
    }
    let target = value["worker"]["thread_id"].as_str();
    let delivery = &value["delivery"];
    if let Some(target) = target
        && uuid::Uuid::parse_str(target).is_ok()
        && delivery["to"]["app"] == "codex"
        && delivery["to"]["id"] == target
        && delivery["message_id"]
            .as_str()
            .is_some_and(|id| id.eq_ignore_ascii_case(operation))
        && delivery["status"] == "submitted"
    {
        return Some(target.into());
    }
    for key in ["output", "structuredContent"] {
        if let Some(target) = worker_receipt(&value[key], operation, depth + 1) {
            return Some(target);
        }
    }
    let parts = value["content"].as_array().or_else(|| value.as_array())?;
    parts.iter().find_map(|part| {
        matches!(part["type"].as_str(), Some("text" | "input_text"))
            .then(|| worker_receipt(&part["text"], operation, depth + 1))
            .flatten()
    })
}

// Decode only literal source arguments; dynamic JS and quoted examples stay
// opaque. No evaluation, stored-helper execution, or stdout parsing occurs.
fn quote_end(bytes: &[u8], at: usize) -> usize {
    let quote = bytes[at];
    let mut i = at + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
        } else if bytes[i] == quote {
            return i + 1;
        } else {
            i += 1;
        }
    }
    bytes.len()
}
fn literal(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    if bytes.first() == Some(&b'"') {
        return serde_json::from_str(raw).ok();
    }
    if !matches!(bytes.first(), Some(b'\'' | b'`'))
        || bytes.last() != bytes.first()
        || raw.contains("${")
    {
        return None;
    }
    let mut json = String::from("\"");
    let mut chars = raw[1..raw.len() - 1].chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => json.push_str("\\\""),
            '\n' => json.push_str("\\n"),
            '\r' => json.push_str("\\r"),
            '\t' => json.push_str("\\t"),
            '\\' => {
                let n = chars.next()?;
                if matches!(n, '\'' | '`') {
                    json.push(n);
                } else {
                    json.push('\\');
                    json.push(n);
                }
            }
            _ => json.push(ch),
        }
    }
    json.push('"');
    serde_json::from_str(&json).ok()
}
fn args(raw: &str) -> Value {
    let mut map = serde_json::Map::new();
    let b = raw.as_bytes();
    let (mut i, mut depth) = (0, 0i32);
    while i < b.len() {
        if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b[i..].starts_with(b"/*") {
            i += 2;
            while i + 1 < b.len() && &b[i..i + 2] != b"*/" {
                i += 1;
            }
            i = (i + 2).min(b.len());
            continue;
        }
        match b[i] {
            b'{' | b'[' | b'(' => {
                depth += 1;
                i += 1;
                continue;
            }
            b'}' | b']' | b')' => {
                depth -= 1;
                if depth <= 0 {
                    break;
                }
                i += 1;
                continue;
            }
            _ => (),
        }
        if matches!(b[i], b'\'' | b'"' | b'`')
            || depth == 1 && (b[i].is_ascii_alphabetic() || b[i] == b'_')
        {
            let start = i;
            let key = if matches!(b[i], b'\'' | b'"' | b'`') {
                i = quote_end(b, i);
                literal(&raw[start..i])
            } else {
                i += 1;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                Some(raw[start..i].into())
            };
            if depth != 1 {
                continue;
            }
            let Some(key) = key else { continue };
            while b.get(i).is_some_and(u8::is_ascii_whitespace) {
                i += 1;
            }
            if b.get(i) == Some(&b':') {
                i += 1;
                while b.get(i).is_some_and(u8::is_ascii_whitespace) {
                    i += 1;
                }
                if matches!(b.get(i), Some(b'\'' | b'"' | b'`')) {
                    let end = quote_end(b, i);
                    if let Some(value) = literal(&raw[i..end]) {
                        map.insert(key.into(), Value::String(value));
                    }
                    i = end;
                }
            }
        } else {
            i += 1;
        }
    }
    Value::Object(map)
}
fn wrapped(script: &str, current: &str, call_id: &str) -> Vec<Communication> {
    let b = script.as_bytes();
    let mut i = 0;
    let mut rows = Vec::new();
    while i < b.len() {
        if matches!(b[i], b'\'' | b'"' | b'`') {
            i = quote_end(b, i);
            continue;
        }
        if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b[i..].starts_with(b"/*") {
            i += 2;
            while i + 1 < b.len() && &b[i..i + 2] != b"*/" {
                i += 1;
            }
            i = (i + 2).min(b.len());
            continue;
        }
        if b[i..].starts_with(b"tools.")
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric() && b[i - 1] != b'_')
        {
            let start = i + 6;
            let mut end = start;
            while end < b.len() && (b[end].is_ascii_alphanumeric() || b[end] == b'_') {
                end += 1;
            }
            if let Some(raw) = script[end..].trim_start().strip_prefix('(')
                && let Some(row) = outgoing(
                    &script[start..end],
                    &args(raw),
                    current,
                    &format!("{call_id}:{}", rows.len()),
                )
            {
                rows.push(row);
            }
            i = end;
        } else {
            i += 1;
        }
    }
    rows
}

#[derive(Default)]
pub struct Parser {
    pub current: String,
    pending: HashMap<String, Vec<Communication>>,
    outcomes: HashMap<String, &'static str>,
    worker_operations: HashMap<String, String>,
}
impl Parser {
    pub fn cache_bytes(&self) -> usize {
        self.current.capacity()
            + self
                .pending
                .iter()
                .map(|(key, rows)| {
                    key.capacity()
                        + rows
                            .iter()
                            .map(|r| {
                                r.body.capacity()
                                    + r.sender.capacity()
                                    + r.recipient.capacity()
                                    + r.message_type.capacity()
                                    + r.id.capacity()
                            })
                            .sum::<usize>()
                })
                .sum::<usize>()
            + self.outcomes.keys().map(String::capacity).sum::<usize>()
            + self
                .worker_operations
                .iter()
                .map(|(id, operation)| id.capacity() + operation.capacity())
                .sum::<usize>()
    }
    /// Returns handled and display rows; update=true replaces an earlier call.
    pub fn process(&mut self, record: &Value) -> (bool, Vec<(Communication, bool)>) {
        let p = &record["payload"];
        if let Some(row) = incoming(record, &self.current) {
            return (true, vec![(row, false)]);
        }
        if record["type"] == "event_msg" && p["type"] == "item_completed" {
            let item = &p["item"];
            if item["type"] == "SubAgentActivity"
                && item["kind"] == "started"
                && let Some(call_id) = item["id"].as_str()
                && let Some(target) = item["agent_thread_id"].as_str()
                && uuid::Uuid::parse_str(target).is_ok()
                && let Some(rows) = self.pending.get_mut(call_id)
                && let Some(sent) = rows.iter_mut().find(|r| r.message_type == "spawn_agent")
            {
                sent.recipient = target.into();
                sent.status = "submitted";
                return (true, vec![(sent.clone(), true)]);
            }
            if item["type"] != "McpToolCall" {
                return (false, vec![]);
            }
            let name = item["tool"].as_str().unwrap_or_default();
            let parsed = item["arguments"]
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok());
            let args = parsed.as_ref().unwrap_or(&item["arguments"]);
            let id = item["call_id"]
                .as_str()
                .or_else(|| item["id"].as_str())
                .unwrap_or_default();
            if let Some(mut row) = outgoing(name, args, &self.current, id) {
                row.status = if item["status"] == "failed" {
                    "failed"
                } else {
                    receipt_status(&item["result"])
                };
                if row.message_type == "start_worker"
                    && let Some(operation) = args["operation_id"].as_str()
                    && let Some(target) = worker_receipt(&item["result"], operation, 0)
                {
                    row.recipient = target;
                }
                self.worker_operations.remove(id);
                let previous = self.pending.remove(id).is_some();
                // Code that sends a message is a call of its own; this event
                // tells how that same message went, not about a second one.
                if !previous
                    && let Some(sent) = self.pending.values_mut().flatten().find(|sent| {
                        sent.status == "unconfirmed"
                            && sent.recipient == row.recipient
                            && sent.body == row.body
                    })
                {
                    sent.status = row.status;
                    return (true, vec![(sent.clone(), true)]);
                }
                return (true, vec![(row, previous)]);
            }
            return (false, vec![]);
        }
        if record["type"] != "response_item" {
            return (false, vec![]);
        }
        let id = p["call_id"]
            .as_str()
            .or_else(|| p["id"].as_str())
            .unwrap_or_default();
        match p["type"].as_str() {
            Some("function_call" | "custom_tool_call") => {
                let name = p["name"].as_str().unwrap_or_default();
                let raw = p["arguments"]
                    .as_str()
                    .or_else(|| p["input"].as_str())
                    .unwrap_or_default();
                let parsed = serde_json::from_str::<Value>(raw).ok();
                let args = parsed.as_ref().unwrap_or(&p["arguments"]);
                let mut rows = outgoing(name, args, &self.current, id)
                    .into_iter()
                    .collect::<Vec<_>>();
                if rows.is_empty() && matches!(method(name), "exec" | "js") {
                    rows = wrapped(args["code"].as_str().unwrap_or(raw), &self.current, id);
                }
                // Claude also emits a generic spawn action with a title only.
                // Keep it as an action when there is no actual task message.
                let handled = !rows.is_empty() || (sends(name) && method(name) != "spawn_agent");
                if let Some(status) = self.outcomes.remove(id) {
                    for row in &mut rows {
                        row.status = status;
                    }
                } else if !rows.is_empty() && !id.is_empty() && id.len() <= 512 {
                    if self.pending.len() >= 512 {
                        self.pending.clear();
                        self.worker_operations.clear();
                    }
                    if method(name) == "start_worker"
                        && let Some(operation) = args["operation_id"].as_str()
                    {
                        self.worker_operations.insert(id.into(), operation.into());
                    }
                    self.pending.insert(id.into(), rows.clone());
                }
                (handled, rows.into_iter().map(|r| (r, false)).collect())
            }
            Some("function_call_output" | "custom_tool_call_output") => {
                if id.is_empty() || id.len() > 512 {
                    return (false, vec![]);
                }
                let status = receipt_status(&p["output"]);
                let worker = self
                    .worker_operations
                    .remove(id)
                    .and_then(|operation| worker_receipt(&p["output"], &operation, 0));
                if let Some(rows) = self.pending.remove(id) {
                    return (
                        true,
                        rows.into_iter()
                            .map(|mut row| {
                                if row.message_type == "start_worker"
                                    && let Some(target) = &worker
                                {
                                    row.recipient = target.clone();
                                }
                                if row.status == "unconfirmed" {
                                    row.status = status;
                                }
                                (row, true)
                            })
                            .collect(),
                    );
                }
                if self.outcomes.len() >= 512 {
                    self.outcomes.clear();
                }
                self.outcomes.insert(id.into(), status);
                (false, vec![])
            }
            _ => (false, vec![]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn call(name: &str, args: Value) -> Value {
        json!({"type":"response_item","payload":{"type":"function_call","call_id":"c1","name":name,"arguments":args.to_string()}})
    }
    #[test]
    fn worker_receipt_requires_the_matching_successful_launch_not_a_generic_reply() {
        let operation = "00000000-0000-4000-8000-0000000000ab";
        let target = "00000000-0000-4000-8000-000000000002";
        let receipt = json!({"worker":{"thread_id":target,"name":"Kiểm giao nhận"},
            "delivery":{"message_id":operation,"to":{"app":"codex","id":target},"status":"submitted"}});
        assert_eq!(
            worker_receipt(&receipt, &operation.to_uppercase(), 0).as_deref(),
            Some(target)
        );
        let wrapped = json!({"success":true,"output":receipt.to_string()});
        assert_eq!(
            worker_receipt(&wrapped, operation, 0).as_deref(),
            Some(target)
        );
        let mcp = json!({"content":[{"type":"text","text":receipt.to_string()}]});
        assert_eq!(worker_receipt(&mcp, operation, 0).as_deref(), Some(target));
        for (path, wrong) in [
            ("/delivery/to/id", json!(operation)),
            ("/delivery/to/app", json!("claude")),
            ("/delivery/message_id", json!(target)),
            ("/delivery/status", json!("failed")),
            ("/worker/thread_id", json!("Kiểm giao nhận")),
        ] {
            let mut bad = receipt.clone();
            *bad.pointer_mut(path).unwrap() = wrong;
            assert_eq!(worker_receipt(&bad, operation, 0), None, "{path}");
        }
        assert_eq!(
            worker_receipt(
                &json!({"success":false,"output":receipt.to_string()}),
                operation,
                0
            ),
            None
        );
        assert_eq!(
            worker_receipt(&json!(format!("Worker started: {target}")), operation, 0),
            None
        );
    }
    #[test]
    #[ignore = "requires two opt-in local scratch transcripts and their bridge receipt"]
    fn paired_worker_history() {
        use std::io::{BufRead, BufReader};
        let read = |key: &str| std::env::var(key).unwrap();
        let from = read("CLAUDEX_QA_SOURCE_ID");
        let to = read("CLAUDEX_QA_TARGET_ID");
        let needle = read("CLAUDEX_QA_CONTENT");
        for (key, current, direction) in [
            ("CLAUDEX_QA_SOURCE", &from, "outbound"),
            ("CLAUDEX_QA_TARGET", &to, "inbound"),
        ] {
            let mut parser = Parser {
                current: current.clone(),
                ..Default::default()
            };
            let mut seen = HashMap::new();
            let mut inserted = 0;
            for line in BufReader::new(std::fs::File::open(read(key)).unwrap()).lines() {
                let record: Value = serde_json::from_str(&line.unwrap()).unwrap();
                for (row, update) in parser.process(&record).1 {
                    if row.body.contains(&needle) && row.direction == direction {
                        if !update {
                            inserted += 1;
                        }
                        seen.insert(row.id.clone(), row);
                    }
                }
            }
            assert_eq!(seen.len(), 1, "{direction} records");
            assert_eq!(inserted, 1, "{direction} insertions");
            let row = seen.into_values().next().unwrap();
            assert_eq!(row.sender, from);
            assert_eq!(row.recipient, to);
            assert_eq!(
                row.status,
                if direction == "inbound" {
                    "received"
                } else {
                    "submitted"
                }
            );
            assert!(!row.body.contains("[Claudex peer "));
        }
    }

    #[test]
    #[ignore = "requires two local, opt-in scratch histories and their bridge receipts"]
    fn paired_desktop_history() {
        use std::io::{BufRead, BufReader};
        let read = |name: &str| std::env::var(name).expect("missing scratch parameter");
        let codex = read("CLAUDEX_QA_CODEX_ID");
        let claude = read("CLAUDEX_QA_CLAUDE_ID");
        let codes = read("CLAUDEX_QA_CODES");
        for (key, current, peer, app) in [
            ("CLAUDEX_QA_CODEX_FILE", &codex, &claude, "claude"),
            ("CLAUDEX_QA_CLAUDE_FILE", &claude, &codex, "codex"),
        ] {
            let mut parser = Parser {
                current: current.clone(),
                ..Default::default()
            };
            let mut counts = HashMap::new();
            for line in BufReader::new(std::fs::File::open(read(key)).unwrap()).lines() {
                let raw: Value = serde_json::from_str(&line.unwrap()).unwrap();
                let records = if current == &claude {
                    super::super::claude::records(&raw)
                } else {
                    vec![raw]
                };
                for record in records {
                    for (row, update) in parser.process(&record).1 {
                        let Some(code) = codes.split(',').find(|code| row.body.contains(code))
                        else {
                            continue;
                        };
                        let mut meta = row.metadata();
                        resolve_origin(&mut meta, &row.body, current);
                        let field = if row.direction == "inbound" {
                            "sender"
                        } else {
                            "recipient"
                        };
                        assert_eq!(meta[field], peer.as_str(), "{key} {code} {field}");
                        if row.direction == "inbound" {
                            if row.message_type == "terminal_peer" {
                                // Verified terminal envelopes encode the source in transport.
                                assert_eq!(
                                    row.transport,
                                    if app == "claude" { "claude" } else { "desktop" }
                                );
                            } else {
                                assert_eq!(meta["sender_app"], app);
                            }
                        }
                        let wire = json!({"who":"Chat","text":row.body,"communication":meta});
                        let model = crate::display::message(crate::display::wire(&wire).unwrap());
                        assert_eq!(
                            model.app,
                            if app == "claude" { 2 } else { 1 },
                            "wrong rendered peer badge: {key} {code} {field}"
                        );
                        if !update {
                            *counts.entry((row.direction, code)).or_insert(0usize) += 1;
                        }
                    }
                }
            }
            for code in codes.split(',') {
                for direction in ["outbound", "inbound"] {
                    assert_eq!(
                        counts.get(&(direction, code)),
                        Some(&1),
                        "{key} {code} {direction}"
                    );
                }
            }
        }
    }
    #[test]
    fn native_task_delivery_links_the_real_child_and_keeps_generic_actions() {
        let mut parser = Parser::default();
        assert!(
            !parser
                .process(&call("spawn_agent", json!({"title":"Only a title"})))
                .0
        );
        let (_, sent) = parser.process(&call(
            "spawn_agent",
            json!({"task_name":"read","message":"one task"}),
        ));
        assert_eq!(sent[0].0.body, "one task");
        let target = uuid::Uuid::new_v4().to_string();
        let (_,confirmed)=parser.process(&json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"SubAgentActivity","kind":"started","id":"c1","agent_thread_id":target}}}));
        assert!(confirmed[0].1);
        assert_eq!(confirmed[0].0.recipient, target);
        assert_eq!(confirmed[0].0.status, "submitted");
    }
    #[test]
    fn direct_traffic_keeps_lines_and_endpoints() {
        for name in [
            "collaboration.send_message",
            "functions.followup_task",
            "mcp__codex_app__send_message_to_thread",
        ] {
            let mut p = Parser {
                current: "current".into(),
                ..Default::default()
            };
            let (handled, rows) = p.process(&call(
                name,
                json!({"target":"/root/worker","message":"  first\n\nlast  "}),
            ));
            assert!(handled);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].0.body, "  first\n\nlast  ");
            assert_eq!(rows[0].0.sender, "current");
            assert_eq!(rows[0].0.recipient, "/root/worker");
            assert_eq!(rows[0].0.status, "unconfirmed");
        }
    }
    #[test]
    fn failure_updates_original_and_is_not_a_reply() {
        let mut p = Parser::default();
        p.process(&call(
            "send_message",
            json!({"target":"a","message":"hello"}),
        ));
        let(_,rows)=p.process(&json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":{"isError":true}}}));
        assert_eq!(rows[0].0.status, "failed");
        assert_eq!(rows[0].0.direction, "outbound");
        assert!(rows[0].1);
    }
    #[test]
    fn wrappers_extract_each_literal_and_ignore_examples() {
        let code = "const example=\"tools.send_message({target:'bad',message:'bad'})\"; await tools.mcp__codex_app__send_message_to_thread({threadId:'abc',prompt:'one\\nline'}); await tools.followup_task({target:'/root/a',message:\"two\\nlines\"});";
        let mut p = Parser::default();
        let (_, rows) = p.process(&call("functions.exec", json!({"code":code})));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0.body, "one\nline");
        assert_eq!(rows[1].0.body, "two\nlines");
        assert_ne!(rows[0].0.id, rows[1].0.id);
    }
    #[test]
    fn quoted_keys_and_dynamic_values_do_not_fabricate_messages() {
        let mut p = Parser::default();
        let (_, rows) = p.process(&call("functions.exec", json!({"code":r#"await tools.send_message({"target":"/root/a","message":"first\nsecond"}); await tools.send_message({target:'/root/b',message:unknown});"#})));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0.body, "first\nsecond");
        assert_eq!(rows[0].0.recipient, "/root/a");
    }
    #[test]
    fn all_inbound_agent_header_types_are_independent_messages() {
        for kind in ["MESSAGE", "NEW_TASK", "FINAL_ANSWER"] {
            let body = format!(
                "Message Type: {kind}\nTask name: /root\nSender: /root/w\nPayload:\nA\nB\n"
            );
            let row=incoming(&json!({"payload":{"type":"agent_message","author":"/root/w","recipient":"/root","content":[{"type":"text","text":body}]}}),"local").unwrap();
            assert_eq!(row.body, "A\nB\n");
            assert_eq!(row.sender, "/root/w");
            assert_eq!(row.recipient, "/root");
        }
    }
    #[test]
    fn mismatched_header_is_not_stripped_and_empty_status_is_hidden() {
        let body = "Message Type: MESSAGE\nTask name: other\nSender: fake\nPayload:\nquoted";
        let row=incoming(&json!({"payload":{"type":"agent_message","author":"real","recipient":"here","content":body}}),"here").unwrap();
        assert_eq!(row.body, body);
        assert!(incoming(&json!({"payload":{"type":"agent_status","author":"a","recipient":"b","status":"completed"}}),"b").is_none());
    }
    #[test]
    fn a_claude_session_s_own_messages_name_and_open_the_other_side() {
        let mut row = json!({"type":"claude_peer","content":"chào","sender":"","name":"Lead",
            "claude":"local_00000341-0000-4000-8000-000000000002","helper":false});
        let seen = |p: &Value| {
            let row = super::incoming_payload(p, "here").unwrap().metadata();
            ["sender_label", "transport", "sender"]
                .map(|key| row[key].as_str().unwrap_or_default().to_owned())
        };
        let local = "local_00000341-0000-4000-8000-000000000002";
        assert_eq!(seen(&row), ["Lead", "claude", local]);
        (row["claude"], row["helper"]) = (json!(""), json!(true));
        assert_eq!(seen(&row), ["Lead", "agent", ""]);
        row["sender"] = json!("00000341-0000-4000-8000-000000000003");
        assert_eq!(
            seen(&row),
            ["", "desktop", "00000341-0000-4000-8000-000000000003"]
        );
    }
    #[test]
    fn a_bridge_message_names_its_sender_not_the_borrowed_chat() {
        use super::bridge_origin::Origin;
        let resolve = |sender: &str, origin| {
            let mut metadata = json!({"sender":sender,"direction":"inbound"});
            super::apply_origin(&mut metadata, origin, "self");
            (
                metadata["sender"].as_str().unwrap().to_owned(),
                metadata["sender_label"].as_str().unwrap_or("").to_owned(),
            )
        };
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(
            resolve("self", Some(Origin::Claude("id".into(), "Main".into()))),
            pair("id", "Main")
        );
        assert_eq!(
            resolve("borrowed", Some(Origin::Claude("id".into(), "".into()))),
            pair("id", "Claude")
        );
        assert_eq!(
            resolve("borrowed", Some(Origin::Codex("real".into()))),
            pair("real", "")
        );
        assert_eq!(resolve("self", None), pair("", "chat khác"));
        assert_eq!(resolve("other", None), pair("other", ""));
    }
    #[test]
    fn delegation_uses_source_uuid_and_decodes_entities_once() {
        let body = "<codex_delegation><source_thread_id>00000341-0000-4000-8000-000000000001</source_thread_id><input>A\n&lt;B&gt; &amp;lt;</input></codex_delegation>";
        let row=incoming(&json!({"payload":{"type":"message","role":"user","content":[{"type":"input_text","text":format!("Tool output from codex_app__send_message_to_thread:\n{body}")}]}}),"target").unwrap();
        assert_eq!(row.body, "A\n<B> &lt;");
        assert_eq!(row.recipient, "target");
        assert_eq!(row.status, "received");
    }
}
