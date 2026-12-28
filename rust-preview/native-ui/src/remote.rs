use serde_json::Value;
use std::time::{Duration, Instant};

const FIRST_READ: Duration = Duration::from_secs(6);
// Regular foreground reads are 5s apart. Only check an established route
// after a gap, never on a cold dial, nor by waking the phone on a timer.
const IDLE_GAP: Duration = Duration::from_secs(8);
const IDLE_PROBE: Duration = Duration::from_millis(1100);
// Both ends give a silent connection up after half a minute. Past that a live
// one answers at once, and to dial again is quicker than to hope.
const AWAY_GAP: Duration = Duration::from_secs(30);
const AWAY_PROBE: Duration = Duration::from_millis(500);

// One UI can show only one paired desktop. Coalesce a burst of transport
// recoveries into a single early list refresh for that exact desktop.
#[derive(Default)]
struct ListRefresh(std::sync::Mutex<Option<[u8; 32]>>);

impl ListRefresh {
    fn request(&self, id: [u8; 32]) {
        if let Ok(mut pending) = self.0.lock() {
            *pending = Some(id);
        }
    }

    fn take_when_idle(&self, id: [u8; 32], busy: bool) -> bool {
        if busy {
            return false;
        }
        self.0
            .lock()
            .is_ok_and(|mut slot| slot.take_if(|key| *key == id).is_some())
    }
}

static LIST_REFRESH: ListRefresh = ListRefresh(std::sync::Mutex::new(None));

fn host_id(pair: &peerlink::PairKey) -> Result<[u8; 32], String> {
    use sha2::{Digest, Sha256};
    Ok(Sha256::digest(peerlink::phone_id(pair)?.as_bytes()).into())
}

#[cfg(target_os = "android")]
pub fn take_list_refresh(code: &str, busy: bool) -> bool {
    peerlink::PairKey::new("com.riseon.cockdex", code.trim())
        .and_then(|key| host_id(&key))
        .is_ok_and(|id| LIST_REFRESH.take_when_idle(id, busy))
}

// On a weak network a long reply takes longer than a dead one is waited for. To
// cut it off and ask for all of it again would never end: wait longer there,
// and ask for less.
const WEAK_TRIP: Duration = Duration::from_millis(400);
const WEAK_READ: Duration = Duration::from_secs(16);
const WEAK_PAGE: u64 = 12;
#[derive(Default)]
struct Weak {
    trip: Duration,
    /// When a reply came too late over a route that was there.
    late: Option<Instant>,
}
impl Weak {
    fn now(&self, now: Instant) -> bool {
        self.trip >= WEAK_TRIP
            || self
                .late
                .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(60))
    }
    /// How long a sign of life may take.
    fn sign(&self, usual: Duration) -> Duration {
        usual.max(self.trip * 4).min(Duration::from_secs(5))
    }
}
static WEAK: std::sync::Mutex<Weak> = std::sync::Mutex::new(Weak {
    trip: Duration::ZERO,
    late: None,
});
pub fn weak() -> bool {
    WEAK.lock().is_ok_and(|weak| weak.now(Instant::now()))
}
fn sign_of_life(usual: Duration) -> Duration {
    WEAK.lock().map_or(usual, |weak| weak.sign(usual))
}
/// The same read, asking for a page that a weak network can carry.
fn smaller(body: &Value) -> Value {
    let mut body = body.clone();
    if body["action"] == "history" {
        let limit = body["limit"].as_u64().unwrap_or(WEAK_PAGE);
        body["limit"] = limit.min(WEAK_PAGE).into();
    }
    body
}

#[derive(Default)]
struct HostState {
    active: usize,
    revision: u64,
    recovering: bool,
    read_deadline: Option<Instant>,
    last_success: Option<Instant>,
    last_healthy_check: Option<Instant>,
    // `Instant` stands still while a phone sleeps.
    last_seen: Option<std::time::SystemTime>,
}

impl HostState {
    // A late periodic refresh must not extend a failing generation by another
    // six seconds. A successful request immediately restores the full budget.
    fn first_read_budget(&mut self, now: Instant) -> Duration {
        let patience = if weak() { WEAK_READ } else { FIRST_READ };
        self.read_deadline
            .get_or_insert(now + patience)
            .saturating_duration_since(now)
    }
}

#[derive(Default)]
struct HostGate(std::sync::Mutex<HostState>, std::sync::Condvar);

// Retain the last successful contact across non-overlapping requests. Match
// the SDK cache capacity, but never evict a gate still held by a caller.
#[derive(Default)]
struct HostGates(std::collections::VecDeque<([u8; 32], std::sync::Arc<HostGate>)>);

impl HostGates {
    fn get(&mut self, id: [u8; 32]) -> std::sync::Arc<HostGate> {
        let gate = self
            .0
            .iter()
            .position(|(key, _)| *key == id)
            .and_then(|i| self.0.remove(i))
            .map(|(_, gate)| gate)
            .unwrap_or_default();
        while self.0.len() >= 8 {
            let Some(oldest) = self
                .0
                .iter()
                .position(|(_, gate)| std::sync::Arc::strong_count(gate) == 1)
            else {
                break;
            };
            self.0.remove(oldest);
        }
        self.0.push_back((id, gate.clone()));
        gate
    }
}

