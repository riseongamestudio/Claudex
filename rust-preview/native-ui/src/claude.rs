//! Claude Code sessions, from Claude Desktop and from the command line. Both
//! keep their history in the same files; each record is turned into the ones
//! Codex would have written, so one reader shows either kind of session.
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Where a session lives. It stays there: neither kind is turned into the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Host {
    Desktop,
    Cli,
}

impl Host {
    pub(crate) fn kind(self) -> &'static str {
        match self {
            Host::Desktop => "Claude",
            Host::Cli => "Claude CLI",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Listed {
    /// Stays the same for as long as the session exists. See [`identity`].
    pub id: String,
    /// What Claude Desktop calls it, for commands and links.
    pub desktop_id: Option<String>,
    pub title: String,
    pub cwd: String,
    pub path: PathBuf,
    pub updated: i64,
    /// When Claude Desktop last turned to it, in milliseconds.
    pub shown: i64,
    pub host: Host,
    pub archived: bool,
    pub model: String,
    pub effort: String,
    pub permission: String,
    /// When the turn in progress last said or did something, in milliseconds.
    pub since: Option<i64>,
    /// The turn stands still until someone answers.
    pub waiting: bool,
}

#[derive(Clone)]
struct Live {
    /// Names the history it writes now.
    history: String,
    busy: bool,
    waiting: bool,
    since: i64,
    /// When its process started.
    began: i64,
    desktop: bool,
    cli: bool,
    /// Claude Code keeps it going by itself, with no window.
    background: bool,
    name: String,
    cwd: String,
    /// Where another session writes to it: its own pipe, as long as it runs.
    pipe: String,
}

/// Which session was meant by an address one Claude session gave for another.
/// A pipe ends with its process, but the message stays in the history, so what
/// each stood for is written down while it is there.
struct Addresses {
    known: std::collections::BTreeMap<String, String>,
    file: Option<PathBuf>,
}
impl Addresses {
    fn open(file: Option<PathBuf>) -> Self {
        let known = file.as_deref().and_then(|file| std::fs::read(file).ok());
        let known = known.and_then(|raw| serde_json::from_slice(&raw).ok());
        Self {
            known: known.unwrap_or_default(),
            file,
        }
    }
    fn note<'a>(&mut self, rows: impl Iterator<Item = &'a Live>) {
        let mut new = false;
        for live in rows.filter(|live| super::uuid(&live.history)) {
            for address in [&live.pipe, &live.name] {
                if !address.is_empty() && self.known.get(address) != Some(&live.history) {
                    self.known.insert(address.clone(), live.history.clone());
                    new = true;
                }
            }
        }
        if let Some(file) = self.file.as_deref().filter(|_| new) {
            let _ = file.parent().map(std::fs::create_dir_all);
            let _ = serde_json::to_vec(&self.known).map(|raw| std::fs::write(file, raw));
        }
    }
    fn find(&self, to: &str) -> Option<String> {
        let to = to.strip_prefix("uds:").unwrap_or(to).trim();
        if super::uuid(to) {
            return Some(to.to_owned());
        }
        // `name [ref]`, where the name alone is not enough.
        let plain = to.strip_suffix(']').and_then(|to| to.rsplit_once(" ["));
        let plain = plain.map_or(to, |(name, _)| name);
        self.known
            .get(to)
            .or_else(|| self.known.get(plain))
            .cloned()
    }
}
static ADDRESSES: std::sync::LazyLock<std::sync::Mutex<Addresses>> =
    std::sync::LazyLock::new(|| {
        let home = std::env::home_dir().filter(|_| !cfg!(test));
        std::sync::Mutex::new(Addresses::open(
            home.map(|home| home.join(".claudex/claude-addresses.json")),
        ))
    });
fn addressed(to: &str) -> Option<String> {
    let known = ADDRESSES.lock().unwrap_or_else(|e| e.into_inner());
    known.find(to)
}

/// What a session is known by here. Clearing the context gives a session of
/// Claude Desktop's another history, but never another name.
fn identity(desktop: &str, history: &str) -> String {
    let name = desktop.strip_prefix("local_");
    let name = name.filter(|name| super::uuid(name));
    name.unwrap_or(history).to_owned()
}
/// The same for the process that writes this history, once Claude has said so.
pub(crate) fn owner(history: &str) -> Option<String> {
    let mut live = live(&std::env::home_dir()?.join(".claude"), &alive);
    adopt(&mut live, &carded());
    let mut rows = live.into_iter();
    Some(rows.find(|(_, live)| live.history == history)?.0)
}

/// What the conversation of an agent is known by here: the name of its file,
/// in the shape of a session's. No session has one that begins as these do.
pub(crate) fn worker_name(file: &str) -> Option<String> {
    let name = file.strip_prefix("agent-")?;
    let plain = |b: u8| b.is_ascii_digit() || matches!(b, b'a'..=b'f');
    if name.is_empty() || name.len() > 20 || name.starts_with('0') || !name.bytes().all(plain) {
        return None;
    }
    let all = format!("{name:0>32}");
    let parts = [
        &all[..8],
        &all[8..12],
        &all[12..16],
        &all[16..20],
        &all[20..],
    ];
    Some(parts.join("-"))
}
fn worker_file(id: &str) -> Option<String> {
    let rest = id.strip_prefix(WORKER).filter(|_| super::uuid(id))?;
    let name = rest.replace('-', "");
    Some(format!("agent-{}", name.trim_start_matches('0')))
}
const WORKER: &str = "00000000-0000-";
/// Whether a history is an agent's.
pub(crate) fn of_worker(path: &Path) -> bool {
    let name = path.file_stem().and_then(|name| name.to_str());
    name.is_some_and(|name| name.starts_with("agent-"))
}
/// Where the agents of a session keep what they say, given its folder: those of
/// a workflow have one of their own each.
pub(crate) fn agent_folders(session: &Path) -> Vec<PathBuf> {
    let all = session.join("subagents");
    let mut folders: Vec<_> = entries(&all.join("workflows")).collect();
    folders.push(all);
    folders
}
/// An agent as a session. There are thousands, so none is in the list; one is
/// looked for when it is opened, and then stays where it was found.
fn worker(root: &Path, id: &str) -> Option<Listed> {
    static FOUND: std::sync::LazyLock<std::sync::Mutex<HashMap<String, PathBuf>>> =
        std::sync::LazyLock::new(Default::default);
    let file = worker_file(id)?;
    let known = || FOUND.lock().unwrap_or_else(|e| e.into_inner());
    let had = known().get(id).cloned().filter(|path| path.is_file());
    let path = had.or_else(|| {
        let sessions = entries(&root.join("projects")).flat_map(|project| entries(&project));
        let folders = sessions.flat_map(|at| agent_folders(&at));
        let mut files = folders.map(|at| at.join(format!("{file}.jsonl")));
        files.find(|path| path.is_file())
    })?;
    known().insert(id.to_owned(), path.clone());
    let about = read(&path.with_extension("meta.json")).unwrap_or_default();
    Some(Listed {
        id: id.to_owned(),
        desktop_id: None,
        title: text(&about, "description").into(),
        cwd: String::new(),
        updated: heard(&path, 0),
        path,
        shown: 0,
        host: Host::Desktop,
        archived: false,
        model: text(&about, "model").into(),
        effort: text(&about, "effort").into(),
        permission: String::new(),
        since: None,
        waiting: false,
    })
}

/// Where Claude Desktop keeps its session cards on this machine.
fn desktop_dirs() -> Vec<PathBuf> {
    const CARDS: &str = "claude-code-sessions";
    let mut dirs = Vec::new();
    if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            dirs.extend(entries(&local.join("Claude-Data")).map(|p| p.join(CARDS)));
        }
        if let Some(roaming) = std::env::var_os("APPDATA").map(PathBuf::from) {
            dirs.push(roaming.join("Claude").join(CARDS));
        }
    } else if let Some(home) = std::env::home_dir() {
        dirs.push(home.join("Library/Application Support/Claude").join(CARDS));
    }
    dirs.retain(|dir| dir.is_dir());
    dirs
}

/// Whether a process still runs, and is Claude's as far as can be told.
#[cfg(windows)]
fn alive(pid: i64) -> bool {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    let Ok(pid) = u32::try_from(pid) else {
        return false;
    };
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut name = [0u16; 1024];
        let mut len = name.len() as u32;
        let known = QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut len) != 0;
        CloseHandle(process);
        let name = String::from_utf16_lossy(&name[..len as usize]).to_lowercase();
        known && (name.contains("claude") || name.ends_with("node.exe"))
    }
}
#[cfg(unix)]
fn alive(pid: i64) -> bool {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    // Signal 0 only asks; it is never delivered.
    i32::try_from(pid).is_ok_and(|pid| pid > 0 && unsafe { kill(pid, 0) } == 0)
}

static LAST: std::sync::Mutex<Option<HashMap<String, Listed>>> = std::sync::Mutex::new(None);

#[cfg(not(target_os = "android"))]
pub(crate) fn first_titles() -> Vec<crate::Session> {
    let mut seen = HashSet::new();
    desktop_cards(&desktop_dirs())
        .into_iter()
        .filter_map(|card| {
            let id = identity(text(&card, "sessionId"), text(&card, "cliSessionId"));
            let title = text(&card, "title").trim();
            if !super::uuid(&id)
                || !seen.insert(id.clone())
                || card["isArchived"] == true
                || title.is_empty()
            {
                return None;
            }
            Some(crate::Session {
                id: id.into(),
                title: title
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .into(),
                kind: "Claude".into(),
                updated_epoch: (card["lastActivityAt"].as_i64().unwrap_or_default() / 1000) as i32,
                ..Default::default()
            })
        })
        .take(96)
        .collect()
}
/// Every session on this machine that is not archived.
pub(crate) fn sessions() -> Vec<Listed> {
    let Some(root) = std::env::home_dir().map(|home| home.join(".claude")) else {
        return vec![];
    };
    if !root.join("projects").is_dir() {
        return vec![];
    }
    let mut rows = list(&root, &desktop_dirs(), &alive);
    rows.retain(|row| !row.archived);
    let running = live_now();
    for row in rows.iter_mut().filter(|row| row.since.is_some()) {
        if let Some(live) = running.get(&row.id) {
            row.since = live.busy.then_some(live.since);
        }
        row.since = row.since.map(|since| heard(&row.path, since));
    }
    let last = rows.iter().map(|r| (r.id.clone(), r.clone()));
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(last.collect());
    rows
}

/// The history of a listed session: an empty one until it is spoken to.
pub(crate) fn source(id: &str) -> Option<PathBuf> {
    let row = find(id)?;
    if row.path.is_file() {
        return Some(row.path);
    }
    let blank = blank()?;
    (row.host == Host::Cli && live_now().contains_key(id)).then_some(blank)
}
pub(crate) fn blank() -> Option<PathBuf> {
    let path = std::env::home_dir()?.join(".claudex/claude-relay/blank.jsonl");
    if !path.is_file() {
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::File::create_new(&path).ok()?;
    }
    Some(path)
}
/// A turn that its plugin saw end after the last change of status is over,
/// unless a message waits to begin the next.
fn finish(rows: &mut HashMap<String, Live>, over: &HashMap<String, (i64, Option<i64>)>) {
    for (id, live) in rows
        .iter_mut()
        .filter(|(_, live)| live.busy && !live.waiting)
    {
        match over.get(id) {
            Some((at, given)) if *at >= live.since => {
                live.busy = given.is_some();
                live.since = given.unwrap_or(live.since);
            }
            _ => {}
        }
    }
}
/// The histories of Claude Desktop's sessions, and what those are known by.
fn carded() -> Vec<(String, String)> {
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let rows = last.iter().flat_map(|rows| rows.values());
    rows.filter(|row| row.desktop_id.is_some())
        .filter_map(|row| Some((row.path.file_stem()?.to_str()?.to_owned(), row.id.clone())))
        .collect()
}
/// A session of Claude Desktop may go on without it, and then its process
/// knows no other name than that of its history.
fn adopt(live: &mut HashMap<String, Live>, cards: &[(String, String)]) {
    for (history, id) in cards.iter().filter(|(history, id)| history != id) {
        if !live.contains_key(id)
            && let Some(row) = live.remove(history)
        {
            live.insert(id.clone(), row);
        }
    }
}
/// Whether Claude Desktop itself runs this session, with all its tools.
pub(crate) fn in_desktop(id: &str) -> bool {
    live_now().get(id).is_some_and(|live| live.desktop)
}
fn live_now() -> HashMap<String, Live> {
    let mut rows = std::env::home_dir()
        .map(|home| live(&home.join(".claude"), &alive))
        .unwrap_or_default();
    let mut addresses = ADDRESSES.lock().unwrap_or_else(|e| e.into_inner());
    addresses.note(rows.values());
    drop(addresses);
    adopt(&mut rows, &carded());
    finish(&mut rows, &crate::claude_host::over());
    for card in desktop_cards(&desktop_dirs()) {
        let id = identity(text(&card, "sessionId"), text(&card, "cliSessionId"));
        if let Some(live) = rows.get_mut(&id)
            && !live.busy
            && listed_ask(&card, &id).is_some()
        {
            // A prose question survives the end of its turn. It does not make
            // that finished turn run again.
            live.waiting = true;
        }
    }
    rows
}
/// When a running session last said or did something, as for Codex's: the
/// status file tells only when the turn began.
fn heard(history: &Path, began: i64) -> i64 {
    let written = || {
        let at = history.metadata().ok()?.modified().ok()?;
        Some(at.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64)
    };
    written().map_or(began, |at| at.max(began))
}

