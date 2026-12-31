//! Native composer route to an existing managed private owner. Never Desktop,
//! daemon or input replay. A proven dead owner uses the bridge recovery lock.
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(super) const UNAVAILABLE: &str =
    "Chưa kết nối được phiên làm việc. Tin chưa gửi qua tuyến khác.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Owner {
    pub thread: String,
    pub state: PathBuf,
    pub epoch: String,
}
fn read(path: &Path) -> Result<Value, String> {
    let meta = fs::symlink_metadata(path).map_err(|_| UNAVAILABLE)?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 1_048_576 {
        return Err(UNAVAILABLE.into());
    }
    serde_json::from_slice(&fs::read(path).map_err(|_| UNAVAILABLE)?)
        .map_err(|_| UNAVAILABLE.into())
}
fn root() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CODEX_BRIDGE_STATE_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".local/share/claude-codex-bridge")))
}
fn owner_at(state: &Path, thread: &str) -> Result<Owner, String> {
    let op = read(&state.join("operation.json"))?;
    let worker = &op["worker"];
    if op["v"] != 1
        || op["phase"] != "complete"
        || op["execution_route"] != "private"
        || worker["thread_id"] != thread
        || worker["state_dir"].as_str().map(PathBuf::from).as_deref() != Some(state)
    {
        return Err(UNAVAILABLE.into());
    }
    let operation = op["operation_id"].as_str().ok_or(UNAVAILABLE)?;
    uuid::Uuid::parse_str(operation).map_err(|_| UNAVAILABLE)?;
    let pid = worker["pid"]
        .as_u64()
        .filter(|pid| *pid > 0)
        .ok_or(UNAVAILABLE)?;
    let generation = op["owner_recovery"]["id"].as_str().unwrap_or("initial");
    Ok(Owner {
        thread: thread.into(),
        state: state.into(),
        epoch: format!("worker:{operation}:{generation}:{pid}"),
    })
}
pub(super) fn find(thread: &str) -> Result<Option<Owner>, String> {
    let Some(root) = root() else { return Ok(None) };
    find_at(&root, thread)
}
fn find_at(root: &Path, thread: &str) -> Result<Option<Owner>, String> {
    catalog(root)?.remove(thread).transpose()
}
fn catalog(
    root: &Path,
) -> Result<std::collections::HashMap<String, Result<Owner, String>>, String> {
    let entries = match fs::read_dir(root.join("worker-starts")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(_) => return Err(UNAVAILABLE.into()),
    };
    let mut found = std::collections::HashMap::new();
    for (rank, entry) in entries.enumerate() {
        if rank >= 10000 {
            return Err(UNAVAILABLE.into());
        }
        let entry = entry.map_err(|_| UNAVAILABLE)?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.len() != 64
            || !name.bytes().all(|b| b.is_ascii_hexdigit())
            || !entry
                .file_type()
                .is_ok_and(|kind| kind.is_dir() && !kind.is_symlink())
        {
            continue;
        }
        let state = entry.path();
        let life = match read(&state.join("lifecycle.json")) {
            Ok(life) => life,
            Err(_) => continue,
        };
        let Some(thread) = life["thread_id"]
            .as_str()
            .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        else {
            continue;
        };
        let op = read(&state.join("operation.json"));
        if op
            .as_ref()
            .is_ok_and(|op| op["execution_route"] == "daemon")
        {
            continue;
        }
        let owner = op.and_then(|_| owner_at(&state, thread));
        if found.insert(thread.to_owned(), owner).is_some() {
            found.insert(
                thread.to_owned(),
                Err("Có nhiều phiên làm việc cùng nhận một mã; tin chưa gửi.".into()),
            );
        }
    }
    Ok(found)
}
fn runtime_at(home: &Path) -> Option<PathBuf> {
    let direct = home.join("plugins/bridge-claude-codex/worker-host/worker_ui.py");
    if direct.is_file() {
        return Some(direct);
    }
    if let Ok(registry) = read(&home.join(".claude/plugins/installed_plugins.json"))
        && let Some(plugins) = registry["plugins"].as_object()
    {
        for (name, copies) in plugins {
            if !name.starts_with("bridge-claude-codex@") {
                continue;
            }
            for copy in copies
                .as_array()
                .into_iter()
                .flatten()
                .filter(|copy| copy["scope"] == "user")
            {
                if let Some(folder) = copy["installPath"].as_str() {
                    let path = Path::new(folder).join("worker-host/worker_ui.py");
                    if path.is_file() {
                        return Some(path);
                    }
                }
            }
        }
    }
    let mut bundles: Vec<_> = fs::read_dir(home.join(".claudex/bridge-bundles"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path().join("worker-host/worker_ui.py");
            path.is_file().then_some(path)
        })
        .collect();
    bundles.sort();
    bundles.pop()
}
fn runtime() -> Result<PathBuf, String> {
    runtime_at(&std::env::home_dir().ok_or(UNAVAILABLE)?)
        .ok_or("Cập nhật phần nối Claudex trong Cài đặt để nhắn phiên làm việc.".into())
}
fn python() -> PathBuf {
    if let Some(path) = std::env::var_os("CLAUDEX_WORKER_PYTHON")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
    {
        return path;
    }
    if cfg!(windows) {
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            let mut programs: Vec<_> = fs::read_dir(PathBuf::from(base).join("Programs/Python"))
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path().join("python.exe"))
                .filter(|path| path.is_file())
                .collect();
            programs.sort();
            if let Some(path) = programs.pop() {
                return path;
            }
        }
    }
    PathBuf::from(if cfg!(windows) { "python" } else { "python3" })
}
impl Owner {
    pub fn validate(&self, path: &str, body: &Value) -> Result<(), String> {
        let configure = path == "/v1/chat-controls/action"
            && body["action"] == "configure"
            && body["user_action"] == true
            && body["model"].is_string()
            && body["effort"].is_string();
        if !configure
            && !matches!(
                path,
                "/v1/status"
                    | "/v1/chat-controls/read"
                    | "/v1/chat-controls/models"
                    | "/v1/message"
            )
        {
            return Err("Phiên làm việc này chưa hỗ trợ thao tác đã chọn.".into());
        }
        if path == "/v1/message" && !body["images"].is_null() {
            let images = body["images"]
                .as_array()
                .ok_or("Danh sách ảnh không hợp lệ.")?;
            if images.len() > 6
                || images
                    .iter()
                    .map(|v| v.as_str().map_or(0, str::len))
                    .sum::<usize>()
                    > 7 * 1024 * 1024
            {
                return Err("Ảnh vượt giới hạn đính kèm.".into());
            }
            for image in images {
                let (mime, data) = image
                    .as_str()
                    .and_then(|v| v.split_once(","))
                    .ok_or("Ảnh không hợp lệ.")?;
                if !matches!(
                    mime,
                    "data:image/png;base64"
                        | "data:image/jpeg;base64"
                        | "data:image/gif;base64"
                        | "data:image/webp;base64"
                ) || data.is_empty()
                    || data.len() % 4 != 0
                {
                    return Err("Ảnh không hợp lệ.".into());
                }
            }
        }
        Ok(())
    }
    fn call(&self, action: &str, body: Value) -> Result<Value, String> {
        let script = runtime()?;
        let mut command = Command::new(python());
        command.arg("-B");
        if action == "health" {
            command
                .arg(script.with_file_name("worker_health.py"))
                .arg("--state")
                .arg(&self.state);
        } else {
            command.arg(script);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn().map_err(|_| UNAVAILABLE)?;
        let mut request = body;
        request["action"] = json!(action);
        request["state_dir"] = json!(self.state);
        request["thread_id"] = json!(self.thread);
        request["epoch"] = json!(self.epoch);
        if action != "health"
            && child
                .stdin
                .take()
                .ok_or(UNAVAILABLE)?
                .write_all(request.to_string().as_bytes())
                .is_err()
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(UNAVAILABLE.into());
        }
        let stdout = child.stdout.take().ok_or(UNAVAILABLE)?;
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stdout.take(1_048_577).read_to_end(&mut bytes);
            bytes
        });
        let deadline = Instant::now()
            + Duration::from_secs(match action {
                "send" | "configure" => 32,
                "models" => 13,
                _ => 5,
            });
        loop {
            if child.try_wait().map_err(|_| UNAVAILABLE)?.is_some() {
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(UNAVAILABLE.into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let bytes = reader.join().map_err(|_| UNAVAILABLE)?;
        if bytes.len() > 1_048_576 {
            return Err(UNAVAILABLE.into());
        }
        let reply: Value = serde_json::from_slice(&bytes).map_err(|_| UNAVAILABLE)?;
        if reply["thread_id"] != self.thread || reply["error"].is_string() {
            return Err(UNAVAILABLE.into());
        }
        Ok(reply)
    }
    // Serialize desktop recovery across workers, off the UI and inventory locks.
    // Concurrent senders share the bridge's on-disk reservation for this epoch.
    fn recover(&self) -> bool {
        static RECOVERY: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = RECOVERY.lock().unwrap_or_else(|e| e.into_inner());
        if owner_at(&self.state, &self.thread).as_ref() != Ok(self) {
            return true; // refresh the registration, never act on an old PID
        }
        let Ok(script) = runtime() else { return false };
        let Some(root) = script.parent().and_then(Path::parent) else {
            return false;
        };
        let entry = root.join("scripts/worker-replace-owner.mjs");
        if !entry.is_file() {
            return false;
        }
        let Some(node) = crate::addons::find("node", &crate::addons::usual()) else {
            return false;
        };
        let mut cmd = Command::new(node);
        cmd.arg(entry)
            .args(["recover", "--thread-id", &self.thread])
            .current_dir(root)
            .env("CLAUDE_CODEX_BRIDGE_INSTALL_ROOT", root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let Ok(mut child) = cmd.spawn() else {
            return false;
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(100))
                }
                _ => {
                    // A late launch is never repeated. The reservation still
                    // belongs to this process. Leave it running and reap it.
                    std::thread::spawn(move || {
                        let _ = child.wait();
                    });
                    break;
                }
            }
        }
        owner_at(&self.state, &self.thread).is_ok_and(|next| next.epoch != self.epoch)
    }

    // Only the health reader can prove process death. A timeout, an idle
    // worker, or a pending continuation is never a failure notification.
    fn probe(&self) -> Result<Value, String> {
        let result = self.state();
        let check = match &result {
            Ok(row) if row["status"]["type"] == "active" => false,
            Ok(row) if row["control"] == true => read(&self.state.join("worker-status.json"))
                .is_ok_and(|life| life["state"] == "failed"),
            _ => true,
        };
        if check && let Ok(health) = self.call("health", json!({})) {
            if let Some(retry) = retry_notice(&self.epoch, &health, chrono::Utc::now().timestamp())
            {
                let mut state = result.unwrap_or_else(|_| json!({"control":false}));
                state["worker_retry"] = json!(retry);
                return Ok(state);
            }
            let Some(issue) = worker_issue(&self.epoch, &health) else {
                return result;
            };
            if health["classification"] == "host_dead" {
                let life = read(&self.state.join("worker-status.json"))?;
                if !life["hold"].is_null() || life["host_closed"] == true {
                    return result;
                }
                if self.recover() {
                    return Err(UNAVAILABLE.into());
                }
            }
            let mut state = result.unwrap_or_else(|_| json!({"control":false}));
            state["worker_issue"] = issue;
            return Ok(state);
        }
        result
    }
    pub fn state(&self) -> Result<Value, String> {
        self.call("state", json!({}))
    }
    pub fn submit(&self, path: &str, body: Value) -> Result<Value, String> {
        self.validate(path, &body)?;
        if path == "/v1/status" {
            let state = self.state()?;
            return Ok(json!({"alive":state["control"]==true,"idle_preflight_messages":true}));
        }
        if path == "/v1/chat-controls/read" {
            return self.state();
        }
        if path == "/v1/chat-controls/models" {
            return self.call("models", json!({})).map_err(|_| {
                "Chưa tải được danh sách model. Kiểm tra bản cập nhật cầu nối trong Cài đặt."
                    .to_owned()
            });
        }
        if path == "/v1/chat-controls/action" {
            return self.call("configure", json!({
                "operation_id":body["operation_id"],"model":body["model"],"effort":body["effort"]
            }));
        }
        self.call(
            "send",
            json!({"operation_id":body["operation_id"],"text":body["text"],"images":body["images"]}),
        )
    }
}

