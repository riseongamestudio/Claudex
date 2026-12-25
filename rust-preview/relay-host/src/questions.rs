//! Explicit human answers to native requests. An approval is answered as the
//! question `approvals` makes of it; one it cannot tell in full stays Desktop-only.
//!
//! The host owns authentication/epoch checks and serializes access to `Questions`.
//! Call `allow_desktop` before forwarding a Desktop response, under that same lock.
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[path = "approvals.rs"]
mod approvals;

type Res<T> = Result<T, String>;
const INPUT: &str = "item/tool/requestUserInput";
const LIMIT: usize = 256 * 1024;
const REPLY_START: &str = "<send_user_message_question_reply>";
const REPLY_END: &str = "</send_user_message_question_reply>";

#[derive(Default)]
pub struct Questions {
    pending: BTreeMap<String, Value>,
    items: BTreeMap<String, Value>,
    external: HashSet<String>,
    resolved: HashSet<String>,
    conflicts: HashSet<String>,
    // Never evict answer/conflict tombstones to make room for new submissions.
    saturated: bool,
}

fn size(v: &Value) -> usize {
    serde_json::to_vec(v).map(|b| b.len()).unwrap_or(usize::MAX)
}
fn key(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() && s.chars().count() <= 256 && !s.contains('\0') => {
            Some(format!("s:{s}"))
        }
        Value::Number(n) if n.is_i64() || n.is_u64() => Some(format!("n:{n}")),
        _ => None,
    }
}
fn text(v: &Value, max: usize) -> Res<&str> {
    v.as_str()
        .filter(|s| !s.trim().is_empty() && !s.contains('\0') && s.chars().count() <= max)
        .ok_or_else(|| "Invalid or oversized text".into())
}
fn native_method(method: &str) -> bool {
    matches!(
        method,
        INPUT
            | "item/commandExecution/requestApproval"
            | "item/fileChange/requestApproval"
            | "item/permissions/requestApproval"
            | "mcpServer/elicitation/request"
    )
}
fn item_key(thread: &Value, turn: &Value, item: &Value) -> String {
    json!([thread, turn, item]).to_string()
}

impl Questions {
    /// Observe child stdout only. The original frame is never altered here.
    pub fn observe(&mut self, v: &Value) {
        let Some(method) = v["method"].as_str() else {
            return;
        };
        let p = &v["params"];
        // JSON-RPC ids can be reused even for methods we do not expose.
        if let Some(k) = v.get("id").and_then(key)
            && self.resolved.remove(&k)
        {
            self.external.remove(&k);
            self.conflicts.remove(&k);
        }
        if matches!(method, "item/started" | "item/completed") {
            let item = &p["item"];
            if item["type"] == "fileChange" && size(item) <= LIMIT {
                let k = item_key(&p["threadId"], &p["turnId"], &item["id"]);
                for r in self.pending.values_mut() {
                    if item_key(&r["thread_id"], &r["turn_id"], &r["params"]["itemId"]) == k {
                        r["item"] = item.clone();
                    }
                }
                if self.items.len() < 16 || self.items.contains_key(&k) {
                    self.items.insert(k, item.clone());
                }
            }
        } else if native_method(method) && v.get("id").is_some() {
            let Some(k) = key(&v["id"]) else { return };
            if let Some(previous) = self.pending.get(&k) {
                if previous["method"] != method || previous["params"] != *p {
                    self.pending.remove(&k);
                    if self.conflicts.len() < 4096 {
                        self.conflicts.insert(k);
                    } else {
                        self.saturated = true;
                    }
                }
                return;
            }
            let valid_turn = text(&p["turnId"], 256).is_ok()
                || (method == "mcpServer/elicitation/request" && p["turnId"].is_null());
            if self.saturated
                || !p.is_object()
                || text(&p["threadId"], 256).is_err()
                || !valid_turn
                || size(v) > LIMIT
                || self.pending.len() >= 256
                || self.pending.values().map(size).sum::<usize>() > 768 * 1024
                || self.external.contains(&k)
                || self.conflicts.contains(&k)
                || ["attestation", "verificationId", "challenge"]
                    .iter()
                    .any(|f| p.get(f).is_some())
            {
                return;
            }
            let item = self
                .items
                .get(&item_key(&p["threadId"], &p["turnId"], &p["itemId"]))
                .cloned()
                .unwrap_or_else(|| json!({}));
            self.pending.insert(
                k,
                json!({
                    "request_id":v["id"], "request_instance":uuid::Uuid::new_v4().to_string(),
                    "thread_id":p["threadId"], "turn_id":p["turnId"], "method":method,
                    "params":p, "state":"pending", "item":item,
                    "supports_url_elicitation":false, "supports_extended_forms":false,
                    "supports_strict_auto_review":false
                }),
            );
        } else if method == "serverRequest/resolved" {
            if let Some(k) = key(&p["requestId"]) {
                self.pending.remove(&k);
                self.conflicts.remove(&k);
                if self.external.contains(&k) {
                    self.resolved.insert(k);
                }
            }
        } else if matches!(
            method,
            "turn/completed" | "thread/closed" | "thread/archived"
        ) {
            let thread = &p["threadId"];
            if text(thread, 256).is_err() {
                return;
            }
            let turn = p
                .get("turnId")
                .filter(|v| !v.is_null())
                .or_else(|| p["turn"].get("id"));
            let removed = self
                .pending
                .iter()
                .filter(|(_, r)| {
                    r["thread_id"] == *thread && turn.is_none_or(|t| r["turn_id"] == *t)
                })
                .map(|(k, _)| k.clone())
                .collect::<Vec<_>>();
            for k in removed {
                self.pending.remove(&k);
                if self.external.contains(&k) {
                    self.resolved.insert(k);
                }
            }
            // Items are display-only; removing them cannot grant permissions.
            self.items.clear();
        }
    }

