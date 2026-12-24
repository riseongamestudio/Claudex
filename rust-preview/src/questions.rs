//! User-driven typed native questions. No approval grants or automatic replies.
use crate::{history, relay};
use dioxus::prelude::*;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{Read, Seek, SeekFrom},
    sync::{Mutex, OnceLock},
    time::{Duration, SystemTime},
};
type Res<T> = Result<T, String>;
const METHOD: &str = "item/tool/requestUserInput";
const LIMIT: usize = 256 * 1024;
const UNKNOWN: &str =
    "Chưa rõ câu trả lời đã được nhận. Kiểm tra trong Codex Desktop; không gửi lại tự động.";
const REPLY_START: &str = "<send_user_message_question_reply>";
const REPLY_END: &str = "</send_user_message_question_reply>";

#[derive(Clone)]
struct Question {
    id: String,
    title: String,
    header: String,
    options: Vec<(String, String)>,
    other: bool,
    secret: bool,
    multiple: bool,
}
fn question_schema(request: &Value) -> Res<Vec<Question>> {
    if request["method"] != METHOD {
        return Err("Cần trả lời trong Codex Desktop".into());
    }
    let questions = request["params"]["questions"]
        .as_array()
        .filter(|q| !q.is_empty())
        .ok_or("Câu hỏi không có nội dung hỗ trợ")?;
    let mut ids = HashSet::new();
    let mut out = Vec::new();
    for q in questions {
        let id = q["id"]
            .as_str()
            .filter(|s| !s.is_empty() && !s.contains('\0'))
            .ok_or("Mã câu hỏi không hợp lệ")?;
        let title = q["question"]
            .as_str()
            .filter(|s| !s.contains('\0'))
            .ok_or("Nội dung câu hỏi không hợp lệ")?;
        if !ids.insert(id) {
            return Err("Mã câu hỏi bị trùng".into());
        }
        let mut options = Vec::new();
        let mut labels = HashSet::new();
        if !q["options"].is_null() {
            for option in q["options"]
                .as_array()
                .ok_or("Kiểu lựa chọn cần Codex Desktop")?
            {
                let label = option["label"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
                    .ok_or("Lựa chọn không hợp lệ")?;
                if !labels.insert(label) {
                    return Err("Lựa chọn bị trùng".into());
                }
                options.push((
                    label.into(),
                    option["description"].as_str().unwrap_or("").into(),
                ));
            }
        }
        for flag in ["isOther", "isSecret", "multiSelect", "allowMultiple"] {
            if q.get(flag).is_some_and(|v| !v.is_null() && !v.is_boolean()) {
                return Err("Kiểu câu hỏi cần Codex Desktop".into());
            }
        }
        out.push(Question {
            id: id.into(),
            title: title.into(),
            header: q["header"].as_str().unwrap_or("").into(),
            other: q["isOther"] == true || request["transport"] == "desktop-question",
            secret: q["isSecret"] == true,
            multiple: request["transport"] != "desktop-question"
                && (q["multiSelect"] == true || q["allowMultiple"] == true),
            options,
        });
    }
    Ok(out)
}
fn validate(request: &Value, response: &Value) -> Res<()> {
    if request["state"] != "pending" {
        return Err("Câu hỏi không còn chờ trả lời".into());
    }
    let questions = question_schema(request)?;
    if response.as_object().is_none_or(|v| v.len() != 1) || !response["answers"].is_object() {
        return Err("Câu trả lời phải có kiểu answers".into());
    }
    let answers = response["answers"].as_object().unwrap();
    if answers.len() != questions.len() {
        return Err("Cần trả lời đầy đủ các câu hỏi".into());
    }
    for q in questions {
        let answer = answers.get(&q.id).ok_or("Mã câu hỏi đã thay đổi")?;
        if answer.as_object().is_none_or(|a| a.len() != 1) {
            return Err("Câu trả lời không hợp lệ".into());
        }
        let values = answer["answers"]
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 16)
            .ok_or("Chọn hoặc nhập câu trả lời")?;
        if !q.multiple && values.len() != 1 {
            return Err("Câu hỏi chỉ cho phép một câu trả lời".into());
        }
        if request["transport"] == "desktop-question" && values.len() != 1 {
            return Err("Câu hỏi gốc chỉ cho phép một câu trả lời".into());
        }
        let mut unique = HashSet::new();
        for value in values {
            let value = value
                .as_str()
                .filter(|v| !v.trim().is_empty() && !v.contains('\0') && v.chars().count() <= 16000)
                .ok_or("Câu trả lời trống hoặc vượt giới hạn 16000 ký tự; chưa gửi")?;
            if !unique.insert(value) {
                return Err("Câu trả lời bị trùng".into());
            }
            if !q.options.is_empty() && !q.other && !q.options.iter().any(|o| o.0 == value) {
                return Err("Chỉ chọn lựa chọn đã được hỏi".into());
            }
        }
    }
    Ok(())
}
fn digest(v: &Value) -> String {
    format!("{:x}", Sha256::digest(serde_json::to_vec(v).unwrap()))
}
fn identity(request: &Value) -> String {
    let ids = request["params"]["questions"]
        .as_array()
        .map(|q| q.iter().map(|v| v["id"].clone()).collect::<Vec<_>>())
        .unwrap_or_default();
    digest(&json!([
        request["thread_id"],
        request["turn_id"],
        request["method"],
        request["transport"],
        request["params"]["itemId"],
        if request["transport"] == "desktop-question" {
            Value::Null
        } else {
            request["request_id"].clone()
        },
        ids
    ]))
}
fn signature(request: &Value) -> String {
    digest(&json!([
        identity(request),
        request["epoch"],
        request["request_instance"],
        request["params"]
    ]))
}
fn ledger() -> Res<Connection> {
    let folder = relay::base()?.join("rust-preview");
    std::fs::create_dir_all(&folder).map_err(|_| "Không lưu được biên nhận câu trả lời")?;
    let c = Connection::open(folder.join("questions.sqlite"))
        .map_err(|_| "Không mở được biên nhận câu trả lời")?;
    init(&c)?;
    Ok(c)
}
fn init(c: &Connection) -> Res<()> {
    c.busy_timeout(Duration::from_secs(3))
        .map_err(|_| "Không mở được biên nhận câu trả lời")?;
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS question_answers(identity TEXT PRIMARY KEY,operation_id TEXT NOT NULL,state TEXT NOT NULL,created INTEGER NOT NULL DEFAULT(unixepoch()));").map_err(|_|"Không lưu được biên nhận câu trả lời")?;
    Ok(())
}
fn stored(c: &Connection, key: &str) -> Res<Option<(String, String)>> {
    c.query_row(
        "SELECT operation_id,state FROM question_answers WHERE identity=?",
        [key],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(|_| "Không đọc được biên nhận câu trả lời".into())
}
fn delivery(key: &str) -> Res<Option<String>> {
    let path = relay::base()?.join("rust-preview/questions.sqlite");
    if !path.exists() {
        return Ok(None);
    }
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "Không đọc được biên nhận câu trả lời")?;
    Ok(stored(&c, key)?.map(|(_, s)| {
        if s == "submitted" {
            "uncertain".into()
        } else {
            s
        }
    }))
}

