//! Read-only, bounded context metadata from the exact authorized rollout.
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

const TAIL_BYTES: u64 = 2 * 1024 * 1024;

fn meter(last: &Value, window: &Value, saved: bool) -> Option<Value> {
    let window = window.as_u64().filter(|value| *value > 0)?;
    let input = last[if saved { "input_tokens" } else { "inputTokens" }].as_u64();
    let total = last[if saved { "total_tokens" } else { "totalTokens" }].as_u64();
    let used = total.filter(|value| *value > 0).or(input)?;
    Some(json!({"used":used,"window":window}))
}

fn tail_meter(bytes: &[u8], whole_file: bool, id: &str) -> Value {
    // Never interpret an unfinished final JSONL record or a partial first row.
    let Some(end) = memchr::memrchr(b'\n', bytes) else {
        return Value::Null;
    };
    let start = if whole_file {
        0
    } else {
        memchr::memchr(b'\n', bytes).map_or(end + 1, |at| at + 1)
    };
    if start > end {
        return Value::Null;
    }
    for line in bytes[start..=end].split(|byte| *byte == b'\n').rev() {
        let head = &line[..line.len().min(256)];
        if ![
            b"\"compacted\"".as_slice(),
            b"\"token_count\"",
            b"\"token_usage_record\"",
        ]
        .iter()
        .any(|marker| memchr::memmem::find(head, marker).is_some())
        {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if record["type"] == "compacted" {
            return Value::Null;
        }
        let payload = &record["payload"];
        if payload["thread_id"]
            .as_str()
            .is_some_and(|thread| thread != id)
        {
            continue;
        }
        if record["type"] == "event_msg" && payload["type"] == "token_count" {
            let info = &payload["info"];
            if info.is_object() {
                return meter(
                    &info["last_token_usage"],
                    &info["model_context_window"],
                    true,
                )
                .unwrap_or(Value::Null);
            }
        }
        if record["type"] == "token_usage_record" {
            // Raw usage may omit the model window, and child telemetry may be
            // present in a parent's rollout. Never infer a width from the model
            // name or use turn/thread lifetime totals as the context snapshot.
            if let Some(value) = meter(&payload["usage"], &payload["model_context_window"], true) {
                return value;
            }
        }
    }
    Value::Null
}

/// What the newest records of a Claude session say of how it runs.
fn said(bytes: &[u8], whole_file: bool) -> Value {
    let mut out = json!({});
    let mut lines: Vec<_> = bytes.split(|byte| *byte == b'\n').collect();
    // The last is unfinished or empty; the first can be cut.
    lines.pop();
    for line in lines.iter().skip(usize::from(!whole_file)).rev() {
        let has = |word: &[u8]| memchr::memmem::find(line, word).is_some();
        if !(out["mode"].is_null() && has(b"\"permissionMode\"")
            || out["model"].is_null() && has(b"\"type\":\"assistant\""))
        {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if out["mode"].is_null() && record["permissionMode"].is_string() {
            out["mode"] = record["permissionMode"].clone();
        }
        let model = &record["message"]["model"];
        if out["model"].is_null()
            && record["type"] == "assistant"
            && model.as_str().is_some_and(|name| !name.starts_with('<'))
        {
            out["model"] = model.clone();
            out["effort"] = record["effort"].clone();
            let usage = &record["message"]["usage"];
            let used: u64 = [
                "input_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
                "output_tokens",
            ]
            .iter()
            .filter_map(|key| usage[*key].as_u64())
            .sum();
            out["used"] = json!(used);
        }
        if !out["mode"].is_null() && !out["model"].is_null() {
            break;
        }
    }
    out
}

type Stamp = (PathBuf, u64, SystemTime, Option<SystemTime>);

/// The measure of a Codex chat, or what a Claude session says of itself.
fn saved(path: &Path, id: &str, claude: bool) -> Value {
    use std::{
        collections::VecDeque,
        sync::{LazyLock, Mutex},
    };
    static CACHE: LazyLock<Mutex<VecDeque<(Stamp, Value)>>> = LazyLock::new(Default::default);
    let read = || -> Option<Value> {
        let mut file = File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        let stamp = (
            path.to_owned(),
            meta.len(),
            meta.modified().ok()?,
            meta.created().ok(),
        );
        if let Some((_, value)) = CACHE.lock().ok()?.iter().find(|(key, _)| key == &stamp) {
            return Some(value.clone());
        }
        let start = meta.len().saturating_sub(TAIL_BYTES);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut bytes = vec![0; (meta.len() - start) as usize];
        file.read_exact(&mut bytes).ok()?;
        let after = file.metadata().ok()?;
        if after.len() != meta.len()
            || after.modified().ok()? != stamp.2
            || after.created().ok() != stamp.3
        {
            return None;
        }
        let value = if claude {
            said(&bytes, start == 0)
        } else {
            tail_meter(&bytes, start == 0, id)
        };
        let mut cache = CACHE.lock().ok()?;
        cache.retain(|(old, _)| old.0 != path);
        cache.push_front((stamp, value.clone()));
        cache.truncate(16);
        Some(value)
    };
    read().unwrap_or(Value::Null)
}

pub fn read(id: &str, state: &Value) -> Value {
    // Membership, archived/type exclusions and canonical path are revalidated
    // before every cache lookup; metadata is never read from a caller's path.
    let Some(path) = crate::data::Rollout::source_path(id) else {
        return Value::Null;
    };
    let claude = crate::data::claude::find(id).is_some();
    prefer_live(state, || {
        if claude {
            Value::Null
        } else {
            saved(&path, id, false)
        }
    })
}

/// The context, and how the chat runs. A chat that cannot be controlled from
/// here has no live state, but its files say the same.
pub fn seen(id: &str, state: &Value, access: &Value) -> (Value, Value) {
    let context = read(id, state);
    let word = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let (mut model, mut effort) = (word(&state["model"]), word(&state["effort"]));
    let now = &access["now"];
    let chosen = access["choices"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| !now.is_null() && row["id"] == *now));
    let mut mode = chosen.map_or(String::new(), |row| word(&row["name"]));
    let mut goal = word(&state["goal"]["objective"]);
    let mut used = Value::Null;
    if let Some(row) = crate::data::claude::find(id) {
        let said = saved(&row.path, id, true);
        let either = |old: String, new: &str| if old.is_empty() { new.to_owned() } else { old };
        // The card is what was picked; the last reply is what it ran as.
        model = either(either(model, &row.model), &word(&said["model"]));
        effort = either(either(effort, &row.effort), &word(&said["effort"]));
        let kept = either(either(word(now), &row.permission), &word(&said["mode"]));
        if mode.is_empty() && !kept.is_empty() {
            mode = crate::claude_host::access_name(&kept).to_owned();
        }
        used = said["used"].clone();
    } else {
        if model.is_empty() {
            (model, effort) = crate::data::thread_model(id).unwrap_or_default();
        }
        if mode.is_empty() {
            mode = crate::data::thread_access(id)
                .map_or(String::new(), |(_, sandbox)| reach(&sandbox).to_owned());
        }
        if goal.is_empty() {
            goal = crate::data::thread_goal(id).unwrap_or_default();
        }
    }
    (
        context,
        json!({"model":model,"effort":effort,"access":mode,"goal":goal,"used":used}),
    )
}

/// What a sandbox of Codex lets a chat change.
fn reach(sandbox: &Value) -> &'static str {
    let writes = sandbox["file_system"]["entries"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|row| row["access"] == "write"));
    match sandbox["type"].as_str() {
        Some("disabled" | "danger-full-access") => "Toàn quyền",
        Some("workspace-write") => "Sửa trong thư mục",
        Some("managed") if writes => "Sửa trong thư mục",
        Some("managed" | "read-only") => "Không sửa tệp",
        _ => "",
    }
}