    /// Must be checked before `desktop()` and before forwarding the frame.
    pub fn allow_desktop(&self, v: &Value) -> bool {
        !(v.get("id").is_some()
            && v.get("method").is_none()
            && key(&v["id"]).is_some_and(|k| self.external.contains(&k)))
    }

    /// Track a native Desktop answer so mobile cannot answer the same request.
    pub fn desktop(&mut self, v: &Value) {
        if v.get("id").is_some()
            && v.get("method").is_none()
            && let Some(k) = key(&v["id"])
            && self.pending.remove(&k).is_some()
        {
            // A retransmitted child request must not re-open a question
            // already answered in Desktop while awaiting resolution.
            if self.external.len() < 4096 {
                self.external.insert(k);
            } else {
                self.saturated = true;
            }
        }
    }

    pub fn snapshot(&self, thread: Option<&str>) -> Value {
        json!({
            "async_questions":false, "supports_lossless_async_questions":false,
            "extended_approvals":false, "elicitation_persistence":false,
            "supports_titled_multi_select":true, "supports_url_elicitation":false,
            "supports_extended_forms":false, "supports_strict_auto_review":false,
            "pending": self.pending.values().filter(|r| thread.is_none_or(|t| r["thread_id"] == t))
                .map(|r| approvals::question(r).unwrap_or_else(|| r.clone())).collect::<Vec<_>>()
        })
    }

    /// Only typed user answers are accepted, each to the exact request it was shown for.
    /// The caller must not retry after an uncertain write.
    pub fn respond(
        &mut self,
        path: &str,
        body: &Value,
        write: &dyn Fn(Value) -> Res<()>,
    ) -> Res<Value> {
        if path != "/v1/respond" {
            return Err("Request requires native Desktop verification".into());
        }
        if !body.is_object() || size(body) > LIMIT {
            return Err("Invalid response".into());
        }
        let k = key(&body["request_id"]).ok_or("Invalid native request id")?;
        let r = self
            .pending
            .get(&k)
            .ok_or("Request resolved or unavailable")?;
        if r["state"] != "pending" || self.external.contains(&k) || self.saturated {
            return Err("Request already submitted or unavailable".into());
        }
        for field in ["thread_id", "turn_id", "request_instance"] {
            if body.get(field) != r.get(field) {
                return Err("Wrong request, thread or turn".into());
            }
        }
        let result = if r["method"] == INPUT {
            validate_answers(r, &body["response"], false)?;
            body["response"].clone()
        } else {
            let card = approvals::question(r).ok_or("Approval requires Codex Desktop")?;
            validate_answers(&card, &body["response"], false)?;
            body["response"]["answers"]["0"]["answers"][0]
                .as_str()
                .and_then(|label| approvals::result(r, label))
                .ok_or("Decision not offered")?
        };
        if self.external.len() >= 4096 {
            return Err("Response limit reached; use Codex Desktop".into());
        }
        let id = r["request_id"].clone();
        let instance = r["request_instance"].clone();
        self.external.insert(k.clone());
        self.pending.get_mut(&k).unwrap()["state"] = json!("sending");
        if write(json!({"jsonrpc":"2.0","id":id,"result":result})).is_err() {
            self.pending.get_mut(&k).unwrap()["state"] = json!("uncertain");
            return Err("uncertain".into());
        }
        Ok(json!({"submitted":true,"request_id":id,"request_instance":instance}))
    }
}

