//! Sessions Codex imported from Claude keep their tool calls as assistant text
//! ("[external_agent_tool_call: Bash] …"). Turn those back into tool records so
//! they are read by the same code as native ones. Only a message that is
//! exactly one block counts; prose or an example quoting the tags stays as is.
use serde_json::{Value, json};
use std::collections::VecDeque;

/// The blocks carry no ids. A run of calls is followed by a run of results in
/// the same order, so they are paired once the run of results is over: a page
/// can start inside the run of calls and then holds more results than calls.
/// A result and where its record is in the file, so an opened row can read it.
type Placed = (Value, u64);

#[derive(Default)]
pub(super) struct Imported {
    calls: VecDeque<String>,
    results: VecDeque<Placed>,
    /// Paired outputs, to be handled before the record that ended the run.
    ready: Vec<Placed>,
    /// Results at `start` whose calls are in a page not read yet.
    orphans: VecDeque<Placed>,
    /// The same, collected while reading the current page.
    early: VecDeque<Placed>,
    /// The part of the file read so far.
    start: u64,
    end: u64,
}

impl Imported {
    pub(super) fn start_page(&mut self, at: u64) {
        // Only the page right behind a call can still answer it.
        if at != self.end {
            self.calls.clear();
        }
        self.early.clear();
    }

    pub(super) fn end_page(&mut self, start: u64, end: u64) {
        if start == end {
            return;
        }
        let forwards = start == self.end;
        if !forwards {
            if end == self.start {
                self.results.append(&mut self.orphans);
            } else {
                self.orphans.clear();
                self.end = end;
            }
            self.start = start;
        }
        self.pair();
        if forwards {
            self.end = end;
        } else {
            std::mem::swap(&mut self.early, &mut self.orphans);
        }
    }

    fn pair(&mut self) {
        while self.results.len() > self.calls.len() {
            self.early.extend(self.results.pop_front());
        }
        for (output, at) in self.results.drain(..) {
            if let Some(id) = self.calls.pop_front() {
                self.ready.push((output_record(&id, output), at));
            }
        }
    }

    pub(super) fn ready(&mut self) -> Vec<Placed> {
        std::mem::take(&mut self.ready)
    }

    pub(super) fn cache_bytes(&self) -> usize {
        self.calls
            .iter()
            .map(|id| id.capacity() + 24)
            .sum::<usize>()
            + self
                .orphans
                .iter()
                .map(|(v, _)| 256 + v["output"].as_str().map_or(0, str::len))
                .sum::<usize>()
    }

    /// `None`: not an imported block. `Some(None)`: a result, kept for `ready`.
    pub(super) fn record(&mut self, record: &Value, pos: u64) -> Option<Option<Value>> {
        let p = &record["payload"];
        if record["type"] != "response_item" || p["type"] != "message" {
            return None;
        }
        let text = match p["content"].as_array().map(Vec::as_slice) {
            Some([part]) if p["role"] == "assistant" => part["text"].as_str(),
            _ => None,
        }
        .unwrap_or_default()
        .trim();
        if let Some((state, body)) = block(text, "result") {
            let failed = state == ": error";
            self.results.push_back((output(failed, body), pos));
            return Some(None);
        }
        if !self.results.is_empty() {
            self.pair();
        }
        if p["role"] == "user" {
            self.calls.clear();
        }
        let (name, body) = block(text, "call")?;
        let name = name.strip_prefix(": ")?;
        let id = format!("imported-{pos}");
        self.calls.push_back(id.clone());
        let (name, key, input) = call(name, body);
        Some(Some(json!({
            "type":"response_item","timestamp":record["timestamp"],
            "payload":{"type":"function_call","call_id":id,"name":name,key:input,"imported":true}
        })))
    }
}

/// One record on its own, as the tool record it stands for. `None`: not a block.
pub(super) fn single(record: &Value) -> Option<Value> {
    let mut reader = Imported::default();
    match reader.record(record, 0)? {
        Some(call) => Some(call),
        None => {
            let (output, _) = reader.results.pop_front()?;
            Some(output_record("", output))
        }
    }
}

/// `[external_agent_tool_<kind><head>]\n<body>\n[/external_agent_tool_<kind>]`
fn block<'a>(text: &'a str, kind: &str) -> Option<(&'a str, &'a str)> {
    let rest = text
        .strip_prefix("[external_agent_tool_")?
        .strip_prefix(kind)?;
    let rest = rest
        .strip_suffix(']')?
        .strip_suffix(kind)?
        .strip_suffix("[/external_agent_tool_")?;
    let (head, body) = rest.split_once('\n').unwrap_or((rest, ""));
    Some((head.strip_suffix(']')?, body.trim_end()))
}

