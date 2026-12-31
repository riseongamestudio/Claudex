//! Authenticated human-message and watchdog adapter for the owning Desktop transport.
//! The HTTP caller owns authentication, epoch/UUID validation, and durable deduplication.
//! `call` returns the native result, `native_rejected` for an explicit RPC error, and
//! `uncertain` for all other transport failures. Never retry an uncertain result.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

const MAX_FRAME: usize = 8 * 1024 * 1024;
type Call<'a> = &'a dyn Fn(&str, Value) -> Result<Value, String>;

fn rejected(reason: &str, changed: bool) -> Value {
    json!({"state":if changed {"uncertain"} else {"rejected"}, "accepted":false,
        "may_have_sent":changed,"reason":reason})
}

/// These idle-only outcomes precede every native write. They may release the
/// operation reservation for a later queue attempt with the same UUID.
pub(super) fn retryable_idle_preflight(body: &Value, reply: &Value) -> bool {
    body["idle_only"] == true
        && reply["state"] == "rejected"
        && reply["accepted"] == false
        && reply["may_have_sent"] == false
        && matches!(
            reply["reason"].as_str(),
            Some(
                "queued_thread_active" | "queued_thread_not_idle" | "native_preflight_unavailable"
            )
        )
}

/// Only a plain human send is eligible. Recovery, quota and goal writes have
/// their own admission guards, and an uncertain native write stays reserved.
pub(super) fn plain_send(body: &Value) -> bool {
    body["resume_goal"] == false
        && body.get("idle_only").is_none()
        && body.get("expected_goal").is_none()
        && body.get("failed_turn_id").is_none()
        && body.get("quota_goal_after_delivery").is_none()
        && body["text"].is_string()
        && body["operation_id"]
            .as_str()
            .is_some_and(|s| uuid::Uuid::parse_str(s).is_ok())
}

pub(super) fn retryable_send_preflight(body: &Value, reply: &Value) -> bool {
    plain_send(body)
        && reply["state"] == "rejected"
        && reply["accepted"] == false
        && reply["may_have_sent"] == false
        && matches!(
            reply["reason"].as_str(),
            Some("native_preflight_unavailable" | "thread_not_ready" | "active_turn_changed")
        )
}

fn valid_id(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| !s.is_empty() && s.len() <= 256 && !s.contains('\0'))
}

fn thread(call: Call<'_>, id: &str, resume: bool) -> Result<Value, String> {
    let mut value =
        call("thread/read", json!({"threadId":id,"includeTurns":false}))?["thread"].clone();
    if value["id"] != id {
        return Err("thread_identity_mismatch".into());
    }
    if resume
        && matches!(
            value["status"]["type"].as_str(),
            Some("notLoaded" | "error" | "failed")
        )
    {
        value =
            call("thread/resume", json!({"threadId":id,"excludeTurns":true}))?["thread"].clone();
        if value["id"] != id {
            return Err("thread_identity_mismatch".into());
        }
    }
    Ok(value)
}

fn active_turn(call: Call<'_>, id: &str) -> Result<String, String> {
    let value = call(
        "thread/turns/list",
        json!({"threadId":id,"limit":1,"sortDirection":"desc"}),
    )?;
    let first = value["data"]
        .as_array()
        .and_then(|v| v.first())
        .ok_or("active_turn_changed")?;
    if first["status"] != "inProgress" || !valid_id(&first["id"]) {
        return Err("active_turn_changed".into());
    }
    Ok(first["id"].as_str().unwrap().to_owned())
}

