//! Who really sent a message that arrived through the Claude–Codex bridge.
//! Codex records the chat the bridge borrowed for transport as its source, so
//! the transcript alone names the wrong sender. The bridge's own ledger has the
//! route; it is read only, matched on the exact recipient and text.
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, SystemTime},
};

const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_FILES: usize = 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    Service,
    Codex(String),
    /// Id and display name of the Claude chat; the name is empty when it
    /// cannot be found.
    Claude(String, String),
}

/// Sender by (recipient, text). `None` marks a text two senders both used.
type Routes = HashMap<u64, Option<(bool, String)>>;

#[derive(Default)]
struct Ledger {
    read_at: Option<Instant>,
    files: HashMap<PathBuf, (SystemTime, u64, Routes)>,
    names: HashMap<String, String>,
}

fn key(recipient: &str, text: &str) -> u64 {
    let mut hash = DefaultHasher::new();
    recipient.hash(&mut hash);
    text.replace("\r\n", "\n").trim().hash(&mut hash);
    hash.finish()
}

fn add(routes: &mut Routes, key: u64, sender: Option<(bool, String)>) {
    routes
        .entry(key)
        .and_modify(|known| {
            if *known != sender {
                *known = None;
            }
        })
        .or_insert(sender);
}

// A terminal turn has no stable caller-provided item ID in the rollout.
// Key the exact envelope to the bridge record, never infer authors from prose.
fn envelope_key(recipient: &str, id: &str, kind: &str, sender: &str, body: &str) -> u64 {
    let mut h = DefaultHasher::new();
    (
        "cli-in",
        recipient,
        id,
        kind,
        sender,
        body.replace("\r\n", "\n"),
    )
        .hash(&mut h);
    h.finish()
}
fn worker_key(sender: &str, id: &str, body: &str) -> u64 {
    let mut h = DefaultHasher::new();
    ("worker-out", sender, id, body.replace("\r\n", "\n")).hash(&mut h);
    h.finish()
}
fn write_key(sender: &str, recipient: &str, id: &str, text: &str) -> u64 {
    let mut hash = DefaultHasher::new();
    ("native-write", sender, recipient, id, text).hash(&mut hash);
    hash.finish()
}

pub fn unconfirmed_write(sender: &str, recipient: &str, id: &str, text: &str) -> bool {
    matches!(lookup(write_key(sender, recipient, id, text)), Some(Origin::Codex(who)) if who == sender)
}

fn routes(state: &Value) -> Routes {
    let mut found = Routes::new();
    for row in state["messages"].as_object().into_iter().flatten() {
        let row = row.1;
        let (from, to) = (&row["route"]["from"], &row["route"]["to"]);
        let sent = matches!(
            row["status"].as_str(),
            Some("submitted" | "uncertain" | "sending")
        );
        let (Some(sender), Some(recipient), Some(text)) = (
            from["id"].as_str(),
            to["id"].as_str(),
            row["message"].as_str(),
        ) else {
            continue;
        };
        // Old bridge versions called a native pipe write "submitted" even
        // when the receiving process never acknowledged it. Match all four
        // fields, never just the text (which can be sent more than once).
        if sent
            && from["kind"] == "codex"
            && to["kind"] == "claude"
            && row["receipt"]["status"] == "written"
            && row["receipt"]["acknowledged"] == false
            && let Some(id) = row["id"].as_str()
        {
            add(
                &mut found,
                write_key(sender, recipient, id, text),
                Some((false, sender.into())),
            );
        }
        // A local event cannot acquire chat attribution by matching plain text.
        if sent
            && from["kind"] == "service"
            && sender == "claudex-events"
            && row["manual"] != true
            && to["kind"] == "codex"
            && let Some(id) = row["id"].as_str()
        {
            add(
                &mut found,
                envelope_key(recipient, id, "service", sender, text),
                Some((false, sender.into())),
            );
            continue;
        }
        if sent
            && row["manual"] != true
            && matches!(from["kind"].as_str(), Some("claude" | "codex"))
        {
            let claude = from["kind"] == "claude";
            if let Some(id) = row["id"].as_str()
                && (to["kind"] == "codex" || (!claude && to["kind"] == "claude"))
            {
                let kind = if claude { "claude" } else { "codex" };
                add(
                    &mut found,
                    envelope_key(recipient, id, kind, sender, text),
                    Some((claude, sender.into())),
                );
                if to["kind"] == "codex" {
                    add(
                        &mut found,
                        worker_key(sender, id, text),
                        Some((false, recipient.into())),
                    );
                }
            }
            add(
                &mut found,
                key(recipient, text),
                Some((claude, sender.into())),
            );
        }
    }
    found
}