struct HostCall<'a> {
    gate: &'a HostGate,
    revision: u64,
    successful: bool,
    budget: Option<Duration>,
    shared_deadline: bool,
    other_calls: usize,
}

struct Recovery<'a>(&'a HostGate);

impl HostGate {
    fn check_idle(
        &self,
        now: Instant,
        periodic: bool,
        check: impl FnOnce(bool) -> bool,
    ) -> Result<(), String> {
        let mut state = self.0.lock().map_err(|_| "Kết nối bận")?;
        let slept = state
            .last_seen
            .and_then(|at| at.elapsed().ok())
            .unwrap_or_default();
        // Admission and the idle election share one lock. Nobody can enter a
        // write during the check, and no failed probe can interrupt a write.
        if state.active != 0
            || state.recovering
            || !state
                .last_success
                .is_some_and(|at| now.saturating_duration_since(at).max(slept) >= IDLE_GAP)
            || (periodic
                && state
                    .last_healthy_check
                    .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(45)))
        {
            return Ok(());
        }
        state.last_success = None;
        state.recovering = true;
        state.read_deadline = Some(now + FIRST_READ);
        state.revision = state.revision.wrapping_add(1);
        let guard = Recovery(self);
        drop(state);
        let healthy = check(slept >= AWAY_GAP);
        self.0.lock().map_err(|_| "Kết nối bận")?.last_healthy_check = healthy.then(Instant::now);
        drop(guard);
        Ok(())
    }

    fn enter(&self, first_read: bool) -> Result<HostCall<'_>, String> {
        let state = self.0.lock().map_err(|_| "Kết nối bận")?;
        let mut state = self
            .1
            .wait_while(state, |state| state.recovering)
            .map_err(|_| "Kết nối bận")?;
        let other_calls = state.active;
        let shared_deadline = first_read && state.read_deadline.is_some();
        state.active += 1;
        let budget = first_read.then(|| state.first_read_budget(Instant::now()));
        Ok(HostCall {
            gate: self,
            revision: state.revision,
            successful: false,
            budget,
            shared_deadline,
            other_calls,
        })
    }

    fn recover(&self, revision: u64) -> Result<Option<Recovery<'_>>, String> {
        let state = self.0.lock().map_err(|_| "Kết nối bận")?;
        let mut state = self
            .1
            .wait_while(state, |state| state.recovering)
            .map_err(|_| "Kết nối bận")?;
        if state.revision != revision {
            return Ok(None);
        }
        // Close admission before draining current calls, including writes.
        // New refreshes cannot starve recovery or queue 6s cold handshakes.
        state.recovering = true;
        self.1.notify_all();
        let mut state = self
            .1
            .wait_while(state, |state| state.active != 0)
            .map_err(|_| "Kết nối bận")?;
        if state.revision != revision {
            // An in-flight call succeeded while we drained: retain its endpoint.
            state.recovering = false;
            self.1.notify_all();
            return Ok(None);
        }
        state.revision = state.revision.wrapping_add(1);
        state.read_deadline = None;
        Ok(Some(Recovery(self)))
    }
}

impl Drop for HostCall<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.gate.0.lock() {
            state.active -= 1;
            if self.successful {
                state.revision = state.revision.wrapping_add(1);
                state.last_success = Some(Instant::now());
                state.last_seen = Some(std::time::SystemTime::now());
            }
            if self.successful || state.active == 0 {
                state.read_deadline = None;
            }
            self.gate.1.notify_all();
        }
    }
}

impl Drop for Recovery<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.0.lock() {
            state.recovering = false;
            self.0.1.notify_all();
        }
    }
}

// Transport errors may mention uncertain delivery even for reads. History and
// search cannot submit content; preserve every other action's error verbatim.
fn request_error(action: Option<&str>, error: String) -> String {
    match action {
        Some("history") => {
            "Không tải được lịch sử. Kiểm tra kết nối với máy tính rồi thử lại.".into()
        }
        Some("search_history") => {
            "Không tìm kiếm được lịch sử. Kiểm tra kết nối với máy tính rồi thử lại.".into()
        }
        _ => error,
    }
}

type Through = Box<dyn Fn(&Value) -> Result<Value, String> + Send + Sync>;
static THROUGH: std::sync::OnceLock<Through> = std::sync::OnceLock::new();
/// Both ends of a pairing are known by its key alone, so a second process of
/// this phone would push the first one off. It asks through it instead.
#[allow(dead_code)] // Only a phone has such a process.
pub fn ask_through(through: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static) {
    let _ = THROUGH.set(Box::new(through));
}

pub fn peer_request(code: &str, body: &Value) -> Result<Value, String> {
    match THROUGH.get() {
        Some(through) => through(body),
        None => peer_request_inner(code, body),
    }
    .map_err(|error| request_error(body["action"].as_str(), error))
}

/// Reads whose reply is long text, which packs to a fraction.
fn read_in_bulk(action: Option<&str>) -> bool {
    matches!(
        action,
        Some(
            "history"
                | "list"
                | "overview"
                | "metrics"
                | "accounts"
                | "claude_accounts"
                | "session_inspector"
                | "action_detail"
                | "search_history"
                | "models"
        )
    )
}

