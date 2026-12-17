use crate::{
    history::{self, Res},
    monitor::{self, inputs, quota_state, recent, ro, valid},
    ui::Icon,
};
use dioxus::prelude::*;
use std::{collections::HashMap, time::Duration};
#[derive(Clone, PartialEq, serde::Serialize)]
struct Account {
    id: String,
    name: String,
    plan: String,
    preview: Vec<Log>,
    quota: [Option<f64>; 2],
    reset: [Option<i64>; 2],
    auth: Option<bool>,
    speed: Option<f64>,
    last: Option<bool>,
    refresh_at: Option<i64>,
    auth_until: Option<i64>,
    last_until: Option<i64>,
}
#[derive(Clone, PartialEq, serde::Serialize)]
struct Log {
    stamp:i64,
    rowid:i64,
    time: String,
    chat: String,
    detail: String,
    code: String,
    ok: bool,
    thread_id: String,
    account: String,
}
fn dashboard_home() -> Res<std::path::PathBuf> {
    if !crate::preferences::sandbox() {
        return std::env::home_dir().ok_or_else(|| "Không tìm thấy thư mục cá nhân".into());
    }
    // The loopback Android QA host serves only its generated fixture database.
    let home = history::home();
    if std::env::args().any(|s|s=="--sync-fixture")
        && std::env::var_os("COCKDEX_TEST_HOME").as_deref()==Some(home.as_os_str())
        && home.join("fixture-only").is_file()
    {
        return Ok(home.join("dashboard"));
    }
    Err("Không đọc dữ liệu thật trong chế độ thử.".into())
}
fn query(selected: Option<String>) -> Res<(Vec<Account>, Vec<Log>)> {
    let home = dashboard_home()?;
    read_accounts(&home, selected, chrono::Utc::now().timestamp())
}