/// Complete current native requests, including typed Desktop async cards. No answers/secrets are persisted.
pub fn read(id: &str) -> Res<Value> {
    uuid::Uuid::parse_str(id).map_err(|_| "Mã chat không hợp lệ")?;
    let c = relay::Client::open()?;
    let snapshot = c.call("/v1/pending", None)?;
    if snapshot["alive"] != true || snapshot["epoch"] != c.epoch {
        return Err("Kết nối câu hỏi Desktop chưa sẵn sàng".into());
    }
    let mut requests = snapshot["pending"]
        .as_array()
        .ok_or("Danh sách câu hỏi không hợp lệ")?
        .iter()
        .filter(|r| r["thread_id"] == id)
        .cloned()
        .collect::<Vec<_>>();
    for r in &mut requests {
        r["transport"] = json!("desktop-relay");
    }
    if snapshot["async_questions"] == true {
        if let Ok(mut cards) = async_cards(id) {
            for r in &mut cards {
                r["epoch"] = json!(c.epoch);
            }
            requests.extend(cards)
        }
    }
    for r in &mut requests {
        let supported = r["state"] == "pending"
            && question_schema(r).is_ok()
            && (r["transport"] != "desktop-question"
                || snapshot["supports_lossless_async_questions"] == true);
        r["can_answer"] = json!(supported);
        r["signature"] = json!(signature(r));
        r["delivery"] = json!(delivery(&identity(r))?);
    }
    Ok(json!({"epoch":c.epoch,"thread_id":id,"requests":requests}))
}
/// Minimal phone view: no native request IDs, request instances, method parameters,
/// approval commands, or stored answer text are exposed to the mobile UI.
pub fn mobile_read(id: &str) -> Res<Value> {
    let raw = read(id)?;
    let requests=raw["requests"].as_array().unwrap().iter().map(|request|{
        let questions=question_schema(request).unwrap_or_default().into_iter().map(|q|
            json!({"id":q.id,"question":q.title,"isSecret":q.secret,"isOther":q.other,"multiSelect":q.multiple,"options":q.options.into_iter().map(|o|o.0).collect::<Vec<_>>()})).collect::<Vec<_>>();
        json!({"signature":signature(request),"questions":questions,"can_answer":request["can_answer"],"delivery":request["delivery"]})
    }).collect::<Vec<_>>();
    Ok(json!({"epoch":raw["epoch"],"requests":requests}))
}
/// A mobile user explicitly answers the exact server-side signature they reviewed.
/// The full native envelope stays on PC; answer() performs its own final fresh recheck.
pub fn mobile_answer(id: &str, expected_signature: &str, response: &Value) -> Res<Value> {
    if expected_signature.len() != 64 || !expected_signature.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("Mã câu hỏi không hợp lệ".into());
    }
    let raw = read(id)?;
    let request = raw["requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| signature(r) == expected_signature && r["can_answer"] == true)
        .ok_or("Câu hỏi đã thay đổi hoặc không còn chờ trả lời")?;
    answer(id, request, response)
}
/// User-triggered only. `request` must be the exact object returned by read(); `response`
/// is {answers:{opaqueQuestionId:{answers:[fullText]}}}. Unknown/approval types cannot use this API.
pub fn answer(id: &str, request: &Value, response: &Value) -> Res<Value> {
    validate(request, response)?;
    if request["thread_id"] != id {
        return Err("Câu hỏi thuộc chat khác".into());
    }
    let key = identity(request);
    let current = read(id)?;
    let fresh = current["requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| signature(r) == signature(request) && r["can_answer"] == true)
        .ok_or("Câu hỏi đã thay đổi hoặc đã được trả lời; hãy tải lại")?;
    validate(fresh, response)?;
    let (path, body) = if fresh["transport"] == "desktop-question" {
        (
            "/v1/question/respond",
            json!({"epoch":current["epoch"],"request":fresh,"response":response}),
        )
    } else {
        if !matches!(fresh["request_id"], Value::String(_) | Value::Number(_))
            || fresh["request_instance"].as_str().is_none()
        {
            return Err("Thiếu danh tính câu hỏi gốc".into());
        }
        (
            "/v1/respond",
            json!({"epoch":fresh["epoch"],"thread_id":id,"turn_id":fresh["turn_id"],"request_id":fresh["request_id"],"request_instance":fresh["request_instance"],"response":response}),
        )
    };
    if serde_json::to_vec(&body)
        .map_err(|_| "Câu trả lời không hợp lệ")?
        .len()
        > LIMIT
    {
        return Err("Câu hỏi và câu trả lời vượt 256 KiB; chưa gửi, nội dung vẫn được giữ".into());
    }
    let c = relay::Client::open()?;
    if current["epoch"] != c.epoch {
        return Err("Kết nối Desktop đã thay đổi; chưa gửi".into());
    }
    let prepared = c.prepare(path, Some(body))?;
    let db = ledger()?;
    let op = uuid::Uuid::new_v4().to_string();
    if db.execute("INSERT OR IGNORE INTO question_answers(identity,operation_id,state) VALUES(?,?,'submitted')",params![key,op]).map_err(|_|"Không lưu được biên nhận; chưa gửi")?!=1 {
        let (operation,state)=stored(&db,&key)?.ok_or("Không đọc được biên nhận")?;
        return Ok(json!({"state":if state=="submitted"{"uncertain"}else{&state},"operation_id":operation,"duplicate":true}));
    }
    // From this durable boundary onward every missing/invalid response is uncertain. Never retry.
    let reply = prepared.submit();
    if let Ok(v) = &reply
        && path == "/v1/question/respond"
        && v["epoch"] == c.epoch
        && v["thread_id"] == id
        && v["submitted"] == false
        && v["state"] == "rejected"
        && v["may_have_sent"] == false
    {
        db.execute("DELETE FROM question_answers WHERE identity=? AND operation_id=? AND state='submitted'",params![key,op]).map_err(|_|UNKNOWN)?;
        return Err(match v["reason"].as_str() {
            Some("question_changed") => "Câu hỏi đã thay đổi. Hãy kiểm tra lại lựa chọn.",
            Some("verification_failed") => "Chưa xác minh được câu hỏi trong lịch sử. Chưa gửi.",
            Some("not_ready") => "Phiên Codex chưa sẵn sàng. Chưa gửi.",
            _ => "Codex từ chối câu trả lời. Bạn có thể thử lại.",
        }
        .into());
    }
    let accepted = reply.as_ref().is_ok_and(|v| {
        v["submitted"] == true
            && v["epoch"] == c.epoch
            && (path != "/v1/question/respond" || v["thread_id"] == id)
            && (path != "/v1/respond"
                || (v["request_id"] == fresh["request_id"]
                    && v["request_instance"] == fresh["request_instance"]))
    });
    let state = if accepted { "accepted" } else { "uncertain" };
    db.execute(
        "UPDATE question_answers SET state=? WHERE identity=?",
        params![state, key],
    )
    .map_err(|_| UNKNOWN)?;
    if accepted {
        Ok(json!({"state":"accepted","operation_id":op}))
    } else {
        Err(UNKNOWN.into())
    }
}

// Shared by desktop and mobile monitors. Slow/unavailable relay I/O and async
// history projection run on one worker, never while rendering or holding a
// monitor lock. Only thread IDs leave this cache.
#[derive(Default)]
struct PendingStatus {
    epoch: String,
    ids: Vec<String>,
    busy: bool,
    checked: Option<std::time::Instant>,
}
pub fn pending_status_ids() -> Vec<String> {
    use std::sync::Arc;
    static STATUS: OnceLock<Arc<Mutex<PendingStatus>>> = OnceLock::new();
    let shared = STATUS
        .get_or_init(|| Arc::new(Mutex::new(PendingStatus::default())))
        .clone();
    let Ok(client) = relay::Client::open() else {
        return vec![];
    };
    let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
    if state.epoch != client.epoch {
        state.epoch = client.epoch.clone();
        state.ids.clear();
        state.checked = None;
    }
    if !state.busy
        && state
            .checked
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(3))
    {
        state.busy = true;
        let target = shared.clone();
        std::thread::spawn(move || {
            let result = pending_snapshot_ids(&client);
            let mut state = target.lock().unwrap_or_else(|e| e.into_inner());
            if state.epoch == client.epoch {
                // Do not display a stale attention marker after disconnect.
                state.ids = result.unwrap_or_default();
                state.checked = Some(std::time::Instant::now());
            }
            state.busy = false;
        });
    }
    state.ids.clone()
}
fn pending_snapshot_ids(client: &relay::Client) -> Res<Vec<String>> {
    let snapshot = client.call("/v1/pending", None)?;
    if snapshot["alive"] != true || snapshot["epoch"] != client.epoch {
        return Err("Kết nối câu hỏi Desktop chưa sẵn sàng".into());
    }
    let mut ids = snapshot["pending"]
        .as_array()
        .ok_or("Danh sách câu hỏi không hợp lệ")?
        .iter()
        .filter(|r| r["state"].as_str().is_none_or(|s| s == "pending"))
        .filter_map(|r| r["thread_id"].as_str())
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if snapshot["async_questions"] == true {
        // One indexed chat listing, then metadata-cache hits for unchanged
        // rollouts. No per-chat relay calls or answer-ledger reads.
        type AsyncStatus = HashMap<String, (u64, Option<SystemTime>, bool, i64)>;
        static ASYNC: OnceLock<Mutex<AsyncStatus>> = OnceLock::new();
        let mut previous = ASYNC
            .get_or_init(Mutex::default)
            .lock()
            .map_err(|_| "Không đọc được câu hỏi")?;
        let mut chats = history::list(&history::home())?;
        chats.sort_by_key(|chat| {
            (
                previous.get(&chat.id).map_or(0, |v| v.3),
                std::cmp::Reverse(chat.updated),
            )
        });
        let current: HashSet<_> = chats.iter().map(|chat| chat.id.clone()).collect();
        previous.retain(|id, _| current.contains(id.as_str()));
        let mut scanned = 0;
        for chat in chats {
            let Ok(meta) = std::fs::metadata(&chat.path) else {
                previous.remove(&chat.id);
                continue;
            };
            let stamp = (meta.len(), meta.modified().ok());
            let changed = previous.get(&chat.id).is_none_or(|v| (v.0, v.1) != stamp);
            if changed && (scanned < 4 || previous.get(&chat.id).is_some_and(|v| v.2)) {
                scanned += 1;
                // A partial write is transient. Do not cache it as a resolved question.
                let Ok(cards) = async_cards_chat(&chat) else {
                    if previous.get(&chat.id).is_some_and(|v| v.2) {
                        ids.push(chat.id);
                    }
                    continue;
                };
                let pending = !cards.is_empty();
                previous.insert(
                    chat.id.clone(),
                    (stamp.0, stamp.1, pending, chrono::Utc::now().timestamp()),
                );
            }
            if previous.get(&chat.id).is_some_and(|v| v.2) {
                ids.push(chat.id);
            }
        }
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

// Selected-chat metadata only; cached including empty results. Native server revalidates
// every async question against current original history before admitting its answer.
type CardCache = HashMap<String, (u64, Option<SystemTime>, Vec<Value>)>;
fn async_cards(id: &str) -> Res<Vec<Value>> {
    let chat = history::list(&history::home())?
        .into_iter()
        .find(|c| c.id == id)
        .ok_or("Không tìm thấy chat Desktop gốc")?;
    async_cards_chat(&chat)
}
fn async_cards_chat(chat: &history::Chat) -> Res<Vec<Value>> {
    static CACHE: OnceLock<Mutex<CardCache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let id = chat.id.as_str();
    let before = std::fs::metadata(&chat.path).map_err(|_| "Không đọc được câu hỏi")?;
    let stamp = (before.len(), before.modified().ok());
    if let Some((size, time, cards)) = cache.lock().map_err(|_| "Không đọc được câu hỏi")?.get(id)
    {
        if (*size, *time) == stamp {
            return Ok(cards.clone());
        }
    }
    let mut file = File::open(&chat.path).map_err(|_| "Không đọc được câu hỏi")?;
    let start = stamp.0.saturating_sub(4 * 1024 * 1024);
    file.seek(SeekFrom::Start(start))
        .map_err(|_| "Không đọc được câu hỏi")?;
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(stamp.0 - start)
        .read_to_end(&mut bytes)
        .map_err(|_| "Không đọc được câu hỏi")?;
    if bytes.last() != Some(&b'\n') {
        return Err("Câu hỏi đang được cập nhật".into());
    }
    let skip = if start > 0 {
        bytes
            .iter()
            .position(|b| *b == b'\n')
            .map(|i| i + 1)
            .unwrap_or(bytes.len())
    } else {
        0
    };
    let mut cards = Vec::new();
    for line in bytes[skip..]
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
    {
        let v: Value = serde_json::from_slice(line).map_err(|_| "Chưa xác minh đầy đủ câu hỏi")?;
        project_async(&mut cards, &v, id)?;
    }
    let after = std::fs::metadata(&chat.path).map_err(|_| "Không đọc được câu hỏi")?;
    if (after.len(), after.modified().ok()) != stamp {
        return Err("Câu hỏi đang được cập nhật".into());
    }
    let mut cache = cache.lock().map_err(|_| "Không đọc được câu hỏi")?;
    if cache.len() > 2048 {
        cache.clear()
    }
    cache.insert(id.into(), (stamp.0, stamp.1, cards.clone()));
    Ok(cards)
}
fn project_async(cards: &mut Vec<Value>, v: &Value, id: &str) -> Res<()> {
    let p = &v["payload"];
    if v["type"] == "event_msg"
        && matches!(
            p["type"].as_str(),
            Some("task_started" | "turn_aborted" | "task_aborted" | "shutdown_complete")
        )
    {
        cards.clear();
        return Ok(());
    }
    if v["type"] == "event_msg"
        && p["type"] == "item_completed"
        && p.get("thread_id").is_none_or(|t| t == id)
        && p["item"]["type"] == "AgentMessage"
    {
        let item = &p["item"];
        let Some(item_id) = item["id"].as_str() else {
            return Ok(());
        };
        let Some(turn) = p["turn_id"].as_str() else {
            return Ok(());
        };
        let Some(qs) = item["questions"].as_array() else {
            return Ok(());
        };
        let mut questions = Vec::new();
        for (i, q) in qs.iter().enumerate() {
            let Some(title) = q["title"].as_str() else {
                return Ok(());
            };
            let options = if q["options"].is_null() {
                vec![]
            } else {
                q["options"]
                    .as_array()
                    .ok_or("Kiểu câu hỏi cần Desktop")?
                    .iter()
                    .map(|o| {
                        o.as_str()
                            .map(|label| json!({"label":label}))
                            .ok_or("Kiểu lựa chọn cần Desktop")
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()?
            };
            questions.push(json!({"id":json!(["request_user_input_async",item_id,i]).to_string(),"question":title,"options":options}));
        }
        if !questions.is_empty() {
            let request = json!({"thread_id":id,"turn_id":turn,"transport":"desktop-question","method":METHOD,"state":"pending","params":{"questions":questions}});
            let identity = identity(&request);
            cards.retain(|c| self::identity(c) != identity);
            cards.push(request);
            if cards.len() > 16 {
                cards.remove(0);
            }
        }
    }
    let text = if v["type"] == "event_msg" && p["type"] == "user_message" {
        p["message"]
            .as_str()
            .or(p["text"].as_str())
            .map(str::to_string)
    } else if v["type"] == "response_item" && p["type"] == "message" && p["role"] == "user" {
        p["content"].as_array().map(|parts| {
            parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
    } else {
        None
    };
    if let Some(text) = text {
        let text = text.trim();
        // Free text has no per-question key. Never dismiss multiple outstanding
        // requests or a multi-part card on an ambiguous steer.
        if cards.len() == 1
            && cards[0]["params"]["questions"]
                .as_array()
                .is_some_and(|qs| qs.len() == 1)
            && !text.is_empty()
            && !text.starts_with('<')
            && !text.starts_with("# Response annotations:")
            && !text.starts_with("# Files mentioned by the user:")
        {
            cards.clear();
        }
        if text.starts_with(REPLY_START) && text.ends_with(REPLY_END) {
            let raw = &text[REPLY_START.len()..text.len() - REPLY_END.len()];
            if let Ok(replies) = serde_json::from_str::<Vec<Value>>(raw) {
                let ids = replies
                    .iter()
                    .filter_map(|r| r["questionItemId"].as_str())
                    .collect::<HashSet<_>>();
                for card in cards.iter_mut() {
                    if let Some(qs) = card["params"]["questions"].as_array_mut() {
                        qs.retain(|q| q["id"].as_str().is_none_or(|id| !ids.contains(id)));
                    }
                }
                cards.retain(|c| {
                    c["params"]["questions"]
                        .as_array()
                        .is_some_and(|q| !q.is_empty())
                });
            }
        }
    }
    Ok(())
}

#[derive(Clone, Default)]
struct Draft {
    selected: Vec<usize>,
    other: String,
    use_other: bool,
}
fn response(questions: &[Question], drafts: &[Draft]) -> Res<Value> {
    let mut answers = Map::new();
    for (q, d) in questions.iter().zip(drafts) {
        let values = if d.use_other || q.options.is_empty() {
            vec![json!(d.other)]
        } else {
            d.selected
                .iter()
                .filter_map(|i| q.options.get(*i))
                .map(|o| json!(o.0))
                .collect()
        };
        answers.insert(q.id.clone(), json!({"answers":values}));
    }
    Ok(json!({"answers":answers}))
}

#[component]
pub fn Questions(id: String) -> Element {
    let mut active = use_signal(|| id.clone());
    let mut snapshot = use_signal(|| Ok(json!({"requests":[]})) as Res<Value>);
    use_effect(move || {
        if *active.peek() != id {
            active.set(id.clone());
            snapshot.set(Ok(json!({"requests":[]})));
        }
    });
    use_future(move || async move {
        loop {
            let id = active();
            if !crate::preferences::sandbox() || std::env::args_os().any(|a| a == "--smoke") {
                let target = id.clone();
                let next = tokio::task::spawn_blocking(move || read(&target))
                    .await
                    .unwrap_or_else(|_| Err("Không đọc được câu hỏi Desktop".into()));
                if *active.peek() == id {
                    snapshot.set(next);
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
    rsx! {style{{include_str!("questions.css")}}
        match &*snapshot.read(){Ok(value)=>rsx!{div{class:"native-questions",for request in value["requests"].as_array().into_iter().flatten(){QuestionCard{key:"{signature(request)}",request:request.clone()}}}},Err(error)=>rsx!{p{class:"question-load-error",role:"status","{error}"}}}
    }
}
#[component]
fn QuestionCard(request: Value) -> Element {
    let schema = question_schema(&request);
    let questions = schema.clone().unwrap_or_default();
    let mut drafts = use_signal(|| vec![Draft::default(); questions.len()]);
    let mut step = use_signal(|| 0usize);
    let mut busy = use_signal(|| false);
    let mut result = use_signal(String::new);
    let mut finalized = use_signal(|| false);
    let delivery = request["delivery"].as_str().unwrap_or("");
    let locked = busy() || !delivery.is_empty() || finalized() || request["can_answer"] != true;
    if schema.is_err() {
        return rsx! {div{class:"native-question desktop-only",strong{"Yêu cầu trên Codex Desktop"}p{{request["method"].as_str().unwrap_or("Yêu cầu chưa hỗ trợ")}}p{"Loại yêu cầu này cần được xem xét và trả lời trong Codex Desktop."}}};
    }
    let current = step().min(questions.len() - 1);
    let q = questions[current].clone();
    let d = drafts.read()[current].clone();
    let submit_request = request.clone();
    let submit_questions = questions.clone();
    let progress = format!("{}/{}", current + 1, questions.len());
    rsx! {div{class:"native-question",
        div{class:"question-top",strong{"Codex cần bạn trả lời"}span{"{progress}"}}
        if !q.header.is_empty(){small{"{q.header}"}}p{class:"question-title","{q.title}"}
        div{class:"question-options",for (index,(label,description))in q.options.iter().enumerate(){
            label{class:"question-option",input{r#type:if q.multiple{"checkbox"}else{"radio"},name:format!("{}-{current}",identity(&request)),checked:!d.use_other&&d.selected.contains(&index),disabled:locked,
                onchange:move |_|{let mut all=drafts.write();let d=&mut all[current];d.use_other=false;if q.multiple{if d.selected.contains(&index){d.selected.retain(|v|*v!=index)}else{d.selected.push(index)}}else{d.selected=vec![index]}}}
                span{"{label}" if !description.is_empty(){small{"{description}"}}}
            }
        }}
        if q.other&&!q.options.is_empty(){button{r#type:"button",class:"question-other",disabled:locked,"aria-pressed":d.use_other,onclick:move |_|{drafts.write()[current].use_other=true},"Trả lời khác"}}
        if q.options.is_empty()||d.use_other{
            if q.secret{input{class:"question-free",r#type:"password",autocomplete:"off",value:d.other.clone(),disabled:locked,aria_label:"Câu trả lời riêng tư",oninput:move |e|drafts.write()[current].other=e.value()}}
            else{textarea{class:"question-free",rows:3,value:d.other.clone(),disabled:locked,aria_label:"Câu trả lời",oninput:move |e|drafts.write()[current].other=e.value()}}
        }
        div{class:"question-actions",
            button{r#type:"button",disabled:busy()||current==0,onclick:move |_|step.set(current.saturating_sub(1)),"Trước"}
            if current+1<questions.len(){button{r#type:"button",disabled:busy(),onclick:move |_|step.set(current+1),"Tiếp"}}
            else{button{r#type:"button",class:"question-send",disabled:locked,onclick:move |_|{
                let reply=response(&submit_questions,&drafts.read()).and_then(|v|{validate(&submit_request,&v)?;Ok(v)});
                match reply{Err(e)=>result.set(e),Ok(reply)=>{busy.set(true);let request=submit_request.clone();spawn(async move{let id=request["thread_id"].as_str().unwrap_or("").to_string();let outcome=tokio::task::spawn_blocking(move||answer(&id,&request,&reply)).await;busy.set(false);result.set(match outcome{Ok(Ok(v))=>{finalized.set(true);if v["state"]=="accepted"{"Đã gửi; đang chờ Codex xác nhận.".into()}else{UNKNOWN.into()}},Ok(Err(e))=>{if e==UNKNOWN{finalized.set(true)}e},_=>{finalized.set(true);UNKNOWN.into()}});});}}
            },"Gửi câu trả lời"}}
        }
        if delivery.is_empty()&&!result().is_empty(){p{class:"question-status",role:"status","{result}"}}
        if request["can_answer"]!=true&&delivery.is_empty(){p{class:"question-status",role:"status","Câu hỏi hiện cần được xử lý trong Codex Desktop."}}
        if delivery=="accepted"{p{class:"question-status",role:"status","Đã gửi; đang chờ Codex xác nhận."}}
        if delivery=="uncertain"||delivery=="submitted"{p{class:"question-status",role:"status","{UNKNOWN}"}}
    }}
}

#[cfg(test)]
mod tests {
    use super::*;
    fn req() -> Value {
        json!({"method":METHOD,"state":"pending","thread_id":"t","turn_id":"turn","transport":"desktop-relay","request_id":4,"request_instance":"instance","epoch":"owner","params":{"questions":[{"id":"q","question":"full title","isOther":false,"options":[{"label":"One"},{"label":"Two","description":"full detail"}]}]}})
    }
    #[test]
    fn exact_typed_answers_and_desktop_only_approvals() {
        let r = req();
        assert!(validate(&r, &json!({"answers":{"q":{"answers":["One"]}}})).is_ok());
        assert!(validate(&r, &json!({"answers":{"q":{"answers":["arbitrary"]}}})).is_err());
        let mut approval = r;
        approval["method"] = json!("item/commandExecution/requestApproval");
        assert!(question_schema(&approval).is_err());
    }
    #[test]
    fn durable_claim_never_repeats_even_after_epoch_change() {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        let r = req();
        let key = identity(&r);
        c.execute(
            "INSERT INTO question_answers VALUES(?,'op','submitted',1)",
            [&key],
        )
        .unwrap();
        let mut newer = r;
        newer["epoch"] = json!("new-owner");
        newer["request_instance"] = json!("new-instance");
        assert_eq!(identity(&newer), key);
        assert_eq!(
            c.execute(
                "INSERT OR IGNORE INTO question_answers VALUES(?,'other','submitted',2)",
                [&key]
            )
            .unwrap(),
            0
        );
        assert_eq!(stored(&c, &key).unwrap().unwrap().1, "submitted");
    }
    #[test]
    fn async_projection_preserves_full_options_and_resolves_exact_reply() {
        let mut cards = vec![];
        let item = json!({"type":"event_msg","payload":{"type":"item_completed","turn_id":"turn","item":{"type":"AgentMessage","id":"native","questions":[{"title":"A long title","options":["Option full text"]}]}}});
        project_async(&mut cards, &item, "t").unwrap();
        let id = cards[0]["params"]["questions"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(
            cards[0]["params"]["questions"][0]["options"][0]["label"],
            "Option full text"
        );
        let mut other = item.clone();
        other["payload"]["item"]["id"] = json!("other");
        project_async(&mut cards, &other, "t").unwrap();
        project_async(&mut cards,&json!({"type":"event_msg","payload":{"type":"user_message","message":"Unrelated note"}}),"t").unwrap();
        assert_eq!(cards.len(), 2);
        let text = format!(
            "{REPLY_START}\n{}\n{REPLY_END}",
            json!([{"questionItemId":id,"question":"A long title","answer":"Option full text"}])
        );
        project_async(
            &mut cards,
            &json!({"type":"event_msg","payload":{"type":"user_message","message":text}}),
            "t",
        )
        .unwrap();
        assert_eq!(cards.len(), 1);
        assert!(
            cards[0]["params"]["questions"][0]["id"]
                .as_str()
                .unwrap()
                .contains("other")
        );
        project_async(
            &mut cards,
            &json!({"type":"event_msg","payload":{"type":"user_message","message":"Free reply"}}),
            "t",
        )
        .unwrap();
        assert!(cards.is_empty());
    }
}
