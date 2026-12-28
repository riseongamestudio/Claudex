//! Shared native composer. UI edits are kept per thread, never under the
//! currently visible row index (which may move during a status refresh).
use crate::App;
use sha2::{Digest, Sha256};
use slint::{ComponentHandle, Model};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    io::Write,
    path::PathBuf,
    rc::Rc,
    sync::mpsc,
    thread,
};

#[derive(Clone, Default)]
struct Entry {
    draft: String,
    replies: Vec<(String, String)>,
    pending_body: Option<String>,
    files: Vec<PathBuf>,
    files_only: bool,
    pending: String,
    sent_at_row: usize,
    sent_at: i64,
    /// Sent while Claude was at work, which reads it only after its present step.
    queued: bool,
    error: String,
    // A scoped empty entry is a tombstone over a legacy draft. Deleting it
    // would make the old draft reappear on the next app launch.
    scoped: bool,
    // This is an in-process send intent, never restored as permission to send
    // after an app restart. The ordinary draft/files remain persisted.
    reconnect: Option<ReconnectDraft>,
}
#[derive(Clone, PartialEq)]
struct ReconnectDraft {
    draft: String,
    replies: Vec<(String, String)>,
    files: Vec<PathBuf>,
}
impl Entry {
    fn draft_snapshot(&self) -> ReconnectDraft {
        ReconnectDraft {
            draft: self.draft.clone(),
            replies: self.replies.clone(),
            files: self.files.clone(),
        }
    }
    fn reconnect_pending(&self) -> bool {
        self.reconnect
            .as_ref()
            .is_some_and(|intent| intent == &self.draft_snapshot())
    }
    fn take_reconnect(&mut self) -> Option<String> {
        let unchanged = self.reconnect_pending();
        self.reconnect = None;
        (unchanged && self.pending.is_empty()).then(|| self.draft.clone())
    }
    /// A message of it is on its way, or failed and is still told of.
    fn busy(&self) -> bool {
        !self.pending.is_empty() || !self.error.is_empty() || self.reconnect.is_some()
    }
    fn same_words(&self, other: &Self) -> bool {
        self.draft == other.draft && self.replies == other.replies && self.files == other.files
    }
}
/// Handed over, but not in the history yet: Claude reads what is sent while it
/// works only after its present step. It belongs to its chat, not to the screen
/// that shows it: it is kept here to stand below the history each time that is
/// read, and in a file until it is part of it, for when the app is closed.
struct Waiting {
    id: String,
    row: crate::Message,
    /// When it was sent, in minutes.
    at: i64,
    said: String,
    files_only: bool,
    files: Vec<PathBuf>,
    /// Sent while Claude was at work.
    queued: bool,
    /// When it was asked to be handed over at once, in seconds.
    handed: Option<i64>,
    /// What was typed for it and what it answers, to be written in again.
    draft: String,
    replies: Vec<(String, String)>,
}
impl Waiting {
    fn new(said: String, files_only: bool, files: Vec<PathBuf>, queued: bool, at: i64) -> Self {
        let mut row = as_sent(&said, files_only, &files, tiles(&files));
        row.local_echo = true;
        let mut this = Self {
            id: String::new(),
            row,
            at,
            said,
            files_only,
            files,
            queued,
            handed: None,
            draft: String::new(),
            replies: Vec::new(),
        };
        this.tell();
        this
    }
    /// Says in the row how it stands.
    fn tell(&mut self) {
        self.row.queue_id = self.id.as_str().into();
        let asked = |at: i64| chrono::Utc::now().timestamp() - at < HANDING.as_secs() as i64;
        self.row.status = match (self.queued, self.handed) {
            (false, _) => "",
            (true, Some(at)) if asked(at) => "handed",
            (true, _) => "queued",
        }
        .into();
    }
    fn read(v: &serde_json::Value) -> Option<Self> {
        let mut this = Self::new(
            v["said"].as_str()?.to_owned(),
            v["files_only"] == true,
            serde_json::from_value(v["files"].clone()).ok()?,
            v["queued"] == true,
            v["at"].as_i64()?,
        );
        this.handed = v["handed"].as_i64();
        this.id = v["message_id"].as_str().unwrap_or_default().to_owned();
        this.draft = v["draft"].as_str().unwrap_or_default().to_owned();
        this.replies = serde_json::from_value(v["replies"].clone()).unwrap_or_default();
        this.tell();
        Some(this)
    }
    fn written(&self) -> serde_json::Value {
        serde_json::json!({"message_id":self.id,"said":self.said,"files_only":self.files_only,"files":self.files,
            "queued":self.queued,"at":self.at,"handed":self.handed,
            "draft":self.draft,"replies":self.replies})
    }
}
/// How long Claude may take to read what it was told to read at once.
pub const HANDING: std::time::Duration = std::time::Duration::from_secs(30);
thread_local! {
    static WAITING: RefCell<HashMap<String, Vec<Waiting>>> = RefCell::new(HashMap::new());
    static HELD: RefCell<HashMap<String, Held>> = RefCell::new(HashMap::new());
    static WATCH_HELD: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// Where what waits is written down.
    static KEPT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}
