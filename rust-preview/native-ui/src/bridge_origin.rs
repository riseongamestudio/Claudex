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
        if sent && to["kind"] == "codex" {
            let claude = from["kind"] == "claude";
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

/// A running chat is addressed by the window that holds it, any other by its id.
pub fn link(claude: &Path, id: &str) -> String {
    let host = fs::read_dir(claude.join("sessions"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let raw = fs::read(entry.path())
                .ok()
                .filter(|raw| raw.len() < 64 * 1024)?;
            serde_json::from_slice::<Value>(&raw).ok()
        })
        .filter(|chat| chat["sessionId"] == id)
        .find_map(|chat| chat["hostSessionId"].as_str().map(str::to_owned))
        .filter(|host| {
            host.strip_prefix("local_").is_some_and(|rest| {
                (1..=64).contains(&rest.len())
                    && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        });
    host.map_or_else(
        || format!("claude://resume?session={id}"),
        |host| format!("claude://code/continue?session={host}"),
    )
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
    let (claude, id) = ledger.sender(key(recipient, text))?;
    Some(if claude {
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
        assert_eq!(
            link(&claude, CLAUDE),
            format!("claude://resume?session={CLAUDE}")
        );
        fs::write(
            claude.join("sessions/1.json"),
            json!({"sessionId":CLAUDE,"hostSessionId":"local_ab-1"}).to_string(),
        )
        .unwrap();
        assert_eq!(
            link(&claude, CLAUDE),
            "claude://code/continue?session=local_ab-1"
        );
        fs::remove_dir_all(root).unwrap();
    }
}
