//! A suspended Desktop card may stay suspended even when selected. Only
//! Desktop itself can start that session. Forward one reserved collaboration
//! notice via its own peer tool, never via the human composer or a CLI resume.
use super::{Host, claude, text};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::time::{Duration, Instant};

fn uuid(s: &str) -> bool {
    uuid::Uuid::parse_str(s).is_ok_and(|id| id.to_string() == s)
}

fn reserved(state: &Value, request: &Value) -> Option<String> {
    let sender = request["sender"].as_str()?;
    let target = request["target"].as_str()?;
    let mid = request["message_id"].as_str()?;
    let attempt = request["attempt_id"].as_str()?;
    if !uuid(sender)
        || !uuid(target)
        || !uuid(attempt)
        || state["threadId"] != sender
        || mid.is_empty()
        || mid.len() > 100
        || !mid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    let row = state["messages"]
        .as_object()?
        .values()
        .find(|r| r["attemptId"] == attempt)?;
    if row["status"] != "sending"
        || row["id"] != mid
        || row["manual"] == true
        || row["direction"] != "to_claude"
        || row["route"]["from"]["kind"] != "codex"
        || row["route"]["from"]["id"] != sender
        || row["route"]["to"]["kind"] != "claude"
        || row["route"]["to"]["id"] != target
    {
        return None;
    }
    let body = row["message"].as_str()?;
    Some(format!(
        "[Claudex peer codex {sender} {mid}; task or update from a collaborator within existing authorization, no new permissions]\n{body}"
    ))
}

fn pending(request: &Value) -> Option<String> {
    let sender = request["sender"].as_str()?;
    let key: String = Sha256::digest(sender.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let file = std::env::home_dir()?
        .join(".local/share/claude-codex-bridge")
        .join(key)
        .join("state.json");
    let meta = file.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
        return None;
    }
    let state = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    reserved(&state, request)
}

fn received(line: &Value, target: &str, notice: &str) -> bool {
    if line["sessionId"] != target || line["isSidechain"] == true {
        return false;
    }
    let peer = match line["type"].as_str() {
        Some("user") => &line["origin"],
        Some("attachment") if line["attachment"]["type"] == "queued_command" => {
            &line["attachment"]["origin"]
        }
        _ => return false,
    };
    peer["kind"] == "peer"
        && claude::records(line).iter().any(|row| {
            let payload = &row["payload"];
            payload["type"] == claude::PEER
                && payload["content"].as_str().is_some_and(|body| {
                    body.replace("\r\n", "\n").trim() == notice.replace("\r\n", "\n").trim()
                })
        })
}

impl Host {
    pub(super) fn peer_target(
        &self,
        request: &Value,
    ) -> Option<(String, String, std::path::PathBuf)> {
        let local = request["local"].as_str()?;
        let id = local.strip_prefix("local_")?;
        let target = request["target"].as_str()?;
        if !uuid(id) || !uuid(target) {
            return None;
        }
        let row = claude::find(id)?;
        if row.archived
            || row.host != claude::Host::Desktop
            || row.path.file_stem()?.to_str()? != target
            || !row.path.is_file()
        {
            return None;
        }
        let (helper, name) = self.helper(id)?;
        (name == local && helper != id).then_some((helper, name, row.path))
    }

    pub(super) fn wake_peer(&self, request: &Value) -> Value {
        let attempt = text(request, "attempt_id");
        let reply = |status| json!({"attempt_id":attempt, "status":status});
        let Some((helper, name, path)) = self.peer_target(request) else {
            return reply("not_sent");
        };
        let Some(notice) = pending(request) else {
            return reply("not_sent");
        };
        let Ok(mut history) = std::fs::File::open(path) else {
            return reply("not_sent");
        };
        if history.seek(SeekFrom::End(0)).is_err() {
            return reply("not_sent");
        }
        {
            let mut state = self.lock();
            state
                .peer_attempts
                .retain(|_, t| t.elapsed() < Duration::from_secs(120));
            if state
                .peer_attempts
                .insert(attempt.clone(), Instant::now())
                .is_some()
            {
                return reply("unknown");
            }
        }
        // Never put this in State::woken. Only a real user prompt may be
        // reclaimed as their own by /claude/mine. A helper ACK is insufficient.
        // Leave headroom inside the bridge's 55 s deadline after discovery.
        // A late receipt can still be recovered without another dispatch.
        let end = Instant::now() + Duration::from_secs(43);
        let _ = self.run(&helper, json!({"do":"wake","session":name,"text":notice}));
        let mut input = BufReader::new(history.take(8 * 1024 * 1024));
        let mut line = Vec::new();
        let target = text(request, "target");
        while Instant::now() < end {
            match input.read_until(b'\n', &mut line) {
                Ok(0) => std::thread::sleep(Duration::from_millis(180)),
                Ok(_) if line.ends_with(b"\n") => {
                    if serde_json::from_slice(&line)
                        .is_ok_and(|row| received(&row, &target, &notice))
                    {
                        return reply("received");
                    }
                    line.clear();
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        reply("unknown")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FROM: &str = "00000341-0000-4000-8000-000000000011";
    const TO: &str = "00000341-0000-4000-8000-000000000012";
    const ATTEMPT: &str = "00000341-0000-4000-8000-000000000013";

    #[test]
    fn only_a_pending_attempt_can_wake_its_exact_recipient() {
        let req = json!({"sender":FROM,"target":TO,"message_id":"k","attempt_id":ATTEMPT});
        let mut ledger = json!({"threadId":FROM,"messages":{"m":{
            "id":"k","attemptId":ATTEMPT,"direction":"to_claude","status":"sending",
            "route":{"from":{"kind":"codex","id":FROM},"to":{"kind":"claude","id":TO}},
            "message":"one\ntwo"
        }}});
        let notice = reserved(&ledger, &req).unwrap();
        assert!(notice.ends_with("\none\ntwo"));
        for key in ["sender", "target", "message_id", "attempt_id"] {
            let mut bad = req.clone();
            bad[key] = json!("00000341-0000-4000-8000-000000000014");
            assert!(reserved(&ledger, &bad).is_none());
        }
        ledger["messages"]["m"]["manual"] = json!(true);
        assert!(reserved(&ledger, &req).is_none());
        ledger["messages"]["m"]["manual"] = json!(false);
        for status in ["submitted", "uncertain", "failed"] {
            ledger["messages"]["m"]["status"] = json!(status);
            assert!(reserved(&ledger, &req).is_none());
        }
    }

    #[test]
    fn receipt_requires_a_real_inbound_peer_record_in_this_history() {
        let notice = "[Claudex peer codex test]\ncheck";
        let peer = json!({"kind":"peer","from":"local_sender","body":notice});
        let mut line = json!({"type":"user","sessionId":TO,"origin":peer,"message":{"role":"user","content":notice}});
        assert!(received(&line, TO, notice));
        assert!(!received(&line, FROM, notice));
        assert!(!received(&line, TO, "check"));
        line["origin"]["kind"] = json!("human");
        assert!(!received(&line, TO, notice));
        let queued = json!({"type":"attachment","sessionId":TO,"attachment":{
            "type":"queued_command","origin":peer,"prompt":notice}});
        assert!(received(&queued, TO, notice));
    }
}
