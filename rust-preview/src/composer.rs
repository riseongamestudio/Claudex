use crate::attachments::{self, DraftFiles, Source};
use crate::relay::{self, Action};
use crate::ui::Icon;
use dioxus::prelude::*;
use serde_json::Value;
use std::{collections::HashMap, time::Duration};

#[component]
pub fn Composer(
    id: String,
    mut tick: Signal<u64>,
    mut busy: Signal<bool>,
    mut files: Signal<DraftFiles>,
    mut drafts: Signal<HashMap<String, String>>,
) -> Element {
    let mut version = use_signal(|| 0u64);

    let mut zoom = use_signal(|| None::<String>);
    let mut notice = use_signal(String::new);
    let mut menu = use_signal(|| false);
    let mut goal = use_signal(|| false);
    use_future(move || async move {
        loop {
            tokio::time::sleep(Duration::from_secs(8)).await;
            if !busy() {
                version += 1;
            }
        }
    });
    let target = id.clone();
    let status = use_resource(move || {
        let id = target.clone();
        let _ = version();
        async move {
            tokio::task::spawn_blocking(move || {
                let state = relay::read(&id, false)?;
                let pending = relay::pending(&id)?;
                Ok::<_, String>((state, pending))
            })
            .await
            .unwrap_or_else(|_| Err("Không đọc được trạng thái".into()))
        }
    });
    let target = id.clone();
    let models = use_resource(move || {
        let id = target.clone();
        let open = menu();
        async move {
            if !open {
                return Ok(Value::Null);
            }
            tokio::task::spawn_blocking(move || relay::read(&id, true))
                .await
                .unwrap_or_else(|_| Err("Không đọc được model".into()))
        }
    });
    let snapshot_data = status.read().clone();
    let (state, pending) = snapshot_data
        .clone()
        .and_then(Result::ok)
        .unwrap_or_default();
    let target = id.clone();
    let snapshot = state.clone();
    let waiting = pending.is_some();
    let file_id = id.clone();
    let attach = use_callback(move |source: Source| {
        if busy() || waiting {
            return;
        }
        let key = file_id.clone();
        busy.set(true);
        notice.set(String::new());
        spawn(async move {
            match tokio::task::spawn_blocking(move || attachments::pick(source)).await {
                Ok(Ok(added)) => files.write().entry(key).or_default().extend(added),
                Ok(Err(e)) => notice.set(e),
                Err(_) => notice.set("Không đọc được tệp.".into()),
            }
            busy.set(false);
        });
    });
    let mut submit = move |action: Action| {
        if busy() || waiting {
            return;
        }
        busy.set(true);
        notice.set(String::new());
        menu.set(false);
        let chat = target.clone();
        let s = snapshot.clone();
        let sent = matches!(action, Action::Send(..));
        let clear = sent || matches!(action, Action::Compact);
        spawn(async move {
            let t = chat.clone();
            let result = tokio::task::spawn_blocking(move || relay::perform(&t, &s, action)).await;
            match result {
                Ok(Ok(())) => {
                    if sent {
                        files.write().remove(&chat);
                    }
                    if clear {
                        drafts.write().remove(&chat);
                    }
                    tick += 1;
                    notice.set("Codex đã tiếp nhận".into())
                }
                Ok(Err(e)) => notice.set(e),
                Err(_) => notice.set("Kiểm tra kết quả trong Codex".into()),
            }
            version += 1;
            busy.set(false)
        });
    };
    let send = use_callback(move |a| submit(a));
    match snapshot_data {
        Some(Ok(_)) => {}
        Some(Err(e)) => return rsx! {footer{"{e} · Tự kết nối lại"}},
        None => return rsx! {footer{"Đang kết nối…"}},
    };
    let active = state["status"]["type"] == "active";
    let model = state["model"].as_str().unwrap_or("Model");
    let effort = state["effort"].as_str().unwrap_or("—");
    let objective = state["goal"]["objective"]
        .as_str()
        .unwrap_or("Chưa có goal");
    let st = state["goal"]["status"].as_str().unwrap_or("");
    let draft = drafts.read().get(&id).cloned().unwrap_or_default();
    let attached = files.read().get(&id).cloned().unwrap_or_default();
    let empty = draft.trim().is_empty() && attached.is_empty();
    let remove_id = id.clone();
    let can_resume = matches!(st, "blocked" | "usage_limited" | "usageLimited" | "paused");
    let waiting = pending.is_some();
    let locked = busy() || waiting;
    let input_id = id.clone();
    let button = if !empty {
        "send"
    } else if active {
        "stop"
    } else if can_resume {
        "play"
    } else {
        "send"
    };
    let label = if !empty {
        "Gửi"
    } else if active {
        "Dừng"
    } else if can_resume {
        "Tiếp tục goal"
    } else {
        "Gửi"
    };
    let command = draft.clone();
    let cmd = command.trim();
    let hint = attached.is_empty() && cmd.starts_with('/') && !cmd.contains(char::is_whitespace);
    let title = if active {
        "Đang chạy"
    } else {
        "Sẵn sàng"
    };
    rsx! {
    div{class:"composer",
    if let Some(op)=pending.clone(){
    div{class:"warning","Chưa rõ kết quả · {op}"
    button{onclick:move|_|{if relay::acknowledge(&id,&op).is_ok(){notice.set(String::new());version+=1;}},"Đã kiểm tra trong Codex"}}
    }else if !notice().is_empty(){small{role:"status","{notice}"}}
    if goal(){
    div{class:"popover",
    strong{"Goal · {st}"} p{"{objective}"}
    if st=="active"||can_resume{button{class:"goalAction",disabled:locked,onclick:move|_|send.call(Action::Goal(can_resume)),if can_resume{"Tiếp tục goal"}else{"Tạm dừng goal"}}}
    }
    }
    if menu(){
    div{class:"popover",
    match models.read().as_ref(){
    Some(Ok(v)) if v["models"].is_array()=>rsx!{
    for item in v["models"].as_array().unwrap(){
    div{class:"modelRow",strong{{item["name"].as_str().unwrap_or_default()}}
    for choice in item["efforts"].as_array().into_iter().flatten(){
    button{disabled:locked,class:if item["model"]==model&&choice["value"]==effort{"current"}else{""},
    onclick:{let m=item["model"].as_str().unwrap_or_default().to_owned();let e=choice["value"].as_str().unwrap_or_default().to_owned();move|_|send.call(Action::Configure(m.clone(),e.clone()))},
    {choice["value"].as_str().unwrap_or_default()}}
    }
    }
    }
    },
    Some(Err(e))=>rsx!{p{"{e}"}},_=>rsx!{small{"Đang tải…"}}
    }
    }
    }
    if hint{
    div{class:"hints",
    if "/compact".starts_with(cmd){button{disabled:active||locked,onclick:move|_|send.call(Action::Compact),"/compact · Thu gọn ngữ cảnh"}}
    if "/goal".starts_with(cmd){button{onclick:move|_|goal.set(true),"/goal · Xem mục tiêu"}}
    }
    }
    if !attached.is_empty(){div{class:"attachments",
    for file in attached.iter(){
      div{class:"attachment",key:"{file.key}",title:"{file.name}",
      if let Some(thumbnail)=&file.preview{
        button{class:"thumb",aria_label:"Xem ảnh",onclick:{let file=file.clone();move|_|zoom.set(file.view().map(str::to_owned))},img{src:"{thumbnail}",alt:"{file.name}"}}
      }else{span{class:"filename",Icon{name:"file"} span{"{file.name}"}}}
      button{class:"remove",disabled:locked,aria_label:"Gỡ tệp",onclick:{let key=file.key;let chat=remove_id.clone();move|_|{if let Some(items)=files.write().get_mut(&chat){items.retain(|f|f.key!=key)}}},Icon{name:"close"}}
      }
    }
    }}
    if let Some(src)=zoom(){button{class:"photo zoom",aria_label:"Đóng ảnh",onclick:move|_|zoom.set(None),onkeydown:move|e|if e.key()==Key::Escape{zoom.set(None)},onmounted:move|e|async move{let _=e.set_focus(true).await;},img{src:"{src}",alt:"Ảnh đã gắn"}}}
    textarea{rows:2,onkeydown:move|e|{
      if e.modifiers().contains(if cfg!(target_os="macos"){Modifiers::META}else{Modifiers::CONTROL})&&e.code()==Code::KeyV&&attachments::has_clip_files(){
          e.prevent_default();if !e.is_auto_repeating(){attach.call(Source::Paste)}
      }
    },placeholder:"Nhắn cho Codex",value:"{draft}",disabled:busy(),oninput:move|e|{drafts.write().insert(input_id.clone(),e.value());notice.set(String::new());}}
    div{class:"actions",
    button{class:"icon addImage",disabled:locked,title:"Chọn ảnh",aria_label:"Chọn ảnh",onclick:move|_|attach.call(Source::Images),Icon{name:"image"}}
    button{class:"icon addFile",disabled:locked,title:"Đính kèm tệp",aria_label:"Đính kèm tệp",onclick:move|_|attach.call(Source::Files),Icon{name:"file"}}
    button{class:"goalToggle icon",title:"Goal",aria_label:"Goal",onclick:move|_|{goal.toggle();menu.set(false)},Icon{name:"goal"}}
    small{"{title}"}
    button{class:"models",onclick:move|_|{menu.toggle();goal.set(false)},"{model} · {effort}" Icon{name:"chevron"}}
    button{class:"send",title:label,aria_label:label,disabled:locked||(empty&&!active&&!can_resume)||(hint&&cmd!="/compact"&&cmd!="/goal")||(cmd=="/compact"&&active),
    onclick:move|_|{
    if attached.is_empty()&&draft.trim()=="/goal"{goal.set(true);menu.set(false)}
    else if attached.is_empty()&&draft.trim()=="/compact"{send.call(Action::Compact)}
    else if !empty{send.call(Action::Send(draft.clone(),attached.clone()))}
    else if active{send.call(Action::Stop)}
    else if can_resume{send.call(Action::Goal(true))}
    },Icon{name:button}}
    }
    }
    }
}