fn retry_notice(epoch: &str, health: &Value, now: i64) -> Option<String> {
    let pid = epoch.rsplit(':').next()?.parse::<i64>().ok()?;
    if health["host"]["pid"].as_i64()? != pid
        || health["host"]["alive"] != true
        || health["host"]["closed"] == true
        || health["classification"] != "retrying"
    {
        return None;
    }
    let retry = &health["retry"];
    let attempts = retry["attempts"].as_u64().filter(|n| *n <= 12)?;
    let cause = match health["last_terminal"]["error_code"].as_str() {
        Some("empty_response") => "Máy chủ trả về phản hồi trống.",
        Some("stream_disconnected" | "network_error" | "http_connection_failed") => {
            "Mất kết nối khi nhận phản hồi."
        }
        _ => "Phản hồi bị gián đoạn.",
    };
    match retry["state"].as_str()? {
        "waiting" => {
            let due = retry["due_at"].as_f64().filter(|n| n.is_finite())?.ceil() as i64;
            let remaining = due.saturating_sub(now).clamp(0, 86400);
            let wait = if remaining >= 60 {
                format!("{} phút {} giây", remaining / 60, remaining % 60)
            } else {
                format!("{remaining} giây")
            };
            Some(format!(
                "{cause} Đã thử lại {attempts}/12 lần. Thử tiếp sau {wait}."
            ))
        }
        "dispatching" | "submitted" => Some(format!("{cause} Đang mở lượt thử lại {attempts}/12.")),
        _ => None,
    }
}