#[derive(Default)]
struct Held {
    available: bool,
    instance: String,
    revision: u64,
    ids: HashSet<String>,
    retired: HashSet<String>,
    terminal: HashSet<String>,
}
impl Held {
    fn update(&mut self, snapshot: &serde_json::Value) -> bool {
        if snapshot.is_null() {
            self.available = false;
            return true;
        }
        let (Some(instance), Some(revision), Some(ids)) = (
            snapshot["instance"].as_str(),
            snapshot["revision"].as_u64(),
            snapshot["ids"].as_array(),
        ) else {
            return false;
        };
        if self.instance == instance && revision < self.revision {
            return false;
        }
        if self.instance != instance {
            if self.retired.contains(instance) {
                return false;
            }
            if !self.instance.is_empty() {
                self.retired.insert(self.instance.clone());
            }
        }
        self.available = true;
        self.instance = instance.into();
        self.revision = revision;
        self.ids = ids
            .iter()
            .filter_map(|id| id.as_str().map(str::to_owned))
            .filter(|id| !self.terminal.contains(id))
            .collect();
        true
    }
}
fn still_held(thread: &str, message: &str) -> bool {
    !message.is_empty()
        && HELD.with_borrow(|all| {
            all.get(thread)
                .is_some_and(|held| held.available && held.ids.contains(message))
        })
}
fn watch_held(ui: &App, id: &str) {
    let pending = HELD.with_borrow(|all| {
        all.get(id)
            .is_some_and(|held| held.available && !held.ids.is_empty())
    });
    if !pending
        || ui.get_selected_id() != id
        || !WATCH_HELD.with_borrow_mut(|all| all.insert(id.into()))
    {
        return;
    }
    let weak = ui.as_weak();
    let id = id.to_owned();
    slint::Timer::single_shot(std::time::Duration::from_millis(750), move || {
        WATCH_HELD.with_borrow_mut(|all| all.remove(&id));
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_selected_id() != id || ui.get_current_view() != "sessions" {
            return;
        }
        ui.invoke_refresh_goal();
        watch_held(&ui, &id);
    });
}
/// Only the plugin knows which messages have not crossed its delivery boundary.
pub fn held(ui: &App, id: &str, snapshot: &serde_json::Value) {
    if !HELD.with_borrow_mut(|all| all.entry(id.into()).or_default().update(snapshot)) {
        return;
    }
    let mut waiting = kept(id);
    for sent in &mut waiting {
        sent.queued = still_held(id, &sent.id);
        if !sent.queued {
            sent.handed = None;
        }
        sent.tell();
    }
    if ui.get_selected_id() == id {
        let model = ui.get_messages();
        for (i, mut row) in model.iter().enumerate() {
            if !row.local_echo || row.queue_id.is_empty() || row.status == "gone" {
                continue;
            }
            if let Some(sent) = waiting.iter().find(|sent| sent.id == row.queue_id.as_str()) {
                row.status = sent.row.status.clone();
                model.set_row_data(i, row);
            }
        }
    }
    keep(id, waiting);
    watch_held(ui, id);
}
fn kept_at(id: &str) -> Option<PathBuf> {
    KEPT.with_borrow(|root| Some(root.as_ref()?.join(file_name(id))))
}
/// What waits in a chat, as last known here or else as written down.
fn kept(id: &str) -> Vec<Waiting> {
    if let Some(known) = WAITING.with_borrow_mut(|all| all.remove(id)) {
        return known;
    }
    let read = || -> Option<Vec<Waiting>> {
        let bytes = std::fs::read(kept_at(id)?).ok()?;
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&bytes).ok()?;
        Some(rows.iter().filter_map(Waiting::read).collect())
    };
    let mut rows = read().unwrap_or_default();
    // Nobody waits for longer than that: it was lost with its session.
    rows.retain(|sent| this_minute() - sent.at < 24 * 60);
    rows
}
fn keep(id: &str, waiting: Vec<Waiting>) {
    if let Some(path) = kept_at(id) {
        let _ = if waiting.is_empty() {
            std::fs::remove_file(&path)
        } else {
            let rows: Vec<_> = waiting.iter().map(Waiting::written).collect();
            write_private(&path, serde_json::json!(rows).to_string().as_bytes())
        };
    }
    if !waiting.is_empty() {
        WAITING.with_borrow_mut(|all| all.insert(id.to_owned(), waiting));
    }
}
fn this_minute() -> i64 {
    chrono::Local::now().naive_local().and_utc().timestamp() / 60
}
/// The minute a row of the history shows. It does not tell the year.
fn minute(row: &crate::Message, now: i64) -> Option<i64> {
    use chrono::Datelike;
    let year = chrono::DateTime::from_timestamp(now * 60, 0)?.year();
    let of = |year: i32| {
        let said = format!("{year} {}", row.time);
        let at = chrono::NaiveDateTime::parse_from_str(&said, "%Y %H:%M · %d/%m").ok()?;
        Some(at.and_utc().timestamp() / 60)
    };
    let day = 24 * 60;
    of(year)
        .filter(|at| *at <= now + day)
        .or_else(|| of(year - 1))
}
/// What of it these rows, the latest there are, do not show yet.
fn unseen(waiting: Vec<Waiting>, rows: &[crate::Message], now: i64, at_work: bool) -> Vec<Waiting> {
    // The clocks of a phone and a computer are not quite the same.
    const APART: i64 = 2;
    let told: Vec<_> = rows.iter().map(|row| minute(row, now)).collect();
    let since = told.iter().flatten().min().copied();
    let mut taken = vec![false; rows.len()];
    let mut left = waiting;
    left.retain(|sent| {
        let row = (0..rows.len()).find(|&i| {
            !taken[i]
                && told[i].is_some_and(|at| at + APART >= sent.at)
                && crate::display::same_message(&sent.row, &rows[i])
        });
        if let Some(i) = row {
            taken[i] = true;
        }
        // Where the rows begin later, it may well stand before them; but not while the
        // work goes on that it waits for, which can fill all these rows by itself.
        let waits = at_work && sent.queued;
        row.is_none() && (waits || since.is_none_or(|since| since <= sent.at + APART))
    });
    left
}
/// The history of a chat was just read: puts what still waits below it.
pub fn stand_again(ui: &App) {
    let id = ui.get_selected_id();
    let mut waiting = kept(&id);
    if waiting.is_empty() {
        return;
    }
    for sent in &mut waiting {
        sent.queued = still_held(&id, &sent.id);
        sent.tell();
    }
    let before = waiting.len();
    let chats = ui.get_sessions();
    // Not listed yet, it may well be at work.
    let at_work = chats
        .iter()
        .find(|chat| chat.id == id)
        .is_none_or(|chat| chat.active);
    let model = ui.get_messages();
    let rows: Vec<_> = model.iter().filter(|row| !row.local_echo).collect();
    let left = unseen(waiting, &rows, this_minute(), at_work);
    for sent in &left {
        let shown = (crate::display::settled(&model)..model.row_count()).any(|i| {
            model
                .row_data(i)
                .is_some_and(|row| crate::display::same_message(&sent.row, &row))
        });
        if !shown {
            let _ = model.push_row(sent.row.clone());
        }
    }
    let any = !left.is_empty();
    if left.len() == before {
        WAITING.with_borrow_mut(|all| all.insert(id.to_string(), left));
    } else {
        keep(&id, left);
    }
    if any {
        ui.invoke_refresh_tiles(true);
    }
}
/// Marks what waits in a chat as being handed over at once, or as waiting again.
/// Claude has the order long before the words are part of its history.
pub fn handing(ui: &App, id: &str, on: bool) {
    let mut waiting = kept(id);
    for sent in &mut waiting {
        sent.queued = still_held(id, &sent.id);
        sent.handed = (on && sent.queued).then(|| chrono::Utc::now().timestamp());
        sent.tell();
    }
    if ui.get_selected_id() != id {
        keep(id, waiting);
        return;
    }
    let model = ui.get_messages();
    for i in crate::display::settled(&model)..model.row_count() {
        if let Some(mut row) = model.row_data(i)
            && row.local_echo
            && let Some(sent) = waiting.iter().find(|sent| sent.id == row.queue_id.as_str())
        {
            row.status = sent.row.status.clone();
            model.set_row_data(i, row);
        }
    }
    keep(id, waiting);
}
/// Finds the waiting message a row of the open chat shows, to be taken back, and
/// gives its delivery ID, independent of quotes, pictures or repeated text.
pub fn leaving(ui: &App, index: i32) -> Option<String> {
    let model = ui.get_messages();
    let index = usize::try_from(index).ok()?;
    let mut row = model.row_data(index)?;
    if !row.local_echo || row.status != "queued" {
        return None;
    }
    let id = ui.get_selected_id();
    let message = WAITING.with_borrow(|all| {
        let waiting = all.get(id.as_str())?;
        let sent = waiting
            .iter()
            .find(|sent| !sent.id.is_empty() && sent.id == row.queue_id.as_str())?;
        still_held(&id, &sent.id).then(|| sent.id.clone())
    })?;
    row.status = "leaving".into();
    model.set_row_data(index, row);
    Some(message)
}
/// New rows came to the open chat: what they took the place of waits no more.
pub fn settle(ui: &App) {
    let id = ui.get_selected_id();
    let Some(mut waiting) = WAITING.with_borrow_mut(|all| all.remove(id.as_str())) else {
        return;
    };
    let model = ui.get_messages();
    let echoes = crate::display::settled(&model)..model.row_count();
    let echoes: Vec<_> = echoes.filter_map(|i| model.row_data(i)).collect();
    let before = waiting.len();
    waiting.retain(|sent| {
        echoes
            .iter()
            .any(|row| crate::display::same_message(&sent.row, row))
    });
    if waiting.len() == before {
        WAITING.with_borrow_mut(|all| all.insert(id.to_string(), waiting));
    } else {
        keep(&id, waiting);
    }
}