fn images(body: &Value) -> Result<Vec<Value>, String> {
    let Some(value) = body.get("images").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let mut result = Vec::new();
    for image in value.as_array().ok_or("invalid_images")? {
        let url = image
            .as_str()
            .filter(|s| s.len() <= 4 * 1024 * 1024)
            .ok_or("invalid_image")?;
        let (head, encoded) = url.split_once(',').ok_or("invalid_image")?;
        let mime = head
            .strip_prefix("data:")
            .and_then(|h| h.strip_suffix(";base64"))
            .ok_or("invalid_image")?;
        if !matches!(
            mime,
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        ) {
            return Err("unsupported_image".into());
        }
        let raw = STANDARD.decode(encoded).map_err(|_| "invalid_image")?;
        if raw.is_empty() || raw.len() > 2 * 1024 * 1024 {
            return Err("image_size_limit".into());
        }
        let valid = match mime {
            "image/png" => raw.starts_with(b"\x89PNG\r\n\x1a\n"),
            "image/jpeg" => raw.starts_with(b"\xff\xd8\xff"),
            "image/gif" => raw.starts_with(b"GIF87a") || raw.starts_with(b"GIF89a"),
            "image/webp" => raw.starts_with(b"RIFF") && raw.get(8..12) == Some(b"WEBP"),
            _ => false,
        };
        if !valid {
            return Err("image_mime_mismatch".into());
        }
        result.push(json!({"type":"image","url":url}));
    }
    Ok(result)
}

fn frame_fits(method: &str, params: &Value) -> bool {
    serde_json::to_vec(
        &json!({"jsonrpc":"2.0","id":"cockdex-00000000-0000-0000-0000-000000000000-00000000-0000-0000-0000-000000000000",
        "method":method,"params":params}),
    )
    .is_ok_and(|v| v.len() < MAX_FRAME)
}

