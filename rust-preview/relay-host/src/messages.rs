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
        if failed.is_some() || resume_goal || !version.is_array()
            || !version[0].is_i64() || !matches!(version[1].as_str(), Some("blocked" | "usageLimited" | "usage_limited"))
            || !version[2].is_i64()
            || version.as_array().unwrap().len() != 3
        {
            return Ok(rejected("invalid_quota_guard", false));
        }
    }
    let metadata = match thread(call, id, true) {
        Ok(v) => v,
        Err(_) => return Ok(rejected("native_preflight_unavailable", false)),
    };
    let status = metadata["status"]["type"].as_str().unwrap_or("");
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
    let quota_matches = |g: &Value| g["threadId"] == id && quota.is_some_and(|expected|
        *expected == json!([g["createdAt"], g["status"], g["updatedAt"]]));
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
        if identity != body["expected_goal"]
            || (!resume_goal && !goal.is_null() && goal["status"] != "complete")
        {
            return Ok(rejected("goal_identity_changed", false));
        }
        if !latest_turn().is_some_and(|t| t["status"] == "failed" && t.get("id") == failed) {
            return Ok(rejected("failed_turn_changed", false));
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
                "native_method":method,"turn_id":turn});
            if quota.is_some() {
                // Never replay an accepted notice, even if the goal write is uncertain.
                let outcome = if !quota_eligible || !read_goal().is_some_and(|g|
                    quota_matches(&g) && g["objective"] == goal["objective"]
                        && g["tokenBudget"] == goal["tokenBudget"]) {
                    "skipped_changed"
                } else {
                    let update = call("thread/goal/set",
                        json!({"threadId":id,"status":"active","origin":"automatic"}));
                    if read_goal().is_some_and(|g| g["status"] == "active" &&
                        ["threadId","createdAt","objective","tokenBudget"].iter().all(|k| g[*k] == goal[*k])) {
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
fn quota_notice_precedes_conditional_goal_recovery() {
    use std::cell::Cell;
    for scenario in ["ok", "paused", "replaced", "lost_notice", "lost_goal", "usageLimited", "usage_limited"] {
        let initial = if scenario.starts_with("usage") { scenario } else { "blocked" };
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
                    if scenario == "lost_notice" { return Err("uncertain".into()); }
                    Ok(json!({"turn":{"id":"turn"}}))
                }
                "thread/goal/set" => {
                    assert!(delivered.get() && !activated.replace(true));
                    assert_eq!(params,json!({"threadId":"t","origin":"automatic","status":"active"}));
                    if scenario == "lost_goal" { return Err("uncertain".into()); }
                    Ok(json!({}))
                }
                _ => panic!("unexpected dispatch"),
            }
        }).unwrap();
        let resumed = matches!(scenario, "ok" | "lost_goal" | "usageLimited" | "usage_limited");
        assert_eq!(activated.get(), resumed);
        assert_eq!(result["accepted"], scenario != "lost_notice");
        assert_eq!(result["quota_goal"] == "active", resumed);
    }
}
