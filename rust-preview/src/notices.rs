//! Incremental, privacy-preserving rollout notifications. Initial history is a baseline, not an alert.
use crate::{
    history::Chat,
    os_integration::{Notice, NotificationKind, NotificationPreferences, Notifier},
};
use rusqlite::{Connection, params};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, String>;
const CHUNK: usize = 128 * 1024;
const BUDGET: usize = 4 * 1024 * 1024;
const PARTIAL_BUDGET: usize = 1024 * 1024;

#[derive(Default)]
struct Turn {
    id: Option<String>,
    failed: bool,
    asking: bool,
}
struct Cursor {
    path: PathBuf,
    identity: String,
    offset: u64,
    anchor: Vec<u8>,
    partial: Vec<u8>,
    skip: bool,
    turn: Turn,
}
pub struct Watcher {
    db: Connection,
    notifier: Notifier,
    cursors: HashMap<String, Cursor>,
    next: usize,
}
impl Watcher {
    /// Creates only its explicit state files. Does not read rollouts or submit notifications yet.
    pub fn new(state_dir: &Path) -> Result<Self> {
        let notifier = Notifier::open(state_dir)?;
        let db = Connection::open(state_dir.join("native-notice-outbox.sqlite"))
            .map_err(|e| e.to_string())?;
        db.busy_timeout(std::time::Duration::from_secs(3))
            .map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS events(thread TEXT,kind TEXT,id TEXT,title TEXT,body TEXT,state TEXT NOT NULL DEFAULT 'pending',PRIMARY KEY(thread,kind,id));").map_err(|e|e.to_string())?;
        Ok(Self {
            db,
            notifier,
            cursors: HashMap::new(),
            next: 0,
        })
    }
    pub fn poll(&mut self, chats: &[Chat], prefs: &NotificationPreferences) -> Result<()> {
        self.scan(chats)?;
        for n in self.pending()? {
            // A retry of this durable outbox entry is receipt/dedup safe: Notifier reserves before OS.
            self.notifier.notify(&n, prefs)?;
            self.done(&n)?;
        }
        Ok(())
    }
    fn scan(&mut self, chats: &[Chat]) -> Result<()> {
        if chats.is_empty() {
            return Ok(());
        }
        let mut budget = BUDGET;
        let mut found = Vec::new();
        let count = chats.len().min(512);
        let mut visited = 0;
        for step in 0..count {
            if budget == 0 {
                break;
            }
            let index = (self.next + step) % chats.len();
            visited = step + 1;
            let chat = &chats[index];
            // Missing/unreadable individual files do not prevent monitoring the remaining chats.
            let Ok(mut file) = File::open(&chat.path) else {
                continue;
            };
            let Ok(meta) = file.metadata() else { continue };
            let identity = file_identity(&meta);
            let reset = self.cursors.get(&chat.id).is_none_or(|c| {
                c.path != chat.path || c.identity != identity || meta.len() < c.offset
            });
            if reset {
                if let Ok(c) = baseline(&mut file, chat, identity, meta.len()) {
                    self.cursors.insert(chat.id.clone(), c);
                }
                continue;
            }
            let cursor = self.cursors.get_mut(&chat.id).unwrap();
            // Also detect truncate-and-regrow/rewrite at the same path and inode.
            if read_anchor(&mut file, cursor.offset).ok().as_ref() != Some(&cursor.anchor) {
                if let Ok(c) = baseline(&mut file, chat, identity, meta.len()) {
                    *cursor = c
                }
                continue;
            }
            let amount = (meta.len() - cursor.offset).min(CHUNK.min(budget) as u64) as usize;
            if amount == 0 {
                continue;
            }
            if file.seek(SeekFrom::Start(cursor.offset)).is_err() {
                continue;
            }
            let mut bytes = Vec::with_capacity(amount);
            if file.take(amount as u64).read_to_end(&mut bytes).is_err() {
                continue;
            }
            budget -= bytes.len();
            for byte in bytes {
                let pos = cursor.offset;
                cursor.offset += 1;
                if byte == b'\n' {
                    if !cursor.skip && !cursor.partial.is_empty() {
                        if let Ok(v) = serde_json::from_slice::<Value>(&cursor.partial) {
                            if let Some(n) = observe(
                                &v,
                                &mut cursor.turn,
                                chat,
                                pos - cursor.partial.len() as u64,
                            ) {
                                found.push(n)
                            }
                        }
                    }
                    cursor.partial.clear();
                    cursor.skip = false;
                } else if !cursor.skip {
                    if cursor.partial.len() == CHUNK {
                        cursor.partial.clear();
                        cursor.skip = true
                    } else {
                        cursor.partial.push(byte)
                    }
                }
            }
            // Re-open only for the tiny integrity anchor: Read::take consumes the original handle.
            if let Ok(mut f) = File::open(&chat.path) {
                if let Ok(a) = read_anchor(&mut f, cursor.offset) {
                    cursor.anchor = a
                }
            }
        }
        self.next = (self.next + visited) % chats.len();
        self.cursors
            .retain(|id, _| chats.iter().any(|c| &c.id == id));
        let mut partial = 0;
        for cursor in self.cursors.values_mut() {
            partial += cursor.partial.len();
            if partial > PARTIAL_BUDGET {
                cursor.partial.clear();
                cursor.skip = true
            }
        }
        // Persist only event identities, chat titles and generic notices; never transcript bodies.
        let tx = self.db.transaction().map_err(|e| e.to_string())?;
        for n in found {
            tx.execute(
                "INSERT OR IGNORE INTO events(thread,kind,id,title,body) VALUES(?,?,?,?,?)",
                params![n.thread, kind_key(n.kind), n.id, n.title, n.body],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }
    fn pending(&self) -> Result<Vec<Notice>> {
        let mut stmt=self.db.prepare("SELECT thread,kind,id,title,body FROM events WHERE state='pending' ORDER BY rowid LIMIT 64").map_err(|e|e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Notice {
                    thread: r.get(0)?,
                    kind: if r.get::<_, String>(1)? == "question" {
                        NotificationKind::Question
                    } else {
                        NotificationKind::Completed
                    },
                    id: r.get(2)?,
                    title: r.get(3)?,
                    body: r.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    }
    fn done(&self, n: &Notice) -> Result<()> {
        self.db
            .execute(
                "UPDATE events SET state='processed' WHERE thread=? AND kind=? AND id=?",
                params![n.thread, kind_key(n.kind), n.id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}
fn kind_key(k: NotificationKind) -> &'static str {
    match k {
        NotificationKind::Question => "question",
        NotificationKind::Completed => "completed",
    }
}
fn file_identity(meta: &std::fs::Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}", meta.dev(), meta.ino())
    }
    #[cfg(not(unix))]
    {
        format!("{:?}", meta.created().ok())
    }
}
fn read_anchor(f: &mut File, end: u64) -> std::io::Result<Vec<u8>> {
    let len = end.min(32);
    f.seek(SeekFrom::Start(end - len))?;
    let mut b = vec![0; len as usize];
    f.read_exact(&mut b)?;
    Ok(b)
}
fn baseline(file: &mut File, chat: &Chat, identity: String, size: u64) -> std::io::Result<Cursor> {
    let anchor = read_anchor(file, size)?;
    let skip = anchor.last().is_some_and(|b| *b != b'\n');
    Ok(Cursor {
        path: chat.path.clone(),
        identity,
        offset: size,
        anchor,
        partial: Vec::new(),
        skip,
        turn: Turn::default(),
    })
}
fn turn_id(p: &Value) -> Option<String> {
    p["turn_id"]
        .as_str()
        .or(p["turnId"].as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
fn failed_status(p: &Value) -> bool {
    p.get("error")
        .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false) && v.as_str() != Some(""))
        || ["status", "state", "outcome"]
            .iter()
            .filter_map(|k| p[*k].as_str())
            .any(|s| {
                matches!(
                    s,
                    "failed" | "error" | "aborted" | "interrupted" | "cancelled" | "canceled"
                )
            })
}
fn notice(chat: &Chat, kind: NotificationKind, id: String) -> Notice {
    let name = chat
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(150)
        .collect::<String>();
    let (title, body) = match kind {
        NotificationKind::Question => (
            format!("{name} · Cần trả lời"),
            "Mở hội thoại để trả lời câu hỏi đang chờ.",
        ),
        NotificationKind::Completed => (name, "Phiên đã hoàn tất lượt xử lý."),
    };
    Notice {
        id,
        thread: chat.id.clone(),
        kind,
        title,
        body: body.into(),
    }
}
fn observe(v: &Value, turn: &mut Turn, chat: &Chat, pos: u64) -> Option<Notice> {
    let p = &v["payload"];
    if v["type"] == "event_msg" {
        match p["type"].as_str()? {
            "task_started" => {
                turn.id = turn_id(p);
                turn.failed = false;
                turn.asking = false
            }
            "turn_aborted" | "task_aborted" | "turn_failed" | "task_failed" | "error" => {
                if turn_id(p).is_none() || turn.id.is_none() || turn_id(p) == turn.id {
                    turn.failed = true
                }
            }
            "task_complete" => {
                let id = turn_id(p).or_else(|| turn.id.clone());
                if turn.failed
                    || turn.asking
                    || failed_status(p)
                    || turn.id.is_some() && turn_id(p).is_some() && turn.id != turn_id(p)
                {
                    return None;
                }
                return Some(notice(
                    chat,
                    NotificationKind::Completed,
                    id.unwrap_or_else(|| format!("rollout-{pos}")),
                ));
            }
            _ => {}
        }
    }
    if v["type"] == "response_item"
        && matches!(
            p["type"].as_str(),
            Some("function_call" | "custom_tool_call")
        )
        && p["name"].as_str()?.rsplit('.').next() == Some("request_user_input_async")
    {
        let call = p["call_id"].as_str().filter(|s| !s.is_empty())?;
        let args: Value =
            serde_json::from_str(p["arguments"].as_str().or(p["input"].as_str())?).ok()?;
        let questions = args["questions"].as_array()?;
        if questions
            .iter()
            .any(|q| q["question"].as_str().is_some_and(|s| !s.trim().is_empty()))
        {
            turn.asking = true;
            return Some(notice(chat, NotificationKind::Question, call.to_owned()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn chat(path: PathBuf) -> Chat {
        Chat {
            id: "thread-test".into(),
            name: "Phiên thử".into(),
            path,
            updated: 0,
        }
    }
    fn event(kind: &str) -> Value {
        json!({"type":"event_msg","payload":{"type":kind,"turn_id":"turn-1"}})
    }
    #[test]
    fn completion_requires_success_not_final_text() {
        let c = chat(PathBuf::new());
        let mut t = Turn::default();
        assert!(observe(&json!({"type":"response_item","payload":{"type":"message","role":"assistant","channel":"final"}}),&mut t,&c,0).is_none());
        for failure in ["turn_aborted", "task_failed", "error"] {
            observe(&event("task_started"), &mut t, &c, 1);
            observe(&event(failure), &mut t, &c, 2);
            assert!(observe(&event("task_complete"), &mut t, &c, 3).is_none())
        }
        observe(&event("task_started"), &mut t, &c, 4);
        assert_eq!(
            observe(&event("task_complete"), &mut t, &c, 5).unwrap().id,
            "turn-1"
        );
    }
    #[test]
    fn question_identity_and_no_private_preview() {
        let c = chat(PathBuf::new());
        let mut t = Turn::default();
        let v = json!({"type":"response_item","payload":{"type":"function_call","name":"functions.request_user_input_async","call_id":"call-A","arguments":json!({"questions":[{"question":"password=secret"}]}).to_string()}});
        let n = observe(&v, &mut t, &c, 0).unwrap();
        assert_eq!(n.id, "call-A");
        assert!(!n.body.contains("secret"));
        assert!(observe(&event("task_complete"), &mut t, &c, 1).is_none());
    }
    #[test]
    fn baseline_partial_and_restart_do_not_backfill() {
        use std::io::Write;
        let dir =
            std::env::temp_dir().join(format!("cockdex-notices-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rollout.jsonl");
        std::fs::write(&path, format!("{}\n", event("task_complete"))).unwrap();
        let c = chat(path.clone());
        {
            let mut w = Watcher::new(&dir).unwrap();
            w.scan(std::slice::from_ref(&c)).unwrap();
            assert!(w.pending().unwrap().is_empty());
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            let row = format!("{}\n", event("task_complete"));
            let split = row.len() / 2;
            f.write_all(row[..split].as_bytes()).unwrap();
            w.scan(std::slice::from_ref(&c)).unwrap();
            assert!(w.pending().unwrap().is_empty());
            f.write_all(row[split..].as_bytes()).unwrap();
            w.scan(std::slice::from_ref(&c)).unwrap();
            let rows = w.pending().unwrap();
            assert_eq!(rows.len(), 1);
            w.done(&rows[0]).unwrap();
            w.scan(std::slice::from_ref(&c)).unwrap();
            assert!(w.pending().unwrap().is_empty());
        }
        {
            let mut w = Watcher::new(&dir).unwrap();
            w.scan(std::slice::from_ref(&c)).unwrap();
            assert!(w.pending().unwrap().is_empty());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
