//! Reconcile an outgoing tool result with actual Claude history. The sender's
//! rollout is immutable: a timeout there may be followed by a real delivery.
use super::{Row, claude, communications::bridge_origin};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant, SystemTime},
};

fn uuid(s: &str) -> bool {
    uuid::Uuid::parse_str(s).is_ok_and(|id| id.to_string() == s)
}

fn matches(line: &Value, target: &str, notice: &str, queued: bool, at: i64) -> bool {
    if line["sessionId"] != target || line["isSidechain"] == true {
        return false;
    }
    let payload = match line["type"].as_str() {
        Some("user") => line,
        Some("attachment") if line["attachment"]["type"] == "queued_command" => &line["attachment"],
        _ => return false,
    };
    let origin = &payload["origin"];
    let equal = |s: &str| s.replace("\r\n", "\n") == notice.replace("\r\n", "\n");
    if !queued {
        return origin["kind"] == "peer"
            && (origin["body"].as_str().is_some_and(equal)
                || origin["members"].as_array().is_some_and(|rows| {
                    rows.iter().any(|v| v["body"].as_str().is_some_and(equal))
                }));
    }
    // Older busy inboxes assign a different delivery_id on the Claude side.
    // Require a unique route, actual plugin provenance and a narrow time match.
    if origin["kind"] != "plugin"
        || origin["name"] != "bridge-claude-codex"
        || origin["asUser"] == true
    {
        return false;
    }
    let Some(when) = line["timestamp"]
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
    else {
        return false;
    };
    if !(0..=60_000).contains(&when.timestamp_millis().saturating_sub(at)) {
        return false;
    }
    let content = if line["type"] == "user" {
        &payload["message"]["content"]
    } else {
        &payload["prompt"]
    };
    content.as_str().is_some_and(equal)
        || content.as_array().is_some_and(|parts| {
            parts.len() == 1
                && parts[0]["type"] == "text"
                && parts[0]["text"].as_str().is_some_and(equal)
        })
}

// A session can be several GiB. Seek near the timestamp for older receipts;
// steady-state checks consume only appended complete lines, never the whole log.
const WINDOW: u64 = 8 * 1024 * 1024;
fn near(file: &mut File, mut hi: u64, at: i64) -> std::io::Result<u64> {
    let mut lo = 0;
    while hi - lo > WINDOW / 2 {
        let mid = lo + (hi - lo) / 2;
        file.seek(SeekFrom::Start(mid))?;
        // The midpoint can be inside an image larger than the search
        // window. Skip that line without buffering it or abandoning the seek.
        let mut input = BufReader::new((&mut *file).take(WINDOW * 4));
        input.skip_until(b'\n')?;
        let mut line = Vec::new();
        let mut stamp = None;
        for _ in 0..6 {
            line.clear();
            if input.read_until(b'\n', &mut line)? == 0 {
                break;
            }
            if let Some(ts) = serde_json::from_slice::<Value>(&line)
                .ok()
                .and_then(|v| chrono::DateTime::parse_from_rfc3339(v["timestamp"].as_str()?).ok())
            {
                stamp = Some(ts.timestamp_millis());
                break;
            }
        }
        match stamp {
            Some(t) if t < at.saturating_sub(1000) => lo = mid,
            Some(_) => hi = mid,
            None => return Ok(hi.saturating_sub(WINDOW)),
        }
    }
    Ok(lo.saturating_sub(512 * 1024))
}

fn scan(
    file: &mut File,
    start: u64,
    len: u64,
    target: &str,
    notice: &str,
    queued: bool,
    at: i64,
) -> std::io::Result<(bool, u64)> {
    file.seek(SeekFrom::Start(start))?;
    let mut input =
        BufReader::with_capacity(65536, file.take(len.saturating_sub(start).min(WINDOW)));
    let mut offset = start;
    let mut line = Vec::new();
    while input.read_until(b'\n', &mut line)? > 0 {
        if line.last() != Some(&b'\n') {
            break;
        }
        offset += line.len() as u64;
        if memchr::memmem::find(&line, b"\"origin\"").is_some()
            && serde_json::from_slice::<Value>(&line)
                .is_ok_and(|v| matches(&v, target, notice, queued, at))
        {
            return Ok((true, offset));
        }
        line.clear();
    }
    Ok((false, offset))
}

