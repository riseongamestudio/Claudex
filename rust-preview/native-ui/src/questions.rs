//! Native request_user_input cards for the Slint client.
//!
//! The relay owns the original request.  This module only keeps a short-lived
//! in-memory draft, validates against the exact request returned by the relay,
//! and asks the transport to perform its final fresh recheck.  It never emits
//! a chat message as a substitute for an answer.
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{Arc, Mutex},
    thread,
};

use crate::{App, QuestionCard, QuestionItem, QuestionOption};

pub const METHOD: &str = "item/tool/requestUserInput";
const MAX_ENVELOPE: usize = 256 * 1024;
const UNKNOWN: &str =
    "Chưa rõ câu trả lời đã được nhận. Kiểm tra trong phiên trên máy tính; không gửi lại tự động.";

pub type Rpc = Arc<dyn Fn(Value) -> Result<Value, String> + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionSpec {
    pub label: String,
    pub description: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionSpec {
    pub id: String,
    pub title: String,
    pub header: String,
    pub options: Vec<OptionSpec>,
    pub other: bool,
    pub secret: bool,
    pub multiple: bool,
}

#[derive(Clone, Default)]
struct Draft {
    selected: HashSet<String>,
    other: String,
    use_other: bool,
}
#[derive(Default)]
struct State {
    reading: bool,
    generation: u64,
    requests: HashMap<String, Value>,
    drafts: HashMap<(String, String), HashMap<String, Draft>>,
    accepted: HashSet<String>,
    other_pending: HashMap<String, bool>,
}

impl State {
    fn invalidate_reads(&mut self) -> u64 {
        self.reading = false;
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    fn finish_read(&mut self, generation: u64) -> bool {
        if self.generation != generation {
            return false;
        }
        self.reading = false;
        true
    }

    fn reset_for_peer(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Self::default()
        };
    }
}

#[test]
fn pairing_forgets_accepted_answers_and_private_drafts_even_for_identical_ids() {
    let mut state = State::default();
    let same = "same-signature".to_owned();
    state
        .requests
        .insert(same.clone(), json!({"thread_id":"same-chat"}));
    state.accepted.insert(same.clone());
    state.other_pending.insert("same-chat".into(), true);
    state
        .drafts
        .entry(("same-chat".into(), same.clone()))
        .or_default()
        .entry("field".into())
        .or_default()
        .other = "previous computer".into();
    assert!(has_draft(&state, "same-chat", &same));
    let old_submission = state.invalidate_reads();
    state.reset_for_peer();
    assert_ne!(state.generation, old_submission);
    assert!(!state.accepted.contains(&same));
    assert!(!has_draft(&state, "same-chat", &same));
    assert!(state.other_pending.is_empty() && state.requests.is_empty());
    assert!(!state.reading);
}

#[test]
fn old_reads_cannot_unlock_a_new_peers_query_or_overwrite_an_answer() {
    let mut state = State {
        reading: true,
        ..State::default()
    };
    let first = state.generation;
    state.reset_for_peer();
    state.reading = true;
    let second = state.generation;
    assert!(!state.finish_read(first));
    assert!(state.reading);
    let submission = state.invalidate_reads();
    assert!(!state.reading);
    state.reading = true;
    assert!(!state.finish_read(second));
    assert!(state.reading);
    assert!(state.finish_read(submission));
    assert!(!state.reading);
}

pub fn question_schema(request: &Value) -> Result<Vec<QuestionSpec>, String> {
    if request["method"] != METHOD {
        return Err("Cần trả lời trên máy tính".into());
    }
    let rows = request["params"]["questions"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or("Câu hỏi không có nội dung hỗ trợ")?;
    let mut ids = HashSet::new();
    let mut out = Vec::with_capacity(rows.len());
    for q in rows {
        let id = q["id"]
            .as_str()
            .filter(|v| !v.is_empty() && !v.contains('\0'))
            .ok_or("Mã câu hỏi không hợp lệ")?;
        let title = q["question"]
            .as_str()
            .filter(|v| !v.contains('\0'))
            .ok_or("Nội dung câu hỏi không hợp lệ")?;
        if !ids.insert(id.to_owned()) {
            return Err("Mã câu hỏi bị trùng".into());
        }
        let mut options = Vec::new();
        let mut labels = HashSet::new();
        if !q["options"].is_null() {
            for option in q["options"]
                .as_array()
                .ok_or("Kiểu lựa chọn này cần trả lời trên máy tính")?
            {
                let label = option["label"]
                    .as_str()
                    .filter(|v| !v.trim().is_empty() && !v.contains('\0'))
                    .ok_or("Lựa chọn không hợp lệ")?;
                if !labels.insert(label.to_owned()) {
                    return Err("Lựa chọn bị trùng".into());
                }
                options.push(OptionSpec {
                    label: label.into(),
                    description: option["description"].as_str().unwrap_or_default().into(),
                });
            }
        }
        for flag in ["isOther", "isSecret", "multiSelect", "allowMultiple"] {
            if q.get(flag).is_some_and(|v| !v.is_null() && !v.is_boolean()) {
                return Err("Kiểu câu hỏi này cần trả lời trên máy tính".into());
            }
        }
        out.push(QuestionSpec {
            id: id.into(),
            title: title.into(),
            header: q["header"].as_str().unwrap_or_default().into(),
            other: q["isOther"] == true || request["transport"] == "desktop-question",
            secret: q["isSecret"] == true,
            multiple: request["transport"] != "desktop-question"
                && (q["multiSelect"] == true || q["allowMultiple"] == true),
            options,
        });
    }
    Ok(out)
}

pub fn identity(request: &Value) -> String {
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
        request["params"]["questions"]
            .as_array()
            .map(|v| v.iter().map(|q| q["id"].clone()).collect::<Vec<_>>())
            .unwrap_or_default()
    ]))
}
pub fn signature(request: &Value) -> String {
    digest(&json!([
        identity(request),
        request["epoch"],
        request["request_instance"],
        request["params"]
    ]))
}
fn digest(value: &Value) -> String {
    Sha256::digest(serde_json::to_vec(value).unwrap_or_default())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn validate(request: &Value, response: &Value) -> Result<(), String> {
    if request["state"] != "pending" {
        return Err("Câu hỏi không còn chờ trả lời".into());
    }
    let questions = question_schema(request)?;
    if response.as_object().is_none_or(|v| v.len() != 1) || !response["answers"].is_object() {
        return Err("Câu trả lời phải có kiểu answers".into());
    }
    let answers = response["answers"].as_object().unwrap();
    let independent = request["transport"] == "desktop-question";
    if answers.is_empty() || (!independent && answers.len() != questions.len()) {
        return Err("Cần trả lời đầy đủ các câu hỏi".into());
    }
    if answers
        .keys()
        .any(|id| !questions.iter().any(|q| q.id == *id))
    {
        return Err("Mã câu hỏi đã thay đổi".into());
    }
    for q in questions {
        let Some(answer) = answers.get(&q.id) else {
            if independent {
                continue;
            }
            return Err("Mã câu hỏi đã thay đổi".into());
        };
        if answer.as_object().is_none_or(|a| a.len() != 1) {
            return Err("Câu trả lời không hợp lệ".into());
        }
        let values = answer["answers"]
            .as_array()
            .filter(|v| !v.is_empty() && v.len() <= 16)
            .ok_or("Chọn hoặc nhập câu trả lời")?;
        if (!q.multiple || request["transport"] == "desktop-question") && values.len() != 1 {
            return Err("Câu hỏi chỉ cho phép một câu trả lời".into());
        }
        let mut seen = HashSet::new();
        for value in values {
            let value = value
                .as_str()
                .filter(|v| {
                    !v.trim().is_empty() && !v.contains('\0') && v.chars().count() <= 16_000
                })
                .ok_or("Câu trả lời trống hoặc vượt giới hạn 16000 ký tự; chưa gửi")?;
            if !seen.insert(value) {
                return Err("Câu trả lời bị trùng".into());
            }
            if !q.options.is_empty() && !q.other && !q.options.iter().any(|o| o.label == value) {
                return Err("Chỉ chọn lựa chọn đã được hỏi".into());
            }
        }
    }
    if serde_json::to_vec(response).map_err(|_| UNKNOWN)?.len() > MAX_ENVELOPE {
        return Err("Câu hỏi và câu trả lời vượt 256 KiB; chưa gửi".into());
    }
    Ok(())
}

fn response_for(request: &Value, drafts: &HashMap<String, Draft>) -> Result<Value, String> {
    let questions = question_schema(request)?;
    let mut answers = Map::new();
    for q in questions {
        let d = drafts.get(&q.id).cloned().unwrap_or_default();
        let values = if d.use_other || q.options.is_empty() {
            vec![json!(d.other)]
        } else {
            q.options
                .iter()
                .filter(|option| d.selected.contains(&option.label))
                .map(|option| Value::String(option.label.clone()))
                .collect()
        };
        // Only Desktop async items can be answered independently. Never synthesize an answer.
        if request["transport"] == "desktop-question"
            && (values.is_empty()
                || values
                    .iter()
                    .all(|v| v.as_str().is_some_and(|s| s.trim().is_empty())))
        {
            continue;
        }
        answers.insert(q.id, json!({"answers": values}));
    }
    let value = json!({"answers": answers});
    validate(request, &value)?;
    Ok(value)
}

/// Build the only two relay envelopes accepted for a typed answer.  The
/// caller must obtain `request` from a fresh pending snapshot immediately
/// before calling this helper; the desktop relay performs the same final
/// signature/epoch check before writing it upstream.
pub fn wire_answer(
    thread_id: &str,
    epoch: &str,
    request: &Value,
    response: &Value,
) -> Result<(&'static str, Value), String> {
    if request["thread_id"] != thread_id {
        return Err("Câu hỏi thuộc chat khác".into());
    }
    if request["epoch"] != epoch {
        return Err("Kết nối Desktop đã thay đổi; chưa gửi".into());
    }
    validate(request, response)?;
    let body = if request["transport"] == "desktop-question" {
        // The relay independently checks each opaque id and its original options against Desktop.
        // Keep the full snapshot for the freshness check and the receipt until this boundary.
        let mut request = request.clone();
        request["params"]["questions"]
            .as_array_mut()
            .ok_or(UNKNOWN)?
            .retain(|q| {
                q["id"]
                    .as_str()
                    .is_some_and(|id| response["answers"].get(id).is_some())
            });
        (
            "/v1/question/respond",
            json!({"epoch":epoch,"request":request,"response":response}),
        )
    } else {
        if !matches!(request["request_id"], Value::String(_) | Value::Number(_))
            || request["request_instance"].as_str().is_none()
        {
            return Err("Thiếu danh tính câu hỏi gốc".into());
        }
        (
            "/v1/respond",
            json!({"epoch":epoch,"thread_id":thread_id,"turn_id":request["turn_id"],"request_id":request["request_id"],"request_instance":request["request_instance"],"response":response}),
        )
    };
    if serde_json::to_vec(&body.1).map_err(|_| UNKNOWN)?.len() > MAX_ENVELOPE {
        return Err("Câu hỏi và câu trả lời vượt 256 KiB; chưa gửi".into());
    }
    Ok(body)
}

fn render(request: &Value, drafts: &HashMap<String, Draft>) -> Result<QuestionCard, String> {
    let specs = question_schema(request)?;
    let items = specs
        .into_iter()
        .map(|q| {
            let d = drafts.get(&q.id).cloned().unwrap_or_default();
            let options = q
                .options
                .into_iter()
                .map(|o| QuestionOption {
                    label: o.label.clone().into(),
                    description: o.description.into(),
                    selected: !d.use_other && d.selected.contains(&o.label),
                })
                .collect::<Vec<_>>();
            QuestionItem {
                id: q.id.into(),
                title: q.title.into(),
                header: q.header.into(),
                options: ModelRc::from(Rc::new(VecModel::from(options))),
                is_other: q.other,
                other_selected: d.use_other,
                is_secret: q.secret,
                multi_select: q.multiple,
                answer: d.other.into(),
            }
        })
        .collect::<Vec<_>>();
    Ok(QuestionCard {
        signature: card_key(request).into(),
        delivery: request["delivery"].as_str().unwrap_or_default().into(),
        can_answer: request["can_answer"] == true,
        answer_valid: response_for(request, drafts).is_ok(),
        items: ModelRc::from(Rc::new(VecModel::from(items))),
    })
}

fn publish(ui: &App, state: &State) {
    let mut cards = Vec::new();
    for (sig, request) in &state.requests {
        let key = (
            request["thread_id"].as_str().unwrap_or_default().to_owned(),
            sig.clone(),
        );
        let drafts = state.drafts.get(&key).cloned().unwrap_or_default();
        if let Ok(card) = render(request, &drafts) {
            cards.push(card);
        }
    }
    ui.set_question_cards(ModelRc::from(Rc::new(VecModel::from(cards))));
}

// Keep the exact field in the existing model up to date. When navigation
// recreates the editor it reads this value, even if the server snapshot has
// not changed. Replacing the entire item list on a keystroke loses the IME.
fn publish_edit(
    cards: &ModelRc<QuestionCard>,
    sig: &str,
    id: &str,
    value: slint::SharedString,
    valid: bool,
) {
    let Some((index, mut card)) = cards
        .iter()
        .enumerate()
        .find(|(_, card)| card.signature.as_str() == sig)
    else {
        return;
    };
    let Some((row, mut item)) = card
        .items
        .iter()
        .enumerate()
        .find(|(_, item)| item.id.as_str() == id)
    else {
        return;
    };
    if item.answer != value || !item.other_selected {
        item.answer = value;
        item.other_selected = true;
        card.items.set_row_data(row, item);
    }
    if card.answer_valid != valid {
        card.answer_valid = valid;
        cards.set_row_data(index, card);
    }
}

#[test]
fn reloaded_question_fields_match_the_current_answer_even_when_validity_does_not_change() {
    fn card(sig: &str) -> QuestionCard {
        let items = ["choice", "note"]
            .map(|id| QuestionItem {
                id: id.into(),
                ..Default::default()
            })
            .to_vec();
        QuestionCard {
            signature: sig.into(),
            items: ModelRc::from(Rc::new(VecModel::from(items))),
            ..Default::default()
        }
    }
    let cards = ModelRc::from(Rc::new(VecModel::from(vec![card("one"), card("two")])));
    let items = cards.row_data(1).unwrap().items;
    for answer in ["X", "Hẹn gặp\nở dòng cuối ✅", ""] {
        publish_edit(&cards, "two", "note", answer.into(), !answer.is_empty());
        let rebuilt = cards.row_data(1).unwrap();
        assert_eq!(rebuilt.answer_valid, !answer.is_empty());
        assert_eq!(rebuilt.items.row_data(1).unwrap().answer, answer);
        // The editor must keep the original model and IME while typing.
        assert_eq!(items.row_data(1).unwrap().answer, answer);
        assert!(items.row_data(1).unwrap().other_selected);
        assert!(items.row_data(0).unwrap().answer.is_empty());
        assert!(
            cards
                .row_data(0)
                .unwrap()
                .items
                .row_data(1)
                .unwrap()
                .answer
                .is_empty()
        );
    }
}

fn no_pending(state: &State, thread_id: &str) -> bool {
    state.other_pending.get(thread_id) == Some(&false)
        && !state.requests.values().any(|r| r["thread_id"] == thread_id)
}

fn clear_answered_pending(ui: &App, thread_id: &str) {
    // The catalog may already have caught up by the time the answer returns.
    // The notification lifetime is independent of the visible row.
    ui.invoke_questions_resolved(thread_id.into());
    // The selection and filtered list use pure callbacks over the whole
    // model. A row mutation alone leaves both projections stale.
    let mut rows: Vec<_> = ui.get_sessions().iter().collect();
    if let Some(row) = rows
        .iter_mut()
        .find(|r| r.pending && r.id.as_str() == thread_id)
    {
        row.pending = false;
        crate::session_list::sort(&mut rows);
        ui.set_sessions(ModelRc::from(Rc::new(VecModel::from(rows))));
    }
}

fn card_key(r: &Value) -> String {
    r["signature"].as_str().unwrap_or_default().to_owned()
}
fn has_draft(state: &State, thread: &str, sig: &str) -> bool {
    state
        .drafts
        .get(&(thread.to_owned(), sig.to_owned()))
        .is_some_and(|drafts| {
            drafts
                .values()
                .any(|draft| !draft.selected.is_empty() || !draft.other.trim().is_empty())
        })
}
#[test]
fn completed_question_is_visible_only_with_its_own_local_draft() {
    let mut state = State::default();
    let key = ("chat".into(), "signature".into());
    state
        .drafts
        .entry(key.clone())
        .or_default()
        .insert("q".into(), Draft::default());
    assert!(!has_draft(&state, "chat", "signature"));
    let draft = state.drafts.get_mut(&key).unwrap().get_mut("q").unwrap();
    draft.other = "partial answer".into();
    assert!(has_draft(&state, "chat", "signature"));
    assert!(!has_draft(&state, "another", "signature"));
    assert!(!has_draft(&state, "chat", "another"));
    let draft = state.drafts.get_mut(&key).unwrap().get_mut("q").unwrap();
    draft.other.clear();
    draft.selected.insert("yes".into());
    assert!(has_draft(&state, "chat", "signature"));
}
#[test]
fn desktop_questions_allow_one_selected_answer_without_inventing_the_other() {
    let mut request = json!({"method":METHOD,"state":"pending","transport":"desktop-question","epoch":"e","thread_id":"t","params":{"questions":[
        {"id":"a","question":"Lựa chọn","options":[{"label":"Có"}]},
        {"id":"b","question":"Ghi chú","options":[]}
    ]}});
    let mut drafts = HashMap::new();
    assert!(response_for(&request, &drafts).is_err());
    drafts.insert(
        "a".into(),
        Draft {
            selected: ["Có".to_owned()].into_iter().collect(),
            ..Default::default()
        },
    );
    let answer = response_for(&request, &drafts).unwrap();
    assert!(render(&request, &drafts).unwrap().answer_valid);
    let (_, wire) = wire_answer("t", "e", &request, &answer).unwrap();
    assert_eq!(
        wire["request"]["params"]["questions"],
        json!([request["params"]["questions"][0]])
    );
    assert_eq!(wire["response"]["answers"], json!({"a":{"answers":["Có"]}}));
    assert!(
        validate(
            &request,
            &json!({"answers":{"foreign":{"answers":["yes"]}}})
        )
        .is_err()
    );
    request["transport"] = json!("desktop-relay");
    assert!(response_for(&request, &drafts).is_err());
    assert!(validate(&request, &answer).is_err());
}
#[test]
fn other_answer_preserves_wrapped_unicode_through_submission() {
    let request = json!({"method":METHOD, "state":"pending","transport":"desktop-question",
        "epoch":"epoch","thread_id":"chat","params":{"questions":[{
            "id":"a","question":"Bạn chọn gì?", "isOther":true, "options":[{"label":"Có"}]}]}});
    let text = format!(
        "{}Dòng cuối ✅",
        "Trả lời khác có dấu và khoảng trắng.\n".repeat(300)
    );
    let drafts = HashMap::from([(
        "a".to_owned(),
        Draft {
            other: text.clone(),
            use_other: true,
            ..Default::default()
        },
    )]);
    let response = response_for(&request, &drafts).unwrap();
    let (_, body) = wire_answer("chat", "epoch", &request, &response).unwrap();
    assert_eq!(body["response"]["answers"]["a"]["answers"][0], text);
}

fn projected(reply: &Value, id: &str) -> Result<Vec<Value>, String> {
    if reply["thread_id"].as_str().is_some_and(|t| t != id) {
        return Err("Sai phiên câu hỏi".into());
    }
    let mut rows = Vec::new();
    let pending = reply["requests"]
        .as_array()
        .ok_or("Thiếu danh sách câu hỏi")?;
    let drafts = reply["draft_questions"].as_array().into_iter().flatten();
    for (index, r) in pending.iter().chain(drafts).enumerate() {
        let sig = card_key(r);
        if sig.len() != 64 || !sig.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Mã câu hỏi không hợp lệ".into());
        }
        let mut questions = r["questions"]
            .as_array()
            .cloned()
            .ok_or("Thiếu nội dung câu hỏi")?;
        for q in &mut questions {
            let options = q["options"]
                .as_array()
                .ok_or("Thiếu lựa chọn")?
                .iter()
                .enumerate()
                .map(|(i, o)| json!({"label":o,"description":q["descriptions"][i]}))
                .collect::<Vec<_>>();
            q["options"] = json!(options);
        }
        rows.push(json!({"thread_id":id,"signature":sig,"method":METHOD,"state":"pending","params":{"questions":questions},"can_answer":r["can_answer"],"delivery":r["delivery"],"draft_only": index >= pending.len()}));
    }
    Ok(rows)
}

