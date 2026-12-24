use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use serde_json::Value;
use std::{
    fs::File,
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
#[path = "../native-ui/src/communications.rs"]
mod communications;
pub type Res<T> = Result<T, String>;
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub updated: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Msg {
    pub blocks: Vec<(bool,String)>,
    pub pos: u64,
    pub images: usize,
    pub filenames: Vec<String>,
    pub who: String,
    pub peer: Option<String>,
    pub text: String,
    pub at: String,
    pub tool: Option<crate::activity::Tool>,
}
fn search_source(m: &Msg) -> std::borrow::Cow<'_, str> {
    if let Some(t) = &m.tool {
        format!("{} {}", t.title, m.text).into()
    } else if !m.filenames.is_empty() {
        format!("{} {}", m.text, m.filenames.join(" ")).into()
    } else {
        (&m.text[..]).into()
    }
}

fn formatted(m: &Msg) -> bool {
    m.who == "Codex"
        && m.tool.is_none()
        && m.text
            .contains(['*', '_', '~', '`', '[', '|', '&', '\\', '#', '>', '-'])
}

/// Map a normalized match back to the original glyphs. No byte offsets from
/// the accent-free index are applied to the original UTF-8 string.
pub fn excerpt(m: &Msg, needle: &str) -> Option<[String; 3]> {
    if needle.is_empty() {
        return None;
    }
    let find = |source: &str| {
        let clean = source.split_whitespace().collect::<Vec<_>>().join(" ");
        let key = fold(&clean);
        let start = key.find(needle)?;
        let end = start + needle.len();
        let (mut left, mut right) = (start, end);
        if !clean.is_ascii() {
            let mut n = 0;
            for (i, ch) in clean.char_indices() {
                let width = std::iter::once(ch)
                    .nfd()
                    .filter(|c| !is_combining_mark(*c))
                    .flat_map(char::to_lowercase)
                    .map(|c| if c == 'đ' { 1 } else { c.len_utf8() })
                    .sum::<usize>();
                if n <= start && n + width > start {
                    left = i;
                }
                if n >= end && width > 0 {
                    break;
                }
                right = i + ch.len_utf8();
                n += width;
            }
        }
        let a = clean[..left]
            .char_indices()
            .rev()
            .nth(63)
            .map_or(0, |(i, _)| i);
        let b = clean[right..]
            .char_indices()
            .nth(104)
            .map_or(clean.len(), |(i, _)| right + i);
        Some([
            format!("{}{}", if a > 0 { "…" } else { "" }, &clean[a..left]),
              clean[left..right].to_owned(),
            format!(
                "{}{}",
                &clean[right..b],
                if b < clean.len() { "…" } else { "" }
            ),
        ])
    };
    if formatted(m) {
        if let Some(parts) = find(&crate::markup::visible_text(&m.text)) {
            return Some(parts);
        }
    }
    find(&search_source(m))
}
pub fn fold(s: &str) -> String {
    if s.is_ascii() {
        let mut out = String::with_capacity(s.len());
        for word in s
            .split(|c: char| c.is_whitespace())
            .filter(|word| !word.is_empty())
        {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(word);
        }
        out.make_ascii_lowercase();
        return out;
    }
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for ch in s
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
    {
        if ch.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(if ch == 'đ' { 'd' } else { ch });
    }
    out
}
/// Context is a snapshot, never cumulative billing or lifetime thread usage.
pub fn context_meter(state: &Value, path: &Path) -> Value {
    let usage = &state["observed"]["token_usage"];
    let meter = |last: &Value, window: &Value, saved: bool| -> Option<Value> {
        let width = window.as_u64().filter(|n| *n > 0)?;
        let input = last[if saved { "input_tokens" } else { "inputTokens" }].as_u64();
        let total = last[if saved { "total_tokens" } else { "totalTokens" }].as_u64();
        // After compaction Codex can emit input=output=0 with a nonzero
        // last.total. Preserve that measurement instead of displaying 0%.
        let used = total.filter(|n| *n > 0).or(input)?;
        Some(serde_json::json!({"used":used,"window":width,"saved":saved}))
    };
    if let Some(value) = meter(&usage["last"], &usage["model_context_window"], false) {
        return value;
    }
    let Some(info) = saved_usage(path) else {
        return Value::Null;
    };
    meter(
        &info["last_token_usage"],
        &info["model_context_window"],
        true,
    )
    .unwrap_or(Value::Null)
}

