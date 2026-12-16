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
    pub pos: u64,
    pub images: usize,
    pub filenames: Vec<String>,
    pub who: String,
    pub peer: Option<String>,
    pub text: String,
    pub at: String,
    pub tool: Option<crate::activity::Tool>,
}
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for ch in s.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase) {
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
    let mut stmt=db.prepare("SELECT id,coalesce(nullif(name,''),nullif(substr(title,1,90),''),'Cuộc trò chuyện'),rollout_path,updated_at,coalesce(originator,'') FROM threads WHERE archived=0 AND source='vscode' AND (originator LIKE 'Codex Desktop%' OR coalesce(originator,'')='') AND coalesce(attached_thread_parent_id,'')='' AND coalesce(thread_source,'') IN ('','user','agent_created_thread','agent_forked_thread') ORDER BY is_pinned DESC,updated_at DESC").map_err(|e|e.to_string())?;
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
#[derive(Deserialize)]
struct Entry {
    r#type: String,
    payload: Value,
    timestamp: String,
}
pub fn at(path: &Path, pos: u64) -> Res<Msg> {
    use std::io::Read;
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    if pos > 0 {
        f.seek(SeekFrom::Start(pos - 1))
            .map_err(|e| e.to_string())?;
        let mut prev = [0];
        f.read_exact(&mut prev).map_err(|_| "Vị trí không hợp lệ")?;
        if prev[0] != b'\n' {
            return Err("Vị trí không hợp lệ".into());
        }
    }
    let mut line = Vec::new();
    BufReader::new(f.take(16 * 1024 * 1024))
        .read_until(b'\n', &mut line)
        .map_err(|e| e.to_string())?;
    extract(&line, pos).ok_or("Không còn tìm thấy thao tác".into())
}
fn extract(line: &[u8], pos: u64) -> Option<Msg> {
    // Exclude all tool arguments, reasoning, developer/system messages and transport metadata.
    let r: Entry = serde_json::from_slice(line).ok()?;
    let p = &r.payload;
    if p["channel"]=="analysis" {return None;}
    let peer=|who:&str,id:&str,text:String|->Option<Msg>{
        if text.trim().is_empty()||id.is_empty()||id.len()>400{return None}
        let at=chrono::DateTime::parse_from_rfc3339(&r.timestamp).map(|v|v.with_timezone(&chrono::Local).format("%d/%m · %H:%M").to_string()).unwrap_or_default();
        Some(Msg{pos,who:who.into(),peer:Some(id.into()),text,at,filenames:vec![],images:0,tool:None})
    };
    if r.r#type=="event_msg" && p["type"]=="item_completed" {
        let item=&p["item"];
        if item["type"]=="McpToolCall" && item["server"]=="codex_app" && item["tool"]=="send_message_to_thread"{
            let a=if let Some(raw)=item["arguments"].as_str(){serde_json::from_str::<Value>(raw).ok()?}else{item["arguments"].clone()};
            let target=a["threadId"].as_str()?;
            uuid::Uuid::parse_str(target).ok()?;
            let receipt=item["result"]["content"][0]["text"].as_str().and_then(|s|serde_json::from_str::<Value>(s).ok());
            let status=if item["status"]=="failed"||item["result"]["isError"]==true{"Gửi lỗi"}else if item["status"]=="completed"&&item["result"]["isError"]==false&&receipt.is_some_and(|v|v["threadId"]==target){"Gửi tới"}else{"Chưa xác nhận"};
            return peer(status,target,a["prompt"].as_str()?.into())
        }
    }
    if r.r#type=="response_item" && p["type"]=="function_call_output" && p["namespace"]=="codex_app" && p["name"]=="send_message_to_thread"{
        let envelope=p["output"].as_str()?.trim().strip_prefix("<codex_delegation>")?.trim().strip_suffix("</codex_delegation>")?.trim();
        let (id,rest)=envelope.strip_prefix("<source_thread_id>")?.split_once("</source_thread_id>")?;
        uuid::Uuid::parse_str(id).ok()?;
        let text=rest.trim().strip_prefix("<input>")?.strip_suffix("</input>")?.replace("&lt;","<").replace("&gt;",">").replace("&quot;","\"").replace("&#x27;","'").replace("&amp;","&");
        return peer("Chat",id,text)
    }
    if r.r#type=="response_item" && p["type"]=="agent_message"{
        let author=p["author"].as_str()?;
        p["recipient"].as_str()?;
        let text=p["content"].as_array()?.iter().map(|v|matches!(v["type"].as_str(),Some("input_text"|"output_text"|"text")).then(||v["text"].as_str()).flatten()).collect::<Option<Vec<_>>>()?.join("\n");
        return peer(if author=="/root"{"Chat cha"}else{"Agent"},author,text)
    }
    if r.r#type != "response_item" {
        return None;
    }
    if matches!(
        p["type"].as_str(),
        Some("function_call" | "custom_tool_call")
    ) {
        return crate::activity::parse(p, pos);
    }
    if p["type"] != "message" {
        return None;
    }
    let (who, kind) = match p["role"].as_str()? {
        "user" => ("Bạn", "input_text"),
        "assistant" => ("Codex", "output_text"),
        _ => return None,
    };
    let mut text = p["content"]
        .as_array()?
        .iter()
        .filter(|v| v["type"] == kind)
        .filter_map(|v| v["text"].as_str())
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
    let mut label = who.to_owned();
    if who == "Bạn" {
        if text.starts_with("<environment_context>")
            || text.starts_with("# AGENTS.md instructions")
            || text.starts_with("<permissions instructions>")
        {
            return None;
        }
        if text.starts_with("# Files mentioned by the user:") {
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
        if text.starts_with("# Response annotations:") {
            if let Some((_, s)) = text.split_once("<response-annotations>") {
                if let Some((j, rest)) = s.split_once("</response-annotations>") {
                    if let Ok(rows) = serde_json::from_str::<Vec<Value>>(j) {
                        text = rows
                            .iter()
                            .filter_map(|v| v["annotation"].as_str())
                            .chain(std::iter::once(
                                rest.trim().trim_start_matches("## My request:").trim(),
                            ))
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                }
            }
        }
        if text.starts_with("<external_automation_run>") {
            label = "Hẹn giờ".into();
            text = text
                .split_once("<instructions>")?
                .1
                .rsplit_once("</instructions>")?
                .0
                .to_string()
        }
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
    let mut boundary = offset + 8 * 1024 * 1024;
    while offset < end {
        if offset >= boundary {
            consume(offset, std::mem::take(&mut items))?;
            boundary = offset + 8 * 1024 * 1024;
        }
        buf.clear();
        let n = reader
            .by_ref()
            .take(16 * 1024 * 1024)
            .read_until(b'\n', &mut buf)
            .map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        if buf.last() != Some(&b'\n') {
            if offset + n as u64 >= end {
                break;
            }
            offset += n as u64 + reader.skip_until(b'\n').map_err(|e| e.to_string())? as u64;
            continue;
        }
        let prefix = &buf[..buf.len().min(256)];
        if (memchr::memmem::find(prefix, b"\"response_item\"").is_some()
            && ["\"message\"", "\"function_call\"", "\"custom_tool_call\"", "\"agent_message\""]
                .iter()
                .any(|k| memchr::memmem::find(prefix, k.as_bytes()).is_some()))
            || (memchr::memmem::find(prefix,b"\"function_call_output\"").is_some() || memchr::memmem::find(prefix,b"\"item_completed\"").is_some()) && memchr::memmem::find(&buf,b"send_message_to_thread").is_some()
        {
            if let Some(row) = extract(&buf, offset) {
                items.push(row)
            }
        }
        offset += n as u64;
    }
    consume(offset, items)?;
    Ok(offset)
}
struct Cache {
    path: PathBuf,
    mtime: SystemTime,
    length: u64,
    next: u64,
    rows: Vec<(Arc<Msg>, String)>,
}
static INDEX: OnceLock<Mutex<Option<Cache>>> = OnceLock::new();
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
    let (rows, older) = page(path, "", radius.saturating_add(1), Some(pos), None, None,
        Some(&mut newer), |_, _| true)?;
    Ok((rows, older, newer))
}
/// The exclusive byte offset remains stable when the JSONL grows between pages.
pub fn before_page(path:&Path, q:&str, limit:usize, before:Option<u64>) -> Res<(Vec<Arc<Msg>>,bool)> {
    page(path, q, limit, None, before, None, None, |_,_| true)
}
pub fn after_page(path:&Path, limit:usize, after:u64) -> Res<(Vec<Arc<Msg>>,bool)> {
    page(path, "", limit, None, None, Some(after), None, |_,_| true)
}
fn page(
    path: &Path, q: &str, limit: usize, anchor: Option<u64>, before: Option<u64>, after: Option<u64>,
    context_newer: Option<&mut bool>,
    mut report: impl FnMut(u64, Vec<Arc<Msg>>) -> bool,
) -> Res<(Vec<Arc<Msg>>, bool)> {
    let meta = path.metadata().map_err(|e| e.to_string())?;
    let end = meta.len();
    let query = fold(q);
    let finder = memchr::memmem::Finder::new(query.as_bytes());
    if anchor.is_none() && after.is_none() && query.is_empty() && limit <= 60 {
        let end = before.unwrap_or(end).min(end);
        let mut span = 512 * 1024;
        loop {
            let start = end.saturating_sub(span);
            let (mut v, _) = scan(path, start, end)?;
            if v.len() >= limit || start == 0 || span >= 16 * 1024 * 1024 && !v.is_empty() {
                let more = v.len() > limit || start > 0;
                v.drain(..v.len().saturating_sub(limit));
                return Ok((v.into_iter().map(Arc::new).collect(), more));
            }
            span *= 2;
        }
    }
    let mut lock = INDEX
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| "Chỉ mục đang bận")?;
    let mtime = meta.modified().map_err(|e| e.to_string())?;
    if lock
        .as_ref()
        .is_none_or(|c| c.path != path || c.length > end || (c.length == end && c.mtime != mtime))
    {
        *lock = Some(Cache {
            path: path.into(),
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
                let key = if let Some(t) = &v.tool {
                    fold(&format!("{} {}", t.title, v.text))
                } else if !v.filenames.is_empty() {
                    fold(&format!("{} {}", v.text, v.filenames.join(" ")))
                } else {
                    let mut key = fold(&v.text);
                    if v.who == "Codex" && v.text.contains(['*', '_', '~', '`', '[', '|', '&', '\\']) {
                        let visible = fold(&crate::markup::visible_text(&v.text));
                        if !visible.is_empty() && visible != key {
                            key.reserve_exact(visible.len() + 1);
                            key.push('\0');
                            key.push_str(&visible);
                        }
                    }
                    key
                };
                let row = Arc::new(v);
                if !query.is_empty() && finder.find(key.as_bytes()).is_some() {
                    preview.push_back(row.clone());
                    if preview.len() > limit {
                        preview.pop_front();
                    }
                }
                cache.rows.push((row, key));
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
        } else { i };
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
        return Ok((cache.rows[start..end].iter().map(|(m,_)|m.clone()).collect(),end<cache.rows.len()));
    }
    let upper = before.map_or(cache.rows.len(), |pos| cache.rows.partition_point(|(m,_)|m.pos<pos));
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
    if msg.who=="Hẹn giờ" {return Some(serde_json::json!({"kind":"Hẹn giờ","out":false}))}
    let id=msg.peer.as_deref()?;
    let target=chats.iter().find(|c|c.id==id);
    let out=msg.tool.is_some()||matches!(msg.who.as_str(),"Gửi tới"|"Gửi lỗi"|"Chưa xác nhận");
    let role=if msg.who=="Chat cha"{"Chat cha"}else if msg.who=="Agent"||id.starts_with('/')||msg.tool.as_ref().is_some_and(|t|t.title.starts_with("Agent")){"Agent"}else{"Chat"};
    let name=target.map(|c|c.name.clone()).or_else(||{
        if role=="Agent" && uuid::Uuid::parse_str(id).is_err() && id!="/root" {
            id.rsplit('/').next().filter(|v|!v.is_empty()&&*v!="root").map(|v|v.replace('_'," "))
        }else{None}
    });
    let warning=matches!(msg.who.as_str(),"Gửi lỗi"|"Chưa xác nhận").then_some(&msg.who);
    Some(serde_json::json!({"kind":role,"out":out,"name":name,"thread":target.map(|c|&c.id),"warning":warning}))
}
