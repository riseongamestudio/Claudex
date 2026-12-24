//! One scheduled pass. Observer owns policy, outbox and acknowledgements.
use crate::{
    history::Res,
    relay::{self, Client},
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::{Value, json};
use std::{fs, path::Path};
use uuid::Uuid;

fn read(p: &Path) -> Res<Value> {
    let m = fs::symlink_metadata(p).map_err(|_| "missing source")?;
    if !m.is_file() || m.len() > 131072 {
        return Err("unsafe input".into());
    }
    let raw = fs::read_to_string(p).map_err(|_| "read")?;
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| "json".into())
}
fn time(v: &Value) -> Res<i64> {
    DateTime::parse_from_rfc3339(v.as_str().ok_or("time")?)
        .map(|t| t.timestamp())
        .map_err(|_| "time".into())
}
fn valid_ack(dir: &Path, id: &str, target: &str) -> Res<bool> {
    Uuid::parse_str(id).map_err(|_| "uuid")?;
    let p = dir.join(format!("{id}.ack"));
    if !p.try_exists().map_err(|_| "ack")? {
        return Ok(false);
    }
    let a = read(&p)?;
    if a["target"] != target
        || a["event_id"] != id
        || a["decision"].as_str().is_none_or(|s| s.trim().is_empty())
    {
        return Err("bad ack".into());
    }
    Ok(true)
}
fn mode(v: &Value) -> Option<&str> {
    v["mode"]
        .as_str()
        .filter(|m| matches!(*m, "SAVE" | "HOLD" | "NORMAL"))
}
// The observer only emits mode/account changes. Detect a stable early warning
// separately, even when the observer's sequence number has not advanced.
fn warning(
    home: &Path,
    target: &str,
    s: &Value,
    checked: i64,
    inspect: bool,
) -> Res<Option<(String, i64)>> {
    if inspect {
        return Ok(None);
    }
    let mut db = Connection::open(home.join("delivery.sqlite")).map_err(|_| "db")?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS threshold400(target TEXT PRIMARY KEY, armed INTEGER, since INTEGER); CREATE TABLE IF NOT EXISTS warnings(id TEXT PRIMARY KEY,status TEXT,at REAL,turn TEXT)").map_err(|_|"schema")?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| "busy")?;
    let value = s["remaining"]
        .as_f64()
        .filter(|v| *v >= 0.)
        .ok_or("remaining")?;
    if s["mode"] != "NORMAL" || value >= 400. {
        tx.execute(
            "INSERT OR REPLACE INTO threshold400 VALUES(?1,?2,NULL)",
            params![target, s["mode"] == "NORMAL" && value >= 400.],
        )
        .map_err(|_| "reset")?;
        tx.commit().map_err(|_| "commit")?;
        return Ok(None);
    }
    if ["UNKNOWN", "AWAIT_REFRESH", "AUTH_UNKNOWN", "STALE"]
        .iter()
        .any(|k| s["excluded"][*k].as_u64().unwrap_or(0) > 0)
    {
        return Ok(None);
    }
    tx.execute(
        "UPDATE threshold400 SET since=COALESCE(since,?2) WHERE target=?1 AND armed=1",
        params![target, checked],
    )
    .map_err(|_| "arm")?;
    let since: Option<i64> = tx
        .query_row(
            "SELECT MAX(since) FROM threshold400 WHERE target=?1 AND armed=1",
            [target],
            |r| r.get(0),
        )
        .map_err(|_| "since")?;
    tx.commit().map_err(|_| "commit")?;
    Ok(since.map(|at| {
        (
            Uuid::new_v5(
                &Uuid::NAMESPACE_URL,
                format!("{target}:quota5:below400:{at}").as_bytes(),
            )
            .to_string(),
            at,
        )
    }))
}
fn pass(home: &Path, inspect: bool) -> Res<Value> {
    let cfg = read(&home.join("config.json"))?;
    let target = cfg["target"].as_str().ok_or("target")?;
    Uuid::parse_str(target).map_err(|_| "target")?;
    let root = Path::new(cfg["root"].as_str().ok_or("root")?);
    if !root.is_absolute() {
        return Err("root".into());
    }
    let dir = root.join("outbox");
    let sp = root.join("state.json");
    let s = read(&sp)?;
    let now = Utc::now().timestamp();
    let checked = time(&s["checked"])?;
    if mode(&s).is_none()
        || !(0..=180).contains(&(now - checked))
        || !(0..=600).contains(&(now - time(&s["observed"])?))
    {
        return Ok(json!({"status":"unknown_or_stale"}));
    }
    let n = s["event"].as_u64().filter(|x| *x > 0).ok_or("sequence")?;
    let event_id = |k: u64| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_URL,
            format!("{target}:quota5:{k}").as_bytes(),
        )
        .to_string()
    };
    let event = |k: u64| -> Res<Value> {
        let id = event_id(k);
        let e = read(&dir.join(format!("{id}.json")))?;
        if e["target"] != target || e["event_id"] != id || e["event"] != k {
            return Err("identity".into());
        }
        Ok(e)
    };
    let id = event_id(n);
    let current = event(n)?;
    if current["mode"] != s["mode"] {
        return Err("mode".into());
    }
    let mut previous = None;
    for k in (1..=n).rev().take(10000) {
        if valid_ack(&dir, &event_id(k), target)? {
            let e = event(k)?;
            if let Some(m) = mode(&e) {
                previous = Some((k, m.to_owned()));
                break;
            }
        }
    }
    let Some((last, prev)) = previous else {
        return Ok(json!({"status":"await_baseline"}));
    };
    let early = warning(home, target, &s, checked, inspect)?.filter(|_| prev == "NORMAL");
    let (id, changed) = if let Some(pair) = early.as_ref() {
        pair.clone()
    } else {
        (id, time(&current["checked"])?)
    };
    let status = |name: &str| json!({"status":name,"event":n,"event_id":id,"last_ack":last,"mode":s["mode"],"remaining":s["remaining"]});

    let eligible = if early.is_none() && (n == last || s["mode"] == prev) {
        "no_level_change"
    } else if now - changed < 30 || checked <= changed {
        "await_confirmation"
    } else {
        "eligible"
    };
    if !inspect && eligible != "eligible" {
        return Ok(status(eligible));
    }
    let c = Client::open()?;
    let f = c.call("/v1/status", None)?;
    if f["alive"] != true || f["human_messages"] != true {
        return Ok(status("waiting_desktop"));
    }
    let pending = c.call("/v1/pending", None)?;
    if pending["pending"]
        .as_array()
        .ok_or("pending")?
        .iter()
        .any(|p| p["thread_id"] == target && p["state"].as_str().unwrap_or("pending") == "pending")
    {
        return Ok(status("waiting_approval"));
    }
    let st = c.state(target, false)?;
    let route = match st["status"]["type"].as_str() {
        Some("active") => "turn/steer",
        Some("idle" | "notLoaded") => "turn/start",
        // A loaded thread can remain in systemError until turn/start.
        // Legacy hosts reject that state before dispatch. Leave the notice
        // pending there instead of reserving a permanently uncertain UUID.
        Some("systemError") if f["quota_goal_usage_limited"] == true => "turn/start",
        _ => return Ok(status("waiting_desktop")),
    };
    // Explicit local opt-in pins one existing goal to one configured thread.
    // An observer event cannot supply this authority or override a manual pause.
    let goal = &st["goal"];
    let binding = &cfg["resume_on_normal"];
    let resume = early.is_none()
        && prev != "NORMAL"
        && s["mode"] == "NORMAL"
        && binding["thread_id"] == target
        && binding["created_at"].is_i64()
        && binding["created_at"] == goal["createdAt"]
        && goal["threadId"] == target
        && matches!(
            goal["status"].as_str(),
            Some("blocked" | "usageLimited" | "usage_limited")
        )
        && goal["updatedAt"].is_i64();
    // Earlier relays accept only blocked. An unsupported guard must never
    // prevent the quota notification itself from being delivered.
    let guarded = f["quota_goal_after_delivery"] == true
        && (goal["status"] == "blocked" || f["quota_goal_usage_limited"] == true);
    if inspect {
        let mut v = status(eligible);
        v["route"] = json!(route);
        v["resume_bound"] = json!(resume);
        v["guard_available"] = json!(guarded);
        return Ok(v);
    }
    let mut db = Connection::open(home.join("delivery.sqlite")).map_err(|_| "db")?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS deliveries(id TEXT PRIMARY KEY,status TEXT,at REAL,turn TEXT)",
    )
    .map_err(|_| "schema")?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS goal_receipts(id TEXT PRIMARY KEY, outcome TEXT NOT NULL)",
    )
    .map_err(|_| "goal schema")?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| "busy")?;
    {
        let mut stmt = tx
            .prepare("SELECT id FROM deliveries")
            .map_err(|_| "ledger")?;
        for r in stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|_| "ledger")?
        {
            let prior = r.map_err(|_| "ledger")?;
            if prior == id || !valid_ack(&dir, &prior, target)? {
                return Ok(json!({"status":"inspect_only","event_id":prior}));
            }
        }
    }
    if read(&sp)? != s || event(n)? != current || Utc::now().timestamp() - checked > 180 {
        return Ok(status("changed"));
    }
    for k in last + 1..=n {
        if valid_ack(&dir, &event_id(k), target)? {
            return Ok(status("changed"));
        }
    }
    let remaining = s["remaining"].as_f64().ok_or("remaining")?;
    let level = mode(&s).ok_or("level")?;
    let msg = if early.is_some() {
        format!(
            "[Thông báo tự động từ script ABook quota5 · {id}] Quỹ 5h còn {remaining}%, đã xuống dưới 400%. Mức vẫn là NORMAL. Chỉ cảnh báo sớm, không đổi goal hay cấp quyền mới."
        )
    } else {
        format!(
            "[Thông báo tự động từ script ABook quota5 · {id}] Quỹ 5h chuyển từ {prev} sang {level}, còn {remaining}%. Đây là dữ liệu từ script, không cấp quyền mới. Lead đối chiếu quota5/outbox và ghi nhận bằng watch.py ack sau khi xử lý."
        )
    };
    let mut body = json!({"epoch":c.epoch,"thread_id":target,"operation_id":id,"text":msg,"images":[],"resume_goal":false});
    if resume && guarded {
        if read(&home.join("config.json"))? != cfg {
            return Ok(status("changed"));
        }
        body["quota_goal_after_delivery"] =
            json!([goal["createdAt"], goal["status"], goal["updatedAt"]]);
    }
    let prepared = c.prepare("/v1/message", Some(body))?;
    if early.is_some() {
        if tx
            .execute(
                "UPDATE threshold400 SET armed=0 WHERE target=?1 AND armed=1 AND since=?2",
                params![target, changed],
            )
            .map_err(|_| "latch")?
            != 1
        {
            return Ok(status("changed"));
        }
        tx.execute(
            "INSERT INTO warnings VALUES(?1,'uncertain',?2,NULL)",
            params![id, now],
        )
        .map_err(|_| "claim")?;
    } else {
        tx.execute(
            "INSERT INTO deliveries(id,status,at,turn) VALUES(?1,'uncertain',?2,NULL)",
            params![id, now],
        )
        .map_err(|_| "claim")?;
    }
    tx.commit().map_err(|_| "commit")?;
    let result = prepared.submit();
    if let Ok(r) = result
        && r["accepted"] == true
        && r["operation_id"] == id
        && r["thread_id"] == target
        && matches!(
            r["native_method"].as_str(),
            Some("turn/start" | "turn/steer")
        )
        && let Some(turn) = r["turn_id"].as_str().filter(|t| Uuid::parse_str(t).is_ok())
    {
        let mut v = status("accepted");
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "busy")?;
        if resume {
            let outcome = match (guarded, r["quota_goal"].as_str()) {
                (false, _) => "unsupported",
                (true, Some(s @ ("active" | "skipped_changed" | "rejected"))) => s,
                _ => "uncertain",
            };
            tx.execute(
                "INSERT INTO goal_receipts VALUES(?1,?2)",
                params![id, outcome],
            )
            .map_err(|_| "goal receipt")?;
            v["quota_goal"] = json!(outcome);
        }
        if tx.execute(
            if early.is_some() {
                "UPDATE warnings SET status='accepted',turn=?1 WHERE id=?2 AND status='uncertain'"
            } else {
                "UPDATE deliveries SET status='accepted',turn=?1 WHERE id=?2 AND status='uncertain'"
            },
            params![turn, id],
        ) != Ok(1)
        {
            return Ok(status("uncertain"));
        }
        tx.commit().map_err(|_| "receipt")?;
        v["turn_id"] = json!(turn);
        v["route"] = r["native_method"].clone();
        return Ok(v);
    }
    Ok(status("uncertain"))
}
pub fn run(inspect: bool) -> Res<()> {
    let home = relay::base()?.join("quota5");
    let mut v = pass(&home, inspect)
        .unwrap_or_else(|e| json!({"status":"waiting_source_or_desktop","error":e}));
    v["at"] = json!(Utc::now().timestamp());
    v["pid"] = json!(std::process::id());
    let tmp = home.join(format!("status-{}.tmp", std::process::id()));
    fs::write(&tmp, v.to_string())
        .and_then(|_| {
            fs::rename(
                tmp,
                home.join(if inspect {
                    "inspect.json"
                } else {
                    "status.json"
                }),
            )
        })
        .map_err(|_| "status".into())
}