#[derive(Clone)]
struct Check {
    created: Option<SystemTime>,
    offset: u64,
    found: bool,
}
static CHECKS: LazyLock<Mutex<HashMap<[u8; 32], Check>>> = LazyLock::new(Default::default);
fn history(
    path: &Path,
    target: &str,
    notice: &str,
    queued: bool,
    at: i64,
    attempt: &str,
) -> Option<bool> {
    let mut file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let created = meta.created().ok();
    let len = meta.len();
    let key: [u8; 32] =
        Sha256::digest(serde_json::to_vec(&(target, attempt, notice, queued, at)).ok()?).into();
    let last = CHECKS
        .lock()
        .ok()?
        .get(&key)
        .cloned()
        .filter(|c| c.created == created && c.offset <= len);
    if let Some(c) = &last
        && (c.found || c.offset == len)
    {
        return Some(c.found);
    }
    // New receipts normally live at the end. Always inspect that part first
    // even when an old timestamp is missing or out of order after compaction.
    let start = last
        .as_ref()
        .map_or(len.saturating_sub(WINDOW), |c| c.offset);
    let (mut found, offset) = scan(&mut file, start, len, target, notice, queued, at).ok()?;
    if !found && last.is_none() && start > 0 {
        let earlier = near(&mut file, len, at).ok()?;
        if earlier < start {
            found = scan(&mut file, earlier, len, target, notice, queued, at)
                .ok()?
                .0;
        }
    }
    let mut checks = CHECKS.lock().ok()?;
    if checks.len() >= 2048 {
        checks.clear()
    }
    checks.insert(
        key,
        Check {
            created,
            offset,
            found,
        },
    );
    Some(found)
}

