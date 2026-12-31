use serde_json::{Value, json};
use std::time::Duration;

// A cold Desktop starts the session, then registers its inbox. That can
// take tens of seconds even on a healthy network.
const RETRY: [u64; 11] = [
    250, 750, 1500, 3000, 4500, 6000, 8000, 10000, 12000, 14000, 16000,
];
const RECEIPT: [u64; 6] = [250, 750, 1500, 3000, 5000, 8000];
const HOST_CHANGED: &str = "Máy tính đã thay đổi. Tin nhắn chưa gửi.";
const UNKNOWN: &str =
    "claudex:unconfirmed:Chưa xác nhận được tin nhắn. Đang chờ đối chiếu lịch sử.";

// Uploads can be restarted before dispatch; chat messages cannot. An Err from
// the transport has no reliable information about whether its write happened.
fn transient(error: &str) -> bool {
    let error = error.to_lowercase();
    [
        "kết nối",
        "chưa gửi được yêu cầu",
        "chưa xác nhận",
        "chưa rõ kết quả gửi",
        "thiếu dữ liệu",
        "timeout",
        "timed out",
        "connection",
        "disconnected",
        "closed",
        "unavailable",
        "broken pipe",
        "reconnect",
    ]
    .iter()
    .any(|part| error.contains(part))
        && !["thu hồi", "không hợp lệ", "chưa được bật", "xác thực"]
            .iter()
            .any(|part| error.contains(part))
}

// These errors are emitted locally by PeerLink only before opening the
// bidirectional QUIC stream. Errors during transmit/receive are ambiguous.
// Never apply the broad read/upload transient classifier to a chat write.
fn no_stream(error: &str) -> bool {
    matches!(
        error,
        "Không kết nối được với PC"
            | "Chưa gửi được yêu cầu"
            | "Không mở được kết nối từ xa"
            | "Không khởi tạo được kết nối từ xa"
    )
}

fn check(current: &impl Fn() -> bool, dispatched: bool) -> Result<(), String> {
    if current() {
        Ok(())
    } else {
        Err(if dispatched { UNKNOWN } else { HOST_CHANGED }.into())
    }
}

fn matching(value: &Value, thread: &str, operation: &str) -> bool {
    value["thread"] == thread && value["operation"] == operation
}

fn settled(value: &Value, thread: &str, operation: &str) -> Option<Result<(), String>> {
    if !matching(value, thread, operation) {
        return None;
    }
    match value["receipt"].as_str() {
        Some("accepted") => Some(Ok(())),
        Some("rejected") => Some(Err(value["error"]
            .as_str()
            .unwrap_or("Máy tính từ chối gửi tin.")
            .into())),
        _ => None,
    }
}

// Retain only a definite pre-write intent during longer outages. Back off
// to a low-frequency probe and let the user switch hosts between probes.
// Receipt polling is separate and can never produce a retry of the write.
fn backoff(attempt: usize, wait: &mut impl FnMut(Duration, bool)) {
    match RETRY.get(attempt) {
        Some(ms) => wait(Duration::from_millis(*ms), false),
        None => wait(Duration::from_secs(25), true),
    }
}

fn state(
    thread: &str,
    request: &mut impl FnMut(&Value) -> Result<Value, String>,
    current: &impl Fn() -> bool,
    wait: &mut impl FnMut(Duration, bool),
) -> Result<Value, String> {
    for attempt in 0.. {
        check(current, false)?;
        match request(&json!({"action":"state", "thread":thread})) {
            Ok(value) => {
                if let Some(error) = value["error"].as_str() {
                    if value["retryable"] != true {
                        return Err(error.into());
                    }
                } else if value["thread"] == thread
                    && value["epoch"]
                        .as_str()
                        .is_some_and(|epoch| !epoch.is_empty())
                {
                    return Ok(value);
                } else {
                    return Err("Máy tính trả về nhầm phiên hoặc thiếu định danh kết nối.".into());
                }
            }
            Err(error) if transient(&error) => {}
            Err(error) => return Err(error),
        }
        backoff(attempt, wait);
    }
    unreachable!()
}

