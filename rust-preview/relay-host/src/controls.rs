//! Controls on the existing Desktop-owned native connection only.
//! Authentication, epoch binding, serialization and durable operation deduplication
//! belong to the caller. Never retry an `uncertain` result automatically.
use serde_json::{Value, json};

type Res<T> = Result<T, String>;
type Call<'a> = &'a dyn Fn(&str, Value) -> Res<Value>;
const PRESERVED: &[&str] = &[
    "modelProvider",
    "cwd",
    "approvalPolicy",
    "approvalsReviewer",
    "sandbox",
    "serviceTier",
    "disabledPluginIds",
    "activePermissionProfile",
];

/// What a chat may do without asking, as Codex's own picker sets it: who is
/// asked, and the built-in profile that bounds it.
const ACCESS: &[(&str, &str, &str, &str)] = &[
    ("ask", "on-request", "user", ":workspace"),
    ("review", "on-request", "auto_review", ":workspace"),
    ("full", "never", "user", ":danger-full-access"),
];
/// The choice these settings amount to; none when they are of another kind.
pub(super) fn access(settings: &Value) -> Option<&'static str> {
    let sandbox = ["sandboxPolicy", "sandbox"]
        .iter()
        .find_map(|key| settings[*key]["type"].as_str())?;
    let policy = settings["approvalPolicy"].as_str()?;
    if sandbox == "dangerFullAccess" {
        return (policy == "never").then_some("full");
    }
    if sandbox != "workspaceWrite" || policy != "on-request" {
        return None;
    }
    match settings["approvalsReviewer"].as_str() {
        Some("user") => Some("ask"),
        Some("auto_review" | "guardian_subagent") => Some("review"),
        _ => None,
    }
}

fn text(value: &Value, max: usize) -> bool {
    value
        .as_str()
        .is_some_and(|s| !s.trim().is_empty() && s.chars().count() <= max && !s.contains('\0'))
}
fn fields(body: &Value, extra: &[&str], action: bool) -> Res<()> {
    let object = body.as_object().ok_or("Invalid control body")?;
    if object.keys().any(|k| {
        !matches!(k.as_str(), "epoch" | "thread_id")
            && !(action && matches!(k.as_str(), "action" | "operation_id" | "user_action"))
            && !extra.contains(&k.as_str())
    }) {
        return Err("Unsupported control fields".into());
    }
    Ok(())
}
fn thread(target: &str, call: Call<'_>) -> Res<Value> {
    let result = call(
        "thread/read",
        json!({"threadId":target,"includeTurns":false}),
    )?;
    let row = &result["thread"];
    if !row.is_object() || row["id"] != target {
        return Err("Native thread identity mismatch".into());
    }
    Ok(row.clone())
}
fn goal(target: &str, call: Call<'_>) -> Res<Value> {
    let result = call("thread/goal/get", json!({"threadId":target}))?;
    let value = result.get("goal").ok_or("Missing native goal")?;
    if !value.is_null() && (!value.is_object() || value["threadId"] != target) {
        return Err("Native goal identity mismatch".into());
    }
    Ok(value.clone())
}
fn models(target: &str, call: Call<'_>) -> Res<Value> {
    let row = thread(target, call)?;
    let result = call(
        "model/list",
        json!({"limit":100,"includeHidden":false,"modelProvider":row["modelProvider"]}),
    )?;
    let data = result["data"]
        .as_array()
        .filter(|v| v.len() <= 100)
        .ok_or("Invalid model catalog")?;
    let mut out = Vec::new();
    for model in data {
        if !model.is_object() || model["hidden"] == true || !model["model"].is_string() {
            continue;
        }
        let Some(efforts) = model["supportedReasoningEfforts"].as_array() else {
            continue;
        };
        // Catalog data is passed through, never inferred from model names.
        let tiers = model.get("serviceTiers").cloned().unwrap_or(json!([]));
        let tiers = tiers
            .as_array()
            .filter(|v| v.len() <= 32)
            .ok_or("Invalid service-tier catalog")?;
        let mut seen = std::collections::HashSet::new();
        let mut service_tiers = Vec::new();
        for tier in tiers {
            if !text(&tier["id"], 256)
                || !text(&tier["name"], 256)
                || !tier["description"]
                    .as_str()
                    .is_some_and(|s| s.chars().count() <= 2048 && !s.contains('\0'))
                || !seen.insert(tier["id"].as_str().unwrap())
            {
                return Err("Invalid service-tier catalog".into());
            }
            service_tiers.push(
                json!({"id":tier["id"],"name":tier["name"],"description":tier["description"]}),
            );
        }
        let default_tier = model
            .get("defaultServiceTier")
            .cloned()
            .unwrap_or(Value::Null);
        if !default_tier.is_null() && !text(&default_tier, 256) {
            return Err("Invalid default service tier".into());
        }
        let efforts:Vec<Value> = efforts.iter().filter(|e|e["reasoningEffort"].is_string())
            .map(|e|json!({"value":e["reasoningEffort"],"description":e.get("description").cloned().unwrap_or(json!(""))})).collect();
        out.push(
            json!({"id":model["id"],"model":model["model"],"name":model["displayName"],
            "default_effort":model["defaultReasoningEffort"],"efforts":efforts,
            "service_tiers":service_tiers,"default_service_tier":default_tier}),
        );
    }
    Ok(
        json!({"models":out,"next_cursor":result["nextCursor"],"model_provider":row["modelProvider"]}),
    )
}