fn refresh(ui: &App, rpc: &dyn Fn() -> Rpc, state: &Arc<Mutex<State>>) {
    let thread_id = ui.get_question_thread_id().to_string();
    if thread_id.is_empty() || ui.get_question_busy() {
        return;
    }
    let generation = {
        let mut s = state.lock().unwrap();
        if s.reading {
            return;
        }
        s.reading = true;
        s.generation
    };

    let rpc = rpc();
    let state = state.clone();
    let weak = ui.as_weak();
    thread::spawn(move || {
        let result = (rpc)(json!({"action":"questions","thread":thread_id})).and_then(|reply| {
            if let Some(error) = reply["error"].as_str() {
                return Err(error.to_owned());
            }
            Ok((
                projected(&reply, &thread_id)?,
                reply["has_other_pending"].as_bool(),
            ))
        });
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            {
                let mut s = state.lock().unwrap();
                if !s.finish_read(generation) {
                    return;
                }
            }
            if ui.get_question_thread_id().as_str() != thread_id {
                // A selection change while reading was coalesced by "reading".
                ui.invoke_question_refresh();
                return;
            }
            match result {
                Err(e) => ui.set_question_error(e.into()),
                Ok((mut requests, other_pending)) => {
                    // Polling may update pending state, but must never take over
                    // navigation or reopen a view that the user just dismissed.
                    let mut guard = state.lock().unwrap();
                    requests.retain(|r| {
                        r["draft_only"] != true || has_draft(&guard, &thread_id, &card_key(r))
                    });
                    let unsupported_pending = requests.iter().any(|r| {
                        !guard.accepted.contains(&card_key(r))
                            && r["delivery"] != "accepted"
                            && question_schema(r).is_err()
                    });
                    if let Some(other_pending) = other_pending {
                        guard
                            .other_pending
                            .insert(thread_id.clone(), other_pending || unsupported_pending);
                    } else {
                        guard.other_pending.remove(&thread_id);
                    }
                    // A stale snapshot can still contain a just-accepted card.
                    // Never recreate its send button or send the answer twice.
                    requests.retain(|r| {
                        !guard.accepted.contains(&card_key(r)) && r["delivery"] != "accepted"
                    });
                    if guard.requests.len() == requests.len()
                        && requests
                            .iter()
                            .all(|req| guard.requests.get(&card_key(req)) == Some(req))
                        && ui.get_question_cards().row_count() == requests.len()
                    {
                        let clear = no_pending(&guard, &thread_id);
                        drop(guard);
                        if clear {
                            clear_answered_pending(&ui, &thread_id);
                        }
                        return;
                    }
                    guard.requests.clear();
                    for request in requests {
                        if let Ok(sig) = question_schema(&request).map(|_| card_key(&request)) {
                            guard.requests.insert(sig, request);
                        }
                    }
                    publish(&ui, &guard);
                    let clear = no_pending(&guard, &thread_id);
                    drop(guard);
                    if clear {
                        clear_answered_pending(&ui, &thread_id);
                    }
                }
            }
        });
    });
}

