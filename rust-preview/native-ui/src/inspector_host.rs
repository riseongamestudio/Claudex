//! Read-only, exact-session worker, automation and API-request inspector.
//! The caller retains the existing local/PeerLink authentication boundary.
use super::*;
use rusqlite::params;
use serde_json::json;
#[path = "claude_inspector.rs"]
mod claude_inspector;
#[path = "claude_tasks.rs"]
mod claude_tasks;

const WORKERS: &str = "SELECT t.id,coalesce(nullif(t.agent_nickname,''),nullif(t.name,''),nullif(substr(t.title,1,160),''),'Worker'),t.rollout_path,t.updated_at,coalesce(t.thread_source,''),coalesce(t.source,''),coalesce((SELECT e.status FROM thread_spawn_edges e WHERE e.parent_thread_id=?1 AND e.child_thread_id=t.id LIMIT 1),'') FROM threads t WHERE t.archived=0 AND t.id<>?1 AND coalesce(t.thread_source,'') NOT IN ('guardian_review','realtime_voice','voice_chat') AND (t.thread_source IN ('subagent','exec','cli') OR t.source IN ('exec','cli')) AND (t.attached_thread_parent_id=?1 OR EXISTS(SELECT 1 FROM thread_spawn_edges e WHERE e.parent_thread_id=?1 AND e.child_thread_id=t.id)) AND (?2=0 OR (t.updated_at,t.id)<(?3,?4)) ORDER BY t.updated_at DESC,t.id DESC LIMIT ?5";
const SCHEDULES: &str = "SELECT id,name,status,next_run_at,last_run_at FROM automations WHERE target_thread_id=?1 AND (?2=0 OR (coalesce(next_run_at,9223372036854775807),id)>(?3,?4)) ORDER BY coalesce(next_run_at,9223372036854775807),id LIMIT ?5";
const REQUESTS: &str = "SELECT d.timestamp,r.id,coalesce(nullif(r.model_id,''),nullif(r.requested_model,''),'Model chưa rõ'),coalesce(r.http_status,0),r.success,coalesce(r.error_category,''),r.latency_ms,coalesce(nullif(r.email,''),CASE WHEN json_valid(d.data_json) THEN coalesce(nullif(json_extract(d.data_json,'$.accountEmail'),''),nullif(json_extract(d.data_json,'$.accountDisplayName'),'')) END,''),coalesce(r.account_id,'') FROM request_display_summaries d JOIN request_logs r ON r.id=d.log_id WHERE d.client_thread_id=?1 AND (?2=0 OR (d.timestamp,r.id)<(?3,?4)) ORDER BY d.timestamp DESC,r.id DESC LIMIT ?5";

struct Args<'a> {
    thread: &'a str,
    section: &'static str,
    limit: usize,
    cursor: bool,
    stamp: i64,
    id: String,
    /// Against the section's own order.
    reverse: bool,
    /// Only what failed, or only what is switched on.
    only: bool,
}

/// The section's query, narrowed and turned as asked. Everything here is
/// fixed text; nothing of the request goes into it.
fn shaped(sql: &str, narrow: &str, args: &Args<'_>) -> String {
    let mut sql = sql.to_owned();
    if args.only {
        sql = sql.replacen(" ORDER BY", &format!(" AND {narrow} ORDER BY"), 1);
    }
    if args.reverse {
        sql = if sql.contains(")<(") {
            sql.replacen(")<(", ")>(", 1).replace(" DESC", " ASC")
        } else {
            sql.replacen(")>(", ")<(", 1)
                .replacen("807),id LIMIT", "807) DESC,id DESC LIMIT", 1)
        };
    }
    sql
}