/// Changes whenever any session starts, ends or stops at a question.
pub(crate) fn pulse() -> u64 {
    use std::hash::{Hash, Hasher};
    let compacting = crate::claude_host::compacting();
    let mut rows: Vec<_> = live_now()
        .into_iter()
        .map(|(id, live)| {
            let compacting = compacting.contains(&id);
            (id, live.history, compacting, live.busy, live.waiting)
        })
        .collect();
    rows.sort_unstable();
    let mut hash = std::hash::DefaultHasher::new();
    rows.hash(&mut hash);
    let mut asks: Vec<_> = desktop_cards(&desktop_dirs())
        .iter()
        .filter_map(|card| {
            Some((
                text(card, "sessionId").to_owned(),
                listed_ask(
                    card,
                    &identity(text(card, "sessionId"), text(card, "cliSessionId")),
                )?
                .to_owned(),
            ))
        })
        .collect();
    asks.sort_unstable();
    asks.hash(&mut hash);
    hash.finish()
}

/// Every session with a process: whether a turn runs, and whether it waits.
pub(crate) fn turns() -> HashMap<String, (bool, bool)> {
    let live = live_now().into_iter();
    live.map(|(id, live)| (id, (live.busy, live.waiting)))
        .collect()
}

/// When the process of a session started, if it has one.
pub(crate) fn began(id: &str) -> Option<i64> {
    live_now().get(id).map(|live| live.began)
}

/// What the last turn said at its end; nothing if it was cut short or failed.
pub(crate) fn ending(path: &Path) -> Option<String> {
    said_last(&tail(path)?)
}
fn tail(path: &Path) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let from = file.metadata().ok()?.len().saturating_sub(256 * 1024);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = vec![];
    file.take(256 * 1024).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// What the end of a history tells. Few files change between two lists, so only
/// those are read again.
#[derive(Clone, Default)]
struct End {
    failure: String,
    /// When something was last said or done in it, in milliseconds.
    spoke: Option<i64>,
}
fn end(path: &Path) -> End {
    use std::sync::{LazyLock, Mutex};
    type Known = HashMap<PathBuf, (u64, std::time::SystemTime, End)>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);
    let Ok(meta) = path.metadata() else {
        return End::default();
    };
    let Ok(at) = meta.modified() else {
        return End::default();
    };
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((len, when, end)) = known.get(path)
        && (*len, *when) == (meta.len(), at)
    {
        return end.clone();
    }
    let bytes = tail(path).unwrap_or_default();
    let end = End {
        failure: failed_last(&bytes).unwrap_or_default(),
        spoke: spoke_last(&bytes),
    };
    known.insert(path.to_owned(), (meta.len(), at, end.clone()));
    end
}
/// Why a resting session stopped; empty if its last turn ended well.
pub(crate) fn failure(path: &Path) -> String {
    end(path).failure
}
/// When a session was last active. Its card knows only while Claude Desktop runs
/// it, and the file is also written to when nothing is said.
fn last_active(path: &Path, card: i64) -> i64 {
    if heard(path, card) == card {
        return card;
    }
    end(path).spoke.map_or(card, |at| at.max(card))
}
/// Shortening the context or logging in answers nobody.
fn is_command(line: &Value) -> bool {
    let typed = text(&line["message"], "content");
    ["<command-", "<local-command-", "<bash-"]
        .iter()
        .any(|tag| typed.starts_with(tag))
}
fn spoke_last(tail: &[u8]) -> Option<i64> {
    let lines = tail.split(|b| *b == b'\n').rev().filter(|l| shown(l));
    lines
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .filter(|line| line["type"] == "assistant" || line["type"] == "user")
        .filter(|line| line["isSidechain"] != true && line["isMeta"] != true)
        .filter(|line| !is_command(line))
        .find_map(|line| chrono::DateTime::parse_from_rfc3339(text(&line, "timestamp")).ok())
        .map(|at| at.timestamp_millis())
}
pub(crate) fn failed_last(tail: &[u8]) -> Option<String> {
    for line in tail.split(|b| *b == b'\n').rev().filter(|l| shown(l)) {
        let Ok(line) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if line["isSidechain"] == true {
            continue;
        }
        if line["isApiErrorMessage"] == true {
            let said = text(&line["message"]["content"][0], "text");
            return Some(reason(text(&line, "error"), said));
        }
        if !is_command(&line) && !records(&line).is_empty() {
            return None;
        }
    }
    None
}
/// Claude Code's own words for a failure, in the ones used for Codex.
fn reason(code: &str, said: &str) -> String {
    let has = |words: &[&str]| words.iter().any(|word| said.contains(word));
    let plain = match code {
        "rate_limit" => {
            let limit = if has(&["session limit", "5-hour limit"]) {
                "Hết hạn mức 5 giờ"
            } else if has(&["weekly limit"]) {
                "Hết hạn mức tuần"
            } else {
                "Hết hạn mức sử dụng"
            };
            let until = said.split_once("resets ").map(|(_, at)| at);
            let until = until.and_then(|at| clock(at.split(" (").next()?));
            return until.map_or(limit.into(), |at| {
                format!("{limit} · dùng lại được lúc {at}")
            });
        }
        "server_error" if has(&["Overloaded", "overloaded"]) => "Máy chủ quá tải",
        "server_error" if has(&["reach the API", "onnection", "timed out", "No response"]) => {
            "Lỗi kết nối"
        }
        "server_error" if has(&["stopped arriving"]) => "Luồng phản hồi bị gián đoạn",
        "server_error" => "Lỗi máy chủ",
        _ if has(&["payment is past due"]) => "Gói Claude của tài khoản này chưa được thanh toán",
        "oauth_org_not_allowed" => "Tổ chức không cho dùng gói Claude ở đây",
        "authentication_failed" if has(&["Cloudflare"]) => "Lỗi kết nối",
        "authentication_failed" => "Tài khoản Claude cần đăng nhập lại",
        "invalid_request" if has(&["too long", "Autocompact"]) => "Vượt giới hạn ngữ cảnh",
        "invalid_request" => "Yêu cầu không hợp lệ",
        _ => "Phiên dừng do lỗi",
    };
    plain.into()
}
/// "Dec 17, 5:40pm" as it is written here: "17:40 ngày 17/12".
fn clock(at: &str) -> Option<String> {
    const MONTHS: &str = "JanFebMarAprMayJunJulAugSepOctNovDec";
    let (day, time) = at
        .rsplit_once(", ")
        .map_or((None, at), |(d, t)| (Some(d), t));
    let time = time.trim();
    let late = time.ends_with("pm");
    let time = time
        .strip_suffix("pm")
        .or_else(|| time.strip_suffix("am"))?;
    let (hour, minute) = time.split_once(':').unwrap_or((time, "00"));
    let hour = hour.parse::<u32>().ok()? % 12 + if late { 12 } else { 0 };
    let minute = minute.parse::<u32>().ok()?;
    let Some(day) = day else {
        return Some(format!("{hour}:{minute:02}"));
    };
    let (month, day) = day.split_once(' ')?;
    let month = MONTHS.find(month).filter(|_| month.len() == 3)? / 3 + 1;
    let day = day.parse::<u32>().ok()?;
    Some(format!("{hour}:{minute:02} ngày {day}/{month}"))
}
fn said_last(tail: &[u8]) -> Option<String> {
    let mut newest = true;
    for line in tail.split(|b| *b == b'\n').rev().filter(|l| shown(l)) {
        let Ok(line) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if line["isSidechain"] == true {
            continue;
        }
        if line["isApiErrorMessage"] == true {
            return None;
        }
        // A reply always ends with a reason; one that was cut off has none.
        if line["type"] == "assistant" && std::mem::take(&mut newest) {
            let reason = line["message"].get("stop_reason");
            if reason.is_some_and(Value::is_null) {
                return None;
            }
        }
        // Shortening the context, or a command of Claude Code's own, keeps
        // the session busy too, but nobody was answered.
        if line["isCompactSummary"] == true
            || text(&line["message"], "content").starts_with("<local-command-stdout>")
        {
            return None;
        }
        for row in records(&line).iter().rev() {
            let said = &row["payload"];
            if said["role"] == "assistant" {
                return Some(text(&said["content"][0], "text").to_owned());
            }
            // An interruption stands alone; after a reply its edge is the end.
            if line["type"] == "user" && row["type"] == "event_msg" {
                return None;
            }
            // Stopped before a word of an answer.
            if said["role"] == "user" || said["type"] == PEER {
                return None;
            }
        }
    }
    Some(String::new())
}

/// Whether the session is shortening its context, as its plugin says.
pub(crate) fn compacting(id: &str) -> bool {
    crate::claude_host::compacting().contains(id) && busy(id)
}

/// Whether a turn is under way, asked of the session's own process.
pub(crate) fn busy(id: &str) -> bool {
    live_now().get(id).is_some_and(|live| live.busy)
}

/// The history of a session of Claude Desktop that Claude Code keeps going in
/// the background instead.
pub(crate) fn astray(id: &str) -> Option<String> {
    find(id)?.desktop_id?;
    let live = live_now().remove(id)?;
    (live.background && !live.desktop).then_some(live.history)
}

/// The session Claude Desktop shows, or showed last, other than `id`, and
/// Desktop's own name for it.
pub(crate) fn on_screen(id: &str) -> Option<(String, String)> {
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let rows = last.as_ref()?.values();
    let rows = rows.filter(|row| row.id != id && !row.archived && row.host == Host::Desktop);
    let row = rows.max_by_key(|row| (row.shown, row.updated))?;
    Some((row.id.clone(), row.desktop_id.clone()?))
}

/// Claude Desktop's own name for a session of its that no process runs now.
pub(crate) fn asleep(id: &str) -> Option<String> {
    let name = find(id)?.desktop_id?;
    (!live_now().contains_key(id)).then_some(name)
}

/// One listed session. Lists are made every few seconds, so the last one
/// answers; only before the first is it worth making one.
pub(crate) fn find(id: &str) -> Option<Listed> {
    if id.starts_with(WORKER) {
        return worker(&std::env::home_dir()?.join(".claude"), id);
    }
    let known = || {
        let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        last.as_ref().map(|rows| rows.get(id).cloned())
    };
    match known() {
        Some(found) => found,
        None => {
            sessions();
            known().flatten()
        }
    }
}

/// A session by any name it goes by: its own, Claude Desktop's, or that of
/// the history it writes. Gives the name the list has it under, and its title.
pub(crate) fn address(said: &str) -> Option<(String, String)> {
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let rows = last.as_ref()?;
    let row = rows.get(said).or_else(|| {
        rows.values().find(|row| {
            row.desktop_id.as_deref() == Some(said)
                || row.path.file_stem().is_some_and(|name| name == said)
        })
    })?;
    Some((row.id.clone(), row.title.clone()))
}

/// The same, without ever making a list.
pub(crate) fn known(id: &str) -> Option<Listed> {
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    last.as_ref()?.get(id).cloned()
}

/// Histories grow to gigabytes. A phone addresses rows by their place in what
/// was read, so the start is chosen once per session and then kept.
pub(crate) fn start(path: &Path) -> u64 {
    use std::io::{BufRead, BufReader, Seek, SeekFrom};
    use std::sync::{LazyLock, Mutex};
    const KEPT: u64 = 1024 * 1024 * 1024;
    static STARTS: LazyLock<Mutex<HashMap<PathBuf, u64>>> = LazyLock::new(Default::default);
    let mut starts = STARTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(at) = starts.get(path) {
        return *at;
    }
    let find = || -> std::io::Result<u64> {
        let mut file = std::fs::File::open(path)?;
        let from = file.metadata()?.len().saturating_sub(KEPT);
        if from == 0 {
            return Ok(0);
        }
        file.seek(SeekFrom::Start(from))?;
        let mut skipped = BufReader::new(file);
        let mut line = Vec::new();
        Ok(from + skipped.read_until(b'\n', &mut line)? as u64)
    };
    let at = find().unwrap_or(0);
    starts.insert(path.to_owned(), at);
    at
}