/// Does not authenticate or reserve an operation: the caller must do both before entry.
/// Only native method parameters constructed here cross into `call`; arbitrary request
/// fields, model/effort, source identities, and goal objectives/budgets never cross.
pub fn handle(path: &str, body: &Value, call: Call<'_>) -> Result<Value, String> {
    let object = body.as_object().ok_or("invalid_body")?;
    if !matches!(path, "/v1/message" | "/v1/interrupt") {
        return Err("unsupported_message_path".into());
    }
    let allowed: &[&str] = if path == "/v1/message" {
        &[
            "epoch",
            "thread_id",
            "operation_id",
            "text",
            "images",
            "resume_goal",
            "failed_turn_id",
            "expected_goal",
            "quota_goal_after_delivery",
            "idle_only",
        ]
    } else {
        &["epoch", "thread_id", "operation_id"]
    };
    if object.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Ok(rejected("unexpected_message_field", false));
    }
    let id = body["thread_id"].as_str().ok_or("invalid_thread_id")?;
    let operation = body["operation_id"]
        .as_str()
        .ok_or("invalid_operation_id")?;
    let idle_only = match body.get("idle_only") {
        None => false,
        Some(value) => match value.as_bool() {
            Some(value) => value,
            None => return Ok(rejected("invalid_idle_only", false)),
        },
    };

    if path == "/v1/interrupt" {
        let metadata = match thread(call, id, false) {
            Ok(v) => v,
            Err(_) => return Ok(rejected("native_preflight_unavailable", false)),
        };
        if metadata["status"]["type"] != "active" {
            return Ok(rejected("no_active_turn", false));
        }
        let turn = match active_turn(call, id) {
            Ok(v) => v,
            Err(_) => return Ok(rejected("active_turn_changed", false)),
        };
        return Ok(
            match call("turn/interrupt", json!({"threadId":id,"turnId":turn})) {
                Ok(_) => json!({"state":"accepted","accepted":true,"transport":"desktop-native",
                "native_method":"turn/interrupt","turn_id":turn}),
                Err(e) => rejected(
                    if e == "native_rejected" {
                        "native_rejected"
                    } else {
                        "native_interrupt_delivery_uncertain"
                    },
                    e != "native_rejected",
                ),
            },
        );
    }

    let mut parts = match images(body) {
        Ok(v) => v,
        Err(e) => return Ok(rejected(&e, false)),
    };
    let text = match body.get("text") {
        None => "",
        Some(v) => match v.as_str() {
            Some(s) => s,
            None => return Ok(rejected("invalid_text", false)),
        },
    };
    if text.contains('\0')
        || text.chars().count() > 32000
        || (text.trim().is_empty() && (!text.is_empty() || parts.is_empty()))
    {
        return Ok(rejected("empty_or_oversize_text", false));
    }
    if !text.is_empty() {
        parts.insert(0, json!({"type":"text","text":text,"text_elements":[]}));
    }
    let resume_goal = match body.get("resume_goal") {
        None => false,
        Some(v) => match v.as_bool() {
            Some(v) => v,
            None => return Ok(rejected("invalid_resume_goal", false)),
        },
    };
    if idle_only
        && (resume_goal
            || body.get("failed_turn_id").is_some()
            || body.get("expected_goal").is_some()
            || body.get("quota_goal_after_delivery").is_some())
    {
        return Ok(rejected("invalid_idle_only_guard", false));
    }
    // Reject oversized input before any goal mutation or thread rehydration.
    let mut params = json!({"threadId":id,"input":parts,"clientUserMessageId":operation});
    let mut largest = params.clone();
    largest["expectedTurnId"] = json!("x".repeat(256));
    if !frame_fits("turn/steer", &largest) {
        return Ok(rejected("combined_input_limit", false));
    }
    let failed = body.get("failed_turn_id");
    if failed.is_some() != body.get("expected_goal").is_some()
        || failed.is_some_and(|v| !valid_id(v))
    {
        return Ok(rejected("invalid_recovery_guard", false));
    }
    // A quota notice is an ordinary delivery first. Activating before delivery
    // can schedule a competing native continuation and lose the notice.
    let quota = body.get("quota_goal_after_delivery");
    if let Some(version) = quota {
        if failed.is_some()
            || resume_goal
            || !version.is_array()
            || !version[0].is_i64()
            || !matches!(
                version[1].as_str(),
                Some("blocked" | "usageLimited" | "usage_limited")
            )
            || !version[2].is_i64()
            || version.as_array().unwrap().len() != 3
        {
            return Ok(rejected("invalid_quota_guard", false));
        }
    }
    // A queued delivery must not rehydrate a thread or change a goal merely to
    // make it eligible. This is a read-only preflight, not an atomic start guard.
    let metadata = match thread(call, id, !idle_only) {
        Ok(v) => v,
        Err(_) => return Ok(rejected("native_preflight_unavailable", false)),
    };
    let status = metadata["status"]["type"].as_str().unwrap_or("");
    if idle_only && status != "idle" {
        return Ok(rejected(
            if status == "active" {
                "queued_thread_active"
            } else {
                "queued_thread_not_idle"
            },
            false,
        ));
    }
    // A loaded app-server thread stays in systemError after a failed turn,
    // even across thread/resume. It accepts turn/start directly in that state.
    if !matches!(status, "idle" | "active" | "systemError") {
        return Ok(rejected("thread_not_ready", false));
    }
    if failed.is_some() && status == "active" {
        return Ok(rejected("failed_turn_changed", false));
    }
    let method = if status == "active" {
        let turn = match active_turn(call, id) {
            Ok(v) => v,
            Err(_) => return Ok(rejected("active_turn_changed", false)),
        };
        params["expectedTurnId"] = json!(turn);
        "turn/steer"
    } else {
        "turn/start"
    };
    // Recovery is allowed only by the validated resume_goal action, retaining the
    // same goal identity/objective/budget. Paused/unknown goals always fail closed.
    let mut changed = false;
    let read_goal = || {
        call("thread/goal/get", json!({"threadId":id}))
            .ok()
            .and_then(|v| v.get("goal").cloned())
    };
    let goal = if resume_goal || failed.is_some() || quota.is_some() {
        let Some(g) = read_goal() else {
            return Ok(rejected("goal_preflight_unavailable", false));
        };
        g
    } else {
        Value::Null
    };
    let quota_matches = |g: &Value| {
        g["threadId"] == id
            && quota.is_some_and(|expected| {
                *expected == json!([g["createdAt"], g["status"], g["updatedAt"]])
            })
    };
    let quota_eligible = quota_matches(&goal);
    let latest_turn = || {
        let Ok(page) = call(
            "thread/turns/list",
            json!({"threadId":id,"limit":1,"sortDirection":"desc","itemsView":"summary"}),
        ) else {
            return None;
        };
        let turn = &page["data"][0];
        valid_id(&turn["id"]).then(|| turn.clone())
    };
    if failed.is_some() {
        let identity = if goal.is_null() {
            Value::Null
        } else {
            if goal["threadId"] != id || !goal["createdAt"].is_i64() || !goal["updatedAt"].is_i64()
            {
                return Ok(rejected("goal_identity_changed", false));
            }
            json!([goal["createdAt"], goal["status"], goal["updatedAt"]])
        };
        if identity != body["expected_goal"] {
            return Ok(rejected("goal_identity_changed", false));
        }
        let Some(turn) = latest_turn().filter(|t| t["status"] == "failed" && t.get("id") == failed)
        else {
            return Ok(rejected("failed_turn_changed", false));
        };
        if !resume_goal && !goal.is_null() && goal["status"] != "complete" {
            // The user can start new work in a chat with a dormant goal.
            // Check the native turn's timestamp independently of the client.
            // Never activate the paused goal or retry a turn it interrupted.
            if goal["status"] != "paused"
                || !matches!((goal["createdAt"].as_i64(), goal["updatedAt"].as_i64(),
                    turn["startedAt"].as_i64()), (Some(created), Some(paused), Some(started))
                    if created > 0 && created <= paused && paused < started)
            {
                return Ok(rejected("goal_not_resumable", false));
            }
        }
    }
    if resume_goal {
        if !goal.is_object() || goal["threadId"] != id {
            return Ok(rejected("goal_identity_changed", false));
        }
        match goal["status"].as_str() {
            Some("active" | "complete") => (),
            Some("blocked" | "usage_limited" | "usageLimited") => {
                match call(
                    "thread/goal/set",
                    json!({"threadId":id,"status":"active","origin":"automatic"}),
                ) {
                    Ok(reply) => {
                        changed = true;
                        let same_active = |g: &Value| {
                            g["status"] == "active"
                                && ["threadId", "createdAt", "objective", "tokenBudget"]
                                    .iter()
                                    .all(|k| g[*k] == goal[*k])
                        };
                        if !same_active(&reply["goal"])
                            || !read_goal().is_some_and(|g| same_active(&g))
                        {
                            return Ok(rejected("goal_not_confirmed", true));
                        }
                    }
                    Err(e) => {
                        return Ok(rejected(
                            if e == "native_rejected" {
                                "goal_rejected"
                            } else {
                                "goal_delivery_uncertain"
                            },
                            e != "native_rejected",
                        ));
                    }
                }
            }
            _ => return Ok(rejected("goal_not_resumable", false)),
        }
    }
    if failed.is_some() {
        if changed {
            // A native goal activation schedules its own continuation. A second
            // turn/start can race it, even if the first read still shows idle.
            for delay in [0, 60, 180, 360] {
                if delay > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(delay));
                }
                let Some(next) = latest_turn() else { break };
                if next.get("id") != failed {
                    return Ok(json!({"state":"accepted","accepted":true,
                        "transport":"desktop-native","native_method":"thread/goal/set",
                        "failed_turn_id":failed,"turn_id":next["id"],
                        "reason":"goal_active_new_turn_observed"}));
                }
            }
            return Ok(rejected("goal_active_continuation_unconfirmed", true));
        }
        if !thread(call, id, false).is_ok_and(|t| t["status"]["type"] == status) {
            return Ok(rejected("failed_turn_changed", false));
        }
        if goal["status"] == "paused" {
            if read_goal().as_ref() != Some(&goal) {
                return Ok(rejected("goal_identity_changed", false));
            }
            if !latest_turn().is_some_and(|t| t["status"] == "failed" && t.get("id") == failed) {
                return Ok(rejected("failed_turn_changed", false));
            }
        }
    }
    if idle_only {
        // Recheck next to dispatch; never convert a queued send into turn/steer.
        // The native turn/start API itself may start-or-steer after this read,
        // so clients must not interpret this capability as race-free admission.
        let current = match thread(call, id, false) {
            Ok(value) => value,
            Err(_) => return Ok(rejected("native_preflight_unavailable", false)),
        };
        match current["status"]["type"].as_str() {
            Some("idle") => (),
            Some("active") => return Ok(rejected("queued_thread_active", false)),
            _ => return Ok(rejected("queued_thread_not_idle", false)),
        }
    }
    Ok(match call(method, params) {
        Ok(native) => {
            let turn = native
                .get("turnId")
                .filter(|v| valid_id(v))
                .or_else(|| {
                    native
                        .get("turn")
                        .and_then(|v| v.get("id"))
                        .filter(|v| valid_id(v))
                })
                .cloned()
                .unwrap_or(Value::Null);
            if turn.is_null() {
                return Ok(rejected("missing_native_turn_receipt", true));
            }
            let mut receipt = json!({"state":"accepted","accepted":true,"transport":"desktop-native",
                "thread_id":id,"operation_id":operation,"native_method":method,"turn_id":turn});
            if quota.is_some() {
                // Never replay an accepted notice, even if the goal write is uncertain.
                let outcome = if !quota_eligible
                    || !read_goal().is_some_and(|g| {
                        quota_matches(&g)
                            && g["objective"] == goal["objective"]
                            && g["tokenBudget"] == goal["tokenBudget"]
                    }) {
                    "skipped_changed"
                } else {
                    let update = call(
                        "thread/goal/set",
                        json!({"threadId":id,"status":"active","origin":"automatic"}),
                    );
                    if read_goal().is_some_and(|g| {
                        g["status"] == "active"
                            && ["threadId", "createdAt", "objective", "tokenBudget"]
                                .iter()
                                .all(|k| g[*k] == goal[*k])
                    }) {
                        "active"
                    } else if update.as_ref().is_err_and(|e| e == "native_rejected") {
                        "rejected"
                    } else {
                        "uncertain"
                    }
                };
                receipt["quota_goal"] = json!(outcome);
            }
            receipt
        }
        Err(e) => rejected(
            if e == "native_rejected" {
                "native_rejected"
            } else {
                "native_message_delivery_uncertain"
            },
            changed || e != "native_rejected",
        ),
    })
}

