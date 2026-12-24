use crate::history::Msg;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq)]
pub struct ToolSummary {
    pub state: &'static str,
    pub label: &'static str,
    pub duration: Option<String>,
    pub seconds: Option<f64>,
}

fn nested<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    if let Some(value) = v.get(key) {
        return Some(value);
    }
    // Only protocol envelopes carry execution metadata. A command may print
    // arbitrary JSON containing error/success fields; never treat those as
    // the exit status of the tool which printed it.
    ["result", "structuredContent"]
        .iter()
        .find_map(|name| v.get(*name).and_then(|v| nested(v, key)))
}
fn decoded(data: &Value) -> Value {
    if let Some(s) = data.as_str() {
        return serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.to_owned()));
    }
    if let Some(content) = data.as_array() {
        let text = content
            .iter()
            .filter_map(|v| v["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if !text.is_empty() {
            return decoded(&Value::String(text));
        }
    }
    data.clone()
}
fn metric(v: &Value, key: &str) -> Option<f64> {
    nested(v, key)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.)
}
fn seconds(text: &str) -> Option<f64> {
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("Wall time: "))?;
    line.split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.)
}
pub fn duration(seconds: f64) -> String {
    if seconds < 1. {
        format!("{:.0} ms", seconds * 1000.)
    } else if seconds < 60. {
        format!("{seconds:.1} s")
    } else {
        format!("{}m {:02}s", seconds as u64 / 60, seconds as u64 % 60)
    }
}
fn summarize(data: &Value, started: Option<i64>, ended: Option<i64>) -> ToolSummary {
    let v = decoded(data);
    let text = v.as_str().unwrap_or("");
    let exit = nested(&v, "exit_code")
        .or_else(|| nested(&v, "exitCode"))
        .and_then(Value::as_i64)
        .or_else(|| {
            text.lines().find_map(|line| {
                line.strip_prefix("Process exited with code ")
                    .and_then(|v| v.trim().parse().ok())
            })
        });
    let failure = nested(&v, "isError").and_then(Value::as_bool) == Some(true)
        || nested(&v, "success").and_then(Value::as_bool) == Some(false)
        || nested(&v, "error").is_some_and(|v| !v.is_null() && v != false && v != "")
        || exit.is_some_and(|v| v != 0)
        || [
            "Error:",
            "Rejected",
            "Tool execution failed",
            "js execution timed out",
        ]
        .iter()
        .any(|prefix| text.trim_start().starts_with(prefix));
    let success = exit == Some(0) || nested(&v, "success").and_then(Value::as_bool) == Some(true);
    let state = if failure {
        "failure"
    } else if success {
        "success"
    } else {
        "complete"
    };
    let label = if text.contains("Sleep interrupted by new input.") {
        "Có tin mới"
    } else if failure {
        "Lỗi"
    } else if success {
        "Thành công"
    } else {
        "Đã trả kết quả"
    };
    let elapsed = metric(&v, "wall_time_seconds")
        .or_else(|| metric(&v, "elapsed_seconds"))
        .or_else(|| metric(&v, "duration_ms").map(|v| v / 1000.))
        .or_else(|| seconds(text))
        .or_else(|| Some((ended? - started?) as f64 / 1000.).filter(|v| *v >= 0.));
    ToolSummary {
        state,
        label,
        duration: elapsed.map(duration),
        seconds: elapsed,
    }
}

/// One sequential read per visible operation group, not one scan per header.
/// Outputs are kept out of the history/search index and giant image records are
/// handled by the same bounded rollout reader as the history itself.
pub fn summaries(path: &Path, rows: &[Arc<Msg>]) -> HashMap<String, ToolSummary> {
    let wanted = rows
        .iter()
        .filter_map(|r| r.tool.as_ref().map(|t| (t.call.as_str(), t.started_at)))
        .collect::<HashMap<_, _>>();
    let mut found = HashMap::new();
    let Some(pos) = rows
        .iter()
        .filter(|r| r.tool.is_some())
        .map(|r| r.pos)
        .min()
    else {
        return found;
    };
    let Ok(mut file) = File::open(path) else {
        return found;
    };
    if file.seek(SeekFrom::Start(pos)).is_err() {
        return found;
    }
    let mut reader = BufReader::new(file.take(64 * 1024 * 1024));
    let mut line = Vec::new();
    loop {
        let Ok((_, complete)) = crate::rollout_media::record(&mut reader, &mut line, None) else {
            break;
        };
        if !complete {
            break;
        }
        // Reject unrelated lines before constructing a JSON tree.
        if !memchr::memmem::find(&line, b"function_call_output").is_some()
            && !memchr::memmem::find(&line, b"custom_tool_call_output").is_some()
        {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let p = &v["payload"];
        if v["type"] != "response_item"
            || p["channel"] == "analysis"
            || !matches!(
                p["type"].as_str(),
                Some("function_call_output" | "custom_tool_call_output")
            )
        {
            continue;
        }
        let Some(call) = p["call_id"].as_str() else {
            continue;
        };
        let Some(started) = wanted.get(call) else {
            continue;
        };
        let ended = v["timestamp"]
            .as_str()
            .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok())
            .map(|v| v.timestamp_millis());
        found.insert(call.to_owned(), summarize(&p["output"], *started, ended));
        if found.len() == wanted.len() {
            break;
        }
    }
    found
}

