//! The native paired transport uses the legacy bounded, no-backfill notice feed.
//! Only the host's read-only session index can select a rollout; the caller can
//! supply a cursor but never a file path. CODEX_HOME matches the native catalog.
use serde_json::Value;
use std::path::{Path, PathBuf};

mod history {
    pub struct Chat {
        pub id: String,
        pub name: String,
        pub path: std::path::PathBuf,
        pub source_kind: &'static str,
    }
}
#[path = "../../src/mobile_notices.rs"]
mod shared;

pub fn public_preview(raw: &str) -> Option<String> {
    shared::public_preview(raw)
}

fn catalog(home: &Path) -> Result<Vec<history::Chat>, String> {
    let root = home
        .join("sessions")
        .canonicalize()
        .map_err(|_| "Không đọc được phiên thông báo")?;
    let rows = crate::session_index::rows(home).map_err(|_| "Không đọc được phiên thông báo")?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            if uuid::Uuid::parse_str(&row.id).is_err() || row.id.len() != 36 {
                return None;
            }
            let path = crate::data::listed_path(&row.path)?;
            if !path.starts_with(&root)
                || !path
                    .file_name()?
                    .to_str()?
                    .ends_with(&format!("-{}.jsonl", row.id))
            {
                return None;
            }
            Some(history::Chat {
                id: row.id.clone(),
                source_kind: crate::data::session_kind(&row.origin, &row.source, &row.parent),
                name: row.name.clone(),
                path,
            })
        })
        .collect())
}

/// Claude keeps no record of a turn's beginning, and none at all of a question
/// it still waits on; its status file tells both.
#[derive(Default)]
struct ClaudeTurns(std::collections::HashMap<String, (Turn, Turn, std::time::Instant)>);
/// Whether a turn runs, and whether it waits for the person.
type Turn = (bool, bool);

impl ClaudeTurns {
    /// What came to stay since the last look: a permission given at once, or a
    /// prompt that follows right behind, is no news.
    fn observe(
        &mut self,
        now: std::time::Instant,
        live: &std::collections::HashMap<String, Turn>,
    ) -> Vec<(String, &'static str)> {
        const SETTLED: std::time::Duration = std::time::Duration::from_millis(700);
        self.0.retain(|id, _| live.contains_key(id));
        let mut news = vec![];
        for (id, turn) in live {
            let known = self.0.entry(id.clone()).or_insert((*turn, *turn, now));
            if known.1 != *turn {
                (known.1, known.2) = (*turn, now);
            }
            if known.0 == *turn || now.saturating_duration_since(known.2) < SETTLED {
                continue;
            }
            known.0 = *turn;
            match turn {
                (_, true) => news.push((id.clone(), "question")),
                (false, _) => news.push((id.clone(), "completed")),
                _ => {}
            }
        }
        news
    }
}

pub(crate) fn worker_alert(thread: &str, issue: &Value) {
    let Some(id) = issue["id"].as_str() else {
        return;
    };
    let Some(body) = issue["body"].as_str() else {
        return;
    };
    let chat = history::Chat {
        id: thread.into(),
        name: issue["name"].as_str().unwrap_or("Worker").into(),
        path: PathBuf::new(),
        source_kind: "CLI",
    };
    let _ = shared::announce(&chat, "worker_failure", id.into(), Some(body));
}

fn announce_claude() {
    use std::sync::{LazyLock, Mutex};
    static TURNS: LazyLock<Mutex<ClaudeTurns>> = LazyLock::new(Default::default);
    let Ok(mut turns) = TURNS.lock() else { return };
    for (id, kind) in turns.observe(std::time::Instant::now(), &crate::data::claude::turns()) {
        let Some(row) = crate::data::claude::find(&id).filter(|row| !row.archived) else {
            continue;
        };
        let preview = if kind == "question" {
            crate::claude_host::asked(&id)
        } else {
            // Cut short, or failed: nothing was completed.
            let Some(said) = crate::data::claude::ending(&row.path) else {
                continue;
            };
            Some(said)
        };
        let chat = history::Chat {
            id,
            name: row.title,
            path: row.path,
            source_kind: row.host.kind(),
        };
        let preview = preview.and_then(|text| public_preview(&text));
        let once = uuid::Uuid::new_v4().to_string();
        let _ = shared::announce(&chat, kind, once, preview.as_deref());
    }
}

