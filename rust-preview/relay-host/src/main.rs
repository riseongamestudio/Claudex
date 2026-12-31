#[cfg(windows)]
mod compat;
mod controls;
mod http;
#[cfg(target_os = "macos")]
mod mac;
mod messages;
mod questions;
mod receipts;
mod registry;
#[cfg(windows)]
mod setup;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead, Read, Write},
    process::{ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use uuid::Uuid;
const MAX: usize = 8 * 1024 * 1024;
type Reply = Result<Value, String>;
struct Host {
    epoch: String,
    prefix: String,
    input: Mutex<Option<ChildStdin>>,
    usage: Mutex<HashMap<String, Value>>,
    access: Mutex<HashMap<String, Option<&'static str>>>,
    pending: Mutex<HashMap<String, mpsc::SyncSender<Reply>>>,
    questions: Mutex<questions::Questions>,
    /// Threads shortening their context now. Codex writes a compaction down
    /// only once it is over; this is where it is told of the start.
    compacting: Mutex<std::collections::HashSet<String>>,
    initialize_id: Mutex<Option<Value>>,
    ready: AtomicBool,
    operations: std::path::PathBuf,
    writes: Mutex<()>,
}

#[test]
fn idle_preflight_capability_never_claims_atomic_admission() {
    let host = Host {
        epoch: "fixture-epoch".into(),
        prefix: "fixture-".into(),
        input: Mutex::new(None),
        usage: Mutex::default(),
        access: Mutex::default(),
        pending: Mutex::default(),
        questions: Mutex::default(),
        compacting: Mutex::default(),
        initialize_id: Mutex::new(None),
        ready: AtomicBool::new(false),
        operations: std::path::PathBuf::from("unused-fixture-ledger"),
        writes: Mutex::new(()),
    };
    for ready in [false, true] {
        host.ready.store(ready, Ordering::Release);
        let status = host.api("/v1/status", None).unwrap();
        assert_eq!(status["idle_preflight_messages"], ready);
        assert_eq!(status["idle_preflight_atomic"], false);
        assert!(status.get("idle_only_messages").is_none());
    }
}

#[test]
fn a_compaction_shows_from_its_start_until_it_or_its_turn_ends() {
    let host = Host {
        epoch: "fixture-epoch".into(),
        prefix: "fixture-".into(),
        input: Mutex::new(None),
        usage: Mutex::default(),
        access: Mutex::default(),
        pending: Mutex::default(),
        questions: Mutex::default(),
        compacting: Mutex::default(),
        initialize_id: Mutex::new(None),
        ready: AtomicBool::new(true),
        operations: std::path::PathBuf::from("unused-fixture-ledger"),
        writes: Mutex::new(()),
    };
    let tell = |method: &str, kind: &str| {
        host.inbound(&json!({"method":method,"params":{"threadId":"t","turnId":"u","item":{"type":kind,"id":"i"}}}));
        host.api("/v1/pending", None).unwrap()["compacting"].clone()
    };
    assert_eq!(tell("item/started", "agentMessage"), json!([]));
    assert_eq!(tell("item/started", "contextCompaction"), json!(["t"]));
    assert_eq!(tell("item/completed", "agentMessage"), json!(["t"]));
    assert_eq!(tell("item/completed", "contextCompaction"), json!([]));
    tell("item/started", "contextCompaction");
    assert_eq!(tell("turn/completed", ""), json!([]));
}

#[test]
fn a_durable_message_receipt_is_readable_after_restart_without_a_native_write() {
    let path = std::env::temp_dir().join(format!("relay-host-receipt-{}.sqlite", Uuid::new_v4()));
    let body = json!({"epoch":"original-epoch","thread_id":Uuid::new_v4().to_string(),
        "operation_id":Uuid::new_v4().to_string()});
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE submitted(id TEXT PRIMARY KEY);")
            .unwrap();
        db.execute(
            "INSERT INTO submitted VALUES(?)",
            [body["operation_id"].as_str().unwrap()],
        )
        .unwrap();
    }
    receipts::record(
        &path,
        &body,
        &json!({"state":"accepted","accepted":true,
        "transport":"desktop-native","native_method":"turn/steer","turn_id":"native-turn",
        "thread_id":body["thread_id"],"operation_id":body["operation_id"]}),
    )
    .unwrap();
    let host = Host {
        epoch: "current-epoch".into(),
        prefix: "fixture-".into(),
        input: Mutex::new(None),
        usage: Mutex::default(),
        access: Mutex::default(),
        pending: Mutex::default(),
        questions: Mutex::default(),
        compacting: Mutex::default(),
        initialize_id: Mutex::new(None),
        ready: AtomicBool::new(false),
        operations: path.clone(),
        writes: Mutex::new(()),
    };
    // A receipt read must not wait for a write permit or initialize/wake the
    // native child. Both would make recovery itself a mutation.
    let permit = host.writes.lock().unwrap();
    let mut request = json!({"epoch":"current-epoch","thread_id":body["thread_id"],
        "operation_id":body["operation_id"],"operation_epoch":"original-epoch"});
    let reply = host
        .api("/v1/message/receipt", Some(request.clone()))
        .unwrap();
    assert_eq!(reply["receipt"], "accepted");
    assert_eq!(reply["epoch"], "current-epoch");
    assert!(!host.ready.load(Ordering::Acquire));
    assert!(host.input.lock().unwrap().is_none());
    assert!(host.pending.lock().unwrap().is_empty());
    request["epoch"] = json!("stale-current-epoch");
    assert!(host.api("/v1/message/receipt", Some(request)).is_err());
    drop(permit);
    drop(host);
    std::fs::remove_file(path).unwrap();
}