/// Whether a line can hold something to show; most of a history cannot.
pub(crate) fn shown(line: &[u8]) -> bool {
    [
        br#""type":"assistant""#.as_slice(),
        br#""type":"user""#,
        br#""type":"queued_command""#,
    ]
    .iter()
    .any(|kind| memchr::memmem::find(line, kind).is_some())
}

/// One record alone, as Codex would have written it; Codex's own is unchanged.
pub(crate) fn native(record: Value) -> Value {
    if !matches!(
        record["type"].as_str(),
        Some("assistant" | "user" | "attachment")
    ) {
        return record;
    }
    let mut rows = records(&record);
    rows.retain(|row| row["type"] == "response_item");
    if rows.is_empty() {
        record
    } else {
        rows.swap_remove(0)
    }
}

fn read(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}
fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
}
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

/// Sessions with a process now, by what they are known by. A file left by a process that
/// died is ignored: its pid is gone, or belongs to something else.
fn live(root: &Path, alive: &dyn Fn(i64) -> bool) -> HashMap<String, Live> {
    entries(&root.join("sessions"))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| read(&p))
        .filter(|v| v["pid"].as_i64().is_some_and(alive))
        .map(|v| {
            let history = text(&v, "sessionId").to_owned();
            let id = identity(text(&v, "hostSessionId"), &history);
            let row = Live {
                // Waiting for an answer is in the middle of a turn too.
                busy: matches!(text(&v, "status"), "busy" | "waiting"),
                waiting: text(&v, "status") == "waiting",
                since: v["statusUpdatedAt"].as_i64().unwrap_or(0),
                began: v["startedAt"].as_i64().unwrap_or(0),
                desktop: text(&v, "entrypoint").starts_with("claude-desktop"),
                cli: text(&v, "entrypoint") == "cli" && super::uuid(&history),
                background: text(&v, "kind") == "bg",
                name: text(&v, "name").into(),
                cwd: text(&v, "cwd").into(),
                pipe: text(&v, "messagingSocketPath").into(),
                history,
            };
            (id, row)
        })
        .collect()
}

/// A question belongs to the account and organisation currently signed in,
/// not to whichever old copy of a card has the newest activity timestamp.
fn desktop_scope(roots: &[PathBuf]) -> Option<(PathBuf, String, String)> {
    let (_, root, path) = roots
        .iter()
        .filter_map(|root| {
            let path = root.parent()?.join("config.json");
            let written = path.metadata().ok()?.modified().ok()?;
            Some((written, root.clone(), path))
        })
        .max_by_key(|(written, ..)| *written)?;
    let config = read(&path)?;
    let account = text(&config, "lastKnownAccountUuid");
    let org = text(&config, "lastActiveOrgUuid");
    (super::uuid(account) && super::uuid(org)).then(|| (root, account.to_owned(), org.to_owned()))
}

/// A fallback may only open an exact saved Desktop card from the current
/// sign-in. The regular history list can also contain older profile mirrors.
pub(crate) fn current_desktop_card(local: &str, history: &str) -> bool {
    let Some(id) = local.strip_prefix("local_").filter(|id| super::uuid(id)) else {
        return false;
    };
    if !super::uuid(history) {
        return false;
    }
    let Some((root, account, org)) = desktop_scope(&desktop_dirs()) else {
        return false;
    };
    let dir = root.join(account).join(org);
    if dir.join(format!("deleted_{id}")).exists() {
        return false;
    }
    read(&dir.join(format!("{local}.json"))).is_some_and(|v| {
        v["sessionId"] == local
            && v["cliSessionId"] == history
            && v["recordKind"] == "ccd"
            && v["isArchived"] == false
    })
}

fn desktop_cards(roots: &[PathBuf]) -> Vec<Value> {
    let scope = desktop_scope(roots);
    let mut cards: Vec<_> = roots
        .iter()
        .flat_map(|root| cards_in(root, scope.as_ref()))
        .collect();
    // The same session can also have a metadata copy in another profile.
    let asks: HashMap<_, _> = cards
        .iter()
        .filter(|card| standing_id(card).is_some())
        .map(|card| {
            (
                text(card, "sessionId").to_owned(),
                card["standingAsk"].clone(),
            )
        })
        .collect();
    for card in &mut cards {
        card["standingAsk"] = asks
            .get(text(card, "sessionId"))
            .cloned()
            .unwrap_or(Value::Null);
    }
    cards
}

#[cfg(test)]
fn cards(root: &Path) -> Vec<Value> {
    desktop_cards(&[root.to_owned()])
}

fn standing_id(card: &Value) -> Option<&str> {
    card["standingAsk"]["id"]
        .as_str()
        .filter(|id| super::uuid(id))
}

/// Only a person answers a prose question. A peer, a permission result or a
/// background notification may also have role=user in the same transcript.
fn person_after(line: &Value, at: i64) -> bool {
    if line["isMeta"] == true || line["isCompactSummary"] == true || line["isSidechain"] == true {
        return false;
    }
    let (origin, content) = match line["type"].as_str() {
        Some("user") => (&line["origin"], &line["message"]["content"]),
        Some("attachment") if line["attachment"]["type"] == "queued_command" => {
            let cmd = &line["attachment"];
            (&cmd["origin"], &cmd["prompt"])
        }
        _ => return false,
    };
    if !(origin["kind"] == "human"
        || (origin["kind"] == "plugin" && origin["name"] == "claudex" && origin["asUser"] == true))
    {
        return false;
    }
    let typed = |s: &str| {
        let s = s.trim_start();
        !s.is_empty()
            && ![
                "<task-notification>",
                "<codex_delegation>",
                "[SYSTEM ",
                "[Request interrupted by user",
            ]
            .iter()
            .any(|prefix| s.starts_with(prefix))
    };
    let human = content.as_str().is_some_and(typed)
        || content.as_array().is_some_and(|parts| {
            parts.iter().any(|part| {
                matches!(part["type"].as_str(), Some("image" | "document"))
                    || (part["type"] == "text" && typed(text(part, "text")))
            })
        });
    human
        && chrono::DateTime::parse_from_rfc3339(text(line, "timestamp"))
            .is_ok_and(|t| t.timestamp_millis() > at)
}

/// Stop at the first later reply or at the exact visible assistant message.
/// Read only the range the history viewer can actually open.
fn unanswered(path: &Path, id: &str, at: i64, len: u64) -> std::io::Result<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let floor = start(path);
    let mut end = len;
    let mut suffix = Vec::new();
    let mut block = vec![0; 128 * 1024];
    while end > floor {
        let count = (end - floor).min(block.len() as u64) as usize;
        end -= count as u64;
        file.seek(SeekFrom::Start(end))?;
        file.read_exact(&mut block[..count])?;
        let mut bytes = Vec::with_capacity(count + suffix.len());
        bytes.extend_from_slice(&block[..count]);
        bytes.append(&mut suffix);
        let first = if end == floor {
            0
        } else {
            memchr::memchr(b'\n', &bytes).map_or(bytes.len(), |at| at + 1)
        };
        for raw in bytes[first..].rsplit(|b| *b == b'\n') {
            if ![id.as_bytes(), b"\"human\"", b"\"claudex\""]
                .iter()
                .any(|needle| memchr::memmem::find(raw, needle).is_some())
            {
                continue;
            }
            let Ok(line) = serde_json::from_slice::<Value>(raw) else {
                continue;
            };
            if person_after(&line, at) {
                return Ok(false);
            }
            if line["uuid"] == id && line["type"] == "assistant" {
                return Ok(records(&line).iter().any(|r| {
                    let p = &r["payload"];
                    p["type"] == "message"
                        && p["role"] == "assistant"
                        && !text(&p["content"][0], "text").trim().is_empty()
                }));
            }
        }
        bytes.truncate(first);
        suffix = bytes;
    }
    Ok(false)
}

fn open_ask<'a>(card: &'a Value, path: &Path) -> Option<&'a str> {
    use std::sync::{LazyLock, Mutex};
    type Stamp = (String, i64, u64, std::time::SystemTime, bool);
    static SEEN: LazyLock<Mutex<HashMap<PathBuf, Stamp>>> = LazyLock::new(Default::default);
    let id = standing_id(card)?;
    let at = card["standingAsk"]["at"].as_i64()?;
    let meta = path.metadata().ok()?;
    let (len, modified) = (meta.len(), meta.modified().ok()?);
    if let Some((old, when, size, time, waiting)) =
        SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(path)
        && old == id
        && (*when, *size, *time) == (at, len, modified)
    {
        return waiting.then_some(id);
    }
    let waiting = unanswered(path, id, at, len).ok()?;
    SEEN.lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.to_owned(), (id.to_owned(), at, len, modified, waiting));
    waiting.then_some(id)
}

fn listed_ask<'a>(card: &'a Value, id: &str) -> Option<&'a str> {
    standing_id(card)?;
    let path = LAST
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()?
        .get(id)?
        .path
        .clone();
    open_ask(card, &path)
}

/// The exact prose question Desktop is still waiting for. A running turn can
/// retain the previous card briefly; never advertise that old ask as current.
pub(crate) fn standing(id: &str) -> Option<String> {
    let live = live_now();
    if live.get(id).is_some_and(|live| live.busy) {
        return None;
    }
    desktop_cards(&desktop_dirs()).iter().find_map(|card| {
        (identity(text(card, "sessionId"), text(card, "cliSessionId")) == id)
            .then(|| listed_ask(card, id).map(str::to_owned))
            .flatten()
    })
}

/// Desktop keeps one copy of a session's card per account and organisation.
/// The copy used last is the one that tells the truth. Deleting takes away only
/// the copy of the account at hand and leaves a mark for all of them.
fn cards_in(root: &Path, scope: Option<&(PathBuf, String, String)>) -> Vec<Value> {
    let mut best = HashMap::<String, Value>::new();
    let mut asks = HashMap::<String, Value>::new();
    let mut deleted = HashMap::<String, i64>::new();
    let mut shown = HashMap::<String, i64>::new();
    let files = entries(root)
        .flat_map(|account| entries(&account))
        .filter(|org| {
            org.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(super::uuid)
        })
        .filter_map(|org| std::fs::read_dir(org).ok())
        .flatten()
        .flatten();
    for file in files {
        let name = file.file_name();
        let name = name.to_str().unwrap_or("");
        if let Some(id) = name.strip_prefix("deleted_") {
            let at = file.metadata().ok().and_then(|m| m.modified().ok());
            let at = at.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
            let at = at.map_or(0, |at| at.as_millis() as i64);
            let last = deleted.entry(format!("local_{id}")).or_default();
            *last = at.max(*last);
            continue;
        }
        if !name.starts_with("local_") || !name.ends_with(".json") {
            continue;
        }
        let Some(card) = card(&file) else { continue };
        let id = text(&card, "sessionId").to_owned();
        let current = scope.is_some_and(|(at, account, org)| {
            root == at && file.path().parent() == Some(root.join(account).join(org).as_path())
        });
        if current {
            // A cleared card wins. A retained one still needs a transcript check.
            asks.insert(id.clone(), card["standingAsk"].clone());
        }
        let seen = shown.entry(id.clone()).or_default();
        *seen = card["lastFocusedAt"].as_i64().unwrap_or(0).max(*seen);
        // Each account has its own copy. Naming a session or putting it away is
        // no activity, so of two alike the one written last knows.
        let at = |v: &Value| (v["lastActivityAt"].as_i64(), v["written"].as_u64());
        if best.get(&id).is_none_or(|old| at(old) < at(&card)) {
            best.insert(id, card);
        }
    }
    for (id, card) in &mut best {
        card["lastFocusedAt"] = shown[id].into();
        card["standingAsk"] = asks.remove(id).unwrap_or(Value::Null);
    }
    // One used since then was brought back.
    best.retain(|id, card| {
        deleted
            .get(id)
            .is_none_or(|at| card["lastActivityAt"].as_i64() > Some(*at))
    });
    best.into_values().collect()
}

