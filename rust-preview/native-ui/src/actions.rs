//! Display-only tool metadata. Stored code/output is inspected, never executed
//! or copied into titles. Results may arrive before calls when paging backwards.
use super::Row;
use serde_json::{Value, json};
use std::collections::HashMap;

#[path = "user_notices.rs"]
mod user_notices;

#[derive(Default)]
pub(super) struct Actions {
    pub(super) receipts: super::delivery_ack::Pending,
    communications: super::communications::Parser,
    notices: user_notices::Delivered,
    calls: HashMap<String, Action>,
    results: HashMap<String, Outcome>,
    jobs: HashMap<String, Vec<Action>>,
    // History is paged backwards. A final poll can be read a page (or many)
    // before the running call. Retain only outcome metadata until its origin.
    finished: HashMap<String, (Outcome, bool)>,
    helpers: HashMap<String, &'static str>,
    helper_commands: HashMap<String, (&'static str, String)>,
    // Built-in searches carry their own lifecycle instead of a separate output.
    web_searches: HashMap<String, (Action, Outcome)>,
    // An MCP output is free text. Only its lifecycle event says how it ended.
    mcp: HashMap<String, &'static str>,
    /// Latest start or end of a turn. Nothing older can still be running.
    edge: Option<i64>,
    /// Where the record being processed starts in the rollout file.
    pub(super) source: Option<u64>,
}

#[derive(Clone)]
struct Action {
    id: String,
    method: String,
    kind: &'static str,
    title: String,
    detail: String,
    at: Option<i64>,
    job: Option<String>,
    /// One line of what it did, shown beside the title while it is folded.
    brief: String,
    /// Records an opened row is read from: the call, then its results.
    call: Option<u64>,
    outs: Vec<u64>,
    /// A direct notice/question waiting for delivery or an explicit receipt.
    notice: Option<Box<Row>>,
    /// The turn is over, so a missing result will not come (24 of 46,709 real
    /// calls: Codex was closed or stopped, and none was ever answered later).
    ended: bool,
}

#[derive(Clone)]
struct Outcome {
    status: &'static str,
    accepted: bool,
    /// A bounded, masked refusal, visible even while the tool is folded.
    failure: String,
    exit_code: Option<i64>,
    output_size: Option<(usize, usize)>,
    image_count: usize,
    /// Record offset and number of pictures that a viewer can read back.
    pictures: Option<(u64, usize)>,
    seconds: Option<f64>,
    at: Option<i64>,
    job: Option<String>,
    terminal_job: bool,
    /// Where the record with this result starts.
    place: Option<u64>,
}

impl Action {
    fn answered(&mut self, result: &Outcome) {
        if let Some(at) = result.place.filter(|at| !self.outs.contains(at))
            && self.outs.len() < 6
        {
            self.outs.push(at);
        }
    }
}

/// What one record asked for, in order: (kind, heading, full text). Code that
/// only wraps other calls is shown as those calls; code that builds them from
/// variables is shown as it is.
pub(super) fn steps(payload: &Value) -> Vec<(&'static str, String, String)> {
    let raw = payload["arguments"]
        .as_str()
        .or_else(|| payload["input"].as_str())
        .unwrap_or("");
    let parsed = serde_json::from_str::<Value>(raw).ok();
    let args = parsed.as_ref().unwrap_or(&payload["arguments"]);
    let name = payload["name"].as_str().unwrap_or("");
    if classification(name).0 != "code" {
        return vec![direct_step(name, args, raw)];
    }
    let script = args["code"].as_str().unwrap_or(raw);
    let mut rest = script;
    let mut found = Vec::new();
    while found.len() < 24
        && let Some((method, args)) = first_method(rest)
    {
        let Some(step) = literal_step(method, args) else {
            found.clear();
            break;
        };
        found.push(step);
        rest = args;
    }
    if found.is_empty() {
        found.push(("code", "Mã".into(), script.to_owned()));
    }
    found
}

fn short(name: &str) -> &str {
    super::communications::method(name)
}

fn direct_step(name: &str, args: &Value, raw: &str) -> (&'static str, String, String) {
    let field = |key: &str| args[key].as_str().unwrap_or("").to_owned();
    match short(name) {
        "exec_command" | "shell" | "shell_command" => {
            let command = args["cmd"]
                .as_str()
                .or_else(|| args["command"].as_str())
                .map_or_else(
                    || {
                        let parts = args["command"].as_array().into_iter().flatten();
                        parts
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" ")
                    },
                    str::to_owned,
                );
            ("command", "Lệnh".into(), command)
        }
        "apply_patch" => (
            "patch",
            String::new(),
            args["input"].as_str().unwrap_or(raw).to_owned(),
        ),
        "view_image" => ("path", "Ảnh".into(), field("path")),
        "write_stdin" => ("input", "Nhập vào tiến trình".into(), field("chars")),
        "sleep" | "wait" | "wait_agent" => ("input", String::new(), String::new()),
        method => {
            let text = args.as_object().map_or_else(
                || raw.to_owned(),
                |map| {
                    map.iter()
                        .map(|(key, value)| match value.as_array() {
                            Some(list) if list.len() > 1 => {
                                let list = list.iter().map(|v| format!("\n• {}", worded(v)));
                                format!("{key}:{}", list.collect::<String>())
                            }
                            Some(list) if list.len() == 1 => {
                                format!("{key}: {}", worded(&list[0]))
                            }
                            _ => format!("{key}: {}", worded(value)),
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                },
            );
            let kind = if super::communications::sends(method) {
                "message"
            } else {
                "call"
            };
            (kind, method.to_owned(), text)
        }
    }
}

/// A value the way a person would write it. An entry of a list, such as a step
/// of a plan, is told by its words; its other fields matter only without any.
fn worded(value: &Value) -> String {
    const WORDS: [&str; 9] = [
        "content", "step", "text", "question", "title", "label", "name", "path", "url",
    ];
    if let Some(text) = value.as_str() {
        return text.to_owned();
    }
    let words = WORDS.iter().find_map(|key| value[*key].as_str());
    let Some(words) = words.filter(|text| !text.trim().is_empty()) else {
        return value.to_string();
    };
    match value["status"].as_str() {
        Some("completed") => format!("✓ {words}"),
        Some("in_progress") => format!("▸ {words}"),
        _ => words.to_owned(),
    }
}

/// `None` when an argument that matters is not a literal in the script.
fn literal_step(method: &str, args: &str) -> Option<(&'static str, String, String)> {
    let string = |key: &str| literal_arg(args, key)?.as_str().map(str::to_owned);
    Some(match short(method) {
        "exec_command" => ("command", "Lệnh".into(), string("cmd")?),
        "apply_patch" => (
            "patch",
            String::new(),
            first_string_argument(args)?.as_str()?.to_owned(),
        ),
        "view_image" => ("path", "Ảnh".into(), string("path")?),
        "write_stdin" => (
            "input",
            "Nhập vào tiến trình".into(),
            string("chars").unwrap_or_default(),
        ),
        method => {
            let bytes = args.as_bytes();
            let (mut at, mut depth) = (0, 1);
            while at < bytes.len() {
                match bytes[at] {
                    b'\'' | b'"' | b'`' => {
                        at = quote_end(bytes, at);
                        continue;
                    }
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    break;
                }
                at += 1;
            }
            let kind = if super::communications::sends(method) {
                "message"
            } else {
                "call"
            };
            (
                kind,
                method.to_owned(),
                args.get(..at).unwrap_or(args).trim().to_owned(),
            )
        }
    })
}

/// The values of an object written in a script, such as `{limit:10,q:"abc"}`.
fn script_values(object: &str) -> Option<Vec<String>> {
    let body = object.trim().strip_prefix('{')?.strip_suffix('}')?;
    let bytes = body.as_bytes();
    let (mut at, mut depth, mut from) = (0, 0i32, 0);
    let mut found = Vec::new();
    let mut take = |entry: &'_ str| {
        let value = entry.split_once(':').map_or(entry, |(_, value)| value);
        found.push(value.trim().trim_matches(['"', '\'', '`']).to_owned());
    };
    while at < bytes.len() {
        match bytes[at] {
            b'\'' | b'"' | b'`' => {
                at = quote_end(bytes, at);
                continue;
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                take(&body[from..at]);
                from = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    take(&body[from..]);
    Some(found)
}

/// A count, a switch or an empty list says nothing beside a title.
fn telling(value: &str) -> bool {
    !matches!(value.trim(), "true" | "false" | "null" | "undefined")
        && value.chars().any(char::is_alphabetic)
}

/// The first thing a record did, short enough for the space beside its title.
fn brief(steps: &[(&'static str, String, String)]) -> String {
    let Some((kind, _, text)) = steps
        .iter()
        .find(|(kind, _, text)| *kind != "message" && !text.trim().is_empty())
    else {
        return String::new();
    };
    if *kind == "patch" {
        let count = |sign: char| text.lines().filter(|line| line.starts_with(sign)).count();
        // Imported edits name the file but not what changed in it.
        let (added, removed) = (count('+'), count('-'));
        return if added + removed == 0 {
            String::new()
        } else {
            format!("+{added}  −{removed}")
        };
    }
    let head: String = text.chars().take(4000).collect();
    let head = super::action_detail::mask(&head);
    // Of several arguments the longest one tells the most, without its name.
    let line = if *kind == "call" {
        let lines = head.lines().map(|line| {
            let line = line.strip_prefix("• ").unwrap_or(line);
            line.split_once(": ")
                .filter(|(key, _)| key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
                .map_or(line, |(_, value)| value)
        });
        script_values(&head)
            .unwrap_or_else(|| lines.map(str::to_owned).collect())
            .into_iter()
            .filter(|line| telling(line))
            .max_by_key(|line| line.chars().count())
            .unwrap_or_default()
    } else {
        head.clone()
    };
    line.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(180)
        .collect()
}

fn job_value(prefix: &str, value: &Value) -> Option<String> {
    let text = value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|v| v.to_string()))?;
    (!text.is_empty()
        && text.len() <= 128
        && text.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-') || (prefix == "cell" && b == b':')
        }))
    .then(|| format!("{prefix}:{text}"))
}

fn wait_target(args: &Value) -> Option<String> {
    job_value("cell", &args["cell_id"]).or_else(|| job_value("session", &args["session_id"]))
}

fn timestamp(record: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(record["timestamp"].as_str()?)
        .ok()
        .map(|at| at.timestamp_millis())
}

/// The words that were looked up, or the page that was opened.
fn web_query(action: &Value) -> String {
    let list = action["queries"].as_array().into_iter().flatten();
    let queries = list.filter_map(Value::as_str).collect::<Vec<_>>();
    let text = if queries.is_empty() {
        action["query"]
            .as_str()
            .or_else(|| action["url"].as_str())
            .unwrap_or("")
            .to_owned()
    } else {
        queries.join("\n")
    };
    super::action_detail::mask(&text.chars().take(2000).collect::<String>())
}

fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite() && *v >= 0.)
}

// Look through protocol envelopes only. In particular, a command's printed
// `output` string can contain arbitrary JSON without being execution metadata.
fn nested<'a>(value: &'a Value, key: &str, depth: usize) -> Option<&'a Value> {
    value.get(key).or_else(|| {
        (depth < 6).then(|| {
            ["result", "structuredContent"]
                .iter()
                .find_map(|field| nested(&value[*field], key, depth + 1))
        })?
    })
}

fn outcome(data: &Value, at: Option<i64>) -> Outcome {
    let decoded = data
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let value = decoded.as_ref().unwrap_or(data);
    // MCP outputs may carry protocol text blocks. Do not decode a command's
    // nested stdout string as metadata about the tool itself.
    let blocks = value.as_array().or_else(|| value["content"].as_array());
    let block_text = blocks.map(|blocks| {
        blocks
            .iter()
            .filter(|part| {
                matches!(
                    part["type"].as_str(),
                    Some("text" | "input_text" | "output_text")
                )
            })
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    });
    let block_json = block_text
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok());
    let text = value
        .as_str()
        .or(block_text.as_deref())
        .unwrap_or("")
        .trim_start();
    let field = |key| {
        nested(value, key, 0)
            .or_else(|| block_json.as_ref().and_then(|value| nested(value, key, 0)))
    };
    let bound = text.char_indices().nth(4096).map_or(text.len(), |(i, _)| i);
    let header = &text[..text[..bound]
        .split_inclusive('\n')
        .take_while(|line| !matches!(line.trim(), "Output:" | "Command output:" | "Final output:"))
        .map(str::len)
        .sum::<usize>()];
    let exit = field("exit_code")
        .or_else(|| field("exitCode"))
        .and_then(Value::as_i64)
        .or_else(|| {
            header.lines().find_map(|line| {
                line.trim()
                    .strip_prefix("Process exited with code ")
                    .or_else(|| line.trim().strip_prefix("Exit code: "))?
                    .trim()
                    .parse()
                    .ok()
            })
        });
    let failed = exit.is_some_and(|n| n != 0)
        || field("isError").and_then(Value::as_bool) == Some(true)
        || field("success").and_then(Value::as_bool) == Some(false)
        || field("error").is_some_and(|v| !v.is_null() && v != false && v != "")
        || [
            "Error:",
            "Rejected",
            "Tool execution failed",
            "js execution timed out",
            "Script failed",
            "Script terminated",
            "aborted by user",
            "failed to parse function arguments",
            "collab tool failed",
            "collab spawn failed",
            "cell belongs to a stale",
        ]
        .iter()
        .any(|prefix| text.trim_start().starts_with(prefix));
    let completed_text = header.lines().any(|line| line.trim() == "Script completed");
    let running = !completed_text
        && (field("session_id").is_some_and(|v| !v.is_null()) && exit.is_none()
            || header.starts_with("Script running with cell ID ")
            || header
                .lines()
                .any(|line| line.starts_with("Process running with session ID ")));
    // Only count actual result blocks, never image-like strings in stdout.
    let image_count = blocks.map_or(0, |blocks| {
        let kinds = blocks.iter().filter_map(|block| block["type"].as_str());
        kinds
            .filter(|kind| matches!(*kind, "input_image" | "image" | "output_image"))
            .count()
    });
    let success = exit == Some(0)
        || image_count > 0
        || field("success").and_then(Value::as_bool) == Some(true)
        || field("isError").and_then(Value::as_bool) == Some(false)
        || completed_text
        || field("elapsed_ms").is_some()
        || field("elapsed_seconds").is_some()
        || field("accepted").and_then(Value::as_bool) == Some(true)
        || field("timed_out").and_then(Value::as_bool) == Some(false)
        || field("message").and_then(Value::as_str) == Some("Wait timed out.")
        || field("agents").is_some_and(Value::is_array)
        || field("task_name").is_some()
        || field("previous_status").is_some()
        || header.lines().any(|line| line.trim() == "Sleep completed.");
    let status = if failed {
        "failed"
    } else if running {
        "running"
    } else if success {
        "ok"
    } else {
        "unknown"
    };
    let seconds = finite(field("wall_time_seconds").and_then(Value::as_f64))
        .or_else(|| finite(field("elapsed_seconds").and_then(Value::as_f64)))
        .or_else(|| finite(field("duration_ms").and_then(Value::as_f64)).map(|v| v / 1000.))
        .or_else(|| finite(field("elapsed_ms").and_then(Value::as_f64)).map(|v| v / 1000.))
        .or_else(|| {
            header.lines().find_map(|line| {
                finite(
                    line.strip_prefix("Wall time: ")
                        .or_else(|| line.strip_prefix("Wall time "))?
                        .split_whitespace()
                        .next()?
                        .parse()
                        .ok(),
                )
            })
        });
    // Retain only a bounded, masked failure; ordinary stdout stays on demand.
    // A protocol header, an image or the requested range isn't command output.
    let output = field("output").and_then(Value::as_str).or_else(|| {
        let rest = text.get(header.len()..)?;
        let (marker, body) = rest.split_once('\n')?;
        matches!(
            marker.trim(),
            "Output:" | "Command output:" | "Final output:"
        )
        .then_some(body)
    });
    // A nonzero shell exit can carry arbitrary stdout, including secrets.
    // Never reuse command output as a collapsed error message.
    let failure = if failed
        && exit.is_none()
        && (field("success") == Some(&Value::Bool(false))
            || field("isError") == Some(&Value::Bool(true))
            || field("error").is_some())
    {
        let reason = field("error")
            .and_then(|error| error.as_str().or_else(|| error["message"].as_str()))
            .or_else(|| field("message").and_then(Value::as_str))
            .or_else(|| field("output").and_then(Value::as_str))
            .unwrap_or(text);
        super::action_detail::shorten(&super::action_detail::mask(reason.trim()), 6, 600)
    } else {
        String::new()
    };
    Outcome {
        place: None,
        status,
        accepted: value["accepted"] == true && status == "ok",
        failure,
        exit_code: exit,
        output_size: output.map(|body| (body.lines().count(), body.len())),
        image_count,
        pictures: None,
        seconds,
        at,
        job: if running {
            job_value("session", field("session_id").unwrap_or(&Value::Null)).or_else(|| {
                header.lines().find_map(|line| {
                    let (prefix, value) = line
                        .trim()
                        .strip_prefix("Script running with cell ID ")
                        .map(|v| ("cell", v))
                        .or_else(|| {
                            line.trim()
                                .strip_prefix("Process running with session ID ")
                                .map(|v| ("session", v))
                        })?;
                    job_value(prefix, &json!(value.split_whitespace().next()?))
                })
            })
        } else {
            None
        },
        terminal_job: completed_text || exit.is_some(),
    }
}

