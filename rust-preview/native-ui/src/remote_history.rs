//! Volatile, bounded parsed-history cache. No conversation content is written.
//! Public positions remain indices in the exact full-history row sequence.
use crate::data::{Rollout, Row};
use std::{
    collections::HashMap,
    fs::{File, Metadata},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Instant, SystemTime},
};

// The few a phone reads ahead must not push out the one that is open.
const MAX_CHATS: usize = 8;
// A large conversation may use the shared budget instead of being rejected at
// 16 MiB on every poll. Evict LRU *other chats* when it needs that space; the
// aggregate resident parsed rows + parser state still stay within 64 MiB.
// An in-flight response may briefly retain an evicted snapshot until it sends.
const MAX_BYTES: usize = 64 * 1024 * 1024;
// A phone that left keeps nothing here. Reopening after this shows the quick
// tail first, so only the full parse behind it is paid again.
const IDLE: std::time::Duration = std::time::Duration::from_secs(600);

trait Reader: Send {
    fn read(&mut self) -> Vec<Row>;
    fn offset(&self) -> u64;
    fn bytes(&self) -> usize;
    fn created(&self) -> Option<SystemTime>;
    fn boundary(&mut self) -> Option<u64> {
        Some(0)
    }
}
impl Reader for Rollout {
    fn read(&mut self) -> Vec<Row> {
        self.next_batch()
    }
    fn offset(&self) -> u64 {
        self.byte_offset()
    }
    fn bytes(&self) -> usize {
        self.cache_bytes()
    }
    fn created(&self) -> Option<SystemTime> {
        self.source_created()
    }
    fn boundary(&mut self) -> Option<u64> {
        // Rollout deliberately tolerates a producer's unfinished final JSONL
        // record. A read error before the last complete record is different.
        self.complete_boundary().ok()
    }
}

struct Stamp {
    len: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    offset: u64,
    head: Vec<u8>,
    edge: Vec<u8>,
}
impl Stamp {
    fn metadata_matches(&self, meta: &Metadata) -> bool {
        meta.len() >= self.len
            && meta.len() >= self.offset
            && meta.created().ok() == self.created
            && (meta.len() > self.len || meta.modified().ok() == Some(self.modified))
    }
    fn valid(&self, path: &Path) -> bool {
        let Ok(mut file) = File::open(path) else {
            return false;
        };
        let Ok(meta) = file.metadata() else {
            return false;
        };
        if !self.metadata_matches(&meta) {
            return false;
        }
        let mut head = vec![0; self.head.len()];
        let mut edge = vec![0; self.edge.len()];
        file.read_exact(&mut head).is_ok()
            && head == self.head
            && file
                .seek(SeekFrom::Start(
                    self.offset.saturating_sub(edge.len() as u64),
                ))
                .is_ok()
            && file.read_exact(&mut edge).is_ok()
            && edge == self.edge
    }
    fn capture(path: &Path, offset: u64) -> Option<Self> {
        let mut file = File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        if offset > meta.len() {
            return None;
        }
        let mut head = vec![0; offset.min(1024) as usize];
        let mut edge = vec![0; offset.min(1024) as usize];
        file.read_exact(&mut head).ok()?;
        file.seek(SeekFrom::Start(offset - edge.len() as u64))
            .ok()?;
        file.read_exact(&mut edge).ok()?;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok()?,
            created: meta.created().ok(),
            offset,
            head,
            edge,
        })
    }
}

struct State<R> {
    path: PathBuf,
    reader: R,
    rows: Arc<Vec<Row>>,
    stamp: Stamp,
}
type Slot<R> = Arc<Mutex<Option<State<R>>>>;
struct Entry<R> {
    accessed: Instant,
    slot: Slot<R>,
    bytes: Arc<AtomicUsize>,
}
struct Cache<R> {
    chats: Mutex<HashMap<String, Entry<R>>>,
}
impl<R> Default for Cache<R> {
    fn default() -> Self {
        Self {
            chats: Mutex::new(HashMap::new()),
        }
    }
}

fn row_bytes(rows: &Vec<Row>) -> usize {
    rows.capacity().saturating_mul(std::mem::size_of::<Row>())
        + rows
            .iter()
            .map(|r| r.0.capacity() + r.1.capacity() + r.2.capacity() + r.3.capacity())
            .sum::<usize>()
}
fn call_id(row: &Row) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(&row.3).ok()?["id"]
        .as_str()
        .map(str::to_owned)
}
fn merge(rows: &mut Vec<Row>, batch: Vec<Row>) -> bool {
    for mut row in batch {
        if row.2 == "history_remove" {
            let source = serde_json::from_str::<serde_json::Value>(&row.3)
                .ok()
                .and_then(|v| v["source_pos"].as_u64());
            if let Some(source) = source {
                rows.retain(|old| {
                    serde_json::from_str::<serde_json::Value>(&old.3)
                        .ok()
                        .and_then(|v| v["source_pos"].as_u64())
                        != Some(source)
                });
            }
            continue;
        }
        if matches!(row.2.as_str(), "action_update" | "communication_update") {
            let base_kind = if row.2 == "communication_update" {
                "communication"
            } else {
                "action"
            };
            let Some(id) = call_id(&row) else {
                return false;
            };
            let Some(old) = rows
                .iter_mut()
                .rev()
                .find(|old| old.2 == base_kind && call_id(old).as_deref() == Some(&id))
            else {
                return false;
            };
            row.2 = base_kind.into();
            *old = row;
        } else {
            rows.push(row);
        }
    }
    true
}

