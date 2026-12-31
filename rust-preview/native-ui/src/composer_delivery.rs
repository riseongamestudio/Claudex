//! A reconnect before submission is transport work, not a second user send.
//! Never retry a write whose result is unknown, even if its reply was lost.
use super::*;
const UNKNOWN_SEND: &str = "claudex:unconfirmed:Chưa xác nhận được tin nhắn.";
const BACKOFF_MS: &[u64] = &[
    180, 420, 800, 1500, 2500, 4000, 6000, 8500, 12000, 15000, 18000,
];
const LOOKUP_MS: &[u64] = &[150, 400, 1000, 2000, 4000, 7000, 10000];
#[derive(Debug, PartialEq)]
enum Delivery {
    Sent,
    Retry,
    Refused(String),
    Check,
}

fn disposition(reply: &Value, id: &str, op: &str) -> Delivery {
    if reply["thread"] != id || reply["operation"] != op {
        return Delivery::Check;
    }
    match reply["receipt"].as_str() {
        Some("accepted") => Delivery::Sent,
        Some("rejected") => Delivery::Refused(
            reply["error"]
                .as_str()
                .unwrap_or("Tin nhắn bị từ chối.")
                .into(),
        ),
        None if reply["may_have_sent"] == false && reply["retryable"] == true => Delivery::Retry,
        _ => Delivery::Check,
    }
}

fn run(
    mut attempt: impl FnMut() -> Delivery,
    mut lookup: impl FnMut() -> Option<String>,
    mut wait: impl FnMut(Duration),
) -> Result<bool, String> {
    let start = std::time::Instant::now();
    for step in 0.. {
        match attempt() {
            Delivery::Sent => return Ok(true),
            Delivery::Refused(reason) => return Err(reason),
            Delivery::Retry => {
                let Some(delay) = BACKOFF_MS
                    .get(step)
                    .filter(|_| start.elapsed() < Duration::from_secs(75))
                else {
                    return Ok(false);
                };
                wait(Duration::from_millis(*delay));
            }
            Delivery::Check => {
                for ms in LOOKUP_MS {
                    wait(Duration::from_millis(*ms));
                    match lookup().as_deref() {
                        Some("accepted") => return Ok(true),
                        Some("rejected") => return Err("Tin nhắn bị từ chối.".into()),
                        _ => {}
                    }
                }
                return Err(UNKNOWN_SEND.into());
            }
        }
    }
    unreachable!()
}
/// A continued send is bound to the same type of owner, normalized body
/// and selected files. This value is local and contains no message text.
pub(super) fn seal(class: &str, payload: &str, files: &[PathBuf]) -> Result<String, String> {
    let mut identity = Vec::new();
    for path in files {
        let file = std::fs::symlink_metadata(path).map_err(|_| "Thiếu tệp đính kèm.")?;
        if !file.is_file() {
            return Err("Tệp đính kèm đã đổi.".into());
        }
        let modified = file
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|t| t.as_nanos().to_string());
        identity.push((file.len(), modified));
    }
    Ok(fingerprint(&json!([class, payload, identity]).to_string()))
}

pub(super) fn owner(relay: &Relay) -> &'static str {
    if relay.claude {
        "claude"
    } else if relay.worker.is_some() {
        "worker"
    } else {
        "desktop"
    }
}

fn route_for(kind: &str, managed: bool) -> &'static str {
    match kind {
        "Claude" | "Claude CLI" => "claude",
        "Desktop" if !managed => "desktop",
        _ => "worker",
    }
}