struct Store {
    root: PathBuf,
    legacy_root: Option<PathBuf>,
    scoped: bool,
    entries: HashMap<String, Entry>,
    writer: mpsc::Sender<(PathBuf, Entry)>,
}
fn save(path: &PathBuf, entry: &Entry) -> std::io::Result<()> {
    if entry.draft.is_empty()
        && entry.replies.is_empty()
        && entry.pending.is_empty()
        && entry.files.is_empty()
        && !entry.scoped
    {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r,
        };
    }
    let entry = serde_json::json!({"draft":entry.draft,"replies":entry.replies,"pending_body":entry.pending_body,"unconfirmed":entry.pending,"files":entry.files,"files_only":entry.files_only});
    write_private(path, entry.to_string().as_bytes())
}
/// Replaced in one step, and readable by its owner alone.
fn write_private(path: &PathBuf, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut opt = std::fs::OpenOptions::new();
    opt.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opt.mode(0o600);
    }
    let mut f = opt.open(&temp)?;
    f.write_all(bytes)?;
    drop(f);
    std::fs::rename(temp, path)
}
fn file_name(id: &str) -> String {
    let hash = Sha256::digest(id.as_bytes());
    let hash: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    hash + ".json"
}
impl Store {
    fn path(&self, id: &str) -> PathBuf {
        self.root.join(file_name(id))
    }
    fn get(&mut self, id: &str) -> &mut Entry {
        let path = self.path(id);
        // Only the initially paired host may read pre-namespace drafts. A host
        // switch clears this fallback, even if both hosts reuse a thread id.
        let legacy = self
            .legacy_root
            .as_ref()
            .and_then(|root| path.file_name().map(|name| root.join(name)));
        let scoped = self.scoped;
        self.entries.entry(id.to_owned()).or_insert_with(|| {
            let Some(v) = std::fs::read(path)
                .or_else(|error| match legacy {
                    Some(path) if error.kind() == std::io::ErrorKind::NotFound => {
                        std::fs::read(path)
                    }
                    _ => Err(error),
                })
                .ok()
                .and_then(|v| serde_json::from_slice::<serde_json::Value>(&v).ok())
            else {
                return Entry {
                    scoped,
                    ..Default::default()
                };
            };
            Entry {
                sent_at_row: 0,
                sent_at: 0,
                queued: false,
                replies: serde_json::from_value(v["replies"].clone()).unwrap_or_default(),
                pending_body: v["pending_body"].as_str().map(str::to_owned),
                files: serde_json::from_value(v["files"].clone()).unwrap_or_default(),
                files_only: v["files_only"] == true,
                draft: v["draft"].as_str().unwrap_or_default().to_owned(),
                pending: v["unconfirmed"].as_str().unwrap_or_default().to_owned(),
                error: "Chưa rõ tin đã gửi chưa. Kiểm tra lịch sử trước khi gửi lại.".into(),
                scoped,
                reconnect: None,
            }
        })
    }
    fn persist(&self, id: &str) {
        if let Some(e) = self.entries.get(id) {
            let _ = self.writer.send((self.path(id), e.clone()));
        }
    }
}
pub fn wire_text(ui: &App, body: &str) -> String {
    let pairs = ui
        .get_draft_replies()
        .iter()
        .map(|r| (r.quote.to_string(), r.answer.to_string()))
        .collect::<Vec<_>>();
    crate::display::encode_replies(&pairs, body.trim())
}
fn render_replies(ui: &App, e: &Entry) {
    let rows = if e.pending.is_empty() {
        e.replies
            .iter()
            .map(|(q, a)| crate::ReplyPair {
                quote: q.as_str().into(),
                answer: a.as_str().into(),
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    ui.set_draft_replies(slint::ModelRc::new(slint::VecModel::from(rows)));
}
/// Files as the composer shows them, and pictures by themselves.
fn drafts(files: &[PathBuf]) -> Vec<crate::DraftFile> {
    let kind = |path: &PathBuf| {
        let end = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        match end.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" | "png" | "bmp" | "webp" | "gif" => "image",
            "mp4" | "m4v" | "webm" | "mov" | "ogv" => "video",
            _ => "",
        }
    };
    let name = |path: &PathBuf| {
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let shown = files.iter().map(|path| crate::DraftFile {
        tile: crate::MediaTile {
            kind: kind(path).into(),
            ..Default::default()
        },
        name: name(path).into(),
        path: path.to_string_lossy().into_owned().into(),
    });
    shown.collect()
}
fn pictures(files: impl Iterator<Item = crate::DraftFile>) -> Vec<crate::MediaTile> {
    let shown = files.filter(|f| !f.tile.kind.is_empty());
    let tile = |mut f: crate::DraftFile| {
        f.tile.ref_id = f.path;
        f.tile.label = f.name;
        f.tile
    };
    shown.map(tile).collect()
}
fn tiles(files: &[PathBuf]) -> Vec<crate::MediaTile> {
    pictures(drafts(files).into_iter())
}
/// What was sent, as it will stand in the chat: with its pictures, not their names.
fn as_sent(
    said: &str,
    files_only: bool,
    files: &[PathBuf],
    tiles: Vec<crate::MediaTile>,
) -> crate::Message {
    let all = !files.is_empty() && tiles.len() == files.len();
    let mut msg = crate::display::sent(if files_only && all { "" } else { said });
    if files_only {
        // The names shown for it are no part of the message.
        msg.wire_body = "".into();
    }
    msg.media = slint::ModelRc::new(slint::VecModel::from(tiles));
    msg
}
/// What is being sent from this chat, with the pictures already read for it.
fn on_its_way(ui: &App, e: &Entry) -> crate::Message {
    let tiles = if e.pending.is_empty() {
        Vec::new()
    } else {
        pictures(ui.get_draft_files().iter())
    };
    as_sent(&e.pending, e.files_only, &e.files, tiles)
}
fn render(ui: &App, e: &Entry) {
    ui.set_reconnect_pending(e.reconnect_pending());
    render_replies(ui, e);
    let items = drafts(&e.files);
    ui.set_draft_files(slint::ModelRc::new(slint::VecModel::from(items)));
    for i in 0..ui.get_draft_files().row_count() {
        ui.invoke_preview_draft(i as i32);
    }
    ui.set_outgoing_message(on_its_way(ui, e));
    ui.set_outgoing(crate::display::preview_text(&e.pending).into());
    if !e.pending.is_empty() {
        ui.invoke_refresh_tiles(true);
    }
    ui.set_send_error(
        if e.pending.is_empty() {
            String::new()
        } else {
            e.error.clone()
        }
        .into(),
    );
}
pub struct Writer(
    Option<thread::JoinHandle<()>>,
    mpsc::Sender<(PathBuf, Entry)>,
    Rc<RefCell<Store>>,
);
impl Writer {
    // Clear only after durable enqueue. Leave other threads and unconfirmed sends alone.
    pub fn after_enqueue(&self) -> impl Fn(&App) + 'static {
        let shared = self.2.clone();
        move |ui| {
            let id = ui.get_selected_id();
            let mut store = shared.borrow_mut();
            let entry = store.get(&id);
            entry.draft.clear();
            entry.replies.clear();
            entry.files.clear();
            ui.set_reply_index(-1);
            ui.set_draft("".into());
            ui.set_attachment_notice("".into());
            render(ui, entry);
            store.persist(&id);
        }
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.1.send((PathBuf::new(), Entry::default()));
        if let Some(h) = self.0.take() {
            let _ = h.join();
        }
    }
}
fn chat_is_claude(ui: &App, id: &str) -> bool {
    let chats = ui.get_sessions();
    chats
        .iter()
        .any(|chat| chat.id == id && chat.kind.starts_with("Claude"))
}
fn control_ready(ui: &App, id: &str) -> bool {
    ui.get_sessions()
        .iter()
        .any(|chat| chat.id == id && chat.control && !chat.reconnecting)
}
fn reconnecting(ui: &App, id: &str) -> bool {
    ui.get_sessions().iter().any(|chat| {
        chat.id == id
            && chat.reconnecting
            && !chat.control
            && matches!(chat.kind.as_str(), "Claude" | "Claude CLI")
    })
}
pub fn bind(ui: &App, root: PathBuf) -> Writer {
    #[cfg(not(target_os = "android"))]
    bind_media(ui);
    bind_inner(ui, root, None)
}

/// A second window on the same drafts: what is typed or waiting in one is what
/// the other opens, and neither writes over the other.
#[cfg(not(target_os = "android"))]
pub fn join(ui: &App, writer: &Writer) {
    bind_media(ui);
    attach(ui, writer.2.clone(), PathBuf::new(), None, None);
}

#[cfg(not(target_os = "android"))]
fn bind_media(ui: &App) {
    let weak = ui.as_weak();
    ui.on_open_draft_media(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        if let Some(item) = ui.get_draft_files().row_data(i as usize) {
            ui.invoke_open_media(item.tile.kind, item.path);
        }
    });
}

/// Android isolates drafts and unconfirmed sends by authenticated host.
pub fn bind_scoped(ui: &App, root: PathBuf, owner: String) -> Writer {
    bind_inner(ui, root, Some(owner))
}

fn pin_legacy_owner(base: &std::path::Path, owner: Option<&str>) -> Option<String> {
    // Pin legacy drafts once; a later app restart paired to another host must
    // never reinterpret the same legacy files as belonging to that host.
    owner.and_then(|owner| {
        use std::io::Write;
        let marker = base.join("legacy-owner");
        let _ = std::fs::create_dir_all(&base);
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker)
        {
            let _ = file.write_all(if owner.is_empty() {
                b"unpaired"
            } else {
                owner.as_bytes()
            });
            let _ = file.sync_all();
        }
        std::fs::read_to_string(marker).ok()
    })
}