/// The importer copied every message with the time of the import, so an
/// output must not carry it: the call would claim to have taken 0 seconds.
fn output_record(id: &str, output: Value) -> Value {
    json!({"type":"response_item","payload":{"type":"function_call_output","call_id":id,"output":output}})
}

pub(super) fn output(failed: bool, body: &str) -> Value {
    let exit = body
        .strip_prefix("Exit code ")
        .and_then(|rest| rest.lines().next()?.trim().parse::<i64>().ok());
    let mut value = json!({"success":!failed,"output":body});
    if let Some(code) = exit.filter(|_| failed) {
        value["exit_code"] = code.into();
    }
    value
}

/// Value of a `name: value` field. `command` is last and may span lines.
fn field<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    let mut at = 0;
    for line in body.split_inclusive('\n') {
        if let Some(value) = line.strip_prefix(name).and_then(|v| v.strip_prefix(": ")) {
            return Some(if name == "command" {
                &body[at + name.len() + 2..]
            } else {
                value.trim_end()
            });
        }
        if line.starts_with("command: ") {
            return None;
        }
        at += line.len();
    }
    None
}

/// Codex's name for the same tool, and which payload field holds its input.
fn call(name: &str, body: &str) -> (String, &'static str, String) {
    let arguments = |name: &str, value: Value| (name.to_owned(), "arguments", value.to_string());
    let title = field(body, "description");
    let file = field(body, "file").unwrap_or_default();
    match name {
        "Bash" | "PowerShell" => arguments(
            "exec_command",
            json!({"cmd":field(body, "command"),"title":title}),
        ),
        "Read" => read_file(file),
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => (
            "apply_patch".into(),
            "input",
            format!("*** Update File: {file}"),
        ),
        "WebSearch" | "WebFetch" => arguments("web_search", input(body)),
        "Agent" | "Task" => arguments("spawn_agent", json!({"title":title})),
        "AskUserQuestion" => {
            let input = field(body, "input")
                .and_then(|v| serde_json::from_str::<Value>(v).ok())
                .unwrap_or_default();
            arguments("request_user_input_async", questions(&input))
        }
        _ => arguments(name, input(body)),
    }
}

/// Looking at a picture is a tool of its own in Codex.
pub(super) fn read_file(file: &str) -> (String, &'static str, String) {
    let image = file.rsplit_once('.').is_some_and(|(_, kind)| {
        ["png", "jpg", "jpeg", "gif", "webp"]
            .iter()
            .any(|known| kind.eq_ignore_ascii_case(known))
    });
    let (name, input) = if image {
        ("view_image", json!({"path":file}))
    } else {
        ("exec_command", json!({"cmd":format!("cat \"{file}\"")}))
    };
    (name.to_owned(), "arguments", input.to_string())
}

pub(super) fn questions(input: &Value) -> Value {
    let questions = input["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|q| {
            let options = q["options"].as_array().into_iter().flatten();
            json!({"title":q["question"],
                "options":options.map(|o| o["label"].clone()).collect::<Vec<_>>()})
        })
        .collect::<Vec<_>>();
    json!({ "questions": questions })
}

/// The input of a tool without a Codex counterpart, as Claude stored it.
fn input(body: &str) -> Value {
    field(body, "input")
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| match body.trim() {
            "" => json!({}),
            text => json!({ "input": text }),
        })
}