/// Recognize a literal stored-helper invocation, never load or evaluate it.
/// Unknown helper names remain opaque; only the calling syntax is inspected.
fn loaded_call(script: &str) -> Option<(&str, &str)> {
    let bytes = script.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b'\'' | b'"' | b'`') {
            i = quote_end(bytes, i);
            continue;
        }
        if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"/*") {
            i += 2;
            while i + 1 < bytes.len() && &bytes[i..i + 2] != b"*/" {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if script[i..].starts_with("eval")
            && (i == 0
                || (!bytes[i - 1].is_ascii_alphanumeric() && !matches!(bytes[i - 1], b'_' | b'.')))
        {
            let rest = script[i + 4..].trim_start();
            let Some(rest) = rest
                .strip_prefix('(')
                .map(str::trim_start)
                .and_then(|s| s.strip_prefix("load"))
                .map(str::trim_start)
                .and_then(|s| s.strip_prefix('('))
                .map(str::trim_start)
            else {
                i += 1;
                continue;
            };
            if !matches!(rest.as_bytes().first(), Some(b'\'' | b'"')) {
                i += 1;
                continue;
            }
            let end = quote_end(rest.as_bytes(), 0);
            if end < 2 || end > rest.len() {
                return None;
            }
            let name = &rest[1..end - 1];
            if name.is_empty()
                || name.len() > 64
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
            {
                i += 1;
                continue;
            }
            if let Some(args) = rest[end..]
                .trim_start()
                .strip_prefix(')')
                .map(str::trim_start)
                .and_then(|s| s.strip_prefix(')'))
                .map(str::trim_start)
                .and_then(|s| s.strip_prefix('('))
            {
                return Some((name, args));
            }
        }
        // Byte scanning is fine until the next candidate; slice only at ASCII
        // token starts, never in the middle of a non-ASCII command/comment.
        i += 1;
        while i < bytes.len() && !script.is_char_boundary(i) {
            i += 1;
        }
    }
    None
}

// Decode only a complete, non-interpolated JS string. This is display-only
// metadata: no filesystem reads, eval, helper names or source reach the UI.
fn stored_string(input: &str) -> Option<(String, usize)> {
    let bytes = input.as_bytes();
    let quote = *bytes.first()?;
    if !matches!(quote, b'\'' | b'"' | b'`') {
        return None;
    }
    let end = quote_end(bytes, 0);
    if end < 2 || bytes.get(end.checked_sub(1)?) != Some(&quote) {
        return None;
    }
    if quote == b'"' {
        return serde_json::from_str::<String>(&input[..end])
            .ok()
            .map(|s| (s, end));
    }
    let body = &input[1..end - 1];
    let mut out = String::new();
    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        if quote == b'`' && ch == '$' && chars.peek() == Some(&'{') {
            return None;
        }
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        out.push(match chars.next()? {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            '\\' => '\\',
            '\'' => '\'',
            '"' => '"',
            '`' => '`',
            '$' if quote == b'`' && chars.peek() == Some(&'{') => '$',
            _ => return None,
        });
    }
    Some((out, end))
}

// Definitions can be outside the history window. Remember only a bounded
// whitelist of structural tool categories when a literal definition is present.
#[cfg(test)]
fn helper_definitions(script: &str, helpers: &mut HashMap<String, &'static str>) {
    helper_metadata(script, helpers, &mut HashMap::new());
}

fn helper_metadata(
    script: &str,
    helpers: &mut HashMap<String, &'static str>,
    commands: &mut HashMap<String, (&'static str, String)>,
) {
    let bytes = script.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b'\'' | b'"' | b'`') {
            i = quote_end(bytes, i);
            continue;
        }
        if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"/*") {
            i += 2;
            while i + 1 < bytes.len() && &bytes[i..i + 2] != b"*/" {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i..].starts_with(b"store")
            && (i == 0
                || !bytes[i - 1].is_ascii_alphanumeric() && !matches!(bytes[i - 1], b'_' | b'.'))
        {
            let parsed = script[i + 5..]
                .trim_start()
                .strip_prefix('(')
                .map(str::trim_start)
                .and_then(|args| {
                    let (name, end) = stored_string(args)?;
                    if name.is_empty()
                        || name.len() > 64
                        || !name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
                    {
                        return None;
                    }
                    let definition = args[end..].trim_start().strip_prefix(',')?.trim_start();
                    let mut command = None;
                    let method = stored_string(definition).and_then(|(source, end)| {
                        if !definition[end..].trim_start().starts_with(')') {
                            return None;
                        }
                        // A script can forward a screen capture through another
                        // wrapper instead of calling view_image directly.
                        if source.contains("screencap")
                            && source.contains("exec-out")
                            && (source.contains("adb") || source.contains("ADB"))
                        {
                            return Some("take_screenshot");
                        }
                        let (method, params) = first_method(&source)?;
                        if method == "exec_command" {
                            command = declared_command(params);
                        }
                        match method {
                            "exec_command" if forwards_command(&source, params) => {
                                Some("forwarded_command")
                            }
                            "exec_command" => Some("exec_command"),
                            "view_image" => Some("view_image"),
                            "take_screenshot" => Some("take_screenshot"),
                            "apply_patch" => Some("apply_patch"),
                            "write_stdin" | "wait" => Some("wait"),
                            _ => None,
                        }
                    });
                    Some((name, method, command))
                });
            if let Some((name, method, command)) = parsed {
                commands.remove(&name);
                helpers.remove(&name); // Redefinition must invalidate old semantics.
                if let Some(method) = method {
                    if helpers.len() >= 64 {
                        helpers.clear();
                        commands.clear();
                    }
                    if let Some(command) = command {
                        commands.insert(name.clone(), command);
                    }
                    helpers.insert(name, method);
                }
            }
        }
        i += 1;
        while i < bytes.len() && !script.is_char_boundary(i) {
            i += 1;
        }
    }
}

// A declared helper may prepend a fixed executable/script to dynamic arguments.
// Accept only its first literal cmd field and retain the safe classification,
// never its source, paths, argument payload or the dynamic suffix.
fn declared_command(params: &str) -> Option<(&'static str, String)> {
    let field = params.trim_start().strip_prefix('{')?.trim_start();
    let value = field
        .strip_prefix("cmd")?
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    let (prefix, end) = stored_string(value)?;
    let rest = value[end..].trim_start();
    let complete = matches!(rest.as_bytes().first(), Some(b',' | b'}'));
    let appended_args = rest.starts_with('+') && prefix.ends_with(char::is_whitespace);
    if !complete && !appended_args {
        return None;
    }
    let summary = title("exec_command", &json!({"cmd":prefix}), "");
    (summary.1 != "Chạy lệnh").then_some(summary)
}

// Only accept a direct binding from the first formal parameter to the
// command field. An arbitrary first argument might otherwise be a credential.
fn forwards_command(source: &str, params: &str) -> bool {
    let Some((signature, _)) = source.split_once("=>") else {
        return false;
    };
    let signature = signature
        .trim()
        .strip_prefix("async")
        .unwrap_or(signature)
        .trim();
    let signature = signature.strip_prefix('(').unwrap_or(signature);
    let first = signature.split([',', ')']).next().unwrap_or("").trim();
    if first.is_empty()
        || !first
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return false;
    }
    let Some(fields) = params.trim_start().strip_prefix('{') else {
        return false;
    };
    let Some((field, _)) = fields.split_once([',', '}']) else {
        return false;
    };
    let field = field.trim();
    (field == "cmd" && first == "cmd")
        || field
            .split_once(':')
            .is_some_and(|(k, v)| k.trim() == "cmd" && v.trim() == first)
}

fn first_string_argument(args: &str) -> Option<Value> {
    let args = args.trim_start();
    let (value, end) = stored_string(args)?;
    if !matches!(
        args[end..].trim_start().as_bytes().first(),
        Some(b',' | b')')
    ) {
        return None;
    }
    Some(Value::String(value))
}

// Skip literals/comments so a quoted example does not become the action title.
fn first_method(script: &str) -> Option<(&str, &str)> {
    let bytes = script.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b'\'' | b'"' | b'`') {
            let quote = bytes[i];
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                } else if bytes[i] == quote {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
        } else if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if bytes[i..].starts_with(b"/*") {
            i += 2;
            while i + 1 < bytes.len() && &bytes[i..i + 2] != b"*/" {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else if bytes[i..].starts_with(b"tools.")
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_')
        {
            let start = i + 6;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            if let Some(args) = script[end..].trim_start().strip_prefix('(') {
                return Some((&script[start..end], args));
            }
            i = end;
        } else {
            i += 1;
        }
    }
    None
}

/// The call that names a script. A message it sends has a row of its own, so
/// other work in the same script comes first.
fn main_method(script: &str) -> Option<(&str, &str)> {
    let first = first_method(script)?;
    let mut call = Some(first);
    while let Some((method, args)) = call {
        if !super::communications::sends(method) {
            return call;
        }
        call = first_method(args);
    }
    Some(first)
}

fn quote_end(bytes: &[u8], mut at: usize) -> usize {
    let quote = bytes[at];
    at += 1;
    while at < bytes.len() {
        if bytes[at] == b'\\' {
            at = (at + 2).min(bytes.len());
        } else if bytes[at] == quote {
            return at + 1;
        } else {
            at += 1;
        }
    }
    at
}

// Only top-level literal fields of tools.*({...}); never evaluate stored JS.
fn literal_arg(args: &str, key: &str) -> Option<Value> {
    let args = args.trim_start();
    if !args.starts_with('{') {
        return None;
    }
    let bytes = args.as_bytes();
    let (mut i, mut depth) = (1, 1);
    while i < bytes.len() && depth > 0 {
        if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"/*") {
            i += 2;
            while i + 1 < bytes.len() && &bytes[i..i + 2] != b"*/" {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        let start = i;
        if matches!(bytes[i], b'\'' | b'"' | b'`') {
            i = quote_end(bytes, i);
        } else if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
        } else {
            match bytes[i] {
                b'{' | b'[' | b'(' => depth += 1,
                b'}' | b']' | b')' => depth -= 1,
                _ => (),
            }
            i += 1;
            continue;
        }
        if depth != 1 || args[start..i].trim_matches(['\'', '"']) != key {
            continue;
        }
        let mut at = i;
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        if bytes.get(at) != Some(&b':') {
            continue;
        }
        at += 1;
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        match *bytes.get(at)? {
            b'`' => {
                let (value, end) = stored_string(&args[at..])?;
                if !matches!(
                    args[at + end..].trim_start().as_bytes().first(),
                    Some(b',' | b'}')
                ) {
                    return None;
                }
                return Some(Value::String(value));
            }
            b'"' => return serde_json::from_str(&args[at..quote_end(bytes, at)]).ok(),
            b'\'' => {
                let end = quote_end(bytes, at);
                if bytes.get(end.checked_sub(1)?) != Some(&b'\'') {
                    return None;
                }
                return Some(Value::String(
                    args[at + 1..end - 1]
                        .replace("\\'", "'")
                        .replace("\\\\", "\\"),
                ));
            }
            b'0'..=b'9' => {
                let end = bytes[at..]
                    .iter()
                    .position(|b| !b.is_ascii_digit() && *b != b'.')
                    .map_or(bytes.len(), |n| at + n);
                return serde_json::from_str(&args[at..end]).ok();
            }
            _ => return None,
        }
    }
    None
}

fn basename(path: &str) -> Option<String> {
    let name = path
        .trim_matches(['\'', '"', ' ', ';', ')', ','])
        .rsplit(['\\', '/'])
        .next()?;
    let lower = name.to_ascii_lowercase();
    if [
        "password",
        "secret",
        "token",
        "credential",
        "api_key",
        "api-key",
        "private_key",
        "private-key",
        "bearer",
    ]
    .iter()
    .any(|key| lower.contains(key))
    {
        return None;
    }
    let extension = lower.rsplit_once('.')?.1;
    if ![
        "rs", "toml", "lock", "md", "txt", "json", "jsonl", "yaml", "yml", "xml", "py", "js", "ts",
        "tsx", "css", "html", "slint", "png", "jpg", "jpeg", "webp", "log", "csv", "cs", "prefab",
    ]
    .contains(&extension)
        || name.len() > 96
        || name
            .rsplit_once('.')
            .is_some_and(|(stem, _)| stem.len() >= 32 && !stem.contains(' '))
        || name.starts_with('.')
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | ' '))
    {
        return None;
    }
    Some(name.to_owned())
}

// Read only literal command structure. Never copy a variable, a search
// expression, a path prefix or the rest of a pipeline into the transcript.
// Split only stored shell syntax; quoted semicolons/newlines stay data.
fn shell_head(command: &str) -> (&str, &str) {
    let bytes = command.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if matches!(bytes[at], b'\'' | b'"') {
            at = quote_end(bytes, at);
        } else if matches!(bytes[at], b';' | b'\n' | b'\r') {
            return (&command[..at], &command[at + 1..]);
        } else {
            at += 1;
        }
    }
    (command, "")
}

fn command_start(mut cmd: &str) -> &str {
    for _ in 0..16 {
        cmd = cmd.trim_start();
        if cmd.starts_with("@'") || cmd.starts_with("@\"") {
            return cmd;
        }
        let (head, rest) = shell_head(cmd);
        if let Some((var, value)) = head.strip_prefix('$').and_then(|s| s.split_once('=')) {
            let var = var.trim();
            if !var.is_empty()
                && var
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b':'))
            {
                let value = value.trim();
                // Skip a literal setup assignment, never resolve/interpolate it.
                let literal = matches!(value.as_bytes().first(), Some(b'\'' | b'"'))
                    && quote_end(value.as_bytes(), 0) == value.len()
                    && value.len() >= 2
                    && value.as_bytes().first() == value.as_bytes().last();
                if literal && !rest.trim().is_empty() {
                    cmd = rest;
                    continue;
                }
                return value;
            }
        }
        let head = head.trim();
        // Moving to a folder, waiting or printing the time only prepares the
        // step that follows; the step itself is what the reader wants named.
        if is_preparation(head) {
            if let Some((_, next)) = head.split_once("&&") {
                if !next.trim().is_empty() {
                    cmd = &cmd[cmd.find("&&").unwrap_or(0) + 2..];
                    continue;
                }
            } else if !rest.trim().is_empty() {
                cmd = rest;
                continue;
            }
        }
        return head;
    }
    ""
}