fn worker_issue(epoch: &str, health: &Value) -> Option<Value> {
    let pid = health["host"]["pid"].as_u64()?;
    if epoch.rsplit(':').next()?.parse::<u64>().ok()? != pid || health["host"]["closed"] == true {
        return None;
    }
    let (id, body) = match health["classification"].as_str()? {
        "host_dead" if health["host"]["alive"] == false => (
            format!("worker-dead-{epoch}"),
            "Chưa khôi phục được phiên sau khi tiến trình dừng. Worker không thể nhận việc."
                .to_owned(),
        ),
        "failed" if health["host"]["alive"] == true && health["status"] != "active" => {
            let terminal = &health["last_terminal"];
            let turn = uuid::Uuid::parse_str(terminal["turn_id"].as_str()?).ok()?;
            let reason = match health["retry"]["state"].as_str()? {
                "exhausted" => "Worker đã hết số lần thử lại.",
                "blocked" | "none" => "Worker dừng vì lỗi và không thể tự thử lại.",
                _ => return None,
            };
            let code = terminal["error_code"].as_str().filter(|c| {
                !c.is_empty()
                    && c.len() <= 64
                    && c.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            });
            (
                format!("worker-failed-{turn}"),
                match code {
                    Some("stream_disconnected") if health["retry"]["state"] == "exhausted" => {
                        "Mất kết nối trước khi nhận đủ phản hồi. Đã hết số lần thử lại.".to_owned()
                    }
                    Some("stream_disconnected") => {
                        "Mất kết nối trước khi nhận đủ phản hồi. Phiên chưa tự thử lại.".to_owned()
                    }
                    Some("empty_response") if health["retry"]["state"] == "exhausted" => {
                        "Máy chủ trả về phản hồi trống. Đã hết số lần thử lại.".to_owned()
                    }
                    Some("empty_response") => {
                        "Máy chủ trả về phản hồi trống. Phiên chưa tự thử lại.".to_owned()
                    }
                    Some(c) => format!("{reason} Mã lỗi {c}."),
                    None => reason.to_owned(),
                },
            )
        }
        _ => return None,
    };
    Some(json!({"id":id,"body":body,"name":health["name"]}))
}