#[test]
fn idle_only_rejects_non_idle_without_native_writes_or_rehydration() {
    for status in [
        "active",
        "notLoaded",
        "systemError",
        "error",
        "failed",
        "unknown",
    ] {
        let body = json!({"thread_id":"t","operation_id":"op","text":"queued","idle_only":true});
        let result = handle("/v1/message", &body, &|method, params| {
            assert_eq!(method, "thread/read");
            assert_eq!(params, json!({"threadId":"t","includeTurns":false}));
            Ok(json!({"thread":{"id":"t","status":{"type":status}}}))
        })
        .unwrap();
        assert_eq!(result["state"], "rejected");
        assert_eq!(result["may_have_sent"], false);
        assert_eq!(
            result["reason"],
            if status == "active" {
                "queued_thread_active"
            } else {
                "queued_thread_not_idle"
            }
        );
        assert!(retryable_idle_preflight(&body, &result));
    }
}

#[test]
fn idle_only_rechecks_before_dispatch_and_rejects_a_new_active_turn() {
    let reads = std::cell::Cell::new(0);
    let body = json!({"thread_id":"t","operation_id":"op","text":"queued","idle_only":true});
    let result = handle("/v1/message", &body, &|method, _| {
        assert_eq!(method, "thread/read");
        let count = reads.get();
        reads.set(count + 1);
        Ok(json!({"thread":{"id":"t","status":{"type":if count == 0 {"idle"} else {"active"}}}}))
    })
    .unwrap();
    assert_eq!(reads.get(), 2);
    assert_eq!(result["reason"], "queued_thread_active");
    assert!(retryable_idle_preflight(&body, &result));
}