fn args(body: &Value) -> Result<Args<'_>, &'static str> {
    let thread = body["thread"]
        .as_str()
        .filter(|id| uuid(id))
        .ok_or("Phiên không hợp lệ")?;
    let section = match body["section"].as_str() {
        Some("workers") => "workers",
        Some("schedules") => "schedules",
        Some("requests") => "requests",
        Some("tasks") => "tasks",
        _ => return Err("Mục kiểm tra không hợp lệ"),
    };
    let limit = match body.get("limit") {
        None => 40,
        Some(value) => value
            .as_u64()
            .filter(|n| (1..=100).contains(n))
            .ok_or("Cỡ trang không hợp lệ")? as usize,
    };
    let mut result = Args {
        thread,
        section,
        limit,
        cursor: false,
        stamp: 0,
        id: String::new(),
        reverse: body["reverse"] == true,
        only: body["only"] == true,
    };
    if let Some(cursor) = body.get("cursor").filter(|value| !value.is_null()) {
        result.stamp = cursor["stamp"]
            .as_i64()
            .ok_or("Thời gian trang không hợp lệ")?;
        result.id = cursor["id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
            .ok_or("Vị trí trang không hợp lệ")?
            .to_owned();
        if section == "workers" && !uuid(&result.id) {
            return Err("Mã worker không hợp lệ");
        }
        if section == "requests" && result.id.parse::<i64>().ok().is_none_or(|id| id < 0) {
            return Err("Mã yêu cầu không hợp lệ");
        }
        result.cursor = true;
    }
    Ok(result)
}

fn text(value: &str, maximum: usize) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|ch| !ch.is_control())
        .take(maximum)
        .collect()
}

fn millis(stamp: i64) -> i64 {
    if stamp.unsigned_abs() <= 10_000_000_000 {
        stamp.saturating_mul(1000)
    } else {
        stamp
    }
}

fn date(stamp: Option<i64>) -> String {
    stamp
        .and_then(|stamp| chrono::DateTime::from_timestamp_millis(millis(stamp)))
        .map(|date| {
            use chrono::Datelike;
            let date = date.with_timezone(&chrono::Local);
            // The year only matters once it is not this one.
            let shape = if date.year() == chrono::Local::now().year() {
                "%H:%M:%S · %d/%m"
            } else {
                "%H:%M:%S · %d/%m/%Y"
            };
            date.format(shape).to_string()
        })
        .unwrap_or_else(|| "Chưa có thời gian".into())
}

fn readonly(path: &Path) -> Result<Connection, &'static str> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "Chưa đọc được nguồn dữ liệu")?;
    db.busy_timeout(std::time::Duration::from_millis(180))
        .map_err(|_| "Nguồn dữ liệu đang bận")?;
    Ok(db)
}

fn finish(args: &Args<'_>, mut rows: Vec<Value>, next: Option<(i64, String)>, more: bool) -> Value {
    rows.truncate(args.limit);
    json!({"thread":args.thread,"section":args.section,"rows":rows,"more":more,"next_cursor":if more { next.map(|(stamp,id)|json!({"stamp":stamp,"id":id})) } else { None }})
}

fn task(source: &str) -> String {
    serde_json::from_str::<Value>(source)
        .ok()
        .and_then(|value| {
            value
                .pointer("/subagent/thread_spawn/agent_path")?
                .as_str()?
                .strip_prefix("/root/")?
                .rsplit('/')
                .next()
                .filter(|name| {
                    !name.is_empty()
                        && name
                            .chars()
                            .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-'))
                })
                .map(|name| name.chars().take(64).collect::<String>().replace('_', " "))
        })
        .unwrap_or_default()
}

