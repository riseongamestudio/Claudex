//! Read-only desktop data for the isolated native UI spike.
//! No relay actions, source database migrations, history rewrites or fixture rows.
//! The native-owned derived quota cache records actual source observations.
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
#[path = "action_detail.rs"]
pub(crate) mod action_detail;
#[path = "actions.rs"]
mod actions;
#[path = "claude.rs"]
pub(crate) mod claude;
#[path = "communications.rs"]
pub(crate) mod communications;
#[path = "data_quota.rs"]
mod data_quota;
#[path = "delivery_ack.rs"]
pub(crate) mod delivery_ack;
#[path = "data_failure.rs"]
pub(crate) mod failure;
#[path = "imported.rs"]
mod imported;
#[path = "inspector_host.rs"]
pub mod inspector_host;
use data_quota::quota_rate;

/// What Codex last wrote down of how a chat runs: the policy and the sandbox.
pub(crate) fn thread_access(id: &str) -> Option<(String, Value)> {
    let db = Connection::open_with_flags(
        home().join("state_5.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    let row = db.query_row(
        "SELECT approval_mode, sandbox_policy FROM threads WHERE id=?1",
        [id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    );
    let (policy, sandbox) = row.ok()?;
    Some((policy, serde_json::from_str(&sandbox).ok()?))
}

/// The model and effort Codex last wrote down for a chat.
pub(crate) fn thread_model(id: &str) -> Option<(String, String)> {
    let db = Connection::open_with_flags(
        home().join("state_5.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    db.query_row(
        "SELECT coalesce(model,''), coalesce(reasoning_effort,'') FROM threads WHERE id=?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .ok()
}

/// What a chat is to reach, unless it has been reached.
pub(crate) fn thread_goal(id: &str) -> Option<String> {
    let db = Connection::open_with_flags(
        home().join("goals_1.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    db.query_row(
        "SELECT objective FROM thread_goals WHERE thread_id=?1 AND status<>'complete'",
        [id],
        |row| row.get(0),
    )
    .ok()
}

fn home() -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".codex"))
}

/// Serve only the display fields needed by the paired client.
pub fn account_reply() -> Value {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let Some((ids, data)) = home().parent().and_then(|p| quota_inputs(p, now)) else {
        return serde_json::json!({"error":"Không đọc được tài khoản"});
    };
    account_reply_from_inputs(&ids, &data, now)
}

fn account_reply_from_inputs(ids: &[String], data: &Value, now: i64) -> Value {
    let mut rows:Vec<_>=ids.iter().filter_map(|id|{
        let a=&data[id];
        let name=a["email"].as_str()?.trim();
        if name.is_empty(){return None;}
        let fresh=a["usage_updated_at"].as_f64().is_some_and(|t|(-5.0..=1200.0).contains(&(now as f64-t)));
        let auth_until=a["auth_checked_at"].as_i64().filter(|at|*at<=now).map(|at|at+1200);
        let auth=a["auth_error"].as_bool().filter(|bad|*bad || a["auth_http_status"].as_i64().is_none_or(|v|v==200));
        Some(serde_json::json!({"id":id,"name":name,"workspace":a["workspace"].as_str().unwrap_or("Chưa rõ workspace"),
         "auth":auth,"auth_until":auth_until,"quota_units":crate::pools::quota_units(a,false),
         "quota":[fresh.then(||quota_window(a,"hourly",now)).flatten(),fresh.then(||quota_window(a,"weekly",now)).flatten()],
         "reset":[a["hourly_reset_time"],a["weekly_reset_time"]]}))
    }).collect();
    rows.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    serde_json::json!({"now":now,"accounts":rows})
}

#[derive(Default)]
pub struct QuotaSummary {
    pub reported_hours: Option<f64>,
    pub hours: Option<f64>,
    pub week: Option<f64>,
    pub speed: Option<f64>,
    pub auth: Option<usize>,
    pub hours_partial: bool,
    pub week_partial: bool,
    pub auth_partial: bool,
    pub depletion_partial: bool,
}

pub fn quota_summary() -> (String, String, String, String, String) {
    quota_summary_from_values(quota_values())
}

fn quota_summary_from_values(values: QuotaSummary) -> (String, String, String, String, String) {
    (
        quota_percent(values.reported_hours),
        quota_percent(values.week),
        values
            .speed
            .map(|value| format!("{value:.1}%"))
            .unwrap_or_else(|| "—".into()),
        values
            .auth
            .map(|value| value.to_string())
            .unwrap_or_else(|| "—".into()),
        quota_percent(values.hours),
    )
}

/// Numeric observations and completeness stay independent of presentation.
pub fn quota_values() -> QuotaSummary {
    let unknown = QuotaSummary::default;
    let Some(profile) = home().parent().map(Path::to_owned) else {
        return unknown();
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let Some((ids, data)) = quota_inputs(&profile, now) else {
        return unknown();
    };
    quota_values_from_inputs(&profile, &ids, &data, now)
}

fn quota_values_from_inputs(
    profile: &Path,
    ids: &[String],
    data: &Value,
    now: i64,
) -> QuotaSummary {
    if ids.is_empty() {
        return QuotaSummary::default();
    }
    let mut reported = None;
    let (mut hours, mut week, mut auth) = (None, None, None);
    let (mut hours_partial, mut week_partial, mut auth_partial) = (false, false, false);
    for id in ids {
        let row = &data[id];
        let units = f64::from(crate::pools::quota_units(row, false));
        let error = row["auth_error"].as_bool().filter(|error| {
            row["auth_checked_at"]
                .as_i64()
                .is_some_and(|at| (0..=1200).contains(&now.saturating_sub(at)))
                && (*error
                    || row["auth_http_status"]
                        .as_i64()
                        .is_none_or(|code| code == 200))
        });
        if let Some(error) = error {
            *auth.get_or_insert(0usize) += usize::from(error);
        } else {
            auth_partial = true;
        }
        // Match the monitor: expired reset boundaries await a fresh observation;
        // a weekly-only account has an equivalent 5h balance of seven weeks.
        let fresh = row["usage_updated_at"]
            .as_f64()
            .is_none_or(|at| (-5.0..=1200.0).contains(&(now as f64 - at)));
        let weekly = fresh.then(|| quota_window(row, "weekly", now)).flatten();
        let short = if !fresh {
            None
        } else if row["hourly_window_present"] == false {
            weekly.map(|v| v * 7.)
        } else {
            quota_window(row, "hourly", now)
        };
        if let Some(value) = weekly {
            *week.get_or_insert(0.) += value * units;
        } else if row["weekly_window_present"] != false {
            week_partial = true;
        }
        if let Some(value) = short {
            if row["hourly_window_present"] != false {
                *reported.get_or_insert(0.) += weekly.map_or(value, |w| value.min(w * 7.)) * units;
            }
            if error == Some(true) || weekly == Some(0.) {
                hours.get_or_insert(0.);
            } else if error == Some(false)
                && (weekly.is_some() || row["weekly_window_present"] == false)
            {
                *hours.get_or_insert(0.) += weekly.map_or(value, |w| value.min(w * 7.)) * units;
            } else {
                hours_partial = true;
            }
        } else {
            hours_partial = true;
        }
    }
    let rate = quota_rate(profile, ids, data, now);
    QuotaSummary {
        reported_hours: reported.or(hours),
        hours,
        week,
        speed: rate.map(|(value, _)| value),
        auth,
        hours_partial,
        week_partial,
        auth_partial,
        depletion_partial: rate.is_some_and(|(_, partial)| partial),
    }
}

/// The same for Claude's accounts, from what Cockpit last said of them.
/// Nothing where the computer has none. A nearly spent week holds the hours
/// back as it does for Codex. Cockpit does not say that a sign-in has lapsed.
pub fn claude_quota() -> Option<crate::pools::Balance> {
    let rows = crate::claude_accounts::known_rows()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    let (ids, data) = claude_inputs(&rows);
    let profile = home().parent()?.to_owned();
    Some(claude_balance(&profile, &ids, &data, now))
}

fn claude_balance(profile: &Path, ids: &[String], data: &Value, now: i64) -> crate::pools::Balance {
    let mut left = crate::pools::Balance {
        claude: true,
        ..Default::default()
    };
    for id in ids {
        let row = &data[id];
        let units = f64::from(crate::pools::quota_units(row, true));
        let fresh = row["usage_updated_at"]
            .as_f64()
            .is_none_or(|at| (-5.0..=1200.0).contains(&(now as f64 - at)));
        if !fresh {
            continue;
        }
        let week = quota_window(row, "weekly", now);
        if let Some(short) = quota_window(row, "hourly", now) {
            *left.hours.get_or_insert(0.) += week.map_or(short, |w| short.min(w * 7.)) * units;
        }
        if let Some(week) = week {
            *left.week.get_or_insert(0.) += week * units;
        }
    }
    left.speed = quota_rate(profile, ids, data, now).map(|(speed, _)| speed);
    left
}

/// Claude works on one account at a time; what the others have left is of no
/// use until it is switched to them, so only the one in use counts.
fn claude_inputs(rows: &[Value]) -> (Vec<String>, Value) {
    let mut data = serde_json::Map::new();
    for row in rows.iter().filter(|row| row["current"] == true) {
        let Some(id) = row["id"].as_str() else {
            continue;
        };
        data.insert(
            format!("claude:{id}"),
            serde_json::json!({"usage_updated_at":row["at"],
                "quota_units":crate::pools::quota_units(row,true),
                "hourly_percentage":row["quota"][0],"hourly_reset_time":row["reset"][0],
                "weekly_percentage":row["quota"][1],"weekly_reset_time":row["reset"][1]}),
        );
    }
    (data.keys().cloned().collect(), data.into())
}

/// One source read for the desktop accounts and summary publication. Remote
/// account_reply/quota_values retain their independent projection semantics;
/// in particular the account-only path never samples the derived rate cache.
pub fn desktop_quota_snapshot() -> (Value, (String, String, String, String, String)) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let profile = home().parent().map(Path::to_owned);
    desktop_quota_snapshot_from(profile.as_deref(), now, quota_inputs)
}

fn desktop_quota_snapshot_from(
    profile: Option<&Path>,
    now: i64,
    inputs: impl FnOnce(&Path, i64) -> Option<(Vec<String>, Value)>,
) -> (Value, (String, String, String, String, String)) {
    let loaded = profile.and_then(|profile| inputs(profile, now).map(|v| (profile, v)));
    let Some((profile, (ids, data))) = loaded else {
        return (
            serde_json::json!({"error":"Không đọc được tài khoản"}),
            quota_summary_from_values(QuotaSummary::default()),
        );
    };
    (
        account_reply_from_inputs(&ids, &data, now),
        quota_summary_from_values(quota_values_from_inputs(profile, &ids, &data, now)),
    )
}

/// Source metadata only, including SQLite writes not yet checkpointed from
/// WAL. This is an invalidation hint, not a consistent DB snapshot or a clock:
/// callers still need a bounded refresh for freshness/reset-time transitions.
pub fn quota_source_stamp() -> impl Eq {
    quota_source_stamp_for(home().parent())
}

fn quota_source_stamp_for(
    profile: Option<&Path>,
) -> Vec<(
    PathBuf,
    Result<(u64, std::time::SystemTime), std::io::ErrorKind>,
)> {
    let Some(profile) = profile else {
        return Vec::new();
    };
    [
        ".cockpit-smart-reset/accounts_meta.json",
        ".cockpit_tools/codex_accounts.sqlite",
        ".cockpit_tools/codex_accounts.sqlite-wal",
        ".cockpit_tools/codex_accounts.sqlite-journal",
        ".cockpit_tools/codex-quota-history-v1.sqlite",
        ".cockpit_tools/codex-quota-history-v1.sqlite-wal",
        ".cockpit_tools/codex-quota-history-v1.sqlite-journal",
    ]
    .into_iter()
    .map(|relative| {
        let path = profile.join(relative);
        let stamp = path
            .metadata()
            .and_then(|m| Ok((m.len(), m.modified()?)))
            .map_err(|error| error.kind());
        (path, stamp)
    })
    .collect()
}

fn quota_window(row: &Value, key: &str, now: i64) -> Option<f64> {
    if row[format!("{key}_window_present")] == false
        || row[format!("{key}_reset_time")]
            .as_i64()
            .is_some_and(|at| at > 0 && at <= now)
    {
        return None;
    }
    row[format!("{key}_percentage")]
        .as_f64()
        .filter(|value| (0.0..=100.0).contains(value))
}

fn quota_percent(value: Option<f64>) -> String {
    value
        .map(|value| {
            if value.fract().abs() < 0.05 {
                format!("{value:.0}%")
            } else {
                format!("{value:.1}%")
            }
        })
        .unwrap_or_else(|| "—".into())
}

fn quota_ro(path: &Path) -> Option<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    db.busy_timeout(std::time::Duration::from_millis(150))
        .ok()?;
    Some(db)
}

fn quota_inputs(profile: &Path, now: i64) -> Option<(Vec<String>, Value)> {
    let tools = profile.join(".cockpit_tools");
    let registry = quota_ro(&tools.join("codex_accounts.sqlite"))?;
    let mut query = registry
        .prepare("SELECT account_id, max(plan_type) FROM summaries GROUP BY account_id")
        .or_else(|_| registry.prepare("SELECT DISTINCT account_id, NULL FROM summaries"))
        .ok()?;
    let registered = query
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .ok()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .ok()?;
    let path = profile.join(".cockpit-smart-reset/accounts_meta.json");
    let mut root = match path.metadata() {
        Ok(info) if info.len() <= 4_194_304 => {
            let raw = std::fs::read_to_string(path).ok()?;
            serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).ok()?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        _ => return None,
    };
    let data = if root.get("accounts").is_some() {
        &mut root["accounts"]
    } else {
        &mut root
    };
    let accounts = data.as_object_mut()?;
    let mut ids = Vec::with_capacity(registered.len());
    for (id, plan) in registered {
        if let Some(plan) = plan.filter(|s| !s.trim().is_empty()) {
            let row = accounts
                .entry(id.clone())
                .or_insert_with(|| serde_json::json!({}));
            if row.is_object()
                && (row["plan"].as_str().is_none_or(|v| v.trim().is_empty())
                    || (crate::pools::quota_units(row, false) == 1
                        && crate::pools::plan_units(&plan, false) > 1))
            {
                row["plan_type"] = plan.clone().into();
                row["quota_units"] = crate::pools::plan_units(&plan, false).into();
            }
        }
        ids.push(id);
    }
    // The source DB uses Unix milliseconds. Overlay only newer valid samples;
    // preserve auth/window semantics and never resurrect a removed account.
    if let Some(history) = quota_ro(&tools.join("codex-quota-history-v1.sqlite")) {
        if let Ok(mut query) = history.prepare("SELECT observed_at,short_remaining,weekly_remaining FROM quota_samples WHERE account_id=?1 AND observed_at>?2 ORDER BY observed_at DESC LIMIT 1") {
            for id in &ids {
                let row = accounts.entry(id.clone()).or_insert_with(|| serde_json::json!({}));
                if !row.is_object() { continue; }
                let previous = row["usage_updated_at"].as_f64().unwrap_or(0.);
                let Ok((at, short, week)) = query.query_row(
                    rusqlite::params![id, (previous.floor() + 1.) * 1000. - 1.],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<i64>>(2)?)),
                ) else { continue };
                if at > now * 1000 + 5000 { continue; }
                let observed = at as f64 / 1000.;
                if short.is_some() || week.is_some() { row["usage_updated_at"] = observed.into(); }
                for (key, value) in [("hourly", short), ("weekly", week)] {
                    if let Some(value) = value.filter(|v| (0..=100).contains(v)) {
                        if row[format!("{key}_window_present")] != false {
                            row[format!("{key}_percentage")] = value.into();
                            let reset = format!("{key}_reset_time");
                            if row[&reset].as_f64().is_some_and(|t| t > 0. && t <= observed) {
                                row[&reset] = Value::Null;
                            }
                        }
                    }
                }
            }
        }
    }
    Some((ids, data.clone()))
}