/// Where `cat`, `echo` or `printf` sends its text when that is a file: the
/// step then writes, whatever the program is usually for.
fn written_file(command: &str) -> Option<&str> {
    let program = command.split_whitespace().next()?;
    if !matches!(program, "cat" | "echo" | "printf") {
        return None;
    }
    let bytes = command.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\'' | b'"' => {
                at = quote_end(bytes, at);
                continue;
            }
            b'|' | b'&' => return None,
            // `2>` is the error stream and `>&` another stream, not a file.
            b'>' if !bytes[at - 1].is_ascii_digit() => {
                let rest = command[at..].trim_start_matches('>').trim_start();
                let end = match rest.as_bytes().first()? {
                    b'&' => return None,
                    b'\'' | b'"' => quote_end(rest.as_bytes(), 0),
                    _ => rest.find(char::is_whitespace).unwrap_or(rest.len()),
                };
                let file = &rest[..end];
                return (file != "/dev/null").then_some(file);
            }
            _ => {}
        }
        at += 1;
    }
    None
}

fn is_preparation(head: &str) -> bool {
    let word = head
        .split(|c: char| c.is_whitespace() || c == '&')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        word.as_str(),
        "cd" | "set-location" | "get-location" | "get-date" | "start-sleep" | "sleep" | "add-type"
    ) || word.starts_with("[console]::")
}

// Name a command by its program alone. Every label is fixed text, so no
// argument, host, path or variable can reach the transcript from here.
fn program_action(command: &str) -> Option<(&'static str, &'static str)> {
    let command = command.trim_start_matches(['&', '(', '@', ' ']);
    let end = match command.as_bytes().first()? {
        b'\'' | b'"' => quote_end(command.as_bytes(), 0),
        _ => command
            .find(|c: char| c.is_whitespace() || matches!(c, ';' | '|' | '&' | ')'))
            .unwrap_or(command.len()),
    };
    let program = command[..end]
        .trim_matches(['\'', '"'])
        .rsplit(['\\', '/'])
        .next()?
        .to_ascii_lowercase();
    let program = [".exe", ".cmd", ".bat"]
        .iter()
        .find_map(|ext| program.strip_suffix(ext))
        .unwrap_or(&program);
    if program == "git" {
        let mut words = command[end..].split_whitespace();
        let mut verb = words.next()?;
        while matches!(verb, "-c" | "-C") {
            words.next()?;
            verb = words.next()?;
        }
        return Some(match verb {
            "status" => ("read", "Xem trạng thái Git"),
            "diff" => ("read", "Xem thay đổi Git"),
            "log" => ("read", "Xem lịch sử Git"),
            "show" => ("read", "Xem commit Git"),
            "branch" | "rev-parse" | "ls-remote" | "ls-files" | "remote" => {
                ("read", "Xem thông tin Git")
            }
            "add" => ("shell", "Chọn tệp để commit"),
            "commit" => ("shell", "Tạo commit Git"),
            "push" => ("shell", "Đẩy lên Git"),
            "fetch" | "pull" | "clone" => ("shell", "Tải về từ Git"),
            "merge" | "rebase" | "cherry-pick" => ("shell", "Gộp nhánh Git"),
            "worktree" => ("shell", "Quản lý worktree Git"),
            _ => ("shell", "Chạy Git"),
        });
    }
    Some(match program {
        "python" | "python3" | "py" => ("code", "Chạy Python"),
        "node" => ("code", "Chạy Node.js"),
        "pwsh" | "powershell" => ("shell", "Chạy PowerShell"),
        "npm" | "npx" | "pnpm" | "yarn" => ("shell", "Chạy npm"),
        "dotnet" => ("build", "Chạy .NET"),
        "cargo" => ("build", "Chạy Cargo"),
        "unity" => ("build", "Chạy Unity"),
        "adb" => ("shell", "Điều khiển thiết bị Android"),
        "ssh" => ("shell", "Chạy lệnh qua SSH"),
        "scp" | "sftp" => ("shell", "Chép tệp qua SSH"),
        "gh" => ("shell", "Thao tác GitHub"),
        "gcloud" => ("shell", "Thao tác Google Cloud"),
        "firebase" => ("shell", "Thao tác Firebase"),
        "curl" | "invoke-restmethod" | "invoke-webrequest" => ("web", "Gọi địa chỉ mạng"),
        "select-string" | "grep" | "findstr" => ("find", "Tìm trong tệp"),
        "find" | "where.exe" | "get-command" => ("find", "Tìm tệp và chương trình"),
        "get-content" | "sed" | "head" | "tail" => ("read", "Đọc tệp"),
        "get-item" | "test-path" | "resolve-path" | "stat" => ("read", "Kiểm tra tệp"),
        "get-ciminstance" | "get-counter" | "get-psdrive" => ("read", "Xem thông tin hệ thống"),
        "get-nettcpconnection" | "tailscale" | "test-netconnection" => ("read", "Kiểm tra mạng"),
        "new-item" | "mkdir" => ("shell", "Tạo tệp hoặc thư mục"),
        "copy-item" | "cp" => ("shell", "Sao chép tệp"),
        "move-item" | "rename-item" | "mv" => ("shell", "Di chuyển tệp"),
        "remove-item" | "rm" => ("shell", "Xoá tệp"),
        "set-content" | "out-file" | "add-content" => ("shell", "Ghi tệp"),
        "start-process" => ("shell", "Mở chương trình"),
        "stop-process" | "taskkill" => ("shell", "Dừng tiến trình"),
        "wait-process" => ("shell", "Đợi tiến trình"),
        _ => return None,
    })
}

fn file_token(mut args: &str, search: bool) -> Option<&str> {
    let mut pattern = search;
    while !args.trim_start().is_empty() {
        args = args.trim_start();
        let end = match args.as_bytes()[0] {
            b'\'' | b'"' => quote_end(args.as_bytes(), 0),
            _ => args
                .find(|c: char| c.is_whitespace() || matches!(c, ';' | '|' | ',' | '&'))
                .unwrap_or(args.len()),
        };
        if end == 0 {
            return None;
        }
        let token = &args[..end];
        args = &args[end..];
        if token.starts_with('-') {
            if (search
                && matches!(
                    token,
                    "-n" | "-i"
                        | "-ni"
                        | "-in"
                        | "--hidden"
                        | "--line-number"
                        | "--fixed-strings"
                        | "-F"
                ))
                || (!search
                    && matches!(
                        token.to_ascii_lowercase().as_str(),
                        "-path" | "-literalpath" | "-raw"
                    ))
            {
                continue;
            }
            return None;
        }
        if pattern {
            pattern = false;
            continue;
        }
        return Some(token);
    }
    None
}

fn file_operand(args: &str, search: bool) -> Option<String> {
    basename(file_token(args, search)?)
}

fn read_file_category(args: &str) -> Option<&'static str> {
    let token = file_token(args, false)?.trim_matches(['\'', '"']);
    match token.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "log" => Some("Đọc nhật ký"),
        "json" | "jsonl" => Some("Đọc dữ liệu JSON"),
        "rs" => Some("Đọc mã Rust"),
        _ => None,
    }
}

fn tail_summary(command: &str) -> Option<String> {
    let mut words = command.split_whitespace();
    while let Some(word) = words.next() {
        let side = match word.to_ascii_lowercase().as_str() {
            "-tail" | "-last" => "cuối",
            "-totalcount" | "-first" | "-head" => "đầu",
            _ => continue,
        };
        let lines = words.next()?.parse::<u32>().ok()?;
        return Some(format!("{lines} dòng {side}"));
    }
    None
}

