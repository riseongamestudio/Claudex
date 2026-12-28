//! Native composer route to an existing managed private owner. Never Desktop,
//! daemon, recovery, or a new app-server; uncertain writes remain uncertain.
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const UNAVAILABLE: &str = "Chưa kết nối được phiên làm việc. Tin chưa gửi qua tuyến khác.";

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
        if !matches!(
            path,
            "/v1/status" | "/v1/chat-controls/read" | "/v1/message"
        ) {
            return Err("Phiên làm việc này chỉ nhận tin qua kết nối hiện hữu; thao tác khác chưa được hỗ trợ.".into());
        }
        if path == "/v1/message"
            && body["images"]
                .as_array()
                .is_some_and(|images| !images.is_empty())
        {
            return Err("Chưa gửi ảnh trực tiếp cho phiên làm việc; đính kèm dạng tệp.".into());
        }
        Ok(())
    }
    fn call(&self, action: &str, body: Value) -> Result<Value, String> {
        let script = runtime()?;
        let mut command = Command::new(python());
        command
            .arg("-B")
            .arg(script)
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
        if child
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
        let deadline = Instant::now() + Duration::from_secs(if action == "send" { 32 } else { 5 });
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
        self.call(
            "send",
            json!({"operation_id":body["operation_id"],"text":body["text"]}),
        )
    }
}

pub(super) fn apply(rows: &mut [crate::Session]) {
    use std::{
        collections::{HashMap, HashSet},
        sync::{Arc, Mutex, OnceLock},
    };
    #[derive(Default)]
    struct Cache {
        scanning: bool,
        scanned: Option<Instant>,
        owners: HashMap<String, Result<Owner, String>>,
        ready: HashMap<String, (String, bool, Instant)>,
        pending: HashSet<(String, String)>,
    }
    static CACHE: OnceLock<Arc<Mutex<Cache>>> = OnceLock::new();
    let shared = CACHE.get_or_init(Default::default).clone();
    let mut cache = shared.lock().unwrap_or_else(|e| e.into_inner());
    // Thousands of history rows only read this map. Catalog IO happens once
    // per background refresh; one slow owner never holds up another result.
    for row in rows {
        if let Some(owner) = cache.owners.get(row.id.as_str()) {
            row.kind = "CLI".into();
            row.reconnecting = false;
            row.control = owner.as_ref().is_ok_and(|owner| {
                cache
                    .ready
                    .get(row.id.as_str())
                    .is_some_and(|(epoch, ready, at)| {
                        epoch == &owner.epoch && *ready && at.elapsed() < Duration::from_secs(5)
                    })
            });
        }
    }
    if cache.scanning
        || cache
            .scanned
            .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
    {
        return;
    }
    cache.scanning = true;
    drop(cache);
    std::thread::spawn(move || {
        let found = root().map_or_else(|| Ok(Default::default()), |root| catalog(&root));
        let mut cache = shared.lock().unwrap_or_else(|e| e.into_inner());
        cache.scanning = false;
        cache.scanned = Some(Instant::now());
        let Ok(found) = found else {
            cache.ready.clear();
            return;
        };
        cache.ready.retain(|id, (epoch, _, _)| {
            found
                .get(id)
                .is_some_and(|owner| owner.as_ref().is_ok_and(|owner| &owner.epoch == epoch))
        });
        cache.owners = found;
        let owners: Vec<_> = cache
            .owners
            .values()
            .filter_map(|owner| owner.as_ref().ok())
            .cloned()
            .collect();
        let jobs: Vec<_> = owners
            .into_iter()
            .filter(|owner| {
                !cache
                    .ready
                    .get(&owner.thread)
                    .is_some_and(|(_, _, at)| at.elapsed() < Duration::from_secs(2))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .filter(|owner| {
                cache
                    .pending
                    .insert((owner.thread.clone(), owner.epoch.clone()))
            })
            .take(8)
            .collect();
        drop(cache);
        for owner in jobs {
            let shared = shared.clone();
            std::thread::spawn(move || {
                let ready = owner.state().is_ok_and(|state| state["control"] == true);
                let mut cache = shared.lock().unwrap_or_else(|e| e.into_inner());
                cache
                    .pending
                    .remove(&(owner.thread.clone(), owner.epoch.clone()));
                if cache
                    .owners
                    .get(&owner.thread)
                    .is_some_and(|now| now.as_ref().is_ok_and(|now| now.epoch == owner.epoch))
                {
                    cache
                        .ready
                        .insert(owner.thread, (owner.epoch, ready, Instant::now()));
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(owner.validate("/v1/interrupt", &json!({})).is_err());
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