fn workers(db: &Connection, root: &Path, args: &Args<'_>) -> Result<Value, &'static str> {
    let mut query = db
        .prepare(&shaped(WORKERS, "1", args))
        .map_err(|_| "Chưa đọc được liên kết worker")?;
    let raw = query
        .query_map(
            params![
                args.thread,
                args.cursor,
                args.stamp,
                args.id,
                (args.limit + 1) as i64
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                ))
            },
        )
        .map_err(|_| "Chưa truy vấn được worker")?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "Chưa đọc được trang worker")?;
    let more = raw.len() > args.limit;
    let first = oldest_engine();
    let failures = failure::Snapshot::open(&home());
    let mut rows = Vec::new();
    let mut next = None;
    for (id, name, path, updated, origin, source, edge) in raw.into_iter().take(args.limit) {
        if !uuid(&id) {
            return Err("Không xác minh được mã worker");
        }
        next = Some((updated, id.clone()));
        let Some(path) = validated_catalog_path(root, &id, &path) else {
            continue;
        };
        let (running, since, failure, compacting, ended) =
            session_lifecycle(&id, &path, &failures, first);
        let updated = last_active(updated, ended);
        let active = running == Some(true);
        let kind = if matches!(source.as_str(), "exec" | "cli")
            || matches!(origin.as_str(), "exec" | "cli")
        {
            "CLI"
        } else {
            "Agent"
        };
        let task = task(&source);
        let title = text(&name, 160);
        let title = if title.is_empty() {
            kind.to_owned()
        } else {
            title
        };
        let subtitle = if task.is_empty() {
            kind.to_owned()
        } else {
            format!("{kind} · {task}")
        };
        let failed = !active
            && (!failure.is_empty() || matches!(edge.as_str(), "errored" | "failed" | "error"));
        let status = if compacting {
            "Đang nén"
        } else if active {
            "Đang chạy"
        } else if failed {
            "Thất bại"
        } else if running.is_some() {
            "Đã dừng"
        } else {
            "Chưa rõ trạng thái"
        };
        let meta = format!("{status} · {}", date(Some(updated)));
        rows.push(json!({"chat":true,"id":id,"parent":args.thread,"title":title,"subtitle":subtitle,"meta":meta,"name":title,"kind":kind,"task":task,"updated":millis(updated),"since":since.map(millis),"active":active,"running":running,"failed":failed,"note":meta,"status_source":"rollout_lifecycle"}));
    }
    Ok(finish(args, rows, next, more))
}

fn schedules(db: &Connection, args: &Args<'_>) -> Result<Value, &'static str> {
    let mut query = db
        .prepare(&shaped(SCHEDULES, "lower(status)='active'", args))
        .map_err(|_| "Chưa đọc được lịch của phiên")?;
    let raw = query
        .query_map(
            params![
                args.thread,
                args.cursor,
                args.stamp,
                args.id,
                (args.limit + 1) as i64
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                ))
            },
        )
        .map_err(|_| "Chưa truy vấn được lịch")?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "Chưa đọc được trang lịch")?;
    let more = raw.len() > args.limit;
    let mut rows = Vec::new();
    let mut next = None;
    for (id, name, status, at, last) in raw.into_iter().take(args.limit) {
        next = Some((at.unwrap_or(i64::MAX), id.clone()));
        let title = text(&name, 160);
        let title = if title.is_empty() {
            "Lịch hẹn".into()
        } else {
            title
        };
        let subtitle = match status.to_ascii_lowercase().as_str() {
            "active" => "Đang bật".into(),
            "paused" => "Tạm dừng".into(),
            "disabled" => "Đã tắt".into(),
            _ => text(&status, 64),
        };
        let meta = format!("Lần tới: {}", date(at));
        rows.push(json!({"id":id,"title":title,"subtitle":subtitle,"meta":meta,"name":title,"status":text(&status,64),"next_run_at":at.map(millis),"last_run_at":last.map(millis),"active":status.eq_ignore_ascii_case("active"),"failed":false,"note":meta}));
    }
    Ok(finish(args, rows, next, more))
}

/// The log keeps the account's id, and its address only in older versions.
/// The registry beside it knows whose id that is.
fn account_name(registry: Option<&Connection>, id: &str) -> Option<String> {
    registry?
        .query_row(
            "SELECT coalesce(nullif(email,''),nullif(name,'')) FROM summaries WHERE account_id=?1 LIMIT 1",
            [id],
            |row| row.get::<_, Option<String>>(0),
        )
        .ok()?
}