fn appended_compaction(path: &Path, offset: u64, budget: u64) -> bool {
    let Ok(mut file) = File::open(path) else {
        return true;
    };
    if file.seek(SeekFrom::Start(offset)).is_err() {
        return true;
    }
    let mut file = file.take(budget.saturating_add(1));
    let marker = b"\"type\":\"compacted\"";
    let mut matched = 0;
    let mut buf = [0; 32768];
    loop {
        let Ok(n) = file.read(&mut buf) else {
            return true;
        };
        if n == 0 {
            return false;
        }
        if file.limit() == 0 {
            return true;
        }
        for &b in &buf[..n] {
            matched = if b == marker[matched] {
                matched + 1
            } else {
                usize::from(b == marker[0])
            };
            if matched == marker.len() {
                return true;
            }
        }
    }
}

impl<R: Reader> Cache<R> {
    // Only skip the small first paint if the canonical cursor is ready. An
    // occupied slot can be rebuilding, or predate a multi-MiB compaction.
    // Drop the catalog lock before touching the slot (trim locks in reverse).
    fn ready_for_tail(&self, id: &str, path: &Path) -> bool {
        let slot = {
            let Ok(chats) = self.chats.lock() else {
                return false;
            };
            let Some(entry) = chats.get(id) else {
                return false;
            };
            entry.slot.clone()
        };
        let Ok(guard) = slot.try_lock() else {
            return false;
        };
        let Some(state) = guard.as_ref() else {
            return false;
        };
        state.path == path
            && state.stamp.valid(path)
            && !appended_compaction(path, state.reader.offset(), 256 * 1024)
    }
    /// Drop chats nobody asked for since `idle`. A read in progress holds its
    /// own slot, so it finishes normally and only loses the cached copy.
    fn expire(&self, idle: std::time::Duration) {
        self.chats
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, entry| entry.accessed.elapsed() < idle);
    }
    fn trim(&self, current: &str) {
        let mut chats = self.chats.lock().unwrap_or_else(|e| e.into_inner());
        while chats.values().fold(0usize, |n, entry| {
            n.saturating_add(entry.bytes.load(Ordering::Relaxed))
        }) > MAX_BYTES
        {
            let old = chats
                .iter()
                .filter(|(id, _)| id.as_str() != current)
                .min_by_key(|(_, entry)| entry.accessed)
                .map(|(id, _)| id.clone());
            let Some(old) = old else { break };
            chats.remove(&old);
        }
    }
    #[cfg(test)]
    fn read(&self, id: &str, path: &Path, open: impl Fn() -> Option<R>) -> Arc<Vec<Row>> {
        self.read_checked(id, path, open).unwrap_or_default()
    }
    fn read_checked(
        &self,
        id: &str,
        path: &Path,
        open: impl Fn() -> Option<R>,
    ) -> Result<Arc<Vec<Row>>, String> {
        let (slot, bytes) = {
            let mut chats = self.chats.lock().unwrap_or_else(|e| e.into_inner());
            if !chats.contains_key(id) && chats.len() >= MAX_CHATS {
                if let Some(old) = chats
                    .iter()
                    .min_by_key(|(_, entry)| entry.accessed)
                    .map(|(id, _)| id.clone())
                {
                    chats.remove(&old);
                }
            }
            let entry = chats.entry(id.to_owned()).or_insert_with(|| Entry {
                accessed: Instant::now(),
                slot: Arc::new(Mutex::new(None)),
                bytes: Arc::new(AtomicUsize::new(0)),
            });
            entry.accessed = Instant::now();
            (entry.slot.clone(), entry.bytes.clone())
        };
        // Other chats never wait behind a multi-gigabyte initial parse.
        let mut state = slot.lock().unwrap_or_else(|e| e.into_inner());
        // Compaction can remove a preceding summary row; reparse on that rare
        // boundary instead of changing its public position across batches.
        if state.as_ref().is_some_and(|s| {
            s.path != path
                || !s.stamp.valid(path)
                || appended_compaction(path, s.reader.offset(), u64::MAX)
        }) {
            *state = None;
            bytes.store(0, Ordering::Relaxed);
        }
        if let Some(cached) = state.as_mut() {
            let edge = cached.reader.boundary();
            let batch = cached.reader.read();
            if (batch.is_empty() || merge(Arc::make_mut(&mut cached.rows), batch))
                && edge.is_some_and(|end| cached.reader.offset() >= end)
            {
                if let Some(stamp) = Stamp::capture(path, cached.reader.offset())
                    .filter(|stamp| stamp.created == cached.reader.created())
                {
                    cached.stamp = stamp;
                    let rows = cached.rows.clone();
                    let weight = row_bytes(&rows).saturating_add(cached.reader.bytes());
                    if weight > MAX_BYTES {
                        *state = None;
                        bytes.store(0, Ordering::Relaxed);
                    } else {
                        bytes.store(weight, Ordering::Relaxed);
                        self.trim(id);
                    }
                    return Ok(rows);
                }
            }
            // A changed source or an unmatched action update needs a full parse.
            *state = None;
            bytes.store(0, Ordering::Relaxed);
        }
        let Some(mut reader) = open() else {
            return Err("Không đọc được nguồn lịch sử".into());
        };
        let edge = reader.boundary();
        let rows = Arc::new(reader.read());
        if edge.is_none_or(|end| reader.offset() < end) {
            return Err("Nguồn lịch sử chưa đọc đầy đủ hoặc vừa thay đổi".into());
        }
        let stamp = Stamp::capture(path, reader.offset())
            .filter(|stamp| stamp.created == reader.created())
            .ok_or("Nguồn lịch sử vừa thay đổi hoặc không đọc được")?;
        let weight = row_bytes(&rows).saturating_add(reader.bytes());
        if weight <= MAX_BYTES {
            *state = Some(State {
                path: path.to_owned(),
                reader,
                rows: rows.clone(),
                stamp,
            });
            bytes.store(weight, Ordering::Relaxed);
            self.trim(id);
        }
        Ok(rows)
    }
}