pub fn bind(ui: &App, call: impl Fn(Value) -> Result<Value, String> + Send + Sync + 'static) {
    let rpc: Rpc = Arc::new(call);
    bind_with_route(ui, move || rpc.clone());
}

// Capture the destination on the UI thread, before dispatching any work.
// A background task must never look up a replacement computer for an old answer.
pub fn bind_with_route(ui: &App, route: impl Fn() -> Rpc + 'static) {
    let rpc = Rc::new(route);
    let state = Arc::new(Mutex::new(State::default()));
    let reset = state.clone();
    let weak = ui.as_weak();
    ui.on_reset_questions(move || {
        reset.lock().unwrap().reset_for_peer();
        if let Some(ui) = weak.upgrade() {
            ui.set_question_cards(ModelRc::default());
            ui.set_question_status("".into());
            ui.set_question_error("".into());
            ui.set_question_busy(false);
        }
    });
    let weak = ui.as_weak();
    let rpc_refresh = rpc.clone();
    let state_refresh = state.clone();
    ui.on_question_refresh(move || {
        if let Some(ui) = weak.upgrade() {
            refresh(&ui, rpc_refresh.as_ref(), &state_refresh);
        }
    });
    let weak = ui.as_weak();
    let state_select = state.clone();
    ui.on_question_select(move |sig, id, index| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if ui.get_question_busy() {
            return;
        }
        let mut guard = state_select.lock().unwrap();
        let Some(request) = guard.requests.get(sig.as_str()).cloned() else {
            return;
        };
        let thread = request["thread_id"].as_str().unwrap_or_default().to_owned();
        let key = (thread, sig.to_string());
        let drafts = guard.drafts.entry(key).or_default();
        let Ok(specs) = question_schema(&request) else {
            return;
        };
        let Some(q) = specs.iter().find(|q| q.id == id.as_str()) else {
            return;
        };
        let Some(option) = q.options.get(index as usize) else {
            return;
        };
        let draft = drafts.entry(id.to_string()).or_default();
        draft.use_other = false;
        ui.set_question_error("".into());
        if q.multiple {
            if !draft.selected.insert(option.label.clone()) {
                draft.selected.remove(&option.label);
            }
        } else {
            draft.selected.clear();
            draft.selected.insert(option.label.clone());
            draft.use_other = false;
        }
        publish(&ui, &guard);
    });
    let weak = ui.as_weak();
    let state_edit = state.clone();
    ui.on_question_edit(move |sig, id, value| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_question_busy() {
            return;
        }
        let mut guard = state_edit.lock().unwrap();
        let Some(request) = guard.requests.get(sig.as_str()).cloned() else {
            return;
        };
        let thread = request["thread_id"].as_str().unwrap_or_default().to_owned();
        let drafts = guard.drafts.entry((thread, sig.to_string())).or_default();
        let draft = drafts.entry(id.to_string()).or_default();
        draft.other = value.to_string();
        draft.use_other = true;
        let valid = response_for(&request, drafts).is_ok();
        drop(guard);
        ui.set_question_error("".into());
        publish_edit(
            &ui.get_question_cards(),
            sig.as_str(),
            id.as_str(),
            value,
            valid,
        );
    });
    let weak = ui.as_weak();
    let state_other = state.clone();
    ui.on_question_use_other(move |sig, id| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_question_busy() {
            return;
        }
        let mut guard = state_other.lock().unwrap();
        let Some(request) = guard.requests.get(sig.as_str()).cloned() else {
            return;
        };
        let thread = request["thread_id"].as_str().unwrap_or_default().to_owned();
        guard
            .drafts
            .entry((thread, sig.to_string()))
            .or_default()
            .entry(id.to_string())
            .or_default()
            .use_other = true;
        publish(&ui, &guard);
    });
    let weak = ui.as_weak();
    let rpc_submit = rpc.clone();
    let state_submit = state.clone();
    ui.on_question_submit(move |sig| {
        let Some(ui)=weak.upgrade() else{return};
        if ui.get_question_busy(){return}
        let (thread_id,request,drafts)={
            let guard=state_submit.lock().unwrap();
            let Some(request)=guard.requests.get(sig.as_str()).cloned() else{return};
            let thread_id=request["thread_id"].as_str().unwrap_or_default().to_owned();
            if thread_id!=ui.get_question_thread_id().as_str() || request["can_answer"]!=true || !request["delivery"].is_null(){return}
            let drafts=guard.drafts.get(&(thread_id.clone(),sig.to_string())).cloned().unwrap_or_default();
            (thread_id,request,drafts)
        };
        let response=match response_for(&request,&drafts){Ok(v)=>v,Err(e)=>{ui.set_question_error(e.into());return}};
        let partial=request["params"]["questions"].as_array().is_some_and(|qs|qs.len()>response["answers"].as_object().map_or(0,|a|a.len()));
        let generation=state_submit.lock().unwrap().invalidate_reads();
        ui.set_question_busy(true);
        ui.set_question_error("".into());
        ui.set_question_status("Đang gửi…".into());
        let rpc=rpc_submit();
        let state=state_submit.clone();
        let weak=weak.clone();
        thread::spawn(move||{
            let result=(rpc)(json!({"action":"answer","thread":thread_id,"signature":card_key(&request),"response":response}));
            let _=slint::invoke_from_event_loop(move||{
                if let Some(ui)=weak.upgrade(){
                    if state.lock().unwrap().generation!=generation {return}
                    ui.set_question_busy(false);
                    if result.as_ref().is_ok_and(|v|v["state"]=="accepted"){
                        let mut guard=state.lock().unwrap();
                        let sig=card_key(&request);
                        guard.accepted.insert(sig.clone());
                        guard.drafts.remove(&(thread_id.clone(),sig.clone()));
                        guard.requests.remove(&sig);
                    }
                    if thread_id!=ui.get_question_thread_id().as_str(){
                        // A newer selection could not refresh while we were busy.
                        // Dismiss only a confirmed last answer for the old session.
                        if result.as_ref().is_ok_and(|v|v["state"]=="accepted")
                            && !partial && no_pending(&state.lock().unwrap(), &thread_id)
                        {
                            clear_answered_pending(&ui,&thread_id);
                        }
                        ui.invoke_question_refresh();
                        return
                    }
                    ui.set_question_status("".into());
                    match result{
                        Ok(v) if v["state"]=="accepted"=>{
                            ui.set_question_error("".into());
                            {
                                let guard=state.lock().unwrap();
                                publish(&ui,&guard);
                                let clear=!partial && no_pending(&guard,&thread_id);
                                drop(guard);
                                if clear{clear_answered_pending(&ui,&thread_id);}
                            }
                            ui.invoke_question_refresh();
                        },
                        Ok(v)=>ui.set_question_error(v["error"].as_str().unwrap_or(UNKNOWN).into()),
                        Err(e)=>ui.set_question_error(e.into())
                    }
                }
            });
        });
    });
}