#[path = "packed.rs"]
pub(crate) mod packed;

fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

struct Session {
    id: String,
    title: String,
    path: PathBuf,
    updated: i64,
    kind: String,
    task: String,
    /// Claude tells for itself whether a turn runs, and since when.
    claude: Option<(Option<i64>, bool)>,
}

#[derive(Clone, PartialEq)]
struct RolloutStamp {
    len: u64,
    modified: std::time::SystemTime,
    created: Option<std::time::SystemTime>,
}
fn rollout_stamp(path: &Path) -> Option<RolloutStamp> {
    let m = path.metadata().ok()?;
    Some(RolloutStamp {
        len: m.len(),
        modified: m.modified().ok()?,
        created: m.created().ok(),
    })
}
fn boundary(prefix: &[u8]) -> Option<bool> {
    use std::sync::OnceLock;
    // Match the record header, never a task marker quoted inside user/tool text.
    // Parsing only the header also bounds memory for multi-megabyte final text.
    static HEADER: OnceLock<regex::bytes::Regex> = OnceLock::new();
    let re=HEADER.get_or_init(|| regex::bytes::Regex::new(
        r#"^\s*\{\s*(?:"(?:timestamp|ordinal)"\s*:\s*(?:"[^"]*"|[0-9]+)\s*,\s*)*"type"\s*:\s*"event_msg"\s*,\s*"payload"\s*:\s*\{\s*"type"\s*:\s*"(task_started|task_complete|turn_aborted|task_failed|turn_failed|task_aborted|shutdown_complete)""#
    ).unwrap());
    re.captures(prefix).map(|c| &c[1] == b"task_started")
}
fn last_complete(file: &mut std::fs::File, len: u64) -> std::io::Result<u64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut end = len;
    let mut buf = vec![0; 4096];
    while end > 0 {
        let start = end.saturating_sub(buf.len() as u64);
        let n = (end - start) as usize;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut buf[..n])?;
        if let Some(i) = memchr::memrchr(b'\n', &buf[..n]) {
            return Ok(start + i as u64 + 1);
        }
        end = start;
    }
    Ok(0)
}
// Only user-visible turn progress resets the clock. Metadata and token updates do not.
fn action_time(prefix: &[u8]) -> Option<i64> {
    static RE: std::sync::OnceLock<regex::bytes::Regex> = std::sync::OnceLock::new();
    let re=RE.get_or_init(||regex::bytes::Regex::new(r#"^\s*\{\s*"timestamp"\s*:\s*"([^"]+)"\s*,\s*(?:"ordinal"\s*:\s*\d+\s*,\s*)?"type"\s*:\s*"(?:response_item|event_msg)"\s*,\s*"payload"\s*:\s*\{\s*"type"\s*:\s*"(?:task_started|user_message|agent_message|function_call|custom_tool_call|function_call_output|custom_tool_call_output|web_search_call|message"\s*,\s*(?:"id"\s*:\s*(?:"[^"]*"|null)\s*,\s*)?"role"\s*:\s*"(?:user|assistant))""#).unwrap());
    let cap = re.captures(prefix)?;
    Some(
        chrono::DateTime::parse_from_rfc3339(std::str::from_utf8(&cap[1]).ok()?)
            .ok()?
            .timestamp(),
    )
}
/// When a record was written, whatever its kind.
fn record_time(prefix: &[u8]) -> Option<i64> {
    static RE: std::sync::OnceLock<regex::bytes::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::bytes::Regex::new(r#"^\s*\{\s*"timestamp"\s*:\s*"([^"]{1,64})""#).unwrap()
    });
    let text = std::str::from_utf8(re.captures(prefix)?.get(1)?.as_bytes()).ok()?;
    Some(chrono::DateTime::parse_from_rfc3339(text).ok()?.timestamp())
}
fn last_boundary(
    file: &mut std::fs::File,
    from: u64,
    end: u64,
    since: &mut Option<i64>,
    ended: &mut Option<i64>,
) -> std::io::Result<Option<(bool, u64)>> {
    use std::io::{Read, Seek, SeekFrom};
    const BLOCK: u64 = 131072;
    const HEADER: usize = 4096;
    let mut edge = end;
    while edge > from {
        let start = edge
            .saturating_sub(if edge == end { 8192 } else { BLOCK })
            .max(from);
        let core = (edge - start) as usize;
        let mut buf = vec![0; (end - start).min(core as u64 + HEADER as u64) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut buf)?;
        for i in memchr::memrchr_iter(b'\n', &buf[..core]) {
            let at = i + 1;
            if start + at as u64 >= end {
                continue;
            }
            let line = &buf[at..buf.len().min(at + HEADER)];
            if ended.is_none() {
                *ended = record_time(line)
            }
            if since.is_none() {
                *since = action_time(line)
            }
            if let Some(value) = boundary(line) {
                return Ok(Some((value, start + at as u64)));
            }
        }
        if start == 0 {
            let line = &buf[..buf.len().min(HEADER)];
            if ended.is_none() {
                *ended = record_time(line)
            }
            if since.is_none() {
                *since = action_time(line)
            }
            if let Some(value) = boundary(line) {
                return Ok(Some((value, 0)));
            }
        }
        edge = start;
    }
    Ok(None)
}
struct RolloutActivity {
    stamp: RolloutStamp,
    complete: u64,
    running: Option<bool>,
    boundary_offset: Option<u64>,
    since: Option<i64>,
    ended: Option<i64>,
}
/// Whether a turn runs, its last visible action, where its marker lies, and
/// when the last record was written. Codex touches every rollout and its
/// `updated_at` when it starts, so only that last time tells real activity.
type Activity = (Option<bool>, Option<i64>, Option<u64>, Option<i64>);
fn activity(path: &Path) -> Option<Activity> {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, RolloutActivity>>> = OnceLock::new();
    // Codex only packs a session at rest.
    if packed::is(path) {
        return path.exists().then_some((Some(false), None, None, None));
    }
    let stamp = rollout_stamp(path)?;
    let cache = CACHE.get_or_init(Default::default).lock().ok()?;
    if let Some(old) = cache.get(path) {
        if old.stamp == stamp {
            return Some((old.running, old.since, old.boundary_offset, old.ended));
        }
    }
    let old = cache.get(path);
    let appended = old.is_some_and(|c| c.stamp.created == stamp.created && stamp.len > c.stamp.len);
    let from = if appended {
        old.unwrap().complete.saturating_sub(1)
    } else {
        0
    };
    let prior = if appended {
        old.and_then(|c| c.since)
    } else {
        None
    };
    let prior_ended = if appended {
        old.and_then(|c| c.ended)
    } else {
        None
    };
    let prior_boundary = if appended {
        old.and_then(|c| c.boundary_offset)
    } else {
        None
    };
    let before = if appended {
        old.and_then(|c| c.running)
    } else {
        None
    };
    drop(cache);
    let mut file = std::fs::File::open(path).ok()?;
    let complete = last_complete(&mut file, stamp.len).ok()?;
    let mut since = None;
    let mut ended = None;
    let marker = last_boundary(&mut file, from, complete, &mut since, &mut ended).ok()?;
    let ended = ended.or(prior_ended);
    let value = marker.map(|(running, _)| running).or(before);
    let boundary_offset = marker.map(|(_, offset)| offset).or(prior_boundary);
    if marker.is_none() {
        since = since.or(prior)
    }
    // A turn can run for hours without another lifecycle marker. Neither file
    // age nor tail size implies that it completed.
    let mut cache = CACHE.get()?.lock().ok()?;
    if cache.get(path).is_some_and(|old| old.stamp != stamp) && rollout_stamp(path)? != stamp {
        return Some((value, since, boundary_offset, ended));
    }
    if cache.len() >= 32768 && !cache.contains_key(path) {
        return Some((value, since, boundary_offset, ended));
    }
    cache.insert(
        path.to_owned(),
        RolloutActivity {
            stamp,
            complete,
            running: value,
            boundary_offset,
            since,
            ended,
        },
    );
    Some((value, since, boundary_offset, ended))
}
fn validated_catalog_path(root: &Path, id: &str, path: &str) -> Option<PathBuf> {
    if !uuid(id) {
        return None;
    }
    inside_catalog(root, id, packed::locate(Path::new(path))?)
}
fn inside_catalog(root: &Path, id: &str, path: PathBuf) -> Option<PathBuf> {
    if !path.starts_with(root)
        || !path
            .file_name()?
            .to_str()?
            .trim_end_matches(".zst")
            .ends_with(&format!("-{id}.jsonl"))
    {
        return None;
    }
    Some(path)
}

/// Resolving thousands of unchanged paths costs far more than the query that
/// lists them. Lists may reuse an answer for ten to twenty minutes; opening or
/// changing a session goes through `catalog_path`, which never does.
pub(crate) fn listed_path(raw: &str) -> Option<PathBuf> {
    use std::{
        hash::{Hash, Hasher},
        sync::{LazyLock, Mutex},
        time::{Duration, Instant},
    };
    static KNOWN: LazyLock<Mutex<HashMap<String, (Instant, Duration, Option<PathBuf>)>>> =
        LazyLock::new(Default::default);
    let lock = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let mut missed = Duration::from_secs(1);
    if let Some((until, wait, path)) = lock().get(raw) {
        if Instant::now() < *until {
            return path.clone();
        }
        if path.is_none() {
            missed = *wait;
        }
    }
    let path = packed::locate(Path::new(raw)).filter(|path| path.is_file());
    let mut known = lock();
    if known.len() >= 32768 {
        known.clear();
    }
    // Spread the renewals so they never all fall into one scan.
    let mut hash = std::hash::DefaultHasher::new();
    raw.hash(&mut hash);
    let spread = Duration::from_millis(600_000 + hash.finish() % 600_000);
    // Most listed sessions can have lost their file for good, while a new one
    // gets its file a moment after its row: ask again soon, then ever less.
    let wait = if path.is_some() {
        spread
    } else {
        (missed * 2).min(spread)
    };
    known.insert(raw.to_owned(), (Instant::now() + wait, wait, path.clone()));
    path
}

/// A readable file of a visible session.
fn catalog_path(id: &str) -> Option<PathBuf> {
    match catalog_source(id) {
        Some(path) => packed::plain(path),
        None => claude::source(id),
    }
}
/// The same check without unpacking anything.
fn catalog_source(id: &str) -> Option<PathBuf> {
    if !uuid(id) {
        return None;
    }
    let home = home();
    let root = home.join("sessions").canonicalize().ok()?;
    let db = Connection::open_with_flags(
        home.join("state_5.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    let _ = db.busy_timeout(std::time::Duration::from_millis(350));
    // Keep membership and visibility checks fresh without resolving unrelated
    // sessions on every history read, including parsed-history cache hits.
    let path: String = db
        .query_row(
            "SELECT rollout_path FROM threads WHERE id=?1 AND archived=0 AND coalesce(thread_source,'') NOT IN ('guardian_review','realtime_voice','voice_chat')",
            [id],
            |row| row.get(0),
        )
        .ok()?;
    validated_catalog_path(&root, id, &path)
}

/// Codex chats being put away or deleted. It can take Codex a quarter of a
/// minute; one still there after a minute is listed again.
static LEAVING: std::sync::Mutex<Vec<(String, std::time::Instant)>> =
    std::sync::Mutex::new(Vec::new());
const LEAVES_WITHIN: std::time::Duration = std::time::Duration::from_secs(60);
pub fn set_leaving(id: &str, on: bool) {
    let mut all = LEAVING.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|(had, at)| had != id && at.elapsed() < LEAVES_WITHIN);
    if on {
        all.push((id.to_owned(), std::time::Instant::now()));
    }
}
/// Whether Codex no longer lists a chat. Not knowing is not a yes.
pub fn has_left(id: &str) -> bool {
    left(&home(), id) == Some(true)
}
fn left(home: &Path, id: &str) -> Option<bool> {
    let db = Connection::open_with_flags(
        home.join("state_5.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    let _ = db.busy_timeout(std::time::Duration::from_millis(350));
    db.query_row(
        "SELECT count(*) FROM threads WHERE id=?1 AND archived=0",
        [id],
        |row| row.get::<_, i64>(0),
    )
    .ok()
    .map(|n| n == 0)
}

fn catalog() -> Vec<Session> {
    let mut rows = codex_catalog();
    let leaving = LEAVING.lock().unwrap_or_else(|e| e.into_inner()).clone();
    rows.retain(|row| {
        !leaving
            .iter()
            .any(|(id, at)| *id == row.id && at.elapsed() < LEAVES_WITHIN)
    });
    rows.extend(claude::sessions().into_iter().map(|s| Session {
        title: s.title.split_whitespace().collect::<Vec<_>>().join(" "),
        id: s.id,
        path: s.path,
        updated: s.updated / 1000,
        kind: s.host.kind().into(),
        task: String::new(),
        claude: Some((s.since.map(|at| at / 1000), s.waiting)),
    }));
    rows
}

// A cold start can display the validated index before probing turn state.
// The preview never feeds the transport or any permission check.
#[cfg(not(target_os = "android"))]
pub(crate) fn first_titles() -> Vec<crate::Session> {
    let mut rows: Vec<_> = codex_catalog_limit(96)
        .into_iter()
        .map(|r| crate::Session {
            id: r.id.into(),
            title: r.title.into(),
            kind: r.kind.into(),
            updated_epoch: r.updated as i32,
            ..Default::default()
        })
        .collect();
    rows.extend(claude::first_titles());
    rows.sort_by_key(|s| std::cmp::Reverse(s.updated_epoch));
    rows
}
fn codex_catalog() -> Vec<Session> {
    codex_catalog_limit(usize::MAX)
}
fn codex_catalog_limit(limit: usize) -> Vec<Session> {
    let home = home();
    let Ok(root) = home.join("sessions").canonicalize() else {
        return vec![];
    };
    // The native surface deliberately exposes every non-archived thread. CLI
    // and Agent sessions are first-class rows and must not disappear from the
    // all-sessions view.
    let Ok(rows) = crate::session_index::rows(&home) else {
        return vec![];
    };
    rows.iter()
        .filter_map(|row| {
            let (id, title, updated, source) =
                (row.id.clone(), &row.name, row.updated, &row.source);
            if !uuid(&id) {
                return None;
            }
            let path = inside_catalog(&root, &id, listed_path(&row.path)?)?;
            let kind = session_kind(&row.origin, source, &row.parent);
            // Thousands of finished terminal runs pile up packed. They would
            // add megabytes to every list sent to a phone.
            if kind == "CLI" && packed::is(&path) {
                return None;
            }
            let line = title
                .lines()
                .map(str::trim)
                .find(|s| !s.is_empty())
                .unwrap_or("Phiên");
            let rest = line.trim_start_matches('#');
            let line = if (1..=6).contains(&(line.len() - rest.len()))
                && rest.starts_with(char::is_whitespace)
            {
                rest
            } else {
                line
            };
            let title = line.split_whitespace().collect::<Vec<_>>().join(" ");
            Some(Session {
                // The index has already resolved the single display name.
                task: String::new(),
                id,
                title,
                path,
                updated,
                kind: kind.to_owned(),
                claude: None,
            })
        })
        .take(limit)
        .collect()
}

// A dangling task_started from a dead engine cannot belong to a process
// created after its last recorded action. Unknown inventory stays unknown.
/// Start of the oldest engine that can own a turn: `any` for app and agent
/// sessions, `cli` for terminal ones. The desktop app keeps its server running
/// all day and never continues a turn of a `codex exec` that was killed.
/// `i64::MAX` means none is running, `None` that it could not be told.
#[derive(Clone, Copy)]
struct Engines {
    any: Option<i64>,
    cli: Option<i64>,
}
impl Engines {
    fn of(list: Option<Vec<(i64, bool)>>) -> Self {
        let oldest = |cli: bool| {
            list.as_ref().map(|list| {
                list.iter()
                    .filter(|(_, server)| !cli || !server)
                    .map(|(at, _)| *at)
                    .min()
                    .unwrap_or(i64::MAX)
            })
        };
        Self {
            any: oldest(false),
            cli: oldest(true),
        }
    }
    fn owning(self, kind: &str) -> Option<i64> {
        if kind == "CLI" { self.cli } else { self.any }
    }
}
/// The server of the desktop app or an editor. A script may run a server of
/// its own, to lead a worker; that one owns terminal turns.
fn is_server(command: &str) -> bool {
    let mut words = command.split_whitespace();
    words.any(|word| word == "app-server")
        && words.any(|word| word == "--analytics-default-enabled")
}
fn oldest_engine() -> Option<i64> {
    Engines::of(engines()).any
}

#[cfg(windows)]
fn engines() -> Option<Vec<(i64, bool)>> {
    use windows_sys::Win32::{
        Foundation::*,
        System::{Diagnostics::ToolHelp::*, Threading::*},
    };
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(
            process: HANDLE,
            class: i32,
            data: *mut core::ffi::c_void,
            size: u32,
            written: *mut u32,
        ) -> i32;
    }
    // ProcessCommandLineInformation: a UNICODE_STRING followed by its text.
    unsafe fn command(process: HANDLE) -> Option<String> {
        let mut data = vec![0u64; 8192];
        let status = unsafe {
            NtQueryInformationProcess(
                process,
                60,
                data.as_mut_ptr().cast(),
                (data.len() * 8) as u32,
                std::ptr::null_mut(),
            )
        };
        if status < 0 {
            return None;
        }
        let units = (data[0] & 0xffff) as usize / 2;
        let head = 16;
        if units * 2 + head > data.len() * 8 {
            return None;
        }
        let text = unsafe {
            std::slice::from_raw_parts(data.as_ptr().cast::<u8>().add(head).cast::<u16>(), units)
        };
        Some(String::from_utf16_lossy(text))
    }
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut row: PROCESSENTRY32W = std::mem::zeroed();
        row.dwSize = std::mem::size_of_val(&row) as u32;
        let mut ok = Process32FirstW(snapshot, &mut row);
        let mut found = Vec::new();
        while ok != 0 {
            let len = row
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(row.szExeFile.len());
            if String::from_utf16_lossy(&row.szExeFile[..len]).eq_ignore_ascii_case("codex.exe") {
                let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, row.th32ProcessID);
                if handle.is_null() {
                    CloseHandle(snapshot);
                    return None;
                }
                let mut started = FILETIME::default();
                let valid = GetProcessTimes(
                    handle,
                    &mut started,
                    &mut FILETIME::default(),
                    &mut FILETIME::default(),
                    &mut FILETIME::default(),
                );
                // An unreadable command line may be a terminal session.
                let server = command(handle).is_some_and(|text| is_server(&text));
                CloseHandle(handle);
                if valid == 0 {
                    CloseHandle(snapshot);
                    return None;
                }
                let ticks = ((started.dwHighDateTime as u64) << 32) | started.dwLowDateTime as u64;
                found.push(((ticks / 10_000_000) as i64 - 11644473600, server));
            }
            ok = Process32NextW(snapshot, &mut row);
        }
        let complete = GetLastError() == ERROR_NO_MORE_FILES;
        CloseHandle(snapshot);
        complete.then_some(found)
    }
}
#[cfg(target_os = "macos")]
fn engines() -> Option<Vec<(i64, bool)>> {
    let result = std::process::Command::new("/bin/ps")
        .args(["-axo", "etime=,args="])
        .output()
        .ok()?;
    if !result.status.success() {
        return None;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    let text = String::from_utf8_lossy(&result.stdout);
    let mut found = Vec::new();
    let mut observed = false;
    for line in text.lines() {
        let Some((age, command)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        observed = true;
        // The bundle path may hold spaces, so the program name is not simply
        // the first word.
        let command = format!("/{} ", command.trim());
        if !command.contains("/codex ") {
            continue;
        }
        let (days, clock) = match age.split_once('-') {
            Some((d, t)) => (d.parse::<i64>().ok()?, t),
            None => (0, age),
        };
        let seconds = clock
            .split(':')
            .try_fold(0i64, |n, v| Some(n * 60 + v.parse::<i64>().ok()?))?;
        found.push((now - days * 86400 - seconds - 1, is_server(&command)));
    }
    observed.then_some(found)
}
#[cfg(not(any(windows, target_os = "macos")))]
fn engines() -> Option<Vec<(i64, bool)>> {
    None
}
// Track async questions by their original item ID and option index. Never
// infer acceptance from a tool result, a notification or an unrelated answer.
#[derive(Default)]
struct Questions {
    stamp: Option<RolloutStamp>,
    offset: u64,
    open: HashSet<String>,
    completed_turn: Option<String>,
    cards: Vec<Value>,
}
impl Questions {
    fn observe(&mut self, v: &Value, id: &str) {
        let p = &v["payload"];
        if p.get("thread_id").is_some_and(|t| t != id) {
            return;
        }
        if v["type"] == "event_msg" {
            let turn = p["turn_id"].as_str();
            match p["type"].as_str() {
                Some("task_started") => self.completed_turn = None,
                Some("task_complete") => {
                    // Async questions leave the live list on completion. The
                    // original card is still usable by an editor with a draft.
                    if self
                        .cards
                        .iter()
                        .all(|c| turn.is_none_or(|t| c["turn_id"] == t))
                    {
                        self.completed_turn = turn.map(str::to_owned);
                        for card in &mut self.cards {
                            card["draft_only"] = json!(true);
                        }
                        self.open.clear();
                    }
                    return;
                }
                Some("item_completed")
                    if turn.is_some() && turn == self.completed_turn.as_deref() =>
                {
                    return;
                }
                _ => {}
            }
        }
        if project_async(&mut self.cards, v, id).is_err() {
            self.cards.clear();
        }
        self.open = self
            .cards
            .iter()
            .filter(|c| c["draft_only"] != true)
            .flat_map(|c| c["params"]["questions"].as_array().into_iter().flatten())
            .filter_map(|q| q["id"].as_str().map(str::to_owned))
            .collect();
    }
    fn update(&mut self, chat: &Session, stamp: RolloutStamp) -> std::io::Result<()> {
        let mut f = File::open(&chat.path)?;
        let append = self
            .stamp
            .as_ref()
            .is_some_and(|s| s.created == stamp.created && s.len < stamp.len);
        let from = if append {
            self.offset
        } else {
            stamp.len.saturating_sub(4 * 1024 * 1024)
        };
        f.seek(SeekFrom::Start(from))?;
        let mut buf = Vec::new();
        f.take(stamp.len - from).read_to_end(&mut buf)?;
        if !append {
            self.open.clear();
            self.completed_turn = None;
            self.cards.clear();
        }
        let mut offset = from;
        for (i, line) in buf.split_inclusive(|b| *b == b'\n').enumerate() {
            if !line.ends_with(b"\n") {
                break;
            }
            offset += line.len() as u64;
            if i == 0 && !append && from > 0 {
                continue;
            }
            let head = &line[..line.len().min(300)];
            if boundary(head).is_some()
                // Re-serialized events can put payload before type. This is
                // only a prefilter, observe() checks the actual event and turn.
                || memchr::memmem::find(head, b"\"task_complete\"").is_some()
                || memchr::memmem::find(head, b"item_completed").is_some()
                    && memchr::memmem::find(line, b"\"questions\"").is_some()
                || !self.cards.is_empty()
                    && memchr::memmem::find(head, b"user").is_some()
                    && memchr::memmem::find(line, REPLY_START.as_bytes()).is_some()
            {
                if let Ok(v) = serde_json::from_slice(line) {
                    self.observe(&v, &chat.id);
                }
            }
        }
        self.stamp = Some(stamp);
        self.offset = offset;
        Ok(())
    }
}
use crate::questions::{METHOD, identity};
use serde_json::json;
const REPLY_START: &str = "<send_user_message_question_reply>";
const REPLY_END: &str = "</send_user_message_question_reply>";
pub fn async_cards(id: &str) -> Result<Vec<Value>, String> {
    let mut cards = async_cards_with_drafts(id)?;
    cards.retain(|card| card["draft_only"] != true);
    Ok(cards)
}

pub fn async_cards_with_drafts(id: &str) -> Result<Vec<Value>, String> {
    let row = catalog()
        .into_iter()
        .find(|r| r.id == id && r.kind == "Desktop")
        .ok_or("Missing session")?;
    let stamp = rollout_stamp(&row.path).ok_or("Missing rollout")?;
    let mut state = Questions::default();
    state
        .update(&row, stamp.clone())
        .map_err(|e| e.to_string())?;
    if rollout_stamp(&row.path).as_ref() != Some(&stamp) || state.offset != stamp.len {
        return Err("Rollout changed".into());
    }
    Ok(state.cards)
}
fn project_async(cards: &mut Vec<Value>, v: &Value, id: &str) -> Result<(), String> {
    let p = &v["payload"];
    if v["type"] == "event_msg"
        && matches!(
            p["type"].as_str(),
            Some(
                "task_started"
                    | "turn_aborted"
                    | "task_aborted"
                    | "shutdown_complete"
                    | "turn_failed"
                    | "task_failed"
            )
        )
    {
        cards.clear();
        return Ok(());
    }
    if v["type"] == "event_msg"
        && p["type"] == "item_completed"
        && p.get("thread_id").is_none_or(|t| t == id)
        && p["item"]["type"] == "AgentMessage"
    {
        let item = &p["item"];
        let Some(item_id) = item["id"].as_str() else {
            return Ok(());
        };
        let Some(turn) = p["turn_id"].as_str() else {
            return Ok(());
        };
        let Some(qs) = item["questions"].as_array() else {
            return Ok(());
        };
        let mut questions = Vec::new();
        for (i, q) in qs.iter().enumerate() {
            let Some(title) = q["title"].as_str() else {
                return Ok(());
            };
            let options = if q["options"].is_null() {
                vec![]
            } else {
                q["options"]
                    .as_array()
                    .ok_or("Kiểu câu hỏi cần Desktop")?
                    .iter()
                    .map(|o| {
                        o.as_str()
                            .map(|label| json!({"label":label}))
                            .ok_or("Kiểu lựa chọn cần Desktop")
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()?
            };
            questions.push(json!({"id":json!(["request_user_input_async",item_id,i]).to_string(),"question":title,"options":options}));
        }
        if !questions.is_empty() {
            let request = json!({"thread_id":id,"turn_id":turn,"transport":"desktop-question","method":METHOD,"state":"pending","params":{"questions":questions}});
            let identity = identity(&request);
            cards.retain(|c| self::identity(c) != identity);
            cards.push(request);
            if cards.len() > 16 {
                cards.remove(0);
            }
        }
    }
    let text = if v["type"] == "event_msg" && p["type"] == "user_message" {
        p["message"]
            .as_str()
            .or(p["text"].as_str())
            .map(str::to_string)
    } else if v["type"] == "response_item" && p["type"] == "message" && p["role"] == "user" {
        p["content"].as_array().map(|parts| {
            parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
    } else {
        None
    };
    if let Some(text) = text {
        let text = text.trim();
        // A separate user message (including an image) is not a reply to
        // the prompt. Only Desktop's typed reply carries question identities.
        if let Some(raw) = text
            .strip_prefix(REPLY_START)
            .and_then(|v| v.strip_suffix(REPLY_END))
        {
            if let Ok(value) = serde_json::from_str::<Value>(raw) {
                let replies = value
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_else(|| std::slice::from_ref(&value));
                if !replies.iter().all(|r| {
                    ["questionItemId", "question", "answer"]
                        .iter()
                        .all(|key| r[*key].is_string())
                }) {
                    return Ok(());
                }
                let ids = replies
                    .iter()
                    .filter_map(|r| r["questionItemId"].as_str())
                    .collect::<HashSet<_>>();
                for card in cards.iter_mut() {
                    if let Some(qs) = card["params"]["questions"].as_array_mut() {
                        qs.retain(|q| q["id"].as_str().is_none_or(|id| !ids.contains(id)));
                    }
                }
                cards.retain(|c| {
                    c["params"]["questions"]
                        .as_array()
                        .is_some_and(|q| !q.is_empty())
                });
            }
        }
    }
    Ok(())
}

/// What one full check of a session found.
#[derive(Clone)]
struct Checked {
    running: bool,
    since: i64,
    ended: Option<i64>,
    pending: bool,
    failure: String,
    compacting: bool,
}
/// The newest sessions are always checked in full.
const HOT: usize = 64;
/// A check costs several file opens, so thousands of resting sessions take
/// turns: each is looked at again after 15 to 30 seconds. One that resumes
/// gets a newer `updated_at`, which ends its rest at once.
#[derive(Default)]
struct Resting(
    HashMap<PathBuf, (std::time::Instant, i64, Option<Checked>)>,
    bool,
);
impl Resting {
    fn get(
        &self,
        rank: usize,
        path: &Path,
        updated: i64,
        now: std::time::Instant,
    ) -> Option<&Option<Checked>> {
        self.0
            .get(path)
            .filter(|(due, at, _)| rank >= HOT && *at == updated && now < *due)
            .map(|(_, _, found)| found)
    }
    fn put(
        &mut self,
        rank: usize,
        path: &Path,
        updated: i64,
        now: std::time::Instant,
        found: Option<Checked>,
    ) {
        if found.as_ref().is_some_and(|f| f.running || f.compacting) {
            self.0.remove(path);
            return;
        }
        let due = now + std::time::Duration::from_secs(15 + rank as u64 % 16);
        self.0.insert(path.to_owned(), (due, updated, found));
    }
}

/// Sessions with an open question, and those not read yet.
fn async_attention(rows: &[&Session]) -> (HashSet<String>, HashSet<String>) {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<HashMap<PathBuf, Questions>>> =
        std::sync::OnceLock::new();
    let mut cache = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut ids = HashSet::new();
    let mut unread = HashSet::new();
    let mut new = 0;
    for chat in rows
        .iter()
        .filter(|r| r.kind == "Desktop" && !packed::is(&r.path))
    {
        let Some(stamp) = rollout_stamp(&chat.path) else {
            continue;
        };
        if !cache.contains_key(&chat.path) {
            if new >= 8 {
                unread.insert(chat.id.clone());
                continue;
            }
            new += 1;
        }
        let q = cache.entry(chat.path.clone()).or_default();
        if q.stamp.as_ref() != Some(&stamp) && q.update(chat, stamp).is_err() {
            continue;
        }
        if !q.open.is_empty() {
            ids.insert(chat.id.clone());
        }
    }
    (ids, unread)
}
/// The table's time in the unit it came in, never later than the last record.
fn last_active(updated: i64, ended: Option<i64>) -> i64 {
    let ended = ended.filter(|at| *at > 0);
    if updated > 10_000_000_000 {
        ended.map_or(updated, |at| updated.min(at * 1000))
    } else {
        ended.map_or(updated, |at| updated.min(at))
    }
}
/// The worker inspector and the full catalog must agree on lifecycle,
/// including interrupted rollouts, failed turns and ongoing compaction.
fn session_lifecycle(
    id: &str,
    path: &Path,
    failures: &failure::Snapshot,
    first: Option<i64>,
) -> (Option<bool>, Option<i64>, String, bool, Option<i64>) {
    let (mut active, since, offset, ended) = activity(path).unwrap_or_default();
    if active == Some(true) && failures.terminal_at(id, offset) {
        active = Some(false);
    }
    let failure = failures.failure(id, active, since);
    let compacting = failure.is_empty()
        && (failures.compacting(id, first)
            || active == Some(true) && crate::transport::compacting(id));
    let running = if compacting {
        Some(true)
    } else if !failure.is_empty() {
        Some(false)
    } else {
        active.map(|v| {
            v && first != Some(i64::MAX) && !since.zip(first).is_some_and(|(at, start)| at < start)
        })
    };
    (
        running,
        since.filter(|_| running == Some(true)),
        failure,
        compacting,
        ended,
    )
}
/// The last field tells whether the session was checked in full just now.
pub fn sessions(
    scan_async: bool,
) -> Vec<(
    String,
    String,
    i64,
    String,
    bool,
    i64,
    bool,
    String,
    String,
    bool,
    bool,
)> {
    static RESTING: std::sync::LazyLock<std::sync::Mutex<Resting>> =
        std::sync::LazyLock::new(Default::default);
    let mut resting = RESTING.lock().unwrap_or_else(|e| e.into_inner());
    if resting.1 != scan_async {
        *resting = Resting(HashMap::new(), scan_async);
    }
    let now = std::time::Instant::now();
    let mut failures = failure::Snapshot::open(&home());
    let engines = Engines::of(engines());
    let inventory = catalog();
    crate::read_state::sources(inventory.iter().map(|s| (s.id.clone(), s.path.clone())));
    let due: Vec<_> = inventory
        .iter()
        .enumerate()
        .filter(|(rank, s)| {
            s.claude.is_none() && resting.get(*rank, &s.path, s.updated, now).is_none()
        })
        .map(|(_, s)| s)
        .collect();
    let (questions, unread) = if scan_async {
        async_attention(&due)
    } else {
        Default::default()
    };
    failures.prefetch_settled(due.iter().map(|row| row.id.as_str()));
    drop(due);
    if resting.0.len() > inventory.len() {
        let known: HashSet<&Path> = inventory.iter().map(|s| s.path.as_path()).collect();
        resting.0.retain(|path, _| known.contains(path.as_path()));
    }
    let compacting = crate::claude_host::compacting();
    inventory
        .into_iter()
        .enumerate()
        .filter_map(|(rank, s)| {
            let told = s.claude.map(|(since, waiting)| {
                let compacting = since.is_some() && compacting.contains(&s.id);
                Some(Checked {
                    running: since.is_some(),
                    since: since.unwrap_or(0),
                    ended: None,
                    pending: waiting,
                    failure: if since.is_none() {
                        claude::failure(&s.path)
                    } else {
                        String::new()
                    },
                    compacting,
                })
            });
            let own = told.is_some();
            let rested = told.or_else(|| resting.get(rank, &s.path, s.updated, now).cloned());
            let checked = own || rested.is_none();
            let found = rested.unwrap_or_else(|| {
                let (running, since, failure, compacting, ended) =
                    session_lifecycle(&s.id, &s.path, &failures, engines.owning(&s.kind));
                // The remembered path can outlive its file.
                let found = (running.is_some() || s.path.exists()).then(|| Checked {
                    running: running.unwrap_or(false),
                    since: since.unwrap_or(0),
                    ended,
                    pending: failure.is_empty() && questions.contains(&s.id),
                    failure,
                    compacting,
                });
                if !unread.contains(&s.id) {
                    resting.put(rank, &s.path, s.updated, now, found.clone());
                }
                found
            })?;
            Some((
                s.id,
                s.title,
                last_active(s.updated, found.ended),
                s.kind,
                found.running,
                found.since,
                found.pending,
                s.task,
                found.failure,
                found.compacting,
                checked,
            ))
        })
        .collect()
}

/// Shared with paired history polling; only exact validated catalog sessions.
pub fn session_compacting(id: &str) -> bool {
    if claude::known(id).is_some() {
        return claude::compacting(id);
    }
    if catalog_source(id).is_none() {
        return false;
    }
    crate::transport::compacting(id)
        || failure::Snapshot::open(&home()).compacting(id, oldest_engine())
}

pub type Row = (String, String, String, String);

// A compaction can also be stored as a completed assistant message immediately
// before the compacted record. Match the actual summary, never its wording or
// language. Do not parse the replacement history (often tens of MiB).
fn is_handoff(line: &[u8], previous: Option<&Row>) -> bool {
    let Some((who, text, kind, _)) = previous else {
        return false;
    };
    if who != "Codex" || !kind.is_empty() || text.is_empty() {
        return false;
    }
    // Most adjacent records are unrelated. Avoid decoding an entire tool
    // response (or another large image) a second time on the common path.
    if memchr::memmem::find(line, br#""compacted""#).is_none() {
        return false;
    }
    let marker = br#""type":"compacted","payload":{"message":"#;
    let Some(at) = memchr::memmem::find(&line[..line.len().min(256)], marker) else {
        // JSON field order is not a protocol guarantee. For a bounded complete
        // record use the top-level type; never mistake quoted compacted JSON
        // inside a user/tool message for an actual compaction boundary.
        return serde_json::from_slice::<Value>(line)
            .ok()
            .is_some_and(|record| {
                record["type"] == "compacted"
                    && record["payload"]["message"]
                        .as_str()
                        .is_some_and(|summary| handoff_matches(summary, text))
            });
    };
    serde_json::Deserializer::from_slice(&line[at + marker.len()..])
        .into_iter::<String>()
        .next()
        .is_some_and(|v| v.is_ok_and(|s| handoff_matches(&s, text)))
}

fn handoff_matches(compacted: &str, previous: &str) -> bool {
    crate::display::history_filter::handoff_matches(compacted, previous)
}

// Only the canonical writer's prefix is eligible. Unknown/partial headers,
// alternate field orders and all MCP events take the ordinary decoding path.
// SubAgentActivity.started binds the spawn call to its real child thread. Its
// id is not present in the function result, which only contains a task path.
// AgentMessage can be an async delivery with no response_item message.
// Its delivery discriminator can follow an arbitrarily long body.
// Never search inside a message for a discriminator.
fn bookkeeping(header: &[u8]) -> bool {
    static SKIP: std::sync::LazyLock<regex::bytes::Regex> = std::sync::LazyLock::new(|| {
        regex::bytes::Regex::new(concat!(
            r#"^\{"timestamp":"[0-9TZ:.\-+]+",(?:"ordinal":[0-9]+,)?"type":"(?:"#,
            r#"token_usage_record"|world_state"|response_item","payload":\{"type":"reasoning"|"#,
            r#"event_msg","payload":\{"type":"(?:token_count"|item_completed","#,
            r#"(?:"thread_id":"[a-f0-9-]+",)?(?:"turn_id":"[a-f0-9-]+",)?"#,
            r#""item":\{"type":"(?:Reasoning|CommandExecution|FileChange|UserMessage|Extension)"))"#,
        )).unwrap()
    });
    SKIP.is_match(header)
}

fn history_record(reader: &mut impl BufRead, buf: &mut Vec<u8>) -> std::io::Result<(u64, bool)> {
    let head = reader.fill_buf()?;
    let header = &head[..head.len().min(256)];
    let header = &header[..memchr::memchr(b'\n', header).unwrap_or(header.len())];
    if memchr::memmem::find(header, br#""type":"compacted","payload":"#).is_none() {
        return crate::transport::media_host::record(reader, buf, None);
    }
    let mut used = 0;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Ok((used, false));
        }
        let newline = memchr::memchr(b'\n', chunk);
        let n = newline.map_or(chunk.len(), |i| i + 1);
        let keep = n.min((1024usize * 1024).saturating_sub(buf.len()));
        buf.extend_from_slice(&chunk[..keep]);
        reader.consume(n);
        used += n as u64;
        if newline.is_some() {
            return Ok((used, true));
        }
    }
}
/// A message record as the row that shows it.
fn message(record: &Value, source_pos: u64) -> Option<Row> {
    let p = &record["payload"];
    if record["type"] != "response_item" {
        return None;
    }
    if p["type"] != "message" || p["channel"] == "analysis" {
        return None;
    }
    let (mut role, kind) = match p["role"].as_str() {
        Some("user") => ("Bạn", "input_text"),
        Some("assistant") => ("Codex", "output_text"),
        _ => return None,
    };
    let content = p["content"]
        .as_array()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let mut text = content
        .iter()
        .enumerate()
        .filter_map(|(index, part)| {
            if part["type"] != kind {
                return None;
            }
            let text = part["text"].as_str()?;
            if role == "Bạn"
                && ((text.trim().starts_with("<image ")
                    && text.trim().ends_with('>')
                    && content
                        .get(index + 1)
                        .is_some_and(|next| next["type"] == "input_image"))
                    || (text.trim() == "</image>"
                        && index > 0
                        && content[index - 1]["type"] == "input_image"))
            {
                return None;
            }
            Some(text)
        })
        .collect::<Vec<_>>()
        .join("\n");
    if role == "Bạn"
        && let Some(instructions) = crate::display::history_filter::scheduled_instructions(&text)
    {
        role = "Hẹn giờ";
        text = instructions;
    }
    if role == "Bạn"
        && let Some(typed) = imported::user_text(&text)
    {
        text = typed;
    }
    if role == "Codex" {
        text = crate::display::history_filter::assistant_prose(&text);
    }
    let images = if role == "Bạn" {
        content
            .iter()
            .filter(|part| crate::transport::media_host::inline_url(part).is_some())
            .count()
    } else {
        0
    };
    let mut files = Vec::new();
    let mut local_videos = Vec::new();
    if role == "Bạn"
        && text
            .trim_start()
            .starts_with("# Files mentioned by the user:")
    {
        if let Some((header, request)) = text.split_once("## My request:") {
            // Never put these local references in the PeerLink wire response.
            local_videos = header
                .lines()
                .filter_map(|line| line.strip_prefix("## ")?.split_once(": "))
                .filter(|(name, path)| {
                    let p = std::path::Path::new(path);
                    p.file_name().and_then(|s| s.to_str()) == Some(*name)
                        && matches!(
                            p.extension()
                                .and_then(|s| s.to_str())
                                .unwrap_or("")
                                .to_ascii_lowercase()
                                .as_str(),
                            "mp4" | "m4v" | "mov" | "webm" | "ogv"
                        )
                })
                .take(6)
                .map(|(_, path)| path.to_owned())
                .collect();
            files = header
                .lines()
                .filter_map(|line| line.strip_prefix("## ")?.split_once(": "))
                .map(|(name, _)| name.chars().take(256).collect::<String>())
                .filter(|name| images == 0 || !crate::transport::media_host::clipboard_name(name))
                .collect();
            text = request.trim().to_owned();
        }
    }
    if images > 0 {
        text = text
            .lines()
            .filter(|line| !crate::transport::media_host::clipboard_name(line.trim()))
            .collect::<Vec<_>>()
            .join("\n");
    }
    let media = content.iter().find_map(|part| {
        let part_type = part["type"].as_str()?;
        let kind = if part_type == "video"
            || part["mime_type"]
                .as_str()
                .unwrap_or("")
                .starts_with("video/")
        {
            "video"
        } else if part_type == "image"
            || part["mime_type"]
                .as_str()
                .unwrap_or("")
                .starts_with("image/")
        {
            "image"
        } else {
            return None;
        };
        let label = part["filename"]
            .as_str()
            .or_else(|| part["url"].as_str())
            .unwrap_or("Đính kèm");
        Some((kind.to_owned(), label.to_owned()))
    });
    let trimmed = text.trim_start();
    if (text.trim().is_empty() && images == 0 && files.is_empty())
        || role == "Bạn"
            && [
                "<codex_internal_context",
                "<environment_context>",
                "# AGENTS.md instructions",
                "<permissions instructions>",
                "<external_goal_objective>",
                "Another language model started to solve this problem and produced a summary of its thinking process.",
                // Written by Claude Code in sessions imported from it.
                "This session is being continued from a previous conversation that ran out of context.",
                "<task-notification>",
            ]
            .iter()
            .any(|prefix| trimmed.starts_with(prefix))
    {
        return None;
    }
    let text = if text.chars().count() > 200_000 {
        format!("{}\n…", text.chars().take(200_000).collect::<String>())
    } else {
        text
    };
    let (media_kind, mut media_label) = media.unwrap_or_default();
    if media_kind.is_empty() {
        media_label = serde_json::json!({"at": record["timestamp"],"images":images,"files":files,"source_pos":source_pos,"local_videos":local_videos,"message_id":p["id"]}).to_string();
    }
    Some((role.to_owned(), text, media_kind, media_label))
}

/// Keep one reader per open desktop chat. Partial JSONL records stay
/// unconsumed until the producer writes a newline.
pub struct Rollout {
    file: File,
    offset: u64,
    actions: actions::Actions,
    imported: imported::Imported,
    last_prose: Option<(u64, Row)>,
    claude: bool,
    /// The Claude session read here, and the history it wrote when opened.
    follows: Option<(String, PathBuf)>,
}
impl Rollout {
    /// Resolve through the same validated catalog as the desktop reader.
    pub(crate) fn source_path(id: &str) -> Option<PathBuf> {
        catalog_path(id)
    }
    /// Whether a history is so long that only its recent part is read.
    pub(crate) fn only_recent(path: &Path) -> bool {
        let name = path.file_stem().and_then(|name| name.to_str());
        (name.is_some_and(uuid) || claude::of_worker(path)) && claude::start(path) > 0
    }
    /// The file read here, when its session can come to write another.
    pub fn followed(&self) -> Option<&Path> {
        self.follows.as_ref().map(|(_, path)| path.as_path())
    }
    /// When the newest turn boundary read so far was written.
    pub(crate) fn edge(&self) -> Option<i64> {
        self.actions.edge()
    }
    pub(crate) fn byte_offset(&self) -> u64 {
        self.offset
    }
    pub(crate) fn cache_bytes(&self) -> usize {
        self.actions.cache_bytes()
            + self.imported.cache_bytes()
            + self.last_prose.as_ref().map_or(0, |(_, row)| {
                row.0.capacity() + row.1.capacity() + row.2.capacity() + row.3.capacity()
            })
    }
    pub(crate) fn source_created(&self) -> Option<std::time::SystemTime> {
        self.file.metadata().ok()?.created().ok()
    }

    pub fn open(id: &str) -> Option<Self> {
        let path = Self::source_path(id)?;
        let name = path.file_stem().and_then(|name| name.to_str());
        let claude = name.is_some_and(uuid) || claude::of_worker(&path);
        let blank = claude::blank().is_some_and(|blank| blank == path);
        Some(Self {
            offset: if claude { claude::start(&path) } else { 0 },
            file: File::open(&path).ok()?,
            claude,
            follows: (claude || blank).then(|| (id.to_owned(), path)),
            actions: actions::Actions::for_thread(id),
            imported: Default::default(),
            last_prose: None,
        })
    }
    /// An unindexed first paint for large remote conversations. Do not call
    /// earlier() here: searching for N visible rows has no byte bound when
    /// the tail is dominated by large media, compaction or bookkeeping.
    /// This reader is consumed; its partial parser can never enter the cache.
    pub(crate) fn preview_tail(mut self, budget: usize) -> Option<Vec<Row>> {
        let end = self.file.metadata().ok()?.len();
        let low = end.saturating_sub(budget as u64);
        self.file.seek(SeekFrom::Start(low)).ok()?;
        let mut block = vec![0; (end - low) as usize];
        self.file.read_exact(&mut block).ok()?;
        // An incomplete final record may be a compaction concealing the
        // preceding message. Defer to the authoritative parser in that case.
        if block.last() != Some(&b'\n') {
            return None;
        }
        let start = if low == 0 {
            0
        } else {
            low + memchr::memchr(b'\n', &block)? as u64 + 1
        };
        if start >= end {
            return None;
        }
        drop(block);
        self.offset = start;
        let rows = self.read_to(end - start);
        (self.offset == end && !rows.is_empty()).then_some(rows)
    }
    /// Read whole records backwards, bounded by the current page boundary.
    /// A preceding partial record belongs to the next page, never to both.
    pub fn earlier(&mut self, before: &mut u64) -> std::io::Result<Vec<Row>> {
        let mut result = Vec::new();
        while *before > 0 && result.len() < 40 {
            let end = *before;
            let mut edge = end.saturating_sub(65536);
            let start = loop {
                let at = edge.saturating_sub(65536);
                self.file.seek(SeekFrom::Start(at))?;
                let mut block = vec![0; (edge - at) as usize];
                self.file.read_exact(&mut block)?;
                if let Some(pos) = memchr::memrchr(b'\n', &block) {
                    break at + pos as u64 + 1;
                }
                if at == 0 {
                    break 0;
                }
                edge = at;
            };
            let next = self.offset;
            self.offset = start;
            let mut page = self.read_to(end - start);
            let read = self.offset;
            self.offset = next;
            if read != end {
                return Err(std::io::Error::other("history changed while paging"));
            }
            *before = start;
            page.append(&mut result);
            result = page;
        }
        Ok(result)
    }
    pub(crate) fn complete_boundary(&mut self) -> std::io::Result<u64> {
        let len = self.file.metadata()?.len();
        last_complete(&mut self.file, len)
    }
    pub fn tail_boundary(&mut self) -> std::io::Result<u64> {
        self.offset = self.complete_boundary()?;
        Ok(self.offset)
    }
    /// The history a Claude session writes now, if no longer this one: it gets
    /// its first with the first words, and another when its context is cleared.
    pub fn moved(&self) -> Option<Self> {
        let (id, path) = self.follows.as_ref()?;
        let now = Self::source_path(id).filter(|now| now != path);
        now.and_then(|_| Self::open(id))
    }
    pub fn next_batch(&mut self) -> Vec<Row> {
        let mut rows = self.read_to(u64::MAX);
        self.actions.receipts.refresh(&mut rows);
        rows
    }
    fn read_to(&mut self, limit: u64) -> Vec<Row> {
        self.read_impl::<true>(limit)
    }
    fn read_impl<const FAST: bool>(&mut self, limit: u64) -> Vec<Row> {
        if self
            .last_prose
            .as_ref()
            .is_some_and(|(edge, _)| *edge != self.offset)
        {
            self.last_prose = None;
        }
        if self.file.seek(SeekFrom::Start(self.offset)).is_err() {
            return vec![];
        }
        // Rollouts can contain multi-MiB image and compaction records.
        // Amortize file reads across payloads without retaining the buffer on idle polls.
        let mut lines = BufReader::with_capacity(128 * 1024, (&self.file).take(limit));
        let mut out = Vec::new();
        let mut buf = Vec::new();
        let first = self.offset;
        self.imported.start_page(first);
        loop {
            buf.clear();
            let source_pos = self.offset;
            if FAST
                && lines
                    .fill_buf()
                    .is_ok_and(|b| bookkeeping(&b[..b.len().min(512)]))
            {
                let Ok((used, true)) = crate::transport::media_host::discard(&mut lines, 0) else {
                    break;
                };
                self.offset += used;
                continue;
            }
            let Ok((n, complete)) = history_record(&mut lines, &mut buf) else {
                break;
            };
            if n == 0 || !complete {
                break;
            }
            self.offset += n;
            if self.claude {
                if !claude::shown(&buf) {
                    continue;
                }
                let Ok(line) = serde_json::from_slice::<Value>(&buf) else {
                    continue;
                };
                for record in claude::records(&line) {
                    if record["type"] == "event_msg" {
                        self.actions.turn_edge(&record, &mut out);
                        continue;
                    }
                    self.actions.source = Some(source_pos);
                    if !self.actions.process(&record, &mut out) {
                        out.extend(message(&record, source_pos));
                    }
                }
                continue;
            }
            if is_handoff(&buf, out.last()) {
                out.pop();
                self.last_prose = None;
                continue;
            }
            if out.is_empty()
                && self
                    .last_prose
                    .as_ref()
                    .is_some_and(|(_, row)| is_handoff(&buf, Some(row)))
            {
                if let Some((_, (_, _, _, metadata))) = self.last_prose.take() {
                    out.push(("".into(), "".into(), "history_remove".into(), metadata));
                }
                continue;
            }
            // Only parse bounded display records, including tool calls/results.
            if FAST
                && buf.len() == 1024 * 1024
                && n > buf.len() as u64
                && memchr::memmem::find(&buf[..256], br#""type":"compacted","payload":{"message":"#)
                    .is_some()
            {
                // Already compared the summary above. The truncated replacement
                // history cannot be a complete JSON record.
                continue;
            }
            if boundary(&buf[..buf.len().min(512)]).is_some() {
                if let Ok(record) = serde_json::from_slice::<Value>(&buf) {
                    self.actions.turn_edge(&record, &mut out);
                }
                continue;
            }
            if buf.len() > 4 * 1024 * 1024
                || ![
                    b"\"message\"".as_slice(),
                    b"\"function_call",
                    b"\"custom_tool_call",
                    b"\"web_search_call\"",
                    b"\"agent_message\"",
                    b"\"agent_status",
                    b"\"collaboration_message\"",
                    b"\"item_completed\"",
                ]
                .iter()
                .any(|needle| memchr::memmem::find(&buf, needle).is_some())
            {
                continue;
            }
            let Ok(line) = std::str::from_utf8(&buf) else {
                continue;
            };

            let Ok(mut record) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let imported = self.imported.record(&record, source_pos);
            for (output, at) in self.imported.ready() {
                self.actions.source = Some(at);
                self.actions.process(&output, &mut out);
            }
            self.actions.source = Some(source_pos);
            match imported {
                Some(Some(tool)) => record = tool,
                Some(None) => continue,
                None => {}
            }
            if self.actions.process(&record, &mut out) {
                continue;
            }
            out.extend(message(&record, source_pos));
        }
        self.imported.end_page(first, self.offset);
        for (output, at) in self.imported.ready() {
            self.actions.source = Some(at);
            self.actions.process(&output, &mut out);
        }
        self.actions.source = None;
        self.actions.end_page();
        // A backwards page can end between the generated message and the
        // compacted record. Look past usage bookkeeping without consuming it.
        if limit != u64::MAX && out.last().is_some_and(|r| r.0 == "Codex" && r.2.is_empty()) {
            drop(lines);
            if self.file.seek(SeekFrom::Start(self.offset)).is_ok() {
                let mut lookahead = BufReader::new((&mut self.file).take(1024 * 1024));
                for _ in 0..8 {
                    buf.clear();
                    if lookahead.read_until(b'\n', &mut buf).unwrap_or(0) == 0 {
                        break;
                    }
                    if is_handoff(&buf, out.last()) {
                        out.pop();
                        break;
                    }
                    if memchr::memmem::find(
                        &buf[..buf.len().min(160)],
                        br#""type":"response_item""#,
                    )
                    .is_some()
                    {
                        break;
                    }
                }
            }
        }
        if let Some(last) = out.iter().rev().find(|row| row.2 != "history_remove") {
            self.last_prose =
                (last.0 == "Codex" && last.2.is_empty()).then(|| (self.offset, last.clone()));
        } else if self.last_prose.is_some() && out.is_empty() {
            if let Some((edge, _)) = self.last_prose.as_mut() {
                *edge = self.offset;
            }
        }
        out
    }
}

/// Only display metadata crosses PeerLink. Never return request bodies or headers.
/// Where Codex's chats worked and what each is called, latest first.
pub fn chat_folders() -> Vec<(String, String)> {
    let read = || {
        let db = quota_ro(&home().join("state_5.sqlite"))?;
        let mut query = db
            .prepare("SELECT cwd,coalesce(nullif(name,''),substr(title,1,90),'') FROM threads WHERE archived=0 AND coalesce(thread_source,'')<>'subagent' AND source NOT IN ('exec','cli') AND source NOT LIKE '{%' ORDER BY updated_at DESC LIMIT 200")
            .ok()?;
        let rows = query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .ok()?;
        Some(rows.flatten().collect())
    };
    read().unwrap_or_default()
}

pub fn request_page(request: &Value) -> Result<Value, String> {
    use serde_json::json;
    let id = request["account"]
        .as_str()
        .filter(|v| !v.is_empty() && v.len() <= 256)
        .ok_or("Thiếu mã tài khoản")?;
    let reverse = request["reverse"] == true;
    let cursor = match (request.get("before_stamp"), request.get("before_id")) {
        (None, None) if reverse => (i64::MIN, i64::MIN),
        (None, None) => (i64::MAX, i64::MAX),
        (Some(t), Some(k)) => (
            t.as_i64().ok_or("Sai thời gian")?,
            k.as_i64().ok_or("Sai mã yêu cầu")?,
        ),
        _ => return Err("Thiếu vị trí trang".into()),
    };
    let profile = home();
    let tools = profile
        .parent()
        .ok_or("Thiếu thư mục tài khoản")?
        .join(".cockpit_tools");
    let registry =
        quota_ro(&tools.join("codex_accounts.sqlite")).ok_or("Chưa có danh sách tài khoản")?;
    if registry
        .query_row(
            "SELECT 1 FROM summaries WHERE account_id=? LIMIT 1",
            [id],
            |_| Ok(()),
        )
        .is_err()
    {
        return Err("Không tìm thấy tài khoản".into());
    }
    let db =
        quota_ro(&tools.join("codex_local_access_logs.sqlite")).ok_or("Chưa có nhật ký yêu cầu")?;
    let state = quota_ro(&profile.join("state_5.sqlite"));
    let mut names = HashMap::<String, String>::new();
    let narrow = if request["only"] == true {
        " AND NOT (coalesce(r.success,0)=1 AND coalesce(r.http_status,0) BETWEEN 200 AND 299 AND coalesce(r.error_category,'')='')"
    } else {
        ""
    };
    let (past, way) = if reverse { (">", "ASC") } else { ("<", "DESC") };
    let mut q=db.prepare(&format!("SELECT r.timestamp,r.id,coalesce(d.client_thread_id,''),coalesce(r.model_id,''),coalesce(r.http_status,0),r.success,coalesce(r.error_category,''),r.latency_ms,strftime('%H:%M:%S · %d/%m',r.timestamp/1000,'unixepoch','localtime') FROM request_logs r LEFT JOIN request_display_summaries d ON d.log_id=r.id WHERE r.account_id=? AND (r.timestamp,r.id){past}(?,?){narrow} ORDER BY r.timestamp {way},r.id {way} LIMIT 100")).map_err(|_|"Không đọc được nhật ký")?;
    let rows=q.query_map(rusqlite::params![id,cursor.0,cursor.1],|r|{
        let thread=r.get::<_,String>(2)?;
        let chat=names.entry(thread.clone()).or_insert_with(||{
            if thread.is_empty(){return "Chưa xác định phiên".into();}
            let short=thread.get(thread.len().saturating_sub(8)..).unwrap_or(&thread);
            state.as_ref().and_then(|db|db.query_row("SELECT CASE WHEN thread_source='subagent' THEN 'Agent' WHEN source IN ('exec','cli') THEN 'CLI' ELSE 'Phiên' END,coalesce(CASE WHEN thread_source='subagent' THEN nullif(agent_nickname,'') END,nullif(name,''),nullif(substr(title,1,90),''),''),coalesce(name,''),coalesce(source,'') FROM threads WHERE id=?",[&thread],|r|{
                let kind=r.get::<_,String>(0)?;
                let mut name=r.get::<_,String>(1)?;
                if kind=="Agent" {
                    name=crate::session_index::agent_from_source(&r.get::<_,String>(2)?,&r.get::<_,String>(3)?,&name);
                }
                Ok(if name.is_empty()||name.starts_with("/root"){format!("{kind} {short}")}else if kind=="Phiên"{name}else{format!("{kind} · {name}")})
            }).ok()).unwrap_or_else(||format!("Phiên {short}"))
        });
        let code=r.get::<_,i64>(4)?;
        let error=r.get::<_,String>(6)?;
        let mut detail=crate::display::model_label(&r.get::<_,String>(3)?);
        if let Some(ms)=r.get::<_,Option<i64>>(7)?.filter(|ms|*ms>0){detail.push_str(&format!(" · {}",crate::display::latency(ms)));}
        if !error.is_empty(){detail.push_str(&format!(" · {}",crate::display::request_error(&error)));}
        Ok(json!({"stamp":r.get::<_,i64>(0)?,"rowid":r.get::<_,i64>(1)?,"account":id,"time":r.get::<_,String>(8)?,"chat":chat,"detail":detail,"code":if code==0{"—".into()}else{code.to_string()},"ok":r.get::<_,bool>(5).unwrap_or(false)&&(200..300).contains(&code)&&error.is_empty()}))
    }).map_err(|_|"Không truy vấn được nhật ký")?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_|"Không đọc được trang yêu cầu")?;
    Ok(json!({"requests":rows}))
}

/// Requests by hour or day, by whose they are and by model.
pub fn statistics(request: &Value) -> Result<Value, String> {
    let days = request["days"]
        .as_i64()
        .filter(|d| matches!(d, 1 | 7 | 30))
        .ok_or("Khoảng thời gian không hợp lệ")?;
    let until = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "Sai đồng hồ")?
        .as_millis() as i64;
    let part = if days == 1 { "%Y-%m-%d %H" } else { "%Y-%m-%d" };
    // Whole hours or days of this computer's clock, today's last.
    let now = crate::when::local(until / 1000);
    let axis: Vec<String> = (0..if days == 1 { 24 } else { days })
        .rev()
        .map(|back| {
            let step = if days == 1 {
                chrono::Duration::hours(back)
            } else {
                chrono::Duration::days(back)
            };
            (now - step).format(part).to_string()
        })
        .collect();
    let since = {
        use chrono::Timelike;
        let into = i64::from(now.minute() * 60 + now.second());
        let into = if days == 1 {
            into + 23 * 3600
        } else {
            into + i64::from(now.hour()) * 3600 + (days - 1) * 86_400
        };
        until - until % 1000 - into * 1000
    };
    let codex = home()
        .parent()
        .and_then(|p| quota_ro(&p.join(".cockpit_tools/codex_local_access_logs.sqlite")))
        .ok_or_else(|| "Không có nhật ký".to_owned())
        .and_then(|db| codex_usage(&db, since, until, part).map_err(|e| e.to_string()));
    let (store, reading) = crate::claude_usage::store();
    let claude = store
        .and_then(|path| quota_ro(&path))
        .ok_or("Không có nhật ký")
        .and_then(|db| {
            usage_cells(
                &db,
                "SELECT at AS timestamp,model AS model_id,1 AS n,failed,tokens FROM calls WHERE at BETWEEN ?1 AND ?2",
                &[since, until],
                part,
            )
            .map_err(|_| "Không đọc được nhật ký")
        });
    if let (Err(error), Err(_), None) = (&codex, &claude, reading) {
        return Err(error.clone());
    }
    let mut cells = Vec::new();
    for (owner, rows) in [
        ("codex", codex.unwrap_or_default()),
        ("claude", claude.unwrap_or_default()),
    ] {
        cells.extend(rows.into_iter().map(|(at, model, count, failed, tokens)| {
            serde_json::json!([at, owner, model, count, failed, tokens])
        }));
    }
    Ok(serde_json::json!({"now":until / 1000,"axis":axis,"cells":cells,"reading":reading}))
}

type UsageCell = (String, String, i64, i64, i64);
fn usage_cells(
    db: &Connection,
    source: &str,
    params: &[i64],
    part: &str,
) -> rusqlite::Result<Vec<UsageCell>> {
    db.prepare(&format!(
        "SELECT strftime('{part}',timestamp/1000,'unixepoch','localtime'),
                coalesce(nullif(model_id,''),'Không rõ'),sum(n),sum(failed),
                coalesce(sum(tokens),0) FROM ({source}) GROUP BY 1,2"
    ))?
    .query_map(rusqlite::params_from_iter(params), |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    })?
    .collect()
}

fn codex_usage(
    db: &Connection,
    since: i64,
    until: i64,
    part: &str,
) -> rusqlite::Result<Vec<UsageCell>> {
    let tx = db.unchecked_transaction()?;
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
    let params = [since, until, start, end];
    usage_cells(&tx, &source, &params[..if complete { 4 } else { 2 }], part)
}

/// Shared classification for the inventory and paired notification feeds.
pub(crate) fn session_kind(origin: &str, source: &str, parent: &str) -> &'static str {
    if origin == "subagent" || !parent.is_empty() {
        "Agent"
    } else if matches!(source, "exec" | "cli") {
        "CLI"
    } else {
        "Desktop"
    }
}

#[cfg(test)]
mod quota_snapshot_tests {
    use super::*;

    struct Profile(PathBuf);
    impl Profile {
        fn new() -> Self {
            let root = std::env::temp_dir()
                .join(format!("claudex-quota-snapshot-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(root.join(".cockpit_tools")).unwrap();
            std::fs::create_dir_all(root.join(".cockpit-smart-reset")).unwrap();
            Self(root)
        }
    }
    impl Drop for Profile {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn desktop_snapshot_reads_inputs_once_and_shares_history_overlay() {
        let profile = Profile::new();
        let tools = profile.0.join(".cockpit_tools");
        let registry = Connection::open(tools.join("codex_accounts.sqlite")).unwrap();
        registry.execute_batch("CREATE TABLE summaries(account_id TEXT); INSERT INTO summaries VALUES('short'),('weekly');").unwrap();
        let now = 1_700_000_000;
        let meta = serde_json::json!({"accounts":{
            "short":{"email":"Z Short","hourly_percentage":25,"weekly_percentage":30,"usage_updated_at":now-5,"auth_error":false,"auth_http_status":200,"auth_checked_at":now},
            "weekly":{"email":"A Weekly","hourly_window_present":false,"weekly_percentage":10,"usage_updated_at":now,"auth_error":false,"auth_http_status":200,"auth_checked_at":now}
        }});
        std::fs::write(
            profile.0.join(".cockpit-smart-reset/accounts_meta.json"),
            meta.to_string(),
        )
        .unwrap();
        let history = Connection::open(tools.join("codex-quota-history-v1.sqlite")).unwrap();
        history.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE quota_samples(account_id TEXT,observed_at INTEGER,short_remaining INTEGER,weekly_remaining INTEGER);").unwrap();
        history
            .execute(
                "INSERT INTO quota_samples VALUES('short',?1,70,40)",
                [now * 1000],
            )
            .unwrap();
        let reads = std::cell::Cell::new(0);
        let (accounts, summary) = desktop_quota_snapshot_from(Some(&profile.0), now, |path, at| {
            reads.set(reads.get() + 1);
            quota_inputs(path, at)
        });
        assert_eq!(reads.get(), 1);
        assert_eq!(accounts["now"], now);
        assert_eq!(accounts["accounts"][0]["name"], "A Weekly");
        assert_eq!(
            accounts["accounts"][0]["quota"],
            serde_json::json!([null, 10.0])
        );
        assert_eq!(
            accounts["accounts"][1]["quota"],
            serde_json::json!([70.0, 40.0])
        );
        assert_eq!(
            summary,
            (
                "70%".into(),
                "50%".into(),
                "—".into(),
                "0".into(),
                "140%".into()
            )
        );
        let (ids, data) = quota_inputs(&profile.0, now).unwrap();
        assert_eq!(accounts, account_reply_from_inputs(&ids, &data, now));
        assert_eq!(
            summary,
            quota_summary_from_values(quota_values_from_inputs(&profile.0, &ids, &data, now))
        );
    }

    #[test]
    fn account_projection_keeps_its_distinct_freshness_and_has_no_rate_side_effect() {
        let profile = Profile::new();
        let now = 1_700_000_000;
        let ids = vec!["missing-stamp".into()];
        let data = serde_json::json!({"missing-stamp":{"email":"Fixture","hourly_percentage":12,"weekly_percentage":20,"auth_error":false,"auth_checked_at":now}});
        let reply = account_reply_from_inputs(&ids, &data, now);
        assert_eq!(
            reply["accounts"][0]["quota"],
            serde_json::json!([null, null])
        );
        assert!(
            !profile
                .0
                .join("AppData/Local/Claudex/quota_history.sqlite")
                .exists()
        );
        let values = quota_values_from_inputs(&profile.0, &ids, &data, now);
        assert_eq!(values.reported_hours, Some(12.));
        assert_eq!(values.hours, Some(12.));
        assert_eq!(values.week, Some(20.));
    }

    #[test]
    fn plan_amounts_apply_once_after_window_caps_and_only_to_active_claude() {
        let profile = Profile::new();
        let now = 1_700_000_000;
        let ids = vec!["base".into(), "five".into(), "twenty".into()];
        let row = |plan: &str, h: i64, w: i64| serde_json::json!({"email":"fixture@example.test","plan":plan,"hourly_percentage":h,"weekly_percentage":w,"auth_error":false,"auth_checked_at":now,"usage_updated_at":now});
        let data = serde_json::json!({"base":row("Pro",100,100),"five":row("5x",100,100),"twenty":row("20x",50,60)});
        let values = quota_values_from_inputs(&profile.0, &ids, &data, now);
        assert_eq!(values.reported_hours, Some(1600.));
        assert_eq!(values.hours, Some(1600.));
        assert_eq!(values.week, Some(1800.));
        let reply = account_reply_from_inputs(&ids, &data, now);
        let big = reply["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == "twenty")
            .unwrap();
        assert_eq!(big["quota_units"], 20);
        assert_eq!(big["quota"][0].as_f64(), Some(50.));
        let capped = serde_json::json!({"five":row("5x",100,2)});
        assert_eq!(
            quota_values_from_inputs(&profile.0, &["five".into()], &capped, now).hours,
            Some(70.)
        );
        for (plan, units) in [("Max", 5.), ("Ultra", 10.)] {
            let rows = [
                serde_json::json!({"id":"primary","plan":plan,"current":true,"at":now,"quota":[50,100]}),
                serde_json::json!({"id":"other","plan":"Ultra","current":false,"at":now,"quota":[100,100]}),
            ];
            let (ids, obs) = claude_inputs(&rows);
            let balance = claude_balance(&profile.0, &ids, &obs, now);
            assert_eq!(balance.hours, Some(50. * units));
            assert_eq!(balance.week, Some(100. * units));
        }
    }

    #[test]
    fn registry_tier_is_used_when_the_reset_cache_lacks_a_specific_plan() {
        let profile = Profile::new();
        let db = Connection::open(profile.0.join(".cockpit_tools/codex_accounts.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE summaries(account_id TEXT,plan_type TEXT); INSERT INTO summaries VALUES('a','pro-lite'),('b','pro'),('c','pro-20x')").unwrap();
        std::fs::write(
            profile.0.join(".cockpit-smart-reset/accounts_meta.json"),
            r#"{"a":{"plan":"pro"},"b":{"plan":"pro-20x"},"c":{}}"#,
        )
        .unwrap();
        let (_, data) = quota_inputs(&profile.0, 100).unwrap();
        for (id, units) in [("a", 5), ("b", 20), ("c", 20)] {
            assert_eq!(crate::pools::quota_units(&data[id], false), units);
        }
    }

    #[test]
    fn a_nearly_spent_week_limits_the_five_hour_total() {
        let profile = Profile::new();
        let now = 1_700_000_000;
        let ids = vec!["full".into(), "spent".into(), "broken".into()];
        let row = |week: i64, error: bool| serde_json::json!({"hourly_percentage":100,"weekly_percentage":week,"auth_error":error,"auth_checked_at":now});
        let data =
            serde_json::json!({"full":row(80,false),"spent":row(2,false),"broken":row(1,true)});
        let values = quota_values_from_inputs(&profile.0, &ids, &data, now);
        assert_eq!(values.reported_hours, Some(121.));
        assert_eq!(values.hours, Some(114.));
    }

    #[test]
    fn desktop_snapshot_unavailable_and_empty_keep_remote_contracts() {
        let profile = Profile::new();
        let (error, unknown) = desktop_quota_snapshot_from(Some(&profile.0), 10, |_, _| None);
        assert_eq!(
            error,
            serde_json::json!({"error":"Không đọc được tài khoản"})
        );
        assert_eq!(
            unknown,
            ("—".into(), "—".into(), "—".into(), "—".into(), "—".into())
        );
        let (empty, summary) = desktop_quota_snapshot_from(Some(&profile.0), 10, |_, _| {
            Some((vec![], serde_json::json!({})))
        });
        assert_eq!(empty, serde_json::json!({"now":10,"accounts":[]}));
        assert_eq!(summary, unknown);
        let absent = desktop_quota_snapshot_from(None, 10, |_, _| panic!("no profile, no read"));
        assert_eq!(absent, (error, unknown));
    }

    #[test]
    fn quota_source_stamp_tracks_presence_size_mtime_and_profile_identity() {
        let profile = Profile::new();
        let original = quota_source_stamp_for(Some(&profile.0));
        assert_eq!(original, quota_source_stamp_for(Some(&profile.0)));
        assert_ne!(
            original,
            quota_source_stamp_for(Some(&profile.0.join("other")))
        );
        assert_ne!(original, quota_source_stamp_for(None));
        assert_eq!(original.len(), 7);
        for (path, _) in &original {
            let before = quota_source_stamp_for(Some(&profile.0));
            std::fs::write(path, b"a").unwrap();
            let created = quota_source_stamp_for(Some(&profile.0));
            assert_ne!(created, before);
            std::fs::write(path, b"ab").unwrap();
            let grown = quota_source_stamp_for(Some(&profile.0));
            assert_ne!(grown, created);
            File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(
                    std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000),
                ))
                .unwrap();
            assert_ne!(grown, quota_source_stamp_for(Some(&profile.0)));
            std::fs::remove_file(path).unwrap();
            assert_eq!(before, quota_source_stamp_for(Some(&profile.0)));
        }
    }

    #[test]
    fn quota_source_stamp_detects_uncheckpointed_sqlite_wal_commit() {
        let profile = Profile::new();
        for name in ["codex_accounts.sqlite", "codex-quota-history-v1.sqlite"] {
            let path = profile.0.join(".cockpit_tools").join(name);
            let db = Connection::open(&path).unwrap();
            db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE fixture(value INTEGER); PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
            let before = quota_source_stamp_for(Some(&profile.0));
            let base = std::fs::read(&path).unwrap();
            db.execute("INSERT INTO fixture VALUES(1)", []).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), base);
            assert_ne!(quota_source_stamp_for(Some(&profile.0)), before);
        }
    }
}

#[cfg(test)]
mod handoff_tests {
    use super::*;

    fn ask(turn: &str, item: &str) -> Value {
        json!({"type":"event_msg","payload":{"type":"item_completed","thread_id":"chat",
            "turn_id":turn,"item":{"id":item,"type":"AgentMessage","delivery":"async",
            "questions":[{"title":"Which address?"}]}}})
    }

    #[test]
    fn desktop_retires_midturn_prompt_on_completion_not_on_an_unrelated_message() {
        use std::io::Write;
        let path =
            std::env::temp_dir().join(format!("claudex-card-{}.jsonl", uuid::Uuid::new_v4()));
        let chat = Session {
            id: "chat".into(),
            path: path.clone(),
            kind: "Desktop".into(),
            title: String::new(),
            task: String::new(),
            updated: 0,
            claude: None,
        };
        let mut file = File::create(&path).unwrap();
        writeln!(file, "{}", ask("t", "q")).unwrap();
        let mut state = Questions::default();
        let refresh = |q: &mut Questions| q.update(&chat, rollout_stamp(&path).unwrap()).unwrap();
        refresh(&mut state);
        let key = identity(&state.cards[0]);
        for part in [
            json!({"type":"input_image","image_url":"data:image/png;base64,AAAA"}),
            json!({"type":"input_text","text":"unrelated"}),
        ] {
            writeln!(
                file,
                "{}",
                json!({"type":"response_item","payload":{"type":"message",
                "role":"user","content":[part]}})
            )
            .unwrap();
            refresh(&mut state);
            assert_eq!(state.open.len(), 1);
        }
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"t"}})
        )
        .unwrap();
        writeln!(file, "{}", ask("t", "late")).unwrap();
        drop(file);
        for mut q in [state, Questions::default()] {
            refresh(&mut q);
            assert!(q.open.is_empty());
            assert_eq!(q.cards.len(), 1);
            assert_eq!(q.cards[0]["draft_only"], true);
            assert_eq!(identity(&q.cards[0]), key);
            q.observe(
                &json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"next"}}),
                "chat",
            );
            assert!(q.cards.is_empty());
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn desktop_reply_only_closes_the_matching_question() {
        let mut state = Questions::default();
        state.observe(&ask("t", "q"), "chat");
        state.observe(&ask("t", "other"), "chat");
        let reply = json!({"questionItemId":state.cards[0]["params"]["questions"][0]["id"],"question":"Which address?","answer":"ok"});
        let msg = json!({"type":"event_msg","payload":{"type":"user_message","message":format!("{REPLY_START}{reply}{REPLY_END}")}});
        state.observe(&msg, "chat");
        assert_eq!(state.open.len(), 1);
        assert!(state.open.iter().next().unwrap().contains("other"));
        state.observe(
            &json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"old"}}),
            "chat",
        );
        assert_eq!(state.open.len(), 1);
    }

    #[test]
    fn native_peer_message_id_before_role_still_updates_the_activity_clock() {
        let prefix=br#"{"timestamp":"2026-12-28T10:53:20.154Z","type":"response_item","payload":{"type":"message","id":"msg_example","role":"user","content":[]}}"#;
        assert_eq!(action_time(prefix), record_time(prefix));
        assert!(action_time(prefix).is_some());
    }

    #[test]
    fn a_killed_terminal_turn_is_not_kept_alive_by_the_desktop_server() {
        let both = Engines::of(Some(vec![(100, true), (500, false)]));
        assert_eq!(both.owning("Desktop"), Some(100));
        assert_eq!(both.owning("Agent"), Some(100));
        assert_eq!(both.owning("CLI"), Some(500));
        let server = Engines::of(Some(vec![(100, true)]));
        assert_eq!(server.owning("CLI"), Some(i64::MAX));
        assert_eq!(Engines::of(None).owning("CLI"), None);
        assert!(is_server(
            r#""C:\\x y\\codex.exe" -c a=b app-server --analytics-default-enabled -c d=e"#
        ));
        assert!(!is_server(r"C:\bin\codex.exe app-server"));
        assert!(!is_server("codex exec fix the app-server-test"));
    }

    #[test]
    fn a_listed_path_appears_soon_after_its_file_does() {
        let path = std::env::temp_dir().join(format!("claudex-listed-{}", uuid::Uuid::new_v4()));
        let raw = path.to_str().unwrap();
        assert!(listed_path(raw).is_none());
        std::fs::write(&path, "x").unwrap();
        let start = std::time::Instant::now();
        while listed_path(raw).is_none() {
            assert!(start.elapsed().as_secs() < 5);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        std::fs::remove_file(&path).unwrap();
    }
    use std::io::Write;

    #[test]
    fn skip_only_known_headers_and_retry_an_unfinished_tail() {
        let prefix = r#"{"timestamp":"2026-12-22T00:00:00.000Z","ordinal":86,"type":"event_msg","payload":{"type":"item_completed","thread_id":"ab-01","turn_id":"cd-02","item":{"type":""#;
        let known = format!("{prefix}Reasoning\"}}}}}}");
        assert!(bookkeeping(known.as_bytes()));
        for ty in [
            "McpToolCall",
            "SubAgentActivity",
            "Unknown",
            "ReasoningExtra",
        ] {
            assert!(!bookkeeping(format!("{prefix}{ty}\"").as_bytes()));
        }
        assert!(!bookkeeping(prefix.as_bytes()));
        assert!(!bookkeeping(format!(r#"{{"text":{known}}}"#).as_bytes()));
        let path =
            std::env::temp_dir().join(format!("claudex-skip-{}.jsonl", uuid::Uuid::new_v4()));
        let msg = r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"ok"}]}}"#;
        std::fs::write(&path, format!("{known}\n{msg}\n{known}")).unwrap();
        let mut r = reader(File::open(&path).unwrap(), 0);
        let rows = r.next_batch();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            serde_json::from_str::<Value>(&rows[0].3).unwrap()["source_pos"],
            known.len() + 1
        );
        assert_eq!(r.byte_offset(), (known.len() + msg.len() + 2) as u64);
        let mut append = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(append, "\n{msg}").unwrap();
        assert_eq!(r.next_batch().len(), 1);
        assert_eq!(r.byte_offset(), append.metadata().unwrap().len());
        drop((r, append));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "read-only, compare both readers at a fixed edge without logging conversation data"]
    fn live_history_parity() {
        let id = std::env::var("CLAUDEX_HISTORY_BENCH_THREAD").expect("explicit thread ID");
        let mut old = Rollout::open(&id).unwrap();
        let mut new = Rollout::open(&id).unwrap();
        let edge = old.complete_boundary().unwrap();
        let started = std::time::Instant::now();
        let reference = old.read_impl::<false>(edge);
        let elapsed = started.elapsed();
        let started = std::time::Instant::now();
        let candidate = new.read_impl::<true>(edge);
        let optimized = started.elapsed();
        assert_eq!((old.byte_offset(), new.byte_offset()), (edge, edge));
        assert!(!reference.is_empty());
        assert_eq!(reference.len(), candidate.len());
        for (i, (a, b)) in reference.iter().zip(&candidate).enumerate() {
            assert!(a == b, "row {i} differs, contents redacted");
        }
        eprintln!(
            "PARITY bytes={edge} rows={} reference_ms={} optimized_ms={} all_fields_equal=true",
            reference.len(),
            elapsed.as_millis(),
            optimized.as_millis()
        );
    }

    #[test]
    #[ignore = "read-only, list markup names that reach the chat text, never the text itself"]
    fn live_markup_audit() {
        let ids = std::env::var("CLAUDEX_AUDIT_THREADS").expect("comma-separated thread IDs");
        let mark = regex::Regex::new(
            r"</?[A-Za-z][\w-]*(?:[ =/>]|$)|:{1,3}[a-z][\w-]*\{|(?m)^(?:Message Type|Sent by|Heartbeat|Automation)\b[^\n]{0,24}|\x{e200}[a-z]*",
        )
        .unwrap();
        let mut seen = std::collections::BTreeMap::<(String, String), (usize, String)>::new();
        let mut rows = 0;
        for id in ids.split(',') {
            let Some(mut chat) = Rollout::open(id) else {
                continue;
            };
            for (who, text, kind, _) in chat.next_batch() {
                if !kind.is_empty() {
                    continue;
                }
                rows += 1;
                if crate::display::preview_text(&text) != text {
                    continue;
                }
                let (body, parts) = crate::display::prepare_body(&who, &text);
                let prose = if parts.is_empty() {
                    body
                } else {
                    let plain = parts.iter().filter(|part| !part.code);
                    plain.map(|part| &*part.text).collect::<Vec<_>>().join("\n")
                };
                for hit in mark.find_iter(&prose) {
                    let key = (who.clone(), hit.as_str().trim().to_string());
                    let entry = seen.entry(key).or_insert((0, id.into()));
                    entry.0 += 1;
                }
            }
        }
        eprintln!("AUDIT rows={rows}");
        for ((who, name), (count, id)) in seen {
            eprintln!("AUDIT {count}\t{who}\t{name}\t{id}");
        }
    }

    #[test]
    #[ignore = "read-only timing against this machine's own Claude sessions, prints no text"]
    fn live_claude_sessions() {
        let started = std::time::Instant::now();
        let rows = claude::sessions();
        let first = started.elapsed();
        let started = std::time::Instant::now();
        claude::sessions();
        eprintln!("CLAUDE list first={first:?} again={:?}", started.elapsed());
        let started = std::time::Instant::now();
        claude::pulse();
        eprintln!("CLAUDE pulse={:?}", started.elapsed());
        for row in rows.iter().take(14) {
            let started = std::time::Instant::now();
            let mut chat = Rollout::open(&row.id).expect("a listed session opens");
            let mut before = chat.tail_boundary().unwrap();
            let page = chat.earlier(&mut before).unwrap();
            let tail = started.elapsed();
            let mut kinds = std::collections::BTreeMap::<String, usize>::new();
            for (who, _, kind, _) in &page {
                *kinds.entry(format!("{who}/{kind}")).or_default() += 1;
            }
            let started = std::time::Instant::now();
            let all = Rollout::open(&row.id).unwrap().next_batch().len();
            eprintln!(
                "CLAUDE {:?} running={} bytes={} tail={tail:?} all={all} in {:?} {kinds:?}",
                row.host,
                row.since.is_some(),
                row.path.metadata().unwrap().len(),
                started.elapsed()
            );
        }
    }

    #[test]
    fn claude_prose_keeps_exact_message_uuid_for_the_pending_question() {
        let id = "00000000-0000-4000-8000-000000000041";
        let records = claude::records(&serde_json::json!({
            "type":"assistant","uuid":id,"timestamp":"2026-12-28T10:00:00Z",
            "message":{"content":[{"type":"text","text":"Cần bạn quyết việc này."}]}
        }));
        let row = message(&records[0], 73).unwrap();
        let meta: Value = serde_json::from_str(&row.3).unwrap();
        assert_eq!(meta["message_id"], id);
        assert_eq!(meta["source_pos"], 73);
        assert_eq!(row.1, "Cần bạn quyết việc này.");
    }

    fn reader(file: File, offset: u64) -> Rollout {
        Rollout {
            file,
            offset,
            actions: actions::Actions::for_thread("fixture"),
            imported: Default::default(),
            last_prose: None,
            claude: false,
            follows: None,
        }
    }

    #[test]
    fn async_notice_is_one_real_message_in_live_history_and_backwards_pages() {
        // Compact field order as written by Desktop. AgentMessage used to be
        // discarded by the fast reader before the delivery tag could be read.
        let call = r#"{"timestamp":"2026-12-31T04:27:04.514Z","type":"response_item","payload":{"type":"function_call","status":"completed","id":"fc_a","name":"send_message_to_user_async","arguments":"{\"message\":\"Bản gọi\"}","call_id":"call_a"}}"#;
        let event = r#"{"timestamp":"2026-12-31T04:27:04.518Z","type":"event_msg","payload":{"type":"item_completed","thread_id":"ab-01","turn_id":"cd-02","item":{"type":"AgentMessage","id":"call_a","content":[{"type":"Text","text":"Tin đã gửi\nDòng hai"}],"phase":"final_answer","delivery":"async"}}}"#;
        let receipt = r#"{"timestamp":"2026-12-31T04:27:04.681Z","type":"response_item","payload":{"type":"function_call_output","call_id":"call_a","output":"{\"accepted\":true}"}}"#;
        let question_call = r#"{"timestamp":"2026-12-31T04:27:04.514Z","type":"response_item","payload":{"type":"function_call","status":"completed","id":"fc_a","name":"request_user_input_async","arguments":"{\"questions\":[{\"title\":\"Chọn cách nào?\",\"options\":[\"Một\",\"Hai\"]}]}","call_id":"call_a"}}"#;
        let question_event = event.replace(
            "\"delivery\":\"async\"",
            "\"delivery\":\"async\",\"questions\":[{\"title\":\"Chọn cách nào?\",\"options\":[\"Một\",\"Hai\"]}]",
        );
        for (call, event) in [(call, event), (question_call, question_event.as_str())] {
            let chunks = [call, event, receipt].map(|v| format!("{v}\n"));
            let ends = [
                0,
                chunks[0].len(),
                chunks[0].len() + chunks[1].len(),
                chunks.concat().len(),
            ];
            let path =
                std::env::temp_dir().join(format!("claudex-notice-{}.jsonl", uuid::Uuid::new_v4()));
            std::fs::write(&path, chunks.concat()).unwrap();
            assert!(!bookkeeping(event.as_bytes()));
            for pages in [
                vec![(0, 3)],
                vec![(0, 1), (1, 2), (2, 3)],
                vec![(1, 3), (0, 1)],
                vec![(2, 3), (0, 2)],
                vec![(2, 3), (1, 2), (0, 1)],
                vec![(1, 2)],
                vec![(0, 3), (0, 3)],
            ] {
                let mut r = reader(File::open(&path).unwrap(), 0);
                r.actions = actions::Actions::for_thread("ab-01");
                let mut rows = vec![];
                for &(start, end) in &pages {
                    r.offset = ends[start] as u64;
                    rows.extend(r.read_to((ends[end] - ends[start]) as u64));
                }
                assert_eq!(rows.len(), 1, "{pages:?}");
                let (who, text, kind, label) = &rows[0];
                assert_eq!(who, "Codex");
                assert_eq!(text, "Tin đã gửi\nDòng hai", "{pages:?}");
                assert!(kind.is_empty());
                let meta: Value = serde_json::from_str(label).unwrap();
                assert_eq!(meta["message_id"], "call_a");
                assert_eq!(meta["at"], "2026-12-31T04:27:04.518Z");
                assert_eq!(meta["source_pos"], ends[1]);
            }
            // Exercise the public polling and paging entry points too: a file
            // actually grows between polls, including an unfinished event.
            let mut cold = reader(File::open(&path).unwrap(), 0);
            cold.actions = actions::Actions::for_thread("ab-01");
            let expected = cold.next_batch();
            assert_eq!(expected.len(), 1);
            assert!(cold.next_batch().is_empty());
            drop(cold);
            std::fs::write(&path, &chunks[0]).unwrap();
            let mut live = reader(File::open(&path).unwrap(), 0);
            live.actions = actions::Actions::for_thread("ab-01");
            assert!(live.next_batch().is_empty());
            let mut append = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            let split = chunks[1].len() / 2;
            append.write_all(&chunks[1].as_bytes()[..split]).unwrap();
            assert!(live.next_batch().is_empty());
            assert_eq!(live.byte_offset(), ends[1] as u64);
            append.write_all(&chunks[1].as_bytes()[split..]).unwrap();
            assert_eq!(live.next_batch(), expected);
            append.write_all(chunks[2].as_bytes()).unwrap();
            assert!(live.next_batch().is_empty());
            drop((live, append));

            // Force earlier() to read distinct blocks, with the receipt before
            // the delivery and its call, as a real cold history load does.
            let padding = format!(
                "{{\"timestamp\":\"2026-12-31T04:27:04.600Z\",\"type\":\"token_usage_record\",\"payload\":{{\"padding\":\"{}\"}}}}\n",
                "x".repeat(160 * 1024)
            );
            std::fs::write(
                &path,
                format!("{}{padding}{}{padding}{}", chunks[0], chunks[1], chunks[2]),
            )
            .unwrap();
            let mut backwards = reader(File::open(&path).unwrap(), 0);
            backwards.actions = actions::Actions::for_thread("ab-01");
            let mut before = backwards.tail_boundary().unwrap();
            let rows = backwards.earlier(&mut before).unwrap();
            assert_eq!(before, 0);
            assert_eq!(rows.len(), 1);
            assert_eq!(
                (&rows[0].0, &rows[0].1, &rows[0].2),
                (&expected[0].0, &expected[0].1, &expected[0].2)
            );
            let metadata: Value = serde_json::from_str(&rows[0].3).unwrap();
            assert_eq!(metadata["message_id"], "call_a");
            assert_eq!(metadata["source_pos"], chunks[0].len() + padding.len());
            assert!(backwards.next_batch().is_empty());
            drop(backwards);
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn async_question_prose_does_not_keep_its_answer_card_open() {
        let mut event = ask("t", "q");
        event["payload"]["item"]["questions"] = json!([
            {"title":"Chọn?","options":["Một","Hai"]},
            {"title":"Ghi chú?"}
        ]);
        let mut cards = Questions::default();
        let mut actions = actions::Actions::for_thread("chat");
        let mut rows = vec![];
        cards.observe(&event, "chat");
        assert!(actions.process(&event, &mut rows));
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (&*rows[0].0, &*rows[0].1, &*rows[0].2),
            ("Codex", "Chọn?\n1. Một\n2. Hai\n\nGhi chú?", "")
        );
        assert_eq!(cards.open.len(), 2);
        assert_eq!(cards.cards.len(), 1);
        let replies: Vec<_> = cards.cards[0]["params"]["questions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|question| {
                json!({"questionItemId":question["id"],
                "question":question["question"],"answer":"đã trả lời"})
            })
            .collect();
        let reply = json!({"type":"event_msg","payload":{"type":"user_message",
            "message":format!("{REPLY_START}{}{REPLY_END}",json!(replies))}});
        cards.observe(&reply, "chat");
        assert!(cards.open.is_empty() && cards.cards.is_empty());
        assert_eq!(rows.len(), 1);
        let end = json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"t"}});
        cards.observe(&end, "chat");
        actions.turn_edge(&end, &mut rows);
        assert_eq!(rows.len(), 1);
    }

    #[test]
    #[ignore = "replay an extracted Desktop delivery without dispatching any requests"]
    fn replay_actual_async_notice() {
        let path = std::env::var("CLAUDEX_TRACE_FILE").unwrap();
        let thread = std::env::var("CLAUDEX_TRACE_THREAD").unwrap();
        let source = std::fs::read_to_string(&path).unwrap();
        let events: Vec<Value> = source
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let item = &events
            .iter()
            .find(|r| r["payload"]["item"]["delivery"] == "async")
            .unwrap()["payload"]["item"];
        let mut r = reader(File::open(&path).unwrap(), 0);
        r.actions = actions::Actions::for_thread(&thread);
        let rows = r.next_batch();
        assert_eq!(rows.len(), 1);
        let (who, text, kind, label) = &rows[0];
        assert_eq!(who, "Codex");
        assert!(kind.is_empty());
        assert_eq!(text, item["content"][0]["text"].as_str().unwrap());
        let meta: Value = serde_json::from_str(label).unwrap();
        assert_eq!(meta["message_id"], item["id"]);
        assert!(r.next_batch().is_empty());
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(out) = std::env::var_os("CLAUDEX_REVIEW_DIR") {
            use slint::Model;
            let step = |id: &str| {
                crate::display::message((
                    "Codex".into(),
                    "Đọc tệp".into(),
                    "action".into(),
                    json!({"id":id,"kind":"read","status":"ok"}).to_string(),
                    String::new(),
                ))
            };
            let notice = crate::display::message((
                who.clone(),
                text.clone(),
                kind.clone(),
                label.clone(),
                String::new(),
            ));
            let history =
                crate::display::grouped([step("a"), step("b"), notice, step("c"), step("d")]);
            assert_eq!(history.len(), 3);
            assert_eq!(history[0].actions.row_count(), 2);
            assert_eq!(history[1].actions.row_count(), 0);
            assert_eq!(history[1].body.as_str(), text);
            assert_eq!(history[2].actions.row_count(), 2);
            crate::desktop_media::render_test_history(std::path::Path::new(&out), history);
        }
    }

    #[test]
    fn fast_history_uses_agent_start_even_before_the_session_list_refreshes() {
        let id = uuid::Uuid::new_v4().to_string();
        let path = std::env::temp_dir().join(format!("claudex-spawn-{id}.jsonl"));
        let start = format!(
            r#"{{"timestamp":"2026-12-28T09:48:39.815Z","ordinal":86,"type":"event_msg","payload":{{"type":"item_completed","thread_id":"ab-01","turn_id":"cd-02","item":{{"type":"SubAgentActivity","id":"start1","kind":"started","agent_thread_id":"{id}","agent_path":"/root/check"}}}}}}"#
        );
        let call = r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","call_id":"start1","arguments":{"task_name":"check","message":"Check receiver"}}}"#;
        let done = r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"start1","output":"{\"task_name\":\"/root/check\"}"}}"#;
        std::fs::write(&path, format!("{call}\n{start}\n{done}\n")).unwrap();
        let mut history = reader(File::open(&path).unwrap(), 0);
        let result = history.next_batch();
        drop(history);
        std::fs::remove_file(path).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].2, "communication");
        let metadata: Value = serde_json::from_str(&result[0].3).unwrap();
        assert_eq!(metadata["recipient"], id);
    }

    #[test]
    #[ignore = "requires original MCP event and its local native write receipt"]
    fn real_bridge_ack() {
        let mut log = Rollout::open(&std::env::var("CLAUDEX_QA_PARENT").unwrap()).unwrap();
        log.offset = std::env::var("CLAUDEX_QA_RECEIPT_OFFSET")
            .unwrap()
            .parse()
            .unwrap();
        log.file.seek(std::io::SeekFrom::Start(log.offset)).unwrap();
        let rows = log.read_to(16 * 1024);
        assert!(rows.iter().any(|row| {
            serde_json::from_str::<Value>(&row.3).is_ok_and(|v| {
                v["message_type"] == "send_to_claude" && v["status"] == "unacknowledged"
            })
        }));
    }

    #[test]
    #[ignore = "requires a local Codex parent history and verified child ids"]
    fn real_agent_links() {
        let parent = std::env::var("CLAUDEX_QA_PARENT").unwrap();
        let mut log = Rollout::open(&parent).unwrap();
        log.offset = std::env::var("CLAUDEX_QA_OFFSET").unwrap().parse().unwrap();
        log.file.seek(std::io::SeekFrom::Start(log.offset)).unwrap();
        let rows = log.next_batch();
        for id in std::env::var("CLAUDEX_QA_CHILDREN").unwrap().split(',') {
            let row = rows
                .iter()
                .find(|r| {
                    r.2 == "communication"
                        && serde_json::from_str::<Value>(&r.3).is_ok_and(|v| {
                            v["recipient_thread_id"] == id && v["message_type"] == "spawn_agent"
                        })
                })
                .expect("resolved child");
            let m = crate::display::message((
                row.0.clone(),
                row.1.clone(),
                row.2.clone(),
                row.3.clone(),
                String::new(),
            ));
            assert_eq!(m.peer_thread.as_str(), id);
            assert_ne!(m.peer_label.as_str(), "Agent");
            let mut child = Rollout::open(id).expect("child history");
            assert!(!child.next_batch().is_empty());
            eprintln!("agent_link {} {}", m.peer_label, id);
        }
    }

    #[test]
    fn activity_retains_exact_boundary_through_progress_and_new_turn() {
        let path =
            std::env::temp_dir().join(format!("claudex-activity-{}.jsonl", uuid::Uuid::new_v4()));
        let start = "{\"timestamp\":\"2026-12-22T00:00:00Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"}}\n";
        std::fs::write(&path, start).unwrap();
        assert_eq!(activity(&path).unwrap().2, Some(0));
        let progress = "{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\"}}\n";
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(progress.as_bytes()).unwrap();
        assert_eq!(
            activity(&path).unwrap(),
            (Some(true), Some(1797897600), Some(0), Some(1797897600))
        );
        f.write_all(start.as_bytes()).unwrap();
        assert_eq!(
            activity(&path).unwrap().2,
            Some((start.len() + progress.len()) as u64)
        );
        drop(f);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_touched_session_keeps_the_time_of_its_last_record() {
        let path =
            std::env::temp_dir().join(format!("claudex-touched-{}.jsonl", uuid::Uuid::new_v4()));
        let done = "{\"timestamp\":\"2026-12-22T00:00:00Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\"}}\n";
        std::fs::write(&path, done).unwrap();
        assert_eq!(activity(&path).unwrap().3, Some(1797897600));
        let file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(9))
            .unwrap();
        drop(file);
        let ended = activity(&path).unwrap().3;
        assert_eq!(last_active(1797990781, ended), 1797897600);
        assert_eq!(last_active(1797990781000, ended), 1797897600000);
        // A record can be stamped a moment after its row; unknown keeps the row.
        assert_eq!(last_active(1797897599, ended), 1797897599);
        assert_eq!(last_active(1797990781, None), 1797990781);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn preview_tail_ignores_partial_records_and_preserves_compaction_filter() {
        let path =
            std::env::temp_dir().join(format!("claudex-preview-{}.jsonl", uuid::Uuid::new_v4()));
        let open = || reader(File::open(&path).unwrap(), 0);
        let msg = |body: &str| {
            serde_json::json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":body}]}}).to_string()
        };
        let summary = "## Handoff\n\nRunning tasks and notes which are internal";
        let end = format!(
            "{}\n{}\n{}\n",
            msg(summary),
            serde_json::json!({"type":"compacted","payload":{"message":summary}}),
            msg("kết quả")
        );
        let file = format!("{}\n{end}", msg(&"z".repeat(16384)));
        std::fs::write(&path, &file).unwrap();
        let short = open().preview_tail(end.len() + 64).unwrap();
        assert_eq!(
            short.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(),
            ["kết quả"]
        );
        assert!(open().preview_tail(10).is_none());
        assert_eq!(open().next_batch().len(), 2);
        std::fs::write(&path, format!("{file}{{\"type\":\"compacted\"")).unwrap();
        assert!(open().preview_tail(8192).is_none());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn filtered_at_page_edges_and_in_live_appends_without_losing_real_answers() {
        let p =
            std::env::temp_dir().join(format!("claudex-boundary-{}.jsonl", uuid::Uuid::new_v4()));
        let mut f = File::create(&p).unwrap();
        let message = |role: &str, body: &str| {
            serde_json::json!({"type":"response_item","payload":{"type":"message","role":role,"phase":"final_answer","content":[{"type":if role=="user"{"input_text"}else{"output_text"},"text":body}]}}).to_string()
        };
        let prose = "## Handoff\n\n~~~\n<oai-mem-citation>private</oai-mem-citation>\n~~~\nEnd";
        let summary = "context\n## Handoff\n\n~~~\n\n~~~\nEnd";
        let mut edges = vec![];
        for line in [
            message("user", prose),
            message("assistant", "Handoff is a legitimate subject"),
            message("assistant", prose),
            r#"{"type":"token_usage_record"}"#.into(),
            r#"{"type":"event_msg","payload":{"type":"token_count"}}"#.into(),
        ] {
            writeln!(f, "{line}").unwrap();
            edges.push(f.stream_position().unwrap());
        }
        write!(f,"{{\"type\":\"compacted\",\"payload\":{{\"message\":{},\"replacement_history\":[\"{}\"]}}}}\n",serde_json::to_string(summary).unwrap(),"x".repeat(2*1024*1024)).unwrap();
        writeln!(f, "{}", message("assistant", "after")).unwrap();
        drop(f);
        let open = || reader(File::open(&p).unwrap(), 0);
        let expected = open().next_batch();
        assert_eq!(
            expected.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(),
            [prose, "Handoff is a legitimate subject", "after"]
        );
        for edge in edges {
            let mut r = open();
            let mut rows = r.read_to(edge);
            rows.extend(r.next_batch());
            assert_eq!(rows, expected);
        }
        let mut live = open();
        let mut before = std::fs::read(&p).unwrap();
        let cut = memchr::memmem::find(&before, br#"{"type":"token_usage_record""#).unwrap();
        let tail = before.split_off(cut);
        std::fs::write(&p, &before).unwrap();
        let initial = live.next_batch();
        let mut append = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        append.write_all(&tail).unwrap();
        let changes = live.next_batch();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].2, "history_remove");
        assert_eq!(changes[0].3, initial.last().unwrap().3);
        assert_eq!(changes[1].1, "after");
        drop((append, live));
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn replay_selected_compaction_without_printing_history() {
        let Some(p) = std::env::var_os("CLAUDEX_VERIFY_HANDOFF_FILE") else {
            return;
        };
        let start = std::env::var("CLAUDEX_VERIFY_HANDOFF_START")
            .unwrap()
            .parse::<u64>()
            .unwrap();
        let end = std::env::var("CLAUDEX_VERIFY_HANDOFF_END")
            .unwrap()
            .parse::<u64>()
            .unwrap();
        let mut r = reader(File::open(&p).unwrap(), start);
        let mut source = BufReader::new(File::open(&p).unwrap());
        source.seek(SeekFrom::Start(start)).unwrap();
        let mut edges = vec![];
        let mut at = start;
        while at < end {
            let mut buf = vec![];
            let (n, ok) = history_record(&mut source, &mut buf).unwrap();
            assert!(ok);
            at += n;
            if at < end {
                edges.push(at);
            }
        }
        assert_eq!(at, end);
        assert!(!edges.is_empty());
        assert!(r.read_to(end - start).is_empty());
        for &edge in &edges {
            let mut r = reader(File::open(&p).unwrap(), start);
            assert!(r.read_to(edge - start).is_empty());
            assert!(r.read_to(end - edge).is_empty());
        }
        eprintln!(
            "PASS compaction replay {} bytes, {} page boundaries, zero visible internal messages",
            end - start,
            edges.len()
        );
    }
}