static CACHE: std::sync::LazyLock<Cache<Rollout>> = std::sync::LazyLock::new(Cache::default);

/// Called from the regular session scan; costs one short lock.
pub fn expire_idle() {
    CACHE.expire(IDLE);
}

/// A preview has no authority to address media, acknowledge a read, or advance
/// a cursor. Only return a contiguous suffix which contains no such handles.
fn preview_messages(rows: &[Row], limit: usize) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    let mut bytes = 0usize;
    let mut spoken = 0usize;
    // Actions fold into one card, so only what fills the screen counts toward
    // the limit; rows and bytes still have their own hard bounds.
    for (who, text, kind, label) in rows.iter().rev().take(256) {
        if spoken >= limit.min(32) {
            break;
        }
        if !matches!(kind.as_str(), "" | "action" | "communication") {
            break;
        }
        let mut row = super::history_row(0, who, text, kind, label);
        if row["images"].as_u64().unwrap_or_default() > 0
            || row["files"].as_array().is_some_and(|v| !v.is_empty())
        {
            break;
        }
        for field in ["pos", "images", "files", "shots", "media_at", "inspect"] {
            row.as_object_mut().unwrap().remove(field);
        }
        bytes += row.to_string().len();
        if bytes > 128 * 1024 {
            break;
        }
        spoken += usize::from(kind != "action");
        out.push(row);
    }
    out.reverse();
    out
}

/// Messages and communication cards; a lone folded action card is not a page.
fn spoken(messages: &[serde_json::Value]) -> usize {
    messages.iter().filter(|m| m.get("tool").is_none()).count()
}

/// The tail is measured in bytes, but one tool result can be several MiB.
/// Look further back when the first read holds hardly any conversation.
fn preview_tail_messages(
    limit: usize,
    mut tail: impl FnMut(usize) -> Option<Vec<Row>>,
) -> Option<Vec<serde_json::Value>> {
    let mut messages = Vec::new();
    for budget in [1, 8] {
        // A large last record can consume the entire 1 MiB window. Still
        // try the bounded second window even if the first had no full row.
        let Some(rows) = tail(budget * 1024 * 1024) else {
            continue;
        };
        messages = preview_messages(&rows, limit);
        if spoken(&messages) >= limit.min(3) {
            break;
        }
    }
    (spoken(&messages) > 0).then_some(messages)
}

pub(super) fn quick_tail(id: &str, request: &serde_json::Value) -> Option<serde_json::Value> {
    if request["quick_tail"] != true
        || request.get("before").is_some()
        || request.get("after").is_some()
        || request.get("watch").is_some()
    {
        return None;
    }
    // Warm slots already have the real positions. A populated cache is
    // always preferable to paying an extra round trip, especially over relay.
    let path = Rollout::source_path(id)?;
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() < 32 * 1024 * 1024 || CACHE.ready_for_tail(id, &path) {
        return None;
    }
    let messages = preview_tail_messages(
        request["limit"].as_u64().unwrap_or(32).clamp(1, 32) as usize,
        |budget| {
            let reader = Rollout::open(id)?;
            (reader.source_created() == meta.created().ok())
                .then(|| reader.preview_tail(budget))
                .flatten()
        },
    )?;
    if Rollout::source_path(id).as_ref() != Some(&path) {
        return None;
    }
    let after = path.metadata().ok()?;
    if after.created().ok() != meta.created().ok()
        || after.len() < meta.len()
        || (after.len() == meta.len() && after.modified().ok() != meta.modified().ok())
    {
        return None;
    }
    Some(serde_json::json!({"thread":id,"preview":true,"messages":messages,"more":false}))
}

pub(super) fn try_rows(id: &str) -> Result<Arc<Vec<Row>>, String> {
    snapshot(id).map(|(_, rows)| rows)
}

// Resolve the path and row positions together. Media requests must not
// separately enumerate every chat and reparse the entire source for each tile.
fn snapshot(id: &str) -> Result<(PathBuf, Arc<Vec<Row>>), String> {
    let path = source(id)?;
    let rows = rows_of(id, &path)?;
    Ok((path, rows))
}

pub(super) fn source(id: &str) -> Result<PathBuf, String> {
    // Revalidate catalog membership and path even for cache hits. Never serve a
    // cached deleted/archived/retargeted conversation under another thread ID.
    let path = Rollout::source_path(id).ok_or("Không tìm thấy nguồn lịch sử của phiên")?;
    if !path.is_file() {
        return Err("Nguồn lịch sử không hợp lệ".into());
    }
    Ok(path)
}

pub(super) fn rows_of(id: &str, path: &Path) -> Result<Arc<Vec<Row>>, String> {
    CACHE.read_checked(id, path, || Rollout::open(id))
}

fn media_offset(rows: &[Row], pos: usize) -> Result<u64, String> {
    let (who, _, kind, label) = rows.get(pos).ok_or("Vị trí tin không hợp lệ")?;
    let field = match (who.as_str(), kind.as_str()) {
        ("Bạn", "") => "source_pos",
        ("Codex", "action") => "image_pos",
        _ => return Err("Tin không có tệp đính kèm".into()),
    };
    let metadata: serde_json::Value =
        serde_json::from_str(label).map_err(|_| "Tin không có tệp đính kèm")?;
    metadata[field]
        .as_u64()
        .ok_or_else(|| "Tin không có vị trí đính kèm".into())
}

