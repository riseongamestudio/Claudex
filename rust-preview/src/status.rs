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
                .format("%d/%m · %H:%M:%S")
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
    let mut q=c.prepare("SELECT t.id,coalesce(nullif(t.agent_nickname,''),nullif(t.name,''),'Agent'),t.rollout_path,t.updated_at FROM threads t JOIN thread_spawn_edges e ON e.child_thread_id=t.id WHERE e.parent_thread_id=? AND t.thread_source='subagent' AND t.archived=0 ORDER BY t.updated_at DESC").map_err(|e|e.to_string())?;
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
    Ok(rows
        .flatten()
        .filter_map(|mut t| {
            t.path = t.path.canonicalize().ok()?;
            (t.path.starts_with(&root)
                && uuid::Uuid::parse_str(&t.id).is_ok()
                && t.path
                    .file_name()?
                    .to_str()?
                    .ends_with(&format!("-{}.jsonl", t.id)))
            .then_some(t)
        })
        .collect())
}
pub fn report(id: &str, tab: usize) -> Res<Vec<Value>> {
    let home = history::home();
    if tab == 0 {
        let now = chrono::Utc::now().timestamp();
        return Ok(agents(&home,id)?.iter().map(|c|json!({"id":c.id,"name":c.name,"note":date(c.updated.saturating_mul(1000)),"running":crate::monitor::running(&c.path,now)})).collect());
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
            "SELECT json_extract(data_json,'$.model'),json_extract(data_json,'$.httpStatus'),timestamp,json_extract(data_json,'$.success'),json_extract(data_json,'$.errorCategory'),json_extract(data_json,'$.latencyMs') FROM request_display_summaries WHERE client_thread_id=? AND json_valid(data_json) ORDER BY timestamp DESC LIMIT 60",
        ),
        3 => (
            home.join("goals_1.sqlite"),
            "SELECT objective,status,updated_at_ms,tokens_used,token_budget FROM thread_goals WHERE thread_id=?",
        ),
        _ => return Err("Mục không hợp lệ".into()),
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
 json!({"name":format!("{code} · {name} {error}"),"note":format!("{time}{latency}"),"failed":!ok})},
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
#[component]
pub fn Inspector(id: String, mut visible: Signal<bool>) -> Element {
    let mut tab = use_signal(|| 0usize);
    let mut by_name = use_signal(|| false);
    let mut agent = use_signal(|| None::<(String, String)>);
    let mut body = use_signal(String::new);
    let mut note = use_signal(String::new);
    let mut sending = use_signal(|| false);
    let target = id.clone();
    let rows = use_resource(move || {
        let parent = target.clone();
        let selected = tab();
        let current = agent();
        async move {
            tokio::task::spawn_blocking(move||{
 if let Some((key,_))=current{
 let c=child(&parent,&key)?;let (msgs,_)=history::messages(&c.path,"",80)?;
 return Ok(msgs.iter().map(|m|json!({"name":m.tool.as_ref().map(|t|t.title.as_str()).unwrap_or(&m.text),"note":if m.who=="Bạn"{"Chat cha"}else{&m.who}})).collect())
 }
 report(&parent,selected)
 }).await.unwrap_or_else(|_|Err("Không đọc được dữ liệu".into()))
        }
    });
    let dispatch = use_callback(move |stop: bool| {
        if sending() {
            return;
        }
        let Some((key, _)) = agent() else { return };
        let parent = id.clone();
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
    rsx! {div{class:"sheetShade",onclick:move|_|if !sending(){visible.set(false)},
    div{class:"sheet",role:"dialog",aria_label:"Trạng thái chat",onclick:move|e|e.stop_propagation(),
    div{class:"sheetBar",
    if let Some((_,name))=agent(){button{class:"icon",disabled:sending(),aria_label:"Quay lại",onclick:move|_|{agent.set(None);body.set(String::new());note.set(String::new())},Icon{name:"back"}} strong{"{name}"}}
    else{strong{"Trạng thái chat"}}
    button{class:"icon",disabled:sending(),aria_label:"Đóng",onclick:move|_|visible.set(false),Icon{name:"close"}}}
    if agent().is_none(){div{class:"sheetTabs",for (i,label) in choices.iter().enumerate(){button{class:if tab()==i{"chosen"}else{""},onclick:move|_|tab.set(i),"{label}"}}}
    if tab()==0{button{class:"sortAgents",onclick:move|_|by_name.toggle(),if by_name(){"Tên · A–Z"}else{"Gần đây"}}}}
    div{class:"sheetRows",match rows.read().as_ref(){
    None=>rsx!{small{"Đang đọc…"}},Some(Err(e))=>rsx!{small{"{e}"}},Some(Ok(list))=>{
    let mut list=list.clone();if tab()==0&&by_name()&&agent().is_none(){list.sort_by_key(|v|history::fold(v["name"].as_str().unwrap_or_default()))}
    rsx!{if list.is_empty(){small{"Chưa có dữ liệu"}}for v in list{
    if let (Some(key),Some(name))=(v["id"].as_str(),v["name"].as_str()){
    button{class:"sheetRow",onclick:{let dest=(key.to_owned(),name.to_owned());move|_|agent.set(Some(dest.clone()))},strong{"{name}"} small{if v["running"]==true{"Đang chạy · "}{v["note"].as_str().unwrap_or_default()}}}
    }else{div{class:if v["failed"]==true{"sheetRow failed"}else{"sheetRow"},small{{v["note"].as_str().unwrap_or_default()}}div{{v["name"].as_str().unwrap_or_default()}}}}
    }}
    }}}
    if agent().is_some(){
    if !note().is_empty(){small{role:"status","{note}"}}
    textarea{disabled:sending(),placeholder:"Nhắn qua chat cha",value:body,oninput:move|e|body.set(e.value())}
    div{class:"sheetBar",button{disabled:sending(),onclick:move|_|dispatch.call(true),"Yêu cầu dừng"}button{disabled:sending()||body().trim().is_empty(),onclick:move|_|dispatch.call(false),"Gửi"}}}
    }}}
}