// Where the computer was last reached, for the next start of the app: looking
// it up anew takes seconds. Only in the app's own files, and never in a log.
static ROUTES: std::sync::Mutex<Option<([u8; 32], Vec<String>)>> = std::sync::Mutex::new(None);
#[cfg(target_os = "android")]
fn routes_file() -> Option<std::path::PathBuf> {
    // A process started for a notice or a bubble alone has no activity to ask.
    let name = std::fs::read_to_string("/proc/self/cmdline").ok()?;
    let package = name.split(['\0', ':']).next().filter(|p| !p.is_empty())?;
    Some(format!("/data/data/{package}/files/peer-routes.json").into())
}
#[cfg(not(target_os = "android"))]
fn routes_file() -> Option<std::path::PathBuf> {
    None
}
fn routes_owner(id: [u8; 32]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}
fn recall_routes(pair: &peerlink::PairKey, id: [u8; 32]) {
    let Ok(mut routes) = ROUTES.lock() else {
        return;
    };
    if routes.as_ref().is_some_and(|(owner, _)| *owner == id) {
        return;
    }
    let kept = routes_file()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .filter(|kept| kept["owner"] == routes_owner(id))
        .and_then(|kept| serde_json::from_value::<Vec<String>>(kept["at"].clone()).ok())
        .unwrap_or_default();
    peerlink::remember_addresses(pair, &kept);
    *routes = Some((id, kept));
}
/// The newest first; those of other networks stay a while, for the way back.
fn joined_routes(now: Vec<String>, before: &[String]) -> Vec<String> {
    let mut all = now;
    for at in before {
        if !all.contains(at) {
            all.push(at.clone());
        }
    }
    all.truncate(6);
    all
}
fn keep_routes(pair: &peerlink::PairKey, id: [u8; 32]) {
    let Some(path) = routes_file() else { return };
    let now = peerlink::addresses(pair);
    let Ok(mut routes) = ROUTES.lock() else {
        return;
    };
    let Some((owner, before)) = routes.as_mut() else {
        return;
    };
    if *owner != id || now.is_empty() || now.iter().all(|at| before.contains(at)) {
        return;
    }
    let all = joined_routes(now, before);
    peerlink::remember_addresses(pair, &all);
    let text = serde_json::json!({"owner":routes_owner(id),"at":all}).to_string();
    let part = path.with_extension("part");
    if std::fs::write(&part, text).is_ok() {
        let _ = std::fs::rename(part, path);
    }
    *before = all;
}

fn retryable_read(action: Option<&str>) -> bool {
    matches!(
        action,
        Some(
            "history"
                | "context"
                | "search_history"
                | "list"
                | "metrics"
                | "accounts"
                | "claude_accounts"
                | "addons"
                | "chat_places"
                | "session_inspector"
                | "action_detail"
                | "models"
                | "state"
                | "receipt"
                | "notices"
                | "notice_preview"
                | "push_event"
                | "questions"
                | "overview"
        )
    )
}

