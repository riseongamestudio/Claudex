use crate::history::Msg;
use crate::markup;
use dioxus::prelude::*;
use serde_json::Value;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::PathBuf,
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub kind: &'static str,
    pub call: String,
    pub title: String,
}
fn short(s: &str) -> String {
    s.split_whitespace()
        .take(40)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(160)
        .collect()
}
// A functions.exec record is JavaScript, not necessarily a shell command.
// Only classify a direct leading invocation. Never evaluate stored code or
// infer a tool from a quoted example in a script.
fn script_title(raw: &str) -> (&'static str, String) {
    let script = raw.trim_start();
    let script = if script.starts_with("// @exec:") {
        script.split_once('\n').map_or("", |(_, rest)| rest.trim_start())
    } else { script };
    let invocation = script.strip_prefix("text(").or_else(|| script.strip_prefix("image("))
        .unwrap_or(script).trim_start().trim_start_matches('(');
    let invocation = invocation.strip_prefix("await ").unwrap_or(invocation).trim_start();
    let method = invocation.strip_prefix("tools.").and_then(|s| s.split_once('(')).map(|(s,_)|s.trim());
    let (kind, name) = match method {
        Some("write_stdin") => ("wait", "Theo dõi tiến trình"),
        Some("view_image") => ("image", "Xem ảnh"),
        Some("exec_command") => ("shell", "Chạy lệnh"),
        Some("apply_patch") => ("edit", "Chỉnh sửa tệp"),
        Some("web__run") => ("web", "Tra cứu trên web"),
        Some("goals__get_goal") => ("goal", "Xem mục tiêu"),
        Some("goals__update_goal") => ("goal", "Cập nhật mục tiêu"),
        Some("clock__curr_time") => ("wait", "Kiểm tra thời gian"),
        Some("mcp__codex_app__read_thread") => ("read", "Đọc hội thoại"),
        Some("mcp__codex_app__list_threads") => ("find", "Tìm hội thoại"),
        _ => ("code", "Chạy mã"),
    };
    (kind, name.into())
}