fn verify(sender: &str, target: &str, id: &str, body: Option<&str>) -> Option<bool> {
    if !uuid(sender) || !uuid(target) || id.is_empty() || id.len() > 100 {
        return None;
    }
    let key: String = Sha256::digest(sender.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let file = std::env::home_dir()?
        .join(".local/share/claude-codex-bridge")
        .join(key)
        .join("state.json");
    let meta = file.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > WINDOW {
        return None;
    }
    let ledger: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    if ledger["threadId"] != sender {
        return None;
    }
    let rows = ledger["messages"].as_object()?;
    let mut entries = rows.values().filter(|v| {
        v["id"] == id && v["route"]["from"]["id"] == sender && v["route"]["to"]["id"] == target
    });
    let row = entries.next()?;
    if entries.next().is_some()
        || row["direction"] != "to_claude"
        || row["manual"] == true
        || row["route"]["from"]["kind"] != "codex"
        || row["route"]["to"]["kind"] != "claude"
        || !matches!(row["status"].as_str(), Some("submitted" | "uncertain"))
    {
        return None;
    }
    let text = row["message"].as_str()?;
    if body.is_some_and(|b| b != text) {
        return None;
    }
    let queued = row["receipt"]["method"] == "claude_mod" && row["receipt"]["status"] == "queued";
    let at = row["createdAt"].as_i64()?;
    let notice = if queued {
        if rows.values().any(|r| {
            r["id"] != id
                && r["route"]["to"]["id"] == target
                && r["message"] == text
                && r["createdAt"]
                    .as_i64()
                    .is_some_and(|t| t.abs_diff(at) <= 60_000)
        }) || bridge_origin::origin(target, text)
            != Some(bridge_origin::Origin::Codex(sender.into()))
        {
            return None;
        }
        text.to_string()
    } else {
        format!(
            "[Claudex peer codex {sender} {id}; task or update from a collaborator within existing authorization, no new permissions]\n{text}"
        )
    };
    let (local, _) = claude::address(target)?;
    let session = claude::known(&local)?;
    if session.path.file_stem()?.to_str()? != target {
        return None;
    }
    history(
        &session.path,
        target,
        &notice,
        queued,
        at,
        row["attemptId"].as_str()?,
    )
}

pub(crate) fn confirmed(sender: &str, target: &str, id: &str, body: Option<&str>) -> bool {
    verify(sender, target, id, body) == Some(true)
}

#[derive(Default)]
pub(super) struct Pending {
    rows: Vec<(String, Row, Instant)>,
    last: Option<Instant>,
}
fn promote(row: &mut Row, id: &str) -> bool {
    let Ok(mut v) = serde_json::from_str::<Value>(&row.3) else {
        return false;
    };
    let (Some(sender), Some(to)) = (v["sender"].as_str(), v["recipient"].as_str()) else {
        return false;
    };
    if !confirmed(sender, to, id, Some(&row.1)) {
        return false;
    }
    v["status"] = json!("submitted");
    row.0 = "Đã gửi yêu cầu".into();
    row.3 = v.to_string();
    true
}
impl Pending {
    pub(super) fn track(&mut self, row: &mut Row, id: &str) {
        if promote(row, id) {
            return;
        }
        if row.1.len() > 128 * 1024 {
            return;
        }
        self.rows.retain(|(old, _, _)| old != id);
        if self.rows.len() >= 16 {
            self.rows.remove(0);
        }
        self.rows.push((id.into(), row.clone(), Instant::now()));
    }
    pub(super) fn refresh(&mut self, out: &mut Vec<Row>) {
        if self.rows.is_empty()
            || self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        self.last = Some(Instant::now());
        self.rows.retain_mut(|(id, row, start)| {
            if promote(row, id) {
                row.2 = "communication_update".into();
                out.push(row.clone());
                return false;
            }
            start.elapsed() < Duration::from_secs(300)
        });
    }
    pub(super) fn bytes(&self) -> usize {
        self.rows
            .iter()
            .map(|(id, r, _)| id.capacity() + r.1.capacity() + r.3.capacity())
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timeout_then_exact_peer_append_without_any_new_sender_event() {
        let path = std::env::temp_dir().join(format!("peer-{}.jsonl", uuid::Uuid::new_v4()));
        let attempt = uuid::Uuid::new_v4().to_string();
        let mut row =
            json!({"type":"user","sessionId":"dst","origin":{"kind":"peer","body":"original"}});
        std::fs::write(&path, format!("{row}\n")).unwrap();
        let seen = || history(&path, "dst", "late", false, 1, &attempt).unwrap();
        assert!(!seen());
        row["origin"]["body"] = json!("late");
        use std::io::Write;
        let mut out = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        write!(out, "{row}").unwrap();
        assert!(!seen());
        writeln!(out).unwrap();
        assert!(seen());
        assert!(seen());
        assert!(!matches(&row, "other", "late", false, 1));
        row["origin"]["kind"] = json!("human");
        assert!(!matches(&row, "dst", "late", false, 1));
        drop(out);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn busy_plugin_requires_the_right_session_source_body_and_time() {
        let mut row = json!({"sessionId":"dst","timestamp":"2026-01-01T00:00:01Z","type":"attachment",
            "attachment":{"type":"queued_command","prompt":"same","origin":{"kind":"plugin","name":"bridge-claude-codex"}}});
        let at = 1767225600000;
        assert!(matches(&row, "dst", "same", true, at));
        assert!(!matches(&row, "dst", "different", true, at));
        assert!(!matches(&row, "dst", "same", true, at + 2000));
        assert!(!matches(&row, "dst", "same", true, at - 60000));
        row["attachment"]["origin"]["name"] = json!("another");
        assert!(!matches(&row, "dst", "same", true, at));
    }
    #[test]
    #[ignore = "requires the sender ledger and the recipient history on this machine"]
    fn real_outgoing_receipts() {
        let sender = std::env::var("CLAUDEX_QA_PARENT").unwrap();
        let target = std::env::var("CLAUDEX_QA_TARGET").unwrap();
        claude::sessions();
        let ids = std::env::var("CLAUDEX_QA_MESSAGES").unwrap();
        for id in ids.split(',') {
            assert_eq!(verify(&sender, &target, id, None), Some(true), "{id}");
            assert!(!confirmed(&sender, &target, id, Some("mismatch")));
        }
    }
}
