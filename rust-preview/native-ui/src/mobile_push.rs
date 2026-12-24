//! Only a paired PeerLink connection may register or resolve a wake hint.
//! Firebase never receives a title, message, session identifier or command.
use claudex_push_sender::{SendError, Sender};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex, Weak},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

// Reuse the desktop sampler. No additional catalog scan or timer per phone.
static WIDGET_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub fn observe_metrics(value: impl std::hash::Hash) {
    use std::hash::Hasher;
    let mut hash = std::hash::DefaultHasher::new();
    value.hash(&mut hash);
    WIDGET_REVISION.store(hash.finish().max(1), std::sync::atomic::Ordering::Relaxed);
}

#[derive(Clone)]
struct Device {
    id: String,
    token: String,
    probe: bool,
    feed: bool,
    widget: bool,
    issued: u64,
    expires: u64,
}
#[derive(Clone, PartialEq, Eq, Hash)]
struct Registration {
    installation: String,
    token: String,
    issued: u64,
}
impl Device {
    fn registration(&self) -> Registration {
        Registration {
            installation: self.id.clone(),
            token: self.token.clone(),
            issued: self.issued,
        }
    }
}

const LEASE: u64 = 48 * 3600 * 1000;
const HINT_LIFETIME: u64 = 60000;
const MAX_HINTS: usize = 1024;
const MAX_ATTEMPTS: u8 = 3;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
struct Hint {
    registration: Registration,
    expires: u64,
    value: Value,
    revision: u64,
    delivery: DeliveryState,
}
#[derive(Clone, Copy)]
enum DeliveryState {
    Pending { attempts: u8, next_at: u64 },
    Sending { attempts: u8 },
    Settled,
}
enum Staged {
    Queued(String),
    Obsolete,
    Busy,
}
struct Delivery {
    event: String,
    registration: Registration,
    data: BTreeMap<String, String>,
    silent: bool,
}
struct State {
    db: Connection,
    events: HashMap<String, Hint>,
}
pub struct Hub {
    owner: String,
    state: Mutex<State>,
}
impl Hub {
    pub fn start(key: &str) -> Option<Arc<Self>> {
        let dir = crate::settings_root();
        if crate::is_fixture() || !dir.join("fcm-service-account.json").is_file() {
            return None;
        }
        let path = dir.join("native-push.sqlite");
        if path.is_symlink() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(&path)
                .ok()?;
        }
        let db = Connection::open(path).ok()?;
        let owner = Sha256::digest(key.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let hub = Self::open(db, owner)?;
        let weak = Arc::downgrade(&hub);
        std::thread::Builder::new()
            .name("claudex-wake".into())
            .spawn(move || dispatch(weak))
            .ok()?;
        Some(hub)
    }
    fn open(db: Connection, owner: String) -> Option<Arc<Self>> {
        db.execute_batch("PRAGMA secure_delete=ON;
            CREATE TABLE IF NOT EXISTS devices(owner TEXT, installation TEXT, token TEXT, issued INTEGER, expires INTEGER, probe INTEGER, PRIMARY KEY(owner,installation));").ok()?;
        // Existing clients subscribed to notifications only.
        for (column, default) in [("feed", 1), ("widget", 0)] {
            if !db
                .prepare("SELECT * FROM devices")
                .ok()?
                .column_names()
                .contains(&column)
            {
                db.execute_batch(&format!(
                    "ALTER TABLE devices ADD COLUMN {column} INTEGER NOT NULL DEFAULT {default}"
                ))
                .ok()?;
            }
        }
        db.execute("DELETE FROM devices WHERE expires<=?", [now()])
            .ok()?;
        Some(Arc::new(Self {
            owner,
            state: Mutex::new(State {
                db,
                events: HashMap::new(),
            }),
        }))
    }
    pub fn answer(&self, request: &Value) -> Option<Value> {
        let mut state = self.state.lock().ok()?;
        let time = now();
        state.events.retain(|_, hint| {
            hint.expires > time || matches!(hint.delivery, DeliveryState::Sending { .. })
        });
        if request["action"] == "push_event" {
            let hint = state.events.get(request["event_id"].as_str()?)?;
            return Some(hint.value.clone());
        }
        let installation = request["installation"].as_str()?;
        let token = request["token"].as_str()?;
        let issued = request["issued"].as_u64()?;
        let feed = request["enabled"].as_bool()?;
        let widget = request.get("widget").map_or(Some(false), Value::as_bool)?;
        let enabled = feed || widget;
        if request["action"] != "push_register"
            || Uuid::parse_str(installation).ok()?.to_string() != installation
            || token.is_empty()
            || token.len() > 4096
            || !token.bytes().all(|b| b.is_ascii_graphic())
            || issued.abs_diff(time) > 300000
        {
            return None;
        }
        let tx = state.db.transaction().ok()?;
        tx.execute("DELETE FROM devices WHERE expires<=?", [time])
            .ok()?;
        let count: i64 = tx
            .query_row(
                "SELECT count(*) FROM devices WHERE owner=?1 AND installation<>?2",
                params![self.owner, installation],
                |r| r.get(0),
            )
            .ok()?;
        if enabled && count >= 16 {
            return None;
        }
        // A short tombstone keeps a timed-out opt-in from undoing opt-out.
        let wrote=tx.execute("INSERT INTO devices(owner,installation,token,issued,expires,probe,feed,widget)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(owner,installation) DO UPDATE SET
             token=excluded.token, issued=excluded.issued, expires=excluded.expires, probe=excluded.probe, feed=excluded.feed, widget=excluded.widget
             WHERE excluded.issued>devices.issued",params![self.owner,installation,if enabled{token}else{""},issued,time+if enabled{LEASE}else{600000},feed,feed,widget]).ok()?;
        tx.commit().ok()?;
        if wrote == 1 {
            state
                .events
                .retain(|_, hint| hint.registration.installation != installation);
        }
        Some(json!({"ok":wrote==1}))
    }
    fn devices(&self) -> Option<Vec<Device>> {
        let state = self.state.lock().ok()?;
        let mut q=state.db.prepare("SELECT installation,token,probe,feed,widget,issued,expires FROM devices WHERE owner=? AND expires>? AND token<>''").ok()?;
        q.query_map(params![self.owner, now()], |row| {
            Ok(Device {
                id: row.get(0)?,
                token: row.get(1)?,
                probe: row.get(2)?,
                feed: row.get(3)?,
                widget: row.get(4)?,
                issued: row.get(5)?,
                expires: row.get(6)?,
            })
        })
        .ok()?
        .collect::<Result<Vec<_>, _>>()
        .ok()
    }
    fn current(
        &self,
        db: &Connection,
        key: &Registration,
        silent: bool,
        time: u64,
    ) -> rusqlite::Result<bool> {
        db.query_row("SELECT EXISTS(SELECT 1 FROM devices WHERE owner=?1 AND installation=?2 AND token=?3 AND issued=?4 AND expires>?5 AND (CASE WHEN ?6 THEN widget ELSE feed END)=1)",
            params![self.owner,key.installation,key.token,key.issued,time,silent], |r|r.get(0))
    }
    fn stage(&self, device: &Device, mut value: Value, revision: u64, time: u64) -> Staged {
        let Ok(mut state) = self.state.lock() else {
            return Staged::Busy;
        };
        let key = device.registration();
        let probe = value["kind"] == "ready";
        match self.current(&state.db, &key, value["kind"] == "metrics", time) {
            Ok(true) => {}
            Ok(false) => return Staged::Obsolete,
            Err(_) => return Staged::Busy,
        }
        state
            .events
            .retain(|_, h| h.expires > time || matches!(h.delivery, DeliveryState::Sending { .. }));
        if state.events.len() >= MAX_HINTS {
            return Staged::Busy;
        }
        let event = Uuid::new_v4().to_string();
        let expires = time.saturating_add(HINT_LIFETIME).min(device.expires);
        if !probe && value["kind"] != "metrics" {
            value["source_id"] = value["id"].clone();
        }
        value["id"] = json!(event);
        state.events.insert(
            event.clone(),
            Hint {
                registration: key,
                expires,
                value,
                revision,
                delivery: DeliveryState::Pending {
                    attempts: 0,
                    next_at: time,
                },
            },
        );
        Staged::Queued(event)
    }
    fn begin(&self, event: &str, time: u64) -> Option<Delivery> {
        let mut state = self.state.lock().ok()?;
        let hint = state.events.get(event)?;
        let DeliveryState::Pending { attempts, next_at } = hint.delivery else {
            return None;
        };
        if hint.expires <= time
            || attempts >= MAX_ATTEMPTS
            || !self
                .current(
                    &state.db,
                    &hint.registration,
                    hint.value["kind"] == "metrics",
                    time,
                )
                .ok()?
        {
            state.events.remove(event);
            return None;
        }
        if next_at > time {
            return None;
        }
        let hint = state.events.get_mut(event)?;
        hint.delivery = DeliveryState::Sending {
            attempts: attempts + 1,
        };
        Some(Delivery {
            event: event.to_owned(),
            registration: hint.registration.clone(),
            silent: hint.value["kind"] == "metrics",
            data: BTreeMap::from([
                ("event_id".into(), event.to_owned()),
                ("owner".into(), self.owner.clone()),
                ("expires_at_ms".into(), hint.expires.to_string()),
            ]),
        })
    }
    fn finish(
        &self,
        event: &str,
        result: Result<(), SendError>,
        time: u64,
    ) -> Option<(Registration, u64)> {
        let mut state = self.state.lock().ok()?;
        let hint = state.events.get(event)?;
        let DeliveryState::Sending { attempts } = hint.delivery else {
            return None;
        };
        if !self
            .current(
                &state.db,
                &hint.registration,
                hint.value["kind"] == "metrics",
                time,
            )
            .ok()?
        {
            state.events.remove(event);
            return None;
        }
        let key = hint.registration.clone();
        if hint.expires <= time {
            if hint.value["kind"] == "ready" {
                let _ = state.db.execute("UPDATE devices SET probe=0 WHERE owner=?1 AND installation=?2 AND token=?3 AND issued=?4",
                    params![self.owner,key.installation,key.token,key.issued]);
            }
            state.events.remove(event);
            return None;
        }
        if result == Err(SendError::Unregistered) {
            // Never remove a replacement token/registration after old HTTP returns.
            let _ = state.db.execute(
                "DELETE FROM devices WHERE owner=?1 AND installation=?2 AND token=?3 AND issued=?4",
                params![self.owner, key.installation, key.token, key.issued],
            );
            state.events.retain(|_, h| h.registration != key);
            return None;
        }
        let hint = state.events.get_mut(event)?;
        hint.delivery = match result {
            // Rejected means known not accepted (including OAuth/preflight
            // errors). A transport error is Uncertain and must never replay.
            Err(SendError::Rejected) if attempts < MAX_ATTEMPTS => DeliveryState::Pending {
                attempts,
                next_at: time.saturating_add(3000 * (1u64 << (attempts - 1))),
            },
            _ => DeliveryState::Settled,
        };
        let probe_terminal =
            hint.value["kind"] == "ready" && matches!(hint.delivery, DeliveryState::Settled);
        let revision = hint.revision;
        if probe_terminal {
            // Persist only after the outcome: accepted, uncertain, or bounded
            // rejection exhaustion consumes this registration's one probe.
            // This is not a delivery-success flag; it prevents restart replay.
            let _ = state.db.execute("UPDATE devices SET probe=0 WHERE owner=?1 AND installation=?2 AND token=?3 AND issued=?4",
                params![self.owner,key.installation,key.token,key.issued]);
        }
        if result.is_ok() {
            return (revision != 0).then_some((key, revision));
        }
        None
    }
    fn pending(&self, event: &str, time: u64) -> bool {
        self.state.lock().ok().is_some_and(|s| {
            s.events
                .get(event)
                .is_some_and(|h| h.expires > time && !matches!(h.delivery, DeliveryState::Settled))
        })
    }
    fn deliver_pending(
        host: &Weak<Self>,
        clock: impl Fn() -> u64,
        mut send: impl FnMut(&str, &BTreeMap<String, String>, bool) -> Result<(), SendError>,
    ) -> Vec<(Registration, u64)> {
        let Some(hub) = host.upgrade() else {
            return Vec::new();
        };
        let events = hub
            .state
            .lock()
            .ok()
            .map(|s| {
                s.events
                    .iter()
                    .filter_map(|(id, h)| {
                        matches!(h.delivery,DeliveryState::Pending {next_at,..} if next_at<=clock())
                            .then(|| id.clone())
                    })
                    .take(16)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        drop(hub);
        let mut accepted = Vec::new();
        for event in events {
            let Some(hub) = host.upgrade() else { break };
            let delivery = hub.begin(&event, clock());
            drop(hub);
            let Some(delivery) = delivery else { continue };
            // No registry lock or strong host ownership survives HTTP.
            let result = send(
                &delivery.registration.token,
                &delivery.data,
                delivery.silent,
            );
            if let Err(error) = result {
                eprintln!("claudex_push: {error}");
            }
            let Some(hub) = host.upgrade() else { break };
            if let Some(value) = hub.finish(&delivery.event, result, clock()) {
                accepted.push(value);
            }
        }
        accepted
    }
}
struct FeedBatch {
    cursor: String,
    remaining: VecDeque<(Device, Value)>,
}
#[derive(Default)]
struct DispatchQueue {
    cursor: String,
    batch: Option<FeedBatch>,
    ready: HashSet<Registration>,
    widgets: HashMap<Registration, (u64, String)>,
    accepted_widgets: HashMap<Registration, (u64, u64)>,
}
impl DispatchQueue {
    fn retain(&mut self, devices: &[Device]) {
        self.ready
            .retain(|key| devices.iter().any(|d| d.feed && d.registration() == *key));
        self.widgets
            .retain(|key, _| devices.iter().any(|d| d.widget && d.registration() == *key));
        self.accepted_widgets
            .retain(|key, _| devices.iter().any(|d| d.widget && d.registration() == *key));
        if devices.is_empty() {
            self.cursor.clear();
            self.batch = None;
        }
    }
    fn admit_feed(&mut self, hub: &Hub, time: u64) {
        if let Some(batch) = &mut self.batch {
            while let Some((device, value)) = batch.remaining.front() {
                match hub.stage(device, value.clone(), 0, time) {
                    Staged::Queued(_) | Staged::Obsolete => {
                        batch.remaining.pop_front();
                    }
                    Staged::Busy => return,
                }
            }
            // The cursor commits only after every recipient is either safely
            // staged for bounded delivery or no longer eligible. Partial
            // admission resumes at the remaining item, never restages a send.
            self.cursor = batch.cursor.clone();
            self.batch = None;
        }
    }
    fn stage_refreshes(&mut self, hub: &Hub, devices: &[Device], revision: u64, time: u64) {
        self.retain(devices);
        for device in devices {
            let key = device.registration();
            if device.feed && device.probe && !self.ready.contains(&key) {
                if let Staged::Queued(_) = hub.stage(
                    device,
                    json!({"kind":"ready","installation":device.id}),
                    0,
                    time,
                ) {
                    // Also suppress recreation after an uncertain/exhausted
                    // attempt. A fresh registration explicitly permits a probe.
                    self.ready.insert(key.clone());
                }
            }
            let changed = self
                .widgets
                .get(&key)
                .is_none_or(|(old, _)| *old != revision);
            let pending = self
                .widgets
                .get(&key)
                .is_some_and(|(_, event)| hub.pending(event, time));
            let cooled = self
                .accepted_widgets
                .get(&key)
                .is_none_or(|(_, at)| time.saturating_sub(*at) >= 45000);
            if device.widget && revision != 0 && changed && !pending && cooled {
                if let Staged::Queued(event) = hub.stage(
                    device,
                    json!({"kind":"metrics","installation":device.id}),
                    revision,
                    time,
                ) {
                    self.widgets.insert(key, (revision, event));
                }
            }
        }
    }
}
fn dispatch(host: Weak<Hub>) {
    let mut queue = DispatchQueue::default();
    let mut sender = None;
    loop {
        std::thread::sleep(Duration::from_secs(3));
        let Some(hub) = host.upgrade() else { return };
        let Some(devices) = hub.devices() else {
            continue;
        };
        queue.retain(&devices);
        if devices.is_empty() {
            continue;
        }
        if sender.is_none() {
            sender =
                Sender::from_file(&crate::settings_root().join("fcm-service-account.json")).ok();
        }
        let Some(sender) = &mut sender else {
            drop(hub);
            std::thread::sleep(Duration::from_secs(30));
            continue;
        };
        // A transient send rejection cannot consume a feed event: admit it to
        // the retained bounded outbox before moving the poll cursor forward.
        if queue.batch.is_none() && devices.iter().any(|d| d.feed) {
            if let Ok(notices) = crate::mobile_notices::poll(&queue.cursor) {
                if let Some(next) = notices["cursor"].as_str() {
                    let mut remaining = VecDeque::new();
                    if let Some(events) = notices["events"].as_array() {
                        for device in devices.iter().filter(|d| d.feed) {
                            remaining.extend(
                                events.iter().cloned().map(|value| (device.clone(), value)),
                            );
                        }
                    }
                    queue.batch = Some(FeedBatch {
                        cursor: next.to_owned(),
                        remaining,
                    });
                }
            }
        } else if !devices.iter().any(|d| d.feed) {
            queue.cursor.clear();
            queue.batch = None;
        }
        queue.admit_feed(&hub, now());
        let revision = WIDGET_REVISION.load(std::sync::atomic::Ordering::Relaxed);
        queue.stage_refreshes(&hub, &devices, revision, now());
        drop(hub);
        let accepted = Hub::deliver_pending(&host, now, |token, data, silent| {
            if silent {
                sender.send_widget(token, data)
            } else {
                sender.send(token, data)
            }
        });
        for (key, revision) in accepted {
            // Only an accepted metrics hint starts the 45s cooldown.
            queue.accepted_widgets.insert(key, (revision, now()));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn hub() -> Arc<Hub> {
        Hub::open(Connection::open_in_memory().unwrap(), "owner".into()).unwrap()
    }
    fn register(hub: &Hub, id: &str, token: &str, feed: bool, widget: bool, issued: u64) -> bool {
        hub.answer(&json!({"action":"push_register","installation":id,"token":token,"enabled":feed,"widget":widget,"issued":issued})).unwrap()["ok"] == true
    }
    fn device(hub: &Hub) -> Device {
        hub.devices().unwrap().pop().unwrap()
    }
    fn stage(hub: &Hub, device: &Device, value: Value, revision: u64, time: u64) -> String {
        let Staged::Queued(event) = hub.stage(device, value, revision, time) else {
            panic!("fixture stage")
        };
        event
    }
    #[test]
    fn registration_rotation_and_revocation_invalidate_inflight_hints() {
        let hub = hub();
        let id = Uuid::new_v4().to_string();
        let t = now();
        assert!(register(&hub, &id, "first", true, false, t));
        let first = device(&hub);
        let event = stage(
            &hub,
            &first,
            json!({"kind":"completed","thread":"private","id":"source","body":"private"}),
            0,
            t,
        );
        let delivery = hub.begin(&event, t).unwrap();
        assert_eq!(delivery.data.len(), 3);
        assert!(
            !serde_json::to_string(&delivery.data)
                .unwrap()
                .contains("private")
        );
        let fetch = || hub.answer(&json!({"action":"push_event","event_id":event}));
        assert_eq!(fetch().unwrap()["source_id"], "source");
        assert!(register(&hub, &id, "second", true, false, t + 1));
        assert!(fetch().is_none());
        hub.finish(&event, Err(SendError::Unregistered), t + 1);
        assert_eq!(device(&hub).token, "second");
        assert!(matches!(
            hub.stage(&first, json!({"kind":"completed"}), 0, t + 1),
            Staged::Obsolete
        ));
        assert!(register(&hub, &id, "second", false, false, t + 2));
        assert!(!register(&hub, &id, "second", true, false, t + 1));
        assert!(hub.devices().unwrap().is_empty());
        assert!(register(&hub, &id, "third", false, true, t + 3));
        let d = device(&hub);
        assert!(d.widget && !d.feed && !d.probe);
        assert!(matches!(
            hub.stage(&d, json!({"kind":"question"}), 0, t + 3),
            Staged::Obsolete
        ));
        let metrics = stage(
            &hub,
            &d,
            json!({"kind":"metrics","installation":id}),
            1,
            t + 3,
        );
        assert_eq!(
            hub.answer(&json!({"action":"push_event","event_id":metrics}))
                .unwrap()["installation"],
            id
        );
    }
    #[test]
    fn rejected_probe_retains_flag_retries_same_id_and_clears_only_after_outcome() {
        let hub = hub();
        let id = Uuid::new_v4().to_string();
        let t = now();
        register(&hub, &id, "first", true, false, t);
        let mut queue = DispatchQueue::default();
        queue.stage_refreshes(&hub, &hub.devices().unwrap(), 0, t);
        assert!(device(&hub).probe);
        let mut calls = Vec::new();
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t,
            |_, data, _| {
                calls.push(data["event_id"].clone());
                Err(SendError::Rejected)
            },
        );
        assert!(device(&hub).probe);
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t + 2999,
            |_, _, _| panic!("retry too soon"),
        );
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t + 3000,
            |_, data, _| {
                calls.push(data["event_id"].clone());
                Ok(())
            },
        );
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0], calls[1]);
        assert!(!device(&hub).probe);
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t + 9000,
            |_, _, _| panic!("accepted probe replay"),
        );
    }
    #[test]
    fn uncertain_probe_is_not_retried_or_recreated_even_with_new_dispatch_queue() {
        let hub = hub();
        let id = Uuid::new_v4().to_string();
        let t = now();
        register(&hub, &id, "first", true, false, t);
        let mut queue = DispatchQueue::default();
        queue.stage_refreshes(&hub, &hub.devices().unwrap(), 0, t);
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t,
            |_, _, _| Err(SendError::Uncertain),
        );
        assert!(!device(&hub).probe); // persisted after HTTP, not success acknowledgement
        let count = hub.state.lock().unwrap().events.len();
        let mut restarted = DispatchQueue::default();
        restarted.stage_refreshes(&hub, &hub.devices().unwrap(), 0, t + 10000);
        assert_eq!(hub.state.lock().unwrap().events.len(), count);
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t + 10000,
            |_, _, _| panic!("uncertain replay"),
        );
    }

    #[test]
    fn expiry_during_http_keeps_terminal_probe_bookkeeping_until_outcome() {
        let hub = hub();
        let id = Uuid::new_v4().to_string();
        let t = now();
        register(&hub, &id, "first", true, false, t);
        let d = device(&hub);
        let event = stage(&hub, &d, json!({"kind":"ready"}), 0, t);
        hub.begin(&event, t + HINT_LIFETIME - 1).unwrap();
        // A concurrent admission/prune must not discard Sending before its
        // uncertain outcome can consume the persistent one-probe flag.
        stage(
            &hub,
            &d,
            json!({"kind":"completed","id":"later"}),
            0,
            t + HINT_LIFETIME + 1,
        );
        assert!(hub.state.lock().unwrap().events.contains_key(&event));
        hub.finish(&event, Err(SendError::Uncertain), t + HINT_LIFETIME + 1);
        assert!(!device(&hub).probe);
        assert!(!hub.state.lock().unwrap().events.contains_key(&event));
    }
    #[test]
    fn metrics_cooldown_begins_at_acceptance_not_at_staging_or_rejection() {
        let hub = hub();
        let id = Uuid::new_v4().to_string();
        let t = now();
        register(&hub, &id, "widget", false, true, t);
        let mut queue = DispatchQueue::default();
        queue.stage_refreshes(&hub, &hub.devices().unwrap(), 10, t);
        let event = queue.widgets[&device(&hub).registration()].1.clone();
        let rejected = Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t,
            |_, _, silent| {
                assert!(silent);
                Err(SendError::Rejected)
            },
        );
        assert!(rejected.is_empty());
        assert!(queue.accepted_widgets.is_empty());
        queue.stage_refreshes(&hub, &hub.devices().unwrap(), 11, t + 1000);
        assert_eq!(hub.state.lock().unwrap().events.len(), 1);
        let accepted = Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t + 3000,
            |_, data, _| {
                assert_eq!(data["event_id"], event);
                Ok(())
            },
        );
        assert_eq!(accepted.len(), 1);
        for (key, revision) in accepted {
            queue.accepted_widgets.insert(key, (revision, t + 3000));
        }
        queue.stage_refreshes(&hub, &hub.devices().unwrap(), 11, t + 47999);
        assert_eq!(hub.state.lock().unwrap().events.len(), 1);
        queue.stage_refreshes(&hub, &hub.devices().unwrap(), 11, t + 48000);
        assert_eq!(hub.state.lock().unwrap().events.len(), 2);
    }
    #[test]
    fn retries_are_bounded_expire_and_do_not_retarget_same_token_reregistration() {
        let hub = hub();
        let id = Uuid::new_v4().to_string();
        let t = now();
        register(&hub, &id, "first", true, false, t);
        let mut queue = DispatchQueue::default();
        queue.stage_refreshes(&hub, &hub.devices().unwrap(), 0, t);
        let mut ids = Vec::new();
        for at in [t, t + 3000, t + 9000, t + 21000] {
            Hub::deliver_pending(
                &Arc::downgrade(&hub),
                || at,
                |_, data, _| {
                    ids.push(data["event_id"].clone());
                    Err(SendError::Rejected)
                },
            );
        }
        assert_eq!(ids.len(), 3);
        assert!(ids.iter().all(|id| id == &ids[0]));
        assert!(!device(&hub).probe);
        let mut restarted = DispatchQueue::default();
        restarted.stage_refreshes(&hub, &hub.devices().unwrap(), 0, t + 22000);
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t + 22000,
            |_, _, _| panic!("retry exhaustion replay"),
        );
        let old = device(&hub);
        let event = stage(
            &hub,
            &old,
            json!({"kind":"completed","id":"source"}),
            0,
            t + 23000,
        );
        register(&hub, &id, "first", true, false, t + 1);
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t + 24000,
            |_, _, _| panic!("old generation retargeted"),
        );
        assert!(!hub.pending(&event, t + 24000));
        let expiring = stage(
            &hub,
            &device(&hub),
            json!({"kind":"completed","id":"expires"}),
            0,
            t,
        );
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t + HINT_LIFETIME,
            |_, _, _| panic!("expired hint sent"),
        );
        assert!(!hub.pending(&expiring, t + HINT_LIFETIME));
    }
    #[test]
    fn revoke_during_retry_or_rotation_during_http_cannot_send_or_delete_new_registration() {
        let hub = hub();
        let id = Uuid::new_v4().to_string();
        let t = now();
        register(&hub, &id, "first", true, false, t);
        stage(&hub, &device(&hub), json!({"kind":"ready"}), 0, t);
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t,
            |_, _, _| Err(SendError::Rejected),
        );
        register(&hub, &id, "first", false, false, t + 1);
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t + 3000,
            |_, _, _| panic!("revoked retry"),
        );
        register(&hub, &id, "old", true, false, t + 2);
        stage(&hub, &device(&hub), json!({"kind":"ready"}), 0, t + 2);
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t + 3,
            |_, _, _| {
                assert!(register(&hub, &id, "replacement", true, false, t + 3));
                Err(SendError::Unregistered)
            },
        );
        assert_eq!(device(&hub).token, "replacement");
        assert!(device(&hub).probe);
        stage(&hub, &device(&hub), json!({"kind":"ready"}), 0, t + 4);
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t + 4,
            |_, _, _| Err(SendError::Unregistered),
        );
        assert!(hub.devices().unwrap().is_empty());
    }
    #[test]
    fn admitted_feed_survives_http_rejection_after_cursor_advance() {
        let hub = hub();
        let id = Uuid::new_v4().to_string();
        let t = now();
        register(&hub, &id, "first", true, false, t);
        let mut queue = DispatchQueue {
            cursor: "old".into(),
            batch: Some(FeedBatch {
                cursor: "next".into(),
                remaining: VecDeque::from([(
                    device(&hub),
                    json!({"kind":"completed","id":"source"}),
                )]),
            }),
            ..Default::default()
        };
        queue.admit_feed(&hub, t);
        assert_eq!(queue.cursor, "next");
        assert!(queue.batch.is_none());
        let mut ids = Vec::new();
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t,
            |_, data, _| {
                ids.push(data["event_id"].clone());
                Err(SendError::Rejected)
            },
        );
        Hub::deliver_pending(
            &Arc::downgrade(&hub),
            || t + 3000,
            |_, data, _| {
                ids.push(data["event_id"].clone());
                Ok(())
            },
        );
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], ids[1]);
        assert_eq!(
            hub.answer(&json!({"action":"push_event","event_id":ids[0]}))
                .unwrap()["source_id"],
            "source"
        );
    }
    #[test]
    fn full_outbox_holds_cursor_and_resumes_partial_batch_without_duplicate_stage() {
        let hub = hub();
        let id = Uuid::new_v4().to_string();
        let t = now();
        register(&hub, &id, "first", true, false, t);
        let d = device(&hub);
        for _ in 0..MAX_HINTS - 1 {
            stage(&hub, &d, json!({"kind":"completed","id":"filler"}), 0, t);
        }
        let mut queue = DispatchQueue {
            cursor: "old".into(),
            batch: Some(FeedBatch {
                cursor: "next".into(),
                remaining: VecDeque::from([
                    (d.clone(), json!({"kind":"completed","id":"one"})),
                    (d, json!({"kind":"completed","id":"two"})),
                ]),
            }),
            ..Default::default()
        };
        queue.admit_feed(&hub, t);
        assert_eq!(queue.cursor, "old");
        assert_eq!(queue.batch.as_ref().unwrap().remaining.len(), 1);
        {
            let mut state = hub.state.lock().unwrap();
            let remove = state
                .events
                .iter()
                .find(|(_, h)| h.value["source_id"] == "filler")
                .unwrap()
                .0
                .clone();
            state.events.remove(&remove);
        }
        queue.admit_feed(&hub, t);
        assert_eq!(queue.cursor, "next");
        assert!(queue.batch.is_none());
        assert_eq!(
            hub.state
                .lock()
                .unwrap()
                .events
                .values()
                .filter(|h| h.value["source_id"] == "one")
                .count(),
            1
        );
    }
}