fn requests(
    db: &Connection,
    registry: Option<&Connection>,
    args: &Args<'_>,
) -> Result<Value, &'static str> {
    let cursor_id = args.id.parse::<i64>().unwrap_or(0);
    let mut query = db
        .prepare(&shaped(
            REQUESTS,
            "NOT (r.success=1 AND coalesce(r.http_status,0) BETWEEN 200 AND 299 AND coalesce(r.error_category,'')='')",
            args,
        ))
        .map_err(|_| "Chưa đọc được nhật ký yêu cầu của phiên")?;
    let raw = query
        .query_map(
            params![
                args.thread,
                args.cursor,
                args.stamp,
                cursor_id,
                (args.limit + 1) as i64
            ],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, bool>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                ))
            },
        )
        .map_err(|_| "Chưa truy vấn được yêu cầu")?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "Chưa đọc được trang yêu cầu")?;
    let more = raw.len() > args.limit;
    let mut rows = Vec::new();
    let mut next = None;
    let mut names = std::collections::HashMap::new();
    for (stamp, id, model, code, success, error, latency, mut account, account_id) in
        raw.into_iter().take(args.limit)
    {
        next = Some((stamp, id.to_string()));
        if account.is_empty() {
            account = names
                .entry(account_id)
                .or_insert_with_key(|id| account_name(registry, id))
                .clone()
                .unwrap_or_else(|| "Chưa rõ tài khoản".into());
        }
        let model = text(&model, 120);
        let category = error
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
            .take(80)
            .collect::<String>();
        // A request that worked needs no code; one that failed says so.
        let label = crate::display::model_label(&model);
        let title = match code {
            200..=299 => label,
            0 => format!("{label} · Không có phản hồi"),
            code => format!("{label} · Lỗi {code}"),
        };
        let subtitle = text(&account, 180);
        let meta = format!(
            "{}{}{}",
            date(Some(stamp)),
            latency
                .filter(|ms| *ms > 0)
                .map(|ms| format!(" · {}", crate::display::latency(ms)))
                .unwrap_or_default(),
            if category.is_empty() {
                String::new()
            } else {
                format!(" · {}", crate::display::request_error(&category))
            }
        );
        let failed = !success || !(200..300).contains(&code) || !error.is_empty();
        rows.push(json!({"id":id.to_string(),"title":title,"subtitle":subtitle,"meta":text(&meta,240),"stamp":stamp,"rowid":id,"model":model,"code":code,"success":!failed,"account":subtitle,"error_category":category,"latency_ms":latency.filter(|ms|*ms>=0),"active":false,"failed":failed,"name":title,"note":text(&meta,240)}));
    }
    Ok(finish(args, rows, next, more))
}

/// A source file that was never created holds nothing to list. That is an
/// empty page, unlike a file that exists and cannot be read.
/// The chats with something at work behind them: Claude's by what they keep,
/// Codex's by the agents they started among the ones `working`. The commands
/// of a Codex chat are not in here.
pub(crate) fn at_work(working: &[String]) -> std::collections::HashSet<String> {
    let mut found: std::collections::HashSet<_> = claude::turns()
        .into_keys()
        .filter(|id| claude_inspector::at_work(id))
        .collect();
    if working.is_empty() {
        return found;
    }
    let Ok(db) = readonly(&home().join("state_5.sqlite")) else {
        return found;
    };
    const PARENTS: &str = "SELECT parent_thread_id FROM thread_spawn_edges WHERE child_thread_id=?1 UNION SELECT attached_thread_parent_id FROM threads WHERE id=?1 AND attached_thread_parent_id IS NOT NULL";
    if let Ok(mut query) = db.prepare(PARENTS) {
        for id in working {
            let parents = query.query_map([id], |row| row.get::<_, String>(0));
            found.extend(parents.into_iter().flatten().flatten());
        }
    }
    found
}