fn bind_inner(ui: &App, base: PathBuf, owner: Option<String>) -> Writer {
    let legacy_owner = pin_legacy_owner(&base, owner.as_deref());
    let (writer, rx) = mpsc::channel::<(PathBuf, Entry)>();
    let weak = ui.as_weak();
    let h = thread::spawn(move || {
        while let Ok((path, entry)) = rx.recv() {
            if path.as_os_str().is_empty() {
                break;
            }
            if save(&path, &entry).is_err() {
                let w = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        ui.set_connection_status("Không lưu được bản nháp".into());
                    }
                });
            }
        }
    });
    let shared = Rc::new(RefCell::new(Store {
        root: owner
            .as_ref()
            .map_or_else(|| base.clone(), |owner| base.join(owner)),
        legacy_root: owner
            .as_ref()
            .filter(|owner| Some(*owner) == legacy_owner.as_ref())
            .map(|_| base.clone()),
        scoped: owner.is_some(),
        entries: HashMap::new(),
        writer,
    }));
    KEPT.set(Some(shared.borrow().root.join("waiting")));
    let guard = Writer(Some(h), shared.borrow().writer.clone(), shared.clone());
    attach(ui, shared, base, owner, legacy_owner);
    guard
}

fn attach(
    ui: &App,
    shared: Rc<RefCell<Store>>,
    base: PathBuf,
    owner: Option<String>,
    legacy_owner: Option<String>,
) {
    ui.on_has_message(|text| !text.trim().is_empty());
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_wait_for_control(move |_| {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id();
        if !reconnecting(&ui, &id) || !ui.get_history_ready() {
            return;
        }
        let mut s = store.borrow_mut();
        let e = s.get(&id);
        if !e.pending.is_empty() {
            return;
        }
        e.reconnect = Some(e.draft_snapshot());
        ui.set_reconnect_pending(true);
        s.persist(&id);
    });
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_resume_reconnect_message(move || {
        let store = store.clone();
        let weak = weak.clone();
        // A Slint property change can run while render() borrows the store.
        // Resume on the next UI tick, rechecking actual control at dispatch.
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            let Some(ui) = weak.upgrade() else { return };
            let id = ui.get_selected_id();
            if !control_ready(&ui, &id) || !ui.get_history_ready() || !ui.get_outgoing().is_empty()
            {
                return;
            }
            let text = {
                let mut s = store.borrow_mut();
                let e = s.get(&id);
                if !ui.get_draft_preedit().is_empty() {
                    e.reconnect = None;
                }
                let text = e.take_reconnect();
                ui.set_reconnect_pending(false);
                text
            };
            // Consume the local intent before invoking application code, so repeated
            // list/control updates cannot dispatch it twice. On failure the normal
            // unconfirmed-send path retains the text; it is never auto-replayed.
            if let Some(text) = text {
                ui.invoke_send_message(text.into());
            }
        });
    });
    let store = shared.clone();
    let weak = ui.as_weak();
    let initial_owner = owner.clone();
    ui.on_set_draft_owner(move |owner| {
        // This callback is used by Android's verified pairing commit only.
        if initial_owner.is_none() || owner.is_empty() {
            return;
        }
        let mut state = store.borrow_mut();
        let root = base.join(owner.as_str());
        if state.root == root {
            return;
        }
        state.root = root;
        state.legacy_root = (Some(owner.as_str()) == legacy_owner.as_deref()).then(|| base.clone());
        state.entries.clear();
        WAITING.take();
        KEPT.set(Some(state.root.join("waiting")));
        if let Some(ui) = weak.upgrade() {
            ui.set_draft("".into());
            ui.set_reply_index(-1);
            ui.set_draft_replies(Default::default());
            ui.set_draft_files(Default::default());
            ui.set_outgoing("".into());
            ui.set_send_error("".into());
            ui.set_reconnect_pending(false);
        }
    });
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_open_draft(move |id| {
        let Some(ui) = weak.upgrade() else { return };
        let mut s = store.borrow_mut();
        let e = s.get(&id);
        ui.set_attachment_notice("".into());
        ui.set_reply_index(-1);
        ui.set_draft(e.draft.clone().into());
        render(&ui, e);
    });
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_reread_draft(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut s = store.borrow_mut();
        let id = ui.get_selected_id();
        let before = s.entries.remove(id.as_str());
        s.entries.retain(|_, e| e.busy());
        if id.is_empty() {
            return;
        }
        if let Some(before) = before {
            if before.busy() || s.get(&id).same_words(&before) {
                s.entries.insert(id.to_string(), before);
                return;
            }
        }
        let e = s.get(&id);
        ui.set_reply_index(-1);
        ui.set_draft(e.draft.clone().into());
        render(&ui, e);
    });
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_edit_draft(move |id, text| {
        if id.is_empty() {
            return;
        }
        let mut s = store.borrow_mut();
        let e = s.get(&id);
        e.draft = text.to_string();
        if let Some(ui) = weak.upgrade()
            && ui.get_selected_id() == id
        {
            ui.set_reconnect_pending(e.reconnect_pending());
        }
        s.persist(&id);
    });
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_add_reply(move |text, start, end| {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id();
        if id.is_empty()
            || (ui.get_session_readonly() && !reconnecting(&ui, &id))
            || start < 0
            || end < 0
        {
            return;
        }
        // Slint 1.19 exposes byte positions. Never reinterpret them as scalar or UTF-16 indices.
        let Some(quote) = text
            .as_str()
            .get(start.min(end) as usize..start.max(end) as usize)
        else {
            return;
        };
        if quote.trim().is_empty() {
            return;
        }
        let mut s = store.borrow_mut();
        let e = s.get(&id);
        if !e.pending.is_empty() {
            return;
        }
        e.replies.push((quote.to_owned(), String::new()));
        render_replies(&ui, e);
        ui.set_reply_index(e.replies.len() as i32 - 1);
        s.persist(&id);
    });
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_edit_reply(move |i, value| {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id();
        if id.is_empty() || i < 0 || ui.get_reply_index() != i {
            return;
        }
        let mut s = store.borrow_mut();
        let e = s.get(&id);
        if !e.pending.is_empty() {
            return;
        }
        let Some((_, answer)) = e.replies.get_mut(i as usize) else {
            return;
        };
        *answer = value.to_string();
        let rows = ui.get_draft_replies();
        if let Some(mut row) = rows.row_data(i as usize) {
            row.answer = value;
            rows.set_row_data(i as usize, row);
        }
        s.persist(&id);
    });
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_remove_reply(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id();
        if id.is_empty() || i < 0 {
            return;
        }
        let mut s = store.borrow_mut();
        let e = s.get(&id);
        if !e.pending.is_empty() || i as usize >= e.replies.len() {
            return;
        }
        let current = ui.get_reply_index();
        e.replies.remove(i as usize);
        render_replies(&ui, e);
        if current >= i {
            ui.set_reply_index(if current == i { -1 } else { current - 1 });
        }
        s.persist(&id);
    });
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_attach_path(move |id, path| {
        let Some(ui) = weak.upgrade() else { return };
        if id.is_empty() || ui.get_selected_id() != id || path.is_empty() {
            return;
        }
        let mut s = store.borrow_mut();
        let e = s.get(&id);
        let path = PathBuf::from(path.as_str());
        if !e.pending.is_empty() || e.files.contains(&path) {
            return;
        }
        if e.files.len() >= 6 {
            ui.set_attachment_notice("Tối đa 6 tệp mỗi tin".into());
            return;
        }
        e.files.push(path);
        ui.set_attachment_notice("".into());
        render(&ui, e);
        s.persist(&id);
    });
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_remove_file(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id();
        let mut s = store.borrow_mut();
        let e = s.get(&id);
        if !e.pending.is_empty() || index < 0 || index as usize >= e.files.len() {
            return;
        }
        e.files.remove(index as usize);
        ui.set_attachment_notice("".into());
        render(&ui, e);
        s.persist(&id);
    });
    let store = shared.clone();
    let weak = ui.as_weak();
    ui.on_begin_send(move |id, text| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        if id.is_empty()
            || ui.get_selected_id() != id
            || !control_ready(&ui, &id)
            || (text.trim().is_empty() && ui.get_draft_files().row_count() == 0)
            || !ui.get_history_ready()
        {
            return false;
        }
        let mut s = store.borrow_mut();
        let e = s.get(&id);
        if !e.pending.is_empty() {
            return false;
        }
        e.sent_at_row = crate::display::settled(&ui.get_messages());
        e.sent_at = this_minute();
        e.queued = ui.get_turn_active() && chat_is_claude(&ui, &id);
        e.files_only = text.trim().is_empty();
        e.pending = if e.files_only {
            e.files
                .iter()
                .map(|p| p.file_name().unwrap_or_default().to_string_lossy())
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            text.to_string()
        };
        e.error.clear();
        ui.set_attachment_notice("".into());
        e.pending_body = (!e.replies.is_empty()).then(|| ui.get_draft().to_string());
        ui.set_reply_index(-1);
        e.draft.clear();
        ui.set_draft("".into());
        ui.invoke_go_end();
        render(&ui, e);
        s.persist(&id);
        true
    });
    let weak = ui.as_weak();
    let store = shared.clone();
    ui.on_finish_send(move |id, message_id, error| {
        let Some(ui) = weak.upgrade() else { return };
        let mut s = store.borrow_mut();
        let e = s.get(&id);
        if e.pending.is_empty() {
            return;
        }
        let current = ui.get_selected_id() == id;
        if error.is_empty() {
            let mut waiting = Waiting::new(
                e.pending.clone(),
                e.files_only,
                e.files.clone(),
                e.queued,
                e.sent_at,
            );
            waiting.id = message_id.to_string();
            waiting.queued = still_held(&id, &waiting.id);
            waiting.tell();
            waiting.replies = e.replies.clone();
            if !e.files_only {
                waiting.draft = e.pending_body.clone().unwrap_or_else(|| e.pending.clone());
            }
            if current {
                // Its pictures were read already.
                waiting.row.media = ui.get_outgoing_message().media;
            }
            let msg = waiting.row.clone();
            e.pending.clear();
            e.replies.clear();
            e.pending_body = None;
            e.files.clear();
            e.files_only = false;
            let model = ui.get_messages();
            let already_visible = current
                && (e.sent_at_row..model.row_count()).rev().any(|i| {
                    model
                        .row_data(i)
                        .is_some_and(|m| !m.local_echo && crate::display::same_message(&msg, &m))
                });
            if !already_visible {
                let mut all = kept(&id);
                all.push(waiting);
                keep(&id, all);
            }
            if current && ui.get_history_ready() && !already_visible {
                let _ = model.push_row(msg);
                ui.invoke_refresh_tiles(true);
            }
        } else {
            e.error = error.to_string();
        }
        if current {
            render(&ui, e);
        }
        s.persist(&id);
        if error.is_empty() && current {
            ui.invoke_refresh_goal();
        }
    });
    let weak = ui.as_weak();
    let store = shared.clone();
    ui.on_unsent(move |id, message_id, error| {
        let Some(ui) = weak.upgrade() else { return };
        let current = ui.get_selected_id() == id;
        let model = ui.get_messages();
        if !error.is_empty() {
            let uncertain = error == "claudex:unsend_unconfirmed";
            let delivered =
                uncertain || error == "claudex:already_delivered" || !still_held(&id, &message_id);
            if delivered && !uncertain {
                HELD.with_borrow_mut(|all| {
                    if let Some(held) = all.get_mut(id.as_str()) {
                        held.ids.remove(message_id.as_str());
                        held.terminal.insert(message_id.to_string());
                    }
                });
            }
            let mut waiting = kept(&id);
            if let Some(sent) = waiting
                .iter_mut()
                .find(|sent| sent.id == message_id.as_str())
            {
                sent.queued = !delivered;
                sent.handed = None;
                sent.tell();
            }
            keep(&id, waiting);
            if current {
                for (i, mut row) in model.iter().enumerate() {
                    if row.local_echo && row.queue_id == message_id {
                        row.status = if delivered { "" } else { "queued" }.into();
                        model.set_row_data(i, row);
                    }
                }
                if !delivered {
                    ui.set_attachment_notice(error);
                }
                ui.invoke_refresh_goal();
            }
            return;
        }
        let mut waiting = kept(&id);
        let Some(sent) = waiting
            .iter()
            .position(|sent| sent.id == message_id.as_str())
            .map(|i| waiting.remove(i))
        else {
            keep(&id, waiting);
            return;
        };
        keep(&id, waiting);
        let row = (0..model.row_count()).rev().find_map(|i| {
            let row = model.row_data(i).filter(|row| current && row.local_echo)?;
            (row.queue_id == message_id).then_some((i, row))
        });
        if let Some((i, mut row)) = row {
            row.status = "gone".into();
            model.set_row_data(i, row);
            // Once it has folded away.
            let removed_id = message_id.clone();
            slint::Timer::single_shot(std::time::Duration::from_millis(400), move || {
                let gone = |i: &usize| {
                    model
                        .row_data(*i)
                        .is_some_and(|row| row.status == "gone" && row.queue_id == removed_id)
                };
                if let Some(i) = (0..model.row_count()).rev().find(gone) {
                    crate::history_model::remove(&model, i);
                }
            });
        }
        let mut s = store.borrow_mut();
        let e = s.get(&id);
        // Ahead of what was begun meanwhile.
        e.draft = [sent.draft.as_str(), e.draft.as_str()]
            .into_iter()
            .filter(|words| !words.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        // While another message is on its way, these lists are of that one.
        if e.pending.is_empty() {
            e.replies.splice(0..0, sent.replies);
            let begun = std::mem::take(&mut e.files);
            e.files = sent.files;
            let new = begun.into_iter().filter(|file| !e.files.contains(file));
            let new: Vec<_> = new.collect();
            e.files.extend(new);
        }
        if current {
            ui.set_reply_index(-1);
            ui.set_draft(e.draft.clone().into());
            ui.invoke_draft_end();
            ui.set_attachment_notice("".into());
            render(&ui, e);
        }
        s.persist(&id);
    });
    let weak = ui.as_weak();
    ui.on_recover_text(move || {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id();
        let mut s = shared.borrow_mut();
        let e = s.get(&id);
        if e.pending.is_empty() || e.error.is_empty() {
            return;
        }
        let original = e.pending_body.take().unwrap_or_else(|| e.pending.clone());
        if !e.files_only && !e.draft.is_empty() && !original.is_empty() {
            e.draft.push('\n');
        }
        if !e.files_only {
            e.draft.push_str(&original);
        }
        e.pending.clear();
        e.files_only = false;
        e.error.clear();
        ui.set_reply_index(-1);
        ui.set_draft(e.draft.clone().into());
        ui.invoke_draft_end();
        render(&ui, e);
        s.persist(&id);
    });
}