#[test]
fn idle_only_starts_once_without_forwarding_the_private_flag_or_retrying() {
    for outcome in ["ok", "native_rejected", "uncertain"] {
        let calls = std::cell::RefCell::new(Vec::new());
        let body = json!({"thread_id":"t","operation_id":"op","text":"queued","idle_only":true});
        let result = handle("/v1/message", &body, &|method, params| {
            calls.borrow_mut().push(method.to_owned());
            match method {
                "thread/read" => Ok(json!({"thread":{"id":"t","status":{"type":"idle"}}})),
                "turn/start" => {
                    assert_eq!(params, json!({"threadId":"t","clientUserMessageId":"op","input":[{"type":"text","text":"queued","text_elements":[]}]}));
                    if outcome != "ok" { return Err(outcome.into()); }
                    Ok(json!({"turn":{"id":"new-turn"}}))
                }
                _ => panic!("queued delivery selected a mutation other than turn/start"),
            }
        })
        .unwrap();
        assert_eq!(
            *calls.borrow(),
            ["thread/read", "thread/read", "turn/start"]
        );
        assert_eq!(result["accepted"], outcome == "ok");
        assert!(!retryable_idle_preflight(&body, &result));
        if outcome == "uncertain" {
            assert_eq!(result["may_have_sent"], true);
        }
    }
}

