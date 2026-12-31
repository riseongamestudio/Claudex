//! Codex Desktop writes a direct user notice as a call, an async AgentMessage
//! and a receipt. Questions also need readable history, independently of the
//! pending answer card (which can be dismissed or retired by its own lifecycle).
use super::Row;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Delivered(HashMap<String, Option<usize>>);

impl Delivered {
    pub(super) fn contains(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }
    pub(super) fn end_page(&mut self) {
        for slot in self.0.values_mut() {
            *slot = None;
        }
    }
    pub(super) fn show(&mut self, id: &str, row: Row, rows: &mut Vec<Row>, fallback: bool) {
        if let Some(slot) = self.0.get_mut(id) {
            // Reading newest pages first can give us the receipt on its own,
            // followed by [call, delivery]. Replace the provisional call text
            // with what Desktop actually sent, including its timestamp and ID.
            if !fallback
                && let Some(index) = slot.take()
                && let Some(previous) = rows.get_mut(index)
                && previous.0 == "Codex"
                && previous.2.is_empty()
                && serde_json::from_str::<Value>(&previous.3)
                    .is_ok_and(|meta| meta["message_id"] == id)
            {
                *previous = row;
            }
            return;
        }
        // Only IDs near a page boundary are needed. Never retain the message body.
        if self.0.len() >= 512 {
            self.0.clear();
        }
        self.0.insert(id.into(), fallback.then_some(rows.len()));
        rows.push(row);
    }
    pub(super) fn bytes(&self) -> usize {
        self.0.capacity() * (std::mem::size_of::<(String, Option<usize>)>() + 32)
            + self.0.keys().map(String::capacity).sum::<usize>()
    }
}

fn prose(record: &Value, id: &str, text: &str, source: Option<u64>) -> Option<Row> {
    // Use precisely the ordinary assistant path for filtering, search, media
    // and the timestamp sent to paired phones. No tool JSON goes over the wire.
    super::super::message(
        &json!({"type":"response_item","timestamp":record["timestamp"],"payload":{
            "type":"message","role":"assistant","id":id,
            "content":[{"type":"output_text","text":text}]
        }}),
        source.unwrap_or_default(),
    )
}

fn questions(value: &Value) -> Option<String> {
    let questions = value.as_array().filter(|questions| !questions.is_empty())?;
    let mut text = Vec::new();
    for question in questions {
        let title = question["title"]
            .as_str()
            .filter(|title| !title.trim().is_empty())?;
        let mut lines = vec![title.to_owned()];
        if !question["options"].is_null() {
            for (index, option) in question["options"].as_array()?.iter().enumerate() {
                lines.push(format!("{}. {}", index + 1, option.as_str()?));
            }
        }
        text.push(lines.join("\n"));
    }
    Some(text.join("\n\n"))
}

pub(super) fn delivered<'a>(
    record: &'a Value,
    thread: &str,
    source: Option<u64>,
) -> Option<(&'a str, Row)> {
    if record["type"] != "event_msg" {
        return None;
    }
    let p = &record["payload"];
    let item = &p["item"];
    if p["type"] != "item_completed"
        || item["type"] != "AgentMessage"
        || item["delivery"] != "async"
        || item["channel"] == "analysis"
        || item["phase"] == "analysis"
        || !thread.is_empty() && p.get("thread_id").is_some_and(|v| v != thread)
    {
        return None;
    }
    let id = item["id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)?;
    let question_text =
        if item["questions"].is_null() || item["questions"].as_array().is_some_and(Vec::is_empty) {
            None
        } else {
            Some(questions(&item["questions"])?)
        };
    let body = item["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| part["type"] == "Text")
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let body = if body.trim().is_empty() {
        question_text.as_deref().unwrap_or("")
    } else {
        &body
    };
    Some((id, prose(record, id, body, source)?))
}

pub(super) fn pending(
    record: &Value,
    name: &str,
    id: &str,
    args: &Value,
    source: Option<u64>,
) -> Option<Row> {
    // A similarly named MCP tool, a quoted script or an imported transcript
    // must never be promoted to an assistant message by a generic "ok".
    if !matches!(
        name,
        "send_message_to_user_async"
            | "functions.send_message_to_user_async"
            | "send_message_to_user"
            | "functions.send_message_to_user"
            | "request_user_input_async"
            | "functions.request_user_input_async"
    ) {
        return None;
    }
    let p = &record["payload"];
    if record["type"] != "response_item"
        || p["type"] != "function_call"
        || p["imported"] == true
        || p["channel"] == "analysis"
        || !p["namespace"].is_null() && p["namespace"] != "functions"
    {
        return None;
    }
    let question_text;
    let text = if name.ends_with("request_user_input_async") {
        question_text = questions(&args["questions"])?;
        &question_text
    } else {
        args["message"].as_str()?
    };
    prose(record, id, text, source)
}