impl Host {
    fn send(&self, frame: Value) -> Result<(), String> {
        let mut bytes = serde_json::to_vec(&frame).map_err(|_| "invalid")?;
        if bytes.len() >= MAX {
            return Err("frame_limit".into());
        }
        bytes.push(b'\n');
        let mut lock = self.input.lock().unwrap();
        let lock = lock.as_mut().ok_or("closed")?;
        lock.write_all(&bytes)
            .and_then(|_| lock.flush())
            .map_err(|_| "uncertain".into())
    }
    fn call(&self, method: &str, params: Value) -> Reply {
        if !self.ready.load(Ordering::Acquire) {
            return Err("unavailable".into());
        }
        let id = format!("{}{}", self.prefix, Uuid::new_v4());
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending.lock().unwrap().insert(id.clone(), tx);
        let result = self
            .send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .and_then(|_| {
                rx.recv_timeout(Duration::from_secs(5))
                    .unwrap_or_else(|_| Err("uncertain".into()))
            });
        self.pending.lock().unwrap().remove(&id);
        result
    }
    fn inbound(&self, v: &Value) -> bool {
        if v.get("method").is_none()
            && let Some(id) = v["id"].as_str().filter(|id| id.starts_with(&self.prefix))
        {
            if let Some(tx) = self.pending.lock().unwrap().remove(id) {
                let answer = if v["error"].is_object() {
                    Err("native_rejected".into())
                } else {
                    v.get("result").cloned().ok_or_else(|| "uncertain".into())
                };
                let _ = tx.send(answer);
            }
            return false;
        }
        // Desktop may proceed immediately after the initialize response,
        // without a separate initialized notification. Match its exact RPC.
        if !self.ready.load(Ordering::Acquire) {
            if v.get("method").is_none() && v.get("id").is_some() {
                let mut pending = self.initialize_id.lock().unwrap();
                if pending.as_ref() == v.get("id") {
                    pending.take();
                    if v.get("error").is_none() && v["result"]["userAgent"].is_string() {
                        self.ready.store(true, Ordering::Release);
                    }
                }
            } else if matches!(
                v["method"].as_str(),
                Some("turn/started" | "thread/started" | "thread/tokenUsage/updated")
            ) && v["params"]["threadId"]
                .as_str()
                .is_some_and(|id| Uuid::parse_str(id).is_ok())
            {
                // Native post-handshake traffic is also proof of an initialized engine.
                self.ready.store(true, Ordering::Release);
            }
        }
        if v["method"] == "thread/tokenUsage/updated"
            && let Some(id) = v["params"]["threadId"].as_str()
        {
            let usage = &v["params"]["tokenUsage"];
            if usage.is_object() && id.len() <= 128 && usage.to_string().len() <= 4096 {
                let mut cache = self.usage.lock().unwrap();
                if cache.len() >= 4096 && !cache.contains_key(id) {
                    cache.clear()
                }
                cache.insert(id.to_owned(),json!({"last":usage["last"],"total":usage["total"],"model_context_window":usage["modelContextWindow"],"turn_id":v["params"]["turnId"],"source":"native_notification"}));
            }
        }
        if v["method"] == "thread/settings/updated"
            && let Some(id) = v["params"]["threadId"]
                .as_str()
                .filter(|id| id.len() <= 128)
        {
            let mut cache = self.access.lock().unwrap();
            if cache.len() >= 4096 && !cache.contains_key(id) {
                cache.clear()
            }
            cache.insert(
                id.to_owned(),
                controls::access(&v["params"]["threadSettings"]),
            );
        }
        self.observe_compaction(v);
        self.questions.lock().unwrap().observe(v);
        true
    }
    fn observe_compaction(&self, v: &Value) {
        let Some(id) = v["params"]["threadId"]
            .as_str()
            .filter(|id| id.len() <= 128)
        else {
            return;
        };
        let shortens = v["params"]["item"]["type"] == "contextCompaction";
        match v["method"].as_str() {
            Some("item/started") if shortens => {
                let mut now = self.compacting.lock().unwrap();
                if now.len() < 4096 {
                    now.insert(id.to_owned());
                }
            }
            Some("item/completed") if shortens => {
                self.compacting.lock().unwrap().remove(id);
            }
            // A turn stopped or failed midway never completes the item.
            Some("turn/started" | "turn/completed" | "thread/closed") => {
                self.compacting.lock().unwrap().remove(id);
            }
            _ => {}
        }
    }
    fn api(&self, path: &str, body: Option<Value>) -> Reply {
        let alive = self.ready.load(Ordering::Acquire);
        let Some(b) = body else {
            return match path {
                "/v1/status" => Ok(
                    json!({"epoch":self.epoch,"alive":alive,"transport":"desktop-relay","rust_host":true,"guarded_retry":alive,"paused_goal_turn_retry":alive,"quota_goal_after_delivery":alive,"quota_goal_usage_limited":alive,"human_messages":alive,"image_input":alive,"native_interrupt":alive,"native_chat_controls":alive,"chat_control":alive,"async_questions":alive,"supports_lossless_async_questions":alive,"idle_preflight_messages":alive,"idle_preflight_atomic":false,"durable_message_receipts":true}),
                ),
                "/v1/pending" => {
                    let mut v = self.questions.lock().unwrap().snapshot(None);
                    v["epoch"] = json!(self.epoch);
                    v["alive"] = json!(alive);
                    v["async_questions"] = json!(alive);
                    v["compacting"] =
                        json!(self.compacting.lock().unwrap().iter().collect::<Vec<_>>());
                    v["supports_lossless_async_questions"] = json!(alive);
                    if let Some(rows) = v["pending"].as_array_mut() {
                        for row in rows {
                            row["epoch"] = json!(self.epoch)
                        }
                    }
                    Ok(v)
                }
                _ => Err("unknown_path".into()),
            };
        };
        if b["epoch"] != self.epoch {
            return Err("owner_changed".into());
        }
        if path == "/v1/message/receipt" {
            // HTTP already authenticated the current relay token and CSRF.
            // A read of a previous epoch's positive receipt does not need a
            // ready native child, take the write lock or reserve an operation.
            let mut reply = receipts::read(&self.operations, &b)?;
            reply["epoch"] = json!(self.epoch);
            return Ok(reply);
        }
        if !alive {
            return Err("owner_changed".into());
        }
        let id = if path == "/v1/question/respond" {
            &b["request"]["thread_id"]
        } else {
            &b["thread_id"]
        };
        Uuid::parse_str(id.as_str().ok_or("invalid_thread")?).map_err(|_| "invalid_thread")?;
        let call = |m: &str, p: Value| self.call(m, p);
        let read = matches!(
            path,
            "/v1/chat-controls/read" | "/v1/chat-controls/models" | "/v1/chat-controls/terminals"
        );
        let _serial = if read {
            None
        } else {
            match self.writes.try_lock() {
                Ok(permit) => Some(permit),
                Err(std::sync::TryLockError::WouldBlock)
                    if path == "/v1/message" && messages::plain_send(&b) =>
                {
                    // No slot acquired and no operation reserved. A concurrent
                    // thread must not make the user's message look rejected.
                    return Ok(json!({"state":"rejected","reason":"relay_busy",
                        "retry_before_dispatch":true,"may_have_sent":false,"accepted":false,
                        "epoch":self.epoch,"thread_id":id,"operation_id":b["operation_id"]}));
                }
                Err(_) => return Err("busy".into()),
            }
        };
        if matches!(
            path,
            "/v1/message" | "/v1/interrupt" | "/v1/chat-controls/action"
        ) {
            let op = Uuid::parse_str(b["operation_id"].as_str().ok_or("invalid_id")?)
                .map_err(|_| "invalid_id")?;
            // Never retain tokens or message bodies. The unique insert must
            // commit before any operation can reach the child, even after relaunch.
            let db = rusqlite::Connection::open(&self.operations).map_err(|_| "ledger")?;
            db.execute_batch("PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS submitted (id TEXT PRIMARY KEY, created INTEGER DEFAULT (unixepoch()))").map_err(|_|"ledger")?;
            db.execute("INSERT INTO submitted (id) VALUES (?1)", [op.to_string()])
                .map_err(|_| "duplicate_or_unavailable")?;
        }
        let mut r = match path {
            "/v1/chat-controls/read"
            | "/v1/chat-controls/models"
            | "/v1/chat-controls/terminals"
            | "/v1/chat-controls/action" => {
                controls::handle(path, &b, &call).or_else(|error| {
                    if path != "/v1/chat-controls/action" || error == "uncertain" {
                        return Err(error);
                    }
                    // Only known preflight failures and explicit native RPC errors
                    // can release the pending operation. Never echo upstream details.
                    let reason = match error.as_str() {
                        "native_rejected" => "native_rejected",
                        "Model or effort is not supported by this provider" => {
                            "unsupported_selection"
                        }
                        "Interrupted turn or thread state changed" => "turn_changed",
                        "Wait for the active turn to finish" => "turn_active",
                        "Unable to verify original thread configuration"
                        | "Native thread must be loaded before configuration" => {
                            "configuration_unavailable"
                        }
                        "Invalid working folder"
                        | "Invalid first message"
                        | "Invalid thread name" => "invalid_request",
                        "Invalid goal objective"
                        | "Invalid goal status"
                        | "Invalid goal budget"
                        | "No goal changes selected"
                        | "Goals require a persistent thread" => "invalid_goal",
                        _ => return Err(error),
                    };
                    Ok(json!({"state":"rejected","reason":reason,"may_have_sent":false}))
                })
            }
            "/v1/message" | "/v1/interrupt" => messages::handle(path, &b, &call),
            "/v1/respond" => {
                let frame = std::cell::RefCell::new(None);
                let result = self.questions.lock().unwrap().respond(path, &b, &|v| {
                    frame.replace(Some(v));
                    Ok(())
                })?;
                self.send(frame.into_inner().ok_or("missing answer")?)?;
                Ok(result)
            }
            "/v1/question/respond" => questions::respond_async(&b, &call).or_else(|why| {
                // Only definitive failures before dispatch or a native rejection
                // allow a new manual submission. Lost replies stay reserved.
                let reason=match why.as_str(){
                    "native_rejected"=>"native_rejected",
                    "Invalid original question identity"|"Invalid question index"|"Original question changed"=>"question_changed",
                    "Original question unavailable or verification incomplete"|"Native question verification incomplete"|"Native history page unavailable"|"Original question metadata unavailable"=>"verification_failed",
                    "Original Desktop thread is not ready"=>"not_ready",
                    _=>return Err(why),
                };
                Ok(json!({"submitted":false,"state":"rejected","may_have_sent":false,"reason":reason}))
            }),
            _ => Err("unknown_path".into()),
        }?;
        if !r.is_object() {
            return Err("uncertain".into());
        }
        if path == "/v1/message" {
            // Commit positive native evidence before the HTTP ACK can be lost.
            // Reservations and ambiguous results never become accepted here.
            receipts::record(&self.operations, &b, &r)?;
        }
        let retry_send = path == "/v1/message" && messages::retryable_send_preflight(&b, &r);
        if retry_send || (path == "/v1/message" && messages::retryable_idle_preflight(&b, &r)) {
            // Before acknowledging a retry, release exactly the preflight reservation.
            // A dispatched or uncertain native send remains durably reserved.
            let db = rusqlite::Connection::open(&self.operations).map_err(|_| "ledger")?;
            let removed = db
                .execute(
                    "DELETE FROM submitted WHERE id=?1",
                    [
                        Uuid::parse_str(b["operation_id"].as_str().ok_or("invalid_id")?)
                            .map_err(|_| "invalid_id")?
                            .to_string(),
                    ],
                )
                .map_err(|_| "ledger")?;
            if retry_send && removed == 1 {
                r["retry_before_dispatch"] = json!(true);
            }
        }
        r["epoch"] = json!(self.epoch);
        r["thread_id"] = id.clone();
        if path == "/v1/chat-controls/read"
            && let Some(usage) = self.usage.lock().unwrap().get(id.as_str().unwrap())
        {
            r["observed"]["token_usage"] = usage.clone();
        }
        if path == "/v1/chat-controls/read" {
            r["access_control"] = json!(true);
            r["chat_control"] = json!(true);
            r["terminals"] = json!(true);
            if let Some(now) = self.access.lock().unwrap().get(id.as_str().unwrap()) {
                r["observed"]["access"] = json!(now);
            }
        }
        if b.get("operation_id").is_some() {
            r["operation_id"] = b["operation_id"].clone()
        }
        Ok(r)
    }
}
// Forward complete original records, including malformed and oversized Desktop records.
// Never interleave a native action inside a long Desktop line.
fn pump(reader: impl Read, host: &Host, from_engine: bool) -> io::Result<()> {
    let mut reader = io::BufReader::with_capacity(65536, reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if reader
            .by_ref()
            .take((MAX + 1) as u64)
            .read_until(b'\n', &mut buf)?
            == 0
        {
            return Ok(());
        }
        let frame = if buf.len() <= MAX {
            serde_json::from_slice::<Value>(&buf).ok()
        } else {
            None
        };
        // Responses to private calls are never part of the Desktop stream,
        // including a late response too large for our bounded JSON parser.
        if from_engine && frame.is_none() && buf.starts_with(b"{") {
            let prefix = &buf[..buf.len().min(512)];
            let mut compact = prefix
                .iter()
                .copied()
                .filter(|c| !c.is_ascii_whitespace())
                .collect::<Vec<_>>();
            for key in [
                br#"{"id":""#.as_slice(),
                br#"{"jsonrpc":"2.0","id":""#.as_slice(),
            ] {
                if let Some(id) = compact
                    .strip_prefix(key)
                    .and_then(|s| s.split(|b| *b == b'"').next())
                    .and_then(|s| std::str::from_utf8(s).ok())
                    .filter(|s| s.starts_with(&host.prefix))
                {
                    if let Some(tx) = host.pending.lock().unwrap().remove(id) {
                        let _ = tx.send(Err("uncertain".into()));
                    }
                    if !buf.ends_with(b"\n") {
                        reader.skip_until(b'\n')?;
                    }
                    compact.clear();
                    break;
                }
            }
            if compact.is_empty() {
                continue;
            }
        }
        let mut tail = |out: &mut dyn Write| -> io::Result<()> {
            out.write_all(&buf)?;
            while !buf.ends_with(b"\n") {
                buf.clear();
                if reader.by_ref().take(65536).read_until(b'\n', &mut buf)? == 0 {
                    break;
                }
                out.write_all(&buf)?;
            }
            out.flush()
        };
        if from_engine {
            if frame.as_ref().is_some_and(|v| !host.inbound(v)) {
                continue;
            }
            tail(&mut io::stdout().lock())?;
        } else {
            let mut qs = host.questions.lock().unwrap();
            if let Some(v) = &frame {
                if !qs.allow_desktop(v) {
                    continue;
                }
                if v["method"] == "initialize" && (v["id"].is_string() || v["id"].is_number()) {
                    *host.initialize_id.lock().unwrap() = Some(v["id"].clone());
                }
                qs.desktop(v)
            }
            drop(qs);
            let mut input = host.input.lock().unwrap();
            tail(input.as_mut().ok_or_else(|| io::Error::other("closed"))?)?;
            if frame.as_ref().is_some_and(|v| v["method"] == "initialized") {
                host.ready.store(true, Ordering::Release)
            }
        }
    }
}
fn run() -> io::Result<i32> {
    #[cfg(windows)]
    if let Some(mode) = std::env::args_os().nth(1)
        && (mode == "--check-desktop" || mode == "--prepare-desktop")
    {
        if std::env::args_os().count() != 2 {
            return Err(io::Error::other(
                "Desktop preparation accepts no extra arguments",
            ));
        }
        return match setup::inspect(mode == "--prepare-desktop") {
            Ok(result) => {
                println!("{result}");
                Ok(0)
            }
            Err(error) => {
                println!(
                    "{}",
                    json!({"state":"blocked","error":error.to_string(),"activated":false,"environment_changed":false})
                );
                Ok(1)
            }
        };
    }
    #[cfg(all(windows, feature = "fixture"))]
    if let Some(dir) = std::env::args_os()
        .nth(1)
        .filter(|_| std::env::args_os().nth(2).as_deref() == Some("--verify-schema".as_ref()))
    {
        compat::inspect(std::path::Path::new(&dir))?;
        println!("schema PASS");
        return Ok(0);
    }
    #[cfg(all(windows, feature = "fixture"))]
    if let Some(path) = std::env::args_os()
        .nth(1)
        .filter(|_| std::env::args_os().nth(2).as_deref() == Some("--verify-engine".as_ref()))
    {
        let engine = std::path::Path::new(&path);
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        io::copy(&mut std::fs::File::open(engine)?, &mut hash)?;
        compat::verify(engine, &format!("{:x}", hash.finalize()))?;
        println!("schema, initialize, loaded list, sandbox readiness, SHA256 PASS");
        return Ok(0);
    }
    #[cfg(target_os = "macos")]
    if std::env::args_os().nth(1).as_deref() == Some("--check-desktop".as_ref()) {
        let (bundle, _) = mac::installed()?;
        println!("{}", bundle.display());
        return Ok(0);
    }
    #[cfg(all(target_os = "macos", not(feature = "fixture")))]
    let plan = mac::launch()?;
    #[cfg(any(not(target_os = "macos"), feature = "fixture"))]
    let plan = registry::launch()?;
    let mut cmd = Command::new(&plan.engine);
    cmd.args(&plan.args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    if plan.registry.is_none() {
        return Ok(cmd.status()?.code().unwrap_or(1));
    }
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let host = Arc::new(Host {
        epoch: Uuid::new_v4().to_string(),
        prefix: format!("cockdex-{}-", Uuid::new_v4()),
        input: Mutex::new(child.stdin.take()),
        usage: Mutex::default(),
        access: Mutex::default(),
        pending: Mutex::default(),
        questions: Mutex::default(),
        compacting: Mutex::default(),
        initialize_id: Mutex::new(None),
        ready: AtomicBool::new(false),
        operations: plan
            .registry
            .as_ref()
            .unwrap()
            .with_extension("rust-ops.sqlite"),
        writes: Mutex::new(()),
    });
    let engine = child.id();
    let register = || http::listen(host.clone(), plan.registry.clone().unwrap(), engine).ok();
    let mut guard = register();
    let mut asked = std::time::Instant::now();
    let output = child.stdout.take().unwrap();
    let (end, rx) = mpsc::channel();
    let h = host.clone();
    let tx = end.clone();
    let writer = thread::spawn(move || {
        let _ = pump(output, &h, true);
        let _ = tx.send(());
    });
    let h = host.clone();
    thread::spawn(move || {
        let _ = pump(io::stdin().lock(), &h, false);
        let _ = end.send(());
    });
    loop {
        // Desktop may start a helper that soon ends, and the one that stays
        // finds the place taken by it.
        if guard.is_none() && asked.elapsed() > Duration::from_secs(2) {
            guard = register();
            asked = std::time::Instant::now();
        }
        if let Some(code) = child.try_wait()? {
            host.ready.store(false, Ordering::Release);
            drop(guard);
            for _ in 0..50 {
                if writer.is_finished() {
                    break;
                }
                thread::sleep(Duration::from_millis(10))
            }
            return Ok(code.code().unwrap_or(1));
        }
        if rx.recv_timeout(Duration::from_millis(150)).is_ok() || !plan.alive() {
            host.ready.store(false, Ordering::Release);
            drop(guard);
            // Close the owned engine stdin, allowing normal app-server teardown.
            if let Ok(mut input) = host.input.try_lock() {
                input.take();
            }
            for _ in 0..100 {
                if let Some(code) = child.try_wait()? {
                    return Ok(code.code().unwrap_or(1));
                }
                thread::sleep(Duration::from_millis(50))
            }
            // Only the exact child we spawned, after the owning transport closed.
            child.kill()?;
            return Ok(child.wait()?.code().unwrap_or(1));
        }
    }
}
fn main() {
    match run() {
        Ok(code) => std::process::exit(code),
        Err(_) => {
            eprintln!("Cockdex relay could not start its reviewed Desktop engine");
            std::process::exit(1)
        }
    }
}
