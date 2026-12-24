use crate::{
    history::{self, Res},
    relay,
    ui::Icon,
};
use dioxus::prelude::*;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
fn db(p: PathBuf) -> Res<Connection> {
    let c = Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "Chưa có dữ liệu trên máy này")?;
    c.busy_timeout(Duration::from_millis(180))
        .map_err(|e| e.to_string())?;
    Ok(c)
}
fn date(n: i64) -> String {
    chrono::DateTime::from_timestamp_millis(n)
        .map(|v| {
            v.with_timezone(&chrono::Local)
                .format("%H:%M:%S · %d/%m")
                .to_string()
        })
        .unwrap_or_default()
}
pub fn agents(home: &Path, id: &str) -> Res<Vec<history::Chat>> {
    let root = home
        .join("sessions")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let c = db(home.join("state_5.sqlite"))?;
    let load = |sql: &str| -> Res<Vec<history::Chat>> {
        let mut q = c.prepare(sql).map_err(|e| e.to_string())?;
        let rows = q
            .query_map([id], |r| {
                Ok(history::Chat {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    path: PathBuf::from(r.get::<_, String>(2)?),
                    updated: r.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        Ok(rows.flatten().collect())
    };
    let sanitize = |rows: Vec<history::Chat>, strict_name: bool| {
        rows.into_iter()
            .filter_map(|mut t| {
                t.path = t.path.canonicalize().ok()?;
                if !t.path.starts_with(&root) || uuid::Uuid::parse_str(&t.id).is_err() {
                    return None;
                }
                if strict_name
                    && !t
                        .path
                        .file_name()?
                        .to_str()?
                        .ends_with(&format!("-{}.jsonl", t.id))
                {
                    return None;
                }
                Some(t)
            })
            .collect::<Vec<_>>()
    };
    let strict = sanitize(
        load(
            "SELECT t.id,coalesce(nullif(t.agent_nickname,''),nullif(t.name,''),'Agent'),t.rollout_path,t.updated_at FROM threads t JOIN thread_spawn_edges e ON e.child_thread_id=t.id WHERE e.parent_thread_id=? AND t.thread_source='subagent' AND t.archived=0 ORDER BY t.updated_at DESC",
        )?,
        true,
    );
    if !strict.is_empty() {
        return Ok(strict);
    }
    // Some Desktop schema revisions omit thread_source or use a generated
    // rollout filename. Only relax those two fields after the strict result
    // has produced no usable rows; the parent edge, UUID and sessions-root
    // path checks above still prevent unrelated/global rows from leaking in.
    let relaxed = sanitize(
        load(
            "SELECT t.id,coalesce(nullif(t.agent_nickname,''),nullif(t.name,''),'Agent'),t.rollout_path,t.updated_at FROM threads t JOIN thread_spawn_edges e ON e.child_thread_id=t.id WHERE e.parent_thread_id=? AND t.archived=0 ORDER BY t.updated_at DESC",
        )?,
        false,
    );
    Ok(relaxed)
}
// Resolve task paths under the verified parent, never by a global nickname.
pub fn child_id(parent: &str, reference: &str) -> Option<String> {
    let c = db(history::home().join("state_5.sqlite")).ok()?;
    let mut q=c.prepare("SELECT t.id FROM threads t JOIN thread_spawn_edges e ON e.child_thread_id=t.id WHERE e.parent_thread_id=?1 AND t.thread_source='subagent' AND t.archived=0 AND (t.id=?2 OR t.agent_path=?2) LIMIT 2").ok()?;
    let ids = q
        .query_map([parent, reference], |r| r.get::<_, String>(0))
        .ok()?
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    (ids.len() == 1).then(|| ids[0].clone())
}
pub fn report(id: &str, tab: usize) -> Res<Vec<Value>> {
    let home = history::home();
    if tab == 0 {
        let now = chrono::Utc::now().timestamp();
        let rows = agents(&home,id)?.iter().map(|c|json!({"id":c.id,"name":c.name,"since":crate::monitor::active_time(&c.path),"updated":c.updated,"note":date(c.updated.saturating_mul(1000)),"running":crate::monitor::running(&c.path,now)})).collect::<Vec<_>>();
        return Ok(rows);
    }
    let (path, sql) = match tab {
        1 => (
            home.join("sqlite/codex-dev.db"),
            "SELECT name,status,next_run_at FROM automations WHERE target_thread_id=? ORDER BY next_run_at",
        ),
        2 => (
            if std::env::args().any(|a| matches!(a.as_str(), "--smoke" | "--sync-fixture")) {
                home.join("logs.sqlite")
            } else {
                std::env::home_dir()
                    .ok_or("Thiếu thư mục")?
                    .join(".cockpit_tools/codex_local_access_logs.sqlite")
            },
            "SELECT json_extract(data_json,'$.model'),json_extract(data_json,'$.httpStatus'),timestamp,json_extract(data_json,'$.success'),json_extract(data_json,'$.errorCategory'),json_extract(data_json,'$.latencyMs'),coalesce(nullif(json_extract(data_json,'$.accountEmail'),''),nullif(json_extract(data_json,'$.accountDisplayName'),''),json_extract(data_json,'$.accountId')) FROM request_display_summaries WHERE client_thread_id=? AND json_valid(data_json) ORDER BY timestamp DESC LIMIT 60",
        ),
        3 => (
            home.join("goals_1.sqlite"),
            "SELECT objective,status,updated_at_ms,tokens_used,token_budget FROM thread_goals WHERE thread_id=?",
        ),
        _ => return Err("Mục không hợp lệ".into()),
    };
    let source = if tab == 2 {
        crate::accounts::source_label(db(home.join("state_5.sqlite")).ok().as_ref(), id)
    } else {
        String::new()
    };
    let c = db(path)?;
    let mut q = c.prepare(sql).map_err(|e| e.to_string())?;
    let mut rows = q.query([id]).map_err(|e| e.to_string())?;
    let mut out = vec![];
    while let Some(r) = rows.next().map_err(|e| e.to_string())? {
        let name = r.get::<_, String>(0).unwrap_or_default();
        let time = r.get::<_, i64>(2).map(date).unwrap_or_default();
        let state = r.get::<_, String>(1).unwrap_or_default();
        out.push(match tab{
 1=>json!({"name":name,"note":format!("{state} · {time}")}),
 2=>{let code=r.get::<_,i64>(1).unwrap_or_default();let ok=r.get::<_,bool>(3).unwrap_or(false)&&(200..300).contains(&code);
 let error=r.get::<_,String>(4).unwrap_or_default();let latency=r.get::<_,i64>(5).map(|ms|format!(" · {ms} ms")).unwrap_or_default();
 let account=r.get::<_,String>(6).unwrap_or_else(|_|"Chưa rõ tài khoản".to_string());
 json!({"name":format!("{code} · {name} {error}"),"note":format!("{source} · {account} · {time}{latency}"),"failed":!ok})},
 _=>{let used=r.get::<_,i64>(3).unwrap_or_default();let budget=r.get::<_,i64>(4).map(|n|format!("/{n}")).unwrap_or_default();
 json!({"name":name,"note":format!("{state} · {used}{budget} token · {time}")})}
 });
    }
    Ok(out)
}
pub fn child(parent: &str, id: &str) -> Res<history::Chat> {
    agents(&history::home(), parent)?
        .into_iter()
        .find(|c| c.id == id)
        .ok_or("Agent không thuộc phiên này".into())
}
pub fn route(parent: &str, id: &str, text: &str, stop: bool) -> Res<String> {
    let c = child(parent, id)?;
    let op = if stop {
        "Hãy xác minh và dừng đúng agent này bằng interrupt_agent, sau đó báo kết quả. Không dừng phiên cha hay tác vụ khác."
    } else {
        "Hãy xác minh và chuyển nguyên văn nội dung bên dưới cho đúng agent qua công cụ phối hợp của phiên cha."
    };
    if !stop && text.trim().is_empty() {
        return Err("Chưa có nội dung".into());
    }
    Ok(format!(
        "Yêu cầu người dùng gửi qua Cockdex tới phiên cha.\nAgent đích: {}\n{op}\n{text}",
        c.id
    ))
}
#[derive(Clone)]
struct ChildPage {
    chat: history::Chat,
    messages: Vec<std::sync::Arc<history::Msg>>,
    more: bool,
    stamp: (u64, Option<std::time::SystemTime>),
}

fn read_child_page(
    parent: &str,
    key: &str,
    before: Option<u64>,
    previous: Option<(u64, Option<std::time::SystemTime>)>,
) -> Res<Option<ChildPage>> {
    let chat = child(parent, key)?;
    let meta = chat.path.metadata().map_err(|e| e.to_string())?;
    let stamp = (meta.len(), meta.modified().ok());
    if previous == Some(stamp) {
        return Ok(None);
    }
    let (messages, more) = history::before_page(&chat.path, "", 60, before)?;
    Ok(Some(ChildPage {
        chat,
        messages,
        more,
        stamp,
    }))
}

#[component]
fn AgentHistory(
    parent: String,
    agent_id: String,
    chats: Vec<history::Chat>,
    onopen: EventHandler<String>,
) -> Element {
    let origin = parent.clone();
    let mut page = use_signal(|| None::<ChildPage>);
    let mut error = use_signal(String::new);
    let mut loading = use_signal(|| false);
    let mut away = use_signal(|| false);
    let fetch = use_callback(move |older: bool| {
        if loading() {
            return;
        }
        let Some((before, stamp)) = (match page.peek().as_ref() {
            Some(p) if older && p.more => p.messages.first().map(|m| (Some(m.pos), None)),
            Some(_) if older => None,
            Some(p) => Some((None, Some(p.stamp))),
            None => Some((None, None)),
        }) else {
            return;
        };
        let parent = parent.clone();
        let key = agent_id.clone();
        loading.set(true);
        spawn(async move {
            let response =
                tokio::task::spawn_blocking(move || read_child_page(&parent, &key, before, stamp))
                    .await
                    .unwrap_or_else(|_| Err("Không đọc được hội thoại agent".into()));
            match response {
                Ok(result) => {
                    if !error.peek().is_empty() {
                        error.set(String::new());
                    }
                    if let Some(mut next) = result.filter(|_| before.is_some() || !*away.peek()) {
                        if let Some(old) = page.peek().as_ref() {
                            if next.chat.path == old.chat.path && next.stamp.0 >= old.stamp.0 {
                                if before.is_some() {
                                    next.more &= !next.messages.is_empty();
                                    next.messages.extend_from_slice(&old.messages);
                                    // Let the next tail read pick up writes during pagination.
                                    next.stamp = old.stamp;
                                } else if next.stamp.0 > old.stamp.0 {
                                    if let Some(first) = next.messages.first() {
                                        if let Ok(i) =
                                            old.messages.binary_search_by_key(&first.pos, |m| m.pos)
                                        {
                                            // Preserve manually loaded pages without retaining every
                                            // future message in a long-running, unattended session.
                                            let keep = old
                                                .messages
                                                .len()
                                                .max(60)
                                                .saturating_sub(next.messages.len());
                                            let start = i.saturating_sub(keep);
                                            next.messages.splice(
                                                ..0,
                                                old.messages[start..i].iter().cloned(),
                                            );
                                            next.more = old.more || start > 0;
                                        }
                                    }
                                }
                            }
                        }
                        page.set(Some(next));
                    }
                }
                Err(e) => error.set(e),
            }
            loading.set(false);
        });
    });
    use_future(move || async move {
        loop {
            if !*away.peek() {
                fetch.call(false);
            }
            tokio::time::sleep(Duration::from_secs(6)).await;
        }
    });
    let snapshot = page.read();
    rsx! {
        div { class:"sheetRows agentStream", onscroll:move |e| {
            let offset=e.scroll_top().abs();
            let far=offset>90.;
            if (offset>0. || (e.client_height()>0 && e.scroll_height()<=e.client_height()+1)) && (e.scroll_height()-e.client_height()) as f64-offset<480. && !*loading.peek() && page.peek().as_ref().is_some_and(|p|p.more) {fetch.call(true);}
            if far!=away() { away.set(far); if !far { fetch.call(false); } }
        },
        if !error().is_empty() { small{role:"status","{error}"} }
        if let Some(p)=snapshot.as_ref() {
            if p.messages.is_empty(){small{"Agent chưa có tin nhắn."}}
            for (group, m) in crate::ui::groups(p.messages.clone(), false).into_iter().rev().map(|g| { let m=g[0].clone(); (g,m) }) {
                if m.who==history::SWITCH_NOTICE {
                    crate::ui::RoutingNotice{key:"switch-{m.pos}",row:m.clone()}
                } else if let Some(peer)=history::peer_in(&m,&chats,Some(&origin)) {
                    crate::ui::PeerMessage{key:"peer-{m.pos}",path:p.chat.path.clone(),row:m.clone(),peer,expanded:false,onopen}
                } else if m.tool.is_some() {
                    div{key:"tool-{m.pos}",class:"toolBlock",crate::ui::Steps{rows:group,path:p.chat.path.clone(),located:false}}
                } else {
                    article{key:"msg-{m.pos}",class:if m.who=="Codex"{"other"}else{"incoming"},
                        small{if m.who=="Bạn"{"Chat cha"}else{"{m.who}"} if !m.at.is_empty(){" · " {crate::ui::timestamp(&m.at)}}}
                        if m.images>0{crate::attachments::Gallery{path:p.chat.path.clone(),pos:m.pos}}
                        for filename in m.filenames.iter(){span{class:"historyFile",Icon{name:"file"} "{filename}"}}
                        if m.who=="Codex"{div{class:"md",dangerous_inner_html:crate::markup::html_text(&m.text)}}else if !m.text.is_empty(){div{"{m.text}"}}
                    }
                }
            }
            if p.more {div{class:"pageEdge olderEdge","data-page":p.messages.len()}}
        } else if error().is_empty(){small{"Đang đọc hội thoại…"}}
        }
    }
}

#[component]
pub fn Inspector(
    initial_agent: Option<(String, String)>,
    id: String,
    mut visible: Signal<bool>,
    chats: Vec<history::Chat>,
    onopen: EventHandler<String>,
) -> Element {
    let mut tab = use_signal(|| 0usize);
    let mut order = use_signal(|| crate::viewprefs::get("agent-order", 0).min(2));
    let mut layout = use_signal(|| crate::viewprefs::get("agent-view", 0).min(2));
    let mut state = use_signal(|| crate::viewprefs::get("agent-state", 0).min(2));
    let mut density = use_signal(|| crate::viewprefs::get("agent-density", 1).min(2));
    let mut reverse = use_signal(|| crate::viewprefs::get("agent-reverse", 0).min(1));
    let mut options = use_signal(|| false);
    let mut filter = use_signal(String::new);
    let mut agent_paths = use_signal(Vec::<history::Chat>::new);
    use_effect(move || {
        for (k, v) in [
            ("agent-order", order()),
            ("agent-view", layout()),
            ("agent-state", state()),
            ("agent-density", density()),
            ("agent-reverse", reverse()),
        ] {
            crate::viewprefs::set(k, v)
        }
    });

    let mut confirm_stop = use_signal(|| false);
    let mut agent = use_signal(|| initial_agent);
    let mut body = use_signal(String::new);
    let mut note = use_signal(String::new);
    let mut sending = use_signal(|| false);
    let target = id.clone();
    let rows = use_resource(move || {
        let parent = target.clone();
        let selected = tab();
        async move {
            if selected == 0 {
                let key = parent.clone();
                if let Ok(Ok(v)) =
                    tokio::task::spawn_blocking(move || agents(&history::home(), &key)).await
                {
                    agent_paths.set(v)
                }
            }
            tokio::task::spawn_blocking(move || report(&parent, selected))
                .await
                .unwrap_or_else(|_| Err("Không đọc được dữ liệu".into()))
        }
    });
    let dispatch_parent = id.clone();
    let dispatch = use_callback(move |stop: bool| {
        if sending() {
            return;
        }
        let Some((key, _)) = agent() else { return };
        let parent = dispatch_parent.clone();
        let text = body();
        sending.set(true);
        note.set(String::new());
        spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                let msg = route(&parent, &key, &text, stop)?;
                let state = relay::read(&parent, false)?;
                relay::perform(&parent, &state, relay::Action::Send(msg, vec![]))
            })
            .await;
            match result {
                Ok(Ok(())) => {
                    note.set("Phiên cha đã nhận yêu cầu".into());
                    if !stop {
                        body.set(String::new())
                    }
                }
                Ok(Err(e)) => note.set(e),
                _ => note.set("Chưa rõ kết quả".into()),
            }
            sending.set(false);
        });
    });
    let choices = ["Agent", "Hẹn giờ", "Yêu cầu", "Goal"];
    rsx! {div{class:"sheetShade","data-closing":!visible(),onclick:move|_|if !sending(){visible.set(false)},
    div{class:"sheet",role:"dialog",aria_label:"Trạng thái chat",onclick:move|e|e.stop_propagation(),
    div{class:"sheetBar",
    if let Some((_,name))=agent(){button{class:"icon",disabled:sending(),aria_label:"Quay lại",onclick:move|_|{confirm_stop.set(false);agent.set(None);body.set(String::new());note.set(String::new())},Icon{name:"back"}} strong{"{name}"}}
    else{strong{"Trạng thái chat"}}
    button{class:"icon",disabled:sending(),aria_label:"Đóng",onclick:move|_|visible.set(false),Icon{name:"close"}}}
    if agent().is_none(){div{class:"sheetTabs",style:"--tab:{tab};",for (i,label) in choices.iter().enumerate(){button{aria_pressed:tab()==i,class:if tab()==i{"chosen"}else{""},onclick:move|_|tab.set(i),"{label}"}}}
    if tab()==0{
        div{class:"agentFind field",Icon{name:"find"} input{placeholder:"Tìm agent",value:filter,oninput:move|e|filter.set(e.value())}
            button{class:"icon listOptions",aria_label:"Tùy chỉnh danh sách agent",aria_expanded:options(),onclick:move|_|options.toggle(),Icon{name:"filter"}}}
        div{class:"disclosure","data-open":options(),inert:if !options(){Some("inert")}else{None},div{class:"disclosureClip",div{class:"agentOptions",
            for (name,mut value,labels) in [
              ("Hiển thị",layout,vec!["Danh sách","Thẻ lớn","Bảng"]),
              ("Trạng thái",state,vec!["Tất cả","Đang chạy","Đang nghỉ"]),
              ("Sắp xếp",order,vec!["Gần đây","Tên A–Z","Đang chạy trước"]),
              ("Chiều sắp xếp",reverse,vec!["Mặc định","Đảo ngược"]),
              ("Mật độ",density,vec!["Rộng","Vừa","Gọn"])]{
              label{"{name}" select{aria_label:name,value:"{value}",onchange:move|e|value.set(e.value().parse().unwrap_or_default()),for (i,label) in labels.iter().enumerate(){option{value:"{i}","{label}"}}}}
            }
            button{onclick:move|_|{layout.set(0);state.set(0);order.set(0);density.set(1);reverse.set(0);filter.set(String::new())},"Đặt lại"}
        }}}
    }}
    if let Some((key,_))=agent(){
        AgentHistory{key:"{key}",parent:id.clone(),agent_id:key,chats,onopen:move |target|if !sending(){onopen.call(target)}}
    }else{
    div{class:"sheetRows","data-layout":if tab()==0{layout()}else{0},"data-density":if tab()==0{density()}else{1},key:"tab-{tab}",match rows.read().as_ref(){
    None=>rsx!{small{"Đang đọc…"}},Some(Err(e))=>rsx!{small{"{e}"}},Some(Ok(list))=>{
    let mut list=list.clone();if tab()==0&&order()==1{list.sort_by_key(|v|history::fold(v["name"].as_str().unwrap_or_default()))}
    if tab()==0&&order()!=1{
        let active_first=order()==2;
        list.sort_by_key(|v|(active_first&&v["running"]!=true,std::cmp::Reverse(
            (v["running"]==true).then(||v["since"].as_i64()).flatten().or_else(||v["updated"].as_i64()).unwrap_or_default())))
    }
    if tab()==0{
        let term=history::fold(filter().trim());
        list.retain(|v|(state()==0||(v["running"]==true)==(state()==1))&&history::fold(v["name"].as_str().unwrap_or_default()).contains(&term));
        if reverse()==1{list.reverse()}
    }
    rsx!{if list.is_empty(){small{"Chưa có dữ liệu"}}for v in list{
    if let (Some(key),Some(name))=(v["id"].as_str(),v["name"].as_str()){
    button{class:"sheetRow",key:"{key}",onclick:{let dest=(key.to_owned(),name.to_owned());move|_|agent.set(Some(dest.clone()))},strong{"{name}"} AgentStatus{running:v["running"]==true,since:v["since"].as_i64().unwrap_or_default(),updated:v["updated"].as_i64().unwrap_or_default()}}
    if layout()==1{
        if let Some(c)=agent_paths.read().iter().find(|c|c.id==key).cloned(){crate::accounts::SessionCardBody{key:"preview-{key}",since:v["since"].as_i64().unwrap_or_default(),revision:c.updated,chat:c,running:v["running"]==true,onopen}}
    }
    }else{div{class:if v["failed"]==true{"sheetRow failed"}else{"sheetRow"},small{{v["note"].as_str().unwrap_or_default()}}div{{v["name"].as_str().unwrap_or_default()}}}}
    }}
    }}}
    }
    if agent().is_some(){
    if !note().is_empty(){small{role:"status","{note}"}}
    textarea{onmounted:move|_|{let _=document::eval("document.querySelector('.sheet textarea')?.focus({preventScroll:true})");},disabled:sending(),placeholder:"Nhắn qua chat cha",value:body,oninput:move|e|body.set(e.value())}
    div{class:"sheetBar",
        if confirm_stop(){
            button{class:"cancelStop",onclick:move|_|confirm_stop.set(false),"Hủy"}
            button{class:"confirmStop",disabled:sending(),onclick:move|_|{confirm_stop.set(false);dispatch.call(true)},"Xác nhận dừng agent"}
        }else{
            button{class:"requestStop",disabled:sending(),onclick:move|_|confirm_stop.set(true),"Yêu cầu dừng"}
            button{disabled:sending()||body().trim().is_empty(),onclick:move|_|dispatch.call(false),"Gửi"}
        }
    }}
    }}}
}

#[component]
fn AgentStatus(running: bool, since: i64, updated: i64) -> Element {
    let now = chrono::Utc::now().timestamp();
    rsx! {small{class:"agentStatusLine",
        if running {
            i{class:"liveDot",title:"Đang hoạt động",aria_label:"Đang hoạt động"}
            span{class:"agentRunningLabel","Đang hoạt động"}
            " · " crate::ui::Elapsed{since}
        } else {
            span{class:"agentOfflineLabel","Hoạt động {crate::ui::since(now,updated)} trước"}
        }
    }}
}