#[test]
fn failed_turn_after_pause_starts_once_and_leaves_goal_untouched() {
    for case in [
        "ok",
        "idle",
        "paused_during",
        "same_second",
        "no_start",
        "updated_goal",
        "new_turn",
        "interrupted",
        "active",
        "resume_goal",
        "stale_goal",
    ] {
        let starts = std::cell::Cell::new(0);
        let reads = std::cell::Cell::new(0);
        let goals = std::cell::Cell::new(0);
        let body = json!({"thread_id":"t","operation_id":"op","text":"continue",
            "failed_turn_id":"bad","resume_goal":case=="resume_goal","expected_goal":[10,"paused",20]});
        let result = handle("/v1/message", &body, &|method, args| {
            Ok(match method {
                "thread/read" => json!({"thread":{"id":"t","status":{"type":match case {
                    "active"=>"active","idle"=>"idle",_=>"systemError"}}}}),
                "thread/goal/get" => {
                    goals.set(goals.get()+1);
                    let updated = if case=="stale_goal" || (case=="updated_goal" && goals.get()>1) {21} else {20};
                    json!({"goal":{"threadId":"t","createdAt":10,"updatedAt":updated,"status":"paused"}})
                }
                "thread/turns/list" => {
                    reads.set(reads.get()+1);
                    let start = match case { "paused_during"=>Some(19),"same_second"=>Some(20),"no_start"=>None,_=>Some(30) };
                    let id = if case=="new_turn" && reads.get()>1 {"other"} else {"bad"};
                    let status = if case=="interrupted" {"interrupted"} else {"failed"};
                    json!({"data":[{"id":id,"status":status,"startedAt":start}]})
                }
                "turn/start" => {
                    starts.set(starts.get()+1);
                    assert_eq!(args["threadId"],"t");
                    assert_eq!(args["clientUserMessageId"],"op");
                    assert_eq!(args["input"][0]["text"],"continue");
                    assert!(args.get("model").is_none() && args.get("effort").is_none());
                    json!({"turn":{"id":"next"}})
                }
                _ => panic!("unexpected goal change or dispatch: {method}"),
            })
        }).unwrap();
        let allowed = matches!(case, "ok" | "idle");
        assert_eq!(result["accepted"], allowed, "{case}: {result}");
        assert_eq!(starts.get(), if allowed { 1 } else { 0 }, "{case}");
    }
}

#[test]
fn idle_only_unavailable_preflight_fails_closed_without_resume() {
    for fail_at in [0, 1] {
        let calls = std::cell::Cell::new(0);
        let body = json!({"thread_id":"t","operation_id":"op","text":"queued","idle_only":true});
        let result = handle("/v1/message", &body, &|method, _| {
            assert_eq!(method, "thread/read");
            let count = calls.get();
            calls.set(count + 1);
            if count == fail_at {
                return Err("uncertain".into());
            }
            Ok(json!({"thread":{"id":"t","status":{"type":"idle"}}}))
        })
        .unwrap();
        assert_eq!(result["reason"], "native_preflight_unavailable");
        assert!(retryable_idle_preflight(&body, &result));
    }
}

#[test]
fn idle_only_rejects_invalid_boolean_and_recovery_guards_before_native_calls() {
    for invalid in [Value::Null, json!("true"), json!(1)] {
        let result = handle(
            "/v1/message",
            &json!({"thread_id":"t","operation_id":"op","text":"queued","idle_only":invalid}),
            &|_, _| panic!("invalid request reached native transport"),
        )
        .unwrap();
        assert_eq!(result["reason"], "invalid_idle_only");
    }
    for (key, value) in [
        ("resume_goal", json!(true)),
        ("failed_turn_id", json!("failed")),
        ("expected_goal", Value::Null),
        ("quota_goal_after_delivery", json!([1, "blocked", 2])),
    ] {
        let mut body =
            json!({"thread_id":"t","operation_id":"op","text":"queued","idle_only":true});
        body[key] = value;
        let result = handle("/v1/message", &body, &|_, _| {
            panic!("recovery guard reached native transport")
        })
        .unwrap();
        assert_eq!(result["reason"], "invalid_idle_only_guard");
    }
}

