//! The relay for Claude sessions. It answers the requests Codex's own relay
//! answers, in the same words, so sending, receipts and questions need no
//! second version. A small plugin inside each Claude session carries them out.
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use crate::data::claude;

#[path = "claude_peer_wake.rs"]
mod peer_wake;
#[path = "claude_standby.rs"]
mod standby;

/// How long one request of the plugin's waits for something to do.
const POLL: Duration = Duration::from_secs(20);
/// A session or a question is there while its plugin keeps asking about it.
const SILENCE: Duration = Duration::from_secs(4);
const REPLY: Duration = Duration::from_secs(12);
/// How long one that changes its model in the middle of a turn may take to refuse.
const SETTLING: Duration = Duration::from_secs(3);
/// How long the plugin of a session just started may take to come.
const STARTING: Duration = Duration::from_secs(8);
/// How long a session that Claude Desktop turns to takes to start, at most.
const TURNING: Duration = Duration::from_secs(5);
/// Claude Desktop may itself be starting, as after a change of account.
const ROUSING: Duration = Duration::from_secs(25);
/// Starting Claude for a sleeping session takes a few seconds; the plugin asks
/// about what it finds waiting only this soon after.
const WAKING: Duration = Duration::from_secs(60);
const MAX_BODY: usize = 12 * 1024 * 1024;

/// A model and an effort that the person picked here.
#[derive(Clone)]
struct Picked {
    model: Value,
    effort: Value,
    at: Instant,
    /// Claude is in the middle of a turn, and takes them up after it.
    waits: bool,
}

/// Why Claude would not, for the person to read.
fn plainly(error: &str) -> &str {
    if error.contains("own model or effort") {
        return "Phiên này do một phiên khác mở, nên Claude Desktop chỉ cho đổi model và mức suy luận trong chính Claude Desktop.";
    }
    // Where it was refused is of no use to them.
    error
        .rsplit_once(" hook error: ")
        .map_or(error, |(_, why)| why)
}

/// Handed to a session that has not said what became of it.
fn unknown(done: &Value) -> bool {
    done["unknown"] == true
}

#[derive(Default)]
struct Session {
    polling: u32,
    seen: Option<Instant>,
    commands: VecDeque<Value>,
    /// How often its plugin came for a command.
    calls: u64,
    /// The turn is over: the plugin must not keep waiting, or Claude goes on
    /// showing the session as busy.
    release: bool,
    /// The turn under way, and when its plugin said so.
    turn: Option<(String, Instant)>,
    compacting: bool,
    /// When the last turn ended, in milliseconds, until something else begins.
    over: Option<i64>,
    /// When a message was given to it since. Its plugin takes that only after
    /// Claude has tidied up, which can last seconds.
    given: Option<i64>,
    usage: Value,
    /// What was just picked here: the session's own card says so a little later.
    picked: Option<Picked>,
    held: Option<Value>,
    retired_held: HashSet<String>,
}
impl Session {
    fn held(&mut self, snapshot: &Value, announce: bool) {
        let (Some(instance), Some(revision), Some(ids)) = (
            snapshot["instance"].as_str(),
            snapshot["revision"].as_u64(),
            snapshot["ids"].as_array(),
        ) else {
            return;
        };
        if instance.is_empty() || ids.len() > 1024 || ids.iter().any(|id| !id.is_string()) {
            return;
        }
        if let Some(old) = &self.held {
            if old["instance"] == instance {
                if old["revision"].as_u64().is_some_and(|old| old > revision) {
                    return;
                }
            } else {
                if !announce || self.retired_held.contains(instance) {
                    return;
                }
                if let Some(old) = old["instance"].as_str() {
                    self.retired_held.insert(old.into());
                }
            }
        }
        self.held = Some(snapshot.clone());
    }
}
struct Ask {
    session: String,
    request: Value,
    input: Value,
    suggestions: Value,
    /// Whether Claude may work in a folder, which is not a tool's permission.
    trust: bool,
    polling: u32,
    seen: Instant,
    answer: Option<Value>,
}
#[derive(Default)]
struct State {
    /// The models Claude Desktop offered last.
    models: Value,
    sessions: HashMap<String, Session>,
    results: HashMap<u64, Option<Value>>,
    asks: HashMap<String, Ask>,
    /// What was sent to a sleeping session, until its plugin takes it.
    woken: HashMap<String, (String, Instant)>,
    peer_attempts: HashMap<String, Instant>,
    last: u64,
}
struct Host {
    state: Mutex<State>,
    news: Condvar,
    token: String,
    epoch: String,
    port: u16,
}
/// The plugin, as Claude installs it from a folder on this computer.
const PLUGIN: [(&str, &str); 4] = [
    (
        ".claude-plugin/marketplace.json",
        include_str!("../claude-plugin/.claude-plugin/marketplace.json"),
    ),
    (
        "claudex/.claude-plugin/plugin.json",
        include_str!("../claude-plugin/claudex/.claude-plugin/plugin.json"),
    ),
    (
        "claudex/hooks/hooks.json",
        include_str!("../claude-plugin/claudex/hooks/hooks.json"),
    ),
    (
        "claudex/hooks/register.js",
        include_str!("../claude-plugin/claudex/hooks/register.js"),
    ),
];
static HOST: OnceLock<Host> = OnceLock::new();

impl Session {
    fn linked(&self) -> bool {
        self.polling > 0 || self.seen.is_some_and(|at| at.elapsed() < SILENCE)
    }
}
impl Ask {
    fn waiting(&self) -> bool {
        self.answer.is_none() && (self.polling > 0 || self.seen.elapsed() < SILENCE)
    }
}

fn folder() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join(".claudex").join("claude-relay"))
}

/// Where the pictures sent to Claude from here are kept.
pub(crate) fn picture_folder() -> Option<PathBuf> {
    Some(folder()?.join("images"))
}

/// Where Claude finds the plugin to install.
pub(crate) fn plugin_folder() -> Option<PathBuf> {
    Some(folder()?.join("plugin"))
}
pub(crate) fn plugin_version() -> String {
    let manifest: Value = serde_json::from_str(PLUGIN[1].1).unwrap_or_default();
    text(&manifest, "version")
}
pub(crate) fn write_plugin() -> Result<(), String> {
    let folder = plugin_folder().ok_or("Không thấy thư mục người dùng")?;
    for (name, body) in PLUGIN {
        let path = folder.join(name);
        if std::fs::read(&path).ok().as_deref() != Some(body.as_bytes()) {
            let _ = std::fs::create_dir_all(path.parent().unwrap_or(&folder));
            std::fs::write(&path, body).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Whether the plugin in this session is listening. A request left behind by a
/// process that is gone stays open for a while and says nothing.
pub(crate) fn linked(id: &str) -> bool {
    HOST.get()
        .is_some_and(|host| host.lock().sessions.get(id).is_some_and(Session::linked))
        && claude::asleep(id).is_none()
}

/// The sessions a message can reach: those listening, and those of Claude
/// Desktop that no process runs, which a message starts again.
pub(crate) fn reachable() -> impl Fn(&str) -> (bool, bool) {
    let listening: HashSet<String> = HOST.get().map_or_else(HashSet::new, |host| {
        let state = host.lock();
        let open = state.sessions.iter().filter(|(_, s)| s.linked());
        open.map(|(id, _)| id.clone()).collect()
    });
    // A live Claude process without a poll is not a sleeping Desktop session.
    let running: HashSet<String> = claude::turns().into_keys().collect();
    let installed = crate::addons::in_claude();
    let desktop = |id: &str| claude::known(id).is_some_and(|row| row.desktop_id.is_some());
    let ready = reach(listening, running.clone(), desktop, installed);
    move |id| {
        let control = ready(id);
        (control, installed && !control && running.contains(id))
    }
}
fn reach(
    listening: HashSet<String>,
    running: HashSet<String>,
    desktop: impl Fn(&str) -> bool,
    wakes: bool,
) -> impl Fn(&str) -> bool {
    move |id| match (running.contains(id), desktop(id)) {
        (false, true) => wakes,
        _ => listening.contains(id),
    }
}

/// The sessions shortening their context now, as far as their plugins said.
/// One that died doing so said nothing more, but is not busy either.
pub(crate) fn compacting() -> HashSet<String> {
    let Some(host) = HOST.get() else {
        return HashSet::new();
    };
    let state = host.lock();
    let rows = state.sessions.iter().filter(|(_, s)| s.compacting);
    rows.map(|(id, _)| id.clone()).collect()
}

/// When each session whose turn is over ended it. Claude goes on calling a
/// session busy for some seconds more. Second, when it was given a message
/// since then: it is at work again, though Claude has yet to begin.
pub(crate) fn over() -> HashMap<String, (i64, Option<i64>)> {
    let Some(host) = HOST.get() else {
        return HashMap::new();
    };
    let state = host.lock();
    let rows = state.sessions.iter();
    rows.filter_map(|(id, s)| Some((id.clone(), (s.over?, s.given))))
        .collect()
}
fn now() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |now| now.as_millis() as i64)
}

/// Opens the relay once per process and says where it is.
pub(crate) fn start() -> Result<(), String> {
    if HOST.get().is_some() {
        return Ok(());
    }
    let folder = folder().ok_or("Không thấy thư mục người dùng")?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let secret = || uuid::Uuid::new_v4().simple().to_string();
    let host = HOST.get_or_init(|| Host {
        state: Mutex::default(),
        news: Condvar::new(),
        token: secret() + &secret(),
        epoch: secret(),
        port,
    });
    if host.port != port {
        return Ok(());
    }
    let place = json!({"schemaVersion":1,"url":format!("http://127.0.0.1:{port}"),
        "token":host.token,"epoch":host.epoch});
    write_plugin()?;
    write_private(&folder.join("active.json"), place.to_string().as_bytes())
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        sweep();
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let _ = host.serve(stream);
            });
        }
    });
    Ok(())
}