fn source(
    path: &Path,
    args: &Args<'_>,
    read: impl FnOnce(&Connection) -> Result<Value, &'static str>,
) -> Result<Value, &'static str> {
    if matches!(path.try_exists(), Ok(false)) {
        return Ok(finish(args, Vec::new(), None, false));
    }
    read(&readonly(path)?)
}

/// Existing authenticated host routes action=session_inspector here. Caller
/// paths, SQL, account keys and schedule prompts are never accepted/exported.
pub fn page(body: &serde_json::Value) -> serde_json::Value {
    let result = (|| -> Result<Value, &'static str> {
        let args = args(body)?;
        if let Some(row) = claude::find(args.thread) {
            return claude_inspector::page(&row, &args);
        }
        let home = home();
        catalog_source(args.thread).ok_or("Phiên không còn khả dụng")?;
        match args.section {
            "workers" => workers(
                &readonly(&home.join("state_5.sqlite"))?,
                &home
                    .join("sessions")
                    .canonicalize()
                    .map_err(|_| "Chưa đọc được thư mục phiên")?,
                &args,
            ),
            "schedules" => source(&home.join("sqlite/codex-dev.db"), &args, |db| {
                schedules(db, &args)
            }),
            "requests" => {
                let tools = home
                    .parent()
                    .ok_or("Chưa có thư mục nhật ký")?
                    .join(".cockpit_tools");
                let registry = readonly(&tools.join("codex_accounts.sqlite")).ok();
                source(&tools.join("codex_local_access_logs.sqlite"), &args, |db| {
                    requests(db, registry.as_ref(), &args)
                })
            }
            // Only the running Codex knows; whoever can ask it answers.
            _ => Err("Chưa hỏi được Codex"),
        }
    })();
    result.unwrap_or_else(|error|json!({"thread":body["thread"].as_str().filter(|id|uuid(id)),"section":body["section"].as_str().filter(|section|matches!(*section,"workers"|"schedules"|"requests"|"tasks")),"rows":[],"more":false,"next_cursor":null,"error":error}))
}

#[cfg(test)]
mod tests {
    use super::*;
    const PARENT: &str = "00000000-0000-4000-8000-000000000001";
    const OTHER: &str = "00000000-0000-4000-8000-000000000002";
    const AGENT: &str = "00000000-0000-4000-8000-000000000003";
    const CLI: &str = "00000000-0000-4000-8000-000000000004";

    fn request(section: &str, limit: usize) -> Value {
        json!({"thread":PARENT,"section":section,"limit":limit})
    }