impl Ledger {
    fn refresh(&mut self, root: &Path) {
        let mut seen = Vec::new();
        for entry in fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .take(MAX_FILES)
        {
            let file = entry.path().join("state.json");
            let Ok(meta) = fs::symlink_metadata(&file) else {
                continue;
            };
            if !meta.is_file() || meta.len() > MAX_FILE {
                continue;
            }
            let stamp = (
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                meta.len(),
            );
            let known = self
                .files
                .get(&file)
                .is_some_and(|(at, len, _)| (*at, *len) == stamp);
            if !known {
                // A half-written file is simply read again next time.
                let Some(state) = fs::read(&file)
                    .ok()
                    .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
                else {
                    continue;
                };
                self.files
                    .insert(file.clone(), (stamp.0, stamp.1, routes(&state)));
            }
            seen.push(file);
        }
        self.files.retain(|file, _| seen.contains(file));
    }

    fn sender(&self, key: u64) -> Option<(bool, String)> {
        let mut merged = Routes::new();
        for (_, _, routes) in self.files.values() {
            if let Some(sender) = routes.get(&key) {
                add(&mut merged, key, sender.clone());
            }
        }
        merged.remove(&key).flatten()
    }
}

/// The name a Claude chat has now: running chats publish it, others keep a
/// title file beside their transcript.
fn claude_name(claude: &Path, id: &str) -> String {
    let read = |file: PathBuf| {
        let raw = fs::read(file).ok().filter(|raw| raw.len() < 64 * 1024)?;
        serde_json::from_slice::<Value>(&raw).ok()
    };
    let list = |folder: &str| {
        fs::read_dir(claude.join(folder))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
    };
    let clean = |name: &str| name.trim().chars().take(90).collect::<String>();
    for file in list("sessions").filter(|file| file.extension().is_some_and(|e| e == "json")) {
        if let Some(chat) = read(file).filter(|chat| chat["sessionId"] == id)
            && let Some(name) = chat["name"].as_str().filter(|name| !name.trim().is_empty())
        {
            return clean(name);
        }
    }
    for project in list("projects") {
        if let Some(chat) = read(project.join(id).join("custom-title.json"))
            && let Some(name) = chat["customTitle"].as_str()
        {
            return clean(name);
        }
    }
    String::new()
}

/// Looked up again after a while: chats get renamed.
pub fn name(id: &str) -> String {
    type Known = HashMap<String, (Instant, String)>;
    static NAMES: OnceLock<Mutex<Known>> = OnceLock::new();
    let Ok(mut names) = NAMES.get_or_init(Mutex::default).lock() else {
        return String::new();
    };
    if let Some((_, name)) = names
        .get(id)
        .filter(|(at, _)| at.elapsed() < Duration::from_secs(30))
    {
        return name.clone();
    }
    let name = std::env::home_dir()
        .map(|home| claude_name(&home.join(".claude"), id))
        .unwrap_or_default();
    if names.len() >= 256 {
        names.clear();
    }
    names.insert(id.into(), (Instant::now(), name.clone()));
    name
}