#[cfg(test)]
mod reconnect_tests {
    use super::*;

    #[test]
    fn a_reconnect_intent_keeps_quotes_files_and_is_consumed_once() {
        let mut entry = Entry {
            draft: "Tin tiếng Việt".into(),
            replies: vec![("trích dẫn".into(), "đồng ý".into())],
            files: vec![PathBuf::from("ảnh.png")],
            ..Default::default()
        };
        entry.reconnect = Some(entry.draft_snapshot());
        assert!(entry.reconnect_pending());
        assert_eq!(entry.take_reconnect().as_deref(), Some("Tin tiếng Việt"));
        assert!(entry.take_reconnect().is_none());
        assert_eq!(entry.replies.len(), 1);
        assert_eq!(entry.files, [PathBuf::from("ảnh.png")]);
        assert_eq!(entry.draft, "Tin tiếng Việt");
    }

    #[test]
    fn editing_a_waiting_draft_or_an_unconfirmed_send_does_not_auto_dispatch_it() {
        let mut entry = Entry {
            draft: "first".into(),
            ..Default::default()
        };
        entry.reconnect = Some(entry.draft_snapshot());
        entry.draft = "edited".into();
        assert!(!entry.reconnect_pending());
        assert!(entry.take_reconnect().is_none());
        assert_eq!(entry.draft, "edited");
        entry.reconnect = Some(entry.draft_snapshot());
        entry.pending = "unconfirmed".into();
        assert!(entry.take_reconnect().is_none());
        assert_eq!(entry.pending, "unconfirmed");
    }