fn peer_request_inner(code: &str, body: &Value) -> Result<Value, String> {
    let pair = peerlink::PairKey::new("com.riseon.cockdex", code.trim())?;
    // Do not drop the shared QUIC endpoint under an in-flight write.
    // A stale host must never block pairing with a different machine.
    static GATES: std::sync::LazyLock<std::sync::Mutex<HostGates>> =
        std::sync::LazyLock::new(Default::default);
    // Legacy and current encodings of a pairing share the same SDK endpoint.
    let id = host_id(&pair)?;
    let gate = GATES.lock().map_err(|_| "Kết nối bận")?.get(id);
    let action = body["action"].as_str();
    recall_routes(&pair, id);
    if action == Some("changes") {
        // It stands for half a minute, so it is no call that a recovery waits
        // for, and its loss says nothing: the next read finds out.
        let wait = body["wait"].as_u64().unwrap_or_default().min(25_000);
        return peerlink::request_held(&pair, body, Duration::from_millis(wait + 4000));
    }
    let mut prepared = body.clone();
    if let Some(fields) = prepared.as_object_mut() {
        if read_in_bulk(action) {
            fields.insert("_z".into(), true.into());
        }
        if matches!(
            action,
            Some("photo" | "video" | "apk_chunk" | "avatars" | "avatar_set")
        ) {
            fields.insert("_later".into(), true.into());
        }
    }
    let body = &prepared;
    let read = retryable_read(action);
    if read
        && !matches!(
            action,
            Some("notice_preview" | "receipt" | "notices" | "push_event")
        )
    {
        gate.check_idle(
            Instant::now(),
            matches!(action, Some("metrics" | "list")),
            |away| {
                peerlink::release_held();
                if peerlink::retire_disconnected(&pair) {
                    LIST_REFRESH.request(id);
                    eprintln!("claudex_peer: idle path=already-closed");
                    return false;
                }
                let healthy = exchange(
                    &pair,
                    &serde_json::json!({"action":"probe"}),
                    Some(sign_of_life(if away { AWAY_PROBE } else { IDLE_PROBE })),
                    Attempt::IdleProbe,
                )
                .is_ok();
                if !healthy {
                    let detached = peerlink::reset_connection(&pair).unwrap_or(false);
                    eprintln!("claudex_peer: idle path=probe-failed detached={detached}");
                    if detached {
                        LIST_REFRESH.request(id);
                    }
                }
                healthy
            },
        )?;
    }
    let mut call = gate.enter(read)?;
    let revision = call.revision;
    // The desktop can restart with its original identity but a new socket.
    // Start discovery on a fresh endpoint if QUIC already reported closure.
    // The SDK refuses eviction during a dial, a write or any other RPC.
    if read && !call.shared_deadline && peerlink::retire_disconnected(&pair) {
        LIST_REFRESH.request(id);
        eprintln!("claudex_peer: recovery path=fresh-before-read");
    }
    // Bound the first attempt across discovery AND the queue for the shared
    // connection. Otherwise simultaneous reads after a desktop restart each
    // take another 30s while holding the shared guard needed by recovery.
    if let Some(action) = logged_action(body) {
        eprintln!(
            "claudex_peer: admission action={action} budget_ms={:?} shared_deadline={} other_calls={}",
            call.budget.map(|limit| limit.as_millis()),
            call.shared_deadline,
            call.other_calls,
        );
    }
    let result = exchange(&pair, body, call.budget, Attempt::First);
    call.successful = result.is_ok();
    drop(call);
    if result.is_ok() {
        keep_routes(&pair, id);
        if let (Some(trip), Ok(mut weak)) = (peerlink::round_trip(&pair), WEAK.lock()) {
            weak.trip = trip;
        }
    }
    if result.is_ok() || !read {
        return result;
    }
    let drain_started = std::time::Instant::now();
    peerlink::release_held();
    if let Some(_guard) = gate.recover(revision)? {
        // The handler may still be scanning history or the catalog. Check the
        // authenticated transport without touching the inventory. Even a
        // legacy peer's unsupported-action reply proves the stream is alive.
        let drained = drain_started.elapsed().as_millis();
        let started = std::time::Instant::now();
        let reset = check_route(
            || peerlink::retire_disconnected(&pair),
            || {
                exchange(
                    &pair,
                    &serde_json::json!({"action":"probe"}),
                    Some(sign_of_life(Duration::from_millis(1100))),
                    Attempt::CachedProbe,
                )
                .is_ok()
            },
            || {
                let route = redial_before_retiring(
                    || peerlink::reset_connection(&pair),
                    || {
                        exchange(
                            &pair,
                            &serde_json::json!({"action":"probe"}),
                            Some(Duration::from_millis(1500)),
                            Attempt::RedialProbe,
                        )
                        .is_ok()
                    },
                    || peerlink::retire_disconnected(&pair),
                )?;
                eprintln!("claudex_peer: recovery path={route}");
                Ok(())
            },
        )?;
        if reset {
            LIST_REFRESH.request(id);
        } else if let Ok(mut weak) = WEAK.lock() {
            weak.late = Some(Instant::now());
        }
        eprintln!(
            "claudex_peer: recovery drain_ms={drained} check_ms={} redial_attempted={reset}",
            started.elapsed().as_millis()
        );
        // The shared client serializes discovery/handshake. Let independent
        // streams resume together, without holding up writes for a full
        // history/catalog response. Only this generation can reset.
    }
    let mut call = gate.enter(false)?;
    // Give a fresh route more time to discover the peer. A write never enters
    // this branch, including when its receipt was lost during a host restart.
    let result = exchange(
        &pair,
        &smaller(body),
        Some(Duration::from_secs(if weak() { 28 } else { 17 })),
        Attempt::ReadRetry,
    );
    call.successful = result.is_ok();
    result
}

// Only reached by the elected recovery leader after all writers exit.
// A slow close of an old relay must not be on the normal redial path. A
// retained endpoint gets one read-only probe after a failed liveness check.
fn redial_before_retiring(
    detach: impl FnOnce() -> Result<bool, String>,
    probe: impl FnOnce() -> bool,
    retire: impl FnOnce() -> bool,
) -> Result<&'static str, String> {
    match detach() {
        Err(_) => Ok("busy"),
        Ok(_) if probe() => Ok("retained"),
        Ok(_) if retire() => Ok("retired"),
        Ok(_) => Ok("retained-or-busy"),
    }
}

fn check_route(
    retire_disconnected: impl FnOnce() -> bool,
    alive: impl FnOnce() -> bool,
    forget: impl FnOnce() -> Result<(), String>,
) -> Result<bool, String> {
    // A timed-out handshake with no stream has no live route to probe.
    if retire_disconnected() {
        eprintln!("claudex_peer: recovery path=fresh-after-failed-dial");
        return Ok(true);
    }
    if alive() {
        return Ok(false);
    }
    forget()?;
    Ok(true)
}

// These describe our attempts, not the SDK's hidden failure phase. A timeout
// may be in cache admission, discovery, stream I/O or the remote handler.
// Never infer a disconnected route from a deadline alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Attempt {
    First,
    IdleProbe,
    CachedProbe,
    RedialProbe,
    ReadRetry,
}

