//! Typed answers share the existing durable receipt ledger with the installed client.
use super::{Relay, base, valid_thread};
use crate::questions::{METHOD, identity, question_schema, signature, validate};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Value, json};
use std::time::Duration;
type Res<T> = Result<T, String>;

const UNKNOWN: &str =
    "Chưa rõ câu trả lời đã được nhận. Kiểm tra trong phiên trên máy tính; không gửi lại tự động.";
fn ledger() -> Res<Connection> {
    let folder = base()?.join("rust-preview");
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
    let path = base()?.join("rust-preview/questions.sqlite");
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
    let c = Relay::of(id)?;
    let snapshot = c.prepare_http("/v1/pending", None)?.submit()?;
    if snapshot["alive"] != true || snapshot["epoch"] != c.epoch {
        return Err("Kết nối câu hỏi Desktop chưa sẵn sàng".into());
    }
    let mut other = snapshot["pending"].as_array().is_some_and(|a| {
        a.iter()
            .any(|r| r["thread_id"] == id && r["state"] == "pending" && r["method"] != METHOD)
    });
    let mut requests = snapshot["pending"]
        .as_array()
        .ok_or("Danh sách câu hỏi không hợp lệ")?
        .iter()
        .filter(|r| {
            r["thread_id"] == id
                && r["method"] == METHOD
                && r["state"] == "pending"
                && r["epoch"] == c.epoch
        })
        .cloned()
        .collect::<Vec<_>>();
    for r in &mut requests {
        r["transport"] = json!("desktop-relay");
    }
    if snapshot["async_questions"] == true {
        if let Ok(mut cards) = crate::data::async_cards_with_drafts(id) {
            for r in &mut cards {
                r["epoch"] = json!(c.epoch);
            }
            requests.extend(cards)
        } else {
            other = true;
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
    Ok(json!({"epoch":c.epoch,"thread_id":id,"requests":requests,"has_other_pending":other}))
}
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
    let (path, body) = crate::questions::wire_answer(
        id,
        current["epoch"].as_str().ok_or("Missing epoch")?,
        fresh,
        response,
    )?;
    let c = Relay::of(id)?;
    if current["epoch"] != c.epoch {
        return Err("Kết nối Desktop đã thay đổi; chưa gửi".into());
    }
    let prepared = c.prepare(path, body)?;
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
            Some("not_ready") => "Phiên chưa sẵn sàng. Chưa gửi.",
            _ => "Câu trả lời bị từ chối. Bạn có thể thử lại.",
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

pub fn dispatch(request: &Value) -> Res<Value> {
    let id = request["thread"].as_str().ok_or("Missing thread")?;
    valid_thread(id)?;
    if request["action"] == "question_answer" || request["action"] == "answer" {
        mobile_answer(
            id,
            request["signature"].as_str().ok_or("Missing signature")?,
            &request["response"],
        )
    } else {
        let mut reply = read(id)?;
        if reply["requests"].as_array().is_some_and(Vec::is_empty)
            && reply["has_other_pending"] != true
            && crate::data::claude::known(id).is_some()
            && let Some(ask) = crate::data::claude::standing(id)
        {
            reply["standing_id"] = ask.into();
            reply["has_other_pending"] = true.into();
        }
        let mut drafts = Vec::new();
        let requests = reply["requests"].as_array_mut().unwrap();
        for row in requests.iter_mut() {
            let draft_only = row["draft_only"] == true;
            let questions=question_schema(row).unwrap_or_default().into_iter().map(|q|json!({
                "id":q.id,"question":q.title,"header":q.header,"isSecret":q.secret,"isOther":q.other,"multiSelect":q.multiple,
                "options":q.options.iter().map(|o|&o.label).collect::<Vec<_>>(),
                "descriptions":q.options.iter().map(|o|&o.description).collect::<Vec<_>>()
            })).collect::<Vec<_>>();
            *row = json!({"signature":row["signature"],"questions":questions,"can_answer":row["can_answer"],"delivery":row["delivery"]});
            if draft_only {
                drafts.push(row.take());
            }
        }
        // Older clients must never render a completed turn as a pending prompt.
        requests.retain(|row| !row.is_null());
        if !drafts.is_empty() {
            reply["draft_questions"] = Value::Array(drafts);
        }
        Ok(reply)
    }
}