    #[test]
    fn app_restart_preserves_the_draft_without_recreating_permission_to_auto_send() {
        let root =
            std::env::temp_dir().join(format!("claudex-reconnect-draft-{}", uuid::Uuid::new_v4()));
        let file = root.join("draft.json");
        let mut entry = Entry {
            draft: "keep me".into(),
            ..Default::default()
        };
        entry.reconnect = Some(entry.draft_snapshot());
        save(&file, &entry).unwrap();
        let written: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(written["draft"], "keep me");
        assert!(written.get("reconnect").is_none());
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}

#[cfg(test)]
mod waiting_tests {
    use super::*;

    #[test]
    fn what_was_sent_stands_below_the_history_until_it_is_part_of_it() {
        let now = 1_798_260_000 / 60;
        let row = |said: &str, at: i64| {
            let mut row = crate::display::sent(said);
            let at = chrono::DateTime::from_timestamp(at * 60, 0).unwrap();
            row.time = at.format("%H:%M · %d/%m").to_string().into();
            row
        };
        let left = |rows: &[crate::Message]| {
            let sent = ["tiếp tục", "tiếp tục", "xong chưa"]
                .map(|said| Waiting::new(said.into(), false, vec![], true, now - 3));
            let left = unseen(sent.into(), rows, now, false);
            left.iter()
                .map(|w| w.row.wire_body.to_string())
                .collect::<Vec<_>>()
        };
        // The same words of an hour ago are another message.
        let before = row("tiếp tục", now - 60);
        assert_eq!(left(&[before.clone()]).len(), 3);
        let read = row("tiếp tục", now - 1);
        assert_eq!(left(&[before, read]), ["tiếp tục", "xong chưa"]);
        // So much has been said since that it is not among the rows read.
        assert!(left(&[row("x", now)]).is_empty());
        assert_eq!(left(&[]).len(), 3);
        // Unless all of that is the work it still waits for.
        let sent = |queued| {
            vec![Waiting::new(
                "chen vào".into(),
                false,
                vec![],
                queued,
                now - 3,
            )]
        };
        assert_eq!(unseen(sent(true), &[row("x", now)], now, true).len(), 1);
        assert!(unseen(sent(false), &[row("x", now)], now, true).is_empty());
        // Said last year.
        let new_year = 1_767_225_600 / 60;
        assert_eq!(
            minute(&row("a", new_year - 5), new_year),
            Some(new_year - 5)
        );
    }
}

#[cfg(test)]
mod keeping_tests {
    use super::*;