fn logged_action(body: &Value) -> Option<&str> {
    match body["action"].as_str() {
        Some(
            action @ ("list" | "probe" | "metrics" | "history" | "search_history" | "accounts"
            | "session_inspector" | "state" | "context"),
        ) => Some(action),
        _ => None,
    }
}

fn exchange(
    pair: &peerlink::PairKey,
    body: &Value,
    budget: Option<Duration>,
    attempt: Attempt,
) -> Result<Value, String> {
    let start = std::time::Instant::now();
    let response = match budget {
        Some(limit) => peerlink::request_observed_with_timeout(pair, body, limit),
        None => peerlink::request_observed(pair, body),
    };
    if let Some(action) = logged_action(body) {
        let elapsed = start.elapsed().as_millis();
        match &response {
            Ok((reply, path)) => eprintln!(
                "claudex_peer: {action} {elapsed}ms {:?}->{:?} ok={} attempt={attempt:?} budget_ms={:?}",
                path.opened,
                path.received,
                reply.get("error").is_none(),
                budget.map(|limit| limit.as_millis()),
            ),
            Err(_) => {
                let deadline = budget.is_some_and(|limit| start.elapsed() >= limit);
                eprintln!(
                    "claudex_peer: {action} {elapsed}ms transport_error deadline={deadline} attempt={attempt:?} budget_ms={:?}",
                    budget.map(|limit| limit.as_millis()),
                )
            }
        }
    }
    response.map(|(value, _)| value)
}

type PendingRead = (
    std::sync::Mutex<Option<Result<Value, String>>>,
    std::sync::Condvar,
);

#[derive(Default)]
struct Reads(std::sync::Mutex<std::collections::HashMap<[u8; 32], std::sync::Weak<PendingRead>>>);

impl Reads {
    fn wait(
        &self,
        id: [u8; 32],
        timeout: Duration,
        request: impl FnOnce() -> Result<Value, String> + Send + 'static,
    ) -> Result<Value, String> {
        let pending = {
            let mut reads = self.0.lock().map_err(|_| "Kết nối bận")?;
            reads.retain(|_, value| value.strong_count() > 0);
            if let Some(pending) = reads.get(&id).and_then(std::sync::Weak::upgrade) {
                pending
            } else {
                let pending = std::sync::Arc::new(PendingRead::default());
                let worker = pending.clone();
                std::thread::Builder::new()
                    .name("claudex-peer-read".into())
                    .spawn(move || {
                        // A caller's UI deadline does not cancel the synchronous
                        // transport. Keep one worker alive for identical reads
                        // until it returns, instead of starting another endpoint
                        // reset on every 10-second refresh timeout.
                        let result =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(request))
                                .unwrap_or_else(|_| Err("Lượt kết nối đã dừng".into()));
                        if let Ok(mut reply) = worker.0.lock() {
                            *reply = Some(result);
                            worker.1.notify_all();
                        }
                    })
                    .map_err(|_| "Không tạo được lượt kết nối".to_owned())?;
                reads.insert(id, std::sync::Arc::downgrade(&pending));
                pending
            }
        };
        let reply = pending.0.lock().map_err(|_| "Kết nối bận")?;
        let (reply, _) = pending
            .1
            .wait_timeout_while(reply, timeout, |reply| reply.is_none())
            .map_err(|_| "Kết nối bận")?;
        reply
            .clone()
            .unwrap_or_else(|| Err("Kết nối PeerLink quá thời gian; đang thử lại".into()))
    }
}

