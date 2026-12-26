//! Authenticated phone polling feed. In-memory cursors reset at host restart; no historical backfill.
use super::history::Chat;
use crate::display::history_filter::{asks_silence, assistant_prose};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
    sync::{Mutex, OnceLock},
};
type Result<T> = std::result::Result<T, String>;
const CHUNK: usize = 128 * 1024;
/// Files looked at per poll. The newest chats are looked at every time, so an
/// event never waits for the rotation to come round to its file.
const VISITS: usize = 512;
const NEWEST: usize = 64;
#[derive(Default)]
struct Turn {
    id: Option<String>,
    failed: bool,
    asking: bool,
    /// The latest public final answer for the active turn.  This is kept only
    /// until the completion event is emitted; it is never read from tools or
    /// analysis records.
    final_message: Option<String>,
    /// A scheduled check that decided it is no news.
    silent: bool,
}
struct Cursor {
    path: PathBuf,
    identity: String,
    offset: u64,
    /// Size and time when the file was last read to its end.
    seen: Option<(u64, std::time::SystemTime)>,
    anchor: Vec<u8>,
    partial: Vec<u8>,
    skip: bool,
    turn: Turn,
}
pub(super) struct Feed {
    epoch: String,
    sequence: u64,
    next: usize,
    cursors: HashMap<String, Cursor>,
    events: VecDeque<(u64, Value)>,
}
impl Feed {
    pub(super) fn new() -> Self {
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
    /// Something seen elsewhere than in a rollout.
    #[allow(dead_code)]
    fn push(&mut self, event: Value) {
        self.sequence = self.sequence.saturating_add(1);
        self.events.push_back((self.sequence, event));
        while self.events.len() > 256 {
            self.events.pop_front();
        }
    }
    pub(super) fn poll(&mut self, chats: &[Chat], cursor: &str) -> Result<Value> {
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
        let newest = chats.len().min(NEWEST);
        let older = chats.len() - newest;
        for step in 0..chats.len().min(VISITS) {
            if budget == 0 {
                break;
            }
            let chat = if step < newest {
                &chats[step]
            } else {
                visited += 1;
                &chats[newest + (self.next + step - newest) % older]
            };
            let stamp = std::fs::metadata(&chat.path)
                .ok()
                .and_then(|m| Some((m.len(), m.modified().ok()?)));
            if stamp.is_some()
                && self
                    .cursors
                    .get(&chat.id)
                    .is_some_and(|c| c.path == chat.path && c.seen == stamp)
            {
                continue;
            }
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
                            seen: None,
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
                c.seen = stamp.filter(|(len, _)| *len == c.offset);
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
                self.push(event);
            }
        }
        self.next = (self.next + visited) % older.max(1);
        let known: HashSet<&str> = chats.iter().map(|c| c.id.as_str()).collect();
        self.cursors.retain(|id, _| known.contains(id.as_str()));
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
    feed()?.poll(chats, cursor)
}
fn feed() -> Result<std::sync::MutexGuard<'static, Feed>> {
    static FEED: OnceLock<Mutex<Feed>> = OnceLock::new();
    FEED.get_or_init(|| Mutex::new(Feed::new()))
        .lock()
        .map_err(|_| "Thông báo đang bận".to_string())
}
/// A notice from a session without a rollout, for every reader's next poll.
#[allow(dead_code)]
pub fn announce(chat: &Chat, kind: &str, id: String, preview: Option<&str>) -> Result<()> {
    let event = event(chat, kind, id, preview);
    feed()?.push(event);
    Ok(())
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
                t.asking = false;
                t.final_message = None;
                t.silent = false;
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
                let silent = t.silent || completion_text(p).is_some_and(|raw| asks_silence(&raw));
                if !t.failed
                    && !t.asking
                    && !silent
                    && !error
                    && !failed
                    && !(t.id.is_some() && turn_id(p).is_some() && t.id != turn_id(p))
                {
                    let completion = completion_message(p);
                    let body = completion.as_deref().or(t.final_message.as_deref());
                    return Some(event(
                        chat,
                        "completed",
                        turn_id(p)
                            .or_else(|| t.id.clone())
                            .unwrap_or_else(|| format!("rollout-{pos}")),
                        body,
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
        if args["questions"].as_array()?.iter().any(|q| {
            ["question", "title"]
                .iter()
                .any(|key| q[*key].as_str().is_some_and(|s| !s.trim().is_empty()))
        }) {
            t.asking = true;
            let body = args["questions"].as_array().and_then(|questions| {
                questions.iter().find_map(|q| {
                    [
                        q["question"].as_str(),
                        q["title"].as_str(),
                        q["header"].as_str(),
                    ]
                    .into_iter()
                    .flatten()
                    .find_map(public_preview)
                })
            });
            return Some(event(chat, "question", id.to_string(), body.as_deref()));
        }
    }
    if v["type"] == "response_item"
        && p["type"] == "message"
        && p["role"] == "assistant"
        && (p["channel"] == "final" || p["phase"] == "final_answer")
        && p["channel"] != "analysis"
        && p["phase"] != "analysis"
        && p["channel"] != "commentary"
        && p["phase"] != "commentary"
        && record_matches_turn(v, t)
    {
        let said = assistant_text(p);
        t.silent = said.as_deref().is_some_and(asks_silence);
        t.final_message = said.and_then(|text| public_preview(&text));
    }
    None
}
fn record_matches_turn(v: &Value, t: &Turn) -> bool {
    let Some(current) = t.id.as_deref() else {
        return true;
    };
    // Modern final_answer rows carry no turn id. The cursor owns only
    // this chat's active turn and task_started clears the previous text.
    turn_id(&v["payload"])
        .or_else(|| turn_id(v))
        .is_none_or(|record| record == current)
}
fn assistant_text(payload: &Value) -> Option<String> {
    let content = payload["content"].as_array()?;
    let text = content
        .iter()
        .filter(|part| matches!(part["type"].as_str(), Some("output_text" | "text")))
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (!text.trim().is_empty()).then_some(text)
}
fn completion_message(payload: &Value) -> Option<String> {
    public_preview(&completion_text(payload)?)
}
fn completion_text(payload: &Value) -> Option<String> {
    let value = payload.get("last_agent_message")?;
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| assistant_text(value))
        .or_else(|| value["text"].as_str().map(str::to_owned))
}
/// Drop what the assistant wrote for the desktop app, not for a person:
/// `::directive{...}` lines and `:codex-annotation{...}` marks.
fn without_app_markup(raw: &str) -> String {
    const MARK: &str = ":codex-annotation{";
    let mut kept = String::with_capacity(raw.len());
    for line in raw.lines() {
        let directive = line
            .trim()
            .strip_prefix("::")
            .and_then(|v| v.strip_suffix('}')?.split_once('{'))
            .is_some_and(|(name, _)| {
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            });
        if directive {
            continue;
        }
        let mut rest = line;
        while let Some((before, mark)) = rest.split_once(MARK) {
            let Some((_, after)) = mark.split_once('}') else {
                break;
            };
            kept.push_str(before);
            rest = after;
        }
        kept.push_str(rest);
        kept.push('\n');
    }
    // Web citations: private-use delimiters around opaque references.
    while let Some(start) = kept.find('\u{e200}') {
        let end = kept[start..]
            .find('\u{e201}')
            .map_or(kept.len(), |at| start + at + '\u{e201}'.len_utf8());
        kept.replace_range(start..end, "");
    }
    kept
}
/// A notice shows plain letters: a link is its words, and the marks for headings,
/// quotes, bold and code go. What stands between backticks stays as it is.
fn without_marks(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    for line in text.lines() {
        let line = line.trim_start();
        if line.starts_with("```") {
            continue;
        }
        let bare = line.trim_start_matches('#');
        let line = match bare.strip_prefix(' ') {
            Some(heading) if line.len() - bare.len() <= 6 => heading,
            _ => line.strip_prefix("> ").unwrap_or(line),
        };
        for (at, part) in line.split('`').enumerate() {
            if at % 2 == 1 {
                kept.push_str(part);
            } else {
                kept.push_str(&link_words(part).replace("**", ""));
            }
        }
        kept.push('\n');
    }
    kept
}
fn link_words(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("](") {
        let (Some(open), Some((_, tail))) = (before.rfind('['), after.split_once(')')) else {
            kept.push_str(before);
            kept.push_str("](");
            rest = after;
            continue;
        };
        kept.push_str(before[..open].trim_end_matches('!'));
        kept.push_str(&before[open + 1..]);
        rest = tail;
    }
    kept.push_str(rest);
    kept
}
pub(super) fn public_preview(raw: &str) -> Option<String> {
    let raw = assistant_prose(raw);
    let text = without_app_markup(raw.split("<oai-mem-citation>").next().unwrap_or_default());
    let text = without_marks(&text)
        .chars().filter(|&c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}' | '\u{feff}' | '\u{200e}' | '\u{200f}'))
        .map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = text.to_ascii_lowercase();
    // Never put credentials or transport/internal records in a notification.
    if text.is_empty()
        || [
            "password=",
            "passwd=",
            "secret=",
            "api_key=",
            "apikey=",
            "token=",
            "<codex_delegation",
            "<response-annotations",
            "<environment_context",
            "another language model started to solve",
            "<system-reminder",
            "message type:",
            "function_call",
            "custom_tool_call",
            "tool_output",
            "analysis",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
    {
        return None;
    }
    Some(text.chars().take(180).collect())
}
fn event(chat: &Chat, kind: &str, id: String, preview: Option<&str>) -> Value {
    let title = public_preview(&chat.name)
        .unwrap_or_else(|| "Claudex".to_owned())
        .chars()
        .take(120)
        .collect::<String>();
    let body = match (kind, preview) {
        ("question", Some(text)) => format!("Câu hỏi: {text}"),
        ("question", None) => "Mở hội thoại để trả lời câu hỏi đang chờ.".into(),
        ("completed", None) => "Phiên đã hoàn tất lượt xử lý.".into(),
        (_, Some(text)) => text.to_owned(),
        _ => "Có cập nhật mới trong phiên.".into(),
    };
    // An answer speaks for itself; only what waits for the person is told apart.
    let title = if kind == "question" {
        format!("{title} · Cần trả lời")
    } else {
        title
    };
    json!({"id":id,"thread":chat.id,"kind":kind,"title":title,"body":body})
}
