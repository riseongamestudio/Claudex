use crate::{
    history::{self, Res},
    monitor::{self, inputs, quota_state, recent, ro},
    ui::Icon,
};
use dioxus::prelude::*;
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};
#[derive(Clone, PartialEq, serde::Serialize)]
struct Account {
    id: String,
    name: String,
    plan: String,
    workspace: String,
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
    stamp: i64,
    rowid: i64,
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
    if std::env::args().any(|s| s == "--sync-fixture" || s == "--smoke")
        && std::env::var_os("COCKDEX_TEST_HOME").as_deref() == Some(home.as_os_str())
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
            let (auth, short, weekly, available) = quota_state(a, now);
            let auth_until = a["auth_checked_at"]
                .as_i64()
                .and_then(|t| t.checked_add(1201));
            let last_until = recent.get(&id).map(|v| v.last_until);
            let quota = [
                short.filter(|_| a["hourly_window_present"] != false),
                weekly,
            ];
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
                workspace: a["workspace"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(250)
                    .collect(),
                plan: a["plan"]
                    .as_str()
                    .filter(|v| !v.trim().is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| r.get(2).unwrap_or_default()),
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
            row.preview = activity_data(logs, state.as_ref(), &mut names, Some(&row.id), 16, None)
                .unwrap_or_default();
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
    let home = std::env::home_dir()?;
    source_stamps(&home).hash(&mut hash);
    static REVISIONS: std::sync::OnceLock<std::sync::Mutex<monitor::QuotaRevision>> =
        std::sync::OnceLock::new();
    REVISIONS
        .get_or_init(Default::default)
        .lock()
        .ok()?
        .read(&home)
        .hash(&mut hash);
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
#[derive(Clone, PartialEq, serde::Serialize)]
pub(crate) struct Session {
    id: String,
    name: String,
    kind: String,
    model: String,
    running: bool,
    messages: Vec<(String, String)>,
    /// Local path stays out of the mobile JSON contract.
    #[serde(skip)]
    path: Option<PathBuf>,
    updated: i64,
}

fn sort_sessions(
    sessions: &mut [Session],
    active_since: &HashMap<String, i64>,
    by_name: bool,
    reverse: bool,
) {
    if by_name {
        sessions.sort_by_key(|s| history::fold(&s.name));
    } else {
        sessions.sort_by(|a, b| {
            b.running
                .cmp(&a.running)
                .then_with(|| {
                    active_since
                        .get(&b.id)
                        .copied()
                        .unwrap_or(b.updated)
                        .cmp(&active_since.get(&a.id).copied().unwrap_or(a.updated))
                })
                .then_with(|| b.updated.cmp(&a.updated))
                .then_with(|| history::fold(&a.name).cmp(&history::fold(&b.name)))
        });
    }
    if reverse {
        sessions.reverse();
    }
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

pub(crate) fn source_label(db: Option<&rusqlite::Connection>, thread: &str) -> String {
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
    activity_data(&db, state.as_ref(), &mut names, account, limit, None)
}
fn older_requests(id: &str, stamp: i64, rowid: i64) -> Res<Vec<Log>> {
    let home = dashboard_home()?;
    let db =
        ro(&home.join(".cockpit_tools/codex_local_access_logs.sqlite")).ok_or("Chưa có nhật ký")?;
    let state = ro(&history::home().join("state_5.sqlite"));
    activity_data(
        &db,
        state.as_ref(),
        &mut HashMap::new(),
        Some(id),
        100,
        Some((stamp, rowid)),
    )
}

fn use_log_pages(head: &[Log], initial: usize) -> (Vec<Log>, EventHandler<ScrollEvent>) {
    let mut tail = use_signal(Vec::<Log>::new);
    let mut loading = use_signal(|| false);
    let mut end = use_signal(|| false);
    let mut frozen = use_signal(|| None::<Vec<Log>>);
    let mut rows = frozen.read().clone().unwrap_or_else(|| head.to_vec());
    rows.extend(tail.read().iter().cloned());
    let snapshot = rows.iter().take(initial).cloned().collect::<Vec<_>>();
    let cursor = rows.last().map(|r| (r.account.clone(), r.stamp, r.rowid));
    let more = rows.len() >= initial;
    let scroll = EventHandler::new(move |e: ScrollEvent| {
        if e.scroll_top() <= 0. {
            if frozen.peek().is_some() {
                frozen.set(None);
                tail.write().clear();
                end.set(false);
            }
            return;
        }
        if frozen.peek().is_none() {
            frozen.set(Some(snapshot.clone()));
        }
        if !more
            || *loading.peek()
            || *end.peek()
            || (e.scroll_height() - e.client_height()) as f64 - e.scroll_top() > 160.
        {
            return;
        }
        let Some((id, t, k)) = cursor.clone() else {
            return;
        };
        loading.set(true);
        let snapshot_copy = snapshot.clone();
        spawn(async move {
            if let Ok(Ok(page)) =
                tokio::task::spawn_blocking(move || older_requests(&id, t, k)).await
            {
                if frozen.peek().as_ref() == Some(&snapshot_copy) {
                    end.set(page.len() < 100);
                    tail.write().extend(page);
                }
            }
            loading.set(false);
        });
    });
    (rows, scroll)
}
fn activity_data(
    db: &rusqlite::Connection,
    state: Option<&rusqlite::Connection>,
    names: &mut HashMap<String, String>,
    account: Option<&str>,
    limit: i64,
    before: Option<(i64, i64)>,
) -> Res<Vec<Log>> {
    let filter = if account.is_some() {
        "r.account_id=?1"
    } else {
        "?1 IS NULL"
    };
    let identity = if account.is_none()
        && db
            .prepare_cached("SELECT data_json FROM request_display_summaries LIMIT 0")
            .is_ok()
    {
        "CASE WHEN json_valid(d.data_json) THEN coalesce(nullif(json_extract(d.data_json,'$.accountEmail'),''),nullif(json_extract(d.data_json,'$.accountDisplayName'),''),r.account_id) ELSE r.account_id END"
    } else {
        "NULL"
    };
    let mut q=db.prepare_cached(&format!("SELECT r.timestamp,coalesce(d.client_thread_id,''),r.model_id,r.http_status,r.success,r.error_category,r.latency_ms,r.account_id,r.id,{identity} FROM request_logs r LEFT JOIN request_display_summaries d ON d.log_id=r.id WHERE {filter} AND (r.timestamp,r.id)<(?3,?4) ORDER BY r.timestamp DESC,r.id DESC LIMIT ?2")).map_err(|e|e.to_string())?;
    let rows = q
        .query_map(
            rusqlite::params![
                account,
                limit,
                before.unwrap_or((i64::MAX, 0)).0,
                before.unwrap_or((0, i64::MAX)).1
            ],
            |r| {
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
                if let Ok(label) = r.get::<_, String>(9) {
                    if !label.is_empty() {
                        detail = format!("{label} · {detail}");
                    }
                }
                if let Ok(ms) = r.get::<_, i64>(6) {
                    detail.push_str(&format!(" · {ms} ms"));
                }
                if !err.is_empty() {
                    detail.push_str(&format!(" · {err}"));
                }
                Ok(Log {
                    stamp,
                    rowid: r.get(8)?,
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
            },
        )
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
}
// Read only recent displayable messages. Avoid building 1,000 full search indexes.
fn snippets(path: &std::path::Path) -> Vec<(String, String)> {
    use std::{
        io::{Read, Seek, SeekFrom},
        sync::{Mutex, OnceLock},
    };
    type Entry = (u64, std::time::SystemTime, Vec<(String, String)>);
    static CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, Entry>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let Ok(meta) = path.metadata() else {
        return vec![];
    };
    let Ok(stamp) = meta.modified() else {
        return vec![];
    };
    if let Ok(map) = cache.lock() {
        if let Some((len, t, rows)) = map.get(path) {
            if *len == meta.len() && *t == stamp {
                return rows.clone();
            }
        }
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return vec![];
    };
    let mut rows = vec![];
    let mut end = meta.len();
    let mut buf = Vec::new();
    for size in [32768, 131072, 524288] {
        let from = end.saturating_sub(size);
        if file.seek(SeekFrom::Start(from)).is_err() {
            break;
        }
        buf.clear();
        if (&mut file).take(end - from).read_to_end(&mut buf).is_err() {
            break;
        }
        let first = if from == 0 {
            0
        } else {
            memchr::memchr(b'\n', &buf).map_or(buf.len(), |p| p + 1)
        };
        for line in buf[first..].rsplit(|b| *b == b'\n') {
            if ![
                b"\"message\"".as_slice(),
                b"agent_message",
                b"send_message_to_thread",
            ]
            .iter()
            .any(|k| memchr::memmem::find(line, k).is_some())
            {
                continue;
            }
            let Some(m) = history::extract(line, 0) else {
                continue;
            };
            let next =
                from + (line.as_ptr() as usize - buf.as_ptr() as usize + line.len() + 1) as u64;
            if m.tool.is_some()
                || m.who == history::SWITCH_NOTICE
                || history::compaction_follows(path, next, line, &m)
            {
                continue;
            }
            let text = crate::markup::visible_text(&m.text.chars().take(700).collect::<String>());
            let mut body = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if body.is_empty() {
                if m.images > 0 {
                    body = "Ảnh đính kèm".into()
                } else {
                    continue;
                }
            }
            if let Some((i, _)) = body.char_indices().nth(150) {
                body.truncate(i);
                body.push('…')
            }
            rows.push((m.who, body));
            if rows.len() >= 5 {
                break;
            }
        }
        if from == 0 || rows.len() >= 2 {
            break;
        }
        if first == buf.len() {
            continue;
        }
        end = from + first as u64;
    }
    if let Ok(mut map) = cache.lock() {
        if map.len() >= 2048 {
            map.clear()
        }
        map.insert(path.into(), (meta.len(), stamp, rows.clone()));
    }
    rows
}
fn overview(days: i64, page: AccountView, snippets_needed: bool) -> Res<Overview> {
    let home = dashboard_home()?;
    let mut out = Overview::default();
    if page == AccountView::Sessions {
        if let Some(db) = ro(&history::home().join("state_5.sqlite")) {
            let sessions = (|| -> Res<Vec<Session>> {
                let root = history::home().join("sessions").canonicalize().ok();
                let fields = if db
                    .prepare("SELECT model,reasoning_effort FROM threads LIMIT 0")
                    .is_ok()
                {
                    "model,reasoning_effort"
                } else {
                    "NULL,NULL"
                };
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
                        let model = [5, 6]
                            .into_iter()
                            .filter_map(|i| r.get::<_, String>(i).ok())
                            .filter(|v| !v.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · ");
                        let path = r.get::<_, String>(7).ok().map(std::path::PathBuf::from);
                        Ok((
                            path,
                            Session {
                                model,
                                running: false,
                                messages: vec![],
                                path: None,
                                name: r
                                    .get::<_, String>(4)
                                    .ok()
                                    .map(|s| s.trim().to_owned())
                                    .filter(|s| {
                                        !s.is_empty() && s != "/root" && !s.starts_with("/root/")
                                    })
                                    .unwrap_or_else(|| format!("{kind} {}", short_id(&id))),
                                id,
                                kind,
                                updated: r.get(3)?,
                            },
                        ))
                    })
                    .map_err(|e| e.to_string())?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| e.to_string())?;
                drop(q);
                // Release SQLite before touching individual logs. Bound concurrent disk reads.
                std::thread::scope(|scope| {
                    let root = root.as_deref();
                    let chunk = rows.len().div_ceil(4).max(1);
                    for batch in rows.chunks_mut(chunk) {
                        scope.spawn(move || {
                            for (path, session) in batch {
                                let Some(root) = root else { continue };
                                let Some(path) = path
                                    .as_ref()
                                    .filter(|p| {
                                        p.to_string_lossy()
                                            .ends_with(&format!("-{}.jsonl", session.id))
                                    })
                                    .and_then(|p| p.canonicalize().ok())
                                    .filter(|p| p.starts_with(root))
                                else {
                                    continue;
                                };
                                if snippets_needed {
                                    session.messages = snippets(&path);
                                }
                                // Do not scan every one of the 1,000 sessions while
                                // building the overview.  The card fetches its
                                // first real page only when its body is opened.
                                session.path = Some(path.clone());
                                session.running =
                                    monitor::running(&path, chrono::Utc::now().timestamp())
                                        .unwrap_or(false);
                            }
                        });
                    }
                });
                Ok(rows.into_iter().map(|(_, session)| session).collect())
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
        let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
        // Use Cockpit's minute rollups only for whole minutes. Check coverage
        // against its indexed log inside this read transaction. Older providers,
        // maintenance and partial backfills all use the raw query instead.
        let start = ((since + 59_999) / 60_000) * 60_000;
        let end = until / 60_000 * 60_000;
        let complete = tx
            .query_row(
                "SELECT coalesce((SELECT complete FROM request_usage_v1_state WHERE id=1),0)=1
             AND (SELECT count(*) FROM request_logs WHERE timestamp>=?1 AND timestamp<?2)
                 = (SELECT sum(request_count) FROM request_usage_v1_buckets
                    WHERE timestamp>=?1 AND timestamp<?2)",
                [start, end],
                |row| row.get::<_, bool>(0),
            )
            .unwrap_or(false);
        let raw = "SELECT timestamp, model_id, 1 AS n,
                   CASE WHEN success=1 AND http_status BETWEEN 200 AND 299
                   AND coalesce(error_category,'')='' THEN 0 ELSE 1 END AS failed,
                   output_tokens AS tokens FROM request_logs";
        let source = if complete {
            format!(
                "{raw} WHERE timestamp>=?1 AND timestamp<?3
                      UNION ALL SELECT timestamp,model_id,request_count,failure_count,output_tokens
                      FROM request_usage_v1_buckets WHERE timestamp>=?3 AND timestamp<?4
                      UNION ALL {raw} WHERE timestamp BETWEEN ?4 AND ?2"
            )
        } else {
            format!("{raw} WHERE timestamp BETWEEN ?1 AND ?2")
        };
        let sql = format!(
            "SELECT strftime('%Y-%m-%d',timestamp/1000,'unixepoch','localtime'),
                        coalesce(nullif(model_id,''),'Không rõ'),sum(n),sum(failed),
                        coalesce(sum(tokens),0) FROM ({source}) GROUP BY 1,2"
        );
        let mut stmt = tx.prepare(&sql).map_err(|e| e.to_string())?;
        let mut dates = std::collections::BTreeMap::new();
        let mut models = std::collections::BTreeMap::new();
        let params = [since, until, start, end];
        let mut rows = stmt
            .query(rusqlite::params_from_iter(
                &params[..if complete { 4 } else { 2 }],
            ))
            .map_err(|e| e.to_string())?;
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let count = row.get::<_, i64>(2).map_err(|e| e.to_string())?;
            let failed = row.get::<_, i64>(3).map_err(|e| e.to_string())?;
            let tokens = row.get::<_, i64>(4).map_err(|e| e.to_string())?;
            for (index, totals) in [&mut dates, &mut models].into_iter().enumerate() {
                let label = row.get::<_, String>(index).map_err(|e| e.to_string())?;
                let bucket = totals.entry(label.clone()).or_insert_with(|| Daily {
                    label,
                    ..Daily::default()
                });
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

pub fn local_source(id: &str) -> Option<history::Chat> {
    if uuid::Uuid::parse_str(id).is_err() {
        return None;
    }
    let home = history::home();
    let db = ro(&home.join("state_5.sqlite"))?;
    let (file, updated): (String, i64) = db
        .query_row(
            "SELECT rollout_path,updated_at FROM threads WHERE id=? AND archived=0",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()?;
    let path = std::path::PathBuf::from(file).canonicalize().ok()?;
    if !path.starts_with(home.join("sessions").canonicalize().ok()?)
        || !path
            .file_name()?
            .to_str()?
            .ends_with(&format!("-{id}.jsonl"))
    {
        return None;
    }
    Some(history::Chat {
        id: id.into(),
        name: source_label(Some(&db), id),
        path,
        updated,
    })
}

// Own the snapshots at app scope. Navigation never starts a fresh cold query.
#[derive(Clone, Copy)]
struct Dashboard {
    accounts: Signal<Option<Res<(Vec<Account>, Vec<Log>)>>>,
    sessions: Signal<Option<Res<Overview>>>,
    statistics: Signal<Option<Res<Overview>>>,
    days: Signal<i64>,
}
pub fn use_dashboard() {
    let mut accounts = use_signal(|| None);
    let mut sessions = use_signal(|| None);
    let mut statistics = use_signal(|| None);
    let days = use_signal(|| match crate::viewprefs::get("statistics-days", 7) {
        1 => 1i64,
        30 => 30,
        _ => 7,
    });
    use_context_provider(move || Dashboard {
        accounts,
        sessions,
        statistics,
        days,
    });
    use_future(move || async move {
        let mut last = None;
        let mut due = 0;
        let mut revisions = monitor::QuotaRevision::default();
        loop {
            let stamp = dashboard_home()
                .ok()
                .map(|h| (source_stamps(&h), revisions.read(&h)));
            let now = chrono::Utc::now().timestamp();
            if stamp != last || now >= due {
                last = stamp;
                let next = tokio::task::spawn_blocking(|| query(None))
                    .await
                    .unwrap_or_else(|_| Err("Không tải được tài khoản".into()));
                due = next
                    .as_ref()
                    .ok()
                    .and_then(|(a, _)| a.iter().filter_map(|r| r.refresh_at).min())
                    .unwrap_or(now + 30);
                if next.is_ok() || !accounts.peek().as_ref().is_some_and(Result::is_ok) {
                    accounts.set(Some(next))
                } else {
                    due = now + 2;
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    use_future(move || async move {
        let root = history::home();
        let mut last = None;
        let mut check = 0;
        loop {
            let now = chrono::Utc::now().timestamp();
            let stamp = ["state_5.sqlite", "state_5.sqlite-wal"]
                .map(|n| root.join(n).metadata().and_then(|v| v.modified()).ok());
            if last != Some(stamp) || now >= check {
                last = Some(stamp);
                check = now + 30;
                let next =
                    tokio::task::spawn_blocking(|| overview(7, AccountView::Sessions, false))
                        .await
                        .unwrap_or_else(|_| Err("Không đọc được phiên".into()));
                if next.is_ok() || !sessions.peek().as_ref().is_some_and(Result::is_ok) {
                    sessions.set(Some(next))
                }
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
    use_resource(move || {
        let span = days();
        crate::viewprefs::set("statistics-days", span as usize);
        async move {
            loop {
                let next = tokio::task::spawn_blocking(move || {
                    overview(span, AccountView::Statistics, false)
                })
                .await
                .unwrap_or_else(|_| Err("Không đọc được thống kê".into()));
                if next.is_ok() || !statistics.peek().as_ref().is_some_and(Result::is_ok) {
                    statistics.set(Some(next))
                }
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        }
    });
}

#[component]
pub fn AccountsPage(
    mut open: Signal<bool>,
    mut destination: Signal<AccountView>,
    missing_source: bool,
    stats: Signal<monitor::Stats>,
    mut sessions_view: Signal<usize>,
    #[props(default)] initial: AccountView,
    #[props(default)] onchat: EventHandler<String>,
) -> Element {
    let page = use_signal(move || initial);
    let mut selected = use_signal(|| None::<(String, String)>);
    let mut filter = use_signal(String::new);
    let mut status = use_signal(move || {
        crate::viewprefs::get(
            if initial == AccountView::Sessions {
                "sessions-status"
            } else {
                "accounts-status"
            },
            0,
        )
    });
    let mut layout = use_signal(|| crate::viewprefs::get("accounts-layout", 0).min(2));
    let mut filters = use_signal(|| false);
    let mut facets = use_signal(|| {
        std::array::from_fn::<_, 5, _>(|i| crate::viewprefs::get(&format!("filter-{i}"), 0))
    });
    let mut shown = use_signal(|| 18usize);
    let mut sort = use_signal(move || {
        crate::viewprefs::get(
            if initial == AccountView::Sessions {
                "sessions-sort"
            } else {
                "accounts-sort"
            },
            0,
        )
    });
    let mut reverse = use_signal(move || {
        crate::viewprefs::get(
            if initial == AccountView::Sessions {
                "sessions-reverse"
            } else {
                "accounts-reverse"
            },
            0,
        ) == 1
    });
    let Dashboard {
        accounts,
        sessions,
        statistics,
        mut days,
    } = use_context::<Dashboard>();
    use_effect(move || {
        if initial == AccountView::Statistics {
            return;
        }
        let prefix = if page() == AccountView::Sessions {
            "sessions"
        } else {
            "accounts"
        };
        crate::viewprefs::set(&format!("{prefix}-status"), status());
        crate::viewprefs::set(&format!("{prefix}-sort"), sort());
        crate::viewprefs::set(&format!("{prefix}-reverse"), reverse() as usize);
        crate::viewprefs::set("accounts-layout", layout());
        if initial == AccountView::Accounts {
            for (i, v) in facets().into_iter().enumerate() {
                crate::viewprefs::set(&format!("filter-{i}"), v)
            }
        }
        crate::viewprefs::set("sessions_view", sessions_view());
    });
    let mut now = use_signal(|| chrono::Utc::now().timestamp());
    let mut revision = use_signal(|| 0u64);
    let mut due = use_signal(|| None::<i64>);
    use_future(move || async move {
        let mut last = std::env::home_dir().map(|h| source_stamps(&h));
        let mut next_overview = chrono::Utc::now().timestamp() + 30;
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if initial != AccountView::Accounts || !*open.peek() || *destination.peek() != initial {
                continue;
            }
            now.set(chrono::Utc::now().timestamp());
            if crate::preferences::sandbox() {
                continue;
            }
            let Some(home) = std::env::home_dir() else {
                continue;
            };
            let stamps = source_stamps(&home);
            if *page.peek() != AccountView::Accounts {
                let period = if *page.peek() == AccountView::Sessions {
                    5
                } else {
                    30
                };
                if now() >= next_overview || next_overview > now() + period {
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
            if tab != AccountView::Accounts || id.is_none() {
                return Ok((None, (vec![], vec![])));
            }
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
    let needle = history::fold(&filter());
    let view = if page() != AccountView::Accounts {
        None
    } else if selected().is_none() {
        accounts.read().clone().map(|r| r.map(|v| (None, v)))
    } else {
        result.read().clone()
    };
    let overview = match page() {
        AccountView::Sessions => sessions.read().clone(),
        AccountView::Statistics => statistics.read().clone(),
        _ => None,
    };
    let title = selected()
        .map(|v| v.1)
        .unwrap_or_else(|| page().title().into());
    rsx! {

        section { class:"accountPage", "data-route":format!("{}-{}",page().title(),selected().is_some()), aria_label:page().title(),
            header { class:"accountPageHeader",
                button { class:"icon", aria_label:if selected().is_some(){"Quay lại tài khoản"}else{"Quay lại phiên"}, onclick:move|_|{if selected().is_some(){selected.set(None)}else{open.set(false)}}, Icon{name:"back"} }
                h1 {"{title}"}

            }
            div { class:"accountTabs", role:"tablist", aria_label:"Quản lý Cockdex",
                for tab in [AccountView::Accounts,AccountView::Sessions,AccountView::Statistics] {
                    button { role:"tab", aria_selected:page()==tab, class:if page()==tab{"current"}else{""}, onclick:move|_|{destination.set(tab);selected.set(None)}, "{tab.title()}" }
                }
            }
            div { class:"accountPageBody",onscroll:move|e|{
                if initial==AccountView::Sessions && e.scroll_height() as f64-e.scroll_top()- (e.client_height() as f64)<850. && *shown.peek()<1000 {shown+=24;}
            },
                if missing_source {p{class:"accountNotice","Không tìm thấy lịch sử của phiên này trên máy."}}
                div { class:"accountToolbar",
                    label { class:"accountSearch", Icon{name:"find"} input { aria_label:"Lọc nội dung", placeholder:match page(){AccountView::Accounts=>"Tìm tài khoản hoặc yêu cầu…",AccountView::Sessions=>"Tìm phiên, agent hoặc CLI…",AccountView::Statistics=>"Tìm model hoặc yêu cầu…"}, value:filter(), oninput:move|e|filter.set(e.value()) } }
                    if page()==AccountView::Accounts && selected().is_none() {
                        select { aria_label:"Bố cục tài khoản", value:"{layout}", onchange:move|e|layout.set(e.value().parse().unwrap_or(0)), option{value:"0","Thẻ"} option{value:"1","Danh sách"} option{value:"2","Bảng"} }
                        button{class:"facetButton",aria_expanded:filters(),onclick:move|_|filters.toggle(),Icon{name:"filter"} {let count=facets().iter().filter(|v|**v!=0).count();if count==0{"Bộ lọc".to_owned()}else{format!("Bộ lọc ({count})")}}}
                        select { aria_label:"Sắp xếp tài khoản", value:"{sort}", onchange:move|e|{let col=e.value().parse().unwrap_or(0);sort.set(col);reverse.set(matches!(col,1|2|5))},
                            for (i,label) in ["Thứ tự Cockpit","Còn lại 5h","Còn lại tuần","Đặt lại 5h","Đặt lại tuần","Token/s","Tên tài khoản"].iter().enumerate(){option{value:"{i}","{label}"}}
                        }
                    } else if page()==AccountView::Sessions {
                        select { aria_label:"Bố cục phiên",value:"{sessions_view}",onchange:move|e|sessions_view.set(e.value().parse().unwrap_or_default()),
                            option{value:"0","Thẻ lớn"} option{value:"1","Danh sách"} option{value:"2","Bảng"}
                        }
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
                            let filter_options=facet_options(&rows);
                            let chosen=facets();
                            rows.retain(|a| (needle.is_empty()||history::fold(&format!("{} {} {}",a.name,a.workspace,a.plan)).contains(&needle)) && accepts(a,chosen,now()));
                            rsx!{
                                if selected().is_none() {
                                    div{class:"disclosure","data-open":filters(),aria_hidden:!filters(),inert:if !filters(){Some("inert")}else{None},
                                        div{class:"disclosureClip",div{class:"facetPanel",
                                          for(i,(label,options)) in filter_options.into_iter().enumerate(){
                                            label{span{"{label}"}select{aria_label:label,value:chosen[i].to_string(),onchange:move|e|{
                                              // Replace the complete value instead of mutating a
                                              // signal write guard inside the native select event.
                                              // The latter could leave the dashboard render queued
                                              // while rebuilding all account cards after a
                                              // workspace change.
                                              let mut next=*facets.peek();
                                              next[i]=e.value().parse().unwrap_or(0);
                                              facets.set(next);
                                            },
                                              option{value:"0","Tất cả"}
                                              for(k,text) in options{option{value:"{k}","{text}"}}
                                            }}
                                          }
                                          button{onclick:move|_|facets.set([0;5]),"Xóa bộ lọc"}}
                                        }
                                    }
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
                                // Activity is a property of the thread, not of its
                                // transport label. CLI and Agent sessions can be
                                // running just like Desktop sessions, so use the
                                // same monitor set for every kind. This also keeps
                                // the ordering and status column consistent.
                                for s in &mut data.sessions {
                                    if let Some(ids)=monitor.active_ids.as_ref() { s.running |= ids.contains(&s.id); }
                                }
                                data.sessions.retain(|s|(needle.is_empty()||history::fold(&format!("{} {} {} {}",s.kind,s.name,s.id,s.model)).contains(&needle)) && match status(){1=>s.kind=="Desktop",2=>s.kind=="CLI",3=>s.kind=="Agent",_=>true});
                                sort_sessions(
                                    &mut data.sessions,
                                    &monitor.active_since,
                                    sort() == 1,
                                    reverse(),
                                );
                            }
                            rsx!{
                                for warning in &data.warnings{p{class:"accountNotice","{warning}"}}
                                if page()==AccountView::Sessions {
                                    p {class:"accountHint","{data.sessions.len()} phiên phù hợp · Tối đa 1.000 phiên chưa lưu trữ"}
                                    div {class:match sessions_view(){1=>"accountSessions",2=>"accountSessions sessionTable",_=>"accountSessions sessionCards"},
                                        if sessions_view()==2 {div{class:"sessionColumns",span{"Loại"}span{"Tên phiên"}span{"Model · Effort"}span{"Cập nhật"}}}
                                        for s in data.sessions.iter().take(shown()){
                                            DesktopSessionCard{
                                                key:"{s.id}",
                                                session:s.clone(),since:stats.read().active_since.get(&s.id).copied().unwrap_or_default(),
                                                pending:stats.read().pending_ids.contains(&s.id),
                                                compact:sessions_view()!=0,
                                                onopen:onchat
                                            }
                                        }
                                    }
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

/// A session body starts loading as soon as it enters the viewport.  Other
/// cards have no full-history reads until visible.  Reverse flex preserves the
/// current position when older messages are inserted, just like the main chat.
#[component]
pub(crate) fn SessionCardBody(
    chat: history::Chat,
    #[props(default)] running: bool,
    #[props(default)] since: i64,
    #[props(default)] pending: bool,
    #[props(default)] chats: Vec<history::Chat>,
    #[props(default)] revision: i64,
    #[props(default)] onopen: EventHandler<String>,
) -> Element {
    let mut visible = use_signal(|| false);
    let mut rows = use_signal(Vec::<Arc<history::Msg>>::new);
    let mut older = use_signal(|| true);
    let mut loading = use_signal(|| true);
    let mut away = use_signal(|| false);
    let mut load_error = use_signal(|| None::<String>);
    let identity = use_signal(|| uuid::Uuid::new_v4().to_string());
    let id = format!("session-chat-{}-{}", chat.id, identity());
    let element_id = id.clone();
    let observe = move |_| {
        let target = serde_json::to_string(&element_id).unwrap_or_default();
        spawn(async move {
            let eval = document::eval(&format!(
                r#"return await new Promise(resolve => {{
                const element=document.getElementById({target});
                if(!element) {{ resolve(false); return; }}
                const observer=new IntersectionObserver(entries=>{{
                    if(entries.some(entry=>entry.isIntersecting)) {{ observer.disconnect(); resolve(true); }}
                }},{{rootMargin:'100px'}});
                observer.observe(element);
            }})"#
            ));
            if matches!(eval.await,Ok(v) if v==true) {
                visible.set(true);
            }
        });
    };
    let refresh_path = chat.path.clone();
    use_resource(use_reactive!(|refresh_path, revision| {
        let _ = revision;
        let shown = visible();
        let path = refresh_path.clone();
        let last = rows.peek().last().map(|r| r.pos);
        async move {
            if !shown {
                return;
            }
            let result =
                tokio::task::spawn_blocking(move || -> Res<(Vec<Arc<history::Msg>>, bool)> {
                    if let Some(mut cursor) = last {
                        let mut all = Vec::new();
                        loop {
                            let (page, more) = history::after_page(&path, 60, cursor)?;
                            let Some(next) = page.last().map(|row| row.pos) else {
                                break;
                            };
                            all.extend(page);
                            if !more || next <= cursor {
                                break;
                            }
                            cursor = next;
                        }
                        Ok((all, false))
                    } else {
                        history::messages(&path, "", 60)
                    }
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
            match result {
                Ok((head, has_more)) => {
                    let mut current = rows.write();
                    if current.is_empty() {
                        *current = head;
                        older.set(has_more);
                    } else {
                        // Keep every loaded older record while appending fresh
                        // complete messages. Stable rollout byte positions are
                        // the identity; snapshots never reset the scrollback.
                        let last = current.last().map(|r| r.pos);
                        current.extend(
                            head.into_iter()
                                .filter(|row| last.is_none_or(|p| row.pos > p)),
                        );
                    }
                    load_error.set(None);
                }
                Err(error) => load_error.set(Some(error)),
            }
            loading.set(false);
        }
    }));
    let page_path = chat.path.clone();
    let load_older = EventHandler::new(move |_: ()| {
        if !*older.peek() || *loading.peek() {
            return;
        }
        let Some(first) = rows.peek().first().cloned() else {
            return;
        };
        let path = page_path.clone();
        loading.set(true);
        spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                history::before_page(&path, "", 60, Some(first.pos))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            match result {
                Ok((page, more)) => {
                    older.set(more && !page.is_empty());
                    rows.write().splice(0..0, page);
                }
                Err(error) => load_error.set(Some(error)),
            }
            loading.set(false);
        });
    });
    let scroll = move |event: ScrollEvent| {
        let offset = event.scroll_top().abs();
        if (offset > 70.) != *away.peek() {
            away.set(offset > 70.);
        }
        let remaining = (event.scroll_height() - event.client_height()) as f64 - offset;
        if remaining < 240. && offset > 0. {
            load_older.call(())
        }
    };
    let first = rows.read().first().map(|r| r.pos).unwrap_or(0);
    let edge_id = format!("session-older-{}-{}-{first}", chat.id, identity());
    let edge_target = edge_id.clone();
    let observe_edge = move |_| {
        let target = serde_json::to_string(&edge_target).unwrap_or_default();
        spawn(async move {
            let eval = document::eval(&format!(
                r#"return await new Promise(resolve => {{
                const element=document.getElementById({target});
                if(!element){{resolve(false);return;}}
                const observer=new IntersectionObserver(entries=>{{
                    if(entries.some(entry=>entry.isIntersecting)){{observer.disconnect();resolve(true);}}
                }},{{root:element.parentElement,rootMargin:'150px'}});
                observer.observe(element);
            }})"#
            ));
            if matches!(eval.await,Ok(v) if v==true) {
                load_older.call(())
            }
        });
    };
    let jump_id = id.clone();
    let empty = rows.read().is_empty();
    rsx! {
        div{class:"cardViewport",
        div{class:"sessionChat",id:id.clone(),onmounted:observe,onscroll:scroll,
            if pending||running{crate::ui::ResponseStatus{pending,since}}
            for group in crate::ui::groups(rows(),false).into_iter().rev(){
                crate::ui::ChatGroup{key:"{group[0].pos}",rows:group,path:chat.path.clone(),chats:chats.clone(),onopen}
            }
            if loading(){div{class:"sessionPageStatus",role:"status","Đang đọc lịch sử…"}}
            if let Some(error)=load_error.read().as_ref(){div{class:"sessionPageStatus error",role:"alert","{error}"}}
            if empty&&!loading(){div{class:"sessionChatEmpty","Chưa có tin nhắn hiển thị"}}
            if !empty&&older()&&!loading(){div{key:"edge-{first}",id:edge_id,class:"sessionPageEdge",onmounted:observe_edge}}
            if !empty&&!older(){div{class:"sessionPageStatus","Đầu phiên"}}
        }
        if away(){button{class:"icon jump",aria_label:"Xuống cuối chat",onclick:move|_|{
            let _=document::eval(&format!("document.getElementById('{}')?.scrollTo({{top:0,behavior:matchMedia('(prefers-reduced-motion: reduce)').matches?'instant':'smooth'}})",jump_id));
        },Icon{name:"down"}}}
        }
    }
}

#[component]
fn DesktopSessionCard(
    session: Session,
    since: i64,
    pending: bool,
    compact: bool,
    onopen: EventHandler<String>,
) -> Element {
    let status = if pending {
        "Cần phản hồi"
    } else if session.running {
        "Đang chạy"
    } else {
        "Đã dừng"
    };
    let chat = session.path.clone().map(|path| history::Chat {
        id: session.id.clone(),
        name: session.name.clone(),
        path,
        updated: session.updated,
    });
    let open_id = session.id.clone();
    rsx! {
        article{class:"accountSession desktopSessionCard",
            div{class:"desktopSessionHead",
                span{class:"sessionKind","{session.kind}"}
                button{class:"sessionOpen",onclick:move |_|onopen.call(open_id.clone()),strong{title:"{session.name} · {session.id}","{session.name}"}}
                small{class:"sessionWhen",if pending{span{class:"pendingDot",title:"Cần phản hồi",aria_label:"Cần phản hồi"}}else if session.running{crate::ui::Elapsed{since} i{class:"liveDot",title:"Đang chạy",aria_label:"Đang chạy"}} "{status} · " {crate::ui::timestamp(&date(session.updated))}}
            }
            if !session.model.is_empty(){div{class:"sessionModel","{session.model}"}}
            if !compact{
                if let Some(chat)=chat{SessionCardBody{chat,since,revision:session.updated,onopen,running:session.running,pending}}
                else{div{class:"sessionChatEmpty","Không tìm thấy lịch sử của phiên này"}}
            }
        }
    }
}

#[component]
fn AccountCard(account: Account, now: i64, onselect: EventHandler<(String, String)>) -> Element {
    let a = account;
    let (preview, scroll) = use_log_pages(&a.preview, 16);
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
        div{class:"accountCardTop",div{strong{"{a.name}"}small{class:"accountWorkspace",if !a.workspace.is_empty(){"{a.workspace}"}else{"Chưa rõ workspace"} if !a.plan.is_empty(){" · {a.plan}"}}}}
        span{class:if auth==Some(false)&&!recent_error{"accountHealth good"}else{"accountHealth attention"},span{class:"accountHealthDot"}"{label}"}
        div{class:"accountQuotaGrid",for(i,label)in ["5 giờ","Tuần"].iter().enumerate(){
            {let value=a.quota[i].filter(|_|a.reset[i].is_none_or(|t|t>now));
             let total=value.unwrap_or(0.).clamp(0.,100.);
             let usable=if i==0 {a.quota[1].filter(|_|a.reset[1].is_none_or(|t|t>now)).map_or(total,|w|total.min((7.*w).max(0.)))}else{total};
             let locked=total-usable;
             let tip=if locked>0.{format!("Dùng được {usable:.1}% · Giới hạn bởi tuần {locked:.1}%")}else{String::new()};rsx!{div{div{span{"{label}"}strong{if let Some(v)=value{"{v:.0}%"}else{"—"}}}div{class:"accountQuotaTrack",title:"{tip}",aria_label:"{tip}",span{style:"width:{usable}%"} if locked>0.{span{class:"weekLocked",style:"width:{locked}%"}}}small{"Đặt lại: {left(a.reset[i],now)}"}}}}
        }}
        if !preview.is_empty(){div{class:"accountPreview",onscroll:move|e|scroll.call(e),for log in preview.iter(){
            div{key:"{log.rowid}",title:"{log.time} · {log.detail}",time{{log.time.split_once('·').map_or(log.time.as_str(),|v|v.1.trim()).to_string()}} span{"{log.chat}"} b{class:if log.ok{"good"}else{"attention"},"{log.code}"}}
        }}}
        div{class:"accountCardFoot",if let Some(v)=speed{span{"{v:.1} token/s"}}else{span{"Chưa có tốc độ gần đây"}}button{class:"requestAction",aria_label:"Xem yêu cầu của {a.name}",onclick:move|_|onselect.call((selected_id.clone(),selected_name.clone())),"Xem yêu cầu" Icon{name:"forward"}}}
    }}
}
#[component]
fn PagedRequests(logs: Vec<Log>, filter: String, onchat: EventHandler<String>) -> Element {
    let (logs, scroll) = use_log_pages(&logs, 100);
    rsx! {p {class:"accountHint","Lịch sử yêu cầu"} div{class:"logViewport",onscroll:move|e|scroll.call(e),RequestList{logs,filter,onchat}}}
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

pub fn mobile_page(id: &str, t: i64, k: i64) -> Res<serde_json::Value> {
    if id.is_empty() || id.len() > 256 {
        return Err("Mã tài khoản không hợp lệ".into());
    }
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
    let info = overview(days, tab, true)?;
    Ok(serde_json::json!({
        "now": chrono::Utc::now().timestamp(), "revision": revision,
        "sessions":info.sessions, "days":info.days, "models":info.models,
        "requests":info.logs, "warnings":info.warnings
    }))
}

// Persist filter identity across reordering without storing account names.
fn facet_id(s: &str) -> usize {
    (s.bytes()
        .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619)) as usize)
        .max(1)
}
fn accepts(a: &Account, f: [usize; 5], now: i64) -> bool {
    let stale = a.reset.iter().flatten().any(|t| *t <= now);
    let auth = a.auth.filter(|_| a.auth_until.is_some_and(|t| t > now));
    (f[0] == 0 || f[0] == facet_id(&a.id))
        && (f[1] == 0 || f[1] == facet_id(&a.workspace))
        && (f[2] == 0 || f[2] == facet_id(&a.plan))
        && (match f[3] {
            1 => auth == Some(false),
            2 => auth == Some(true),
            3 => auth.is_none(),
            _ => true,
        })
        && match f[4] {
            1 => !stale && a.quota.iter().all(|v| v.is_some_and(|n| n > 0.)),
            2 | 3 => !stale && a.quota[f[4] - 2].is_some_and(|n| n <= 0.),
            4 => !stale && a.quota.contains(&None),
            5 => stale,
            6 => !stale && matches!(a.quota,[Some(h),Some(w)] if h>7.*w),
            _ => true,
        }
}
fn facet_options(rows: &[Account]) -> Vec<(&'static str, Vec<(usize, String)>)> {
    let values = |i| {
        let mut v: Vec<_> = rows
            .iter()
            .map(|a| match i {
                0 => (facet_id(&a.id), format!("{} · {}", a.name, a.workspace)),
                1 => (facet_id(&a.workspace), a.workspace.clone()),
                _ => (facet_id(&a.plan), a.plan.clone()),
            })
            .collect();
        v.sort_by(|a, b| a.1.cmp(&b.1));
        v.dedup();
        for (_, s) in &mut v {
            if s.is_empty() {
                *s = "Chưa rõ".into()
            }
        }
        v
    };
    let list = |v: &[&str]| {
        v.iter()
            .enumerate()
            .map(|(i, s)| (i + 1, s.to_string()))
            .collect()
    };
    vec![
        ("Tài khoản", values(0)),
        ("Workspace", values(1)),
        ("Gói", values(2)),
        (
            "Xác thực",
            list(&["Đã đăng nhập", "Lỗi xác thực", "Chưa rõ"]),
        ),
        (
            "Hạn mức",
            list(&[
                "Còn cả 5h và tuần",
                "Hết 5h",
                "Hết tuần",
                "Chưa rõ hạn mức",
                "Dữ liệu cũ",
                "Bị giới hạn bởi tuần",
            ]),
        ),
    ]
}

#[cfg(test)]
mod session_sort_tests {
    use super::{Session, sort_sessions};
    use std::{collections::HashMap, path::PathBuf};

    fn session(id: &str, name: &str, running: bool, updated: i64) -> Session {
        Session {
            id: id.into(),
            name: name.into(),
            kind: "CLI".into(),
            model: String::new(),
            running,
            messages: vec![],
            path: Some(PathBuf::new()),
            updated,
        }
    }

    #[test]
    fn running_cli_precedes_newer_idle_session() {
        let mut rows = vec![
            session("idle", "Idle", false, 200),
            session("cli", "CLI", true, 100),
        ];
        let active = HashMap::from([("cli".into(), 90)]);
        sort_sessions(&mut rows, &active, false, false);
        assert_eq!(rows[0].id, "cli");
    }
}