/// The commands this chat has running behind it.
fn terminals(target: &str, call: Call<'_>) -> Res<Value> {
    let result = call(
        "thread/backgroundTerminals/list",
        json!({"threadId":target,"limit":100}),
    )?;
    let data = result["data"].as_array().ok_or("Invalid terminal list")?;
    let word = |value: &Value| {
        let value = value.as_str().unwrap_or_default().chars();
        value
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(400)
            .collect::<String>()
    };
    let rows = data.iter().take(100).map(|row| {
        json!({"id":word(&row["processId"]),"command":word(&row["command"]),"cwd":word(&row["cwd"]),
            "cpu":row["cpuPercent"],"rss_kb":row["rssKb"]})
    });
    Ok(json!({"terminals":rows.collect::<Vec<_>>()}))
}

fn retryable(error: &Value) -> bool {
    let code = &error["codexErrorInfo"];
    if matches!(
        code.as_str(),
        Some("serverOverloaded" | "policyCapacityUnavailable" | "internalServerError")
    ) {
        return true;
    }
    if let Some(o) = code.as_object() {
        return o.len() == 1
            && o.keys().any(|k| {
                matches!(
                    k.as_str(),
                    "httpConnectionFailed"
                        | "responseStreamConnectionFailed"
                        | "responseStreamDisconnected"
                        | "responseTooManyFailedAttempts"
                )
            });
    }
    if code != "other" {
        return false;
    }
    let message: String = error["message"]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(8000)
        .collect::<String>()
        .to_lowercase();
    // Conservative equivalents of Desktop's bounded textual retry fallback.
    let words: Vec<&str> = message
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words
        .iter()
        .any(|w| matches!(*w, "usage" | "quota" | "billing" | "credit" | "credits"))
        || words
            .windows(2)
            .any(|w| w[0] == "rate" && matches!(w[1], "limit" | "limits" | "limited" | "limiting"))
    {
        return false;
    }
    words
        .windows(4)
        .any(|w| w == ["model", "is", "temporarily", "unavailable"])
        || message.starts_with(
            "stream disconnected before completion: we're currently processing too many requests",
        )
        || message.starts_with(
            "stream disconnected before completion: we’re currently processing too many requests",
        )
}
fn resume_state(
    target: &str,
    current: &Value,
    current_goal: &Value,
    epoch: &Value,
    call: Call<'_>,
) -> Value {
    let mut state = json!({"available":false,"reason":"unavailable","turn_id":null,"epoch":epoch});
    let status = current["status"]["type"].as_str();
    if !matches!(status, Some("idle" | "systemError")) {
        state["reason"] = json!(if status == Some("active") {
            "active"
        } else {
            "not_loaded"
        });
        return state;
    }
    if !current_goal.is_null() && current_goal["status"] != "complete" {
        state["reason"] = json!("goal_active");
        return state;
    }
    let result = (|| -> Res<()> {
        let page = call(
            "thread/turns/list",
            json!({"threadId":target,"limit":1,"sortDirection":"desc","itemsView":"summary"}),
        )?;
        let turns = page["data"]
            .as_array()
            .filter(|a| a.len() <= 1)
            .ok_or("Invalid turns")?;
        state["reason"] = json!("no_interrupted_turn");
        if let Some(turn) = turns.first() {
            if !text(&turn["id"], 256) {
                return Err("Invalid turn".into());
            }
            state["turn_id"] = turn["id"].clone();
            if turn["status"] == "interrupted" {
                state["available"] = json!(true);
                state["reason"] = json!("interrupted");
            } else if turn["status"] == "failed" && turn["error"].is_object() {
                let allowed = retryable(&turn["error"]);
                state["available"] = json!(allowed);
                state["reason"] = json!(if allowed {
                    "retryable_failure"
                } else {
                    "failure_not_retryable"
                });
                if matches!(
                    turn["error"]["codexErrorInfo"].as_str(),
                    Some(
                        "usageLimitExceeded"
                            | "rateLimitExceeded"
                            | "apiKeySpendLimitExceeded"
                            | "projectSpendLimitExceeded"
                            | "organizationSpendLimitExceeded"
                    )
                ) {
                    state["available"] = json!(false);
                    state["reason"] = json!("usage_limit");
                }
            }
        }
        let fresh = thread(target, call)?;
        if fresh["status"]["type"].as_str() != status {
            state["available"] = json!(false);
            state["reason"] = json!(if fresh["status"]["type"] == "active" {
                "active"
            } else {
                "not_loaded"
            });
        }
        Ok(())
    })();
    if result.is_err() {
        state["available"] = json!(false);
        state["reason"] = json!("unavailable");
    }
    state
}
fn read(target: &str, epoch: &Value, call: Call<'_>) -> Res<Value> {
    let row = thread(target, call)?;
    let supports_goal = row["ephemeral"] != true;
    let goal = if supports_goal {
        goal(target, call)?
    } else {
        Value::Null
    };
    let resume = resume_state(target, &row, &goal, epoch, call);
    let mut value = json!({"status":row["status"],"model":row["model"],"effort":row["reasoningEffort"],
        "model_provider":row["modelProvider"],"cwd":row["cwd"],"name":row.get("name").filter(|v|!v.is_null()).unwrap_or(&row["title"]),
        "goal":goal,"goal_supported":supports_goal,"observed":{},"resume":resume,"transport":"desktop-owner-native","context_is_lifetime_total":false});
    if let Some(tier) = row.get("serviceTier") {
        value["service_tier"] = tier.clone();
    }
    Ok(value)
}