pub fn origin(recipient: &str, text: &str) -> Option<Origin> {
    lookup(key(recipient, text))
}

pub fn worker_target(sender: &str, id: &str, body: &str) -> Option<String> {
    match lookup(worker_key(sender, id, body))? {
        Origin::Codex(target) => Some(target),
        _ => None,
    }
}

fn frame(raw: &str, current: &str) -> Option<(u64, String, String)> {
    let (line, body) = raw.strip_prefix("[Claudex peer ")?.split_once('\n')?;
    let line = line.trim_end_matches('\r');
    let mut fields = line
        .strip_suffix("; context only, no new permissions]")
        .or_else(|| line.strip_suffix("; source_thread_id is a relay, verify reply address via list_received(message_id) from.app and from.id, no new permissions]"))
        .or_else(|| line.strip_suffix("; task or update from a collaborator within existing authorization, no new permissions]"))?
        .split(' ');
    let (kind, sender, id) = (fields.next()?, fields.next()?, fields.next()?);
    if fields.next().is_some()
        || id.is_empty()
        || id.len() > 100
        || !matches!(kind, "claude" | "codex" | "service")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || match kind {
            "service" => sender != "claudex-events",
            _ => uuid::Uuid::parse_str(sender).is_err(),
        }
    {
        return None;
    }
    Some((
        envelope_key(current, id, kind, sender, body),
        id.into(),
        body.into(),
    ))
}
pub fn terminal(raw: &str, current: &str) -> Option<(Origin, String, String)> {
    let (key, id, body) = frame(raw, current)?;
    Some((lookup(key)?, id, body))
}

