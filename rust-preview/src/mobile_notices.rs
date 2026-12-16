//! Authenticated phone polling feed. In-memory cursors reset at host restart; no historical backfill.
use crate::history::Chat;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
    sync::{Mutex, OnceLock},
};
type Result<T> = std::result::Result<T, String>;
const CHUNK: usize = 128 * 1024;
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
struct Feed {
    epoch: String,
    sequence: u64,
    next: usize,
    cursors: HashMap<String, Cursor>,
    events: VecDeque<(u64, Value)>,
}
impl Feed {
    fn new() -> Self {
        Self {
            epoch: uuid::Uuid::new_v4().to_string(),
            sequence: 0,
            next: 0,
            cursors: HashMap::new(),
            events: VecDeque::new(),
        }
    }
    fn cursor(&self) -> String {
        format!("{}:{}", self.epoch, self.sequence)
    }
    fn poll(&mut self, chats: &[Chat], cursor: &str) -> Result<Value> {
        self.scan(chats);
        let prior = cursor
            .rsplit_once(':')
            .filter(|(epoch, _)| *epoch == self.epoch)
            .and_then(|(_, s)| s.parse::<u64>().ok())
            .filter(|s| *s <= self.sequence);
        let valid = prior.filter(|s| {
            self.events
                .front()
                .is_none_or(|(first, _)| s.saturating_add(1) >= *first)
        });
        // A missing, stale, or foreign host-epoch cursor establishes a new baseline without replay.
        let mut through = self.sequence;
        let events = if let Some(prior) = valid {
            through = prior;
            self.events
                .iter()
                .filter(|(seq, _)| *seq > prior)
                .take(64)
                .map(|(seq, e)| {
                    through = *seq;
                    e.clone()
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        Ok(
            json!({"cursor":format!("{}:{}",self.epoch,through),"events":events,"reset":valid.is_none()}),
        )
    }
    fn scan(&mut self, chats: &[Chat]) {
        if chats.is_empty() {
            return;
        }
        let mut budget = 4 * 1024 * 1024;
        let mut visited = 0;
        let count = chats.len().min(512);
        for step in 0..count {
            if budget == 0 {
                break;
            }
            visited = step + 1;
            let chat = &chats[(self.next + step) % chats.len()];
            let Ok(mut f) = File::open(&chat.path) else {
                continue;
            };
            let Ok(meta) = f.metadata() else { continue };
            let identity = identity(&meta);
            let reset = self.cursors.get(&chat.id).is_none_or(|c| {
                c.path != chat.path || c.identity != identity || c.offset > meta.len()
            });
            if reset {
                if let Ok(anchor) = anchor(&mut f, meta.len()) {
                    self.cursors.insert(
                        chat.id.clone(),
                        Cursor {
                            path: chat.path.clone(),
                            identity,
                            offset: meta.len(),
                            skip: anchor.last().is_some_and(|b| *b != b'\n'),
                            anchor,
                            partial: Vec::new(),
                            turn: Turn::default(),
                        },
                    );
                }
                continue;
            }
            let c = self.cursors.get_mut(&chat.id).unwrap();
            if anchor(&mut f, c.offset).ok().as_ref() != Some(&c.anchor) {
                self.cursors.remove(&chat.id);
                continue;
            }
            let size = (meta.len() - c.offset).min(CHUNK.min(budget) as u64);
            if size == 0 {
                continue;
            }
            if f.seek(SeekFrom::Start(c.offset)).is_err() {
                continue;
            }
            let mut bytes = Vec::new();
            if (&mut f).take(size).read_to_end(&mut bytes).is_err() {
                continue;
            }
            budget -= bytes.len();
            let mut found = Vec::new();
            for b in bytes {
                let pos = c.offset;
                c.offset += 1;
                if b == b'\n' {
                    if !c.skip {
                        if let Ok(v) = serde_json::from_slice::<Value>(&c.partial) {
                            if let Some(e) =
                                observe(&v, &mut c.turn, chat, pos - c.partial.len() as u64)
                            {
                                found.push(e)
                            }
                        }
                    }
                    c.partial.clear();
                    c.skip = false
                } else if !c.skip {
                    if c.partial.len() == CHUNK {
                        c.partial.clear();
                        c.skip = true
                    } else {
                        c.partial.push(b)
                    }
                }
            }
            if let Ok(a) = anchor(&mut f, c.offset) {
                c.anchor = a
            }
            for event in found {
                self.sequence = self.sequence.saturating_add(1);
                self.events.push_back((self.sequence, event));
                while self.events.len() > 256 {
                    self.events.pop_front();
                }
            }
        }
        self.next = (self.next + visited) % chats.len();
        self.cursors
            .retain(|id, _| chats.iter().any(|c| &c.id == id));
        let mut partial = 0;
        for c in self.cursors.values_mut() {
            partial += c.partial.len();
            if partial > 1024 * 1024 {
                c.partial.clear();
                c.skip = true
            }
        }
    }
}
/// Wire inside the already authenticated sync_host RPC, before mandatory `thread` lookup:
/// `{action:"notices",cursor:""}` -> `{cursor,events:[{id,thread,kind,title,body}],reset}`.
pub fn poll(chats: &[Chat], cursor: &str) -> Result<Value> {
    static FEED: OnceLock<Mutex<Feed>> = OnceLock::new();
    FEED.get_or_init(|| Mutex::new(Feed::new()))
        .lock()
        .map_err(|_| "Thông báo đang bận".to_string())?
        .poll(chats, cursor)
}
fn anchor(f: &mut File, end: u64) -> std::io::Result<Vec<u8>> {
    let n = end.min(32);
    f.seek(SeekFrom::Start(end - n))?;
    let mut b = vec![0; n as usize];
    f.read_exact(&mut b)?;
    Ok(b)
}
fn identity(m: &std::fs::Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}", m.dev(), m.ino())
    }
    #[cfg(not(unix))]
    {
        format!("{:?}", m.created().ok())
    }
}
fn turn_id(p: &Value) -> Option<String> {
    p["turn_id"]
        .as_str()
        .or(p["turnId"].as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
fn observe(v: &Value, t: &mut Turn, chat: &Chat, pos: u64) -> Option<Value> {
    let p = &v["payload"];
    if v["type"] == "event_msg" {
        match p["type"].as_str()? {
            "task_started" => {
                t.id = turn_id(p);
                t.failed = false;
                t.asking = false
            }
            "task_failed" | "turn_failed" | "task_aborted" | "turn_aborted" | "error" => {
                if turn_id(p).is_none() || t.id.is_none() || turn_id(p) == t.id {
                    t.failed = true
                }
            }
            "task_complete" => {
                let error = p.get("error").is_some_and(|e| {
                    !e.is_null() && e.as_bool() != Some(false) && e.as_str() != Some("")
                });
                let failed = ["status", "state", "outcome"]
                    .iter()
                    .filter_map(|k| p[*k].as_str())
                    .any(|s| {
                        matches!(
                            s,
                            "failed"
                                | "error"
                                | "aborted"
                                | "interrupted"
                                | "cancelled"
                                | "canceled"
                        )
                    });
                if !t.failed
                    && !t.asking
                    && !error
                    && !failed
                    && !(t.id.is_some() && turn_id(p).is_some() && t.id != turn_id(p))
                {
                    return Some(event(
                        chat,
                        "completed",
                        turn_id(p)
                            .or_else(|| t.id.clone())
                            .unwrap_or_else(|| format!("rollout-{pos}")),
                    ));
                }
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
        let id = p["call_id"].as_str().filter(|s| !s.is_empty())?;
        let args: Value =
            serde_json::from_str(p["arguments"].as_str().or(p["input"].as_str())?).ok()?;
        if args["questions"]
            .as_array()?
            .iter()
            .any(|q| q["question"].as_str().is_some_and(|s| !s.trim().is_empty()))
        {
            t.asking = true;
            return Some(event(chat, "question", id.to_string()));
        }
    }
    None
}
fn event(chat: &Chat, kind: &str, id: String) -> Value {
    let title = chat
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(150)
        .collect::<String>();
    json!({"id":id,"thread":chat.id,"kind":kind,"title":format!("{} · {}",title,if kind=="question"{"Cần trả lời"}else{"Đã hoàn thành"}),"body":if kind=="question"{"Mở hội thoại để trả lời câu hỏi đang chờ."}else{"Phiên đã hoàn tất lượt xử lý."}})
}