#[cfg(test)]
mod resting_tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn found(running: bool) -> Option<Checked> {
        Some(Checked {
            running,
            since: 0,
            ended: None,
            pending: false,
            failure: String::new(),
            compacting: false,
        })
    }

    #[test]
    fn only_idle_older_sessions_rest_and_new_activity_wakes_them() {
        let (now, path) = (Instant::now(), Path::new("a"));
        let mut resting = Resting::default();
        resting.put(HOT, path, 5, now, found(false));
        assert!(resting.get(HOT, path, 5, now).is_some());
        // Moved to the top, updated, or due again: check in full.
        assert!(resting.get(HOT - 1, path, 5, now).is_none());
        assert!(resting.get(HOT, path, 6, now).is_none());
        assert!(
            resting
                .get(HOT, path, 5, now + Duration::from_secs(31))
                .is_none()
        );
        // A running session never rests, wherever it is listed.
        resting.put(HOT, path, 5, now, found(true));
        assert!(resting.get(HOT, path, 5, now).is_none());
        // A session whose file is gone stays hidden without another look.
        resting.put(HOT, path, 5, now, None);
        assert!(matches!(resting.get(HOT, path, 5, now), Some(None)));
    }
}

#[cfg(test)]
mod leaving_tests {
    use super::*;
    #[test]
    fn a_chat_has_left_only_when_codex_says_so() {
        let home = std::env::temp_dir().join(format!("claudex-left-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        assert_eq!(left(&home, "a"), None);
        let db = Connection::open(home.join("state_5.sqlite")).unwrap();
        assert_eq!(left(&home, "a"), None);
        db.execute_batch(
            "CREATE TABLE threads (id TEXT, archived INTEGER);
             INSERT INTO threads VALUES ('a',0),('b',1);",
        )
        .unwrap();
        assert_eq!(left(&home, "a"), Some(false));
        assert_eq!(left(&home, "b"), Some(true));
        assert_eq!(left(&home, "c"), Some(true));
        drop(db);
        std::fs::remove_dir_all(&home).unwrap();
    }
}