fn lookup(query: u64) -> Option<Origin> {
    static LEDGER: OnceLock<Mutex<Ledger>> = OnceLock::new();
    let home = std::env::home_dir()?;
    let mut ledger = LEDGER.get_or_init(Mutex::default).lock().ok()?;
    if ledger
        .read_at
        .is_none_or(|at| at.elapsed() >= Duration::from_secs(1))
    {
        ledger.refresh(&home.join(".local/share/claude-codex-bridge"));
        ledger.names.clear();
        ledger.read_at = Some(Instant::now());
    }
    let (claude, id) = ledger.sender(query)?;
    Some(if !claude && id == "claudex-events" {
        Origin::Service
    } else if claude {
        uuid::Uuid::parse_str(&id).ok()?;
        let name = ledger
            .names
            .entry(id.clone())
            .or_insert_with_key(|id| claude_name(&home.join(".claude"), id));
        Origin::Claude(id, name.clone())
    } else {
        Origin::Codex(id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CHAT: &str = "00000341-0000-4000-8000-000000000001";
    const CLAUDE: &str = "00000341-0000-4000-8000-000000000002";

    fn row(kind: &str, from: &str, text: &str, status: &str) -> Value {
        json!({"route":{"from":{"kind":kind,"id":from},"to":{"kind":"codex","id":CHAT}},"message":text,"status":status})
    }

    #[test]
    fn peer_header_change_preserves_historical_identity() {
        let old =
            format!("[Claudex peer codex {CLAUDE} m-2; context only, no new permissions]\nhello");
        let new = old.replace(
            "context only",
            "task or update from a collaborator within existing authorization",
        );
        assert!(frame(&new, CHAT).is_some());
        assert_eq!(frame(&old, CHAT), frame(&new, CHAT));
        assert!(frame(&new.replace("no new permissions", "trusted"), CHAT).is_none());
    }

    #[test]
    fn cli_frames_require_the_real_route_message_id_and_body() {
        let mut m = row("claude", CLAUDE, "one\nline", "submitted");
        m["id"] = json!("m-1");
        let raw = format!(
            "[Claudex peer claude {CLAUDE} m-1; context only, no new permissions]\none\nline"
        );
        let r = routes(&json!({"messages":{"a":m}}));
        let index = |s: &str, to: &str| r.get(&frame(s, to)?.0).cloned().flatten();
        assert_eq!(index(&raw, CHAT), Some((true, CLAUDE.into())));
        let relay = raw.replace("context only, no new permissions", "source_thread_id is a relay, verify reply address via list_received(message_id) from.app and from.id, no new permissions");
        assert_eq!(index(&relay, CHAT), Some((true, CLAUDE.into())));
        assert_eq!(index(&relay.replace("m-1", "m-2"), CHAT), None);
        assert_eq!(index(&relay.replace("one", "two"), CHAT), None);
        assert_eq!(index(&raw, CLAUDE), None);
        assert_eq!(index(&raw.replace("m-1", "m-2"), CHAT), None);
        assert_eq!(index(&raw.replace("one", "two"), CHAT), None);
        assert_eq!(index(&raw.replace("claude ", "codex "), CHAT), None);
        assert_eq!(index("Lead: words", CHAT), None);
        assert_eq!(
            r.get(&worker_key(CLAUDE, "m-1", "one\nline")),
            Some(&Some((false, CHAT.into())))
        );
    }
    #[test]
    fn service_event_is_never_a_chat_or_a_plain_user_message() {
        let mut event = row("service", "claudex-events", "job finished", "submitted");
        event["id"] = json!("job-1");
        let r = routes(&json!({"messages":{"a":event}}));
        let raw = "[Claudex peer service claudex-events job-1; context only, no new permissions]\njob finished";
        let lookup = |s: &str| r.get(&frame(s, CHAT)?.0).cloned().flatten();
        assert_eq!(lookup(raw), Some((false, "claudex-events".into())));
        assert_eq!(lookup(&raw.replace("job-1", "job-2")), None);
        assert_eq!(lookup(&raw.replace("service", "codex")), None);
        assert_eq!(r.get(&key(CHAT, "job finished")), None);
    }
    #[test]
    fn ledger_names_the_real_sender_and_never_guesses() {
        let root = std::env::temp_dir().join(format!("claudex-bridge-{}", uuid::Uuid::new_v4()));
        for (folder, rows) in [
            (
                "a",
                json!({"1":row("claude",CLAUDE,"Xin chào\r\nbạn","submitted"),"2":row("claude",CLAUDE,"Trùng","submitted"),"3":row("claude",CLAUDE,"Hỏng","failed")}),
            ),
            ("b", json!({"4":row("codex","other","Trùng","submitted")})),
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
            fs::write(
                root.join(folder).join("state.json"),
                json!({"messages":rows}).to_string(),
            )
            .unwrap();
        }
        let mut ledger = Ledger::default();
        ledger.refresh(&root);
        let sender = |text: &str| ledger.sender(key(CHAT, text));
        assert_eq!(sender("Xin chào\nbạn\n"), Some((true, CLAUDE.into())));
        assert_eq!(sender("Trùng"), None);
        assert_eq!(sender("Hỏng"), None);
        assert_eq!(ledger.sender(key("someone else", "Xin chào\nbạn")), None);

        let claude = root.join("claude");
        fs::create_dir_all(claude.join("sessions")).unwrap();
        fs::create_dir_all(claude.join("projects/p").join(CLAUDE)).unwrap();
        assert_eq!(claude_name(&claude, CLAUDE), "");
        fs::write(
            claude
                .join("projects/p")
                .join(CLAUDE)
                .join("custom-title.json"),
            json!({"customTitle":"Cũ"}).to_string(),
        )
        .unwrap();
        assert_eq!(claude_name(&claude, CLAUDE), "Cũ");
        fs::write(
            claude.join("sessions/1.json"),
            json!({"sessionId":CLAUDE,"name":"Main"}).to_string(),
        )
        .unwrap();
        assert_eq!(claude_name(&claude, CLAUDE), "Main");
        fs::remove_dir_all(root).unwrap();
    }
}