fn prefer_live(state: &Value, saved: impl FnOnce() -> Value) -> Value {
    let usage = &state["observed"]["token_usage"];
    meter(&usage["last"], &usage["model_context_window"], false).unwrap_or_else(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(records: &[Value]) -> Vec<u8> {
        records
            .iter()
            .map(|value| format!("{value}\n"))
            .collect::<String>()
            .into_bytes()
    }
    #[test]
    fn a_claude_session_says_how_it_runs() {
        let bytes = rows(&[
            json!({"type":"permission-mode","permissionMode":"bypassPermissions"}),
            json!({"type":"assistant","effort":"high","message":{"model":"claude-opus-5-6",
                "usage":{"input_tokens":2,"cache_read_input_tokens":90,"output_tokens":8}}}),
            json!({"type":"assistant","message":{"model":"<synthetic>"}}),
        ]);
        assert_eq!(
            said(&bytes, true),
            json!({"mode":"bypassPermissions","model":"claude-opus-5-6","effort":"high","used":100})
        );
    }
    #[test]
    fn a_sandbox_is_named_by_what_it_lets_be_changed() {
        let managed = |access: &str| json!({"type":"managed","file_system":{"entries":[{"access":"read"},{"access":access}]}});
        assert_eq!(reach(&managed("read")), "Không sửa tệp");
        assert_eq!(reach(&managed("write")), "Sửa trong thư mục");
        assert_eq!(reach(&json!({"type":"disabled"})), "Toàn quyền");
    }
    fn event(input: u64, total: u64, window: u64) -> Value {
        json!({"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":input,"total_tokens":total},"total_token_usage":{"total_tokens":99999999},"model_context_window":window}}})
    }

    #[test]
    fn context_tail_uses_latest_snapshot_not_cumulative_totals() {
        assert_eq!(
            tail_meter(
                &rows(&[event(10, 12, 100), event(20, 25, 100)]),
                true,
                "one"
            ),
            json!({"used":25,"window":100})
        );
        assert_eq!(
            tail_meter(&rows(&[event(0, 37, 100)]), true, "one"),
            json!({"used":37,"window":100})
        );
        assert_eq!(
            tail_meter(&rows(&[event(0, 0, 100)]), true, "one"),
            json!({"used":0,"window":100})
        );
    }

    #[test]
    fn context_compaction_and_unknown_window_do_not_reuse_old_measurement() {
        assert_eq!(
            tail_meter(
                &rows(&[event(80, 90, 100), json!({"type":"compacted","payload":{}})]),
                true,
                "one"
            ),
            Value::Null
        );
        assert_eq!(
            tail_meter(&rows(&[event(80, 90, 100), event(0, 1, 0)]), true, "one"),
            Value::Null
        );
        assert_eq!(
            tail_meter(
                &rows(&[json!({"type":"compacted"}), event(5, 8, 100)]),
                true,
                "one"
            ),
            json!({"used":8,"window":100})
        );
    }

    #[test]
    fn context_raw_records_reject_other_threads_and_require_explicit_window() {
        let raw = json!({"type":"token_usage_record","payload":{"thread_id":"one","usage":{"input_tokens":31,"total_tokens":35},"model_context_window":100,"thread_token_usage":{"total_tokens":1000000}}});
        assert_eq!(
            tail_meter(&rows(&[raw.clone()]), true, "one"),
            json!({"used":35,"window":100})
        );
        assert_eq!(
            tail_meter(&rows(&[raw.clone()]), true, "other"),
            Value::Null
        );
        let mut missing = raw;
        missing["payload"]
            .as_object_mut()
            .unwrap()
            .remove("model_context_window");
        assert_eq!(tail_meter(&rows(&[missing]), true, "one"), Value::Null);
    }

    #[test]
    fn context_incomplete_record_is_not_a_new_snapshot() {
        let mut bytes = rows(&[event(10, 12, 100)]);
        bytes.extend_from_slice(event(80, 90, 100).to_string().as_bytes());
        assert_eq!(
            tail_meter(&bytes, true, "one"),
            json!({"used":12,"window":100})
        );
        assert_eq!(
            tail_meter(&rows(&[event(10, 12, 100)]), false, "one"),
            Value::Null
        );
        assert_eq!(
            meter(
                &json!({"inputTokens":0,"totalTokens":42}),
                &json!(100),
                false
            ),
            Some(json!({"used":42,"window":100}))
        );
    }

    #[test]
    fn context_saved_cache_refreshes_after_a_turn_and_stops_at_compaction() {
        use std::io::Write;
        let path =
            std::env::temp_dir().join(format!("claudex-context-{}.jsonl", uuid::Uuid::new_v4()));
        std::fs::write(&path, rows(&[event(10, 12, 100)])).unwrap();
        assert_eq!(saved(&path, "one", false), json!({"used":12,"window":100}));
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(&rows(&[event(20, 25, 100)])).unwrap();
        file.flush().unwrap();
        assert_eq!(saved(&path, "one", false), json!({"used":25,"window":100}));
        file.write_all(&rows(&[json!({"type":"compacted"})]))
            .unwrap();
        file.flush().unwrap();
        assert_eq!(saved(&path, "one", false), Value::Null);
        drop(file);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn context_live_notification_wins_before_the_saved_record_is_flushed() {
        let state = json!({"observed":{"token_usage":{"last":{"inputTokens":222506,"totalTokens":222551},"total":{"totalTokens":99999999},"model_context_window":258400}}});
        assert_eq!(
            prefer_live(&state, || panic!(
                "live observation must not read an unknown or older tail"
            )),
            json!({"used":222551,"window":258400})
        );
        assert_eq!(
            prefer_live(&Value::Null, || json!({"used":12,"window":100})),
            json!({"used":12,"window":100})
        );
    }
}
