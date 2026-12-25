//! A native approval in the form of a question, so that every client that can
//! answer a question can answer it. Only decisions Codex itself offers are
//! listed, and the answer goes back as exactly the decision it names.
use serde_json::{Value, json};
use std::collections::HashSet;

/// Longer than anyone reads on a card. Nobody approves what is not shown.
const SHOWN: usize = 16_000;
const ONCE: &str = "Cho phép một lần";
const SESSION: &str = "Cho phép trong phiên này";
const ALWAYS: &str = "Luôn cho phép";
const DENY: &str = "Từ chối";
const STOP: &str = "Từ chối và dừng";

struct Choice {
    label: String,
    about: String,
    result: Value,
}

fn choice(label: impl Into<String>, about: impl Into<String>, result: Value) -> Choice {
    Choice {
        label: label.into(),
        about: about.into(),
        result,
    }
}

/// The same request as a question, or None when it cannot be told in full.
pub fn question(request: &Value) -> Option<Value> {
    let (text, choices) = read(request)?;
    let options = choices
        .iter()
        .map(|c| json!({"label":c.label,"description":c.about}))
        .collect::<Vec<_>>();
    let mut card = request.clone();
    card["method"] = json!(super::INPUT);
    card["approval"] = request["method"].clone();
    card["item"] = json!({});
    card["params"] = json!({"itemId":request["params"]["itemId"],"questions":[{
        "id":"0","header":"Codex xin phép","question":text,"options":options,"isOther":false}]});
    Some(card)
}

/// The native result for the chosen label.
pub fn result(request: &Value, label: &str) -> Option<Value> {
    let (_, choices) = read(request)?;
    let chosen = choices.into_iter().find(|c| c.label == label)?;
    Some(chosen.result)
}

fn read(request: &Value) -> Option<(String, Vec<Choice>)> {
    let p = &request["params"];
    let (lines, mut choices) = match request["method"].as_str()? {
        "item/commandExecution/requestApproval" => command(p)?,
        "item/fileChange/requestApproval" => files(p, &request["item"]),
        "item/permissions/requestApproval" => permissions(p)?,
        "mcpServer/elicitation/request" => elicitation(p)?,
        _ => return None,
    };
    let mut labels = HashSet::new();
    choices.retain(|c| labels.insert(c.label.clone()));
    let text = lines.join("\n");
    (!choices.is_empty() && !text.contains('\0') && text.chars().count() <= SHOWN)
        .then_some((text, choices))
}