/// Replaced in one step, and readable by its owner alone.
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let fresh = path.with_extension("new");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&fresh)?.write_all(bytes)?;
    std::fs::rename(fresh, path)
}

type Reply = Result<Value, String>;

impl Host {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits until `ready` finds something, or `time` is up.
    fn wait<T>(&self, time: Duration, mut ready: impl FnMut(&mut State) -> Option<T>) -> Option<T> {
        let end = Instant::now() + time;
        let mut state = self.lock();
        loop {
            if let Some(found) = ready(&mut state) {
                return Some(found);
            }
            let left = end.checked_duration_since(Instant::now())?;
            state = self
                .news
                .wait_timeout(state, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    fn serve(&self, stream: TcpStream) -> std::io::Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut first = String::new();
        reader.by_ref().take(4096).read_line(&mut first)?;
        let mut words = first.split_whitespace();
        let path = words.nth(1).unwrap_or_default().to_owned();
        let (mut allowed, mut local, mut foreign, mut length) = (false, false, false, 0usize);
        for _ in 0..64 {
            let mut line = String::new();
            reader.by_ref().take(16_384).read_line(&mut line)?;
            let Some((name, value)) = line.trim_end().split_once(':') else {
                break;
            };
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                "authorization" => allowed = value.strip_prefix("Bearer ") == Some(&self.token),
                "host" => local = value == format!("127.0.0.1:{}", self.port),
                // A web page always names itself; nothing of ours does.
                "origin" => foreign = true,
                "content-length" => length = value.parse().unwrap_or(usize::MAX),
                _ => {}
            }
        }
        let (status, body) = if !allowed || !local || foreign {
            (403, json!({}))
        } else if length > MAX_BODY {
            (413, json!({}))
        } else {
            let mut raw = vec![0; length];
            reader.read_exact(&mut raw)?;
            let request = serde_json::from_slice(&raw).unwrap_or(Value::Null);
            let mut body = self
                .answer(&path, &request)
                .unwrap_or_else(|error| json!({"error":error}));
            if body.is_object() {
                body["epoch"] = json!(self.epoch);
            }
            (200, body)
        };
        let body = body.to_string();
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn answer(&self, path: &str, request: &Value) -> Reply {
        let id = request["thread_id"].as_str().unwrap_or_default();
        let mut request = std::borrow::Cow::Borrowed(request);
        let mut wait = POLL;
        // A plugin knows its session by the history being written.
        if let Some(history) = request["id"].as_str() {
            match claude::owner(history) {
                Some(owner) => request.to_mut()["id"] = json!(owner),
                // Claude has yet to say whose it is: ask again soon.
                None => wait = Duration::from_secs(1),
            }
        }
        let request = &*request;
        match path {
            "/claude/next" => Ok(self.next(request, wait)),
            "/claude/result" => {
                if let Some(session) = self.lock().sessions.get_mut(&text(request, "id")) {
                    session.held(&request["held"], false);
                }
                if let Some(slot) = request["n"].as_u64()
                    && let Some(place) = self.lock().results.get_mut(&slot)
                {
                    *place = Some(request.clone());
                }
                self.news.notify_all();
                Ok(json!({}))
            }
            "/claude/turn" => {
                let mut state = self.lock();
                let session = state.sessions.entry(text(request, "id")).or_default();
                session.held(&request["held"], false);
                session.turn = request["turn"]
                    .as_str()
                    .map(|turn| (turn.to_owned(), Instant::now()));
                session.release = session.turn.is_none();
                session.compacting = false;
                session.over = session.turn.is_none().then(now);
                session.given = None;
                if !request["usage"].is_null() {
                    session.usage = request["usage"].clone();
                }
                drop(state);
                self.news.notify_all();
                Ok(json!({}))
            }
            "/claude/held" => {
                if let Some(session) = self.lock().sessions.get_mut(&text(request, "id")) {
                    session.held(&request["held"], false);
                }
                Ok(json!({}))
            }
            "/claude/compacting" => {
                let mut state = self.lock();
                let session = state.sessions.entry(text(request, "id")).or_default();
                session.compacting = request["on"] == true;
                if session.compacting {
                    session.over = None;
                }
                Ok(json!({}))
            }
            "/claude/mine" => Ok(self.mine(&text(request, "id"), &text(request, "text"))),
            "/claude/peer-ready" => Ok(json!({"ready": self.peer_target(request).is_some()})),
            "/claude/peer-receipt" => Ok(json!({"received":crate::data::delivery_ack::confirmed(
                &text(request,"sender"), &text(request,"target"), &text(request,"message_id"), None,
            )})),
            "/claude/peer-wake" => Ok(self.wake_peer(request)),
            // Only the local plugin may request a workspace. The caller never
            // chooses the path and opening it still goes through Desktop trust.
            "/claude/new-folder" => {
                let id = text(request, "id");
                let turn = text(request, "turn");
                let title = text(request, "title");
                if turn.is_empty()
                    || title.trim().is_empty()
                    || title.chars().count() > 100
                    || !self.lock().sessions.get(&id).is_some_and(|s| {
                        s.linked() && s.turn.as_ref().is_some_and(|(t, _)| t == &turn)
                    })
                {
                    return Err("Không xác nhận được lượt tạo chat đang mở.".into());
                }
                crate::chats::fresh_folder(&title).map(|folder| json!({"folder":folder}))
            }
            "/claude/ask" => Ok(self.ask(request)),
            "/claude/trust" => {
                let folder = text(request, "folder");
                let Some(folder) = crate::claude_trust::question(&folder) else {
                    return Ok(json!({"settled":true}));
                };
                let mut request = request.clone();
                request["tool"] = json!(TRUST);
                request["input"] = json!({"path":folder});
                Ok(self.ask(&request))
            }
            "/claude/settled" => {
                self.lock()
                    .asks
                    .remove(request["key"].as_str().unwrap_or_default());
                Ok(json!({}))
            }
            "/v1/status" => Ok(json!({"alive":true,"idle_preflight_messages":true})),
            "/v1/pending" => Ok(self.pending()),
            "/v1/respond" => self.respond(request),
            "/v1/chat-controls/read" => self.read(id),
            "/v1/chat-controls/models" => self.models(id),
            "/v1/message" | "/v1/interrupt" | "/v1/chat-controls/action" => {
                self.act(path, id, request)
            }
            _ => Err("Phiên Claude không có thao tác này.".into()),
        }
    }

    /// Hands the plugin its next command, or nothing after a while.
    fn next(&self, request: &Value, time: Duration) -> Value {
        let id = text(request, "id");
        let call = {
            let mut state = self.lock();
            let session = state.sessions.entry(id.clone()).or_default();
            session.held(&request["held"], true);
            session.polling += 1;
            session.calls += 1;
            session.release = false;
            if !request["usage"].is_null() {
                session.usage = request["usage"].clone();
            }
            session.calls
        };
        self.news.notify_all();
        // Only a plugin polling this authenticated host can nominate its
        // existing Desktop card. An inbox hint never grants permission to send.
        if matches!(call, 1 | 2 | 5) || call % 90 == 0 {
            standby::remember(&id);
        }
        let command = self.wait(time, |state| {
            let session = state.sessions.get_mut(&id)?;
            // It has come again since: nobody reads the answer to this call,
            // left behind by a process that is gone.
            if session.calls != call {
                return Some(Value::Null);
            }
            let command = session.commands.pop_front();
            command.or_else(|| session.release.then_some(Value::Null))
        });
        let mut state = self.lock();
        let session = state.sessions.entry(id).or_default();
        session.polling -= 1;
        session.seen = Some(Instant::now());
        command.unwrap_or(Value::Null)
    }

    /// Gives one command to the session's plugin and waits for its result.
    fn run(&self, id: &str, command: Value) -> Reply {
        self.run_for(id, command, REPLY)
    }

    fn run_for(&self, id: &str, command: Value, patience: Duration) -> Reply {
        self.submit_for(id, command, patience, &mut false)
    }

    /// May only clear the flag while withdrawing a command still in our own
    /// queue. Error text from a plugin is never evidence of non-delivery.
    fn submit_for(
        &self,
        id: &str,
        mut command: Value,
        patience: Duration,
        handed: &mut bool,
    ) -> Reply {
        let slot = {
            let mut state = self.lock();
            state.last += 1;
            let slot = state.last;
            command["n"] = json!(slot);
            let session = state
                .sessions
                .get_mut(id)
                .filter(|s| s.linked())
                .ok_or(UNLINKED)?;
            if command["do"] == "send" {
                session.given = Some(now());
            }
            session.commands.push_back(command);
            *handed = true;
            state.results.insert(slot, None);
            slot
        };
        self.news.notify_all();
        let done = self.wait(patience, |state| state.results.get_mut(&slot)?.take());
        let mut state = self.lock();
        state.results.remove(&slot);
        let Some(done) = done else {
            // Still waiting in line means it was never handed over: take it
            // back, so that it cannot run after the person was told it failed.
            if let Some(session) = state.sessions.get_mut(id) {
                let before = session.commands.len();
                session.commands.retain(|c| c["n"] != slot);
                if session.commands.len() < before {
                    session.given = None;
                    *handed = false;
                    return Err(UNLINKED.into());
                }
            }
            return Ok(json!({"unknown":true}));
        };
        match done["error"].as_str() {
            Some(error) => Err(in_words(error)),
            None => {
                if let Some(session) = state.sessions.get_mut(id)
                    && done["usage"].is_object()
                {
                    session.usage = done["usage"].clone();
                }
                Ok(done["result"].clone())
            }
        }
    }

    /// An open session that can wake this sleeping one (Claude Desktop starts
    /// its own sessions, and listens to those already open), and what Claude
    /// Desktop calls the sleeper.
    fn helper(&self, id: &str) -> Option<(String, String)> {
        let name = claude::asleep(id)?;
        let open: Vec<_> = {
            let state = self.lock();
            let open = state.sessions.iter().filter(|(_, s)| s.linked());
            open.map(|(id, _)| id.clone()).collect()
        };
        let desktop = |id: &String| {
            claude::find(id).is_some_and(|row| row.desktop_id.is_some()) && claude::in_desktop(id)
        };
        Some((open.into_iter().find(desktop)?, name))
    }

    /// A session of Claude Desktop runs in Claude Desktop, signed in as that is,
    /// and nowhere else: Claude Code by itself has a sign-in of its own. One left
    /// in the background by an earlier Claudex ends here once it rests.
    fn bring_home(&self, id: &str) -> Result<(), String> {
        let Some(history) = claude::astray(id) else {
            return Ok(());
        };
        if self.active(id, claude::busy(id)) || crate::behind::at_work(id) {
            return Err(ASTRAY.into());
        }
        crate::addons::leave(&history)?;
        if let Some(session) = self.lock().sessions.get_mut(id) {
            session.seen = None;
        }
        self.wait(STARTING, |_| claude::astray(id).is_none().then_some(()))
            .ok_or(ASTRAY.into())
    }

    /// Has Claude Desktop start this session by itself, for when none is open to
    /// wake it. Nothing comes to the front; only the page inside turns to it.
    fn rouse(&self, id: &str, name: &str, allow_standby: bool) -> Result<(), String> {
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        if linked(id) {
            return Ok(());
        }
        let comes = |time: Duration| {
            let end = Instant::now() + time;
            while Instant::now() < end {
                if linked(id) || self.helper(id).is_some() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            linked(id) || self.helper(id).is_some()
        };
        crate::addons::show_in_claude(name)?;
        if comes(TURNING) {
            return Ok(());
        }
        // It was shown already, and its process had died: Claude Desktop starts
        // it again only when it is turned to anew.
        crate::addons::show_in_claude("")?;
        std::thread::sleep(Duration::from_secs(1));
        crate::addons::show_in_claude(name)?;
        let grace = Duration::from_secs(4);
        if comes(grace) {
            return Ok(());
        }
        // The memory governor can leave a focused card suspended. Warm
        // one previously attached Desktop plugin, then restore the target.
        // No conversation text is sent through either deep link.
        if allow_standby
            && claude::asleep(id).as_deref() == Some(name)
            && let Some(helper) = standby::alternate(id)
            && crate::addons::show_in_claude(&helper).is_ok()
        {
            std::thread::sleep(Duration::from_secs(1));
            if !standby::is_target(id, name) {
                return Err(NO_CARD.into());
            }
            crate::addons::show_in_claude(name)?;
        }
        if comes(ROUSING.saturating_sub(grace + Duration::from_secs(1))) {
            return Ok(());
        }
        Err(ALONE.into())
    }

    /// The others that are open, or else one that is started for it.
    fn hands(&self, id: &str, folder: &str) -> Vec<String> {
        let open = self.others(id, folder);
        if !open.is_empty() || !crate::addons::in_claude() {
            return open;
        }
        if let Some((own, name)) = claude::on_screen(id) {
            let _ = self.rouse(&own, &name, false);
        }
        self.others(id, folder)
    }

    /// Wakes a session with a message. Its plugin then takes the message as the
    /// person's own; that it asked for it is the proof that it arrived.
    fn wake(&self, id: &str, message: String, handed: &mut bool) -> Reply {
        let (helper, name) = self.helper(id).ok_or(UNLINKED)?;
        let mark = (message.clone(), Instant::now());
        self.lock().woken.insert(id.into(), mark);
        let command = json!({"do":"wake","session":name,"text":message});
        if let Err(error) = self.submit_for(&helper, command, REPLY, handed) {
            self.lock().woken.remove(id);
            return Err(error);
        }
        let taken = |state: &mut State| (!state.woken.contains_key(id)).then_some(json!({}));
        let done = self.wait(REPLY, taken);
        Ok(done.unwrap_or(json!({"unknown":true})))
    }

    /// Gives a message back to the session it woke, once.
    fn mine(&self, id: &str, said: &str) -> Value {
        let mut state = self.lock();
        state.woken.retain(|_, (_, at)| at.elapsed() < WAKING);
        if !state.woken.get(id).is_some_and(|(m, _)| said.contains(m)) {
            return json!({});
        }
        let message = state.woken.remove(id).map(|(message, _)| message);
        drop(state);
        self.news.notify_all();
        json!({"text":message})
    }

    fn active(&self, id: &str, busy: bool) -> bool {
        // The session's own file says it a moment later than the plugin does.
        busy || self.lock().sessions.get(id).is_some_and(|s| {
            s.turn
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() < Duration::from_secs(5))
        })
    }

    fn read(&self, id: &str) -> Reply {
        let row = claude::find(id).ok_or("Không thấy phiên Claude này")?;
        if !linked(id) {
            if claude::asleep(id).is_none() || !crate::addons::in_claude() {
                return Err(UNLINKED.into());
            }
            return Ok(
                json!({"thread_id":id,"status":{"type":"idle"},"model":row.model,
                "effort":row.effort,"goal":null,"observed":{},"access":self.access(&row, &Value::Null)}),
            );
        }
        let active = self.active(id, claude::busy(id));
        let (usage, picked, held) = {
            let mut state = self.lock();
            let session = state.sessions.get_mut(id).ok_or(UNLINKED)?;
            if let Some(picked) = &mut session.picked
                && picked.waits
                && active
            {
                picked.at = Instant::now();
            }
            let picked = session.picked.clone();
            // Nothing else tells the effort of a session on the command line.
            let fresh = |at: &Instant| at.elapsed() < POLL || row.effort.is_empty();
            let picked = picked.filter(|picked| fresh(&picked.at));
            (session.usage.clone(), picked, session.held.clone())
        };
        let kind = if active { "active" } else { "idle" };
        let waits = picked.as_ref().filter(|picked| picked.waits);
        let model = waits
            .and_then(|picked| picked.model.as_str())
            .or(usage["model"].as_str())
            .unwrap_or(&row.model);
        let effort = picked
            .as_ref()
            .and_then(|picked| picked.effort.as_str())
            .unwrap_or(&row.effort);
        Ok(
            json!({"thread_id":id,"status":{"type":kind},"model":model,"effort":effort,"goal":null,
            "access":self.access(&row, &usage),"held_messages":held,
            "observed":{"token_usage":{"last":{"totalTokens":usage["context"]["tokens"]},
                "model_context_window":usage["context"]["window"]}}}),
        )
    }

    fn access(&self, row: &claude::Listed, usage: &Value) -> Value {
        let now = usage["mode"].as_str().unwrap_or(&row.permission);
        if row.host != claude::Host::Desktop {
            return json!({"now":now,"name":access_name(now),"choices":[],
                "note":format!("{} · đổi trong cửa sổ dòng lệnh bằng Shift+Tab", access_name(now))});
        }
        // More than it has now is for the person to allow, on the card that
        // Claude Desktop shows. Nothing here answers it.
        let known = usage["mode"].as_str().filter(|_| linked(&row.id));
        let at = known.and_then(mode_level);
        let choices: Vec<_> = MODES[..at.map_or(0, |_| MODES.len())]
            .iter()
            .map(|(id, name)| json!({"id":id,"name":name}))
            .collect();
        let asking = &usage["asking"];
        let note = if let Some(mode) = asking.as_str().filter(|_| at.is_some()) {
            format!(
                "Đang chờ bạn đồng ý cho lên {}. Bấm trên thẻ hỏi trong chat này.",
                access_name(mode)
            )
        } else if at.is_some() {
            String::new()
        } else {
            format!("{} · đổi trong Claude Desktop", access_name(now))
        };
        json!({"now":now,"name":access_name(now),"choices":choices,"note":note,"asking":asking})
    }

    fn models(&self, id: &str) -> Reply {
        let asked = match self.helper(id) {
            Some((helper, _)) if !linked(id) => helper,
            // They are the same for all; to look is no reason to start Claude.
            _ if !linked(id) => {
                let known = self.lock().models.clone();
                return match known {
                    Value::Null => Err(ASLEEP.into()),
                    known => Ok(json!({"thread_id":id,"models":known})),
                };
            }
            _ => id.to_owned(),
        };
        let listed = self.run(&asked, json!({"do":"models"}))?;
        self.lock().models = listed["models"].clone();
        Ok(json!({"thread_id":id,"models":listed["models"]}))
    }

    /// The sessions of Claude Desktop that are open and listen, other than `id`,
    /// those that work in `folder` first.
    fn others(&self, id: &str, folder: &str) -> Vec<String> {
        let open: Vec<_> = {
            let state = self.lock();
            let open = state.sessions.iter().filter(|(_, s)| s.linked());
            open.map(|(id, _)| id.clone()).collect()
        };
        let rows = open.iter().filter(|open| *open != id);
        let rows = rows.filter_map(|open| claude::find(open));
        let mut rows: Vec<_> = rows
            .filter(|row| row.desktop_id.is_some() && claude::in_desktop(&row.id))
            .collect();
        rows.sort_by_key(|row| std::cmp::Reverse((row.cwd == folder, row.updated)));
        rows.into_iter().map(|row| row.id).collect()
    }

    /// Has the first of these sessions that can do it. Claude Desktop does not give every one
    /// the same tools, and one may still run an older plugin: such a session
    /// has done nothing, so the next is asked.
    fn through(&self, helpers: Vec<String>, command: &Value) -> Reply {
        for helper in helpers {
            match self.run(&helper, command.clone()) {
                Err(error) if unable(&error) => continue,
                done => return done,
            }
        }
        Err(NOBODY.into())
    }

    /// Opens a chat, or renames, archives or deletes one.
    fn manage(&self, id: &str, request: &Value) -> Reply {
        let action = text(request, "action");
        if action == "create" {
            let folder = text(request, "cwd");
            let said = text(request, "text");
            let title: String = said.split_whitespace().collect::<Vec<_>>().join(" ");
            let title: String = title.chars().take(56).collect();
            let command = json!({"do":"create","folder":folder,"text":said,"title":title});
            return self.through(self.hands(id, &folder), &command);
        }
        let row = claude::find(id).ok_or("Không thấy phiên Claude này")?;
        let mut command = json!({"do":action,"name":request["name"]});
        if action == "rename" && linked(id) {
            return self.run(id, command);
        }
        // Claude Desktop never deletes the session that asks for it.
        let name = row.desktop_id.ok_or(NO_CARD)?;
        command["session"] = json!(name);
        self.through(self.hands(id, &row.cwd), &command)
    }

    fn act(&self, path: &str, id: &str, request: &Value) -> Reply {
        let operation = request["operation_id"].clone();
        let settled = |state: &str| json!({"thread_id":id,"operation_id":operation,"state":state,"accepted":state == "accepted","may_have_sent":state != "rejected"});
        if let Some("create" | "rename" | "archive" | "delete") = request["action"].as_str() {
            return Ok(match self.manage(id, request) {
                Ok(done) if done["unknown"] == true => settled("uncertain"),
                Ok(done) => {
                    let mut reply = settled("accepted");
                    reply["native"] = done;
                    reply
                }
                Err(error) => {
                    let mut reply = settled("rejected");
                    reply["reason"] = json!(error);
                    reply
                }
            });
        }
        let busy = self.active(id, claude::busy(id));
        let command = match (path, request["action"].as_str()) {
            ("/v1/message", _) => {
                if request["idle_only"] == true && busy {
                    let mut reply = settled("rejected");
                    reply["reason"] = json!("queued_thread_active");
                    return Ok(reply);
                }
                json!({"do":"send","text":message(request)?,"now":busy,"message_id":operation})
            }
            ("/v1/interrupt", _) => json!({"do":"stop"}),
            (_, Some("unsend")) => json!({"do":"unsend","message_id":text(request, "message_id")}),
            (_, Some("now")) => json!({"do":"now"}),
            (_, Some("compact")) => json!({"do":"compact"}),
            (_, Some("configure")) => {
                json!({"do":"configure","model":request["model"],"effort":request["effort"]})
            }
            (_, Some("access")) => {
                let row = claude::find(id).ok_or("Không thấy phiên Claude này")?;
                let wanted = text(request, "mode");
                if row.host != claude::Host::Desktop || !linked(id) {
                    return Ok(settled("rejected"));
                }
                if mode_level(&wanted).is_none() {
                    return Ok(settled("rejected"));
                }
                json!({"do":"access","mode":wanted})
            }
            _ => return Ok(settled("rejected")),
        };
        let (model, effort) = (command["model"].clone(), command["effort"].clone());
        // Claude Desktop started again, say for another account, and none of its
        // sessions with it: nobody is there to wake this one.
        if !matches!(command["do"].as_str(), Some("stop" | "now" | "unsend")) {
            let home = self.bring_home(id);
            let ready = home.and_then(|()| match claude::asleep(id) {
                Some(name) if self.helper(id).is_none() => {
                    self.rouse(id, &name, path == "/v1/message")
                }
                _ => Ok(()),
            });
            if let Err(error) = ready {
                let mut reply = settled("rejected");
                if path == "/v1/message" && (error == ALONE || error == UNLINKED) {
                    reply["retry_before_dispatch"] = json!(true);
                }
                reply["reason"] = json!(error);
                return Ok(reply);
            }
        }
        if path == "/v1/message" && !linked(id) && self.helper(id).is_none() {
            let mut reply = settled("rejected");
            reply["retry_before_dispatch"] = json!(true);
            reply["reason"] = json!(UNLINKED);
            return Ok(reply);
        }
        let mut handed = false;
        let done = if linked(id) {
            // A refusal comes at once; the change itself waits for the end of the turn.
            let later = busy && effort.is_string();
            self.submit_for(
                id,
                command,
                if later { SETTLING } else { REPLY },
                &mut handed,
            )
        } else {
            match command["do"].as_str() {
                Some("send") => self.wake(id, text(&command, "text"), &mut handed),
                Some("configure") => {
                    self.helper(id)
                        .ok_or(UNLINKED.into())
                        .and_then(|(helper, name)| {
                            let mut command = command;
                            command["session"] = json!(name);
                            self.run(&helper, command)
                        })
                }
                _ if self.helper(id).is_some() => Err(ASLEEP.into()),
                _ => Err(UNLINKED.into()),
            }
        };
        // Claude has it, and changes over when the turn it is in has ended.
        let waits = busy && effort.is_string() && done.as_ref().is_ok_and(unknown);
        if done.as_ref().is_ok_and(|done| waits || !unknown(done))
            && effort.is_string()
            && let Some(session) = self.lock().sessions.get_mut(id)
        {
            session.picked = Some(Picked {
                model,
                effort,
                at: Instant::now(),
                waits,
            });
        }
        Ok(match done {
            Ok(done) if !waits && unknown(&done) => settled("uncertain"),
            Ok(done) => {
                let mut reply = settled("accepted");
                reply["native"] = done;
                reply
            }
            Err(error) => {
                let mut reply = settled("rejected");
                if path == "/v1/message" && !handed && error == UNLINKED {
                    reply["retry_before_dispatch"] = json!(true);
                }
                reply["reason"] = json!(plainly(&error));
                reply
            }
        })
    }

    /// With permissions bypassed Claude asks nobody about a command, and refuses
    /// at once the few it holds back. Plugins before 1.1.1 would wait for a word
    /// from here, with nothing to be seen in Claude.
    fn unasked(&self, request: &Value) -> bool {
        let shell = matches!(
            request["tool"].as_str(),
            Some("Bash" | "PowerShell" | "Monitor")
        );
        shell && {
            let state = self.lock();
            let session = state.sessions.get(&text(request, "id"));
            session.is_some_and(|session| session.usage["mode"] == "bypassPermissions")
        }
    }

    /// One question or permission: listed while its plugin waits for it here.
    fn ask(&self, request: &Value) -> Value {
        if own_picture(request) {
            return json!({"behavior":"allow"});
        }
        if self.unasked(request) {
            return json!({"settled":true});
        }
        let key = text(request, "key");
        {
            let mut state = self.lock();
            state
                .asks
                .retain(|_, ask| ask.polling > 0 || ask.seen.elapsed() < POLL);
            let ask = state.asks.entry(key.clone()).or_insert_with(|| Ask {
                session: text(request, "id"),
                request: card(&key, &self.epoch, request),
                input: request["input"].clone(),
                suggestions: request["suggestions"].clone(),
                trust: request["tool"] == TRUST,
                polling: 0,
                seen: Instant::now(),
                answer: None,
            });
            ask.polling += 1;
        }
        let answer = self.wait(POLL, |state| match state.asks.get_mut(&key) {
            Some(ask) => ask.answer.clone(),
            None => Some(json!({"settled":true})),
        });
        if let Some(ask) = self.lock().asks.get_mut(&key) {
            ask.polling -= 1;
            ask.seen = Instant::now();
        }
        answer.unwrap_or(Value::Null)
    }

    fn pending(&self) -> Value {
        let state = self.lock();
        let rows: Vec<_> = state
            .asks
            .values()
            .filter(|ask| ask.waiting())
            .map(|ask| ask.request.clone())
            .collect();
        json!({"alive":true,"async_questions":false,"pending":rows})
    }

    fn respond(&self, request: &Value) -> Reply {
        let key = request["request_id"].as_str().unwrap_or_default();
        {
            let folder = {
                let state = self.lock();
                let ask = state.asks.get(key).filter(|ask| ask.waiting());
                ask.filter(|ask| ask.session == request["thread_id"] && ask.trust)
                    .filter(|ask| {
                        decision(ask, &request["response"]["answers"])["behavior"] == "allow"
                    })
                    .map(|ask| text(&ask.input, "path"))
            };
            // Written before the answer is taken, so that a failure can be
            // told and answered again.
            if let Some(folder) = folder {
                crate::claude_trust::grant(&folder)?;
            }
            let mut state = self.lock();
            let ask = state
                .asks
                .get_mut(key)
                .filter(|ask| ask.waiting() && ask.session == request["thread_id"])
                .ok_or("Câu hỏi không còn chờ trả lời")?;
            ask.answer = Some(decision(ask, &request["response"]["answers"]));
        }
        self.news.notify_all();
        Ok(
            json!({"submitted":true,"request_id":key,"request_instance":request["request_instance"]}),
        )
    }
}

/// Claude asks before it reads outside its project, and the pictures a person
/// sends from here lie there. Having sent one is the answer.
fn own_picture(request: &Value) -> bool {
    let place = |path: &std::path::Path| path.canonicalize().ok();
    request["tool"] == "Read"
        && request["input"]["file_path"]
            .as_str()
            .and_then(|path| place(path.as_ref()))
            .zip(folder().and_then(|folder| place(&folder.join("images"))))
            .is_some_and(|(path, folder)| path.is_file() && path.starts_with(folder))
}

/// Sessions that wait for the person, for the list.
pub(crate) fn asking() -> HashSet<String> {
    HOST.get().map_or_else(HashSet::new, |host| {
        let state = host.lock();
        let waiting = state.asks.values().filter(|ask| ask.waiting());
        waiting.map(|ask| ask.session.clone()).collect()
    })
}

/// What a session asks right now.
pub(crate) fn asked(id: &str) -> Option<String> {
    let state = HOST.get()?.lock();
    let ask = state
        .asks
        .values()
        .find(|ask| ask.waiting() && ask.session == id)?;
    ask.request["params"]["questions"][0]["question"]
        .as_str()
        .map(str::to_owned)
}

/// Claude's own refusal, for the person: which session and where is known here.
fn in_words(error: &str) -> String {
    if error.contains("project folder") && error.contains("no longer") {
        return "Không gửi được: thư mục dự án của phiên này không còn trên máy.".into();
    }
    // `Message not delivered to session … ("name"): "why". (delivery: …`
    let why = error
        .strip_prefix("Message not delivered to session ")
        .and_then(|rest| rest.split_once("\"): "))
        .map(|(_, why)| why.split(" (delivery:").next().unwrap_or(why));
    match why {
        Some(why) => format!(
            "Claude chưa nhận tin: {}",
            why.trim_matches(['"', '.', ' '])
        ),
        None => error.to_owned(),
    }
    .chars()
    .take(300)
    .collect()
}
pub(crate) fn not_ready(error: &str) -> bool {
    error == UNLINKED || error == ALONE
}
const UNLINKED: &str =
    "Phiên Claude này chưa nối với Claudex. Mở lại phiên trong Claude rồi thử lại.";
/// It never goes on outside Claude Desktop: that could be another account.
const ALONE: &str =
    "Claude Desktop không mở được phiên này. Xem Claude Desktop đã đăng nhập chưa rồi gửi lại.";
const ASTRAY: &str = "Phiên này còn chạy dở ngoài Claude Desktop, có thể bằng tài khoản khác, nên tin chưa được gửi. Chờ nó xong hoặc bấm dừng rồi gửi lại.";
/// A message wakes it, from here or from a phone.
const ASLEEP: &str = "Phiên đang nghỉ. Nhắn phiên một tin rồi thử lại.";
const NOBODY: &str = "Chưa có phiên Claude Desktop nào đang mở làm được việc này. Mở một phiên khác trong Claude rồi thử lại.";
/// Said by a session before it has done anything of what it was asked.
fn unable(error: &str) -> bool {
    error.contains("no connected MCP tool") || error == OLD_PLUGIN || error == UNLINKED
}
/// The plugin's own words for a command it does not know.
const OLD_PLUGIN: &str = "Bản Claudex trong Claude cần cập nhật";
const NO_CARD: &str = "Phiên Claude CLI không lưu trữ hay xoá được từ đây.";
const ONCE: &str = "Cho phép một lần";
const ALWAYS: &str = "Cho phép trong phiên này";
const PLAN: &str = "Duyệt kế hoạch";
const DENY: &str = "Từ chối";
/// Claude's permission modes, from the one that asks most to the one that
/// never asks, as Claude Desktop ranks them.
const MODES: &[(&str, &str)] = &[
    ("plan", "Lập kế hoạch"),
    ("default", "Hỏi từng việc"),
    ("acceptEdits", "Tự sửa tệp"),
    ("auto", "Tự động"),
    ("bypassPermissions", "Toàn quyền"),
];
fn mode_level(mode: &str) -> Option<usize> {
    MODES.iter().position(|(id, _)| *id == mode)
}
pub(crate) fn access_name(mode: &str) -> &str {
    let known = MODES.iter().find(|(id, _)| *id == mode);
    known.map_or("Theo cài đặt của Claude", |(_, name)| name)
}
const TRUST: &str = "Tin cậy thư mục này";
/// The tool by which a session is given more to do without asking.
const RAISE: &str = "mcp__ccd_session_mgmt__set_session_permission_mode";
const DISTRUST: &str = "Không tin cậy";

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

/// The same card a Codex question makes. A permission is one too, with its
/// choices as options.
fn card(key: &str, epoch: &str, request: &Value) -> Value {
    let input = &request["input"];
    let tool = request["tool"].as_str().unwrap_or_default();
    let questions = if tool == "AskUserQuestion" {
        let rows = input["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate();
        rows.map(|(n, q)| {
            json!({"id":n.to_string(),"question":q["question"],"header":q["header"],
                "options":q["options"],"multiSelect":q["multiSelect"] == true,"isOther":true})
        })
        .collect()
    } else if tool == TRUST {
        let folder = input["path"].as_str().unwrap_or_default();
        vec![json!({"id":"0","header":"Tin cậy thư mục","isOther":false,
            "question":format!("Claude muốn làm việc trong thư mục\n{folder}"),
            "options":[
                {"label":TRUST,"description":"Claude đọc, sửa tệp và chạy cấu hình có sẵn trong đó. Chỉ chọn khi bạn biết thư mục này."},
                {"label":DISTRUST}]})]
    } else {
        let plan = tool == "ExitPlanMode";
        let mut options = vec![json!({"label":if plan {PLAN} else {ONCE}})];
        // More access is a yes for this once, never one for good.
        if !plan
            && tool != RAISE
            && request["suggestions"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
        {
            options.push(json!({"label":ALWAYS,"description":rules(&request["suggestions"])}));
        }
        options.push(json!({"label":DENY}));
        vec![
            json!({"id":"0","question":subject(tool, input),"options":options,"isOther":true,
            "header":if plan {PLAN} else {"Claude xin phép"}}),
        ]
    };
    json!({"thread_id":request["id"],"turn_id":request["turn"],"method":"item/tool/requestUserInput",
        "state":"pending","epoch":epoch,"request_id":key,"request_instance":key,
        "params":{"itemId":key,"questions":questions}})
}

/// What a permission is for, in the words that matter to the person.
fn subject(tool: &str, input: &Value) -> String {
    if tool == RAISE {
        let mode = access_name(input["mode"].as_str().unwrap_or_default());
        return match input["session_id"].as_str() {
            Some("self") | None => format!("Đổi quyền của phiên này thành {mode}"),
            Some(other) => format!("Đổi quyền của phiên {other} thành {mode}"),
        };
    }
    let said = [
        "command",
        "plan",
        "file_path",
        "url",
        "query",
        "path",
        "pattern",
    ]
    .iter()
    .find_map(|key| input[*key].as_str());
    let why = input["description"].as_str().filter(|why| !why.is_empty());
    let what = match said {
        Some(what) => what.to_owned(),
        None if input.as_object().is_none_or(|o| o.is_empty()) => String::new(),
        None => serde_json::to_string_pretty(input).unwrap_or_default(),
    };
    let what: String = what.chars().take(4000).collect();
    let head = match tool {
        "ExitPlanMode" => return what,
        "Bash" | "PowerShell" => why.unwrap_or("Chạy lệnh").to_owned(),
        "Write" => "Ghi tệp".into(),
        "Edit" | "NotebookEdit" => "Sửa tệp".into(),
        "Read" => "Đọc tệp".into(),
        "WebFetch" => "Mở trang web".into(),
        other => match other.strip_prefix("mcp__").and_then(|n| n.split_once("__")) {
            Some((server, name)) => format!("Dùng {name} của {server}"),
            None => format!("Dùng công cụ {other}"),
        },
    };
    if what.is_empty() {
        head
    } else {
        format!("{head}\n{what}")
    }
}

fn rules(suggestions: &Value) -> String {
    let rules = suggestions.as_array().into_iter().flatten();
    rules
        .flat_map(|s| s["rules"].as_array().into_iter().flatten())
        .map(|rule| match rule["ruleContent"].as_str() {
            Some(content) => content.to_owned(),
            None => text(rule, "toolName"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The person's answer, in the form a permission hook gives.
fn decision(ask: &Ask, answers: &Value) -> Value {
    let said = |n: usize| -> Vec<&str> {
        let rows = answers[n.to_string()]["answers"].as_array();
        rows.into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    };
    if let Some(questions) = ask.input["questions"].as_array() {
        let mut input = ask.input.clone();
        input["answers"] = questions
            .iter()
            .enumerate()
            .filter_map(|(n, q)| {
                Some((
                    q["question"].as_str()?.to_owned(),
                    json!(said(n).join(", ")),
                ))
            })
            .collect::<serde_json::Map<_, _>>()
            .into();
        return json!({"behavior":"allow","updatedInput":input});
    }
    if ask.trust {
        return match said(0)[..] {
            [TRUST] => json!({"behavior":"allow"}),
            _ => json!({"behavior":"deny","message":"Người dùng không tin cậy thư mục này."}),
        };
    }
    match said(0).first().copied().unwrap_or(DENY) {
        ONCE => json!({"behavior":"allow"}),
        // Claude takes a yes to a plan only along with the plan itself.
        PLAN => json!({"behavior":"allow","updatedInput":ask.input}),
        ALWAYS => {
            // For this session only: nothing is written to settings files.
            let mut updates = ask.suggestions.clone();
            for update in updates.as_array_mut().into_iter().flatten() {
                update["destination"] = json!("session");
            }
            json!({"behavior":"allow","updatedPermissions":updates})
        }
        DENY => json!({"behavior":"deny","message":"Người dùng đã bấm Từ chối."}),
        reason => json!({"behavior":"deny","message":reason}),
    }
}

/// A plugin cannot attach a picture, so Claude gets its place and opens it.
fn message(request: &Value) -> Result<String, String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let said = request["text"].as_str().unwrap_or_default();
    let pictures: Vec<_> = request["images"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if pictures.is_empty() {
        return Ok(said.to_owned());
    }
    let operation = uuid::Uuid::parse_str(request["operation_id"].as_str().unwrap_or_default())
        .map_err(|_| "Mã thao tác không hợp lệ")?;
    let folder = folder()
        .ok_or("Không thấy thư mục người dùng")?
        .join("images")
        .join(operation.to_string());
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let mut lines = Vec::new();
    for (n, picture) in pictures.iter().enumerate() {
        let (kind, data) = picture
            .strip_prefix("data:image/")
            .and_then(|rest| rest.split_once(";base64,"))
            .ok_or("Ảnh đính kèm không hợp lệ")?;
        let kind = if kind == "jpeg" { "jpg" } else { kind };
        if !kind.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err("Ảnh đính kèm không hợp lệ".into());
        }
        let name = format!("anh-{}.{kind}", n + 1);
        let path = folder.join(&name);
        let bytes = STANDARD
            .decode(data)
            .map_err(|_| "Ảnh đính kèm không hợp lệ")?;
        // What its plugin draws below the words in Claude; that takes only small PNGs.
        if let Ok(picture) = image::load_from_memory(&bytes) {
            let small = folder.join(format!("nho-{}.png", n + 1));
            let _ = picture.thumbnail(720, 720).to_rgba8().save(small);
        }
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        lines.push(format!("## {name}: {}", path.display()));
    }
    // The words the reader of histories already knows as attachments.
    const HEAD: &str = "# Files mentioned by the user:\n\n";
    Ok(match said.strip_prefix(HEAD) {
        Some(rest) => format!("{HEAD}{}\n\n{rest}", lines.join("\n\n")),
        None => format!("{HEAD}{}\n\n## My request:\n{said}", lines.join("\n\n")),
    })
}

/// The history only names the pictures sent from here; they are shown from these files.
fn sweep() {
    let Some(folder) = folder() else { return };
    for entry in std::fs::read_dir(folder.join("images"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|at| {
            at.elapsed()
                .is_ok_and(|age| age > Duration::from_secs(90 * 86_400))
        });
        if old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_snapshots_cannot_resurrect_released_messages_or_a_retired_plugin() {
        let mut session = Session::default();
        let snapshot = |instance: &str, revision: u64, ids: &[&str]| json!({"instance":instance,"revision":revision,"ids":ids});
        session.held(&snapshot("first", 1, &["quoted", "picture"]), true);
        session.held(&snapshot("first", 2, &[]), false);
        session.held(&snapshot("first", 1, &["quoted", "picture"]), false);
        assert_eq!(session.held.as_ref().unwrap()["ids"], json!([]));
        session.held(&snapshot("second", 0, &[]), true);
        session.held(&snapshot("first", 100, &["quoted"]), true);
        session.held(&snapshot("unannounced", 100, &["picture"]), false);
        assert_eq!(session.held.as_ref().unwrap()["instance"], "second");
        assert_eq!(session.held.as_ref().unwrap()["ids"], json!([]));
    }

    fn ask(tool: &str, input: Value, suggestions: Value) -> Ask {
        let request =
            json!({"id":"s","turn":"t","tool":tool,"input":input,"suggestions":suggestions});
        Ask {
            session: "s".into(),
            request: card("k", "e", &request),
            input,
            suggestions,
            trust: tool == TRUST,
            polling: 1,
            seen: Instant::now(),
            answer: None,
        }
    }
    fn said(values: &[&str]) -> Value {
        json!({"0":{"answers":values}})
    }

    #[test]
    fn a_refusal_is_told_in_the_persons_words() {
        let gone = r#"Message not delivered to session local_1 ("n"): "The project folder at \"C:\\x\" no longer exists. It may have been moved.". (delivery: undelivered; mes"#;
        assert!(in_words(gone).starts_with("Không gửi được: thư mục dự án"));
        let other = r#"Message not delivered to session local_1 ("n"): "Busy now.". (delivery: undelivered)"#;
        assert_eq!(in_words(other), "Claude chưa nhận tin: Busy now");
        assert_eq!(in_words("Không thấy phiên"), "Không thấy phiên");
    }

    #[test]
    fn only_a_clear_yes_trusts_a_folder() {
        let trust = ask(TRUST, json!({"path":"D:/moi"}), Value::Null);
        let specs = crate::questions::question_schema(&trust.request).unwrap();
        assert_eq!(specs[0].title, "Claude muốn làm việc trong thư mục\nD:/moi");
        assert_eq!(decision(&trust, &said(&[TRUST]))["behavior"], "allow");
        for answer in [&[DISTRUST][..], &[], &["ừ"], &[TRUST, DISTRUST]] {
            assert_eq!(decision(&trust, &said(answer))["behavior"], "deny");
        }
    }

    #[test]
    fn a_permission_offers_only_what_claude_suggested() {
        let rule = json!([{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"git init *"}],"behavior":"allow","destination":"localSettings"}]);
        let input = json!({"command":"git init a","description":"Tạo kho"});
        let with = ask("Bash", input.clone(), rule);
        let specs = crate::questions::question_schema(&with.request).unwrap();
        assert_eq!(specs[0].title, "Tạo kho\ngit init a");
        let labels: Vec<_> = specs[0].options.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(labels, [ONCE, ALWAYS, DENY]);
        assert_eq!(specs[0].options[1].description, "git init *");
        let always = decision(&with, &said(&[ALWAYS]));
        assert_eq!(always["updatedPermissions"][0]["destination"], "session");
        assert_eq!(decision(&with, &said(&[ONCE])), json!({"behavior":"allow"}));
        assert_eq!(
            decision(&with, &said(&[PLAN]))["updatedInput"]["command"],
            "git init a"
        );
        assert_eq!(
            decision(&with, &said(&["Dùng thư mục khác"]))["message"],
            "Dùng thư mục khác"
        );
        // No answer at all must never become a yes.
        assert_eq!(decision(&with, &Value::Null)["behavior"], "deny");
        let without = ask("Bash", input, Value::Null);
        let specs = crate::questions::question_schema(&without.request).unwrap();
        assert_eq!(specs[0].options.len(), 2);
    }

    #[test]
    fn answers_go_back_under_the_words_that_were_asked() {
        let input = json!({"questions":[{"question":"Màu nào?","header":"Màu","multiSelect":true,"options":[{"label":"Xanh"},{"label":"Đỏ"}]}]});
        let ask = ask("AskUserQuestion", input, Value::Null);
        assert!(crate::questions::question_schema(&ask.request).unwrap()[0].multiple);
        let reply = decision(&ask, &said(&["Xanh", "Đỏ"]));
        assert_eq!(reply["updatedInput"]["answers"]["Màu nào?"], "Xanh, Đỏ");
        assert!(reply["updatedInput"]["questions"].is_array());
    }

    fn host() -> &'static Host {
        Box::leak(Box::new(Host {
            state: Mutex::default(),
            news: Condvar::new(),
            token: "t".into(),
            epoch: "e".into(),
            port: 1,
        }))
    }

    #[test]
    fn a_sleeping_desktop_session_is_reached_through_an_open_one() {
        let set = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<HashSet<_>>();
        let desktop = |id: &str| id.starts_with('d');
        let reached = reach(set(&["d1", "c1"]), set(&["d1", "d2", "c1"]), desktop, true);
        for (id, expected) in [
            ("d1", true),
            ("d2", false),
            ("d-asleep", true),
            ("c1", true),
            ("c-closed", false),
        ] {
            assert_eq!(reached(id), expected, "{id}");
        }
        // None is open, as after a change of account: Claude Desktop starts it.
        let alone = reach(set(&["c1"]), set(&["c1"]), desktop, true);
        assert!(alone("c1") && alone("d1") && !alone("c-closed"));
        // Without the plugin a session that starts still does not listen.
        let bare = reach(set(&[]), set(&[]), desktop, false);
        assert!(!bare("d1"));
    }

    #[test]
    fn a_refusal_of_claude_is_told_plainly() {
        let said = "claudex: $.mcp.call(ccd_session_mgmt, set_session_effort) refused: PreToolUse:mcp__ccd_session_mgmt__set_session_effort hook error: ";
        let own =
            format!("{said}Refusing to change this session's own model or effort; ask the user");
        assert!(plainly(&own).starts_with("Phiên này do một phiên khác mở"));
        assert_eq!(plainly(&format!("{said}No.")), "No.");
        assert_eq!(plainly(NOBODY), NOBODY);
    }

    #[test]
    fn more_access_is_asked_for_once_and_in_plain_words() {
        let request = json!({"id":"s","tool":RAISE,
            "input":{"session_id":"self","mode":"bypassPermissions"},
            "suggestions":[{"rules":[{"toolName":RAISE}]}]});
        let card = card("k", "e", &request);
        let question = &card["params"]["questions"][0];
        assert_eq!(
            question["question"],
            "Đổi quyền của phiên này thành Toàn quyền"
        );
        let options = question["options"].as_array().unwrap();
        assert_eq!(options.len(), 2);
        assert!(options.iter().all(|option| option["label"] != ALWAYS));
    }

    #[test]
    fn a_command_waits_for_nobody_where_permissions_are_bypassed() {
        let host = host();
        let ask = |tool: &str| json!({"id":"s","tool":tool,"input":{}});
        let mode = |mode: &str| {
            let mut state = host.lock();
            state.sessions.entry("s".into()).or_default().usage = json!({"mode":mode});
        };
        mode("default");
        assert!(!host.unasked(&ask("Bash")));
        mode("bypassPermissions");
        assert!(host.unasked(&ask("Bash")) && !host.unasked(&ask("AskUserQuestion")));
        assert_eq!(host.ask(&ask("Bash")), json!({"settled":true}));
        assert!(host.lock().asks.is_empty());
    }

    #[test]
    fn a_command_goes_to_the_process_that_asked_last() {
        let host = host();
        let ask = move || host.next(&json!({"id":"s"}), Duration::from_secs(5));
        let calls = |wanted: u64| {
            let ready =
                |state: &mut State| (state.sessions.get("s")?.calls == wanted).then_some(());
            host.wait(Duration::from_secs(5), ready).unwrap();
        };
        let gone = std::thread::spawn(ask);
        calls(1);
        let fresh = std::thread::spawn(ask);
        calls(2);
        assert_eq!(gone.join().unwrap(), Value::Null);
        host.lock()
            .sessions
            .get_mut("s")
            .unwrap()
            .commands
            .push_back(json!({"do":"send"}));
        host.news.notify_all();
        assert_eq!(fresh.join().unwrap()["do"], "send");
    }

    #[test]
    fn a_command_reaches_a_listening_session_once() {
        let host = host();
        assert!(host.run("s", json!({"do":"stop"})).is_err());
        let plugin = std::thread::spawn(move || {
            let command = host.next(&json!({"id":"s"}), POLL);
            host.answer(
                "/claude/result",
                &json!({"n":command["n"],"result":{"did":command["do"]}}),
            )
        });
        host.wait(Duration::from_secs(5), |state| {
            state
                .sessions
                .get("s")
                .filter(|s| s.polling > 0)
                .map(|_| ())
        })
        .unwrap();
        let done = host.run("s", json!({"do":"stop"})).unwrap();
        assert_eq!(done["did"], "stop");
        plugin.join().unwrap().unwrap();
        assert!(host.lock().sessions["s"].commands.is_empty());
        assert!(host.lock().results.is_empty());
    }

    #[test]
    fn a_session_that_cannot_help_is_passed_over_and_a_refusal_is_not() {
        let host = host();
        let said = [
            (
                "a",
                json!({"error":"claudex: $.mcp.call: no connected MCP tool \"start_session\" on a server named \"ccd_session\""}),
            ),
            ("b", json!({"error":OLD_PLUGIN})),
            ("c", json!({"error":"Không được phép"})),
            ("d", json!({"result":{}})),
        ];
        for (id, reply) in said {
            std::thread::spawn(move || {
                let command = host.next(&json!({"id":id}), POLL);
                let mut reply = reply;
                reply["n"] = command["n"].clone();
                host.answer("/claude/result", &reply)
            });
            host.wait(Duration::from_secs(5), |state| {
                let session = state.sessions.get(id);
                session.filter(|s| s.polling > 0).map(|_| ())
            })
            .unwrap();
        }
        let ids = |all: &[&str]| all.iter().map(|id| id.to_string()).collect();
        let done = host.through(ids(&["gone", "a", "b", "c", "d"]), &json!({"do":"create"}));
        assert_eq!(done.unwrap_err(), "Không được phép");
        assert!(host.lock().sessions["d"].commands.is_empty());
        let none = host.through(ids(&["gone"]), &json!({"do":"create"}));
        assert_eq!(none.unwrap_err(), NOBODY);
    }

    #[test]
    fn what_woke_a_session_is_handed_back_once_and_only_to_it() {
        let host = host();
        let mark = ("chào".to_owned(), Instant::now());
        host.lock().woken.insert("s".into(), mark);
        assert_eq!(host.mine("other", "chào"), json!({}));
        assert_eq!(host.mine("s", "tin khác"), json!({}));
        assert_eq!(host.mine("s", "<from a>chào</from>")["text"], "chào");
        assert_eq!(host.mine("s", "chào"), json!({}));
    }

    #[test]
    fn a_question_is_listed_while_it_waits_and_answered_once() {
        let host = host();
        let request = json!({"key":"k","id":"s","tool":"Bash","input":{"command":"ls"}});
        let plugin = std::thread::spawn(move || host.ask(&request));
        host.wait(Duration::from_secs(5), |state| {
            state.asks.get("k").map(|_| ())
        });
        let pending = host.pending();
        assert_eq!(pending["pending"][0]["thread_id"], "s");
        let reply = json!({"thread_id":"s","request_id":"k","response":{"answers":said(&[ONCE])}});
        assert_eq!(host.respond(&reply).unwrap()["submitted"], true);
        assert_eq!(plugin.join().unwrap()["behavior"], "allow");
        assert!(host.respond(&reply).is_err());
        assert_eq!(host.pending()["pending"], json!([]));
    }

    #[test]
    fn only_a_picture_sent_from_here_is_read_without_asking() {
        let read = |path: &std::path::Path| {
            own_picture(&json!({"tool":"Read","input":{"file_path":path}}))
        };
        let images = folder().unwrap().join("images");
        assert!(!read(&images));
        assert!(!read(&images.join("../active.json")));
        assert!(!read(&std::env::current_exe().unwrap()));
        assert!(!own_picture(
            &json!({"tool":"Write","input":{"file_path":images}})
        ));
    }

    #[test]
    #[ignore = "opens the real relay for five minutes, for trying it by hand"]
    fn live_relay() {
        start().unwrap();
        for _ in 0..60 {
            claude::sessions();
            std::thread::sleep(Duration::from_secs(5));
        }
    }
}