    #[test]
    fn held_identity_survives_quotes_pictures_and_a_release_race() {
        let files = vec![PathBuf::from("/a/ảnh.png")];
        let mut sent = Waiting::new(
            "> trích dẫn\n\ntrả lời".into(),
            false,
            files.clone(),
            true,
            this_minute(),
        );
        sent.id = "quoted-picture".into();
        sent.draft = "trả lời".into();
        sent.replies = vec![("trích dẫn".into(), "đồng ý".into())];
        let read = Waiting::read(&sent.written()).unwrap();
        assert_eq!(read.id, "quoted-picture");
        assert_eq!(read.row.queue_id, "quoted-picture");
        assert_eq!(read.files, files);
        assert_eq!(read.replies, sent.replies);

        let mut held = Held::default();
        let snapshot = |revision, ids: &[&str]| serde_json::json!({"instance":"plugin","revision":revision,"ids":ids});
        assert!(held.update(&snapshot(1, &["quoted-picture"])));
        held.ids.remove("quoted-picture");
        held.terminal.insert("quoted-picture".into());
        // The late unsend receipt wins over an older state response even if
        // its revision is equal to the last state the UI had seen.
        assert!(held.update(&snapshot(1, &["quoted-picture"])));
        assert!(held.ids.is_empty());
        assert!(held.update(&snapshot(2, &[])));
        assert!(!held.update(&snapshot(1, &["quoted-picture"])));
        assert!(held.ids.is_empty());
        assert!(held.update(&serde_json::Value::Null));
        assert!(!held.available);
    }