/// Validate exact IDs, complete answers, type flags, and offered options.
fn validate_answers(request: &Value, response: &Value, asynchronous: bool) -> Res<()> {
    if request["method"] != INPUT || request["state"] != "pending" {
        return Err("Question is not pending user input".into());
    }
    let questions = request["params"]["questions"]
        .as_array()
        .filter(|q| !q.is_empty() && q.len() <= 256)
        .ok_or("Invalid question schema")?;
    let answers = response["answers"]
        .as_object()
        .ok_or("Typed answers required")?;
    if response.as_object().is_none_or(|v| v.len() != 1) || answers.len() != questions.len() {
        return Err("Answer every exact question id".into());
    }
    let mut ids = HashSet::new();
    for q in questions {
        let id = text(&q["id"], 4096)?;
        text(&q["question"], LIMIT)?;
        if !ids.insert(id) {
            return Err("Duplicate question id".into());
        }
        for flag in ["isOther", "isSecret", "multiSelect", "allowMultiple"] {
            if q.get(flag).is_some_and(|v| !v.is_null() && !v.is_boolean()) {
                return Err("Unsupported question flags".into());
            }
        }
        let mut labels = HashSet::new();
        if !q["options"].is_null() {
            for option in q["options"].as_array().ok_or("Invalid question options")? {
                if !labels.insert(text(&option["label"], LIMIT)?) {
                    return Err("Duplicate question option".into());
                }
            }
        }
        let answer = answers.get(id).ok_or("Question identity changed")?;
        if answer.as_object().is_none_or(|v| v.len() != 1) {
            return Err("Invalid answer".into());
        }
        let values = answer["answers"]
            .as_array()
            .filter(|v| !v.is_empty() && v.len() <= 16)
            .ok_or("Invalid answer count")?;
        let multiple = !asynchronous && (q["multiSelect"] == true || q["allowMultiple"] == true);
        if !multiple && values.len() != 1 {
            return Err("Question requires one answer".into());
        }
        let mut unique = HashSet::new();
        for value in values {
            let value = text(value, 16000)?;
            if !unique.insert(value) {
                return Err("Duplicate answer".into());
            }
            if !asynchronous
                && !labels.is_empty()
                && q["isOther"] != true
                && !labels.contains(value)
            {
                return Err("Answer must match an offered option".into());
            }
        }
    }
    Ok(())
}

fn opaque_id(q: &Value) -> Res<(String, usize)> {
    let id = text(&q["id"], 4096)?;
    let v: Value = serde_json::from_str(id).map_err(|_| "Invalid original question identity")?;
    let a = v
        .as_array()
        .filter(|a| a.len() == 3)
        .ok_or("Invalid original question identity")?;
    if a[0] != "request_user_input_async" || v.to_string() != id {
        return Err("Invalid original question identity".into());
    }
    let item = text(&a[1], 256)?.to_string();
    let index = a[2]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or("Invalid question index")?;
    Ok((item, index))
}

fn reply_ids(item: &Value) -> HashSet<String> {
    if !matches!(
        item["type"].as_str(),
        Some("userMessage" | "steeringUserMessage")
    ) || (item["type"] == "steeringUserMessage"
        && item["status"] != "accepted"
        && item["steerAcknowledged"] != true)
    {
        return HashSet::new();
    }
    let content = item.get("content").or_else(|| item.get("input"));
    let Some(parts) = content.and_then(Value::as_array) else {
        return HashSet::new();
    };
    let message = parts
        .iter()
        .filter(|p| matches!(p["type"].as_str(), Some("text" | "input_text")))
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let message = message.trim();
    let Some(raw) = message
        .strip_prefix(REPLY_START)
        .and_then(|s| s.strip_suffix(REPLY_END))
    else {
        return HashSet::new();
    };
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return HashSet::new();
    };
    let replies = match v {
        Value::Array(v) => v,
        Value::Object(_) => vec![v],
        _ => return HashSet::new(),
    };
    if replies.is_empty()
        || replies.iter().any(|r| {
            ["questionItemId", "question", "answer"]
                .iter()
                .any(|f| !r[*f].is_string())
        })
    {
        return HashSet::new();
    }
    replies
        .iter()
        .filter_map(|r| r["questionItemId"].as_str().map(str::to_owned))
        .collect()
}