#[test]
fn idle_only_reservation_release_never_applies_to_unguarded_or_uncertain_delivery() {
    let body = json!({"idle_only":true});
    let mut reply = rejected("queued_thread_active", false);
    assert!(retryable_idle_preflight(&body, &reply));
    assert!(!retryable_idle_preflight(&json!({}), &reply));
    reply["may_have_sent"] = json!(true);
    assert!(!retryable_idle_preflight(&body, &reply));
    assert!(!retryable_idle_preflight(
        &body,
        &rejected("native_rejected", false)
    ));
}

#[test]
fn quota_notice_precedes_conditional_goal_recovery() {
    use std::cell::Cell;
    for scenario in [
        "ok",
        "paused",
        "replaced",
        "lost_notice",
        "lost_goal",
        "usageLimited",
        "usage_limited",
    ] {
        let initial = if scenario.starts_with("usage") {
            scenario
        } else {
            "blocked"
        };
        let delivered = Cell::new(false);
        let activated = Cell::new(false);
        let body = json!({"thread_id":"t","operation_id":"op","text":"notice",
            "quota_goal_after_delivery":[10,initial,20]});
        let result = handle("/v1/message", &body, &|method, params| {
            assert_eq!(params["threadId"], "t");
            match method {
                "thread/read" => Ok(json!({"thread":{"id":"t","status":{"type":"idle"}}})),
                "thread/goal/get" => {
                    let mut g = json!({"threadId":"t","createdAt":10,"updatedAt":20,
                        "status":initial,"objective":"work","tokenBudget":123});
                    if delivered.get() {
                        match scenario {
                            "paused" => g["status"] = json!("paused"),
                            "replaced" => g["createdAt"] = json!(11),
                            _ if activated.get() => g["status"] = json!("active"),
                            _ => (),
                        }
                    }
                    Ok(json!({"goal":g}))
                }
                "turn/start" => {
                    assert!(!delivered.replace(true));
                    if scenario == "lost_notice" {
                        return Err("uncertain".into());
                    }
                    Ok(json!({"turn":{"id":"turn"}}))
                }
                "thread/goal/set" => {
                    assert!(delivered.get() && !activated.replace(true));
                    assert_eq!(
                        params,
                        json!({"threadId":"t","origin":"automatic","status":"active"})
                    );
                    if scenario == "lost_goal" {
                        return Err("uncertain".into());
                    }
                    Ok(json!({}))
                }
                _ => panic!("unexpected dispatch"),
            }
        })
        .unwrap();
        let resumed = matches!(
            scenario,
            "ok" | "lost_goal" | "usageLimited" | "usage_limited"
        );
        assert_eq!(activated.get(), resumed);
        assert_eq!(result["accepted"], scenario != "lost_notice");
        assert_eq!(result["quota_goal"] == "active", resumed);
    }
}

#[test]
fn only_unwritten_plain_messages_can_renew_their_admission() {
    let body = json!({"thread_id":"test","operation_id":uuid::Uuid::new_v4().to_string(),
                      "text":"test","resume_goal":false,"images":[]});
    for why in [
        "native_preflight_unavailable",
        "thread_not_ready",
        "active_turn_changed",
    ] {
        assert!(retryable_send_preflight(&body, &rejected(why, false)));
        assert!(!retryable_send_preflight(&body, &rejected(why, true)));
        let mut missing = rejected(why, false);
        missing.as_object_mut().unwrap().remove("may_have_sent");
        assert!(!retryable_send_preflight(&body, &missing));
    }
    for why in [
        "native_rejected",
        "missing_native_turn_receipt",
        "goal_not_resumable",
        "invalid_text",
    ] {
        assert!(!retryable_send_preflight(&body, &rejected(why, false)));
    }
    for key in [
        "idle_only",
        "failed_turn_id",
        "expected_goal",
        "resume_goal",
        "quota_goal_after_delivery",
    ] {
        let mut guarded = body.clone();
        guarded[key] = json!(true);
        assert!(!retryable_send_preflight(
            &guarded,
            &rejected("thread_not_ready", false)
        ));
    }
}
