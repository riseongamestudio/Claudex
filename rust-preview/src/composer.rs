use crate::attachments::{self, DraftFiles, Source};
use crate::relay::{self, Action};
use crate::ui::Icon;
use dioxus::prelude::*;
use serde_json::Value;
use std::{collections::HashMap, time::Duration};

fn split_quote(raw: &str) -> (&str, &str) {
    const SEP: &str = "\n\n## My request:\n";
    if raw.starts_with("# Response annotations:\n<response-annotations>\n")
        && let Some(i) = raw.find("\n</response-annotations>\n\n## My request:\n")
    {
        return raw.split_at(i + "\n</response-annotations>\n\n## My request:\n".len());
    }
    if raw.starts_with("# Quoted message\n> ")
        && let Some(i) = raw.find(SEP)
    {
        return raw.split_at(i + SEP.len());
    }
    ("", raw)
}

fn replace_draft(id: &str, text: &str) {
    let values = serde_json::json!([id, text]);
    let _ = document::eval(&format!(
        r#"{{const [id,value]={values},box=document.querySelector('.chatPane .composer > textarea');if(box?.closest('section')?.dataset.route===id){{const restore=()=>{{if(box.isConnected)box.value=window.CockdexQuotes.restore(box.parentElement.querySelector('.quoteTray'),value)}};if(window.CockdexQuotes)restore();else window.addEventListener('quotes-ready',restore,{{once:true}});}}}}"#
    ));
}

#[derive(Clone, PartialEq)]
pub struct Sending {
    pub op: uuid::Uuid,
    pub thread: String,
    pub start: u64,
    pub text: String,
    pub names: Vec<String>,
    pub accepted: bool,
}

impl Sending {
    pub fn matches(&self, row: &crate::history::Msg) -> bool {
        row.pos >= self.start
            && row.who == "Bạn"
            && row.peer.is_none()
            && (row.text.trim().replace("\r\n", "\n") == self.text.trim().replace("\r\n", "\n")
                || (!row.blocks.is_empty()
                    && crate::history::display_reply(&self.text).as_ref() == Some(&row.blocks)))
            && (self.names.is_empty() || row.images > 0 || !row.filenames.is_empty())
    }
}