/// What the user typed for a shell line or slash command in Claude, without
/// the tags it was stored in. `None` unless the whole message is such tags.
pub(super) fn user_text(text: &str) -> Option<String> {
    // Codex drops the pictures and leaves this in their place.
    const PICTURE: &str = "[external unsupported block: image]";
    if text.trim_start().starts_with(PICTURE) {
        return Some(text.replace(PICTURE, "(Ảnh không có trong bản nhập)"));
    }
    let mut rest = text.trim();
    if !["<bash-", "<command-", "<local-command-"]
        .iter()
        .any(|tag| rest.starts_with(tag))
    {
        return None;
    }
    let (mut shown, mut name, mut args) = (Vec::new(), "", "");
    while !rest.is_empty() {
        let (tag, after) = rest.strip_prefix('<')?.split_once('>')?;
        let (body, after) = after.split_once(&format!("</{tag}>"))?;
        rest = after.trim_start();
        let body = body.trim();
        match tag {
            "bash-input" => shown.push(format!("! {body}")),
            "bash-stdout" | "bash-stderr" | "local-command-stdout" | "local-command-stderr" => {
                shown.push(body.into())
            }
            "command-name" => name = body,
            "command-args" => args = body,
            "command-message" | "command-contents" | "local-command-caveat" => {}
            _ => return None,
        }
    }
    if !name.is_empty() {
        shown.insert(0, format!("{name} {args}").trim_end().to_owned());
    }
    shown.retain(|part| !part.is_empty());
    Some(shown.join("\n\n"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_picture_left_behind_says_so() {
        assert_eq!(
            super::user_text("[external unsupported block: image]\n\nchỉnh thêm").as_deref(),
            Some("(Ảnh không có trong bản nhập)\n\nchỉnh thêm")
        );
        assert_eq!(super::user_text("nói về [external"), None);
    }

    use super::super::{Rollout, Row, actions};
    use super::*;
    use std::fs::File;

    fn message(role: &str, text: &str) -> String {
        let kind = if role == "user" {
            "input_text"
        } else {
            "output_text"
        };
        json!({"timestamp":"2026-12-03T04:42:43Z","type":"response_item","payload":{"type":"message","role":role,
            "content":[{"type":kind,"text":text}]}})
        .to_string()
            + "\n"
    }
    fn called(name: &str, body: &str) -> String {
        message(
            "assistant",
            &format!("[external_agent_tool_call: {name}]\n{body}\n[/external_agent_tool_call]"),
        )
    }
    fn answered(state: &str, body: &str) -> String {
        message(
            "assistant",
            &format!("[external_agent_tool_result{state}]\n{body}\n[/external_agent_tool_result]"),
        )
    }
    fn with_reader<T>(lines: &[String], read: impl FnOnce(&mut Rollout) -> T) -> T {
        let path =
            std::env::temp_dir().join(format!("claudex-imported-{}.jsonl", uuid::Uuid::new_v4()));
        std::fs::write(&path, lines.concat()).unwrap();
        let mut reader = Rollout {
            file: File::open(&path).unwrap(),
            offset: 0,
            actions: actions::Actions::for_thread("fixture"),
            imported: Imported::default(),
            last_prose: None,
            claude: false,
            follows: None,
        };
        let value = read(&mut reader);
        drop(reader);
        std::fs::remove_file(path).unwrap();
        value
    }
    fn meta(row: &Row) -> Value {
        serde_json::from_str(&row.3).unwrap()
    }

    #[test]
    fn imported_blocks_become_actions_with_their_own_results() {
        let rows = with_reader(
            &[
                called(
                    "Bash",
                    "description: Look around\ncommand: git status\ncat a",
                ),
                called("Read", "file: /Users/me/My Game/Boat.cs"),
                answered("", "one\ntwo"),
                answered(": error", "Exit code 2\nmissing"),
                called("Edit", "file: /x/Hull.cs"),
                answered("", "done"),
                called(
                    "AskUserQuestion",
                    r#"input: {"questions":[{"question":"Chọn gì?","options":[{"label":"A"}]}]}"#,
                ),
                message("assistant", "Xong."),
            ],
            |r| r.next_batch(),
        );
        assert_eq!(rows.len(), 5, "{rows:?}");
        assert!(rows[..4].iter().all(|r| r.2 == "action"));
        assert_eq!(rows[0].1, "Xem trạng thái Git");
        assert_eq!(meta(&rows[0])["status"], "ok");
        assert_eq!(meta(&rows[0])["seconds"], Value::Null);
        assert_eq!(rows[1].1, "Đọc · Boat.cs");
        assert_eq!(meta(&rows[1])["status"], "failed");
        assert!(
            meta(&rows[1])["detail"]
                .as_str()
                .unwrap()
                .contains("Mã thoát 2")
        );
        assert_eq!(rows[2].1, "Sửa · Hull.cs");
        assert_eq!(rows[3].1, "Chọn gì?");
        // Nothing imported can still be running.
        assert_eq!(meta(&rows[3])["status"], "unknown");
        assert_eq!((rows[4].1.as_str(), rows[4].2.as_str()), ("Xong.", ""));
    }

    #[test]
    fn a_tool_codex_does_not_have_keeps_what_it_was_given() {
        let rows = with_reader(
            &[
                called("SendUserFile", r#"input: {"files":["/x/a.png"]}"#),
                called("update_plan", ""),
                called("WebSearch", "query: slint"),
            ],
            |r| r.next_batch(),
        );
        assert_eq!(rows[0].1, "Gửi tệp cho người dùng");
        assert_eq!(meta(&rows[0])["brief"], "/x/a.png");
        assert_eq!(rows[1].1, "Cập nhật kế hoạch");
        assert_eq!(meta(&rows[1])["brief"], Value::Null);
        assert_eq!(meta(&rows[2])["brief"], "query: slint");
    }

    #[test]
    fn an_opened_row_reads_its_call_and_result_from_the_file() {
        let lines = [
            called("wrap_up", r#"input: {"recap":"Đã xuất ảnh","done":true}"#),
            answered("", "ok"),
            message("assistant", "Xong."),
        ];
        let rows = with_reader(&lines, |r| r.next_batch());
        let last = rows.iter().rfind(|r| r.2.starts_with("action")).unwrap();
        assert_eq!(meta(last)["call_pos"], 0);
        assert_eq!(meta(last)["outs"], json!([lines[0].len()]));
        let record = |line: &str| single(&serde_json::from_str(line).unwrap()).unwrap();
        let call = record(&lines[0]);
        let steps = actions::steps(&call["payload"]);
        assert!(steps[0].2.contains("recap: Đã xuất ảnh"), "{steps:?}");
        assert_eq!(record(&lines[1])["payload"]["output"]["output"], "ok");
        assert!(single(&serde_json::from_str(&lines[2]).unwrap()).is_none());
    }

    #[test]
    fn results_reach_their_calls_at_every_page_split() {
        let lines = [
            message("user", "đi"),
            called("Bash", "command: git log"),
            called("Bash", "command: git diff"),
            called("Bash", "command: git status"),
            answered("", "a"),
            answered(": error", "b"),
            answered("", "c"),
            message("assistant", "Xong."),
        ];
        let edges: Vec<u64> = std::iter::once(0)
            .chain(lines.iter().scan(0, |at, line| {
                *at += line.len() as u64;
                Some(*at)
            }))
            .collect();
        for low in 1..lines.len() {
            for high in low..lines.len() {
                let mut statuses = std::collections::HashMap::new();
                with_reader(&lines, |r| {
                    let mut stops = vec![edges[lines.len()], edges[high], edges[low], 0];
                    stops.dedup();
                    for pair in stops.windows(2) {
                        r.offset = pair[1];
                        for row in r.read_to(pair[0] - pair[1]) {
                            if row.2.starts_with("action") {
                                statuses.insert(row.1.clone(), meta(&row)["status"].clone());
                            }
                        }
                        // The open chat keeps polling its tail in between.
                        r.offset = edges[lines.len()];
                        assert!(r.next_batch().is_empty());
                    }
                });
                assert_eq!(statuses.len(), 3);
                assert_eq!(statuses["Xem lịch sử Git"], "ok", "{low} {high}");
                assert_eq!(statuses["Xem thay đổi Git"], "failed", "{low} {high}");
                assert_eq!(statuses["Xem trạng thái Git"], "ok", "{low} {high}");
            }
        }
    }

    #[test]
    fn quoted_blocks_and_ordinary_tags_stay_as_written() {
        let quoted =
            "Ví dụ:\n[external_agent_tool_call: Bash]\ncommand: ls\n[/external_agent_tool_call]";
        let open = "[external_agent_tool_call: Bash]\ncommand: ls";
        let rows = with_reader(
            &[
                message("assistant", quoted),
                message("assistant", open),
                message("user", "<bash-input>ls</bash-input> nghĩa là gì?"),
                message(
                    "user",
                    "<bash-input>ls -l</bash-input><bash-stdout>a\nb</bash-stdout><bash-stderr></bash-stderr>",
                ),
            ],
            |r| r.next_batch(),
        );
        assert_eq!(rows[0].1, quoted);
        assert_eq!(rows[1].1, open);
        assert_eq!(rows[2].1, "<bash-input>ls</bash-input> nghĩa là gì?");
        assert_eq!(rows[3].1, "! ls -l\n\na\nb");
    }

    #[test]
    fn slash_commands_read_as_typed() {
        assert_eq!(
            user_text("<command-name>/autocompact</command-name>\n   <command-message>autocompact</command-message>\n   <command-args>auto all</command-args>").unwrap(),
            "/autocompact auto all"
        );
        assert_eq!(user_text("<command-line>x</command-line>"), None);
        assert_eq!(user_text("ls"), None);
    }
}
