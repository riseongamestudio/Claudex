use crate::{history, ui::Icon};
use dioxus::prelude::*;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::Duration,
};

#[derive(Default, Clone, PartialEq, Debug, serde::Serialize)]
pub struct Stats {
    pub week: Option<f64>,
    pub hours: Option<f64>,
    // Cockpit only zeros the short window when the weekly balance is exhausted.
    // Keep the stricter authenticated, weekly-capped estimate in hours.
    pub reported_hours: Option<f64>,
    pub auth: Option<usize>,
    /// Percentage points of 5h quota consumed in the trailing hour, not tok/s.
    pub speed: Option<f64>,
    pub depletion_partial: bool,
    pub depletion_seconds: i64,
    pub active_since: HashMap<String, i64>,
    pub active_ids: Option<Vec<String>>,
    pub pending_ids: Vec<String>,
    pub partial: bool,
    pub waiting: usize,
    pub active: Option<Vec<String>>,
}
pub(crate) fn valid(a: &Value, k: &str, now: i64) -> Option<f64> {
    if a[format!("{k}_window_present")] == false
        || a[format!("{k}_reset_time")]
            .as_i64()
            .is_some_and(|t| t > 0 && t <= now)
    {
        return None;
    }
    a[format!("{k}_percentage")]
        .as_f64()
        .filter(|n| (0.0..=100.0).contains(n))
}
pub(crate) fn quota_state(a: &Value, now: i64) -> (Option<bool>, Option<f64>, Option<f64>, bool) {
    let auth = a["auth_error"].as_bool().filter(|_| {
        a["auth_checked_at"]
            .as_i64()
            .is_some_and(|t| (0..=1200).contains(&now.saturating_sub(t)))
    });
    let auth = auth.filter(|error| {
        *error
            || a["auth_http_status"]
                .as_i64()
                .is_none_or(|code| code == 200)
    });
    let fresh = a["usage_updated_at"]
        .as_f64()
        .is_none_or(|t| (-5.0..=1200.0).contains(&(now as f64 - t)));
    if !fresh {
        return (auth, None, None, false);
    }
    let week = valid(a, "weekly", now);
    let h = if a["hourly_window_present"] == false {
        week.map(|v| v * 7.)
    } else {
        valid(a, "hourly", now)
    };
    let available = auth == Some(false)
        && h.is_some_and(|v| v > 0.)
        && (week.is_some_and(|v| v > 0.) || a["weekly_window_present"] == false);
    (auth, h, week, available)
}
fn totals(ids: &[String], meta: &Value, now: i64) -> (Stats, HashSet<String>) {
    let mut s = Stats::default();
    let mut eligible = HashSet::new();
    for id in ids {
        let a = &meta[id];
        if ["hourly_reset_time", "weekly_reset_time"]
            .iter()
            .any(|k| a[*k].as_i64().is_some_and(|t| t > 0 && t <= now))
        {
            s.waiting += 1;
        }
        let (auth, h, week, available) = quota_state(a, now);
        if let Some(b) = auth {
            *s.auth.get_or_insert(0) += b as usize
        } else {
            s.partial = true
        }
        if let Some(n) = week {
            *s.week.get_or_insert(0.) += n
        } else if a["weekly_window_present"] != false {
            s.partial = true
        }
        if let Some(v) = h {
            if a["hourly_window_present"] != false {
                *s.reported_hours.get_or_insert(0.) += week.map_or(v, |w| v.min(w * 7.));
            }
            if auth == Some(true) || week == Some(0.) {
                s.hours.get_or_insert(0.);
            } else if auth == Some(false) && (week.is_some() || a["weekly_window_present"] == false)
            {
                // A positive weekly balance may cover only part of the short window.
                *s.hours.get_or_insert(0.) += week.map_or(v, |w| v.min(w * 7.));
                if available {
                    eligible.insert(id.clone());
                }
            } else {
                s.partial = true
            }
        } else {
            s.partial = true
        }
    }
    (s, eligible)
}
pub(crate) fn ro(path: &Path) -> Option<Connection> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    c.busy_timeout(Duration::from_millis(150)).ok()?;
    Some(c)
}
pub(crate) struct Recent {
    pub last: bool,
    pub expires: i64,
    pub last_until: i64,
    samples: Vec<f64>,
}
impl Recent {
    pub fn speed(&mut self) -> Option<f64> {
        if self.samples.len() < 3 {
            return None;
        }
        median(&mut self.samples)
    }
}
fn median(values: &mut [f64]) -> Option<f64> {
    let n = values.len();
    if n == 0 {
        return None;
    }
    values.sort_unstable_by(f64::total_cmp);
    Some((values[n / 2] + values[(n - 1) / 2]) / 2.)
}
pub(crate) fn recent(c: &Connection, now: i64) -> rusqlite::Result<HashMap<String, Recent>> {
    let mut st = c.prepare("SELECT account_id,success=1 AND http_status BETWEEN 200 AND 299 AND coalesce(error_category,'')='',output_tokens,output_generation_ms,timestamp FROM request_logs WHERE timestamp BETWEEN ? AND ? ORDER BY timestamp DESC,id DESC LIMIT 3000")?;
    // Include the complete current second, including a write that woke the monitor.
    let mut rows = st.query([(now - 300) * 1000, now * 1000 + 999])?;
    let mut rates = HashMap::new();
    while let Some(row) = rows.next()? {
        let Ok(id) = row.get::<_, String>(0) else {
            continue;
        };
        let ok = row.get::<_, bool>(1).unwrap_or(false);
        let expires = row.get::<_, i64>(4)? / 1000 + 301;
        let rate = rates.entry(id).or_insert_with(|| Recent {
            last: ok,
            expires,
            last_until: expires,
            samples: vec![],
        });
        if rate.last && ok {
            if let (Ok(n), Ok(t)) = (row.get::<_, f64>(2), row.get::<_, f64>(3)) {
                if n >= 200. && t > 0. {
                    rate.expires = rate.expires.min(expires);
                    rate.samples.push(n * 1000. / t);
                }
            }
        }
    }
    Ok(rates)
}
fn quota_history(home: &Path) -> std::path::PathBuf {
    // Explicit fixture homes must never write into the signed-in user's DB.
    let local = if std::env::home_dir().as_deref() == Some(home) {
        std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from)
    } else {
        None
    };
    local
        .unwrap_or_else(|| home.join("AppData/Local"))
        .join("Cockdex/quota_history.sqlite")
}
fn account_key(id: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(id.as_bytes()))
}
fn record_quota(path: &Path, ids: &[String], data: &Value, now: i64) -> rusqlite::Result<()> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut db = Connection::open(path)?;
    db.busy_timeout(Duration::from_millis(200))?;
    // Compatible with app/quota_usage.py. Source observation timestamps dedupe
    // across processes and restarts; no inferred samples at the monitor clock.
    db.execute_batch("PRAGMA journal_mode=WAL;
        CREATE TABLE IF NOT EXISTS quota_points(account_key TEXT NOT NULL,observed_at REAL NOT NULL,remaining REAL NOT NULL,reset_at REAL,PRIMARY KEY(account_key,observed_at)) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS quota_points_time ON quota_points(observed_at);")?;
    let tx = db.transaction()?;
    {
        let mut st = tx.prepare("INSERT OR IGNORE INTO quota_points VALUES(?,?,?,?)")?;
        for id in ids {
            let a = &data[id];
            if let (Some(at), Some(n)) = (
                a["usage_updated_at"].as_f64(),
                a["hourly_percentage"].as_f64(),
            ) {
                if a["hourly_window_present"] != false
                    && (now as f64 - 1200. ..=now as f64 + 60.).contains(&at)
                    && (0. ..=100.).contains(&n)
                {
                    st.execute(rusqlite::params![
                        account_key(id),
                        at,
                        n,
                        a["hourly_reset_time"].as_f64()
                    ])?;
                }
            }
        }
    }
    tx.execute(
        "DELETE FROM quota_points WHERE observed_at < ?",
        [now - 14 * 86400],
    )?;
    tx.commit()
}
#[derive(Debug, Default)]
struct Depletion {
    consumed: Option<f64>,
    partial: bool,
    seconds: i64,
}
fn depletion_rows(
    rows: impl IntoIterator<Item = (String, f64, f64, Option<f64>)>,
    now: i64,
    accounts: &HashSet<String>,
) -> Depletion {
    let cutoff = now as f64 - 3600.;
    let mut previous = HashMap::<String, (f64, f64, Option<f64>)>::new();
    let mut valid = HashSet::new();
    let mut covered = HashMap::<String, f64>::new();
    let (mut used, mut first, mut last) = (0., now as f64, 0_f64);
    let mut partial = false;
    for (id, at, remaining, reset) in rows {
        if !accounts.contains(&id)
            || at > now as f64
            || !at.is_finite()
            || !(0. ..=100.).contains(&remaining)
        {
            continue;
        }
        first = first.min(at.max(cutoff));
        last = last.max(at);
        let Some((old_at, old, old_reset)) = previous.insert(id.clone(), (at, remaining, reset))
        else {
            continue;
        };
        let overlap = at.min(now as f64) - old_at.max(cutoff);
        if overlap <= 0. || at <= old_at {
            continue;
        }
        // Refills and reset-boundary intervals hide usage. Never subtract a
        // refill from consumption or interpolate across a long missing period.
        if at - old_at > 1800.
            || remaining > old
            || reset
                .zip(old_reset)
                .is_some_and(|(a, b)| (a - b).abs() > 60.)
        {
            partial = true;
            continue;
        }
        used += (old - remaining).max(0.) * overlap / (at - old_at);
        *covered.entry(id.clone()).or_default() += overlap;
        valid.insert(id);
    }
    let seconds = (last - first).max(0.) as i64;
    partial |= valid.len() < accounts.len()
        || now as f64 - last > 1200.
        || first > cutoff
        || accounts
            .iter()
            .any(|id| covered.get(id).copied().unwrap_or(0.) < 3600.);
    Depletion {
        consumed: if valid.is_empty() || now as f64 - last > 1200. {
            None
        } else {
            Some(used)
        },
        partial,
        seconds,
    }
}
fn depletion(path: &Path, ids: &[String], data: &Value, now: i64) -> Option<Depletion> {
    let db = ro(path)?;
    let accounts = ids
        .iter()
        .filter(|id| data[*id]["hourly_window_present"] != false)
        .map(|id| account_key(id))
        .collect();
    let mut st = db.prepare("SELECT account_key,observed_at,remaining,reset_at FROM quota_points WHERE observed_at BETWEEN ? AND ? ORDER BY observed_at,account_key").ok()?;
    let rows = st
        .query_map([now - 5400, now], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .ok()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .ok()?;
    Some(depletion_rows(rows, now, &accounts))
}
fn ids(home: &Path) -> Option<Vec<String>> {
    let dir = home.join(".cockpit_tools");
    let db = ro(&dir.join("codex_accounts.sqlite"))?;
    let mut q = db
        .prepare("SELECT DISTINCT account_id FROM summaries")
        .ok()?;
    let ids = q
        .query_map([], |r| r.get(0))
        .ok()?
        .collect::<Result<Vec<String>, _>>()
        .ok()?;
    Some(ids)
}
pub(crate) fn inputs(home: &Path) -> Option<Value> {
    let path = home.join(".cockpit-smart-reset/accounts_meta.json");
    let mut meta: Value = match path.metadata() {
        Ok(info) if info.len() <= 4_194_304 => {
            let raw = std::fs::read_to_string(path).ok()?;
            serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        _ => return None,
    };
    // Cockpit records changes between smart-reset exports. Keep auth and reset
    // boundaries from the export, and only overlay strictly newer observations.
    if let Some(db) = ro(&home.join(".cockpit_tools/codex-quota-history-v1.sqlite")) {
        if let Ok(mut query) = db.prepare("SELECT observed_at,short_remaining,weekly_remaining FROM quota_samples WHERE account_id=?1 AND observed_at>?2 ORDER BY observed_at DESC LIMIT 1") {
            let data = if meta.get("accounts").is_some() { &mut meta["accounts"] } else { &mut meta };
            if let Some(accounts) = data.as_object_mut() {
                // Join by the current registry, never resurrect a removed account from history.
                for id in ids(home)? {
                    let a=accounts.entry(id.clone()).or_insert_with(||serde_json::json!({}));
                    let at=a["usage_updated_at"].as_f64().unwrap_or(0.);
                    let Ok((ms,h,w)) = query.query_row(rusqlite::params![id,(at.floor()+1.)*1000.-1.], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,Option<i64>>(1)?,r.get::<_,Option<i64>>(2)?))) else { continue };
                    if ms > chrono::Utc::now().timestamp_millis()+5000 { continue }
                    let observed=ms as f64/1000.;
                    if !a.is_object(){continue}
                    if h.is_some()||w.is_some(){a["usage_updated_at"]=observed.into();}
                    for (key,value) in [("hourly",h),("weekly",w)] {
                        if let Some(n) = value.filter(|v|(0..=100).contains(v)) {
                            if a[format!("{key}_window_present")] != false {
                                a[format!("{key}_percentage")] = n.into();
                                let reset=format!("{key}_reset_time");
                                if a[&reset].as_f64().is_some_and(|t|t>0.&&t<=observed){a[&reset]=Value::Null;}
                            }
                        }
                    }
                }
            }
        }
    }
    Some(meta)
}
fn deadline(ids: &[String], data: &Value, now: i64) -> i64 {
    ids.iter()
        .flat_map(|id| {
            let a = &data[id];
            [
                a["usage_updated_at"].as_f64().map(|t| t as i64 + 1201),
                a["weekly_reset_time"].as_i64(),
                a["hourly_reset_time"].as_i64(),
                a["auth_checked_at"]
                    .as_i64()
                    .and_then(|t| t.checked_add(1201)),
            ]
        })
        .flatten()
        .filter(|&t| t > now)
        .min()
        .unwrap_or(i64::MAX)
}
const QUOTA: u8 = 1;
const RATE: u8 = 2;
const CHAT: u8 = 4;
const ALL: u8 = 7;
const SAMPLE_CHANGE: u8 = 8;
fn kind(path: &Path) -> u8 {
    match path.file_name().and_then(|n| n.to_str()).unwrap_or("") {
        "codex-quota-history-v1.sqlite"
        | "codex-quota-history-v1.sqlite-wal"
        | "accounts_meta.json"
        | "codex_accounts.sqlite"
        | "codex_accounts.sqlite-wal" => QUOTA | SAMPLE_CHANGE,
        "quota_history.sqlite" | "quota_history.sqlite-wal" => RATE,
        "state_5.sqlite" | "state_5.sqlite-wal" => CHAT,
        _ => 0,
    }
}
// SQLite can reuse a preallocated WAL without a visible file timestamp change.
// Keep a read-only connection per source, without holding a transaction.
#[derive(Default)]
pub(crate) struct QuotaRevision {
    sources: [Option<(Connection, i64)>; 2],
    revision: u64,
}
impl QuotaRevision {
    pub(crate) fn read(&mut self, home: &Path) -> u64 {
        for (slot, name) in self
            .sources
            .iter_mut()
            .zip(["codex_accounts.sqlite", "codex-quota-history-v1.sqlite"])
        {
            if slot.is_none() {
                let Some(db) = ro(&home.join(".cockpit_tools").join(name)) else {
                    continue;
                };
                *slot = Some((db, -1));
            }
            let Some((db, previous)) = slot else { continue };
            match db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0)) {
                Ok(v) if v != *previous => {
                    *previous = v;
                    self.revision = self.revision.wrapping_add(1);
                }
                Err(_) => *slot = None,
                _ => {}
            }
        }
        self.revision
    }
}
#[derive(Default)]
struct Monitor {
    revisions: QuotaRevision,
    ids: Option<Vec<String>>,
    data: Option<Value>,
    stamps: [Option<(std::time::SystemTime, u64)>; 5],
    next_quota: i64,
    next_rate: i64,
    eligible: HashSet<String>,
    stats: Stats,
}
impl Monitor {
    fn refresh(&mut self, home: &Path, flags: u8, now: i64) {
        let mut dirty = [false; 5];
        for (i, name) in [
            ".cockpit-smart-reset/accounts_meta.json",
            ".cockpit_tools/codex_accounts.sqlite",
            ".cockpit_tools/codex_accounts.sqlite-wal",
            ".cockpit_tools/codex-quota-history-v1.sqlite",
            ".cockpit_tools/codex-quota-history-v1.sqlite-wal",
        ]
        .iter()
        .enumerate()
        {
            if flags & QUOTA == 0 {
                continue;
            }
            let stamp = home
                .join(name)
                .metadata()
                .ok()
                .and_then(|m| Some((m.modified().ok()?, m.len())));
            dirty[i] = self.stamps[i] != stamp;
            self.stamps[i] = stamp;
        }
        if flags & QUOTA != 0 {
            let old = self.revisions.revision;
            if self.revisions.read(home) != old {
                dirty[0] = true;
                dirty[1] = true;
            }
        }
        dirty[0] |= dirty[3] || dirty[4] || flags & SAMPLE_CHANGE != 0;
        let mut rates = flags & RATE != 0 || now >= self.next_rate;
        if dirty[0] || dirty[1] || dirty[2] || now >= self.next_quota {
            let mut retry = false;
            if dirty[1] || dirty[2] || self.ids.is_none() {
                if let Some(v) = ids(home) {
                    self.ids = Some(v)
                } else {
                    retry = true;
                    self.stamps[1] = None;
                }
            }
            if dirty[0] || self.data.is_none() {
                if let Some(v) = inputs(home) {
                    self.data = Some(v)
                } else {
                    retry = true;
                    self.stamps[0] = None;
                }
            }
            if let (Some(ids), Some(doc)) = (&self.ids, &self.data) {
                let data = doc.get("accounts").unwrap_or(doc);
                let (mut next, eligible) = totals(ids, data, now);
                self.next_quota = deadline(ids, data, now);
                rates |= dirty[0] || eligible != self.eligible;
                if dirty[0] && record_quota(&quota_history(home), ids, data, now).is_err() {
                    retry = true;
                    self.stamps[0] = None;
                }
                self.eligible = eligible;
                next.partial |= retry;
                next.active = self.stats.active.take();
                next.speed = self.stats.speed;
                next.depletion_partial = self.stats.depletion_partial;
                next.depletion_seconds = self.stats.depletion_seconds;
                next.active_since = std::mem::take(&mut self.stats.active_since);
                next.active_ids = self.stats.active_ids.take();
                next.pending_ids = std::mem::take(&mut self.stats.pending_ids);
                self.stats = next;
            } else {
                self.stats.partial = true;
                self.next_quota = i64::MAX
            }
        }
        if rates {
            self.next_rate = now + 60;
            let value = self
                .ids
                .as_ref()
                .zip(self.data.as_ref())
                .and_then(|(ids, doc)| {
                    depletion(
                        &quota_history(home),
                        ids,
                        doc.get("accounts").unwrap_or(doc),
                        now,
                    )
                });
            self.stats.speed = value.as_ref().and_then(|v| v.consumed);
            self.stats.depletion_partial = value.as_ref().is_none_or(|v| v.partial);
            self.stats.depletion_seconds = value.map_or(0, |v| v.seconds);
        }
        if flags & CHAT != 0 {
            let chats = active(now);
            self.stats.active_since = chats
                .iter()
                .flatten()
                .filter_map(|c| Some((c.id.clone(), activity(&c.path)?.1?)))
                .collect();
            self.stats.active_ids = chats
                .as_ref()
                .map(|v| v.iter().map(|c| c.id.clone()).collect());
            self.stats.active = chats.map(|v| v.into_iter().map(|c| c.name).collect());
            self.stats.pending_ids = crate::questions::pending_status_ids();
        }
    }
}
async fn observe(mut stats: Signal<Stats>) {
    use notify::{RecursiveMode, Watcher};
    let Some(home) = std::env::home_dir() else {
        return;
    };
    let (tx, mut rx) = tokio::sync::watch::channel(0u8);
    let writer = tx.clone();
    let mut watch = notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
        let mask = match r {
            Ok(e) if e.kind.is_access() => 0,
            Ok(e) => e.paths.iter().fold(0, |v, p| v | kind(p)),
            Err(_) => ALL,
        };
        if mask != 0 {
            writer.send_modify(|b| *b |= mask);
        }
    })
    .ok();
    let mut watched = HashSet::new();
    let mut m = Monitor::default();
    let mut flags = ALL;
    let mut safety = tokio::time::Instant::now() + Duration::from_secs(90);
    let mut chats = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut quota_check = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        if flags & ALL == ALL {
            if let Some(w) = watch.as_mut() {
                for dir in [
                    home.join(".cockpit-smart-reset"),
                    home.join(".cockpit_tools"),
                    history::home(),
                    quota_history(&home).parent().unwrap().to_owned(),
                ] {
                    if !watched.contains(&dir) && w.watch(&dir, RecursiveMode::NonRecursive).is_ok()
                    {
                        watched.insert(dir);
                    }
                }
            }
        }
        let root = home.clone();
        let Ok(next) = tokio::task::spawn_blocking(move || {
            m.refresh(&root, flags, chrono::Utc::now().timestamp());
            m
        })
        .await
        else {
            return;
        };
        m = next;
        if flags & CHAT != 0 {
            if let Ok(mut snapshot) = MOBILE_ACTIVITY.lock() {
                *snapshot = Some((std::time::Instant::now(), m.stats.clone()));
            }
        }
        if *stats.peek() != m.stats {
            stats.set(m.stats.clone())
        }
        let dt = (m.next_quota.min(m.next_rate) - chrono::Utc::now().timestamp()).clamp(0, 90);
        let wake = tokio::time::Instant::now() + Duration::from_secs(dt as u64);
        let until = wake.min(safety).min(chats).min(quota_check);
        flags = 0;
        if watch.is_some() && tokio::time::timeout_at(until, rx.changed()).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(85)).await;
            tx.send_if_modified(|b| {
                flags = std::mem::take(b);
                false
            });
        } else {
            tokio::time::sleep_until(until).await
        }
        let at = tokio::time::Instant::now();
        if at >= quota_check {
            flags |= QUOTA;
            quota_check = at + Duration::from_secs(1);
        }
        if at >= chats {
            flags |= CHAT | QUOTA;
            chats = at + Duration::from_secs(3);
        }
        if at >= safety {
            flags = ALL;
            safety = at + Duration::from_secs(90);
        }
    }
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
    let mut buf = vec![0; 65536];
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
    let re=RE.get_or_init(||regex::bytes::Regex::new(r#"^\s*\{\s*"timestamp"\s*:\s*"([^"]+)"\s*,\s*(?:"ordinal"\s*:\s*\d+\s*,\s*)?"type"\s*:\s*"(?:response_item|event_msg)"\s*,\s*"payload"\s*:\s*\{\s*"type"\s*:\s*"(?:task_started|user_message|agent_message|function_call|custom_tool_call|function_call_output|custom_tool_call_output|web_search_call|message"\s*,\s*"role"\s*:\s*"(?:user|assistant))""#).unwrap());
    let cap = re.captures(prefix)?;
    Some(
        chrono::DateTime::parse_from_rfc3339(std::str::from_utf8(&cap[1]).ok()?)
            .ok()?
            .timestamp(),
    )
}
fn last_boundary(
    file: &mut std::fs::File,
    from: u64,
    end: u64,
    since: &mut Option<i64>,
) -> std::io::Result<Option<bool>> {
    use std::io::{Read, Seek, SeekFrom};
    const BLOCK: u64 = 262144;
    const HEADER: usize = 4096;
    let mut edge = end;
    while edge > from {
        let start = edge.saturating_sub(BLOCK).max(from);
        let core = (edge - start) as usize;
        let mut buf = vec![0; (end - start).min(BLOCK + HEADER as u64) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut buf)?;
        for i in memchr::memrchr_iter(b'\n', &buf[..core]) {
            let at = i + 1;
            if start + at as u64 >= end {
                continue;
            }
            let line = &buf[at..buf.len().min(at + HEADER)];
            if since.is_none() {
                *since = action_time(line)
            }
            if let Some(value) = boundary(line) {
                return Ok(Some(value));
            }
        }
        if start == 0 {
            let line = &buf[..buf.len().min(HEADER)];
            if since.is_none() {
                *since = action_time(line)
            }
            if let Some(value) = boundary(line) {
                return Ok(Some(value));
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
    since: Option<i64>,
}
pub(crate) fn active_time(path: &Path) -> Option<i64> {
    activity(path)?.1
}
pub(crate) fn running(path: &Path, _now: i64) -> Option<bool> {
    activity(path)?.0
}
// Key eviction follows the live catalog. Clearing the entire map at a
// fixed count causes every pass over a larger catalog to re-read every log.
static ACTIVITY_CACHE: std::sync::OnceLock<
    std::sync::Mutex<HashMap<std::path::PathBuf, RolloutActivity>>,
> = std::sync::OnceLock::new();

fn activity(path: &Path) -> Option<(Option<bool>, Option<i64>)> {
    let stamp = rollout_stamp(path)?;
    let cache = ACTIVITY_CACHE.get_or_init(Default::default).lock().ok()?;
    if let Some(old) = cache.get(path) {
        if old.stamp == stamp {
            return Some((old.running, old.since));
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
    let before = if appended {
        old.and_then(|c| c.running)
    } else {
        None
    };
    drop(cache);
    let mut file = std::fs::File::open(path).ok()?;
    let complete = last_complete(&mut file, stamp.len).ok()?;
    let mut since = None;
    let marker = last_boundary(&mut file, from, complete, &mut since).ok()?;
    let value = marker.or(before);
    if marker.is_none() {
        since = since.or(prior)
    }
    // A turn can run for hours without another lifecycle marker. Neither file
    // age nor tail size implies that it completed.
    let mut cache = ACTIVITY_CACHE.get()?.lock().ok()?;
    if cache.get(path).is_some_and(|old| old.stamp != stamp) && rollout_stamp(path)? != stamp {
        return Some((value, since));
    }
    cache.insert(
        path.to_owned(),
        RolloutActivity {
            stamp,
            complete,
            running: value,
            since,
        },
    );
    Some((value, since))
}
#[derive(Default)]
struct NativeActivity {
    epoch: String,
    busy: bool,
    values: HashMap<String, (RolloutStamp, i64, bool)>,
}
fn active(now: i64) -> Option<Vec<history::Chat>> {
    use std::sync::{Arc, Mutex, OnceLock};
    static NATIVE: OnceLock<Arc<Mutex<NativeActivity>>> = OnceLock::new();
    let list = history::activity_list(&history::home()).ok()?;
    if let Some(mut cache) = ACTIVITY_CACHE.get().and_then(|c| c.lock().ok())
        && cache.len() > list.len().saturating_add(256)
    {
        let live: HashSet<_> = list.iter().map(|c| c.path.as_path()).collect();
        cache.retain(|p, _| live.contains(p.as_path()));
    }
    let candidates: Vec<_> = list
        .into_iter()
        .filter(|c| running(&c.path, now) == Some(true))
        .collect();
    let shared = NATIVE
        .get_or_init(|| Arc::new(Mutex::new(NativeActivity::default())))
        .clone();
    // Reconcile only running candidates against the current authenticated
    // Desktop. A single bounded background batch cannot stall quota/UI refresh.
    let Ok(client) = crate::relay::Client::open() else {
        return Some(candidates);
    };
    let mut native = shared.lock().ok()?;
    if native.epoch != client.epoch {
        native.epoch = client.epoch.clone();
        native.values.clear();
    }
    if !native.busy {
        let mut queue: Vec<_> = candidates
            .iter()
            .filter_map(|c| {
                let stamp = rollout_stamp(&c.path)?;
                let value = native.values.get(&c.id);
                if value.is_some_and(|(s, at, _)| s == &stamp && (0..15).contains(&(now - at))) {
                    return None;
                }
                Some((value.map_or(0, |(_, at, _)| *at), c.id.clone(), stamp))
            })
            .collect();
        queue.sort_by_key(|v| v.0);
        queue.truncate(4);
        if !queue.is_empty() {
            native.busy = true;
            let state = shared.clone();
            std::thread::spawn(move || {
                for (_, id, stamp) in queue {
                    let result = client.state(&id, false);
                    let mut target = state.lock().unwrap_or_else(|e| e.into_inner());
                    if target.epoch != client.epoch {
                        break;
                    }
                    if let Ok(result) = result {
                        if let Some(status) = result["status"]["type"].as_str() {
                            if matches!(status, "active" | "idle" | "systemError" | "notLoaded") {
                                target.values.insert(
                                    id,
                                    (stamp, chrono::Utc::now().timestamp(), status == "active"),
                                );
                            }
                        }
                    }
                }
                state.lock().unwrap_or_else(|e| e.into_inner()).busy = false;
            });
        }
    }
    Some(
        candidates
            .into_iter()
            .filter(|c| {
                !native.values.get(&c.id).is_some_and(|(stamp, _, live)| {
                    !live && rollout_stamp(&c.path).as_ref() == Some(stamp)
                })
            })
            .collect(),
    )
}
// The desktop observer owns activity scanning. Never run a potentially
// multi-gigabyte cold scan under a phone request or queue RPCs behind it.
static MOBILE_ACTIVITY: std::sync::Mutex<Option<(std::time::Instant, Stats)>> =
    std::sync::Mutex::new(None);

pub fn mobile() -> Value {
    use std::sync::{Mutex, OnceLock};
    static MON: OnceLock<Mutex<Monitor>> = OnceLock::new();
    if std::env::args().any(|s| s == "--sync-fixture") {
        return serde_json::json!(Stats {
            hours: Some(325.),
            week: Some(1580.),
            auth: Some(2),
            speed: Some(62.5),
            active: Some(vec![
                "Android Fixture".into(),
                "Long chat title for layout".into()
            ]),
            ..Stats::default()
        });
    }
    let Ok(mut m) = MON.get_or_init(|| Mutex::new(Monitor::default())).lock() else {
        return serde_json::json!(Stats::default());
    };
    let now = chrono::Utc::now().timestamp();
    if let Some(home) = std::env::home_dir() {
        m.refresh(&home, QUOTA, now);
    }
    let mut stats = m.stats.clone();
    let next = m.next_quota.min(m.next_rate).min(now + 3);
    drop(m);
    if let Ok(snapshot) = MOBILE_ACTIVITY.lock()
        && let Some((at, activity)) = snapshot.as_ref()
        && at.elapsed() < Duration::from_secs(30)
    {
        stats.active.clone_from(&activity.active);
        stats.active_ids.clone_from(&activity.active_ids);
        stats.active_since.clone_from(&activity.active_since);
        stats.pending_ids.clone_from(&activity.pending_ids);
    }
    let mut result = serde_json::json!(&stats);
    result["refresh_in_ms"] = ((next - now).clamp(1, 15) * 1000).into();
    result
}
pub fn sample() -> Stats {
    let mut m = Monitor::default();
    if let Some(p) = std::env::home_dir() {
        m.refresh(&p, ALL, chrono::Utc::now().timestamp())
    }
    m.stats
}
const DEFAULT_ALPHA: u8 = 20;
// Blur is a real CSS radius in pixels, independent from background alpha.
const DEFAULT_BLUR: usize = 100;
fn pref() -> Option<std::path::PathBuf> {
    let root = if std::env::args().any(|a| a == "--smoke") {
        std::env::var_os("COCKDEX_TEST_HOME")?.into()
    } else {
        std::env::home_dir()?.join(".cockdex")
    };
    Some(root.join("rust-preview/pip-alpha"))
}
fn alpha() -> u8 {
    pref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| s.trim().parse::<u8>().ok())
        .filter(|n| *n <= 100)
        .unwrap_or(DEFAULT_ALPHA)
}
fn save(n: u8) -> bool {
    let Some(p) = pref() else { return false };
    std::fs::create_dir_all(p.parent().unwrap())
        .and_then(|_| std::fs::write(&p, n.to_string()))
        .is_ok()
}
fn percent(v: Option<f64>) -> String {
    v.map(|n| format!("{n:.0}%")).unwrap_or("—".into())
}
/// Mount once at App root; sidebar, main summary and PiP share this signal.
pub fn use_stats(demo: bool) -> Signal<Stats> {
    let stats = use_signal(move || {
        if demo {
            Stats {
                hours: Some(325.),
                reported_hours: Some(325.),
                week: Some(1276.),
                speed: Some(62.5),
                auth: Some(2),
                active: Some(vec![
                    "Thiết kế giao diện".into(),
                    "Kế hoạch tuần".into(),
                    "Ghi chú phát hành".into(),
                ]),
                partial: false,
                waiting: 0,
                depletion_partial: false,
                depletion_seconds: 3600,
                active_since: HashMap::from([("0".into(), chrono::Utc::now().timestamp() - 12)]),
                active_ids: Some(vec!["0".into(), "1".into(), "2".into()]),
                pending_ids: vec![],
            }
        } else {
            Stats::default()
        }
    });
    use_future(move || async move {
        if !demo {
            observe(stats).await
        }
    });
    stats
}
#[component]
pub fn Panel(
    interactive: Signal<bool>,
    mut expanded: Signal<bool>,
    stats: Signal<Stats>,
    chats: Signal<history::Res<Vec<history::Chat>>>,
) -> Element {
    let mut level = use_signal(alpha);
    let mut blur = use_signal(|| crate::viewprefs::get("monitor-blur", DEFAULT_BLUR).min(100));
    let mut unsupported = use_signal(|| false);
    let backdrop =
        use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(None::<crate::backdrop::Backdrop>)));
    use_effect(move || {
        let amount = blur();
        let mut state = backdrop.borrow_mut();
        if amount != 0 && state.is_none() {
            *state = crate::backdrop::Backdrop::new();
        }
        // WebView2 cannot reliably blur pixels behind a transparent native
        // window. Enable the native compositor backdrop for every non-zero
        // radius. Alpha remains the independent tint opacity control.
        let native_ok = state.as_ref().is_some_and(|b| b.apply(amount != 0));
        unsupported.set(amount != 0 && !native_ok);
    });
    let mut settings = use_signal(|| false);
    use_effect(move || {
        if !interactive() {
            settings.set(false)
        }
    });
    let mut failed = use_signal(|| false);
    let s = stats();
    let active = s.active_ids.as_deref().unwrap_or_default();
    let now = crate::ui::use_minutes();
    let list = chats.read();
    let mut rows: Vec<_> = list
        .as_ref()
        .map(|v| {
            v.iter()
                .map(|chat| {
                    (
                        chat.id.as_str(),
                        chat.name.as_str(),
                        active.contains(&chat.id),
                        chat.updated,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    rows.sort_by_cached_key(|row| {
        (
            !s.pending_ids.iter().any(|id| id == row.0),
            !row.2,
            std::cmp::Reverse(s.active_since.get(row.0).copied().unwrap_or(row.3)),
        )
    });
    let count = if stats.read().active.is_some() {
        active.len().to_string()
    } else {
        "—".into()
    };
    let values = [
        ("5 giờ", percent(s.reported_hours.or(s.hours))),
        ("Tuần", percent(s.week)),
        (
            "Tiêu hao 5h",
            s.speed
                .map(|n| format!("{}{n:.1}%", if s.depletion_partial { "≥ " } else { "" }))
                .unwrap_or("—".into()),
        ),
        (
            "Lỗi auth",
            s.auth.map(|n| n.to_string()).unwrap_or("—".into()),
        ),
    ];
    rsx! {div{class:"mini","data-clear":if level()<65{"yes"}else{"no"},style:"--monitor-alpha:{level()}%;--monitor-blur-radius:{blur()}px;",
    div{class:"disclosure monitorTop","data-open":interactive(),aria_hidden:!interactive(),inert:if !interactive(){Some("inert")}else{None},div{class:"disclosureClip",div{class:"minihead",div{class:"grip",onmousedown:move|_|{let _=dioxus::desktop::window().window.drag_window();},Icon{name:"logo"}} span{class:"miniCount","{count} đang chạy"}}
    button{class:"icon pipSettings",aria_label:"Độ đục nền",title:"Độ đục và mờ nền",aria_expanded:settings(),onclick:move|_|settings.toggle(),Icon{name:"adjust"}}
    button{class:"icon restore",title:"Đóng Stats Monitor",aria_label:"Đóng Stats Monitor",onclick:move|_|expanded.set(false),Icon{name:"close"}}}}}
    div{class:"monitorLayers",div{class:"opacityPanel",aria_hidden:!settings(),inert:if !settings(){Some("inert")}else{None},label{r#for:"opacity","Độ đục nền" b{"{level()}%"}}
    input{id:"opacity",r#type:"range",min:"0",max:"100",step:"1",value:"{level()}",
        oninput:move|e|if let Ok(v)=e.value().parse::<u8>(){level.set(v.min(100))},
        onchange:move|e|if let Ok(v)=e.value().parse::<u8>(){failed.set(!save(v.min(100)))}
    }
    label{r#for:"blur","Bán kính blur" b{"{blur()}px"}}
    input{id:"blur",r#type:"range",min:"0",max:"100",step:"1",value:"{blur()}",
        oninput:move|e|if let Ok(v)=e.value().parse::<usize>(){blur.set(v.min(100))},
        onchange:move|_|crate::viewprefs::set("monitor-blur",blur())
    }
    if unsupported(){small{"Hệ thống chưa hỗ trợ làm mờ nền."}}
    button{onclick:move|_|{blur.set(DEFAULT_BLUR);crate::viewprefs::set("monitor-blur",DEFAULT_BLUR);level.set(DEFAULT_ALPHA);failed.set(!save(DEFAULT_ALPHA))},"Mặc định"}
    if failed(){small{"Không lưu được tùy chọn"}}
    }div{class:"monitorReadings",aria_hidden:settings(),inert:if settings(){Some("inert")}else{None},
    div{class:"meters",title:"Tổng điểm phần trăm quỹ 5h đã tiêu hao trong 1 giờ qua; ≥ khi dữ liệu chưa đầy đủ",for (i,(label,val)) in values.into_iter().enumerate(){div{title:if i==0{format!("Tổng 5 giờ · Khả dụng sau giới hạn tuần và xác thực: {}",percent(s.hours))}else{String::new()},class:if i==3&&s.auth.unwrap_or(0)>0{"bad"}else{""},small{"{label}"} b{"{val}"}}}}
    div{class:"minirows",for (id,name,running,updated) in rows{div{key:"{id}",strong{title:"{name}","{name}"} if s.pending_ids.iter().any(|pending|pending==id){small{class:"pendingStatus","Cần phản hồi"}}else if running{small{class:"lastSeen liveClock",crate::ui::Elapsed{since:s.active_since.get(id).copied().unwrap_or_default()} span{title:"Đang chạy",aria_label:"Đang chạy"}}}else{small{class:"lastSeen",{crate::ui::since(now,updated)}}}}}
    if list.as_ref().is_err(){small{"Không đọc được danh sách"}}else if list.as_ref().is_ok_and(|v|v.is_empty()){small{"Chưa có phiên"}}}
    }}
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reset_and_export_are_independent() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let tools = dir.join(".cockpit_tools");
        let cache = dir.join(".cockpit-smart-reset");
        std::fs::create_dir_all(&tools).unwrap();
        std::fs::create_dir_all(&cache).unwrap();
        Connection::open(tools.join("codex_accounts.sqlite"))
            .unwrap()
            .execute_batch(
                "CREATE TABLE summaries(account_id TEXT); INSERT INTO summaries VALUES('a'),('b')",
            )
            .unwrap();
        let p = cache.join("accounts_meta.json");
        let mut d = serde_json::json!({"a":{"hourly_percentage":10,"hourly_reset_time":1100,"weekly_percentage":60,"weekly_reset_time":1200,"auth_checked_at":1000,"auth_error":false},"b":{"hourly_percentage":40,"weekly_percentage":75,"auth_checked_at":1000,"auth_error":false}});
        std::fs::write(&p, d.to_string()).unwrap();
        let mut m = Monitor::default();
        m.refresh(&dir, QUOTA, 1000);
        assert_eq!((m.stats.hours, m.next_quota), (Some(50.), 1100));
        m.refresh(&dir, 0, 1100);
        assert_eq!(
            (m.stats.hours, m.stats.waiting, m.next_quota),
            (Some(40.), 1, 1200)
        );
        d["a"]["hourly_percentage"] = 100.into();
        d["a"]["hourly_reset_time"] = 19100.into();
        std::fs::write(&p, d.to_string()).unwrap();
        m.refresh(&dir, RATE, 1101);
        assert_eq!(m.stats.hours, Some(40.));
        m.refresh(&dir, QUOTA, 1102);
        assert_eq!((m.stats.hours, m.stats.waiting), (Some(140.), 0));
        m.refresh(&dir, 0, 1200);
        assert_eq!((m.stats.hours, m.stats.week), (Some(40.), Some(75.)));
        m.refresh(&dir, 0, 2201);
        assert_eq!(m.stats.auth, None);
        assert_eq!(m.stats.hours, None);
        d["a"]["usage_updated_at"] = 1100.into();
        std::fs::write(&p, d.to_string()).unwrap();
        Connection::open(tools.join("codex-quota-history-v1.sqlite")).unwrap().execute_batch(
            "CREATE TABLE quota_samples(account_id TEXT,observed_at INTEGER,short_remaining INTEGER,weekly_remaining INTEGER);
             INSERT INTO quota_samples VALUES('a',1102000,82,59),('a',1099000,90,60);").unwrap();
        m.refresh(&dir, QUOTA | SAMPLE_CHANGE, 1103);
        assert_eq!((m.stats.hours, m.stats.week), (Some(122.), Some(134.)));
        d["a"]["usage_updated_at"] = 1104.into();
        std::fs::write(&p, d.to_string()).unwrap();
        m.refresh(&dir, QUOTA | SAMPLE_CHANGE, 1104);
        assert_eq!(m.stats.hours, Some(140.));
        d.as_object_mut().unwrap().remove("a");
        std::fs::write(&p, d.to_string()).unwrap();
        m.refresh(&dir, QUOTA | SAMPLE_CHANGE, 1105);
        assert_eq!(
            (m.stats.reported_hours, m.stats.week, m.stats.hours),
            (Some(122.), Some(134.), Some(40.))
        );
        drop(m);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn quota() {
        let a = serde_json::json!({"hourly_percentage":50,"weekly_percentage":32,"auth_error":false,"auth_checked_at":4000});
        let mut m = serde_json::json!({"a":a,"b":a,"c":a,"d":a});
        m["b"]["auth_error"] = true.into();
        m["c"]["weekly_percentage"] = 0.into();
        m["d"]["hourly_reset_time"] = 3000.into();
        let (s, ok) = totals(&["a".into(), "b".into(), "c".into(), "d".into()], &m, 4100);
        assert_eq!(
            (s.hours, s.week, s.auth, ok.len()),
            (Some(50.), Some(96.), Some(1), 1)
        );
        assert!(s.partial);
        m["a"]["weekly_percentage"] = 5.into();
        let totals = totals(&["a".into()], &m, 4100).0;
        assert_eq!(
            (totals.hours, totals.reported_hours),
            (Some(35.), Some(35.))
        );
    }
    #[test]
    fn depletion_sums_accounts_and_ignores_refills_and_gaps() {
        let accounts = HashSet::from(["a".into(), "b".into()]);
        let rows = vec![
            ("a".into(), 0., 100., Some(18000.)),
            ("b".into(), 0., 70., None),
            ("a".into(), 1800., 90., Some(18000.)),
            ("b".into(), 1800., 65., None),
            ("a".into(), 3600., 80., Some(18000.)),
            ("b".into(), 3600., 60., None),
        ];
        let v = depletion_rows(rows, 3600, &accounts);
        assert_eq!(v.consumed, Some(30.));
        assert!(!v.partial);
        assert_eq!(v.seconds, 3600);
        let v = depletion_rows(
            vec![
                ("a".into(), 0., 90., None),
                ("a".into(), 1800., 100., None),
                ("a".into(), 3600., 95., None),
            ],
            3600,
            &accounts,
        );
        assert_eq!(v.consumed, Some(5.));
        assert!(v.partial);
        assert!(
            depletion_rows(
                vec![("a".into(), 0., 90., None), ("a".into(), 3600., 80., None)],
                3600,
                &accounts
            )
            .consumed
            .is_none()
        );
    }
    #[test]
    fn short_history_is_observed_usage_not_extrapolated_rate() {
        let v = depletion_rows(
            vec![
                ("a".into(), 3300., 80., None),
                ("a".into(), 3600., 75., None),
            ],
            3600,
            &HashSet::from(["a".into()]),
        );
        assert_eq!(v.consumed, Some(5.));
        assert!(v.partial);
        assert_eq!(v.seconds, 300);
    }
    #[test]
    fn quota_history_is_durable_and_deduplicates_source_observations() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let path = dir.join("quota.sqlite");
        let ids = vec!["a".into()];
        let mut data = serde_json::json!({"a":{"usage_updated_at":1000,"hourly_percentage":80,"hourly_reset_time":19000}});
        record_quota(&path, &ids, &data, 1000).unwrap();
        record_quota(&path, &ids, &data, 1010).unwrap();
        data["a"]["usage_updated_at"] = 1300.into();
        data["a"]["hourly_percentage"] = 75.into();
        record_quota(&path, &ids, &data, 1300).unwrap();
        let db = ro(&path).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM quota_points", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            2
        );
        drop(db);
        assert_eq!(
            depletion(&path, &ids, &data, 1300).unwrap().consumed,
            Some(5.)
        );
        assert!(
            depletion(&path, &ids, &data, 2600)
                .unwrap()
                .consumed
                .is_none()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn activity_finds_old_start_beyond_tail_and_reads_only_new_boundaries() {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("{}.jsonl", uuid::Uuid::new_v4()));
        let mut file = std::fs::File::create(&path).unwrap();
        writeln!(file,"{{\"timestamp\":\"2026-12-17T00:00:00Z\",\"ordinal\":1,\"type\":\"event_msg\",\"payload\":{{\"type\":\"task_started\"}}}}").unwrap();
        writeln!(
            file,
            "{{\"type\":\"response_item\",\"payload\":{{\"text\":\"{}\"}}}}",
            "x".repeat(800_000)
        )
        .unwrap();
        file.flush().unwrap();
        file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1000))
            .unwrap();
        assert_eq!(running(&path, 10_000), Some(true));
        let started = chrono::DateTime::parse_from_rfc3339("2026-12-17T00:00:00Z")
            .unwrap()
            .timestamp();
        assert_eq!(activity(&path).unwrap().1, Some(started));
        writeln!(file,"{}",r#"{"timestamp":"2026-12-17T00:00:13Z","type":"response_item","payload":{"type":"function_call_output"}}"#).unwrap();
        writeln!(file,"{}",r#"{"timestamp":"2026-12-17T00:00:18Z","type":"event_msg","payload":{"type":"token_count"}}"#).unwrap();
        file.flush().unwrap();
        assert_eq!(activity(&path).unwrap().1, Some(started + 13));
        drop(file);
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(
            file,
            "{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"error\"}}}}"
        )
        .unwrap();
        file.flush().unwrap();
        assert_eq!(running(&path, 10_001), Some(true)); // recoverable error is not a turn end
        write!(
            file,
            "{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"task_complete\"}}}}"
        )
        .unwrap();
        file.flush().unwrap();
        assert_eq!(running(&path, 10_002), Some(true)); // incomplete line is not committed
        writeln!(file).unwrap();
        file.flush().unwrap();
        assert_eq!(running(&path, 10_003), Some(false));
        drop(file);
        std::fs::write(
            &path,
            b"{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"}}\n",
        )
        .unwrap();
        assert_eq!(running(&path, 10_004), Some(true)); // truncation invalidates cached offsets
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn task_marker_quoted_in_payload_is_not_activity() {
        assert_eq!(
            boundary(br#"{"type":"response_item","payload":{"text":"task_started"}}"#),
            None
        );
        assert_eq!(
            boundary(
                br#"{"type":"event_msg","payload":{"type":"user_message","text":"task_complete"}}"#
            ),
            None
        );
        assert_eq!(boundary(br#"{"timestamp":"x","ordinal":33,"type":"event_msg","payload":{"type":"task_failed"}}"#),Some(false));
    }
}