#[component]
pub fn Composer(
    id: String,
    path: std::path::PathBuf,
    mut tick: Signal<u64>,
    mut inspector: Signal<bool>,
    mut search: Signal<bool>,
    mut settings: Signal<bool>,
    mut busy: Signal<bool>,
    mut files: Signal<DraftFiles>,
    mut drafts: Signal<HashMap<String, String>>,
    mut sending: Signal<Vec<Sending>>,
) -> Element {
    let mut version = use_signal(|| 0u64);

    let mut zoom = use_signal(|| None::<String>);
    let mut notice = use_signal(String::new);
    let mut menu = use_signal(|| false);
    let mut pending_model = use_signal(String::new);
    let mut names = use_signal(HashMap::<String, String>::new);
    let mut context = use_signal(|| false);
    let mut goal = use_signal(|| false);
    let show_goal = crate::use_presence(goal);
    let show_menu = crate::use_presence(menu);
    let show_context = crate::use_presence(context);
    use_future(move || async move {
        loop {
            // Relay state must continue to refresh while a turn is active.
            // Gating this on `busy` left an active chat showing an old
            // status/context snapshot until another user action occurred.
            tokio::time::sleep(Duration::from_secs(2)).await;
            version += 1;
        }
    });
    let target = id.clone();
    let history_file = path.clone();
    let status = use_resource(move || {
        let id = target.clone();
        let path = path.clone();
        let _ = version();
        async move {
            tokio::task::spawn_blocking(move || {
                let state = relay::read(&id, false);
                let meter =
                    crate::history::context_meter(state.as_ref().unwrap_or(&Value::Null), &path);
                (
                    state.and_then(|s| relay::pending(&id).map(|pending| (s, pending))),
                    meter,
                )
            })
            .await
            .unwrap_or_else(|_| (Err("Không đọc được trạng thái".into()), Value::Null))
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
            let result = tokio::task::spawn_blocking(move || relay::read(&id, true))
                .await
                .unwrap_or_else(|_| Err("Không đọc được model".into()));
            if let Ok(v) = &result {
                names.set(
                    v["models"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|m| {
                            Some((
                                m["model"].as_str()?.into(),
                                model_label(m["model"].as_str()?, m["name"].as_str()),
                            ))
                        })
                        .collect(),
                );
            }
            result
        }
    });
    let (snapshot_data, meter) = status
        .read()
        .clone()
        .map(|(data, meter)| (Some(data), meter))
        .unwrap_or_default();
    let (state, pending) = snapshot_data
        .clone()
        .and_then(Result::ok)
        .unwrap_or_default();
    let offline = match &snapshot_data {
        Some(Ok(_)) => None,
        Some(Err(e)) => Some(format!("{e} · Đang kết nối lại. Bạn vẫn có thể soạn nháp.")),
        None => None,
    };
    let disconnected = snapshot_data.is_none() || offline.is_some();
    let target = id.clone();
    let snapshot = state.clone();
    let waiting = pending.is_some();
    let file_id = id.clone();
    let file_id_for_paste = id.clone();
    let paste_buffer = use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(String::new())));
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
        if disconnected || busy() || waiting {
            return;
        }
        busy.set(true);
        notice.set(String::new());
        menu.set(false);
        let chat = target.clone();
        let s = snapshot.clone();
        let sent = matches!(action, Action::Send(..));
        let op = uuid::Uuid::new_v4();
        if let Action::Send(text, items) = &action {
            sending.write().push(Sending {
                op,
                thread: chat.clone(),
                start: history_file.metadata().map_or(0, |m| m.len()),
                text: text.clone(),
                names: items.iter().map(|x| x.name.clone()).collect(),
                accepted: false,
            });
            let _ = document::eval("document.querySelector('.stream')?.scrollTo({top:0})");
        }
        let clear = sent || matches!(action, Action::Compact);
        spawn(async move {
            let t = chat.clone();
            let result =
                tokio::task::spawn_blocking(move || relay::perform_with_id(&t, &s, action, op))
                    .await;
            if sent {
                let mut queue = sending.write();
                if matches!(&result, Ok(Ok(()))) {
                    if let Some(m) = queue.iter_mut().find(|m| m.op == op) {
                        m.accepted = true
                    }
                } else {
                    // The draft and attachments remain editable after failure.
                    queue.retain(|m| m.op != op);
                }
            }
            match result {
                Ok(Ok(())) => {
                    if sent {
                        files.write().remove(&chat);
                    }
                    if clear {
                        drafts.write().remove(&chat);
                        replace_draft(&chat, "");
                    }
                    tick += 1;
                }
                Ok(Err(e)) => notice.set(e),
                Err(_) => notice.set("Kiểm tra kết quả trong Codex".into()),
            }
            version += 1;
            busy.set(false)
        });
    };
    let send = use_callback(move |a| submit(a));
    let active = state["status"]["type"] == "active";
    let model = state["model"].as_str().unwrap_or("Model");
    let effort = state["effort"].as_str().unwrap_or("—");
    let effort_label = effort_name(effort);
    let model_name = names
        .read()
        .get(model)
        .cloned()
        .unwrap_or_else(|| model_label(model, None));
    let objective = state["goal"]["objective"]
        .as_str()
        .unwrap_or("Chưa có goal");
    let st = state["goal"]["status"].as_str().unwrap_or("");
    let goal_active = matches!(
        st,
        "active" | "running" | "in_progress" | "inProgress" | "queued" | "resuming"
    );
    let draft = drafts.read().get(&id).cloned().unwrap_or_default();
    // Only initialise on mount. The browser owns the live value, IME and caret.
    let initial = use_hook(|| (id.clone(), draft.clone()));
    let attached = files.read().get(&id).cloned().unwrap_or_default();
    let empty = draft.trim().is_empty() && attached.is_empty();
    let remove_id = id.clone();
    let can_resume = matches!(st, "blocked" | "usage_limited" | "usageLimited" | "paused");
    let interrupted = state["resume"]["available"] == true
        && state["resume"]["epoch"] == state["epoch"]
        && !active
        && state["resume"]["turn_id"]
            .as_str()
            .is_some_and(|v| !v.is_empty());
    let turn = state["resume"]["turn_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let window = meter["window"].as_u64();
    let used = meter["used"].as_u64();
    let saved = meter["saved"] == true;
    let ratio = used
        .zip(window)
        .map(|(u, w)| ((u as f64 / w as f64) * 100.).round().min(100.) as u64);
    let summary = match (used, window, ratio) {
        (Some(u), Some(w), Some(r)) => format!("{u} / {w} token · đã dùng {r}%"),
        _ => "Codex chưa báo lượng ngữ cảnh cho phiên này.".into(),
    };
    let percent = ratio.map(|p| format!("{p}%")).unwrap_or_else(|| "—".into());
    let waiting = pending.is_some();
    let locked = busy() || waiting;
    let controls_locked = locked || disconnected;
    let input_id = id.clone();
    let quote_id = id.clone();
    let button = if !empty {
        "send"
    } else if active {
        "stop"
    } else if can_resume || interrupted {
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
    } else if interrupted {
        "Tiếp tục lượt bị gián đoạn"
    } else {
        "Gửi"
    };
    let command = draft.clone();
    let cmd = command.trim();
    let hint = attached.is_empty() && cmd.starts_with('/') && !cmd.contains(char::is_whitespace);
    let options = [
        ("/compact", "Thu gọn ngữ cảnh"),
        ("/goal", "Mục tiêu"),
        ("/model", "Chọn model và effort"),
        ("/effort", "Mức suy luận"),
        ("/context", "Cửa sổ ngữ cảnh"),
        ("/agents", "Agent của phiên"),
        ("/search", "Tìm trong chat"),
        ("/settings", "Cài đặt"),
        ("/stop", "Dừng lượt đang chạy"),
        ("/resume", "Tiếp tục lượt hoặc goal"),
    ];
    let allowed = move |name: &str| match name {
        "/agents" | "/search" | "/settings" => true,
        _ if disconnected => false,
        "/compact" => !active,
        "/stop" => active,
        "/resume" => !active && (interrupted || can_resume),
        _ => true,
    };
    let exact = options
        .iter()
        .any(|(name, _)| *name == cmd && allowed(name));
    let command_id = id.clone();
    let resume_turn = turn.clone();
    let run = use_callback(move |name: &'static str| {
        if locked || !allowed(name) {
            return;
        }
        if name == "/compact" {
            send.call(Action::Compact);
            return;
        }
        drafts.write().remove(&command_id);
        replace_draft(&command_id, "");
        pending_model.set(String::new());
        menu.set(matches!(name, "/model" | "/effort"));
        goal.set(name == "/goal");
        context.set(name == "/context");
        match name {
            "/agents" => inspector.set(true),
            "/settings" => settings.set(true),
            "/search" => search.set(true),
            "/stop" if active => send.call(Action::Stop),
            "/resume" if can_resume => send.call(Action::Goal(true)),
            "/resume" if interrupted => send.call(Action::Resume(resume_turn.clone())),
            _ => {}
        }
    });
    let selected_command = options.iter().find(|(n, _)| *n == cmd).map(|(n, _)| *n);
    rsx! {
    div{class:"composer",
    if let Some(message)=offline{small{role:"status",class:"offlineDraft","{message}"}}
    if let Some(op)=pending.clone(){
    div{class:"warning","Chưa rõ kết quả · {op}"
    button{onclick:move|_|{if relay::acknowledge(&id,&op).is_ok(){notice.set(String::new());version+=1;}},"Đã kiểm tra trong Codex"}}
    }else if !notice().is_empty(){small{role:"status","{notice}"}}
    if show_goal&&!disconnected{
    div{class:"popover","data-closing":!goal(),inert:if !goal(){Some("inert")}else{None},
    strong{"Goal · {st}"} p{"{objective}"}
    if st=="active"||can_resume{button{class:"goalAction",disabled:locked,onclick:move|_|send.call(Action::Goal(can_resume)),if can_resume{"Tiếp tục goal"}else{"Tạm dừng goal"}}}
    GoalEditor{state:state.clone(),locked,on_action:move|action|send.call(action)}
    }
    }
    if show_menu&&!disconnected{
    div{class:"popover modelPicker","data-closing":!menu(),inert:if !menu(){Some("inert")}else{None},
    match models.read().as_ref(){
    Some(Ok(v)) if v["models"].is_array()=>{
        let list=v["models"].as_array().unwrap();
        let selected=pending_model();
        let selected=if selected.is_empty(){model}else{selected.as_str()};
        let chosen=list.iter().find(|m|m["model"]==selected).or_else(||list.first());
        rsx!{
            div{class:"modelPane",
                small{"Model"}
                for item in list{
                    {let code=item["model"].as_str().unwrap_or_default().to_owned();
                     let title=model_label(&code,item["name"].as_str());
                     let keep=item["efforts"].as_array().is_some_and(|a|a.iter().any(|e|e["value"]==effort));
                     let level=effort.to_owned();
                     rsx!{button{disabled:locked,aria_pressed:code==selected,
                         onclick:move|_|{
                             if keep {send.call(Action::Configure(code.clone(),level.clone()))}
                             else {pending_model.set(code.clone())}
                         },"{title}"}}}
                }
            }
            div{class:"modelPane modelRow",
                small{"Effort"}
                if let Some(item)=chosen{
                    for choice in item["efforts"].as_array().into_iter().flatten(){
                        button{disabled:locked,aria_pressed:item["model"]==model&&choice["value"]==effort,
                            onclick:{let m=item["model"].as_str().unwrap_or_default().to_owned();let e=choice["value"].as_str().unwrap_or_default().to_owned();move|_|send.call(Action::Configure(m.clone(),e.clone()))},
                            {effort_name(choice["value"].as_str().unwrap_or_default())}}
                    }
                }
            }
        }
    },
    Some(Err(e))=>rsx!{p{"{e}"}},_=>rsx!{small{"Đang tải…"}}
    }
    }
    }
    if show_context{div{class:"popover","data-closing":!context(),inert:if !context(){Some("inert")}else{None},strong{"Cửa sổ ngữ cảnh"}p{"{summary}"}if saved{small{"Lần ghi gần nhất trong lịch sử"}}}}
    if hint{
    div{class:"hints",for (name,desc) in options.into_iter().filter(|(n,_)|n.starts_with(cmd)){
    button{disabled:locked||!allowed(name),onclick:move|_|run.call(name),strong{"{name}"}span{"{desc}"}}
    }}
    }
    if !attached.is_empty(){div{class:"attachments",
    for file in attached.iter(){
      div{class:"attachment",key:"{file.key}",title:"{file.name}",
      if let Some(thumbnail)=&file.preview{
        button{class:"thumb",aria_label:"Xem ảnh",onclick:{let file=file.clone();move|_|zoom.set(file.view().map(str::to_owned))},img{src:"{thumbnail}",alt:"{file.name}"}}
      }else if attachments::is_video_name(&file.name){attachments::VideoAttachment{name:file.name.clone(),source:attachments::VideoSource::Draft(file.clone())}}
      else{span{class:"filename",Icon{name:"file"} span{"{file.name}"}}}
      button{class:"remove",disabled:locked,aria_label:"Gỡ tệp",onclick:{let key=file.key;let chat=remove_id.clone();move|_|{if let Some(items)=files.write().get_mut(&chat){items.retain(|f|f.key!=key)}}},Icon{name:"close"}}
      }
    }
    }}
    if let Some(src)=zoom(){attachments::ImageViewer{src,onclose:move|_|zoom.set(None)}}
    button{r#type:"button",class:"pasteFiles",hidden:true,disabled:locked,onclick:move|_|attach.call(Source::Paste)}
    input{r#type:"hidden",class:"pasteImage",oninput:move|e|{
        if busy()||waiting{return}
        let key=file_id_for_paste.clone();
        let frame=e.value();
        let Some((part,chunk))=frame.split_once(':') else{return};
        let mut buf=paste_buffer.borrow_mut();
        if part=="0"{buf.clear()}
        if part!="end"{
            if part.parse::<usize>()==Ok(buf.len()) && buf.len()+chunk.len()<=48*1024*1024{
                buf.push_str(chunk);
            }else{buf.clear()}
            return
        }
        if buf.is_empty()||chunk.parse::<usize>()!=Ok(buf.len()){
            buf.clear();notice.set("Không nhận đủ ảnh từ clipboard.".into());return
        }
        let data=std::mem::take(&mut *buf);
        drop(buf);
        busy.set(true);
        spawn(async move{
            match tokio::task::spawn_blocking(move||attachments::pasted_image(data)).await {
                Ok(Ok(image))=>files.write().entry(key).or_default().push(image),
                _=>notice.set("Không đọc được ảnh đã dán.".into()),
            }
            busy.set(false);
        });
    }}
    div{class:"quoteTray"}
    input{r#type:"hidden",class:"quoteInput",oninput:move|e|{
        let mut map=drafts.write();
        let entry=map.entry(quote_id.clone()).or_default();
        *entry=format!("{}{}",e.value(),split_quote(entry).1);
    }}
    textarea{rows:2,onkeydown:move|e|{
      if e.key()==Key::Escape{context.set(false);menu.set(false);goal.set(false)}


    },placeholder:"Nhắn cho Codex",onmounted:move|_|{if !initial.1.is_empty(){replace_draft(&initial.0,&initial.1)}},readonly:busy()&&sending.read().iter().any(|m|m.thread==input_id&&!m.accepted),oninput:move|e|{let mut map=drafts.write();let entry=map.entry(input_id.clone()).or_default();*entry=format!("{}{}",split_quote(entry).0,e.value());notice.set(String::new());}}
    div{class:"actions",
    button{class:"icon addImage",disabled:locked,title:"Chọn ảnh",aria_label:"Chọn ảnh",onclick:move|_|attach.call(Source::Images),Icon{name:"image"}}
    button{class:"icon addFile",disabled:locked,title:"Đính kèm tệp",aria_label:"Đính kèm tệp",onclick:move|_|attach.call(Source::Files),Icon{name:"file"}}
    button{class:if goal_active{"goalToggle icon goalActive"}else{"goalToggle icon"},disabled:controls_locked,title:"Goal",aria_label:"Goal",onclick:move|_|{goal.toggle();menu.set(false);context.set(false)},Icon{name:"goal"}}
    button{class:"contextUse",disabled:busy(),aria_label:"Cửa sổ ngữ cảnh",title:"{summary}",onclick:move|_|{context.toggle();goal.set(false);menu.set(false)}, "data-usage":"{percent}",span{class:"contextRing",style:"--usage:{ratio.unwrap_or(0)}%;"}}
    button{class:"models",disabled:controls_locked,onclick:move|_|{pending_model.set(String::new());menu.toggle();goal.set(false);context.set(false)},"{model_name} · {effort_label}" Icon{name:"chevron"}}
    button{class:"send","data-draft":!empty,title:label,aria_label:label,disabled:controls_locked||(empty&&!active&&!can_resume&&!interrupted)||(hint&&!exact),
    onclick:move|_|{
    if hint{if let Some(name)=selected_command{run.call(name)}}
    else if !empty{send.call(Action::Send(draft.clone(),attached.clone()))}
    else if active{send.call(Action::Stop)}
    else if can_resume{send.call(Action::Goal(true))}else if interrupted{send.call(Action::Resume(turn.clone()))}
    },Icon{name:button}}
    }
    }
    }
}

