use crate::{activity::Activity, history::Msg};
use dioxus::prelude::*;
use std::{path::PathBuf, sync::Arc};
#[component]
pub fn Icon(name: &'static str) -> Element {
    if name == "logo" {
        use base64::Engine;
        static LOGO: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let src = LOGO.get_or_init(|| {
            let data = base64::engine::general_purpose::STANDARD
                .encode(include_bytes!("../assets/cockdex.svg"));
            format!("data:image/svg+xml;base64,{data}")
        });
        // Keep the mark transparent.  The surface/background belongs to the
        // placement (header, monitor, tray), so one context cannot leak its
        // rounded tile into another context.
        return rsx! { span { class: "appLogoSurface", img { class: "appLogo", alt: "", draggable: "false", src: src.as_str() } } };
    }
    let d = match name {
        "account" => {
            "M15.5 8a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0 M5 20v-1a5 5 0 0 1 5-5h4a5 5 0 0 1 5 5v1"
        }
        "adjust" => {
            "M3 7h4m4 0h10M3 17h10m4 0h4M11 7a2 2 0 1 1-4 0 2 2 0 0 1 4 0M17 17a2 2 0 1 1-4 0 2 2 0 0 1 4 0"
        }
        "pointer" => "M4 3 20 11 13 13 11 20Z M13 13 20 20",
        "pointerOff" => "M3 3 21 21 M8 5 21 11 16 12 M12 16 11 21 5 8",
        "mini" => {
            "M21 9V6a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h3 M13 12h6a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2h-6a2 2 0 0 1-2-2v-4a2 2 0 0 1 2-2Z"
        }
        "expand" => {
            "M9 4H5a2 2 0 0 0-2 2v3 M15 4h4a2 2 0 0 1 2 2v3 M3 15v3a2 2 0 0 0 2 2h4 M21 15v3a2 2 0 0 1-2 2h-4"
        }
        "clock" => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 6v6l4 2",
        "filter" => "M3 6h18M6 12h12M9 18h6",
        "sidebar" => {
            "M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2Z M9 4v16"
        }
        "chat" => {
            "M5 4h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9l-5 3v-3a2 2 0 0 1-1-2V6a2 2 0 0 1 2-2Z M8 9h8 M8 13h5"
        }
        "find" => "M17 10.5a6.5 6.5 0 1 1-13 0 6.5 6.5 0 1 1 13 0M15.5 15.5 21 21",
        "image" => {
            "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z M3 17l5-5 4 4 4-5 5 6 M10 8a1.5 1.5 0 1 1-3 0 1.5 1.5 0 1 1 3 0"
        }
        "file" => "M20 11 11 20a6 6 0 0 1-8-8L13 2a4 4 0 0 1 6 6L9 18a2 2 0 0 1-3-3l9-9",
        "close" => "M6 6l12 12M6 18 18 6",
        "back" => "M14 5l-7 7 7 7",
        "down" => "M12 4v16m-7-7 7 7 7-7",
        "send" => "M12 20V4m-7 7 7-7 7 7",
        "stop" => "M6 6h12v12H6z",
        "play" => "M7 4l12 8-12 8z",
        "goal" => "M21 12a9 9 0 1 1-9-9M17 12a5 5 0 1 1-5-5M12 12 21 3M17 3v4h4",
        "theme" => "M21 13a9 9 0 0 1-10-10 9 9 0 1 0 10 10Z",
        "steps" => "M4 6h2m4 0h10M4 12h2m4 0h10M4 18h2m4 0h10",
        "switch" => "M4 8h15l-4-4m5 12H5l4 4",
        "sessions" => {
            "M7 4h10a3 3 0 0 1 3 3v10a3 3 0 0 1-3 3H7a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3zM8 9h8M8 14h5"
        }
        "chart" => "M4 19h16M6 15v-4m6 4V5m6 10V8",
        "fold" => "M9 5l8 7-8 7z",
        "more" => "M5 12h.2M12 12h.2M19 12h.2",
        _ => "M6 9l6 6 6-6",
    };
    rsx! {svg{class:if name=="fold"{"foldIcon"}else{"glyph"},width:20,height:20,view_box:"0 0 24 24",stroke:"currentColor",stroke_width:if name=="more"{"3.5"}else{"1.75"},fill:if matches!(name,"stop"|"play"|"fold"){"currentColor"}else{"none"},stroke_linecap:"round",stroke_linejoin:"round","aria-hidden":"true",path{d}}}
}
pub fn groups(rows: Vec<Arc<Msg>>, search: bool) -> Vec<Vec<Arc<Msg>>> {
    let mut all: Vec<Vec<Arc<Msg>>> = vec![];
    for m in rows {
        let operation = |v: &Msg| v.tool.as_ref().is_some_and(|t| t.kind != "peer");
        if !search && operation(&m) && all.last().is_some_and(|g| operation(&g[0])) {
            all.last_mut().unwrap().push(m);
        } else {
            all.push(vec![m])
        }
    }
    all
}
#[component]
pub fn Steps(rows: Vec<Arc<Msg>>, path: PathBuf, located: bool) -> Element {
    let mut expanded = use_signal(|| false);
    let n = rows.len();
    let patches = rows
        .iter()
        .filter(|m| m.tool.as_ref().is_some_and(|t| t.kind == "patch"))
        .count();
    let last = &rows[n - 1].tool.as_ref().unwrap().title;
    let mut summaries =
        use_signal(std::collections::HashMap::<String, crate::activity::ToolSummary>::new);
    let scan_rows = rows.clone();
    let scan_path = path.clone();
    use_resource(use_reactive!(|scan_rows, scan_path| {
        let rows = scan_rows.clone();
        let path = scan_path.clone();
        let total = rows.len();
        async move {
            let mut stamp = None;
            for _ in 0..300 {
                let current = std::fs::metadata(&path)
                    .ok()
                    .map(|m| (m.len(), m.modified().ok()));
                if current != stamp {
                    stamp = current;
                    let rows = rows.clone();
                    let path = path.clone();
                    if let Ok(values) = tokio::task::spawn_blocking(move || {
                        crate::activity::summaries(&path, &rows)
                    })
                    .await
                    {
                        let done = values.len() == total;
                        summaries.set(values);
                        if done {
                            break;
                        }
                    }
                }
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
        }
    }));
    let (count, seconds) = rows
        .iter()
        .filter_map(|r| summaries.read().get(&r.tool.as_ref()?.call)?.seconds)
        .fold((0usize, 0.), |(n, t), v| (n + 1, t + v));
    let duration = format!(
        "{}{}",
        if count < n { "≥ " } else { "" },
        crate::activity::duration(seconds)
    );
    rsx! {
    div{class:"steps",
    if n>=2{
    button{class:"groupToggle",aria_expanded:expanded(),onclick:move|_|expanded.toggle(),
    Icon{name:"steps"} b{"{n} thao tác"} if patches>0{span{class:"patchCount","{patches} lần sửa"}}
    if !expanded(){span{class:"last","{last}"}}
    if count>0{small{class:"groupTime",title:"Tổng thời lượng các thao tác đã đo","{duration}"}}
    Icon{name:"fold"}}
    }
    if n<2||expanded()||located{
        div{class:"timeline",for row in rows.iter(){Activity{key:"{row.pos}-{located}",row:row.clone(),path:path.clone(),located,summary:summaries.read().get(&row.tool.as_ref().unwrap().call).cloned()}}}
    }
    }
    }
}

#[component]
pub fn RoutingNotice(row: Arc<Msg>) -> Element {
    rsx! {
        div { class:"routingNotice", title:"{row.at}", aria_label:"Đổi tài khoản",
            Icon { name:"switch" }
            span { "{row.text}" }
        }
    }
}

/// One full conversation group, shared by the main reader and session cards.
#[component]
pub fn ChatGroup(
    rows: Vec<Arc<Msg>>,
    path: PathBuf,
    #[props(default)] chats: Vec<crate::history::Chat>,
    #[props(default)] located: bool,
    #[props(default)] expanded: bool,
    #[props(default)] onopen: EventHandler<String>,
) -> Element {
    let Some(row) = rows.first().cloned() else {
        return rsx! {};
    };
    if row.who == crate::history::SWITCH_NOTICE {
        return rsx! { RoutingNotice{row} };
    }
    if let Some(peer) = crate::history::peer_label(&row, &chats) {
        return rsx! { PeerMessage{row,path,peer,expanded:expanded||located,onopen} };
    }
    if row.tool.is_some() {
        return rsx! {div{class:"toolBlock",Steps{rows,path,located}}};
    }
    rsx! {
        article{class:if row.who=="Bạn"{"mine"}else if row.who=="Codex"{"other"}else{"incoming"},
            small{"{row.who} · " {timestamp(&row.at)}}
            if row.images>0{crate::attachments::Gallery{path:path.clone(),pos:row.pos}}
            for (index,filename) in row.filenames.iter().enumerate(){
                if crate::attachments::is_video_name(filename){crate::attachments::VideoAttachment{name:filename.clone(),source:crate::attachments::VideoSource::History{path:path.clone(),pos:row.pos,index}}}
                else{span{class:"historyFile",Icon{name:"file"} "{filename}"}}
            }
            if row.who=="Codex"{div{class:"md",dangerous_inner_html:crate::markup::html_text(&row.text)}}
            else if !row.blocks.is_empty(){div{class:"replyBody",for (quoted,value) in row.blocks.iter(){if *quoted{blockquote{"{value}"}}else{span{"{value}"}}}}}
            else if !row.text.is_empty(){div{"{row.text}"}}
        }
    }
}

#[derive(Clone, Copy)]
pub struct OpenChild(pub Callback<(PathBuf, String)>);
#[component]
pub fn PeerMessage(
    row: Arc<Msg>,
    path: PathBuf,
    peer: serde_json::Value,
    expanded: bool,
    onopen: EventHandler<String>,
) -> Element {
    let mut open = use_signal(|| expanded);
    let outgoing = peer["out"] == true;
    let label = peer["kind"].as_str().unwrap_or("Chat");
    let name = peer["name"].as_str().unwrap_or("");
    let open_child = try_consume_context::<OpenChild>();
    let origin = path.clone();
    let target = peer["thread"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| peer["agent_ref"].as_str().map(|v| format!("agent:{v}")));
    rsx! {
        article{class:if outgoing{"peerRow"}else{"peerRow in"},
            div{class:"peerHead",
                if !row.text.is_empty(){button{class:"peerFold",aria_expanded:open(),aria_label:if open(){"Thu gọn"}else{"Mở rộng"},onclick:move|_|open.toggle(),Icon{name:"fold"}}}
                if name.is_empty(){span{"{label}"}}else{
                    span{class:"peerKind",title:"{label}",Icon{name:match label{"Agent"=>"account","Hẹn giờ"=>"clock",_=>"chat"}} span{"{label}"}}
                    if let Some(id)=target{button{class:"peerName",onclick:move|_|{if let Some(key)=id.strip_prefix("agent:"){if let Some(cb)=open_child{cb.0.call((origin.clone(),key.to_owned()))}}else{onopen.call(id.clone())}},"{name}"}}else{span{"{name}"}}}
                if let Some(warning)=peer["warning"].as_str(){span{class:"peerWarn","{warning}"}}
                small{{timestamp(&row.at)}}
            }
            if !row.text.is_empty(){div{class:if open(){"peerText"}else{"peerText folded"},"{row.text}"}}
            if row.images>0{crate::attachments::Gallery{path:path.clone(),pos:row.pos}}
            for (index,filename) in row.filenames.iter().enumerate(){
                if crate::attachments::is_video_name(filename){crate::attachments::VideoAttachment{name:filename.clone(),source:crate::attachments::VideoSource::History{path:path.clone(),pos:row.pos,index}}}
                else{span{class:"historyFile",Icon{name:"file"} "{filename}"}}
            }
        }
    }
}

#[component]
pub fn SearchHit(
    row: Arc<Msg>,
    query: String,
    peer: Option<serde_json::Value>,
    open: EventHandler<()>,
) -> Element {
    let label = peer
        .as_ref()
        .and_then(|p| p["name"].as_str().or(p["kind"].as_str()))
        .unwrap_or(&row.who);
    let Some([left, hit, right]) = crate::history::excerpt(&row, &crate::history::fold(&query))
    else {
        return rsx! {};
    };
    rsx! {
        article { class:"searchHit",
            small { "{label} · " {timestamp(&row.at)} }
            div { "{left}" mark { "{hit}" } "{right}" }
            button { class:"context", onclick:move |_|open.call(()), "Xem trong hội thoại →" }
        }
    }
}

pub fn timestamp(at: &str) -> Element {
    if let Some((day, time)) = at.split_once(" · ") {
        rsx! { time { "{time}" span { class:"stampDay", " {day}" } } }
    } else {
        rsx! { time { "{at}" } }
    }
}

pub fn use_minutes() -> i64 {
    let mut clock = use_signal(|| chrono::Utc::now().timestamp());
    use_future(move || async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            clock.set(chrono::Utc::now().timestamp());
        }
    });
    clock()
}
pub fn since(now: i64, at: i64) -> String {
    let t = now.saturating_sub(at);
    if at <= 0 {
        String::new()
    } else if t < 60 {
        "Vừa xong".into()
    } else if t < 3600 {
        format!("{} phút trước", t / 60)
    } else if t < 86400 {
        format!("{} giờ trước", t / 3600)
    } else {
        format!("{} ngày trước", t / 86400)
    }
}

#[component]
pub fn Elapsed(since: i64) -> Element {
    let mut now = use_signal(|| chrono::Utc::now().timestamp());
    use_future(move || async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            now.set(chrono::Utc::now().timestamp());
        }
    });
    if since <= 0 {
        return rsx! {};
    }
    let t = (now() - since).max(0);
    let label = if t < 60 {
        format!("{t}s")
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    };
    rsx! {time{class:"actionClock",title:"Thời gian từ thao tác gần nhất","{label}"}}
}
#[component]
pub fn ResponseStatus(pending: bool, since: i64) -> Element {
    rsx! {div{class:"responseLine",role:"status",if pending{span{class:"pendingDot"} "Cần phản hồi"}else{i{class:"liveDot"}"Đang phản hồi…" Elapsed{since}}}}
}