/// One composer operation, through reconnects and late receipts. Only an
/// authenticated, matching reply proving no dispatch allows another send.
pub fn run(
    thread: &str,
    operation: &str,
    text: &str,
    mut request: impl FnMut(&Value) -> Result<Value, String>,
    mut upload: impl FnMut() -> Result<Vec<Value>, String>,
    current: impl Fn() -> bool,
    mut wait: impl FnMut(Duration, bool),
) -> Result<(), String> {
    if operation.is_empty() {
        return Err("Thiếu định danh tin nhắn.".into());
    }
    let mut fresh = state(thread, &mut request, &current, &mut wait)?;
    let files = {
        let mut attempt = 0;
        loop {
            check(&current, false)?;
            match upload() {
                Ok(files) => break files,
                Err(error) if transient(&error) => {
                    backoff(attempt, &mut wait);
                    attempt += 1;
                    fresh = state(thread, &mut request, &current, &mut wait)?;
                }
                Err(error) => return Err(error),
            }
        }
    };
    // Uploading a large file may outlive the desktop's connection epoch.
    if !files.is_empty() {
        fresh = state(thread, &mut request, &current, &mut wait)?;
    }
    let mut attempt = 0;
    loop {
        check(&current, false)?;
        let reply = request(&json!({
            "action":"send", "thread":thread, "operation":operation,
            "epoch":fresh["epoch"], "goal":fresh["goal"], "text":text, "files":files
        }));
        if let Some(done) = reply
            .as_ref()
            .ok()
            .and_then(|v| settled(v, thread, operation))
        {
            return done;
        }
        if let Err(error) = &reply
            && no_stream(error)
        {
            backoff(attempt, &mut wait);
            attempt += 1;
            fresh = state(thread, &mut request, &current, &mut wait)?;
            continue;
        }
        if let Ok(value) = &reply
            && matching(value, thread, operation)
            && value["may_have_sent"] == false
        {
            let error = value["error"].as_str().unwrap_or("Máy tính chưa gửi tin.");
            if value["retryable"] != true {
                return Err(error.into());
            }
            backoff(attempt, &mut wait);
            attempt += 1;
            fresh = state(thread, &mut request, &current, &mut wait)?;
            continue;
        }
        // No text replay after a missing/uncertain ACK, including when the
        // ledger currently has no entry: an earlier write can still arrive.
        for delay in RECEIPT {
            check(&current, true)?;
            wait(Duration::from_millis(delay), false);
            check(&current, true)?;
            if let Ok(value) = request(&json!({
                "action":"receipt", "thread":thread, "operation":operation
            })) && let Some(done) = settled(&value, thread, operation)
            {
                return done;
            }
        }
        return Err(UNKNOWN.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        collections::VecDeque,
    };

    struct Peer {
        replies: RefCell<VecDeque<(&'static str, Result<Value, String>)>>,
        calls: RefCell<Vec<Value>>,
        uploads: RefCell<VecDeque<Result<Vec<Value>, String>>>,
        waits: RefCell<Vec<Duration>>,
        current: Cell<bool>,
        switch_on: Cell<Option<&'static str>>,
    }

    impl Peer {
        fn new(replies: Vec<(&'static str, Result<Value, String>)>) -> Self {
            Self {
                replies: RefCell::new(replies.into()),
                calls: RefCell::new(Vec::new()),
                uploads: RefCell::new(VecDeque::new()),
                waits: RefCell::new(Vec::new()),
                current: Cell::new(true),
                switch_on: Cell::new(None),
            }
        }

        fn run(&self) -> Result<(), String> {
            let result = run(
                "thread-a",
                "operation-a",
                "one message",
                |body| {
                    let (action, reply) = self
                        .replies
                        .borrow_mut()
                        .pop_front()
                        .expect("unexpected request (possible blind resend)");
                    assert_eq!(body["action"], action);
                    assert_eq!(body["thread"], "thread-a");
                    if action != "state" {
                        assert_eq!(body["operation"], "operation-a");
                    }
                    if self.switch_on.get() == Some(action) {
                        self.current.set(false);
                    }
                    self.calls.borrow_mut().push(body.clone());
                    reply
                },
                || {
                    self.uploads
                        .borrow_mut()
                        .pop_front()
                        .unwrap_or_else(|| Ok(vec![]))
                },
                || self.current.get(),
                |duration, parked| {
                    assert_eq!(parked, duration >= Duration::from_secs(25));
                    self.waits.borrow_mut().push(duration);
                },
            );
            assert!(
                self.replies.borrow().is_empty(),
                "expected requests missing"
            );
            result
        }

        fn sends(&self) -> Vec<Value> {
            self.calls
                .borrow()
                .iter()
                .filter(|v| v["action"] == "send")
                .cloned()
                .collect()
        }
    }

    fn state_reply(epoch: &str) -> Result<Value, String> {
        Ok(json!({"thread":"thread-a", "epoch":epoch, "goal":null}))
    }

    fn receipt(status: Value) -> Result<Value, String> {
        Ok(json!({"thread":"thread-a", "operation":"operation-a", "receipt":status}))
    }

    fn safe_retry() -> Result<Value, String> {
        Ok(json!({"thread":"thread-a", "operation":"operation-a",
            "error":"reconnecting", "retryable":true, "may_have_sent":false}))
    }

    #[test]
    fn reconnects_before_send_without_user_retry() {
        let peer = Peer::new(vec![
            ("state", Err("Không kết nối được với PC".into())),
            ("state", Err("connection closed".into())),
            ("state", state_reply("fresh")),
            ("send", receipt(json!("accepted"))),
        ]);
        assert!(peer.run().is_ok());
        assert_eq!(peer.sends().len(), 1);
        assert_eq!(peer.waits.borrow().len(), 2);
    }

    #[test]
    fn upload_loss_recovers_before_dispatch_and_refreshes_epoch() {
        let peer = Peer::new(vec![
            ("state", state_reply("old")),
            ("state", state_reply("recovered")),
            ("state", state_reply("latest")),
            ("send", receipt(json!("accepted"))),
        ]);
        peer.uploads.borrow_mut().extend([
            Err("Chưa rõ kết quả gửi. Kiểm tra biên nhận trên PC; không gửi lại tự động.".into()),
            Ok(vec![
                json!({"upload":"file-a","name":"sample.txt","image":false}),
            ]),
        ]);
        assert!(peer.run().is_ok());
        assert_eq!(peer.sends()[0]["epoch"], "latest");
        assert_eq!(peer.sends()[0]["files"][0]["upload"], "file-a");
    }

    #[test]
    fn dropped_send_ack_accepts_late_receipt_without_resending() {
        let peer = Peer::new(vec![
            ("state", state_reply("epoch")),
            ("send", Err("connection closed".into())),
            ("receipt", Err("unavailable".into())),
            ("receipt", receipt(Value::Null)),
            ("receipt", receipt(json!("uncertain"))),
            ("receipt", receipt(json!("accepted"))),
        ]);
        assert!(peer.run().is_ok());
        assert_eq!(peer.sends().len(), 1);
    }

    #[test]
    fn accepted_receipt_outweighs_stale_error_field() {
        let peer = Peer::new(vec![
            ("state", state_reply("epoch")),
            (
                "send",
                Ok(json!({"thread":"thread-a","operation":"operation-a",
                "receipt":"accepted","error":"stale connection error"})),
            ),
        ]);
        assert!(peer.run().is_ok());
        assert!(peer.waits.borrow().is_empty());
    }

    #[test]
    fn late_rejection_is_permanent_instead_of_unconfirmed() {
        let peer = Peer::new(vec![
            ("state", state_reply("epoch")),
            ("send", Err("connection closed".into())),
            (
                "receipt",
                Ok(json!({"thread":"thread-a","operation":"operation-a",
                "receipt":"rejected","error":"permission denied"})),
            ),
        ]);
        assert_eq!(peer.run().unwrap_err(), "permission denied");
        assert_eq!(peer.sends().len(), 1);
    }

    #[test]
    fn structured_state_reconnect_recovers_but_revoked_pairing_does_not_retry() {
        let peer = Peer::new(vec![
            (
                "state",
                Ok(json!({"thread":"thread-a","error":"starting","retryable":true})),
            ),
            ("state", state_reply("epoch")),
            ("send", receipt(json!("accepted"))),
        ]);
        assert!(peer.run().is_ok());
        assert_eq!(peer.waits.borrow().len(), 1);
        let peer = Peer::new(vec![(
            "state",
            Err("Không xác thực được thiết bị đã ghép đôi".into()),
        )]);
        assert!(peer.run().is_err());
        assert!(peer.waits.borrow().is_empty());
    }

    #[test]
    fn empty_ledger_does_not_prove_no_dispatch() {
        let mut replies = vec![
            ("state", state_reply("epoch")),
            (
                "send",
                Ok(
                    json!({"thread":"thread-a","operation":"operation-a","error":"connection lost"}),
                ),
            ),
        ];
        replies.extend((0..RECEIPT.len()).map(|_| ("receipt", receipt(Value::Null))));
        let peer = Peer::new(replies);
        assert!(peer.run().unwrap_err().starts_with("claudex:unconfirmed:"));
        assert_eq!(peer.sends().len(), 1);
        assert_eq!(peer.waits.borrow().len(), RECEIPT.len());
    }

    #[test]
    fn refreshes_epoch_only_after_explicit_safe_non_dispatch() {
        let peer = Peer::new(vec![
            ("state", state_reply("old")),
            ("send", safe_retry()),
            ("state", state_reply("new")),
            ("send", receipt(json!("accepted"))),
        ]);
        assert!(peer.run().is_ok());
        let sends = peer.sends();
        assert_eq!(sends.len(), 2);
        assert_eq!(sends[0]["epoch"], "old");
        assert_eq!(sends[1]["epoch"], "new");
        assert_eq!(sends[0]["operation"], sends[1]["operation"]);
        assert_eq!(sends[0]["text"], sends[1]["text"]);
        assert_eq!(sends[0]["files"], sends[1]["files"]);
    }

    #[test]
    fn explicit_rejection_is_final_even_if_marked_retryable() {
        let peer = Peer::new(vec![
            ("state", state_reply("epoch")),
            (
                "send",
                Ok(json!({"thread":"thread-a","operation":"operation-a",
                "receipt":"rejected","error":"permission denied","retryable":true,"may_have_sent":false})),
            ),
        ]);
        assert_eq!(peer.run().unwrap_err(), "permission denied");
        assert_eq!(peer.sends().len(), 1);
        assert!(peer.waits.borrow().is_empty());
    }

    #[test]
    fn proven_permanent_failure_keeps_its_error() {
        let peer = Peer::new(vec![
            ("state", state_reply("epoch")),
            (
                "send",
                Ok(json!({"thread":"thread-a","operation":"operation-a",
                "error":"unsupported file","retryable":false,"may_have_sent":false})),
            ),
        ]);
        assert_eq!(peer.run().unwrap_err(), "unsupported file");
    }

    #[test]
    fn retryable_without_no_write_proof_never_resends() {
        let peer = Peer::new(vec![
            ("state", state_reply("epoch")),
            (
                "send",
                Ok(json!({"thread":"thread-a","operation":"operation-a",
                "error":"reconnecting","retryable":true})),
            ),
            ("receipt", receipt(json!("accepted"))),
        ]);
        assert!(peer.run().is_ok());
        assert_eq!(peer.sends().len(), 1);
    }

    #[test]
    fn mismatched_safe_retry_and_receipt_are_not_trusted() {
        let peer = Peer::new(vec![
            ("state", state_reply("epoch")),
            (
                "send",
                Ok(json!({"thread":"other-thread","operation":"operation-a",
                "error":"reconnecting","retryable":true,"may_have_sent":false})),
            ),
            (
                "receipt",
                Ok(json!({"thread":"thread-a","operation":"other-operation","receipt":"accepted"})),
            ),
            ("receipt", receipt(json!("accepted"))),
        ]);
        assert!(peer.run().is_ok());
        assert_eq!(peer.sends().len(), 1);
    }

    #[test]
    fn switch_before_dispatch_stops_sending() {
        let peer = Peer::new(vec![("state", state_reply("epoch"))]);
        peer.switch_on.set(Some("state"));
        assert_eq!(peer.run().unwrap_err(), HOST_CHANGED);
        assert!(peer.sends().is_empty());
    }

    #[test]
    fn switch_after_possible_dispatch_is_unconfirmed() {
        let peer = Peer::new(vec![
            ("state", state_reply("epoch")),
            ("send", Err("connection closed".into())),
        ]);
        peer.switch_on.set(Some("send"));
        assert!(peer.run().unwrap_err().starts_with("claudex:unconfirmed:"));
        assert_eq!(peer.sends().len(), 1);
    }

    #[test]
    fn accepted_ack_remains_proof_even_when_host_switches_after_write() {
        let peer = Peer::new(vec![
            ("state", state_reply("epoch")),
            ("send", receipt(json!("accepted"))),
        ]);
        peer.switch_on.set(Some("send"));
        assert!(peer.run().is_ok());
    }

    #[test]
    fn loss_before_stream_open_is_not_a_lost_ack() {
        for error in ["Không kết nối được với PC", "Chưa gửi được yêu cầu"] {
            let peer = Peer::new(vec![
                ("state", state_reply("a")),
                ("send", Err(error.into())),
                ("state", state_reply("b")),
                ("send", receipt(json!("accepted"))),
            ]);
            peer.run().unwrap();
            assert_eq!(peer.sends().len(), 2);
            assert_eq!(peer.sends()[0]["operation"], peer.sends()[1]["operation"]);
        }
        for error in [
            "timeout",
            "connection closed",
            "Chưa rõ kết quả gửi.",
            "broken pipe",
        ] {
            assert!(!no_stream(error));
        }
    }

    #[test]
    fn one_tap_outlasts_a_cold_desktop_and_uses_one_id() {
        let mut replies = vec![("state", state_reply("old")), ("send", safe_retry())];
        for _ in 0..7 {
            replies.push(("state", Err("connection closed".into())));
        }
        replies.extend([
            ("state", state_reply("new")),
            ("send", receipt(json!("accepted"))),
        ]);
        let peer = Peer::new(replies);
        peer.run().unwrap();
        assert_eq!(peer.sends().len(), 2);
        assert_eq!(peer.sends()[0]["operation"], peer.sends()[1]["operation"]);
        assert_eq!(peer.sends()[1]["epoch"], "new");
        assert!(peer.waits.borrow().iter().copied().sum::<Duration>() > Duration::from_secs(20));
    }

    #[test]
    fn one_tap_survives_a_long_outage_without_minting_a_second_operation() {
        let mut replies = vec![];
        for _ in 0..RETRY.len() + 3 {
            replies.push(("state", state_reply("epoch")));
            replies.push(("send", safe_retry()));
        }
        for _ in 0..RETRY.len() + 3 {
            replies.push(("state", Err("connection closed".to_string())));
        }
        replies.extend([
            ("state", state_reply("recovered")),
            ("send", receipt(json!("accepted"))),
        ]);
        let peer = Peer::new(replies);
        peer.run().unwrap();
        let sends = peer.sends();
        assert_eq!(sends.len(), RETRY.len() + 4);
        assert!(sends.iter().all(|s| s["operation"] == "operation-a"));
        assert_eq!(sends.last().unwrap()["epoch"], "recovered");
        let waits = peer.waits.borrow();
        assert_eq!(waits.iter().filter(|d| d.as_secs() == 25).count(), 6);
    }

    #[test]
    fn host_change_while_parked_never_dispatches_to_the_next_host() {
        let current = Cell::new(true);
        let mut probes = 0;
        let result = run(
            "thread-a",
            "op",
            "hello",
            |request| {
                assert_eq!(request["action"], "state");
                probes += 1;
                Err("disconnected".into())
            },
            || panic!("no upload"),
            || current.get(),
            |_, parked| {
                if parked {
                    current.set(false);
                }
            },
        );
        assert_eq!(result, Err(HOST_CHANGED.into()));
        assert_eq!(probes, RETRY.len() + 1);
    }

    #[test]
    fn invalid_state_and_permanent_local_file_failure_do_not_send() {
        let peer = Peer::new(vec![("state", state_reply(""))]);
        assert!(peer.run().is_err());
        assert!(peer.sends().is_empty());
        let peer = Peer::new(vec![("state", state_reply("epoch"))]);
        peer.uploads
            .borrow_mut()
            .push_back(Err("Không mở được sample.txt".into()));
        assert_eq!(peer.run().unwrap_err(), "Không mở được sample.txt");
        assert!(peer.sends().is_empty());
        assert!(peer.waits.borrow().is_empty());
    }
}