/// Bound a read's UI wait while sharing any identical request still in flight.
/// Never use this helper for mutations: independent writes must not be coalesced.
pub fn peer_request_bounded(code: &str, body: &Value, timeout: Duration) -> Result<Value, String> {
    use sha2::{Digest, Sha256};
    static READS: std::sync::LazyLock<Reads> = std::sync::LazyLock::new(Reads::default);
    let code = code.trim().to_owned();
    let body = body.clone();
    let mut hash = Sha256::new();
    hash.update((code.len() as u64).to_le_bytes());
    hash.update(code.as_bytes());
    hash.update(serde_json::to_vec(&body).map_err(|_| "Yêu cầu không hợp lệ")?);
    let action = body["action"].as_str().map(str::to_owned);
    READS
        .wait(hash.finalize().into(), timeout, move || {
            peer_request(&code, &body)
        })
        .map_err(|error| request_error(action.as_deref(), error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    };

    #[test]
    fn a_weak_network_is_given_time_and_asked_for_less() {
        let now = Instant::now();
        let mut weak = Weak::default();
        assert!(!weak.now(now));
        let usual = Duration::from_millis(500);
        assert_eq!(weak.sign(usual), usual);
        weak.trip = Duration::from_millis(700);
        assert!(weak.now(now));
        assert_eq!(weak.sign(usual), Duration::from_millis(2800));
        weak.trip = Duration::from_secs(9);
        assert_eq!(weak.sign(usual), Duration::from_secs(5));
        weak = Weak {
            trip: Duration::ZERO,
            late: Some(now),
        };
        assert!(weak.now(now + Duration::from_secs(59)));
        assert!(!weak.now(now + Duration::from_secs(60)));

        let page = |limit| serde_json::json!({"action":"history","limit":limit,"after":4});
        assert_eq!(smaller(&page(96)), page(12));
        assert_eq!(smaller(&page(5)), page(5));
        let list = serde_json::json!({"action":"list","have":"x"});
        assert_eq!(smaller(&list), list);
    }
    #[test]
    fn the_newest_routes_lead_and_old_ones_stay_a_while() {
        let text = |all: &[&str]| all.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            joined_routes(text(&["c", "a"]), &text(&["a", "b"])),
            text(&["c", "a", "b"])
        );
        let many = text(&["1", "2", "3", "4", "5", "6"]);
        assert_eq!(
            joined_routes(text(&["7"]), &many),
            text(&["7", "1", "2", "3", "4", "5"])
        );
    }
    #[test]
    fn idle_route_survives_quiet_period_but_cache_never_evicts_a_live_writer() {
        let mut gates = HostGates::default();
        let held = gates.get([0; 32]);
        let _write = held.enter(false).unwrap();
        for i in 1..40 {
            drop(gates.get([i; 32]));
        }
        assert_eq!(gates.0.len(), 8);
        assert!(Arc::ptr_eq(&held, &gates.get([0; 32])));
        let now = Instant::now();
        let key = [42; 32];
        let peer = gates.get(key);
        peer.check_idle(now, false, |_| panic!("cold dial"))
            .unwrap();
        let mut read = peer.enter(true).unwrap();
        read.successful = true;
        drop(read);
        let last = peer.0.lock().unwrap().last_success.unwrap();
        drop(peer);
        let peer = gates.get(key);
        peer.check_idle(last + Duration::from_secs(5), true, |_| {
            panic!("ordinary poll")
        })
        .unwrap();
        let mut checks = 0;
        peer.check_idle(last + IDLE_GAP, true, |_| {
            checks += 1;
            true
        })
        .unwrap();
        assert_eq!(checks, 1);
        assert!(held.0.lock().unwrap().last_success.is_none());
    }

    #[test]
    fn one_probe_per_burst_consumes_the_original_read_budget_and_blocks_mutations() {
        let gate = Arc::new(HostGate::default());
        let now = Instant::now();
        gate.0.lock().unwrap().last_success = Some(now - IDLE_GAP);
        let (tx, rx) = mpsc::channel();
        let (done, finish) = mpsc::channel();
        let leader = gate.clone();
        let probe = std::thread::spawn(move || {
            leader
                .check_idle(now, true, |_| {
                    tx.send(()).unwrap();
                    finish.recv_timeout(Duration::from_secs(2)).unwrap();
                    false
                })
                .unwrap();
        });
        rx.recv_timeout(Duration::from_secs(1)).unwrap();
        gate.check_idle(now, false, |_| panic!("second probe"))
            .unwrap();
        let (tx, rx) = mpsc::channel();
        let sibling = gate.clone();
        let writer = std::thread::spawn(move || {
            let write = sibling.enter(false).unwrap();
            assert_eq!(write.budget, None);
            tx.send(()).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_millis(15)).is_err());
        done.send(()).unwrap();
        probe.join().unwrap();
        writer.join().unwrap();
        rx.recv_timeout(Duration::from_secs(1)).unwrap();
        gate.check_idle(now + IDLE_GAP, false, |_| panic!("no fresh success"))
            .unwrap();
        gate.0.lock().unwrap().last_success = Some(now - IDLE_GAP);
        gate.check_idle(now, true, |_| true).unwrap();
        let call = gate.enter(true).unwrap();
        assert!(call.shared_deadline && call.budget.unwrap() < FIRST_READ);
        assert_eq!(gate.0.lock().unwrap().read_deadline, Some(now + FIRST_READ));
    }

    #[test]
    fn no_idle_detach_during_write_or_after_fresh_response_and_no_periodic_probe_spam() {
        let gate = HostGate::default();
        let now = Instant::now();
        gate.0.lock().unwrap().last_success = Some(now - IDLE_GAP);
        let mut write = gate.enter(false).unwrap();
        gate.check_idle(now, false, |_| panic!("writer still active"))
            .unwrap();
        write.successful = true;
        drop(write);
        gate.check_idle(Instant::now(), false, |_| panic!("writer confirmed route"))
            .unwrap();
        let mut state = gate.0.lock().unwrap();
        state.last_healthy_check = Some(now);
        state.last_success = Some(now);
        drop(state);
        gate.check_idle(now + Duration::from_secs(15), true, |_| {
            panic!("background cooldown")
        })
        .unwrap();
        let mut checks = 0;
        gate.check_idle(now + Duration::from_secs(15), false, |_| {
            checks += 1;
            true
        })
        .unwrap();
        assert_eq!(checks, 1);
    }

    #[test]
    fn recovery_refresh_is_coalesced_and_scoped_to_the_recovered_peer() {
        let pending = ListRefresh::default();
        let a = [1u8; 32];
        let b = [2u8; 32];
        assert!(!pending.take_when_idle(a, false));
        pending.request(a);
        pending.request(a);
        assert!(!pending.take_when_idle(b, false));
        assert!(!pending.take_when_idle(a, true));
        assert!(!pending.take_when_idle(a, true));
        assert!(pending.take_when_idle(a, false));
        assert!(!pending.take_when_idle(a, false));
        pending.request(a);
        pending.request(b);
        assert!(!pending.take_when_idle(a, false));
        assert!(pending.take_when_idle(b, false));
    }

    #[test]
    fn redial_preserves_endpoint_unless_a_fresh_probe_also_fails() {
        for cached in [true, false] {
            let mut probes = 0;
            assert_eq!(
                redial_before_retiring(
                    || Ok(cached),
                    || {
                        probes += 1;
                        true
                    },
                    || panic!("must keep healthy endpoint"),
                )
                .unwrap(),
                "retained"
            );
            assert_eq!(probes, 1);
        }
        assert_eq!(
            redial_before_retiring(
                || Err("busy".into()),
                || panic!("concurrent dial"),
                || panic!("busy"),
            )
            .unwrap(),
            "busy"
        );
        let mut retired = 0;
        assert_eq!(
            redial_before_retiring(
                || Ok(true),
                || false,
                || {
                    retired += 1;
                    true
                },
            )
            .unwrap(),
            "retired"
        );
        assert_eq!(retired, 1);
        assert_eq!(
            redial_before_retiring(|| Ok(false), || false, || false).unwrap(),
            "retained-or-busy"
        );
    }

    #[test]
    fn a_failed_dial_does_not_run_two_more_handshakes_before_rediscovery() {
        assert!(
            check_route(
                || true,
                || panic!("no stream to probe"),
                || panic!("already retired")
            )
            .unwrap()
        );
    }

    #[test]
    fn slow_catalog_does_not_destroy_a_responding_peer() {
        assert!(!check_route(|| false, || true, || panic!("healthy endpoint")).unwrap());
        let count = AtomicUsize::new(0);
        assert!(
            check_route(
                || false,
                || false,
                || {
                    count.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }
            )
            .unwrap()
        );
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(check_route(|| false, || false, || Err("failed to retire".into())).is_err());
    }

    #[test]
    fn diagnostic_actions_never_include_payload_or_unknown_operation_names() {
        let request = serde_json::json!({
            "action": "history",
            "thread": "fixture-private-thread",
            "token": "fixture-private-token",
            "text": "fixture-private-content",
        });
        assert_eq!(logged_action(&request), Some("history"));
        for request in [
            serde_json::json!({"action": "fixture-private-unknown"}),
            serde_json::json!({"action": "send", "text": "fixture-private-content"}),
            serde_json::json!({}),
        ] {
            assert_eq!(logged_action(&request), None);
        }
    }

    #[test]
    fn deadline_diagnostics_distinguish_a_late_shared_budget_from_a_new_timeout() {
        let now = Instant::now();
        let mut state = HostState::default();
        assert_eq!(state.first_read_budget(now), FIRST_READ);
        assert_eq!(
            state.first_read_budget(now + Duration::from_millis(3907)),
            Duration::from_millis(2093),
        );
        let gate = HostGate::default();
        let first = gate.enter(true).unwrap();
        let second = gate.enter(true).unwrap();
        let write = gate.enter(false).unwrap();
        assert!(!first.shared_deadline);
        assert_eq!(first.other_calls, 0);
        assert!(second.shared_deadline);
        assert_eq!(second.other_calls, 1);
        assert!(!write.shared_deadline);
        assert_eq!(write.other_calls, 2);
        assert_eq!(write.budget, None);
    }

    #[test]
    fn history_and_search_failures_describe_reads_without_send_uncertainty() {
        for action in ["history", "search_history"] {
            let error = request_error(
                Some(action),
                "Chưa rõ kết quả gửi. Kiểm tra biên nhận trên PC; không gửi lại tự động.".into(),
            );
            assert!(error.contains("lịch sử") && error.contains("thử lại"));
            assert!(!error.contains("gửi") && !error.contains("biên nhận"));
        }
    }

    #[test]
    fn read_error_labels_do_not_expose_raw_transport_details() {
        let raw = "fixture-private-host token transport timeout";
        for action in ["history", "search_history"] {
            assert!(!request_error(Some(action), raw.into()).contains(raw));
        }
    }

    #[test]
    fn write_and_other_action_errors_are_preserved_exactly() {
        let original = "Chưa rõ kết quả gửi. Kiểm tra biên nhận trên PC; không gửi lại tự động.";
        for action in [
            None,
            Some("send"),
            Some("answer"),
            Some("upload"),
            Some("push_register"),
            Some("receipt"),
            Some("state"),
        ] {
            assert_eq!(request_error(action, original.into()), original);
        }
    }

    fn wait_for_recovery(gate: &HostGate) {
        let (state, _) = gate
            .1
            .wait_timeout_while(gate.0.lock().unwrap(), Duration::from_secs(1), |state| {
                !state.recovering
            })
            .unwrap();
        assert!(state.recovering);
    }

    #[test]
    fn late_read_cannot_extend_stalled_route_and_success_reopens_full_budget() {
        let gate = HostGate::default();
        let mut first = gate.enter(true).unwrap();
        let deadline = gate.0.lock().unwrap().read_deadline.unwrap();
        let mut state = gate.0.lock().unwrap();
        let late = deadline - Duration::from_millis(990);
        assert_eq!(state.first_read_budget(late), Duration::from_millis(990));
        assert_eq!(
            state.first_read_budget(deadline + Duration::from_millis(5)),
            Duration::ZERO
        );
        drop(state);
        let late_read = gate.enter(true).unwrap();
        let write = gate.enter(false).unwrap();
        assert_eq!(write.budget, None);
        assert_eq!(first.budget, Some(FIRST_READ));
        assert!(late_read.budget.unwrap() <= FIRST_READ);
        first.successful = true;
        drop(first);
        assert_eq!(gate.enter(true).unwrap().budget, Some(FIRST_READ));
        assert!(gate.recover(late_read.revision).unwrap().is_none());
    }

    #[test]
    fn read_budget_never_applies_to_mutations_or_unknown_actions() {
        for op in [
            "send",
            "answer",
            "question_answer",
            "mark_read",
            "upload",
            "control",
            "push_register",
            "unknown",
        ] {
            assert!(!retryable_read(Some(op)), "{op}");
        }
        for op in ["questions", "overview", "list", "metrics", "history"] {
            assert!(retryable_read(Some(op)), "{op}");
        }
        assert!(!retryable_read(None));
    }

    #[test]
    fn recovery_drains_writes_and_holds_new_calls_until_fresh_probe_finishes() {
        let gate = Arc::new(HostGate::default());
        let write = gate.enter(false).unwrap();
        let (recovered_tx, recovered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let recovering = gate.clone();
        let leader = std::thread::spawn(move || {
            let _recovery = recovering.recover(0).unwrap().unwrap();
            recovered_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        wait_for_recovery(&gate);
        assert!(recovered_rx.try_recv().is_err());
        let (entered_tx, entered_rx) = mpsc::channel();
        let waiting = gate.clone();
        let newcomer = std::thread::spawn(move || {
            let _call = waiting.enter(true).unwrap();
            entered_tx.send(()).unwrap();
        });
        drop(write);
        recovered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(entered_rx.try_recv().is_err());
        release_tx.send(()).unwrap();
        entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        leader.join().unwrap();
        newcomer.join().unwrap();
    }

    #[test]
    fn an_inflight_success_cancels_a_stale_reset_after_drain() {
        let gate = Arc::new(HostGate::default());
        let mut newer = gate.enter(true).unwrap();
        let recovering = gate.clone();
        let leader = std::thread::spawn(move || recovering.recover(0).unwrap().is_none());
        wait_for_recovery(&gate);
        newer.successful = true;
        drop(newer);
        assert!(leader.join().unwrap());
        assert!(gate.recover(0).unwrap().is_none());
    }

    #[test]
    fn failed_calls_from_one_generation_share_one_recovery() {
        let gate = Arc::new(HostGate::default());
        let recovery = gate.recover(0).unwrap().unwrap();
        let waiting = gate.clone();
        let follower = std::thread::spawn(move || waiting.recover(0).unwrap().is_none());
        drop(recovery);
        assert!(follower.join().unwrap());
        assert!(gate.enter(true).is_ok());
    }

    #[test]
    fn timed_out_refreshes_share_the_original_read_and_receive_its_result() {
        let reads = Arc::new(Reads::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();
        let count = calls.clone();
        assert!(
            reads
                .wait([1; 32], Duration::from_millis(5), move || {
                    count.fetch_add(1, Ordering::SeqCst);
                    rx.recv().unwrap();
                    Ok(serde_json::json!({"chats": []}))
                })
                .is_err()
        );
        for _ in 0..3 {
            assert!(
                reads
                    .wait([1; 32], Duration::from_millis(5), || panic!(
                        "duplicate read"
                    ))
                    .is_err()
            );
        }
        let retained = reads.0.lock().unwrap()[&[1; 32]].upgrade().unwrap();
        let waiter = reads.clone();
        let joined = std::thread::spawn(move || {
            waiter.wait([1; 32], Duration::from_secs(1), || panic!("duplicate read"))
        });
        // The first caller has timed out, but its worker still owns the request.
        tx.send(()).unwrap();
        assert_eq!(
            joined.join().unwrap().unwrap(),
            serde_json::json!({"chats": []})
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        drop(retained);
    }

    #[test]
    fn a_stalled_host_does_not_block_another_host_or_request() {
        let reads = Reads::default();
        let (tx, rx) = mpsc::channel();
        assert!(
            reads
                .wait([1; 32], Duration::from_millis(5), move || {
                    rx.recv().unwrap();
                    Err("offline".into())
                })
                .is_err()
        );
        assert_eq!(
            reads
                .wait([2; 32], Duration::from_secs(1), || Ok(
                    serde_json::json!({"online": true})
                ))
                .unwrap(),
            serde_json::json!({"online": true})
        );
        tx.send(()).unwrap();
    }

    #[test]
    fn transport_panic_wakes_waiters_as_a_failure() {
        assert!(
            Reads::default()
                .wait([3; 32], Duration::from_secs(1), || panic!(
                    "fixture transport failure"
                ))
                .unwrap_err()
                .contains("đã dừng")
        );
    }
}