pub fn parse(p: &Value, pos: u64) -> Option<Msg> {
    let name = p["name"].as_str()?.rsplit('.').next()?;
    let call = p["call_id"].as_str()?.to_string();
    let raw = p["arguments"]
        .as_str()
        .or(p["input"].as_str())
        .unwrap_or_default();
    let a = serde_json::from_str::<Value>(raw).unwrap_or_default();
    let cmd = a["cmd"].as_str().unwrap_or_default();
    let text = |key: &str| a[key].as_str().unwrap_or_default().to_string();
    let (kind, title, detail) = match name {
        "apply_patch" => {
            let files = raw
                .lines()
                .filter_map(|l| {
                    l.strip_prefix("*** Update File: ")
                        .or_else(|| l.strip_prefix("*** Add File: "))
                        .or_else(|| l.strip_prefix("*** Delete File: "))
                })
                .collect::<Vec<_>>();
            (
                "patch",
                format!("Sửa {} tệp · {}", files.len(), files.first().unwrap_or(&"")),
                raw.to_string(),
            )
        }
        "view_image" => (
            "image",
            format!(
                "Xem ảnh · {}",
                text("path").rsplit(['\\', '/']).next().unwrap_or_default()
            ),
            String::new(),
        ),
        "send_message" | "send_message_to_thread" | "followup_task" => {
            let dest = a["target"]
                .as_str()
                .or(a["thread_id"].as_str()).or(a["threadId"].as_str())
                .unwrap_or_default();
            let label = if name == "send_message_to_thread" {
                "Chat"
            } else {
                "Agent"
            };
            let target = dest.rsplit('/').next().unwrap_or("").replace('_', " ");
            let msg = a["message"].as_str().or(a["input"].as_str()).or(a["prompt"].as_str()).unwrap_or("");
            ("peer", format!("{} · {}", label, target), msg.to_string())
        }
        "spawn_agent" => (
            "agent",
            format!("Tạo agent · {}", text("task_name").replace('_', " ")),
            text("message"),
        ),
        "list_agents" => ("agent", "Kiểm tra danh sách agent".into(), String::new()),
        "wait_agent" => ("wait", "Chờ agent".into(), String::new()),
        "write_stdin" => ("wait", "Theo dõi tiến trình".into(), String::new()),
        "exec_command" => {
            let lower = cmd.trim_start().to_lowercase();
            let (kind, prefix) = if lower.starts_with("rg ")
                || lower.starts_with("select-string ")
                || lower.starts_with("grep ")
            {
                ("find", "Tìm")
            } else if lower.starts_with("get-content ") || lower.starts_with("cat ") {
                ("read", "Đọc")
            } else if lower.starts_with("get-childitem ") || lower.starts_with("ls ") {
                ("read", "Liệt kê")
            } else if lower.starts_with("cargo test") || lower.starts_with("pytest ") {
                ("test", "Kiểm thử")
            } else {
                ("shell", "Chạy")
            };
            (
                kind,
                format!(
                    "{prefix} · {}",
                    if kind == "shell" || kind == "test" {
                        cmd
                    } else {
                        cmd.split_once(' ').map(|v| v.1).unwrap_or(cmd)
                    }
                ),
                cmd.to_string(),
            )
        }
        "exec" => {
            let code = a["code"].as_str().unwrap_or(raw);
            let (kind, label) = script_title(code);
            (kind, label, code.to_owned())
        }
        "js" => ("code", a["title"].as_str().unwrap_or("Chạy mã").to_owned(), text("code")),
        "wait" => ("wait", "Chờ kết quả".into(), String::new()),
        "interrupt_agent" => ("agent", "Dừng agent".into(), text("target")),
        "get_goal" => ("goal", "Xem mục tiêu".into(), String::new()),
        "update_goal" => ("goal", "Cập nhật mục tiêu".into(), text("status")),
        "web_search" | "run" => {
            let terms = a["search_query"].as_array().into_iter().flatten()
                .filter_map(|v|v["q"].as_str()).collect::<Vec<_>>().join("\n");
            let query = if terms.is_empty() { text("query") } else { terms };
            let label = if query.is_empty() { "Tra cứu trên web".into() } else { format!("Tra cứu · {query}") };
            ("web", label, query)
        }
        _ => ("tool", name.replace('_', " "), String::new()),
    };
    Some(Msg {
        images: 0,
        filenames: Vec::new(),
        pos,
        who: "Codex".into(),
        peer: if kind=="peer"{a["target"].as_str().or(a["threadId"].as_str()).or(a["thread_id"].as_str()).map(str::to_owned)}else{None},
        text: detail,
        at: String::new(),
        tool: Some(Tool {
            kind,
            call,
            title: short(&title),
        }),
    })
}
pub(crate) fn output(
    path: PathBuf,
    pos: u64,
    call: &str,
) -> Result<(String, Option<String>), String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
    let mut r = BufReader::new(f.take(64 * 1024 * 1024));
    let mut line = Vec::new();
    loop {
        line.clear();
        if r.read_until(b'\n', &mut line).map_err(|e| e.to_string())? == 0 {
            break;
        }
        if !memchr::memmem::find(&line, call.as_bytes()).is_some() {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let p = &v["payload"];
        if v["type"] != "response_item"
            || p["channel"] == "analysis"
            || p["call_id"] != call
            || !matches!(
                p["type"].as_str(),
                Some("function_call_output" | "custom_tool_call_output")
            )
        {
            continue;
        }
        let data = &p["output"];
        let mut text = data.as_str().unwrap_or_default().to_string();
        let mut img = None;
        for part in data.as_array().into_iter().flatten() {
            if let Some(t) = part["text"].as_str() {
                text.push_str(t)
            }
            if let Some(url) = part["image_url"].as_str().filter(|u| {
                [
                    "data:image/png;base64,",
                    "data:image/jpeg;base64,",
                    "data:image/webp;base64,",
                ]
                .iter()
                .any(|s| u.starts_with(s))
            }) {
                img = Some(url.to_owned());
            }
        }
        if let Ok(obj) = serde_json::from_str::<Value>(&text) {
            if let Some(s) = obj["output"].as_str() {
                text = s.to_owned()
            }
        }
        if text.chars().count() > 12000 {
            text = text.chars().take(12000).collect::<String>() + "\n… Đã rút gọn đầu ra";
        }
        return Ok((text, img));
    }
    Err("Chưa tìm thấy kết quả tương ứng trong 64 MiB tiếp theo.".into())
}
#[component]
pub fn Activity(row: Arc<Msg>, path: PathBuf, located: bool) -> Element {
    let tool = row.tool.as_ref().unwrap();
    let kind = tool.kind;
    let mut open = use_signal(|| located);
    let mut zoom = use_signal(|| false);
    let id = tool.call.clone();
    let pos = row.pos;
    let response = use_resource(move || {
        let id = id.clone();
        let path = path.clone();
        let show = open();
        async move {
            if !show || matches!(kind, "patch" | "peer") {
                return None;
            }
            Some(
                tokio::task::spawn_blocking(move || output(path, pos, &id))
                    .await
                    .unwrap_or_else(|_| Err("Không đọc được kết quả".into())),
            )
        }
    });
    let icon = match kind {
        "code" => "M8 6l-6 6 6 6M16 6l6 6-6 6M14 3l-4 18",
        "web" => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M3 12h18M12 3Q4 12 12 21Q20 12 12 3",
        "goal" => "M21 12a9 9 0 1 1-9-9M17 12a5 5 0 1 1-5-5M12 12 21 3M17 3v4h4",
        "patch" | "edit" => "M4 16 16 4l4 4L8 20H4z M14 6l4 4",
        "find" => "M16 10a6 6 0 1 1-12 0 6 6 0 1 1 12 0M15 15l5 5",
        "image" => "M3 4h18v16H3z M3 16l6-6 5 5 3-3 4 4 M16 8h1",
        "read" => "M5 3h10l4 4v14H5z M9 11h6M9 15h6",
        "wait" => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 6v6l4 2",
        "agent" | "peer" => "M16 8a4 4 0 1 1-8 0 4 4 0 1 1 8 0M4 21a8 6 0 1 1 16 0",
        "test" => "M3 12l6 6L21 5",
        _ => "M4 6l6 6-6 6M12 18h8",
    };
    let title = &tool.title;
    rsx! {
    div{class:if kind=="peer"{"activity peer"}else{"activity"},
    button{class:"operation",aria_expanded:open(),onclick:move|_|open.toggle(),
    svg{view_box:"0 0 24 24",width:16,height:16,stroke:"currentColor",stroke_width:"1.7",fill:"none",stroke_linecap:"round",stroke_linejoin:"round",path{d:icon}}
    span{"{title}"} span{class:"arrow",if open(){"⌄"}else{"›"}}}
    if kind=="peer"{div{class:if open(){"peerText"}else{"peerText folded"},"{row.text}"}}
    else if open(){
    div{class:"detail",
    if kind=="patch"{div{class:"md",dangerous_inner_html:markup::diff(&row.text)}}
    else{
    if !row.text.is_empty(){pre{"{row.text}"}}
    match response.read().as_ref().and_then(|v|v.as_ref()){
    Some(Ok((txt,img)))=>rsx!{
    if let Some(src)=img{button{class:if zoom(){"photo zoom"}else{"photo"},onclick:move|_|zoom.toggle(),img{src:"{src}",alt:"Ảnh đã xem"}}}
    if !txt.is_empty(){pre{class:"result","{txt}"}}else if img.is_none(){small{"Không có nội dung trả về"}}},
    Some(Err(e))=>rsx!{small{"{e}"}},None=>rsx!{small{"Đang đọc kết quả…"}}
    }
    }
    }
    }
    }
    }
}