    #[test]
    fn what_waits_outlives_the_app_and_ends_with_its_arrival() {
        let root = std::env::temp_dir().join(format!("claudex-waiting-{}", uuid::Uuid::new_v4()));
        KEPT.set(Some(root.clone()));
        let files = vec![PathBuf::from("/a/hình.png"), PathBuf::from("/a/b.txt")];
        let mut sent = Waiting::new("xem đi".into(), false, files, true, this_minute());
        sent.handed = Some(chrono::Utc::now().timestamp());
        keep("chat", vec![sent]);
        // Another start of the app remembers nothing by itself.
        WAITING.take();
        let read = kept("chat");
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].row.wire_body, "xem đi");
        assert_eq!(read[0].row.status, "handed");
        assert!(read[0].row.local_echo);
        assert_eq!(read[0].row.media.row_count(), 1);
        assert!(kept("another").is_empty());
        // What was asked long ago can be asked for again.
        let mut read = read;
        read[0].handed = Some(chrono::Utc::now().timestamp() - 60);
        read[0].tell();
        assert_eq!(read[0].row.status, "queued");
        keep("chat", vec![]);
        assert!(kept("chat").is_empty());
        KEPT.set(None);
        std::fs::remove_dir(root).unwrap();
    }
}

#[cfg(test)]
mod pairing_tests {
    use super::*;

    #[test]
    fn legacy_drafts_remain_pinned_across_host_restart() {
        let root = std::env::temp_dir().join(format!("claudex-draft-{}", uuid::Uuid::new_v4()));
        assert_eq!(
            pin_legacy_owner(&root, Some("host-a")).as_deref(),
            Some("host-a")
        );
        assert_eq!(
            pin_legacy_owner(&root, Some("host-b")).as_deref(),
            Some("host-a")
        );
        std::fs::remove_file(root.join("legacy-owner")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn hosts_reusing_thread_ids_do_not_share_drafts_or_pending_sends() {
        let root = std::env::temp_dir().join(format!("claudex-draft-{}", uuid::Uuid::new_v4()));
        let (tx, _rx) = mpsc::channel();
        let mut state = Store {
            root: root.join("host-a"),
            legacy_root: Some(root.clone()),
            scoped: true,
            entries: HashMap::new(),
            writer: tx,
        };
        let file = state.path("same-thread");
        std::fs::create_dir_all(&root).unwrap();
        let legacy = root.join(file.file_name().unwrap());
        std::fs::write(
            &legacy,
            br#"{"draft":"keep me","unconfirmed":"do not resend"}"#,
        )
        .unwrap();
        assert_eq!(state.get("same-thread").draft, "keep me");
        assert_eq!(state.get("same-thread").pending, "do not resend");
        state.root = root.join("host-b");
        state.legacy_root = None;
        state.entries.clear();
        assert!(state.get("same-thread").draft.is_empty());
        assert!(state.get("same-thread").pending.is_empty());
        std::fs::remove_file(legacy).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn clearing_scoped_draft_does_not_resurrect_legacy_text() {
        let root = std::env::temp_dir().join(format!("claudex-draft-{}", uuid::Uuid::new_v4()));
        let (tx, _rx) = mpsc::channel();
        let mut state = Store {
            root: root.join("host-a"),
            legacy_root: Some(root.clone()),
            scoped: true,
            entries: HashMap::new(),
            writer: tx,
        };
        let file = state.path("same-thread");
        std::fs::create_dir_all(&root).unwrap();
        let legacy = root.join(file.file_name().unwrap());
        std::fs::write(&legacy, br#"{"draft":"old text"}"#).unwrap();
        assert_eq!(state.get("same-thread").draft, "old text");
        state.get("same-thread").draft.clear();
        save(&file, state.get("same-thread")).unwrap();
        state.entries.clear();
        assert!(state.get("same-thread").draft.is_empty());
        std::fs::remove_file(file).unwrap();
        std::fs::remove_file(legacy).unwrap();
        std::fs::remove_dir(root.join("host-a")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}

#[cfg(target_os = "android")]
pub fn bind_previews(ui: &App, app: &slint::android::AndroidApp) {
    let thumb_app = app.clone();
    let weak = ui.as_weak();
    ui.on_preview_draft(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        let Some(item) = ui.get_draft_files().row_data(index as usize) else {
            return;
        };
        if item.tile.kind.is_empty() {
            return;
        }
        let video = item.tile.kind == "video";
        let path = PathBuf::from(item.path.as_str());
        let edge = crate::android_media::tile_pixel_edge(66.0, ui.window().scale_factor());
        let weak = ui.as_weak();
        let app = thumb_app.clone();
        thread::spawn(move || {
            let Ok(data) = crate::android_media::call_java_tile_thumbnail(&app, &path, video, edge)
            else {
                return;
            };
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else { return };
                let model = ui.get_draft_files();
                let Some(mut f) = model.row_data(index as usize) else {
                    return;
                };
                if std::path::Path::new(f.path.as_str()) != path {
                    return;
                }
                if crate::android_media::tile_pixel_edge(66.0, ui.window().scale_factor()) != edge {
                    ui.invoke_preview_draft(index);
                    return;
                }
                f.tile.preview = crate::android_media::picture(data);
                model.set_row_data(index as usize, f);
            });
        });
    });
    let weak = ui.as_weak();
    let app = app.clone();
    ui.on_open_draft_media(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        let Some(item) = ui.get_draft_files().row_data(index as usize) else {
            return;
        };
        if !item.tile.kind.is_empty() {
            crate::android_media::open_own(&ui, &app, &item.tile.kind, &item.path);
        }
    });
}