/// A card holds tens of kilobytes and hundreds are kept, but few ever change:
/// read one again only when its file did, and keep just what a list needs.
fn card(file: &std::fs::DirEntry) -> Option<Value> {
    use std::sync::{LazyLock, Mutex};
    type Known = HashMap<PathBuf, (u64, std::time::SystemTime, Value)>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);
    let meta = file.metadata().ok()?;
    let (path, len, at) = (file.path(), meta.len(), meta.modified().ok()?);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((l, t, card)) = known.get(&path)
        && (*l, *t) == (len, at)
    {
        return Some(card.clone());
    }
    let mut card = read(&path)?;
    card.as_object_mut()?.retain(|key, _| {
        [
            "sessionId",
            "lastFocusedAt",
            "cliSessionId",
            "title",
            "cwd",
            "lastActivityAt",
            "isArchived",
            "model",
            "effort",
            "permissionMode",
            "standingAsk",
        ]
        .contains(&key.as_str())
    });
    let written = at.duration_since(std::time::UNIX_EPOCH).ok()?;
    card["written"] = Value::from(written.as_millis() as u64);
    known.insert(path, (len, at, card.clone()));
    Some(card)
}

fn transcripts(root: &Path) -> HashMap<String, PathBuf> {
    entries(&root.join("projects"))
        .flat_map(|project| entries(&project))
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|p| {
            let id = p.file_stem()?.to_str()?.to_owned();
            super::uuid(&id).then_some((id, p))
        })
        .collect()
}

/// How much of a history is looked at for its title.
const HEAD: u64 = 512 * 1024;

/// What the first records say about a session no card describes.
fn heading(path: &Path) -> Option<(String, String, bool)> {
    use std::io::{BufRead, BufReader, Read};
    let file = std::fs::File::open(path).ok()?;
    let (mut title, mut cwd, mut entry) = (String::new(), String::new(), String::new());
    // A slash command names a session only while nothing was said in it.
    let mut command = String::new();
    for line in BufReader::new(file.take(HEAD))
        .split(b'\n')
        .map_while(Result::ok)
        .take(200)
    {
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if cwd.is_empty() {
            cwd = text(&v, "cwd").into();
        }
        if entry.is_empty() {
            entry = text(&v, "entrypoint").into();
        }
        if title.is_empty()
            && let Some(first) = records(&v)
                .iter()
                .map(|r| &r["payload"])
                .find(|p| p["role"] == "user" || p["type"] == PEER)
        {
            let said = &first["content"];
            let said = said.as_str().unwrap_or_else(|| text(&said[0], "text"));
            let typed = super::imported::user_text(said);
            let line = typed.as_deref().unwrap_or(said).lines();
            let line = line.map(str::trim).find(|l| !l.is_empty());
            let line = line.unwrap_or_default().chars().take(90).collect();
            if typed.is_none() {
                title = line;
            } else if command.is_empty() {
                command = line;
            }
        }
        if !title.is_empty() && !cwd.is_empty() && !entry.is_empty() {
            break;
        }
    }
    if title.is_empty() {
        title = command;
    }
    (!title.is_empty()).then_some((title, cwd, entry == "cli"))
}

/// `root` is `~/.claude`; `desktop` holds Claude Desktop's session cards.
pub(crate) fn list(root: &Path, desktop: &[PathBuf], alive: &dyn Fn(i64) -> bool) -> Vec<Listed> {
    let mut live = live(root, alive);
    let cards = desktop_cards(desktop);
    let names = cards.iter().map(|card| {
        let written = text(card, "cliSessionId");
        (
            written.to_owned(),
            identity(text(card, "sessionId"), written),
        )
    });
    adopt(&mut live, &names.collect::<Vec<_>>());
    let files = transcripts(root);
    let since = |id: &str| live.get(id).filter(|l| l.busy).map(|l| l.since);
    let waiting = |id: &str| live.get(id).is_some_and(|l| l.waiting);
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for card in cards {
        let written = text(&card, "cliSessionId");
        let id = identity(text(&card, "sessionId"), written);
        // The process knows of a new history before the card does.
        let now = live.get(&id).and_then(|l| files.get(&l.history));
        let Some(path) = now.or_else(|| files.get(written)) else {
            continue;
        };
        if !seen.insert(written.to_owned()) {
            continue;
        }
        rows.push(Listed {
            desktop_id: Some(text(&card, "sessionId").into()),
            title: text(&card, "title").into(),
            cwd: text(&card, "cwd").into(),
            path: path.clone(),
            updated: last_active(path, card["lastActivityAt"].as_i64().unwrap_or(0)),
            shown: card["lastFocusedAt"].as_i64().unwrap_or(0),
            // What runs it now, whoever began it.
            host: match live.get(&id) {
                Some(l) if l.cli => Host::Cli,
                _ => Host::Desktop,
            },
            archived: card["isArchived"] == true,
            model: text(&card, "model").into(),
            effort: text(&card, "effort").into(),
            permission: text(&card, "permissionMode").into(),
            since: since(&id),
            waiting: waiting(&id)
                || (!live.get(&id).is_some_and(|l| l.busy) && open_ask(&card, path).is_some()),
            id,
        });
    }
    let desktop = live.values().filter(|l| l.desktop);
    seen.extend(desktop.map(|l| l.history.clone()));
    for (id, path) in files {
        if seen.contains(&id) {
            continue;
        }
        // Without a card, only what was started on the command line counts:
        // the rest are Desktop's own leftovers.
        let Some((title, cwd, true)) = remembered(&path) else {
            continue;
        };
        let named = live.get(&id);
        rows.push(Listed {
            desktop_id: None,
            title: named
                .map(|l| l.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or(title),
            cwd: named.map_or(cwd, |l| l.cwd.clone()),
            updated: end(&path).spoke.unwrap_or_else(|| heard(&path, 0)),
            path,
            shown: 0,
            host: Host::Cli,
            archived: false,
            model: String::new(),
            effort: String::new(),
            permission: String::new(),
            since: since(&id),
            waiting: waiting(&id),
            id,
        });
    }
    // One just opened on the command line writes nothing until it is spoken to.
    for (id, l) in &live {
        if l.desktop || !l.cli || seen.contains(id) || rows.iter().any(|r| r.id == *id) {
            continue;
        }
        let folder = Path::new(&l.cwd).file_name().and_then(|n| n.to_str());
        rows.push(Listed {
            id: id.clone(),
            desktop_id: None,
            title: if l.name.is_empty() {
                folder.unwrap_or("Claude").into()
            } else {
                l.name.clone()
            },
            cwd: l.cwd.clone(),
            path: root.join("projects").join(format!("{id}.jsonl")),
            updated: l.since,
            shown: 0,
            host: Host::Cli,
            archived: false,
            model: String::new(),
            effort: String::new(),
            permission: String::new(),
            since: since(id),
            waiting: l.waiting,
        });
    }
    rows.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)));
    rows
}

/// A file's first records never change, so each file is looked at once. One
/// that names nothing yet is looked at again only when it has grown, and never
/// once all that is looked at was there.
fn remembered(path: &Path) -> Option<(String, String, bool)> {
    use std::sync::{LazyLock, Mutex};
    type Known = HashMap<PathBuf, (u64, Option<(String, String, bool)>)>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);
    let len = path.metadata().ok()?.len();
    if let Some((seen, found)) = KNOWN.lock().ok()?.get(path)
        && (found.is_some() || *seen == len || *seen >= HEAD)
    {
        return found.clone();
    }
    let found = heading(path);
    let mut known = KNOWN.lock().ok()?;
    known.insert(path.to_owned(), (len, found.clone()));
    found
}

fn item(at: &Value, payload: Value) -> Value {
    json!({"timestamp":at,"type":"response_item","payload":payload})
}

/// No call made before this is still running.
fn edge(at: &Value) -> Value {
    json!({"timestamp":at,"type":"event_msg","payload":{"type":"task_complete"}})
}

fn picture(part: &Value) -> Option<Value> {
    let source = &part["source"];
    (part["type"] == "image" && source["type"] == "base64").then(|| {
        let url = format!(
            "data:{};base64,{}",
            text(source, "media_type"),
            text(source, "data")
        );
        json!({"type":"input_image","image_url":url})
    })
}

/// A message or result body: plain text, or a list of text and pictures.
fn parts(content: &Value) -> Vec<Value> {
    if let Some(text) = content.as_str() {
        return vec![json!({"type":"input_text","text":text})];
    }
    let content = content.as_array().into_iter().flatten();
    content
        .filter_map(|part| match part["type"].as_str()? {
            "text" => Some(json!({"type":"input_text","text":part["text"]})),
            "image" => picture(part),
            _ => None,
        })
        .collect()
}

/// The words a chat was begun with here, out of the brief Claude's app wraps
/// them in. One begun by another session was not the person's, and stays whole.
fn asked(text: &str) -> Option<&str> {
    // As the plugin's register.js says it.
    const OURS: &str = "Người dùng tự mở chat này từ ứng dụng Claudex";
    let (before, rest) = text.split_once("\n\nTask:\n")?;
    let (_, background) = before.split_once('\n')?;
    if !before.starts_with("Background (") || !background.starts_with(OURS) {
        return None;
    }
    let end = rest.rfind("\n\nShared notes folder for this group of sessions");
    Some(rest[..end.unwrap_or(rest.len())].trim())
}

/// What the person wrote, without the notes Claude's app set around it and the
/// marks it set around what was pasted.
fn own_words(text: &str) -> String {
    const NOTES: [&str; 2] = ["system-reminder", "side-sessions-event"];
    let mut rest = text.trim();
    while let Some(less) = NOTES.iter().find_map(|tag| {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        let after = rest.strip_prefix(&open).and_then(|t| t.split_once(&close));
        let before = || rest.strip_suffix(&close)?.rsplit_once(&open);
        after.map(|t| t.1).or_else(|| before().map(|t| t.0))
    }) {
        rest = less.trim();
    }
    rest = asked(rest).unwrap_or(rest);
    let mut own = String::with_capacity(rest.len());
    loop {
        let marks = ["<pasted_content id=\"", "</pasted_content id=\""];
        let next = marks.iter().filter_map(|mark| rest.find(mark)).min();
        let Some((at, end)) = next.and_then(|at| Some((at, at + rest[at..].find('>')? + 1))) else {
            own.push_str(rest);
            return own.trim().to_owned();
        };
        own.push_str(&rest[..at]);
        rest = rest[end..].trim_start_matches(['\r', '\n']);
    }
}

/// The payload type of a message another session or a helper sent here.
pub(crate) const PEER: &str = "claude_peer";

/// Messages from elsewhere, each without the frame written for the model.
fn peers(line: &Value, origin: &Value, content: &Value) -> Vec<Value> {
    let at = &line["timestamp"];
    let raw = parts(content);
    let raw: Vec<_> = raw.iter().map(|part| text(part, "text")).collect();
    let raw = raw.join("\n");
    let attribute = |name: &str| {
        let head = raw.split_once("-message ")?.1.split_once(">\n")?.0;
        let value = head.split_once(&format!("{name}=\""))?.1;
        Some(value.split_once('"')?.0.to_owned())
    };
    // Older versions kept the words only inside the frame.
    let framed = || {
        let (_, rest) = raw.split_once("-message ")?;
        let (_, rest) = rest.split_once(">\n")?;
        let ends = ["\n</cross-session-message>", "\n</agent-message>"];
        let end = ends.iter().filter_map(|end| rest.rfind(end)).max()?;
        Some(rest[..end].to_owned())
    };
    let bodies: Vec<String> = match origin["members"].as_array() {
        Some(all) if !all.is_empty() => all.iter().map(|m| text(m, "body").into()).collect(),
        _ => {
            let body = origin["handbackReportText"]
                .as_str()
                .or_else(|| origin["body"].as_str());
            vec![
                body.map(str::to_owned)
                    .or_else(framed)
                    .unwrap_or(raw.clone()),
            ]
        }
    };
    let name = Some(text(origin, "name").to_owned()).filter(|n| !n.is_empty());
    let mut name = name.or_else(|| attribute("name")).unwrap_or_default();
    let desktop = ["fromSession", "from"]
        .iter()
        .map(|key| text(origin, key))
        .find(|id| id.starts_with("local_") || super::uuid(id))
        .map(str::to_owned)
        .or_else(|| addressed(text(origin, "from")))
        .unwrap_or_default();
    let helper = origin["senderTaskId"].is_string();
    let mut rows = vec![];
    for body in bodies {
        let (mut body, mut codex) = (body.as_str(), "");
        if let Some((id, rest)) = body
            .strip_prefix("[From Codex Desktop task \"")
            .and_then(|rest| rest.split_once('"'))
            .filter(|(id, _)| super::uuid(id))
        {
            codex = id;
            name.clear();
            body = rest.split_once("\n\n").map_or(rest, |(_, said)| said);
        }
        // Claude Desktop's note to the model on where the words came from.
        const NOTE: &str = "<artifact-content-authored-by-others/>\nThe session that sent";
        let mut body = body.split(NOTE).next().unwrap_or(body).to_owned();
        if let Some((_, report)) = body
            .strip_prefix("[Subagent hand-back]")
            .and_then(|rest| rest.split_once("The report follows:\n"))
        {
            let lines = report.lines().map(|l| l.strip_prefix("  ").unwrap_or(l));
            body = lines.collect::<Vec<_>>().join("\n");
        }
        if !body.trim().is_empty() {
            rows.push(item(
                at,
                json!({"type":PEER,"content":body.trim(),"sender":codex,"name":name,
                    "claude":desktop,"helper":helper,"peer_target":line["sessionId"]}),
            ));
        }
    }
    rows
}