/// None is accepted, Some(seal) is a proven pre-dispatch outage. Unknown
/// writes never enter the durable queue.
pub fn send_composed(
    id: &str,
    op: &str,
    text: &str,
    files: &[PathBuf],
    kind: &str,
    behind_deferred: bool,
) -> Result<Option<String>, String> {
    valid_thread(id)?;
    operation(&json!({"operation":op}))?;
    // Read selected attachments exactly once. A reconnect must not change the
    // bytes or identity of the outstanding send.
    let body = host::local_body(text, &host::local_files(files)?)?;
    let payload = body.to_string();
    let route = route_for(kind, managed_worker::listed(id));
    let initial = seal(route, &payload, files)?;
    // A previous tap may already be in the durable queue. Keep the per-chat
    // order even when the relay has just come back for this second tap.
    if behind_deferred {
        return Ok(Some(initial));
    }
    let db = ledger()?;
    let sent = run(
        || {
            let result = (|| {
                let relay = Relay::of(id)?;
                if owner(&relay) != route {
                    if route == "worker" && owner(&relay) == "desktop" {
                        // A disappearing owner record during a worker restart
                        // grants no permission to write via the desktop relay.
                        return Err(managed_worker::UNAVAILABLE.into());
                    }
                    return Err("Phiên đã chuyển sang ứng dụng khác.".to_string());
                }
                let state = relay.state(id)?;
                if state["epoch"] != relay.epoch {
                    return Err("Kết nối đã thay đổi. Thao tác chưa gửi.".into());
                }
                perform(id, op, &relay.epoch, "/v1/message", body.clone(), &payload)
            })();
            match result {
                Ok(reply) => disposition(&reply, id, op),
                Err(reason) => match receipt(&db, id, op) {
                    Ok(None) if transient_before_write(&reason) => Delivery::Retry,
                    Ok(None) => Delivery::Refused(reason),
                    Ok(Some(s)) if s == "accepted" => Delivery::Sent,
                    Ok(Some(s)) if s == "rejected" => Delivery::Refused(reason),
                    _ => Delivery::Check,
                },
            }
        },
        || reconcile_receipt(&db, id, op).ok().flatten(),
        std::thread::sleep,
    )?;
    Ok((!sent).then_some(initial))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn worker_takeover_keeps_its_private_route_even_with_a_desktop_label() {
        assert_eq!(route_for("Desktop", true), "worker");
        assert_eq!(route_for("Desktop", false), "desktop");
        assert_eq!(route_for("Claude CLI", false), "claude");
        assert_eq!(route_for("CLI", false), "worker");
        assert_eq!(route_for("Agent", true), "worker");
    }
    #[test]
    fn reconnects_before_writing_and_submits_once() {
        let mut calls = 0;
        let mut waits = vec![];
        let r = run(
            || {
                calls += 1;
                if calls < 5 {
                    Delivery::Retry
                } else {
                    Delivery::Sent
                }
            },
            || panic!("no ambiguous write"),
            |ms| waits.push(ms),
        );
        assert_eq!(r, Ok(true));
        assert_eq!((calls, waits.len()), (5, 4));
    }
    #[test]
    fn prolonged_outage_defers_only_a_proven_unwritten_send() {
        let mut attempts = 0;
        let result = run(
            || {
                attempts += 1;
                Delivery::Retry
            },
            || panic!("not a write"),
            |_| {},
        );
        assert_eq!(result, Ok(false));
        assert_eq!(attempts, BACKOFF_MS.len() + 1);
        assert_ne!(
            seal("desktop", "a", &[]).unwrap(),
            seal("claude", "a", &[]).unwrap()
        );
        assert_ne!(
            seal("desktop", "a", &[]).unwrap(),
            seal("desktop", "b", &[]).unwrap()
        );
    }
    #[test]
    fn lost_ack_polls_even_if_first_receipt_is_absent_and_never_replays() {
        let mut calls = 0;
        let mut polls = 0;
        let r = run(
            || {
                calls += 1;
                Delivery::Check
            },
            || {
                polls += 1;
                match polls {
                    1 => None,
                    2 => Some("uncertain".into()),
                    _ => Some("accepted".into()),
                }
            },
            |_| {},
        );
        assert_eq!(r, Ok(true));
        assert_eq!((calls, polls), (1, 3));
    }
    #[test]
    fn unknown_write_and_rejection_do_not_replay() {
        for uncertain in [false, true] {
            let mut calls = 0;
            let r = run(
                || {
                    calls += 1;
                    if uncertain {
                        Delivery::Check
                    } else {
                        Delivery::Refused("denied".into())
                    }
                },
                || None,
                |_| {},
            );
            assert_eq!(calls, 1);
            assert_eq!(
                r.unwrap_err(),
                if uncertain { UNKNOWN_SEND } else { "denied" }
            );
        }
    }
    #[test]
    fn safe_retry_needs_positive_no_write_and_matching_operation() {
        let r = retry_reply("chat", "one", CLAUDE_OFF);
        assert!(matches!(disposition(&r, "chat", "one"), Delivery::Retry));
        assert_eq!(disposition(&r, "chat", "two"), Delivery::Check);
        assert_eq!(disposition(&r, "other", "one"), Delivery::Check);
        for state in ["uncertain", "inspected"] {
            let mut other = r.clone();
            other["receipt"] = json!(state);
            assert_eq!(disposition(&other, "chat", "one"), Delivery::Check);
        }
        let mut other = r.clone();
        other["may_have_sent"] = Value::Null;
        assert_eq!(disposition(&other, "chat", "one"), Delivery::Check);
        let mut other = r;
        other["receipt"] = json!("rejected");
        assert!(matches!(
            disposition(&other, "chat", "one"),
            Delivery::Refused(_)
        ));
    }
}