fn read_accounts(
    home: &std::path::Path,
    selected: Option<String>,
    now: i64,
) -> Res<(Vec<Account>, Vec<Log>)> {
    let dir = home.join(".cockpit_tools");
    let logs = ro(&dir.join("codex_local_access_logs.sqlite"));
    if let Some(id) = selected {
        return Ok((vec![], activity(home, Some(&id), 100)?));
    }
    let db = ro(&dir.join("codex_accounts.sqlite"))
        .ok_or("Chưa tìm thấy tài khoản Cockpit trên máy này.")?;
    let data = inputs(home).unwrap_or_default();
    let meta = data.get("accounts").unwrap_or(&data);
    let mut recent = logs
        .as_ref()
        .map(|db| recent(db, now))
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let mut q=db.prepare("SELECT account_id,coalesce(nullif(email,''),name),plan_type FROM summaries GROUP BY account_id ORDER BY min(position)").map_err(|e|e.to_string())?;
    let mut rows = q
        .query_map([], |r| {
            let id = r.get::<_, String>(0)?;
            let a = &meta[&id];
            let (auth, _, _, available) = quota_state(a, now);
            let auth_until = a["auth_checked_at"]
                .as_i64()
                .and_then(|t| t.checked_add(1201));
            let last_until = recent.get(&id).map(|v| v.last_until);
            let quota = ["hourly", "weekly"].map(|k| valid(a, k, now));
            let reset = ["hourly_reset_time", "weekly_reset_time"]
                .map(|k| a[k].as_i64().filter(|t| *t > 0));
            let last = recent.get(&id).map(|v| v.last);
            let refresh_at = reset
                .into_iter()
                .flatten()
                .chain(auth_until)
                .chain(recent.get(&id).map(|v| v.expires))
                .filter(|t| *t > now)
                .min();
            let speed = recent
                .get_mut(&id)
                .filter(|_| available)
                .and_then(|r| r.speed());
            Ok(Account {
                preview: Vec::new(),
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
    if let Some(logs) = logs.as_ref() {
        let state = ro(&history::home().join("state_5.sqlite"));
        let mut names = HashMap::new();
        for row in &mut rows {
            row.preview = activity_data(logs,state.as_ref(),&mut names,Some(&row.id),16,None).unwrap_or_default();
        }
    }
    Ok((rows, vec![]))
}
fn source_stamps(home: &std::path::Path) -> [Option<std::time::SystemTime>; 7] {
    [
        ".cockpit-smart-reset/accounts_meta.json",
        ".cockpit_tools/codex-quota-history-v1.sqlite",
        ".cockpit_tools/codex-quota-history-v1.sqlite-wal",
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
    if crate::preferences::sandbox() {
        return None;
    }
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
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum AccountView {
    #[default]
    Accounts,
    Sessions,
    Statistics,
}
impl AccountView {
    fn title(self) -> &'static str {
        match self {
            Self::Accounts => "Tài khoản",
            Self::Sessions => "Các phiên",
            Self::Statistics => "Thống kê",
        }
    }
}
#[derive(Clone, serde::Serialize)]
struct Session {
    id: String,
    name: String,
    kind: String,
    model: String,
    running: bool,
    messages: Vec<(String,String)>,
    updated: i64,
}
#[derive(Clone, Default, serde::Serialize)]
struct Daily {
    label: String,
    count: i64,
    failed: i64,
    tokens: i64,
}
#[derive(Clone, Default)]
struct Overview {
    sessions: Vec<Session>,
    days: Vec<Daily>,
    models: Vec<Daily>,
    logs: Vec<Log>,
    warnings: Vec<String>,
}

fn short_id(id: &str) -> &str {
    // UUIDv7 shares its leading timestamp across nearby sessions.
    id.get(id.len().saturating_sub(8)..).unwrap_or(id)
}

fn source_label(db: Option<&rusqlite::Connection>, thread: &str) -> String {
    if thread.is_empty() {
        return "Chưa xác định phiên".into();
    }
    let short = short_id(thread);
    db.and_then(|db| db.query_row(
        "SELECT CASE WHEN thread_source='subagent' THEN coalesce(nullif(agent_nickname,''),nullif(name,'')) WHEN source='vscode' THEN coalesce(nullif(name,''),nullif(substr(title,1,90),'')) ELSE nullif(name,'') END,coalesce(thread_source,''),coalesce(source,'') FROM threads WHERE id=?",
        [thread], |r| {
            let name = r.get::<_, String>(0).unwrap_or_default();
            let kind = r.get::<_, String>(1).unwrap_or_default();
            let origin = r.get::<_, String>(2).unwrap_or_default();
            let label = if kind=="subagent" { "Agent" } else if origin=="exec" || origin=="cli" { "CLI" } else { "Phiên" };
            let name = name.trim();
            Ok(if name.is_empty() || name=="/root" || name.starts_with("/root/") { format!("{label} {short}") }
               else if label=="Phiên" { name.into() } else { format!("{label} · {name}") })
        }).ok()).unwrap_or_else(|| format!("Phiên {short}"))
}
fn activity(home: &std::path::Path, account: Option<&str>, limit: i64) -> Res<Vec<Log>> {
    let db = ro(&home.join(".cockpit_tools/codex_local_access_logs.sqlite"))
        .ok_or("Chưa có nhật ký yêu cầu")?;
    let state = ro(&history::home().join("state_5.sqlite"));
    let mut names = HashMap::<String, String>::new();
    activity_data(&db,state.as_ref(),&mut names,account,limit,None)
}
fn older_requests(id:&str, stamp:i64, rowid:i64)->Res<Vec<Log>>{
    let home=dashboard_home()?;
    let db=ro(&home.join(".cockpit_tools/codex_local_access_logs.sqlite")).ok_or("Chưa có nhật ký")?;
    let state=ro(&history::home().join("state_5.sqlite"));
    activity_data(&db,state.as_ref(),&mut HashMap::new(),Some(id),100,Some((stamp,rowid)))
}

fn use_log_pages(head:&[Log], initial:usize)->(Vec<Log>,EventHandler<ScrollEvent>){
    let mut tail=use_signal(Vec::<Log>::new);
    let mut loading=use_signal(||false);
    let mut end=use_signal(||false);
    let mut frozen=use_signal(||None::<Vec<Log>>);
    let mut rows=frozen.read().clone().unwrap_or_else(||head.to_vec());
    rows.extend(tail.read().iter().cloned());
    let snapshot=rows.iter().take(initial).cloned().collect::<Vec<_>>();
    let cursor=rows.last().map(|r|(r.account.clone(),r.stamp,r.rowid));
    let more=rows.len()>=initial;
    let scroll=EventHandler::new(move|e:ScrollEvent|{
        if e.scroll_top()<=0. {
            if frozen.peek().is_some() { frozen.set(None);tail.write().clear();end.set(false); }
            return
        }
        if frozen.peek().is_none(){frozen.set(Some(snapshot.clone()));}
        if !more || *loading.peek() || *end.peek() || (e.scroll_height()-e.client_height()) as f64-e.scroll_top()>160. {return}
        let Some((id,t,k))=cursor.clone() else{return};
        loading.set(true);
        let snapshot_copy=snapshot.clone();
        spawn(async move{
            if let Ok(Ok(page))=tokio::task::spawn_blocking(move||older_requests(&id,t,k)).await{
                if frozen.peek().as_ref()==Some(&snapshot_copy){
                end.set(page.len()<100);
                tail.write().extend(page);
                }
            }
            loading.set(false);
        });
    });
    (rows,scroll)
}
fn activity_data(db:&rusqlite::Connection,state:Option<&rusqlite::Connection>,names:&mut HashMap<String,String>,account:Option<&str>,limit:i64,before:Option<(i64,i64)>)->Res<Vec<Log>> {
    let filter = if account.is_some() { "r.account_id=?1" } else { "?1 IS NULL" };
    let mut q=db.prepare_cached(&format!("SELECT r.timestamp,coalesce(d.client_thread_id,''),r.model_id,r.http_status,r.success,r.error_category,r.latency_ms,r.account_id,r.id FROM request_logs r LEFT JOIN request_display_summaries d ON d.log_id=r.id WHERE {filter} AND (r.timestamp,r.id)<(?3,?4) ORDER BY r.timestamp DESC,r.id DESC LIMIT ?2")).map_err(|e|e.to_string())?;
    let rows = q
        .query_map(rusqlite::params![account, limit,before.unwrap_or((i64::MAX,0)).0,before.unwrap_or((0,i64::MAX)).1], |r| {
            let stamp = r.get::<_, i64>(0)?;
            let thread_id = r.get::<_, String>(1).unwrap_or_default();
            let chat = names
                .entry(thread_id.clone())
                .or_insert_with(|| source_label(state, &thread_id))
                .clone();
            let code = r.get::<_, i64>(3).unwrap_or_default();
            let err = r.get::<_, String>(5).unwrap_or_default();
            let ok = r.get::<_, bool>(4).unwrap_or(false)
                && (200..300).contains(&code)
                && err.is_empty();
            let mut detail = r.get::<_, String>(2).unwrap_or_default();
            if let Ok(ms) = r.get::<_, i64>(6) {
                detail.push_str(&format!(" · {ms} ms"));
            }
            if !err.is_empty() {
                detail.push_str(&format!(" · {err}"));
            }
            Ok(Log {
                stamp,rowid:r.get(8)?,
                time: chrono::DateTime::from_timestamp_millis(stamp)
                    .map(|t| {
                        t.with_timezone(&chrono::Local)
                            .format("%d/%m · %H:%M:%S")
                            .to_string()
                    })
                    .unwrap_or_default(),
                chat,
                detail,
                code: if code == 0 {
                    "—".into()
                } else {
                    code.to_string()
                },
                ok,
                thread_id,
                account: r.get::<_, String>(7).unwrap_or_default(),
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
}
// Read only recent displayable messages. Avoid building 1,000 full search indexes.
fn snippets(path:&std::path::Path) -> Vec<(String,String)> {
    use std::{io::{Read,Seek,SeekFrom},sync::{Mutex,OnceLock}};
    type Entry=(u64,std::time::SystemTime,Vec<(String,String)>);
    static CACHE:OnceLock<Mutex<HashMap<std::path::PathBuf,Entry>>>=OnceLock::new();
    let cache=CACHE.get_or_init(Default::default);
    let Ok(meta)=path.metadata() else{return vec![]};
    let Ok(stamp)=meta.modified() else{return vec![]};
    if let Ok(map)=cache.lock() {
        if let Some((len,t,rows))=map.get(path) {
            if *len==meta.len() && *t==stamp {return rows.clone()}
        }
    }
    let Ok(mut file)=std::fs::File::open(path) else{return vec![]};
    let mut rows=vec![];
    let mut end=meta.len();
    let mut buf=Vec::new();
    for size in [32768,131072,524288] {
        let from=end.saturating_sub(size);
        if file.seek(SeekFrom::Start(from)).is_err(){break}
        buf.clear();
        if (&mut file).take(end-from).read_to_end(&mut buf).is_err(){break}
        let first=if from==0{0}else{memchr::memchr(b'\n',&buf).map_or(buf.len(),|p|p+1)};
        for line in buf[first..].rsplit(|b|*b==b'\n') {
            if ![b"\"message\"".as_slice(),b"agent_message",b"send_message_to_thread"].iter().any(|k|memchr::memmem::find(line,k).is_some()){continue}
            let Some(m)=history::extract(line,0) else{continue};
            if m.tool.is_some()||m.who==history::SWITCH_NOTICE{continue}
            let text=crate::markup::visible_text(&m.text.chars().take(700).collect::<String>());
            let mut body=text.split_whitespace().collect::<Vec<_>>().join(" ");
            if body.is_empty() {if m.images>0 {body="Ảnh đính kèm".into()}else{continue}}
            if let Some((i,_))=body.char_indices().nth(150){body.truncate(i);body.push('…')}
            rows.push((m.who,body));
            if rows.len()>=5{break}
        }
        if from==0||rows.len()>=2{break}
        if first==buf.len(){continue}
        end=from+first as u64;
    }
    if let Ok(mut map)=cache.lock(){if map.len()>=2048{map.clear()}map.insert(path.into(),(meta.len(),stamp,rows.clone()));}
    rows
}
fn overview(days: i64, page: AccountView) -> Res<Overview> {
    let home = dashboard_home()?;
    let mut out = Overview::default();
    if page == AccountView::Sessions {
        if let Some(db) = ro(&history::home().join("state_5.sqlite")) {
            let sessions = (|| -> Res<Vec<Session>> {
                let root=history::home().join("sessions").canonicalize().ok();
                let fields = if db.prepare("SELECT model,reasoning_effort FROM threads LIMIT 0").is_ok() {"model,reasoning_effort"} else {"NULL,NULL"};
                let mut q=db.prepare(&format!("SELECT id,coalesce(thread_source,''),coalesce(source,''),updated_at,CASE WHEN thread_source='subagent' THEN coalesce(nullif(agent_nickname,''),name) WHEN source='vscode' THEN coalesce(nullif(name,''),substr(title,1,90)) ELSE name END,{fields},rollout_path FROM threads WHERE rowid IN (SELECT rowid FROM threads WHERE archived=0 ORDER BY updated_at DESC,id DESC LIMIT 1000) ORDER BY updated_at DESC,id DESC")).map_err(|e|e.to_string())?;
                let mut rows = q
                    .query_map([], |r| {
                        let id = r.get::<_, String>(0)?;
                        let source = r.get::<_, String>(2).unwrap_or_default();
                        let kind = if r.get::<_, String>(1).unwrap_or_default() == "subagent" {
                            "Agent"
                        } else if source == "exec" || source == "cli" {
                            "CLI"
                        } else {
                            "Desktop"
                        }
                        .to_string();
                        let model = [5,6].into_iter().filter_map(|i|r.get::<_,String>(i).ok())
                            .filter(|v|!v.is_empty()).collect::<Vec<_>>().join(" · ");
                        let path=r.get::<_,String>(7).ok().map(std::path::PathBuf::from);
                        Ok((path,Session {
                            model, running:false, messages:vec![],
                            name: r.get::<_, String>(4).ok()
                                .map(|s| s.trim().to_owned())
                                .filter(|s| !s.is_empty() && s!="/root" && !s.starts_with("/root/"))
                                .unwrap_or_else(|| format!("{kind} {}",short_id(&id))),
                            id,
                            kind,
                            updated: r.get(3)?,
                        }))
                    })
                    .map_err(|e| e.to_string())?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| e.to_string())?;
                drop(q);
                // Release SQLite before touching individual logs. Bound concurrent disk reads.
                std::thread::scope(|scope| {
                    let root=root.as_deref();
                    let chunk=rows.len().div_ceil(4).max(1);
                    for batch in rows.chunks_mut(chunk) {
                        scope.spawn(move||for (path,session) in batch {
                            let Some(root)=root else{continue};
                            let Some(path)=path.as_ref().filter(|p|p.to_string_lossy().ends_with(&format!("-{}.jsonl",session.id)))
                                .and_then(|p|p.canonicalize().ok()).filter(|p|p.starts_with(root)) else{continue};
                            session.messages=snippets(&path);
                            session.running=monitor::running(&path,chrono::Utc::now().timestamp()).unwrap_or(false);
                        });
                    }
                });
                Ok(rows.into_iter().map(|(_,session)|session).collect())
            })();
            match sessions {
                Ok(v) => out.sessions = v,
                Err(e) => out.warnings.push(e),
            }
        } else {
            out.warnings
                .push("Chưa tìm thấy danh sách phiên trên máy này.".into());
        }
        return Ok(out);
    }
    match activity(&home, None, 200) {
        Ok(v) => out.logs = v,
        Err(e) => out.warnings.push(e),
    }
    if let Some(db) = ro(&home.join(".cockpit_tools/codex_local_access_logs.sqlite")) {
        let until = chrono::Utc::now().timestamp_millis();
        let since = until - days * 86_400_000;
        // Read both breakdowns in the same SQLite snapshot. Group once, then
        // merge small day/model buckets rather than re-reading all requests.
        let tx = db.unchecked_transaction().map_err(|e|e.to_string())?;
        // Use Cockpit's minute rollups only for whole minutes. Check coverage
        // against its indexed log inside this read transaction. Older providers,
        // maintenance and partial backfills all use the raw query instead.
        let start = ((since + 59_999) / 60_000) * 60_000;
        let end = until / 60_000 * 60_000;
        let complete = tx.query_row(
            "SELECT coalesce((SELECT complete FROM request_usage_v1_state WHERE id=1),0)=1
             AND (SELECT count(*) FROM request_logs WHERE timestamp>=?1 AND timestamp<?2)
                 = (SELECT sum(request_count) FROM request_usage_v1_buckets
                    WHERE timestamp>=?1 AND timestamp<?2)",
            [start,end], |row| row.get::<_,bool>(0)
        ).unwrap_or(false);
        let raw = "SELECT timestamp, model_id, 1 AS n,
                   CASE WHEN success=1 AND http_status BETWEEN 200 AND 299
                   AND coalesce(error_category,'')='' THEN 0 ELSE 1 END AS failed,
                   output_tokens AS tokens FROM request_logs";
        let source = if complete {
            format!("{raw} WHERE timestamp>=?1 AND timestamp<?3
                      UNION ALL SELECT timestamp,model_id,request_count,failure_count,output_tokens
                      FROM request_usage_v1_buckets WHERE timestamp>=?3 AND timestamp<?4
                      UNION ALL {raw} WHERE timestamp BETWEEN ?4 AND ?2")
        } else {
            format!("{raw} WHERE timestamp BETWEEN ?1 AND ?2")
        };
        let sql = format!("SELECT strftime('%Y-%m-%d',timestamp/1000,'unixepoch','localtime'),
                        coalesce(nullif(model_id,''),'Không rõ'),sum(n),sum(failed),
                        coalesce(sum(tokens),0) FROM ({source}) GROUP BY 1,2");
        let mut stmt = tx.prepare(&sql).map_err(|e|e.to_string())?;
        let mut dates = std::collections::BTreeMap::new();
        let mut models = std::collections::BTreeMap::new();
        let params = [since,until,start,end];
        let mut rows = stmt.query(rusqlite::params_from_iter(&params[..if complete {4} else {2}])).map_err(|e|e.to_string())?;
        while let Some(row) = rows.next().map_err(|e|e.to_string())? {
            let count = row.get::<_,i64>(2).map_err(|e|e.to_string())?;
            let failed = row.get::<_,i64>(3).map_err(|e|e.to_string())?;
            let tokens = row.get::<_,i64>(4).map_err(|e|e.to_string())?;
            for (index, totals) in [&mut dates, &mut models].into_iter().enumerate() {
                let label = row.get::<_,String>(index).map_err(|e|e.to_string())?;
                let bucket = totals.entry(label.clone()).or_insert_with(|| Daily { label, ..Daily::default() });
                bucket.count += count;
                bucket.failed += failed;
                bucket.tokens += tokens;
            }
        }
        out.days = dates.into_values().rev().collect();
        out.models = models.into_values().collect();
        out.models.sort_by_key(|r| std::cmp::Reverse(r.count));
    }
    Ok(out)
}
fn compact(n: i64) -> String {
    if n >= 1_000_000 {
        format!("{:.1} triệu", n as f64 / 1_000_000.)
    } else if n >= 10_000 {
        format!("{:.1} nghìn", n as f64 / 1_000.)
    } else {
        n.to_string()
    }
}
fn date(stamp: i64) -> String {
    chrono::DateTime::from_timestamp(stamp, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%d/%m/%Y · %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

pub fn local_source(id:&str)->Option<history::Chat>{
    if uuid::Uuid::parse_str(id).is_err(){return None}
    let home=history::home();
    let db=ro(&home.join("state_5.sqlite"))?;
    let (file,updated):(String,i64)=db.query_row("SELECT rollout_path,updated_at FROM threads WHERE id=? AND archived=0",[id],|r|Ok((r.get(0)?,r.get(1)?))).ok()?;
    let path=std::path::PathBuf::from(file).canonicalize().ok()?;
    if !path.starts_with(home.join("sessions").canonicalize().ok()?) || !path.file_name()?.to_str()?.ends_with(&format!("-{id}.jsonl")) {return None}
    Some(history::Chat{id:id.into(),name:source_label(Some(&db),id),path,updated})
}

#[component]
pub fn AccountsPage(
    mut open: Signal<bool>,
    missing_source:bool,
    stats: Signal<monitor::Stats>,
    mut sessions_view: Signal<usize>,
    #[props(default)] initial: AccountView,
    #[props(default)] onchat: EventHandler<String>,
) -> Element {
    let mut page = use_signal(move || initial);
    let mut selected = use_signal(|| None::<(String, String)>);
    let mut filter = use_signal(String::new);
    let mut status = use_signal(|| 0usize);
    let mut layout = use_signal(|| 0usize);
    let mut running_only = use_signal(|| false);
    let mut sort = use_signal(|| 0usize);
    let mut reverse = use_signal(|| false);
    let mut days = use_signal(|| 7i64);
    let mut now = use_signal(|| chrono::Utc::now().timestamp());
    let mut revision = use_signal(|| 0u64);
    let mut due = use_signal(|| None::<i64>);
    use_future(move || async move {
        let mut last = std::env::home_dir().map(|h| source_stamps(&h));
        let mut next_overview = chrono::Utc::now().timestamp() + 30;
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
            if *page.peek() != AccountView::Accounts {
                let period = if *page.peek()==AccountView::Sessions { 5 } else { 30 };
                if now() >= next_overview || next_overview > now()+period {
                    next_overview = now() + period;
                    revision += 1;
                }
                continue;
            }
            next_overview = now() + 30;
            if last.as_ref() != Some(&stamps) || due.peek().is_some_and(|t| t <= now()) {
                due.set(None);
                revision += 1;
                last = Some(stamps);
            }
        }
    });
    let result = use_resource(move || {
        let _ = revision();
        let id = selected().map(|v| v.0);
        let tab = page();
        async move {
            if tab != AccountView::Accounts { return Ok((None, (vec![], vec![]))) }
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
    let summary = use_resource(move || {
        let _ = revision();
        let days = days();
        let tab=page();
        async move {
            if tab==AccountView::Accounts { return Ok(Overview::default()) }
            tokio::task::spawn_blocking(move || overview(days,tab))
                .await
                .unwrap_or_else(|_| Err("Không đọc được thống kê".into()))
        }
    });
    let needle = history::fold(&filter());
    let view = result.read().clone();
    let overview = summary.read().clone();
    let title = selected()
        .map(|v| v.1)
        .unwrap_or_else(|| page().title().into());
    rsx! {
        style { {include_str!("accounts.css")} }
        section { class:"accountPage", "data-route":format!("{}-{}",page().title(),selected().is_some()), aria_label:page().title(),
            header { class:"accountPageHeader",
                button { class:"icon", aria_label:if selected().is_some(){"Quay lại tài khoản"}else{"Quay lại cuộc trò chuyện"}, onclick:move|_|{if selected().is_some(){selected.set(None)}else{open.set(false)}}, Icon{name:"back"} }
                div { h1 {"{title}"} p {"Quản lý mức sử dụng và hoạt động trên máy này"} }

            }
            div { class:"accountTabs", role:"tablist", aria_label:"Quản lý Cockdex",
                for tab in [AccountView::Accounts,AccountView::Sessions,AccountView::Statistics] {
                    button { role:"tab", aria_selected:page()==tab, class:if page()==tab{"current"}else{""}, onclick:move|_|{page.set(tab);selected.set(None);filter.set(String::new());status.set(0);sort.set(0);reverse.set(false)}, "{tab.title()}" }
                }
            }
            div { class:"accountPageBody",
                if missing_source {p{class:"accountNotice","Không tìm thấy lịch sử của phiên này trên máy."}}
                div { class:"accountToolbar",
                    label { class:"accountSearch", Icon{name:"find"} input { aria_label:"Lọc nội dung", placeholder:match page(){AccountView::Accounts=>"Tìm tài khoản hoặc yêu cầu…",AccountView::Sessions=>"Tìm phiên, agent hoặc CLI…",AccountView::Statistics=>"Tìm model hoặc yêu cầu…"}, value:filter(), oninput:move|e|filter.set(e.value()) } }
                    if page()==AccountView::Accounts && selected().is_none() {
                        select { aria_label:"Bố cục tài khoản", value:"{layout}", onchange:move|e|layout.set(e.value().parse().unwrap_or(0)), option{value:"0","Thẻ"} option{value:"1","Danh sách"} option{value:"2","Bảng"} }
                        select { aria_label:"Trạng thái tài khoản", value:"{status}", onchange:move|e|status.set(e.value().parse().unwrap_or(0)), option{value:"0","Tất cả trạng thái"} option{value:"1","Còn quỹ"} option{value:"2","Cần chú ý"} }
                        select { aria_label:"Sắp xếp tài khoản", value:"{sort}", onchange:move|e|{let col=e.value().parse().unwrap_or(0);sort.set(col);reverse.set(matches!(col,1|2|5))},
                            for (i,label) in ["Thứ tự Cockpit","Còn lại 5h","Còn lại tuần","Đặt lại 5h","Đặt lại tuần","Token/s","Tên tài khoản"].iter().enumerate(){option{value:"{i}","{label}"}}
                        }
                    } else if page()==AccountView::Sessions {
                        select { aria_label:"Bố cục phiên",value:"{sessions_view}",onchange:move|e|sessions_view.set(e.value().parse().unwrap_or_default()),
                            option{value:"0","Thẻ lớn"} option{value:"1","Danh sách"} option{value:"2","Bảng"}
                        }
                        button{class:"activeFilter",aria_pressed:running_only(),title:"Chỉ hiện phiên đang chạy",onclick:move|_|running_only.toggle(),i{class:"liveDot"}"Đang chạy"}
                        select { aria_label:"Loại phiên", value:"{status}", onchange:move|e|status.set(e.value().parse().unwrap_or(0)), option{value:"0","Mọi loại phiên"} option{value:"1","Desktop"} option{value:"2","CLI"} option{value:"3","Agent"} }
                        select { aria_label:"Sắp xếp phiên", value:"{sort}", onchange:move|e|sort.set(e.value().parse().unwrap_or(0)), option{value:"0","Cập nhật gần nhất"} option{value:"1","Tên phiên"} }
                    } else if page()==AccountView::Statistics {
                        select { aria_label:"Khoảng thống kê", value:"{days}", onchange:move|e|days.set(e.value().parse().unwrap_or(7)), option{value:"1","24 giờ qua"} option{value:"7","7 ngày qua"} option{value:"30","30 ngày qua"} }
                    }
                    if page()!=AccountView::Statistics && selected().is_none() {button {class:"accountDirection",aria_label:"Đảo thứ tự",onclick:move|_|reverse.toggle(),if reverse(){"↓"}else{"↑"}}}
                }
                if page()==AccountView::Accounts {
                    match view {
                        Some(Ok((key,(mut rows,logs)))) if key==selected().map(|v|v.0)=>{
                            let col=sort();let desc=reverse();
                            if col==6 {rows.sort_by_key(|a|history::fold(&a.name));if desc{rows.reverse()}}
                            else if col>0 {let value=|a:&Account|match col{1|2=>a.quota[col-1],3|4=>a.reset[col-3].map(|t|t as f64),_=>a.speed};rows.sort_by(|a,b|match(value(a),value(b)){(Some(x),Some(y))=>if desc{y.total_cmp(&x)}else{x.total_cmp(&y)},(Some(_),None)=>std::cmp::Ordering::Less,(None,Some(_))=>std::cmp::Ordering::Greater,_=>std::cmp::Ordering::Equal})} else if desc{rows.reverse()}
                            let total=rows.len();
                            rows.retain(|a| history::fold(&format!("{} {}",a.name,a.plan)).contains(&needle) && match status(){1=>a.auth==Some(false)&&a.quota.iter().all(|q|q.is_some_and(|v|v>0.)),2=>a.auth!=Some(false)||a.last==Some(false)||a.quota.iter().flatten().any(|q|*q<=0.),_=>true});
                            rsx!{
                                if selected().is_none() {
                                    p {class:"accountHint","{rows.len()} / {total} tài khoản"}
                                    div {class:match layout(){1=>"accountGrid asList",2=>"accountGrid asTable",_=>"accountGrid"},
                                    if layout()==2 {div {class:"accountCols",span{"Tài khoản"}span{"Trạng thái"}span{"5 giờ"}span{"Tuần"}span{"Tốc độ"}}}
                                    for a in rows.iter().cloned(){AccountCard{key:"{a.id}",account:a,now:now(),onselect:move|v|selected.set(Some(v))}}}
                                    if rows.is_empty(){EmptyState{title:"Không có tài khoản phù hợp",detail:"Thử thay từ khóa hoặc trạng thái lọc."}}
                                } else {
                                    PagedRequests{key:"{key:?}",logs,filter:needle.clone(),onchat}
                                }
                            }
                        },
                        Some(Err(e))=>rsx!{EmptyState{title:"Chưa đọc được tài khoản",detail:e}},
                        _=>rsx!{p{class:"accountHint",role:"status","Đang đọc dữ liệu…"}}
                    }
                } else {
                    match overview {
                        Some(Ok(mut data))=>{
                            let count=data.days.iter().map(|v|v.count).sum::<i64>();let failed=data.days.iter().map(|v|v.failed).sum::<i64>();let tokens=data.days.iter().map(|v|v.tokens).sum::<i64>();
                            let max=data.days.iter().map(|v|v.count).max().unwrap_or(1).max(1);
                            if page()==AccountView::Sessions {
                                let monitor=stats.read();
                                for s in &mut data.sessions {
                                    if s.kind=="Desktop" && let Some(ids)=monitor.active_ids.as_ref() { s.running=ids.contains(&s.id); }
                                }
                                data.sessions.retain(|s|(!running_only()||s.running) && (needle.is_empty()||history::fold(&format!("{} {} {} {}",s.kind,s.name,s.id,s.model)).contains(&needle)) && match status(){1=>s.kind=="Desktop",2=>s.kind=="CLI",3=>s.kind=="Agent",_=>true});
                                if sort()==1{data.sessions.sort_by_key(|s|history::fold(&s.name));}
                                if reverse(){data.sessions.reverse();}
                            }
                            rsx!{
                                for warning in &data.warnings{p{class:"accountNotice","{warning}"}}
                                if page()==AccountView::Sessions {
                                    p {class:"accountHint","{data.sessions.len()} phiên phù hợp · Tối đa 1.000 phiên chưa lưu trữ"}
                                    div {class:match sessions_view(){1=>"accountSessions",2=>"accountSessions sessionTable",_=>"accountSessions sessionCards"},
                                        if sessions_view()==2 {div{class:"sessionColumns",span{"Loại"}span{"Tên phiên"}span{"Model · Effort"}span{"Cập nhật"}}}
                                        for s in data.sessions.iter(){
                                        button {class:"accountSession",key:"{s.id}",onclick:{let id=s.id.clone();move|_|onchat.call(id.clone())},
                                            span{class:"sessionKind","{s.kind}"}
                                            strong{title:"{s.name} · {s.id}",{s.name.strip_prefix(&format!("{} ",s.kind)).filter(|v|*v==short_id(&s.id)).unwrap_or(&s.name)}}
                                            if sessions_view()!=1 {span{class:"sessionModel",if !s.model.is_empty(){"{s.model}"}else{"—"}}}
                                            small{class:"sessionWhen",if s.running{i{class:"liveDot",title:"Đang chạy",aria_label:"Đang chạy"}} {crate::ui::timestamp(&date(s.updated))} }
                                            if sessions_view()==0 {
                                                div{class:"sessionPreview",if s.messages.is_empty(){span{"Chưa có tin nhắn hiển thị"}} for (who,body) in &s.messages{div{b{"{who}"} " {body}"}}}
                                            }
                                        }
                                    }}
                                    if data.sessions.is_empty(){EmptyState{title:"Không có phiên phù hợp",detail:"Thử từ khóa hoặc loại phiên khác."}}
                                } else {
                                    div {class:"accountMetrics",
                                        Metric{label:"Yêu cầu",value:compact(count),detail:format!("Trong {days} ngày qua")}
                                        Metric{label:"Thành công",value:{if count>0{format!("{:.1}%",100.*(count-failed)as f64/count as f64)}else{String::from("—")}},detail:format!("{} yêu cầu lỗi",compact(failed))}
                                        Metric{label:"Token đầu ra",value:compact(tokens),detail:"Tổng từ nhật ký yêu cầu"}
                                    }
                                    div {class:"accountStatColumns",
                                        div{class:"accountSurface",h2{"Yêu cầu theo ngày"}p{class:"accountHint","Tổng yêu cầu và phần lỗi · Giờ địa phương"}
                                            div{class:"accountBars",for d in data.days.iter().rev(){div{class:"accountBarRow",span{"{d.label}"}div{class:"accountTrack",div{class:"accountBar",style:"width:{100.*d.count as f64/max as f64}%",if d.failed>0{span{class:"accountBarError",style:"width:{100.*d.failed as f64/d.count.max(1) as f64}%"}}}}strong{"{d.count}"}}}}
                                            if data.days.is_empty(){p{class:"accountHint","Chưa có yêu cầu trong khoảng này."}}
                                        }
                                        div{class:"accountSurface",h2{"Theo model"}div{class:"accountModelList",for model in data.models.iter().filter(|m|history::fold(&m.label).contains(&needle)){div{strong{"{model.label}"}span{"{model.count} yêu cầu"}small{"{model.failed} lỗi · {compact(model.tokens)} token đầu ra"}}}}
                                        }
                                    }
                                    div{class:"accountSurface",h2{"Yêu cầu gần đây"}p{class:"accountHint","200 yêu cầu gần nhất, độc lập với khoảng thống kê ở trên"}RequestList{logs:data.logs,filter:needle.clone(),onchat}}
                                }
                            }
                        },
                        Some(Err(e))=>rsx!{EmptyState{title:"Chưa đọc được dữ liệu",detail:e}},
                        _=>rsx!{p{class:"accountHint",role:"status","Đang đọc dữ liệu…"}}
                    }
                }
            }
        }
    }
}
#[component]
fn EmptyState(title: String, detail: String) -> Element {
    rsx! {div{class:"accountEmpty",Icon{name:"find"}h2{"{title}"}p{"{detail}"}}}
}
#[component]
fn Metric(label: String, value: String, detail: String) -> Element {
    rsx! {div{class:"accountMetric",span{"{label}"}strong{"{value}"}small{"{detail}"}}}
}
#[component]
fn AccountCard(account: Account, now: i64, onselect: EventHandler<(String, String)>) -> Element {
    let a = account;
    let (preview,scroll)=use_log_pages(&a.preview,16);
    let auth = a.auth.filter(|_| a.auth_until.is_some_and(|t| t > now));
    let recent_error = a.last == Some(false) && a.last_until.is_some_and(|t| t > now);
    let label = if auth == Some(true) {
        "Lỗi xác thực"
    } else if auth.is_none() {
        "Chưa xác minh"
    } else if recent_error {
        "Yêu cầu lỗi"
    } else {
        "Đã xác minh"
    };
    let speed = a.speed.filter(|_| a.refresh_at.is_none_or(|t| t > now));
    let selected_id = a.id.clone();
    let selected_name = a.name.clone();
    rsx! {div{class:"accountCard",
        div{class:"accountCardTop",div{strong{"{a.name}"}small{"{a.plan}"}}}
        span{class:if auth==Some(false)&&!recent_error{"accountHealth good"}else{"accountHealth attention"},span{class:"accountHealthDot"}"{label}"}
        div{class:"accountQuotaGrid",for(i,label)in ["5 giờ","Tuần"].iter().enumerate(){
            {let value=a.quota[i].filter(|_|a.reset[i].is_none_or(|t|t>now));rsx!{div{div{span{"{label}"}strong{if let Some(v)=value{"{v:.0}%"}else{"—"}}}div{class:"accountQuotaTrack",span{style:"width:{value.unwrap_or(0.).clamp(0.,100.)}%"}}small{"Đặt lại: {left(a.reset[i],now)}"}}}}
        }}
        if !preview.is_empty(){div{class:"accountPreview",onscroll:move|e|scroll.call(e),for log in preview.iter(){
            div{key:"{log.rowid}",title:"{log.time} · {log.detail}",time{{log.time.split_once('·').map_or(log.time.as_str(),|v|v.1.trim()).to_string()}} span{"{log.chat}"} b{class:if log.ok{"good"}else{"attention"},"{log.code}"}}
        }}}
        div{class:"accountCardFoot",if let Some(v)=speed{span{"{v:.1} token/s"}}else{span{"Chưa có tốc độ gần đây"}}button{class:"requestAction",aria_label:"Xem yêu cầu của {a.name}",onclick:move|_|onselect.call((selected_id.clone(),selected_name.clone())),"Xem yêu cầu" Icon{name:"forward"}}}
    }}
}
#[component]
fn PagedRequests(logs:Vec<Log>,filter:String,onchat:EventHandler<String>)->Element{
    let (logs,scroll)=use_log_pages(&logs,100);
    rsx!{p {class:"accountHint","Lịch sử yêu cầu"} div{class:"logViewport",onscroll:move|e|scroll.call(e),RequestList{logs,filter,onchat}}}
}
#[component]
fn RequestList(logs: Vec<Log>, filter: String, onchat: EventHandler<String>) -> Element {
    let rows: Vec<_> = logs
        .into_iter()
        .filter(|l| {
            history::fold(&format!("{} {} {} {}", l.chat, l.detail, l.code, l.account))
                .contains(&filter)
        })
        .collect();
    rsx! {
        if rows.is_empty(){EmptyState{title:"Không có yêu cầu phù hợp",detail:"Nhật ký có thể chưa ghi dữ liệu hoặc không khớp từ khóa."}}
        div{class:"accountRequests",for (i,l) in rows.into_iter().enumerate(){div{class:"accountRequest",key:"{i}",
            span{class:if l.ok{"accountResult good"}else{"accountResult bad"},"{l.code}"}
            div{class:"accountRequestContent",button{class:"accountSource",disabled:l.thread_id.is_empty(),title:"Mở phiên nguồn",onclick:{let id=l.thread_id.clone();move|_|onchat.call(id.clone())},"{l.chat}"}small{"{l.detail}"}}
            {crate::ui::timestamp(&l.time)}
        }}}
    }
}

pub fn mobile_page(id:&str,t:i64,k:i64)->Res<serde_json::Value>{
    if id.is_empty() || id.len()>256{return Err("Mã tài khoản không hợp lệ".into())}
    Ok(serde_json::json!({"requests":older_requests(id,t,k)?}))
}
pub fn mobile(selected: Option<String>) -> Res<serde_json::Value> {
    if selected
        .as_ref()
        .is_some_and(|v| v.is_empty() || v.len() > 256)
    {
        return Err("Mã tài khoản không hợp lệ".into());
    }
    // Sample before reading so a write racing this query triggers another refresh.
    let now = chrono::Utc::now().timestamp();
    let revision = change_token();
    let (accounts, requests) = query(selected)?;
    Ok(serde_json::json!({"revision":revision,"accounts":accounts,"requests":requests,"now":now}))
}

pub fn mobile_overview(page: &str, days: i64) -> Res<serde_json::Value> {
    let tab = match page {
        "sessions" => AccountView::Sessions,
        "statistics" if matches!(days, 1 | 7 | 30) => AccountView::Statistics,
        _ => return Err("Trang hoặc khoảng thời gian không hợp lệ".into()),
    };
    let revision = change_token();
    let info = overview(days, tab)?;
    Ok(serde_json::json!({
        "now": chrono::Utc::now().timestamp(), "revision": revision,
        "sessions":info.sessions, "days":info.days, "models":info.models,
        "requests":info.logs, "warnings":info.warnings
    }))
}
