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
    pub auth: Option<usize>,
    pub speed: Option<f64>,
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
    let auth = a["auth_error"].as_bool().filter(|_| a["auth_checked_at"]
        .as_i64().is_some_and(|t| (0..=1200).contains(&now.saturating_sub(t))));
    let week = valid(a, "weekly", now);
    let h = if a["hourly_window_present"] == false {
        week.map(|v| v * 7.)
    } else {
        valid(a, "hourly", now)
    };
    let available = auth == Some(false) && h.is_some_and(|v| v > 0.)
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
            if auth == Some(true) || week == Some(0.) {
                s.hours.get_or_insert(0.);
            } else if auth == Some(false) && (week.is_some() || a["weekly_window_present"] == false)
            {
                *s.hours.get_or_insert(0.) += v;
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
        if self.samples.len() < 3 { return None; }
        median(&mut self.samples)
    }
}
fn median(values: &mut [f64]) -> Option<f64> {
    let n = values.len();
    if n == 0 { return None; }
    values.sort_unstable_by(f64::total_cmp);
    Some((values[n / 2] + values[(n - 1) / 2]) / 2.)
}
pub(crate) fn recent(c: &Connection, now: i64) -> rusqlite::Result<HashMap<String, Recent>> {
    let mut st = c.prepare("SELECT account_id,success=1 AND http_status BETWEEN 200 AND 299 AND coalesce(error_category,'')='',output_tokens,output_generation_ms,timestamp FROM request_logs WHERE timestamp BETWEEN ? AND ? ORDER BY timestamp DESC,id DESC LIMIT 3000")?;
    // Include the complete current second, including a write that woke the monitor.
    let mut rows = st.query([(now - 300) * 1000, now * 1000 + 999])?;
    let mut rates = HashMap::new();
    while let Some(row) = rows.next()? {
        let Ok(id) = row.get::<_, String>(0) else { continue };
        let ok = row.get::<_, bool>(1).unwrap_or(false);
        let expires = row.get::<_, i64>(4)? / 1000 + 301;
        let rate = rates.entry(id).or_insert_with(|| Recent {
            last: ok, expires, last_until: expires, samples: vec![],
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
fn aggregate(rates: HashMap<String, Recent>, eligible: &HashSet<String>, expires: &mut i64) -> Option<f64> {
    let mut all = Vec::new();
    for (id, rate) in rates {
        if eligible.contains(&id) && rate.samples.len() >= 3 {
            *expires = (*expires).min(rate.expires);
            all.extend(rate.samples);
        }
    }
    median(&mut all)
}
#[cfg(test)]
fn speed(c: &Connection, eligible: &HashSet<String>, now: i64) -> Option<f64> {
    aggregate(recent(c, now).unwrap(), eligible, &mut i64::MAX.clone())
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
    if path.metadata().ok()?.len() > 4_194_304 {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    let meta: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    Some(meta)
}
fn deadline(ids: &[String], data: &Value, now: i64) -> i64 {
    ids.iter()
        .flat_map(|id| {
            let a = &data[id];
            [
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
fn kind(path: &Path) -> u8 {
    match path.file_name().and_then(|n| n.to_str()).unwrap_or("") {
        "accounts_meta.json" | "codex_accounts.sqlite" | "codex_accounts.sqlite-wal" => QUOTA,
        "codex_local_access_logs.sqlite" | "codex_local_access_logs.sqlite-wal" => RATE,
        "state_5.sqlite" | "state_5.sqlite-wal" => CHAT,
        _ => 0,
    }
}
#[derive(Default)]
struct Monitor {
    ids: Option<Vec<String>>,
    data: Option<Value>,
    stamps: [Option<(std::time::SystemTime, u64)>; 5],
    next_quota: i64,
    next_rate: i64,
    next_mobile_chats: i64,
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
            ".cockpit_tools/codex_local_access_logs.sqlite",
            ".cockpit_tools/codex_local_access_logs.sqlite-wal",
        ]
        .iter()
        .enumerate()
        {
            if flags & (if i < 3 { QUOTA } else { RATE }) == 0 {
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
        let mut rates = dirty[3] || dirty[4] || now >= self.next_rate;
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
                rates |= eligible != self.eligible;
                self.eligible = eligible;
                next.partial |= retry;
                next.active = self.stats.active.take();
                next.speed = self.stats.speed;
                self.stats = next;
            } else {
                self.stats.partial = true;
                self.next_quota = i64::MAX
            }
        }
        if rates {
            self.next_rate = i64::MAX;
            self.stats.speed = if self.eligible.is_empty() {
                None
            } else {
                match ro(&home.join(".cockpit_tools/codex_local_access_logs.sqlite"))
                    .and_then(|db| recent(&db, now).ok())
                {
                    Some(rates) => aggregate(rates, &self.eligible, &mut self.next_rate),
                    None => {
                        self.next_rate = now + 15;
                        None
                    }
                }
            };
        }
        if flags & CHAT != 0 {
            self.stats.active = active(now)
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
    let mut chats = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        if flags == ALL {
            if let Some(w) = watch.as_mut() {
                for dir in [
                    home.join(".cockpit-smart-reset"),
                    home.join(".cockpit_tools"),
                    history::home(),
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
        if *stats.peek() != m.stats {
            stats.set(m.stats.clone())
        }
        let dt = (m.next_quota.min(m.next_rate) - chrono::Utc::now().timestamp()).clamp(0, 90);
        let wake = tokio::time::Instant::now() + Duration::from_secs(dt as u64);
        let until = wake.min(safety).min(chats);
        flags = 0;
        if watch.is_some() && tokio::time::timeout_at(until, rx.changed()).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(240)).await;
            tx.send_if_modified(|b| {
                flags = std::mem::take(b);
                false
            });
        } else {
            tokio::time::sleep_until(until).await
        }
        let at = tokio::time::Instant::now();
        if at >= chats {
            flags |= CHAT;
            chats = at + Duration::from_secs(30);
        }
        if at >= safety {
            flags = ALL;
            safety = at + Duration::from_secs(90);
        }
    }
}
pub(crate) fn running(path: &Path, now: i64) -> Option<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let m = f.metadata().ok()?;
    if now - chrono::DateTime::<chrono::Utc>::from(m.modified().ok()?).timestamp() > 900 {
        return Some(false);
    }
    f.seek(SeekFrom::Start(m.len().saturating_sub(262144)))
        .ok()?;
    let mut b = Vec::new();
    f.take(262144).read_to_end(&mut b).ok()?;
    for line in b.rsplit(|c| *c == 10) {
        if memchr::memmem::find(line, b"event_msg").is_none() {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if v["type"] != "event_msg" {
            continue;
        }
        match v["payload"]["type"].as_str() {
            Some("task_started") => return Some(true),
            Some(
                "task_complete" | "turn_aborted" | "task_failed" | "turn_failed" | "task_aborted"
                | "shutdown_complete" | "error",
            ) => return Some(false),
            _ => {}
        }
    }
    None
}
fn active(now: i64) -> Option<Vec<String>> {
    let list = history::list(&history::home()).ok()?;
    Some(
        list.into_iter()
            .filter(|c| running(&c.path, now) == Some(true))
            .map(|c| c.name)
            .collect(),
    )
}
pub fn mobile() -> Value {
    use std::sync::{Mutex, OnceLock};
    static MON: OnceLock<Mutex<Monitor>> = OnceLock::new();
    if std::env::args().any(|s| s == "--sync-fixture") {
        return serde_json::json!(Stats { hours: Some(325.), week: Some(1580.), auth: Some(2), speed: Some(62.5), active: Some(vec!["Android Fixture".into(), "Long chat title for layout".into()]), ..Stats::default() });
    }
    let Ok(mut m) = MON.get_or_init(|| Mutex::new(Monitor::default())).lock() else {
        return serde_json::json!(Stats::default());
    };
    let now = chrono::Utc::now().timestamp();
    if let Some(home) = std::env::home_dir() {
        // Share the expensive activity scan across phones and PiP refreshes.
        let mut flags = QUOTA | RATE;
        if now >= m.next_mobile_chats || m.next_mobile_chats > now + 15 {
            flags |= CHAT;
            m.next_mobile_chats = now + 15;
        }
        m.refresh(&home, flags, now);
    }
    let mut result = serde_json::json!(&m.stats);
    let next = m.next_quota.min(m.next_rate).min(m.next_mobile_chats);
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
const DEFAULT_ALPHA: u8 = 88;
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
#[component]
pub fn Panel(mut expanded: Signal<bool>) -> Element {
    let demo = std::env::args().any(|a| matches!(a.as_str(), "--smoke" | "--demo" | "--demo-html"));
    let stats = use_signal(move || {
        if demo {
            Stats {
                hours: Some(325.),
                week: Some(1276.),
                speed: Some(62.5),
                auth: Some(2),
                active: Some(vec![
                    "Cockdex".into(),
                    "Fish Sort · Android".into(),
                    "ABook Lead".into(),
                ]),
                partial: false,
                waiting: 0,
            }
        } else {
            Stats::default()
        }
    });
    let mut level = use_signal(alpha);
    let mut settings = use_signal(|| false);
    let mut failed = use_signal(|| false);
    use_future(move || async move {
        if !demo {
            observe(stats).await
        }
    });
    let s = stats();
    let rows = s.active.unwrap_or_default();
    let count = if stats.read().active.is_some() {
        rows.len().to_string()
    } else {
        "—".into()
    };
    let values = [
        ("5 giờ", percent(s.hours)),
        ("Tuần", percent(s.week)),
        (
            "tok/s",
            s.speed.map(|n| format!("{n:.1}")).unwrap_or("—".into()),
        ),
        (
            "Lỗi auth",
            s.auth.map(|n| n.to_string()).unwrap_or("—".into()),
        ),
    ];
    rsx! {div{class:"mini",style:"--alpha:{level()}%;",
    div{class:"minihead",div{class:"grip",onmousedown:move|_|{let _=dioxus::desktop::window().window.drag_window();},Icon{name:"logo"} strong{"Cockdex"} span{"Đang chạy · {count}"}}
    button{class:"icon pipSettings",aria_label:"Độ đục nền",title:"Độ đục nền",onclick:move|_|settings.toggle(),Icon{name:"adjust"}}
    button{class:"icon restore",title:"Mở rộng",aria_label:"Mở rộng",onclick:move|_|expanded.set(false),Icon{name:"expand"}}}
    if settings(){div{class:"opacityPanel",label{r#for:"opacity","Độ đục nền" b{"{level()}%"}}
    input{id:"opacity",r#type:"range",min:"0",max:"100",step:"1",value:"{level()}",
        oninput:move|e|if let Ok(v)=e.value().parse::<u8>(){level.set(v.min(100))},
        onchange:move|e|if let Ok(v)=e.value().parse::<u8>(){failed.set(!save(v.min(100)))}
    }
    button{onclick:move|_|{level.set(DEFAULT_ALPHA);failed.set(!save(DEFAULT_ALPHA))},"Mặc định · 88%"}
    if failed(){small{"Không lưu được tùy chọn"}}
    }}else{
    div{class:"meters",title:"Tốc độ trung vị trong 5 phút gần đây",for (i,(label,val)) in values.into_iter().enumerate(){div{class:if i==3&&s.auth.unwrap_or(0)>0{"bad"}else{""},small{"{label}"} b{"{val}"}}}}
    div{class:"minirows",for name in rows.iter().take(3){div{span{} strong{title:"{name}","{name}"}}}
    if rows.is_empty(){small{if count=="—"{"Chưa có dữ liệu phiên"}else{"Không có phiên đang chạy"}}}}
    if s.waiting>0{small{class:"incomplete","Đang chờ cập nhật · {s.waiting} tài khoản"}}else if s.partial{small{class:"incomplete","Dữ liệu chưa đầy đủ"}}}
    }}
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
    }
    #[test]
    fn no_stale_rate() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("create table request_logs(id integer primary key,account_id,success,http_status,error_category,output_tokens,output_generation_ms,timestamp);").unwrap();
        let set = HashSet::from(["a".to_string()]);
        for _ in 0..3 {
            c.execute_batch(
                "insert into request_logs values(null,'a',1,200,null,500,10000,1000000)",
            )
            .unwrap()
        }
        assert_eq!(speed(&c, &set, 1001), Some(50.));
        assert_eq!(speed(&c, &set, 1301), None);
        c.execute_batch("insert into request_logs values(null,'a',0,504,'timeout',0,0,1002999)")
            .unwrap();
        assert_eq!(speed(&c, &set, 1002), None);
        assert!(!recent(&c, 1002).unwrap()["a"].last);
    }
}