    fn fixture() -> PathBuf {
        static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::current_dir()
            .unwrap()
            .join("target/review343")
            .join(format!(
                "inspector-fixture-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&path).unwrap();
        path.canonicalize().unwrap()
    }

    #[test]
    fn a_missing_source_is_empty_but_a_broken_one_is_an_error() {
        let dir = fixture();
        let body = request("schedules", 40);
        let args = args(&body).unwrap();
        let empty = source(&dir.join("absent.db"), &args, |_| Err("read")).unwrap();
        assert_eq!(empty["rows"], json!([]));
        assert!(empty.get("error").is_none());
        let broken = dir.join("broken.db");
        std::fs::write(&broken, b"not a database, only some text").unwrap();
        assert!(source(&broken, &args, |db| schedules(db, &args)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn inspector_requires_exact_session_and_bounded_typed_pagination() {
        for body in [
            json!({"thread":"../private","section":"workers"}),
            json!({"thread":PARENT,"section":"all"}),
            json!({"thread":PARENT,"section":"workers","limit":0}),
            json!({"thread":PARENT,"section":"workers","limit":101}),
            json!({"thread":PARENT,"section":"requests","cursor":{"stamp":1,"id":"1 OR 1=1"}}),
        ] {
            assert!(args(&body).is_err());
        }
        assert!(page(&json!({"thread":"../private","section":"requests"}))["error"].is_string());
        assert_eq!(args(&request("workers", 40)).unwrap().limit, 40);
    }

    #[test]
    fn inspector_worker_edges_include_linked_cli_and_exclude_global_or_foreign_rows() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT PRIMARY KEY,agent_nickname TEXT,name TEXT,title TEXT,rollout_path TEXT,updated_at INTEGER,thread_source TEXT,source TEXT,archived INTEGER,attached_thread_parent_id TEXT);CREATE TABLE thread_spawn_edges(parent_thread_id TEXT,child_thread_id TEXT,status TEXT);").unwrap();
        let root = fixture();
        let agent = root.join(format!("rollout-{AGENT}.jsonl"));
        let cli = root.join(format!("rollout-{CLI}.jsonl"));
        for path in [&agent, &cli] {
            std::fs::write(
                path,
                b"{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\"}}\n",
            )
            .unwrap();
        }
        for (id, path, origin, source, parent, stamp) in [
            (AGENT, &agent, "subagent", "{}", "", 20),
            (CLI, &cli, "cli", "exec", PARENT, 10),
            (OTHER, &agent, "subagent", "{}", "", 30),
        ] {
            db.execute(
                "INSERT INTO threads VALUES(?1,'Orchid','name','title',?2,?3,?4,?5,0,?6)",
                params![id, path.to_str().unwrap(), stamp, origin, source, parent],
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO thread_spawn_edges VALUES(?1,?2,'completed')",
            params![PARENT, AGENT],
        )
        .unwrap();
        db.execute(
            "INSERT INTO thread_spawn_edges VALUES(?1,?2,'running')",
            params![OTHER, OTHER],
        )
        .unwrap();
        let body = request("workers", 1);
        let first = workers(&db, &root, &args(&body).unwrap()).unwrap();
        assert_eq!(first["rows"][0]["id"], AGENT);
        assert_eq!(first["rows"][0]["kind"], "Agent");
        assert_eq!(first["more"], true);
        let mut next = body;
        next["cursor"] = first["next_cursor"].clone();
        let second = workers(&db, &root, &args(&next).unwrap()).unwrap();
        assert_eq!(second["rows"][0]["id"], CLI);
        assert_eq!(second["rows"][0]["kind"], "CLI");
        assert_eq!(second["more"], false);
        assert!(second["rows"][0].get("source").is_none());
        for path in [agent, cli] {
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn inspector_schedules_are_parent_scoped_and_page_null_run_times_last() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE automations(id TEXT,name TEXT,status TEXT,next_run_at INTEGER,last_run_at INTEGER,target_thread_id TEXT,prompt TEXT);").unwrap();
        for (id, at, parent) in [
            ("a", Some(1700000000000i64), PARENT),
            ("b", Some(1700000000000), PARENT),
            ("c", None, PARENT),
            ("foreign", Some(1), OTHER),
        ] {
            db.execute("INSERT INTO automations VALUES(?1,'Daily\ncheck','ACTIVE',?2,NULL,?3,'SECRET_PROMPT')",params![id,at,parent]).unwrap();
        }
        let mut body = request("schedules", 1);
        for expected in ["a", "b", "c"] {
            let result = schedules(&db, &args(&body).unwrap()).unwrap();
            assert_eq!(result["rows"][0]["id"], expected);
            assert!(!result.to_string().contains("SECRET_PROMPT"));
            assert_eq!(result["rows"][0]["title"], "Daily check");
            body["cursor"] = result["next_cursor"].clone();
            assert_eq!(result["more"], expected != "c");
        }
        let mut body = request("schedules", 1);
        body["reverse"] = true.into();
        for expected in ["c", "b", "a"] {
            let result = schedules(&db, &args(&body).unwrap()).unwrap();
            assert_eq!(result["rows"][0]["id"], expected);
            body["cursor"] = result["next_cursor"].clone();
        }
        db.execute("UPDATE automations SET status='PAUSED' WHERE id<>'b'", [])
            .unwrap();
        let mut body = request("schedules", 9);
        body["only"] = true.into();
        let result = schedules(&db, &args(&body).unwrap()).unwrap();
        assert_eq!(result["rows"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn inspector_request_pages_keep_exact_thread_and_exclude_credentials_and_raw_errors() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE request_logs(id INTEGER PRIMARY KEY,model_id TEXT,requested_model TEXT,http_status INTEGER,success INTEGER,error_category TEXT,latency_ms INTEGER,email TEXT,api_key_id TEXT,error_message TEXT,account_id TEXT);CREATE TABLE request_display_summaries(log_id INTEGER,timestamp INTEGER,client_thread_id TEXT,data_json TEXT);").unwrap();
        for (id, parent, code) in [(1, PARENT, 200), (2, PARENT, 429), (3, OTHER, 200)] {
            db.execute("INSERT INTO request_logs VALUES(?1,'gpt-test',NULL,?2,?3,'',12,?4,'SECRET_API_KEY','SECRET_ERROR_BODY',?5)",params![id,code,code==200,if id==1 {"public@example.com"} else {""},format!("account-{id}")]).unwrap();
            db.execute("INSERT INTO request_display_summaries VALUES(?1,1700000000000,?2,'{\"token\":\"SECRET_TOKEN\"}')",params![id,parent]).unwrap();
        }
        let registry = Connection::open_in_memory().unwrap();
        registry.execute_batch("CREATE TABLE summaries(account_id TEXT,email TEXT,name TEXT,payload TEXT);INSERT INTO summaries VALUES('account-2','second@example.com','','SECRET_PAYLOAD');").unwrap();
        let mut body = request("requests", 1);
        let nameless = requests(&db, None, &args(&body).unwrap()).unwrap();
        assert_eq!(nameless["rows"][0]["subtitle"], "Chưa rõ tài khoản");
        let first = requests(&db, Some(&registry), &args(&body).unwrap()).unwrap();
        assert_eq!(first["rows"][0]["subtitle"], "second@example.com");
        assert_eq!(first["rows"][0]["id"], "2");
        assert_eq!(first["rows"][0]["failed"], true);
        assert!(!first.to_string().contains("SECRET"));
        body["cursor"] = first["next_cursor"].clone();
        let second = requests(&db, Some(&registry), &args(&body).unwrap()).unwrap();
        assert_eq!(second["rows"][0]["subtitle"], "public@example.com");
        assert_eq!(first["rows"][0]["title"], "GPT Test · Lỗi 429");
        assert_eq!(second["rows"][0]["title"], "GPT Test");
        assert_eq!(second["rows"][0]["id"], "1");
        assert_eq!(second["rows"][0]["failed"], false);
        assert_eq!(second["more"], false);
        let mut body = request("requests", 1);
        body["reverse"] = true.into();
        for expected in ["1", "2"] {
            let page = requests(&db, None, &args(&body).unwrap()).unwrap();
            assert_eq!(page["rows"][0]["id"], expected);
            body["cursor"] = page["next_cursor"].clone();
        }
        let mut body = request("requests", 9);
        body["only"] = true.into();
        let page = requests(&db, None, &args(&body).unwrap()).unwrap();
        assert_eq!(page["rows"].as_array().unwrap().len(), 1);
        assert_eq!(page["rows"][0]["id"], "2");
        for key in ["title", "subtitle", "meta"] {
            assert!(second["rows"][0][key].is_string());
        }
    }

    #[test]
    fn inspector_readonly_connection_cannot_mutate_the_source() {
        let root = fixture();
        let path = root.join("source.sqlite");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE guard(value INTEGER);INSERT INTO guard VALUES(7);")
            .unwrap();
        drop(db);
        let read = readonly(&path).unwrap();
        assert!(read.execute("INSERT INTO guard VALUES(8)", []).is_err());
        assert_eq!(
            read.query_row("SELECT count(*) FROM guard", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            1
        );
        drop(read);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
