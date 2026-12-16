use crate::{
    history::{self, Res},
    monitor::{inputs, ro, valid, quota_state, recent},
    ui::Icon,
};
use dioxus::prelude::*;
use std::{collections::HashMap, time::Duration};
#[derive(Clone,serde::Serialize)]
struct Account {
    id: String,
    name: String,
    plan: String,
    quota: [Option<f64>; 2],
    reset: [Option<i64>; 2],
    auth: Option<bool>,
    speed: Option<f64>,
    last: Option<bool>,
    refresh_at: Option<i64>,
    auth_until: Option<i64>,
    last_until: Option<i64>,
}
#[derive(Clone,serde::Serialize)]
struct Log {
    time: String,
    chat: String,
    detail: String,
    code: String,
    ok: bool,
}
fn query(selected: Option<String>) -> Res<(Vec<Account>, Vec<Log>)> {
    if crate::preferences::sandbox() {
        return Err("Không đọc tài khoản thật trong chế độ thử.".into());
    }
    let home = std::env::home_dir().ok_or("Không tìm thấy thư mục cá nhân")?;
    read_accounts(&home, selected, chrono::Utc::now().timestamp())
}

fn read_accounts(home: &std::path::Path, selected: Option<String>, now: i64) -> Res<(Vec<Account>, Vec<Log>)> {
    let dir = home.join(".cockpit_tools");
    let logs = ro(&dir.join("codex_local_access_logs.sqlite"));
    if let Some(id) = selected {
        let logs = logs.ok_or("Chưa có nhật ký yêu cầu")?;
        // Query only sources actually present in the last 100 requests. Do not
        // enumerate rollouts or use a CLI prompt as a display name.
        let state = ro(&history::home().join("state_5.sqlite"));
        let mut lookup = state.as_ref().and_then(|db| db.prepare(
            "SELECT CASE WHEN thread_source='subagent' THEN coalesce(nullif(agent_nickname,''),nullif(name,'')) WHEN source='vscode' THEN coalesce(nullif(name,''),nullif(substr(title,1,90),'')) ELSE nullif(name,'') END,thread_source,source FROM threads WHERE id=?"
        ).ok());
        let mut names = HashMap::<String, String>::new();
        let mut q=logs.prepare("SELECT r.timestamp,d.client_thread_id,r.model_id,r.http_status,r.success,r.error_category,r.latency_ms FROM request_logs r LEFT JOIN request_display_summaries d ON d.log_id=r.id WHERE r.account_id=? ORDER BY r.timestamp DESC,r.id DESC LIMIT 100").map_err(|e|e.to_string())?;
        let rows = q
            .query_map([id], |r| {
                let t = r.get::<_, i64>(0)?;
                let thread = r.get::<_, String>(1).unwrap_or_default();
                let chat = names.entry(thread.clone()).or_insert_with(|| {
                    if thread.trim().is_empty() { return "Chưa xác định phiên".into(); }
                    let short: String = thread.chars().take(8).collect();
                    lookup.as_mut().and_then(|q| q.query_row([&thread], |r| {
                        let kind = r.get::<_, String>(1).unwrap_or_default();
                        let origin = r.get::<_, String>(2).unwrap_or_default();
                        let name = r.get::<_, String>(0).unwrap_or_default();
                        let name = name.trim();
                        let label = if kind == "subagent" { "Agent" }
                            else if origin == "exec" || origin == "cli" { "CLI" }
                            else { "Phiên" };
                        Ok(if name.is_empty() || name == "/root" || name.starts_with("/root/") {
                            format!("{label} {short}")
                        } else if label == "Phiên" {
                            name.to_string()
                        } else {
                            format!("{label} · {name}")
                        })
                    }).ok()).unwrap_or_else(|| format!("Phiên {short}"))
                }).clone();
                let time = chrono::DateTime::from_timestamp_millis(t)
                    .map(|t| {
                        t.with_timezone(&chrono::Local)
                            .format("%d/%m %H:%M:%S")
                            .to_string()
                    })
                    .unwrap_or_default();
                let code = r.get::<_, i64>(3).unwrap_or_default();
                let err = r.get::<_, String>(5).unwrap_or_default();
                let ok = r.get::<_, bool>(4).unwrap_or(false)
                    && (200..300).contains(&code)
                    && err.is_empty();
                let mut detail = r.get::<_, String>(2).unwrap_or_default();
                if let Ok(ms) = r.get::<_, i64>(6) {
                    detail.push_str(&format!(" · {ms} ms"))
                }
                if !err.is_empty() {
                    detail.push_str(&format!(" · {err}"))
                }
                Ok(Log {
                    time,
                    chat,
                    detail,
                    code: if code == 0 {
                        "—".into()
                    } else {
                        code.to_string()
                    },
                    ok,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        return Ok((vec![], rows));
    }
    let db = ro(&dir.join("codex_accounts.sqlite"))
        .ok_or("Chưa tìm thấy tài khoản Cockpit trên máy này.")?;
    let data = inputs(home).unwrap_or_default();
    let meta = data.get("accounts").unwrap_or(&data);
    let mut recent = logs.as_ref().map(|db| recent(db, now)).transpose()
        .map_err(|e| e.to_string())?.unwrap_or_default();
    let mut q=db.prepare("SELECT account_id,coalesce(nullif(email,''),name),plan_type FROM summaries GROUP BY account_id ORDER BY min(position)").map_err(|e|e.to_string())?;
    let rows = q
        .query_map([], |r| {
            let id = r.get::<_, String>(0)?;
            let a = &meta[&id];
            let (auth, _, _, available) = quota_state(a, now);
            let auth_until = a["auth_checked_at"].as_i64().and_then(|t| t.checked_add(1201));
            let last_until = recent.get(&id).map(|v| v.last_until);
            let quota = ["hourly", "weekly"].map(|k| valid(a, k, now));
            let reset = ["hourly_reset_time", "weekly_reset_time"]
                .map(|k| a[k].as_i64().filter(|t| *t > 0));
            let last = recent.get(&id).map(|v| v.last);
            let refresh_at = reset.into_iter().flatten()
                .chain(auth_until)
                .chain(recent.get(&id).map(|v| v.expires))
                .filter(|t| *t > now).min();
            let speed = recent.get_mut(&id).filter(|_| available).and_then(|r| r.speed());
            Ok(Account {
                id,
                name: r.get(1).unwrap_or_else(|_| "Tài khoản".into()),
                plan: r.get(2).unwrap_or_default(),
                quota,
                reset,
                auth,
                speed,
                last,
                refresh_at,
                auth_until,
                last_until,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok((rows, vec![]))
}
fn source_stamps(home: &std::path::Path) -> [Option<std::time::SystemTime>; 5] {
    [
        ".cockpit-smart-reset/accounts_meta.json",
        ".cockpit_tools/codex_accounts.sqlite-wal",
        ".cockpit_tools/codex_local_access_logs.sqlite-wal",
        ".cockpit_tools/codex_accounts.sqlite",
        ".cockpit_tools/codex_local_access_logs.sqlite",
    ]
    .map(|p| home.join(p).metadata().ok().and_then(|m| m.modified().ok()))
}

// The phone sees only an opaque change token, never host paths or timestamps.
pub fn change_token() -> Option<String> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if crate::preferences::sandbox() { return None; }
    let mut hash = DefaultHasher::new();
    source_stamps(&std::env::home_dir()?).hash(&mut hash);
    Some(format!("{:016x}", hash.finish()))
}

fn left(end: Option<i64>, now: i64) -> String {
    let Some(t) = end else { return "—".into() };
    let t = t - now;
    if t <= 0 {
        return "Chờ cập nhật".into();
    }
    if t >= 86400 {
        format!("{} ngày {} giờ", t / 86400, t / 3600 % 24)
    } else if t >= 3600 {
        format!("{}g {:02}p", t / 3600, t / 60 % 60)
    } else {
        format!("{}p {:02}s", t / 60, t % 60)
    }
}
#[component]
pub fn Accounts(mut open: Signal<bool>) -> Element {
    let mut selected = use_signal(|| None::<(String, String)>);
    let mut sort = use_signal(|| 0usize);
    let mut reverse = use_signal(|| false);
    let mut now = use_signal(|| chrono::Utc::now().timestamp());
    let mut revision = use_signal(|| 0u64);
    let mut due = use_signal(|| None::<i64>);
    use_future(move || async move {
        let mut last = std::env::home_dir().map(|home| source_stamps(&home));
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            now.set(chrono::Utc::now().timestamp());
            if crate::preferences::sandbox() {
                continue;
            }
            let Some(home) = std::env::home_dir() else {
                continue;
            };
            let stamps = source_stamps(&home);
            if last.as_ref() != Some(&stamps) || due.peek().is_some_and(|t| t <= now()) {
                due.set(None);
                revision += 1;
                last = Some(stamps)
            }
        }
    });
    let result = use_resource(move || {
        let _ = revision();
        let id = selected().map(|v| v.0);
        async move {
            let result = tokio::task::spawn_blocking(move || query(id.clone()).map(|v| (id, v)))
                .await
                .unwrap_or_else(|_| Err("Không tải được dữ liệu".into()));
            due.set(match &result {
                Ok((_, (rows, _))) => rows.iter().filter_map(|a| a.refresh_at).min(),
                Err(_) => Some(chrono::Utc::now().timestamp() + 15),
            });
            result
        }
    });
    let title = selected()
        .map(|v| v.1)
        .unwrap_or_else(|| "Tài khoản".into());
    let view = result.read().clone();
    rsx! {
    div{class:"prefShade",onclick:move|_|open.set(false),onkeydown:move|e|if e.key()==Key::Escape{if selected().is_some(){selected.set(None)}else{open.set(false)}},
    div{class:"prefDialog accounts",role:"dialog",aria_label:"Tài khoản",onclick:move|e|e.stop_propagation(),
    div{class:"prefHeader",if selected().is_some(){button{class:"icon",aria_label:"Quay lại",onclick:move|_|selected.set(None),Icon{name:"back"}}}strong{"{title}"}button{class:"icon",aria_label:"Đóng",onclick:move|_|open.set(false),Icon{name:"close"}}}
    if selected().is_none(){div{class:"acctSort",select{aria_label:"Sắp xếp tài khoản",value:"{sort}",onchange:move|e|{let col=e.value().parse().unwrap_or(0); sort.set(col); reverse.set(matches!(col,1|2|5))},for(i,label)in ["Thứ tự Cockpit","Còn lại 5h","Còn lại tuần","Đặt lại 5h","Đặt lại tuần","Token/s"].iter().enumerate(){option{value:"{i}","{label}"}}}
    button{aria_label:"Đảo thứ tự",onclick:move|_|reverse.toggle(),if reverse(){"↓"}else{"↑"}}}}
    div{class:"acctList",
    match view{
    Some(Ok((key,(mut rows,logs)))) if key==selected().map(|v|v.0)=> {
    let col=sort();let desc=reverse();
    if col>0{let value=|a:&Account|match col{1|2=>a.quota[col-1],3|4=>a.reset[col-3].map(|t|t as f64),_=>a.speed};
    rows.sort_by(|a,b|match(value(a),value(b)){(Some(x),Some(y))=>if desc{y.total_cmp(&x)}else{x.total_cmp(&y)},(Some(_),None)=>std::cmp::Ordering::Less,(None,Some(_))=>std::cmp::Ordering::Greater,_=>std::cmp::Ordering::Equal})}else if desc{rows.reverse()}
    rsx!{
    if rows.is_empty()&&logs.is_empty(){p{"Chưa có dữ liệu."}}
    for a in rows{
    button{class:"acct",key:"{a.id}",onclick:move|_|selected.set(Some((a.id.clone(),a.name.clone()))),
    strong{"{a.name}"} small{"{a.plan}" if a.auth==Some(true)&&a.auth_until.is_some_and(|t|t>now()){" · Lỗi xác thực"}else if a.auth.is_none()||a.auth_until.is_some_and(|t|t<=now()){" · Chưa xác minh"} if a.last==Some(false)&&a.last_until.is_some_and(|t|t>now()){" · Yêu cầu lỗi"} if let Some(v)=a.speed.filter(|_|a.refresh_at.is_none_or(|t|t>now())){" · {v:.1} token/s"}}
    div{class:"acctQuotas",for(i,label)in ["5h","Tuần"].iter().enumerate(){div{
    span{"{label} " if let Some(v)=a.quota[i].filter(|_|a.reset[i].is_none_or(|t|t>now())){"{v:.0}%"}else{"—"}}
    small{{left(a.reset[i],now())}}
    }}}
    }
    }
    for l in logs{div{class:"acctLog",strong{"{l.chat}"}span{class:if l.ok{"good"}else{"bad"},"{l.code}"}small{"{l.time} · {l.detail}"}}}
    }
    },
    Some(Err(e))=>rsx!{p{"{e}"}},
    _=>rsx!{p{"Đang đọc…"}}
    }
    }
    }
    }
    }
}

pub fn mobile(selected:Option<String>)->Res<serde_json::Value>{
    if selected.as_ref().is_some_and(|v| v.is_empty() || v.len()>256){return Err("Mã tài khoản không hợp lệ".into())}
    // Sample before reading so a write racing this query triggers another refresh.
    let now = chrono::Utc::now().timestamp();
    let revision = change_token();
    let (accounts,requests)=query(selected)?;
    Ok(serde_json::json!({"revision":revision,"accounts":accounts,"requests":requests,"now":now}))
}