fn said(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn command(p: &Value) -> Option<(Vec<String>, Vec<Choice>)> {
    let network = &p["networkApprovalContext"];
    let head = match p["kind"].as_str() {
        _ if network.is_object() => "Kết nối mạng",
        None | Some("command" | "humanCommand") => "Chạy lệnh",
        Some("writeStdin") => "Gõ vào lệnh đang chạy",
        Some(_) => return None,
    };
    let mut lines = vec![said(&p["reason"]).unwrap_or_else(|| head.into())];
    if network.is_object() {
        lines.push(format!(
            "{} ({})",
            said(&network["host"])?,
            said(&network["protocol"])?
        ));
    }
    lines.extend(said(&p["command"]));
    if p["additionalPermissions"].is_object() {
        lines.extend(profile(&p["additionalPermissions"])?);
    }
    if lines.len() == 1 && said(&p["reason"]).is_none() {
        return None;
    }
    let plain = [json!("accept"), json!("decline")];
    let offered = match p["availableDecisions"].as_array() {
        Some(rows) => rows.as_slice(),
        None => &plain,
    };
    let choices = offered.iter().filter_map(|decision| {
        let (label, about) = match decision.as_str() {
            Some("accept") => (ONCE.to_owned(), String::new()),
            Some("acceptForSession") => (SESSION.to_owned(), String::new()),
            Some("decline") => (DENY.to_owned(), String::new()),
            Some("cancel") => (STOP.to_owned(), String::new()),
            Some(_) => return None,
            None => standing(decision)?,
        };
        Some(choice(label, about, json!({"decision":decision})))
    });
    Some((lines, choices.collect()))
}

/// A decision that writes a rule down for later says which rule.
fn standing(decision: &Value) -> Option<(String, String)> {
    let fields = decision.as_object().filter(|o| o.len() == 1)?;
    let (kind, rule) = fields.iter().next()?;
    match kind.as_str() {
        "acceptWithExecpolicyAmendment" => {
            let words = rule["execpolicy_amendment"].as_array()?;
            let words = words
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()?;
            (!words.is_empty()).then(|| {
                let start = words.join(" ");
                (ALWAYS.into(), format!("Mọi lệnh bắt đầu bằng: {start}"))
            })
        }
        "applyNetworkPolicyAmendment" => {
            let rule = &rule["network_policy_amendment"];
            let host = said(&rule["host"])?;
            match rule["action"].as_str()? {
                "allow" => Some((format!("{ALWAYS} {host}"), String::new())),
                "deny" => Some((format!("Luôn chặn {host}"), String::new())),
                _ => None,
            }
        }
        _ => None,
    }
}

fn files(p: &Value, item: &Value) -> (Vec<String>, Vec<Choice>) {
    let mut lines = vec![said(&p["reason"]).unwrap_or_else(|| "Sửa tệp".into())];
    let paths = item["changes"].as_array().into_iter().flatten();
    let paths: Vec<_> = paths.filter_map(|c| said(&c["path"])).collect();
    if paths.is_empty() {
        lines.push("Codex không cho biết tệp nào.".into());
    }
    lines.extend(paths);
    if let Some(root) = said(&p["grantRoot"]) {
        lines.push(format!("Được ghi trong {root} tới hết phiên"));
    }
    let choices = [
        (ONCE, "accept"),
        (SESSION, "acceptForSession"),
        (DENY, "decline"),
    ];
    let choices = choices.map(|(label, d)| choice(label, "", json!({"decision":d})));
    (lines, choices.into())
}

fn permissions(p: &Value) -> Option<(Vec<String>, Vec<Choice>)> {
    let wanted = &p["permissions"];
    let mut lines = vec![said(&p["reason"]).unwrap_or_else(|| "Thêm quyền".into())];
    lines.extend(profile(wanted)?);
    let choices = vec![
        choice(ONCE, "", json!({"permissions":wanted,"scope":"turn"})),
        choice(SESSION, "", json!({"permissions":wanted,"scope":"session"})),
        choice(DENY, "", json!({"permissions":{},"scope":"turn"})),
    ];
    Some((lines, choices))
}

/// Every permission asked for, a line each. None if one is of an unknown
/// shape: it must not be granted unseen.
fn profile(v: &Value) -> Option<Vec<String>> {
    let mut lines = Vec::new();
    for (kind, asked) in v.as_object()?.iter().filter(|(_, v)| !v.is_null()) {
        match kind.as_str() {
            "network" => {
                if asked["enabled"] == true {
                    lines.push("Dùng mạng".into());
                }
            }
            "fileSystem" => {
                for (field, rows) in asked.as_object()?.iter().filter(|(_, v)| !v.is_null()) {
                    match field.as_str() {
                        "read" | "write" => {
                            for path in rows.as_array()? {
                                lines.push(format!("{} {}", access(field)?, said(path)?));
                            }
                        }
                        "entries" => {
                            for row in rows.as_array()? {
                                let path = &row["path"];
                                let place = said(&path["path"])
                                    .or_else(|| said(&path["pattern"]))
                                    .or_else(|| {
                                        let v = &path["value"];
                                        let mut place = said(&v["kind"])?;
                                        for part in [&v["path"], &v["subpath"]] {
                                            if let Some(part) = said(part) {
                                                place = format!("{place} {part}");
                                            }
                                        }
                                        Some(place)
                                    })?;
                                lines.push(format!("{} {place}", access(row["access"].as_str()?)?));
                            }
                        }
                        "globScanMaxDepth" => {}
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
    }
    (!lines.is_empty()).then_some(lines)
}

fn access(kind: &str) -> Option<&'static str> {
    match kind {
        "read" => Some("Đọc"),
        "write" => Some("Ghi"),
        "deny" => Some("Chặn"),
        _ => None,
    }
}

/// A tool of a server asks for a yes, or for a form to be filled in. A form
/// is filled in on the computer; from here it can only be turned down.
fn elicitation(p: &Value) -> Option<(Vec<String>, Vec<Choice>)> {
    let mut lines = vec![said(&p["message"])?];
    let params = &p["_meta"]["tool_params"];
    if params.as_object().is_some_and(|o| !o.is_empty()) {
        lines.push(serde_json::to_string_pretty(params).ok()?);
    }
    let mut choices = Vec::new();
    let fields = p["requestedSchema"]["properties"].as_object();
    if p["mode"] == "form" && fields.is_some_and(|f| f.is_empty()) {
        choices.push(choice(ONCE, "", json!({"action":"accept","content":{}})));
    } else {
        lines.push("Muốn đồng ý thì mở Codex trên máy tính để điền.".into());
    }
    choices.push(choice(DENY, "", json!({"action":"decline","content":null})));
    Some((lines, choices))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(card: &Value) -> Vec<String> {
        let rows = card["params"]["questions"][0]["options"].as_array();
        rows.unwrap()
            .iter()
            .map(|o| o["label"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn a_command_offers_what_codex_offers_and_answers_with_it() {
        let rule = json!({"acceptWithExecpolicyAmendment":{"execpolicy_amendment":["mkdir","-p"]}});
        let request = json!({"method":"item/commandExecution/requestApproval","item":{},"params":{
            "itemId":"i","kind":"command","command":"mkdir -p x",
            "availableDecisions":["accept",rule,{"later":{}},"cancel"]}});
        let card = question(&request).unwrap();
        assert_eq!(labels(&card), [ONCE, ALWAYS, STOP]);
        let asked = &card["params"]["questions"][0];
        assert_eq!(asked["question"], "Chạy lệnh\nmkdir -p x");
        assert!(
            asked["options"][1]["description"]
                .as_str()
                .unwrap()
                .contains("mkdir -p")
        );
        assert_eq!(result(&request, ALWAYS).unwrap(), json!({"decision":rule}));
        assert_eq!(
            result(&request, STOP).unwrap(),
            json!({"decision":"cancel"})
        );
        // Not offered this time.
        assert!(result(&request, SESSION).is_none());
        assert!(result(&request, DENY).is_none());
    }

    #[test]
    fn nothing_is_offered_that_cannot_be_shown() {
        let ask = |params: Value| {
            question(&json!({"method":"item/commandExecution/requestApproval","params":params}))
        };
        assert!(ask(json!({"command":"x".repeat(SHOWN)})).is_none());
        assert!(ask(json!({})).is_none());
        assert!(ask(json!({"command":"x","kind":"new"})).is_none());
        assert!(
            ask(json!({"command":"x","additionalPermissions":{"camera":{"enabled":true}}}))
                .is_none()
        );
        let shown =
            ask(json!({"command":"x","additionalPermissions":{"network":{"enabled":true}}}));
        let shown = shown.unwrap();
        assert_eq!(
            shown["params"]["questions"][0]["question"],
            "Chạy lệnh\nx\nDùng mạng"
        );
    }

    #[test]
    fn files_permissions_and_tools_answer_in_their_own_shapes() {
        let files = json!({"method":"item/fileChange/requestApproval","params":{},
            "item":{"changes":[{"path":"/a"},{"path":"/b"}]}});
        assert_eq!(
            question(&files).unwrap()["params"]["questions"][0]["question"],
            "Sửa tệp\n/a\n/b"
        );
        assert_eq!(
            result(&files, SESSION).unwrap(),
            json!({"decision":"acceptForSession"})
        );
        let wanted = json!({"fileSystem":{"entries":[{"access":"write","path":{"type":"path","path":"/c"}}]},"network":null});
        let grant =
            json!({"method":"item/permissions/requestApproval","params":{"permissions":wanted}});
        assert_eq!(
            question(&grant).unwrap()["params"]["questions"][0]["question"],
            "Thêm quyền\nGhi /c"
        );
        assert_eq!(
            result(&grant, ONCE).unwrap(),
            json!({"permissions":wanted,"scope":"turn"})
        );
        assert_eq!(result(&grant, DENY).unwrap()["permissions"], json!({}));
        let tool = |properties: Value| {
            json!({"method":"mcpServer/elicitation/request","params":{"mode":"form","message":"Gửi?",
                "requestedSchema":{"type":"object","properties":properties}}})
        };
        assert_eq!(
            result(&tool(json!({})), ONCE).unwrap(),
            json!({"action":"accept","content":{}})
        );
        let form = tool(json!({"name":{"type":"string"}}));
        assert_eq!(labels(&question(&form).unwrap()), [DENY]);
    }
}