#[component]
fn GoalEditor(state: Value, locked: bool, on_action: EventHandler<Action>) -> Element {
    let mut editing = use_signal(|| false);
    let mut confirming = use_signal(|| false);
    let mut baseline = use_signal(|| state.clone());
    let mut objective = use_signal(String::new);
    let mut budget = use_signal(String::new);
    let mut selected_status = use_signal(String::new);
    let mut error = use_signal(String::new);
    let existing = state["goal"].is_object();
    let edit_state = state.clone();
    let clear_state = state.clone();
    rsx! {

        div { class:"goal-editor",
            if confirming() {
                strong { "Xóa goal này?" }
                p { {baseline.read()["goal"]["objective"].as_str().unwrap_or("").to_owned()} }
                p { "Mục tiêu sẽ được xóa khỏi phiên này." }
                div { class:"goal-edit-actions",
                    button { r#type:"button",disabled:locked,onclick:move |_|confirming.set(false),"Hủy" }
                    button { r#type:"button",class:"goal-delete",disabled:locked,onclick:move |_|{
                        on_action.call(Action::GoalClear{baseline:baseline(),confirmed:true});confirming.set(false);
                    },"Xác nhận xóa goal" }
                }
            } else if editing() {
                label { "Mục tiêu"
                    textarea { rows:3,value:objective(),disabled:locked,oninput:move |e|{objective.set(e.value());error.set(String::new());} }
                }
                label { "Giới hạn token · để trống nếu không giới hạn"
                    input { r#type:"text",inputmode:"numeric",value:budget(),disabled:locked,oninput:move |e|{budget.set(e.value());error.set(String::new());} }
                }
                label { "Trạng thái"
                    select { value:selected_status(),disabled:locked,onchange:move |e|selected_status.set(e.value()),
                        if existing { option { value:"","Giữ nguyên trạng thái hiện tại" } }
                        option { value:"active","Đang thực hiện" }
                        option { value:"paused","Tạm dừng" }
                        option { value:"complete","Hoàn tất" }
                    }
                }
                if !error().is_empty(){p{class:"warning",role:"status","{error}"}}
                div { class:"goal-edit-actions",
                    button { r#type:"button",disabled:locked,onclick:move |_|editing.set(false),"Hủy chỉnh sửa" }
                    button { r#type:"button",class:"goal-save",disabled:locked||objective.read().trim().is_empty(),onclick:move |_|{
                        let raw=budget();
                        let limit=if raw.trim().is_empty(){Value::Null}else{
                            match raw.trim().parse::<u64>().ok().filter(|n|*n>0&&*n<=1_000_000_000_000){Some(value)=>serde_json::json!(value),None=>{error.set("Giới hạn token phải là số nguyên dương, tối đa 10¹².".into());return}}
                        };
                        let mut changes=serde_json::json!({"objective":objective(),"token_budget":limit});
                        if !selected_status.read().is_empty(){changes["status"]=serde_json::json!(selected_status());}
                        on_action.call(Action::GoalSet{changes,baseline:baseline()});
                    },if existing{"Lưu goal"}else{"Tạo goal"} }
                }
            } else {
                div { class:"goal-edit-actions",
                    button { r#type:"button",disabled:locked,onclick:move |_|{
                        baseline.set(edit_state.clone());
                        objective.set(edit_state["goal"]["objective"].as_str().unwrap_or("").into());
                        budget.set(edit_state["goal"]["tokenBudget"].as_u64().map(|v|v.to_string()).unwrap_or_default());
                        selected_status.set(if edit_state["goal"].is_null(){"active".into()}else{String::new()});
                        error.set(String::new());editing.set(true);
                    },if existing{"Chỉnh sửa mục tiêu và giới hạn"}else{"Tạo goal"} }
                    if existing {
                        button { r#type:"button",class:"goal-delete",disabled:locked,onclick:move |_|{baseline.set(clear_state.clone());confirming.set(true);},"Xóa goal…" }
                    }
                }
            }
        }
    }
}

fn model_label(code: &str, name: Option<&str>) -> String {
    let raw = name.filter(|s| !s.is_empty()).unwrap_or(code);
    if !raw.to_ascii_lowercase().starts_with("gpt-") {
        return raw.to_owned();
    }
    raw.split('-')
        .map(|v| match v.to_ascii_lowercase().as_str() {
            "gpt" => "GPT".into(),
            "astra" => "Astra".into(),
            "sol" => "Sol".into(),
            "terra" => "Terra".into(),
            _ => v.to_owned(),
        })
        .collect::<Vec<String>>()
        .join(" ")
}
fn effort_name(value: &str) -> &str {
    match value {
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra High",
        "max" => "Max",
        "ultra" => "Ultra",
        "persistent" => "Persistent",
        _ => value,
    }
}