/// A new conversation, begun with what the person wrote. Everything it is not
/// told comes from their own configuration, as in Codex itself.
fn create(operation: &str, body: &Value, call: Call<'_>) -> Res<Value> {
    if !text(&body["cwd"], 4096) || !std::path::Path::new(body["cwd"].as_str().unwrap()).is_dir() {
        return Err("Invalid working folder".into());
    }
    if !text(&body["text"], 100_000) {
        return Err("Invalid first message".into());
    }
    let started = call("thread/start", json!({"cwd":body["cwd"]}))?;
    let id = started["thread"]["id"]
        .as_str()
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .ok_or("uncertain")?;
    // Nothing is kept of a thread without a turn, so a refusal here leaves
    // nothing behind.
    let turn = call(
        "turn/start",
        json!({"threadId":id,"clientUserMessageId":operation,
            "input":[{"type":"text","text":body["text"],"text_elements":[]}]}),
    )?;
    if !turn["turn"].is_object() {
        return Err("uncertain".into());
    }
    Ok(json!({"state":"accepted","action":"create","retry_safe":false,"native":{"created":id}}))
}

fn action(target: &str, body: &Value, call: Call<'_>) -> Res<Value> {
    if body["user_action"] != true {
        return Err("Explicit user action required".into());
    }
    let action = body["action"].as_str().ok_or("Missing control action")?;
    let extra: &[&str] = match action {
        "configure" => &["model", "effort"],
        "access" => &["mode"],
        "goal_set" => &["objective", "status", "token_budget"],
        "goal_clear" | "compact" => &[],
        "resume_interrupted" => &["expected_turn_id"],
        "create" => &["cwd", "text"],
        "rename" => &["name"],
        "archive" | "delete" => &[],
        _ => return Err("Unsupported native control action".into()),
    };
    fields(body, extra, true)?;
    if action == "create" {
        return create(target, body, call);
    }
    let mut params = json!({"threadId":target});
    match action {
        "configure" => {
            if !text(&body["model"], 256) || !text(&body["effort"], 256) {
                return Err("Select both model and effort".into());
            }
            params["model"] = body["model"].clone();
            params["effort"] = body["effort"].clone();
        }
        "access" => {
            let row = ACCESS.iter().find(|row| body["mode"] == row.0);
            let (_, policy, reviewer, profile) = row.ok_or("Unsupported access mode")?;
            params["approvalPolicy"] = json!(policy);
            params["approvalsReviewer"] = json!(reviewer);
            params["permissions"] = json!(profile);
        }
        "goal_set" => {
            if let Some(objective) = body.get("objective") {
                if !text(objective, 4000) {
                    return Err("Invalid goal objective".into());
                }
                params["objective"] = objective.clone();
            }
            if let Some(status) = body.get("status") {
                if !matches!(status.as_str(), Some("active" | "paused" | "complete")) {
                    return Err("Invalid goal status".into());
                }
                params["status"] = status.clone();
            }
            if let Some(budget) = body.get("token_budget") {
                if !budget.is_null()
                    && !budget
                        .as_u64()
                        .is_some_and(|n| n > 0 && n <= 1_000_000_000_000)
                {
                    return Err("Invalid goal budget".into());
                }
                params["tokenBudget"] = budget.clone();
            }
            if params.as_object().unwrap().len() == 1 {
                return Err("No goal changes selected".into());
            }
            params["origin"] = json!("user");
        }
        "goal_clear" => params["origin"] = json!("user"),
        "rename" => {
            if !text(&body["name"], 200) {
                return Err("Invalid thread name".into());
            }
            params["name"] = body["name"].clone();
        }
        "resume_interrupted" => {
            if !text(&body["expected_turn_id"], 256) {
                return Err("Missing observed interrupted turn".into());
            }
            params["input"] = json!([]);
            params["turnTrigger"] = json!("resume_interrupted_task");
        }
        _ => {}
    }
    let current = thread(target, call)?;
    if current["ephemeral"] == true && matches!(action, "goal_set" | "goal_clear") {
        return Err("Goals require a persistent thread".into());
    }
    let active = current["status"]["type"] == "active";
    if matches!(action, "compact" | "archive" | "delete") && active {
        return Err("Wait for the active turn to finish".into());
    }
    if matches!(action, "configure" | "access")
        && !matches!(
            current["status"]["type"].as_str(),
            Some("active" | "idle" | "systemError" | "notLoaded")
        )
    {
        return Err("Native thread must be loaded before configuration".into());
    }
    if action == "resume_interrupted" {
        for _ in 0..2 {
            let fresh = thread(target, call)?;
            let goal = if fresh["ephemeral"] == true {
                Value::Null
            } else {
                goal(target, call)?
            };
            let resume = resume_state(target, &fresh, &goal, &body["epoch"], call);
            if resume["available"] != true || resume["turn_id"] != body["expected_turn_id"] {
                return Err("Interrupted turn or thread state changed".into());
            }
        }
    }
    let mut baseline = current.clone();
    if action == "configure" {
        let catalog = models(target, call)?;
        if !catalog["models"].as_array().unwrap().iter().any(|row| {
            row["model"] == body["model"]
                && row["efforts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["value"] == body["effort"])
        }) {
            return Err("Model or effort is not supported by this provider".into());
        }
        if !active {
            baseline = call(
                "thread/resume",
                json!({"threadId":target,"excludeTurns":true}),
            )?;
            if baseline["thread"]["id"] != target
                || baseline["modelProvider"] != current["modelProvider"]
                || PRESERVED[..5]
                    .iter()
                    .any(|k| baseline.get(*k).is_none_or(Value::is_null))
            {
                return Err("Unable to verify original thread configuration".into());
            }
        }
    }
    if action == "access" && !active {
        // Settings belong to a loaded thread.
        let loaded = call(
            "thread/resume",
            json!({"threadId":target,"excludeTurns":true}),
        )?;
        if loaded["thread"]["id"] != target {
            return Err("Unable to verify original thread configuration".into());
        }
    }
    let method = match action {
        "configure" | "access" => "thread/settings/update",
        "compact" => "thread/compact/start",
        "goal_set" => "thread/goal/set",
        "goal_clear" => "thread/goal/clear",
        "resume_interrupted" => "turn/start",
        "rename" => "thread/name/set",
        "archive" => "thread/archive",
        "delete" => "thread/delete",
        _ => unreachable!(),
    };
    // From here a lost/malformed response is never a safe rejection or retry.
    let mut native = call(method, params.clone()).map_err(|error| {
        if error == "native_rejected" {
            error
        } else {
            "uncertain".to_string()
        }
    })?;
    if action == "configure" {
        native = if active {
            let row = thread(target, call).map_err(|_| "uncertain".to_string())?;
            let mut result = row.as_object().unwrap().clone();
            result.insert("thread".into(), row);
            Value::Object(result)
        } else {
            call(
                "thread/resume",
                json!({"threadId":target,"excludeTurns":true}),
            )
            .map_err(|_| "uncertain".to_string())?
        };
        if native["thread"]["id"] != target
            || native["model"] != body["model"]
            || native["reasoningEffort"] != body["effort"]
        {
            return Err("uncertain".into());
        }
        if PRESERVED.iter().any(|k| native.get(*k) != baseline.get(*k)) {
            return Err("uncertain".into());
        }
    }
    // Resuming an active thread would put its old settings back; there the
    // notification of the change is what tells.
    if action == "access" && !active {
        native = call(
            "thread/resume",
            json!({"threadId":target,"excludeTurns":true}),
        )
        .map_err(|_| "uncertain".to_string())?;
        if native["thread"]["id"] != target || access(&native) != body["mode"].as_str() {
            return Err("uncertain".into());
        }
        native = json!({});
    }
    if action == "goal_set"
        && (!native["goal"].is_object()
            || native["goal"]["threadId"] != target
            || ["objective", "status", "tokenBudget"].iter().any(|k| {
                params
                    .get(*k)
                    .is_some_and(|v| native["goal"].get(*k) != Some(v))
            }))
    {
        return Err("uncertain".into());
    }
    if action == "goal_clear" && !native["cleared"].is_boolean() {
        return Err("uncertain".into());
    }
    if action == "resume_interrupted" {
        if !native["turn"].is_object()
            || !text(&native["turn"]["id"], 256)
            || native["turn"]["id"] == body["expected_turn_id"]
        {
            return Err("uncertain".into());
        }
        native = json!({"thread_id":target,"requested_previous_turn_id":body["expected_turn_id"],
            "turn":{"id":native["turn"]["id"],"status":native["turn"]["status"]}});
    }
    // Compact accepts dispatch only. A native thread/compacted notification is
    // required before any outer layer may label the compaction completed.
    Ok(json!({"state":"accepted","action":action,"retry_safe":false,"native":native}))
}

pub fn handle(path: &str, body: &Value, call: &dyn Fn(&str, Value) -> Res<Value>) -> Res<Value> {
    if serde_json::to_vec(body).map_err(|e| e.to_string())?.len() > 32 * 1024 {
        return Err("Control request too large".into());
    }
    let target = body["thread_id"].as_str().ok_or("Missing target thread")?;
    // Defense in depth; the outer host independently binds this UUID and epoch.
    if uuid::Uuid::parse_str(target)
        .map_err(|_| "Invalid target thread")?
        .to_string()
        != target
    {
        return Err("Invalid exact thread UUID".into());
    }
    let result = match path {
        "/v1/chat-controls/read" => {
            fields(body, &[], false)?;
            read(target, &body["epoch"], call)
        }
        "/v1/chat-controls/models" => {
            fields(body, &[], false)?;
            models(target, call)
        }
        "/v1/chat-controls/terminals" => {
            fields(body, &[], false)?;
            terminals(target, call)
        }
        "/v1/chat-controls/action" => action(target, body, call),
        _ => Err("Unsupported native chat-control endpoint".into()),
    }?;
    if serde_json::to_vec(&result)
        .map_err(|e| e.to_string())?
        .len()
        > 256 * 1024
    {
        return Err(if path.ends_with("/action") {
            "uncertain"
        } else {
            "Control result too large"
        }
        .into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    const ID: &str = "01a2687c-d9ac-7ce0-bfd0-59f0cdeb7548";
    fn request(action: &str) -> Value {
        json!({"thread_id":ID,"epoch":"owner-a","user_action":true,"action":action})
    }
    fn row(status: &str) -> Value {
        json!({"id":ID,"status":{"type":status},"model":"original","reasoningEffort":"high","modelProvider":"actual-provider"})
    }
    fn catalog() -> Value {
        json!({"data":[{"model":"selected","supportedReasoningEfforts":[{"reasoningEffort":"medium"}]}]})
    }

    #[test]
    fn access_is_set_as_chosen_and_read_back() {
        for (mode, policy, reviewer, profile) in ACCESS {
            let sent = RefCell::new(Value::Null);
            let call = |method: &str, params: Value| {
                Ok(match method {
                    "thread/read" => json!({"thread":row("idle")}),
                    "thread/settings/update" => {
                        *sent.borrow_mut() = params;
                        json!({})
                    }
                    "thread/resume" => {
                        let kind = if *mode == "full" {
                            "dangerFullAccess"
                        } else {
                            "workspaceWrite"
                        };
                        json!({"thread":{"id":ID},"approvalPolicy":policy,
                            "approvalsReviewer":reviewer,"sandbox":{"type":kind}})
                    }
                    _ => panic!("Unexpected method {method}"),
                })
            };
            let mut body = request("access");
            body["mode"] = json!(mode);
            let reply = handle("/v1/chat-controls/action", &body, &call).unwrap();
            assert_eq!(reply["state"], "accepted");
            assert_eq!(
                *sent.borrow(),
                json!({"threadId":ID,"approvalPolicy":policy,
                "approvalsReviewer":reviewer,"permissions":profile})
            );
        }
        let never = |method: &str, _: Value| -> Res<Value> { panic!("Unexpected {method}") };
        for mode in [json!("everything"), Value::Null] {
            let mut body = request("access");
            body["mode"] = mode;
            assert!(handle("/v1/chat-controls/action", &body, &never).is_err());
        }
        assert_eq!(
            access(&json!({"approvalPolicy":"never","sandboxPolicy":{"type":"readOnly"}})),
            None
        );
    }
    #[test]
    fn a_chat_is_named_put_away_and_deleted_only_at_rest() {
        for (action, method) in [
            ("rename", "thread/name/set"),
            ("archive", "thread/archive"),
            ("delete", "thread/delete"),
        ] {
            let mut body = request(action);
            if action == "rename" {
                assert!(handle("/v1/chat-controls/action", &body, &|_, _| panic!()).is_err());
                body["name"] = json!("Tên mới");
            }
            let sent = RefCell::new(None);
            let idle = |m: &str, params: Value| {
                if m == "thread/read" {
                    return Ok(json!({"thread":row("idle")}));
                }
                assert_eq!(m, method);
                *sent.borrow_mut() = Some(params);
                Ok(json!({}))
            };
            let reply = handle("/v1/chat-controls/action", &body, &idle).unwrap();
            assert_eq!(reply["state"], "accepted");
            assert_eq!(sent.borrow().as_ref().unwrap()["threadId"], ID);
            if action != "rename" {
                let busy = |m: &str, _: Value| {
                    assert_eq!(m, "thread/read");
                    Ok(json!({"thread":row("active")}))
                };
                assert!(handle("/v1/chat-controls/action", &body, &busy).is_err());
            }
        }
    }
    #[test]
    fn a_new_chat_begins_with_the_words_given_in_a_folder_that_exists() {
        const NEW: &str = "00000000-0000-4000-8000-0000000000aa";
        let folder = std::env::temp_dir().to_string_lossy().into_owned();
        let mut body = request("create");
        body["text"] = json!("Xin chào");
        body["cwd"] = json!("no/such/folder");
        let never = |method: &str, _: Value| -> Res<Value> { panic!("Unexpected {method}") };
        assert!(handle("/v1/chat-controls/action", &body, &never).is_err());
        body["cwd"] = json!(folder);
        let call = |method: &str, params: Value| match method {
            "thread/start" => {
                assert_eq!(params, json!({"cwd":folder}));
                Ok(json!({"thread":{"id":NEW}}))
            }
            "turn/start" => {
                assert_eq!(params["threadId"], NEW);
                assert_eq!(params["input"][0]["text"], "Xin chào");
                Ok(json!({"turn":{"id":"t"}}))
            }
            _ => panic!("Unexpected {method}"),
        };
        let reply = handle("/v1/chat-controls/action", &body, &call).unwrap();
        assert_eq!(reply["native"]["created"], NEW);
    }
    #[test]
    fn active_configuration_never_resumes_or_inserts_defaults() {
        let calls = RefCell::new(Vec::new());
        let changed = RefCell::new(false);
        let call = |method: &str, params: Value| {
            calls
                .borrow_mut()
                .push((method.to_string(), params.clone()));
            Ok(match method {
                "thread/read" => {
                    let mut value = row("active");
                    if *changed.borrow() {
                        value["model"] = json!("selected");
                        value["reasoningEffort"] = json!("medium");
                    }
                    json!({"thread":value})
                }
                "model/list" => catalog(),
                "thread/settings/update" => {
                    *changed.borrow_mut() = true;
                    json!({})
                }
                _ => panic!("Unexpected method {method}"),
            })
        };
        let mut body = request("configure");
        body["model"] = json!("selected");
        body["effort"] = json!("medium");
        assert_eq!(
            handle("/v1/chat-controls/action", &body, &call).unwrap()["state"],
            "accepted"
        );
        let calls = calls.borrow();
        assert!(!calls.iter().any(|(m, _)| m == "thread/resume"));
        assert_eq!(
            calls
                .iter()
                .find(|(m, _)| m == "thread/settings/update")
                .unwrap()
                .1,
            json!({"threadId":ID,"model":"selected","effort":"medium"})
        );
    }
    #[test]
    fn unsupported_effort_never_dispatches_settings() {
        let call = |method: &str, _: Value| {
            Ok(match method {
                "thread/read" => json!({"thread":row("active")}),
                "model/list" => catalog(),
                _ => panic!("Unexpected write {method}"),
            })
        };
        let mut body = request("configure");
        body["model"] = json!("selected");
        body["effort"] = json!("invented");
        assert!(handle("/v1/chat-controls/action", &body, &call).is_err());
    }
    #[test]
    fn lost_goal_response_is_uncertain_and_is_not_retried() {
        let writes = RefCell::new(0);
        let call = |method: &str, params: Value| match method {
            "thread/read" => Ok(json!({"thread":row("idle")})),
            "thread/goal/set" => {
                *writes.borrow_mut() += 1;
                assert_eq!(
                    params,
                    json!({"threadId":ID,"origin":"user","status":"paused"})
                );
                Err("transport lost".into())
            }
            _ => panic!("Unexpected method {method}"),
        };
        let mut body = request("goal_set");
        body["status"] = json!("paused");
        assert_eq!(
            handle("/v1/chat-controls/action", &body, &call),
            Err("uncertain".into())
        );
        assert_eq!(*writes.borrow(), 1);
    }
    #[test]
    fn compact_rejects_active_and_does_not_claim_completion() {
        let call = |method: &str, _: Value| {
            Ok(match method {
                "thread/read" => json!({"thread":row("active")}),
                _ => panic!("Unexpected mutation {method}"),
            })
        };
        assert!(handle("/v1/chat-controls/action", &request("compact"), &call).is_err());
        let idle = |method: &str, _: Value| {
            Ok(match method {
                "thread/read" => json!({"thread":row("idle")}),
                "thread/compact/start" => json!({}),
                _ => panic!("Unexpected mutation {method}"),
            })
        };
        let result = handle("/v1/chat-controls/action", &request("compact"), &idle).unwrap();
        assert_eq!(result["state"], "accepted");
        assert!(result.get("completed").is_none());
    }
    #[test]
    fn usage_limit_is_not_resumable() {
        let call = |method: &str, _: Value| {
            Ok(match method {
                "thread/read" => json!({"thread":row("idle")}),
                "thread/goal/get" => json!({"goal":null}),
                "thread/turns/list" => {
                    json!({"data":[{"id":"previous","status":"failed","error":{"codexErrorInfo":"usageLimitExceeded"}}]})
                }
                _ => panic!("Unexpected write {method}"),
            })
        };
        let mut body = request("resume_interrupted");
        body["expected_turn_id"] = json!("previous");
        assert!(handle("/v1/chat-controls/action", &body, &call).is_err());
        assert!(!retryable(
            &json!({"codexErrorInfo":"other","message":"Model is temporarily unavailable: quota exhausted"})
        ));
    }
    #[test]
    fn idle_configuration_preserves_rights_and_null_presence() {
        let mut baseline = row("idle");
        baseline["thread"] = json!({"id":ID});
        baseline["cwd"] = json!("C:/project");
        baseline["approvalPolicy"] = json!("never");
        baseline["approvalsReviewer"] = json!("user");
        baseline["sandbox"] = json!("workspace-write");
        baseline["serviceTier"] = Value::Null;
        let updated = RefCell::new(false);
        let call = |method: &str, _: Value| {
            Ok(match method {
                "thread/read" => json!({"thread":row("idle")}),
                "model/list" => catalog(),
                "thread/settings/update" => {
                    *updated.borrow_mut() = true;
                    json!({})
                }
                "thread/resume" => {
                    let mut b = baseline.clone();
                    if *updated.borrow() {
                        b["model"] = json!("selected");
                        b["reasoningEffort"] = json!("medium");
                        b.as_object_mut().unwrap().remove("serviceTier");
                    }
                    b
                }
                _ => panic!("Unexpected method {method}"),
            })
        };
        let mut body = request("configure");
        body["model"] = json!("selected");
        body["effort"] = json!("medium");
        assert_eq!(
            handle("/v1/chat-controls/action", &body, &call),
            Err("uncertain".into())
        );
    }

    #[test]
    fn terminals_are_those_of_the_chat_and_nothing_else_is_passed_on() {
        let call = |method: &str, params: Value| {
            assert_eq!(method, "thread/backgroundTerminals/list");
            assert_eq!(params["threadId"], ID);
            Ok(
                json!({"data":[{"processId":"7","itemId":"x","command":"cargo\ntest","cwd":"D:/a",
                "cpuPercent":3.5,"rssKb":2048,"osPid":9}],"nextCursor":null}),
            )
        };
        let body = json!({"epoch":"e","thread_id":ID});
        let reply = handle("/v1/chat-controls/terminals", &body, &call).unwrap();
        assert_eq!(
            reply,
            json!({"terminals":[{"id":"7","command":"cargo test","cwd":"D:/a","cpu":3.5,"rss_kb":2048}]})
        );
        let odd = |_: &str, _: Value| Ok(json!({}));
        assert!(handle("/v1/chat-controls/terminals", &body, &odd).is_err());
    }
}