fn saved_usage(path: &Path) -> Option<Value> {
    use std::io::Read;
    let mut file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let key = (
        path.to_owned(),
        meta.len(),
        meta.modified().ok()?,
        meta.created().ok(),
    );
    type Usage = (
        (PathBuf, u64, SystemTime, Option<SystemTime>),
        Option<Value>,
    );
    static RECENT: OnceLock<Mutex<std::collections::VecDeque<Usage>>> = OnceLock::new();
    let cache = RECENT.get_or_init(Default::default);
    if let Some((_, value)) = cache.lock().ok()?.iter().find(|(k, _)| k == &key) {
        return value.clone();
    }
    // Walk disjoint blocks from the last newline. Retain only offsets for
    // records crossing a boundary, never a multi-megabyte inline image.
    let mut end = meta.len();
    let mut next = None;
    let mut bytes = vec![0; 64 * 1024];
    let mut inspected = 0;
    let result = 'blocks: loop {
        if end == 0 || inspected >= 2 * 1024 * 1024 {
            break None;
        }
        let start = end.saturating_sub(bytes.len() as u64);
        file.seek(SeekFrom::Start(start)).ok()?;
        let block = &mut bytes[..(end - start) as usize];
        file.read_exact(block).ok()?;
        let offsets = memchr::memrchr_iter(b'\n', block)
            .map(|i| start + i as u64 + 1)
            .chain((start == 0).then_some(0));
        for pos in offsets {
            let Some(stop) = next.replace(pos) else {
                continue;
            };
            let len = (stop - pos) as usize;
            // A single giant row must not exhaust the metadata budget.
            inspected += len.min(65536);
            let mut prefix = [0; 256];
            let head = if stop <= end {
                &block[(pos-start) as usize..(pos-start) as usize + len.min(256)]
            } else {
                file.seek(SeekFrom::Start(pos)).ok()?;
                file.read_exact(&mut prefix[..len.min(256)]).ok()?;
                &prefix[..len.min(256)]
            };
            if memchr::memmem::find(head, b"\"compacted\"").is_none()
                && memchr::memmem::find(head, b"\"token_count\"").is_none()
            {
                continue;
            }
            if len > 2 * 1024 * 1024 {
                break 'blocks None;
            }
            let mut line = vec![0; len];
            file.seek(SeekFrom::Start(pos)).ok()?;
            file.read_exact(&mut line).ok()?;
            let item: Value = serde_json::from_slice(&line).ok()?;
            if item["type"] == "compacted" {
                break 'blocks None;
            }
            if item["type"] == "event_msg" && item["payload"]["type"] == "token_count" {
                let info = &item["payload"]["info"];
                if info.is_object() {
                    break 'blocks Some(info.clone());
                }
            }
        }
        end = start;
    };
    let mut entries = cache.lock().ok()?;
    entries.retain(|(old, _)| old.0 != path);
    entries.push_front((key, result.clone()));
    entries.truncate(16);
    result
}