// One durable receipt per incident. Only opaque hashes go to disk, never
// names, prompts or exception strings. A new owner or failed turn has a new id.
fn claim_incident(state: &Path, issue: &Value) -> bool {
    use sha2::{Digest, Sha256};
    let Some(id) = issue["id"].as_str() else {
        return false;
    };
    let key: String = Sha256::digest(id.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    match fs::File::create_new(state.join(format!("incident-{key}.sent"))) {
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::AlreadyExists,
    }
}

#[derive(Default, Clone)]
struct Alert {
    candidate: Option<Value>,
    confirmed: Option<Value>,
    last_sent: Option<String>,
}

impl Alert {
    fn observe(&mut self, state: &Value) -> Option<Value> {
        let issue = state
            .get("worker_issue")
            .filter(|v| v["id"].is_string())
            .cloned();
        if issue != self.candidate {
            self.candidate = issue;
            self.confirmed = None;
            return None;
        }
        let issue = self.candidate.as_ref()?;
        self.confirmed = Some(issue.clone());
        let id = issue["id"].as_str()?;
        if self.last_sent.as_deref() == Some(id) {
            return None;
        }
        self.last_sent = Some(id.into());
        Some(issue.clone())
    }
}

const POLL: Duration = Duration::from_secs(2);
const QUIET_POLL: Duration = Duration::from_secs(10);
const MAX_PROBES: usize = 8;

type Owners = std::collections::HashMap<String, Result<Owner, String>>;
#[derive(Clone)]
struct Ready {
    alert: Alert,
    epoch: String,
    control: bool,
    reconnecting: bool,
    retry: String,
    checked: Instant,
    interval: Duration,
}
#[derive(Default)]
struct Cache {
    owners: Owners,
    ready: std::collections::HashMap<String, Ready>,
    pending: std::collections::HashSet<(String, String)>,
}
impl Cache {
    fn replace(&mut self, found: Owners) {
        self.ready.retain(|id, result| {
            found.get(id).is_some_and(|owner| {
                owner
                    .as_ref()
                    .is_ok_and(|owner| owner.epoch == result.epoch)
            })
        });
        self.owners = found;
        // Old-generation probes still own their slots until they finish. Their
        // results cannot update the new generation, nor exceed MAX_PROBES.
    }
    fn editable(&self, owner: &Owner) -> (bool, bool) {
        self.ready
            .get(&owner.thread)
            .filter(|ready| ready.epoch == owner.epoch)
            .map_or((false, false), |ready| (ready.control, ready.reconnecting))
    }
    fn jobs(&mut self, now: Instant) -> Vec<Owner> {
        let mut owners: Vec<_> = self
            .owners
            .values()
            .filter_map(|owner| owner.as_ref().ok())
            .filter(|owner| {
                !self
                    .pending
                    .contains(&(owner.thread.clone(), owner.epoch.clone()))
            })
            .filter(|owner| {
                !self.ready.get(&owner.thread).is_some_and(|ready| {
                    ready.epoch == owner.epoch
                        && now.saturating_duration_since(ready.checked) < ready.interval
                })
            })
            .cloned()
            .collect();
        // Probe every owner, even with more than eight or without any renders.
        // Unchecked owners precede the oldest completed probe; ties are stable.
        owners.sort_by(|a, b| {
            let checked = |owner: &Owner| self.ready.get(&owner.thread).map(|r| r.checked);
            (checked(a), &a.thread).cmp(&(checked(b), &b.thread))
        });
        owners.truncate(MAX_PROBES.saturating_sub(self.pending.len()));
        for owner in &owners {
            self.pending
                .insert((owner.thread.clone(), owner.epoch.clone()));
        }
        owners
    }
    fn finish(&mut self, owner: Owner, state: Result<Value, String>, now: Instant) {
        self.pending
            .remove(&(owner.thread.clone(), owner.epoch.clone()));
        if !self
            .owners
            .get(&owner.thread)
            .is_some_and(|current| current.as_ref().is_ok_and(|current| current == &owner))
        {
            return;
        }
        let mut alert = self
            .ready
            .get(&owner.thread)
            .filter(|r| r.epoch == owner.epoch)
            .map(|r| r.alert.clone())
            .unwrap_or_default();
        if let Ok(row) = &state
            && let Some(issue) = alert.observe(row)
            && claim_incident(&owner.state, &issue)
        {
            crate::mobile_notices::worker_alert(&owner.thread, &issue);
        }
        let retry = state
            .as_ref()
            .ok()
            .and_then(|s| s["worker_retry"].as_str())
            .unwrap_or_default()
            .to_owned();
        let (control, reconnecting, interval) = match state {
            Ok(state) => {
                let control = state["control"] == true;
                let interval = if alert.confirmed.is_some()
                    && state["worker_issue"]["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("worker-dead-"))
                {
                    Duration::from_secs(60)
                } else if control && state["status"]["type"] == "active" {
                    POLL
                } else {
                    QUIET_POLL
                };
                (control, false, interval)
            }
            Err(_) => {
                let (verified, reconnecting) = self.editable(&owner);
                // A transport timeout is not a new permission grant or proof
                // that the worker closed. Preserve only the verified editor;
                // control stays false until IPC confirms this exact owner.
                (false, verified || reconnecting, POLL)
            }
        };
        self.ready.insert(
            owner.thread,
            Ready {
                alert,
                epoch: owner.epoch,
                control,
                reconnecting,
                checked: now,
                retry,
                interval,
            },
        );
    }
}

use std::sync::{Arc, Mutex, OnceLock};
static CACHE: OnceLock<Arc<Mutex<Cache>>> = OnceLock::new();

/// The UI's origin label (Desktop/CLI) deliberately survives worker takeover.
/// A previously observed private owner is never a reason to fall back to Desktop.
pub(super) fn listed(thread: &str) -> bool {
    CACHE.get().is_some_and(|cache| {
        cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .owners
            .contains_key(thread)
    })
}

pub(super) fn apply(rows: &mut [crate::Session]) -> std::collections::HashSet<String> {
    let shared = CACHE.get_or_init(|| {
        let shared = Arc::new(Mutex::new(Cache::default()));
        let background = shared.clone();
        std::thread::spawn(move || {
            loop {
                // No render owns this refresh cycle. A hidden chat or a slow probe
                // must not expire a verified editor's capability between renders.
                let found = root().map_or_else(|| Ok(Default::default()), |root| catalog(&root));
                let mut cache = background.lock().unwrap_or_else(|e| e.into_inner());
                match found {
                    Ok(found) => cache.replace(found),
                    Err(_) => {
                        // Catalog IO is uncertain. Do not grant anything from it;
                        // previously verified owners can keep a reconnecting draft.
                        for ready in cache.ready.values_mut() {
                            ready.reconnecting |= ready.control;
                            ready.control = false;
                        }
                    }
                }
                let quiet = cache.owners.is_empty();
                let jobs = cache.jobs(Instant::now());
                drop(cache);
                for owner in jobs {
                    let shared = background.clone();
                    std::thread::spawn(move || {
                        let state = owner.probe();
                        let mut cache = shared.lock().unwrap_or_else(|e| e.into_inner());
                        cache.finish(owner, state, Instant::now());
                    });
                }
                std::thread::sleep(if quiet { QUIET_POLL } else { POLL });
            }
        });
        shared
    });
    let cache = shared.lock().unwrap_or_else(|e| e.into_inner());
    apply_controls(&cache, rows);
    cache.owners.keys().cloned().collect()
}

fn apply_controls(cache: &Cache, rows: &mut [crate::Session]) {
    for row in rows {
        if let Some(owner) = cache.owners.get(row.id.as_str()) {
            let (control, reconnecting) = owner
                .as_ref()
                .map_or((false, false), |owner| cache.editable(owner));
            row.control = control;
            row.reconnecting = reconnecting;
            if let Some(ready) = cache.ready.get(row.id.as_str()) {
                row.retry = ready.retry.clone().into();
                if !row.retry.is_empty() {
                    row.failure = "".into();
                    row.active = false;
                    row.compacting = false;
                    row.reconnecting = false;
                }
            }
            if let Some(issue) = cache
                .ready
                .get(row.id.as_str())
                .and_then(|r| r.alert.confirmed.as_ref())
            {
                row.failure = issue["body"].as_str().unwrap_or_default().into();
                row.active = false;
                row.compacting = false;
                row.reconnecting = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_status_clears_history_failure_and_never_claims_completion() {
        let epoch = "worker:fixture:143";
        let mut health = json!({"host":{"pid":143,"alive":true,"closed":false},"classification":"retrying",
            "last_terminal":{"error_code":"empty_response"},"retry":{"attempts":9,"state":"waiting","due_at":1061.2}});
        let line = retry_notice(epoch, &health, 1000).unwrap();
        assert!(line.contains("9/12") && line.contains("1 phút 2 giây"));
        assert!(worker_issue(epoch, &health).is_none());
        health["retry"]["state"] = "submitted".into();
        assert!(
            retry_notice(epoch, &health, 1000)
                .unwrap()
                .contains("Đang mở lượt")
        );
        health["classification"] = "failed".into();
        assert!(retry_notice(epoch, &health, 1000).is_none());
        health["classification"] = "retrying".into();
        health["host"]["pid"] = 144.into();
        assert!(retry_notice(epoch, &health, 1000).is_none());
    }
    #[test]
    fn worker_alert_requires_the_same_dead_process_or_a_final_failure() {
        let epoch = "worker:registration:generation:149";
        let mut evidence = json!({"host":{"pid":149,"alive":false,"closed":false},
            "classification":"host_dead","name":"Test"});
        assert!(worker_issue("worker:other:150", &evidence).is_none());
        let dead = worker_issue(epoch, &evidence).unwrap();
        let mut alert = Alert::default();
        let state = json!({"worker_issue":dead});
        assert_eq!(alert.observe(&state), None);
        assert_eq!(alert.observe(&json!({"control":true})), None);
        assert!(alert.confirmed.is_none());
        assert_eq!(alert.observe(&state), None);
        assert_eq!(alert.observe(&state), Some(dead.clone()));
        assert_eq!(alert.observe(&state), None);
        assert!(alert.confirmed.is_some());
        evidence["host"]["closed"] = true.into();
        assert!(worker_issue(epoch, &evidence).is_none());
        evidence["host"] = json!({"pid":149,"alive":true});
        evidence["classification"] = "failed".into();
        evidence["last_terminal"] =
            json!({"turn_id":uuid::Uuid::new_v4().to_string(),"error_code":"server_overloaded"});
        for state in ["waiting", "dispatching", "submitted", "uncertain"] {
            evidence["retry"] = json!({"state":state});
            assert!(worker_issue(epoch, &evidence).is_none());
        }
        evidence["retry"] = json!({"state":"exhausted"});
        let issue = worker_issue(epoch, &evidence).unwrap();
        assert!(
            issue["body"]
                .as_str()
                .unwrap()
                .contains("server_overloaded")
        );
        evidence["last_terminal"]["error_code"] = "stream_disconnected".into();
        for (state, detail) in [
            ("blocked", "chưa tự thử lại"),
            ("exhausted", "hết số lần thử lại"),
        ] {
            evidence["retry"] = json!({"state":state});
            let issue = worker_issue(epoch, &evidence).unwrap();
            let body = issue["body"].as_str().unwrap();
            assert!(body.contains("Mất kết nối") && body.contains(detail));
        }
        evidence["status"] = "active".into();
        assert!(worker_issue(epoch, &evidence).is_none());
        alert.observe(&json!({"control":true}));
        assert!(alert.confirmed.is_none());
    }

    #[test]
    fn incident_receipt_survives_restarting_the_router() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        for id in ["worker-dead-generation-one", "worker-dead-generation-two"] {
            let issue = json!({"id":id});
            assert!(claim_incident(&dir, &issue));
            assert!(!claim_incident(&dir, &issue));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn acquiring_a_worker_does_not_reclassify_its_chat() {
        let owner = cached_owner(1);
        let mut cache = cache_with(std::slice::from_ref(&owner));
        cache.finish(
            owner.clone(),
            Ok(json!({"control":true,"status":{"type":"active"}})),
            Instant::now(),
        );
        for kind in ["Desktop", "CLI", "Agent"] {
            let mut row = crate::Session {
                id: owner.thread.clone().into(),
                kind: kind.into(),
                active: true,
                ..Default::default()
            };
            apply_controls(&cache, std::slice::from_mut(&mut row));
            assert_eq!(row.kind.as_str(), kind);
            assert!(row.active && row.control);
        }
    }

    fn cached_owner(id: usize) -> Owner {
        Owner {
            thread: format!("00000000-0000-4000-8000-{id:012}"),
            state: PathBuf::from(format!("fixture-{id}")),
            epoch: format!("epoch-{id}"),
        }
    }
    fn cache_with(owners: &[Owner]) -> Cache {
        let mut cache = Cache::default();
        cache.replace(
            owners
                .iter()
                .map(|o| (o.thread.clone(), Ok(o.clone())))
                .collect(),
        );
        cache
    }
    #[test]
    fn managed_editor_does_not_expire_during_slow_probe_or_without_render() {
        let owner = cached_owner(1);
        let mut cache = cache_with(std::slice::from_ref(&owner));
        let now = Instant::now();
        cache.finish(
            owner.clone(),
            Ok(json!({"control":true,"status":{"type":"active"}})),
            now,
        );
        assert_eq!(cache.jobs(now + Duration::from_secs(600)), [owner.clone()]);
        assert_eq!(cache.editable(&owner), (true, false));
        assert!(cache.jobs(now + Duration::from_secs(606)).is_empty());
        assert_eq!(cache.editable(&owner), (true, false));
        cache.finish(
            owner.clone(),
            Err("timeout".into()),
            now + Duration::from_secs(607),
        );
        assert_eq!(cache.editable(&owner), (false, true));
        cache.finish(
            owner.clone(),
            Ok(json!({"control":false,"owner_status":"closed"})),
            now,
        );
        assert_eq!(cache.editable(&owner), (false, false));
    }
    #[test]
    fn managed_editor_never_grants_control_for_unknown_or_replaced_owner() {
        let owner = cached_owner(1);
        let mut cache = cache_with(std::slice::from_ref(&owner));
        let now = Instant::now();
        cache.finish(owner.clone(), Err("timeout".into()), now);
        assert_eq!(cache.editable(&owner), (false, false));
        cache.finish(owner.clone(), Ok(json!({"control":true})), now);
        let mut changed = owner.clone();
        changed.epoch = "replacement".into();
        cache.replace([(owner.thread.clone(), Ok(changed.clone()))].into());
        assert_eq!(cache.editable(&changed), (false, false));
        cache.finish(owner.clone(), Ok(json!({"control":true})), now);
        assert_eq!(cache.editable(&changed), (false, false));
        cache.replace([(owner.thread.clone(), Err("duplicate".into()))].into());
        assert_eq!(cache.editable(&owner), (false, false));
    }
    #[test]
    fn managed_probe_queue_is_bounded_and_fair_for_more_than_eight_owners() {
        let owners: Vec<_> = (0..25).map(cached_owner).collect();
        let mut cache = cache_with(&owners);
        let now = Instant::now();
        let mut seen = std::collections::HashSet::new();
        for step in 0..4 {
            let at = now + Duration::from_secs(step * 3);
            let jobs = cache.jobs(at);
            assert!(!jobs.is_empty());
            assert!(cache.pending.len() <= MAX_PROBES);
            assert!(cache.jobs(at).is_empty(), "no extra slot while probes run");
            for owner in jobs {
                seen.insert(owner.thread.clone());
                cache.finish(
                    owner,
                    Ok(json!({"control":true,"status":{"type":"active"}})),
                    at,
                );
            }
        }
        assert_eq!(seen.len(), 25);
        assert!(cache.pending.is_empty());
    }
    #[test]
    fn managed_idle_and_closed_owners_are_not_probed_on_each_render_interval() {
        let owner = cached_owner(1);
        let mut cache = cache_with(std::slice::from_ref(&owner));
        let now = Instant::now();
        for control in [true, false] {
            cache.finish(
                owner.clone(),
                Ok(json!({"control":control,"status":{"type":"idle"}})),
                now,
            );
            assert!(cache.jobs(now + POLL).is_empty());
            assert_eq!(cache.jobs(now + QUIET_POLL), [owner.clone()]);
            cache.pending.clear();
        }
        assert_eq!(cache.editable(&owner), (false, false));
    }
    #[test]
    fn installed_runtime_is_found_outside_the_source_checkout() {
        let root = std::env::temp_dir().join(format!("claudex-worker-ui-{}", uuid::Uuid::new_v4()));
        let file = root.join("plugins/bridge-claude-codex/worker-host/worker_ui.py");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "fixture").unwrap();
        assert_eq!(runtime_at(&root), Some(file.clone()));
        fs::remove_file(file).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn managed_registration_never_selects_an_unrelated_desktop_writer() {
        let root =
            std::env::temp_dir().join(format!("claudex-worker-owner-{}", uuid::Uuid::new_v4()));
        let thread = uuid::Uuid::new_v4().to_string();
        let state = root.join("worker-starts").join("a".repeat(64));
        fs::create_dir_all(&state).unwrap();
        fs::write(
            state.join("lifecycle.json"),
            json!({"thread_id":thread,"status":"created"}).to_string(),
        )
        .unwrap();
        fs::write(
            state.join("operation.json"),
            json!({"execution_route":"private","phase":"launching"}).to_string(),
        )
        .unwrap();
        assert!(find_at(&root, &thread).is_err());
        assert_eq!(
            find_at(&root, &uuid::Uuid::new_v4().to_string()).unwrap(),
            None
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn private_owner_epoch_changes_with_recovery_and_duplicate_uuid_fails_closed() {
        let root =
            std::env::temp_dir().join(format!("claudex-worker-epoch-{}", uuid::Uuid::new_v4()));
        let thread = uuid::Uuid::new_v4().to_string();
        let operation = uuid::Uuid::new_v4().to_string();
        let state = root.join("worker-starts").join("a".repeat(64));
        fs::create_dir_all(&state).unwrap();
        let life = json!({"thread_id":thread,"status":"created"});
        let mut op = json!({"v":1,"execution_route":"private","phase":"complete","operation_id":operation,"worker":{"thread_id":thread,"state_dir":state,"pid":123}});
        fs::write(state.join("lifecycle.json"), life.to_string()).unwrap();
        fs::write(state.join("operation.json"), op.to_string()).unwrap();
        let initial = find_at(&root, &thread).unwrap().unwrap();
        op["owner_recovery"] = json!({"id":"replacement"});
        op["worker"]["pid"] = json!(456);
        fs::write(state.join("operation.json"), op.to_string()).unwrap();
        let changed = find_at(&root, &thread).unwrap().unwrap();
        assert_ne!(initial.epoch, changed.epoch);
        let duplicate = root.join("worker-starts").join("b".repeat(64));
        fs::create_dir_all(&duplicate).unwrap();
        op["worker"]["state_dir"] = json!(duplicate);
        fs::write(duplicate.join("lifecycle.json"), life.to_string()).unwrap();
        fs::write(duplicate.join("operation.json"), op.to_string()).unwrap();
        assert!(find_at(&root, &thread).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn unsupported_writes_are_refused_before_reserving_a_send() {
        let owner = Owner {
            thread: uuid::Uuid::new_v4().to_string(),
            state: PathBuf::from("fixture"),
            epoch: "fixture".into(),
        };
        assert!(
            owner
                .validate("/v1/message", &json!({"text":"hello","images":[]}))
                .is_ok()
        );
        assert!(
            owner
                .validate("/v1/chat-controls/models", &json!({}))
                .is_ok()
        );
        let path = "/v1/chat-controls/action";
        let mut change =
            json!({"action":"configure","model":"m","effort":"high","user_action":true});
        assert!(owner.validate(path, &change).is_ok());
        change["user_action"] = json!(false);
        assert!(owner.validate(path, &change).is_err());
        change["action"] = json!("stop");
        change["user_action"] = json!(true);
        assert!(owner.validate(path, &change).is_err());
        assert!(owner.validate("/v1/interrupt", &json!({})).is_err());
        assert!(
            owner
                .validate(
                    "/v1/message",
                    &json!({"text":"","images":["data:image/png;base64,iVBORw0KGgo="]})
                )
                .is_ok()
        );
        assert!(
            owner
                .validate("/v1/message", &json!({"images":["file:///private"]}))
                .is_err()
        );
        assert!(
            owner
                .validate(
                    "/v1/message",
                    &json!({"images":["data:image/png;base64,fixture"]})
                )
                .is_err()
        );
    }
}