/// The rollout behind a history row and the row's own metadata.
pub(crate) fn action_source(id: &str, pos: usize) -> Result<(PathBuf, serde_json::Value), String> {
    let (path, rows) = snapshot(id)?;
    let (_, _, kind, label) = rows.get(pos).ok_or("Vị trí thao tác không hợp lệ")?;
    if kind != "action" {
        return Err("Đây không phải một thao tác".into());
    }
    let label = serde_json::from_str(label).map_err(|_| "Không đọc được thao tác")?;
    Ok((path, label))
}

/// `at` is the record itself, from a phone that was told of it: only one that a
/// row shows is taken. Older phones know nothing but the number of the row.
pub(super) fn media_source(
    id: &str,
    pos: usize,
    at: Option<u64>,
) -> Result<(PathBuf, u64), String> {
    let (path, rows) = snapshot(id)?;
    let offset = match at {
        Some(at) => rows
            .iter()
            .rev()
            .find(|(who, _, kind, label)| super::media_place(who, kind, label) == Some(at))
            .map(|_| at)
            .ok_or("Tin không có tệp đính kèm")?,
        None => media_offset(&rows, pos)?,
    };
    // The original record is still re-read and validated by media_host.
    if Rollout::source_path(id).as_ref() != Some(&path) {
        return Err("Nguồn lịch sử đã thay đổi".into());
    }
    Ok((path, offset))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "explicit read-only diagnostic against a catalog-bound local thread"]
    fn live_catalog_cache_benchmark() {
        let id = std::env::var("CLAUDEX_HISTORY_BENCH_THREAD").expect("explicit thread ID");
        let path = Rollout::source_path(&id).expect("current catalog membership");
        let length = std::fs::metadata(&path).unwrap().len();
        let cache: Cache<Rollout> = Cache::default();
        for pass in 0..3 {
            let started = Instant::now();
            let rows = cache
                .read_checked(&id, &path, || Rollout::open(&id))
                .unwrap();
            let states = cache.chats.lock().unwrap();
            let state = states.get(&id).unwrap().slot.lock().unwrap();
            eprintln!(
                "HISTORY_CACHE_DIAGNOSTIC pass={pass} source_bytes={length} rows={} row_bytes={} resident={} parser_bytes={} elapsed_ms={}",
                rows.len(),
                row_bytes(&rows),
                state.is_some(),
                state.as_ref().map_or(0, |s| s.reader.bytes()),
                started.elapsed().as_secs_f64() * 1000.0
            );
        }
    }
    #[test]
    fn a_picture_is_known_by_its_record_whatever_the_number_of_its_row() {
        let photo = r#"{"images":1,"source_pos":70}"#;
        for pos in [3, 9] {
            let wire = super::super::history_row(pos, "Bạn", "xem", "", photo);
            assert_eq!(wire["media_at"], 70);
            let tiles = crate::display::media_tiles(&wire, "00000341-0000-4000-8000-000000000002");
            assert_eq!(
                tiles[0].ref_id,
                "photo:00000341-0000-4000-8000-000000000002:@70:0"
            );
        }
        let shot = r#"{"images":2,"image_pos":90,"source_pos":80}"#;
        let wire = super::super::history_row(4, "Codex", "Xem ảnh", "action", shot);
        assert_eq!(wire["media_at"], 90);
        let plain = super::super::history_row(4, "Bạn", "chữ", "", r#"{"source_pos":5}"#);
        assert!(plain.get("media_at").is_none());
    }
    #[test]
    fn preview_has_no_usable_positions_and_stops_at_media_or_update() {
        let msg = |n: &str| {
            (
                "Codex".into(),
                n.to_string(),
                String::new(),
                r#"{"source_pos":5}"#.into(),
            )
        };
        let photo = (
            "Bạn".into(),
            "image".into(),
            String::new(),
            r#"{"images":1,"source_pos":5}"#.into(),
        );
        let mut rows = vec![msg("before"), photo.clone(), msg("one"), msg("two")];
        let wire = preview_messages(&rows, 32);
        assert_eq!(wire.len(), 2);
        assert_eq!(wire[0]["text"], "one");
        assert!(
            wire.iter()
                .all(|w| w.get("pos").is_none() && w.get("source_pos").is_none())
        );
        assert_eq!(preview_messages(&rows, 1)[0]["text"], "two");
        rows.push(photo);
        assert!(preview_messages(&rows, 32).is_empty());
        rows.push(("".into(), "".into(), "action_update".into(), "".into()));
        assert!(preview_messages(&rows, 32).is_empty());
        rows.push(msg(&"X".repeat(160 * 1024)));
        assert!(preview_messages(&rows, 32).is_empty());
    }

    #[test]
    fn preview_finds_spoken_content_before_a_single_large_result() {
        let mut reads = Vec::new();
        let messages = preview_tail_messages(32, |budget| {
            reads.push(budget >> 20);
            // The first window begins inside the last, multi-MiB record.
            if budget <= 1024 * 1024 {
                return None;
            }
            Some(vec![(
                "Codex".into(),
                "earlier".into(),
                "".into(),
                "{}".into(),
            )])
        })
        .unwrap();
        assert_eq!(reads, [1, 8]);
        assert_eq!(messages[0]["text"], "earlier");
        assert!(preview_tail_messages(32, |_| None).is_none());
    }

    #[test]
    fn indexed_tail_keeps_folded_actions_and_new_input_on_both_networks() {
        use crate::ahead::indexed_tail_limit;
        let mut rows = Vec::new();
        for i in 0..6 {
            rows.push((
                "Codex".into(),
                format!("paragraph-{i}"),
                "".into(),
                "{}".into(),
            ));
            for j in 0..32 {
                let label = serde_json::json!({"id":format!("action-{i}-{j}"), "kind":"shell","call_pos":123}).to_string();
                rows.push(("Codex".into(), "run".into(), "action".into(), label));
            }
        }
        for weak in [false, true] {
            let old = if weak { 32 } else { 96 };
            let shown = preview_messages(&rows, if weak { 12 } else { 32 });
            assert!(shown.len() > old);
            assert_eq!(spoken(&shown), 6);
            assert!(
                shown
                    .iter()
                    .all(|r| r.get("inspect").is_none() && r.get("pos").is_none())
            );
            let n = indexed_tail_limit(shown.len(), weak);
            assert!(n >= shown.len() + 32 && n <= 500);
            let mut newer = rows.clone();
            newer.extend(
                (0..32).map(|i| ("Codex".into(), format!("new-{i}"), "".into(), "{}".into())),
            );
            let page = &newer[newer.len().saturating_sub(n)..];
            assert_eq!(&page[..rows.len()], rows.as_slice());
        }
        assert_eq!(indexed_tail_limit(0, true), 32);
        assert_eq!(indexed_tail_limit(10, false), 96);
        assert_eq!(indexed_tail_limit(usize::MAX, false), 500);
    }

    #[test]
    fn preview_looks_further_back_when_the_tail_is_only_tool_output() {
        let msg = |n: &str| ("Codex".into(), n.into(), String::new(), "{}".into());
        let act = || {
            (
                String::new(),
                "Chạy lệnh".into(),
                "action".into(),
                "{}".into(),
            )
        };
        let small: Vec<Row> = (0..9).map(|_| act()).collect();
        let mut large: Vec<Row> = ["a", "b", "c"].map(msg).into();
        large.extend((0..40).map(|_| act()));
        let mut asked = Vec::new();
        let found = preview_tail_messages(32, |budget| {
            asked.push(budget >> 20);
            Some(if budget > 1024 * 1024 {
                large.clone()
            } else {
                small.clone()
            })
        })
        .unwrap();
        assert_eq!(asked, [1, 8]);
        assert_eq!((found.len(), spoken(&found)), (43, 3));
        // Nothing but actions: keep the loading state, never a lone card.
        assert!(preview_tail_messages(32, |_| Some(small.clone())).is_none());
        // Enough conversation in the first read: one small read only.
        let mut reads = 0;
        preview_tail_messages(32, |_| {
            reads += 1;
            Some(large.clone())
        });
        assert_eq!(reads, 1);
    }

    #[test]
    #[ignore = "read-only, open the newest picture a tool returned in a local thread"]
    fn live_tool_picture() {
        use serde_json::json;
        let id = std::env::var("CLAUDEX_HISTORY_BENCH_THREAD").expect("explicit thread ID");
        let rows = try_rows(&id).unwrap();
        let (mut opened, mut failed) = (0, Vec::new());
        for (pos, row) in rows.iter().enumerate().rev() {
            let wire = super::super::history_row(pos, &row.0, &row.1, &row.2, &row.3);
            let Some(shots) = wire["shots"].as_u64() else {
                continue;
            };
            let last = shots - 1;
            let request = json!({"action":"photo","thread":id,"pos":pos,"first":last,"index":last,"single":true});
            match super::super::media_host::dispatch(&request) {
                Ok(_) => opened += 1,
                Err(error) => failed.push(error),
            }
            if opened + failed.len() == 60 {
                break;
            }
        }
        eprintln!("TOOL_PICTURES opened={opened} failed={failed:?}");
        assert!(opened > 0 && failed.is_empty());
    }

    #[test]
    #[ignore = "read-only, compare an existing attachment through both authenticated media formats"]
    fn live_photo_parity() {
        use serde_json::json;
        let id = std::env::var("CLAUDEX_HISTORY_BENCH_THREAD").expect("explicit thread ID");
        let rows = try_rows(&id).unwrap();
        let (pos, _) = rows
            .iter()
            .enumerate()
            .rev()
            .find(|(_, row)| {
                row.0 == "Bạn"
                    && row.2.is_empty()
                    && serde_json::from_str::<serde_json::Value>(&row.3)
                        .ok()
                        .and_then(|v| v["images"].as_u64())
                        .unwrap_or(0)
                        > 0
            })
            .expect("test needs one user photo");
        let mut request = json!({"action":"photo","thread":id,"pos":pos,"first":0});
        let legacy = super::super::answer(&request);
        request["index"] = json!(0);
        request["single"] = json!(true);
        let single = super::super::answer(&request);
        assert!(single["thread"] == id && single["pos"] == pos && single["index"] == 0);
        assert!(
            single["images"]
                .as_array()
                .is_some_and(|images| images.len() == 1)
        );
        assert!(single["images"][0].is_string() && single["images"][0] == legacy["images"][0]);
        eprintln!("PHOTO_PARITY pos={pos} index=0 same_image=true scoped=true");
    }

    #[test]
    #[ignore = "read-only, compare a real large conversation's unindexed preview with its canonical tail"]
    fn live_preview_benchmark() {
        use serde_json::json;
        let id = std::env::var("CLAUDEX_HISTORY_BENCH_THREAD").expect("explicit thread ID");
        let request = json!({"action":"history","thread":id,"quick_tail":true,"limit":32});
        let start = Instant::now();
        let preview = super::super::answer(&request);
        let early = start.elapsed();
        assert_eq!(preview["preview"], true);
        assert!(preview.get("session").is_none());
        let msgs = preview["messages"].as_array().unwrap();
        assert!(
            !msgs.is_empty()
                && msgs
                    .iter()
                    .all(|m| ["pos", "images", "files", "media_label", "source_pos"]
                        .iter()
                        .all(|k| m.get(k).is_none()))
        );
        let start = Instant::now();
        let limit = crate::ahead::indexed_tail_limit(msgs.len(), false);
        let full = super::super::answer(&json!({"action":"history","thread":id,"limit":limit}));
        let exact = start.elapsed();
        let items = full["messages"].as_array().unwrap();
        assert!(items.iter().all(|r| r["pos"].is_u64()));
        // The file may be appended while parsing, and live actions can settle.
        let overlaps = items.windows(msgs.len()).any(|part| {
            part.iter().zip(msgs).all(|(a, b)| {
                if b["call_id"].is_string() {
                    a["call_id"] == b["call_id"]
                } else {
                    a["text"] == b["text"] && a["who"] == b["who"]
                }
            })
        });
        eprintln!(
            "PREVIEW_COVERAGE shown={} spoken={} request={} indexed={} preview_ms={} indexed_ms={} overlap={overlaps}",
            msgs.len(),
            spoken(msgs),
            limit,
            items.len(),
            early.as_millis(),
            exact.as_millis()
        );
        assert!(overlaps, "preview content missing from exact history");
        assert!(
            quick_tail(&id, &request).is_none(),
            "indexed chat must skip preview"
        );
        eprintln!(
            "PREVIEW rows={} exact_rows={} preview_ms={} indexed_ms={} overlap={overlaps}",
            msgs.len(),
            items.len(),
            early.as_millis(),
            exact.as_millis()
        );
    }

    #[test]
    fn media_positions_require_a_real_user_row_with_source_metadata() {
        let row = |author: &str, kind: &str, data: &str| {
            (author.into(), String::new(), kind.into(), data.into())
        };
        let label = r#"{"source_pos":4294967311}"#;
        let rows = vec![
            row("Codex", "", label),
            row("Bạn", "action", label),
            row("Bạn", "", "{}"),
            row("Bạn", "", label),
        ];
        for i in [0, 1, 2, 4, usize::MAX] {
            assert!(media_offset(&rows, i).is_err());
        }
        assert_eq!(media_offset(&rows, 3).unwrap(), 4294967311);
    }

    #[test]
    #[ignore = "explicit read-only benchmark on a catalog-bound local thread with photos"]
    fn live_media_cache_benchmark() {
        let id = std::env::var("CLAUDEX_HISTORY_BENCH_THREAD").expect("explicit thread ID");
        let start = Instant::now();
        let rows = try_rows(&id).unwrap();
        let cold = start.elapsed();
        let (pos, row) = rows
            .iter()
            .enumerate()
            .rev()
            .find(|(_, r)| {
                r.0 == "Bạn"
                    && r.2.is_empty()
                    && serde_json::from_str::<serde_json::Value>(&r.3)
                        .is_ok_and(|v| v["images"].as_u64().unwrap_or(0) > 0)
            })
            .expect("real image row");
        let expected = serde_json::from_str::<serde_json::Value>(&row.3).unwrap()["source_pos"]
            .as_u64()
            .unwrap();
        let start = Instant::now();
        for _ in 0..3 {
            let (path, at) = media_source(&id, pos, None).unwrap();
            assert_eq!(at, expected);
            assert!(super::super::media_host::reader(&path, at).is_ok());
        }
        let elapsed = start.elapsed();
        let reply = super::super::media_host::dispatch(&serde_json::json!({
            "action": "photo", "thread": id, "pos": pos
        }))
        .expect("original validated photo");
        assert!(!reply["images"].as_array().unwrap().is_empty());
        eprintln!(
            "MEDIA_CACHE_DIAGNOSTIC rows={} cold_ms={:.2} lookups_3_ms={:.2} with_photo_ms={:.2}",
            rows.len(),
            cold.as_secs_f64() * 1000.,
            elapsed.as_secs_f64() * 1000.,
            start.elapsed().as_secs_f64() * 1000.
        );
    }

    #[test]
    fn communication_receipt_updates_the_original_row_without_growing_history() {
        let item = |kind: &str, status: &str| {
            (
                "Tin gửi".into(),
                "one\ntwo".into(),
                kind.into(),
                serde_json::json!({"id":"call-comm","status":status}).to_string(),
            )
        };
        let mut rows = vec![item("communication", "unconfirmed")];
        assert!(merge(
            &mut rows,
            vec![item("communication_update", "failed")]
        ));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].2, "communication");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&rows[0].3).unwrap()["status"],
            "failed"
        );
    }
    use std::{
        io::{BufRead, BufReader, Write},
        sync::atomic::{AtomicUsize, Ordering},
    };
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir()
                .join(format!("claudex-history-cache-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> PathBuf {
            self.0.join("rollout.jsonl")
        }
        fn append(&self, row: &Row) {
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.path())
                .unwrap();
            writeln!(f, "{}", serde_json::to_string(row).unwrap()).unwrap();
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    struct Fake {
        file: File,
        offset: u64,
        weight: usize,
    }
    impl Reader for Fake {
        fn read(&mut self) -> Vec<Row> {
            self.file.seek(SeekFrom::Start(self.offset)).unwrap();
            let mut reader = BufReader::new(&self.file);
            let mut out: Vec<Row> = vec![];
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).unwrap();
                if n == 0 || !line.ends_with('\n') {
                    break;
                }
                self.offset += n as u64;
                if line.contains("\"type\":\"compacted\"") {
                    let marker = serde_json::from_str::<serde_json::Value>(&line).unwrap();
                    if marker["payload"]["message"].as_str().is_none_or(|summary| {
                        out.last().is_some_and(|last| {
                            crate::display::history_filter::handoff_matches(summary, &last.1)
                        })
                    }) {
                        out.pop();
                    }
                    continue;
                }
                let mut row: Row = serde_json::from_str(&line).unwrap();
                if row.2 == "action_update" {
                    let id = call_id(&row);
                    if let Some(old) = out
                        .iter_mut()
                        .rev()
                        .find(|old| old.2 == "action" && call_id(old) == id)
                    {
                        row.2 = "action".into();
                        *old = row;
                        continue;
                    }
                }
                out.push(row);
            }
            out
        }
        fn offset(&self) -> u64 {
            self.offset
        }
        fn bytes(&self) -> usize {
            self.weight
        }
        fn created(&self) -> Option<SystemTime> {
            self.file.metadata().unwrap().created().ok()
        }
    }
    #[test]
    fn checked_read_distinguishes_missing_source_and_valid_empty() {
        let fixture = Fixture::new();
        let cache: Cache<Fake> = Cache::default();
        assert!(
            cache
                .read_checked("empty", &fixture.path(), || None)
                .is_err()
        );
        File::create(fixture.path()).unwrap();
        let result = cache.read_checked("empty", &fixture.path(), || {
            Some(Fake {
                file: File::open(fixture.path()).ok()?,
                offset: 0,
                weight: 0,
            })
        });
        assert!(result.unwrap().is_empty());
        std::fs::remove_file(fixture.path()).unwrap();
        assert!(
            cache
                .read_checked("empty", &fixture.path(), || None)
                .is_err()
        );
    }
    fn row(text: &str) -> Row {
        (
            "Bạn".into(),
            text.into(),
            "".into(),
            "{\"source_pos\":123,\"images\":1}".into(),
        )
    }
    fn load(
        cache: &Cache<Fake>,
        id: &str,
        f: &Fixture,
        opens: &AtomicUsize,
        weight: usize,
    ) -> Arc<Vec<Row>> {
        cache.read(id, &f.path(), || {
            opens.fetch_add(1, Ordering::SeqCst);
            Some(Fake {
                file: File::open(f.path()).unwrap(),
                offset: 0,
                weight,
            })
        })
    }
    #[test]
    fn append_and_partial_records_keep_cursor_and_media_metadata() {
        let f = Fixture::new();
        let cache = Cache::default();
        let opens = AtomicUsize::new(0);
        f.append(&row("one"));
        assert_eq!(&*load(&cache, "a", &f, &opens, 0), &[row("one")]);
        assert_eq!(&*load(&cache, "a", &f, &opens, 0), &[row("one")]);
        let raw = serde_json::to_string(&row("two")).unwrap();
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(f.path())
            .unwrap();
        file.write_all(raw.as_bytes()).unwrap();
        assert_eq!(load(&cache, "a", &f, &opens, 0).len(), 1);
        file.write_all(b"\n").unwrap();
        assert_eq!(
            &*load(&cache, "a", &f, &opens, 0),
            &[row("one"), row("two")]
        );
        assert_eq!(opens.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn tool_completion_updates_the_original_position() {
        let f = Fixture::new();
        let cache = Cache::default();
        let opens = AtomicUsize::new(0);
        f.append(&(
            "Codex".into(),
            "Build".into(),
            "action".into(),
            "{\"id\":\"c\",\"status\":\"running\"}".into(),
        ));
        assert_eq!(load(&cache, "a", &f, &opens, 0).len(), 1);
        f.append(&(
            "Codex".into(),
            "Build".into(),
            "action_update".into(),
            "{\"id\":\"c\",\"status\":\"ok\"}".into(),
        ));
        let all = load(&cache, "a", &f, &opens, 0);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].2, "action");
        assert!(all[0].3.contains("ok"));
        assert_eq!(opens.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn truncation_replacement_and_thread_paths_invalidate() {
        let f = Fixture::new();
        let other = Fixture::new();
        let cache = Cache::default();
        let opens = AtomicUsize::new(0);
        f.append(&row("old content"));
        other.append(&row("private other thread"));
        load(&cache, "a", &f, &opens, 0);
        std::fs::write(f.path(), b"").unwrap();
        f.append(&row("new"));
        assert_eq!(&*load(&cache, "a", &f, &opens, 0), &[row("new")]);
        let replacement = f.0.join("new.jsonl");
        std::fs::write(
            &replacement,
            format!("{}\n", serde_json::to_string(&row("replacement")).unwrap()),
        )
        .unwrap();
        std::fs::remove_file(f.path()).unwrap();
        std::fs::rename(replacement, f.path()).unwrap();
        assert_eq!(&*load(&cache, "a", &f, &opens, 0), &[row("replacement")]);
        assert_eq!(
            &*load(&cache, "b", &other, &opens, 0),
            &[row("private other thread")]
        );
        assert_eq!(&*load(&cache, "a", &f, &opens, 0), &[row("replacement")]);
        assert_eq!(
            &*load(&cache, "a", &other, &opens, 0),
            &[row("private other thread")]
        );
    }
    #[test]
    fn preview_does_not_wait_for_or_trust_a_stale_slot() {
        let f = Fixture::new();
        let cache: Cache<Fake> = Cache::default();
        let opens = AtomicUsize::new(0);
        f.append(&row("one"));
        assert!(!cache.ready_for_tail("a", &f.path()));
        load(&cache, "a", &f, &opens, 0);
        assert!(cache.ready_for_tail("a", &f.path()));
        assert!(!cache.ready_for_tail("a", &Fixture::new().path()));
        let slot = cache.chats.lock().unwrap()["a"].slot.clone();
        let busy = slot.lock().unwrap();
        assert!(!cache.ready_for_tail("a", &f.path()));
        drop(busy);
        f.append(&row("normal append"));
        assert!(cache.ready_for_tail("a", &f.path()));
        f.append(&row(&"a".repeat(256 * 1024)));
        assert!(!cache.ready_for_tail("a", &f.path()));
        load(&cache, "a", &f, &opens, 0);
        assert!(cache.ready_for_tail("a", &f.path()));
        std::fs::write(f.path(), b"short").unwrap();
        assert!(!cache.ready_for_tail("a", &f.path()));
        assert_eq!(opens.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn compaction_rebuilds_so_a_previous_summary_is_removed() {
        let f = Fixture::new();
        let cache = Cache::default();
        let opens = AtomicUsize::new(0);
        f.append(&row("summary"));
        load(&cache, "a", &f, &opens, 0);
        writeln!(
            std::fs::OpenOptions::new()
                .append(true)
                .open(f.path())
                .unwrap(),
            "{{\"type\":\"compacted\"}}"
        )
        .unwrap();
        f.append(&row("after"));
        assert!(!cache.ready_for_tail("a", &f.path()));
        assert_eq!(&*load(&cache, "a", &f, &opens, 0), &[row("after")]);
        assert!(cache.ready_for_tail("a", &f.path()));
        assert_eq!(opens.load(Ordering::SeqCst), 2);
    }
    #[test]
    fn shortened_adjacent_summary_is_removed_after_cache_rebuild_and_stays_removed() {
        let f = Fixture::new();
        let cache = Cache::default();
        let opens = AtomicUsize::new(0);
        let prefix = "Nội bộ chưa công bố.\n".repeat(100);
        let handoff = (
            "Codex".into(),
            format!("{prefix}ending that differs"),
            "".into(),
            "".into(),
        );
        f.append(&handoff);
        assert_eq!(load(&cache, "handoff", &f, &opens, 0).len(), 1);
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(f.path())
            .unwrap();
        writeln!(file,"{}",serde_json::json!({"type":"compacted","payload":{"message":format!("Context:\n{prefix}…")}})).unwrap();
        f.append(&row("real reply"));
        assert_eq!(
            &*load(&cache, "handoff", &f, &opens, 0),
            &[row("real reply")]
        );
        assert_eq!(
            &*load(&cache, "handoff", &f, &opens, 0),
            &[row("real reply")]
        );
        assert_eq!(opens.load(Ordering::SeqCst), 2);
    }
    #[test]
    fn parser_memory_cap_and_lru_use_uncached_behavior_without_dropping_rows() {
        let f = Fixture::new();
        f.append(&row("one"));
        let cache = Cache::default();
        let opens = AtomicUsize::new(0);
        assert_eq!(load(&cache, "huge", &f, &opens, MAX_BYTES + 1).len(), 1);
        assert_eq!(load(&cache, "huge", &f, &opens, MAX_BYTES + 1).len(), 1);
        assert_eq!(opens.load(Ordering::SeqCst), 2);
        for n in 0..8 {
            load(&cache, &n.to_string(), &f, &opens, 0);
        }
        assert_eq!(cache.chats.lock().unwrap().len(), MAX_CHATS);
    }
    #[test]
    fn idle_chats_are_released_and_reopen_with_the_same_rows() {
        let f = Fixture::new();
        f.append(&row("one"));
        let cache = Cache::default();
        let opens = AtomicUsize::new(0);
        let first = load(&cache, "a", &f, &opens, 0);
        cache.expire(IDLE);
        assert!(Arc::ptr_eq(&first, &load(&cache, "a", &f, &opens, 0)));
        cache.expire(std::time::Duration::ZERO);
        assert!(cache.chats.lock().unwrap().is_empty());
        assert_eq!(load(&cache, "a", &f, &opens, 0), first);
        assert_eq!(opens.load(Ordering::SeqCst), 2);
    }
    #[test]
    fn large_chat_shares_the_budget_instead_of_reopening_each_poll() {
        let f = Fixture::new();
        f.append(&row("one"));
        let cache = Cache::default();
        let opens = AtomicUsize::new(0);
        // The previous 16 MiB per-chat allowance rejected this on every call.
        let weight = MAX_BYTES / 4 + 1;
        let first = load(&cache, "large", &f, &opens, weight);
        let second = load(&cache, "large", &f, &opens, weight);
        assert!(Arc::ptr_eq(&first, &second));
        f.append(&row("two"));
        assert_eq!(load(&cache, "large", &f, &opens, weight).len(), 2);
        assert_eq!(opens.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn aggregate_byte_budget_evicts_lru_chats_without_discarding_current() {
        let f = Fixture::new();
        f.append(&row("one"));
        let cache = Cache::default();
        let opens = AtomicUsize::new(0);
        for id in ["a", "b", "c", "d"] {
            load(&cache, id, &f, &opens, MAX_BYTES / 3);
        }
        let chats = cache.chats.lock().unwrap();
        assert!(chats.contains_key("d"));
        assert!(!chats.contains_key("a"));
        assert!(
            chats
                .values()
                .map(|entry| entry.bytes.load(Ordering::Relaxed))
                .sum::<usize>()
                <= MAX_BYTES
        );
        drop(chats);
        load(&cache, "d", &f, &opens, MAX_BYTES / 3);
        assert_eq!(opens.load(Ordering::SeqCst), 4);
    }
    #[test]
    fn many_small_rows_are_limited_by_bytes_not_arbitrary_row_count() {
        let f = Fixture::new();
        f.append(&row("one"));
        let cache = Cache::default();
        let opens = AtomicUsize::new(0);
        load(&cache, "many", &f, &opens, 0);
        {
            let chats = cache.chats.lock().unwrap();
            let mut state = chats.get("many").unwrap().slot.lock().unwrap();
            let state = state.as_mut().unwrap();
            state.rows = Arc::new(vec![row("small"); 65_537]);
        }
        assert_eq!(load(&cache, "many", &f, &opens, 0).len(), 65_537);
        assert_eq!(load(&cache, "many", &f, &opens, 0).len(), 65_537);
        assert_eq!(opens.load(Ordering::SeqCst), 1);
    }
}