fn spoken(at: &Value, content: Vec<Value>) -> Vec<Value> {
    let mut pictures = vec![];
    let mut content: Vec<_> = content
        .into_iter()
        .filter_map(|mut part| {
            if part["type"] == "input_text" {
                let own = attached(own_words(text(&part, "text")), &mut pictures);
                if own.is_empty() {
                    return None;
                }
                part["text"] = quotations(&own).unwrap_or(own).into();
            }
            Some(part)
        })
        .collect();
    content.append(&mut pictures);
    if content.is_empty() {
        return vec![];
    }
    vec![item(
        at,
        json!({"type":"message","role":"user","content":content}),
    )]
}

/// Takes the pictures sent from here out of the list of files a message begins with. Claude gets
/// them as files; to the person they are part of the message.
fn attached(said: String, pictures: &mut Vec<Value>) -> String {
    const HEAD: &str = "# Files mentioned by the user:";
    const ASKED: &str = "## My request:";
    let listed = said
        .strip_prefix(HEAD)
        .and_then(|rest| rest.split_once(ASKED));
    let Some((files, asked)) = listed else {
        return said;
    };
    let before = pictures.len();
    let others: Vec<_> = files
        .lines()
        .filter(|line| {
            let path = line.strip_prefix("## ").and_then(|l| l.split_once(": "));
            let url = path.and_then(|(_, path)| crate::transport::media_host::kept_url(path));
            let Some(url) = url else { return true };
            pictures.push(json!({"type":"input_image","image_url":url}));
            false
        })
        .collect();
    if pictures.len() == before {
        return said;
    }
    if others.iter().any(|line| line.starts_with("## ")) {
        let others = others.join("\n");
        return format!("{HEAD}\n\n{}\n\n{ASKED}{asked}", others.trim());
    }
    asked.trim().to_owned()
}

/// An answer to quoted parts of a reply, as Claude Desktop writes it: every
/// quotation under a mark of its own, with its answer below.
fn quotations(said: &str) -> Option<String> {
    const MARK: &str = "<!-- reply";
    if !said.starts_with(MARK) {
        return None;
    }
    let mut pairs: Vec<(Vec<&str>, Vec<&str>)> = Vec::new();
    for line in said.lines() {
        if line.starts_with(MARK) && line.trim_end().ends_with("-->") {
            pairs.push(Default::default());
            continue;
        }
        let (quote, answer) = pairs.last_mut()?;
        match line.strip_prefix('>') {
            Some(quoted) if answer.is_empty() => {
                quote.push(quoted.strip_prefix(' ').unwrap_or(quoted))
            }
            _ => answer.push(line),
        }
    }
    let pairs: Vec<_> = pairs
        .into_iter()
        .map(|(quote, answer)| (quote.join("\n"), answer.join("\n").trim().to_owned()))
        .collect();
    Some(crate::display::encode_replies(&pairs, ""))
}

/// Claude links files from the folder it works in, which can be one below the
/// folder the session was opened in.
fn linked(said: &Value, folder: &str) -> Value {
    let Some(said) = said.as_str().filter(|_| !folder.is_empty()) else {
        return said.clone();
    };
    crate::display::file_links::with_absolute_links(said, |link| {
        let mut above = std::path::Path::new(folder).ancestors();
        let file = above.find_map(|dir| Some(dir.join(link)).filter(|file| file.is_file()))?;
        file.to_str().map(str::to_owned)
    })
    .into()
}

/// What was sent from here, as it was typed: a path at the start had to be sent
/// as code, for Claude takes no words of a plugin's that begin with a slash.
fn typed(origin: &Value, content: &Value) -> Value {
    let sent = content.as_str().filter(|_| origin["name"] == "claudex");
    let path = sent
        .and_then(|t| t.strip_prefix("`/"))
        .and_then(|t| t.split_once('`'));
    match path {
        Some((path, rest)) if !path.contains(char::is_whitespace) => {
            format!("/{path}{rest}").into()
        }
        _ => content.clone(),
    }
}

/// What the bridge from Codex brought. Its plugin hands it in without a word of
/// who sent it: the bridge's own book tells, by the session it went to.
fn bridged(line: &Value, origin: &Value, content: &Value) -> Option<Vec<Value>> {
    let named = ["bridge-claude-codex", "multi-agent-bridge"].contains(&text(origin, "name"));
    if origin["kind"] != "plugin" || origin["asUser"] == true || !named {
        return None;
    }
    let raw = parts(content);
    let raw: Vec<_> = raw.iter().map(|part| text(part, "text")).collect();
    let raw = raw.join("\n");
    let framed = raw.split_once(" plugin sent a message:\n");
    let framed = framed.filter(|(head, _)| head.starts_with("The ") && !head.contains('\n'));
    let body = framed.map_or(raw.as_str(), |(_, said)| said);
    // Claude Code adds a word of its own below. Where it does, it keeps what the
    // plugin said by itself as well, which is what the bridge's book knows.
    const NOTE: &str = "\n\nThis is how Claude Code surfaces ";
    let own = line["pluginPrompt"]["text"].as_str();
    let own = own.filter(|own| !own.is_empty() && body.starts_with(own));
    let body = own.unwrap_or_else(|| match body.rsplit_once(NOTE) {
        Some((said, note)) if framed.is_some() && !note.contains('\n') => said,
        _ => body,
    });
    let body = body.trim();
    let row = json!({"type":PEER,"content":body,"sender":"","name":"Codex","claude":"",
        "helper":false,"bridged_to":line["sessionId"]});
    let some = !body.is_empty();
    Some(
        some.then(|| item(&line["timestamp"], row))
            .into_iter()
            .collect(),
    )
}

/// Whether a prompt was written by someone, rather than by Claude Code itself.
fn written(origin: &Value, content: &Value) -> bool {
    match origin["kind"].as_str() {
        Some("human" | "peer") => true,
        // Typed by the person somewhere else, such as in this app.
        Some("plugin") => {
            let command = |t: &str| t.trim_start().starts_with("<command-name>");
            let command = content.as_str().is_some_and(command);
            origin["asUser"] == true || (origin["name"] == "claudex" && command)
        }
        Some(_) => false,
        // Older versions recorded no origin.
        None => {
            let start = content.as_str().or_else(|| content[0]["text"].as_str());
            !start.is_some_and(|t| {
                ["<task-notification>", "[SYSTEM "]
                    .iter()
                    .any(|tag| t.trim_start().starts_with(tag))
            })
        }
    }
}

fn result(part: &Value) -> Value {
    let content = parts(&part["content"]);
    let failed = part["is_error"] == true;
    // Not run, and nothing went wrong: a message sent now went ahead of it.
    let put_off = failed
        && content[0]["text"].as_str().is_some_and(|text| {
            text.starts_with("[Tool call did not complete: the turn was ended to deliver")
        });
    let output = if put_off {
        json!("Chưa chạy. Claude đọc tin của bạn trước, rồi gọi lại nếu còn cần.")
    } else if content.iter().any(|p| p["type"] == "input_image") {
        Value::Array(content)
    } else {
        let body = content
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        super::imported::output(failed, &body)
    };
    json!({"type":"function_call_output","call_id":part["tool_use_id"],"output":output})
}

fn changed(old: &str, new: &str) -> String {
    let lines = |mark: char, text: &str| {
        text.lines()
            .map(|line| format!("{mark}{line}\n"))
            .collect::<String>()
    };
    format!("@@\n{}{}", lines('-', old), lines('+', new))
}

/// Codex's name for the same tool, and which payload field holds its input.
fn call(name: &str, input: &Value) -> (String, &'static str, String) {
    let arguments = |name: &str, value: Value| (name.to_owned(), "arguments", value.to_string());
    let file = text(input, "file_path");
    match name {
        "Bash" | "PowerShell" => arguments(
            "exec_command",
            json!({"cmd":input["command"],"title":input["description"]}),
        ),
        "Read" => super::imported::read_file(file),
        "Write" => {
            let body: String = text(input, "content")
                .lines()
                .map(|line| format!("+{line}\n"))
                .collect();
            let patch = format!("*** Begin Patch\n*** Add File: {file}\n{body}*** End Patch");
            ("apply_patch".into(), "input", patch)
        }
        "Edit" | "MultiEdit" => {
            let single = [input.clone()];
            let edits = input["edits"].as_array().map_or(&single[..], Vec::as_slice);
            let body: String = edits
                .iter()
                .map(|e| changed(text(e, "old_string"), text(e, "new_string")))
                .collect();
            let patch = format!("*** Begin Patch\n*** Update File: {file}\n{body}*** End Patch");
            ("apply_patch".into(), "input", patch)
        }
        "NotebookEdit" => {
            let file = text(input, "notebook_path");
            (
                "apply_patch".into(),
                "input",
                format!("*** Update File: {file}"),
            )
        }
        "WebSearch" | "WebFetch" => arguments("web_search", input.clone()),
        "Agent" | "Task" => arguments("spawn_agent", json!({"title":input["description"]})),
        "SendMessage" | "mcp__ccd_session_mgmt__send_message" => {
            let to = ["to", "session_id", "recipient"];
            let to = to
                .iter()
                .map(|key| text(input, key))
                .find(|to| !to.is_empty());
            let to = to.unwrap_or_default();
            let session = addressed(to);
            let name = if to.starts_with("local_") || session.is_some() {
                "send_to_claude"
            } else {
                "send_message"
            };
            let to = session.as_deref().unwrap_or(to);
            arguments(
                name,
                json!({"target":to,"message":input["message"],"peer_app":"claude"}),
            )
        }
        "AskUserQuestion" => arguments(
            "request_user_input_async",
            super::imported::questions(input),
        ),
        _ => arguments(name, input.clone()),
    }
}

/// One line of a Claude history as the records Codex would have written.
pub(crate) fn records(line: &Value) -> Vec<Value> {
    // Older versions kept an agent's conversation in the file of its session,
    // without saying whose it was.
    let agent = line["isSidechain"] == true;
    if agent && !line["agentId"].is_string() {
        return vec![];
    }
    let at = &line["timestamp"];
    let content = &line["message"]["content"];
    let said = |words: &Value| {
        item(
            at,
            json!({"type":"message","role":"assistant","id":line["uuid"],
            "content":[{"type":"output_text","text":linked(words,text(line,"cwd"))}]}),
        )
    };
    match line["type"].as_str() {
        // The session's state tells of it for as long as it matters.
        Some("assistant") if line["isApiErrorMessage"] == true => vec![edge(at)],
        Some("assistant") => content
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|part| match part["type"].as_str()? {
                "text" => Some(said(&part["text"])),
                // What Claude tells of its work on the way is written down as a
                // thought, but shown as said. A thought of its own is not.
                "thinking"
                    if line["staysIfReplyIsCut"] == true
                        && !text(part, "thinking").trim().is_empty() =>
                {
                    Some(said(&json!(text(part, "thinking").trim())))
                }
                "tool_use" => {
                    let (name, key, input) = call(text(part, "name"), &part["input"]);
                    let id = &part["id"];
                    Some(item(
                        at,
                        json!({"type":"function_call","call_id":id,"name":name,key:input}),
                    ))
                }
                _ => None,
            })
            // The reply that asks for no more tools ends the turn.
            .chain(
                matches!(
                    line["message"]["stop_reason"].as_str(),
                    Some("end_turn" | "stop_sequence" | "refusal" | "max_tokens")
                )
                .then(|| edge(at)),
            )
            .collect(),
        Some("user") => {
            let answers = content.as_array().into_iter().flatten();
            let answers: Vec<_> = answers
                .filter(|part| part["type"] == "tool_result")
                .map(|part| item(at, result(part)))
                .collect();
            let peer = line["origin"]["kind"] == "peer";
            if !answers.is_empty() {
                return answers;
            }
            if let Some(rows) = bridged(line, &line["origin"], content) {
                return rows;
            }
            if line["isCompactSummary"] == true
                || line["isMeta"] == true && !peer
                || !written(&line["origin"], content)
            {
                return vec![];
            }
            let said = content.as_str().or_else(|| content[0]["text"].as_str());
            if said.is_some_and(|t| t.starts_with("[Request interrupted by user")) {
                return vec![edge(at)];
            }
            if peer {
                return peers(line, &line["origin"], content);
            }
            // What an agent is given to do comes from the session it is of.
            if agent && line["parentUuid"].is_null() {
                let origin = json!({"from":line["sessionId"],"body":said});
                return peers(line, &origin, content);
            }
            spoken(at, parts(&typed(&line["origin"], content)))
        }
        // What was typed while a turn ran is kept as an attachment to it.
        Some("attachment") => {
            let queued = &line["attachment"];
            if queued["type"] == "queued_command"
                && let Some(rows) = bridged(line, &queued["origin"], &queued["prompt"])
            {
                return rows;
            }
            if queued["type"] != "queued_command" || !written(&queued["origin"], &queued["prompt"])
            {
                return vec![];
            }
            if queued["origin"]["kind"] == "peer" {
                return peers(line, &queued["origin"], &queued["prompt"]);
            }
            spoken(at, parts(&typed(&queued["origin"], &queued["prompt"])))
        }
        _ => vec![],
    }
}