fn typed_page(chats: &[history::Chat], cursor: &str) -> Result<Value, String> {
    let mut reply = shared::poll(chats, cursor)?;
    for event in reply["events"].as_array_mut().into_iter().flatten() {
        if let Some(row) = event["thread"]
            .as_str()
            .and_then(crate::data::claude::known)
        {
            event["source_kind"] = row.host.kind().into();
            event["app_owner"] = "claude".into();
            if let Some(name) = public_preview(&row.title) {
                event["session_name"] = name.chars().take(120).collect::<String>().into();
            }
        } else if let Some(chat) = chats.iter().find(|chat| event["thread"] == chat.id) {
            event["source_kind"] = chat.source_kind.into();
            event["app_owner"] = crate::avatar::app_owner(chat.source_kind).into();
            if let Some(name) = public_preview(&chat.name) {
                event["session_name"] = name.chars().take(120).collect::<String>().into();
            }
        }
    }
    Ok(reply)
}

/// One validated index for the phone, push and desktop readers. It is read again
/// when the database changed, at most every 5s, and at least once a minute.
fn shared_catalog(home: &Path) -> Result<std::sync::Arc<Vec<history::Chat>>, String> {
    use std::{
        sync::{Arc, Mutex},
        time::{Duration, Instant, SystemTime},
    };
    type Stamp = [Option<(u64, SystemTime)>; 2];
    struct Index {
        home: PathBuf,
        at: Instant,
        stamp: Stamp,
        chats: Arc<Vec<history::Chat>>,
    }
    static INDEX: Mutex<Option<Index>> = Mutex::new(None);
    let mut index = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    let current = index.as_ref().filter(|i| i.home == home);
    if let Some(i) = current.filter(|i| i.at.elapsed() < Duration::from_secs(5)) {
        return Ok(i.chats.clone());
    }
    let stamp: Stamp = ["state_5.sqlite", "state_5.sqlite-wal"].map(|name| {
        let meta = home.join(name).metadata().ok()?;
        Some((meta.len(), meta.modified().ok()?))
    });
    if let Some(i) =
        current.filter(|i| i.stamp == stamp && i.at.elapsed() < Duration::from_secs(60))
    {
        return Ok(i.chats.clone());
    }
    let chats = Arc::new(catalog(home)?);
    *index = Some(Index {
        home: home.to_owned(),
        at: Instant::now(),
        stamp,
        chats: chats.clone(),
    });
    Ok(chats)
}

/// Reachable only inside the authenticated PeerLink host request callback.
pub fn poll(cursor: &str) -> Result<Value, String> {
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".codex")))
        .ok_or("Không đọc được phiên thông báo")?;
    announce_claude();
    typed_page(&*shared_catalog(&home)?, cursor)
}

/// Desktop event polling runs off the UI thread. It shares the validated index
/// with the phone readers, but consumes new rollout records every750ms; this preserves short
/// tasks without repeatedly opening the database or rereading old history.
#[cfg(any(windows, target_os = "macos"))]
pub struct DesktopFeed {
    cursor: String,
}

#[cfg(any(windows, target_os = "macos"))]
impl DesktopFeed {
    pub fn new() -> Self {
        Self {
            cursor: String::new(),
        }
    }