pub fn home() -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::home_dir().unwrap_or_default()).join(".codex"))
}
pub fn list(home: &Path) -> Res<Vec<Chat>> {
    let root = home
        .join("sessions")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let db = Connection::open_with_flags(
        home.join("state_5.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|e| e.to_string())?;
    db.busy_timeout(std::time::Duration::from_millis(350))
        .map_err(|e| e.to_string())?;
    let mut stmt=db.prepare("SELECT id,coalesce(nullif(name,''),nullif(substr(title,1,90),''),'Phiên'),rollout_path,updated_at,coalesce(originator,'') FROM threads WHERE archived=0 AND source='vscode' AND (originator LIKE 'Codex Desktop%' OR coalesce(originator,'')='') AND coalesce(attached_thread_parent_id,'')='' AND coalesce(thread_source,'') IN ('','user','agent_created_thread','agent_forked_thread') ORDER BY is_pinned DESC,updated_at DESC").map_err(|e|e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(4)?.is_empty(),
                Chat {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    path: PathBuf::from(r.get::<_, String>(2)?),
                    updated: r.get(3)?,
                },
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        let (missing_origin, mut c) = r.map_err(|e| e.to_string())?;
        let Ok(path) = c.path.canonicalize() else {
            continue;
        };
        if c.id.len() == 36
            && path.starts_with(&root)
            && path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.ends_with(&format!("-{}.jsonl", c.id)))
        {
            if missing_origin {
                let Ok(file) = File::open(&path) else {
                    continue;
                };
                let mut line = String::new();
                if BufReader::new(std::io::Read::take(file, 262144))
                    .read_line(&mut line)
                    .is_err()
                {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if v["type"] != "session_meta"
                    || v["payload"]["id"] != c.id
                    || !v["payload"]["originator"]
                        .as_str()
                        .is_some_and(|x| x.starts_with("Codex Desktop"))
                {
                    continue;
                }
            }
            c.path = path;
            out.push(c)
        }
    }
    Ok(out)
}

/// All runnable conversation records used by the activity monitor.  The
/// normal chat list intentionally shows Desktop roots, while the monitor must
/// also see CLI/exec and subagent threads so an active worker can be promoted
/// in the Sessions view.
pub fn activity_list(home: &Path) -> Res<Vec<Chat>> {
    let root = home
        .join("sessions")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let db = Connection::open_with_flags(
        home.join("state_5.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|e| e.to_string())?;
    db.busy_timeout(std::time::Duration::from_millis(350))
        .map_err(|e| e.to_string())?;
    let mut stmt = db.prepare("SELECT id,coalesce(nullif(name,''),nullif(title,''),'Phiên'),rollout_path,updated_at FROM threads WHERE archived=0 AND coalesce(rollout_path,'')<>'' ORDER BY updated_at DESC").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Chat {
                id: r.get(0)?,
                name: r.get(1)?,
                path: PathBuf::from(r.get::<_, String>(2)?),
                updated: r.get(3)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        let mut c = row.map_err(|e| e.to_string())?;
        let Ok(path) = c.path.canonicalize() else {
            continue;
        };
        if c.id.len() == 36
            && path.starts_with(&root)
            && path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.ends_with(&format!("-{}.jsonl", c.id)))
        {
            c.path = path;
            out.push(c);
        }
    }
    Ok(out)
}
#[derive(Deserialize)]
struct Entry {
    r#type: String,
    payload: Value,
    timestamp: String,
}
pub fn at(path: &Path, pos: u64) -> Res<Msg> {
    let mut reader = crate::rollout_media::reader(path, pos)?;
    let mut line = Vec::new();
    crate::rollout_media::record(&mut reader, &mut line, None).map_err(|e| e.to_string())?;
    extract(&line, pos).ok_or("Không còn tìm thấy thao tác".into())
}
pub const SWITCH_NOTICE: &str = "Đổi tài khoản";

// Decode only complete Desktop envelopes. Leave ordinary messages and pasted
// code untouched, including indentation and literal XML examples.
fn quoted_pairs(
    raw: &str,
    quote: &str,
    comment: &str,
    request: &str,
) -> Option<Vec<(bool, String)>> {
    let rows = serde_json::from_str::<Vec<Value>>(raw).ok()?;
    let mut blocks = Vec::new();
    for row in rows {
        let selected = row[quote].as_str()?.trim();
        let reply = row[comment].as_str()?.trim();
        if !selected.is_empty() {
            blocks.push((true, selected.to_owned()));
    }
        if !reply.is_empty() {
            blocks.push((false, reply.to_owned()));
        }
    }
    if !request.trim().is_empty() {
        blocks.push((false, request.trim().to_owned()));
    }
    Some(blocks)
}

pub fn display_reply(text: &str) -> Option<Vec<(bool,String)>> {
    let s = text.trim();
    if let Some(header) = s.strip_prefix("# Response annotations:") {
        let (_, body) = header.split_once("<response-annotations>")?;
        let (raw, rest) = body.rsplit_once("</response-annotations>")?;
        let request = rest.trim_start().strip_prefix("## My request:")?;
        return quoted_pairs(raw, "text", "annotation", request);
    }
    if let Some(raw) = s.strip_prefix("<send_user_message_question_reply>") {
        return quoted_pairs(
            raw.strip_suffix("</send_user_message_question_reply>")?,
            "question",
            "answer",
            "",
        );
    }
    if let Some(body) = s.strip_prefix("# Quoted message") {
        let (quote, request) = body.split_once("\n## My request:")?;
        let mut parts=vec![];
        for block in quote.trim().split("\n\n"){
            let selected = block
                .lines()
                .map(|l| {
                    l.strip_prefix('>')
                        .map(|v| v.strip_prefix(' ').unwrap_or(v))
                })
                .collect::<Option<Vec<_>>>()?
                .join("\n");
            parts.push((true,selected));
        }
        if !request.trim().is_empty() {
            parts.push((false, request.trim().to_owned()));
        }
        return Some(parts);
    }
    None
}

fn display_assistant(text: &mut String) {
    if let Some((body, footer)) = text.rsplit_once("\n<oai-mem-citation>")
        && footer.trim_start().starts_with("<citation_entries>")
        && footer.trim_end().ends_with("</oai-mem-citation>")
    {
        text.truncate(body.trim_end().len());
    }
    if !text.contains(":codex-annotation{") {
        return;
    }
    static MARKER: OnceLock<regex::Regex> = OnceLock::new();
    let marker = MARKER.get_or_init(|| {
        regex::Regex::new(r#":codex-annotation\{index="[0-9]+"(?: id="[A-Za-z0-9_-]+")?\}"#)
            .unwrap()
    });
    let mut code = false;
    let mut ranges = Vec::new();
    for (event, span) in pulldown_cmark::Parser::new(text).into_offset_iter() {
        use pulldown_cmark::{Event, Tag, TagEnd};
        match event {
            Event::Start(Tag::CodeBlock(_)) => code = true,
            Event::End(TagEnd::CodeBlock) => code = false,
            Event::Text(_) if !code => {
                ranges.extend(
                    marker
                        .find_iter(&text[span.clone()])
                        .map(|m| span.start + m.start()..span.start + m.end()),
                );
            }
            _ => {}
        }
    }
    for range in ranges.into_iter().rev() {
        text.replace_range(range, "");
    }
    text.truncate(text.trim_end().len());
}

fn is_switch_notice(p: &Value) -> bool {
    p["role"] == "assistant"
        && p["id"]
            .as_str()
        .and_then(|id| id.strip_prefix("msg_cockpit_switch_"))
            .is_some_and(|suffix| {
                suffix.len() == 32
                    && suffix
                        .bytes()
                        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            })
}

pub(crate) fn extract(line: &[u8], pos: u64) -> Option<Msg> {
    // Exclude all tool arguments, reasoning, developer/system messages and transport metadata.
    let r: Entry = serde_json::from_slice(line).ok()?;
    let p = &r.payload;
    if let Some(message) = communications::incoming_payload(p, "") {
        let who = if message.transport == "desktop" { "Chat" }
            else if message.sender == "/root" { "Chat cha" } else { "Agent" };
        let at = chrono::DateTime::parse_from_rfc3339(&r.timestamp)
            .map(|v| v.with_timezone(&chrono::Local).format("%d/%m · %H:%M").to_string())
            .unwrap_or_default();
        return Some(Msg { blocks:vec![], pos, images:0, filenames:vec![], who:who.into(),
            peer:Some(message.sender), text:message.body, at, tool:None });
    }
    if p["channel"] == "analysis" {
        return None;
    }
    let peer=|who:&str,id:&str,text:String|->Option<Msg>{
        if text.trim().is_empty() || id.is_empty() || id.len() > 400 {
            return None;
        }
        let at = chrono::DateTime::parse_from_rfc3339(&r.timestamp)
            .map(|v| {
                v.with_timezone(&chrono::Local)
                    .format("%d/%m · %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        Some(Msg {
            blocks: vec![],
            pos,
            who: who.into(),
            peer: Some(id.into()),
            text,
            at,
            filenames: vec![],
            images: 0,
            tool: None,
        })
    };
    if r.r#type=="event_msg" && p["type"]=="item_completed" {
        let item=&p["item"];
        if item["type"] == "McpToolCall"
            && item["server"] == "codex_app"
            && item["tool"] == "send_message_to_thread"
        {
            let a = if let Some(raw) = item["arguments"].as_str() {
                serde_json::from_str::<Value>(raw).ok()?
            } else {
                item["arguments"].clone()
            };
            let target=a["threadId"].as_str()?;
            uuid::Uuid::parse_str(target).ok()?;
            let receipt = item["result"]["content"][0]["text"]
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok());
            let status = if item["status"] == "failed" || item["result"]["isError"] == true {
                "Gửi lỗi"
            } else if item["status"] == "completed"
                && item["result"]["isError"] == false
                && receipt.is_some_and(|v| v["threadId"] == target)
            {
                "Gửi tới"
            } else {
                "Chưa xác nhận"
            };
            return peer(status, target, a["prompt"].as_str()?.into());
        }
    }
    if r.r#type == "response_item"
        && p["type"] == "function_call_output"
        && p["namespace"] == "codex_app"
        && p["name"] == "send_message_to_thread"
    {
        let envelope = p["output"]
            .as_str()?
            .trim()
            .strip_prefix("<codex_delegation>")?
            .trim()
            .strip_suffix("</codex_delegation>")?
            .trim();
        let (id, rest) = envelope
            .strip_prefix("<source_thread_id>")?
            .split_once("</source_thread_id>")?;
        uuid::Uuid::parse_str(id).ok()?;
        let text = rest
            .trim()
            .strip_prefix("<input>")?
            .strip_suffix("</input>")?
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#x27;", "'")
            .replace("&amp;", "&");
        return peer("Chat", id, text);
    }
    if r.r#type=="response_item" && p["type"]=="agent_message"{
        let author=p["author"].as_str()?;
        let recipient=p["recipient"].as_str()?;
        let text = p["content"]
            .as_array()?
            .iter()
            .map(|v| {
                matches!(
                    v["type"].as_str(),
                    Some("input_text" | "output_text" | "text")
                )
                .then(|| v["text"].as_str())
                .flatten()
            })
            .collect::<Option<Vec<_>>>()?
            .join("\n");
        // Only unwrap a transport header matching both native endpoints.
        // Never strip a similar-looking quotation inside the actual payload.
        let mut lines=text.splitn(5,'\n');
        let mut field=||lines.next().map(|line|line.trim_end_matches('\r'));
        let body = if matches!(
            field(),
            Some("Message Type: MESSAGE" | "Message Type: FINAL_ANSWER")
        ) && field().and_then(|v| v.strip_prefix("Task name: ")) == Some(recipient)
            && field().and_then(|v|v.strip_prefix("Sender: "))==Some(author)
            && field() == Some("Payload:")
        {
            lines.next().unwrap_or(&text)
        } else {
            &text
        };
        return peer(
            if author == "/root" {
                "Chat cha"
            } else {
                "Agent"
            },
            author,
            body.to_owned(),
        );
    }
    if r.r#type != "response_item" {
        return None;
    }
    if matches!(
        p["type"].as_str(),
        Some("function_call" | "custom_tool_call")
    ) {
        let mut row = crate::activity::parse(p, pos)?;
        row.at = chrono::DateTime::parse_from_rfc3339(&r.timestamp)
            .map(|v| {
                v.with_timezone(&chrono::Local)
                    .format("%d/%m · %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        if let Some(tool) = row.tool.as_mut() {
            tool.started_at = chrono::DateTime::parse_from_rfc3339(&r.timestamp)
                .ok()
                .map(|v| v.timestamp_millis());
        }
        return Some(row);
    }
    if p["type"] != "message" {
        return None;
    }
    let (who, kind) = match p["role"].as_str()? {
        "user" => ("Bạn", "input_text"),
        "assistant" => ("Codex", "output_text"),
        _ => return None,
    };
    let parts = p["content"].as_array()?;
    let mut text = parts
        .iter()
        .enumerate()
        .filter_map(|(i, part)| {
            if part["type"] != kind {
                return None;
            }
        let t=part["text"].as_str()?;
        // Desktop wraps each image in separate text nodes. Only omit metadata
        // adjoining a structured image, never tags typed into ordinary prose.
            if who == "Bạn"
                && ((t.trim().starts_with("<image ")
                    && t.trim().ends_with('>')
            && parts.get(i+1).is_some_and(|v|v["type"]=="input_image"))
                    || (t.trim() == "</image>" && i > 0 && parts[i - 1]["type"] == "input_image"))
            {
                return None;
        }
        Some(t)
    })
        .collect::<Vec<_>>()
        .join("\n");
    let mut filenames = vec![];
    let images = if who == "Bạn" {
        p["content"]
            .as_array()?
            .iter()
            .filter(|part| crate::attachments::inline_url(part).is_some())
            .count()
    } else {
        0
    };
    // Clipboard image names duplicate the image thumbnail; retain ordinary files.
    if images > 0 {
        text = text
            .lines()
            .filter(|line| {
            let name = line.trim();
                !name
                    .strip_prefix("codex-clipboard-")
                .and_then(|v|v.strip_suffix(".png"))
                .is_some_and(|v|uuid::Uuid::parse_str(v).is_ok())
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    let mut blocks=vec![];
    let mut label = if is_switch_notice(p) {
        SWITCH_NOTICE
    } else {
        who
    }
    .to_owned();
    if who == "Bạn" {
        let start = text.trim_start();
        if start.starts_with("<codex_internal_context ")
            || start.starts_with("<codex_internal_context>")
            || start.starts_with("<environment_context>")
            || start.starts_with("# AGENTS.md instructions")
            || start.starts_with("<permissions instructions>")
            || start.starts_with("<external_goal_objective>")
        {
            return None;
        }
        if start.starts_with("# Files mentioned by the user:") {
            if let Some((header, s)) = text.split_once("## My request:") {
                filenames = header
                    .lines()
                    .filter_map(|l| {
                        l.strip_prefix("## ")?
                            .split_once(": ")
                            .map(|(name, _)| name.chars().take(256).collect::<String>())
                    })
                    .collect();
                text = s.trim().to_owned()
            }
        }
        if images > 0 {
            filenames.retain(|name| {
                !name
                    .strip_prefix("codex-clipboard-")
                .and_then(|v|v.strip_suffix(".png"))
                    .is_some_and(|v| uuid::Uuid::parse_str(v).is_ok())
            });
        }
        if let Some(reply) = display_reply(&text) {
            text = reply
                .iter()
                .map(|(_, v)| v.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            blocks=reply;
        } else if text.trim_start().starts_with("<external_automation_run>") {
            label = "Hẹn giờ".into();
            text = text
                .split_once("<instructions>")?
                .1
                .rsplit_once("</instructions>")?
                .0
                .to_string()
        }
    } else {
        display_assistant(&mut text);
    }
    if text.trim().is_empty() && filenames.is_empty() && images == 0 {
        return None;
    }
    let at = chrono::DateTime::parse_from_rfc3339(&r.timestamp)
        .map(|v| {
            v.with_timezone(&chrono::Local)
                .format("%d/%m · %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    Some(Msg {
        blocks,
        pos,
        who: label,
        peer:None,
        images,
        filenames,
        tool: None,
        text,
        at,
    })
}
// A compaction completion is emitted as a normal final_answer before the
// compacted record. Inspect only adjacent metadata, never the nested history.
pub(crate) fn compaction_follows(path:&Path, next:u64, line:&[u8], row:&Msg) -> bool {
    use std::io::Read;
    if row.who != "Codex"
        || row.tool.is_some()
        || memchr::memmem::find(line, b"\"final_answer\"").is_none()
    {
        return false;
    }
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    if file.seek(SeekFrom::Start(next)).is_err() {
        return false;
    }
    let mut input=BufReader::with_capacity(4096,file.take(64*1024));
    let mut header=Vec::new();
    for _ in 0..8 {
        header.clear();
        if !matches!(input.by_ref().take(4096).read_until(b'\n',&mut header),Ok(n) if n>0) {
            break;
        }
        let top=&header[..header.len().min(150)];
        if memchr::memmem::find(top,b"\"compacted\"").is_some(){
            let head:String=row.text.trim().chars().take(100).collect();
            let quoted=serde_json::to_string(&head).unwrap_or_default();
            return quoted.len() > 2
                && memchr::memmem::find(&header, &quoted.as_bytes()[1..quoted.len() - 1])
                    .is_some();
        }
        if ![
            b"\"token_usage_record\"".as_slice(),
            b"\"token_count\"",
            b"\"agent_message\"",
        ]
        .iter()
        .any(|s| memchr::memmem::find(top, s).is_some())
        {
            break;
        }
        if header.last() != Some(&b'\n') {
            let _ = input.skip_until(b'\n');
        }
    }
    false
}

pub fn scan(path: &Path, from: u64, end: u64) -> Res<(Vec<Msg>, u64)> {
    let mut result = Vec::new();
    let offset = scan_batches(path, from, end, |_, batch| {
        result.extend(batch);
        Ok(())
    })?;
    Ok((result, offset))
}
fn scan_batches(
    path: &Path,
    from: u64,
    end: u64,
    mut consume: impl FnMut(u64, Vec<Msg>) -> Res<()>,
) -> Res<u64> {
    use std::io::Read;
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let start = from.saturating_sub(1);
    f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
    let mut reader = BufReader::with_capacity(128 * 1024, f.take(end.saturating_sub(start)));
    let mut offset = start;
    if from > 0 {
        offset += reader.skip_until(b'\n').map_err(|e| e.to_string())? as u64;
    }
    let mut items = Vec::new();
    let mut buf = Vec::new();
    // Compaction snapshots contain entire nested conversations. Reject
    // known non-display records by their top-level canonical header before
    // searching the body. Alternate JSON layouts still take the full path.
    static SKIP: OnceLock<regex::bytes::Regex> = OnceLock::new();
    let skip = SKIP.get_or_init(|| regex::bytes::Regex::new(
        r#"^\{"timestamp":"[0-9TZ.:+\-]+",(?:"ordinal":[0-9]+,)?"type":(?:"(?:compacted|token_usage_record|world_state|turn_context)"|"response_item","payload":\{"type":"(?:custom_tool_call_output|reasoning)"|"event_msg","payload":\{"type":"(?:token_count|user_message)")"#
    ).expect("static rollout header pattern"));
    let markers = [
        r#""message""#,
        r#""function_call""#,
        r#""custom_tool_call""#,
        r#""agent_message""#,
        r#""agent_status"#,
        r#""collaboration_message""#,
        r#""send_message_to_thread""#,
    ]
        .map(|kind| memchr::memmem::Finder::new(kind.as_bytes()));
    let mut boundary = offset + 8 * 1024 * 1024;
    while offset < end {
        if offset >= boundary {
            consume(offset, std::mem::take(&mut items))?;
            boundary = offset + 8 * 1024 * 1024;
        }
        let (n, complete) =
            crate::rollout_media::record(&mut reader, &mut buf, None).map_err(|e| e.to_string())?;
        if !complete {
            break;
        }
        // Field order is not part of the JSONL contract. In particular,
        // attachments and long metadata may precede payload.type.
        if !skip.is_match(&buf[..buf.len().min(256)])
            && markers.iter().any(|marker| marker.find(&buf).is_some())
        {
            if let Some(row) = extract(&buf, offset) {
                if !compaction_follows(path, offset + n, &buf, &row) {
                    items.push(row)
                }
            }
        }
        offset += n;
    }
    consume(offset, items)?;
    Ok(offset)
}
struct Cache {
    created: Option<SystemTime>,
    mtime: SystemTime,
    length: u64,
    next: u64,
    rows: Vec<(Arc<Msg>, String)>,
    heap_bytes: usize,
}

impl Cache {
    fn push(&mut self, msg: Arc<Msg>, key: String) {
        self.heap_bytes += std::mem::size_of::<Msg>()
            + 2 * std::mem::size_of::<usize>()
            + msg
                .blocks
                .iter()
                .map(|(_, v)| v.capacity() + std::mem::size_of::<(bool, String)>())
                .sum::<usize>()
            + msg.text.capacity()
            + msg.who.capacity()
            + msg.at.capacity()
            + msg.peer.as_ref().map_or(0, String::capacity)
            + msg.filenames.capacity() * std::mem::size_of::<String>()
            + msg.filenames.iter().map(String::capacity).sum::<usize>()
            + msg
                .tool
                .as_ref()
                .map_or(0, |t| t.call.capacity() + t.title.capacity())
            + key.capacity();
        self.rows.push((msg, key));
    }

    fn bytes(&self) -> usize {
        self.heap_bytes + self.rows.capacity() * std::mem::size_of::<(Arc<Msg>, String)>()
    }
}

// Only bookkeeping takes the shared lock. File reads and progress callbacks
// run under the individual rollout's lock, including searches from a phone.
type Slot = Arc<Mutex<Option<Cache>>>;
type Pool = std::collections::VecDeque<(PathBuf, Slot)>;
static INDEX: OnceLock<Mutex<Pool>> = OnceLock::new();

struct Lease(Slot);
impl Lease {
    fn acquire(path: &Path) -> Res<Self> {
        let mut pool = INDEX
            .get_or_init(Default::default)
            .lock()
            .map_err(|_| "Chỉ mục đang bận")?;
        let entry = pool
            .iter()
            .position(|(p, _)| p == path)
            .and_then(|i| pool.remove(i))
            .unwrap_or_else(|| (path.to_owned(), Slot::default()));
        let lease = Self(entry.1.clone());
        pool.push_back(entry);
        Ok(lease)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        // Called after releasing the per-file lock. Never evict in-flight
        // scans or wait on one while holding the pool lock. Free outside it.
        let mut retired = Vec::new();
        let Ok(mut pool) = INDEX.get().unwrap().lock() else {
            return;
        };
        let mut kept = 0;
        let mut bytes = 0;
        for i in (0..pool.len()).rev() {
            let (_, slot) = &pool[i];
            let own = usize::from(Arc::ptr_eq(slot, &self.0));
            if Arc::strong_count(slot) > 1 + own {
                continue;
            }
            let size = match slot.try_lock() {
                Ok(c) => c.as_ref().map_or(0, Cache::bytes),
                Err(_) => usize::MAX / 2,
            };
            // Always keep the most recent index, even for an unusually
            // large chat, so paging through its results never re-scans it.
            if kept > 0 && (kept >= 4 || bytes + size > 64 * 1024 * 1024) {
                retired.push(pool.remove(i).unwrap());
            } else {
                bytes += size;
                kept += 1;
            }
        }
        drop(pool);
    }
}
pub fn messages(path: &Path, q: &str, limit: usize) -> Res<(Vec<Arc<Msg>>, bool)> {
    read_page(path, q, limit, None)
}
pub fn read_page(
    path: &Path,
    q: &str,
    limit: usize,
    anchor: Option<u64>,
) -> Res<(Vec<Arc<Msg>>, bool)> {
    progressive(path, q, limit, anchor, |_, _| true)
}
pub fn progressive(
    path: &Path,
    q: &str,
    limit: usize,
    anchor: Option<u64>,
    report: impl FnMut(u64, Vec<Arc<Msg>>) -> bool,
) -> Res<(Vec<Arc<Msg>>, bool)> {
    page(path, q, limit, anchor, None, None, None, report)
}

/// Read both sides of a search hit under one index lock. Each side has its
/// own continuation flag, even if the hit is the first or last message.
pub fn context_page(path: &Path, pos: u64, radius: usize) -> Res<(Vec<Arc<Msg>>, bool, bool)> {
    let mut newer = false;
    let (rows, older) = page(
        path,
        "",
        radius.saturating_add(1),
        Some(pos),
        None,
        None,
        Some(&mut newer),
        |_, _| true,
    )?;
    Ok((rows, older, newer))
}
/// The exclusive byte offset remains stable when the JSONL grows between pages.
pub fn before_page(
    path: &Path,
    q: &str,
    limit: usize,
    before: Option<u64>,
) -> Res<(Vec<Arc<Msg>>, bool)> {
    page(path, q, limit, None, before, None, None, |_,_| true)
}
/// Give remote searches a turn boundary. A cancelled scan has already
/// committed complete records to the shared index. No client cursor can
/// cause us to skip unindexed rows.
pub fn search_slice(
    path: &Path,
    q: &str,
    limit: usize,
    budget: std::time::Duration,
) -> Res<(Vec<Arc<Msg>>, bool, Option<u64>)> {
    let start = std::time::Instant::now();
    let mut partial = None;
    let result = progressive(path, q, limit, None, |percent, rows| {
        if start.elapsed() < budget {
            return true;
        }
        partial = Some((rows, false, Some(percent)));
        false
    });
    match partial {
        Some(preview) => Ok(preview),
        None => result.map(|(rows, more)| (rows, more, None)),
    }
}
pub fn after_page(path:&Path, limit:usize, after:u64) -> Res<(Vec<Arc<Msg>>,bool)> {
    // An incremental phone refresh must not first build the complete index for
    // a multi-GB rollout.  The cursor is the byte offset returned in `Msg.pos`,
    // so a forward, line-aligned scan can start immediately after that row.
    // This also avoids taking the per-rollout cache mutex while the file is
    // being streamed.  Keep one extra row to determine `more` without a second
    // request; stopping at the batch boundary is safe because scan_batches
    // commits only complete JSONL records.
    let end = path.metadata().map_err(|e| e.to_string())?.len();
    if after >= end {
        return Ok((Vec::new(), false));
    }
    let mut rows: Vec<Arc<Msg>> = Vec::with_capacity(limit.saturating_add(1));
    let result = scan_batches(path, after, end, |_, batch| {
        for row in batch {
            if row.pos > after {
                rows.push(Arc::new(row));
                if rows.len() > limit {
                    return Err("__after_page_done__".into());
                }
            }
        }
        Ok(())
    });
    if let Err(error) = result
        && error != "__after_page_done__"
    {
        return Err(error);
    }
    let more = rows.len() > limit;
    rows.truncate(limit);
    Ok((rows, more))
}
// Read disjoint, line-aligned windows. A single image-heavy row may span
// many windows. Find its start once and keep enough older rows to scroll.
fn recent(path: &Path, mut end: u64, limit: usize) -> Res<(Vec<Arc<Msg>>, bool)> {
    use std::io::Read;
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut scratch = vec![0u8; 128 * 1024];
    let mut newest = Vec::with_capacity(limit);
    let mut span = 512 * 1024;
    loop {
        let mut start = end.saturating_sub(span);
        while start > 0 {
            let left = start.saturating_sub(scratch.len() as u64);
            let block = &mut scratch[..(start - left) as usize];
            file.seek(SeekFrom::Start(left))
                .map_err(|e| e.to_string())?;
            file.read_exact(block).map_err(|e| e.to_string())?;
            if let Some(i) = memchr::memrchr(b'\n', block) {
                start = left + i as u64 + 1;
                break;
            }
            start = left;
        }
        let (rows, _) = scan(path, start, end)?;
        let remaining = limit - newest.len();
        let more = rows.len() > remaining || start > 0;
        newest.extend(rows.into_iter().rev().take(remaining).map(Arc::new));
        if newest.len() == limit || start == 0 {
            newest.reverse();
            return Ok((newest, more));
        }
        end = start;
        span = (span * 2).min(4 * 1024 * 1024);
    }
}
fn page(
    path: &Path,
    q: &str,
    limit: usize,
    anchor: Option<u64>,
    before: Option<u64>,
    after: Option<u64>,
    context_newer: Option<&mut bool>,
    mut report: impl FnMut(u64, Vec<Arc<Msg>>) -> bool,
) -> Res<(Vec<Arc<Msg>>, bool)> {
    let query = fold(q);
    let finder = memchr::memmem::Finder::new(query.as_bytes());
    if anchor.is_none() && after.is_none() && query.is_empty() && limit <= 60 {
        let end = path.metadata().map_err(|e| e.to_string())?.len();
        let end = before.unwrap_or(end).min(end);
        return recent(path, end, limit);
    }
    let lease = Lease::acquire(path)?;
    let mut lock = lease.0.lock().map_err(|_| "Chỉ mục đang bận")?;
    // Another reader may have appended rows while this request was waiting.
    let meta = path.metadata().map_err(|e| e.to_string())?;
    let end = meta.len();
    let mtime = meta.modified().map_err(|e| e.to_string())?;
    let created = meta.created().ok();
    if lock.as_ref().is_none_or(|c| {
        c.created != created || c.length > end || (c.length == end && c.mtime != mtime)
    }) {
        *lock = Some(Cache {
            created,
            heap_bytes: 0,
            mtime,
            length: 0,
            next: 0,
            rows: Vec::new(),
        })
    }
    let cache = lock.as_mut().unwrap();
    // Resume at a complete JSONL boundary. A cancelled query leaves a reusable prefix.
    if cache.length != end {
        let mut last_report = std::time::Instant::now();
        let mut preview = std::collections::VecDeque::new();
        if !query.is_empty() {
            for (m, _) in cache
                .rows
                .iter()
                .rev()
                .filter(|(_, k)| finder.find(k.as_bytes()).is_some())
                .take(limit)
            {
                preview.push_front(m.clone());
            }
        }
        let mut shown = false;
        scan_batches(path, cache.next, end, |next, batch| {
            for v in batch {
                let mut key = fold(&search_source(&v));
                if formatted(&v) {
                    let visible = fold(&crate::markup::visible_text(&v.text));
                    if !visible.is_empty() && visible != key {
                        key.reserve_exact(visible.len() + 1);
                        key.push('\0');
                        key.push_str(&visible);
                    }
                }
                let row = Arc::new(v);
                if !query.is_empty() && finder.find(key.as_bytes()).is_some() {
                    preview.push_back(row.clone());
                    if preview.len() > limit {
                        preview.pop_front();
                    }
                }
                cache.push(row, key);
            }
            cache.next = next;
            cache.length = next;
            cache.mtime = mtime;
            if next < end
                && ((!shown && !preview.is_empty()) || last_report.elapsed().as_millis() >= 80)
            {
                shown |= !preview.is_empty();
                if !report(next * 100 / end, preview.iter().cloned().collect()) {
                    return Err("Đã chuyển truy vấn".into());
                }
                last_report = std::time::Instant::now();
            }
            Ok(())
        })?;
        cache.length = end;
    }
    if let Some(pos) = anchor {
        let i = cache
            .rows
            .binary_search_by_key(&pos, |(m, _)| m.pos)
            .map_err(|_| "Tin nhắn đã thay đổi")?;
        let radius = limit.saturating_sub(1);
        let last = if let Some(newer) = context_newer {
            let last = i.saturating_add(radius).min(cache.rows.len() - 1);
            *newer = last + 1 < cache.rows.len();
            last
        } else {
            i
        };
        return Ok((
            cache.rows[i.saturating_sub(radius)..=last]
                .iter()
                .map(|(m, _)| m.clone())
                .collect(),
            i >= limit,
        ));
    }
    if let Some(pos) = after {
        let start = cache.rows.partition_point(|(m,_)|m.pos<=pos);
        let end = (start+limit).min(cache.rows.len());
        return Ok((
            cache.rows[start..end]
                .iter()
                .map(|(m, _)| m.clone())
                .collect(),
            end < cache.rows.len(),
        ));
    }
    let upper = before.map_or(cache.rows.len(), |pos| {
        cache.rows.partition_point(|(m, _)| m.pos < pos)
    });
    let mut hits: Vec<_> = cache.rows[..upper]
        .iter()
        .rev()
        .filter(|(_, k)| finder.find(k.as_bytes()).is_some())
        .take(limit + 1)
        .map(|(m, _)| m.clone())
        .collect();
    let more = hits.len() > limit;
    hits.truncate(limit);
    hits.reverse();
    Ok((hits, more))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

pub fn peer_label(msg:&Msg,chats:&[Chat])->Option<Value>{
    peer_in(msg, chats, None)
}

pub fn peer_in(msg: &Msg, chats: &[Chat], parent: Option<&str>) -> Option<Value> {
    // A child's input_text is delivered by its verified parent. Resolve
    // /root in the context of this view, never against the global list.
    if let Some(id) = parent.filter(|_| matches!(msg.who.as_str(), "Bạn" | "Chat cha")) {
        let target = chats.iter().find(|chat| chat.id == id);
        return Some(serde_json::json!({"kind":"Chat cha","out":false,
            "name":target.map(|chat| &chat.name), "thread":target.map(|chat| &chat.id)}));
    }
    if msg.who == "Hẹn giờ" {
        return Some(serde_json::json!({"kind":"Hẹn giờ","out":false}));
    }
    let id=msg.peer.as_deref()?;
    let target=chats.iter().find(|c|c.id==id);
    let out =
        msg.tool.is_some() || matches!(msg.who.as_str(), "Gửi tới" | "Gửi lỗi" | "Chưa xác nhận");
    let role = if msg.who == "Chat cha" {
        "Chat cha"
    } else if msg.who == "Agent"
        || id.starts_with('/')
        || msg
            .tool
            .as_ref()
            .is_some_and(|t| t.title.starts_with("Agent"))
    {
        "Agent"
    } else {
        "Chat"
    };
    let name=target.map(|c|c.name.clone()).or_else(||{
        if role=="Agent" && uuid::Uuid::parse_str(id).is_err() && id!="/root" {
            id.rsplit('/')
                .next()
                .filter(|v| !v.is_empty() && *v != "root")
                .map(|v| v.replace('_', " "))
        } else {
            None
        }
    });
    let warning=matches!(msg.who.as_str(),"Gửi lỗi"|"Chưa xác nhận").then_some(&msg.who);
    Some(
        serde_json::json!({"kind":role,"out":out,"name":name,"thread":target.map(|c|&c.id),"agent_ref":(role=="Agent").then_some(id),"warning":warning}),
    )
}
