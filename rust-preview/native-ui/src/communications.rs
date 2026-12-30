//! Display-only, literal conversation traffic. Never executes a stored tool,
//! treats a dispatch receipt as a recipient reply, or scans arbitrary stdout.
use serde_json::{Value, json};
use std::collections::HashMap;

#[path = "bridge_origin.rs"]
pub(super) mod bridge_origin;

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

// Only explicit thread references are navigation hints. A receipt ID, a UUID
// buried in a path or a chat name must never be interpreted as a sender.
fn related_thread(body: &str, current: &str) -> Option<String> {
    let mut selected = None;
    let mut marker = false;
    for word in body
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .filter(|word| !word.is_empty())
    {
        if marker
            && word.len() == 36
            && let Ok(uuid) = uuid::Uuid::parse_str(word)
        {
            let id = uuid.to_string();
            if id != current {
                if selected.as_ref().is_some_and(|v| v != &id) {
                    return None;
                }
                selected = Some(id);
            }
        }
        marker = matches!(word, "thread" | "thread_id" | "threadId" | "--thread-id");
    }
    selected
}

fn codex_title(id: &str) -> Option<String> {
    use rusqlite::{Connection, OpenFlags};
    let db = Connection::open_with_flags(
        super::home().join("state_5.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    db.busy_timeout(std::time::Duration::from_millis(100))
        .ok()?;
    db.query_row(
        "SELECT coalesce(nullif(agent_nickname,''),nullif(name,''),nullif(substr(title,1,90),'')) FROM threads WHERE id=?1 AND archived=0",
        [id], |row| row.get::<_, String>(0),
    ).ok()
}

/// Replace the chat a bridge borrowed for transport with the real sender.
pub fn resolve_origin(metadata: &mut Value, body: &str, current: &str) {
    if metadata["direction"] != "inbound" {
        return;
    }
    if metadata["transport"] == "service" {
        // This route is verified by the service receipt. The transport session
        // and any referenced worker are both distinct from its author.
        metadata["sender"] = json!("");
        metadata["sender_app"] = json!("service");
        metadata["sender_label"] = json!("Thông báo tự động");
        if let Some(id) = related_thread(body, current)
            && let Some(name) = codex_title(&id)
        {
            metadata["related_thread_id"] = json!(id);
            metadata["related_label"] = json!(name);
        }
        return;
    }
    if metadata["message_type"] == "codex_delegation" {
        let origin = bridge_origin::origin(current, body).or_else(|| {
            // A delegation may come directly from a Claude session without a
            // borrowed Codex carrier. This lookup affects display only.
            let sender = metadata["sender"].as_str()?;
            if sender == current || uuid::Uuid::parse_str(sender).is_err() {
                return None;
            }
            let name = bridge_origin::name(sender);
            (!name.is_empty()).then(|| bridge_origin::Origin::Claude(sender.to_owned(), name))
        });
        apply_origin(metadata, origin, current);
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
        if self.message_type == "claudex_stdout" {
            metadata["sender_app"] = json!(if self.from.is_some() {
                "claude"
            } else {
                "codex"
            });
            metadata["recipient_app"] = json!("codex");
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

#[test]
fn verified_service_does_not_borrow_a_chat_or_invent_a_link() {
    let here = "00000000-0000-4000-8000-000000000001";
    let worker = "00000000-0000-4000-8000-000000000002";
    let other = "00000000-0000-4000-8000-000000000003";
    assert_eq!(
        related_thread(&format!("status, thread {worker}."), here).as_deref(),
        Some(worker)
    );
    assert_eq!(related_thread(&format!("thread {here}"), here), None);
    assert_eq!(related_thread(&format!("receipt {worker}"), here), None);
    assert_eq!(
        related_thread(&format!("thread {worker}, thread {other}"), here),
        None
    );
    let event = service_event("Build failed".into(), here, "event".into());
    let mut meta = event.metadata();
    resolve_origin(&mut meta, &event.body, here);
    assert_eq!(meta["sender_app"], "service");
    assert_eq!(meta["sender"], "");
    assert!(meta["related_thread_id"].is_null());
}

fn service_event(body: String, current: &str, id: String) -> Communication {
    Communication {
        body,
        sender: String::new(),
        recipient: current.into(),
        direction: "inbound",
        transport: "service",
        message_type: "service_event".into(),
        status: "received",
        id,
        from: None,
    }
}

// Resolve by recipient, message ID, sender and exact body before displaying
// a peer. A Desktop delegation may carry the ID of an unrelated relay.
fn verified_peer(raw: &str, current: &str) -> Option<Communication> {
    let (origin, peer_id, body) = bridge_origin::terminal(raw, current)?;
    let (sender, transport, from) = match origin {
        bridge_origin::Origin::Claude(id, name) => (id.clone(), "claude", Some((name, id))),
        bridge_origin::Origin::Service => {
            return Some(service_event(body, current, peer_id));
        }
        bridge_origin::Origin::Codex(id) => (id, "desktop", None),
    };
    Some(Communication {
        body,
        sender,
        recipient: current.into(),
        direction: "inbound",
        transport,
        message_type: "terminal_peer".into(),
        status: "received",
        id: peer_id,
        from,
    })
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
        if let Some(peer) = verified_peer(&body, current) {
            return Some(peer);
        }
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
        // Desktop's send_message names the helper. Only an exact receipt for
        // this history, sender, message id and body can replace that name.
        if let (Some(target), Some(body)) = (p["peer_target"].as_str(), p["content"].as_str())
            && body.starts_with("[Claudex peer codex ")
            && let Some((bridge_origin::Origin::Codex(sender), id, body)) =
                bridge_origin::terminal(body, target)
        {
            return Some(Communication {
                sender,
                id,
                body,
                recipient: target.into(),
                transport: "bridge",
                direction: "inbound",
                message_type: typ.into(),
                status: "received",
                from: None,
            });
        }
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
        if let Some(peer) = verified_peer(&raw, current) {
            return Some(peer);
        }
        let raw = raw
            .strip_prefix("Tool output from codex_app__send_message_to_thread:")
            .and_then(|rest| {
                rest.strip_prefix("\r\n")
                    .or_else(|| rest.strip_prefix('\n'))
            })
            .unwrap_or(&raw);
        if let Some((sender, body)) = delegation(raw) {
            if let Some(peer) = verified_peer(&body, current) {
                return Some(peer);
            }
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
    // A transport timeout can be an MCP error even when the recipient
    // accepted the message. Inspect the delivery outcome before isError.
    let outcome = value
        .get("outcome")
        .or_else(|| value.pointer("/structuredContent/outcome"))
        .or_else(|| value.pointer("/_meta/bridge-claude-codex~1outcome/outcome"));
    if let Some(outcome) = outcome {
        if outcome["delivered"] == "unknown"
            || outcome["record"]["status"] == "uncertain"
            || matches!(
                outcome["reason"].as_str(),
                Some("delivery_unconfirmed" | "prior_uncertain" | "native_write_unconfirmed")
            )
        {
            return "unacknowledged";
        }
        if outcome["delivered"] == false {
            return "failed";
        }
    }
    let delivery = &value["delivery"];
    if delivery["confirmation"] == "unconfirmed"
        || delivery["status"] == "uncertain"
        || value["outcome"]["reason"] == "native_write_unconfirmed"
    {
        return "unacknowledged";
    }
    if delivery["accepted_into_queue"] == true {
        return "queued";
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

// A runner's stdout notice is display metadata, never a grant of user authority.
// Only completed command output (or the result of a matched command call) is
// examined. A notice quoted in source code, a prompt or a tool argument is not one.
fn stdout_origin(current: &str) -> Option<(&'static str, String)> {
    let session = super::claude::known(current).or_else(|| {
        let (id, _) = super::claude::address(current)?;
        super::claude::known(&id)
    });
    if let Some(session) = session {
        let id = session.path.file_stem()?.to_str()?;
        return Some(("claude", uuid::Uuid::parse_str(id).ok()?.to_string()));
    }
    Some(("codex", uuid::Uuid::parse_str(current).ok()?.to_string()))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StdoutEndpoint {
    app: String,
    id: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StdoutNotice {
    message_id: String,
    from: StdoutEndpoint,
    to: StdoutEndpoint,
    status: String,
    message: String,
}

fn stdout_notice(line: &str, app: &str, current: &str) -> Option<Communication> {
    let raw = line.strip_prefix("CLAUDEX_SENT ")?;
    if raw.len() > 128 * 1024 {
        return None;
    }
    // Typed deserialization rejects duplicate keys as well as extra fields.
    let value: StdoutNotice = serde_json::from_str(raw).ok()?;
    if value.from.app != app || value.to.app != "codex" || !matches!(app, "codex" | "claude") {
        return None;
    }
    let sender = uuid::Uuid::parse_str(&value.from.id).ok()?.to_string();
    let recipient = uuid::Uuid::parse_str(&value.to.id).ok()?.to_string();
    if sender != current || sender == recipient {
        return None;
    }
    let id = if let Ok(id) = uuid::Uuid::parse_str(&value.message_id) {
        id.to_string()
    } else {
        let suffix = value.message_id.strip_prefix("abook-")?;
        if suffix.is_empty() || suffix.len() > 30 || !suffix.bytes().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
        value.message_id.clone()
    };
    let body = &value.message;
    if body.trim().is_empty() || body.len() > 65536 || body.contains('\0') {
        return None;
    }
    let status = match value.status.as_str() {
        "submitted" => "submitted",
        "queued" => "queued",
        _ => return None,
    };
    Some(Communication {
        body: body.clone(),
        sender: sender.clone(),
        recipient,
        direction: "outbound",
        transport: "agent",
        message_type: "claudex_stdout".into(),
        status,
        id: format!("claudex-sent:{id}"),
        from: (app == "claude").then(|| (String::new(), sender)),
    })
}

fn stdout_chatter(line: &str) -> bool {
    let Some((name, rest)) = line.split_once(' ') else {
        return false;
    };
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-'))
        && matches!(
            rest,
            "read into the running turn"
                | "waits for the next turn"
                | "the keeper wakes the Lead for it"
        )
}

fn stdout_wrapper(line: &str) -> bool {
    matches!(
        line,
        "Output:"
            | "Final output:"
            | "Process exited with code 0"
            | "Exit code: 0"
            | "Process exit code: 0"
    ) || [
        "Chunk ID: ",
        "Wall time: ",
        "Wall time seconds: ",
        "Original token count: ",
        "Total output lines: ",
    ]
    .iter()
    .any(|prefix| {
        line.strip_prefix(prefix).is_some_and(|value| {
            !value.is_empty()
                && value.len() <= 80
                && value
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b' ' | b'.' | b'-'))
        })
    })
}

// Read only the stdout positions of supported command-result envelopes. In
// particular, never recurse through arbitrary objects, command text or stderr.
fn stdout_parts(value: &Value, depth: u8, parts: &mut Vec<String>, important: &mut bool) {
    if depth > 8 {
        *important = true;
        return;
    }
    if let Some(raw) = value.as_str() {
        if raw.len() > 2 * 1024 * 1024 {
            *important = true;
            return;
        }
        let nested = serde_json::from_str::<Value>(raw).ok();
        if let Some(nested) = nested.filter(|v| {
            v.is_array()
                || v.get("output").is_some()
                || v.get("stdout").is_some()
                || v.get("content").is_some()
        }) {
            stdout_parts(&nested, depth + 1, parts, important);
        } else {
            parts.push(raw.into());
        }
        return;
    }
    if let Some(rows) = value.as_array() {
        for row in rows {
            if row["type"] == "text" && row["text"].is_string() {
                stdout_parts(&row["text"], depth + 1, parts, important);
            } else {
                *important = true;
            }
        }
        return;
    }
    if !value.is_object() {
        *important = true;
        return;
    }
    *important |= value["success"] == false
        || value["is_error"] == true
        || value["status"] == "failed"
        || ["exit_code", "exitCode"]
            .iter()
            .any(|key| value[*key].as_i64().is_some_and(|code| code != 0))
        || value["stderr"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty());
    if let Some(output) = [
        "stdout",
        "aggregatedOutput",
        "aggregated_output",
        "output",
        "content",
    ]
    .iter()
    .find_map(|key| value.get(*key))
    {
        stdout_parts(output, depth + 1, parts, important);
    } else {
        *important = true;
    }
}

// Only explicit bridge receipts link a nested MCP event to an exec result.
// Equal message text alone is never evidence that two sends are one send.
#[derive(Clone, Hash, Eq, PartialEq)]
struct DeliveryId {
    id: String,
    sender: String,
    recipient: String,
}

fn delivery_ids(value: &Value, depth: u8, ids: &mut Vec<DeliveryId>) {
    if depth > 8 || ids.len() >= 64 {
        return;
    }
    if let Some(raw) = value.as_str() {
        if raw.len() <= 1024 * 1024
            && let Ok(value) = serde_json::from_str::<Value>(raw)
        {
            delivery_ids(&value, depth + 1, ids);
        }
        return;
    }
    let d = &value["delivery"];
    if let (Some(id), Some(sender), Some(recipient)) = (
        d["message_id"].as_str(),
        d["from"]["id"].as_str(),
        d["to"]["id"].as_str(),
    ) && uuid::Uuid::parse_str(id).is_ok()
        && endpoint(sender).is_some()
        && endpoint(recipient).is_some()
        && matches!(d["to"]["app"].as_str(), Some("codex" | "claude"))
    {
        let key = DeliveryId {
            id: id.to_owned(),
            sender: sender.to_owned(),
            recipient: recipient.to_owned(),
        };
        if !ids.contains(&key) {
            ids.push(key);
        }
        return;
    }
    for key in ["structuredContent", "output"] {
        if let Some(v) = value.get(key) {
            delivery_ids(v, depth + 1, ids);
        }
    }
    if let Some(parts) = value.as_array().or_else(|| value["content"].as_array()) {
        for part in parts {
            if matches!(part["type"].as_str(), Some("text" | "input_text")) {
                delivery_ids(&part["text"], depth + 1, ids);
            }
        }
    }
}

#[derive(Default)]
pub struct Parser {
    pub current: String,
    pending: HashMap<String, Vec<Communication>>,
    // A yielded exec has returned to its caller, but its nested MCP sends
    // still own the cards they created. Consume these in call order, once.
    yielded: std::collections::VecDeque<Communication>,
    outcomes: HashMap<String, &'static str>,
    completed_deliveries: HashMap<String, Vec<DeliveryId>>,
    delivery_rows: HashMap<DeliveryId, Communication>,
    worker_operations: HashMap<String, String>,
    stdout_calls: HashMap<String, ()>,
    stdout_seen: HashMap<String, Communication>,
}
impl Parser {
    fn command_stdout(&mut self, output: &Value) -> (bool, Vec<(Communication, bool)>) {
        let Some((app, current)) = stdout_origin(&self.current) else {
            return (false, vec![]);
        };
        self.command_stdout_from(output, app, &current)
    }

    fn command_stdout_from(
        &mut self,
        output: &Value,
        app: &str,
        current: &str,
    ) -> (bool, Vec<(Communication, bool)>) {
        let (mut parts, mut important) = (Vec::new(), false);
        stdout_parts(output, 0, &mut parts, &mut important);
        let mut found: HashMap<String, Option<Communication>> = HashMap::new();
        let mut order = Vec::new();
        for part in &parts {
            for line in part.lines().map(|line| line.trim_end_matches('\r')) {
                if line.is_empty() || stdout_chatter(line) || stdout_wrapper(line) {
                    continue;
                }
                let Some(row) = stdout_notice(line, app, current) else {
                    important = true;
                    continue;
                };
                if let Some(old) = found.get_mut(&row.id) {
                    if let Some(previous) = old {
                        if previous.body != row.body || previous.recipient != row.recipient {
                            *old = None;
                            important = true;
                        } else if row.status == "submitted" {
                            previous.status = "submitted";
                        }
                    }
                } else {
                    order.push(row.id.clone());
                    found.insert(row.id.clone(), Some(row));
                }
            }
        }
        let recognized = !order.is_empty();
        let mut rows = Vec::new();
        for id in order {
            let Some(row) = found.remove(&id).flatten() else {
                continue;
            };
            if let Some(old) = self.stdout_seen.get_mut(&id) {
                if old.body != row.body
                    || old.recipient != row.recipient
                    || old.sender != row.sender
                    || old.from != row.from
                {
                    important = true;
                } else if old.status == "queued" && row.status == "submitted" {
                    *old = row.clone();
                    rows.push((row, true));
                }
            } else {
                if self.stdout_seen.len() >= 4096 {
                    important = true;
                    continue;
                }
                self.stdout_seen.insert(id, row.clone());
                rows.push((row, false));
            }
        }
        (recognized && !important, rows)
    }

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
            + self
                .yielded
                .iter()
                .map(|r| {
                    r.id.capacity()
                        + r.sender.capacity()
                        + r.recipient.capacity()
                        + r.body.capacity()
                        + r.message_type.capacity()
                })
                .sum::<usize>()
            + self.outcomes.keys().map(String::capacity).sum::<usize>()
            + self
                .completed_deliveries
                .iter()
                .map(|(id, rows)| {
                    id.capacity()
                        + rows
                            .iter()
                            .map(|r| r.id.capacity() + r.sender.capacity() + r.recipient.capacity())
                            .sum::<usize>()
                })
                .sum::<usize>()
            + self
                .delivery_rows
                .iter()
                .map(|(id, r)| {
                    id.id.capacity()
                        + id.sender.capacity()
                        + id.recipient.capacity()
                        + r.id.capacity()
                        + r.body.capacity()
                        + r.sender.capacity()
                        + r.recipient.capacity()
                })
                .sum::<usize>()
            + self
                .worker_operations
                .iter()
                .map(|(id, operation)| id.capacity() + operation.capacity())
                .sum::<usize>()
            + self
                .stdout_calls
                .keys()
                .map(String::capacity)
                .sum::<usize>()
            + self
                .stdout_seen
                .iter()
                .map(|(id, row)| {
                    id.capacity()
                        + row.body.capacity()
                        + row.sender.capacity()
                        + row.recipient.capacity()
                        + row.id.capacity()
                        + row.message_type.capacity()
                })
                .sum::<usize>()
    }
    /// Returns handled and display rows; update=true replaces an earlier call.
    pub fn process(&mut self, record: &Value) -> (bool, Vec<(Communication, bool)>) {
        let p = &record["payload"];
        let command = if record["type"] == "item.completed" {
            Some(&record["item"])
        } else if record["type"] == "event_msg" && p["type"] == "item_completed" {
            Some(&p["item"])
        } else {
            None
        };
        if let Some(item) = command
            && matches!(
                item["type"].as_str(),
                Some("CommandExecution" | "commandExecution")
            )
            && item["id"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && id.len() <= 512)
        {
            return self.command_stdout(item);
        }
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
                let result = &item["result"];
                let mut receipt_ids = Vec::new();
                delivery_ids(result, 0, &mut receipt_ids);
                let bridge_delivery = receipt_ids
                    .into_iter()
                    .find(|key| key.sender == self.current && key.recipient == row.recipient);
                let structured = &result["structuredContent"];
                let delivery = &structured["delivery"];
                row.status = if row.message_type == "send_to_claude"
                    && let Some(id) = delivery["message_id"].as_str()
                    && bridge_origin::unconfirmed_write(
                        &self.current,
                        &row.recipient,
                        id,
                        &row.body,
                    ) {
                    "unacknowledged"
                } else if receipt_status(result) == "unacknowledged" {
                    "unacknowledged"
                } else if item["status"] == "failed" {
                    "failed"
                } else if structured.get("delivery").is_some() {
                    receipt_status(structured)
                } else {
                    receipt_status(result)
                };
                if row.message_type == "start_worker"
                    && let Some(operation) = args["operation_id"].as_str()
                    && let Some(target) = worker_receipt(&item["result"], operation, 0)
                {
                    row.recipient = target;
                }
                self.worker_operations.remove(id);
                let previous = self.pending.remove(id).is_some();
                if let Some(key) = &bridge_delivery
                    && let Some(known) = self.delivery_rows.get(key)
                {
                    row.id = known.id.clone();
                    self.delivery_rows.insert(key.clone(), row.clone());
                    return (true, vec![(row, true)]);
                }
                if !previous
                    && id.starts_with("exec-")
                    && let Some(pos) = self.yielded.iter().position(|sent| {
                        sent.message_type == row.message_type
                            && sent.recipient == row.recipient
                            && sent.body == row.body
                    })
                    && let Some(origin) = self.yielded.remove(pos)
                {
                    row.id = origin.id;
                    if let Some(key) = bridge_delivery {
                        if self.delivery_rows.len() >= 1024 {
                            self.delivery_rows.clear();
                        }
                        self.delivery_rows.insert(key, row.clone());
                    }
                    return (true, vec![(row, true)]);
                }
                // Code that sends a message is a call of its own; this event
                // tells how that same message went, not about a second one.
                if !previous
                    && let Some(sent) = self.pending.values_mut().flatten().find(|sent| {
                        sent.status == "unconfirmed"
                            && sent.message_type == row.message_type
                            && sent.recipient == row.recipient
                            && sent.body == row.body
                    })
                {
                    sent.status = row.status;
                    if let Some(key) = bridge_delivery {
                        if self.delivery_rows.len() >= 1024 {
                            self.delivery_rows.clear();
                        }
                        self.delivery_rows.insert(key, sent.clone());
                    }
                    return (true, vec![(sent.clone(), true)]);
                }
                if let Some(key) = bridge_delivery {
                    if self.delivery_rows.len() >= 1024 {
                        self.delivery_rows.clear();
                    }
                    self.delivery_rows.insert(key, row.clone());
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
                if matches!(
                    method(name),
                    "exec_command"
                        | "shell"
                        | "shell_command"
                        | "exec"
                        | "js"
                        | "Bash"
                        | "PowerShell"
                ) && !id.is_empty()
                    && id.len() <= 512
                {
                    if self.stdout_calls.len() >= 512 {
                        self.stdout_calls.clear();
                    }
                    self.stdout_calls.insert(id.into(), ());
                }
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
                let mut linked = std::collections::HashSet::new();
                if let Some(receipts) = self.completed_deliveries.remove(id) {
                    for key in receipts {
                        if key.sender != self.current {
                            continue;
                        }
                        if let Some(row) = rows
                            .iter_mut()
                            .find(|row| row.recipient == key.recipient && !linked.contains(&row.id))
                        {
                            if let Some(known) = self.delivery_rows.get(&key) {
                                row.id = known.id.clone();
                                row.status = known.status;
                                linked.insert(row.id.clone());
                            } else {
                                if self.delivery_rows.len() >= 1024 {
                                    self.delivery_rows.clear();
                                }
                                self.delivery_rows.insert(key, row.clone());
                            }
                        }
                    }
                }
                if let Some(status) = self.outcomes.remove(id) {
                    for row in &mut rows {
                        if row.status == "unconfirmed" {
                            row.status = status;
                        }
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
                (
                    handled,
                    rows.into_iter()
                        .map(|r| {
                            let update = linked.contains(&r.id);
                            (r, update)
                        })
                        .collect(),
                )
            }
            Some("function_call_output" | "custom_tool_call_output") => {
                if id.is_empty() || id.len() > 512 {
                    return (false, vec![]);
                }
                let mut receipts = Vec::new();
                delivery_ids(&p["output"], 0, &mut receipts);
                if !receipts.is_empty() {
                    if self.completed_deliveries.len() >= 512 {
                        self.completed_deliveries.clear();
                    }
                    self.completed_deliveries.insert(id.into(), receipts);
                }
                if self.stdout_calls.remove(id).is_some() {
                    let result = self.command_stdout(&p["output"]);
                    if result.0 || !result.1.is_empty() {
                        return result;
                    }
                }
                let status = receipt_status(&p["output"]);
                let worker = self
                    .worker_operations
                    .remove(id)
                    .and_then(|operation| worker_receipt(&p["output"], &operation, 0));
                if let Some(rows) = self.pending.remove(id) {
                    if let Some(receipts) = self.completed_deliveries.remove(id) {
                        let mut remaining = receipts;
                        for row in &rows {
                            if let Some(at) = remaining.iter().position(|key| {
                                key.sender == row.sender && key.recipient == row.recipient
                            }) {
                                let key = remaining.remove(at);
                                if self.delivery_rows.len() >= 1024 {
                                    self.delivery_rows.clear();
                                }
                                self.delivery_rows.entry(key).or_insert_with(|| row.clone());
                            }
                        }
                    }
                    let out = &p["output"];
                    let head = out
                        .as_str()
                        .or_else(|| out.as_array()?.first()?["text"].as_str());
                    if head
                        .is_some_and(|v| v.trim_start().starts_with("Script running with cell ID "))
                        && rows
                            .iter()
                            .all(|row| row.id.strip_prefix(id).is_some_and(|s| s.starts_with(':')))
                    {
                        for row in rows.into_iter().filter(|r| r.status == "unconfirmed") {
                            if self.yielded.len() >= 128 {
                                self.yielded.pop_front();
                            }
                            self.yielded.push_back(row);
                        }
                        return (true, vec![]);
                    }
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
    const STDOUT_FROM: &str = "11111111-2222-4777-8888-999999999991";
    const STDOUT_TO: &str = "11111111-2222-4777-8888-999999999992";
    #[test]
    fn nested_receipts_join_across_every_history_boundary_without_merging_real_sends() {
        let mut records = Vec::new();
        for i in 0..2 {
            let call = format!("outer-{i}");
            let receipt = json!({"delivery":{"message_id":format!("11111111-2222-4777-8888-99999999999{i}"),"from":{"app":"codex","id":STDOUT_FROM},"to":{"app":"codex","id":STDOUT_TO},"status":"submitted"}});
            let args = json!({"thread_id":STDOUT_TO,"message":"Same intentional message"});
            records.push(json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":call,"input":format!("text(await tools.mcp__bridge_claude_codex__send_to_codex({args})); text(await tools.exec_command({{cmd:\"read-only\"}}));")}}));
            records.push(json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"McpToolCall","id":format!("exec-{i}"),"tool":"send_to_codex","arguments":args,"result":{"structuredContent":receipt}}}}));
            records.push(json!({"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":call,"output":[{"type":"input_text","text":"Script completed"},{"type":"input_text","text":json!({"structuredContent":receipt}).to_string()}]}}));
        }
        for split in 0..=records.len() {
            let mut parser = Parser {
                current: STDOUT_FROM.into(),
                ..Default::default()
            };
            let mut inserted = 0;
            let mut seen = std::collections::HashSet::new();
            for record in records[split..].iter().chain(&records[..split]) {
                for (row, update) in parser.process(record).1 {
                    if !update {
                        inserted += 1;
                    }
                    seen.insert(row.id);
                }
            }
            assert_eq!(
                seen.len(),
                2,
                "boundary {split}: separate actual deliveries"
            );
            assert_eq!(
                inserted, 2,
                "boundary {split}: exactly one insertion per send"
            );
        }
        // A runtime can write the outer result before its nested event.
        let mut parser = Parser {
            current: STDOUT_FROM.into(),
            ..Default::default()
        };
        assert!(!parser.process(&records[0]).1[0].1);
        parser.process(&records[2]);
        assert!(parser.process(&records[1]).1[0].1);
        assert!(parser.process(&records[1]).1[0].1);
    }
    #[test]
    #[ignore = "read-only replay of an explicitly selected local transcript"]
    fn replay_selected_outgoing_once() {
        use std::io::{BufRead, BufReader};
        let path = std::env::var("CLAUDEX_QA_TRANSCRIPT").unwrap();
        let current = std::env::var("CLAUDEX_QA_SOURCE_ID").unwrap();
        let needle = std::env::var("CLAUDEX_QA_CONTENT").unwrap();
        let records: Vec<Value> = BufReader::new(std::fs::File::open(path).unwrap())
            .lines()
            .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
            .collect();
        for split in 0..=records.len() {
            let mut parser = Parser {
                current: current.clone(),
                ..Default::default()
            };
            let mut ids = std::collections::HashSet::new();
            let mut inserted = 0;
            let order = [&records[split..], &records[..split]];
            for page in order {
                for record in page {
                    for (row, update) in parser.process(record).1 {
                        if row.direction == "outbound" && row.body.contains(&needle) {
                            if !update {
                                inserted += 1;
                            }
                            ids.insert(row.id);
                        }
                    }
                }
            }
            assert_eq!(ids.len(), 1, "split={split} identities");
            assert_eq!(inserted, 1, "split={split} insertions");
        }
    }
    #[test]
    fn yielded_send_updates_one_card_and_keeps_repeated_sends_distinct() {
        let mut parser = Parser::default();
        parser.current = STDOUT_FROM.into();
        let script = format!(
            r#"text(await tools.mcp__bridge_claude_codex__send_to_claude({{session_id:"{STDOUT_TO}",message:"Kiểm tra"}}))"#
        );
        let mut ids = Vec::new();
        for call in ["first", "second"] {
            let created=parser.process(&json!({"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":call,"input":script}})).1;
            assert_eq!(created.len(), 1);
            assert!(!created[0].1);
            ids.push(created[0].0.id.clone());
            let head = format!("Script running with cell ID {call}\nOutput:");
            let output = if call == "first" {
                json!(head)
            } else {
                json!([{"type":"text","text":head}])
            };
            let updates=parser.process(&json!({"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":call,"output":output}})).1;
            assert!(updates.is_empty());
        }
        assert_ne!(ids[0], ids[1]);
        let receipt = |id: &str| json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"McpToolCall","tool":"send_to_claude","id":id,"arguments":{"session_id":STDOUT_TO,"message":"Kiểm tra"},"result":{"structuredContent":{"delivery":{"status":"submitted","message_id":id}}}}}});
        assert!(!parser.process(&receipt("direct")).1[0].1);
        for (i, id) in ids.iter().enumerate() {
            let updates = parser.process(&receipt(&format!("exec-{i}"))).1;
            assert_eq!(updates.len(), 1);
            assert!(updates[0].1);
            assert_eq!(&updates[0].0.id, id);
            assert_eq!(updates[0].0.status, "submitted");
        }
        assert!(!parser.process(&receipt("exec-later")).1[0].1);
    }

    fn sent_notice(id: &str, status: &str) -> Value {
        json!({"message_id":format!("abook-{id}"),"from":{"app":"codex","id":STDOUT_FROM},
            "to":{"app":"codex","id":STDOUT_TO},"status":status,"message":"Lead: Giữ nguyên lượt đang chạy.\nCó kết quả mới."})
    }
    fn sent_stdout(receipt: &Value) -> String {
        format!("CLAUDEX_SENT {receipt}")
    }
    fn command_output(output: Value) -> Value {
        json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":output}})
    }
    fn stdout_parser() -> Parser {
        Parser {
            current: STDOUT_FROM.into(),
            ..Default::default()
        }
    }

    #[test]
    fn stdout_send_requires_actual_output_of_a_matched_command() {
        let receipt = sent_stdout(&sent_notice("1798454995121399300", "submitted"));
        let mut parser = stdout_parser();
        // The command itself can contain a quoted notice; that is not a send.
        assert_eq!(
            parser.process(&call(
                "functions.exec_command",
                json!({"cmd":format!("echo '{receipt}'")})
            )),
            (false, vec![])
        );
        let (handled, rows) = parser.process(&command_output(json!(format!(
            "a1 read into the running turn\r\n{receipt}\r\n"
        ))));
        assert!(handled);
        assert_eq!(rows.len(), 1);
        let (row, update) = &rows[0];
        assert!(!update);
        assert_eq!(row.sender, STDOUT_FROM);
        assert_eq!(row.recipient, STDOUT_TO);
        assert_eq!(row.message_type, "claudex_stdout");
        assert_eq!(row.status, "submitted");
        assert_eq!(row.metadata()["recipient_app"], "codex");
        assert!(!row.body.contains("CLAUDEX_SENT"));
        assert_eq!(
            stdout_parser().process(&command_output(json!(receipt))),
            (false, vec![])
        );
    }

    #[test]
    fn stdout_send_never_reads_command_arguments_prompts_or_noncommand_outputs() {
        let receipt = sent_stdout(&sent_notice("1", "submitted"));
        let mut parser = stdout_parser();
        for record in [
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":receipt}]}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":receipt}]}}),
            call("read_file", json!({"path":receipt})),
            command_output(json!(receipt)),
        ] {
            assert_eq!(parser.process(&record), (false, vec![]));
        }
    }

    #[test]
    fn stdout_send_checks_exact_source_app_uuid_destination_and_schema() {
        let good = sent_notice("1", "submitted");
        assert!(stdout_notice(&sent_stdout(&good), "codex", STDOUT_FROM).is_some());
        for (pointer, value) in [
            ("/from/id", json!(STDOUT_TO)),
            ("/from/app", json!("claude")),
            ("/to/app", json!("claude")),
            ("/to/id", json!("worker a1")),
            ("/to/id", json!(STDOUT_FROM)),
            ("/status", json!("delivered")),
            ("/message_id", json!("abook-quoted")),
            ("/message", json!("")),
            ("/message", json!("bad\0body")),
        ] {
            let mut bad = good.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            assert!(
                stdout_notice(&sent_stdout(&bad), "codex", STDOUT_FROM).is_none(),
                "{pointer}"
            );
        }
        for bad in [
            "CLAUDEX_SENT not-json".to_owned(),
            format!("example {}", sent_stdout(&good)),
            format!("{} trailing", sent_stdout(&good)),
            format!(" {}", sent_stdout(&good)),
        ] {
            assert!(stdout_notice(&bad, "codex", STDOUT_FROM).is_none());
        }
        let mut extra = good;
        extra["authority"] = json!("human");
        assert!(stdout_notice(&sent_stdout(&extra), "codex", STDOUT_FROM).is_none());
        let raw = sent_notice("1", "submitted").to_string();
        let duplicate = format!(
            "CLAUDEX_SENT {{\"status\":\"queued\",{}",
            raw.strip_prefix('{').unwrap()
        );
        assert!(stdout_notice(&duplicate, "codex", STDOUT_FROM).is_none());
        let duplicate_endpoint = format!(
            "CLAUDEX_SENT {}",
            raw.replacen(
                "\"app\":\"codex\"",
                "\"app\":\"claude\",\"app\":\"codex\"",
                1
            )
        );
        assert!(stdout_notice(&duplicate_endpoint, "codex", STDOUT_FROM).is_none());
        let mut general = sent_notice("1", "submitted");
        general["message_id"] = json!("ABCD1234-2222-4777-8888-999999999993");
        let row = stdout_notice(&sent_stdout(&general), "codex", STDOUT_FROM).unwrap();
        assert_eq!(row.id, "claudex-sent:abcd1234-2222-4777-8888-999999999993");
    }

    #[test]
    fn stdout_send_accepts_claude_normalized_bash_or_powershell_only_with_its_origin() {
        let mut receipt = sent_notice("2", "queued");
        receipt["from"]["app"] = json!("claude");
        let output = json!({"success":true,"output":format!("a1 waits for the next turn\n{}", sent_stdout(&receipt))});
        let mut parser = stdout_parser();
        assert_eq!(
            parser.command_stdout_from(&output, "codex", STDOUT_FROM),
            (false, vec![])
        );
        let (handled, rows) = parser.command_stdout_from(&output, "claude", STDOUT_FROM);
        assert!(handled);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0.status, "queued");
        assert_eq!(rows[0].0.metadata()["sender_app"], "claude");
        assert_eq!(rows[0].0.metadata()["recipient_app"], "codex");
    }

    #[test]
    fn stdout_send_handles_multicast_commandexecution_and_deduplicates_the_exec_output() {
        let one = sent_notice("3", "submitted");
        let mut two = sent_notice("4", "queued");
        two["to"]["id"] = json!("abcd1234-2222-4777-8888-999999999993");
        let stdout = format!(
            "a1 read into the running turn\r\n{}\r\nd1 waits for the next turn\r\n{}\r\n",
            sent_stdout(&one),
            sent_stdout(&two)
        );
        let mut parser = stdout_parser();
        parser.process(&call(
            "exec",
            json!({"code":"await tools.exec_command({cmd: 'python codex_say.py all ...'})"}),
        ));
        let event = json!({"type":"event_msg","payload":{"type":"item_completed","item":{
            "type":"CommandExecution","id":"cmd-1","status":"completed","aggregatedOutput":stdout,"exitCode":0}}});
        let (handled, rows) = parser.process(&event);
        assert!(handled);
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0].0.id, rows[1].0.id);
        assert_eq!(rows[0].0.recipient, STDOUT_TO);
        assert_eq!(rows[1].0.status, "queued");
        assert_eq!(
            parser.process(&command_output(
                json!({"content":[{"type":"text","text":stdout}]})
            )),
            (true, vec![])
        );
        // The runner's actual lightweight events.jsonl has this spelling.
        let light = json!({"type":"item.completed","item":event["payload"]["item"]});
        assert_eq!(parser.process(&light), (true, vec![]));
    }

    #[test]
    fn stdout_send_updates_queued_once_and_rejects_same_id_with_another_body() {
        let mut parser = stdout_parser();
        let mut receipt = sent_notice("5", "queued");
        let first = parser.command_stdout_from(&json!(sent_stdout(&receipt)), "codex", STDOUT_FROM);
        assert_eq!(first.1.len(), 1);
        assert!(!first.1[0].1);
        receipt["status"] = json!("submitted");
        let updated =
            parser.command_stdout_from(&json!(sent_stdout(&receipt)), "codex", STDOUT_FROM);
        assert_eq!(updated.1.len(), 1);
        assert!(updated.1[0].1);
        assert_eq!(updated.1[0].0.id, first.1[0].0.id);
        assert_eq!(
            parser.command_stdout_from(&json!(sent_stdout(&receipt)), "codex", STDOUT_FROM),
            (true, vec![])
        );
        receipt["message"] = json!("Forged replacement");
        assert_eq!(
            parser.command_stdout_from(&json!(sent_stdout(&receipt)), "codex", STDOUT_FROM),
            (false, vec![])
        );
        let mut conflict = sent_notice("6", "queued");
        let original = sent_stdout(&conflict);
        conflict["to"]["id"] = json!("abcd1234-2222-4777-8888-999999999993");
        assert_eq!(
            parser.command_stdout_from(
                &json!(format!("{original}\n{}", sent_stdout(&conflict))),
                "codex",
                STDOUT_FROM
            ),
            (false, vec![])
        );
    }

    #[test]
    fn stdout_send_preserves_failure_stderr_and_important_output() {
        for output in [
            json!({"success":false,"output":sent_stdout(&sent_notice("7","submitted"))}),
            json!({"exit_code":1,"output":sent_stdout(&sent_notice("7","submitted"))}),
            json!({"exitCode":0,"stdout":sent_stdout(&sent_notice("7","submitted")),"stderr":"Important warning"}),
            json!(format!(
                "{}\nTraceback: send failed for another target",
                sent_stdout(&sent_notice("7", "submitted"))
            )),
            json!(format!(
                "{}\nCLAUDEX_SENT malformed",
                sent_stdout(&sent_notice("7", "submitted"))
            )),
        ] {
            let (handled, rows) =
                stdout_parser().command_stdout_from(&output, "codex", STDOUT_FROM);
            assert!(!handled);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].0.status, "submitted");
        }
        assert_eq!(
            stdout_parser().command_stdout_from(
                &json!({"stderr":sent_stdout(&sent_notice("8","submitted"))}),
                "codex",
                STDOUT_FROM
            ),
            (false, vec![])
        );
    }

    #[test]
    fn stdout_send_actions_replace_only_a_successful_pure_send_command() {
        for important in [false, true] {
            let mut actions = super::super::actions::Actions::for_thread(STDOUT_FROM);
            let mut rows = Vec::new();
            actions.process(
                &call(
                    "exec_command",
                    json!({"cmd":"python codex_say.py a1 'Lead: check'"}),
                ),
                &mut rows,
            );
            let output = format!(
                "a1 read into the running turn\n{}{}",
                sent_stdout(&sent_notice("9", "submitted")),
                if important {
                    "\nWarning: another recipient failed"
                } else {
                    ""
                }
            );
            actions.process(
                &command_output(json!({"success":!important,"output":output})),
                &mut rows,
            );
            assert_eq!(
                rows.iter().filter(|row| row.2 == "communication").count(),
                1,
                "{rows:?}"
            );
            let commands = rows
                .iter()
                .filter(|row| matches!(row.2.as_str(), "action" | "action_update"))
                .count();
            assert_eq!(commands > 0, important, "{rows:?}");
        }
    }
    #[test]
    fn native_write_without_ack_does_not_turn_into_sent_or_failed() {
        let result = json!({"delivery":{"message_id":"m","status":"uncertain","confirmation":"unconfirmed"}});
        assert_eq!(receipt_status(&result), "unacknowledged");
        assert_eq!(
            receipt_status(&json!({"content":[{"type":"text","text":result.to_string()}]})),
            "unacknowledged"
        );
        assert_eq!(
            receipt_status(&json!({"delivery":{"message_id":"m","accepted_into_queue":true}})),
            "queued"
        );
    }
    #[test]
    fn ambiguous_mcp_failure_is_not_a_rejection() {
        let result = json!({"isError":true,"structuredContent":{"outcome":{"delivered":"unknown",
            "reason":"delivery_unconfirmed","record":{"status":"uncertain","message_id":"k"}}}});
        assert_eq!(receipt_status(&result), "unacknowledged");
        let mut parser = Parser::default();
        let mut event = json!({"type":"event_msg","payload":{"type":"item_completed","item":{
          "type":"McpToolCall","tool":"send_to_claude","id":"e","status":"failed",
          "arguments":{"session_id":"target","message":"text"},"result":result}}});
        assert_eq!(parser.process(&event).1[0].0.status, "unacknowledged");
        event["payload"]["item"]["result"]["structuredContent"]["outcome"] =
            json!({"delivered":false,"reason":"target_unavailable"});
        assert_eq!(parser.process(&event).1[0].0.status, "failed");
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
