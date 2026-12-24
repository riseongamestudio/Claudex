use crate::history::Msg;
use crate::{markup, ui::Icon};
#[path = "activity_summary.rs"]
mod summary;
use dioxus::prelude::*;
use serde_json::Value;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::PathBuf,
    sync::Arc,
};
pub use summary::{ToolSummary, duration, summaries};

#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub kind: &'static str,
    pub call: String,
    pub title: String,
    pub started_at: Option<i64>,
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
// Inspect syntax only. Never run stored code, and skip quoted examples/comments.
fn first_tool_call(script: &str) -> Option<(&str, &str)> {
    let b = script.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if matches!(b[i], b'\'' | b'"' | b'`') {
            let quote = b[i];
            i += 1;
            while i < b.len() {
                if b[i] == b'\\' {
                    i = (i + 2).min(b.len());
                } else if b[i] == quote {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
        } else if b[i..].starts_with(b"//") {
            i += 2;
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b[i..].starts_with(b"/*") {
            i += 2;
            while i + 1 < b.len() && &b[i..i + 2] != b"*/" {
                i += 1;
            }
            i = (i + 2).min(b.len());
        } else if b[i..].starts_with(b"tools.")
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric() && b[i - 1] != b'_')
        {
            let start = i + 6;
            let mut end = start;
            while end < b.len() && (b[end].is_ascii_alphanumeric() || b[end] == b'_') {
                end += 1;
            }
            let rest = script[end..].trim_start();
            if let Some(args) = rest.strip_prefix('(') {
                return Some((&script[start..end], args));
            }
            i = end;
        } else {
            i += 1;
        }
    }
    None
}
fn quoted_end(b: &[u8], mut i: usize) -> usize {
    let quote = b[i];
    i += 1;
    while i < b.len() {
        if b[i] == b'\\' {
            i = (i + 2).min(b.len());
        } else if b[i] == quote {
            return i + 1;
        } else {
            i += 1;
        }
    }
    i
}
fn literal_arg(args: &str, key: &str) -> Option<String> {
    let args = args.trim_start();
    if !args.starts_with('{') {
        return None;
    }
    let b = args.as_bytes();
    let mut i = 1;
    let mut depth = 1;
    while i < b.len() && depth > 0 {
        if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b[i..].starts_with(b"/*") {
            i += 2;
            while i + 1 < b.len() && &b[i..i + 2] != b"*/" {
                i += 1;
            }
            i = (i + 2).min(b.len());
            continue;
        }
        let start = i;
        if matches!(b[i], b'\'' | b'"' | b'`') {
            i = quoted_end(b, i);
        } else if b[i].is_ascii_alphabetic() || b[i] == b'_' {
            i += 1;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
        } else {
            match b[i] {
                b'{' | b'[' | b'(' => depth += 1,
                b'}' | b']' | b')' => depth -= 1,
                _ => (),
            };
            i += 1;
            continue;
        }
        if depth != 1 || args[start..i].trim_matches(['\'', '"']) != key {
            continue;
        }
        let mut value = i;
        while value < b.len() && b[value].is_ascii_whitespace() {
            value += 1;
        }
        if b.get(value) != Some(&b':') {
            continue;
        }
        value += 1;
        while value < b.len() && b[value].is_ascii_whitespace() {
            value += 1;
        }
        let first = *b.get(value)?;
        if first == b'"' {
            return serde_json::from_str(&args[value..quoted_end(b, value)]).ok();
        }
        if first == b'\'' {
            let end = quoted_end(b, value);
            return Some(
                args[value + 1..end.checked_sub(1)?]
                    .replace("\\'", "'")
                    .replace("\\\\", "\\"),
            );
        }
        if first.is_ascii_digit() {
            let end = b[value..]
                .iter()
                .position(|v| !v.is_ascii_digit())
                .map_or(b.len(), |v| value + v);
            return Some(args[value..end].into());
        }
        return None;
    }
    None
}
fn script_title(raw: &str) -> (&'static str, String) {
    let Some((method, args)) = first_tool_call(raw) else {
        let target = raw
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with("//"))
            .unwrap_or("");
        return ("code", format!("Chạy mã · {}", short(target)));
    };
    let (kind, name, key) = match method {
        "write_stdin" => ("wait", "Theo dõi tiến trình", "session_id"),
        "view_image" => ("image", "Xem ảnh", "path"),
        "exec_command" => ("shell", "Chạy lệnh", "cmd"),
        "apply_patch" => ("edit", "Chỉnh sửa tệp", ""),
        "web__run" => ("web", "Tra cứu trên web", "q"),
        "goals__get_goal" => ("goal", "Xem mục tiêu", "thread_id"),
        "goals__update_goal" => ("goal", "Cập nhật mục tiêu", "status"),
        "clock__curr_time" => ("wait", "Kiểm tra thời gian", ""),
        "mcp__codex_app__update_up_next" => ("goal", "Cập nhật tiến độ", "status"),
        "mcp__codex_app__send_message_to_thread" => ("peer_action", "Gửi tin nhắn", "threadId"),
        "mcp__codex_app__read_thread" => ("read", "Đọc hội thoại", "thread_id"),
        "mcp__codex_app__list_threads" => ("find", "Tìm hội thoại", "query"),
        _ => ("code", "Chạy mã", ""),
    };
    let target = if key.is_empty() {
        None
    } else {
        literal_arg(args, key)
    };
    (
        kind,
        match target {
            Some(v) if !v.is_empty() => format!("{name} · {}", short(&v)),
            _ if kind == "code" => format!("{name} · {}", method.replace("__", ".")),
            _ => name.into(),
        },
    )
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
                .or(a["thread_id"].as_str())
                .or(a["threadId"].as_str())
                .unwrap_or_default();
            let label = if name == "send_message_to_thread" {
                "Chat"
            } else {
                "Agent"
            };
            let target = dest.rsplit('/').next().unwrap_or("").replace('_', " ");
            let msg = a["message"]
                .as_str()
                .or(a["input"].as_str())
                .or(a["prompt"].as_str())
                .unwrap_or("");
            ("peer", format!("{} · {}", label, target), msg.to_string())
        }
        "spawn_agent" => (
            "agent",
            format!("Tạo agent · {}", text("task_name").replace('_', " ")),
            text("message"),
        ),
        "list_agents" => (
            "agents",
            "Kiểm tra danh sách agent".into(),
            text("path_prefix"),
        ),
        "sleep" => {
            let ms = a["duration_ms"]
                .as_u64()
                .or_else(|| p["arguments"]["duration_ms"].as_u64());
            let label = match ms {
                Some(n) if n % 60000 == 0 && n > 0 => format!("Tạm chờ {} phút", n / 60000),
                Some(n) if n % 1000 == 0 => format!("Tạm chờ {} giây", n / 1000),
                Some(n) => format!("Tạm chờ {n} ms"),
                None => "Tạm chờ".into(),
            };
            ("sleep", label, String::new())
        }
        "request_user_input_async" => (
            "question",
            "Hỏi người dùng".into(),
            a["questions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|q| q["title"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        "send_message_to_user_async" => ("question", "Báo cho người dùng".into(), text("message")),
        "curr_time" => ("wait", "Xem giờ hiện tại".into(), String::new()),
        "wait_agent" => ("wait", "Chờ agent".into(), String::new()),
        "write_stdin" => (
            "wait",
            format!("Theo dõi tiến trình · {}", a["session_id"]),
            String::new(),
        ),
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
        "js" => {
            let code = text("code");
            let title = a["title"]
                .as_str()
                .filter(|v| !v.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| script_title(&code).1);
            ("code", title, code)
        }
        "wait" => (
            "wait",
            format!("Chờ kết quả · {}", text("cell_id")),
            String::new(),
        ),
        "interrupt_agent" => (
            "agent",
            format!(
                "Dừng agent · {}",
                text("target")
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .replace('_', " ")
            ),
            String::new(),
        ),
        "get_goal" => ("goal", "Xem mục tiêu".into(), String::new()),
        "update_goal" => ("goal", "Cập nhật mục tiêu".into(), text("status")),
        "web_search" | "run" => {
            let terms = a["search_query"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v["q"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let query = if terms.is_empty() {
                text("query")
            } else {
                terms
            };
            let label = if query.is_empty() {
                "Tra cứu trên web".into()
            } else {
                format!("Tra cứu · {query}")
            };
            ("web", label, query)
        }
        _ => ("tool", name.replace('_', " "), String::new()),
    };
    Some(Msg {
        blocks: vec![],
        images: 0,
        filenames: Vec::new(),
        pos,
        who: "Codex".into(),
        peer: if kind == "peer" {
            a["target"]
                .as_str()
                .or(a["threadId"].as_str())
                .or(a["thread_id"].as_str())
                .map(str::to_owned)
        } else {
            None
        },
        text: detail,
        at: String::new(),
        tool: Some(Tool {
            kind,
            call,
            title: short(&title),
            started_at: None,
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
        let mut text = if let Some(text) = data.as_str() {
            text.to_owned()
        } else if data.is_object()
            || data
                .as_array()
                .is_some_and(|parts| parts.iter().all(|part| part.get("type").is_none()))
        {
            serde_json::to_string(data).unwrap_or_default()
        } else {
            String::new()
        };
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
pub fn Activity(
    row: Arc<Msg>,
    path: PathBuf,
    located: bool,
    #[props(default)] summary: Option<ToolSummary>,
) -> Element {
    let tool = row.tool.as_ref().unwrap();
    let kind = tool.kind;
    if kind == "sleep" {
        return rsx! {div{class:"activity",div{class:"operation passive",
            Icon{name:"clock"}span{class:"operationTitle","{tool.title}"}
            if let Some(info)=summary.as_ref(){
                if info.label=="Có tin mới"{small{"Có tin mới"}}
                if info.state=="failure"{small{class:"toolStatus failure","Bị gián đoạn"}}
                else if let Some(duration)=&info.duration{small{class:"toolDuration","Đã chờ {duration}"}}
            }
        }}};
    }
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
        "agent" | "agents" | "peer" => "M16 8a4 4 0 1 1-8 0 4 4 0 1 1 8 0M4 21a8 6 0 1 1 16 0",
        "test" => "M3 12l6 6L21 5",
        "shell" => "M4 6l6 6-6 6M12 18h8",
        "question" => "M4 4h16v13H9l-5 4z M9 9a3 3 0 1 1 5 2l-2 1m0 2v.1",
        _ => "M3 4h7v7H3zM14 4h7v7h-7zM3 15h7v6H3zM14 15h7v6h-7z",
    };
    let title = &tool.title;
    rsx! {
    div{class:if kind=="peer"{"activity peer"}else{"activity"},
    button{class:"operation",aria_expanded:open(),onclick:move|_|open.toggle(),
    svg{view_box:"0 0 24 24",width:16,height:16,stroke:"currentColor",stroke_width:"1.7",fill:"none",stroke_linecap:"round",stroke_linejoin:"round",path{d:icon}}
    span{class:"operationTitle","{title}"}
    if let Some(info)=summary.as_ref(){span{class:"toolMeta",
        span{class:format!("toolStatus {}",info.state),"{info.label}"}
        if let Some(duration)=info.duration.as_ref(){small{class:"toolDuration","{duration}"}}
    }}
    Icon{name:"fold"}}
    if kind=="peer"{div{class:if open(){"peerText"}else{"peerText folded"},"{row.text}"}}
    else if open(){
    div{class:"detail",
    if kind=="patch"{div{class:"md",dangerous_inner_html:markup::diff(&row.text)}}
    else{
    if !row.text.is_empty(){pre{"{row.text}"}}
    match response.read().as_ref().and_then(|v|v.as_ref()){
    Some(Ok((txt,img)))=>rsx!{
    if let Some(src)=img{button{class:"photo",onclick:move|_|zoom.set(true),img{src:"{src}",alt:"Ảnh đã xem"}} if zoom(){crate::attachments::ImageViewer{src:src.clone(),onclose:move|_|zoom.set(false)}}}
    if kind=="agents"{AgentList{text:txt.clone()}}
    else if !txt.is_empty(){pre{class:"result","{txt}"}}else if img.is_none(){small{"Không có nội dung trả về"}}},
    Some(Err(e))=>rsx!{small{"{e}"}},None=>rsx!{small{"Đang đọc kết quả…"}}
    }
    }
    }
    }
    }
    }
}

#[component]
fn AgentList(text: String) -> Element {
    let Some(rows) = summary::agent_rows(&text) else {
        return rsx! {pre{class:"result","{text}"}};
    };
    rsx! {div{class:"agentList",
        if rows.is_empty(){small{"Không có agent"}}
        for row in rows {div{class:"agentItem",
            span{class:"agentName","{row.name}"}
            span{class:format!("agentStatus {}",row.state),"{row.status}"}
            if !row.id.is_empty(){small{class:"agentId","{row.id}"}}
        }}
    }}
}

#[cfg(test)]
mod activity_tests {
    use super::*;
    #[test]
    fn script_targets_ignore_quoted_examples_and_nested_fields() {
        assert_eq!(
            script_title(
                r#"// tools.write_stdin({session_id: 9})
const example = "tools.view_image({path:'fake'})";
text(await tools.exec_command({cmd:"cargo test --lib", workdir:"C:/Project"}));"#
            ),
            ("shell", "Chạy lệnh · cargo test --lib".into())
        );
        assert_eq!(
            script_title("text(await tools.write_stdin({session_id: 71234}));"),
            ("wait", "Theo dõi tiến trình · 71234".into())
        );
        assert_eq!(
            literal_arg(r#"{options:{cmd:"fake"}, cmd:"actual"})"#, "cmd"),
            Some("actual".into())
        );
        assert_eq!(
            literal_arg(
                r#"{title:"example, cmd: 'fake'", cmd: commandVariable})"#,
                "cmd"
            ),
            None
        );
        assert_eq!(
            literal_arg("{other:1}); tools.exec_command({cmd:'later'})", "cmd"),
            None
        );
    }
}