/// Exact async card verification using owner RPC, without holding the host state lock.
/// Caller checks auth+epoch before entry. No answers are logged or persisted here.
pub fn respond_async(body: &Value, call: &dyn Fn(&str, Value) -> Res<Value>) -> Res<Value> {
    if size(body) > LIMIT {
        return Err("Question response exceeds 256 KiB".into());
    }
    let request = &body["request"];
    let response = &body["response"];
    if request["transport"] != "desktop-question" {
        return Err("Invalid question transport".into());
    }
    validate_answers(request, response, true)?;
    let thread = text(&request["thread_id"], 256)?;
    uuid::Uuid::parse_str(thread).map_err(|_| "Invalid thread identity")?;
    let turn = text(&request["turn_id"], 256)?;
    let questions = request["params"]["questions"].as_array().unwrap();
    let identities = questions.iter().map(opaque_id).collect::<Res<Vec<_>>>()?;
    let item_id = &identities[0].0;
    if identities.iter().any(|(item, _)| item != item_id) {
        return Err("Mixed original question items".into());
    }
    let answer_ids = response["answers"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<HashSet<_>>();
    let mut metadata = call(
        "thread/read",
        json!({"threadId":thread,"includeTurns":false}),
    )?;
    if metadata["thread"]["id"] == thread && metadata["thread"]["status"]["type"] == "notLoaded" {
        metadata = call(
            "thread/resume",
            json!({"threadId":thread,"excludeTurns":true}),
        )?;
    }
    let status = metadata["thread"]["status"]["type"].as_str().unwrap_or("");
    if metadata["thread"]["id"] != thread || !matches!(status, "idle" | "active") {
        return Err("Original Desktop thread is not ready".into());
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut cursor: Option<String> = None;
    let mut cursors = HashSet::new();
    let mut found = false;
    for _ in 0..100 {
        if Instant::now() >= deadline {
            break;
        }
        let mut query = json!({"threadId":thread,"turnId":turn,"limit":100,"sortDirection":"desc","deferOutput":{}});
        if let Some(c) = &cursor {
            query["cursor"] = json!(c)
        }
        let page = call("thread/items/list", query)?;
        if Instant::now() >= deadline || size(&page) > 8 * 1024 * 1024 {
            return Err("Native question verification incomplete".into());
        }
        for entry in page["data"]
            .as_array()
            .ok_or("Native history page unavailable")?
        {
            if !entry.is_object() {
                return Err("Invalid history entry".into());
            }
            let item = entry.get("item").unwrap_or(entry);
            if !item.is_object() {
                return Err("Invalid native history item".into());
            }
            if !reply_ids(item).is_disjoint(&answer_ids) {
                return Err("Question already answered".into());
            }
            if item["id"] == *item_id {
                if !matches!(item["type"].as_str(), Some("agentMessage" | "AgentMessage"))
                    || entry.get("turnId").is_some_and(|t| t != turn)
                {
                    return Err("Original question changed".into());
                }
                let original = item["questions"]
                    .as_array()
                    .ok_or("Original question metadata unavailable")?;
                for (q, (_, index)) in questions.iter().zip(&identities) {
                    let source = original.get(*index).ok_or("Original question changed")?;
                    let options = if source["options"].is_null() {
                        vec![]
                    } else {
                        source["options"]
                            .as_array()
                            .ok_or("Original options unavailable")?
                            .iter()
                            .map(|o| {
                                o.as_str()
                                    .map(|label| json!({"label":label}))
                                    .ok_or_else(|| "Original options unavailable".to_string())
                            })
                            .collect::<Res<Vec<_>>>()?
                    };
                    let expected =
                        json!({"id":q["id"],"question":source["title"],"options":options});
                    if *q != expected || source["title"].as_str().is_none() {
                        return Err("Original question changed".into());
                    }
                }
                found = true;
                break;
            }
        }
        if found {
            break;
        }
        let next = &page["nextCursor"];
        if next.is_null() || next == "" {
            break;
        }
        let next = text(next, 4096)?.to_string();
        if !cursors.insert(next.clone()) {
            return Err("Invalid history cursor".into());
        }
        cursor = Some(next);
    }
    if !found {
        return Err("Original question unavailable or verification incomplete".into());
    }

    // Reservations survive uncertain RPC responses for the life of this owner.
    // The client's durable question ledger supplies cross-process no-replay protection.
    static ANSWERS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let answers = ANSWERS.get_or_init(Mutex::default);
    let keys = answer_ids
        .iter()
        .map(|id| json!([thread, turn, id]).to_string())
        .collect::<Vec<_>>();
    {
        let mut ledger = answers.lock().map_err(|_| "Question ledger unavailable")?;
        if ledger.len() + keys.len() > 4096 || keys.iter().any(|k| ledger.contains(k)) {
            return Err("Question already submitted or response limit reached".into());
        }
        ledger.extend(keys.iter().cloned());
    }
    let replies = questions
        .iter()
        .map(|q| {
            json!({
                "questionItemId":q["id"],"question":q["question"],
                "answer":response["answers"][q["id"].as_str().unwrap()]["answers"][0]
            })
        })
        .collect::<Vec<_>>();
    let envelope = format!("{REPLY_START}\n{}\n{REPLY_END}", json!(replies));
    let method = if status == "active" {
        "turn/steer"
    } else {
        "turn/start"
    };
    let mut params =
        json!({"threadId":thread,"input":[{"type":"text","text":envelope,"text_elements":[]}]});
    if method == "turn/steer" {
        params["expectedTurnId"] = json!(turn)
    }
    match call(method, params) {
        Ok(result) => Ok(
            json!({"submitted":true,"native_method":method,"thread_id":thread,
            "turn_id":result.get("turnId").or_else(|| result["turn"].get("id")).cloned().unwrap_or(Value::Null)}),
        ),
        Err(error) if error == "native_rejected" => {
            if let Ok(mut ledger) = answers.lock() {
                for k in &keys {
                    ledger.remove(k);
                }
            }
            Err("native_rejected".into())
        }
        Err(_) => Err("uncertain".into()),
    }
}

#[cfg(test)]
#[test]
fn async_card_roundtrip() {
    let thread = uuid::Uuid::new_v4().to_string();
    let id = json!(["request_user_input_async", "call_qa", 0]).to_string();
    let request = json!({"transport":"desktop-question","method":INPUT,"thread_id":thread,"turn_id":"t","state":"pending","params":{"questions":[{"id":id,"question":"Pick","options":[{"label":"A"}]}]}});
    let body = json!({"request":request,"response":{"answers":{(id.clone()):{"answers":["A"]}}}});
    let call = |name: &str, v: Value| match name {
        "thread/read" => Ok(json!({"thread":{"id":thread,"status":{"type":"active"}}})),
        "thread/items/list" => Ok(
            json!({"data":[{"turnId":"t","item":{"type":"agentMessage","id":"call_qa","questions":[{"title":"Pick","options":["A"]}]}}]}),
        ),
        "turn/steer" => {
            assert_eq!(v["expectedTurnId"], "t");
            assert!(reply_ids(&json!({"type":"userMessage","content":v["input"]})).contains(&id));
            Ok(json!({"turnId":"t"}))
        }
        _ => panic!("unexpected method"),
    };
    assert_eq!(respond_async(&body, &call).unwrap()["submitted"], true);
    assert!(respond_async(&body, &call).is_err());
}

#[cfg(test)]
#[test]
fn an_approval_goes_back_once_as_the_decision_chosen() {
    let mut q = Questions::default();
    q.observe(&json!({"id":7,"method":"item/commandExecution/requestApproval","params":{
        "threadId":"t","turnId":"u","itemId":"i","command":"mkdir x","availableDecisions":["accept","cancel"]}}));
    let shown = q.snapshot(None)["pending"][0].clone();
    assert_eq!(shown["method"], INPUT);
    let answer = |label: &str| {
        json!({"thread_id":"t","turn_id":"u","request_id":7,"request_instance":shown["request_instance"],
            "response":{"answers":{"0":{"answers":[label]}}}})
    };
    let sent = std::cell::RefCell::new(Vec::new());
    let write = |v: Value| {
        sent.borrow_mut().push(v);
        Ok(())
    };
    // A decision Codex did not offer never leaves here.
    assert!(
        q.respond("/v1/respond", &answer("Cho phép trong phiên này"), &write)
            .is_err()
    );
    q.respond("/v1/respond", &answer("Từ chối và dừng"), &write)
        .unwrap();
    assert!(
        q.respond("/v1/respond", &answer("Cho phép một lần"), &write)
            .is_err()
    );
    assert_eq!(
        *sent.borrow(),
        [json!({"jsonrpc":"2.0","id":7,"result":{"decision":"cancel"}})]
    );
}