#[cfg(test)]
pub(crate) fn sample(id: &str, cwd: &str) -> Listed {
    Listed {
        id: id.into(),
        desktop_id: Some(format!("local_{id}")),
        title: String::new(),
        cwd: cwd.into(),
        path: PathBuf::new(),
        updated: 0,
        shown: 0,
        host: Host::Desktop,
        archived: false,
        model: String::new(),
        effort: String::new(),
        permission: String::new(),
        since: None,
        waiting: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &str = "2026-12-23T03:00:00Z";

    #[test]
    fn a_session_is_named_by_what_was_said_not_by_a_command() {
        let path =
            std::env::temp_dir().join(format!("claudex-heading-{}.jsonl", std::process::id()));
        let said = |text: &str| {
            json!({"type":"user","timestamp":AT,"cwd":"C:/a","entrypoint":"cli",
                "message":{"role":"user","content":text}})
            .to_string()
        };
        let login = said(
            "<command-name>/login</command-name>\n <command-message>login</command-message>\n <command-args></command-args>",
        );
        let title = |lines: &[String]| {
            std::fs::write(&path, lines.join("\n")).unwrap();
            heading(&path).unwrap().0
        };
        let only = title(&[login.clone()]);
        let both = title(&[login, said("chào")]);
        let _ = std::fs::remove_file(&path);
        assert_eq!((only.as_str(), both.as_str()), ("/login", "chào"));
    }
    fn assistant(part: Value) -> Value {
        json!({"type":"assistant","timestamp":AT,"message":{"role":"assistant","content":[part]}})
    }
    fn user(content: Value) -> Value {
        json!({"type":"user","timestamp":AT,"message":{"role":"user","content":content}})
    }

    #[test]
    fn an_address_keeps_its_session_after_the_process_has_ended() {
        const ID: &str = "00000341-0000-4000-8000-000000000002";
        let live = Live {
            history: ID.into(),
            busy: false,
            waiting: false,
            since: 0,
            began: 0,
            desktop: true,
            cli: false,
            background: false,
            name: "Lead".into(),
            cwd: String::new(),
            pipe: r"\\.\pipe\LOCAL\cc-msg-1".into(),
        };
        let mut all = Addresses::open(None);
        all.note([live].iter());
        all.note([].iter());
        for to in [r"uds:\\.\pipe\LOCAL\cc-msg-1", "Lead", "Lead [3fa9c1]", ID] {
            assert_eq!(all.find(to).as_deref(), Some(ID), "{to}");
        }
        assert_eq!(all.find("worker"), None);
    }
    #[test]
    fn pictures_sent_from_here_are_shown_in_the_message() {
        use crate::transport::media_host;
        let id = uuid::Uuid::new_v4().to_string();
        let root = std::env::temp_dir().join("claudex-kept-pictures");
        std::fs::create_dir_all(root.join(&id)).unwrap();
        let path = root.join(&id).join("anh-1.jpg");
        std::fs::write(&path, [0xff, 0xd8, 0xff]).unwrap();
        let head = "# Files mentioned by the user:\n\n";
        let said = |files: &str| {
            let words = format!("{head}{files}\n\n## My request:\nxem đi");
            let line = json!({"type":"attachment","timestamp":AT,"attachment":{"type":"queued_command",
                "prompt":words,"origin":{"kind":"plugin","name":"claudex","asUser":true}}});
            records(&line)[0]["payload"]["content"].clone()
        };
        let ours = format!("## anh-1.jpg: {}", path.display());
        let only = said(&ours);
        assert_eq!(only[0]["text"], "xem đi");
        let url = media_host::inline_url(&only[1]).unwrap();
        assert_eq!(media_host::kept(url), Some(Ok("/9j/".into())));
        // Another file stays in the list, and a path of someone's own is no picture.
        let other = "## a.txt: C:/a.txt\n\n## x.jpg: C:/x.jpg";
        let both = said(&format!("{ours}\n\n{other}"));
        assert_eq!(
            both[0]["text"],
            format!("{head}{other}\n\n## My request:\nxem đi")
        );
        assert_eq!(both.as_array().unwrap().len(), 2);
        assert_eq!(said(other).as_array().unwrap().len(), 1);
        for bad in ["@../../x/anh-1.jpg", "@anh-1.jpg", "AAAA"] {
            assert_eq!(
                media_host::kept(&format!("data:image/jpeg;base64,{bad}")),
                None
            );
        }
        std::fs::remove_dir_all(root.join(id)).unwrap();
    }

    #[test]
    fn an_agent_opens_as_a_session_that_begins_with_what_it_was_given() {
        let id = worker_name("agent-aa43f7833ef19cb59").unwrap();
        assert_eq!(id, "00000000-0000-000a-a43f-7833ef19cb59");
        assert_eq!(worker_file(&id).unwrap(), "agent-aa43f7833ef19cb59");
        assert_eq!(worker_name("agent-../secret"), None);
        assert_eq!(worker_name("aa43f7833ef19cb59"), None);
        assert_eq!(worker_file("5f6d1f70-0000-4000-8000-000000000000"), None);

        let root = std::env::temp_dir().join(format!("claudex-agent-{}", std::process::id()));
        let folder = root.join("projects/p/s/subagents");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("agent-aa43f7833ef19cb59.jsonl");
        std::fs::write(&file, "{}\n").unwrap();
        std::fs::write(
            file.with_extension("meta.json"),
            r#"{"description":"Đọc nguồn"}"#,
        )
        .unwrap();
        let row = worker(&root, &id).unwrap();
        assert_eq!((row.title.as_str(), row.path), ("Đọc nguồn", file));
        let folder = folder.join("workflows/wf_1");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("agent-aa1c12ff7cf3c67c0.jsonl");
        std::fs::write(&file, "{}\n").unwrap();
        let id = worker_name("agent-aa1c12ff7cf3c67c0").unwrap();
        assert_eq!(worker(&root, &id).unwrap().path, file);
        std::fs::remove_dir_all(&root).unwrap();

        let of = "5f6d1f70-1111-4000-8000-000000000000";
        let line = json!({"type":"user","isSidechain":true,"agentId":"aa43f7833ef19cb59","parentUuid":null,
            "sessionId":of,"timestamp":AT,"message":{"content":"Đọc hai trang này"}});
        let given = &records(&line)[0]["payload"];
        assert_eq!(
            (&given["type"], &given["claude"]),
            (&json!(PEER), &json!(of))
        );
        assert_eq!(given["content"], "Đọc hai trang này");
        // Without a name it is another's, kept in the session's own file.
        let mut old = line;
        old["agentId"].take();
        assert!(records(&old).is_empty());
    }

    #[test]
    fn answers_to_quoted_parts_are_kept_as_pairs() {
        let said = "<!-- reply 2 -->\n> một\n> hai\n\nđúng\n\n<!-- reply -->\n> ba\n\n\u{1ea3}, > bốn\n\n\n";
        let kept = records(&user(said.into()));
        let kept = kept[0]["payload"]["content"][0]["text"].as_str().unwrap();
        let pairs = [("một\nhai", "đúng"), ("ba", "\u{1ea3}, > bốn")];
        let pairs = pairs.map(|(quote, answer)| (quote.to_owned(), answer.to_owned()));
        assert_eq!(kept, crate::display::encode_replies(&pairs, ""));
        assert_eq!(quotations("nói về <!-- reply -->"), None);
    }

    #[test]
    fn prompts_replies_and_mid_turn_messages_are_kept_and_bookkeeping_is_not() {
        let said = |v: &Value| {
            records(v)
                .first()
                .map(|r| r["payload"]["content"][0]["text"].clone())
        };
        let mut human = user(json!("chào"));
        human["origin"] = json!({"kind":"human"});
        assert_eq!(said(&human), Some(json!("chào")));
        assert_eq!(said(&user(json!("tin cũ"))), Some(json!("tin cũ")));
        assert_eq!(said(&user(json!("<task-notification>x"))), None);
        let mut noticed = user(json!("x"));
        noticed["origin"] = json!({"kind":"task-notification"});
        assert_eq!(said(&noticed), None);
        noticed["origin"] = json!({"kind":"plugin","name":"x"});
        assert_eq!(said(&noticed), None);
        noticed["origin"]["asUser"] = json!(true);
        assert_eq!(said(&noticed), Some(json!("x")));
        let mut sent = user(json!("`/tmp/log` là gì? `a`"));
        sent["origin"] = json!({"kind":"plugin","name":"claudex","asUser":true});
        assert_eq!(said(&sent), Some(json!("/tmp/log là gì? `a`")));
        let command = json!("<command-name>/clear</command-name>\n<command-args></command-args>");
        sent["origin"] = json!({"kind":"plugin","name":"claudex"});
        assert_eq!(said(&sent), None);
        sent["message"]["content"] = command;
        assert!(said(&sent).is_some());
        let mut noted = user(json!(
            "<system-reminder>\na\n</system-reminder>\n\nxem <b>\n<pasted_content id=\"a1\">\nlog\n</pasted_content id=\"a1\">\n<system-reminder>b</system-reminder>"
        ));
        noted["origin"] = json!({"kind":"human"});
        assert_eq!(said(&noted), Some(json!("xem <b>\nlog")));
        let event =
            "<system-reminder>a</system-reminder>\n<side-sessions-event>b</side-sessions-event>";
        assert_eq!(said(&user(json!(event))), None);
        for flag in ["isMeta", "isCompactSummary", "isSidechain"] {
            let mut hidden = user(json!("x"));
            hidden[flag] = json!(true);
            assert_eq!(said(&hidden), None, "{flag}");
        }
        let queued = json!({"type":"attachment","timestamp":AT,
            "attachment":{"type":"queued_command","prompt":"chen vào","origin":{"kind":"human"}}});
        assert_eq!(said(&queued), Some(json!("chen vào")));
        assert_eq!(
            said(&assistant(json!({"type":"text","text":"xong"}))),
            Some(json!("xong"))
        );
        let mut thought = assistant(json!({"type":"thinking","thinking":"Đang xem.\n\n"}));
        assert!(records(&thought).is_empty());
        thought["staysIfReplyIsCut"] = json!(true);
        assert_eq!(
            said(&thought),
            said(&assistant(json!({"type":"text","text":"Đang xem."})))
        );
        thought["message"]["content"][0]["thinking"] = json!("");
        assert!(records(&thought).is_empty());
    }

    #[test]
    fn a_message_from_elsewhere_names_its_sender_and_loses_its_frame() {
        const TASK: &str = "00000341-0000-4000-8000-000000000007";
        let peer = |origin: Value, content: &str| {
            let mut line = user(json!(content));
            line["origin"] = origin;
            line["isMeta"] = json!(true);
            let rows = records(&line);
            assert_eq!(rows.len(), 1);
            let row = &rows[0]["payload"];
            ["content", "name", "claude", "sender"].map(|key| text(row, key).to_owned())
        };
        let framed = "Another Claude session sent a message:\n<cross-session-message from=\"local_a\" name=\"Lead\">\nLàm đi\n</cross-session-message>\n\nThis came from another Claude session.";
        assert_eq!(
            peer(json!({"kind":"peer","from":"local_a"}), framed),
            ["Làm đi", "Lead", "local_a", ""]
        );
        let said = json!({"kind":"peer","from":"uds:x","fromSession":"local_b","name":"Main","body":"chào"});
        assert_eq!(peer(said, framed), ["chào", "Main", "local_b", ""]);
        let report = "[Subagent hand-back] The text below… The report follows:\n  Đạt.\n    - một";
        let helper =
            json!({"kind":"peer","from":"a1","senderTaskId":"a1","name":"Explore","body":report});
        assert_eq!(peer(helper, ""), ["Đạt.\n  - một", "Explore", "", ""]);
        let codex = format!(
            "[From Codex Desktop task \"{}\"; bridge message \"x\"]\nAI collaborator context.\n\nXem giúp.\n\nCảm ơn.",
            TASK
        );
        let codex = json!({"kind":"peer","from":"Codex task","name":"Codex task","body":codex});
        assert_eq!(peer(codex, ""), ["Xem giúp.\n\nCảm ơn.", "", "", TASK]);
    }

    #[test]
    fn what_the_bridge_brings_is_shown_whether_it_began_a_turn_or_joined_one() {
        let origin = json!({"kind":"plugin","name":"bridge-claude-codex"});
        let mut began = user(json!(
            "The bridge-claude-codex plugin sent a message:\nXong cả hai việc.\nHết."
        ));
        began["origin"] = origin.clone();
        began["sessionId"] = json!("s");
        let joined = json!({"type":"attachment","timestamp":AT,"sessionId":"s","attachment":{
            "type":"queued_command","prompt":"Xong cả hai việc.\nHết.","origin":origin}});
        // Newer versions say below it what it is, and some keep it by itself too.
        let mut noted = began.clone();
        noted["message"]["content"] = json!(
            "The bridge-claude-codex plugin sent a message:\nXong cả hai việc.\nHết.\n\nThis is how Claude Code surfaces a prompt a plugin submits between turns. Address the message above."
        );
        let mut kept = noted.clone();
        kept["pluginPrompt"] =
            json!({"name":"bridge-claude-codex","text":"Xong cả hai việc.\nHết."});
        for line in [began, joined, noted, kept] {
            let rows = records(&line);
            assert_eq!(rows.len(), 1);
            let row = &rows[0]["payload"];
            assert_eq!(row["type"], PEER);
            assert_eq!(row["content"], "Xong cả hai việc.\nHết.");
            assert_eq!(row["bridged_to"], "s");
        }
    }

    #[test]
    fn a_turn_ends_with_its_last_words_unless_it_was_cut_short() {
        let tail = |rows: &[Value]| {
            let lines: Vec<_> = rows.iter().map(Value::to_string).collect();
            said_last(lines.join("\n").as_bytes())
        };
        let mut reply = assistant(json!({"type":"text","text":"xong rồi"}));
        reply["message"]["stop_reason"] = json!("end_turn");
        let asked = user(json!("làm đi"));
        assert_eq!(
            tail(&[asked.clone(), reply.clone()]).as_deref(),
            Some("xong rồi")
        );
        let cut = user(json!([{"type":"text","text":"[Request interrupted by user]"}]));
        assert_eq!(tail(&[reply.clone(), asked.clone(), cut]), None);
        assert_eq!(tail(&[reply.clone(), asked.clone()]), None);
        let mut partial = assistant(json!({"type":"text","text":"xong r"}));
        partial["message"]["stop_reason"] = Value::Null;
        assert_eq!(tail(&[asked.clone(), partial.clone()]), None);
        // Only the last piece of a reply carries the reason.
        assert_eq!(
            tail(&[asked, partial, reply.clone()]).as_deref(),
            Some("xong rồi")
        );
        let ran = user(json!(
            "<local-command-stdout>Compacted </local-command-stdout>"
        ));
        assert_eq!(tail(&[reply.clone(), ran]), None);
        let mut summary = user(json!("The conversation so far"));
        summary["isCompactSummary"] = json!(true);
        assert_eq!(tail(&[reply.clone(), summary.clone()]), None);
        // In the middle of a turn the work goes on, and ends as always.
        assert_eq!(tail(&[summary, reply.clone()]).as_deref(), Some("xong rồi"));
        reply["isApiErrorMessage"] = json!(true);
        assert_eq!(tail(&[reply]), None);
    }

    #[test]
    fn a_running_session_counts_from_what_it_last_wrote() {
        let path = std::env::temp_dir().join(format!("claudex-heard-{}", uuid::Uuid::new_v4()));
        assert_eq!(heard(&path, 7), 7);
        std::fs::write(&path, "{}").unwrap();
        let written = heard(&path, 7);
        assert!(written > 1_700_000_000_000);
        assert_eq!(heard(&path, written + 5), written + 5);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_session_was_last_active_when_something_was_said_whoever_ran_it() {
        let path = std::env::temp_dir().join(format!("claudex-spoke-{}", uuid::Uuid::new_v4()));
        let said = json!({"type":"assistant","timestamp":"2026-12-26T04:21:21.511Z",
            "message":{"role":"assistant","content":[{"type":"text","text":"Xong."}]}});
        let command = json!({"type":"user","timestamp":"2026-12-26T05:00:00Z",
            "message":{"role":"user","content":"<command-name>/model</command-name>"}});
        let note = json!({"type":"system","timestamp":"2026-12-26T06:00:00Z"});
        std::fs::write(&path, format!("{said}\n{command}\n{note}\n")).unwrap();
        // Its card is of days ago: Claude Desktop does not run it any more.
        assert_eq!(last_active(&path, 1_797_916_248_971), 1_798_258_881_511);
        std::fs::write(&path, format!("{note}\n")).unwrap();
        assert_eq!(last_active(&path, 5), 5);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_turn_is_over_once_its_plugin_says_so() {
        let live = |waiting, since| Live {
            history: String::new(),
            busy: true,
            waiting,
            since,
            began: 0,
            desktop: true,
            cli: false,
            background: false,
            name: String::new(),
            cwd: String::new(),
            pipe: String::new(),
        };
        let mut rows = HashMap::from([
            ("ended".to_owned(), live(false, 10)),
            ("again".to_owned(), live(false, 30)),
            ("given".to_owned(), live(false, 10)),
            ("asks".to_owned(), live(true, 10)),
            ("alone".to_owned(), live(false, 10)),
        ]);
        let over = ["ended", "again", "asks"].map(|id| (id.to_owned(), (20, None)));
        let mut over = HashMap::from(over);
        over.insert("given".into(), (20, Some(25)));
        finish(&mut rows, &over);
        assert!(rows["given"].busy && rows["given"].since == 25);
        assert!(!rows["ended"].busy);
        assert!(rows["again"].busy && rows["asks"].busy && rows["alone"].busy);
    }

    #[test]
    fn a_failure_shows_until_something_else_is_said() {
        let failed = |code: &str, said: &str| {
            let mut line = assistant(json!({"type":"text","text":said}));
            line["isApiErrorMessage"] = json!(true);
            line["error"] = json!(code);
            line
        };
        let tail = |rows: &[&Value]| {
            let lines: Vec<_> = rows.iter().map(|row| row.to_string()).collect();
            failed_last(lines.join("\n").as_bytes())
        };
        let limit = failed(
            "rate_limit",
            "You've hit your 5-hour limit · resets 1:30am (Asia/Ho_Chi_Minh)",
        );
        let asked = user(json!("làm đi"));
        let ran = user(json!(
            "<local-command-stdout>Compacted </local-command-stdout>"
        ));
        assert_eq!(
            tail(&[&asked, &limit, &ran]).as_deref(),
            Some("Hết hạn mức 5 giờ · dùng lại được lúc 1:30")
        );
        assert_eq!(tail(&[&limit, &asked]), None);
        assert!(records(&limit).iter().all(|row| row["type"] == "event_msg"));
        let week = "You've hit your weekly limit · resets Dec 17, 12pm (Asia/Ho_Chi_Minh)";
        assert_eq!(
            reason("rate_limit", week),
            "Hết hạn mức tuần · dùng lại được lúc 12:00 ngày 17/12"
        );
        assert_eq!(clock("12am").as_deref(), Some("0:00"));
        assert_eq!(clock("soon"), None);
        assert_eq!(
            reason("server_error", "API Error: Connection lost mid-response."),
            "Lỗi kết nối"
        );
        assert_eq!(reason("new", "?"), "Phiên dừng do lỗi");
    }

    #[test]
    fn a_live_worker_launch_keeps_the_whole_task_and_links_its_confirmed_thread() {
        let operation = "00000000-0000-4000-8000-000000000001";
        let target = "00000000-0000-4000-8000-000000000002";
        let body = "  Kiểm giao nhận\n\nGiữ nguyên mọi dòng và khoảng trắng.  ";
        let launch = assistant(json!({"type":"tool_use","id":"worker-call",
            "name":"mcp__bridge_claude_codex__start_worker",
            "input":{"operation_id":operation,"name":"Kiểm giao nhận","message":body,
                "model":"gpt-6.1-sol","effort":"high","cwd":"/scratch"}}));
        // No ledger entry exists yet when the live tool call first arrives.
        let mut parser = super::super::communications::Parser::default();
        let (_, sent) = parser.process(&records(&launch)[0]);
        assert_eq!(sent.len(), 1);
        assert!(!sent[0].1);
        assert_eq!(sent[0].0.body, body);
        assert_eq!(sent[0].0.recipient, "Kiểm giao nhận");
        let receipt = json!({"worker":{"thread_id":target,"name":"Kiểm giao nhận"},
            "delivery":{"message_id":operation,"to":{"app":"codex","id":target},"status":"submitted"}});
        // include_message=false omits the body from a receipt, not from the chat.
        let returned = user(json!([{"type":"tool_result","tool_use_id":"worker-call",
            "content":[{"type":"text","text":receipt.to_string()}]}]));
        let (_, updated) = parser.process(&records(&returned)[0]);
        assert_eq!(updated.len(), 1);
        assert!(updated[0].1);
        assert_eq!(updated[0].0.id, sent[0].0.id);
        assert_eq!(updated[0].0.body, body);
        assert_eq!(updated[0].0.recipient, target);
        assert_eq!(updated[0].0.status, "submitted");
    }

    #[test]
    fn a_tool_call_and_its_result_share_an_id_and_an_edit_keeps_its_lines() {
        let edit = assistant(json!({"type":"tool_use","id":"t1","name":"Edit",
            "input":{"file_path":"/x/a.rs","old_string":"một\nhai","new_string":"ba"}}));
        let p = records(&edit)[0]["payload"].clone();
        assert_eq!(
            (&p["name"], &p["call_id"]),
            (&json!("apply_patch"), &json!("t1"))
        );
        assert!(text(&p, "input").contains("@@\n-một\n-hai\n+ba\n"));
        let failed = user(
            json!([{"type":"tool_result","tool_use_id":"t1","is_error":true,
            "content":"Exit code 2\nhỏng"}]),
        );
        let p = records(&failed)[0]["payload"].clone();
        assert_eq!(
            (&p["call_id"], &p["output"]["exit_code"]),
            (&json!("t1"), &json!(2))
        );
        let put_off = user(
            json!([{"type":"tool_result","tool_use_id":"t3","is_error":true,
            "content":"[Tool call did not complete: the turn was ended to deliver the message that follows. Nothing refused it; re-run it if still needed.]"}]),
        );
        let p = records(&put_off)[0]["payload"].clone();
        assert!(text(&p, "output").starts_with("Chưa chạy"));
        let seen = user(json!([{"type":"tool_result","tool_use_id":"t2",
            "content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA"}}]}]));
        assert_eq!(
            records(&seen)[0]["payload"]["output"][0]["image_url"],
            "data:image/png;base64,AA"
        );
    }

    #[test]
    fn a_chat_begun_here_opens_with_the_words_that_were_typed() {
        let ours = "Người dùng tự mở chat này từ ứng dụng Claudex; nguyên văn.";
        let brief = |background: &str| {
            format!(
                "Background (from the session that started this one):\n{background}\n\n\
                 Task:\nSửa lỗi\n\nTask:\nhai việc\n\n\
                 Shared notes folder for this group of sessions (outside the repo): C:\\x"
            )
        };
        assert_eq!(own_words(&brief(ours)), "Sửa lỗi\n\nTask:\nhai việc");
        assert_eq!(own_words(&brief("Việc khác")), brief("Việc khác"));
        assert_eq!(own_words("Task:\nmột"), "Task:\nmột");
    }

    #[test]
    fn prose_question_requires_visible_message_and_only_personal_replies_clear_it() {
        use std::io::{Seek, Write};
        let path = std::env::temp_dir().join(format!("claudex-ask-{}.jsonl", uuid::Uuid::new_v4()));
        let id = uuid::Uuid::new_v4().to_string();
        let at = chrono::DateTime::parse_from_rfc3339(AT)
            .unwrap()
            .timestamp_millis();
        let card = json!({"standingAsk":{"id":id,"at":at}});
        let mut file = std::fs::File::create(&path).unwrap();
        let mut ask = assistant(json!({"type":"text","text":"Chọn phương án nào?"}));
        ask["uuid"] = json!(id);
        let mut other = ask.clone();
        other["uuid"] = json!(uuid::Uuid::new_v4().to_string());
        writeln!(file, "{other}").unwrap();
        assert!(open_ask(&card, &path).is_none());
        writeln!(file, "{ask}").unwrap();
        let time = "2026-12-23T03:00:01Z";
        let mut reply = user(json!("Vâng"));
        reply["timestamp"] = json!(time);
        for origin in [
            json!({"kind":"peer"}),
            json!({"kind":"plugin","name":"bridge-claude-codex","asUser":true}),
            json!({"kind":"plugin","name":"claudex","asUser":false}),
        ] {
            reply["origin"] = origin;
            writeln!(file, "{reply}").unwrap();
        }
        let huge = json!({"type":"user","message":{"content":[{"type":"tool_result","content":"a".repeat(300000)}]}});
        writeln!(file, "{huge}").unwrap();
        assert_eq!(open_ask(&card, &path), Some(id.as_str()));
        let before = file.metadata().unwrap().len();
        for origin in [
            json!({"kind":"human"}),
            json!({"kind":"plugin","name":"claudex","asUser":true}),
        ] {
            reply["origin"] = origin.clone();
            let queued = json!({"type":"attachment","timestamp":time,"attachment":{"type":"queued_command","prompt":"Có","origin":origin}});
            for line in [&reply, &queued] {
                file.set_len(before).unwrap();
                file.seek(std::io::SeekFrom::End(0)).unwrap();
                writeln!(file, "{line}").unwrap();
                assert!(open_ask(&card, &path).is_none());
            }
        }
        reply["message"]["content"] = json!("<task-notification>ok");
        assert!(!person_after(&reply, at));
        drop(file);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "Read-only check of the active Claude Desktop profile"]
    fn inspect_current_standing_questions() {
        let root = std::env::home_dir().unwrap().join(".claude");
        let files = transcripts(&root);
        let cards = desktop_cards(&desktop_dirs());
        let listed = list(&root, &desktop_dirs(), &alive);
        for card in cards.iter().filter(|c| standing_id(c).is_some()) {
            let id = identity(text(card, "sessionId"), text(card, "cliSessionId"));
            if let Some(path) = files.get(text(card, "cliSessionId")) {
                let question = standing_id(card).unwrap();
                let open = open_ask(card, path).is_some();
                let waiting = listed.iter().find(|x| x.id == id).map(|r| r.waiting);
                eprintln!("ASK {} open={open} waiting={waiting:?}", &question[..8]);
            }
        }
    }

    #[test]
    fn standing_ask_uses_current_account_org_and_clears_without_resurrecting_old_copies() {
        let base = std::env::temp_dir().join(format!("claudex-standing-{}", uuid::Uuid::new_v4()));
        let id = |n: u8| format!("00000000-0000-4000-8000-0000000000{n:02}");
        let root = base.join("profile/claude-code-sessions");
        let other = base.join("other/claude-code-sessions");
        let current = root.join(id(1)).join(id(2)).join("local_a.json");
        let put = |path: &Path, value: Value| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, value.to_string()).unwrap();
        };
        let card = |ask: Option<String>, at| {
            json!({"sessionId":format!("local_{}",id(3)),
            "cliSessionId":id(4),"lastActivityAt":at,"standingAsk":ask.map(|id| json!({"id":id,"at":1}))})
        };
        // Inactive copies deliberately look newer than the account in use.
        put(
            &root.join(id(8)).join(id(2)).join("local_a.json"),
            card(Some(id(8)), 99),
        );
        put(
            &root.join(id(1)).join(id(9)).join("local_a.json"),
            card(Some(id(9)), 98),
        );
        put(
            &other.join(id(1)).join(id(2)).join("local_a.json"),
            card(Some(id(9)), 100),
        );
        put(&current, card(Some(id(5)), 2));
        put(
            &root.parent().unwrap().join("config.json"),
            json!({"lastKnownAccountUuid":id(1),"lastActiveOrgUuid":id(2)}),
        );
        let roots = [other, root.clone()];
        assert!(
            desktop_cards(&roots)
                .iter()
                .all(|card| standing_id(card) == Some(id(5).as_str()))
        );
        put(&current, card(None, 3));
        assert!(
            desktop_cards(&roots)
                .iter()
                .all(|card| standing_id(card).is_none())
        );
        // A missing identity must not borrow a question from a different account.
        put(&root.parent().unwrap().join("config.json"), json!({}));
        assert!(
            desktop_cards(&roots)
                .iter()
                .all(|card| standing_id(card).is_none())
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn idle_desktop_question_is_pending_but_not_an_active_turn() {
        let base = std::env::temp_dir().join(format!("claudex-ask-list-{}", uuid::Uuid::new_v4()));
        let id = |n: u8| format!("00000000-0000-4000-8000-0000000000{n:02}");
        let root = base.join("claude");
        let desktop = base.join("profile/claude-code-sessions");
        let put = |path: PathBuf, value: Value| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, format!("{value}\n")).unwrap();
        };
        put(
            root.join(format!("projects/p/{}.jsonl", id(3))),
            json!({"type":"assistant","uuid":id(5),"timestamp":AT,"message":{"content":[{"type":"text","text":"Which?"}]}}),
        );
        put(
            desktop.parent().unwrap().join("config.json"),
            json!({"lastKnownAccountUuid":id(1),"lastActiveOrgUuid":id(2)}),
        );
        let card_path = desktop.join(id(1)).join(id(2)).join("local_a.json");
        let mut card = json!({"sessionId":format!("local_{}",id(4)),"cliSessionId":id(3),"standingAsk":{"id":id(5),"at":1}});
        put(card_path.clone(), card.clone());
        let status = root.join("sessions/1.json");
        put(
            status.clone(),
            json!({"pid":1,"sessionId":id(3),"hostSessionId":format!("local_{}",id(4)),"entrypoint":"claude-desktop","status":"idle"}),
        );
        let listed = list(&root, &[desktop.clone()], &|_| true);
        assert!(listed[0].waiting);
        assert_eq!(listed[0].since, None);
        put(
            status,
            json!({"pid":1,"sessionId":id(3),"hostSessionId":format!("local_{}",id(4)),"entrypoint":"claude-desktop","status":"busy"}),
        );
        assert!(
            !list(&root, &[desktop.clone()], &|_| true)[0].waiting,
            "a new running turn supersedes the old question"
        );
        card["standingAsk"] = Value::Null;
        put(card_path, card);
        assert!(!list(&root, &[desktop], &|_| true)[0].waiting);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn of_two_copies_of_a_card_the_one_written_last_names_the_session() {
        let base = std::env::temp_dir().join(format!("claudex-card-{}", uuid::Uuid::new_v4()));
        let account = |n: u8| base.join(format!("{n}/00000000-0000-4000-8000-000000000020"));
        let put = |n: u8, title: &str, written: u64| {
            std::fs::create_dir_all(account(n)).unwrap();
            let path = account(n).join("local_a.json");
            let card = json!({"sessionId":"local_a","title":title,"lastActivityAt":5});
            std::fs::write(&path, card.to_string()).unwrap();
            let file = std::fs::File::options().write(true).open(path).unwrap();
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(written);
            file.set_modified(at).unwrap();
        };
        put(1, "cũ", 1_000);
        put(2, "mới", 2_000);
        assert_eq!(cards(&base)[0]["title"], "mới");
        // Whichever is found first.
        put(1, "mới hơn", 3_000);
        assert_eq!(cards(&base)[0]["title"], "mới hơn");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_session_is_listed_once_where_it_belongs() {
        let base = std::env::temp_dir().join(format!("claudex-{}", uuid::Uuid::new_v4()));
        let id = |n: u8| format!("00000000-0000-4000-8000-0000000000{n:02}");
        let put = |path: PathBuf, body: String| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        };
        let root = base.join("claude");
        for (n, entry) in [(1, "claude-desktop"), (2, "cli"), (3, "claude-desktop")] {
            let mut first = user(json!(format!("việc {n}")));
            first["entrypoint"] = json!(entry);
            first["cwd"] = json!("/w");
            put(
                root.join(format!("projects/p/{}.jsonl", id(n))),
                format!("{first}\n"),
            );
        }
        // Two accounts hold a card for the first; the newer one was renamed.
        for (account, at, title) in [(11, 5, "cũ"), (12, 9, "mới")] {
            let card = json!({"sessionId":format!("local_{}", id(30)),"cliSessionId":id(1),"title":title,
                "cwd":"/w","lastActivityAt":at,"lastFocusedAt":100-at,"isArchived":false,"model":"m"});
            put(
                base.join(format!("desktop/{}/{}/local_a.json", id(account), id(20))),
                card.to_string(),
            );
        }
        put(
            root.join("sessions/9.json"),
            json!({"pid":9,"sessionId":id(4),"status":"waiting","statusUpdatedAt":4,
                "entrypoint":"cli","cwd":"/w/moi"})
            .to_string(),
        );
        for (pid, n) in [(7, 1), (8, 2)] {
            put(
                root.join(format!("sessions/{pid}.json")),
                json!({"pid":pid,"sessionId":id(n),"status":"busy","statusUpdatedAt":3,
                    "hostSessionId":if n==1{json!(format!("local_{}", id(30)))}else{Value::Null},
                    "entrypoint":if n==1{"claude-desktop"}else{"cli"},"cwd":"/w"})
                .to_string(),
            );
        }
        let rows = list(&root, &[base.join("desktop")], &|pid| pid != 8);
        // The context was cleared: another history, still the same session.
        put(
            root.join("sessions/7.json"),
            json!({"pid":7,"sessionId":id(3),"status":"idle","entrypoint":"claude-desktop",
                "hostSessionId":format!("local_{}", id(30))})
            .to_string(),
        );
        let cleared = list(&root, &[base.join("desktop")], &|pid| pid != 8);
        // Going on in the background, without Claude Desktop.
        put(
            root.join("sessions/7.json"),
            json!({"pid":7,"sessionId":id(1),"status":"busy","statusUpdatedAt":6,
                "kind":"bg","entrypoint":"cli","cwd":"/w"})
            .to_string(),
        );
        let without = list(&root, &[base.join("desktop")], &|pid| pid != 8);
        // Deleted under one account, with the copy of the other still there.
        put(
            base.join(format!("desktop/{}/{}/deleted_{}", id(12), id(20), id(30))),
            "10".into(),
        );
        let deleted = list(&root, &[base.join("desktop")], &|pid| pid != 8);
        let _ = std::fs::remove_dir_all(&base);
        assert!(deleted.iter().all(|r| r.id != id(30)), "{deleted:?}");
        assert_eq!(without.len(), 3, "{without:?}");
        let without = without.iter().find(|r| r.id == id(30)).unwrap();
        assert_eq!((without.host, without.since), (Host::Cli, Some(6)));
        assert_eq!(cleared.len(), 3, "{cleared:?}");
        let cleared = cleared.iter().find(|r| r.id == id(30)).unwrap();
        assert!(cleared.path.ends_with(format!("{}.jsonl", id(3))));
        assert_eq!(rows.len(), 3, "{rows:?}");
        // Nothing was said in it yet, so it has no history to be found by.
        let opened = rows.iter().find(|r| r.id == id(4)).unwrap();
        assert_eq!((opened.title.as_str(), opened.waiting), ("moi", true));
        let desktop = rows.iter().find(|r| r.host == Host::Desktop).unwrap();
        assert_eq!((desktop.title.as_str(), desktop.since), ("mới", Some(3)));
        assert_eq!(desktop.id, id(30));
        // Seen last under the account used before.
        assert_eq!(desktop.shown, 95);
        let cli = rows.iter().find(|r| r.id == id(2)).unwrap();
        // Its process is gone, so what the file says about a turn is stale.
        assert_eq!((cli.title.as_str(), cli.since), ("việc 2", None));
        assert_eq!(cli.desktop_id, None);
    }
}