    pub fn poll(&mut self) -> Result<Value, String> {
        let reply = poll(&self.cursor)?;
        self.cursor = reply["cursor"].as_str().unwrap_or_default().to_owned();
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn a_claude_turn_is_news_once_it_stays_ended_or_waits() {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let mut turns = ClaudeTurns::default();
        let mut at = |ms: u64, turn: Turn| {
            let live = [("a".to_owned(), turn)].into();
            let news = turns.observe(start + Duration::from_millis(ms), &live);
            news.first().map(|(_, kind)| *kind)
        };
        const IDLE: Turn = (false, false);
        const BUSY: Turn = (true, false);
        const ASKS: Turn = (true, true);
        // Nothing is said of what was so before the first look.
        assert_eq!(at(0, IDLE), None);
        assert_eq!(at(1000, BUSY), None);
        assert_eq!(at(2000, BUSY), None);
        // A question answered at once.
        assert_eq!(at(2100, ASKS), None);
        assert_eq!(at(2500, BUSY), None);
        assert_eq!(at(3500, BUSY), None);
        assert_eq!(at(4000, ASKS), None);
        assert_eq!(at(4800, ASKS), Some("question"));
        assert_eq!(at(9000, ASKS), None);
        assert_eq!(at(9100, BUSY), None);
        assert_eq!(at(9900, BUSY), None);
        assert_eq!(at(10000, IDLE), None);
        assert_eq!(at(10800, IDLE), Some("completed"));
        assert_eq!(at(20000, IDLE), None);
    }

    #[test]
    fn previews_never_show_markup_meant_for_the_app() {
        assert_eq!(
            public_preview(
                ":codex-annotation{index=\"1\" id=\"a-b\"}\n\n**Xong** a:codex-annotation{index=\"2\"}b\n::git-commit{cwd=\"x\"}\n"
            )
            .unwrap(),
            "Xong ab"
        );
        assert_eq!(public_preview("::git-commit{cwd=\"x\"}"), None);
        let beat = "<heartbeat>\n  <automation_id>a</automation_id>\n  <decision>NOTIFY</decision>\n  <message>Bị dừng.</message>\n</heartbeat>";
        assert_eq!(public_preview(beat).as_deref(), Some("Bị dừng."));
        for (said, shown) in [
            ("Phiên [Nháp: a](#local_1) trả lời", "Phiên Nháp: a trả lời"),
            ("## Xong\n> **Đủ** `a**b[0](c)`", "Xong Đủ a**b[0](c)"),
            ("```rust\nlet a;\n```\n#1 và a](b", "let a; #1 và a](b"),
        ] {
            assert_eq!(public_preview(said).as_deref(), Some(shown));
        }
        assert_eq!(
            public_preview("Xong \u{e200}cite\u{e202}turn1\u{e201} tiếp").unwrap(),
            "Xong tiếp"
        );
        assert_eq!(
            public_preview("dùng std::fs {a}").unwrap(),
            "dùng std::fs {a}"
        );
    }
    #[test]
    fn native_index_and_shared_feed_preserve_no_backfill_and_event_kinds() {
        let folder = std::env::temp_dir().join(format!("claudex-notices-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(folder.join("sessions")).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let path = folder.join("sessions").join(format!("rollout-{id}.jsonl"));
        std::fs::write(&path, "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\",\"turn_id\":\"old\"}}\n").unwrap();
        let db = Connection::open(folder.join("state_5.sqlite")).unwrap();
        // Deliberately the minimal native/goal-host fixture schema.
        db.execute_batch("CREATE TABLE threads(id TEXT,thread_source TEXT,agent_nickname TEXT,name TEXT,title TEXT,rollout_path TEXT,updated_at INTEGER,archived INTEGER)").unwrap();
        db.execute(
            "INSERT INTO threads VALUES(?,'','','Notices','',?,1,0)",
            rusqlite::params![id, path.to_str().unwrap()],
        )
        .unwrap();
        let chats = catalog(&folder).unwrap();
        assert_eq!(chats.len(), 1);
        let baseline = shared::poll(&chats, "").unwrap();
        assert_eq!(baseline["reset"], true);
        assert!(baseline["events"].as_array().unwrap().is_empty());
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        for payload in [json!({"type":"task_started","turn_id":"done"})] {
            writeln!(file, "{}", json!({"type":"event_msg","payload":payload})).unwrap();
        }
        writeln!(file, "{}", json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"Đã xong.\nKiểm tra đủ."}]}})).unwrap();
        for payload in [json!({"type":"task_complete","turn_id":"done"})] {
            writeln!(file, "{}", json!({"type":"event_msg","payload":payload})).unwrap();
        }
        writeln!(file, "{}", json!({"type":"response_item","payload":{"type":"function_call","name":"functions.request_user_input_async","call_id":"ask","arguments":json!({"questions":[{"title":"Tiếp tục?"}]}).to_string()}})).unwrap();
        file.flush().unwrap();
        let update = typed_page(&chats, baseline["cursor"].as_str().unwrap()).unwrap();
        assert_eq!(update["events"][0]["source_kind"], "Desktop");
        assert_eq!(update["events"][0]["app_owner"], "codex");
        assert_eq!(update["events"][0]["kind"], "completed");
        assert_eq!(update["events"][0]["thread"], id);
        assert_eq!(update["events"][0]["session_name"], "Notices");
        assert_eq!(update["events"][0]["body"], "Đã xong. Kiểm tra đủ.");
        assert_eq!(update["events"][1]["kind"], "question");
        assert_eq!(update["events"][1]["body"], "Câu hỏi: Tiếp tục?");
        assert_eq!(update["events"].as_array().unwrap().len(), 2);
        let again = shared::poll(&chats, update["cursor"].as_str().unwrap()).unwrap();
        assert!(again["events"].as_array().unwrap().is_empty());
        // A scheduled check says itself whether it is news.
        for (turn, decision) in [("quiet", "DONT_NOTIFY"), ("news", "NOTIFY")] {
            let said = format!(
                "<heartbeat>\n  <automation_id>a</automation_id>\n  <decision>{decision}</decision>\n  <message>Bị dừng.</message>\n</heartbeat>"
            );
            for payload in [
                json!({"type":"task_started","turn_id":turn}),
                json!({"type":"task_complete","turn_id":turn,"last_agent_message":said}),
            ] {
                writeln!(file, "{}", json!({"type":"event_msg","payload":payload})).unwrap();
            }
        }
        file.flush().unwrap();
        let beats = shared::poll(&chats, again["cursor"].as_str().unwrap()).unwrap();
        assert_eq!(beats["events"].as_array().unwrap().len(), 1);
        assert_eq!(beats["events"][0]["body"], "Bị dừng.");
        drop(file);
        drop(db);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_new_event_never_waits_behind_thousands_of_idle_chats() {
        let folder = std::env::temp_dir().join(format!("claudex-notices-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let chats: Vec<_> = (0..1500)
            .map(|n| {
                let path = folder.join(format!("{n}.jsonl"));
                std::fs::write(&path, "{}\n").unwrap();
                history::Chat {
                    id: format!("chat-{n}"),
                    name: String::new(),
                    path,
                    source_kind: "Desktop",
                }
            })
            .collect();
        let mut feed = shared::Feed::new();
        let mut cursor = String::new();
        // Four polls reach every chat once and leave the rotation mid-list.
        for _ in 0..4 {
            cursor = feed.poll(&chats, &cursor).unwrap()["cursor"]
                .as_str()
                .unwrap()
                .to_owned();
        }
        let done = |n: usize| {
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&chats[n].path)
                .unwrap();
            writeln!(file, "{}", json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":format!("t{n}")}})).unwrap();
        };
        done(3);
        let page = feed.poll(&chats, &cursor).unwrap();
        assert_eq!(page["events"].as_array().unwrap().len(), 1);
        assert_eq!(page["events"][0]["thread"], "chat-3");
        // An older chat is still reached by the rotation, exactly once.
        done(1400);
        cursor = page["cursor"].as_str().unwrap().to_owned();
        let mut found = Vec::new();
        for _ in 0..8 {
            let page = feed.poll(&chats, &cursor).unwrap();
            found.extend(page["events"].as_array().unwrap().iter().cloned());
            cursor = page["cursor"].as_str().unwrap().to_owned();
        }
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["thread"], "chat-1400");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