fn safe_subject(value: &str) -> Option<String> {
    let value = value.trim_matches(['\'', '"', ' ']);
    if value.is_empty()
        || value.chars().count() > 80
        || value.split_whitespace().any(|word| {
            word.len() >= 32
                && word.bytes().any(|b| b.is_ascii_digit())
                && word.bytes().any(|b| b.is_ascii_alphabetic())
        })
        || value.contains(['\\', '/', ':', ';', '|', '&', '=', '`', '$', '\n', '\r'])
    {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    if [
        "password",
        "secret",
        "token",
        "credential",
        "api_key",
        "pairing",
        "bearer",
    ]
    .iter()
    .any(|word| lower.contains(word))
    {
        return None;
    }
    value
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
        .then(|| value.into())
}

fn command_subject(command: &str) -> Option<String> {
    let tokens = command.split_whitespace().collect::<Vec<_>>();
    for pair in tokens.windows(2) {
        if matches!(
            pair[0],
            "--bin" | "--package" | "-p" | "--test" | "--example"
        ) {
            return safe_subject(pair[1]);
        }
    }
    if matches!(
        tokens.first().map(|s| s.to_ascii_lowercase()).as_deref(),
        Some("python" | "python3" | "python.exe" | "node" | "node.exe" | "pwsh" | "powershell")
    ) {
        return tokens
            .iter()
            .skip(1)
            .filter(|v| !v.starts_with('-'))
            .find_map(|v| basename(v));
    }
    None
}

// The script following -c / -e can look like a filename or another command.
// Describe the interpreter without looking inside its payload or later flags.
fn inline_script(command: &str) -> Option<(&'static str, &'static str)> {
    let mut words = command.split_whitespace();
    let program = words.next()?.to_ascii_lowercase();
    for flag in words {
        match program.as_str() {
            "python" | "python3" | "python.exe" | "python3.exe" => match flag {
                "-c" => return Some(("code", "Chạy mã Python")),
                "-B" | "-u" | "-I" | "-E" | "-s" | "-S" | "-O" | "-OO" => continue,
                _ => return None,
            },
            "node" | "node.exe" => match flag {
                "-e" | "--eval" | "-p" | "--print" => return Some(("code", "Chạy mã JavaScript")),
                "--no-warnings" | "--experimental-modules" => continue,
                _ => return None,
            },
            "pwsh" | "pwsh.exe" | "powershell" | "powershell.exe" => {
                match flag.to_ascii_lowercase().as_str() {
                    "-c" | "-command" | "-encodedcommand" | "-enc" => {
                        return Some(("shell", "Chạy mã PowerShell"));
                    }
                    "-noprofile" | "-nologo" | "-noninteractive" | "-nop" => continue,
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    None
}

fn here_pipeline(command: &str) -> Option<(&'static str, &'static str)> {
    let trimmed = command.trim_start();
    let marker = if trimmed.starts_with("@'\r\n") || trimmed.starts_with("@'\n") {
        "'@"
    } else if trimmed.starts_with("@\"\r\n") || trimmed.starts_with("@\"\n") {
        "\"@"
    } else {
        return None;
    };
    for line in trimmed.lines().skip(1) {
        if let Some(rest) = line.trim_start().strip_prefix(marker) {
            let pipe = rest.trim_start().strip_prefix('|')?.trim_start();
            let program = pipe.split_whitespace().next()?.to_ascii_lowercase();
            return match program.as_str() {
                "python" | "python3" | "python.exe" => Some(("code", "Chạy mã Python")),
                "node" | "node.exe" => Some(("code", "Chạy mã JavaScript")),
                "pwsh" | "powershell" | "powershell.exe" => Some(("shell", "Chạy mã PowerShell")),
                _ => None,
            };
        }
    }
    None
}

fn title(name: &str, args: &Value, raw: &str) -> (&'static str, String) {
    let (mut kind, base) = classification(name);
    let mut label = base.to_owned();
    let short_name = name
        .rsplit('.')
        .next()
        .unwrap_or(name)
        .rsplit("__")
        .next()
        .unwrap_or(name);
    match short_name {
        "exec_command" => {
            let command = command_start(args["cmd"].as_str().unwrap_or(""));
            if let Some((kind, label)) = inline_script(command) {
                return (kind, label.into());
            }
            if command.starts_with("@'") || command.starts_with("@\"") {
                return here_pipeline(command)
                    .map_or(("shell", "Chạy lệnh".into()), |(kind, title)| {
                        (kind, title.into())
                    });
            }
            if let Some(file) = written_file(command) {
                return (
                    "shell",
                    basename(file).map_or_else(|| "Ghi tệp".into(), |file| format!("Ghi · {file}")),
                );
            }
            let lower = command.to_ascii_lowercase();
            for (prefix, k, text) in [
                ("cargo test", "test", "Kiểm thử Rust"),
                ("cargo build", "build", "Build Rust"),
                ("cargo check", "build", "Kiểm tra Rust"),
                ("cargo fmt", "code", "Định dạng Rust"),
                ("git status", "read", "Xem trạng thái Git"),
                ("git diff", "read", "Xem thay đổi Git"),
                ("git log", "read", "Xem lịch sử Git"),
                ("get-process", "read", "Kiểm tra tiến trình"),
                ("get-date", "wait", "Xem giờ hiện tại"),
                ("adb devices", "read", "Kiểm tra thiết bị Android"),
                ("pytest", "test", "Kiểm thử Python"),
            ] {
                if lower
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
                {
                    return (
                        k,
                        command_subject(command)
                            .map_or_else(|| text.into(), |subject| format!("{text} · {subject}")),
                    );
                }
            }
            for (prefix, k, text) in [
                ("get-content ", "read", "Đọc"),
                ("get-filehash ", "read", "Kiểm tra mã băm"),
                ("cat ", "read", "Đọc"),
                ("rg ", "find", "Tìm trong"),
                ("get-childitem ", "read", "Liệt kê"),
                ("ls ", "read", "Liệt kê"),
            ] {
                if lower.starts_with(prefix) {
                    kind = k;
                    label = if let Some(file) = file_operand(&command[prefix.len()..], k == "find")
                    {
                        format!("{text} · {file}")
                    } else if text == "Đọc" {
                        let category =
                            read_file_category(&command[prefix.len()..]).unwrap_or("Đọc tệp");
                        tail_summary(command).map_or_else(
                            || category.into(),
                            |range| format!("{category} · {range}"),
                        )
                    } else {
                        format!("{text} tệp")
                    };
                    break;
                }
            }
            if kind == "shell"
                && let Some(subject) = command_subject(command)
            {
                label = format!("Chạy · {subject}");
            } else if kind == "shell"
                && let Some((k, text)) = program_action(command)
            {
                kind = k;
                label = text.into();
            }
        }
        "send_message" | "followup_task" => {
            label = match args["target"].as_str() {
                Some("/root") => "Gửi tin cho phiên chính",
                _ if short_name == "followup_task" => "Giao việc tiếp cho agent",
                _ => "Gửi tin cho agent",
            }
            .into();
        }
        "send_message_to_thread" => label = "Gửi tin sang phiên khác".into(),
        "apply_patch" => {
            let files = raw
                .lines()
                .filter_map(|line| {
                    line.strip_prefix("*** Update File: ")
                        .or_else(|| line.strip_prefix("*** Add File: "))
                        .or_else(|| line.strip_prefix("*** Delete File: "))
                })
                .collect::<Vec<_>>();
            if let Some(file) = files.first().and_then(|p| basename(p)) {
                label = format!("Sửa · {file}");
                if files.len() > 1 {
                    label.push_str(&format!(" (+{})", files.len() - 1));
                }
            }
        }
        "view_image" => {
            if let Some(file) = args["path"].as_str().and_then(basename) {
                label = format!("Xem ảnh · {file}");
            }
        }
        "take_screenshot" => return ("image", "Chụp màn hình".into()),
        "stored_helper" => return ("code", "Chạy tác vụ đã chuẩn bị".into()),
        "stored_python" => return ("code", "Chạy mã Python".into()),
        "write_stdin" => {
            if let Some(id) = args["session_id"].as_u64() {
                label = format!("Chờ phiên {id}");
            }
        }
        "sleep" => {
            if let Some(seconds) = finite(args["duration_ms"].as_f64())
                .map(|v| v / 1000.)
                .or_else(|| finite(args["seconds"].as_f64()))
            {
                label = format!("Tạm chờ {seconds} giây");
            }
        }
        _ => {
            if base == "Dùng công cụ"
                && short_name.len() <= 64
                && short_name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                label = format!("Công cụ · {short_name}");
            }
        }
    }
    if label == base
        && let Some(subject) = args["title"].as_str().and_then(safe_subject)
    {
        label = format!("{base} · {subject}");
    }
    (kind, label)
}

fn classification(name: &str) -> (&'static str, &'static str) {
    if name.starts_with("mcp__claude-in-chrome__") || name.starts_with("mcp__Claude_Browser__") {
        return ("web", "Thao tác trình duyệt");
    }
    if name.starts_with("mcp__computer-use__") {
        return ("tool", "Thao tác máy tính");
    }
    let name = name
        .rsplit('.')
        .next()
        .unwrap_or(name)
        .rsplit("__")
        .next()
        .unwrap_or(name);
    match name {
        "sleep" => ("sleep", "Tạm chờ"),
        "wait" | "wait_agent" | "write_stdin" => ("wait", "Chờ kết quả"),
        "curr_time" => ("wait", "Xem giờ hiện tại"),
        "exec_command" => ("shell", "Chạy lệnh"),
        "apply_patch" => ("patch", "Sửa tệp"),
        "view_image" => ("image", "Xem ảnh"),
        "take_screenshot" => ("image", "Chụp màn hình"),
        "stored_helper" => ("code", "Chạy tác vụ đã chuẩn bị"),
        "stored_python" => ("code", "Chạy mã Python"),
        "run" | "web_search" | "web_search_call" => ("web", "Tra cứu trên web"),
        "spawn_agent" => ("agent", "Tạo agent"),
        "list_agents" => ("agents", "Xem danh sách agent"),
        "interrupt_agent" => ("agent", "Dừng agent"),
        "send_message" | "send_message_to_thread" | "followup_task" => ("peer", "Gửi tin nhắn"),
        "request_user_input_async" => ("question", "Hỏi người dùng"),
        "send_message_to_user_async" => ("question", "Báo cho người dùng"),
        "get_goal" => ("goal", "Xem mục tiêu"),
        "update_goal" | "update_up_next" => ("goal", "Cập nhật tiến độ"),
        "update_plan" | "TodoWrite" => ("goal", "Cập nhật kế hoạch"),
        "SendUserFile" => ("peer", "Gửi tệp cho người dùng"),
        "read_thread" => ("read", "Đọc hội thoại"),
        "list_threads" => ("find", "Tìm hội thoại"),
        "send_to_claude" => ("peer", "Nhắn sang Claude"),
        "send_to_codex" => ("peer", "Nhắn sang Codex"),
        "list_received" => ("peer", "Xem tin đã nhận"),
        "list_deliveries" => ("peer", "Xem tin đã gửi"),
        "list_claude_sessions" => ("find", "Tìm phiên Claude"),
        "list_codex_threads" => ("find", "Tìm phiên Codex"),
        "exec" | "js" => ("code", "Chạy mã"),
        "ToolSearch" => ("find", "Nạp công cụ"),
        "Grep" => ("find", "Tìm trong tệp"),
        "Glob" => ("find", "Tìm tệp"),
        "Skill" => ("read", "Đọc hướng dẫn"),
        "Monitor" | "TaskOutput" | "BashOutput" => ("wait", "Theo dõi tác vụ nền"),
        "TaskStop" | "KillShell" => ("shell", "Dừng tác vụ nền"),
        "CronCreate" | "ScheduleWakeup" => ("wait", "Đặt hẹn giờ"),
        "CronList" => ("wait", "Xem hẹn giờ"),
        "CronDelete" => ("wait", "Xoá hẹn giờ"),
        "ExitPlanMode" => ("goal", "Trình kế hoạch"),
        "PushNotification" => ("peer", "Báo cho người dùng"),
        "ReadNotifications" => ("read", "Đọc thông báo"),
        "ListAgents" => ("agents", "Xem danh sách agent"),
        "list_sessions" | "search_session_transcripts" => ("find", "Tìm phiên"),
        "get_session" | "list_events" => ("read", "Xem phiên khác"),
        "get_usage" => ("read", "Xem hạn mức"),
        "set_remote_control" => ("tool", "Đổi điều khiển từ xa"),
        "wrap_up" => ("goal", "Tổng kết lượt"),
        "mark_chapter" => ("goal", "Đánh dấu chương"),
        "read_terminal" => ("read", "Đọc terminal"),
        "run_in_terminal" => ("shell", "Chạy trong terminal"),
        _ => ("tool", "Dùng công cụ"),
    }
}

// Only fixed verb names and numeric line bounds can leave the host. Do not
// echo paths, query text, variables, credentials or arbitrary pipeline stages.
fn shell_summary(command: &str) -> String {
    let cmd = command_start(command);
    let first = cmd.split(['&', '|']).next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let verb = match parts.next().unwrap_or("").to_ascii_lowercase().as_str() {
        "get-content" => "Get-Content",
        "get-filehash" => "Get-FileHash",
        "get-childitem" => "Get-ChildItem",
        "get-process" => "Get-Process",
        "cat" => "cat",
        "ls" => "ls",
        "rg" => "ripgrep",
        "pytest" => "pytest",
        "git" => match parts.next() {
            Some("diff") => "git diff",
            Some("log") => "git log",
            Some("status") => "git status",
            _ => return String::new(),
        },
        _ => return String::new(),
    };
    let mut detail = verb.to_owned();
    if verb == "Get-Content" {
        while let Some(arg) = parts.next() {
            let side = match arg.to_ascii_lowercase().as_str() {
                "-tail" | "-last" => "cuối",
                "-totalcount" | "-first" | "-head" => "đầu",
                _ => continue,
            };
            if let Some(n) = parts.next().and_then(|p| p.parse::<u32>().ok()) {
                detail.push_str(&format!(" · {n} dòng {side}"));
            }
            break;
        }
    }
    detail
}

fn safe_detail(method: &str, args: &Value, raw: &str) -> String {
    let method = method
        .rsplit('.')
        .next()
        .unwrap_or(method)
        .rsplit("__")
        .next()
        .unwrap_or(method);
    let detail = match method {
        "exec_command" => {
            let command = args["cmd"].as_str().unwrap_or("").trim();
            let simple = command.len() <= 256
                && command.chars().all(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(c, ' ' | '-' | '_' | '.' | '/' | '\\' | ':')
                });
            if simple
                && [
                    "cargo test",
                    "cargo build",
                    "cargo check",
                    "cargo fmt",
                    "rustfmt ",
                    "git status",
                    "git diff --stat",
                ]
                .iter()
                .any(|prefix| {
                    command.strip_prefix(prefix).is_some_and(|rest| {
                        rest.is_empty() || prefix.ends_with(' ') || rest.starts_with(' ')
                    })
                })
            {
                format!("Lệnh: {command}")
            } else {
                shell_summary(command)
            }
        }
        "apply_patch" => {
            let files = raw
                .lines()
                .filter_map(|line| {
                    line.strip_prefix("*** Update File: ")
                        .or_else(|| line.strip_prefix("*** Add File: "))
                        .or_else(|| line.strip_prefix("*** Delete File: "))
                })
                .map(|p| basename(p).unwrap_or_else(|| "tệp".into()))
                .collect::<Vec<_>>();
            if files.is_empty() {
                "Thay đổi mã nguồn".into()
            } else {
                format!("Tệp: {}", files.join(", "))
            }
        }
        "view_image" => args["path"].as_str().map_or_else(
            || "Mở ảnh".into(),
            |p| format!("Ảnh: {}", basename(p).unwrap_or_else(|| "tệp ảnh".into())),
        ),
        "write_stdin" => args["session_id"]
            .as_u64()
            .map_or_else(|| "Đọc tiến trình".into(), |id| format!("Tiến trình: {id}")),
        "send_message" | "followup_task" | "send_message_to_thread" => title(method, args, raw).1,
        "request_user_input_async" => args["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|q| {
                let text = q["title"].as_str()?;
                let choices = q["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|opt| opt.as_str())
                    .collect::<Vec<_>>()
                    .join(" · ");
                Some(if choices.is_empty() {
                    text.into()
                } else {
                    format!("{text}\n{choices}")
                })
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
        "send_message_to_user_async" => args["message"].as_str().unwrap_or("").to_owned(),
        "sleep" => "Tạm chờ theo thời lượng yêu cầu".into(),
        "take_screenshot" => "Chụp ảnh để kiểm tra giao diện".into(),
        "stored_helper" => "Thực hiện tác vụ đã chuẩn bị; không hiển thị mã hay tham số".into(),
        "stored_python" => "Chạy mã Python đã chuẩn bị; không hiển thị mã hay tham số".into(),
        _ => classification(method).1.to_owned(),
    };
    let lower = detail.to_ascii_lowercase();
    if [
        "password",
        "secret",
        "token",
        "authorization",
        "api_key",
        "private_key",
        "private-key",
        "api-key",
        "credential",
        "pairing",
        "bearer",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        || detail
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
            .any(|word| {
                word.len() >= 32
                    && word.bytes().any(|b| b.is_ascii_alphabetic())
                    && word.bytes().any(|b| b.is_ascii_digit())
            })
    {
        return "Chi tiết đã được ẩn để bảo vệ bí mật".into();
    }
    detail.chars().take(600).collect()
}

impl Action {
    fn row(&self, result: Option<&Outcome>, update: bool) -> Row {
        let status = result.map_or("running", |r| r.status);
        let cut = self.ended && status == "running";
        let status = if cut { "unknown" } else { status };
        let elapsed = result.and_then(|r| {
            r.seconds
                .or_else(|| finite(Some((r.at? - self.at?) as f64 / 1000.)))
        });
        // The requested sleep duration is in the title. Early wakes must
        // contribute only the measured elapsed time to the group total.
        let seconds = elapsed;
        let mut detail = self.detail.clone();
        let mut title = self.title.clone();
        let mut kind = self.kind;
        if let Some(result) = result {
            let mut facts = Vec::new();
            if result.image_count > 0 && matches!(self.kind, "code" | "shell" | "image") {
                let images = format!("Đã nhận {} ảnh", result.image_count);
                if matches!(
                    self.title.as_str(),
                    "Chạy tác vụ đã chuẩn bị" | "Chạy lệnh" | "Chạy mã"
                ) {
                    title = images;
                    kind = "image";
                } else {
                    facts.push(images);
                }
            }
            if matches!(
                self.kind,
                "shell" | "read" | "find" | "test" | "build" | "code"
            ) {
                if let Some((lines, bytes)) = result.output_size.filter(|(_, bytes)| *bytes > 0) {
                    facts.push(format!("Đã nhận {lines} dòng ({bytes} byte)"));
                }
                if let Some(code) = result.exit_code {
                    facts.push(format!("Mã thoát {code}"));
                }
            }
            if status == "failed" && result.exit_code.is_none_or(|c| c == 0) {
                facts.push("Công cụ báo lỗi".into());
            }
            if !facts.is_empty() {
                if !detail.is_empty() && detail != self.title {
                    detail.push('\n');
                } else {
                    detail.clear();
                }
                detail.push_str(&facts.join(" · "));
            }
        }
        if cut {
            if !detail.is_empty() {
                detail.push('\n');
            }
            detail.push_str("Lượt dừng trước khi có kết quả");
        }
        let mut label = json!({"id":self.id,"kind":kind,"method":self.method,"seconds":seconds,"status":status,"detail":detail});
        if let Some(result) = result.filter(|result| {
            status == "failed" && !result.failure.is_empty() && matches!(self.kind, "tool" | "mcp")
        }) {
            label["failure"] = json!(result.failure);
        }
        if !self.brief.is_empty() {
            label["brief"] = json!(self.brief);
        }
        if let Some(at) = self.call {
            label["call_pos"] = json!(at);
            label["outs"] = json!(self.outs);
        }
        if let Some((at, count)) = result.and_then(|r| r.pictures) {
            label["image_pos"] = json!(at);
            label["images"] = json!(count);
        }
        (
            "Codex".into(),
            title,
            if update { "action_update" } else { "action" }.into(),
            label.to_string(),
        )
    }
}

impl Actions {
    pub(super) fn for_thread(thread: &str) -> Self {
        let mut value = Self::default();
        value.communications.current = thread.into();
        value
    }
    /// Conservative retained allocation estimate for bounded remote caches.
    pub(super) fn cache_bytes(&self) -> usize {
        self.communications.cache_bytes()
            + self.receipts.bytes()
            + self.notices.bytes()
            + self
                .helpers
                .capacity()
                .saturating_mul(std::mem::size_of::<(String, &'static str)>() + 32)
            + self.helpers.keys().map(String::capacity).sum::<usize>()
            + self
                .helper_commands
                .capacity()
                .saturating_mul(std::mem::size_of::<(String, (&'static str, String))>() + 32)
            + self
                .helper_commands
                .iter()
                .map(|(name, (_, title))| name.capacity() + title.capacity())
                .sum::<usize>()
            + self
                .web_searches
                .capacity()
                .saturating_mul(std::mem::size_of::<(String, (Action, Outcome))>() + 32)
            + self
                .web_searches
                .iter()
                .map(|(id, (action, _))| {
                    id.capacity()
                        + action.id.capacity()
                        + action.method.capacity()
                        + action.title.capacity()
                        + action.detail.capacity()
                })
                .sum::<usize>()
            + self
                .calls
                .capacity()
                .saturating_mul(std::mem::size_of::<(String, Action)>() + 32)
            + self
                .results
                .capacity()
                .saturating_mul(std::mem::size_of::<(String, Outcome)>() + 32)
            + self
                .calls
                .iter()
                .map(|(key, row)| {
                    key.capacity()
                        + row.id.capacity()
                        + row.method.capacity()
                        + row.title.capacity()
                        + row.detail.capacity()
                        + row.notice.as_ref().map_or(0, |r| {
                            std::mem::size_of::<Row>()
                                + r.0.capacity()
                                + r.1.capacity()
                                + r.2.capacity()
                                + r.3.capacity()
                        })
                })
                .sum::<usize>()
            + self.results.keys().map(String::capacity).sum::<usize>()
            + self
                .mcp
                .capacity()
                .saturating_mul(std::mem::size_of::<(String, &'static str)>() + 32)
            + self.mcp.keys().map(String::capacity).sum::<usize>()
            + self
                .calls
                .values()
                .map(|row| row.job.as_ref().map_or(0, String::capacity))
                .sum::<usize>()
            + self
                .results
                .values()
                .map(|row| row.failure.capacity() + row.job.as_ref().map_or(0, String::capacity))
                .sum::<usize>()
            + self
                .finished
                .capacity()
                .saturating_mul(std::mem::size_of::<(String, (Outcome, bool))>() + 32)
            + self.finished.keys().map(String::capacity).sum::<usize>()
            + self
                .finished
                .values()
                .map(|(row, _)| row.failure.capacity())
                .sum::<usize>()
            + self
                .jobs
                .capacity()
                .saturating_mul(std::mem::size_of::<(String, Vec<Action>)>() + 32)
            + self
                .jobs
                .iter()
                .map(|(id, rows)| {
                    id.capacity()
                        + rows.capacity() * std::mem::size_of::<Action>()
                        + rows
                            .iter()
                            .map(|r| {
                                r.id.capacity()
                                    + r.title.capacity()
                                    + r.method.capacity()
                                    + r.detail.capacity()
                                    + r.job.as_ref().map_or(0, String::capacity)
                            })
                            .sum::<usize>()
                })
                .sum::<usize>()
    }

    fn settle(result: &mut Outcome, status: &'static str) {
        if result.status == "unknown" || status == "failed" {
            result.status = status;
        }
    }

    fn update(action: &Action, result: &Outcome, rows: &mut Vec<Row>) {
        Self::show(action, Some(result), rows);
    }

    fn show(action: &Action, result: Option<&Outcome>, rows: &mut Vec<Row>) {
        if let Some(row) = rows.iter_mut().rev().find(|row| {
            matches!(row.2.as_str(), "action" | "action_update")
                && serde_json::from_str::<Value>(&row.3)
                    .ok()
                    .is_some_and(|v| v["id"] == action.id)
        }) {
            *row = action.row(result, row.2 == "action_update");
        } else {
            rows.push(action.row(result, true));
        }
    }

    fn ended(&self, at: Option<i64>) -> bool {
        at.zip(self.edge).is_some_and(|(at, edge)| at < edge)
    }

    /// A turn started or ended. Whatever it left unanswered has stopped. A
    /// result that still arrives is matched as usual and replaces this state.
    pub(super) fn edge(&self) -> Option<i64> {
        self.edge
    }
    pub(super) fn turn_edge(&mut self, record: &Value, rows: &mut Vec<Row>) {
        let Some(at) = timestamp(record) else {
            return;
        };
        self.edge = self.edge.max(Some(at));
        let mut left: Vec<&mut Action> = self
            .calls
            .values_mut()
            .chain(self.jobs.values_mut().flatten())
            .chain(
                self.web_searches
                    .values_mut()
                    .filter(|(_, result)| result.status == "running")
                    .map(|(action, _)| action),
            )
            .filter(|action| !action.ended && action.at.is_some_and(|started| started < at))
            .collect();
        left.sort_by_key(|action| action.at);
        for action in left {
            action.ended = true;
            if action.notice.take().is_some() {
                // No delivery was confirmed. The pending call had no visible row.
                rows.push(action.row(None, false));
            } else {
                Self::show(action, None, rows);
            }
        }
    }

    pub(super) fn end_page(&mut self) {
        self.finished.retain(|_, (_, origin_seen)| !*origin_seen);
        self.notices.end_page();
    }

    fn resolve(&mut self, mut action: Action, result: Outcome, rows: &mut Vec<Row>) {
        action.answered(&result);
        if let Some(notice) = action.notice.take() {
            if result.accepted {
                self.notices.show(&action.id, *notice, rows, true);
            } else {
                // Rejected and indeterminate calls remain inspectable as tools.
                rows.push(action.row(Some(&result), false));
            }
            return;
        }
        let Some(job) = result.job.clone().or_else(|| action.job.clone()) else {
            Self::update(&action, &result, rows);
            return;
        };
        if result.status == "running" {
            // Never use a past completion for a later reuse of a session id.
            if let Some((end, origin_seen)) = self.finished.get_mut(&job)
                && end
                    .at
                    .zip(result.at)
                    .is_some_and(|(done, started)| done >= started)
            {
                action.answered(end);
                Self::update(&action, end, rows);
                // Inside this older page we still read forward, so more
                // intermediate polls may follow the original call.
                *origin_seen |= action.job.is_none();
                return;
            }
            Self::update(&action, &result, rows);
            let waiting = self.jobs.entry(job).or_default();
            // What a poll prints belongs to the command it watches.
            for earlier in waiting.iter_mut().filter(|row| row.job.is_none()) {
                earlier.answered(&result);
            }
            waiting.push(action);
            return;
        }
        Self::update(&action, &result, rows);
        if !result.terminal_job {
            return;
        }
        // An elapsed time returned by the poll describes the poll itself.
        let finished = Outcome {
            seconds: None,
            ..result
        };
        let mut origin_seen = false;
        if let Some(pending) = self.jobs.remove(&job) {
            for mut earlier in pending {
                if finished
                    .at
                    .zip(earlier.at)
                    .is_some_and(|(end, start)| end < start)
                {
                    self.jobs.entry(job.clone()).or_default().push(earlier);
                    continue;
                }
                origin_seen |= earlier.job.is_none();
                earlier.answered(&finished);
                Self::update(&earlier, &finished, rows);
            }
        }
        if !origin_seen && finished.at.is_some() {
            self.finished.insert(job, (finished, false));
        }
    }

    /// Returns true for recognized tool records, even orphaned outputs.
    pub(super) fn process(&mut self, record: &Value, rows: &mut Vec<Row>) -> bool {
        // Another app's messages went to its own chats, not to one shown here.
        let imported = record["payload"]["imported"] == true;
        if !imported
            && let Some((id, row)) =
                user_notices::delivered(record, &self.communications.current, self.source)
        {
            // A reverse page can expose the event or its receipt before the call.
            self.calls.remove(id);
            self.results.remove(id);
            self.notices.show(id, row, rows, false);
            return true;
        }
        let (handled, messages) = if imported {
            (false, vec![])
        } else {
            self.communications.process_in_block(record, rows)
        };
        if handled || !messages.is_empty() {
            // A sender can report one or more receipts and also do other work.
            // Collapse only the matching command, never a failure or an adjacent
            // action. A call on another page still needs its terminal update.
            let p = &record["payload"];
            if handled
                && messages
                    .iter()
                    .any(|(m, _)| m.message_type == "claudex_stdout")
                && matches!(
                    p["type"].as_str(),
                    Some("function_call_output" | "custom_tool_call_output")
                )
                && let Some(id) = p["call_id"].as_str()
                && self.calls.contains_key(id)
                && let Some(index) = rows.iter().rposition(|row| {
                    row.2 == "action"
                        && serde_json::from_str::<Value>(&row.3)
                            .ok()
                            .is_some_and(|meta| meta["id"] == id)
                })
            {
                rows.remove(index);
                self.calls.remove(id);
            }
            let mixed = !handled
                || match p["type"].as_str() {
                    Some("function_call" | "custom_tool_call") => {
                        steps(p).iter().any(|step| step.0 != "message")
                    }
                    Some("function_call_output" | "custom_tool_call_output") => p["call_id"]
                        .as_str()
                        .is_some_and(|id| self.calls.contains_key(id)),
                    _ => false,
                };
            for (message, update) in messages {
                let mut metadata = message.metadata();
                super::communications::resolve_origin(
                    &mut metadata,
                    &message.body,
                    &self.communications.current,
                );
                super::communications::resolve_metadata(
                    &mut metadata,
                    &self.communications.current,
                );
                metadata["at"] = record["timestamp"].clone();
                let mut row = (
                    message.author().into(),
                    message.body,
                    if update {
                        "communication_update"
                    } else {
                        "communication"
                    }
                    .into(),
                    metadata.to_string(),
                );
                if message.message_type == "send_to_claude"
                    && matches!(message.status, "unacknowledged" | "queued")
                {
                    let result = &record["payload"]["item"]["result"]["structuredContent"];
                    let id = result["delivery"]["message_id"]
                        .as_str()
                        .or_else(|| result["outcome"]["record"]["message_id"].as_str());
                    if let Some(id) = id {
                        self.receipts.track(&mut row, id);
                    }
                }
                if update
                    && let Some(previous) = rows.iter_mut().rev().find(|row| {
                        matches!(row.2.as_str(), "communication" | "communication_update")
                            && serde_json::from_str::<Value>(&row.3)
                                .ok()
                                .is_some_and(|m| m["id"] == metadata["id"])
                    })
                {
                    let kind = previous.2.clone();
                    *previous = row;
                    previous.2 = kind;
                } else {
                    rows.push(row);
                }
            }
            if !mixed {
                return true;
            }
        }
        let p = &record["payload"];
        match p["type"].as_str() {
            Some("item_completed") if p["item"]["type"] == "McpToolCall" => {
                let item = &p["item"];
                let status = match item["status"].as_str() {
                    Some("completed") => "ok",
                    Some("failed") => "failed",
                    _ => return true,
                };
                if let Some(id) = item["id"].as_str().filter(|id| id.len() <= 256) {
                    if let Some(result) = self.results.get_mut(id) {
                        Self::settle(result, status);
                    } else {
                        if self.mcp.len() >= 512 {
                            self.mcp.clear();
                        }
                        self.mcp.insert(id.into(), status);
                    }
                }
                true
            }
            Some("web_search_call") => {
                let Some(id) = p["id"]
                    .as_str()
                    .filter(|id| !id.is_empty() && id.len() <= 256)
                else {
                    return true;
                };
                let status = match p["status"].as_str() {
                    Some("completed") => "ok",
                    Some("failed" | "incomplete" | "cancelled" | "canceled") => "failed",
                    Some("in_progress" | "searching" | "queued") => "running",
                    _ => "unknown",
                };
                let result = Outcome {
                    status,
                    accepted: false,
                    failure: String::new(),
                    exit_code: None,
                    output_size: None,
                    image_count: 0,
                    pictures: None,
                    seconds: None,
                    at: timestamp(record),
                    job: None,
                    terminal_job: matches!(status, "ok" | "failed"),
                    place: None,
                };
                if let Some((action, previous)) = self.web_searches.get_mut(id) {
                    // Backwards pages and duplicate snapshots must never reopen
                    // an already terminal search or create another visible row.
                    if !previous.terminal_job
                        || result.terminal_job
                            && !previous
                                .at
                                .zip(result.at)
                                .is_some_and(|(old, next)| old > next)
                    {
                        *previous = result;
                    }
                    Self::update(action, previous, rows);
                } else {
                    let query = web_query(&p["action"]);
                    let action = Action {
                        id: id.into(),
                        method: "web_search_call".into(),
                        kind: "web",
                        title: "Tra cứu trên web".into(),
                        brief: query
                            .lines()
                            .next()
                            .unwrap_or("")
                            .chars()
                            .take(180)
                            .collect(),
                        detail: query,
                        call: None,
                        outs: Vec::new(),
                        notice: None,
                        at: result.at,
                        job: None,
                        ended: self.ended(result.at),
                    };
                    rows.push(action.row(Some(&result), false));
                    self.web_searches.insert(id.into(), (action, result));
                }
                true
            }
            Some("function_call" | "custom_tool_call") => {
                let Some(id) = p["call_id"]
                    .as_str()
                    .or_else(|| p["id"].as_str())
                    .filter(|id| !id.is_empty() && id.len() <= 256)
                else {
                    return true;
                };
                let raw = p["arguments"]
                    .as_str()
                    .or_else(|| p["input"].as_str())
                    .unwrap_or("");
                let parsed = serde_json::from_str::<Value>(raw).ok();
                let args = parsed.as_ref().unwrap_or(&p["arguments"]);
                let name = p["name"].as_str().unwrap_or("web_search_call");
                let notice = user_notices::pending(record, name, id, args, self.source);
                if notice.is_some() && self.notices.contains(id) {
                    return true;
                }
                let loaded = (classification(name).0 == "code")
                    .then(|| loaded_call(args["code"].as_str().unwrap_or(raw)))
                    .flatten();
                let script = args["code"].as_str().unwrap_or(raw);
                if classification(name).0 == "code" {
                    // A helper may be defined and called in the same record.
                    // Only preceding definitions may describe this invocation.
                    let before_call =
                        loaded.map_or(script, |(_, params)| &script[..script.len() - params.len()]);
                    helper_metadata(before_call, &mut self.helpers, &mut self.helper_commands);
                }
                let helper_method = loaded.and_then(|(alias, _)| self.helpers.get(alias).copied());
                let helper_command =
                    loaded.and_then(|(alias, _)| self.helper_commands.get(alias).cloned());
                if let Some((_, params)) = loaded {
                    // Later definitions affect subsequent records, not this call.
                    helper_metadata(params, &mut self.helpers, &mut self.helper_commands);
                }
                let nested = (classification(name).0 == "code" && loaded.is_none())
                    .then(|| main_method(args["code"].as_str().unwrap_or(raw)))
                    .flatten();
                let nested_args = nested.map(|(_, params)| {
                    let mut fields = serde_json::Map::new();
                    for key in [
                        "cmd",
                        "path",
                        "target",
                        "session_id",
                        "cell_id",
                        "duration_ms",
                        "seconds",
                        "title",
                    ] {
                        if let Some(value) = literal_arg(params, key) {
                            fields.insert(key.into(), value);
                        }
                    }
                    Value::Object(fields)
                });
                let loaded_args =
                    loaded.map(
                        |(alias, params)| match alias.rsplit('.').next().unwrap_or(alias) {
                            _ if helper_method == Some("forwarded_command") => {
                                json!({"cmd":first_string_argument(params)})
                            }
                            "run" | "shell" | "exec" | "sh" | "ps" => {
                                json!({"cmd":first_string_argument(params)})
                            }
                            "exec_command" => json!({"cmd":literal_arg(params,"cmd")}),
                            "view_image" => json!({"path":literal_arg(params,"path")}),
                            _ => Value::Null,
                        },
                    );
                let args = loaded_args
                    .as_ref()
                    .or(nested_args.as_ref())
                    .unwrap_or(args);
                let (method, raw) = if let Some((alias, params)) = loaded {
                    (
                        helper_method
                            .map(|m| {
                                if m == "forwarded_command" {
                                    "exec_command"
                                } else {
                                    m
                                }
                            })
                            .unwrap_or_else(|| match alias.rsplit('.').next().unwrap_or(alias) {
                                "run" | "shell" | "exec" | "exec_command" | "sh" | "ps" => {
                                    "exec_command"
                                }
                                "py" if first_string_argument(params).is_some() => "stored_python",
                                "snap" | "snapshot" | "screenshot" => "take_screenshot",
                                "view_image" => "view_image",
                                "wait" | "poll" | "write_stdin" => "wait",
                                _ => "stored_helper",
                            }),
                        "",
                    )
                } else {
                    nested.unwrap_or((name, raw))
                };
                // A tools.apply_patch("...") literal contains escaped line
                // breaks. Decode only the first literal, never evaluate JS.
                let patch = (method == "apply_patch" && nested.is_some())
                    .then(|| first_string_argument(raw))
                    .flatten();
                let raw = patch.as_ref().and_then(Value::as_str).unwrap_or(raw);
                let mut class = title(method, args, raw);
                if class.1 == "Chạy lệnh"
                    && let Some(summary) = helper_command
                {
                    class = summary;
                }
                // Code that wraps another call still carries its own title.
                if matches!(class.0, "code" | "tool" | "shell")
                    && !class.1.contains(" · ")
                    && let Some(subject) = parsed
                        .as_ref()
                        .and_then(|args| args["title"].as_str())
                        .and_then(safe_subject)
                {
                    class.1 = format!("{} · {subject}", class.1);
                }
                let detail = safe_detail(method, args, raw);
                if class.0 == "question" && !detail.is_empty() && !detail.starts_with("Tham số:")
                {
                    class.1 = detail
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .chars()
                        .take(110)
                        .collect();
                }
                let action = Action {
                    id: id.into(),
                    method: method
                        .rsplit('.')
                        .next()
                        .unwrap_or(method)
                        .rsplit("__")
                        .next()
                        .unwrap_or(method)
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .take(80)
                        .collect(),
                    kind: class.0,
                    title: class.1,
                    detail,
                    brief: brief(&steps(p)),
                    call: self.source,
                    outs: Vec::new(),
                    notice: notice.map(Box::new),
                    at: timestamp(record),
                    job: if class.0 == "wait" {
                        wait_target(args)
                    } else {
                        None
                    },
                    ended: imported || self.ended(timestamp(record)),
                };
                if action.notice.is_none() {
                    rows.push(action.row(None, false));
                }
                if let Some(result) = self.results.remove(id) {
                    self.resolve(action, result, rows);
                } else {
                    self.calls.insert(id.into(), action);
                }
                true
            }
            Some("function_call_output" | "custom_tool_call_output") => {
                let Some(id) = p["call_id"]
                    .as_str()
                    .filter(|id| !id.is_empty() && id.len() <= 256)
                else {
                    return true;
                };
                if self.notices.contains(id) {
                    return true;
                }
                let mut result = outcome(&p["output"], timestamp(record));
                let pictures = crate::transport::media_host::pictures(record).map_or(0, |blocks| {
                    blocks
                        .iter()
                        .filter_map(crate::transport::media_host::inline_url)
                        .count()
                });
                result.place = self.source;
                result.pictures = self.source.map(|at| (at, pictures)).filter(|(_, n)| *n > 0);
                if let Some(status) = self.mcp.remove(id) {
                    Self::settle(&mut result, status);
                }
                if let Some(action) = self.calls.remove(id) {
                    self.resolve(action, result, rows);
                } else {
                    self.results.insert(id.into(), result);
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_detail_beside_a_title_is_words_not_code() {
        let of = |text: &str| super::brief(&[("call", String::new(), text.to_owned())]);
        for nothing in ["{}", "{limit:10}", "limit: 10", "{a:true, b:[]}", ""] {
            assert_eq!(of(nothing), "", "{nothing}");
        }
        assert_eq!(
            of("{limit:10,query:'phiên, tên: Main'}"),
            "phiên, tên: Main"
        );
        assert_eq!(of("limit: 10\nquery: Main"), "Main");
    }
    use super::*;
    /// Rows without the folded line, which quotes the command on purpose.
    fn named(rows: &[Row]) -> String {
        let plain: Vec<_> = rows
            .iter()
            .map(|row| {
                let mut label: Value = serde_json::from_str(&row.3).unwrap_or_default();
                if let Some(label) = label.as_object_mut() {
                    label.remove("brief");
                }
                (&row.1, label.to_string())
            })
            .collect();
        format!("{plain:?}")
    }
    fn call(id: &str, name: &str, args: Value) -> Value {
        json!({"timestamp":"2026-12-19T01:00:00Z","payload":{"type":"function_call","call_id":id,"name":name,"arguments":args.to_string()}})
    }
    fn output(id: &str, value: Value) -> Value {
        json!({"timestamp":"2026-12-19T01:00:02Z","payload":{"type":"function_call_output","call_id":id,"output":value}})
    }

    #[test]
    fn async_notice_falls_back_to_direct_accepted_receipts_only() {
        for reverse in [false, true] {
            for (name, result, delivered) in [
                ("send_message_to_user_async", json!({"accepted":true}), true),
                (
                    "functions.send_message_to_user_async",
                    json!("{\"accepted\":true}"),
                    true,
                ),
                (
                    "send_message_to_user_async",
                    json!({"accepted":false}),
                    false,
                ),
                ("send_message_to_user_async", json!({"success":true}), false),
                (
                    "send_message_to_user_async",
                    json!({"accepted":true,"isError":true}),
                    false,
                ),
                (
                    "send_message_to_user_async",
                    json!({"output":{"accepted":true}}),
                    false,
                ),
                (
                    "other.send_message_to_user_async",
                    json!({"accepted":true}),
                    false,
                ),
                ("request_user_input_async", json!({"accepted":true}), false),
            ] {
                let mut state = Actions::default();
                let mut rows = vec![];
                let mut send = call("a", name, json!({"message":"Chào bạn"}));
                send["type"] = json!("response_item");
                let receipt = output("a", result);
                for record in if reverse {
                    [&receipt, &send]
                } else {
                    [&send, &receipt]
                } {
                    assert!(state.process(record, &mut rows));
                }
                assert_eq!(rows.len(), 1, "{name}, reverse={reverse}");
                if delivered {
                    assert_eq!(
                        (&*rows[0].0, &*rows[0].1, &*rows[0].2),
                        ("Codex", "Chào bạn", "")
                    );
                } else {
                    assert_eq!(rows[0].2, "action");
                }
                assert!(state.calls.is_empty() && state.results.is_empty());
            }
        }
    }

    #[test]
    fn async_notices_deduplicate_by_id_and_do_not_republish_other_agent_messages() {
        let mut state = Actions::for_thread("local");
        let mut rows = vec![];
        let mut record = json!({"type":"event_msg","payload":{"type":"item_completed",
            "thread_id":"local","item":{"type":"AgentMessage","id":"a","delivery":"async",
            "content":[{"type":"Text","text":"Tin giống nhau"}]}}});
        for (path, value) in [
            ("/payload/item/questions", json!([{"options":["Chọn"]}])),
            ("/payload/thread_id", json!("other")),
            ("/payload/item/delivery", Value::Null),
            ("/payload/item/phase", json!("analysis")),
            ("/payload/imported", json!(true)),
        ] {
            let mut other = record.clone();
            if let Some((parent, field)) = path.rsplit_once('/') {
                other.pointer_mut(parent).unwrap()[field] = value;
            }
            state.process(&other, &mut rows);
        }
        assert!(rows.is_empty());
        for id in ["a", "a", "b", "b"] {
            record["payload"]["item"]["id"] = json!(id);
            state.process(&record, &mut rows);
        }
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .all(|r| r.1 == "Tin giống nhau" && r.2.is_empty())
        );
    }
    #[test]
    fn async_questions_are_readable_once_in_every_call_event_receipt_order() {
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            for name in [
                "request_user_input_async",
                "functions.request_user_input_async",
            ] {
                let mut ask = call(
                    "q",
                    name,
                    json!({"questions":[
                        {"title":"Chọn cách kiểm tra?","options":["Một","Hai"]},
                        {"title":"Ghi chú thêm?"}
                    ]}),
                );
                ask["type"] = json!("response_item");
                let delivered = json!({"type":"event_msg","timestamp":"2026-12-19T01:00:01Z",
                    "payload":{"type":"item_completed","thread_id":"local","turn_id":"t",
                    "item":{"type":"AgentMessage","id":"q","delivery":"async",
                    "content":[{"type":"Text","text":"Câu hỏi đã gửi\n1. Một\n2. Hai"}],
                    "questions":[{"title":"Chọn cách kiểm tra?","options":["Một","Hai"]}]}}});
                let receipt = output("q", json!("{\"accepted\":true}"));
                let records = [ask, delivered, receipt];
                let mut state = Actions::for_thread("local");
                let mut rows = vec![];
                for index in order.into_iter().chain(order) {
                    state.process(&records[index], &mut rows);
                }
                assert_eq!(rows.len(), 1, "{order:?}, {name}");
                assert_eq!(
                    (&*rows[0].0, &*rows[0].1, &*rows[0].2),
                    ("Codex", "Câu hỏi đã gửi\n1. Một\n2. Hai", "")
                );
                assert_eq!(
                    serde_json::from_str::<Value>(&rows[0].3).unwrap()["message_id"],
                    "q"
                );
                assert!(state.calls.is_empty() && state.results.is_empty());
            }
        }
    }

    #[test]
    fn async_question_receipts_require_acceptance_and_valid_direct_questions() {
        for reverse in [false, true] {
            for (name, result, expected) in [
                ("request_user_input_async", json!({"accepted":true}), true),
                (
                    "functions.request_user_input_async",
                    json!({"accepted":true}),
                    true,
                ),
                ("request_user_input_async", json!({"accepted":false}), false),
                (
                    "request_user_input_async",
                    json!({"accepted":true,"isError":true}),
                    false,
                ),
                ("request_user_input_async", json!({"success":true}), false),
                (
                    "mcp__other__request_user_input_async",
                    json!({"accepted":true}),
                    false,
                ),
            ] {
                let mut ask = call(
                    "q",
                    name,
                    json!({"questions":[
                        {"title":"Chọn?","options":["Một","Hai"]},
                        {"title":"Ghi chú?"}
                    ]}),
                );
                ask["type"] = json!("response_item");
                let receipt = output("q", result);
                let mut state = Actions::default();
                let mut rows = vec![];
                for record in if reverse {
                    [&receipt, &ask]
                } else {
                    [&ask, &receipt]
                } {
                    state.process(record, &mut rows);
                }
                assert_eq!(rows.len(), 1);
                if expected {
                    assert_eq!(
                        (&*rows[0].0, &*rows[0].1, &*rows[0].2),
                        ("Codex", "Chọn?\n1. Một\n2. Hai\n\nGhi chú?", "")
                    );
                } else {
                    assert_eq!(rows[0].2, "action");
                }
            }
        }
    }

    fn web_search(id: &str, status: &str, at: &str) -> Value {
        json!({"type":"response_item","timestamp":at,"payload":{"type":"web_search_call","id":id,"status":status,"action":{"type":"search","query":"private query must not become a title"}}})
    }
    #[test]
    fn a_script_that_sends_and_works_shows_both() {
        let mut actions = Actions::for_thread("me");
        actions.source = Some(10);
        let mut rows = vec![];
        let script = r#"text(await tools.mcp__bridge_claude_codex__send_to_claude({session_id:"00000341-0000-4000-8000-000000000002",include_message:false,message:"Xong rồi"}));
text(await tools.exec_command({cmd:"git status --short"}));"#;
        let mut sent = json!({"type":"response_item","timestamp":"2026-12-19T01:00:00Z","payload":{"type":"custom_tool_call","call_id":"c","name":"exec","input":script}});
        actions.process(&sent, &mut rows);
        actions.source = Some(20);
        // The call's own event confirms the message instead of repeating it.
        let event = json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"McpToolCall","id":"exec-1","tool":"send_to_claude","status":"completed",
            "arguments":{"session_id":"00000341-0000-4000-8000-000000000002","message":"Xong rồi"},
            "result":{"content":[{"type":"text","text":"{\"delivery\":{\"message_id\":\"m\"}}"}]}}}});
        actions.process(&event, &mut rows);
        actions.source = Some(30);
        let done = json!({"type":"response_item","timestamp":"2026-12-19T01:00:02Z","payload":{"type":"custom_tool_call_output","call_id":"c","output":[{"type":"input_text","text":"Script completed\nWall time 0.1 seconds\nOutput:\n"},{"type":"input_text","text":"{\"exit_code\":0,\"output\":\"\"}"}]}});
        actions.process(&done, &mut rows);
        let kinds: Vec<_> = rows.iter().map(|row| row.2.as_str()).collect();
        assert_eq!(kinds, ["communication", "action"]);
        assert_eq!(rows[0].1, "Xong rồi");
        let message: Value = serde_json::from_str(&rows[0].3).unwrap();
        assert_eq!(message["status"], "submitted");
        assert_eq!(message["recipient"], "00000341-0000-4000-8000-000000000002");
        let action: Value = serde_json::from_str(&rows[1].3).unwrap();
        assert_eq!(action["brief"], "git status --short");
        assert_eq!(rows[1].1, "Xem trạng thái Git");
        assert_eq!(
            (&action["call_pos"], &action["outs"], &action["status"]),
            (&json!(10), &json!([30]), &json!("ok"))
        );
        // Only a message: no second row for the tool that carried it.
        sent["payload"]["input"] = json!(script.lines().next().unwrap());
        let mut rows = vec![];
        Actions::for_thread("me").process(&sent, &mut rows);
        assert_eq!(rows.len(), 1);
    }
    #[test]
    fn steps_read_literals_and_show_the_script_otherwise() {
        let exec = |script: &str| steps(&json!({"name":"exec","input":script}));
        let kinds = |rows: Vec<(&'static str, String, String)>| {
            rows.into_iter().map(|r| (r.0, r.2)).collect::<Vec<_>>()
        };
        assert_eq!(
            kinds(exec(
                r#"await Promise.all([tools.view_image({path:"a.png"}), tools.apply_patch("*** Begin Patch\n+x")])"#
            )),
            [
                ("path", "a.png".into()),
                ("patch", "*** Begin Patch\n+x".into())
            ]
        );
        let dynamic = "for(const c of list) text(await tools.exec_command({cmd:c}))";
        assert_eq!(kinds(exec(dynamic)), [("code", dynamic.into())]);
        assert_eq!(
            kinds(steps(
                &json!({"name":"shell","arguments":"{\"command\":[\"git\",\"log\"]}"})
            )),
            [("command", "git log".into())]
        );
    }
    #[test]
    fn a_returned_picture_keeps_its_place_only_when_it_is_in_this_file() {
        let png = json!({"type":"input_image","image_url":"data:image/png;base64,x"});
        let link = json!({"type":"input_image","image_url":"https://example.com/a.png"});
        let mut result = output(
            "shot",
            json!([{"type":"input_text","text":"ok"}, png, link]),
        );
        result["type"] = json!("response_item");
        for (source, expected) in [(Some(4096), json!([4096, 1])), (None, json!([null, null]))] {
            let mut state = Actions::default();
            let mut rows = vec![];
            state.process(
                &call("shot", "view_image", json!({"path":"C:/a.png"})),
                &mut rows,
            );
            state.source = source;
            state.process(&result, &mut rows);
            let label: Value = serde_json::from_str(&rows[0].3).unwrap();
            assert_eq!(json!([label["image_pos"], label["images"]]), expected);
        }
    }
    #[test]
    fn built_in_web_search_is_terminal_without_function_output() {
        let mut state = Actions::default();
        let mut rows = vec![];
        let complete = web_search("web1", "completed", "2026-12-19T01:00:02Z");
        assert!(state.process(&complete, &mut rows));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].2, "action");
        let metadata: Value = serde_json::from_str(&rows[0].3).unwrap();
        assert_eq!(metadata["status"], "ok");
        assert_eq!(metadata["method"], "web_search_call");
        assert!(state.calls.is_empty() && state.jobs.is_empty());
        assert!(!rows[0].1.contains("private query"));
        assert!(rows[0].3.contains("private query"));
        state.process(&complete, &mut rows);
        assert_eq!(rows.len(), 1);
    }
    #[test]
    fn built_in_web_search_updates_one_row_and_does_not_reopen_on_older_page() {
        let mut state = Actions::default();
        let mut rows = vec![];
        let running = web_search("web2", "in_progress", "2026-12-19T01:00:00Z");
        let complete = web_search("web2", "completed", "2026-12-19T01:00:02Z");
        state.process(&running, &mut rows);
        assert_eq!(
            serde_json::from_str::<Value>(&rows[0].3).unwrap()["status"],
            "running"
        );
        state.process(&complete, &mut rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            serde_json::from_str::<Value>(&rows[0].3).unwrap()["status"],
            "ok"
        );
        rows.clear();
        state.end_page();
        state.process(&running, &mut rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].2, "action_update");
        assert_eq!(
            serde_json::from_str::<Value>(&rows[0].3).unwrap()["status"],
            "ok"
        );
        let mut reverse = Actions::default();
        let mut rows = vec![];
        reverse.process(&complete, &mut rows);
        rows.clear();
        reverse.end_page();
        reverse.process(&running, &mut rows);
        assert_eq!(
            serde_json::from_str::<Value>(&rows[0].3).unwrap()["status"],
            "ok"
        );
    }
    #[test]
    fn built_in_web_search_failure_is_terminal_and_unknown_is_not_running() {
        let mut state = Actions::default();
        let mut rows = vec![];
        state.process(
            &web_search("failed", "failed", "2026-12-19T01:00:02Z"),
            &mut rows,
        );
        state.process(
            &web_search("unknown", "unrecognized", "2026-12-19T01:00:02Z"),
            &mut rows,
        );
        assert_eq!(
            serde_json::from_str::<Value>(&rows[0].3).unwrap()["status"],
            "failed"
        );
        assert_eq!(
            serde_json::from_str::<Value>(&rows[1].3).unwrap()["status"],
            "unknown"
        );
        assert!(state.calls.is_empty() && state.jobs.is_empty());
    }
    #[test]
    #[ignore = "read a short saved trace without dispatching anything"]
    fn replay_yielded_delivery_trace() {
        let mut actions = Actions::for_thread(&std::env::var("CLAUDEX_TRACE_THREAD").unwrap());
        let mut rows = Vec::new();
        let trace = std::fs::read_to_string(std::env::var("CLAUDEX_TRACE_FILE").unwrap()).unwrap();
        for line in trace.lines() {
            let record: Value = serde_json::from_str(line).unwrap();
            actions.process(&record, &mut rows);
        }
        let deliveries: Vec<_> = rows
            .iter()
            .filter(|r| r.2 == "communication" || r.2 == "communication_update")
            .collect();
        assert_eq!(deliveries.len(), 1);
        let meta: Value = serde_json::from_str(&deliveries[0].3).unwrap();
        assert_eq!(meta["status"], "submitted");
        assert_eq!(meta["direction"], "outbound");
    }

    #[test]
    fn communication_is_one_message_not_an_action_and_failure_replaces_it() {
        let mut state = Actions::for_thread("local-thread");
        let mut rows = vec![];
        let mut send = call(
            "chat-call",
            "collaboration.send_message",
            json!({"target":"/root/worker","message":"first\n\nlast"}),
        );
        send["type"] = json!("response_item");
        assert!(state.process(&send, &mut rows));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].2, "communication");
        assert_eq!(rows[0].1, "first\n\nlast");
        let mut failure = output("chat-call", json!({"isError":true,"error":"NoThread"}));
        failure["type"] = json!("response_item");
        assert!(state.process(&failure, &mut rows));
        assert_eq!(rows.len(), 1);
        let metadata: Value = serde_json::from_str(&rows[0].3).unwrap();
        assert_eq!(metadata["sender"], "local-thread");
        assert_eq!(metadata["recipient"], "/root/worker");
        assert_eq!(metadata["status"], "failed");
        assert_eq!(rows[0].2, "communication");
    }
    #[test]
    fn pair_in_batch_and_hide_secrets() {
        let mut state = Actions::default();
        let mut rows = vec![];
        state.process(
            &call(
                "a",
                "functions.exec_command",
                json!({"cmd":"password=secret"}),
            ),
            &mut rows,
        );
        state.process(
            &output("a", json!({"exit_code":1,"output":"secret"})),
            &mut rows,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].2, "action");
        assert_eq!(
            serde_json::from_str::<Value>(&rows[0].3).unwrap()["status"],
            "failed"
        );
        assert!(!format!("{rows:?}").contains("secret"));
        let detail = serde_json::from_str::<Value>(&rows[0].3).unwrap();
        assert_eq!(detail["detail"], "Đã nhận 1 dòng (6 byte) · Mã thoát 1");
    }
    #[test]
    fn backwards_pages_and_incremental_updates() {
        let mut state = Actions::default();
        let mut rows = vec![];
        state.process(&output("sleep", json!({"elapsed_ms":2000})), &mut rows);
        assert!(rows.is_empty());
        state.process(
            &call("sleep", "clock.sleep", json!({"duration_ms":60000})),
            &mut rows,
        );
        let meta: Value = serde_json::from_str(&rows[0].3).unwrap();
        assert_eq!(meta["kind"], "sleep");
        assert_eq!(meta["seconds"], 2.);
        assert_eq!(meta["status"], "ok");
        rows.clear();
        state.process(
            &call("next", "functions.exec_command", json!({})),
            &mut rows,
        );
        rows.clear();
        state.process(&output("next", json!({"exit_code":0})), &mut rows);
        assert_eq!(rows[0].2, "action_update");
        assert_eq!(
            serde_json::from_str::<Value>(&rows[0].3).unwrap()["id"],
            "next"
        );
    }
    #[test]
    fn a_call_left_behind_by_its_turn_is_not_running() {
        let status = |rows: &[Row]| {
            rows.iter()
                .map(|r| {
                    serde_json::from_str::<Value>(&r.3).unwrap()["status"]
                        .as_str()
                        .unwrap()
                        .to_owned()
                })
                .collect::<Vec<_>>()
        };
        let edge = |at: &str| json!({"timestamp":at,"payload":{"type":"task_started"}});
        let sleep = call("s", "sleep", json!({"duration_ms":35000}));
        // Read forward: running until the next turn starts, reported once.
        let mut state = Actions::default();
        let mut rows = vec![];
        state.turn_edge(&edge("2026-12-19T00:59:00Z"), &mut rows);
        state.process(&sleep, &mut rows);
        assert_eq!(status(&rows), ["running"]);
        rows.clear();
        state.turn_edge(&edge("2026-12-19T01:10:00Z"), &mut rows);
        assert_eq!(status(&rows), ["unknown"]);
        assert_eq!(rows[0].2, "action_update");
        assert!(rows[0].3.contains("Lượt dừng"));
        rows.clear();
        state.turn_edge(&edge("2026-12-19T01:20:00Z"), &mut rows);
        assert!(rows.is_empty());
        // Paged backwards: the edge is known before the older call is read.
        let mut state = Actions::default();
        state.turn_edge(&edge("2026-12-19T01:10:00Z"), &mut rows);
        state.end_page();
        state.process(&sleep, &mut rows);
        assert_eq!(status(&rows), ["unknown"]);
        // An answered call in the same older page keeps its real result.
        state.process(&output("s", json!("Sleep completed.")), &mut rows);
        assert_eq!(status(&rows), ["ok"]);
        assert!(!rows[0].3.contains("Lượt dừng"));
    }
    #[test]
    fn mcp_results_use_their_lifecycle_status_and_title() {
        for (status, text, expected) in [
            ("completed", " expand_less", "ok"),
            ("failed", "Timed out", "failed"),
            ("failed", "Error: no element", "failed"),
        ] {
            let ended = json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"McpToolCall","id":"m","tool":"js","status":status}}});
            let start = call(
                "m",
                "js",
                json!({"code":"nodeRepl.write((await tab.playwright.domSnapshot()).slice(-11500));","title":"Xác minh ứng dụng trong danh sách consent"}),
            );
            let end = output(
                "m",
                json!([{"type":"input_text","text":"Wall time: 10.7818 seconds\nOutput:"},{"type":"input_text","text":text}]),
            );
            // Forward reading, then a page edge that shows the output first.
            for order in [
                [&start, &ended, &end],
                [&ended, &end, &start],
                [&end, &ended, &start],
            ] {
                let mut rows = Vec::new();
                let mut state = Actions::default();
                for record in order {
                    assert!(state.process(record, &mut rows));
                }
                assert_eq!(rows.len(), 1);
                let meta = serde_json::from_str::<Value>(&rows[0].3).unwrap();
                assert_eq!(meta["status"], expected);
                assert_eq!(
                    rows[0].1,
                    "Chạy mã · Xác minh ứng dụng trong danh sách consent"
                );
                assert!(state.mcp.is_empty());
            }
        }
        for text in [
            "Wall time: 30.0150 seconds\nSleep completed.",
            "{\"accepted\":true}",
            "{\"message\":\"Wait timed out.\",\"timed_out\":true}",
        ] {
            assert_eq!(outcome(&json!(text), None).status, "ok");
        }
        assert_ne!(outcome(&json!({"timed_out":true}), None).status, "ok");
        for text in [
            "Script failed\nWall time 0.0 seconds\nOutput:\n",
            "Script terminated\nWall time 2.0 seconds\nOutput:\n",
            "aborted by user after 4.2s",
            "collab spawn failed: agent thread limit reached",
        ] {
            assert_eq!(outcome(&json!(text), None).status, "failed");
        }
    }
    #[test]
    fn a_refused_tool_keeps_its_reason_for_a_folded_row() {
        let reason = "The user is working over Remote Control, and this turn didn't begin with a message from them";
        let begin = call(
            "create",
            "mcp__ccd_session__start_session",
            json!({"title":"New chat"}),
        );
        // Claude normalizes a tool_result to this success/output envelope.
        let end = output("create", json!({"success":false,"output":reason}));
        for records in [[&begin, &end], [&end, &begin]] {
            let mut actions = Actions::default();
            let mut rows = Vec::new();
            for record in records {
                actions.process(record, &mut rows);
            }
            let meta: Value = serde_json::from_str(&rows[0].3).unwrap();
            assert_eq!(meta["status"], "failed");
            assert_eq!(meta["failure"], reason);
        }
        let masked = outcome(
            &json!({"isError":true,"content":[{"type":"text","text":"Refused: token=private-value"}]}),
            None,
        );
        assert!(masked.failure.contains("Refused"));
        assert!(!masked.failure.contains("private-value"));
        assert!(
            outcome(&json!({"success":true,"output":reason}), None)
                .failure
                .is_empty()
        );
        let bounded = outcome(&json!({"success":false,"output":"x".repeat(20_000)}), None);
        assert!(bounded.failure.chars().count() < 650);
    }
    #[test]
    fn protocol_status_is_not_command_output() {
        assert_eq!(
            outcome(
                &json!({"exit_code":0,"output":"{\"error\":\"printed\"}"}),
                None
            )
            .status,
            "ok"
        );
        assert_eq!(
            outcome(&json!({"session_id":1,"exit_code":null}), None).status,
            "running"
        );
        assert_eq!(outcome(&json!("opaque result"), None).status, "unknown");
        assert_eq!(
            outcome(&json!([{"type":"text","text":"{\"exit_code\":3}"}]), None).status,
            "failed"
        );
        assert_eq!(
            first_method(
                "// tools.apply_patch()\ntext('tools.view_image()'); await tools.exec_command({})"
            ),
            Some(("exec_command", "{})"))
        );
    }
    #[test]
    fn concrete_titles_from_direct_and_wrapped_tools() {
        let mut state = Actions::default();
        let mut rows = vec![];
        state.process(&call("read", "functions.exec", json!({"code":"text(await tools.exec_command({cmd: 'Get-Content C:/private/config.rs'}));"})), &mut rows);
        assert_eq!(rows[0].1, "Đọc · config.rs");
        assert!(!rows[0].1.contains("private"));
        assert_eq!(
            shell_summary("Get-Content C:/private/config.rs -Tail 12 | echo secret"),
            "Get-Content · 12 dòng cuối"
        );
        state.process(&call("build", "functions.exec", json!({"code":"await tools.exec_command({cmd: 'cargo build --release --token secret'})"})), &mut rows);
        assert_eq!(rows[1].1, "Build Rust");
        state.process(
            &call("wait", "functions.write_stdin", json!({"session_id":123})),
            &mut rows,
        );
        assert_eq!(rows[2].1, "Chờ phiên 123");
        state.process(
            &call("nap", "clock.sleep", json!({"duration_ms":1500})),
            &mut rows,
        );
        assert_eq!(rows[3].1, "Tạm chờ 1.5 giây");
        assert!(!format!("{rows:?}").contains("secret"));
        assert_eq!(
            literal_arg("{code:'cmd:fake', cmd:'cargo test'}", "cmd"),
            Some(json!("cargo test"))
        );
        assert!(basename("https://host/token=secret.json").is_none());
        assert!(basename("abcdefghijklmnopqrstuvwx1234567890ABCDEFG.json").is_none());
    }
    #[test]
    fn action_headers_keep_safe_concrete_subject_and_method_trace() {
        let mut state = Actions::default();
        let mut rows = Vec::new();
        for (id, cmd) in [
            ("binary", "cargo build --release --bin claudex-native-ui"),
            ("script", "python -B C:/private/qa_mirror.py"),
            ("file", "Get-Content -LiteralPath C:/private/config.rs"),
        ] {
            state.process(
                &call(id, "functions.exec_command", json!({"cmd":cmd})),
                &mut rows,
            );
        }
        assert_eq!(rows[0].1, "Build Rust · claudex-native-ui");
        assert_eq!(rows[1].1, "Chạy · qa_mirror.py");
        assert_eq!(rows[2].1, "Đọc · config.rs");
        let metadata: Value = serde_json::from_str(&rows[0].3).unwrap();
        assert_eq!(metadata["method"], "exec_command");
        assert!(!named(&rows).contains("private"));
        assert!(command_subject("cargo test --bin secret_token_0123456789").is_none());
    }

    #[test]
    fn stored_wrappers_use_literal_semantics_without_executing_or_showing_code() {
        let mut state = Actions::default();
        let mut rows = vec![];
        state.process(&call("definitions", "functions.exec", json!({"code":"store('nv',`async x=>{ image((await tools.view_image({path:x})).image_url); }`);"})), &mut rows);
        rows.clear();
        for (id, code) in [
            (
                "build",
                "await eval(load('run'))('cargo test --locked --bin claudex-native-ui',1800,10000)",
            ),
            (
                "snap",
                "await eval(load('snap'))(690,165,'private-screen-label',1.1)",
            ),
            (
                "dynamic",
                "await eval(load('run'))(load('phoneLog'),1800,10000)",
            ),
            (
                "opaque",
                "await eval(load('opaqueHelper'))('private argument')",
            ),
            (
                "unicode",
                "const note='tiếng Việt'; await eval(load(\"run\"))(\"cargo check\",12,1000)",
            ),
            (
                "shell_alias",
                "await eval(load('sh'))('cargo test --locked',120,1000)",
            ),
            (
                "python_alias",
                "await eval(load('py'))('print(123)',120,1000)",
            ),
            (
                "image_alias",
                "await eval(load('nv'))('private-screen-label')",
            ),
            (
                "powershell_template",
                r#"await eval(load('ps'))(`Get-Content -LiteralPath C:/private/widget.rs`,120,1000)"#,
            ),
            (
                "same_record",
                "store('local_image',`async x=>tools.view_image({path:x})`); await eval(load('local_image'))('private-screen-label')",
            ),
            (
                "later_definition",
                "await eval(load('late_image'))('private-screen-label'); store('late_image',`async x=>tools.view_image({path:x})`);",
            ),
            (
                "following_record",
                "await eval(load('late_image'))('private-screen-label')",
            ),
            (
                "template_command",
                r#"text(await tools.exec_command({cmd:`cargo build --bin claudex-native-ui`}))"#,
            ),
            (
                "forward",
                r#"store('custom',`async (x,y)=>tools.exec_command({cmd:x, ...y})`); await eval(load('custom'))('cargo check')"#,
            ),
            (
                "opaque",
                r#"store('custom',`async (x,y)=>tools.exec_command({cmd:y})`); await eval(load('custom'))('private argument')"#,
            ),
        ] {
            state.process(&call(id, "functions.exec", json!({"code":code})), &mut rows);
        }
        assert_eq!(rows[0].1, "Kiểm thử Rust · claudex-native-ui");
        assert!(
            rows[0]
                .3
                .contains("cargo test --locked --bin claudex-native-ui")
        );
        assert_eq!(rows[1].1, "Chụp màn hình");
        assert_eq!(rows[2].1, "Chạy lệnh");
        assert_eq!(rows[3].1, "Chạy tác vụ đã chuẩn bị");
        assert_eq!(rows[4].1, "Kiểm tra Rust");
        assert_eq!(rows[5].1, "Kiểm thử Rust");
        assert_eq!(rows[6].1, "Chạy mã Python");
        assert_eq!(rows[7].1, "Xem ảnh");
        assert_eq!(rows[8].1, "Đọc · widget.rs");
        assert_eq!(rows[9].1, "Xem ảnh");
        assert_eq!(rows[10].1, "Chạy tác vụ đã chuẩn bị");
        assert_eq!(rows[11].1, "Xem ảnh");
        assert_eq!(rows[12].1, "Build Rust · claudex-native-ui");
        assert_eq!(rows[13].1, "Kiểm tra Rust");
        assert_eq!(rows[14].1, "Chạy lệnh");
        let mut definitions = HashMap::new();
        helper_definitions(
            "// store('fake',`tools.view_image({})`);\nstore('literal',`async x=>tools.view_image({path:x})`);",
            &mut definitions,
        );
        assert_eq!(definitions.get("literal"), Some(&"view_image"));
        assert!(!definitions.contains_key("fake"));
        helper_definitions("store('literal',load('replacement'));", &mut definitions);
        assert!(!definitions.contains_key("literal"));
        let rendered = named(&rows);
        for hidden in [
            "private-screen-label",
            "print(123)",
            "phoneLog",
            "opaqueHelper",
            "local_image",
            "late_image",
            "C:/private/",
            "private argument",
            "eval(",
            "load(",
        ] {
            assert!(!rendered.contains(hidden), "stored implementation leaked");
        }
        assert!(
            loaded_call("// eval(load('snap'))()\nconst a=\"eval(load('snap'))()\";").is_none()
        );
        assert!(first_string_argument("'cargo test'+load('other'))").is_none());
        assert_eq!(
            first_string_argument(r#"`Write-Output \`"ready\`"`,120)"#),
            Some(json!("Write-Output `\"ready`\""))
        );
        assert!(first_string_argument("`cargo test ${private}`)").is_none());
        assert!(first_string_argument("`cargo test`+load('other'))").is_none());
        assert!(literal_arg("{cmd:`cargo test ${private}`}", "cmd").is_none());
    }

    #[test]
    fn setup_wrapped_commands_and_wildcard_logs_have_safe_specific_titles() {
        let mut state = Actions::default();
        let mut rows = vec![];
        for (id, command) in [
            (
                "python",
                r#"await eval(load('run'))(`$d='target/review358'; python -B "$d/search.py"; Get-Content "$d/result.json"`,120,1000)"#,
            ),
            (
                "logs",
                r#"await eval(load('run'))(`Get-Content target/review358/route-*.log -Tail 8; Write-Output 'private-output'`,120,1000)"#,
            ),
            (
                "setup_logs",
                r#"await eval(load('run'))(`$d='C:/private/'; $env:ACCESS_TOKEN='private-value'; Get-Content "$d/route-*.log" -Tail 8`,120,1000)"#,
            ),
            (
                "quoted",
                r#"await eval(load('run'))(`$d='private; directory'; cargo check; echo private-output`,120,1000)"#,
            ),
            (
                "unsafe_script",
                r#"await eval(load('run'))(`$d='target/review358'; python -B "$d/private_token.py" --token private-value`,120,1000)"#,
            ),
            (
                "interpolation",
                r#"await eval(load('run'))(`python ${private} --token private-value`,120,1000)"#,
            ),
        ] {
            state.process(
                &call(id, "functions.exec", json!({"code":command})),
                &mut rows,
            );
        }
        assert_eq!(rows[0].1, "Chạy · search.py");
        assert_eq!(rows[1].1, "Đọc nhật ký · 8 dòng cuối");
        assert_eq!(rows[2].1, "Đọc nhật ký · 8 dòng cuối");
        assert_eq!(rows[3].1, "Kiểm tra Rust");
        assert_eq!(rows[4].1, "Chạy Python");
        assert_eq!(rows[5].1, "Chạy lệnh");
        let rendered = named(&rows);
        for hidden in [
            "target/review358",
            "C:/private",
            "$d",
            "ACCESS_TOKEN",
            "private-value",
            "private-output",
            "private_token.py",
            "eval(",
            "load(",
            "${private}",
        ] {
            assert!(
                !rendered.contains(hidden),
                "command material leaked: {hidden}"
            );
        }
        assert_eq!(
            shell_summary(
                "$d='private; directory'; Get-Content $d/route-*.log -Tail 8; echo secret"
            ),
            "Get-Content · 8 dòng cuối"
        );
    }

    #[test]
    fn declared_helper_script_is_specific_without_guessing_dynamic_arguments() {
        let mut state = Actions::default();
        let mut rows = vec![];
        state.process(&call("declare", "functions.exec", json!({"code":r#"store('red',`async(a,n)=>{let r=await tools.exec_command({cmd:'python -B target/review359/redmi.py '+a,workdir:load('r')});text(r)}`)"#})), &mut rows);
        rows.clear();
        state.process(
            &call(
                "tap",
                "functions.exec",
                json!({"code":"await eval(load('red'))('tap 100 200 --token private-value')"}),
            ),
            &mut rows,
        );
        assert_eq!(rows[0].1, "Chạy · redmi.py");
        assert!(!rows[0].1.contains("Chạm"));
        let encoded = named(&rows);
        for hidden in [
            "target/",
            "private-value",
            "100 200",
            "workdir",
            "load(",
            "tap ",
        ] {
            assert!(
                !encoded.contains(hidden),
                "helper argument/source leaked: {hidden}"
            );
        }
        // Invalidation must retire the static subject as well as the helper kind.
        state.process(
            &call(
                "redefine",
                "functions.exec",
                json!({"code":"store('red',load('opaque'))"}),
            ),
            &mut rows,
        );
        state.process(
            &call(
                "opaque",
                "functions.exec",
                json!({"code":"await eval(load('red'))('private-value')"}),
            ),
            &mut rows,
        );
        assert_eq!(rows.last().unwrap().1, "Chạy tác vụ đã chuẩn bị");
        assert!(state.helper_commands.get("red").is_none());
        assert!(declared_command("{cmd:'python -B target/redmi.py'+credential})").is_none());
        // A sensitive script name stays hidden; only the interpreter is named.
        assert_eq!(
            declared_command("{cmd:'python -B target/access_token.py '+a})"),
            Some(("code", "Chạy Python".into()))
        );
        assert!(declared_command("{cmd:'python -B target/redmi.'+a})").is_none());
        assert_eq!(
            declared_command("{cmd:'cargo check '+a})").unwrap().1,
            "Kiểm tra Rust"
        );
    }

    #[test]
    fn heredoc_pipeline_names_only_the_declared_interpreter() {
        let mut state = Actions::default();
        let mut rows = vec![];
        for (id, shell, expected) in [
            (
                "python",
                "@'\nprint('private-value'); cargo test\n'@ | python -B -",
                "Chạy mã Python",
            ),
            (
                "node",
                "@\"\r\nconsole.log('secret');\r\n\"@ | node -",
                "Chạy mã JavaScript",
            ),
            (
                "powershell",
                "@'\nWrite-Output private-value\n'@ | pwsh -Command -",
                "Chạy mã PowerShell",
            ),
            ("invalid", "@'\nsecret python -B -", "Chạy lệnh"),
            ("opaque", "@'\nsecret\n'@ | $private", "Chạy lệnh"),
        ] {
            let code = format!("await eval(load('run'))(`{shell}`)");
            state.process(&call(id, "functions.exec", json!({"code":code})), &mut rows);
            assert_eq!(rows.last().unwrap().1, expected);
        }
        assert_eq!(
            title(
                "exec_command",
                &json!({"cmd":"$d='target/review359'; @'\nprivate-value\n'@ | python -B -"}),
                ""
            )
            .1,
            "Chạy mã Python"
        );
        let encoded = named(&rows);
        for hidden in [
            "private-value",
            "console.log",
            "print(",
            "Write-Output",
            "cargo test",
            "$private",
        ] {
            assert!(
                !encoded.contains(hidden),
                "heredoc payload leaked: {hidden}"
            );
        }
    }

    #[test]
    fn malformed_unicode_helpers_remain_display_only_and_never_panic() {
        for input in [
            "tiếng Việt 🚀 tools.exec_command({cmd:'python -B target/kiểm.py '+a})",
            "store('x',`async()=>tools.exec_command({cmd:'unterminated})",
            "store('x',`async()=>tools.exec_command({cmd:`)",
            "await eval(load('red'))('\\')",
            "/* tiếng Việt 🚀 */ store('x',`async()=>tools.exec_command({cmd:'python -B target/redmi.py '+a})`)",
            "@'\n🚀 token private-value\n'@ | python -B -",
        ] {
            let mut state = Actions::default();
            let mut rows = vec![];
            state.process(
                &call("unicode", "functions.exec", json!({"code":input})),
                &mut rows,
            );
            assert!(!named(&rows).contains("private-value"));
            for end in input
                .char_indices()
                .map(|(at, _)| at)
                .chain(std::iter::once(input.len()))
            {
                let part = &input[..end];
                let _ = loaded_call(part);
                let _ = first_method(part);
                let _ = stored_string(part);
                let _ = here_pipeline(part);
            }
        }
    }

    #[test]
    fn commands_are_named_by_program_without_showing_arguments() {
        for (command, expected) in [
            ("ssh private-host 'cat private'", "Chạy lệnh qua SSH"),
            (
                r#"& "C:\private dir\adb.exe" -s private shell"#,
                "Điều khiển thiết bị Android",
            ),
            (
                "git -c private=1 -C private status --short",
                "Xem trạng thái Git",
            ),
            ("cd private && git push private", "Đẩy lên Git"),
            (
                "Set-Location private; Start-Sleep 5; cargo test",
                "Kiểm thử Rust",
            ),
            ("(Get-Content private).Count", "Đọc tệp"),
            (
                "cd /x; cat > /y/run.py <<'EOF'\nprint(1)\nEOF",
                "Ghi · run.py",
            ),
            (
                "cat <<'EOF' > \"/y/my notes.md\"\nhi\nEOF",
                "Ghi · my notes.md",
            ),
            ("echo done >> /y/private", "Ghi tệp"),
            ("cat a.md 2>/dev/null", "Đọc · a.md"),
            ("cat a.md > /dev/null", "Đọc · a.md"),
            ("$p=Get-CimInstance private", "Xem thông tin hệ thống"),
            ("Get-Date", "Xem giờ hiện tại"),
            ("cd private", "Chạy lệnh"),
            ("cd private &&", "Chạy lệnh"),
            ("& 'private", "Chạy lệnh"),
            ("private-tool --flag", "Chạy lệnh"),
        ] {
            let args = json!({"cmd":command});
            assert_eq!(title("exec_command", &args, "").1, expected, "{command}");
        }
    }

    #[test]
    fn inline_programs_do_not_promote_program_arguments_to_file_titles() {
        for (command, expected) in [
            (
                r#"python -B -c "import sys;print('private.py')" --bin private"#,
                "Chạy mã Python",
            ),
            (
                "NODE --eval script.js --package private",
                "Chạy mã JavaScript",
            ),
            ("pwsh -NoProfile -Command private.ps1", "Chạy mã PowerShell"),
            ("python -B src/safe.py -c private", "Chạy · safe.py"),
        ] {
            let args = json!({"cmd":command});
            assert_eq!(title("exec_command", &args, "").1, expected);
            assert!(!safe_detail("exec_command", &args, "").contains("private"));
        }
    }

    #[test]
    fn opaque_calls_use_image_block_count_and_never_parse_stdout_as_image_content() {
        let start = call(
            "photo",
            "functions.exec",
            json!({"code":"await eval(load('unknown'))('private')"}),
        );
        let end = output(
            "photo",
            json!([
                {"type":"input_text","text":"Script completed\nOutput:\nprivate"},
                {"type":"input_image","image_url":"private"},
                {"type":"image","data":"private"}
            ]),
        );
        for backwards in [false, true] {
            let mut parser = Actions::default();
            let mut rows = vec![];
            let (first, second) = if backwards {
                (&end, &start)
            } else {
                (&start, &end)
            };
            parser.process(first, &mut rows);
            rows.clear();
            parser.end_page();
            parser.process(second, &mut rows);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].1, "Đã nhận 2 ảnh");
            let meta: Value = serde_json::from_str(&rows[0].3).unwrap();
            assert_eq!(meta["kind"], "image");
            assert_eq!(meta["status"], "ok");
            assert!(!named(&rows).contains("private"));
        }
        assert_eq!(
            outcome(&json!({"output":"[{\"type\":\"image\"}]"}), None).image_count,
            0
        );
        let shown = json!([{"type":"input_image","image_url":"private"}]);
        assert_eq!(outcome(&shown, None).status, "ok");
    }

    #[test]
    fn command_explanations_hide_credentials() {
        let mut state = Actions::default();
        let mut rows = vec![];
        for code in [
            "await eval(load('run'))('cargo test --token private-value',12,1000)",
            "await eval(load('run'))('cargo test abcdefghijklmnopqrstuvwx1234567890ABCDEFG',12,1000)",
            "await eval(load('run'))('python -c \\\"print(123)\\\"',12,1000)",
        ] {
            state.process(
                &call("private", "functions.exec", json!({"code":code})),
                &mut rows,
            );
        }
        let rendered = format!("{rows:?}");
        for hidden in ["private-value", "abcdefghijklmnopqrstuvwx1234567890ABCDEFG"] {
            assert!(!rendered.contains(hidden), "credential leaked");
        }
    }

    #[test]
    fn text_completion_finishes_same_job_and_previous_wait_spinners() {
        let mut state = Actions::default();
        let mut rows = vec![];
        state.process(
            &call(
                "job",
                "functions.exec",
                json!({"code":"await eval(load('run'))('cargo build',12,1000)"}),
            ),
            &mut rows,
        );
        state.process(&output("job",json!([{ "type":"text","text":"Script running with cell ID g98:4540\nWall time 1 seconds\nOutput:\nno raw output"}])),&mut rows);
        state.process(
            &call("poll1", "functions.wait", json!({"cell_id":"g98:4540"})),
            &mut rows,
        );
        state.process(&output("poll1",json!([{ "type":"text","text":"Script running with cell ID g98:4540\nWall time 1 seconds\nOutput:\n"}])),&mut rows);
        state.process(
            &call("poll2", "wait", json!({"cell_id":"g98:4540"})),
            &mut rows,
        );
        state.process(&output("poll2",Value::String(json!([{ "type":"text","text":"\nScript completed\r\nWall time 0.2 seconds\r\nOutput:\r\nprinted secret"}]).to_string())),&mut rows);
        assert_eq!(rows.len(), 3);
        for row in &rows {
            assert_eq!(
                serde_json::from_str::<Value>(&row.3).unwrap()["status"],
                "ok"
            );
        }
        assert!(state.jobs.is_empty());
        assert!(!format!("{rows:?}").contains("printed secret"));
        assert!(rows[0].3.contains("Đã nhận 1 dòng (14 byte)"));
        assert_eq!(
            outcome(
                &json!("Process running with session ID 42\nOutput:\nScript completed"),
                None
            )
            .status,
            "running"
        );
        assert_eq!(
            outcome(
                &json!("Wall time: 1 seconds\nExit code: 7\nOutput:\nScript completed"),
                None
            )
            .status,
            "failed"
        );
    }

    #[test]
    fn reverse_pages_link_terminal_poll_even_when_each_record_is_separate() {
        for (exit, expected) in [(0, "ok"), (1, "failed")] {
            let mut state = Actions::default();
            let mut rows = vec![];
            for record in [
                output("final", json!({"exit_code":exit})),
                call("final", "functions.write_stdin", json!({"session_id":37})),
                output("middle", json!({"session_id":37})),
                call("middle", "functions.write_stdin", json!({"session_id":37})),
                output("source", json!({"session_id":37})),
                call(
                    "source",
                    "functions.exec_command",
                    json!({"cmd":"cargo test"}),
                ),
            ] {
                state.process(&record, &mut rows);
            }
            assert_eq!(rows.len(), 3);
            assert!(rows.iter().all(|r| r.2 == "action"
                && serde_json::from_str::<Value>(&r.3).unwrap()["status"] == expected));
            state.end_page();
            assert!(state.jobs.is_empty() && state.finished.is_empty());
        }
    }

    #[test]
    fn terminal_outcome_survives_all_page_splits_of_one_job() {
        let records = [
            call("source", "exec", json!({})),
            output(
                "source",
                json!("Script running with cell ID g381:487\nOutput:"),
            ),
            call("middle", "wait", json!({"cell_id":"g381:487"})),
            output(
                "middle",
                json!("Script running with cell ID g381:487\nOutput:"),
            ),
            call("end", "wait", json!({"cell_id":"g381:487"})),
            output("end", json!("Script completed\nOutput:")),
        ];
        for split in 0..=records.len() {
            let mut state = Actions::default();
            let mut count = 0;
            for page in [&records[split..], &records[..split]] {
                let mut rows = vec![];
                for rec in page {
                    state.process(rec, &mut rows);
                }
                state.end_page();
                for row in rows {
                    assert_eq!(
                        serde_json::from_str::<Value>(&row.3).unwrap()["status"],
                        "ok",
                        "split {split}"
                    );
                    count += 1;
                }
            }
            assert_eq!(count, 3);
            assert!(state.jobs.is_empty() && state.finished.is_empty());
        }
    }

    #[test]
    fn reverse_pages_do_not_close_newer_session_with_reused_id() {
        let mut state = Actions::default();
        let mut rows = vec![];
        state.process(
            &call("old", "wait", json!({"cell_id":"g381:492"})),
            &mut rows,
        );
        state.process(
            &output("old", json!("Script completed\nOutput:")),
            &mut rows,
        );
        let mut later = output(
            "new",
            json!("Script running with cell ID g381:492\nOutput:"),
        );
        later["timestamp"] = json!("2026-12-19T01:01:00Z");
        state.process(&call("new", "exec", json!({})), &mut rows);
        state.process(&later, &mut rows);
        assert_eq!(
            serde_json::from_str::<Value>(&rows[1].3).unwrap()["status"],
            "running"
        );
    }

    #[test]
    fn failed_poll_does_not_falsely_finish_the_underlying_job() {
        let mut state = Actions::default();
        let mut rows = vec![];
        state.process(
            &call(
                "job",
                "functions.exec_command",
                json!({"cmd":"cargo build"}),
            ),
            &mut rows,
        );
        state.process(&output("job", json!({"session_id":42})), &mut rows);
        state.process(
            &call("poll", "functions.write_stdin", json!({"session_id":42})),
            &mut rows,
        );
        state.process(
            &output(
                "poll",
                json!("Tool execution failed: transport unavailable"),
            ),
            &mut rows,
        );
        assert_eq!(
            serde_json::from_str::<Value>(&rows[0].3).unwrap()["status"],
            "running"
        );
        assert_eq!(state.jobs.len(), 1);
        rows.clear();
        state.process(
            &call("done", "functions.write_stdin", json!({"session_id":42})),
            &mut rows,
        );
        state.process(
            &output("done", json!("Process exited with code 0\nOutput:\n")),
            &mut rows,
        );
        assert!(state.jobs.is_empty());
        assert!(rows.iter().any(|r| r.2 == "action_update"
            && serde_json::from_str::<Value>(&r.3).unwrap()["id"] == "job"));
    }
}