#[derive(Debug, PartialEq)]
pub struct AgentRow {
    pub name: String,
    pub id: String,
    pub status: String,
    pub state: &'static str,
}
fn agents(v: &Value) -> Option<&Vec<Value>> {
    if let Some(list) = v.as_array() {
        if list.iter().all(|row| {
            row.is_object()
                && (row.get("agent_id").is_some()
                    || row.get("task_name").is_some()
                    || row.get("id").is_some())
        }) {
            return Some(list);
        }
    }
    for key in ["agents", "children", "results"] {
        if let Some(list) = v[key].as_array() {
            return Some(list);
        }
    }
    None
}
pub fn agent_rows(text: &str) -> Option<Vec<AgentRow>> {
    let mut value: Value = serde_json::from_str(text).ok()?;
    // MCP content may itself hold a JSON text block.
    for _ in 0..3 {
        if agents(&value).is_some() {
            break;
        }
        let text = value["content"]
            .as_array()?
            .iter()
            .filter_map(|v| v["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        value = serde_json::from_str(&text).ok()?;
    }
    Some(
        agents(&value)?
            .iter()
            .map(|row| {
                let field = |keys: &[&str]| {
                    keys.iter()
                        .find_map(|key| row[*key].as_str())
                        .unwrap_or("")
                        .to_owned()
                };
                let id = field(&["agent_id", "id", "thread_id"]);
                let mut name = field(&["task_name", "name", "task_path", "agent_name"]);
                if name.is_empty() {
                    name = id.clone();
                }
                let status_value = &row["status"];
                let status = status_value
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| {
                        status_value
                            .as_object()
                            .and_then(|v| v.keys().next().cloned())
                    })
                    .unwrap_or_default();
                let (state, label) = match status.to_lowercase().as_str() {
                    "running" | "in_progress" => ("running", "Đang chạy"),
                    "idle" | "waiting" => ("idle", "Đang chờ"),
                    "completed" | "complete" => ("success", "Hoàn tất"),
                    "failed" | "error" | "errored" => ("failure", "Lỗi"),
                    "interrupted" => ("idle", "Đã ngắt"),
                    "closed" | "shutdown" => ("idle", "Đã đóng"),
                    _ => ("unknown", status.as_str()),
                };
                AgentRow {
                    name: name.replace('_', " "),
                    id,
                    status: label.to_owned(),
                    state,
                }
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_explicit_result_fields_claim_success() {
        assert_eq!(
            summarize(&json!({"output":"0 failed tests"}), None, None).state,
            "complete"
        );
        assert_eq!(
            summarize(&json!({"agents":[{"error":"agent failed"}]}), None, None).state,
            "complete"
        );
        assert_eq!(
            summarize(&json!({"exit_code":0,"wall_time_seconds":1.25}), None, None),
            ToolSummary {
                state: "success",
                label: "Thành công",
                seconds: Some(1.25),
                duration: Some("1.2 s".into())
            }
        );
        assert_eq!(
            summarize(&json!({"exit_code":1}), None, None).state,
            "failure"
        );
        assert_eq!(
            summarize(&json!({"isError":true}), None, None).state,
            "failure"
        );
        assert_eq!(
            summarize(&json!("Process exited with code 7"), None, None).state,
            "failure"
        );
    }
    #[test]
    fn timestamp_fallback_is_nonnegative() {
        assert_eq!(
            summarize(&json!("done"), Some(1000), Some(2500))
                .duration
                .as_deref(),
            Some("1.5 s")
        );
        assert_eq!(
            summarize(&json!("done"), Some(2500), Some(1000)).duration,
            None
        );
    }
    #[test]
    fn agent_results_are_structured_without_losing_identity() {
        let rows=agent_rows(r#"{"agents":[{"agent_id":"worker-1","task_name":"/root/source_fix","status":"completed"},{"id":"worker-2","status":{"errored":"bad"}}]}"#).unwrap();
        assert_eq!(rows[0].name, "/root/source fix");
        assert_eq!(rows[0].id, "worker-1");
        assert_eq!(rows[0].state, "success");
        assert_eq!(rows[1].state, "failure");
        assert!(agent_rows("not JSON").is_none());
        assert_eq!(agent_rows("[]"), Some(vec![]));
    }
}
